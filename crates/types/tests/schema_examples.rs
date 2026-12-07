use godmode_types::{
    ApprovalDecision, AuditEvent, CapabilityGrantRequest, EventEnvelope, EvidenceReference,
    ProviderStreamEvent, TaskWorkerStateSnapshot, UsageCostRecord,
};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read_json(path: impl AsRef<Path>) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn schema_validator(schema_name: &str) -> jsonschema::Validator {
    let schema = read_json(root().join("schemas").join(schema_name));
    jsonschema::validator_for(&schema)
        .unwrap_or_else(|error| panic!("invalid schema {schema_name}: {error}"))
}

fn assert_valid(schema_name: &str, instance: &Value, label: &str) {
    let validator = schema_validator(schema_name);
    if let Err(error) = validator.validate(instance) {
        panic!("{label} does not validate against {schema_name}: {error}");
    }
}

fn example(name: &str) -> Value {
    read_json(root().join("examples/contracts").join(name))
}

fn roundtrip<T>(schema_name: &str, example_name: &str)
where
    T: for<'de> serde::Deserialize<'de> + Serialize,
{
    let original = example(example_name);
    assert_valid(schema_name, &original, example_name);
    let typed: T = serde_json::from_value(original.clone()).unwrap_or_else(|error| {
        panic!("{example_name} did not deserialize into canonical Rust contract: {error}")
    });
    let serialized = serde_json::to_value(&typed).unwrap();
    assert_valid(
        schema_name,
        &serialized,
        &format!("{example_name} after Rust roundtrip"),
    );
}

