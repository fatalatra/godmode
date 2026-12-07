use crate::common::Actor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const SECRET_REFERENCE_PREFIX: &str = "secret://godmode/";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct SecretReference(String);

impl<'de> Deserialize<'de> for SecretReference {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl SecretReference {
    pub fn new(value: impl Into<String>) -> Result<Self, SecretReferenceError> {
        let value = value.into();
        if value.starts_with(SECRET_REFERENCE_PREFIX) && value.len() > SECRET_REFERENCE_PREFIX.len()
        {
            Ok(Self(value))
        } else {
            Err(SecretReferenceError::InvalidReference(value))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretReferenceError {
    #[error("secret reference `{0}` must use secret://godmode/ and never contain secret material")]
    InvalidReference(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CapabilityId(String);

impl<'de> Deserialize<'de> for CapabilityId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

impl CapabilityId {
    pub const FAMILIES: &'static [&'static str] = &[
        "fs",
        "process",
        "terminal",
        "network",
        "secrets",
        "browser",
        "git",
        "external",
        "provider",
        "mcp",
        "artifact",
        "event",
        "settings",
        "workspace",
        "ui",
        "memory",
    ];

    pub fn new(value: impl Into<String>) -> Result<Self, CapabilityIdError> {
        let value = value.into();
        if Self::is_valid(&value) {
            Ok(Self(value))
        } else {
            Err(CapabilityIdError::InvalidId(value))
        }
    }

    pub fn is_valid(value: &str) -> bool {
        let mut parts = value.split('.');
        let Some(family) = parts.next() else {
            return false;
        };
        if !Self::FAMILIES.contains(&family) {
            return false;
        }
        let mut count = 1;
        for part in parts {
            count += 1;
            if part.is_empty()
                || !part
                    .chars()
                    .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit())
            {
                return false;
            }
        }
        count >= 2
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for CapabilityId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapabilityIdError {
    #[error("invalid capability id `{0}`; expected <family>.<verb>[.<qualifier>]")]
    InvalidId(String),
}

/// Structured capability scope. Standard keys are arrays even when singleton.
/// Unknown keys are preserved for forward compatibility but are not enforced in P0
/// and never narrow authority: enforcement considers only known restrictive keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityScope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
}

impl CapabilityScope {
    pub fn paths(paths: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            paths: paths.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    pub fn has_known_restrictive_key(&self) -> bool {
        !(self.paths.is_empty()
            && self.hosts.is_empty()
            && self.commands.is_empty()
            && self.secret_refs.is_empty()
            && self.keys.is_empty()
            && self.accounts.is_empty()
            && self.tools.is_empty()
            && self.events.is_empty()
            && self.fields.is_empty()
            && self.panels.is_empty()
            && self.repositories.is_empty()
            && self.profiles.is_empty())
    }
}

/// Requested approval persistence/interaction mode. This is a request only, never
/// self-granted authority. Effective authority is the stricter of this declaration
/// and user/workspace/project policy; policy denial always wins, and omission means
/// policy decides. Conservative friction precedence is:
/// once > session > workspace > install > user > not-required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalMode {
    NotRequired,
    Install,
    Once,
    Session,
    Workspace,
    User,
}

impl ApprovalMode {
    pub fn friction_rank(self) -> u8 {
        match self {
            Self::Once => 6,
            Self::Session => 5,
            Self::Workspace => 4,
            Self::Install => 3,
            Self::User => 2,
            Self::NotRequired => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub id: CapabilityId,
    pub scope: CapabilityScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<ApprovalMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justification: Option<String>,
}

impl Capability {
    pub fn new(id: CapabilityId, scope: CapabilityScope) -> Self {
        Self {
            id,
            scope,
            approval_mode: None,
            justification: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilitySubjectKind {
    User,
    Agent,
    Worker,
    Plugin,
    Mcp,
    System,
    Coordinator,
    Task,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitySubject {
    pub kind: CapabilitySubjectKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityContractKind {
    Request,
    Grant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityStatus {
    Requested,
    Pending,
    Active,
    Denied,
    Revoked,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityGrantRequest {
    pub schema_version: u8,
    pub kind: CapabilityContractKind,
    pub id: String,
    pub subject: CapabilitySubject,
    pub capability: Capability,
    pub requested_by: Actor,
    pub requested_at: DateTime<Utc>,
    pub status: CapabilityStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<Actor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, Value>>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

impl CapabilityGrantRequest {
    pub const VERSION: u8 = 1;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalDecisionKind {
    AllowOnce,
    AllowSession,
    AllowWorkspace,
    AllowUser,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalDecision {
    pub schema_version: u8,
    pub id: String,
    pub request_id: String,
    pub decision: ApprovalDecisionKind,
    pub decided_by: Actor,
    pub decided_at: DateTime<Utc>,
    pub operation_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<CapabilityScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive: Option<bool>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

impl ApprovalDecision {
    pub const VERSION: u8 = 1;
}
