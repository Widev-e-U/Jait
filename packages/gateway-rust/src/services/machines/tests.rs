//! These fixtures don't open a port, contact a target, or run maintenance.
use super::*;
use crate::services::user_secrets::{SaveSecretParams, UserSecretService};
use rusqlite::Connection;
use serde_json::{Value, json};
use store::{Pairing, Request};

const T: i64 = 1_800_000_000_000;

pub(crate) fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    store::ensure_schema(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
            ('a','a','fixture','2026-01-01','x'),('b','b','fixture','2026-02-01','x');
        INSERT INTO projects(id,user_id,title,root_path,node_id,created_at,last_active_at,status,kind) VALUES
            ('one','a','Test','/srv/repo','gateway','x','x','active','workspace'),
            ('two','a','Test 2','/srv/other','gateway','x','x','active','workspace'),
            ('foreign','b','Other account','/srv/repo','gateway','x','x','active','workspace');
        INSERT INTO nodes(node_id,user_id,name,platform,role,first_seen_at,last_seen_at,created_at,updated_at)
            VALUES('node-a','a','Worker','linux','remote','x','x','x','x');
        INSERT INTO node_permissions(node_id,capability,granted,updated_at) VALUES('node-a','terminal',1,'x');
        INSERT INTO node_credentials(token_hash,node_id,user_id,created_at) VALUES('pinned','node-a','a','x');"
    ).unwrap();
    db
}

pub(crate) fn ssh() -> Value {
    let mut blob = b"\x00\x00\x00\x0bssh-ed25519\x00\x00\x00\x20".to_vec();
    blob.extend_from_slice(&[42; 32]);
    json!({"kind":"ssh","host":"worker.example","username":"builder","port":2222,
        "hostKey":format!("ssh-ed25519 {}", STANDARD.encode(blob)),"passwordLogin":true})
}

pub(crate) fn enroll(target: Value) -> Value {
    json!({"config":{
        "name":"Test fixture","projectId":"one","directory":"/srv/repo","target":target,
        "policy":{"enabled":true,"slots":1,"reserveCpu":1,"reserveMemoryMib":512,
         "reserveDiskMib":1024,"cpu":2,"memoryMib":1024,"diskMib":2048,
         "timeoutSeconds":120,"isolated":true,"allowCommands":true,
         "tasks":[{"name":"build","command":"cargo build","requires":["cargo"]}]}
    }})
}

pub(crate) fn input(v: Value) -> Enrollment {
    serde_json::from_value(v).unwrap()
}

fn ready(db: &Connection, mut m: Machine, load: u64) -> Machine {
    m.doctor.checked_at = T;
    m.doctor.health = Some(Health {
        platform: "linux".into(),
        cpu: 8,
        load_milli: load,
        memory_mib: 8192,
        disk_mib: 20_000,
        free_percent: 45,
        tools: vec!["cargo".into(), "git".into()],
        revision: Some("a".repeat(40)),
        ..Default::default()
    });
    assert!(store::record_doctor(db, "a", &m, T).unwrap());
    m
}

fn request(machines: &[&Machine]) -> Request {
    Request {
        owner: "a".into(),
        project: "one".into(),
        session: "chat".into(),
        root: "/srv/repo".into(),
        id: None,
        task: Some("build".into()),
        versions: machines.iter().map(|m| m.version.clone()).collect(),
        revision: None,
        reviewed: None,
    }
}

fn pairing() -> Pairing {
    Pairing {
        hash: "pinned".into(),
        connection_id: "fixture-connection".into(),
        windows: false,
        private_admin: true,
        renew: false,
    }
}

