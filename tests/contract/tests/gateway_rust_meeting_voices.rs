#[path = "../src/internal_driver.rs"]
mod internal_driver;
#[path = "../../../packages/gateway-rust/src/services/meeting_recordings/participant_voices.rs"]
mod participant_voices;
#[path = "../../../packages/gateway-rust/src/services/meeting_recordings/voice_profile.rs"]
mod voice_profile;

use base64::{Engine, engine::general_purpose::STANDARD};
use jait_gateway::{
    db::{self, worker::OperationError},
    services::user_secrets::{SaveSecretParams, UserSecretService},
};
use participant_voices::ParticipantVoices;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use voice_profile::{VoiceEmbedding, VoiceProfile};

const SECRET_TYPE: &str = "meeting-recording";
const RECORDED_AT: &str = "2026-12-01T10:00:00.000Z";

fn reference(call: Value) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = root
        .join(".jait/artifacts/gateway-rust/meeting-voices")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    internal_driver::call(&root, &dir, json!({"version":1,"calls":[call]}), &|| false).unwrap()[0]
        .clone()
}

fn axis(model: &str, position: usize) -> Value {
    let mut vector = [0.0; 16];
    vector[position] = 1.0;
    json!({"model":model,"vector":vector})
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn matches_number_tree(actual: &Value, expected: &Value) {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!((a - b).abs() <= 2e-15, "{a} differs from {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                matches_number_tree(a, b);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len());
            for (key, value) in a {
                matches_number_tree(value, &b[key]);
            }
        }
        _ => assert_eq!(actual, expected),
    }
}

#[test]
fn voice_embeddings_match_reference_validation_and_normalization() {
    let model = "a".repeat(64);
    let sparse = |value| {
        let mut vector = [0.0; 16];
        vector[..3].fill(value);
        json!({"model":model,"vector":vector})
    };
    let mut null = axis(&model, 0);
    null["vector"][1] = Value::Null;
    let candidates = [
        axis(&model, 0),
        axis(&model.to_uppercase(), 0),
        Value::Null,
        null,
        json!({"model":model,"vector":vec![1.0;15]}),
        json!({"model":model,"vector":vec![1.0;1025]}),
        sparse(0.0),
        sparse(8e307),
        sparse(f64::MAX),
        sparse(f64::from_bits(1)),
        json!({"model":model,"vector":vec![1.0;1024]}),
    ];
    let expected = reference(json!({"op":"nativemeetingvoices.parse","candidates":candidates}));
    let actual = candidates
        .iter()
        .map(|candidate| serde_json::to_value(VoiceEmbedding::parse(candidate)).unwrap())
        .collect::<Vec<_>>();
    matches_number_tree(&json!(actual), &expected);
    assert_eq!(actual[9]["vector"][0], 0.5);
}

fn snapshot(profile: &VoiceProfile) -> Value {
    let mut state = serde_json::to_value(profile).unwrap();
    let id = state
        .as_object_mut()
        .unwrap()
        .remove("enrollmentId")
        .unwrap();
    let headers = profile.matching_reference().map_or_else(
        || json!({}),
        |(model, vector)| json!({"x-jait-speaker-model":model,"x-jait-speaker-reference":vector}),
    );
    json!({"validId":uuid::Uuid::parse_str(id.as_str().unwrap()).unwrap().get_version_num()==4,
        "profile":state, "guestReady":profile.guest_enrollment_ready(), "headers":headers})
}

