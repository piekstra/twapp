//! Picking where a request the user wrote in a Slack requests channel goes
//! (`cli::slack::requests`): to one of the route's sessions, to a new
//! session, or back to the user as a question, with one model call.

use serde_json::Value;

use super::clean_text;
use super::runner::{extract_json_object, Runner};

/// The model a Claude harness routes with unless the route names one: the
/// summaries' small model mistakes one session's work for another's too
/// often for a call made a few times a day.
pub const DEFAULT_CLAUDE_MODEL: &str = "sonnet";

/// The model a route's requests are routed with: the route's own, else
/// `DEFAULT_CLAUDE_MODEL` for Claude; none keeps the summaries' model.
pub fn model_for(harness: super::SummaryHarness, route_model: Option<&str>) -> Option<String> {
    match (route_model.map(str::trim).filter(|m| !m.is_empty()), harness) {
        (Some(model), _) => Some(model.to_string()),
        (None, super::SummaryHarness::Claude) => Some(DEFAULT_CLAUDE_MODEL.to_string()),
        (None, super::SummaryHarness::Codex) => None,
    }
}

/// The longest name a new session gets, as a follow-up's title.
pub const NAME_CHARS: usize = 48;

/// How many sessions a question offers, besides a new one.
pub const ASK_AT_MOST: usize = 3;

const SYSTEM_PROMPT: &str = "You route a request the user wrote in a Slack channel to one of their \
coding-agent sessions. You get the request and one JSON record per session: its id, name, effort, \
state, and a summary of what it works on. Pick the session whose work the request continues or \
belongs to. Pick \"session\" only when one clearly owns the subject: the same project, product, \
book, repository or task. Pick \"new\" only when clearly none does, such as work on something no \
session touches. Otherwise pick \"ask\", with the sessions that might own it, most likely first, \
at most three. Never route by a shared word alone. Always give a name for a new session, at most \
48 characters, naming the work like a task title (\"Mascot model and likeness\"), and a reason of at \
most 20 words the user will read in Slack. Use plain language, no em dashes. Reply with only a \
JSON object: {\"route\": \"session\" | \"new\" | \"ask\", \"session\": \"<id, for session>\", \
\"sessions\": [\"<ids, for ask>\"], \"name\": \"<name for a new session>\", \"why\": \"<reason>\"}.";

const INSTRUCTION: &str = "Route the request on stdin.";

/// A session the request may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub key: String,
    pub name: String,
    pub effort: Option<String>,
    pub state: String,
    pub headline: String,
    pub doing: String,
}

/// Where the model sends the request. `name` is always the name a new
/// session would get, so a question can offer one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Routing {
    Session { key: String, name: String, why: String },
    New { name: String, why: String },
    Ask { keys: Vec<String>, name: String, why: String },
}

/// Sessions go to the model as short ids (`s1`, `s2`, ...) rather than their
/// directories, so an answer can be checked against what it was given.
pub fn route_with(request: &str, candidates: &[Candidate], runner: &dyn Runner) -> Result<Routing, String> {
    let sessions: Vec<Value> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            serde_json::json!({
                "id": format!("s{}", i + 1),
                "name": c.name,
                "effort": c.effort,
                "state": c.state,
                "headline": c.headline,
                "doing": c.doing,
            })
        })
        .collect();
    let input = serde_json::to_string_pretty(&serde_json::json!({ "request": request, "sessions": sessions })).map_err(|e| e.to_string())?;
    let output = runner.run(SYSTEM_PROMPT, INSTRUCTION, &input)?;
    parse_routing(&output.text, request, candidates)
}

fn parse_routing(text: &str, request: &str, candidates: &[Candidate]) -> Result<Routing, String> {
    let value = extract_json_object(text).ok_or("the answer held no JSON object")?;
    let key_for = |id: &Value| -> Option<&str> {
        let index: usize = id.as_str()?.trim().strip_prefix('s')?.parse().ok()?;
        candidates.get(index.checked_sub(1)?).map(|c| c.key.as_str())
    };
    let why = clean_text(value["why"].as_str().unwrap_or(""), 200);
    let name = Some(clean_text(value["name"].as_str().unwrap_or(""), NAME_CHARS)).filter(|n| !n.is_empty()).unwrap_or_else(|| name_from(request));
    let mut offered: Vec<String> = Vec::new();
    for key in value["sessions"].as_array().into_iter().flatten().filter_map(key_for) {
        if !offered.iter().any(|k| k == key) && offered.len() < ASK_AT_MOST {
            offered.push(key.to_string());
        }
    }
    match value["route"].as_str().map(str::trim) {
        Some("session") => match key_for(&value["session"]) {
            Some(key) => Ok(Routing::Session { key: key.to_string(), name, why }),
            // A session it did not name: the user picks.
            None => Ok(Routing::Ask { keys: offered, name, why }),
        },
        Some("new") => Ok(Routing::New { name, why }),
        Some("ask") => Ok(Routing::Ask { keys: offered, name, why }),
        _ => Err(format!("the answer named no route: {}", crate::summary::truncate_chars(text.trim(), 200))),
    }
}

