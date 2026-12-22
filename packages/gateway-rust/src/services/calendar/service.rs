//! Calendar accounts, encrypted credentials, pending OAuth state and device snapshots.
//! SQLite and filesystem work runs on the bounded database worker.
use super::{
    Transport, field,
    google::GoogleCalendarClient,
    js_text,
    microsoft::{
        MicrosoftTokenGrant, authorize_microsoft, microsoft_email, microsoft_events,
        microsoft_tokens, teams_calendar_info,
    },
    oauth::{
        CalendarOAuthClient, CalendarOAuthCredentials, build_calendar_authorize_url,
        create_calendar_pkce, env_calendar_credentials,
    },
    truthy,
};
use crate::{
    db::{
        identifiers::uuidv7,
        worker::{DatabaseError, DatabaseWorker},
    },
    services::{
        provider_reset_windows::parse_iso,
        user_secrets::{SaveSecretParams, UserSecretService},
    },
    text::js_trim,
    time::{Clock, default_clock, iso},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{StreamExt, stream};
mod storage;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type CredentialSource = Arc<dyn Fn() -> Option<CalendarOAuthCredentials> + Send + Sync>;
const COLUMNS: &str = "id,user_id,provider,email,display_name,status,error,created_at,updated_at";
struct PendingConnect {
    user_id: Option<String>,
    verifier: String,
    redirect: String,
    created_at: i64,
}
struct PendingTeamsCalendar {
    user_id: String,
    credentials: CalendarOAuthCredentials,
    verifier: String,
    redirect: String,
    cancel: crate::execution::process_runner::ProcessCancellation,
    result_tx: Option<tokio::sync::oneshot::Sender<bool>>,
}
pub struct TeamsCalendarAuthorization {
    pub auth_url: String,
    pub state: String,
    pub result: tokio::sync::oneshot::Receiver<bool>,
}
pub struct CalendarService {
    db: DatabaseWorker,
    secrets: UserSecretService,
    http: Transport,
    clock: Clock,
    env: CredentialSource,
    pending: Mutex<HashMap<String, PendingConnect>>,
    teams_pending: Arc<Mutex<HashMap<String, PendingTeamsCalendar>>>,
    refreshes: storage::Refreshes,
}
fn fail(message: impl Into<String>) -> Error {
    std::io::Error::other(message.into()).into()
}
fn owner(user: Option<&str>) -> Option<&str> {
    user.filter(|u| !u.is_empty())
}
fn account_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let provider: String = r.get(2)?;
    let status: String = r.get(5)?;
    Ok(
        json!({"id":r.get::<_,String>(0)?,"userId":r.get::<_,Option<String>>(1)?,
        "provider":if provider=="android"{"android"}else if provider=="microsoft"{"microsoft"}else{"google"},"email":r.get::<_,String>(3)?,"displayName":r.get::<_,String>(4)?,
        "status":if status=="error"{"error"}else{"connected"},"error":r.get::<_,Option<String>>(6)?,
        "createdAt":r.get::<_,String>(7)?,"updatedAt":r.get::<_,String>(8)?}),
    )
}
fn get_account(db: &Connection, user: Option<&str>, id: &str) -> rusqlite::Result<Option<Value>> {
    db.query_row(
        &format!("SELECT {COLUMNS} FROM calendar_accounts WHERE id=? AND user_id IS ?"),
        params![id, owner(user)],
        account_row,
    )
    .optional()
}
fn find_account(
    db: &Connection,
    user: Option<&str>,
    provider: &str,
    email: &str,
) -> rusqlite::Result<Option<Value>> {
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM calendar_accounts WHERE user_id IS ? AND provider=? AND email=?"
        ),
        params![owner(user), provider, email],
        account_row,
    )
    .optional()
}
fn list_accounts(db: &Connection, user: Option<&str>) -> rusqlite::Result<Vec<Value>> {
    db.prepare(&format!(
        "SELECT {COLUMNS} FROM calendar_accounts WHERE user_id IS ? ORDER BY updated_at DESC"
    ))?
    .query_map([owner(user)], account_row)?
    .collect()
}
fn date(value: Option<&Value>, fallback: i64) -> Result<String, Error> {
    let ms = match value {
        None | Some(Value::Null) => fallback,
        Some(Value::String(s)) if s.is_empty() => fallback,
        Some(Value::String(s)) => parse_iso(s).ok_or_else(|| fail(format!("Invalid date: {s}")))?,
        Some(v) => return Err(fail(format!("Invalid date: {}", js_text(v)))),
    };
    iso(ms).map_err(fail)
}
fn snapshot(db: &Connection, id: &str) -> rusqlite::Result<Value> {
    let row = db
        .query_row(
            "SELECT calendars,events FROM device_calendar_snapshots WHERE account_id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let parsed=row.and_then(|(c,e)|Some(json!({"calendars":serde_json::from_str::<Value>(&c).ok()?,"events":serde_json::from_str::<Value>(&e).ok()?})));
    Ok(parsed.unwrap_or(json!({"calendars":[],"events":[]})))
}
impl CalendarService {
    pub fn new(db: DatabaseWorker, secrets: UserSecretService, http: Transport) -> Self {
        Self::with_options(
            db,
            secrets,
            http,
            default_clock(),
            Arc::new(env_calendar_credentials),
        )
    }
    pub fn with_options(
        db: DatabaseWorker,
        secrets: UserSecretService,
        http: Transport,
        clock: Clock,
        env: CredentialSource,
    ) -> Self {
        Self {
            db,
            secrets,
            http,
            clock,
            env,
            pending: Mutex::new(HashMap::new()),
            teams_pending: Arc::new(Mutex::new(HashMap::new())),
            refreshes: storage::Refreshes::default(),
        }
    }
    async fn microsoft_credentials(
        &self,
        user: Option<&str>,
    ) -> Result<Option<CalendarOAuthCredentials>, Error> {
        let secrets = self.secrets.clone();
        let user = user.map(String::from);
        let own = self
            .run(move |db| {
                let id = secrets.get_value(
                    db,
                    user.as_deref(),
                    "email-oauth-app",
                    "outlook-client-id",
                )?;
                let secret = secrets.get_value(
                    db,
                    user.as_deref(),
                    "email-oauth-app",
                    "outlook-client-secret",
                )?;
                Ok(id
                    .zip(secret)
                    .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                    .map(|(client_id, client_secret)| CalendarOAuthCredentials {
                        client_id,
                        client_secret,
                    }))
            })
            .await?;
        if own.is_some() {
            return Ok(own);
        }
        let read_env = |key: &str| {
            std::env::var(key)
                .ok()
                .map(|s| js_trim(&s).to_owned())
                .filter(|s| !s.is_empty())
        };
        Ok(read_env("OUTLOOK_OAUTH_CLIENT_ID")
            .zip(read_env("OUTLOOK_OAUTH_CLIENT_SECRET"))
            .map(|(client_id, client_secret)| CalendarOAuthCredentials {
                client_id,
                client_secret,
            }))
    }
    /// Starts a Teams calendar OAuth authorization flow (`teamsCalendarAuthorization` parity).
    pub async fn start_teams_calendar_authorization(
        &self,
        user_id: &str,
        redirect_uri: &str,
        cancel: crate::execution::process_runner::ProcessCancellation,
    ) -> Result<Option<TeamsCalendarAuthorization>, Error> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let Some(credentials) = self.microsoft_credentials(Some(user_id)).await? else {
            return Ok(None);
        };
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let mut entropy = [0u8; 24];
        getrandom::fill(&mut entropy).map_err(|e| fail(e.to_string()))?;
        let state = format!("teams-calendar.{}", URL_SAFE_NO_PAD.encode(entropy));
        let pkce = create_calendar_pkce().map_err(fail)?;
        let verifier = pkce["verifier"].as_str().unwrap_or("").to_owned();
        let challenge = pkce["challenge"].as_str().unwrap_or("").to_owned();
        let auth_url =
            authorize_microsoft(&credentials.client_id, redirect_uri, &state, &challenge);
        let (tx, callback) = tokio::sync::oneshot::channel();
        let (mut result, rx) = tokio::sync::oneshot::channel();
        {
            let mut pending = self.teams_pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.insert(
                state.clone(),
                PendingTeamsCalendar {
                    user_id: user_id.to_owned(),
                    credentials,
                    verifier,
                    redirect: redirect_uri.to_owned(),
                    cancel: cancel.clone(),
                    result_tx: Some(tx),
                },
            );
        }
        let map = self.teams_pending.clone();
        let state_for_cancel = state.clone();
        tokio::spawn(async move {
            // The reauth task owns the receiver. Aborting that task must also
            // invalidate its OAuth state, including during token exchange.
            tokio::select! {
                biased;
                _ = cancel.wait_cancelled() => {},
                _ = result.closed() => {},
                _ = tokio::time::sleep(std::time::Duration::from_secs(300)) => {},
                outcome = callback => {
                    let _ = result.send(outcome.unwrap_or(false));
                    return;
                }
            };
            cancel.cancel();
            map.lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&state_for_cancel);
            let _ = result.send(false);
        });
        Ok(Some(TeamsCalendarAuthorization {
            auth_url,
            state,
            result: rx,
        }))
    }
    /// Completes or rejects a pending Teams calendar OAuth authorization callback.
    pub async fn complete_teams_calendar_authorization(
        &self,
        state: &str,
        code: Option<&str>,
    ) -> bool {
        let pending = self
            .teams_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(state);
        let Some(mut entry) = pending else {
            return false;
        };
        let connected = async {
            let Some(code) = code.filter(|s| !s.is_empty()) else {
                return false;
            };
            if entry.cancel.is_cancelled() {
                return false;
            }
            let Ok(tokens) = microsoft_tokens(
                &self.http,
                &self.clock,
                &entry.credentials,
                MicrosoftTokenGrant::AuthorizationCode {
                    code,
                    redirect_uri: &entry.redirect,
                    code_verifier: &entry.verifier,
                },
            )
            .await
            else {
                return false;
            };
            let access = tokens["accessToken"].as_str().unwrap_or("");
            if entry.cancel.is_cancelled() {
                return false;
            }
            let Ok(email) = microsoft_email(&self.http, access).await else {
                return false;
            };
            if entry.cancel.is_cancelled() {
                return false;
            }
            self.save_connection(
                Some(entry.user_id.clone()),
                "microsoft",
                email,
                tokens,
                Some(entry.cancel.clone()),
            )
            .await
            .is_ok()
        };
        let connected = tokio::select! {
            biased;
            ()=entry.cancel.wait_cancelled()=>false,
            success=connected=>success,
        };
        if let Some(tx) = entry.result_tx.take() {
            let _ = tx.send(connected);
        }
        connected
    }
    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.db.run(operation).await.map_err(|e| match e {
            DatabaseError::Operation(e) => e,
            e => Box::new(e) as Error,
        })
    }
    pub async fn shutdown(&self) -> Result<(), DatabaseError> {
        self.db.shutdown().await
    }
    pub async fn resolve_credentials(
        &self,
        user: Option<&str>,
    ) -> Result<Option<CalendarOAuthCredentials>, Error> {
        let secrets = self.secrets.clone();
        let user = user.map(String::from);
        let own = self
            .run(move |db| {
                let id = secrets.get_value(
                    db,
                    user.as_deref(),
                    "calendar-oauth-app",
                    "google-client-id",
                )?;
                let secret = secrets.get_value(
                    db,
                    user.as_deref(),
                    "calendar-oauth-app",
                    "google-client-secret",
                )?;
                if let Some((id, secret)) = id
                    .zip(secret)
                    .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                {
                    return Ok(Some(CalendarOAuthCredentials {
                        client_id: id,
                        client_secret: secret,
                    }));
                }
                let id =
                    secrets.get_value(db, user.as_deref(), "email-oauth-app", "gmail-client-id")?;
                let secret = secrets.get_value(
                    db,
                    user.as_deref(),
                    "email-oauth-app",
                    "gmail-client-secret",
                )?;
                Ok(id
                    .zip(secret)
                    .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                    .map(|(client_id, client_secret)| CalendarOAuthCredentials {
                        client_id,
                        client_secret,
                    }))
            })
            .await?;
        Ok(own.or_else(|| (self.env)()))
    }
    pub async fn is_configured(&self, user: Option<&str>) -> Result<bool, Error> {
        Ok(self.resolve_credentials(user).await?.is_some())
    }
    pub async fn save_app_credentials(
        &self,
        user: Option<&str>,
        credentials: CalendarOAuthCredentials,
    ) -> Result<(), Error> {
        let user = user.map(String::from);
        let secrets = self.secrets.clone();
        self.run(move |db| {
            let tx = db.unchecked_transaction()?;
            for (key, label, value) in [
                (
                    "google-client-id",
                    "Google Calendar OAuth client id",
                    credentials.client_id,
                ),
                (
                    "google-client-secret",
                    "Google Calendar OAuth client secret",
                    credentials.client_secret,
                ),
            ] {
                secrets.save(
                    &tx,
                    SaveSecretParams {
                        user_id: user.clone(),
                        r#type: "calendar-oauth-app".into(),
                        key: key.into(),
                        label: label.into(),
                        value,
                    },
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }
    pub async fn start_connect(&self, user: Option<&str>, redirect: &str) -> Result<Value, Error> {
        let credentials=self.resolve_credentials(user).await?.ok_or_else(||fail("Google Calendar is not configured. Add OAuth credentials in Calendar settings or configure Gmail OAuth first."))?;
        let mut entropy = [0u8; 24];
        getrandom::fill(&mut entropy).map_err(|e| fail(e.to_string()))?;
        let state = URL_SAFE_NO_PAD.encode(entropy);
        let pkce = create_calendar_pkce().map_err(fail)?;
        let now = (self.clock)();
        {
            let mut pending = self.pending.lock().unwrap();
            pending.insert(
                state.clone(),
                PendingConnect {
                    user_id: user.map(String::from),
                    verifier: pkce["verifier"].as_str().unwrap().into(),
                    redirect: redirect.into(),
                    created_at: now,
                },
            );
            let cutoff = (self.clock)().saturating_sub(600000);
            pending.retain(|_, p| p.created_at >= cutoff);
        }
        Ok(
            json!({"redirectUri":redirect,"authUrl":build_calendar_authorize_url(&credentials,redirect,&state,pkce["challenge"].as_str().unwrap())}),
        )
    }
    pub(crate) fn cancel_connect(&self, state: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(state);
    }
    pub async fn complete_connect(&self, code: &str, state: &str) -> Result<Value, Error> {
        let pending =
            self.pending.lock().unwrap().remove(state).ok_or_else(|| {
                fail("OAuth state is invalid or expired. Please retry connecting.")
            })?;
        if pending.created_at < (self.clock)().saturating_sub(600000) {
            return Err(fail(
                "OAuth state is invalid or expired. Please retry connecting.",
            ));
        }
        let credentials = self
            .resolve_credentials(pending.user_id.as_deref())
            .await?
            .ok_or_else(|| fail("Google Calendar OAuth credentials are no longer configured."))?;
        let tokens = CalendarOAuthClient::with_clock(self.http.clone(), self.clock.clone())
            .exchange_code(&credentials, &pending.redirect, code, &pending.verifier)
            .await
            .map_err(fail)?;
        let email = GoogleCalendarClient::new(self.http.clone())
            .get_profile_email(tokens["accessToken"].as_str().unwrap_or(""))
            .await
            .map_err(fail)?;
        if !truthy(&email) {
            return Err(fail("Could not read the Google account email address."));
        }
        let email = email
            .as_str()
            .ok_or_else(|| fail("Invalid provider response shape"))?
            .to_string();
        self.save_connection(pending.user_id, "google", email, tokens, None)
            .await
    }
    pub async fn list_accounts(&self, user: Option<&str>) -> Result<Vec<Value>, Error> {
        let user = user.map(String::from);
        self.run(move |db| Ok(list_accounts(db, user.as_deref())?))
            .await
    }
    pub async fn get_account(&self, user: Option<&str>, id: &str) -> Result<Option<Value>, Error> {
        let user = user.map(String::from);
        let id = id.to_string();
        self.run(move |db| Ok(get_account(db, user.as_deref(), &id)?))
            .await
    }
    pub async fn resolve_account(
        &self,
        user: Option<&str>,
        id: Option<&str>,
    ) -> Result<Value, Error> {
        if let Some(id) = id.filter(|s| !s.is_empty()) {
            return self
                .get_account(user, id)
                .await?
                .ok_or_else(|| fail(format!("Calendar account {id} not found.")));
        }
        self.list_accounts(user)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| fail("No calendar account connected. Connect a calendar first."))
    }
    pub async fn sync_device_calendar(
        &self,
        user: Option<&str>,
        input: &Value,
    ) -> Result<Value, Error> {
        let user = user.map(String::from);
        let input = input.clone();
        let now = iso((self.clock)()).map_err(fail)?;
        self.run(move|db|{
            let tx = db.unchecked_transaction()?;
            let db = &tx;
            let device=input["deviceId"].as_str().ok_or_else(||fail("deviceId must be a string"))?;
            let email=format!("device:{device}");let existing=find_account(db,user.as_deref(),"android",&email)?;
            let id=existing.as_ref().and_then(|r|r["id"].as_str()).map(String::from).unwrap_or_else(||uuidv7().to_string());
            let created=existing.as_ref().and_then(|r|r["createdAt"].as_str()).unwrap_or(&now);
            let name=input["deviceName"].as_str().filter(|s|!s.is_empty()).unwrap_or("Android device");
            if existing.is_some(){
                db.execute("UPDATE calendar_accounts SET user_id=?,provider='android',email=?,display_name=?,status='connected',error=NULL,created_at=?,updated_at=? WHERE id=?",params![user,email,name,created,now,id])?;
            }else{db.execute("INSERT INTO calendar_accounts(id,user_id,provider,email,display_name,status,error,created_at,updated_at)VALUES(?,?,'android',?,?,'connected',NULL,?,?)",params![id,user,email,name,created,now])?;}
            let calendars=serde_json::to_string(&input["calendars"])?;let events=serde_json::to_string(&input["events"])?;
            db.execute("INSERT INTO device_calendar_snapshots(account_id,user_id,calendars,events,synced_at)VALUES(?,?,?,?,?) ON CONFLICT(account_id)DO UPDATE SET calendars=excluded.calendars,events=excluded.events,synced_at=excluded.synced_at",params![id,user,calendars,events,now])?;
            let account = json!({"id":id,"userId":user,"provider":"android","email":email,"displayName":name,"status":"connected","error":null,"createdAt":created,"updatedAt":now});
            tx.commit()?;
            Ok(account)
        }).await
    }
    pub async fn disconnect(&self, user: Option<&str>, id: &str) -> Result<bool, Error> {
        let user = user.map(String::from);
        let id = id.to_string();
        let secrets = self.secrets.clone();
        self.run(move |db| {
            let tx = db.unchecked_transaction()?;
            let db = &tx;
            if get_account(db, user.as_deref(), &id)?.is_none() {
                return Ok(false);
            }
            db.execute(
                "DELETE FROM device_calendar_snapshots WHERE account_id=?",
                [&id],
            )?;
            db.execute("DELETE FROM calendar_accounts WHERE id=?", [&id])?;
            if let Some(secret) = secrets
                .list(db, user.as_deref(), Some("calendar-account"))?
                .into_iter()
                .find(|s| s.key == id)
            {
                secrets.delete(db, &secret.id, user.as_deref())?;
            }
            tx.commit()?;
            Ok(true)
        })
        .await
    }
    async fn valid_access_token(&self, account: &Value) -> Result<String, Error> {
        let user = account["userId"].as_str().map(String::from);
        let id = account["id"]
            .as_str()
            .ok_or("Missing calendar account id")?
            .to_owned();
        let lock = self.refreshes.for_account(&id);
        let _guard = lock.lock().await;
        let secrets = self.secrets.clone();
        let tokens = self
            .run(move |db| {
                Ok(secrets
                    .get_value(db, user.as_deref(), "calendar-account", &id)?
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok()))
            })
            .await?
            .filter(truthy)
            .ok_or_else(|| {
                fail("No stored credentials for this calendar account. Reconnect it.")
            })?;
        let expires = tokens["expiresAt"]
            .as_f64()
            .or_else(|| tokens["expiresAt"].as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(f64::NAN);
        if expires - (self.clock)() as f64 > 60000.0 {
            return Ok(tokens["accessToken"].as_str().unwrap_or("").into());
        }
        let refresh = &tokens["refreshToken"];
        if !truthy(refresh) {
            return Err(fail("Calendar access expired. Reconnect the account."));
        }
        let refreshed = if account["provider"] == "microsoft" {
            let credentials = self
                .microsoft_credentials(account["userId"].as_str())
                .await?
                .ok_or_else(|| fail("Microsoft calendar OAuth credentials are not configured."))?;
            microsoft_tokens(
                &self.http,
                &self.clock,
                &credentials,
                MicrosoftTokenGrant::RefreshToken {
                    refresh_token: &js_text(refresh),
                },
            )
            .await
            .map_err(fail)?
        } else {
            let credentials = self
                .resolve_credentials(account["userId"].as_str())
                .await?
                .ok_or_else(|| fail("Google Calendar OAuth credentials are not configured."))?;
            CalendarOAuthClient::with_clock(self.http.clone(), self.clock.clone())
                .refresh_tokens(&credentials, &js_text(refresh))
                .await
                .map_err(fail)?
        };
        self.save_refresh(account, tokens, refreshed).await
    }
    pub async fn list_calendars(
        &self,
        user: Option<&str>,
        id: Option<&str>,
    ) -> Result<Value, Error> {
        let account = self.resolve_account(user, id).await?;
        let calendars = if account["provider"] == "android" {
            let id = account["id"].as_str().unwrap().to_string();
            self.run(move |db| Ok(snapshot(db, &id)?)).await?["calendars"].clone()
        } else if account["provider"] == "microsoft" {
            json!([teams_calendar_info()])
        } else {
            let token = self.valid_access_token(&account).await?;
            GoogleCalendarClient::new(self.http.clone())
                .list_calendars(&token)
                .await
                .map_err(fail)?
        };
        Ok(json!({"account":account,"calendars":calendars}))
    }
    pub async fn list_events(
        &self,
        user: Option<&str>,
        id: Option<&str>,
        options: &Value,
    ) -> Result<Value, Error> {
        let account = self.resolve_account(user, id).await?;
        let android = account["provider"] == "android";
        let token = if android {
            None
        } else {
            Some(self.valid_access_token(&account).await?)
        };
        let now = (self.clock)();
        let min = date(field(options, "timeMin"), now)?;
        let max = date(field(options, "timeMax"), now.saturating_add(604800000))?;
        if max <= min {
            return Err(fail("timeMax must be after timeMin."));
        }
        // Math.min/max preserve NaN; slice(0, NaN) returns no events.
        let limit = field(options, "limit")
            .filter(|v| !v.is_null())
            .map(|v| {
                let n = crate::execution::command_timeout::number(Some(v));
                let text = js_text(v);
                if n.is_infinite()
                    && !matches!(js_trim(&text), "Infinity" | "+Infinity" | "-Infinity")
                {
                    f64::NAN
                } else {
                    n
                }
            })
            .unwrap_or(50.0)
            .clamp(1.0, 250.0);
        let calendar_id = options["calendarId"].as_str().filter(|s| !s.is_empty());
        let mut events = if android {
            let id = account["id"].as_str().unwrap().to_string();
            let data = self.run(move |db| Ok(snapshot(db, &id)?)).await?;
            let query = options["query"]
                .as_str()
                .map(js_trim)
                .unwrap_or("")
                .to_lowercase();
            let events = data["events"]
                .as_array()
                .ok_or_else(|| fail("Invalid device snapshot shape"))?;
            events
                .iter()
                .filter(|e| calendar_id.is_none_or(|id| e["calendarId"] == id))
                .filter(|e| {
                    e["end"].as_str().is_some_and(|end| end >= min.as_str())
                        && e["start"]
                            .as_str()
                            .is_some_and(|start| start <= max.as_str())
                })
                .filter(|e| {
                    query.is_empty()
                        || format!(
                            "{} {} {}",
                            js_text(&e["title"]),
                            js_text(&e["description"]),
                            js_text(&e["location"])
                        )
                        .to_lowercase()
                        .contains(&query)
                })
                .cloned()
                .collect::<Vec<_>>()
        } else if account["provider"] == "microsoft" {
            if calendar_id.is_some_and(|id| id != "primary") {
                return Err(fail("Calendar not found."));
            }
            let token = token.unwrap();
            let max_items = if limit.is_nan() { 0 } else { limit as usize };
            microsoft_events(
                &self.http,
                &token,
                &min,
                &max,
                max_items,
                options["query"].as_str(),
            )
            .await
            .map_err(fail)?
        } else {
            let token = token.unwrap();
            let client = GoogleCalendarClient::new(self.http.clone());
            let calendars = client.list_calendars(&token).await.map_err(fail)?;
            let targets = calendars
                .as_array()
                .ok_or_else(|| fail("Invalid provider response shape"))?
                .iter()
                .filter(|c| {
                    if let Some(id) = calendar_id {
                        c["id"] == id
                    } else {
                        truthy(&c["selected"]) || truthy(&c["primary"])
                    }
                })
                .cloned()
                .collect::<Vec<_>>();
            if let Some(id) = calendar_id.filter(|_| targets.is_empty()) {
                return Err(fail(format!("Calendar {id} not found.")));
            }
            // Keep the provider's order for ties. Dropping this stream also
            // cancels all in-flight reads if the client leaves or a page fails.
            let mut options = options.clone();
            if !options.is_object() {
                options = json!({});
            }
            options["timeMin"] = json!(min);
            options["timeMax"] = json!(max);
            options["limit"] = if limit.is_nan() {
                json!("NaN")
            } else {
                json!(limit)
            };
            let mut pending = stream::iter(targets)
                .map(|calendar| {
                    let http = self.http.clone();
                    let token = token.clone();
                    let options = options.clone();
                    async move {
                        GoogleCalendarClient::new(http)
                            .list_events(&token, &calendar, &options)
                            .await
                    }
                })
                .buffered(4);
            let mut batches = Vec::new();
            while let Some(result) = pending.next().await {
                batches.push(result.map_err(fail)?);
            }
            batches
                .into_iter()
                .flat_map(|b| b.as_array().cloned().unwrap_or_default())
                .filter(|e| e["status"] != "cancelled")
                .collect()
        };
        events.sort_by(|a, b| {
            a["start"]
                .as_str()
                .unwrap_or("")
                .cmp(b["start"].as_str().unwrap_or(""))
        });
        events.truncate(limit as usize);
        Ok(json!({"account":account,"events":events}))
    }
}

#[cfg(test)]
mod teams_calendar_tests {
    use super::*;
    use crate::execution::process_runner::ProcessCancellation;
    use std::time::Duration;

    #[tokio::test]
    async fn microsoft_calendar_tools_project_the_account_and_enforce_owner_scope() {
        use crate::services::calendar::Response;
        use crate::services::users::UserService;
        use crate::tools::calendar::CalendarTools;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const NOW_MS: i64 = 1_767_225_600_000;
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let owner = users
            .create_user_with_hash("owner", "fixture")
            .unwrap()
            .id;
        let other = users
            .create_user_with_hash("other", "fixture")
            .unwrap()
            .id;
        let requests = Arc::new(AtomicUsize::new(0));
        let http: Transport = {
            let requests = requests.clone();
            Arc::new(move |request| {
                requests.fetch_add(1, Ordering::Relaxed);
                Box::pin(async move {
                    assert_eq!(request.method, "GET");
                    assert!(
                        request.url.starts_with("https://graph.microsoft.com/v1.0/me/calendarView?")
                    );
                    assert_eq!(request.headers["Authorization"], "Bearer fixture-token");
                    Ok(Response {
                        status: 200,
                        data: Ok(json!({"value": [{
                            "id": "meeting",
                            "subject": "Planning",
                            "start": {"dateTime": "2026-01-01T11:00:00"},
                            "end": {"dateTime": "2026-01-01T11:30:00"}
                        }]})),
                    })
                })
            })
        };
        let service = Arc::new(CalendarService::with_options(
            DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap(),
            UserSecretService::new("calendar-test-key"),
            http,
            Arc::new(|| NOW_MS),
            Arc::new(|| None),
        ));
        let account = service
            .save_connection(
                Some(owner.clone()),
                "microsoft",
                "owner@example.test".into(),
                json!({"accessToken": "fixture-token", "expiresAt": NOW_MS + 3_600_000}),
                None,
            )
            .await
            .unwrap();
        let public_account = json!({
            "id": account["id"],
            "email": "owner@example.test",
            "provider": "microsoft"
        });
        let input = json!({"accountId": account["id"], "calendarId": "primary", "limit": 1});
        let tools = CalendarTools::new(service.clone());

        let list = tools.execute("calendar_list", &input, Some(&owner)).await;
        assert_eq!(list["ok"], true);
        assert_eq!(list["data"]["account"], public_account);
        assert_eq!(list["data"]["calendars"][0]["id"], "primary");
        assert_eq!(requests.load(Ordering::Relaxed), 0);

        let events = tools.execute("calendar_events", &input, Some(&owner)).await;
        assert_eq!(events["ok"], true);
        assert_eq!(events["data"]["account"], public_account);
        assert_eq!(events["data"]["events"][0]["title"], "Planning");
        assert_eq!(requests.load(Ordering::Relaxed), 1);

        let mut foreign_input = input;
        foreign_input["userId"] = json!(owner);
        for tool in ["calendar_list", "calendar_events"] {
            let denied = tools.execute(tool, &foreign_input, Some(&other)).await;
            assert_eq!(denied["ok"], false);
            assert!(denied.get("data").is_none());
        }
        assert_eq!(requests.load(Ordering::Relaxed), 1);
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn teams_calendar_callback_is_single_use_and_reauth_drop_cleans_up() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let user = crate::services::users::UserService::new(&db)
            .create_user_with_hash("alice", "hash")
            .unwrap()
            .id;
        let secrets = UserSecretService::new("calendar-test-key");
        for key in ["outlook-client-id", "outlook-client-secret"] {
            secrets
                .save(
                    &db,
                    SaveSecretParams {
                        user_id: Some(user.clone()),
                        r#type: "email-oauth-app".into(),
                        key: key.into(),
                        label: key.into(),
                        value: key.into(),
                    },
                )
                .unwrap();
        }
        let service = CalendarService::new(
            DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap(),
            secrets,
            Arc::new(|request| {
                Box::pin(async move {
                    let data = if request.url.ends_with("/token") {
                        assert!(request.body.unwrap().contains("code_verifier="));
                        json!({"access_token":"access","refresh_token":"refresh"})
                    } else {
                        assert_eq!(request.headers["Authorization"], "Bearer access");
                        json!({"mail":"alice@example.test"})
                    };
                    Ok(crate::services::calendar::Response {
                        status: 200,
                        data: Ok(data),
                    })
                })
            }),
        );
        let start = |cancel| {
            service.start_teams_calendar_authorization(
                &user,
                "http://localhost/api/email/oauth/callback",
                cancel,
            )
        };
        let auth = start(ProcessCancellation::default())
            .await
            .unwrap()
            .unwrap();
        assert!(auth.auth_url.contains(&auth.state));
        assert!(
            service
                .complete_teams_calendar_authorization(&auth.state, Some("code"))
                .await
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(2), auth.result)
                .await
                .unwrap()
                .unwrap()
        );
        assert!(
            !service
                .complete_teams_calendar_authorization(&auth.state, Some("code"))
                .await
        );
        assert_eq!(
            service.list_accounts(Some(&user)).await.unwrap()[0]["email"],
            "alice@example.test"
        );
        assert!(
            service
                .list_accounts(Some("other"))
                .await
                .unwrap()
                .is_empty()
        );
        let cancel = ProcessCancellation::default();
        let abandoned = start(cancel.clone()).await.unwrap().unwrap();
        drop(abandoned.result);
        tokio::time::timeout(Duration::from_secs(2), cancel.wait_cancelled())
            .await
            .unwrap();
        assert!(service.teams_pending.lock().unwrap().is_empty());
        assert!(
            !service
                .complete_teams_calendar_authorization(&abandoned.state, Some("late"))
                .await
        );
        service.shutdown().await.unwrap();
    }
}
