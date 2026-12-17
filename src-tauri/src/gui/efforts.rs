//! A session's effort: what it is, and how efforts pass along the links
//! between sessions (the one a session was forked from, then the one that
//! started it). Pure; `gui::hub` reads the links and applies the result.
//!
//! The walk must match `effortsOf` in `src/hub/api.ts`, which shows a session
//! with none recorded the effort its links give it: own effort first, then
//! breadth-first, the fork's original before the starter, loops cut.
//! `tests/fixtures/efforts/links.json` holds cases both test suites run.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

/// Who put a session in its effort.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EffortSource {
    User,
    /// Named by the agent that started a session for the same goal
    /// (`twapp work --effort`).
    Agent,
    /// Found by "Find related sessions", the only kind it replaces. A value
    /// from a later version reads as this.
    #[serde(other)]
    Auto,
}

/// The larger effort a session serves, set by the user, named by an agent
/// or found by "Find related sessions".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EffortInfo {
    pub name: String,
    pub source: EffortSource,
}

/// What `links_of` needs of a hosted session.
pub struct SessionLinks {
    pub key: String,
    pub effort: Option<EffortInfo>,
    pub session_id: Option<String>,
    pub forked_from: Option<String>,
    pub started_by: Option<String>,
}

/// Each session's effort and the hosted sessions it comes from.
pub fn links_of(sessions: &[SessionLinks]) -> LinkMap {
    let by_id: HashMap<&str, &str> = sessions.iter().filter_map(|s| Some((s.session_id.as_deref()?, s.key.as_str()))).collect();
    sessions
        .iter()
        .map(|s| {
            let forked = s.forked_from.as_deref().and_then(|id| by_id.get(id)).map(|k| k.to_string());
            let from = forked.into_iter().chain(s.started_by.clone()).filter(|k| *k != s.key).collect();
            (s.key.clone(), EffortLinks { effort: s.effort.clone(), from })
        })
        .collect()
}

/// A hosted session's effort, and the sessions it comes from: the one it was
/// forked from, then the one that started it.
#[derive(Default)]
pub struct EffortLinks {
    effort: Option<EffortInfo>,
    from: Vec<String>,
}

pub type LinkMap = HashMap<String, EffortLinks>;

/// The nearest effort up a session's links, its own first. `effortsOf` in
/// `src/hub/api.ts` walks the same links in the same order for sessions with
/// none recorded; keep the two in step.
pub fn effort_up(key: &str, links: &LinkMap) -> Option<EffortInfo> {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([key]);
    while let Some(key) = queue.pop_front() {
        let Some(session) = links.get(key) else { continue };
        if !seen.insert(key) {
            continue;
        }
        if session.effort.is_some() {
            return session.effort.clone();
        }
        queue.extend(session.from.iter().map(String::as_str));
    }
    None
}

/// Every session reached from `key` through `next`, `key` first.
fn reached(key: &str, next: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut found = vec![key.to_string()];
    let mut at = 0;
    while at < found.len() {
        for k in next(&found[at]) {
            if !found.contains(&k) {
                found.push(k);
            }
        }
        at += 1;
    }
    found
}

/// The sessions forked from or started by `key`.
fn under<'a>(key: &'a str, links: &'a LinkMap) -> impl Iterator<Item = &'a String> {
    links.iter().filter(move |(_, s)| s.from.iter().any(|f| f == key)).map(|(k, _)| k)
}

/// What to record so a just-started session is in an effort: the nearest one
/// up its links, on it alone; else `name`, on every session without an effort
/// that links join to it. Nothing when there is neither. `alone`
/// leaves its links out.
pub fn join_plan(key: &str, name: Option<String>, alone: bool, links: &LinkMap) -> Option<(EffortInfo, Vec<String>)> {
    if alone {
        if let Some(effort) = links.get(key).and_then(|s| s.effort.clone()) {
            return Some((effort, vec![key.to_string()]));
        }
        return Some((EffortInfo { name: name?, source: EffortSource::Agent }, vec![key.to_string()]));
    }
    if let Some(effort) = effort_up(key, links) {
        return Some((effort, vec![key.to_string()]));
    }
    let effort = EffortInfo { name: name?, source: EffortSource::Agent };
    let unset = |k: &str| links.contains_key(k) && effort_up(k, links).is_none();
    let group = reached(key, |k| {
        let up = links.get(k).into_iter().flat_map(|s| s.from.iter());
        up.chain(under(k, links)).filter(|k| unset(k)).cloned().collect()
    });
    Some((effort, group))
}

/// The effort a session's links give it, with its own left out: the one it
/// would show again if its own were cleared.
pub fn effort_from_links(key: &str, links: &LinkMap) -> Option<EffortInfo> {
    links.get(key)?.from.iter().filter(|f| *f != key).find_map(|f| effort_up(f, links))
}

