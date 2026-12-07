use crate::error::{StoreError, StoreResult};
use crate::time::to_millis;
use chrono::Utc;
use godmode_core::{compute_entry_hash, link_audit_event};
use godmode_types::{
    Actor, ActorKind, AuditDecision, AuditEvent, AuditEventId, AuditTarget, EventEnvelope, EventId,
    EventPayload, Provenance, ProvenanceSource, Sensitivity, AUDIT_GENESIS_PREV_HASH,
};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub fn object_payload(fields: impl IntoIterator<Item = (String, Value)>) -> EventPayload {
    EventPayload::Object(fields.into_iter().collect::<BTreeMap<_, _>>())
}

#[allow(clippy::too_many_arguments)]
pub fn envelope(
    event_type: &str,
    aggregate_type: &str,
    aggregate_id: &str,
    project_id: Option<String>,
    task_id: Option<String>,
    worker_id: Option<String>,
    turn_id: Option<String>,
    actor: &Actor,
    payload: EventPayload,
) -> EventEnvelope {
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
        event_type: event_type.to_string(),
        aggregate_type: aggregate_type.to_string(),
        aggregate_id: aggregate_id.to_string(),
        workspace_id: None,
        project_id,
        task_id,
        worker_id,
        turn_id,
        occurred_at: Utc::now(),
        actor: actor.clone(),
        causation_id: None,
        correlation_id: None,
        payload,
        provenance: Provenance::new(provenance_source, false),
        sensitivity: Sensitivity::Internal,
        redaction: None,
        additional: BTreeMap::new(),
    }
}

pub fn audit_fact(
    actor: &Actor,
    action: &str,
    target_type: &str,
    target_id: &str,
    reason: impl Into<String>,
) -> AuditEvent {
    AuditEvent {
        schema_version: AuditEvent::VERSION,
        id: AuditEventId::new().to_string(),
        sequence: None,
        occurred_at: Utc::now(),
        actor: actor.clone(),
        action: action.to_string(),
        target: AuditTarget {
            target_type: target_type.to_string(),
            id: target_id.to_string(),
            display: None,
        },
        decision: AuditDecision::Recorded,
        reason: reason.into(),
        capability: None,
        approval_decision_id: None,
        argument_digest_sha256: None,
        evidence_refs: Vec::new(),
        sensitivity: Sensitivity::Internal,
        hash_chain: None,
        additional: BTreeMap::new(),
    }
}

pub fn append_fact(
    transaction: &Transaction<'_>,
    event: EventEnvelope,
    audit: AuditEvent,
) -> StoreResult<(EventEnvelope, AuditEvent)> {
    let event = append_event(transaction, event)?;
    let audit = append_audit(transaction, audit)?;
    Ok((event, audit))
}

pub fn append_event(
    transaction: &Transaction<'_>,
    mut event: EventEnvelope,
) -> StoreResult<EventEnvelope> {
    if event.sequence.is_some() {
        return Err(StoreError::EventAlreadySequenced);
    }
    event.validate_type_payload_alignment()?;
    let sequence = next_sequence(transaction, "domain_events")?;
    event.sequence = Some(sequence);
    let envelope_json = serde_json::to_string(&event)?;
    let payload_json = serde_json::to_string(&event.payload)?;
    let actor_json = serde_json::to_string(&event.actor)?;
    let provenance_json = serde_json::to_string(&event.provenance)?;
    let redaction_json = event
        .redaction
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    transaction.execute(
        "INSERT INTO domain_events (
            sequence, event_id, schema_version, event_type, aggregate_type, aggregate_id,
            workspace_id, project_id, task_id, worker_id, turn_id, occurred_at,
            actor_json, causation_id, correlation_id, payload_json, provenance_json,
            sensitivity, redaction_json, envelope_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        params![
            sequence as i64,
            event.id,
            event.event_version,
            event.event_type,
            event.aggregate_type,
            event.aggregate_id,
            event.workspace_id,
            event.project_id,
            event.task_id,
            event.worker_id,
            event.turn_id,
            to_millis(event.occurred_at),
            actor_json,
            event.causation_id,
            event.correlation_id,
            payload_json,
            provenance_json,
            enum_string(&event.sensitivity, "sensitivity")?,
            redaction_json,
            envelope_json,
        ],
    )?;
    Ok(event)
}

pub fn append_audit(transaction: &Transaction<'_>, event: AuditEvent) -> StoreResult<AuditEvent> {
    if event.sequence.is_some() || event.hash_chain.is_some() {
        return Err(StoreError::AuditAlreadyLinked);
    }
    let sequence = next_sequence(transaction, "audit_events")?;
    let previous: Option<(u64, String)> = transaction
        .query_row(
            "SELECT sequence, entry_hash FROM audit_events ORDER BY sequence DESC LIMIT 1",
            [],
            |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let prev_hash = previous
        .map(|(_, hash)| hash)
        .unwrap_or_else(|| AUDIT_GENESIS_PREV_HASH.to_string());
    let linked = link_audit_event(event, sequence, &prev_hash)?;
    debug_assert_eq!(
        compute_entry_hash(&linked, sequence, &prev_hash)?,
        linked.hash_chain.as_ref().expect("linked hash").entry_hash
    );

    let audit_json = serde_json::to_string(&linked)?;
    let actor_json = serde_json::to_string(&linked.actor)?;
    let evidence_refs_json = serde_json::to_string(&linked.evidence_refs)?;
    let chain = linked
        .hash_chain
        .as_ref()
        .expect("link_audit_event always inserts a hash chain");
    transaction.execute(
        "INSERT INTO audit_events (
            sequence, audit_event_id, schema_version, occurred_at, actor_json, action,
            target_type, target_id, decision, reason, evidence_refs_json, sensitivity,
            prev_hash, entry_hash, audit_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            sequence as i64,
            linked.id,
            linked.schema_version,
            to_millis(linked.occurred_at),
            actor_json,
            linked.action,
            linked.target.target_type,
            linked.target.id,
            enum_string(&linked.decision, "audit decision")?,
            linked.reason,
            evidence_refs_json,
            enum_string(&linked.sensitivity, "sensitivity")?,
            chain.prev_hash,
            chain.entry_hash,
            audit_json,
        ],
    )?;
    Ok(linked)
}

fn next_sequence(transaction: &Transaction<'_>, table: &'static str) -> StoreResult<u64> {
    let sql = match table {
        "domain_events" => "SELECT COALESCE(MAX(sequence), 0) + 1 FROM domain_events",
        "audit_events" => "SELECT COALESCE(MAX(sequence), 0) + 1 FROM audit_events",
        _ => unreachable!("sequence table allowlist"),
    };
    let sequence: i64 = transaction.query_row(sql, [], |row| row.get(0))?;
    Ok(sequence as u64)
}

pub fn enum_string<T: Serialize>(value: &T, column: &'static str) -> StoreResult<String> {
    let value = serde_json::to_value(value)?;
    value
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| StoreError::InvalidEnum {
            column,
            value: value.to_string(),
        })
}
