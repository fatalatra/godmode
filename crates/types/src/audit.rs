use crate::capability::Capability;
use crate::common::{Actor, Sensitivity};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const AUDIT_HASH_ALGORITHM: &str = "sha256";
pub const AUDIT_HASH_CANONICALIZATION: &str =
    "godmode-audit-canon-v1: compact UTF-8 JSON, object keys sorted recursively by UTF-8 byte order, no insignificant whitespace, occurredAt fixed to RFC3339 milliseconds; private canon distinct from RFC 8785";
pub const AUDIT_GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditTarget {
    #[serde(rename = "type")]
    pub target_type: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuditDecision {
    Allowed,
    Denied,
    ApprovalRequired,
    Approved,
    Revoked,
    Recorded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditHashChain {
    pub prev_hash: String,
    pub entry_hash: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditEvent {
    pub schema_version: u8,
    pub id: String,
    pub sequence: Option<u64>,
    pub occurred_at: DateTime<Utc>,
    pub actor: Actor,
    pub action: String,
    pub target: AuditTarget,
    pub decision: AuditDecision,
    pub reason: String,
    pub capability: Option<Capability>,
    pub approval_decision_id: Option<String>,
    pub argument_digest_sha256: Option<String>,
    pub evidence_refs: Vec<String>,
    pub sensitivity: Sensitivity,
    pub hash_chain: Option<AuditHashChain>,
    pub additional: BTreeMap<String, Value>,
}

impl AuditEvent {
    pub const VERSION: u8 = 1;

    pub fn validate_additional_keys(&self) -> Result<(), AuditExtensionKeyError> {
        validate_audit_extension_keys(&self.additional)
    }

    /// Canonical hash preimage for schema v1. The store must first assign the
    /// writer-global sequence and prevHash. The preimage is the public audit event
    /// object exactly as serialized, except `hashChain` is replaced by
    /// `{"prevHash":"<prev>"}` and `entryHash` is absent. JSON object keys are sorted
    /// lexicographically recursively by serde_json's default BTreeMap representation;
    /// output is compact UTF-8 JSON with insignificant whitespace removed. Array order
    /// is significant. The hash input is SHA-256 over those exact bytes and hex-encoded lowercase.
    pub fn canonical_hash_preimage_bytes(
        &self,
        sequence: u64,
        prev_hash: &str,
    ) -> Result<Vec<u8>, serde_json::Error> {
        let mut event = self.clone();
        event.sequence = Some(sequence);
        event.hash_chain = None;
        let occurred_at = event.occurred_at;
        let mut value = serde_json::to_value(event)?;
        value["occurredAt"] =
            Value::String(occurred_at.to_rfc3339_opts(SecondsFormat::Millis, true));
        let object = value
            .as_object_mut()
            .expect("audit event serializes as object");
        let mut chain = Map::new();
        chain.insert("prevHash".to_string(), Value::String(prev_hash.to_string()));
        object.insert("hashChain".to_string(), Value::Object(chain));
        let mut bytes = Vec::new();
        write_canonical_json(&value, &mut bytes)?;
        Ok(bytes)
    }

    pub fn with_hash_chain(mut self, sequence: u64, entry_hash: String, prev_hash: String) -> Self {
        self.sequence = Some(sequence);
        self.hash_chain = Some(AuditHashChain {
            prev_hash,
            entry_hash,
        });
        self
    }
}

const AUDIT_RESERVED_KEYS: &[&str] = &[
    "schemaVersion",
    "id",
    "sequence",
    "occurredAt",
    "actor",
    "action",
    "target",
    "decision",
    "reason",
    "capability",
    "approvalDecisionId",
    "argumentDigestSha256",
    "evidenceRefs",
    "sensitivity",
    "hashChain",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("audit extension key `{0}` is reserved by the canonical audit contract")]
pub struct AuditExtensionKeyError(pub String);

fn validate_audit_extension_keys(
    additional: &BTreeMap<String, Value>,
) -> Result<(), AuditExtensionKeyError> {
    if let Some(key) = additional
        .keys()
        .find(|key| AUDIT_RESERVED_KEYS.contains(&key.as_str()))
    {
        Err(AuditExtensionKeyError(key.clone()))
    } else {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditEventShadow {
    schema_version: u8,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sequence: Option<u64>,
    occurred_at: DateTime<Utc>,
    actor: Actor,
    action: String,
    target: AuditTarget,
    decision: AuditDecision,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capability: Option<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    argument_digest_sha256: Option<String>,
    #[serde(default)]
    evidence_refs: Vec<String>,
    sensitivity: Sensitivity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hash_chain: Option<AuditHashChain>,
    #[serde(flatten)]
    additional: BTreeMap<String, Value>,
}

impl From<AuditEvent> for AuditEventShadow {
    fn from(value: AuditEvent) -> Self {
        Self {
            schema_version: value.schema_version,
            id: value.id,
            sequence: value.sequence,
            occurred_at: value.occurred_at,
            actor: value.actor,
            action: value.action,
            target: value.target,
            decision: value.decision,
            reason: value.reason,
            capability: value.capability,
            approval_decision_id: value.approval_decision_id,
            argument_digest_sha256: value.argument_digest_sha256,
            evidence_refs: value.evidence_refs,
            sensitivity: value.sensitivity,
            hash_chain: value.hash_chain,
            additional: value.additional,
        }
    }
}

impl From<AuditEventShadow> for AuditEvent {
    fn from(value: AuditEventShadow) -> Self {
        Self {
            schema_version: value.schema_version,
            id: value.id,
            sequence: value.sequence,
            occurred_at: value.occurred_at,
            actor: value.actor,
            action: value.action,
            target: value.target,
            decision: value.decision,
            reason: value.reason,
            capability: value.capability,
            approval_decision_id: value.approval_decision_id,
            argument_digest_sha256: value.argument_digest_sha256,
            evidence_refs: value.evidence_refs,
            sensitivity: value.sensitivity,
            hash_chain: value.hash_chain,
            additional: value.additional,
        }
    }
}

impl Serialize for AuditEvent {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate_additional_keys()
            .map_err(serde::ser::Error::custom)?;
        AuditEventShadow::from(self.clone()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AuditEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let event = Self::from(AuditEventShadow::deserialize(deserializer)?);
        event
            .validate_additional_keys()
            .map_err(serde::de::Error::custom)?;
        Ok(event)
    }
}

fn write_canonical_json(value: &Value, output: &mut Vec<u8>) -> Result<(), serde_json::Error> {
    match value {
        Value::Object(object) => {
            output.push(b'{');
            let mut entries: Vec<_> = object.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            for (index, (key, child)) in entries.into_iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                serde_json::to_writer(&mut *output, key)?;
                output.push(b':');
                write_canonical_json(child, output)?;
            }
            output.push(b'}');
            Ok(())
        }
        Value::Array(items) => {
            output.push(b'[');
            for (index, child) in items.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                write_canonical_json(child, output)?;
            }
            output.push(b']');
            Ok(())
        }
        scalar => serde_json::to_writer(output, scalar),
    }
}
