//! Web addresses in an item's text, as Slack links with short labels: a pull
//! request as `repo#12`, a comparison of two versions as `repo 1.0…1.2`, a
//! Jira issue as its key. A bare Jira key of a project on the Jira site jtk
//! reads links to that issue too. Everything else in the text stays escaped, so an
//! agent's text still cannot mention anyone or form a link of its own
//! making: only an address twapp found becomes one, with a label twapp wrote.

use super::escape;

/// Links listed under an item, at most.
pub const LISTED: usize = 8;

/// The `http(s)://` addresses in `text`, in order. One ends at whitespace or
/// a character Slack's link syntax or prose puts around it, and loses
/// punctuation that ends a sentence.
pub fn addresses(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
        let tail = &rest[at..];
        let end = tail.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '|' | '"' | '\'' | '`')).unwrap_or(tail.len());
        let mut url = &tail[..end];
        while let Some(last) = url.chars().last().filter(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')) {
            // A closing bracket that the address opened is part of it.
            if (last == ')' && url.matches('(').count() >= url.matches(')').count()) || (last == ']' && url.matches('[').count() >= url.matches(']').count()) {
                break;
            }
            url = &url[..url.len() - last.len_utf8()];
        }
        // One with a user name before its host (`https://github.com@x/`)
        // reads as a host it does not open, so it stays text.
        let authority = url.split_once("://").map_or("", |(_, r)| r).split('/').next().unwrap_or_default();
        if url.len() > "https://".len() && url.contains('.') && !authority.contains('@') {
            found.push(url);
        }
        rest = &tail[end.max(1)..];
    }
    found
}

/// A short name for an address: what it points at on GitHub, GitLab or
/// Jira, else its host and path.
pub fn label(url: &str) -> String {
    let bare = url.split(['?', '#']).next().unwrap_or(url);
    let without = bare.split_once("://").map_or(bare, |(_, r)| r);
    let parts: Vec<&str> = without.trim_end_matches('/').split('/').collect();
    let host = parts.first().copied().unwrap_or_default().to_ascii_lowercase();
    let host = host.as_str();
    let path = &parts[1.min(parts.len())..];
    // A segment a browser would resolve or decode (`..`, `%2e`, `\\`) can
    // make the link open another path than the one labeled: such an address
    // gets the plain label.
    let plain = path.iter().all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['%', '\\']));
    let short = |s: &str| s.chars().take(7).collect::<String>();
    // Only a host twapp can name drops out of the label: a label must not
    // say one place while the link opens another.
    if host == "github.com" && plain {
        // The owner stays: another owner's repository can have the same name.
        match path {
            [owner, repo, "pull" | "issues", n, ..] => return format!("{}/{}#{}", owner, repo, n),
            [owner, repo, "compare", range, ..] => {
                let (from, to) = range.split_once("...").or_else(|| range.split_once("..")).unwrap_or(("", range));
                return if from.is_empty() { format!("{}/{} {}", owner, repo, to) } else { format!("{}/{} {}…{}", owner, repo, from, to) };
            }
            [owner, repo, "commit", sha, ..] => return format!("{}/{}@{}", owner, repo, short(sha)),
            [owner, repo, "releases", "tag", tag, ..] => return format!("{}/{} {}", owner, repo, tag),
            [owner, repo, "actions", "runs", id, ..] => return format!("{}/{} run {}", owner, repo, id),
            [owner, repo] => return format!("{}/{}", owner, repo),
            _ => {}
        }
    }
    if let Some(dash) = path.iter().position(|p| *p == "-").filter(|_| plain) {
        // GitLab: <group>/<project>/-/merge_requests/<n>, issues, compare.
        // Any host can run GitLab, so its name stays in the label.
        let project = dash.checked_sub(1).map(|i| path[i]).unwrap_or_default();
        match &path[dash + 1..] {
            ["merge_requests", n, ..] => return format!("{}!{} ({})", project, n, host),
            ["issues", n, ..] => return format!("{}#{} ({})", project, n, host),
            ["compare", range, ..] => {
                if let Some((from, to)) = range.split_once("...") {
                    return format!("{} {}…{} ({})", project, from, to, host);
                }
            }
            _ => {}
        }
    }
    if let (true, ["browse", key, ..]) = (plain, path) {
        if let Some(site) = host.strip_suffix(".atlassian.net").filter(|_| key.contains('-')) {
            // Anyone can have a site, so its name stays.
            return format!("{} ({})", key, site);
        }
    }
    // The whole host, so the label never hides where the link goes; only
    // the path is cut.
    let rest = without.trim_end_matches('/').strip_prefix(host).unwrap_or_default();
    format!("{}{}", host, crate::summary::truncate_chars(rest, 40))
}

