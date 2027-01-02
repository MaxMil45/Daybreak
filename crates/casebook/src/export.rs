//! A Markdown report built only from fields on a fixed list. Nothing else can reach the file.
//!
//! Left out on purpose: PC identity, file paths, class ids, user notes, wake reasons, and activity names
//! unless the user turns them on, because device names are often personal.

use crate::morning::Morning;
use crate::{millis, num, place};

pub struct Options<'a> {
    pub sample: bool,
    pub activity_names: bool,
    /// User and computer names to remove wherever they appear.
    pub private_words: &'a [String],
}

fn char_eq_ignore_case(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

/// Removes private words regardless of case.
pub fn redact(text: &str, words: &[String]) -> String {
    let mut needles: Vec<Vec<char>> = words.iter().filter(|w| w.chars().count() >= 3).map(|w| w.chars().collect()).collect();
    if needles.is_empty() {
        return text.to_owned();
    }
    // Replace longest words first so e.g. "alice_smith" is removed before "alice".
    needles.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let source: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len());
    let mut i = 0;
    while i < source.len() {
        let matched = needles.iter().find(|needle| {
            i + needle.len() <= source.len()
                && source[i..i + needle.len()].iter().zip(needle.iter()).all(|(a, b)| char_eq_ignore_case(*a, *b))
        });
        if let Some(needle) = matched {
            result.push_str("[removed]");
            i += needle.len();
        } else {
            result.push(source[i]);
            i += 1;
        }
    }
    result
}

/// Text that came from Windows or a handler: one line, no paths, redacted before escaping Markdown or HTML control.
fn cell(text: &str, words: &[String]) -> String {
    let clean = redact(&sleep_import::clean_name(text), words);
    let mut out = String::with_capacity(clean.len());
    for c in clean.chars() {
        match c {
            '|' | '\\' | '`' | '*' | '_' | '[' | ']' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
    out
}
fn opt(v: Option<f64>, unit: &str) -> String {
    v.map_or("not reported".into(), |v| format!("{}{unit}", num(v)))
}

pub fn markdown(m: &Morning, o: &Options) -> String {
    let mut s = String::new();
    let mut line = |t: String| {
        s.push_str(&t);
        s.push('\n');
    };
    line("# Daybreak report".into());
    line(String::new());
    if o.sample {
        line("> **Sample data.** Every value below is fictional.".into());
        line(String::new());
    }
    line(format!("Night ending {}, {} ({}), {}, {}.", m.date, m.window, m.length, m.power.to_lowercase(), m.power_mode));
    line(format!("Windows build: {}", m.os_build.as_deref().map_or("not reported".into(), |v| cell(v, o.private_words))));
    line(String::new());
    line(format!("## Battery during sleep ({})", m.sleep.evidence.label()));
    line(String::new());
    line(format!("{}: {}", m.sleep.value, m.sleep.text));
    line(String::new());
    line("| From | To | State | Battery start | Battery end | Energy used | Low power (SW) | Low power (HW) |".into());
    line("|---|---|---|---|---|---|---|---|".into());
    for i in &m.intervals {
        line(format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            i.from,
            i.to,
            i.state.as_str().replace('_', " "),
            opt(i.start_pct, "%"),
            opt(i.end_pct, "%"),
            opt(i.drop_mwh, " mWh"),
            opt(i.sw_low_power_pct, "%"),
            opt(i.hw_low_power_pct, "%")
        ));
    }
    line(String::new());
    line(format!("Similar nights used: {}. Left out: {}.", m.matches.len(), if m.excluded_text.is_empty() { "none".into() } else { m.excluded_text.join("; ") }));
    if !m.matches.is_empty() {
        line(String::new());
        line("Comparison nights use the same PC, sleep mode and session rules, within 30 days and 25% of this night's duration.".into());
        let different = m.matches.iter().filter(|night| night.os_differs).count();
        if different > 0 {
            line(format!("Comparison nights with a different Windows build: {different}."));
        }
        if let Some(median) = m.comparison.median_pct_per_hour {
            line(format!("Median drain: {} percentage points per hour.", num(median)));
        } else {
            line(format!("No median yet. At least {} matching nights are required.", m.comparison.needed));
        }
    }
    let activity: usize = m.intervals.iter().map(|i| i.activities.len()).sum();
    if activity > 0 && o.activity_names {
        line(String::new());
        line("Activity Windows reported (time active, not energy used):".into());
        line(String::new());
        for i in &m.intervals {
            for a in &i.activities {
                let share = a.activity.active_percent.map_or("share not reported".into(), |p| format!("active {}% of this interval", num(p)));
                line(format!("- {} to {}: {}, {} ({})", i.from, i.to, cell(&a.activity.name, o.private_words), share, a.similar_text));
            }
        }
    } else if activity > 0 {
        line(format!("Windows also listed {activity} activity entries. Their names are left out."));
    }
    line(String::new());
    line(format!("## Classic menu tests ({})", m.menu.evidence.label()));
    line(String::new());
    if m.probes.is_empty() {
        line(m.menu.text.clone());
    } else {
        line("| Time | After resume | Handler | Version | Opened on | Create | Initialize | Build menu | Total | Result |".into());
        line("|---|---|---|---|---|---|---|---|---|---|".into());
        for p in &m.probes {
            let t = |v: Option<f64>| v.map_or("–".into(), millis);
            let after = p.since_resume_ms.map_or("unknown".into(), |ms| format!("{} s ({})", ms / 1000, if p.resume_verified { "seen by Daybreak" } else { "from the sleep report" }));
            let q = &p.probe;
            line(format!(
                "| {} | {after} | {} | {} | {} | {} | {} | {} | {} | {} |",
                p.time,
                cell(&q.handler_name, o.private_words),
                q.handler_version.as_deref().map_or("not stated".into(), |v| cell(v, o.private_words)),
                place(&q.fixture).map_or_else(|| cell(&q.fixture, o.private_words), str::to_owned),
                t(q.activation_us),
                t(q.initialization_us),
                t(q.construction_us),
                t(p.total_us),
                p.outcome
            ));
        }
    }
    line(String::new());
    line("## Limits".into());
    line(String::new());
    line("- The two sections are separate. Neither shows that one thing caused the other.".into());
    line("- Menu tests time one classic handler in a separate process. They do not measure how long File Explorer takes to open a menu, or the Windows 11 menu.".into());
    line("- A new process can still benefit from files Windows has cached.".into());
    line("- Activity shares are time, not energy. Windows lists only its top items, so not being listed does not mean an item was inactive.".into());
    redact(&s, o.private_words)
}
