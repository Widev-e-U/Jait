//! Exercise the public configuration and prompt contracts against the current
//! TypeScript implementation with synthetic credentials and a local database.
use super::*;
use serde_json::json;
use std::sync::Mutex;

fn reference(program: &str, input: &Value) -> Value {
    let output = std::process::Command::new("bun")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "--no-env-file",
            "--no-install",
            "-e",
            program,
            &input.to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture() -> (Connection, UserSecretService, String) {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let owner = UserService::new(&db)
        .create_user_with_hash("meeting-owner", "hash")
        .unwrap()
        .id;
    (db, UserSecretService::new("local-fixture"), owner)
}

fn update(
    db: &Connection,
    secrets: &UserSecretService,
    owner: &str,
    input: Value,
) -> Result<SettingsSave, u16> {
    let patch: SettingsUpdate = serde_json::from_value(input).map_err(|_| 400_u16)?;
    let checked = patch.validate().map_err(|_| 400_u16)?;
    Ok(checked.save(db, secrets, owner).unwrap())
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn current_settings_match_the_reference_and_keep_secrets_private() {
    let inputs = json!([
        {"parakeetUrl":"  http://localhost:8500/  ","obsidianUrl":"http://127.0.0.1:8800","obsidianVault":" notes ","obsidianToken":" private-token ","dictationVoiceLabel":"  Kai "},
        {"parakeetUrl":"http://127.0.0.1:8500"},
        {"parakeetUrl":"http://localhost:8500","dictationVoiceLabel":"Kay"},
        {"parakeetUrl":"http://localhost:8501"},
        {"parakeetUrl":"http://localhost:8501","obsidianToken":"","dictationVoiceLabel":""},
        {"parakeetUrl":"http://localhost:8501","dictationVoiceLabel":"bad:label"},
        {"parakeetUrl":"http://localhost:8501","obsidianToken":null},
        {"parakeetUrl":"http://localhost:8501","obsidianToken":"bad token"},
        {"parakeetUrl":"","dictationVoiceLabel":"Voice"},
        {"parakeetUrl":""},
        {"parakeetUrl":"\u{feff}http://[::1]:8501/"},
        {"parakeetUrl":"https://127.0.0.1:8080","dictationVoiceLabel":"🙂".repeat(41)},
        {"parakeetUrl":"http://localhost:8501","obsidianVault":"🙂".repeat(251)},
        {"parakeetUrl":"http://localhost:8501","dictationVoiceLabel":"🙂".repeat(80)},
        {"parakeetUrl":"http://localhost:8501","dictationVoiceLabel":"🙂".repeat(81)},
        {"parakeetUrl":"http://localhost:8501","obsidianVault":"🙂".repeat(500)},
        {"parakeetUrl":"http://localhost:8501","obsidianVault":"🙂".repeat(501)},
        {"parakeetUrl":format!("http://localhost:8501/{}", "🙂".repeat(240))},
        {"parakeetUrl":"https://example.test:8501/private"},
        {"parakeetUrl":"http://localhost:8501?secret=yes"},
        {"parakeetUrl":"http://u:p@localhost:8501"},
        {"parakeetUrl":"http://localhost"},
        {"parakeetUrl":"http://100.64.0.2:8500","obsidianToken":"x".repeat(2001)}
    ]);
    let expected = reference(
        r#"
import {readMeetingConfiguration,meetingSettingsSchema,patchMeetingConfiguration} from "./packages/gateway/src/meetings/configuration.ts";
let stored;
const secrets={
  getValue(owner,type,key){
    if(owner!=="owner" || type!=="meeting-recording" || key!=="configuration") throw Error("wrong scope");
    return stored;
  },
  save({userId,type,key,label,value}){
    if(userId!=="owner" || type!=="meeting-recording" || key!=="configuration" || label!=="Meeting recording settings") throw Error("bad save");
    stored=value;
  }
};
const result=JSON.parse(process.argv[1]).map(input=>{
  const before=readMeetingConfiguration(secrets,"owner");
  const parsed=meetingSettingsSchema.safeParse(input);
  if(!parsed.success) return 400;
  const result=patchMeetingConfiguration(secrets,"owner",parsed.data);
  if(result.status) return result.status;
  const after=readMeetingConfiguration(secrets,"owner");
  return [result.setup,!!after.voiceProfile,after.voiceProfile?.enrollmentId===before.voiceProfile?.enrollmentId];
});
console.log(JSON.stringify(result));
"#,
        &inputs,
    );
    let (db, secrets, owner) = fixture();
    let mut actual = vec![];
    for input in inputs.as_array().unwrap() {
        let before = MeetingConfiguration::load(&db, &secrets, &owner).unwrap();
        let outcome = match update(&db, &secrets, &owner, input.clone()) {
            Err(code) => json!(code),
            Ok(SettingsSave::MissingParakeet) => json!(400),
            Ok(SettingsSave::Saved(after)) => {
                let mut setup = json!(after.setup());
                assert!(setup.get("obsidianToken").is_none());
                assert!(!setup.to_string().contains("private-token"));
                // Two local-only legacy controls remain readable by older clients.
                let map = setup.as_object_mut().unwrap();
                assert_eq!(map.remove("nemotronUrl"), Some(json!("")));
                assert_eq!(map.remove("nemotronModel"), Some(json!("nemotron")));
                let id = |c: &MeetingConfiguration| {
                    c.voice_profile.as_ref().map(|p| p.enrollment_id.clone())
                };
                let saved = MeetingConfiguration::load(&db, &secrets, &owner).unwrap();
                assert_eq!(json!(saved), json!(after));
                let encrypted: String = db
                    .query_row("SELECT encrypted_value FROM user_secrets", [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert!(!encrypted.contains("private-token"));
                json!([setup, id(&after).is_some(), id(&before) == id(&after)])
            }
            _ => panic!("Unexpected settings result"),
        };
        actual.push(outcome);
    }
    assert_eq!(json!(actual), expected);
    assert!(matches!(
        MeetingConfiguration::set_voice_collection(&db, &secrets, &owner, true).unwrap(),
        SettingsSave::UntrainedVoice
    ));
}

#[test]
fn saved_settings_cannot_redirect_a_vault_token_or_silently_replace_a_local_model() {
    let (db, secrets, owner) = fixture();
    let other = UserService::new(&db)
        .create_user_with_hash("meeting-other", "hash")
        .unwrap()
        .id;
    let speech = "http://localhost:8300";
    let vault = "http://localhost:8301/vault";
    let model = "http://localhost:8302";
    let target = "http://localhost:8303/new";
    let store = |patch| update(&db, &secrets, &owner, patch).unwrap();
    assert!(matches!(
        store(
            json!({"parakeetUrl":speech,"obsidianUrl":vault,"obsidianToken":"secret","nemotronUrl":model,"nemotronModel":"local"})
        ),
        SettingsSave::Saved(_)
    ));
    assert!(matches!(
        store(json!({"parakeetUrl":speech,"obsidianUrl":target})),
        SettingsSave::ObsidianTokenConflict
    ));
    let before = MeetingConfiguration::load(&db, &secrets, &owner).unwrap();
    assert_eq!(before.settings.obsidian_url, vault);
    assert_eq!(before.obsidian_token, "secret");
    assert!(
        MeetingConfiguration::load(&db, &secrets, &other)
            .unwrap()
            .obsidian_token
            .is_empty()
    );
    let SettingsSave::Saved(same) =
        store(json!({"parakeetUrl":speech,"obsidianUrl":"http://127.0.0.1:8301/vault/"}))
    else {
        panic!()
    };
    assert_eq!(same.obsidian_token, "secret");
    assert_eq!(same.settings.nemotron_url, model);
    assert_eq!(same.settings.nemotron_model, "local");
    let SettingsSave::Saved(reset) = store(
        json!({"parakeetUrl":speech,"obsidianUrl":target,"obsidianToken":"","nemotronUrl":""}),
    ) else {
        panic!()
    };
    assert!(reset.obsidian_token.is_empty());
    assert!(!reset.has_nemotron_endpoint());
    assert!(reset.configured());
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[tokio::test]
async fn chunks_prompts_and_meeting_history_match_typescript() {
    let transcript = format!("{}\n{}\nfinal", "🙂".repeat(4950), "x".repeat(250));
    let history =
        json!([{"role":"user","content":"Topic?"},{"role":"assistant","content":"Shipping."}]);
    let input = json!([transcript, history]);
    let expected = reference(
        r##"
import {MeetingEndpoints} from "./packages/gateway/src/meetings/endpoints.ts";
const [transcript,history]=JSON.parse(process.argv[1]);
const seen=[];
const endpoints=new MeetingEndpoints({},undefined,async(messages,summary,signal)=>{
 if (signal.aborted) throw Error("already cancelled");
 seen.push([messages,summary]);
 return summary?" # Part "+seen.length+"\n# Delivery ":"  Friday  ";
});
const result=await endpoints.summarize(transcript);
const answer=await endpoints.ask("Meeting",history,"When?");
console.log(JSON.stringify([result,answer,seen]));
"##,
        &input,
    );
    let client = local_client().unwrap();
    let config: MeetingConfiguration =
        serde_json::from_value(json!({"parakeetUrl":"http://localhost:8191"})).unwrap();
    assert!(config.configured());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = calls.clone();
    let provider: MeetingCompletion = Arc::new(move |messages, summary| {
        let mut calls = log.lock().unwrap();
        calls.push(json!([messages, summary]));
        let index = calls.len();
        Box::pin(async move {
            Some(if summary {
                format!(" # Part {index}\n# Delivery ")
            } else {
                "  Friday  ".into()
            })
        })
    });
    let summary = summarize(&client, &config, &transcript, Some(&provider))
        .await
        .unwrap();
    let history: Vec<MeetingChatMessage> = serde_json::from_value(history).unwrap();
    let answer = ask_with_provider(
        &client,
        &config,
        "Meeting",
        &history,
        "When?",
        Some(&provider),
    )
    .await
    .unwrap();
    assert_eq!(calls.lock().unwrap().len(), 3);
    assert_eq!(json!([summary, answer, *calls.lock().unwrap()]), expected);
}

#[tokio::test]
async fn unavailable_empty_and_legacy_failures_never_send_a_second_request() {
    let client = local_client().unwrap();
    let modern = MeetingConfiguration::default();
    let legacy: MeetingConfiguration =
        serde_json::from_value(json!({"nemotronUrl":"invalid-legacy-endpoint"})).unwrap();
    let never: MeetingCompletion = Arc::new(|_, _| panic!("unexpected provider request"));
    assert!(
        summarize(&client, &legacy, "private", Some(&never))
            .await
            .is_none()
    );
    assert_eq!(
        summarize(&client, &modern, "", Some(&never))
            .await
            .as_deref(),
        Some("## Summary\n\nNo speech was recorded.")
    );
    for outcome in [None, Some("\u{feff}  ".to_string())] {
        let completion: MeetingCompletion = Arc::new(move |_, _| {
            let result = outcome.clone();
            Box::pin(async move { result })
        });
        assert!(
            ask_with_provider(&client, &modern, "text", &[], "?", Some(&completion))
                .await
                .is_none()
        );
    }
    assert!(
        ask_with_provider(&client, &modern, "text", &[], "?", None)
            .await
            .is_none()
    );
}
