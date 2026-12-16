//! Outlook file transfers. Only Graph receives the mailbox token. An upload
//! session is itself a credential and must never enter tool output or logs.
use super::{
    OutlookClient,
    operations::{attachment, message, segment},
    transport,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, StatusCode, Url, header};
use serde_json::{Value, json};
use std::{sync::LazyLock, time::Duration};

pub(crate) const MAX_BYTES: usize = 25 * 1024 * 1024;
const SIMPLE_LIMIT: usize = 3_000_000;
const CHUNK: usize = 2 * 1024 * 1024;
const ENDPOINT_ERROR: &str = "Outlook returned an unexpected upload endpoint.";
const UPLOAD_ERROR: &str =
    "Outlook did not confirm the attachment upload. Check the draft's attachments before retrying.";

pub(in crate::services::email) struct Transfers {
    client: Client,
    loopback: Option<String>,
}

fn upload_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| ENDPOINT_ERROR)?;
    if raw.len() > 16_384
        || !raw.starts_with("https://outlook.office.com/api/v2.0/")
        || url.scheme() != "https"
        || url.host_str() != Some("outlook.office.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/api/v2.0/")
        || !url.path().contains("/AttachmentSessions(")
        || raw.chars().any(|c| c.is_control() || c == '\\')
    {
        return Err(ENDPOINT_ERROR.into());
    }
    Ok(url)
}

fn result(name: &str, size: usize, location: Option<&str>) -> Value {
    static ID: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)/Attachments\('((?:[a-z0-9_+=/-]|%2[bf]|%3d)+)'\)/?$")
            .expect("attachment location")
    });
    let mut data = json!({"name":name,"size":size,"kind":"fileAttachment"});
    if let Some(id) = location.and_then(|v| ID.captures(v)).and_then(|c| c.get(1)) {
        data["id"] = json!(percent_encoding::percent_decode_str(id.as_str()).decode_utf8_lossy());
    }
    data
}

impl Transfers {
    pub(in crate::services::email) fn new(base: Option<&str>) -> Result<Self, String> {
        Ok(Self {
            client: crate::services::provider_http::client()?,
            loopback: base.map(transport::loopback_base).transpose()?,
        })
    }

    fn destination(&self, url: Url) -> Result<Url, String> {
        let Some(base) = &self.loopback else {
            return Ok(url);
        };
        let host = url.host_str().ok_or(ENDPOINT_ERROR)?;
        let mut target =
            Url::parse(&format!("{base}/{host}{}", url.path())).map_err(|_| ENDPOINT_ERROR)?;
        target.set_query(url.query());
        Ok(target)
    }

