//! Check links when persisting a reminder. A sidebar listing can include a
//! shared project, but only its owner may attach it through this API.
use super::{ReminderRoutes, auth, extra, missing, truthy};
use crate::services::{
    projects::ProjectService,
    reminders::{CreateReminderParams, ReminderRow, ReminderService, UpdateReminderParams},
    sessions::SessionService,
    users::Patch,
};
use axum::response::Response;
use serde_json::json;

pub(super) enum Write {
    Create(CreateReminderParams),
    Update(String, UpdateReminderParams),
}

fn supplied(field: &Patch<Option<String>>) -> Option<&str> {
    match field {
        Patch::Set(value) => value.as_deref(),
        Patch::Missing => None,
    }
}

impl Write {
    fn targets(&self) -> (Option<&str>, Option<&str>) {
        match self {
            Self::Create(p) => (p.project_id.as_deref(), p.session_id.as_deref()),
            Self::Update(_, p) => (supplied(&p.project_id), supplied(&p.session_id)),
        }
    }
}

pub(super) async fn persist(
    routes: &ReminderRoutes,
    owner: String,
    write: Write,
) -> Result<ReminderRow, Box<Response>> {
    if owner.is_empty() {
        return Err(Box::new(missing("Reminder")));
    }
    let (project, session) = write.targets();
    // External services own their own data. Never hold a SQLite transaction
    // while awaiting one. Preserve project-before-session lookup order.
    if let Some(id) = project {
        if let Some(port) = &routes.projects {
            if !truthy(&extra(port, "getById", vec![json!(id), json!(owner)]).await?) {
                return Err(Box::new(missing("Project")));
            }
        } else if session.is_some() && routes.sessions.is_some() {
            let uid = owner.clone();
            let id = id.to_owned();
            let allowed = routes
                .auth
                .with_database(move |db| {
                    Ok(ProjectService::new(db).get(&id, Some(&uid))?.is_some())
                })
                .await
                .map_err(|e| Box::new(auth::database_failure(&e)))?;
            if !allowed {
                return Err(Box::new(missing("Project")));
            }
        }
    }
    if let (Some(id), Some(port)) = (session, &routes.sessions)
        && !truthy(&extra(port, "getById", vec![json!(id), json!(owner)]).await?)
    {
        return Err(Box::new(missing("Session")));
    }

    let native_project = routes.projects.is_none();
    let native_session = routes.sessions.is_none();
    let now = routes.time.clone();
    routes
        .auth
        .with_database(move |db| {
            let tx = db.unchecked_transaction()?;
            let store = match now.as_deref() {
                Some(time) => ReminderService::with_time(&tx, time),
                None => ReminderService::new(&tx),
            };
            // The preflight check gives the usual owner-first HTTP errors. The
            // reminder or either native target could have changed since then.
            if let Write::Update(id, _) = &write
                && store.get_by_id(id, Some(&owner))?.is_none()
            {
                return Ok(Err("Reminder"));
            }
            let (project, session) = write.targets();
            if native_project
                && let Some(id) = project
                && ProjectService::new(&tx).get(id, Some(&owner))?.is_none()
            {
                return Ok(Err("Project"));
            }
            if native_session
                && let Some(id) = session
                && SessionService::new(&tx).get(id, Some(&owner))?.is_none()
            {
                return Ok(Err("Session"));
            }
            let row = match write {
                Write::Create(mut params) => {
                    params.user_id = Some(owner);
                    store.create(params)?
                }
                Write::Update(id, params) => {
                    let Some(row) = store.update(&id, params, Some(&owner))? else {
                        return Ok(Err("Reminder"));
                    };
                    row
                }
            };
            tx.commit()?;
            Ok(Ok(row))
        })
        .await
        .map_err(|e| Box::new(auth::database_failure(&e)))?
        .map_err(|kind| Box::new(missing(kind)))
}

#[cfg(test)]
mod tests;
