//! Outlook operations share the mailbox token refresh, effect admission,
//! per-owner checks and inbox cache with the normal mail routes.
use super::{EmailAccount, EmailProvider, EmailService, Error, fail};
use serde_json::{Value, json};

struct Invalidate<'a>(&'a EmailService, &'a str);
impl Drop for Invalidate<'_> {
    fn drop(&mut self) {
        self.0.invalidate_inbox(self.1);
    }
}

impl EmailService {
    pub(crate) fn draft_patch_with_signature(
        account: &EmailAccount,
        patch: &Value,
    ) -> Result<Value, Error> {
        let body = patch["body"]
            .as_str()
            .ok_or_else(|| fail("Include a body when requesting the saved signature."))?;
        let html = patch["html"] == true;
        let suffix = Self::signature_suffix(account, html)
            .ok_or_else(|| fail("This mailbox has no enabled Jait signature."))?;
        let insertion = if html {
            body.to_ascii_lowercase()
                .rfind("</body>")
                .unwrap_or(body.len())
        } else {
            body.len()
        };
        let (before, after) = body.split_at(insertion);
        let mut prepared = patch.clone();
        prepared["body"] = json!(format!("{before}{suffix}{after}"));
        Ok(prepared)
    }

    pub(crate) async fn review_draft(
        &self,
        owner: &str,
        account: &EmailAccount,
        id: &str,
    ) -> Result<Value, Error> {
        if account.provider != EmailProvider::Outlook {
            return Err(fail("This operation requires a connected Outlook account."));
        }
        let target = self
            .write_target(Some(owner), Some(&account.id), Some(account))
            .await?;
        Ok(self.outlook.draft_review(&target.token, id).await?)
    }
    pub(crate) async fn mail_operation(
        &self,
        owner: &str,
        name: &str,
        args: &Value,
        approved: Option<&EmailAccount>,
        reviewed_draft: Option<super::super::outlook::DraftApproval<'_>>,
    ) -> Result<Value, Error> {
        let id = args["accountId"].as_str();
        let account = self.resolve_account(Some(owner), id).await?;
        if approved.is_some_and(|expected| expected != &account) {
            return Err(fail(
                "The mailbox changed during approval. Review the current account and try again.",
            ));
        }
        if account.provider != EmailProvider::Outlook {
            if name != "email_folders" {
                return Err(fail("This operation requires a connected Outlook account."));
            }
            if args.get("cursor").is_some() || args.get("parentFolderId").is_some() {
                return Err(fail(
                    "Folder hierarchy and pagination are available for Outlook accounts.",
                ));
            }
            let target = self
                .write_target(Some(owner), Some(&account.id), Some(&account))
                .await?;
            let folders = target.client.list_folders(&target.token).await?;
            return Ok(json!({"accountId":account.id,"folders":folders}));
        }
        let prepared;
        let args = if name == "email_draft_update" && args["patch"]["includeSignature"] == true {
            let mut update = args.clone();
            update["patch"] = Self::draft_patch_with_signature(&account, &args["patch"])?;
            prepared = update;
            &prepared
        } else {
            args
        };
        let target = self
            .write_target(Some(owner), Some(&account.id), Some(&account))
            .await?;
        let _invalidate = approved.map(|_| Invalidate(self, &account.id));
        let result = self
            .outlook
            .operation(&target.token, name, args, reviewed_draft)
            .await;
        let mut data = match result {
            Err(e) if name.starts_with("email_rule") && e == "Microsoft Graph error: HTTP 403" => {
                return Err(fail(
                    "Microsoft Graph denied access to Outlook inbox rules. Reconnect Outlook from the Email page and grant MailboxSettings.ReadWrite. Your organization may require administrator consent.",
                ));
            }
            other => other?,
        };
        data["accountId"] = json!(account.id);
        Ok(data)
    }
}

mod files {
    use super::super::MailboxWrite;
    use super::{EmailProvider, EmailService, Error, Invalidate, Value, fail};
    use crate::services::email::outlook::attachments::Transfers;

    impl EmailService {
        pub(crate) fn with_attachment_transport(
            mut self,
            base: Option<&str>,
        ) -> Result<Self, String> {
            self.attachments = Some(Transfers::new(base)?);
            Ok(self)
        }
    }

    impl MailboxWrite<'_> {
        fn transfers(&self) -> Result<&Transfers, Error> {
            if self.account.provider != EmailProvider::Outlook {
                return Err(fail("This operation requires a connected Outlook account."));
            }
            self.service
                .attachments
                .as_ref()
                .ok_or_else(|| fail("Outlook file transfers are unavailable."))
        }

        pub(crate) async fn download_attachment(
            self,
            id: &str,
            attachment_id: &str,
        ) -> Result<(Value, Vec<u8>), Error> {
            Ok(self
                .transfers()?
                .download(&self.service.outlook, &self.token, id, attachment_id)
                .await?)
        }

        pub(crate) async fn add_attachment(
            self,
            id: &str,
            name: &str,
            bytes: Vec<u8>,
        ) -> Result<Value, Error> {
            let _invalidate = Invalidate(self.service, &self.account.id);
            Ok(self
                .transfers()?
                .upload(&self.service.outlook, &self.token, id, name, bytes)
                .await?)
        }
    }
}
