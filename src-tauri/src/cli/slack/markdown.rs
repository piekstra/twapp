//! Markdown as agents write it, turned into what Slack's mrkdwn shows:
//! headings and `**bold**` as Slack's bold, `-` items as bullets, and a
//! table as aligned columns in a fixed-width block. Code blocks stay as
//! written.

use std::sync::LazyLock;

use regex::Regex;

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{1,6}\s+(.+?)(?:\s+#+)?\s*$").unwrap());
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)[-*+]\s+(\S.*)$").unwrap());
static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*([^*\n]+?)\*\*").unwrap());
static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*:?-+:?\s*$").unwrap());

/// `text` for a Slack card. Text with no Markdown comes back the same.
pub fn to_mrkdwn(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut fenced = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if fenced {
            out.push(line.to_string());
            i += 1;
            continue;
        }
        let rows = lines[i..].iter().take_while(|l| is_row(l)).count();
        if rows >= 2 {
            out.push(table(&lines[i..i + rows]));
            i += rows;
            continue;
        }
        out.push(inline(line));
        i += 1;
    }
    let mut written = out.join("\n");
    if text.ends_with('\n') {
        written.push('\n');
    }
    written
}

fn inline(line: &str) -> String {
    if let Some(c) = HEADING.captures(line) {
        return format!("*{}*", BOLD.replace_all(&c[1], "$1"));
    }
    let line = match BULLET.captures(line) {
        Some(c) => format!("{}• {}", &c[1], &c[2]),
        None => line.to_string(),
    };
    BOLD.replace_all(&line, "*$1*").into_owned()
}

/// A line of a Markdown table: between pipes.
fn is_row(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && line.starts_with('|') && line.ends_with('|')
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    line[1..line.len() - 1].split('|').map(|c| BOLD.replace_all(c.trim(), "$1").into_owned()).collect()
}

/// The rows as aligned columns in a fixed-width block, the line under the
/// header row drawn with dashes.
fn table(rows: &[&str]) -> String {
    let mut parsed: Vec<Vec<String>> = Vec::new();
    let mut header_rule = false;
    for (n, row) in rows.iter().enumerate() {
        let cells = cells(row);
        if cells.iter().all(|c| RULE.is_match(c)) {
            header_rule |= n == 1;
            continue;
        }
        parsed.push(cells);
    }
    let columns = parsed.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(|c| parsed.iter().filter_map(|r| r.get(c)).map(|t| t.chars().count()).max().unwrap_or(0)).collect();
    let line = |row: &Vec<String>| {
        let padded: Vec<String> = (0..columns)
            .map(|c| {
                let text = row.get(c).map_or("", String::as_str);
                format!("{}{}", text, " ".repeat(widths[c] - text.chars().count()))
            })
            .collect();
        padded.join("  ").trim_end().to_string()
    };
    let mut block = vec!["```".to_string()];
    for (n, row) in parsed.iter().enumerate() {
        block.push(line(row));
        if n == 0 && header_rule {
            block.push(widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("  "));
        }
    }
    block.push("```".to_string());
    block.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_left_as_it_is() {
        for text in ["Ship it on Friday.", "Costs 3 * 4 = 12, and a|b is fine.", "*already bold*\n_italic_", "", "ends with a line\n"] {
            assert_eq!(to_mrkdwn(text), text);
        }
    }

    #[test]
    fn headings_bold_and_bullets_become_slacks() {
        let text = "## What changes ##\n- **Price**: $4.99\n  * nested item\nA **bold** word.\n### Why C#";
        assert_eq!(to_mrkdwn(text), "*What changes*\n• *Price*: $4.99\n  • nested item\nA *bold* word.\n*Why C#*");
    }

    #[test]
    fn a_table_becomes_aligned_columns_in_a_fixed_width_block() {
        let text = "Prices:\n| Format | Price | Royalty |\n|---|:-:|---|\n| Paperback | $9.99 | **$2.10** |\n| Kindle | $2.99 | $2.05 |\nPick one.";
        assert_eq!(
            to_mrkdwn(text),
            "Prices:\n```\nFormat     Price  Royalty\n---------  -----  -------\nPaperback  $9.99  $2.10\nKindle     $2.99  $2.05\n```\nPick one."
        );
    }

    #[test]
    fn code_blocks_and_single_pipe_lines_are_left_alone() {
        let text = "```\n| a | b |\n|---|---|\n## not a heading\n```\n| only one row |";
        assert_eq!(to_mrkdwn(text), text);
    }
}