#[test]
fn voice_enrollment_matches_reference_for_repeats_rejection_rolling_history_and_model_reset() {
    let model = "b".repeat(64);
    let other_model = "c".repeat(64);
    let step = |sample, audio| json!({"sample":sample,"audio":audio});
    let mut steps = vec![
        step(axis(&model, 0), "a".to_owned()),
        step(axis(&model, 0), "b".to_owned()),
        step(axis(&other_model, 0), "a".to_owned()),
        step(axis(&model, 0), "c".to_owned()),
        step(axis(&model, 1), "rejected".to_owned()),
    ];
    let mut shifted = axis(&model, 0);
    shifted["vector"][1] = json!(0.3);
    steps.extend((0..26).map(|i| step(shifted.clone(), format!("take {i}"))));
    steps.push(step(axis(&other_model, 2), "reset".to_owned()));
    let expected = reference(json!({"op":"nativemeetingvoices.enrollment","steps":steps}));
    let mut profile = VoiceProfile::new("Fixture owner".into());
    let enrollment = profile.enrollment_id.clone();
    let initial = snapshot(&profile);
    let results = steps
        .iter()
        .map(|step| {
            let changed = profile.learn(
                VoiceEmbedding::parse(&step["sample"]).unwrap(),
                digest(step["audio"].as_str().unwrap()),
            );
            assert_eq!(profile.enrollment_id, enrollment);
            let mut value = snapshot(&profile);
            value["changed"] = json!(changed);
            value
        })
        .collect::<Vec<_>>();
    matches_number_tree(&json!({"initial":initial,"outcomes":results}), &expected);
    assert_eq!(results[2]["changed"], false);
    assert_eq!(results[3]["guestReady"], true);
    assert_eq!(results[4]["changed"], false);
    assert_eq!(
        results[30]["profile"]["recent"].as_array().unwrap().len(),
        24
    );
    assert_eq!(results[31]["profile"]["samples"], 1);
}

fn without_ids(mut rows: Value) -> Value {
    for row in rows.as_array_mut().unwrap() {
        let id = row.as_object_mut().unwrap().remove("id").unwrap();
        assert_eq!(
            uuid::Uuid::parse_str(id.as_str().unwrap())
                .unwrap()
                .get_version_num(),
            4
        );
    }
    rows
}

#[test]
fn guest_voice_profiles_match_reference_on_admission_wav_user_scope_and_discarding_audio() {
    let model = "a".repeat(64);
    let vector = axis(&model, 0)["vector"].clone();
    let mut profile_json = json!({"enrollmentId":"fixture","label":"Owner","samples":3,
        "recent":[],"model":model,"anchor":vector,"average":vector});
    let profile: VoiceProfile = serde_json::from_value(profile_json.clone()).unwrap();
    let expected = reference(
        json!({"op":"nativemeetingvoices.participants","owner":profile_json,"recordedAt":RECORDED_AT,"model":model}),
    );
    profile_json["samples"] = json!(2);
    let weak: VoiceProfile = serde_json::from_value(profile_json).unwrap();
    let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    let secrets = UserSecretService::new("only synthetic meeting voice fixtures");
    let voices = ParticipantVoices {
        db: &db,
        secrets: &secrets,
        owner: "owner",
    };
    let foreign_voices = ParticipantVoices {
        db: &db,
        secrets: &secrets,
        owner: "foreign",
    };
    let mut pcm = STANDARD.encode(vec![0x53; 128_000]);
    assert!(pcm.ends_with("M="));
    pcm.replace_range(pcm.len() - 2.., "N=");
    let guest = json!({"embeddings":[axis(&model,1),axis(&model,1)],"start":5.25,"pcm":pcm});
    voices
        .remember(&weak, RECORDED_AT, &json!([guest]))
        .unwrap();
    let before_enrollment = voices.list().unwrap();
    let mut invalid_pcm = guest.clone();
    invalid_pcm["pcm"] = json!(&pcm[1..]);
    let mut invalid_start = guest.clone();
    invalid_start["start"] = json!(7196.25);
    let mut owner_candidate = guest.clone();
    owner_candidate["embeddings"] = json!([axis(&model, 0), axis(&model, 0)]);
    let mut inconsistent = guest.clone();
    inconsistent["embeddings"][1] = axis(&model, 2);
    let mut duplicate = guest.clone();
    duplicate["start"] = json!(7);
    voices
        .remember(
            &profile,
            RECORDED_AT,
            &json!([
                invalid_pcm,
                invalid_start,
                owner_candidate,
                inconsistent,
                guest,
                duplicate
            ]),
        )
        .unwrap();
    let initial = serde_json::to_value(voices.list().unwrap()).unwrap();
    let id = initial[0]["id"].as_str().unwrap().to_owned();
    let sample = voices.sample(&id).unwrap().unwrap();
    let foreign = json!({"rows":foreign_voices.list().unwrap(),"sample":foreign_voices.sample(&id).unwrap().is_some(),
        "updated":foreign_voices.update(&id,Some("Foreign".into())).unwrap()});
    let updated = voices.update(&id, Some("Fixture guest".into())).unwrap();
    let named = without_ids(serde_json::to_value(voices.list().unwrap()).unwrap());
    let sample_after_name = voices.sample(&id).unwrap().is_some();
    let deleted = voices.update(&id, None).unwrap();
    let actual = json!({"beforeEnrollment":before_enrollment,"initial":without_ids(initial),"foreign":foreign,
        "updated":updated,"named":named,"sampleAfterName":sample_after_name,"deleted":deleted,"final":voices.list().unwrap(),
        "sample":{"length":sample.len(),"sha256":digest(&sample)}});
    assert_eq!(actual, expected);
}

