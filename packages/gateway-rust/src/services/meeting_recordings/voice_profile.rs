//! The encrypted meeting settings store only the owner's enrollment profile.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_RECENT_SAMPLES: usize = 24;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct VoiceProfile {
    pub(super) enrollment_id: String,
    pub(super) label: String,
    pub(super) samples: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    average: Option<Vec<f64>>,
    recent: Vec<String>,
}

impl VoiceProfile {
    pub(super) fn new(label: String) -> Self {
        Self {
            enrollment_id: uuid::Uuid::new_v4().to_string(),
            label,
            samples: 0,
            model: None,
            anchor: None,
            average: None,
            recent: Vec::new(),
        }
    }

    pub(super) fn guest_enrollment_ready(&self) -> bool {
        self.samples >= 3
            && self.model.as_ref().is_some_and(|model| !model.is_empty())
            && self.anchor.is_some()
            && self.average.is_some()
    }

    pub(super) fn allows_guest(&self, sample: &VoiceEmbedding) -> bool {
        let Self {
            model: Some(model),
            anchor: Some(anchor),
            average: Some(average),
            ..
        } = self
        else {
            return false;
        };
        sample.model == *model
            && sample.vector.len() == anchor.len()
            && sample.vector.len() == average.len()
            && cosine(&sample.vector, anchor) < 0.45
            && cosine(&sample.vector, average) < 0.45
    }

    pub(super) fn matching_reference(&self) -> Option<(&str, String)> {
        if self.samples < 3 {
            return None;
        }
        let vector = self.average.as_ref()?;
        let bytes: Vec<_> = vector
            .iter()
            .flat_map(|value| (*value as f32).to_le_bytes())
            .collect();
        Some((
            self.model.as_deref().filter(|model| !model.is_empty())?,
            STANDARD.encode(bytes),
        ))
    }

    pub(super) fn learn(&mut self, sample: VoiceEmbedding, digest: String) -> bool {
        if self.recent.contains(&digest) {
            return false;
        }
        if self.model.as_ref() != Some(&sample.model) {
            self.samples = 0;
            self.anchor = None;
            self.average = None;
        }
        if let (Some(anchor), Some(average)) = (&self.anchor, &self.average)
            && (cosine(anchor, &sample.vector) < 0.65 || cosine(average, &sample.vector) < 0.70)
        {
            return false;
        }
        let weight = self.samples.min(20) as f64;
        let average = self.average.as_ref().and_then(|average| {
            (average.len() == sample.vector.len())
                .then(|| {
                    average
                        .iter()
                        .zip(&sample.vector)
                        .map(|(old, new)| new + weight * old)
                        .collect()
                })
                .and_then(normalize)
        });
        self.model = Some(sample.model);
        self.anchor.get_or_insert_with(|| sample.vector.clone());
        self.average = Some(average.unwrap_or(sample.vector));
        self.samples = self.samples.saturating_add(1);
        self.recent.push(digest);
        if self.recent.len() > MAX_RECENT_SAMPLES {
            self.recent.drain(..self.recent.len() - MAX_RECENT_SAMPLES);
        }
        true
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct VoiceEmbedding {
    model: String,
    vector: Vec<f64>,
}

impl VoiceEmbedding {
    pub(super) fn similarity(&self, other: &Self) -> Option<f64> {
        (self.model == other.model).then(|| cosine(&self.vector, &other.vector))
    }

    pub(super) fn parse(value: &Value) -> Option<Self> {
        let model = value["model"].as_str()?;
        if model.len() != 64
            || !model
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let values = value["vector"].as_array()?;
        if !(16..=1024).contains(&values.len()) {
            return None;
        }
        let vector = values
            .iter()
            .map(Value::as_f64)
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            model: model.to_owned(),
            vector: normalize(vector)?,
        })
    }
}

fn normalize(mut vector: Vec<f64>) -> Option<Vec<f64>> {
    let scale = vector.iter().copied().map(f64::abs).fold(0.0, f64::max);
    if scale == 0.0 || !scale.is_finite() {
        return None;
    }
    // Scale before squaring and restore the original magnitude after the sum.
    // This avoids intermediate underflow for subnormal components.
    let mut sum = 0.0;
    let mut correction = 0.0;
    for component in &vector {
        let scaled = component / scale;
        let contribution = scaled * scaled - correction;
        let next = sum + contribution;
        correction = (next - sum) - contribution;
        sum = next;
    }
    let norm = sum.sqrt() * scale;
    if !norm.is_finite() || norm <= 0.0 {
        return None;
    }
    vector.iter_mut().for_each(|component| *component /= norm);
    Some(vector)
}

fn cosine(left: &[f64], right: &[f64]) -> f64 {
    if left.len() != right.len() {
        return -1.0;
    }
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}
