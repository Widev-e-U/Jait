//! Bound maintenance work independently of chats. A guard serializes checks
//! and administrative actions for a destination, including across projects.
use super::*;
use crate::services::machines::{CHECK_TOOLS, Health, Maintenance};
use futures_util::{StreamExt, stream};

struct Checking {
    keys: Arc<Mutex<HashSet<String>>>,
    key: String,
    _permit: tokio::sync::OwnedSemaphorePermit,
}
impl Drop for Checking {
    fn drop(&mut self) {
        if let Ok(mut keys) = self.keys.lock() {
            keys.remove(&self.key);
        }
    }
}

impl Machines {
    fn checking(&self, m: &Machine) -> Result<Checking, &'static str> {
        let permit = self
            .probes
            .clone()
            .try_acquire_owned()
            .map_err(|_| CAPACITY)?;
        let key = m.config.target.resource();
        if !self
            .checking
            .lock()
            .map_err(|_| CAPACITY)?
            .insert(key.clone())
        {
            return Err("A check or maintenance action is already running on this machine.");
        }
        Ok(Checking {
            keys: self.checking.clone(),
            key,
            _permit: permit,
        })
    }

    pub(crate) async fn sweep(&self) {
        let Ok(due) = self
            .auth
            .with_database(move |db| store::due(db, now()))
            .await
        else {
            return;
        };
        stream::iter(due)
            .for_each_concurrent(4, |(owner, m)| async move {
                let _ = self.check(&owner, m, None, true).await;
            })
            .await;
    }

    async fn sample(
        &self,
        owner: &str,
        m: &Machine,
        session: Option<&str>,
    ) -> Result<Health, &'static str> {
        let d = self
            .dispatch(owner, m, "machine.doctor", session, None)
            .await?;
        let (user, id) = (owner.to_owned(), m.id.clone());
        let expired = self
            .auth
            .with_database(move |db| Ok(store::expired_workspaces(db, &user, &id, now())?))
            .await
            .map_err(|_| FAILED)?;
        let args = json!({"service":m.config.policy.service,"tools":CHECK_TOOLS,"expired":expired});
        let reply = tokio::time::timeout(
            d.timeout,
            self.worker(&d, Operation::Doctor, args, ProcessCancellation::default()),
        )
        .await
        .map_err(|_| "The machine health check timed out.")??;
        if !(d.check)().await {
            return Err(UNAVAILABLE);
        }
        serde_json::from_value::<Health>(reply)
            .ok()
            .filter(Health::valid)
            .ok_or("Invalid machine health response.")
    }

    async fn save_sample(&self, owner: &str, m: &Machine) -> Result<(), &'static str> {
        let (user, m) = (owner.to_owned(), m.clone());
        if self
            .auth
            .with_database(move |db| store::record_doctor(db, &user, &m, now()))
            .await
            .map_err(|_| FAILED)?
        {
            Ok(())
        } else {
            Err(BLOCKED)
        }
    }

    fn warn_owner(&self, owner: &str, body: &'static str) {
        let Some(hub) = self.hub() else { return };
        let owner = owner.to_owned();
        // Keep these alerts on the owner's existing connection. System
        // notifications can appear on a lock screen, so use fixed text.
        let alerts =
            crate::services::notifications::NotificationService::new(Arc::new(move |event| {
                hub.broadcast_user_event(&owner, event.clone());
                Ok(())
            }));
        let _ = alerts.warning("Agent machine needs attention", body, Some("/network"));
    }

    pub(crate) async fn check(
        &self,
        owner: &str,
        mut m: Machine,
        session: Option<&str>,
        automatic: bool,
    ) -> Result<(), &'static str> {
        let _guard = self.checking(&m)?;
        // A delayed batch must never overwrite a later probe or consume an
        // earlier recovery budget.
        let current = self.get(owner, &m.id).await?;
        if current.version != m.version {
            return Err(BLOCKED);
        }
        m = current;
        if !m.config.policy.enabled {
            return Err("This machine is paused.");
        }
        if automatic && m.doctor.issue.as_deref().is_some_and(credentials_required) {
            return Err("Review the machine credentials before checking again.");
        }
        let background = automatic && session.is_none();
        let result = self.sample(owner, &m, session).await;
        m.doctor.checked_at = now();
        m.doctor.recovery = None;
        match result {
            Err(error) => {
                m.doctor.health = None;
                m.doctor.failures = m.doctor.failures.saturating_add(1);
                m.doctor.issue = Some(error.into());
                self.save_sample(owner, &m).await?;
                if background && let Some(message) = failure_warning(error, m.doctor.failures) {
                    self.warn_owner(owner, message);
                }
                return Err(error);
            }
            Ok(h) => {
                if h.service_state.as_deref() == Some("failed") && m.config.policy.auto_recover {
                    if m.doctor.restart_attempts >= 2 {
                        m.doctor.recovery =
                            Some("Recovery paused after two attempts. Check the service.".into());
                    } else if now().saturating_sub(m.doctor.last_restart) < 600_000 {
                        m.doctor.recovery =
                            Some("Waiting for the service restart cooldown.".into());
                    }
                }
                m.doctor.health = Some(h);
                m.doctor.failures = 0;
                m.doctor.issue = None;
            }
        }
        // Only the background owner loop exercises an explicit recovery
        // grant. Agent-initiated doctor checks cannot restart services.
        let mut exhausted = false;
        if background && m.auto_restart_due(now()) {
            let unit = m.config.policy.service.clone().ok_or(BLOCKED)?;
            let action = Maintenance::Restart { unit };
            let d = self
                .dispatch(owner, &m, "machine.doctor", None, None)
                .await?;
            if !d.private_admin {
                m.doctor.recovery =
                    Some("An encrypted, compatible maintenance connection is required.".into());
                return self.save_sample(owner, &m).await;
            }
            let Some(lease) = self.claim_maintenance(owner, &m, &action, true).await? else {
                m.doctor.recovery =
                    Some("Recovery deferred. Check running work and administrator access.".into());
                return self.save_sample(owner, &m).await;
            };
            m.doctor.last_restart = now();
            m.doctor.restart_attempts += 1;
            m.doctor.recovery = Some("Restart requested".into());
            self.save_sample(owner, &m).await?;
            let recovered = self.run_maintenance(d, action, lease).await.is_ok();
            if recovered {
                m.doctor.health = self.sample(owner, &m, None).await.ok();
                m.doctor.checked_at = now();
            }
            let active = m
                .doctor
                .health
                .as_ref()
                .and_then(|h| h.service_state.as_deref())
                == Some("active");
            exhausted = !active && m.doctor.restart_attempts >= 2;
            m.doctor.recovery = Some(
                if active {
                    "Service recovered"
                } else if m.doctor.restart_attempts >= 2 {
                    "Recovery paused after two attempts. Check the service."
                } else {
                    "Restart did not restore service. Waiting before retry."
                }
                .into(),
            );
        }
        self.save_sample(owner, &m).await?;
        if exhausted {
            self.warn_owner(
                owner,
                "Two restarts did not restore a service. Check it in Network → Machines.",
            );
        }
        Ok(())
    }

    async fn claim_maintenance(
        &self,
        owner: &str,
        m: &Machine,
        action: &Maintenance,
        automatic: bool,
    ) -> Result<Option<String>, &'static str> {
        let (owner, m, action) = (owner.to_owned(), m.clone(), action.clone());
        self.auth
            .with_database(move |db| {
                store::begin_maintenance(db, &owner, &m, now(), &action, automatic)
            })
            .await
            .map_err(|_| FAILED)
    }

    async fn run_maintenance(
        &self,
        mut d: Dispatch,
        action: Maintenance,
        lease: String,
    ) -> Result<(), &'static str> {
        let timeout = Duration::from_secs(action.seconds() + 12);
        let (db, user, machine, claim) = (
            self.auth.worker(),
            d.owner.clone(),
            d.machine.clone(),
            lease.clone(),
        );
        let live: ProviderDispatchCheck = Arc::new(move || {
            let (db, user, machine, claim) =
                (db.clone(), user.clone(), machine.clone(), claim.clone());
            Box::pin(async move {
                db.run(move |conn| store::maintenance_live(conn, &user, &machine, &claim, now()))
                    .await
                    .unwrap_or(false)
            })
        });
        d.check = WsHub::check_provider_socket(d.check, live);
        // Keep the reservation through the deadline after any unconfirmed outcome.
        tokio::time::timeout(timeout, self.maintenance(d, action))
            .await
            .map_err(|_| "Maintenance outcome unknown. Check the machine before retrying.")??;
        self.auth
            .with_database(move |db| Ok(store::end_maintenance(db, &lease)?))
            .await
            .map_err(
                |_| "Maintenance completed. The machine is held until its reservation expires.",
            )
    }

    pub(crate) async fn maintain(
        &self,
        owner: &str,
        m: Machine,
        action: Maintenance,
    ) -> Result<(), &'static str> {
        let _guard = self.checking(&m)?;
        let d = self
            .dispatch(owner, &m, "machine.doctor", None, None)
            .await?;
        if !d.private_admin {
            return Err("Administrative operations are not supported over this connection.");
        }
        let lease = self.claim_maintenance(owner,&m,&action,false).await?.ok_or(
            "Cannot start maintenance. Check reservations, the selected service and administrator access.")?;
        self.run_maintenance(d, action, lease).await?;
        drop(_guard);
        self.check(owner, m, None, false)
            .await
            .map_err(|_| "Maintenance completed. Refresh to check the machine’s health.")
    }
}

fn failure_warning(error: &str, failures: u32) -> Option<&'static str> {
    if credentials_required(error) {
        // Automatic checks stop using this credential until an owner review.
        Some("Automatic login paused. Review the connection in Network → Machines.")
    } else if failures == 3 {
        Some("Three health checks failed. Check the worker in Network → Machines.")
    } else {
        None
    }
}

fn credentials_required(message: &str) -> bool {
    message.starts_with("SSH authentication") || message.starts_with("Saved machine credential")
}

#[test]
fn login_warnings_are_immediate_and_repeated_checks_only_warn_at_the_threshold() {
    for reason in [
        "SSH authentication or host verification failed. Private example.",
        "Saved machine credential unavailable. Private example.",
    ] {
        let message = failure_warning(reason, 1).unwrap();
        assert!(message.contains("Automatic login paused"));
        assert!(!message.contains("Private example"));
    }
    for n in 1..=6 {
        assert_eq!(failure_warning(UNAVAILABLE, n).is_some(), n == 3);
    }
}
