//! Paired timing comparisons that keep timeouts as censored observations.

use crate::median;
use serde::Serialize;

pub const MIN_PAIRS: usize = 3;
/// Smallest difference called a difference. An assumption until a pilot measures real noise.
pub const MIN_DIFFERENCE_US: f64 = 20_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", content = "us", rename_all = "snake_case")]
pub enum Observation {
    Value(f64),
    /// Took at least this long before it was stopped.
    AtLeast(f64),
}
impl Observation {
    fn bounds(self) -> (f64, f64) {
        match self {
            Self::Value(v) => (v, v),
            Self::AtLeast(v) => (v, f64::INFINITY),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairVerdict {
    NotComparable,
    /// One or two pairs: observations only.
    NeedsAnotherTest,
    DifferenceObserved,
    NoClearDifference,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairSummary {
    pub pairs: usize,
    pub needed: usize,
    pub censored: usize,
    pub verdict: PairVerdict,
    /// Range the median of (first - second) must fall in. Equal ends mean it is known exactly.
    /// `None` at an end means unbounded. Both are `None` below three pairs.
    pub median_low_us: Option<f64>,
    pub median_high_us: Option<f64>,
}

pub fn summarize(pairs: &[(Observation, Observation)]) -> PairSummary {
    let (lows, highs): (Vec<f64>, Vec<f64>) = pairs
        .iter()
        .map(|(a, b)| {
            let ((a_lo, a_hi), (b_lo, b_hi)) = (a.bounds(), b.bounds());
            (a_lo - b_hi, a_hi - b_lo)
        })
        .unzip();
    let censored = pairs.iter().filter(|(a, b)| matches!((a, b), (Observation::AtLeast(_), _) | (_, Observation::AtLeast(_)))).count();
    let enough = pairs.len() >= MIN_PAIRS;
    let low = median(&lows).filter(|_| enough);
    let high = median(&highs).filter(|_| enough);
    let verdict = if pairs.is_empty() {
        PairVerdict::NotComparable
    } else if !enough {
        PairVerdict::NeedsAnotherTest
    } else {
        // Every pair must agree on the direction, and the median must clear the threshold.
        let slower = lows.iter().all(|l| *l > 0.0) && low.is_some_and(|m| m >= MIN_DIFFERENCE_US);
        let faster = highs.iter().all(|h| *h < 0.0) && high.is_some_and(|m| m <= -MIN_DIFFERENCE_US);
        if slower || faster { PairVerdict::DifferenceObserved } else { PairVerdict::NoClearDifference }
    };
    PairSummary {
        pairs: pairs.len(),
        needed: MIN_PAIRS,
        censored,
        verdict,
        median_low_us: low.filter(|v| v.is_finite()),
        median_high_us: high.filter(|v| v.is_finite()),
    }
}

/// Everything that must be equal before two probes may be compared.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Conditions {
    pub handler_id: String,
    pub handler_version: Option<String>,
    pub arch: String,
    pub fixture: String,
    pub flags: u32,
    pub worker_mode: String,
    pub on_ac: Option<bool>,
    pub network: Option<String>,
    pub os_build: Option<String>,
}

pub fn differences(a: &Conditions, b: &Conditions) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut check = |same: bool, name| {
        if !same {
            out.push(name)
        }
    };
    check(a.handler_id == b.handler_id, "handler");
    // An unknown version cannot be shown to be the same one.
    check(a.handler_version == b.handler_version && a.handler_version.is_some(), "handler version");
    check(a.arch == b.arch, "architecture");
    check(a.fixture == b.fixture, "what was right-clicked");
    check(a.flags == b.flags, "menu flags");
    check(a.worker_mode == b.worker_mode, "worker mode");
    check(a.on_ac == b.on_ac && a.on_ac.is_some(), "power source");
    check(a.network == b.network && a.network.is_some(), "network state");
    check(a.os_build == b.os_build, "Windows build");
    out
}

#[cfg(test)]
mod tests {
    use super::Observation::{AtLeast, Value};
    use super::*;

    #[test]
    fn repeatability_needs_three_pairs() {
        let p = (Value(840_000.0), Value(90_000.0));
        assert_eq!(summarize(&[]).verdict, PairVerdict::NotComparable);
        let two = summarize(&[p, p]);
        assert_eq!((two.verdict, two.median_low_us), (PairVerdict::NeedsAnotherTest, None));
        let three = summarize(&[p, p, (Value(500_000.0), Value(100_000.0))]);
        assert_eq!(three.verdict, PairVerdict::DifferenceObserved);
        assert_eq!((three.median_low_us, three.median_high_us), (Some(750_000.0), Some(750_000.0)));
    }

    #[test]
    fn mixed_direction_or_tiny_change_is_no_clear_difference() {
        let mixed = [(Value(9e5), Value(1e5)), (Value(9e5), Value(1e5)), (Value(1e5), Value(2e5))];
        assert_eq!(summarize(&mixed).verdict, PairVerdict::NoClearDifference);
        let tiny = [(Value(1010.0), Value(1000.0)); 3];
        assert_eq!(summarize(&tiny).verdict, PairVerdict::NoClearDifference);
    }

    #[test]
    fn a_timeout_bounds_the_median_instead_of_being_dropped_or_averaged() {
        // Differences: 750 ms, 800 ms, and at least 9.9 s. The middle one is still known exactly.
        let s = summarize(&[(Value(840e3), Value(90e3)), (Value(900e3), Value(100e3)), (AtLeast(10e6), Value(100e3))]);
        assert_eq!((s.pairs, s.censored), (3, 1));
        assert_eq!((s.median_low_us, s.median_high_us), (Some(800e3), Some(800e3)));
        assert_eq!(s.verdict, PairVerdict::DifferenceObserved);
        // Two timeouts: only a lower bound is known.
        let s = summarize(&[(Value(840e3), Value(90e3)), (AtLeast(10e6), Value(100e3)), (AtLeast(10e6), Value(200e3))]);
        assert_eq!((s.median_low_us, s.median_high_us), (Some(9.8e6), None));
        // Both sides timed out every time: nothing is known.
        let s = summarize(&[(AtLeast(1e6), AtLeast(1e6)); 3]);
        assert_eq!((s.verdict, s.median_low_us, s.median_high_us), (PairVerdict::NoClearDifference, None, None));
    }

    #[test]
    fn unknown_conditions_are_not_assumed_equal() {
        let a = Conditions { handler_id: "h".into(), handler_version: Some("1".into()), arch: "x64".into(), fixture: "pdf".into(), flags: 0,
            worker_mode: "fresh".into(), on_ac: Some(true), network: Some("offline".into()), os_build: Some("1".into()) };
        assert!(differences(&a, &a).is_empty());
        let b = Conditions { handler_version: None, on_ac: None, ..a.clone() };
        assert_eq!(differences(&b, &b), ["handler version", "power source"]);
    }
}
