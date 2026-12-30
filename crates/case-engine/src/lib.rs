//! Pure calculations. No clock, disk, registry or window access, so every rule here is testable.

pub mod nights;
pub mod pairs;
pub mod schedule;

/// Bump when a rule changes so stored results can be told apart.
pub const ALGORITHM_VERSION: u32 = 1;

pub fn median(values: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = values.to_vec();
    if v.is_empty() || v.iter().any(|x| x.is_nan()) {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    // Guard infinities: (-inf + inf) / 2 has no meaning.
    if v.len() % 2 == 1 || v[mid - 1] == v[mid] {
        Some(v[mid])
    } else {
        Some((v[mid - 1] + v[mid]) / 2.0).filter(|m| !m.is_nan())
    }
}
