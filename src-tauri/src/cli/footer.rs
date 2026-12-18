//! Claude's statusLine command. Only the active client knows the selected
//! model, the account's windows and when a reset invalidates them.
use serde_json::Value;
use std::io::Read;

fn percent(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| (0.0..=100.0).contains(v))
}

fn left(value: Option<f64>) -> String {
    match value {
        None => "--".into(),
        Some(v) if v > 0. && v < 1. => "<1%".into(),
        Some(v) if v > 99. && v < 100. => ">99%".into(),
        Some(v) => format!("{v:.0}%"),
    }
}

fn render(input: &Value, now: i64, columns: usize) -> String {
    let model = &input["model"];
    let mut name: String = [&model["display_name"], &model["id"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|s| !s.trim().is_empty())
        .unwrap_or("--")
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let week = &input["rate_limits"]["seven_day"];
    let current = week
        .get("resets_at")
        .is_none_or(|reset| reset.as_i64().is_some_and(|t| t > now));
    let weekly = left(
        percent(&week["used_percentage"])
            .filter(|_| current)
            .map(|v| 100. - v),
    );
    let ctx = &input["context_window"];
    let context = left(
        percent(&ctx["remaining_percentage"])
            .or_else(|| percent(&ctx["used_percentage"]).map(|v| 100. - v)),
    );
    let width = columns.saturating_sub(4);
    let mut details = format!(" · Week {weekly} left · Context {context} left");
    if name.len() + details.chars().count() > width {
        details = format!(" W {weekly} C {context} left");
    }
    let room = width.saturating_sub(details.chars().count());
    if room < 5 {
        name.truncate(width);
        return format!("{name}\nWeek {weekly} left\nCtx {context} left");
    }
    if name.len() > room {
        name.truncate(room - 1);
        name.push('~');
    }
    format!("{name}{details}")
}

pub fn print() -> i32 {
    let input =
        serde_json::from_reader(std::io::stdin().lock().take(1024 * 1024)).unwrap_or(Value::Null);
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    println!(
        "{}",
        render(&input, chrono::Utc::now().timestamp(), columns)
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_missing_measurements_are_never_full() {
        for value in [
            serde_json::json!(-1),
            serde_json::json!(101),
            Value::Null,
            serde_json::json!("0"),
        ] {
            assert_eq!(percent(&value), None);
        }
        assert_eq!(left(Some(0.01)), "<1%");
        assert_eq!(left(Some(99.99)), ">99%");
        assert_eq!(left(Some(0.)), "0%");
        assert_eq!(left(Some(100.)), "100%");
    }

    #[test]
    fn direction_width_and_expiry() {
        let input: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/footer.json")).unwrap();
        assert_eq!(
            render(&input, 9, 100),
            "Example · Week 75% left · Context 0% left"
        );
        assert_eq!(
            render(&input, 10, 100),
            "Example · Week -- left · Context 0% left"
        );
        assert_eq!(
            render(&Value::Null, 0, 100),
            "-- · Week -- left · Context -- left"
        );
        for cols in [24, 36, 52, 80, 120] {
            assert!(render(&input, 9, cols)
                .lines()
                .all(|s| s.chars().count() <= cols - 4));
        }
    }
}
