use super::{
    OperationError, SECRET_TYPE, SaveSecretParams, UserSecretService,
    voice_profile::{VoiceEmbedding, VoiceProfile},
};
use base64::{Engine, alphabet, engine::GeneralPurpose, engine::GeneralPurposeConfig};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SECRET_KEY: &str = "participant-voices";
const MAX_START: f64 = 7200.0 - 4.0;
const MAX_PENDING: usize = 12;
const MAX_PROFILES: usize = 100;
const SAMPLE_BYTES: usize = 4 * 16_000 * 2;
const PCM_BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParticipantProfile {
    id: String,
    name: Option<String>,
    recorded_at: String,
    #[serde(serialize_with = "js_number")]
    start: f64,
}

fn js_number<S: serde::Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    let text = if value.is_finite() {
        ryu_js::Buffer::new().format(*value).to_owned()
    } else {
        "null".into()
    };
    let raw = serde_json::value::RawValue::from_string(text).unwrap();
    serde::Serialize::serialize(&raw, serializer)
}

#[derive(Deserialize, Serialize)]
struct StoredProfile {
    #[serde(flatten)]
    profile: ParticipantProfile,
    embedding: VoiceEmbedding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pcm: Option<String>,
}

pub(crate) struct ParticipantVoices<'a> {
    pub db: &'a Connection,
    pub secrets: &'a UserSecretService,
    pub owner: &'a str,
}

impl ParticipantVoices<'_> {
    fn read(&self) -> Result<Vec<StoredProfile>, OperationError> {
        let stored = self
            .secrets
            .get_value(self.db, Some(self.owner), SECRET_TYPE, SECRET_KEY)?;
        Ok(stored
            .map(|value| serde_json::from_str(&value))
            .transpose()?
            .unwrap_or_default())
    }

    fn write(&self, profiles: &[StoredProfile]) -> Result<(), OperationError> {
        self.secrets.save(
            self.db,
            SaveSecretParams {
                user_id: Some(self.owner.to_owned()),
                r#type: SECRET_TYPE.into(),
                key: SECRET_KEY.into(),
                label: "Meeting voice profiles".into(),
                value: serde_json::to_string(profiles)?,
            },
        )?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<ParticipantProfile>, OperationError> {
        Ok(self
            .read()?
            .into_iter()
            .map(|stored| stored.profile)
            .collect())
    }

    pub fn sample(&self, id: &str) -> Result<Option<Vec<u8>>, OperationError> {
        let pcm = self
            .read()?
            .into_iter()
            .find(|stored| stored.profile.id == id)
            .and_then(|stored| stored.pcm)
            .and_then(|pcm| decode_pcm(&pcm));
        Ok(pcm.map(wav))
    }

    pub(super) fn remember(
        &self,
        owner: &VoiceProfile,
        recorded_at: &str,
        candidates: &Value,
    ) -> Result<(), OperationError> {
        if !owner.guest_enrollment_ready() {
            return Ok(());
        }
        let Some(candidates) = candidates
            .as_array()
            .filter(|items| items.len() <= MAX_PENDING)
        else {
            return Ok(());
        };
        let mut profiles = self.read()?;
        let count = profiles.len();
        let mut pending = profiles
            .iter()
            .filter(|stored| stored.profile.name.is_none())
            .count();
        for candidate in candidates {
            if profiles.len() >= MAX_PROFILES || pending >= MAX_PENDING {
                break;
            }
            if let Some(profile) = candidate_profile(candidate, owner, recorded_at, &profiles) {
                profiles.push(profile);
                pending += 1;
            }
        }
        if profiles.len() != count {
            self.write(&profiles)?;
        }
        Ok(())
    }

    pub fn update(&self, id: &str, name: Option<String>) -> Result<bool, OperationError> {
        let mut profiles = self.read()?;
        let Some(index) = profiles.iter().position(|stored| stored.profile.id == id) else {
            return Ok(false);
        };
        if let Some(name) = name {
            profiles[index].profile.name = Some(name);
            profiles[index].pcm = None;
        } else {
            profiles.remove(index);
        }
        self.write(&profiles)?;
        Ok(true)
    }
}

fn candidate_profile(
    candidate: &Value,
    owner: &VoiceProfile,
    recorded_at: &str,
    profiles: &[StoredProfile],
) -> Option<StoredProfile> {
    let start = candidate["start"]
        .as_f64()
        .filter(|start| (0.0..=MAX_START).contains(start))?;
    let embeddings = candidate["embeddings"]
        .as_array()
        .filter(|items| (2..=15).contains(&items.len()))?;
    let pcm = candidate["pcm"].as_str()?;
    decode_pcm(pcm)?;
    let samples = embeddings
        .iter()
        .map(|embedding| {
            VoiceEmbedding::parse(embedding).filter(|sample| owner.allows_guest(sample))
        })
        .collect::<Option<Vec<_>>>()?;
    let first = &samples[0];
    if samples
        .iter()
        .any(|sample| first.similarity(sample).is_none_or(|score| score < 0.78))
        || profiles.iter().any(|profile| {
            samples.iter().any(|sample| {
                profile
                    .embedding
                    .similarity(sample)
                    .is_some_and(|score| score >= 0.60)
            })
        })
    {
        return None;
    }
    let embedding = samples.into_iter().next()?;
    Some(StoredProfile {
        profile: ParticipantProfile {
            id: uuid::Uuid::new_v4().to_string(),
            name: None,
            recorded_at: recorded_at.to_owned(),
            start,
        },
        embedding,
        pcm: Some(pcm.to_owned()),
    })
}

fn decode_pcm(encoded: &str) -> Option<Vec<u8>> {
    if encoded.len() != SAMPLE_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let pcm = PCM_BASE64.decode(encoded).ok()?;
    (pcm.len() == SAMPLE_BYTES).then_some(pcm)
}

fn wav(pcm: Vec<u8>) -> Vec<u8> {
    let mut wav = Vec::with_capacity(44 + SAMPLE_BYTES);
    wav.extend(b"RIFF");
    wav.extend((SAMPLE_BYTES as u32 + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(16_000_u32.to_le_bytes());
    wav.extend(32_000_u32.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((SAMPLE_BYTES as u32).to_le_bytes());
    wav.extend(pcm);
    wav
}
