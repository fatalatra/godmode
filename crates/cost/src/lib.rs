use godmode_core::{LatencyMetrics, TokenUsage};
use godmode_types::{CostStatus, UsageCostRecord};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const MICRO_USD_PER_USD: u128 = 1_000_000;
const TOKENS_PER_PRICE_UNIT: u128 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPricing {
    pub provider: String,
    pub model_id: String,
    pub display_name: String,
    pub input_micro_usd_per_million: u64,
    pub output_micro_usd_per_million: u64,
    pub cache_read_micro_usd_per_million: Option<u64>,
    pub cache_write_micro_usd_per_million: Option<u64>,
    pub pricing_version: String,
}

impl ModelPricing {
    pub fn new(
        provider: &'static str,
        model_id: &'static str,
        display_name: &'static str,
        input_usd_per_million_cents: u64,
        output_usd_per_million_cents: u64,
    ) -> Self {
        Self {
            provider: provider.to_string(),
            model_id: model_id.to_string(),
            display_name: display_name.to_string(),
            input_micro_usd_per_million: input_usd_per_million_cents * 10_000,
            output_micro_usd_per_million: output_usd_per_million_cents * 10_000,
            cache_read_micro_usd_per_million: None,
            cache_write_micro_usd_per_million: None,
            pricing_version: PRICING_CATALOG_VERSION.to_string(),
        }
    }

