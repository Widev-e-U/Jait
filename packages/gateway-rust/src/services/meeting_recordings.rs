//! Owner-configured meeting integration. The HTTP client only contacts validated
//! local endpoints and never follows redirects or uses an environment proxy.
use crate::{
    db::worker::OperationError,
    services::user_secrets::{SaveSecretParams, UserSecretService},
    text::{js_trim, js_whitespace},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, RequestBuilder, Response};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{net::Ipv4Addr, time::Duration};
use url::{Host, Url};

const SECRET_TYPE: &str = "meeting-recording";
const SECRET_KEY: &str = "configuration";
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const UPLOAD_CHUNK: usize = 512 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSettings {
    parakeet_url: String,
    nemotron_url: String,
    nemotron_model: String,
    obsidian_url: String,
    obsidian_vault: String,
}

impl Default for MeetingSettings {
    fn default() -> Self {
        Self {
            parakeet_url: String::new(),
            nemotron_url: String::new(),
            nemotron_model: "nemotron".into(),
            obsidian_url: String::new(),
            obsidian_vault: String::new(),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingConfiguration {
    #[serde(flatten)]
    settings: MeetingSettings,
    obsidian_token: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSetup<'a> {
    #[serde(flatten)]
    settings: &'a MeetingSettings,
    has_obsidian_token: bool,
    configured: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    #[serde(flatten)]
    settings: MeetingSettings,
    #[serde(default, deserialize_with = "optional_token")]
    obsidian_token: Option<String>,
}

fn optional_token<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

pub enum SettingsValidation {
    Invalid,
    Endpoint,
}

impl SettingsUpdate {
    pub fn validate(mut self) -> Result<Self, SettingsValidation> {
        for value in [
            &mut self.settings.parakeet_url,
            &mut self.settings.nemotron_url,
            &mut self.settings.nemotron_model,
            &mut self.settings.obsidian_url,
            &mut self.settings.obsidian_vault,
        ] {
            *value = js_trim(value).to_owned();
            if value.encode_utf16().count() > 500 {
                return Err(SettingsValidation::Invalid);
            }
        }
        if let Some(token) = &mut self.obsidian_token {
            *token = js_trim(token).to_owned();
            if token.len() > 2000 || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err(SettingsValidation::Invalid);
            }
        }
        for url in [
            &self.settings.parakeet_url,
            &self.settings.nemotron_url,
            &self.settings.obsidian_url,
        ] {
            if !url.is_empty() && endpoint(url).is_none() {
                return Err(SettingsValidation::Endpoint);
            }
        }
        Ok(self)
    }

    pub fn save(
        self,
        db: &Connection,
        secrets: &UserSecretService,
        owner: &str,
    ) -> Result<MeetingConfiguration, OperationError> {
        let obsidian_token = match self.obsidian_token {
            Some(token) => token,
            None => MeetingConfiguration::load(db, secrets, owner)?.obsidian_token,
        };
        let configuration = MeetingConfiguration {
            settings: self.settings,
            obsidian_token,
        };
        secrets.save(
            db,
            SaveSecretParams {
                user_id: Some(owner.to_owned()),
                r#type: SECRET_TYPE.into(),
                key: SECRET_KEY.into(),
                label: "Meeting recording settings".into(),
                value: serde_json::to_string(&configuration)?,
            },
        )?;
        Ok(configuration)
    }
}

impl MeetingConfiguration {
    pub fn load(
        db: &Connection,
        secrets: &UserSecretService,
        owner: &str,
    ) -> Result<Self, OperationError> {
        Ok(
            match secrets.get_value(db, Some(owner), SECRET_TYPE, SECRET_KEY)? {
                Some(stored) => serde_json::from_str(&stored)?,
                None => Self::default(),
            },
        )
    }

    pub fn setup(&self) -> MeetingSetup<'_> {
        MeetingSetup {
            settings: &self.settings,
            has_obsidian_token: !self.obsidian_token.is_empty(),
            configured: self.configured(),
        }
    }

    pub fn configured(&self) -> bool {
        [
            &self.settings.parakeet_url,
            &self.settings.nemotron_url,
            &self.settings.nemotron_model,
            &self.settings.obsidian_url,
            &self.settings.obsidian_vault,
            &self.obsidian_token,
        ]
        .iter()
        .all(|value| !value.is_empty())
    }
}

fn endpoint(value: &str) -> Option<Url> {
    let (scheme, _) = value.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || value.encode_utf16().count() > 500
    {
        return None;
    }
    let mut url = Url::parse(value).ok()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.port()?;
    match url.host()? {
        Host::Domain("localhost") => url.set_host(Some("127.0.0.1")).ok()?,
        Host::Ipv4(ip) if local_ipv4(ip) => {}
        Host::Ipv6(ip)
            if ip.is_unique_local()
                || ip.is_loopback()
                || ip.to_ipv4_mapped().is_some_and(local_ipv4) => {}
        _ => return None,
    }
    Some(url)
}

fn local_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_loopback() || matches!(ip.octets(), [100, 64..=127, _, _])
}