#[test]
fn discovery_never_grants_access_and_vault_purposes_cannot_be_substituted() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let params = |kind: &str, key: &str| SaveSecretParams {
        user_id: Some("a".into()),
        r#type: kind.into(),
        key: key.into(),
        label: "fixture".into(),
        value: "login-only-fixture".into(),
    };
    vault
        .save(&db, params("ssh-password", "builder@worker.example:2222"))
        .unwrap();
    let picture = store::overview(&db, "a", None, T).unwrap();
    assert_eq!(picture["sshAccounts"].as_array().unwrap().len(), 1);
    assert_eq!(picture["nodes"][0]["terminalGranted"], true);
    assert_eq!(picture["machines"], json!([]));
    assert!(store::due(&db, T).unwrap().is_empty());
    let mut value = enroll(ssh());
    assert!(store::save(&db, &vault, "a", input(value.clone()), None).is_err());
    value["useSavedLogin"] = json!(true);
    value["adminPassword"] = json!("admin-only-fixture");
    let mut other = value.clone();
    other["config"]["target"]["port"] = json!(22);
    assert!(store::save(&db, &vault, "a", input(other), None).is_err());
    let m = store::save(&db, &vault, "a", input(value.clone()), None).unwrap();
    let read = |owner: &str, kind: &str| vault.machine_value(&db, owner, kind, &m.id).unwrap();
    assert_eq!(read("a", LOGIN).as_deref(), Some("login-only-fixture"));
    assert_eq!(read("a", ADMIN).as_deref(), Some("admin-only-fixture"));
    assert!(read("b", ADMIN).is_none());
    assert!(vault.get_value(&db, Some("a"), ADMIN, &m.id).is_err());
    assert!(vault.save(&db, params(" machine-sudo ", &m.id)).is_err());
    assert!(vault.save(&db, params(LOGIN, &m.id)).is_err());
    let ciphertext: String = db
        .query_row(
            "SELECT encrypted_value FROM user_secrets WHERE type=?",
            [ADMIN],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!ciphertext.contains("admin-only"));
    let owner = store::overview(&db, "a", None, T).unwrap().to_string();
    let agent = store::overview(&db, "a", Some("one"), T)
        .unwrap()
        .to_string();
    assert!(!owner.contains("-only-fixture") && !agent.contains("-only-fixture"));
    for field in [
        "worker.example",
        "sshAccounts",
        "hostKey",
        "cargo build",
        "hasAdminPassword",
        "/srv/repo",
    ] {
        assert!(!agent.contains(field), "{field}");
    }
    assert!(store::get(&db, "b", &m.id).unwrap().is_none());
    assert!(!store::revoke(&db, "b", &m.id, &m.version, true).unwrap());
    value["id"] = json!(m.id);
    value["version"] = json!(m.version);
    value["config"]["target"]["host"] = json!("different.example");
    assert!(store::save(&db, &vault, "a", input(value), None).is_err());
    assert_eq!(read("a", ADMIN).as_deref(), Some("admin-only-fixture"));
    assert!(store::revoke(&db, "a", &m.id, &m.version, true).unwrap());
    assert!(read("a", ADMIN).is_none() && read("a", LOGIN).is_none());
    assert_eq!(vault.list(&db, Some("a"), None).unwrap().len(), 1);
}

#[test]
fn node_access_is_bound_to_owner_grant_and_original_credential() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut v = enroll(json!({"kind":"node","nodeId":"node-a"}));
    v["adminPassword"] = json!("test-admin");
    assert!(store::save(&db, &vault, "a", input(v.clone()), None).is_err());
    assert!(
        store::save(
            &db,
            &vault,
            "a",
            input(v.clone()),
            Some(Pairing {
                private_admin: false,
                ..pairing()
            })
        )
        .is_err()
    );
    let mut automatic = enroll(json!({"kind":"node","nodeId":"node-a"}));
    automatic["config"]["policy"]["service"] = json!("worker.service");
    automatic["config"]["policy"]["autoRecover"] = json!(true);
    assert!(
        store::save(
            &db,
            &vault,
            "a",
            input(automatic),
            Some(Pairing {
                private_admin: false,
                ..pairing()
            })
        )
        .is_err()
    );
    let m = store::save(&db, &vault, "a", input(v.clone()), Some(pairing())).unwrap();
    assert!(store::current(&db, "a", &m, "machine.run").unwrap());
    let mut foreign = v.clone();
    foreign["config"]["projectId"] = json!("foreign");
    assert!(store::save(&db, &vault, "b", input(foreign), Some(pairing())).is_err());
    db.execute("UPDATE node_permissions SET granted=0", [])
        .unwrap();
    assert!(!store::current(&db, "a", &m, "machine.run").unwrap());
    assert!(!store::record_doctor(&db, "a", &m, T).unwrap());
    db.execute_batch(
        "UPDATE node_permissions SET granted=1; UPDATE node_credentials SET token_hash='new';",
    )
    .unwrap();
    assert!(!store::current(&db, "a", &m, "machine.run").unwrap());
    v["id"] = json!(m.id);
    v["version"] = json!(m.version);
    assert!(
        store::save(
            &db,
            &vault,
            "a",
            input(v),
            Some(Pairing {
                hash: "new".into(),
                ..pairing()
            })
        )
        .is_err()
    );
    assert!(store::revoke(&db, "a", &m.id, &m.version, true).unwrap());
}

