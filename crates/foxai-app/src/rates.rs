//! Per-mode billing rates for the mode button (C7 v3/v4).
//!
//! The desktop app reads `GET /api/billing/rates` with its C1 Bearer token.
//! The response is cached for five minutes so opening a meeting does not hit
//! the rate-limited endpoint every time; the cache is dropped when a meeting
//! ends or a top-up is detected. Any failure — a signed-out app, an older
//! server without the endpoint (`404`), `401`, or a malformed body — simply
//! produces no rate text.
//!
//! C7 v4 moves the balance to **credits**: the same read carries the `credits`
//! buckets, the `*_credits_per_min` rates and the plan summary the settings
//! account card shows. The older dollar fields are still parsed so an older
//! server keeps working; the page prefers credits when the server sent them.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use foxai_core::api::BillingRates;
use serde::Serialize;

/// How long a successful (or silently empty) rates read is reused.
pub(crate) const RATES_TTL: Duration = Duration::from_secs(5 * 60);

/// Per-mode rates, credit buckets and minutes-left for the mode button's
/// tooltip and the settings account card (C7 v3/v4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeRates {
    /// Assist credits per minute (C7 v4); `None` when the API did not publish it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assist_credits_per_minute: Option<i64>,
    /// Notes credits per minute (C7 v4); `None` when the API did not publish it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_credits_per_minute: Option<i64>,
    /// Assist cents per minute (C7 v3 fallback); `None` when not published.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assist_cents_per_minute: Option<i64>,
    /// Notes cents per minute (C7 v3 fallback); `None` when not published.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_cents_per_minute: Option<i64>,
    /// Total spendable credits (C7 v4); `None` when the server omitted them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits_total: Option<i64>,
    /// Credits in the current plan period (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits_plan: Option<i64>,
    /// Credits in the never-expiring pack bucket (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits_pack: Option<i64>,
    /// True when the plan has unlimited credits (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits_unlimited: Option<bool>,
    /// Active plan code (`plus`, `pro`), when subscribed (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_code: Option<String>,
    /// Active plan name, when subscribed (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_name: Option<String>,
    /// Credits granted each plan period (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_monthly_credits: Option<i64>,
    /// RFC 3339 end of the current plan period (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_period_end: Option<String>,
    /// True when the plan ends at the period end (C7 v4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_cancel_at_period_end: Option<bool>,
    /// Assist minutes left from the balance (`-1` unlimited).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mins_left_assist: Option<i64>,
    /// Notes minutes left from the balance (`-1` unlimited).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mins_left_notes: Option<i64>,
}

fn positive(value: Option<i64>) -> Option<i64> {
    value.filter(|value| *value > 0)
}

fn minutes(value: Option<i64>) -> Option<i64> {
    value.filter(|value| *value >= -1)
}