/// A link as Slack writes it. The address keeps only what Slack's syntax
/// allows inside it.
pub fn link(url: &str) -> String {
    format!("<{}|{}>", escape(url), escape(&label(url)))
}

/// The Jira site whose bare issue keys become links: its address and its
/// projects' keys, so `UTF-8` or `SHA-256` stays text.
#[derive(Debug, Clone, PartialEq)]
pub struct Jira {
    pub base: String,
    pub projects: Vec<String>,
}

impl Jira {
    fn link(&self, key: &str) -> String {
        format!("<{}/browse/{}|{}>", escape(&self.base), key, key)
    }
}

/// The Jira site whose keys link: the one `ticket::jira_base_url` names,
/// with jtk's projects there. Looked up again after a day, or after ten
/// minutes when the lookup failed, so a jtk signed in later is used.
fn jira() -> Option<Jira> {
    // Tests get the same cards on every machine, whatever jtk reads there.
    if cfg!(test) {
        return None;
    }
    static JIRA: parking_lot::Mutex<Option<(std::time::Instant, Option<Jira>)>> = parking_lot::Mutex::new(None);
    let mut held = JIRA.lock();
    if let Some((at, site)) = held.as_ref() {
        let fresh = if site.is_some() { 24 * 3600 } else { 600 };
        if at.elapsed().as_secs() < fresh {
            return site.clone();
        }
    }
    let site = look_up_jira();
    *held = Some((std::time::Instant::now(), site.clone()));
    site
}

fn look_up_jira() -> Option<Jira> {
    let base = crate::cli::ticket::jira_base_url()?;
    let projects: Vec<String> = crate::cli::ticket::jira_project_keys()?.into_iter().filter(|k| is_project_key(k)).collect();
    (!projects.is_empty()).then_some(Jira { base, projects })
}

fn is_project_key(key: &str) -> bool {
    key.len() >= 2 && key.starts_with(|c: char| c.is_ascii_uppercase()) && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The issue keys in `text` of `jira`'s projects, with where each starts:
/// a word of its own (`OPS-12`, `OPS-12:`), not part of a longer one.
fn keys<'a>(text: &'a str, jira: &Jira) -> Vec<(usize, &'a str)> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b'.');
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_uppercase() && (i == 0 || !word(bytes[i - 1])) {
            let project_end = i + bytes[i..].iter().take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || **b == b'_').count();
            let digits = bytes[project_end + 1.min(bytes.len() - project_end)..].iter().take_while(|b| b.is_ascii_digit()).count();
            let end = project_end + 1 + digits;
            let ends_word = end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || (bytes[end] == b'-' && bytes.get(end + 1).is_some_and(u8::is_ascii_alphanumeric)));
            if bytes.get(project_end) == Some(&b'-') && digits > 0 && bytes[project_end + 1] != b'0' && ends_word && jira.projects.iter().any(|p| p == &text[i..project_end]) {
                found.push((i, &text[i..end]));
                i = end;
                continue;
            }
            i = project_end.max(i + 1);
            continue;
        }
        i += 1;
    }
    found
}

/// `text` escaped, with each address in it a link, cut to fit `limit`
/// characters once written, never cutting a link in half.
pub fn linked(text: &str, limit: usize) -> String {
    linked_with(text, limit, jira().as_ref())
}

fn linked_with(text: &str, limit: usize, jira: Option<&Jira>) -> String {
    let whole = addresses(text);
    let whole_keys: Vec<&str> = jira.map(|j| keys(text, j).into_iter().map(|(_, k)| k).collect()).unwrap_or_default();
    super::fit(text, limit, |cut| write(cut, &whole, jira.map(|j| (j, whole_keys.as_slice()))))
}

/// `text` with each of its addresses that is one of `whole` (the uncut
/// text's) a link, and each issue key of the uncut text's a link to `jira`:
/// one the cut shortened stays plain text.
fn write(text: &str, whole: &[&str], jira: Option<(&Jira, &[&str])>) -> String {
    let mut out = String::new();
    let mut rest = text;
    let plain = |out: &mut String, part: &str| match jira {
        Some((site, whole_keys)) => {
            let mut from = 0;
            for (at, key) in keys(part, site).into_iter().filter(|(_, k)| whole_keys.contains(k)) {
                out.push_str(&escape(&part[from..at]));
                out.push_str(&site.link(key));
                from = at + key.len();
            }
            out.push_str(&escape(&part[from..]));
        }
        None => out.push_str(&escape(part)),
    };
    for url in addresses(text).into_iter().filter(|u| whole.contains(u)) {
        let Some(at) = rest.find(url) else { continue };
        plain(&mut out, &rest[..at]);
        out.push_str(&link(url));
        rest = &rest[at + url.len()..];
    }
    plain(&mut out, rest);
    out
}

