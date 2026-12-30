//! The window's side of requests channels (`cli::slack::requests`): a loop
//! that reads each Slack route's `requests:` channel and sends the owner's
//! requests to the sessions, apart from the decisions' loop, so a routing
//! call (up to two minutes) never holds up an answer.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::cli::config::SlackRoute;
use crate::cli::slack::requests::{state_path, Desk, Requests};
use crate::cli::slack::{repos_of, route_for, pinned_route, SessionFacts, Slck};
use crate::summary::route::{Candidate, Routing, DEFAULT_CLAUDE_MODEL};

/// How often each requests channel is read.
const TICK: Duration = Duration::from_secs(20);

/// A hosted session as a request is routed by.
pub struct RequestView {
    pub key: String,
    pub name: String,
    pub state: String,
    pub headline: String,
    pub doing: String,
}

struct Window<'a> {
    hub: &'a super::hub::Hub,
    routes: &'a [SlackRoute],
}

impl Desk for Window<'_> {
    fn candidates(&self, route: &SlackRoute) -> Vec<Candidate> {
        self.hub
            .request_views()
            .into_iter()
            .filter_map(|view| {
                let effort = self.hub.effort_of(&view.key);
                let repos = repos_of(Path::new(&view.key));
                let pinned = pinned_route(Path::new(&view.key));
                let facts = SessionFacts { dir: &view.key, name: &view.name, effort: effort.as_deref(), repos: &repos, pinned: pinned.as_deref() };
                (route_for(self.routes, &facts)?.name == route.name).then_some(Candidate {
                    key: view.key,
                    name: view.name,
                    effort,
                    state: view.state,
                    headline: view.headline,
                    doing: view.doing,
                })
            })
            .collect()
    }

    fn route(&self, route: &SlackRoute, request: &str, candidates: &[Candidate]) -> Result<Routing, String> {
        let cfg = crate::summary::SummarizerConfig::from_config(std::env::var("PATH").ok());
        let mut runner = cfg.runner().ok_or("summaries are off, so no model can route requests: set summaries.provider in config.yaml")?;
        match route.requests.as_ref().and_then(|r| r.model.clone()) {
            Some(model) => runner.model = model,
            None if runner.harness == crate::summary::SummaryHarness::Claude => runner.model = DEFAULT_CLAUDE_MODEL.to_string(),
            None => {}
        }
        let metered = crate::summary::usage::MeteredRunner::new(
            Arc::new(runner.clone()),
            crate::summary::UsageLedger::new(cfg.ledger_path.clone()),
            "requests",
            format!("{:?}", runner.harness).to_lowercase(),
            Some(runner.model.clone()),
            u32::MAX,
        );
        crate::summary::route::route_with(request, candidates, &metered)
    }

    fn start(&self, route: &SlackRoute, name: &str, brief: &str) -> Result<(String, String), String> {
        super::sessions::start_for_request(&route.name, name, brief)
    }

    fn name(&self, session: &str) -> Option<String> {
        crate::cli::session::read_session(Path::new(session)).ok().map(|d| d.name)
    }

    fn runs(&self, session: &str) -> bool {
        self.hub.agent_runs(session)
    }

    fn wake(&self, session: &str) -> Result<(), String> {
        self.hub.wake(session, false).map(|_| ())
    }

    fn ready(&self, session: &str) -> bool {
        crate::cli::owed::is_codex(Path::new(session)) || self.hub.waits_for_input(session)
    }

    fn send(&self, session: &str, text: &str) {
        self.hub.send_blocker_update(session, text, true);
    }
}

pub fn requests_loop(hub: Arc<super::hub::Hub>) {
    let mut engine: Option<Requests<Slck>> = None;
    loop {
        std::thread::sleep(TICK);
        let routes = crate::cli::config::get_slack_routes();
        if !routes.iter().any(|r| r.requests.is_some()) {
            engine = None;
            continue;
        }
        if engine.as_ref().is_none_or(|e| e.routes != routes) {
            engine = Some(Requests::new(routes.clone(), Slck, state_path()));
        }
        if let Some(engine) = engine.as_mut() {
            engine.tick(&Window { hub: &hub, routes: &routes }, chrono::Utc::now());
        }
    }
}
