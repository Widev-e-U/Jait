use super::super::{AuthState, SecretInputService, UserSecretService, schema};
use super::*;
use crate::services::users::UserService;
use std::{path::PathBuf, sync::Arc};

fn reference() -> Value {
    let output=std::process::Command::new("bun").current_dir(concat!(env!("CARGO_MANIFEST_DIR"),"/../.."))
        .args(["--no-env-file","--no-install","-e",r#"
import {EMAIL_SETTINGS,CHANNEL_SETTINGS,channelSnapshots,updateEmailSettings,updateChannelSettings} from "./packages/gateway/src/tools/settings-integrations.ts";
let mail,channel;
const accounts={getAccount:(user,id)=>user==="owner"&&id==="mailbox",updateAccount:(user,id,patch)=>{mail={user,id,patch}}};
const store={get:id=>id==="telegram",setConfig:(id,input)=>{channel={id,input}},list:()=>[{id:"telegram",label:"Telegram",status:"stopped",config:channel.input}]};
let issued=0;
const run=async(body,signal)=>{channel=null; const result=await updateChannelSettings(store,body,async()=>{issued++;return "123456:"+"A".repeat(32)},signal);
 const snapshot=channel?channelSnapshots(store):null;
 if(JSON.stringify([snapshot,result]).includes("123456:"))throw Error("prompt leaked");
 if(channel?.input?.token)channel.input.token="<private>";
 return {channel,result,snapshot}};
const valid=await run({id:"telegram",timeZone:"UTC",progress:true,autoApprove:false,allowedSenders:["sender"],model:"m",credential:"prompt"});
const clear=await run({id:"telegram",credential:"clear"});
const controller=new AbortController();controller.abort();
const cancel=await run({id:"telegram",notifications:false},controller.signal);
const unknown=await run({id:"unknown",credential:"prompt"});
const email=updateEmailSettings(accounts,"owner",{id:"mailbox",signatureEnabled:false,signature:"Ship",displayName:"  A  "});
const foreign=updateEmailSettings(accounts,"foreign",{id:"mailbox",signature:"X"});
console.log(JSON.stringify({schemas:{emailAccount:EMAIL_SETTINGS,channel:CHANNEL_SETTINGS},email,mail,foreign,valid,clear,cancel,unknown,issued}));
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn setup() -> (AccountTools, Connection, String) {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let user = UserService::new(&db)
        .create_user_with_hash("account-test", "hash")
        .unwrap()
        .id;
    let auth = AuthState::new(
        Connection::open_in_memory().unwrap(),
        "fixture-owner-approval-key".into(),
    )
    .unwrap();
    let channels = channels_host::native_channel_host(&auth, Arc::new(|_| {})).unwrap();
    let tools = AccountTools::new(
        auth,
        PathBuf::new(),
        #[cfg(target_os = "linux")]
        PathBuf::new(),
        SecretInputService::new(crate::time::default_clock(), 1000.0, None, None),
        UserSecretService::new("private-settings-fixture"),
        channels,
    );
    (tools, db, user)
}

fn public_result(mut value: Value) -> Value {
    // The TypeScript registry consumes this audit-only field before returning.
    assert!(
        value
            .as_object_mut()
            .unwrap()
            .shift_remove("changeFields")
            .is_some()
    );
    value
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[tokio::test]
async fn channel_patch_matches_the_live_schema_links_field_order_and_private_snapshot() {
    let expected = reference();
    let definitions = schema::definitions();
    for key in ["channel", "emailAccount"] {
        assert_eq!(
            definitions[1]["parameters"]["properties"][key],
            expected["schemas"][key]
        );
    }
    let (tools, db, owner) = setup();
    let args = json!({"channel":{"id":"telegram","timeZone":"UTC","progress":true,"autoApprove":false,
        "allowedSenders":["sender"],"model":"m","credential":"prompt"}});
    assert!(schema::valid(&args));
    assert!(tools.integration_review(&db, &owner, false, &args).is_err());
    let review = tools.integration_review(&db, &owner, true, &args).unwrap();
    assert!(review.prompt.is_some());
    let token = format!("123456:{}", "A".repeat(32));
    let saved = tools
        .save_integration(&db, &owner, &args, Some(format!("Bot token {token}.")))
        .unwrap();
    assert_eq!(
        json!(saved),
        public_result(expected["valid"]["result"].clone())
    );
    let mut snapshot = json!({});
    tools
        .integrations(&db, &owner, true, &mut snapshot)
        .unwrap();
    let row = snapshot["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "telegram")
        .unwrap();
    assert_eq!(row["hasCredential"], true);
    for (name, value) in expected["valid"]["snapshot"][0]["config"]
        .as_object()
        .unwrap()
    {
        assert_eq!(row["config"][name], *value);
    }
    assert!(row["config"].get("token").is_none());
    assert!(!snapshot.to_string().contains(&token));
    assert!(!json!(saved).to_string().contains(&token));
    assert_history(&db, &args, saved, &expected["valid"]["result"]);
    let clear = json!({"channel":{"id":"telegram","credential":"clear"}});
    let cleared = tools.save_integration(&db, &owner, &clear, None).unwrap();
    assert_eq!(
        json!(cleared),
        public_result(expected["clear"]["result"].clone())
    );
    tools
        .integrations(&db, &owner, true, &mut snapshot)
        .unwrap();
    let row = snapshot["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "telegram")
        .unwrap();
    assert_eq!(row["hasCredential"], false);
    assert_eq!(row["config"]["model"], "m");
    let missing = json!({"channel":{"id":"unknown","credential":"prompt"}});
    let Err(failure) = tools.integration_review(&db, &owner, true, &missing) else {
        panic!()
    };
    assert_eq!(json!(failure), expected["unknown"]["result"]);
    assert!(!schema::valid(
        &json!({"channel":{"id":"telegram","token":"inline"}})
    ));
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[tokio::test]
async fn owned_mail_updates_match_reference_order_and_normalization() {
    let expected = reference();
    let (tools, db, owner) = setup();
    db.execute("INSERT INTO email_accounts (id,user_id,provider,email,display_name,status,created_at,updated_at)
        VALUES ('mailbox',?1,'imap','user@example.invalid','Original','error','2026-01-02','2026-01-02')",[&owner]).unwrap();
    let args = json!({"emailAccount":{"id":"mailbox","signatureEnabled":false,"signature":"Ship","displayName":"  A  "}});
    assert!(schema::valid(&args));
    let Err(foreign) = tools.integration_review(&db, "foreign", false, &args) else {
        panic!()
    };
    assert_eq!(json!(foreign), expected["foreign"]);
    assert!(tools.integration_review(&db, &owner, false, &args).is_ok());
    let updated = tools.save_integration(&db, &owner, &args, None).unwrap();
    assert_eq!(json!(updated), public_result(expected["email"].clone()));
    assert_history(&db, &args, updated, &expected["email"]);
    let mut result = json!({});
    tools.integrations(&db, &owner, false, &mut result).unwrap();
    assert!(result.get("channels").is_none() && result.get("meetingRecording").is_none());
    for (field, v) in expected["mail"]["patch"].as_object().unwrap() {
        assert_eq!(result["emailAccounts"][0][field], *v);
    }
}

#[tokio::test]
async fn clearing_an_orphaned_token_does_not_require_a_new_endpoint() {
    let (tools, db, owner) = setup();
    let input = json!({"parakeetUrl":"http://127.0.0.1:8412","obsidianToken":"private-token"});
    let patch = serde_json::from_value::<SettingsUpdate>(input)
        .unwrap()
        .validate()
        .ok()
        .unwrap();
    assert!(matches!(
        patch.save(&db, &tools.vault, &owner).unwrap(),
        SettingsSave::Saved(_)
    ));
    let redirect = json!({"meetingRecording":{"obsidianUrl":"http://localhost:8413"}});
    assert!(
        tools
            .integration_review(&db, &owner, true, &redirect)
            .is_err()
    );
    let clear = json!({"meetingRecording":{"obsidianCredential":"clear"}});
    assert!(tools.integration_review(&db, &owner, true, &clear).is_ok());
    let saved = tools.save_integration(&db, &owner, &clear, None).unwrap();
    assert_eq!(
        json!(saved)["data"]["meetingRecording"]["hasObsidianToken"],
        false
    );
    assert!(
        tools
            .integration_review(&db, &owner, true, &redirect)
            .is_ok()
    );
}

fn assert_history(db: &Connection, args: &Value, mut saved: ToolResult, expected: &Value) {
    use crate::services::audit::AuditWriter;
    let writer = AuditWriter::new(db);
    let tx = db.unchecked_transaction().unwrap();
    record_change(&tx, "session & ?", "approved", args, &mut saved).unwrap();
    tx.commit().unwrap();
    let data = saved.data.unwrap();
    let links = data["destinationLinks"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0], expected["data"]["destinationLinks"][0]);
    assert_eq!(links[1]["label"], "View recorded change");
    let records = writer.get_by_session("session & ?").unwrap();
    let record = records.last().unwrap();
    assert_eq!(record.parent_action_id.as_deref(), Some("approved"));
    assert!(record.inputs.is_none() && record.outputs.is_none());
    assert_eq!(
        links[1]["href"],
        format!("/chat?sessionId=session+%26+%3F&changeId={}", record.id)
    );
    let fact = writer
        .get_recorded_change("session & ?", &record.id)
        .unwrap()
        .unwrap();
    assert_eq!(fact.tool.as_deref(), Some("settings.update"));
    assert_eq!(json!(fact.fields), expected["changeFields"]);
    assert!(
        writer
            .get_recorded_change("unrelated", &record.id)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn failed_history_insert_rolls_back_the_settings_change() {
    let (tools, db, owner) = setup();
    db.execute("INSERT INTO email_accounts (id,user_id,provider,email,display_name,status,created_at,updated_at)
        VALUES ('mailbox',?1,'imap','user@example.invalid','Original','error','2026-01-02','2026-01-02')",[&owner]).unwrap();
    db.execute_batch("CREATE TRIGGER reject_audit BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT,'unavailable'); END;").unwrap();
    let args = json!({"emailAccount":{"id":"mailbox","displayName":"Edited"}});
    {
        let tx = db.unchecked_transaction().unwrap();
        let mut result = tools.save_integration(&tx, &owner, &args, None).unwrap();
        assert!(record_change(&tx, "session", "approval", &args, &mut result).is_err());
    }
    let name: String = db
        .query_row(
            "SELECT display_name FROM email_accounts WHERE id='mailbox'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(name, "Original");
    assert!(
        crate::services::audit::AuditWriter::new(&db)
            .get_all()
            .unwrap()
            .is_empty()
    );
}