#[test]
fn leases_choose_capacity_without_redirecting_or_replaying_an_interruption() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let a = ready(
        &db,
        store::save(
            &db,
            &vault,
            "a",
            input(enroll(json!({"kind":"gateway"}))),
            None,
        )
        .unwrap(),
        2300,
    );
    let b = ready(
        &db,
        store::save(
            &db,
            &vault,
            "a",
            input(enroll(json!({"kind":"node","nodeId":"node-a"}))),
            Some(pairing()),
        )
        .unwrap(),
        400,
    );
    let mut req = request(&[&a, &b]);
    let first = store::reserve(&db, &req, T).unwrap().unwrap();
    assert_eq!(first.machine.id, b.id);
    req.id = Some(b.id.clone());
    assert!(matches!(
        store::reserve(&db, &req, T + 1).unwrap(),
        Err("All slots in use")
    ));
    req.id = None;
    let second = store::reserve(&db, &req, T + 1).unwrap().unwrap();
    assert_eq!(second.machine.id, a.id);
    assert!(store::reserve(&db, &req, T + 2).unwrap().is_err());
    // Even before the next sweep, expired or mismatched leases cannot run.
    assert!(store::job_live(&db, "a", &b.id, &first.id, T + 2).unwrap());
    assert!(!store::job_live(&db, "a", &a.id, &first.id, T + 2).unwrap());
    assert!(!store::job_live(&db, "a", &b.id, &first.id, T + 180_000).unwrap());
    assert!(!store::cancel(&db, "b", &first.id).unwrap());
    assert!(store::cancel(&db, "a", &first.id).unwrap());
    assert!(!store::job_live(&db, "a", &b.id, &first.id, T + 2).unwrap());
    store::finish(
        &db,
        "a",
        &first.id,
        T + 3,
        store::FinishedJob {
            state: "interrupted",
            exit: None,
            revision: None,
            cleaned: false,
            has_artifacts: false,
        },
    )
    .unwrap();
    assert!(
        store::expired_workspaces(&db, "a", &b.id, T + 4)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store::expired_workspaces(&db, "a", &b.id, T + 180_001).unwrap(),
        [first.id.clone()]
    );
    assert_eq!(store::reserved(&db, &b, T + 4).unwrap().jobs, 1);
    assert_eq!(store::reserved(&db, &b, T + 180_001).unwrap().jobs, 0);
    assert!(store::history(&db, "b", None).unwrap().is_empty());
    assert!(store::history(&db, "a", Some("two")).unwrap().is_empty());
    // Simulate a gateway restart in the middle of the second job.
    store::ensure_schema(&db).unwrap();
    assert!(!store::job_live(&db, "a", &a.id, &second.id, T + 4).unwrap());
    assert_eq!(store::reserved(&db, &a, T + 4).unwrap().jobs, 1);
    assert_eq!(
        store::history(&db, "a", None).unwrap()[0]["state"],
        "interrupted"
    );
}

