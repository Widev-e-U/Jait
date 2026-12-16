//! Calendar rows and their encrypted credentials change together on the DB
//! worker. A slow token refresh cannot recreate a disconnected account.
use super::{
    CalendarService, Connection, Error, SaveSecretParams, UserSecretService, Value, fail,
    find_account, get_account, iso, params, uuidv7,
};
#[cfg(test)]
mod tests;
use crate::execution::process_runner::ProcessCancellation;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Default)]
pub(super) struct Refreshes(Mutex<HashMap<String, Weak<AsyncMutex<()>>>>);

impl Refreshes {
    pub(super) fn for_account(&self, id: &str) -> Arc<AsyncMutex<()>> {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lock) = active.get(id).and_then(Weak::upgrade) {
            return lock;
        }
        active.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(AsyncMutex::new(()));
        active.insert(id.to_owned(), Arc::downgrade(&lock));
        lock
    }
}

fn save(
    db: &Connection,
    secrets: &UserSecretService,
    user: Option<String>,
    id: &str,
    tokens: &Value,
) -> Result<(), Error> {
    if tokens["accessToken"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(fail(
            "Calendar authorization did not return an access token.",
        ));
    }
    secrets.save(
        db,
        SaveSecretParams {
            user_id: user,
            r#type: "calendar-account".into(),
            key: id.to_owned(),
            label: format!("Calendar tokens ({id})"),
            value: serde_json::to_string(tokens)?,
        },
    )?;
    Ok(())
}

impl CalendarService {
    pub(super) async fn save_connection(
        &self,
        user: Option<String>,
        provider: &'static str,
        email: String,
        tokens: Value,
        cancel: Option<ProcessCancellation>,
    ) -> Result<Value, Error> {
        let now = iso((self.clock)()).map_err(fail)?;
        let secrets = self.secrets.clone();
        self.run(move|db|{
            let active=||{
                if cancel.as_ref().is_some_and(ProcessCancellation::is_cancelled){
                    Err(fail("Calendar authorization was cancelled."))
                }else{Ok(())}
            };
            active()?;
            let tx=db.unchecked_transaction()?;
            let id=if let Some(row)=find_account(&tx,user.as_deref(),provider,&email)?{
                let id=row["id"].as_str().ok_or("Missing calendar account id")?.to_owned();
                tx.execute(
                    "UPDATE calendar_accounts SET status='connected',error=NULL,updated_at=? WHERE id=?",
                    params![now,id],
                )?;
                id
            }else{
                let id=uuidv7().to_string();
                tx.execute(
                    "INSERT INTO calendar_accounts(id,user_id,provider,email,display_name,status,error,created_at,updated_at)
                    VALUES(?,?,?,?,?,'connected',NULL,?,?)",
                    params![id,user,provider,email,email,now,now],
                )?;
                id
            };
            let account=get_account(&tx,user.as_deref(),&id)?.ok_or("Calendar account disappeared.")?;
            save(&tx,&secrets,user,&id,&tokens)?;
            active()?;
            tx.commit()?;
            Ok(account)
        }).await
    }

    pub(super) async fn save_refresh(
        &self,
        account: &Value,
        previous: Value,
        tokens: Value,
    ) -> Result<String, Error> {
        let account = account.clone();
        let secrets = self.secrets.clone();
        self.run(move |db| {
            let tx = db.unchecked_transaction()?;
            let user = account["userId"].as_str();
            let id = account["id"]
                .as_str()
                .ok_or("Missing calendar account id")?;
            if get_account(&tx, user, id)?.as_ref() != Some(&account)
                || secrets
                    .get_value(&tx, user, "calendar-account", id)?
                    .and_then(|v| serde_json::from_str::<Value>(&v).ok())
                    != Some(previous)
            {
                return Err(fail(
                    "Calendar account changed during refresh. Reload the calendar.",
                ));
            }
            save(&tx, &secrets, user.map(str::to_owned), id, &tokens)?;
            tx.commit()?;
            Ok(tokens["accessToken"]
                .as_str()
                .unwrap_or_default()
                .to_owned())
        })
        .await
    }
}
