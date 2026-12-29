//! The options in shared/types/orchestration.ts. Decode shape here, and
//! leave path, tool, capacity and permission checks to run admission.
use super::OptionalField;
use crate::services::jait_models::JaitBackend;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskResources {
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub reads: OptionalField<Vec<String>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub writes: OptionalField<Vec<String>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub protects: OptionalField<Vec<String>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub protect_tests: OptionalField<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TaskWorker {
    Jait {
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        backend: OptionalField<JaitBackend>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        model: OptionalField<String>,
    },
    Acp {
        provider_id: String,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        model: OptionalField<String>,
    },
    Agent {
        agent_id: String,
    },
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationGate {
    pub id: String,
    pub label: String,
    pub check: VerificationCheck,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub required: OptionalField<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum VerificationCheck {
    Command {
        command: String,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        timeout_seconds: OptionalField<serde_json::Number>,
    },
    Artifact {
        path: String,
    },
    Content {
        path: String,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        contains: OptionalField<Vec<String>>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        not_contains: OptionalField<Vec<String>>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        matches: OptionalField<String>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        min_bytes: OptionalField<serde_json::Number>,
    },
    Json {
        path: String,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        schema: OptionalField<WorkflowJsonSchema>,
    },
    Review {
        criteria: String,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        paths: OptionalField<Vec<String>>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        model: OptionalField<String>,
        #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
        backend: OptionalField<JaitBackend>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SchemaType {
    Object,
    Array,
    String,
    Number,
    Integer,
    Boolean,
    Null,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SchemaLiteral {
    String(String),
    Number(serde_json::Number),
    Boolean(bool),
    Null,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct WorkflowJsonSchema {
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub r#type: OptionalField<SchemaType>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub required: OptionalField<Vec<String>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub properties: OptionalField<BTreeMap<String, WorkflowJsonSchema>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub items: OptionalField<Box<WorkflowJsonSchema>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub r#enum: OptionalField<Vec<SchemaLiteral>>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub min_items: OptionalField<serde_json::Number>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub max_items: OptionalField<serde_json::Number>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub min_length: OptionalField<serde_json::Number>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub max_length: OptionalField<serde_json::Number>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub minimum: OptionalField<serde_json::Number>,
    #[serde(default, skip_serializing_if = "OptionalField::is_missing")]
    pub maximum: OptionalField<serde_json::Number>,
}