#[test]
fn approval_is_bound_to_the_exact_project_machine_policy_and_reviewed_command() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut target = ssh();
    target["passwordLogin"] = json!(false);
    let v = enroll(target);
    let m = ready(
        &db,
        store::save(&db, &vault, "a", input(v.clone()), None).unwrap(),
        0,
    );
    let mut req = request(&[&m]);
    req.revision = Some("b".repeat(40));
    assert!(store::reserve(&db, &req, T).unwrap().is_err());
    req.revision = None;
    req.task = None;
    req.reviewed = Some((m.version.clone(), "printf hello".into()));
    assert!(store::reserve(&db, &req, T).unwrap().is_err());
    req.id = Some(m.id.clone());
    let lease = store::reserve(&db, &req, T).unwrap().unwrap();
    assert_eq!(lease.task.command, "printf hello");
    assert!(!store::watchable(&db, "a", &m.id, &lease.id, T).unwrap());
    store::finish(
        &db,
        "a",
        &lease.id,
        T + 1,
        store::FinishedJob {
            state: "succeeded",
            exit: Some(0),
            revision: None,
            cleaned: true,
            has_artifacts: true,
        },
    )
    .unwrap();
    assert_eq!(
        store::history(&db, "a", Some("one")).unwrap()[0]["hasArtifacts"],
        true
    );
    assert_eq!(store::reserved(&db, &m, T + 2).unwrap().jobs, 0);
    let mut next = v;
    next["id"] = json!(m.id);
    next["version"] = json!(m.version);
    let changed = ready(
        &db,
        store::save(&db, &vault, "a", input(next.clone()), None).unwrap(),
        0,
    );
    assert!(store::save(&db, &vault, "a", input(next), None).is_err());
    assert!(!store::record_doctor(&db, "a", &m, T + 1).unwrap());
    assert!(store::reserve(&db, &req, T + 2).unwrap().is_err());
    assert!(
        store::reserve(&db, &request(&[&m]), T + 2)
            .unwrap()
            .is_err()
    );
    db.execute(
        "UPDATE projects SET root_path='/elsewhere' WHERE id='one'",
        [],
    )
    .unwrap();
    assert!(!store::current(&db, "a", &changed, "machine.run").unwrap());
    assert!(!store::revoke(&db, "a", &m.id, &m.version, false).unwrap());
    assert!(store::revoke(&db, "a", &m.id, &changed.version, false).unwrap());
    assert!(store::due(&db, T + 120_000).unwrap().is_empty());
}

#[test]
fn cleanup_rotates_uncertain_jobs_beyond_the_first_batch_and_keeps_scope() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let worker = ready(
        &db,
        store::save(
            &db,
            &vault,
            "a",
            input(enroll(json!({"kind":"gateway"}))),
            None,
        )
        .unwrap(),
        1,
    );
    let req = request(&[&worker]);
    let mut pending = BTreeSet::new();
    for i in 0..42 {
        let job = store::reserve(&db, &req, T + i).unwrap().unwrap();
        let cleaned = i % 7 == 0;
        store::finish(
            &db,
            "a",
            &job.id,
            T + i + 1,
            store::FinishedJob {
                state: "succeeded",
                exit: Some(0),
                revision: None,
                cleaned,
                has_artifacts: false,
            },
        )
        .unwrap();
        if !cleaned {
            pending.insert(job.id);
        }
    }
    let due = T + 181_000;
    assert!(
        store::expired_workspaces(&db, "b", &worker.id, due)
            .unwrap()
            .is_empty()
    );
    assert!(
        store::expired_workspaces(&db, "a", "other", due)
            .unwrap()
            .is_empty()
    );
    let first = store::expired_workspaces(&db, "a", &worker.id, due).unwrap();
    assert_eq!(first.len(), 32);
    let second = store::expired_workspaces(&db, "a", &worker.id, due + 1).unwrap();
    assert_eq!(
        first.into_iter().chain(second).collect::<BTreeSet<_>>(),
        pending
    );
}

