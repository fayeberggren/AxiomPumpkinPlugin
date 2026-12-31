/// Per-player section dispatch rate limiter matching `AxiomPaperPlugin`.
///
/// Tokens are tracked in 1/20th-section units so a 1-tick refill adds `rate_limit`
/// units (i.e. `rate_limit` sections per second, capped at `rate_limit` sections).
#[derive(Debug, Clone)]
pub struct DispatchRateLimiter {
    /// Allowed sections per second (0 disables rate limiting, represented internally as unlimited).
    rate_limit: i32,
    /// Remaining capacity in 1/20th-section units.
    units: i64,
}

impl DispatchRateLimiter {
    pub const fn new(rate_limit: i32) -> Self {
        let clamped = if rate_limit <= 0 { 1024 } else { rate_limit };
        Self {
            rate_limit: clamped,
            units: (clamped as i64) * 20,
        }
    }

    pub const fn rate_limit(&self) -> i32 {
        self.rate_limit
    }

    pub const fn available_sections(&self) -> i32 {
        (self.units / 20) as i32
    }

    /// Advances by 1 server tick (1/20th second). Returns `Some((delta_added, max))`
    /// whenever the integer available section count increased.
    pub fn tick(&mut self) -> Option<(i32, i32)> {
        let max_units = (self.rate_limit as i64) * 20;
        let before = (self.units / 20) as i32;
        self.units = (self.units + i64::from(self.rate_limit)).min(max_units);
        let after = (self.units / 20) as i32;
        if after > before {
            Some((after - before, self.rate_limit))
        } else {
            None
        }
    }

    /// Attempts to consume `sections` from the bucket. Returns `true` if allowed,
    /// or `false` if the player exceeded their rate limit.
    pub fn try_consume(&mut self, sections: usize) -> bool {
        let cost = i64::try_from(sections)
            .unwrap_or(i64::MAX)
            .saturating_mul(20);
        // Allow small burst grace matching client latency (up to 1 second negative slack),
        // rejecting severe abuse.
        let min_slack = -i64::from(self.rate_limit) * 20;
        let next = self.units.saturating_sub(cost);
        if next < min_slack {
            return false;
        }
        self.units = next;
        true
    }
}
