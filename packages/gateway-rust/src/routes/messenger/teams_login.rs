//! User-owned Teams sign-in and the optional delegated Calendar permission.
//! The private viewer and the bridge host own their respective sign-ins.
//! The gateway never reads the browser's storage or network response bodies.
use super::{
    MessengerRoutes, NativeMessengerService, ProcessCancellation, TEAMS_REAUTH_CHANGED,
    TeamsReauthEntry, TeamsReauthState, now_iso, teams_host,
};
use crate::routes::browser_profiles::{
    BrowserProfileState,
    login::{LoginBrowser, MicrosoftPage},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(15 * 60);
const WAITING: &str = "Waiting for Microsoft Teams sign-in.";
const CLOSED: &str = "Teams sign-in closed.";
type Tenant = (String, String);

/// An explicit public origin takes precedence over the actual bound port.
/// Request headers cannot redirect a gateway-owned Microsoft sign-in.
pub(crate) fn callback(port: u16, public: Option<&str>) -> Option<String> {
    let Some(base) = public.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(format!("http://localhost:{port}/api/email/oauth/callback"));
    };
    let url = url::Url::parse(base).ok()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || !(url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
    {
        return None;
    }
    Some(format!(
        "{}/api/email/oauth/callback",
        url.as_str().trim_end_matches('/')
    ))
}

enum Completion {
    Command(String),
    Signal {
        path: PathBuf,
        baseline: Option<SystemTime>,
    },
    TokenFile {
        path: PathBuf,
        baseline: Option<SystemTime>,
    },
}

impl Completion {
    async fn configured(guest: bool) -> Option<Self> {
        // An operator-owned token file is the parity completion path: the
        // configured apply script, not an external command hook, consumes it.
        if teams_host::configured_for_apply()
            && let Some(path) =
                std::env::var_os("JAIT_TEAMS_REAUTH_TOKEN_FILE").filter(|p| !p.is_empty())
        {
            let path = PathBuf::from(path);
            let baseline = match tokio::fs::symlink_metadata(&path).await {
                Ok(m) if m.is_file() => Some(m.modified().ok()?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                _ => return None,
            };
            return Some(Self::TokenFile { path, baseline });
        }
        // A marker can confirm a home login but cannot attest a guest's
        // account and tenant. Only the bridge command can return both IDs.
        if !guest
            && let Some(path) =
                std::env::var_os("JAIT_TEAMS_REAUTH_SIGNAL_FILE").filter(|p| !p.is_empty())
        {
            let path = PathBuf::from(path);
            // Capture the baseline before acknowledging the start. Only a
            // fresh, regular marker can complete this particular login.
            let baseline = match tokio::fs::symlink_metadata(&path).await {
                Ok(m) if m.is_file() => Some(m.modified().ok()?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                _ => return None,
            };
            return Some(Self::Signal { path, baseline });
        }
        std::env::var("JAIT_TEAMS_REAUTH_CMD")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(Self::Command)
    }
}

async fn read_approved_token(path: &Path) -> Option<String> {
    const MAX_BYTES: u64 = 16 * 1024;
    let metadata = tokio::fs::symlink_metadata(path).await.ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let bytes = tokio::fs::read(path).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    let token = String::from_utf8(bytes).ok()?;
    let token = token.trim_end_matches(['\n', '\r']).to_owned();
    (!token.is_empty() && !token.chars().any(char::is_control)).then_some(token)
}

struct Login {
    id: Uuid,
    owner: String,
    service: Arc<NativeMessengerService>,
    profiles: Option<Arc<BrowserProfileState>>,
    tenant: Option<Tenant>,
    hint: Option<String>,
    cancel: ProcessCancellation,
}

fn error(message: &str, prior: Option<&TeamsReauthState>) -> TeamsReauthState {
    TeamsReauthState {
        phase: "error".into(),
        message: message.into(),
        live_view_url: None,
        calendar_connected: None,
        started_at: prior.and_then(|s| s.started_at.clone()),
        polls: prior.map_or(0, |s| s.polls),
    }
}

pub(super) async fn start(
    routes: &MessengerRoutes,
    owner: String,
    tenant: Option<Tenant>,
    hint: Option<String>,
) -> TeamsReauthState {
    let completion = Completion::configured(tenant.is_some()).await;
    let service = &routes.service;
    let mut runs = service.reauth.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = runs.get(&owner)
        && entry.state.running()
    {
        if entry.tenant == tenant {
            return entry.state.clone();
        }
        return error(
            "Another Teams sign-in is already in progress.",
            Some(&entry.state),
        );
    }
    let Some(completion) = completion else {
        return error("Teams sign-in requires a configured bridge host.", None);
    };
    if matches!(completion, Completion::Signal { .. })
        && runs.values().any(|entry| entry.state.running())
    {
        return error("The Teams sign-in host is busy.", None);
    }
    let id = Uuid::new_v4();
    let cancel = ProcessCancellation::default();
    let profiles = routes.sign_in.clone();
    let opening = profiles.is_some();
    let initial = TeamsReauthState {
        phase: if opening { "starting" } else { "waiting_login" }.into(),
        message: if opening {
            "Opening private Teams sign-in."
        } else {
            WAITING
        }
        .into(),
        live_view_url: None,
        started_at: Some(now_iso()),
        polls: 0,
        calendar_connected: None,
    };
    let run = Login {
        id,
        owner: owner.clone(),
        service: service.clone(),
        profiles,
        tenant: tenant.clone(),
        hint,
        cancel: cancel.clone(),
    };
    let calendar = routes.calendar.clone();
    let redirect = routes.calendar_callback.get().cloned();
    let task = tokio::spawn(async move {
        if !run.update(false, |_| {}) {
            return;
        }
        let result = tokio::time::timeout(WAIT, run.sign_in(completion)).await;
        let failure = match result {
            Ok(Ok(())) => None,
            Ok(Err(message)) => Some(message),
            Err(_) => Some("Teams sign-in timed out."),
        };
        if let Some(message) = failure {
            run.update(true, |state| *state = error(message, Some(state)));
            return;
        }
        if !run.update(false, |_| {}) {
            return;
        }
        run.service.refresh_bridge_status.notify_one();
        let mut message = "Teams is connected.";
        let mut connected = None;
        if run.tenant.is_none()
            && let Some(calendar) = calendar
        {
            let result = run.calendar(&calendar, redirect.as_deref()).await;
            connected = Some(matches!(result, Ok(true)));
            message = match result {
                Ok(true) => "Teams and Calendar are connected.",
                Ok(false) => "Teams is connected. Calendar access was not granted.",
                Err(reason) => reason,
            };
        }
        run.update(true, |state| {
            state.phase = "done".into();
            state.calendar_connected = connected;
            state.message = message.into();
            state.live_view_url = None;
        });
    });
    runs.insert(
        owner.clone(),
        TeamsReauthEntry {
            id,
            tenant,
            cancel,
            state: initial.clone(),
            task: Some(task),
        },
    );
    drop(runs);
    service.notify_owner(&owner, TEAMS_REAUTH_CHANGED);
    initial
}

impl Login {
    fn update(&self, notify: bool, change: impl FnOnce(&mut TeamsReauthState)) -> bool {
        let mut runs = self
            .service
            .reauth
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(entry) = runs.get_mut(&self.owner).filter(|e| e.id == self.id) else {
            return false;
        };
        change(&mut entry.state);
        drop(runs);
        if notify {
            self.service.notify_owner(&self.owner, TEAMS_REAUTH_CHANGED)
        }
        true
    }

    async fn sign_in(&self, completion: Completion) -> Result<(), &'static str> {
        let browser = if let Some(profiles) = &self.profiles {
            let page =
                MicrosoftPage::teams(self.tenant.as_ref().map(|(_, tenant)| tenant.as_str()));
            let browser = profiles.open_login(&self.owner, page).await.map_err(|_| {
                "Could not open a private Teams browser. Close any active profile setup and try again."
            })?;
            if !self.update(true, |state| {
                state.phase = "waiting_login".into();
                state.message = WAITING.into();
                state.live_view_url = Some(browser.viewer());
            }) {
                return Err(CLOSED);
            }
            Some(browser)
        } else {
            None
        };
        let result = self.wait_for_host(&completion, browser.as_ref()).await;
        if let Some(browser) = browser {
            // Retire the login viewer before teardown can release its port.
            // Passkey requests must also stop matching this sign-in now.
            if !self.update(true, |state| {
                state.phase = "applying".into();
                state.message = "Closing the private Teams browser.".into();
                state.live_view_url = None;
            }) {
                return Err(CLOSED);
            }
            browser
                .close()
                .await
                .map_err(|_| "Could not close the private Teams browser.")?;
        }
        result
    }

    async fn wait_for_host(
        &self,
        completion: &Completion,
        browser: Option<&LoginBrowser>,
    ) -> Result<(), &'static str> {
        let poll_ms = std::env::var("JAIT_TEAMS_REAUTH_POLL_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|ms| *ms >= 20)
            .unwrap_or(2500);
        let mut tick = tokio::time::interval(Duration::from_millis(poll_ms.min(10_000)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        let host = async {
            match completion {
                Completion::Command(command) => {
                    teams_host::reauth(command, self.tenant.as_ref(), self.hint.as_deref(), WAIT)
                        .await
                }
                Completion::Signal { .. } | Completion::TokenFile { .. } => {
                    std::future::pending().await
                }
            }
        };
        tokio::pin!(host);
        loop {
            tokio::select! {
                biased;
                ()=self.cancel.wait_cancelled()=>return Err(CLOSED),
                result=&mut host=>return result,
                _=tick.tick()=>{}
            }
            if browser.is_some_and(|b| !b.active())
                || !self.update(false, |state| state.polls = state.polls.saturating_add(1))
            {
                return Err(CLOSED);
            }
            if let Completion::Signal { path, baseline } = completion
                && let Ok(metadata) = tokio::fs::symlink_metadata(path).await
                && metadata.is_file()
                && let Ok(stamp) = metadata.modified()
                && Some(stamp) != *baseline
            {
                return Ok(());
            }

            if let Completion::TokenFile { path, baseline } = completion
                && let Ok(metadata) = tokio::fs::symlink_metadata(path).await
                && metadata.is_file()
                && let Ok(stamp) = metadata.modified()
                && Some(stamp) != *baseline
            {
                let Some(token) = read_approved_token(path).await else {
                    continue;
                };
                if !self.update(true, |state| {
                    state.phase = "applying".into();
                    state.message = "Token recognized – applying to the Teams bridge…".into();
                    state.live_view_url = None;
                }) {
                    return Err(CLOSED);
                }
                return teams_host::apply(&token, self.tenant.as_ref()).await;
            }
        }
    }

    async fn calendar(
        &self,
        calendar: &crate::services::calendar::CalendarService,
        redirect: Option<&str>,
    ) -> Result<bool, &'static str> {
        const FAILED: &str = "Teams is connected. Calendar setup failed. Sign in again to retry.";
        let Some(redirect) = redirect else {
            return Err(FAILED);
        };
        let Some(connection) = calendar
            .start_teams_calendar_authorization(&self.owner, redirect, self.cancel.clone())
            .await
            .map_err(|_| FAILED)?
        else {
            return Err(
                "Teams is connected. Configure Outlook OAuth in Email settings to connect Calendar.",
            );
        };
        let Some(profiles) = &self.profiles else {
            return Err("Teams is connected. Calendar access needs a private browser.");
        };
        let mut url = url::Url::parse(&connection.auth_url).map_err(|_| FAILED)?;
        if let Some(email) = &self.hint {
            url.query_pairs_mut().append_pair("login_hint", email);
        }
        let page = MicrosoftPage::calendar(url.as_str()).map_err(|_| FAILED)?;
        let browser = profiles
            .open_login(&self.owner, page)
            .await
            .map_err(|_| FAILED)?;
        if !self.update(true, |state| {
            state.phase = "calendar".into();
            state.message = "Allow read-only calendar access in Microsoft.".into();
            state.live_view_url = Some(browser.viewer());
        }) {
            return Err(CLOSED);
        }
        let result = connection.result.await.unwrap_or(false);
        browser.close().await.map_err(|_| FAILED)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_callback_uses_the_bound_port_or_a_trusted_public_origin() {
        assert_eq!(
            callback(6754, None).as_deref(),
            Some("http://localhost:6754/api/email/oauth/callback")
        );
        assert_eq!(
            callback(6754, Some("https://gateway.example.test/jait/")).as_deref(),
            Some("https://gateway.example.test/jait/api/email/oauth/callback")
        );
        for url in [
            "http://outside.test",
            "https://u@outside.test",
            "https://outside.test/#fragment",
            "file:///test",
            "https://outside.test?host=other",
        ] {
            assert!(callback(6754, Some(url)).is_none())
        }
    }

    #[tokio::test]
    async fn token_file_accepts_only_plain_single_line_tokens() {
        let dir = std::env::temp_dir().join(format!("jait-teams-token-{}", std::process::id()));
        let _ = tokio::fs::create_dir_all(&dir).await;
        let path = dir.join("token.txt");
        tokio::fs::write(&path, b"token-123\n").await.unwrap();
        assert_eq!(
            read_approved_token(&path).await.as_deref(),
            Some("token-123")
        );
        tokio::fs::write(&path, b"first\nsecond\n").await.unwrap();
        assert_eq!(read_approved_token(&path).await, None);
        tokio::fs::write(&path, vec![b'x'; 17 * 1024])
            .await
            .unwrap();
        assert_eq!(read_approved_token(&path).await, None);
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