#[test]
fn capacity_requires_fresh_evidence_dependency_and_recovery_budget() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut m = ready(
        &db,
        store::save(
            &db,
            &vault,
            "a",
            input(enroll(json!({"kind":"gateway"}))),
            None,
        )
        .unwrap(),
        0,
    );
    let free = Reserved::default();
    let score = |m: &Machine| m.score(T, &free, m.task("build"), None);
    assert!(score(&m).is_ok());
    assert!(m.score(T + MAX_AGE_MS, &free, None, None).is_err());
    let base = m.doctor.health.clone().unwrap();
    for h in [
        Health {
            memory_mib: 1535,
            ..base.clone()
        },
        Health {
            cpu: 2,
            ..base.clone()
        },
        Health {
            load_milli: 7000,
            ..base.clone()
        },
        Health {
            free_percent: 14,
            ..base.clone()
        },
        Health {
            disk_total_mib: 120_000,
            free_percent: 16,
            ..base.clone()
        },
        Health {
            disk_mib: 3071,
            ..base.clone()
        },
        Health {
            revision: None,
            ..base.clone()
        },
        Health {
            tools: vec![],
            ..base.clone()
        },
    ] {
        m.doctor.health = Some(h);
        assert!(score(&m).is_err());
    }
    m.config.policy.service = Some("test.service".into());
    m.doctor.health = Some(Health {
        service_state: Some("failed".into()),
        ..base
    });
    assert!(!m.auto_restart_due(T));
    m.config.policy.auto_recover = true;
    assert!(m.auto_restart_due(T));
    assert!(score(&m).is_err());
    m.doctor.last_restart = T;
    m.doctor.restart_attempts = 1;
    assert!(!m.auto_restart_due(T + 599_999));
    assert!(m.auto_restart_due(T + 600_000));
    m.doctor.restart_attempts = 2;
    assert!(!m.auto_restart_due(T + 1_000_000));
}

#[test]
fn private_admin_never_accepts_shell_input_and_unsafe_recipes_are_rejected() {
    for s in [
        "-a.service",
        "a.socket",
        "a.service --all",
        "x;bad.service",
        "../a.service",
    ] {
        assert!(Maintenance::Restart { unit: s.into() }.argv(true).is_err());
    }
    let a = Maintenance::Restart {
        unit: "agent.service".into(),
    };
    assert_eq!(
        a.argv(true).unwrap(),
        vec![
            "/usr/bin/sudo",
            "-k",
            "-S",
            "-p",
            "",
            "--",
            "/usr/bin/systemctl",
            "--no-ask-password",
            "restart",
            "--",
            "agent.service"
        ]
    );
    assert_eq!(a.argv(false).unwrap()[2], "-n");
    assert!(
        serde_json::from_value::<Maintenance>(
            json!({"operation":"prepare","profile":"rust","command":"whoami"})
        )
        .is_err()
    );
    for name in [
        "localhost",
        "127.0.0.1",
        "169.254.169.254",
        "::1",
        "::ffff:127.0.0.1",
        "-F",
        "host\nid",
        "a@b",
    ] {
        assert!(!valid_account("builder", name, 22));
    }
    for cmd in ["sudo id", "su builder", "doas true", "true\nid"] {
        let mut v = enroll(ssh());
        v["config"]["policy"]["tasks"][0]["command"] = json!(cmd);
        assert!(input(v).validate().is_err());
    }
    assert!(valid_directory(r"D:\work\repo", true));
    assert!(!valid_directory("/repo/../other", false));
    assert!(!valid_directory("/srv/.ssh/keys", false));
    assert!(!valid_directory("/srv/.azure/account", false));
    for path in [
        r"D:\work\.SSH\keys",
        r"D:\work\.Git.\x",
        r"D:\.aws \x",
        r"\\server\repo",
    ] {
        assert!(!valid_directory(path, true));
    }
    let target = ssh();
    let key = target["hostKey"].as_str().unwrap();
    assert!(valid_host_key(key));
    let bytes = STANDARD.decode(key.split_once(' ').unwrap().1).unwrap();
    for size in 0..bytes.len() {
        assert!(!valid_host_key(&format!(
            "ssh-ed25519 {}",
            STANDARD.encode(&bytes[..size])
        )));
    }
    assert!(!valid_host_key(&format!(
        "ssh-ed25519 {}",
        STANDARD.encode([bytes.as_slice(), &[1]].concat())
    )));
    let mut v = enroll(ssh());
    v["config"]["target"]["hostKey"] = json!("ssh-ed25519 bogus");
    assert!(input(v).validate().is_err());
}

