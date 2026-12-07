use godmode_types::AuditEvent;
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AuditHashError {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("audit hash `{0}` must be lowercase hex sha256 (64 hex characters)")]
    InvalidHash(String),
}

pub fn compute_entry_hash(
    event: &AuditEvent,
    sequence: u64,
    prev_hash: &str,
) -> Result<String, AuditHashError> {
    validate_hash(prev_hash)?;
    let preimage = event.canonical_hash_preimage_bytes(sequence, prev_hash)?;
    Ok(hex_encode(&Sha256::digest(&preimage)))
}

pub fn link_audit_event(
    event: AuditEvent,
    sequence: u64,
    prev_hash: &str,
) -> Result<AuditEvent, AuditHashError> {
    let entry_hash = compute_entry_hash(&event, sequence, prev_hash)?;
    Ok(event.with_hash_chain(sequence, entry_hash, prev_hash.to_string()))
}

pub fn validate_hash(value: &str) -> Result<(), AuditHashError> {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Ok(())
    } else {
        Err(AuditHashError::InvalidHash(value.to_string()))
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use godmode_types::{
        Actor, ActorKind, AuditDecision, AuditEvent, AuditTarget, Sensitivity,
        AUDIT_GENESIS_PREV_HASH,
    };
    use std::collections::BTreeMap;

    fn audit_event() -> AuditEvent {
        AuditEvent {
            schema_version: AuditEvent::VERSION,
            id: "aud_test".to_string(),
            sequence: None,
            occurred_at: Utc::now(),
            actor: Actor::new(ActorKind::User, "user_local"),
            action: "capability.approve".to_string(),
            target: AuditTarget {
                target_type: "capability-request".to_string(),
                id: "capreq_test".to_string(),
                display: None,
            },
            decision: AuditDecision::Approved,
            reason: "test".to_string(),
            capability: None,
            approval_decision_id: None,
            argument_digest_sha256: None,
            evidence_refs: Vec::new(),
            sensitivity: Sensitivity::Internal,
            hash_chain: None,
            additional: BTreeMap::new(),
        }
    }

    #[test]
    fn hash_chain_is_sha256_canonical_and_linking_is_deterministic() {
        let event = audit_event();
        let first = link_audit_event(event.clone(), 1, AUDIT_GENESIS_PREV_HASH).unwrap();
        let second = link_audit_event(event, 1, AUDIT_GENESIS_PREV_HASH).unwrap();
        let chain = first.hash_chain.as_ref().unwrap();
        assert_eq!(chain.prev_hash, AUDIT_GENESIS_PREV_HASH);
        assert_eq!(chain.entry_hash.len(), 64);
        assert!(chain
            .entry_hash
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(first, second);
    }

    #[test]
    fn canonical_preimage_fixes_rfc3339_milliseconds_and_rejects_reserved_keys() {
        let mut event = audit_event();
        event.occurred_at = "2025-01-01T00:00:00.123456789Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();
        let preimage = event
            .canonical_hash_preimage_bytes(1, AUDIT_GENESIS_PREV_HASH)
            .unwrap();
        let text = String::from_utf8(preimage).unwrap();
        assert!(text.contains("2025-01-01T00:00:00.123Z"));
        assert!(!text.contains("123456789"));

        event
            .additional
            .insert("action".to_string(), serde_json::Value::Null);
        assert!(compute_entry_hash(&event, 1, AUDIT_GENESIS_PREV_HASH).is_err());
    }

    #[test]
    fn changing_sequence_or_prev_hash_changes_entry_hash() {
        let event = audit_event();
        let one = compute_entry_hash(&event, 1, AUDIT_GENESIS_PREV_HASH).unwrap();
        let two = compute_entry_hash(&event, 2, AUDIT_GENESIS_PREV_HASH).unwrap();
        assert_ne!(one, two);
    }
}