    pub(in crate::services::email) async fn download(
        &self,
        mail: &OutlookClient,
        token: &str,
        id: &str,
        attachment_id: &str,
    ) -> Result<(Value, Vec<u8>), String> {
        let path = format!("{}/attachments/{}", message(id)?, segment(attachment_id)?);
        let raw = mail
            .request(
                token,
                &format!("{path}?$select=id,name,size,contentType,isInline"),
                "GET",
                None,
            )
            .await?;
        let info = attachment(&raw)?;
        if info["id"] != attachment_id {
            return Err("Outlook returned a different attachment.".into());
        }
        if info["kind"] == "referenceAttachment" {
            return Err("Open the linked cloud file in Outlook.".into());
        }
        if info["size"]
            .as_u64()
            .is_some_and(|size| size > MAX_BYTES as u64)
        {
            return Err("Outlook attachment exceeds the 25 MiB download limit.".into());
        }
        let url = Url::parse(&format!("https://graph.microsoft.com/v1.0{path}/$value"))
            .map_err(|_| "Invalid Outlook attachment path.")?;
        let response = self
            .client
            .get(self.destination(url)?)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| "Outlook attachment request failed.")?;
        if response.status() != StatusCode::OK {
            return Err("Could not download the Outlook attachment.".into());
        }
        let bytes = transport::bounded(response, MAX_BYTES).await?;
        Ok((info, bytes))
    }

    pub(in crate::services::email) async fn upload(
        &self,
        mail: &OutlookClient,
        token: &str,
        id: &str,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<Value, String> {
        if bytes.len() > MAX_BYTES
            || name.is_empty()
            || name.contains(['/', '\\'])
            || name.chars().any(char::is_control)
        {
            return Err("Choose a project file up to 25 MiB.".into());
        }
        mail.assert_draft(token, id).await?;
        let path = format!("{}/attachments", message(id)?);
        if bytes.len() < SIMPLE_LIMIT {
            let payload = json!({"@odata.type":"#microsoft.graph.fileAttachment","name":name,"contentBytes":STANDARD.encode(bytes)});
            return attachment(&mail.request(token, &path, "POST", Some(payload)).await?);
        }
        let payload =
            json!({"AttachmentItem":{"attachmentType":"file","name":name,"size":bytes.len()}});
        let response = mail
            .request(
                token,
                &format!("{path}/createUploadSession"),
                "POST",
                Some(payload),
            )
            .await?;
        let url = self.destination(upload_url(
            response["uploadUrl"].as_str().ok_or(ENDPOINT_ERROR)?,
        )?)?;
        let attempt = self.put_ranges(&url, name, bytes.into()).await;
        if attempt.is_err() {
            // Best effort only. Propagate no errors containing the session URL.
            let _ = self
                .client
                .delete(url)
                .timeout(Duration::from_secs(5))
                .send()
                .await;
        }
        attempt.map_err(|_| UPLOAD_ERROR.to_owned())
    }

    async fn put_ranges(
        &self,
        url: &Url,
        name: &str,
        bytes: axum::body::Bytes,
    ) -> Result<Value, ()> {
        let total = bytes.len();
        for start in (0..total).step_by(CHUNK) {
            let end = (start + CHUNK).min(total);
            let response = self
                .client
                .put(url.clone())
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{}/{total}", end - 1),
                )
                .header(header::CONTENT_LENGTH, end - start)
                .body(bytes.slice(start..end))
                .send()
                .await
                .map_err(|_| ())?;
            if end == total && response.status() == StatusCode::CREATED {
                return Ok(result(
                    name,
                    total,
                    response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|v| v.to_str().ok()),
                ));
            }
            if end == total || response.status() != StatusCode::OK {
                return Err(());
            }
            let progress = transport::bounded(response, 64 * 1024)
                .await
                .map_err(|_| ())?;
            let data: Value = serde_json::from_slice(&progress).map_err(|_| ())?;
            let expected = end.to_string();
            if data["nextExpectedRanges"][0].as_str() != Some(expected.as_str()) {
                return Err(());
            }
        }
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_authority_is_exact_and_errors_do_not_disclose_the_url() {
        let base = "https://outlook.office.com/api/v2.0/me/AttachmentSessions('id')";
        assert!(upload_url(&format!("{base}?token=private")).is_ok());
        for raw in [
            base.replace("https:", "http:"),
            base.replace("office.com", "office.com.example.org"),
            base.replace("office.com", "office.com:123"),
            base.replace("outlook.", "login@outlook."),
            base.replace("v2.0/", "v2.0/%2e%2e/"),
            base.replace("AttachmentSessions", "Other"),
            format!("{base}#fragment"),
        ] {
            assert_eq!(
                upload_url(&format!("{raw}?token=private")).unwrap_err(),
                ENDPOINT_ERROR
            );
        }
    }

    #[test]
    fn only_a_confirmed_attachment_id_is_exposed() {
        assert_eq!(
            result(
                "test",
                8,
                Some("https://example.test/Attachments('a%2B%2fc%3d')/")
            )["id"],
            "a+/c="
        );
        for location in [
            None,
            Some("/Attachments('a')?token=private"),
            Some("/Attachments('a%00')"),
        ] {
            assert!(result("test", 8, location).get("id").is_none());
        }
    }
}