#[test]
fn sweeps_claim_one_checkout_per_worker_and_leave_its_siblings_due() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut target = ssh();
    target["passwordLogin"] = json!(false);
    let mut v = enroll(target);
    let first = store::save(&db, &vault, "a", input(v.clone()), None).unwrap();
    v["config"]["projectId"] = json!("two");
    v["config"]["directory"] = json!("/srv/other");
    let second = store::save(&db, &vault, "a", input(v), None).unwrap();
    db.execute(
        "UPDATE rust_machines SET next_check=1 WHERE id=?",
        [&second.id],
    )
    .unwrap();
    let local = enroll(json!({"kind":"gateway"}));
    let gateway = store::save(&db, &vault, "a", input(local), None).unwrap();

    let pass = store::due(&db, T).unwrap();
    assert_eq!(pass.len(), 2);
    assert!(pass.iter().any(|(_, m)| m.id == first.id));
    assert!(pass.iter().any(|(_, m)| m.id == gateway.id));
    let later = store::due(&db, T + 15_000).unwrap();
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].1.id, second.id);
    assert!(store::due(&db, T + 30_000).unwrap().is_empty());
}

#[test]
fn automatic_recovery_is_shared_per_service_across_edits_and_restarts() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut entry = enroll(json!({"kind":"gateway"}));
    entry["config"]["policy"]["service"] = json!("worker.service");
    entry["config"]["policy"]["autoRecover"] = json!(true);
    let primary = store::save(&db, &vault, "a", input(entry.clone()), None).unwrap();
    let restart = Maintenance::Restart {
        unit: "worker.service".into(),
    };
    let failed = |m: &Machine, now| {
        let mut sample = m.clone();
        sample.doctor.checked_at = now;
        sample.doctor.health = Some(Health {
            service_state: Some("failed".into()),
            ..Default::default()
        });
        sample
    };
    let claim = |m: &Machine, now| {
        store::begin_maintenance(&db, "a", &failed(m, now), now, &restart, true).unwrap()
    };
    let observed = |m: &Machine| store::get(&db, "a", &m.id).unwrap().unwrap().doctor;

    assert!(
        store::begin_maintenance(&db, "a", &primary, T, &restart, true)
            .unwrap()
            .is_none()
    );
    let first = claim(&primary, T).unwrap();
    // An ambiguous dispatch consumed the attempt before the gateway stopped.
    store::ensure_schema(&db).unwrap();
    assert!(store::maintenance_live(&db, "a", &primary, &first, T + 1).unwrap());
    assert_eq!(observed(&primary).restart_attempts, 1);
    entry["config"]["projectId"] = json!("two");
    entry["config"]["directory"] = json!("/srv/other");
    let other = store::save(&db, &vault, "a", input(entry.clone()), None).unwrap();
    assert_eq!(other.doctor.last_restart, T);
    assert!(claim(&other, T + 599_999).is_none());
    let second = claim(&other, T + 600_000).unwrap();
    store::end_maintenance(&db, &second).unwrap();
    assert_eq!(observed(&primary).restart_attempts, 2);
    assert!(claim(&primary, T + 1_200_000).is_none());

    assert!(store::revoke(&db, "a", &other.id, &other.version, false).unwrap());
    let paused = store::get(&db, "a", &other.id).unwrap().unwrap();
    entry["id"] = json!(paused.id);
    entry["version"] = json!(paused.version);
    entry["config"]["name"] = json!("Renamed");
    let changed = store::save(&db, &vault, "a", input(entry.clone()), None).unwrap();
    assert_eq!(changed.doctor.restart_attempts, 2);
    assert!(claim(&changed, T + 1_800_000).is_none());

    // Explicit owner action is independent of the automatic allowance.
    let manual = store::begin_maintenance(&db, "a", &changed, T + 2_000_000, &restart, false)
        .unwrap()
        .unwrap();
    store::end_maintenance(&db, &manual).unwrap();
    assert_eq!(observed(&primary).restart_attempts, 2);

    let mut healthy = failed(&primary, T + 1);
    healthy.doctor.health.as_mut().unwrap().service_state = Some("active".into());
    let reset = T + 600_000 + 3_600_001;
    assert!(store::record_doctor(&db, "a", &healthy, reset).unwrap());
    assert!(claim(&changed, reset).is_none());
    healthy.doctor.checked_at = reset;
    assert!(store::record_doctor(&db, "a", &healthy, reset).unwrap());
    assert_eq!(observed(&changed).restart_attempts, 0);
    let next = claim(&changed, reset + 1).unwrap();
    store::end_maintenance(&db, &next).unwrap();

    entry["version"] = json!(changed.version);
    entry["config"]["policy"]["service"] = json!("independent.service");
    let independent = store::save(&db, &vault, "a", input(entry), None).unwrap();
    assert_eq!(independent.doctor.restart_attempts, 0);
    assert_eq!(observed(&primary).restart_attempts, 1);
}