#[test]
fn saved_meeting_notes_match_reference_search_utf16_pages_and_revision_guards() {
    use jait_gateway::services::meeting_notes::MeetingNotes;
    use std::path::Path;

    let database = jait_gateway::db::open_database(Path::new(":memory:")).unwrap();
    jait_gateway::db::migrate_database(&database).unwrap();
    let id = "00000000-0000-4000-8000-000000000001";
    let missing = "00000000-0000-4000-8000-000000000000";
    let seed = format!("INSERT INTO users (id, username, password_hash, created_at, updated_at)
            VALUES ('owner', 'owner', 'fixture', 'old', 'old'), ('outsider', 'other', 'fixture', 'old', 'old');
        INSERT INTO meeting_notes (user_id, id, path, started_at, markdown)
            VALUES ('owner', '{id}', 'b.md', '2026-03-02', 'a🌱bz'),
                   ('owner', '00000000-0000-4000-8000-000000000002', 'a.md', '2026-03-01', 'Percent %_MARK match'),
                   ('owner', '00000000-0000-4000-8000-000000000003', 'a.md', '2026-03-03', 'Percent Xmark differs'),
                   ('outsider', '00000000-0000-4000-8000-000000000004', 'c.md', '2026-03-04', 'Percent %_MARK private');");
    database.execute_batch(&seed).unwrap();
    let notes = MeetingNotes::new(&database);
    let windows = [(0, 2), (3, 5), (2, 1), (1, 0), (2, 0), (99, 1)];
    let pages: Vec<_> = windows
        .into_iter()
        .map(|(offset, limit)| {
            serde_json::to_string(
                &notes
                    .read_page("owner", id, offset, limit)
                    .unwrap()
                    .unwrap(),
            )
            .unwrap()
        })
        .collect();
    let initial = notes.read("owner", id).unwrap();
    let out_of_scope = notes.read("outsider", id).unwrap();
    let other_write = notes.update("outsider", id, "foreign", 1).unwrap();
    let edit = notes
        .update("owner", id, "Revised", 1)
        .unwrap()
        .map(|revision| json!({"revision":revision}));
    let stale = notes.update("owner", id, "stale", 1).unwrap();
    let actual = json!({
        "initial": initial, "pages": pages, "outOfScope": out_of_scope, "otherWrite": other_write,
        "edit": edit, "stale": stale,
        "missing": notes.read_page("owner", missing, 0, 1).unwrap().map(|page| serde_json::to_string(&page).unwrap()),
        "updated": notes.read("owner", id).unwrap(), "all": notes.list("owner", -1, 0, "").unwrap(),
        "page": notes.list("owner", 1, 1, "").unwrap(), "search": notes.list("owner", -1, 0, "%_MaRk").unwrap(),
        "ownOnly": notes.list("outsider", -1, 0, "").unwrap(),
    });
    let expected = reference(json!({
        "op":"nativemeetingvoices.notes", "seed":seed,
        "specs":{"owner":"owner","outsider":"outsider","id":id,"missing":missing},
    }));
    assert_eq!(actual["updated"]["revision"], 2);
    assert_eq!(actual["search"].as_array().unwrap().len(), 1);
    assert_eq!(actual, expected);
}
