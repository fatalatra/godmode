use crate::ids::{EventId, ProjectId, TaskId, TurnId, WorkerId};
use chrono::Utc;
use godmode_types::{
    Actor, ActorKind, EventEnvelope, EventPayload, Provenance, ProvenanceSource, Sensitivity,
    TaskStatus, TaskStatusChangedPayload, TurnLifecyclePayload, TurnStatus, WorkerStatus,
    WorkerStatusChangedPayload,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    ProjectCreated {
        project_id: ProjectId,
        name: String,
    },
    TaskCreated {
        task_id: TaskId,
        project_id: ProjectId,
        title: String,
    },
    TaskStatusChanged {
        task_id: TaskId,
        from: TaskStatus,
        to: TaskStatus,
        reason: Option<String>,
    },
    WorkerStatusChanged {
        worker_id: WorkerId,
        task_id: TaskId,
        from: WorkerStatus,
        to: WorkerStatus,
        reason: Option<String>,
    },
    TurnStarted {
        turn_id: TurnId,
        task_id: Option<TaskId>,
    },
    TurnCompleted {
        turn_id: TurnId,
        task_id: Option<TaskId>,
        evidence_refs: Vec<String>,
    },
    TurnCancelled {
        turn_id: TurnId,
        task_id: Option<TaskId>,
        reason: Option<String>,
    },
}