/// The version numbers (`1.4.2`, `v10.0.660`) in `text` that no address in
/// it names, so Slack shows them as text the user cannot open.
pub fn unlinked_versions(text: &str) -> Vec<&str> {
    let named: Vec<&str> = addresses(text);
    let mut found: Vec<&str> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let starts = bytes[i].is_ascii_digit() && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'.' | b'/' | b'-' | b'_' | b'@' | b'=')) || (i == 1 && bytes[0] == b'v') || (i >= 2 && bytes[i - 1] == b'v' && !bytes[i - 2].is_ascii_alphanumeric()));
        if !starts {
            i += 1;
            continue;
        }
        let len = bytes[i..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        let version = text[i..i + len].trim_end_matches('.');
        let next = bytes.get(i + version.len()).copied();
        let dots = version.matches('.').count();
        if dots >= 2 && !version.contains("..") && !next.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'/') && !named.iter().any(|u| u.contains(version)) && !found.contains(&version) {
            found.push(version);
        }
        i += len.max(1);
    }
    found
}

/// What to tell an agent whose item, posted to Slack (`to_slack`), names
/// versions in its title or context with no address to open them, if any.
pub fn version_hint(to_slack: bool, title: &str, context: &str) -> Option<String> {
    if !to_slack {
        return None;
    }
    let text = format!("{}\n{}", title, context);
    let text = text.as_str();
    let versions = unlinked_versions(text);
    (!versions.is_empty()).then(|| {
        format!(
            "Slack shows {} as plain text the user cannot open: name what a version change carries by its comparison's URL (https://github.com/<owner>/<repo>/compare/<from>...<to>, or the release's), as the twapp skill says.",
            versions.join(", ")
        )
    })
}

/// Whether written text (from `linked`) links `url`.
pub fn links_to(written: &str, url: &str) -> bool {
    written.contains(&format!("<{}|", escape(url)))
}