#[test]
fn every_contract_example_validates_against_its_schema() {
    let cases = [
        (
            "approval-decision.example.json",
            "approval-decision.schema.json",
        ),
        ("audit-event.example.json", "audit-event.schema.json"),
        (
            "capability-grant.example.json",
            "capability-grant-request.schema.json",
        ),
        (
            "capability-request.example.json",
            "capability-grant-request.schema.json",
        ),
        ("event-envelope.example.json", "event-envelope.schema.json"),
        (
            "evidence-reference.example.json",
            "evidence-reference.schema.json",
        ),
        (
            "task-worker-state.example.json",
            "task-worker-state.schema.json",
        ),
        (
            "usage-cost-record.example.json",
            "usage-cost-record.schema.json",
        ),
        ("tool-invocation.example.json", "tool-envelope.schema.json"),
        ("tool-result.example.json", "tool-envelope.schema.json"),
        ("tool-error.example.json", "tool-envelope.schema.json"),
        ("tool-spec.example.json", "tool-spec.schema.json"),
    ];
    for (example_name, schema_name) in cases {
        assert_valid(schema_name, &example(example_name), example_name);
    }

    let provider_examples = std::fs::read_dir(root().join("examples/contracts"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("provider-stream-") && name.ends_with(".example.json"))
        .collect::<Vec<_>>();
    assert!(provider_examples.len() >= 10);
    for example_name in provider_examples {
        assert_valid(
            "provider-stream-event.schema.json",
            &example(&example_name),
            &example_name,
        );
    }
}

#[test]
fn canonical_examples_roundtrip_through_rust_contracts() {
    roundtrip::<EventEnvelope>("event-envelope.schema.json", "event-envelope.example.json");
    roundtrip::<AuditEvent>("audit-event.schema.json", "audit-event.example.json");
    roundtrip::<CapabilityGrantRequest>(
        "capability-grant-request.schema.json",
        "capability-request.example.json",
    );
    roundtrip::<CapabilityGrantRequest>(
        "capability-grant-request.schema.json",
        "capability-grant.example.json",
    );
    roundtrip::<ApprovalDecision>(
        "approval-decision.schema.json",
        "approval-decision.example.json",
    );
    roundtrip::<EvidenceReference>(
        "evidence-reference.schema.json",
        "evidence-reference.example.json",
    );
    roundtrip::<UsageCostRecord>(
        "usage-cost-record.schema.json",
        "usage-cost-record.example.json",
    );
    roundtrip::<TaskWorkerStateSnapshot>(
        "task-worker-state.schema.json",
        "task-worker-state.example.json",
    );
}

#[test]
fn provider_stream_examples_roundtrip_with_type_payload_alignment() {
    let mut names = std::fs::read_dir(root().join("examples/contracts"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("provider-stream-") && name.ends_with(".example.json"))
        .collect::<Vec<_>>();
    names.sort();
    for name in names {
        let original = example(&name);
        let typed: ProviderStreamEvent = serde_json::from_value(original)
            .unwrap_or_else(|error| panic!("{name} failed typed provider stream decode: {error}"));
        typed.validate_type_payload_alignment().unwrap();
        let serialized = serde_json::to_value(&typed).unwrap();
        assert_valid(
            "provider-stream-event.schema.json",
            &serialized,
            &format!("{name} after Rust roundtrip"),
        );
    }
}

#[test]
fn serialized_contract_shapes_do_not_contain_secret_material_fields() {
    let forbidden = [
        "secret",
        "secretValue",
        "secret_value",
        "apiKey",
        "api_key",
        "privateKey",
        "private_key",
        "password",
        "accessToken",
        "access_token",
    ];
    for name in [
        "event-envelope.example.json",
        "audit-event.example.json",
        "capability-request.example.json",
        "capability-grant.example.json",
        "approval-decision.example.json",
        "evidence-reference.example.json",
        "usage-cost-record.example.json",
        "task-worker-state.example.json",
    ] {
        let value = example(name);
        let serialized = serde_json::to_string(&value).unwrap();
        for key in forbidden {
            if key == "secret" {
                assert!(
                    !serialized.contains("\"secret\""),
                    "{name} contains a raw secret field"
                );
            } else {
                assert!(
                    !serialized.contains(&format!("\"{key}\"")),
                    "{name} contains forbidden secret material field {key}"
                );
            }
        }
    }
}

fn provider_event_json(event_type: &str, payload: Value) -> Value {
    serde_json::json!({
        "eventVersion": 1,
        "id": format!("pse_test_{event_type}"),
        "type": event_type,
        "turnId": "turn_test",
        "providerSessionId": "ps_test",
        "sequence": 0,
        "occurredAt": "2026-11-26T00:00:00Z",
        "payload": payload,
        "sensitivity": "internal",
        "provenance": {"source":"provider","untrustedContent":true}
    })
}

#[test]
fn remaining_provider_stream_types_validate_and_decode() {
    let cases = [
        ("message_start", serde_json::json!({"role":"assistant"})),
        ("message_end", serde_json::json!({"finishReason":"stop"})),
        (
            "tool_call_start",
            serde_json::json!({"toolCallId":"call_1","toolName":"core.fs.read"}),
        ),
        (
            "tool_call_delta",
            serde_json::json!({"toolCallId":"call_1","deltaKind":"arguments","argumentsDelta":"{\"path\":"}),
        ),
        (
            "reasoning_delta",
            serde_json::json!({"text":"summary","visibility":"summary-only"}),
        ),
        (
            "rate_limit_update",
            serde_json::json!({"status":"limited","scope":"account","retryAfterMs":1000}),
        ),
        (
            "provider_status",
            serde_json::json!({"status":"degraded","message":"upstream latency"}),
        ),
        (
            "warning",
            serde_json::json!({"code":"deprecated-field","message":"provider emitted a deprecated field"}),
        ),
        ("lifecycle", serde_json::json!({"state":"waiting-input"})),
    ];
    for (event_type, payload) in cases {
        let event = provider_event_json(event_type, payload);
        assert_valid("provider-stream-event.schema.json", &event, event_type);
        let typed: ProviderStreamEvent = serde_json::from_value(event)
            .unwrap_or_else(|error| panic!("{event_type} did not decode: {error}"));
        typed.validate_type_payload_alignment().unwrap();
    }
}

#[test]
fn capability_scope_and_cost_contract_semantics_are_explicit() {
    use godmode_types::{ApprovalMode, CapabilityId, CapabilityScope, CostStatus, UsageCostRecord};
    assert!(CapabilityId::is_valid("fs.write"));
    assert!(!CapabilityId::is_valid("fs"));
    assert!(!CapabilityId::is_valid("shell.exec"));
    assert!(ApprovalMode::Once.friction_rank() > ApprovalMode::Session.friction_rank());
    assert!(ApprovalMode::Workspace.friction_rank() > ApprovalMode::Install.friction_rank());
    let mut scope = CapabilityScope::default();
    scope.unknown.insert(
        "futureNarrowingKey".to_string(),
        Value::String("preserved-but-not-enforced".to_string()),
    );
    assert!(!scope.has_known_restrictive_key());
    let (zero, status, pricing) = UsageCostRecord::local_zero_cost_metadata();
    assert_eq!(zero, Some(0));
    assert_eq!(status, CostStatus::Reported);
    assert_eq!(pricing.as_deref(), Some("local-no-vendor-charge/v1"));
}

#[test]
fn strict_provider_terminal_and_closed_payload_semantics() {
    use godmode_types::ProviderStreamEventType;
    assert!(ProviderStreamEventType::Completed.is_terminal_truth());
    assert!(ProviderStreamEventType::Error.is_terminal_truth());
    assert!(ProviderStreamEventType::Cancelled.is_terminal_truth());
    assert!(!ProviderStreamEventType::MessageEnd.is_terminal_truth());
    assert!(ProviderStreamEventType::Lifecycle.is_nonterminal_diagnostic_or_control());
    assert!(ProviderStreamEventType::PermissionRequest.is_nonterminal_diagnostic_or_control());
    assert!(ProviderStreamEventType::QuotaUpdate.is_nonterminal_diagnostic_or_control());

    let reasoning_channel = provider_event_json(
        "message_delta",
        serde_json::json!({"text":"hidden reasoning","channel":"reasoning"}),
    );
    assert!(
        schema_validator("provider-stream-event.schema.json")
            .validate(&reasoning_channel)
            .is_err(),
        "message_delta must not expose a reasoning channel"
    );
    assert!(serde_json::from_value::<ProviderStreamEvent>(reasoning_channel).is_err());

    let loose_payload = provider_event_json(
        "warning",
        serde_json::json!({"code":"x","message":"x","vendorSpecific":true}),
    );
    assert!(
        schema_validator("provider-stream-event.schema.json")
            .validate(&loose_payload)
            .is_err(),
        "payload variants are closed"
    );
    assert!(serde_json::from_value::<ProviderStreamEvent>(loose_payload).is_err());
}

#[test]
fn domain_envelope_rejects_type_payload_mismatch_and_reserved_extension_keys() {
    let mut envelope: EventEnvelope =
        serde_json::from_value(example("event-envelope.example.json")).unwrap();
    envelope.event_type = "task.status.changed".to_string();
    assert!(envelope.validate_type_payload_alignment().is_err());

    let mut envelope: EventEnvelope =
        serde_json::from_value(example("event-envelope.example.json")).unwrap();
    envelope.additional.insert(
        "type".to_string(),
        Value::String("extension.spoof".to_string()),
    );
    assert!(serde_json::to_value(&envelope).is_err());
}

#[test]
fn audit_event_rejects_reserved_extension_keys() {
    let mut audit: AuditEvent =
        serde_json::from_value(example("audit-event.example.json")).unwrap();
    audit
        .additional
        .insert("action".to_string(), Value::String("spoofed".to_string()));
    assert!(serde_json::to_value(&audit).is_err());
}

#[test]
fn usage_schema_rejects_unpriced_costs_bad_attempt_and_wrong_zero_cost_version() {
    let validator = schema_validator("usage-cost-record.schema.json");

    let mut unpriced = example("usage-cost-record.example.json");
    unpriced["costStatus"] = Value::String("subscription".to_string());
    assert!(validator.validate(&unpriced).is_err());

    let mut missing_priced_cost = example("usage-cost-record.example.json");
    missing_priced_cost["costMicroUsd"] = Value::Null;
    missing_priced_cost["costStatus"] = Value::String("reported".to_string());
    assert!(validator.validate(&missing_priced_cost).is_err());

    let mut bad_attempt = example("usage-cost-record.example.json");
    bad_attempt["attempt"] = Value::from(0);
    assert!(validator.validate(&bad_attempt).is_err());

    let mut wrong_zero_version = example("usage-cost-record.example.json");
    wrong_zero_version["costMicroUsd"] = Value::from(0);
    wrong_zero_version["costStatus"] = Value::String("reported".to_string());
    wrong_zero_version["pricingVersion"] = Value::String("vendor-catalog/v1".to_string());
    assert!(validator.validate(&wrong_zero_version).is_err());

    let mut missing_zero_version = example("usage-cost-record.example.json");
    missing_zero_version["costMicroUsd"] = Value::from(0);
    missing_zero_version["costStatus"] = Value::String("reported".to_string());
    missing_zero_version
        .as_object_mut()
        .unwrap()
        .remove("pricingVersion");
    assert!(validator.validate(&missing_zero_version).is_err());
}