#[test]
fn maintenance_and_jobs_are_exclusive_across_project_mappings() {
    let db = db();
    let vault = UserSecretService::new("fixture");
    let mut target = ssh();
    target["passwordLogin"] = json!(false);
    let mut v = enroll(target);
    let primary = ready(
        &db,
        store::save(&db, &vault, "a", input(v.clone()), None).unwrap(),
        1,
    );
    v["config"]["projectId"] = json!("two");
    v["config"]["directory"] = json!("/srv/other");
    v["adminPassword"] = json!("fixture-revoked");
    let other = ready(
        &db,
        store::save(&db, &vault, "a", input(v), None).unwrap(),
        1,
    );
    let prepare = Maintenance::Prepare {
        profile: Profile::Basics,
    };
    let claim = store::begin_maintenance(&db, "a", &other, T, &prepare, false)
        .unwrap()
        .unwrap();
    assert!(
        store::reserve(&db, &request(&[&primary]), T + 1)
            .unwrap()
            .is_err()
    );
    assert!(
        store::begin_maintenance(&db, "a", &primary, T + 2, &prepare, false)
            .unwrap()
            .is_none()
    );
    assert!(store::maintenance_live(&db, "a", &other, &claim, T + 1).unwrap());
    assert!(!store::maintenance_live(&db, "a", &primary, &claim, T + 1).unwrap());
    assert!(!store::maintenance_live(&db, "b", &other, &claim, T + 1).unwrap());
    assert!(!store::maintenance_live(&db, "a", &other, &claim, T + 966_000).unwrap());
    store::end_maintenance(&db, &claim).unwrap();
    assert!(!store::maintenance_live(&db, "a", &other, &claim, T + 2).unwrap());
    let job = store::reserve(&db, &request(&[&primary]), T + 3)
        .unwrap()
        .unwrap();
    assert!(
        store::begin_maintenance(&db, "a", &other, T + 4, &prepare, false)
            .unwrap()
            .is_none()
    );
    store::finish(
        &db,
        "a",
        &job.id,
        T + 5,
        store::FinishedJob {
            state: "succeeded",
            exit: Some(0),
            revision: None,
            cleaned: true,
            has_artifacts: false,
        },
    )
    .unwrap();
    let lost = store::begin_maintenance(&db, "a", &other, T + 6, &prepare, false)
        .unwrap()
        .unwrap();
    assert!(store::maintaining(&db, &primary, T + 7).unwrap());
    assert!(store::maintenance_live(&db, "a", &other, &lost, T + 7).unwrap());
    db.execute(
        "DELETE FROM user_secrets WHERE user_id='a' AND type=? AND key=?",
        rusqlite::params![ADMIN, other.id],
    )
    .unwrap();
    assert!(!store::maintenance_live(&db, "a", &other, &lost, T + 8).unwrap());
    assert!(!store::maintaining(&db, &primary, T + 966_000).unwrap());
    let _next = store::begin_maintenance(&db, "a", &primary, T + 966_001, &prepare, false)
        .unwrap()
        .unwrap();
    store::end_maintenance(&db, &lost).unwrap();
    assert!(store::maintaining(&db, &primary, T + 966_002).unwrap());
}
