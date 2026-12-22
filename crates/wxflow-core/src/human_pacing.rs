//! Human-paced scheduling guards for greeting messages.
//!
//! The sole purpose of this module is to keep automated greetings within a
//! believable human rhythm: small daily volume, random gaps, active hours only,
//! and a per-contact cooldown. It is a *guard*, not a scheduler: it answers
//! "is it safe to send one now?" and never triggers a send itself.
//!
//! Values are conservative defaults; the desktop layer can override them, but
//! caps are hard-clamped so a misconfigured client cannot turn greetings into
//! a batch-marketing blast.

use chrono::{Datelike, Duration, Local, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};

/// Hard ceiling regardless of caller configuration.
pub const HARD_MAX_PER_DAY: i64 = 50;
pub const HARD_MAX_PER_HOUR: i64 = 12;
pub const MIN_GAP_SECONDS: i64 = 5;
pub const CONTACT_COOLDOWN_DAYS: i64 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PacingConfig {
    pub max_per_day: i64,
    pub max_per_hour: i64,
    pub min_gap_seconds: i64,
    pub max_gap_seconds: i64,
    pub active_start: String,
    pub active_end: String,
    pub contact_cooldown_days: i64,
    /// Weekday-only sending is the human default for business greetings.
    pub weekdays_only: bool,
}

impl Default for PacingConfig {
    fn default() -> Self {
        Self {
            max_per_day: 30,
            max_per_hour: 8,
            min_gap_seconds: 5,
            max_gap_seconds: 30,
            active_start: "09:00".to_owned(),
            active_end: "21:00".to_owned(),
            contact_cooldown_days: CONTACT_COOLDOWN_DAYS,
            weekdays_only: false,
        }
    }
}

impl PacingConfig {
    pub fn clamped(&self) -> Self {
        let mut value = self.clone();
        value.max_per_day = value.max_per_day.clamp(1, HARD_MAX_PER_DAY);
        value.max_per_hour = value.max_per_hour.clamp(1, HARD_MAX_PER_HOUR);
        value.min_gap_seconds = value.min_gap_seconds.clamp(MIN_GAP_SECONDS, 600);
        value.max_gap_seconds = value.max_gap_seconds.max(value.min_gap_seconds).min(300);
        value.contact_cooldown_days = value.contact_cooldown_days.clamp(1, 30);
        value
    }

    fn active_window(&self) -> Option<(NaiveTime, NaiveTime)> {
        let start = NaiveTime::parse_from_str(&self.active_start, "%H:%M").ok()?;
        let end = NaiveTime::parse_from_str(&self.active_end, "%H:%M").ok()?;
        Some((start, end))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PacingDecision {
    Allow,
    OutsideActiveHours,
    Weekend,
    DailyCapReached,
    HourlyCapReached,
    TooSoon,
    ContactCoolingDown,
    InvalidConfig,
}

impl PacingDecision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    pub fn reason(&self) -> &'static str {
        match self {
            Self::Allow => "允许发送",
            Self::OutsideActiveHours => "当前不在活跃时段",
            Self::Weekend => "周末不发送",
            Self::DailyCapReached => "今日已达上限",
            Self::HourlyCapReached => "本小时已达上限",
            Self::TooSoon => "与上一条间隔过短",
            Self::ContactCoolingDown => "该联系人尚在冷却期",
            Self::InvalidConfig => "节奏配置无效",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PacingSnapshot {
    pub sent_today: i64,
    pub sent_last_hour: i64,
    /// Seconds since the most recent greeting, i64::MAX if never.
    pub seconds_since_last: i64,
    /// Days since this contact's last greeting, i64::MAX if never.
    pub contact_cooldown_days: i64,
}

/// Deterministic decision function. Randomness is applied by the caller when
/// choosing the actual delay inside [min_gap_seconds, max_gap_seconds].
pub fn evaluate(config: &PacingConfig, snapshot: &PacingSnapshot) -> PacingDecision {
    let config = config.clamped();
    let Some((start, end)) = config.active_window() else {
        return PacingDecision::InvalidConfig;
    };
    let now = Local::now();
    let time = now.time();
    if time < start || time > end {
        return PacingDecision::OutsideActiveHours;
    }
    if config.weekdays_only && matches!(now.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
        return PacingDecision::Weekend;
    }
    if snapshot.sent_today >= config.max_per_day {
        return PacingDecision::DailyCapReached;
    }
    if snapshot.sent_last_hour >= config.max_per_hour {
        return PacingDecision::HourlyCapReached;
    }
    if snapshot.seconds_since_last < config.min_gap_seconds {
        return PacingDecision::TooSoon;
    }
    if snapshot.contact_cooldown_days < config.contact_cooldown_days {
        return PacingDecision::ContactCoolingDown;
    }
    PacingDecision::Allow
}

/// Choose a random delay in the configured range. Uses a time-seeded PRNG;
/// no external crate needed for this single uniform draw.
pub fn random_delay_seconds(config: &PacingConfig) -> i64 {
    let config = config.clamped();
    let span = (config.max_gap_seconds - config.min_gap_seconds + 1).max(1) as u64;
    let seed = Local::now().timestamp_nanos_opt().unwrap_or(0) as u64
        ^ std::process::id() as u64
        ^ (&config.active_start as *const String as usize as u64);
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    state ^= state >> 33;
    config.min_gap_seconds + (state % span) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_are_hard_clamped() {
        let config = PacingConfig {
            max_per_day: 1000,
            max_per_hour: 999,
            min_gap_seconds: 0,
            max_gap_seconds: 1,
            ..PacingConfig::default()
        };
        let clamped = config.clamped();
        assert_eq!(clamped.max_per_day, HARD_MAX_PER_DAY);
        assert_eq!(clamped.max_per_hour, HARD_MAX_PER_HOUR);
        assert_eq!(clamped.min_gap_seconds, MIN_GAP_SECONDS);
        assert_eq!(clamped.max_gap_seconds, MIN_GAP_SECONDS);
    }

    #[test]
    fn daily_cap_blocks() {
        let config = PacingConfig::default();
        let snapshot = PacingSnapshot {
            sent_today: config.max_per_day,
            sent_last_hour: 0,
            seconds_since_last: i64::MAX,
            contact_cooldown_days: i64::MAX,
        };
        assert_eq!(evaluate(&config, &snapshot), PacingDecision::DailyCapReached);
    }

    #[test]
    fn too_soon_and_contact_cooldown_block() {
        let config = PacingConfig::default();
        let snapshot = PacingSnapshot {
            sent_today: 0,
            sent_last_hour: 0,
            seconds_since_last: config.min_gap_seconds - 1,
            contact_cooldown_days: i64::MAX,
        };
        assert_eq!(evaluate(&config, &snapshot), PacingDecision::TooSoon);
        let snapshot2 = PacingSnapshot {
            seconds_since_last: i64::MAX,
            contact_cooldown_days: 1,
            ..snapshot
        };
        assert_eq!(evaluate(&config, &snapshot2), PacingDecision::ContactCoolingDown);
    }

    #[test]
    fn random_delay_stays_in_range() {
        let config = PacingConfig::default();
        for _ in 0..50 {
            let delay = random_delay_seconds(&config);
            assert!(delay >= config.min_gap_seconds);
            assert!(delay <= config.max_gap_seconds);
        }
    }
}