fn service_url(base: &str, path: &str) -> Option<Url> {
    let validated = endpoint(base)?;
    Url::parse(&format!(
        "{}{path}",
        validated.as_str().trim_end_matches('/')
    ))
    .ok()
}

pub fn local_client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .build()
}

async fn successful(request: RequestBuilder, timeout_secs: u64) -> Option<Response> {
    let response = request
        .timeout(Duration::from_secs(timeout_secs))
        .send()
        .await
        .ok()?;
    response.status().is_success().then_some(response)
}

async fn bounded_json(mut response: Response) -> Option<Value> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > RESPONSE_LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).ok()
}

pub async fn connection_checks(
    client: &Client,
    configuration: &MeetingConfiguration,
) -> [Value; 3] {
    let parakeet = async {
        let url = service_url(&configuration.settings.parakeet_url, "/health")?;
        let response = successful(client.get(url), 10).await?;
        Some(crate::services::calendar::truthy(
            &bounded_json(response).await?["ready"],
        ))
    };
    let nemotron = async {
        let url = service_url(&configuration.settings.nemotron_url, "/models")?;
        let response = successful(client.get(url), 10).await?;
        let value = bounded_json(response).await?;
        Some(
            value["data"]
                .as_array()?
                .iter()
                .any(|model| model["id"] == configuration.settings.nemotron_model),
        )
    };
    let obsidian = async {
        let url = service_url(&configuration.settings.obsidian_url, "/vault/Meetings/")?;
        successful(
            client.get(url).bearer_auth(&configuration.obsidian_token),
            10,
        )
        .await
        .map(|_| true)
    };
    let (parakeet, nemotron, obsidian) = tokio::join!(parakeet, nemotron, obsidian);
    [
        serde_json::json!({"service":"Parakeet","ok":parakeet.unwrap_or(false)}),
        serde_json::json!({"service":"Nemotron","ok":nemotron.unwrap_or(false)}),
        serde_json::json!({"service":"Obsidian","ok":obsidian.unwrap_or(false)}),
    ]
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAudio {
    audio: String,
    mime_type: String,
}

impl PreviewAudio {
    pub fn decode(self) -> Option<(Vec<u8>, String)> {
        if !matches!(self.mime_type.as_str(), "audio/wav" | "audio/aac")
            || !(4..=UPLOAD_CHUNK.div_ceil(3) * 4).contains(&self.audio.len())
        {
            return None;
        }
        let format = base64::engine::GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            STANDARD.config().with_decode_allow_trailing_bits(true),
        );
        let bytes = format.decode(self.audio).ok()?;
        (bytes.len() <= UPLOAD_CHUNK).then_some((bytes, self.mime_type))
    }
}

pub async fn preview(
    client: &Client,
    configuration: &MeetingConfiguration,
    bytes: Vec<u8>,
    mime: String,
) -> Option<Vec<Value>> {
    let url = service_url(&configuration.settings.parakeet_url, "/transcribe")?;
    let response = successful(
        client.post(url).header("content-type", mime).body(bytes),
        15,
    )
    .await?;
    let data = bounded_json(response).await?;
    let segments = data["segments"].as_array()?;
    if segments.len() > 80 {
        return None;
    }
    let mut output = Vec::new();
    for segment in segments {
        let start = segment["start"].as_f64()?;
        let text = segment["text"].as_str()?;
        if !(0.0..=20.0).contains(&start) || text.encode_utf16().count() > 4000 {
            return None;
        }
        let line = text
            .split(js_whitespace)
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !line.is_empty() {
            output.push(serde_json::json!({"start":segment["start"],"text":line}));
        }
    }
    Some(output)
}
