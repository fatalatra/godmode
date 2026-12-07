use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION: &str = "local-no-vendor-charge/v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CostStatus {
    Reported,
    Estimated,
    Unknown,
    Subscription,
    Quota,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageRecordStatus {
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTokens {
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default)]
    pub cached_input: Option<u64>,
    #[serde(default)]
    pub reasoning: Option<u64>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default)]
    pub consumed: Option<f64>,
    #[serde(default)]
    pub remaining: Option<f64>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTiming {
    #[serde(default)]
    pub connect_ms: Option<u64>,
    #[serde(default)]
    pub ttft_ms: Option<u64>,
    #[serde(default)]
    pub total_ms: Option<u64>,
    #[serde(default)]
    pub connection_reused: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageCostRecord {
    pub schema_version: u8,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<UsageTokens>,
    /// Nullable integer micro-USD. Null is explicit absence of monetary precision;
    /// it is never a substitute for unknown cost. Zero is meaningful only when the
    /// provider/plan authoritative model says the direct vendor charge is zero.
    pub cost_micro_usd: Option<u64>,
    pub cost_status: CostStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<QuotaUsage>,
    #[serde(default)]
    pub pricing_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<UsageTiming>,
    pub status: UsageRecordStatus,
    #[serde(default)]
    pub failure_class: Option<String>,
    pub idempotency_key: String,
    pub created_at: DateTime<Utc>,
    #[serde(flatten)]
    pub additional: BTreeMap<String, Value>,
}

impl UsageCostRecord {
    pub const VERSION: u8 = 1;

    pub fn local_zero_cost_metadata() -> (Option<u64>, CostStatus, Option<String>) {
        (
            Some(0),
            CostStatus::Reported,
            Some(LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION.to_string()),
        )
    }

    pub fn validate_cost_semantics(&self) -> Result<(), UsageCostContractError> {
        match self.cost_status {
            CostStatus::Reported | CostStatus::Estimated => {
                if self.cost_micro_usd.is_none() {
                    return Err(UsageCostContractError::MissingCostForPricedStatus);
                }
            }
            CostStatus::Unknown | CostStatus::Subscription | CostStatus::Quota => {
                if self.cost_micro_usd.is_some() {
                    return Err(UsageCostContractError::UnexpectedCostForUnpricedStatus);
                }
            }
        }
        if self.attempt == 0 {
            return Err(UsageCostContractError::InvalidAttempt);
        }
        if self.cost_micro_usd == Some(0)
            && self.cost_status == CostStatus::Reported
            && self.pricing_version.as_deref() != Some(LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION)
        {
            return Err(UsageCostContractError::ZeroReportedCostRequiresLocalPricingVersion);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UsageCostContractError {
    #[error("reported/estimated cost status requires costMicroUsd; use unknown/subscription/quota when precision is unavailable")]
    MissingCostForPricedStatus,
    #[error("unknown/subscription/quota records must carry null costMicroUsd to avoid double-counting budget spend")]
    UnexpectedCostForUnpricedStatus,
    #[error("usage record attempt must be at least 1")]
    InvalidAttempt,
    #[error("zero reported cost requires pricingVersion local-no-vendor-charge/v1")]
    ZeroReportedCostRequiresLocalPricingVersion,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn record() -> UsageCostRecord {
        UsageCostRecord {
            schema_version: UsageCostRecord::VERSION,
            id: "usage_test".to_string(),
            provider_account_id: None,
            provider_session_id: None,
            turn_id: None,
            task_id: None,
            worker_id: None,
            provider: "mock".to_string(),
            model: "mock-small".to_string(),
            attempt: 1,
            tokens: None,
            cost_micro_usd: Some(1),
            cost_status: CostStatus::Reported,
            quota: None,
            pricing_version: None,
            timing: None,
            status: UsageRecordStatus::Completed,
            failure_class: None,
            idempotency_key: "idem_test".to_string(),
            created_at: Utc::now(),
            additional: BTreeMap::new(),
        }
    }

    #[test]
    fn usage_cost_validation_enforces_status_attempt_and_local_zero_cost() {
        let mut value = record();
        value.cost_status = CostStatus::Subscription;
        assert_eq!(
            value.validate_cost_semantics(),
            Err(UsageCostContractError::UnexpectedCostForUnpricedStatus)
        );
        let mut value = record();
        value.cost_micro_usd = None;
        assert_eq!(
            value.validate_cost_semantics(),
            Err(UsageCostContractError::MissingCostForPricedStatus)
        );
        let mut value = record();
        value.attempt = 0;
        assert_eq!(
            value.validate_cost_semantics(),
            Err(UsageCostContractError::InvalidAttempt)
        );
        let mut value = record();
        value.cost_micro_usd = Some(0);
        assert_eq!(
            value.validate_cost_semantics(),
            Err(UsageCostContractError::ZeroReportedCostRequiresLocalPricingVersion)
        );
        value.pricing_version = Some(LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION.to_string());
        assert!(value.validate_cost_semantics().is_ok());
    }
}
