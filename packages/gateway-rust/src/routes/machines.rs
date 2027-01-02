//! Owner controls. No enrollment, password, package or recovery mutation
//! is exposed in the agent tool registry.
use super::auth::{self, response};
use crate::{
    runtime::machines::Machines,
    services::machines::{Enrollment, Maintenance, Target, store},
};
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, header},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

pub(crate) fn router(state: Machines) -> Router {
    Router::new()
        .route("/api/machines", get(overview).post(write))
        .route("/api/machines/actions", post(write))
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Check {
        id: String,
        version: String,
    },
    Pause {
        id: String,
        version: String,
    },
    Forget {
        id: String,
        version: String,
    },
    Maintain {
        id: String,
        version: String,
        maintenance: Maintenance,
        confirm: bool,
    },
    Cancel {
        job_id: String,
    },
    Frame {
        id: String,
        job_id: String,
    },
}

fn private(status: u16, data: Value) -> Response {
    let mut reply = response(status, data);
    reply.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    reply
}
fn error(status: u16, message: &str) -> Response {
    private(status, json!({"error":message}))
}

// Axum also dispatches HEAD here. Neither read method accepts enrollment input.
async fn overview(State(machines): State<Machines>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&machines.auth, &headers).await {
        Ok(user) => user,
        Err(reply) => return *reply,
    };
    match machines.overview(user.id, None).await {
        Ok(data) => private(200, data),
        Err(message) => error(503, message),
    }
}

async fn write(State(machines): State<Machines>, request: Request) -> Response {
    let user = match auth::require_user(&machines.auth, request.headers()).await {
        Ok(user) => user,
        Err(reply) => return *reply,
    };
    let (parts, raw) = request.into_parts();
    if !parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return error(415, "Use a JSON request.");
    }
    // Never return submitted input or parse diagnostics containing private values.
    let Ok(body) = auth::parse_body_with_limit(raw, &parts.headers, 128 * 1024).await else {
        return error(400, "Invalid machine request.");
    };
    let owner = user.id;
    if parts.uri.path() == "/api/machines" {
        let Ok(input) = serde_json::from_value::<Enrollment>(body) else {
            return error(400, "Check the enrollment fields.");
        };
        if let Err(message) = input.validate() {
            return error(400, message);
        }
        let pairing = if let Target::Node { node_id } = &input.config.target {
            let Some(link) =
                machines.selected_pairing(&owner, node_id, input.connection_id.as_deref())
            else {
                return error(
                    409,
                    "The paired connection changed. Check terminal access, refresh and select the node again.",
                );
            };
            if input.admin_password.is_some() && !link.private_admin {
                return error(
                    400,
                    "Saving an admin password requires an encrypted connection to a compatible Linux node.",
                );
            }
            Some(link)
        } else {
            None
        };
        let vault = machines.vault.clone();
        let user = owner.clone();
        let saved = machines
            .auth
            .with_database(move |db| store::save(db, &vault, &user, input, pairing))
            .await;
        return match saved {
            Ok(m) => private(200, json!({"ok":true,"id":m.id,"version":m.version})),
            Err(_) => error(
                409,
                "Could not save this machine. Refresh and check its project, connection, permissions and existing enrollment.",
            ),
        };
    }
    let Ok(action) = serde_json::from_value::<Action>(body) else {
        return error(400, "Invalid machine action.");
    };
    let missing = || error(404, "Machine or job unavailable. Refresh and try again.");
    let remove = matches!(&action, Action::Forget { .. });
    match action {
        Action::Pause { id, version } | Action::Forget { id, version } => {
            match machines
                .auth
                .with_database(move |db| store::revoke(db, &owner, &id, &version, remove))
                .await
            {
                Ok(true) => private(200, json!({"ok":true})),
                _ => missing(),
            }
        }
        Action::Cancel { job_id } => match machines.cancel(owner, job_id).await {
            true => private(200, json!({"ok":true})),
            _ => missing(),
        },
        Action::Frame { id, job_id } => match machines.frame(&owner, &id, &job_id).await {
            Ok(png) => private(200, json!({"png":png})),
            Err(_) => error(404, "Private display unavailable."),
        },
        Action::Check { id, version } => {
            let Ok(m) = machines.get(&owner, &id).await else {
                return missing();
            };
            if m.version != version {
                return missing();
            }
            match machines.check(&owner, m, None, false).await {
                Ok(()) => private(200, json!({"ok":true})),
                Err(msg) => error(409, msg),
            }
        }
        Action::Maintain {
            id,
            version,
            maintenance,
            confirm,
        } => {
            if !confirm {
                return error(400, "Confirm this maintenance action.");
            }
            let Ok(m) = machines.get(&owner, &id).await else {
                return missing();
            };
            if m.version != version {
                return missing();
            }
            match machines.maintain(&owner, m, maintenance).await {
                Ok(()) => private(200, json!({"ok":true})),
                Err(msg) => error(409, msg),
            }
        }
    }
}
