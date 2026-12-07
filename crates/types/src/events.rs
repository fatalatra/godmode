use crate::cancellation::CancellationReason;
use crate::common::{Actor, Provenance, Redaction, Sensitivity};
use crate::state::{TaskStatus, TurnStatus, WorkerStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;

/// Versioned domain event envelope. `sequence` is a local, writer-global journal
/// sequence assigned by the store in commit order. It is deliberately global rather
/// than per-aggregate because crash recovery, outbox processing and tamper evidence
/// need one unambiguous local ordering across interacting aggregates. Aggregate
/// ordering can be derived by filtering this total order; per-aggregate versions are
/// entity versions, not journal sequence numbers. The value is null/absent before
/// durable insertion.
#[derive(Debug, Clone, PartialEq)]
pub struct EventEnvelope {
    pub event_version: u8,
    pub id: String,
    pub sequence: Option<u64>,
    pub event_type: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub worker_id: Option<String>,
    pub turn_id: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub actor: Actor,
    pub causation_id: Option<String>,
    pub correlation_id: Option<String>,
    pub payload: EventPayload,
    pub provenance: Provenance,
    pub sensitivity: Sensitivity,
    pub redaction: Option<Redaction>,
    pub additional: BTreeMap<String, Value>,
}

impl EventEnvelope {
    pub const VERSION: u8 = 1;

    pub fn validate_additional_keys(&self) -> Result<(), EventExtensionKeyError> {
        validate_event_extension_keys(&self.additional)
    }

    pub fn validate_type_payload_alignment(&self) -> Result<(), DomainEventContractError> {
        let expected = match self.event_type.as_str() {
            "task.status.changed" => Some("task-status-changed"),
            "worker.status.changed" => Some("worker-status-changed"),
            "task.turn.started" | "task.turn.completed" | "task.turn.cancelled" => {
                Some("turn-lifecycle")
            }
            "usage.recorded" => Some("usage-recorded"),
            "artifact.recorded" => Some("artifact-recorded"),
            "cancellation.requested" => Some("cancellation-requested"),
            "project.created" | "task.created" => None,
            _ => None,
        };
        let actual = match &self.payload {
            EventPayload::TaskStatusChanged(_) => Some("task-status-changed"),
            EventPayload::WorkerStatusChanged(_) => Some("worker-status-changed"),
            EventPayload::TurnLifecycle(_) => Some("turn-lifecycle"),
            EventPayload::UsageRecorded(_) => Some("usage-recorded"),
            EventPayload::ArtifactRecorded(_) => Some("artifact-recorded"),
            EventPayload::CancellationRequested(_) => Some("cancellation-requested"),
            EventPayload::Object(_) => None,
        };
        if expected == actual {
            Ok(())
        } else {
            Err(DomainEventContractError::PayloadTypeMismatch {
                event_type: self.event_type.clone(),
            })
        }
    }
}

const EVENT_RESERVED_KEYS: &[&str] = &[
    "eventVersion",
    "id",
    "sequence",
    "type",
    "aggregateType",
    "aggregateId",
    "workspaceId",
    "projectId",
    "taskId",
    "workerId",
    "turnId",
    "occurredAt",
    "actor",
    "causationId",
    "correlationId",
    "payload",
    "provenance",
    "sensitivity",
    "redaction",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("event extension key `{0}` is reserved by the canonical event envelope")]
pub struct EventExtensionKeyError(pub String);

fn validate_event_extension_keys(
    additional: &BTreeMap<String, Value>,
) -> Result<(), EventExtensionKeyError> {
    if let Some(key) = additional
        .keys()
        .find(|key| EVENT_RESERVED_KEYS.contains(&key.as_str()))
    {
        Err(EventExtensionKeyError(key.clone()))
    } else {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventEnvelopeShadow {
    event_version: u8,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sequence: Option<u64>,
    #[serde(rename = "type")]
    event_type: String,
    aggregate_type: String,
    aggregate_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_id: Option<String>,
    occurred_at: DateTime<Utc>,
    actor: Actor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    causation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    correlation_id: Option<String>,
    payload: EventPayload,
    provenance: Provenance,
    sensitivity: Sensitivity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redaction: Option<Redaction>,
    #[serde(flatten)]
    additional: BTreeMap<String, Value>,
}

impl From<EventEnvelope> for EventEnvelopeShadow {
    fn from(value: EventEnvelope) -> Self {
        Self {
            event_version: value.event_version,
            id: value.id,
            sequence: value.sequence,
            event_type: value.event_type,
            aggregate_type: value.aggregate_type,
            aggregate_id: value.aggregate_id,
            workspace_id: value.workspace_id,
            project_id: value.project_id,
            task_id: value.task_id,
            worker_id: value.worker_id,
            turn_id: value.turn_id,
            occurred_at: value.occurred_at,
            actor: value.actor,
            causation_id: value.causation_id,
            correlation_id: value.correlation_id,
            payload: value.payload,
            provenance: value.provenance,
            sensitivity: value.sensitivity,
            redaction: value.redaction,
            additional: value.additional,
        }
    }
}

impl From<EventEnvelopeShadow> for EventEnvelope {
    fn from(value: EventEnvelopeShadow) -> Self {
        Self {
            event_version: value.event_version,
            id: value.id,
            sequence: value.sequence,
            event_type: value.event_type,
            aggregate_type: value.aggregate_type,
            aggregate_id: value.aggregate_id,
            workspace_id: value.workspace_id,
            project_id: value.project_id,
            task_id: value.task_id,
            worker_id: value.worker_id,
            turn_id: value.turn_id,
            occurred_at: value.occurred_at,
            actor: value.actor,
            causation_id: value.causation_id,
            correlation_id: value.correlation_id,
            payload: value.payload,
            provenance: value.provenance,
            sensitivity: value.sensitivity,
            redaction: value.redaction,
            additional: value.additional,
        }
    }
}

impl Serialize for EventEnvelope {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.validate_additional_keys()
            .map_err(serde::ser::Error::custom)?;
        EventEnvelopeShadow::from(self.clone()).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EventEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let event = Self::from(EventEnvelopeShadow::deserialize(deserializer)?);
        event
            .validate_additional_keys()
            .map_err(serde::de::Error::custom)?;
        Ok(event)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EventPayload {
    TaskStatusChanged(TaskStatusChangedPayload),
    WorkerStatusChanged(WorkerStatusChangedPayload),
    TurnLifecycle(TurnLifecyclePayload),
    UsageRecorded(UsageRecordedPayload),
    ArtifactRecorded(ArtifactRecordedPayload),
    CancellationRequested(CancellationRequestedPayload),
    Object(BTreeMap<String, Value>),
}

impl EventPayload {
    pub fn object() -> Self {
        Self::Object(BTreeMap::new())
    }
}

impl From<BTreeMap<String, Value>> for EventPayload {
    fn from(value: BTreeMap<String, Value>) -> Self {
        Self::Object(value)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatusChangedPayload {
    pub from: TaskStatus,
    pub to: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatusChangedPayload {
    pub worker_id: String,
    pub from: WorkerStatus,
    pub to: WorkerStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnLifecyclePayload {
    pub turn_id: String,
    pub status: TurnStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_refs: Option<Vec<String>>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRecordedPayload {
    pub usage_record_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micro_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_status: Option<crate::usage::CostStatus>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactRecordedPayload {
    pub artifact_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancellationRequestedPayload {
    pub cancellation_id: String,
    pub target: crate::state::CancellationTarget,
    pub target_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<CancellationReason>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainEventContractError {
    #[error("domain event type `{event_type}` does not match its typed payload")]
    PayloadTypeMismatch { event_type: String },
}