fn non_empty(value: Option<&String>) -> Option<String> {
    value
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Keep only published positive rates so the page never formats a made-up or
/// zero price. Minutes keep `-1` (unlimited) and `0` (none left). Credits are
/// kept as published (a pack bucket may be negative after debt).
pub(crate) fn mode_rates_from(rates: Option<&BillingRates>) -> ModeRates {
    let Some(rates) = rates else {
        return ModeRates::default();
    };
    let plan = rates.plan.as_ref();
    ModeRates {
        assist_credits_per_minute: positive(rates.assist_credits_per_min),
        notes_credits_per_minute: positive(rates.notes_credits_per_min),
        assist_cents_per_minute: positive(rates.assist_cents_per_min),
        notes_cents_per_minute: positive(rates.notes_cents_per_min),
        credits_total: rates.credits.as_ref().map(|credits| credits.total),
        credits_plan: rates.credits.as_ref().map(|credits| credits.plan),
        credits_pack: rates.credits.as_ref().map(|credits| credits.pack),
        credits_unlimited: rates.credits.as_ref().map(|credits| credits.unlimited),
        plan_code: plan.and_then(|plan| non_empty(Some(&plan.code))),
        plan_name: plan.and_then(|plan| non_empty(Some(&plan.name))),
        plan_monthly_credits: plan.and_then(|plan| plan.monthly_credits),
        plan_period_end: plan.and_then(|plan| non_empty(plan.period_end.as_ref())),
        plan_cancel_at_period_end: plan.map(|plan| plan.cancel_at_period_end),
        mins_left_assist: minutes(rates.mins_left_assist),
        mins_left_notes: minutes(rates.mins_left_notes),
    }
}

#[derive(Debug, Clone)]
struct CachedRates {
    rates: ModeRates,
    stored_at: Instant,
}

/// A small five-minute cache for the rates read model.
#[derive(Debug)]
pub(crate) struct ModeRatesCache {
    ttl: Duration,
    entry: Mutex<Option<CachedRates>>,
}

impl Default for ModeRatesCache {
    fn default() -> Self {
        Self::new(RATES_TTL)
    }
}

impl ModeRatesCache {
    fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entry: Mutex::new(None),
        }
    }

    /// The cached rates when they are still fresh.
    fn get_at(&self, now: Instant) -> Option<ModeRates> {
        let entry = self
            .entry
            .lock()
            .expect("rates cache mutex is not poisoned");
        let cached = entry.as_ref()?;
        let age = now
            .checked_duration_since(cached.stored_at)
            .unwrap_or_default();
        (age < self.ttl).then(|| cached.rates.clone())
    }

    /// The cached rates when they are still fresh.
    pub(crate) fn get(&self) -> Option<ModeRates> {
        self.get_at(Instant::now())
    }

    fn store_at(&self, rates: ModeRates, now: Instant) {
        *self
            .entry
            .lock()
            .expect("rates cache mutex is not poisoned") = Some(CachedRates {
            rates,
            stored_at: now,
        });
    }

    /// Remember a read (including a silently empty fallback) for the TTL.
    pub(crate) fn store(&self, rates: ModeRates) {
        self.store_at(rates, Instant::now());
    }

    /// Drop the cached read so the next tooltip asks fox-api again.
    pub(crate) fn invalidate(&self) {
        *self
            .entry
            .lock()
            .expect("rates cache mutex is not poisoned") = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn published() -> BillingRates {
        BillingRates {
            assist_cents_per_min: Some(8),
            notes_cents_per_min: Some(3),
            mins_left_assist: Some(52),
            mins_left_notes: Some(140),
            plan: None,
            plans_enabled: false,
            ..BillingRates::default()
        }
    }

    #[test]
    fn only_published_positive_rates_and_real_minutes_are_used() {
        assert_eq!(mode_rates_from(None), ModeRates::default());
        assert_eq!(
            mode_rates_from(Some(&published())),
            ModeRates {
                assist_cents_per_minute: Some(8),
                notes_cents_per_minute: Some(3),
                mins_left_assist: Some(52),
                mins_left_notes: Some(140),
                ..ModeRates::default()
            }
        );

        // Zero/negative rates are ignored, and minutes keep -1 (unlimited)
        // but drop nonsense below it.
        let odd = BillingRates {
            assist_cents_per_min: Some(0),
            notes_cents_per_min: Some(-1),
            mins_left_assist: Some(-1),
            mins_left_notes: Some(-5),
            ..BillingRates::default()
        };
        assert_eq!(
            mode_rates_from(Some(&odd)),
            ModeRates {
                assist_cents_per_minute: None,
                notes_cents_per_minute: None,
                mins_left_assist: Some(-1),
                mins_left_notes: None,
                ..ModeRates::default()
            }
        );
    }

    #[test]
    fn credits_v4_fields_are_read_and_older_servers_stay_empty() {
        // The v4 shape: credits, the new per-minute rates and a plan summary.
        let v4 = BillingRates {
            unit: Some("credits".to_owned()),
            credits: Some(foxai_core::api::CreditsBalance {
                total: 2450,
                plan: 1950,
                pack: 500,
                unlimited: false,
            }),
            assist_credits_per_min: Some(8),
            notes_credits_per_min: Some(3),
            mins_left_assist: Some(306),
            mins_left_notes: Some(816),
            plan: Some(foxai_core::api::BillingPlanSummary {
                code: "plus".to_owned(),
                name: "Plus".to_owned(),
                monthly_credits: Some(2000),
                period_end: Some("2027-01-01T00:00:00Z".to_owned()),
                cancel_at_period_end: false,
                ..foxai_core::api::BillingPlanSummary::default()
            }),
            ..BillingRates::default()
        };
        let view = mode_rates_from(Some(&v4));
        assert_eq!(view.assist_credits_per_minute, Some(8));
        assert_eq!(view.notes_credits_per_minute, Some(3));
        assert_eq!(view.credits_total, Some(2450));
        assert_eq!(view.credits_plan, Some(1950));
        assert_eq!(view.credits_pack, Some(500));
        assert_eq!(view.credits_unlimited, Some(false));
        assert_eq!(view.plan_code.as_deref(), Some("plus"));
        assert_eq!(view.plan_name.as_deref(), Some("Plus"));
        assert_eq!(view.plan_monthly_credits, Some(2000));
        assert_eq!(
            view.plan_period_end.as_deref(),
            Some("2027-01-01T00:00:00Z")
        );
        assert_eq!(view.plan_cancel_at_period_end, Some(false));

        // An older server (dollars only) leaves every credit field empty.
        let old = mode_rates_from(Some(&published()));
        assert_eq!(old.credits_total, None);
        assert_eq!(old.assist_credits_per_minute, None);
        assert_eq!(old.plan_code, None);
        assert_eq!(old.plan_period_end, None);
    }

    #[test]
    fn cache_expires_after_five_minutes() {
        let cache = ModeRatesCache::default();
        let now = Instant::now();
        let rates = ModeRates {
            assist_cents_per_minute: Some(8),
            ..ModeRates::default()
        };
        cache.store_at(rates.clone(), now);
        assert_eq!(cache.get_at(now), Some(rates.clone()));
        assert_eq!(
            cache.get_at(now + RATES_TTL - Duration::from_secs(1)),
            Some(rates)
        );
        assert_eq!(cache.get_at(now + RATES_TTL), None);
    }

    #[test]
    fn invalidating_forces_a_fresh_read() {
        let cache = ModeRatesCache::default();
        cache.store(published_rates());
        assert!(cache.get().is_some());
        cache.invalidate();
        assert_eq!(cache.get(), None);
    }

    fn published_rates() -> ModeRates {
        mode_rates_from(Some(&published()))
    }
}
