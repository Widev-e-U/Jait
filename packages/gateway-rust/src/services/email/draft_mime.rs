//! Drafts are MIME bytes, never instructions to read a file or fetch a URL.
use super::contracts::SendMessageInput;
use mail_builder::{MessageBuilder, headers::address::Address};
use mail_parser::MessageParser;

const BAD_ADDRESS: &str = "Invalid draft recipient list";

fn recipients(value: &str) -> Result<Address<'static>, String> {
    let source = format!("To: {value}\r\n\r\n");
    let parsed = MessageParser::new()
        .parse_headers(source.as_bytes())
        .ok_or(BAD_ADDRESS)?;
    let mut list = Vec::new();
    for item in parsed.to().ok_or(BAD_ADDRESS)?.mailboxes() {
        let email = item.address().ok_or(BAD_ADDRESS)?;
        if email.is_empty()
            || email.chars().any(char::is_control)
            || item.name().is_some_and(|s| s.chars().any(char::is_control))
        {
            return Err(BAD_ADDRESS.into());
        }
        list.push(Address::new_address(
            item.name().map(str::to_owned),
            email.to_owned(),
        ));
    }
    if list.is_empty() {
        return Err(BAD_ADDRESS.into());
    }
    Ok(Address::new_list(list))
}

pub(super) fn serialize(
    input: SendMessageInput,
    from: Option<(Option<&str>, &str)>,
) -> Result<Vec<u8>, String> {
    let input = super::connection::provider_draft(input)?;
    let mut mail = MessageBuilder::new().subject(input.subject);
    if let Some((name, address)) = from {
        if address.chars().any(char::is_control)
            || name.is_some_and(|s| s.chars().any(char::is_control))
        {
            return Err("Invalid draft sender".into());
        }
        mail = mail.from(Address::new_address(name, address));
    }
    if !input.to.trim().is_empty() {
        mail = mail.to(recipients(&input.to)?);
    }
    if let Some(cc) = input.cc.filter(|s| !s.trim().is_empty()) {
        mail = mail.cc(recipients(&cc)?);
    }
    if let Some(bcc) = input.bcc.filter(|s| !s.trim().is_empty()) {
        mail = mail.bcc(recipients(&bcc)?);
    }
    let mail = if input.html == Some(true) {
        mail.html_body(input.body)
    } else {
        mail.text_body(input.body)
    };
    mail.write_to_vec()
        .map_err(|_| "Could not serialize draft".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::email::connection::{draft_email, send_email};
    use serde_json::json;

    #[test]
    fn missing_recipients_are_allowed_only_for_drafts() {
        let empty = json!({"body":""});
        let input = draft_email(empty).unwrap();
        assert!(send_email(serde_json::to_value(&input).unwrap()).is_err());
        let bytes = serialize(input, None).unwrap();
        let parsed = MessageParser::new().parse(&bytes).unwrap();
        assert!(parsed.to().is_none());
        for body in [
            json!({"body":"text", "replyToMessageId":"xx"}),
            json!({"body":"text", "to":"\r\nFrom: other"}),
            json!({"body":"text", "bcc":"\nCc: other"}),
            json!({"body":"text", "path":"private.txt"}),
            json!({"to":"a@example.org", "html":true}),
        ] {
            assert!(draft_email(body).is_err());
        }
    }

    #[test]
    fn local_draft_preserves_display_names_and_unfetched_html() {
        let html = "<p>A</p><p><img src=\"file:///private\">B</p>";
        let input = draft_email(json!({"body":html, "html":true, "subject":"Héllo",
            "to":"\"Example, Kim\" <kim@example.org>, alex@example.org",
            "cc":"a@example.org","bcc":"b@example.org"}))
        .unwrap();
        let bytes = serialize(input, Some((Some("Author"), "author@example.org"))).unwrap();
        let message = MessageParser::new().parse(&bytes).unwrap();
        assert_eq!(message.subject(), Some("Héllo"));
        let recipients = message.to().unwrap().mailboxes().collect::<Vec<_>>();
        assert_eq!(recipients.len(), 2);
        assert_eq!(recipients[0].name(), Some("Example, Kim"));
        assert_eq!(
            message.from().unwrap().first().unwrap().address(),
            Some("author@example.org")
        );
        assert_eq!(
            message.bcc().unwrap().first().unwrap().address(),
            Some("b@example.org")
        );
        assert_eq!(
            message.cc().unwrap().first().unwrap().address(),
            Some("a@example.org")
        );
        assert_eq!(message.body_html(0).unwrap().trim(), html);
    }
}