/// A name for a new session from the request itself, for when the model
/// gave none: its first line, cut at a word.
pub fn name_from(request: &str) -> String {
    let first = request.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Request from Slack");
    let first = first.split(['.', '?', '!']).next().unwrap_or(first).trim();
    if first.chars().count() <= NAME_CHARS {
        return first.to_string();
    }
    let mut name = String::new();
    for word in first.split_whitespace() {
        if name.chars().count() + word.chars().count() + 1 > NAME_CHARS {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    if name.is_empty() {
        first.chars().take(NAME_CHARS).collect()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::summary::RunOutput;

    struct Answer(&'static str, std::sync::Mutex<String>);
    impl Runner for Answer {
        fn run(&self, _: &str, _: &str, input: &str) -> Result<RunOutput, String> {
            *self.1.lock().unwrap() = input.to_string();
            Ok(RunOutput { text: self.0.to_string(), cost_usd: None, tokens: None })
        }
    }

    fn candidates() -> Vec<Candidate> {
        ["Picture book: story 2", "KDP publishing CLI", "Story review system"]
            .iter()
            .enumerate()
            .map(|(i, name)| Candidate { key: format!("/work/{}", i + 1), name: name.to_string(), effort: None, state: "your_turn".into(), headline: format!("{} work", name), doing: String::new() })
            .collect()
    }

    fn route(answer: &'static str) -> Result<Routing, String> {
        route_with("We may need a Mascot model and likeness effort as well", &candidates(), &Answer(answer, Default::default()))
    }

    #[test]
    fn the_model_gets_the_request_and_each_session_by_a_short_id() {
        let runner = Answer(r#"{"route":"new","name":"Mascot model","why":"no session models Mascot"}"#, Default::default());
        route_with("Make a Mascot model", &candidates(), &runner).unwrap();
        let input: Value = serde_json::from_str(&runner.1.lock().unwrap()).unwrap();
        assert_eq!(input["request"], "Make a Mascot model");
        assert_eq!(input["sessions"][1]["id"], "s2");
        assert_eq!(input["sessions"][1]["name"], "KDP publishing CLI");
        assert!(!runner.1.lock().unwrap().contains("/work/"), "directories stay out of the prompt");
    }

    #[test]
    fn an_answer_routes_to_a_session_a_new_one_or_a_question() {
        assert_eq!(
            route(r#"{"route":"session","session":"s1","name":"x","why":"it paints Mascot"}"#).unwrap(),
            Routing::Session { key: "/work/1".into(), name: "x".into(), why: "it paints Mascot".into() }
        );
        assert_eq!(route(r#"Here: {"route":"new","name":"Mascot model and likeness","why":"none models Mascot"}"#).unwrap(), Routing::New { name: "Mascot model and likeness".into(), why: "none models Mascot".into() });
        assert_eq!(
            route(r#"{"route":"ask","sessions":["s3","s1","s3","s9","s2","s1"],"name":"Mascot model","why":"two might"}"#).unwrap(),
            Routing::Ask { keys: vec!["/work/3".into(), "/work/1".into(), "/work/2".into()], name: "Mascot model".into(), why: "two might".into() },
            "ids it was not given and repeats are left out, at most three"
        );
    }

    #[test]
    fn a_session_it_was_not_given_becomes_a_question_and_no_route_is_an_error() {
        assert!(matches!(route(r#"{"route":"session","session":"s7","sessions":["s2"],"name":"x","why":"y"}"#).unwrap(), Routing::Ask { keys, .. } if keys == vec!["/work/2".to_string()]));
        assert!(route(r#"{"route":"maybe"}"#).is_err());
        assert!(route("no json here").is_err());
    }

    #[test]
    fn requests_route_with_the_routes_model_else_sonnet_on_claude_else_the_summaries_model() {
        use crate::summary::SummaryHarness::{Claude, Codex};
        assert_eq!(model_for(Claude, None).as_deref(), Some("sonnet"));
        assert_eq!(model_for(Claude, Some(" opus ")).as_deref(), Some("opus"));
        assert_eq!(model_for(Codex, Some("gpt-5.6")).as_deref(), Some("gpt-5.6"));
        assert_eq!(model_for(Codex, None), None);
        assert_eq!(model_for(Claude, Some("  ")).as_deref(), Some("sonnet"));
    }

    #[test]
    fn a_new_session_without_a_name_is_named_from_the_request() {
        assert_eq!(route(r#"{"route":"new","why":"none"}"#).unwrap(), Routing::New { name: "We may need a Mascot model and likeness effort".into(), why: "none".into() });
        assert_eq!(name_from("Fix the gallery.\nIt breaks on phones"), "Fix the gallery");
        assert_eq!(name_from("   \n"), "Request from Slack");
        assert!(name_from(&"a".repeat(80)).chars().count() <= NAME_CHARS);
    }
}
