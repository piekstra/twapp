//! The window's side of decisions and actions in Slack (`cli::slack`): a
//! loop that runs the engine while `slack_asks` routes are set in
//! `config.yaml`, and shows each session its route.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::cli::slack::clicks::Takers;
use crate::cli::slack::{state_path, Engine, Host, RouteShown, Slck};

/// How often new items are posted and due threads read.
const TICK: Duration = Duration::from_secs(20);
/// The same while an approval request waits in Slack, or its command runs.
const URGENT_TICK: Duration = Duration::from_secs(4);
/// The same after a pass that left work for the next.
const BEHIND_TICK: Duration = Duration::from_secs(1);

struct Window<'a>(&'a super::hub::Hub);

impl Host for Window<'_> {
    fn sessions(&self) -> Vec<String> {
        self.0.hosted_keys()
    }

    fn name(&self, session: &str) -> String {
        crate::cli::session::read_session(Path::new(session)).map(|d| d.name).unwrap_or_else(|_| session.to_string())
    }

    fn effort(&self, session: &str) -> Option<String> {
        self.0.effort_of(session)
    }

    fn waits_for_input(&self, session: &str) -> bool {
        self.0.waits_for_input(session)
    }

    fn runs(&self, session: &str) -> bool {
        self.0.agent_runs(session)
    }

    fn owes(&self, session: &str) -> bool {
        crate::cli::owed::is_codex(Path::new(session))
    }

    fn send(&self, session: &str, text: &str) {
        self.0.send_blocker_update(session, text, true);
    }

    fn signals(&self) -> crate::cli::presence::Signals {
        crate::cli::presence::Signals { remote_prompt: self.0.last_remote_prompt(), ..super::presence::signals() }
    }

    fn changed(&self) {
        self.0.emit_changed();
    }

    fn show_routes(&self, routes: HashMap<String, RouteShown>) {
        self.0.set_slack_routes(&routes);
    }
}

pub fn slack_loop(hub: Arc<super::hub::Hub>) {
    let mut engine: Option<(Engine<Slck>, Takers)> = None;
    loop {
        std::thread::sleep(match &engine {
            Some((e, _)) if e.behind => BEHIND_TICK,
            Some((e, _)) if e.urgent => URGENT_TICK,
            _ => TICK,
        });
        let routes = crate::cli::config::get_slack_routes();
        if routes.is_empty() {
            if engine.take().is_some() {
                hub.set_slack_routes(&HashMap::new());
            }
            continue;
        }
        if engine.as_ref().is_none_or(|(e, _)| e.routes != routes) {
            let new = Engine::new(routes, Slck, state_path());
            let showing = hub.clone();
            let takers = Takers::start(&new.routes, &new.state_path, &new.shared, move || showing.emit_changed());
            engine = Some((new, takers));
        }
        if let Some((engine, _)) = engine.as_mut() {
            engine.tick(&Window(&hub), chrono::Utc::now());
        }
    }
}