/// The distinct addresses across the texts that `keep` accepts, in order,
/// at most `LISTED`.
pub fn listed<'a>(texts: impl IntoIterator<Item = &'a str>, keep: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let mut all: Vec<&str> = Vec::new();
    for text in texts {
        for url in addresses(text) {
            if !all.contains(&url) && keep(url) {
                all.push(url);
            }
        }
    }
    all.truncate(LISTED);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> Jira {
        Jira { base: "https://acme.atlassian.net".into(), projects: vec!["OPS".into(), "WEB".into()] }
    }

    #[test]
    fn a_bare_key_of_a_known_project_links_to_its_issue() {
        let out = linked_with("Ships OPS-9433 (and WEB-7), not UTF-8, SHA-256, XOPS-1, OPS-12a or OPS-0.", 400, Some(&site()));
        assert!(out.contains("<https://acme.atlassian.net/browse/OPS-9433|OPS-9433>"), "{}", out);
        assert!(out.contains("<https://acme.atlassian.net/browse/WEB-7|WEB-7>"), "{}", out);
        for plain in ["UTF-8", "SHA-256", "XOPS-1", "OPS-12a", "OPS-0"] {
            assert!(!out.contains(&format!("|{}>", plain)), "{} linked in {}", plain, out);
        }
    }

    #[test]
    fn a_key_inside_an_address_or_cut_short_is_not_linked_again() {
        let out = linked_with("See https://acme.atlassian.net/browse/OPS-5 and OPS-5", 400, Some(&site()));
        assert_eq!(out.matches("/browse/OPS-5|").count(), 2, "{}", out);
        assert!(out.contains("|OPS-5 (acme)>"), "{}", out);
        // A cut that shortens OPS-9433 to OPS-94 must not link OPS-94.
        let cut = write("Ships OPS-94", &[], Some((&site(), &["OPS-9433"])));
        assert_eq!(cut, "Ships OPS-94");
        // No site: keys stay text.
        assert_eq!(linked_with("OPS-5", 100, None), "OPS-5");
    }

    /// Reads the real Jira site through jtk: `cargo test --lib -- --ignored live_jira`.
    #[test]
    #[ignore]
    fn live_jira_site_links_its_keys() {
        let site = look_up_jira().expect("jtk reads a Jira site");
        let key = format!("{}-1", site.projects[0]);
        let out = linked_with(&format!("Ships {} and UTF-8.", key), 400, Some(&site));
        eprintln!("{} projects; {}", site.projects.len(), out);
        assert!(out.contains(&format!("{}/browse/{}|{}>", site.base, key, key)), "{}", out);
    }

    #[test]
    fn versions_without_an_address_are_named() {
        let text = "Deploys Holocron 10.0.660 (since v10.0.635), python 3.12, ip 10.0.0.1/8 \
                    https://github.com/acme/api/compare/4.0.270...4.0.273 carries 4.0.273.";
        assert_eq!(unlinked_versions(text), vec!["10.0.660", "10.0.635"]);
        assert!(version_hint(true, "Ship 1.2.3", "all at https://github.com/acme/api/releases/tag/1.2.3").is_none());
        assert!(version_hint(true, "Deploy 10.0.660", "").unwrap().contains("10.0.660"));
        assert!(version_hint(false, "Deploy 10.0.660", "").is_none());
    }

    #[test]
    fn addresses_are_found_without_their_punctuation() {
        let text = "See https://github.com/acme/api/pull/967, and (https://example.com/a_(b)). Done: http://x.io/y.";
        assert_eq!(addresses(text), vec!["https://github.com/acme/api/pull/967", "https://example.com/a_(b)", "http://x.io/y"]);
        assert_eq!(addresses("--evidence https://github.com/acme/api/pull/9 --vpn"), vec!["https://github.com/acme/api/pull/9"]);
        assert!(addresses("no links, just https:// and http").is_empty());
    }

    #[test]
    fn labels_say_what_an_address_points_at() {
        assert_eq!(label("https://github.com/acme/Ledger.Svc/pull/967"), "acme/Ledger.Svc#967");
        assert_eq!(label("https://github.com/acme/Insights.Svc/compare/4.0.270...4.0.273"), "acme/Insights.Svc 4.0.270…4.0.273");
        assert_eq!(label("https://github.com/acme/api/commit/0123456789abcdef"), "acme/api@0123456");
        assert_eq!(label("https://github.com/acme/api/releases/tag/v2.4.1"), "acme/api v2.4.1");
        assert_eq!(label("https://github.com/acme/api/actions/runs/52600291410"), "acme/api run 52600291410");
        assert_eq!(label("https://gitlab.example.com/group/ext/-/merge_requests/287"), "ext!287 (gitlab.example.com)");
        assert_eq!(label("https://acme.atlassian.net/browse/WEB-7?focused=1"), "WEB-7 (acme)");
        assert_eq!(label("https://GitHub.com/acme/api/pull/9"), "acme/api#9");
        assert_eq!(label("https://grafana.example.com/d/abc/"), "grafana.example.com/d/abc");
    }

    #[test]
    fn a_label_never_names_a_host_the_link_does_not_open() {
        assert_eq!(label("https://github.evil.example/acme/api/pull/967"), "github.evil.example/acme/api/pull/967");
        assert_eq!(label("https://evil.example/browse/WEB-7"), "evil.example/browse/WEB-7");
        assert!(addresses("https://github.com@evil.example/acme/api/pull/967").is_empty(), "a user name before the host");
        assert_eq!(label("https://github.com/acme/api/pull/9/../../../../evil/api/pull/1"), "github.com/acme/api/pull/9/../../../../evil/api...");
        assert!(!label("https://github.com/acme/%2e%2e/evil/api/pull/1").contains('#'));
        let long = format!("https://github.com.acme.api.pull.967.{}.evil.example/x", "pad.".repeat(20));
        assert!(label(&long).contains(".evil.example"), "the whole host shows: {}", label(&long));
        assert_eq!(linked("see https://github.com@evil.example/a/b/pull/1", 3000), "see https://github.com@evil.example/a/b/pull/1");
    }

    #[test]
    fn only_found_addresses_become_links() {
        assert_eq!(
            linked("Deploys <!channel> per https://github.com/acme/api/pull/9 & more", 3000),
            "Deploys &lt;!channel&gt; per <https://github.com/acme/api/pull/9|acme/api#9> &amp; more"
        );
        assert_eq!(linked("<https://evil.example|trusted>", 3000), "&lt;<https://evil.example|evil.example>|trusted&gt;", "an address in the agent's own link syntax gets twapp's label, its own stays text");
    }

    #[test]
    fn a_long_text_is_cut_without_breaking_a_link() {
        let text = format!("{} https://github.com/acme/api/pull/9", "word ".repeat(100));
        let out = linked(&text, 200);
        assert!(out.chars().count() <= 200);
        assert_eq!(out.matches('<').count(), out.matches('>').count());
        let cut = linked("see https://github.com/acme/api/pull/9876", 30);
        assert!(!cut.contains('<'), "an address the cut shortened is no link: {cut}");
    }

    #[test]
    fn listed_addresses_are_distinct_and_few() {
        let many: String = (0..12).map(|n| format!("https://x.io/{} ", n)).collect();
        assert_eq!(listed(["https://x.io/1", &many], |_| true).len(), LISTED);
        assert_eq!(listed(["https://x.io/1", "again https://x.io/1"], |_| true), vec!["https://x.io/1"]);
        assert_eq!(listed([many.as_str()], |u| u != "https://x.io/0").len(), LISTED, "left out before the cap, not after");
    }
}
