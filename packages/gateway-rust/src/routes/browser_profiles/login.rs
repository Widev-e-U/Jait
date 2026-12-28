//! User-controlled Microsoft sign-in is separate from preview and agent
//! browser sessions. The operator can interact only via the owner-bound viewer.
use super::{ActiveSetupSession, BrowserProfileState, ProfileError, Uuid};
use std::sync::Arc;

pub(crate) struct MicrosoftPage {
    pub(crate) url: String,
    pub(crate) mode: &'static str,
}

impl MicrosoftPage {
    pub(crate) fn teams(tenant: Option<&str>) -> Self {
        let mut url = url::Url::parse("https://teams.microsoft.com/").unwrap();
        if let Some(id) = tenant {
            url.set_path("/v2/");
            url.query_pairs_mut().append_pair("tenantId", id);
        }
        Self {
            url: url.into(),
            mode: "teams",
        }
    }

    pub(crate) fn calendar(raw: &str) -> Result<Self, &'static str> {
        const ERROR: &str = "Invalid Microsoft calendar sign-in URL.";
        let url = url::Url::parse(raw).map_err(|_| ERROR)?;
        if !raw.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?")
            || url.as_str() != raw
            || raw.len() > 16 * 1024
            || url.fragment().is_some()
            || raw.contains(['"', '\\'])
            || raw.chars().any(char::is_control)
            // Generated states are `teams-calendar.` + base64url of 24
            // random bytes (32 chars) on both sides (TS
            // `calendar/service.ts:58`, Rust `services/calendar`):
            // anything else is not a page this gateway generated.
            || !url.query_pairs().any(|(k, v)| {
                k == "state"
                    && v.strip_prefix("teams-calendar.")
                        .is_some_and(|suffix| {
                            suffix.len() == 32
                                && suffix
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                        })
            })
        {
            return Err(ERROR);
        }
        Ok(Self {
            url: raw.to_owned(),
            mode: "teams-calendar",
        })
    }
}

pub(crate) struct LoginBrowser {
    state: Arc<BrowserProfileState>,
    owner: String,
    session: Option<Arc<ActiveSetupSession>>,
}

impl LoginBrowser {
    pub(crate) fn viewer(&self) -> String {
        let port = self.session.as_ref().expect("open login").port;
        format!("/noVNC/vnc_lite.html?path=api/live-view/{port}/websockify")
    }
    pub(crate) fn active(&self) -> bool {
        self.session.as_ref().is_some_and(|session| {
            self.state
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&self.owner)
                .is_some_and(|current| Arc::ptr_eq(current, session))
        })
    }

    pub(crate) async fn close(mut self) -> Result<(), String> {
        if let Some(session) = self.session.take() {
            self.state.close_active(self.owner.clone(), session).await?;
        }
        Ok(())
    }
}
impl Drop for LoginBrowser {
    fn drop(&mut self) {
        if let Some(session) = self.session.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            let state = self.state.clone();
            let owner = self.owner.clone();
            rt.spawn(async move {
                let _ = state.close_active(owner, session).await;
            });
        }
    }
}

impl BrowserProfileState {
    pub(crate) async fn open_login(
        self: &Arc<Self>,
        owner: &str,
        page: MicrosoftPage,
    ) -> Result<LoginBrowser, ProfileError> {
        let state = self.clone();
        let owner = owner.to_owned();
        // Keep ownership during launch. If the caller is cancelled, dropping
        // the completed handle closes just this session, never its successor.
        tokio::spawn(async move {
            let closed = state.closed.read().await;
            if *closed {
                return Err(ProfileError::Io("Browser host is closing.".into()));
            }
            let session = state
                .start_session(&owner, Uuid::new_v4().to_string(), false, Some(page))
                .await?;
            drop(closed);
            Ok(LoginBrowser {
                state,
                owner,
                session: Some(session),
            })
        })
        .await
        .map_err(|_| ProfileError::Io("Login launch interrupted.".into()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_generated_microsoft_page_can_open_for_calendar() {
        let good = format!(
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar.{}",
            "A".repeat(32)
        );
        assert!(MicrosoftPage::calendar(&good).is_ok());
        for bad in [
            good.replace("https:", "http:"),
            good.replace(".com/", ".com.example/"),
            good.replace("teams-calendar.", "x"),
            format!("{good}#fragment"),
            format!("{good}\""),
            format!("{good}\n"),
            // Only the generated shape admits: 32 base64url chars.
            format!(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar.example"
            ),
            format!(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar."
            ),
            format!(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar.{}",
                "A".repeat(31)
            ),
            format!(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar.{}",
                "A".repeat(33)
            ),
            format!(
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?state=teams-calendar.{}%2E",
                "A".repeat(31)
            ),
        ] {
            assert!(MicrosoftPage::calendar(&bad).is_err())
        }
        assert_eq!(
            MicrosoftPage::teams(Some("x&y")).url,
            "https://teams.microsoft.com/v2/?tenantId=x%26y"
        );
    }
}