    pub fn with_cache_rates_micro_usd_per_million(
        mut self,
        cache_read: u64,
        cache_write: u64,
    ) -> Self {
        self.cache_read_micro_usd_per_million = Some(cache_read);
        self.cache_write_micro_usd_per_million = Some(cache_write);
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageMeter {
    pub tokens: TokenUsage,
    pub latency: LatencyMetrics,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostBreakdown {
    pub input_micro_usd: u64,
    pub output_micro_usd: u64,
    pub cache_read_micro_usd: u64,
    pub cache_write_micro_usd: u64,
    pub total_micro_usd: u64,
}

impl CostBreakdown {
    pub fn total_usd(self) -> f64 {
        self.total_micro_usd as f64 / MICRO_USD_PER_USD as f64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostQuote {
    pub pricing: ModelPricing,
    pub usage: UsageMeter,
    pub cost: CostBreakdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CostError {
    #[error("no pricing registered for model {0}")]
    UnknownModel(String),
    #[error("token usage is too large to price accurately")]
    Overflow,
    #[error(
        "cache token usage is present but {provider}/{model_id} has no explicit cache pricing"
    )]
    UnpricedCacheTokens { provider: String, model_id: String },
}

pub const PRICING_CATALOG_VERSION: &str = "static-pricebook/p0-v1";

/// Static P0 estimate catalog. Rates are keyed by provider as well as model ID;
/// cache reads/writes are explicit rather than silently free. This catalog is a
/// versioned estimate source, not a provider-reported authoritative price feed.
pub fn pricing_catalog() -> Vec<ModelPricing> {
    vec![
        ModelPricing::new("mock", "mock-small", "Mock Small", 100, 100)
            .with_cache_rates_micro_usd_per_million(100_000, 1_000_000),
        ModelPricing::new("openai", "gpt-4o-mini", "GPT-4o mini", 15, 60)
            .with_cache_rates_micro_usd_per_million(75_000, 150_000),
        ModelPricing::new(
            "anthropic",
            "claude-3.5-sonnet",
            "Claude 3.5 Sonnet",
            300,
            1_500,
        )
        .with_cache_rates_micro_usd_per_million(300_000, 3_750_000),
    ]
}

pub fn calculate_cost(pricing: &ModelPricing, usage: UsageMeter) -> Result<CostQuote, CostError> {
    let input = price_tokens(
        usage.tokens.input_tokens,
        pricing.input_micro_usd_per_million,
    )?;
    let output = price_tokens(
        usage.tokens.output_tokens,
        pricing.output_micro_usd_per_million,
    )?;
    let cache_read = price_cache_tokens(
        usage.tokens.cache_read_tokens,
        pricing.cache_read_micro_usd_per_million,
        pricing,
    )?;
    let cache_write = price_cache_tokens(
        usage.tokens.cache_write_tokens,
        pricing.cache_write_micro_usd_per_million,
        pricing,
    )?;
    let total = input
        .checked_add(output)
        .and_then(|total| total.checked_add(cache_read))
        .and_then(|total| total.checked_add(cache_write))
        .ok_or(CostError::Overflow)?;
    Ok(CostQuote {
        pricing: pricing.clone(),
        usage,
        cost: CostBreakdown {
            input_micro_usd: input,
            output_micro_usd: output,
            cache_read_micro_usd: cache_read,
            cache_write_micro_usd: cache_write,
            total_micro_usd: total,
        },
    })
}

pub fn calculate_for_provider_model(
    catalog: &[ModelPricing],
    provider: &str,
    model_id: &str,
    usage: UsageMeter,
) -> Result<CostQuote, CostError> {
    let pricing = catalog
        .iter()
        .find(|item| item.provider == provider && item.model_id == model_id)
        .ok_or_else(|| CostError::UnknownModel(format!("{provider}/{model_id}")))?;
    calculate_cost(pricing, usage)
}

fn price_cache_tokens(
    tokens: u64,
    micro_usd_per_million: Option<u64>,
    pricing: &ModelPricing,
) -> Result<u64, CostError> {
    if tokens == 0 {
        return Ok(0);
    }
    let rate = micro_usd_per_million.ok_or_else(|| CostError::UnpricedCacheTokens {
        provider: pricing.provider.clone(),
        model_id: pricing.model_id.clone(),
    })?;
    price_tokens(tokens, rate)
}

fn price_tokens(tokens: u64, micro_usd_per_million: u64) -> Result<u64, CostError> {
    let numerator = (tokens as u128)
        .checked_mul(micro_usd_per_million as u128)
        .ok_or(CostError::Overflow)?;
    u64::try_from(numerator / TOKENS_PER_PRICE_UNIT).map_err(|_| CostError::Overflow)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BudgetState {
    Normal,
    Warning,
    Critical,
    Exceeded,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetCaps {
    pub hard_cap_micro_usd: Option<u64>,
    pub soft_cap_micro_usd: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostStatusCounts {
    pub reported: u64,
    pub estimated: u64,
    pub unknown: u64,
    pub subscription: u64,
    pub quota: u64,
}

/// Aggregate monetary truth without inventing precision. `priced_micro_usd_floor`
/// is the sum of only reported/estimated records that carry a value.
/// `authoritative_micro_usd` is present only when every record is reported with
/// a provider-authoritative value; estimated, subscription, quota and unknown
/// records never contribute fake exact dollars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendAggregate {
    pub priced_micro_usd_floor: u64,
    pub authoritative_micro_usd: Option<u64>,
    pub missing_priced_cost: bool,
    pub has_estimated_cost: bool,
    pub has_inexact_cost: bool,
    pub status_counts: CostStatusCounts,
}

pub fn aggregate_usage_costs(records: &[UsageCostRecord]) -> SpendAggregate {
    let mut aggregate = SpendAggregate {
        priced_micro_usd_floor: 0,
        authoritative_micro_usd: Some(0),
        missing_priced_cost: false,
        has_estimated_cost: false,
        has_inexact_cost: false,
        status_counts: CostStatusCounts::default(),
    };
    let mut authoritative_total = 0_u64;
    for record in records {
        match record.cost_status {
            CostStatus::Reported => {
                aggregate.status_counts.reported += 1;
                if let Some(cost) = record.cost_micro_usd {
                    aggregate.priced_micro_usd_floor =
                        aggregate.priced_micro_usd_floor.saturating_add(cost);
                    authoritative_total = authoritative_total.saturating_add(cost);
                } else {
                    aggregate.missing_priced_cost = true;
                    aggregate.authoritative_micro_usd = None;
                }
            }
            CostStatus::Estimated => {
                aggregate.status_counts.estimated += 1;
                aggregate.has_estimated_cost = true;
                aggregate.authoritative_micro_usd = None;
                if let Some(cost) = record.cost_micro_usd {
                    aggregate.priced_micro_usd_floor =
                        aggregate.priced_micro_usd_floor.saturating_add(cost);
                } else {
                    aggregate.missing_priced_cost = true;
                }
            }
            CostStatus::Unknown => {
                aggregate.status_counts.unknown += 1;
                aggregate.has_inexact_cost = true;
                aggregate.authoritative_micro_usd = None;
            }
            CostStatus::Subscription => {
                aggregate.status_counts.subscription += 1;
                aggregate.has_inexact_cost = true;
                aggregate.authoritative_micro_usd = None;
            }
            CostStatus::Quota => {
                aggregate.status_counts.quota += 1;
                aggregate.has_inexact_cost = true;
                aggregate.authoritative_micro_usd = None;
            }
        }
    }
    if aggregate.authoritative_micro_usd.is_some() {
        aggregate.authoritative_micro_usd = Some(authoritative_total);
    }
    aggregate
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetEvaluation {
    pub state: BudgetState,
    pub authoritative_micro_usd: Option<u64>,
    pub priced_micro_usd_floor: u64,
    pub soft_cap_floor_crossed: bool,
    pub hard_cap_floor_reached: bool,
}

/// Evaluate canonical UI budget states. Unknown/subscription/quota usage never
/// becomes zero or exact spend. A known priced floor can still exceed a cap even
/// when the complete total is unknown.
pub fn evaluate_budget(caps: BudgetCaps, spend: SpendAggregate) -> BudgetEvaluation {
    let hard_cap_floor_reached = caps
        .hard_cap_micro_usd
        .is_some_and(|cap| spend.priced_micro_usd_floor >= cap);
    let soft_cap_floor_crossed = caps
        .soft_cap_micro_usd
        .is_some_and(|cap| spend.priced_micro_usd_floor >= cap);

    let state = if hard_cap_floor_reached {
        BudgetState::Exceeded
    } else if caps
        .hard_cap_micro_usd
        .is_some_and(|cap| spend.priced_micro_usd_floor >= cap.saturating_mul(9) / 10)
    {
        BudgetState::Critical
    } else if soft_cap_floor_crossed {
        BudgetState::Warning
    } else if spend.has_inexact_cost || spend.missing_priced_cost {
        BudgetState::Unknown
    } else {
        BudgetState::Normal
    };

    BudgetEvaluation {
        state,
        authoritative_micro_usd: spend.authoritative_micro_usd,
        priced_micro_usd_floor: spend.priced_micro_usd_floor,
        soft_cap_floor_crossed,
        hard_cap_floor_reached,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreflightBudgetDecision {
    Allow,
    RejectBudgetExceeded,
    RequireNonMonetaryBudget,
    RejectInvalidEstimate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightBudgetInput {
    pub cost_status: CostStatus,
    pub estimated_cost_micro_usd: Option<u64>,
    pub hard_cap_micro_usd: Option<u64>,
    pub has_separate_token_turn_time_budget: bool,
    pub allow_inexact_under_hard_cap: bool,
}

/// Preflight policy for one prospective turn. Unknown, subscription and quota
/// costs are never compared as though they were exact dollars; under P0 default
/// they need a separate token/turn/time budget unless the user explicitly allows
/// inexact providers under a monetary cap.
pub fn evaluate_preflight_budget(input: PreflightBudgetInput) -> PreflightBudgetDecision {
    match input.cost_status {
        CostStatus::Reported | CostStatus::Estimated => {
            let Some(estimate) = input.estimated_cost_micro_usd else {
                return PreflightBudgetDecision::RejectInvalidEstimate;
            };
            if input
                .hard_cap_micro_usd
                .is_some_and(|hard_cap| estimate > hard_cap)
            {
                PreflightBudgetDecision::RejectBudgetExceeded
            } else {
                PreflightBudgetDecision::Allow
            }
        }
        CostStatus::Unknown | CostStatus::Subscription | CostStatus::Quota => {
            if input.hard_cap_micro_usd.is_some()
                && !input.allow_inexact_under_hard_cap
                && !input.has_separate_token_turn_time_budget
            {
                PreflightBudgetDecision::RequireNonMonetaryBudget
            } else {
                PreflightBudgetDecision::Allow
            }
        }
    }
}

/// Mid-stream hard-cap truth. Only reported/estimated monetary values can reach
/// a monetary hard cap. Inexact providers require separate non-monetary limits.
pub fn monetary_hard_cap_reached(
    cost_status: CostStatus,
    cost_micro_usd: Option<u64>,
    hard_cap_micro_usd: u64,
) -> bool {
    matches!(cost_status, CostStatus::Reported | CostStatus::Estimated)
        && cost_micro_usd.is_some_and(|cost| cost >= hard_cap_micro_usd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u64, output: u64) -> UsageMeter {
        UsageMeter {
            tokens: TokenUsage {
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
            latency: LatencyMetrics {
                time_to_first_token_ms: Some(120),
                total_duration_ms: 900,
            },
        }
    }

    #[test]
    fn calculates_gpt_4o_mini_sample_cost() {
        let catalog = pricing_catalog();
        let quote = calculate_for_provider_model(
            &catalog,
            "openai",
            "gpt-4o-mini",
            usage(1_000_000, 500_000),
        )
        .unwrap();
        assert_eq!(quote.cost.input_micro_usd, 150_000);
        assert_eq!(quote.cost.output_micro_usd, 300_000);
        assert_eq!(quote.cost.total_micro_usd, 450_000);
        assert!((quote.cost.total_usd() - 0.45).abs() < f64::EPSILON);
    }

    #[test]
    fn calculates_claude_sample_cost_with_fractional_tokens() {
        let catalog = pricing_catalog();
        let quote = calculate_for_provider_model(
            &catalog,
            "anthropic",
            "claude-3.5-sonnet",
            usage(10_000, 2_000),
        )
        .unwrap();
        assert_eq!(quote.cost.input_micro_usd, 30_000);
        assert_eq!(quote.cost.output_micro_usd, 30_000);
        assert_eq!(quote.cost.total_micro_usd, 60_000);
    }

    #[test]
    fn unknown_model_is_explicit_error() {
        let error = calculate_for_provider_model(
            &pricing_catalog(),
            "openai",
            "missing-model",
            usage(1, 1),
        )
        .unwrap_err();
        assert_eq!(
            error,
            CostError::UnknownModel("openai/missing-model".to_string())
        );
    }

    fn canonical_usage(cost_status: CostStatus, cost: Option<u64>) -> UsageCostRecord {
        UsageCostRecord {
            schema_version: UsageCostRecord::VERSION,
            id: format!("usage-{cost_status:?}"),
            provider_account_id: None,
            provider_session_id: None,
            turn_id: None,
            task_id: None,
            worker_id: None,
            provider: "mock".to_string(),
            model: "mock".to_string(),
            attempt: 1,
            tokens: None,
            cost_micro_usd: cost,
            cost_status,
            quota: None,
            pricing_version: None,
            timing: None,
            status: godmode_types::UsageRecordStatus::Completed,
            failure_class: None,
            idempotency_key: format!("idem-{cost_status:?}"),
            created_at: chrono::Utc::now(),
            additional: Default::default(),
        }
    }

    #[test]
    fn spend_aggregate_never_turns_inexact_cost_into_exact_zero() {
        let exact = vec![
            canonical_usage(CostStatus::Reported, Some(100)),
            canonical_usage(CostStatus::Estimated, Some(50)),
        ];
        let aggregate = aggregate_usage_costs(&exact);
        assert_eq!(aggregate.authoritative_micro_usd, None);
        assert_eq!(aggregate.priced_micro_usd_floor, 150);
        let reported_only =
            aggregate_usage_costs(&[canonical_usage(CostStatus::Reported, Some(150))]);
        assert_eq!(reported_only.authoritative_micro_usd, Some(150));

        let mixed = vec![
            canonical_usage(CostStatus::Reported, Some(100)),
            canonical_usage(CostStatus::Unknown, None),
        ];
        let aggregate = aggregate_usage_costs(&mixed);
        assert_eq!(aggregate.authoritative_micro_usd, None);
        assert_eq!(aggregate.priced_micro_usd_floor, 100);
        assert!(aggregate.has_inexact_cost);

        let estimated = aggregate_usage_costs(&[canonical_usage(CostStatus::Estimated, Some(25))]);
        assert!(estimated.has_estimated_cost);
        assert!(!estimated.has_inexact_cost);
        assert_eq!(estimated.authoritative_micro_usd, None);

        let subscription = vec![canonical_usage(CostStatus::Subscription, None)];
        assert_eq!(
            aggregate_usage_costs(&subscription).authoritative_micro_usd,
            None
        );
    }

    #[test]
    fn budget_evaluation_uses_soft_hard_critical_and_unknown_states() {
        let caps = BudgetCaps {
            hard_cap_micro_usd: Some(1_000),
            soft_cap_micro_usd: Some(500),
        };
        let normal = aggregate_usage_costs(&[canonical_usage(CostStatus::Reported, Some(100))]);
        assert_eq!(evaluate_budget(caps, normal).state, BudgetState::Normal);
        let warning = aggregate_usage_costs(&[canonical_usage(CostStatus::Estimated, Some(500))]);
        assert_eq!(evaluate_budget(caps, warning).state, BudgetState::Warning);
        let critical = aggregate_usage_costs(&[canonical_usage(CostStatus::Estimated, Some(900))]);
        assert_eq!(evaluate_budget(caps, critical).state, BudgetState::Critical);
        let exceeded = aggregate_usage_costs(&[canonical_usage(CostStatus::Reported, Some(1_000))]);
        assert_eq!(evaluate_budget(caps, exceeded).state, BudgetState::Exceeded);

        let unknown = aggregate_usage_costs(&[canonical_usage(CostStatus::Quota, None)]);
        assert_eq!(evaluate_budget(caps, unknown).state, BudgetState::Unknown);
        let unknown_but_floor_exceeded = aggregate_usage_costs(&[
            canonical_usage(CostStatus::Reported, Some(1_000)),
            canonical_usage(CostStatus::Unknown, None),
        ]);
        assert_eq!(
            evaluate_budget(caps, unknown_but_floor_exceeded).state,
            BudgetState::Exceeded
        );
    }

    #[test]
    fn preflight_and_midstream_helpers_preserve_cost_semantics() {
        let hard = Some(1_000);
        assert_eq!(
            evaluate_preflight_budget(PreflightBudgetInput {
                cost_status: CostStatus::Estimated,
                estimated_cost_micro_usd: Some(1_001),
                hard_cap_micro_usd: hard,
                has_separate_token_turn_time_budget: false,
                allow_inexact_under_hard_cap: false,
            }),
            PreflightBudgetDecision::RejectBudgetExceeded
        );
        assert_eq!(
            evaluate_preflight_budget(PreflightBudgetInput {
                cost_status: CostStatus::Unknown,
                estimated_cost_micro_usd: None,
                hard_cap_micro_usd: hard,
                has_separate_token_turn_time_budget: false,
                allow_inexact_under_hard_cap: false,
            }),
            PreflightBudgetDecision::RequireNonMonetaryBudget
        );
        assert_eq!(
            evaluate_preflight_budget(PreflightBudgetInput {
                cost_status: CostStatus::Subscription,
                estimated_cost_micro_usd: None,
                hard_cap_micro_usd: hard,
                has_separate_token_turn_time_budget: true,
                allow_inexact_under_hard_cap: false,
            }),
            PreflightBudgetDecision::Allow
        );
        assert!(monetary_hard_cap_reached(
            CostStatus::Reported,
            Some(1_000),
            1_000
        ));
        assert!(!monetary_hard_cap_reached(
            CostStatus::Quota,
            Some(1_000),
            1_000
        ));
    }

    fn usage_with_cache(input: u64, output: u64, read: u64, write: u64) -> UsageMeter {
        let mut meter = usage(input, output);
        meter.tokens.cache_read_tokens = read;
        meter.tokens.cache_write_tokens = write;
        meter
    }

    #[test]
    fn cache_tokens_are_priced_explicitly_and_catalog_is_versioned() {
        let catalog = pricing_catalog();
        let quote = calculate_for_provider_model(
            &catalog,
            "openai",
            "gpt-4o-mini",
            usage_with_cache(1_000_000, 500_000, 1_000_000, 500_000),
        )
        .unwrap();
        assert_eq!(quote.cost.input_micro_usd, 150_000);
        assert_eq!(quote.cost.output_micro_usd, 300_000);
        assert_eq!(quote.cost.cache_read_micro_usd, 75_000);
        assert_eq!(quote.cost.cache_write_micro_usd, 75_000);
        assert_eq!(quote.cost.total_micro_usd, 600_000);
        assert_eq!(quote.pricing.pricing_version, PRICING_CATALOG_VERSION);
    }

    #[test]
    fn pricing_lookup_uses_provider_and_model_key() {
        let catalog = vec![
            ModelPricing::new("provider-a", "same-model", "A", 100, 100),
            ModelPricing::new("provider-b", "same-model", "B", 200, 200),
        ];
        let quote =
            calculate_for_provider_model(&catalog, "provider-b", "same-model", usage(1_000_000, 0))
                .unwrap();
        assert_eq!(quote.cost.input_micro_usd, 2_000_000);
        assert_eq!(quote.pricing.provider, "provider-b");
    }

    #[test]
    fn unpriced_cache_tokens_are_error_not_free() {
        let pricing = ModelPricing::new("provider-a", "cacheless", "Cacheless", 100, 100);
        let error = calculate_cost(&pricing, usage_with_cache(0, 0, 1, 0)).unwrap_err();
        assert_eq!(
            error,
            CostError::UnpricedCacheTokens {
                provider: "provider-a".to_string(),
                model_id: "cacheless".to_string(),
            }
        );
    }
}
