//! What the satellite clouds on show are, or why there are none.

use super::*;
use crate::satellite::Status;

/// The words, and whether they tell of trouble.
pub fn note(s: &State) -> Option<(String, bool)> {
    let status = s.satellite_status()?;
    let trouble = !matches!(status, Status::Shown { .. } | Status::Loading);
    Some((words(status, s.shown_ms().is_some()), trouble))
}

/// `scanned` says whether there's a radar scan to set the clouds against.
fn words(status: Status, scanned: bool) -> String {
    match status {
        Status::Shown { ms, behind_ms, partial } => {
            let gap = behind_ms.map(|gap| (gap.abs() + 30_000) / 60_000).unwrap_or_default();
            let when = match behind_ms {
                None => String::new(),
                Some(_) if !scanned => format!(", {gap} min ago"),
                Some(behind) => format!(", {gap} min {} the radar", if behind > 0 { "before" } else { "after" }),
            };
            format!("Clouds from {}{when}{}", clock(ms), if partial { " \u{b7} Not all of this view" } else { "" })
        }
        Status::Loading => "Loading satellite clouds".to_owned(),
        Status::Offline => "No satellite clouds while offline".to_owned(),
        Status::Failing => "Satellite clouds unavailable. Trying again.".to_owned(),
        Status::Beyond => "No satellite clouds for this area".to_owned(),
        Status::NoneThen => "No satellite clouds from around this time".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_between_the_clouds_and_the_radar_is_put_into_words() {
        let shown = |behind: Option<i64>, partial| Status::Shown { ms: 0, behind_ms: behind.map(|m| m * 60_000), partial };
        assert!(!words(shown(None, false), true).contains("min"));
        assert!(words(shown(Some(12), false), true).ends_with(", 12 min before the radar"));
        assert!(words(shown(Some(-5), false), true).ends_with(", 5 min after the radar"));
        assert!(words(shown(Some(12), true), false).ends_with(", 12 min ago \u{b7} Not all of this view"));
    }
}
