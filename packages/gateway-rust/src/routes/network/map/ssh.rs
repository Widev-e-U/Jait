//! Project only successful observations from already enrolled machines. This
//! reader never dials a host, resolves a DNS name or opens a saved credential.
use crate::{
    security::project_source_restrictions::ProjectSourceRestrictions,
    services::{
        machines::{Error, LOGIN, MAX_AGE_MS, Target, store},
        users::UserService,
    },
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::net::IpAddr;

pub(super) fn recent(db: &Connection, owner: &str, now: i64) -> Result<Vec<Value>, Error> {
    // Read the enrollment, its latest observation and the current grant together.
    let tx = db.unchecked_transaction()?;
    let mut checks = Vec::new();
    if !UserService::new(&tx).is_owner(owner)?
        || !ProjectSourceRestrictions::load(&tx, owner)?.is_empty()
    {
        return Ok(checks);
    }
    for machine in store::list(&tx, owner, None)? {
        let Target::Ssh {
            host,
            port,
            password_login,
            ..
        } = &machine.config.target
        else {
            continue;
        };
        let report = &machine.doctor;
        let at = report.checked_at;
        if at <= 0
            || !(0..MAX_AGE_MS).contains(&now.saturating_sub(at))
            || report.health.is_none()
            || report.failures != 0
            || report.issue.is_some()
            || machine.config.target.validate().is_err()
            || !store::current(&tx, owner, &machine, "machine.run")?
            || (*password_login && !store::has_secret(&tx, owner, &machine.id, LOGIN)?)
        {
            continue;
        }
        let address = host
            .parse::<IpAddr>()
            .map_or_else(|_| host.to_ascii_lowercase(), |ip| ip.to_string());
        checks.push(json!({
            "name": machine.config.name,
            "host": address,
            "port": port,
            "checkedAt": at,
            "expiresAt": at.saturating_add(MAX_AGE_MS),
        }));
    }
    tx.commit()?;
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{
        machines::{
            Health,
            tests::{db, enroll, input, ssh},
        },
        user_secrets::UserSecretService,
    };

    #[test]
    fn only_a_current_authorized_success_reaches_the_map() {
        let db = db();
        let now = 1_800_000_000_000_i64;
        let mut target = ssh();
        target["passwordLogin"] = json!(false);
        let vault = UserSecretService::new("network-test");
        let mut machine = store::save(&db, &vault, "a", input(enroll(target)), None).unwrap();
        assert!(recent(&db, "a", now).unwrap().is_empty());
        machine.doctor.health = Some(Health::default());
        machine.doctor.checked_at = now;
        assert!(store::record_doctor(&db, "a", &machine, now).unwrap());
        // Whitelist the response. In particular no account, key, task, path or project.
        assert_eq!(
            recent(&db, "a", now + 1).unwrap(),
            vec![json!({
                "name":"Test fixture","host":"worker.example","port":2222,
                "checkedAt":now,"expiresAt":now+MAX_AGE_MS,
            })]
        );
        for (owner, time) in [("b", now), ("a", now - 1), ("a", now + MAX_AGE_MS)] {
            assert!(recent(&db, owner, time).unwrap().is_empty());
        }
        db.execute(
            "UPDATE projects SET root_path='/changed' WHERE id='one'",
            [],
        )
        .unwrap();
        assert!(recent(&db, "a", now).unwrap().is_empty());
        db.execute(
            "UPDATE projects SET root_path='/srv/repo' WHERE id='one'",
            [],
        )
        .unwrap();
        machine.doctor.failures = 1;
        assert!(store::record_doctor(&db, "a", &machine, now).unwrap());
        assert!(recent(&db, "a", now).unwrap().is_empty());
        machine.doctor.failures = 0;
        assert!(store::record_doctor(&db, "a", &machine, now).unwrap());
        assert_eq!(recent(&db, "a", now).unwrap().len(), 1);
        assert!(store::revoke(&db, "a", &machine.id, &machine.version, false).unwrap());
        assert!(recent(&db, "a", now).unwrap().is_empty());
    }
}
