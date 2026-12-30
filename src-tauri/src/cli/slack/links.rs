//! Web addresses in an item's text, as Slack links with short labels: a pull
//! request as `repo#12`, a comparison of two versions as `repo 1.0…1.2`, a
//! Jira issue as its key. Everything else in the text stays escaped, so an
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

/// `text` escaped, with each address in it a link, cut to fit `limit`
/// characters once written, never cutting a link in half.
pub fn linked(text: &str, limit: usize) -> String {
    let whole = addresses(text);
    super::fit(text, limit, |cut| write(cut, &whole))
}

/// `text` with each of its addresses that is one of `whole` (the uncut
/// text's) a link: an address the cut shortened stays plain text.
fn write(text: &str, whole: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = text;
    for url in addresses(text).into_iter().filter(|u| whole.contains(u)) {
        let Some(at) = rest.find(url) else { continue };
        out.push_str(&escape(&rest[..at]));
        out.push_str(&link(url));
        rest = &rest[at + url.len()..];
    }
    out.push_str(&escape(rest));
    out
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
