//! Use the IMAP codec for APPEND fragments and continuation/status responses.
//! Retain the same authenticated, pinned TLS socket, byte budgets and deadlines.
use super::{NativeImap, Wire, control, folder_encode};
use imap_codec::{
    CommandCodec, ResponseCodec,
    decode::Decoder,
    encode::{Encoder, Fragment},
    imap_types::{
        command::{Command, CommandBody},
        core::LiteralMode,
        flag::Flag,
        response::{Code, Response, Status},
    },
};

/// UIDPLUS is optional. A successful APPEND without a usable id is still
/// successful and must never be retried just to discover its id.
fn uid_pair(code: Option<Code<'_>>) -> Option<(u32, u32)> {
    let Some(Code::Other(raw)) = code else {
        return None;
    };
    let mut fields = std::str::from_utf8(raw.inner())
        .ok()?
        .split_ascii_whitespace();
    if !fields.next()?.eq_ignore_ascii_case("APPENDUID") {
        return None;
    }
    let validity = fields.next()?.parse().ok()?;
    let uid = fields.next()?.parse().ok()?;
    (fields.next().is_none() && validity > 0 && uid > 0).then_some((validity, uid))
}

async fn response(wire: &mut Wire, continuation: bool) -> Result<Option<(u32, u32)>, String> {
    let codec = ResponseCodec::default();
    for _ in 0..32 {
        let mut bytes = wire.line(8192).await?;
        bytes.extend_from_slice(b"\r\n");
        let ([], reply) = codec
            .decode(&bytes)
            .map_err(|_| "Invalid IMAP APPEND response")?
        else {
            return Err("Extra data in IMAP APPEND response".into());
        };
        match reply {
            Response::CommandContinuationRequest(_) if continuation => return Ok(None),
            Response::Status(Status::Ok {
                tag: Some(tag),
                code,
                ..
            }) if !continuation && tag.inner() == "J1" => return Ok(uid_pair(code)),
            Response::Data(_) | Response::Status(Status::Ok { tag: None, .. }) => continue,
            _ => return Err("IMAP server did not save the draft.".into()),
        }
    }
    Err("IMAP APPEND response limit exceeded".into())
}

impl NativeImap {
    pub(super) async fn save_draft(
        &mut self,
        folder: &str,
        message: Vec<u8>,
    ) -> Result<Option<(u32, u32)>, String> {
        let mut wire = self.wire.take().ok_or("IMAP session is closed")?;
        wire.begin();
        if message.len() > wire.limits.max_message_bytes {
            return Err("Draft exceeds the IMAP message size limit".into());
        }
        let body = CommandBody::append(
            folder_encode(folder)?,
            vec![Flag::Draft, Flag::Seen],
            None,
            message,
        )
        .map_err(|_| "Invalid IMAP draft")?;
        let command = Command::new("J1", body).map_err(|_| "Invalid IMAP command tag")?;
        for part in CommandCodec::default().encode(&command) {
            let bytes = match part {
                Fragment::Line { data } => data,
                Fragment::Literal {
                    data,
                    mode: LiteralMode::Sync,
                } => {
                    response(&mut wire, true).await?;
                    data
                }
                Fragment::Literal { .. } => return Err("Unexpected IMAP literal mode".into()),
            };
            let mut effect = self.effect.clone();
            effect.operation = "write";
            control(
                &wire.cancel,
                wire.end,
                wire.limits.socket_ms,
                (self.authorize)(effect),
            )
            .await?
            .map_err(|_| "Email operation is not authorized")?;
            wire.write(&bytes).await?;
        }
        let result = response(&mut wire, false).await?;
        self.wire = Some(wire);
        Ok(result)
    }
}
