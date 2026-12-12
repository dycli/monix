//! FSRS-6 (Free Spaced Repetition Scheduler v6) memory model.
//!
//! Implements the open-spaced-repetition FSRS-6 DSR (Difficulty, Stability,
//! Retrievability) equations with the 21 default weights trained on Anki review
//! corpora. Pure math, zero external dependencies, deterministic and unit-tested.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

/// Official FSRS-6 default parameters (w0..w20).
pub const DEFAULT_WEIGHTS: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835,
    0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542,
];

pub const DEFAULT_DESIRED_RETENTION: f64 = 0.90;
pub const MIN_STABILITY: f64 = 0.01;
pub const MAX_STABILITY: f64 = 36500.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rating {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

impl Rating {
    pub fn from_i64(v: i64) -> Result<Self, String> {
        match v {
            1 => Ok(Self::Again),
            2 => Ok(Self::Hard),
            3 => Ok(Self::Good),
            4 => Ok(Self::Easy),
            _ => Err(format!("invalid rating {v} (expected 1..=4)")),
        }
    }

    pub fn grade_f64(self) -> f64 {
        (self as i64) as f64
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryState {
    /// "new" | "learning" | "review" | "relearning"
    pub state: String,
    /// Stability in days (interval where R(S, S) = 90%).
    pub stability: f64,
    /// Difficulty in [1.0, 10.0].
    pub difficulty: f64,
    pub reps: i64,
    pub lapses: i64,
    pub last_review_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleOutcome {
    pub state: String,
    pub stability: f64,
    pub difficulty: f64,
    pub reps: i64,
    pub lapses: i64,
    pub elapsed_days: f64,
    pub scheduled_days: f64,
    pub due_at: DateTime<Utc>,
    pub interval_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingPreview {
    pub rating: i64,
    pub label: String,
    pub scheduled_days: f64,
    pub interval_label: String,
}

fn decay_and_factor(w: &[f64; 21]) -> (f64, f64) {
    let decay = w[20];
    let factor = 0.9_f64.powf(-1.0 / decay) - 1.0;
    (decay, factor)
}

/// Current recall probability R(t, S) in [0.0, 1.0].
pub fn retrievability(elapsed_days: f64, stability: f64) -> f64 {
    if stability <= 0.0 {
        return 0.0;
    }
    let t = elapsed_days.max(0.0);
    let (decay, factor) = decay_and_factor(&DEFAULT_WEIGHTS);
    (1.0 + factor * (t / stability))
        .powf(-decay)
        .clamp(0.0, 1.0)
}

/// Live retrievability for a card at `now` (returns None for unseen new cards).
pub fn current_retrievability(mem: &MemoryState, now: DateTime<Utc>) -> Option<f64> {
    if mem.state == "new" || mem.stability <= 0.0 {
        return None;
    }
    let last = mem.last_review_at?;
    let elapsed_days = (now - last).num_seconds().max(0) as f64 / 86400.0;
    Some(retrievability(elapsed_days, mem.stability))
}

fn init_stability(rating: Rating, w: &[f64; 21]) -> f64 {
    let idx = (rating as usize) - 1;
    w[idx].clamp(MIN_STABILITY, MAX_STABILITY)
}

fn init_difficulty(rating: Rating, w: &[f64; 21]) -> f64 {
    let g = rating.grade_f64();
    let d = w[4] - (w[5] * (g - 1.0)).exp() + 1.0;
    d.clamp(1.0, 10.0)
}

fn next_difficulty(d: f64, rating: Rating, w: &[f64; 21]) -> f64 {
    let g = rating.grade_f64();
    let delta = -w[6] * (g - 3.0);
    let damped = d + delta * ((10.0 - d) / 9.0);
    let target = init_difficulty(Rating::Easy, w);
    (w[7] * target + (1.0 - w[7]) * damped).clamp(1.0, 10.0)
}

fn next_short_term_stability(s: f64, rating: Rating, w: &[f64; 21]) -> f64 {
    let g = rating.grade_f64();
    let sinc = s.powf(-w[19]) * (w[17] * (g - 3.0 + w[18])).exp();
    let mult = if rating as i64 >= Rating::Hard as i64 {
        sinc.max(1.0)
    } else {
        sinc
    };
    (s * mult).clamp(MIN_STABILITY, MAX_STABILITY)
}

fn next_recall_stability(d: f64, s: f64, r: f64, rating: Rating, w: &[f64; 21]) -> f64 {
    let hard_penalty = if rating == Rating::Hard { w[15] } else { 1.0 };
    let easy_bonus = if rating == Rating::Easy { w[16] } else { 1.0 };
    let inc = 1.0
        + w[8].exp()
            * (11.0 - d)
            * s.powf(-w[9])
            * (((1.0 - r) * w[10]).exp() - 1.0)
            * hard_penalty
            * easy_bonus;
    (s * inc).clamp(MIN_STABILITY, MAX_STABILITY)
}

fn next_forget_stability(d: f64, s: f64, r: f64, w: &[f64; 21]) -> f64 {
    let cap = s * (-w[17] * w[18]).exp();
    let raw = w[11] * d.powf(-w[12]) * ((s + 1.0).powf(w[13]) - 1.0) * (w[14] * (1.0 - r)).exp();
    raw.min(cap).clamp(MIN_STABILITY, MAX_STABILITY)
}

fn next_interval_days(stability: f64, desired_retention: f64, w: &[f64; 21]) -> f64 {
    let r = desired_retention.clamp(0.70, 0.98);
    let (decay, factor) = decay_and_factor(w);
    let raw = (stability / factor) * (r.powf(-1.0 / decay) - 1.0);
    raw.round().clamp(1.0, MAX_STABILITY)
}

/// Schedule a card given its current memory state, user rating, and desired retention.
pub fn schedule(
    mem: &MemoryState,
    rating: Rating,
    now: DateTime<Utc>,
    desired_retention: f64,
) -> ScheduleOutcome {
    let w = &DEFAULT_WEIGHTS;
    let retention = desired_retention.clamp(0.70, 0.98);

    let is_first = mem.state == "new" || mem.reps == 0 || mem.stability <= 0.0;
    let elapsed_days = if let Some(last) = mem.last_review_at {
        (now - last).num_seconds().max(0) as f64 / 86400.0
    } else {
        0.0
    };

    let (new_s, new_d, new_state, new_lapses, scheduled_days) = if is_first {
        let s0 = init_stability(rating, w);
        let d0 = init_difficulty(rating, w);
        match rating {
            Rating::Again => (s0, d0, "learning".to_string(), mem.lapses, 1.0 / 144.0), // 10 min
            Rating::Hard => (s0, d0, "learning".to_string(), mem.lapses, 0.5),          // 12 hours
            Rating::Good => (
                s0,
                d0,
                "review".to_string(),
                mem.lapses,
                next_interval_days(s0, retention, w),
            ),
            Rating::Easy => (
                s0,
                d0,
                "review".to_string(),
                mem.lapses,
                next_interval_days(s0, retention, w).max(4.0),
            ),
        }
    } else {
        let d_next = next_difficulty(mem.difficulty.clamp(1.0, 10.0), rating, w);
        let same_day = elapsed_days < 0.95;
        let r = retrievability(elapsed_days, mem.stability);

        let s_next = if same_day {
            next_short_term_stability(mem.stability, rating, w)
        } else if rating == Rating::Again {
            next_forget_stability(mem.difficulty.clamp(1.0, 10.0), mem.stability, r, w)
        } else {
            next_recall_stability(mem.difficulty.clamp(1.0, 10.0), mem.stability, r, rating, w)
        };

        match rating {
            Rating::Again => {
                let lapses = if mem.state == "review" {
                    mem.lapses + 1
                } else {
                    mem.lapses
                };
                (
                    s_next,
                    d_next,
                    "relearning".to_string(),
                    lapses,
                    1.0 / 144.0,
                ) // 10 min
            }
            Rating::Hard => {
                let days = if mem.state == "learning" || mem.state == "relearning" {
                    0.5 // 12 hours
                } else {
                    let good_days = next_interval_days(
                        next_recall_stability(
                            mem.difficulty.clamp(1.0, 10.0),
                            mem.stability,
                            r,
                            Rating::Good,
                            w,
                        ),
                        retention,
                        w,
                    );
                    next_interval_days(s_next, retention, w).min(good_days)
                };
                (
                    s_next,
                    d_next,
                    if days < 1.0 {
                        mem.state.clone()
                    } else {
                        "review".to_string()
                    },
                    mem.lapses,
                    days,
                )
            }
            Rating::Good => {
                let days = next_interval_days(s_next, retention, w);
                (s_next, d_next, "review".to_string(), mem.lapses, days)
            }
            Rating::Easy => {
                let good_days = next_interval_days(
                    if same_day {
                        next_short_term_stability(mem.stability, Rating::Good, w)
                    } else {
                        next_recall_stability(
                            mem.difficulty.clamp(1.0, 10.0),
                            mem.stability,
                            r,
                            Rating::Good,
                            w,
                        )
                    },
                    retention,
                    w,
                );
                let days = next_interval_days(s_next, retention, w).max(good_days + 1.0);
                (s_next, d_next, "review".to_string(), mem.lapses, days)
            }
        }
    };

    let secs = (scheduled_days * 86400.0).round().max(60.0) as i64;
    let due_at = now + Duration::seconds(secs);

    ScheduleOutcome {
        state: new_state,
        stability: (new_s * 10000.0).round() / 10000.0,
        difficulty: (new_d * 10000.0).round() / 10000.0,
        reps: mem.reps + 1,
        lapses: new_lapses,
        elapsed_days: (elapsed_days * 1000.0).round() / 1000.0,
        scheduled_days: (scheduled_days * 1000.0).round() / 1000.0,
        due_at,
        interval_label: format_interval(scheduled_days),
    }
}

pub fn preview_all(
    mem: &MemoryState,
    now: DateTime<Utc>,
    desired_retention: f64,
) -> Vec<RatingPreview> {
    [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy]
        .into_iter()
        .map(|r| {
            let out = schedule(mem, r, now, desired_retention);
            RatingPreview {
                rating: r as i64,
                label: r.label().to_string(),
                scheduled_days: out.scheduled_days,
                interval_label: out.interval_label,
            }
        })
        .collect()
}

pub fn format_interval(days: f64) -> String {
    if days < 1.0 / 24.0 {
        let mins = (days * 1440.0).round().max(1.0) as i64;
        format!("{mins}m")
    } else if days < 1.0 {
        let hrs = (days * 24.0).round().max(1.0) as i64;
        format!("{hrs}h")
    } else if days < 30.0 {
        format!("{}d", days.round() as i64)
    } else if days < 365.0 {
        format!("{:.1}mo", days / 30.0)
    } else {
        format!("{:.1}y", days / 365.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrievability_at_stability_is_90_percent() {
        let r = retrievability(10.0, 10.0);
        assert!((r - 0.90).abs() < 1e-6, "got {r}");
        assert!((retrievability(0.0, 10.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn new_card_intervals_are_monotonic() {
        let now = Utc::now();
        let fresh = MemoryState {
            state: "new".into(),
            stability: 0.0,
            difficulty: 0.0,
            reps: 0,
            lapses: 0,
            last_review_at: None,
        };
        let previews = preview_all(&fresh, now, DEFAULT_DESIRED_RETENTION);
        assert_eq!(previews.len(), 4);
        assert!(previews[0].scheduled_days < previews[1].scheduled_days);
        assert!(previews[1].scheduled_days < previews[2].scheduled_days);
        assert!(previews[2].scheduled_days < previews[3].scheduled_days);
    }

    #[test]
    fn review_growth_and_lapse_behavior() {
        let t0 = Utc::now();
        let fresh = MemoryState {
            state: "new".into(),
            stability: 0.0,
            difficulty: 0.0,
            reps: 0,
            lapses: 0,
            last_review_at: None,
        };
        let r1 = schedule(&fresh, Rating::Good, t0, DEFAULT_DESIRED_RETENTION);
        assert_eq!(r1.state, "review");
        assert!(r1.stability > 2.0);
        assert!((1.0..=10.0).contains(&r1.difficulty));

        let mem1 = MemoryState {
            state: r1.state,
            stability: r1.stability,
            difficulty: r1.difficulty,
            reps: r1.reps,
            lapses: r1.lapses,
            last_review_at: Some(t0),
        };
        let t1 = t0 + Duration::days(r1.scheduled_days.round() as i64);
        let r2 = schedule(&mem1, Rating::Good, t1, DEFAULT_DESIRED_RETENTION);
        assert!(
            r2.stability > mem1.stability,
            "stability should grow on recall"
        );
        assert!(r2.scheduled_days > r1.scheduled_days);

        let r_lapse = schedule(&mem1, Rating::Again, t1, DEFAULT_DESIRED_RETENTION);
        assert_eq!(r_lapse.state, "relearning");
        assert_eq!(r_lapse.lapses, 1);
        assert!(r_lapse.stability < mem1.stability);
    }
}
