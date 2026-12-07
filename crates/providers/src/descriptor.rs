use godmode_types::{
    CostStatus, ProviderAccountId, ProviderHealthStatus, SecretReference, StreamCostBasis,
    StreamCostUnit,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferKind {
    DirectModelApi,
    OpenAiCompatibleGateway,
    SubscriptionCompatibleEndpoint,
    CliAgentRuntime,
    RemoteAgentRuntime,
    LocalInferenceServer,
    MockFixture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtocolKind {
    OllamaNative,
    OpenAiChatCompletions,
    OpenAiResponses,
    AnthropicMessages,
    Mock,
}

/// Adapter-visible support state. `Unknown` and `ProviderDependent` are explicit
/// states rather than false negatives; UI and orchestration must not treat them as enabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CapabilitySupport {
    Yes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Partial {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    ProviderDependent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Experimental {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    #[default]
    Unknown,
    No {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl CapabilitySupport {
    pub fn yes() -> Self {
        Self::Yes { detail: None }
    }

    pub fn partial(detail: impl Into<String>) -> Self {
        Self::Partial {
            detail: Some(detail.into()),
        }
    }

    pub fn no(reason: impl Into<String>) -> Self {
        Self::No {
            reason: Some(reason.into()),
        }
    }

    pub fn is_known_enabled(&self) -> bool {
        matches!(self, Self::Yes { .. } | Self::Partial { .. })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    #[serde(default)]
    pub streaming: CapabilitySupport,
    #[serde(default)]
    pub function_tools: CapabilitySupport,
    #[serde(default)]
    pub reasoning: CapabilitySupport,
    #[serde(default)]
    pub cancellation: CapabilitySupport,
    #[serde(default)]
    pub resume: CapabilitySupport,
    #[serde(default)]
    pub usage: CapabilitySupport,
    #[serde(default)]
    pub cost: CapabilitySupport,
    #[serde(default)]
    pub rate_limit_visibility: CapabilitySupport,
    #[serde(default)]
    pub model_discovery: CapabilitySupport,
    #[serde(default)]
    pub structured_output: CapabilitySupport,
    #[serde(default)]
    pub vision_input: CapabilitySupport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostModelDescriptor {
    pub basis: StreamCostBasis,
    pub default_status: CostStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<StreamCostUnit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptor {
    pub provider_id: String,
    pub family: String,
    pub offer: String,
    pub profile: String,
    pub kind: OfferKind,
    pub display_name: String,
    pub protocol: ProtocolKind,
    pub capabilities: ProviderCapabilities,
    pub cost_model: CostModelDescriptor,
    pub endpoint_region_required: bool,
    pub supports_offline: bool,
    #[serde(default)]
    pub documentation_urls: Vec<String>,
    #[serde(default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModelInfoSource {
    LiveApi,
    StaticCatalog,
    UserConfigured,
    MockFixture,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDescriptor {
    pub provider: String,
    pub model_id: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub streaming: CapabilitySupport,
    #[serde(default)]
    pub tools: CapabilitySupport,
    #[serde(default)]
    pub reasoning: CapabilitySupport,
    pub source: ModelInfoSource,
    #[serde(default)]
    pub extensions: BTreeMap<String, Value>,
}

impl ModelDescriptor {
    pub fn new(
        provider: impl Into<String>,
        model_id: impl Into<String>,
        display_name: impl Into<String>,
        source: ModelInfoSource,
    ) -> Self {
        Self {
            provider: provider.into(),
            model_id: model_id.into(),
            display_name: display_name.into(),
            context_window: None,
            max_output_tokens: None,
            streaming: CapabilitySupport::Unknown,
            tools: CapabilitySupport::Unknown,
            reasoning: CapabilitySupport::Unknown,
            source,
            extensions: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountConfig {
    pub account_id: ProviderAccountId,
    pub provider_id: String,
    pub label: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_ref: Option<SecretReference>,
}

/// Cheap non-generative health probe result. Health probes use metadata endpoints only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthReport {
    pub status: ProviderHealthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_count: Option<u64>,
    pub checked_at: chrono::DateTime<chrono::Utc>,
}

impl HealthReport {
    pub fn unknown(message: impl Into<String>) -> Self {
        Self {
            status: ProviderHealthStatus::Unknown,
            latency_ms: None,
            message: Some(message.into()),
            remediation: None,
            model_count: None,
            checked_at: chrono::Utc::now(),
        }
    }
}