impl DomainEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::ProjectCreated { .. } => "project.created",
            Self::TaskCreated { .. } => "task.created",
            Self::TaskStatusChanged { .. } => "task.status.changed",
            Self::WorkerStatusChanged { .. } => "worker.status.changed",
            Self::TurnStarted { .. } => "task.turn.started",
            Self::TurnCompleted { .. } => "task.turn.completed",
            Self::TurnCancelled { .. } => "task.turn.cancelled",
        }
    }

    pub fn aggregate_type(&self) -> &'static str {
        match self {
            Self::ProjectCreated { .. } => "project",
            Self::TaskCreated { .. } | Self::TaskStatusChanged { .. } => "task",
            Self::WorkerStatusChanged { .. } => "worker",
            Self::TurnStarted { .. } | Self::TurnCompleted { .. } | Self::TurnCancelled { .. } => {
                "turn"
            }
        }
    }

    pub fn aggregate_id(&self) -> String {
        match self {
            Self::ProjectCreated { project_id, .. } => project_id.to_string(),
            Self::TaskCreated { task_id, .. } | Self::TaskStatusChanged { task_id, .. } => {
                task_id.to_string()
            }
            Self::WorkerStatusChanged { worker_id, .. } => worker_id.to_string(),
            Self::TurnStarted { turn_id, .. }
            | Self::TurnCompleted { turn_id, .. }
            | Self::TurnCancelled { turn_id, .. } => turn_id.to_string(),
        }
    }

    pub fn task_id(&self) -> Option<String> {
        match self {
            Self::TaskCreated { task_id, .. } | Self::TaskStatusChanged { task_id, .. } => {
                Some(task_id.to_string())
            }
            Self::WorkerStatusChanged { task_id, .. } => Some(task_id.to_string()),
            Self::TurnStarted { task_id, .. }
            | Self::TurnCompleted { task_id, .. }
            | Self::TurnCancelled { task_id, .. } => task_id.as_ref().map(ToString::to_string),
            Self::ProjectCreated { .. } => None,
        }
    }

    pub fn project_id(&self) -> Option<String> {
        match self {
            Self::ProjectCreated { project_id, .. } | Self::TaskCreated { project_id, .. } => {
                Some(project_id.to_string())
            }
            _ => None,
        }
    }

    pub fn worker_id(&self) -> Option<String> {
        match self {
            Self::WorkerStatusChanged { worker_id, .. } => Some(worker_id.to_string()),
            _ => None,
        }
    }

    pub fn turn_id(&self) -> Option<String> {
        match self {
            Self::TurnStarted { turn_id, .. }
            | Self::TurnCompleted { turn_id, .. }
            | Self::TurnCancelled { turn_id, .. } => Some(turn_id.to_string()),
            _ => None,
        }
    }

    pub fn payload(&self) -> EventPayload {
        match self {
            Self::TaskStatusChanged {
                from, to, reason, ..
            } => EventPayload::TaskStatusChanged(TaskStatusChangedPayload {
                from: *from,
                to: *to,
                reason: reason.clone(),
                additional: BTreeMap::new(),
            }),
            Self::WorkerStatusChanged {
                worker_id,
                from,
                to,
                reason,
                ..
            } => EventPayload::WorkerStatusChanged(WorkerStatusChangedPayload {
                worker_id: worker_id.to_string(),
                from: *from,
                to: *to,
                reason: reason.clone(),
                additional: BTreeMap::new(),
            }),
            Self::TurnStarted { turn_id, .. } => {
                EventPayload::TurnLifecycle(TurnLifecyclePayload {
                    turn_id: turn_id.to_string(),
                    status: TurnStatus::Queued,
                    evidence_refs: None,
                    additional: BTreeMap::new(),
                })
            }
            Self::TurnCompleted {
                turn_id,
                evidence_refs,
                ..
            } => EventPayload::TurnLifecycle(TurnLifecyclePayload {
                turn_id: turn_id.to_string(),
                status: TurnStatus::Completed,
                evidence_refs: Some(evidence_refs.clone()),
                additional: BTreeMap::new(),
            }),
            Self::TurnCancelled {
                turn_id, reason, ..
            } => {
                let mut additional = BTreeMap::new();
                if let Some(reason) = reason {
                    additional.insert("reason".to_string(), Value::String(reason.clone()));
                }
                EventPayload::TurnLifecycle(TurnLifecyclePayload {
                    turn_id: turn_id.to_string(),
                    status: TurnStatus::Cancelled,
                    evidence_refs: None,
                    additional,
                })
            }
            Self::ProjectCreated { project_id, name } => object_payload([
                ("projectId", Value::String(project_id.to_string())),
                ("name", Value::String(name.clone())),
            ]),
            Self::TaskCreated {
                task_id,
                project_id,
                title,
            } => object_payload([
                ("taskId", Value::String(task_id.to_string())),
                ("projectId", Value::String(project_id.to_string())),
                ("title", Value::String(title.clone())),
            ]),
        }
    }

    pub fn into_envelope(self, actor: Actor) -> EventEnvelope {
        let provenance_source = match actor.kind {
            ActorKind::User => ProvenanceSource::User,
            ActorKind::Agent => ProvenanceSource::Agent,
            ActorKind::Worker => ProvenanceSource::Worker,
            ActorKind::Plugin => ProvenanceSource::Plugin,
            ActorKind::Mcp => ProvenanceSource::Mcp,
            ActorKind::Coordinator | ActorKind::System => ProvenanceSource::System,
        };
        EventEnvelope {
            event_version: EventEnvelope::VERSION,
            id: EventId::new().to_string(),
            sequence: None,
            event_type: self.event_type().to_string(),
            aggregate_type: self.aggregate_type().to_string(),
            aggregate_id: self.aggregate_id(),
            workspace_id: None,
            project_id: self.project_id(),
            task_id: self.task_id(),
            worker_id: self.worker_id(),
            turn_id: self.turn_id(),
            occurred_at: Utc::now(),
            actor,
            causation_id: None,
            correlation_id: None,
            payload: self.payload(),
            provenance: Provenance::new(provenance_source, false),
            sensitivity: Sensitivity::Internal,
            redaction: None,
            additional: BTreeMap::new(),
        }
    }
}

fn object_payload<const N: usize>(fields: [(&str, Value); N]) -> EventPayload {
    let mut object = Map::new();
    for (key, value) in fields {
        object.insert(key.to_string(), value);
    }
    EventPayload::Object(object.into_iter().collect())
}