/// The sessions down the links from `key` in the effort it is in, recorded or
/// taken from its links, or in none as it is: they follow it when that changes.
pub fn effort_followers(key: &str, links: &LinkMap) -> Vec<String> {
    let name = effort_up(key, links).map(|e| e.name);
    let mut found = reached(key, |k| {
        under(k, links).filter(|k| effort_up(k, links).map(|e| e.name) == name).cloned().collect()
    });
    found.split_off(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_started_session_joins_the_nearest_effort_or_names_the_whole_group() {
        let effort = |name: &str, source: EffortSource| EffortInfo { name: name.into(), source };
        let map = |sessions: &[(&str, Option<&str>, &[&str])]| -> LinkMap {
            sessions
                .iter()
                .map(|(k, name, from)| {
                    let from = from.iter().map(|f| f.to_string()).collect();
                    (k.to_string(), EffortLinks { effort: name.map(|n| effort(n, EffortSource::User)), from })
                })
                .collect()
        };
        let plan = |links: &LinkMap, key: &str, name: Option<&str>| {
            join_plan(key, name.map(str::to_string), false, links).map(|(e, mut keys)| {
                keys.sort();
                (e, keys)
            })
        };
        let keys = |list: &[&str]| list.iter().map(|k| k.to_string()).collect::<Vec<_>>();

        let none = map(&[("/r", None, &[]), ("/c", None, &["/r"]), ("/g", None, &["/c"]), ("/sibling", None, &["/r"]), ("/other", None, &[])]);
        assert_eq!(plan(&none, "/g", Some("Goal")), Some((effort("Goal", EffortSource::Agent), keys(&["/c", "/g", "/r", "/sibling"]))));
        assert_eq!(plan(&none, "/other", Some("Goal")), Some((effort("Goal", EffortSource::Agent), keys(&["/other"]))), "no links");
        assert_eq!(plan(&none, "/g", None), None);

        let set = map(&[("/r", Some("Far"), &[]), ("/c", Some("Near"), &["/r"]), ("/g", None, &["/c"])]);
        assert_eq!(plan(&set, "/g", Some("Goal")), Some((effort("Near", EffortSource::User), keys(&["/g"]))), "the name given is not used");

        let closed = map(&[("/c", None, &["/gone"]), ("/g", None, &["/c"])]);
        assert_eq!(plan(&closed, "/g", Some("Goal")).unwrap().1, keys(&["/c", "/g"]));
        let looped = map(&[("/a", None, &["/b"]), ("/b", None, &["/a"])]);
        assert!([plan(&looped, "/a", Some("Goal")), plan(&looped, "/b", Some("Goal"))].iter().all(|p| p.as_ref().unwrap().1 == keys(&["/a", "/b"])));
        // Forked from the top by a session further down: the walk reaches the
        // top before the starter, and still ends there.
        let both = map(&[("/r", None, &[]), ("/c", None, &["/r"]), ("/g", None, &["/r", "/c"])]);
        assert_eq!(plan(&both, "/g", Some("Goal")).unwrap().1, keys(&["/c", "/g", "/r"]));
        let roots = map(&[("/r", None, &[]), ("/starter", None, &["/r"]), ("/original", None, &[]), ("/g", None, &["/original", "/starter"])]);
        assert_eq!(plan(&roots, "/g", Some("Goal")).unwrap().1, keys(&["/g", "/original", "/r", "/starter"]), "links to two roots");
        let forked = map(&[("/original", Some("First"), &[]), ("/starter", Some("Second"), &[]), ("/g", None, &["/original", "/starter"])]);
        assert_eq!(plan(&forked, "/g", None).unwrap().0.name, "First", "the original of a fork comes first, as in effortsOf");
        assert_eq!(join_plan("/g", Some("Goal".into()), true, &forked), Some((effort("Goal", EffortSource::Agent), keys(&["/g"]))), "--separate");
        assert_eq!(effort_followers("/starter", &forked), keys(&[]), "/g takes its effort from the original");
        assert_eq!(join_plan("/c", Some("Goal".into()), true, &set).unwrap().0.name, "Near", "--separate keeps its own");
        assert_eq!(effort_from_links("/c", &set).unwrap().name, "Far", "cleared, it would be in its starter's again");
        assert_eq!(effort_from_links("/r", &set), None);
    }

    #[test]
    fn changing_an_effort_takes_the_sessions_under_it_that_share_it() {
        let links: LinkMap = [
            ("/r", Some("Goal"), ""),
            ("/unset", None, "/r"),
            ("/g", Some("Goal"), "/unset"),
            ("/own", Some("Own"), "/r"),
            ("/apart", Some("Goal"), ""),
            ("/unnamed", None, ""),
            ("/started", None, "/unnamed"),
            ("/named", Some("Own"), "/unnamed"),
        ]
        .iter()
        .map(|(k, name, from)| {
            let effort = name.map(|n| EffortInfo { name: n.to_string(), source: EffortSource::Agent });
            (k.to_string(), EffortLinks { effort, from: vec![from.to_string()] })
        })
        .collect();
        assert_eq!(effort_followers("/r", &links), ["/unset", "/g"], "past one that only takes the effort from its link");
        assert_eq!(effort_followers("/unset", &links), ["/g"], "not the session that started it");
        assert_eq!(effort_followers("/unnamed", &links), ["/started"], "naming a group that has no effort yet");
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        sessions: Vec<FixtureSession>,
        expect: HashMap<String, Option<String>>,
    }

    #[derive(Deserialize)]
    struct FixtureSession {
        key: String,
        session_id: Option<String>,
        forked_from: Option<String>,
        started_by: Option<String>,
        effort: Option<String>,
    }

    #[test]
    fn the_shared_link_cases_resolve_as_the_window_shows_them() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/efforts/links.json");
        let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for case in cases {
            let sessions: Vec<SessionLinks> = case
                .sessions
                .iter()
                .map(|s| SessionLinks {
                    key: s.key.clone(),
                    effort: s.effort.clone().map(|name| EffortInfo { name, source: EffortSource::User }),
                    session_id: s.session_id.clone(),
                    forked_from: s.forked_from.clone(),
                    started_by: s.started_by.clone(),
                })
                .collect();
            let links = links_of(&sessions);
            for (key, want) in case.expect {
                assert_eq!(effort_up(&key, &links).map(|e| e.name), want, "{}: {}", case.name, key);
            }
        }
    }
}
