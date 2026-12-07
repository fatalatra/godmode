use godmode_types::{CancellationReason, IsolationMode};
use serde::{Deserialize, Serialize};

pub const ARCHITECTURE_ROLE: &str = "transport-neutral command/query/event API seat";
pub const CONTRACT_VERSION: u8 = godmode_types::EventEnvelope::VERSION;
pub const COMMAND_SCHEMA_VERSION: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenProjectCommand {
    pub schema_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl OpenProjectCommand {
    pub fn current_or_explicit(root_path: Option<String>, name: Option<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            root_path,
            name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskCommand {
    pub schema_version: u8,
    pub project_id: String,
    pub title: String,
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation_mode: Option<IsolationMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_cap_micro_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_cap_micro_usd: Option<u64>,
}

impl CreateTaskCommand {
    pub fn new(
        project_id: impl Into<String>,
        title: impl Into<String>,
        instructions: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: project_id.into(),
            title: title.into(),
            instructions: instructions.into(),
            isolation_mode: None,
            hard_cap_micro_usd: None,
            soft_cap_micro_usd: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartTurnCommand {
    pub schema_version: u8,
    pub task_id: String,
    pub prompt: String,
    pub provider_id: String,
    pub model_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_cap_micro_usd: Option<u64>,
    pub preflight_estimate_micro_usd: u64,
}

impl StartTurnCommand {
    pub fn mock(task_id: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            task_id: task_id.into(),
            prompt: prompt.into(),
            provider_id: "mock".to_string(),
            model_id: "mock-small".to_string(),
            hard_cap_micro_usd: Some(1_000_000),
            preflight_estimate_micro_usd: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelTurnCommand {
    pub schema_version: u8,
    pub turn_id: String,
    pub reason: CancellationReason,
}

impl CancelTurnCommand {
    pub fn user(turn_id: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            turn_id: turn_id.into(),
            reason: CancellationReason::UserCancel,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsQuery {
    pub schema_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub after_sequence: u64,
    #[serde(default = "default_event_limit")]
    pub limit: usize,
}

impl EventsQuery {
    pub fn since(after_sequence: u64) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: None,
            after_sequence,
            limit: default_event_limit(),
        }
    }
}

fn default_event_limit() -> usize {
    512
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageQuery {
    pub schema_version: u8,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

impl UsageQuery {
    pub fn for_project(project_id: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: project_id.into(),
            task_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWorktreeQuery {
    pub schema_version: u8,
    pub task_id: String,
}

impl TaskWorktreeQuery {
    pub fn for_task(task_id: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            task_id: task_id.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceReadQuery {
    pub schema_version: u8,
    pub evidence_id: String,
}

impl EvidenceReadQuery {
    pub fn for_evidence(evidence_id: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            evidence_id: evidence_id.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInventoryQuery {
    pub schema_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

impl ProviderInventoryQuery {
    pub fn for_project(project_id: impl Into<String>) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: Some(project_id.into()),
        }
    }

    pub fn global() -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSelectionCommand {
    pub schema_version: u8,
    pub project_id: String,
    pub provider_id: String,
    pub model_id: String,
}

impl ProviderSelectionCommand {
    pub fn new(
        project_id: impl Into<String>,
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: COMMAND_SCHEMA_VERSION,
            project_id: project_id.into(),
            provider_id: provider_id.into(),
            model_id: model_id.into(),
        }
    }
}

/// Machine-readable discovery detail. This is diagnostic detail layered on the
/// canonical ProviderHealthStatus; it is not a replacement provider state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderDiscoveryDetail {
    ModelsReady,
    NoUsableModels,
    EndpointUnreachable,
    MalformedResponse,
    ErrorResponse,
    StaticInventory,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSelection {
    pub provider_id: String,
    pub model_id: String,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInventoryEntry {
    pub provider_id: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    pub health: godmode_providers::HealthReport,
    pub discovery_detail: ProviderDiscoveryDetail,
    pub models: Vec<godmode_providers::ModelDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_model_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInventorySnapshot {
    pub schema_version: u8,
    pub generated_at: chrono::DateTime<chrono::Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<ProviderSelection>,
    pub entries: Vec<ProviderInventoryEntry>,
}

#[allow(clippy::result_large_err)]
pub fn validate_command_schema(schema_version: u8) -> Result<(), godmode_types::ErrorEnvelope> {
    if schema_version == COMMAND_SCHEMA_VERSION {
        Ok(())
    } else {
        Err(godmode_types::ErrorEnvelope::new(
            "unsupported-command-schema",
            godmode_types::ErrorKind::Validation,
            format!(
                "command schema version {schema_version} is not supported; expected {COMMAND_SCHEMA_VERSION}"
            ),
            false,
        ))
    }
}
