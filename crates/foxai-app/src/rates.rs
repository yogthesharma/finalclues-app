//! Per-mode billing rates for the mode button (C7 v3).
//!
//! The desktop app reads `GET /api/billing/rates` with its C1 Bearer token.
//! The response is cached for five minutes so opening a meeting does not hit
//! the rate-limited endpoint every time; the cache is dropped when a meeting
//! ends or a top-up is detected. Any failure — a signed-out app, an older
//! server without the endpoint (`404`), `401`, or a malformed body — simply
//! produces no rate text.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use foxai_core::api::BillingRates;
use serde::Serialize;

/// How long a successful (or silently empty) rates read is reused.
pub(crate) const RATES_TTL: Duration = Duration::from_secs(5 * 60);

/// Per-mode rates and minutes-left shown in the mode button's tooltip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeRates {
    /// Assist cents per minute; `None` when the API did not publish it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assist_cents_per_minute: Option<i64>,
    /// Notes cents per minute; `None` when the API did not publish it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes_cents_per_minute: Option<i64>,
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

/// Keep only published positive rates so the page never formats a made-up or
/// zero price. Minutes keep `-1` (unlimited) and `0` (none left).
pub(crate) fn mode_rates_from(rates: Option<&BillingRates>) -> ModeRates {
    let Some(rates) = rates else {
        return ModeRates::default();
    };
    ModeRates {
        assist_cents_per_minute: positive(rates.assist_cents_per_min),
        notes_cents_per_minute: positive(rates.notes_cents_per_min),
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
            }
        );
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
