//! The images a Claude session's agent showed in its latest turn that showed
//! any: what the window's image strip under the terminal displays.
//!
//! An image the agent viewed is a `tool_result` whose content holds an image
//! block. When the tool was `Read` on a file, the strip loads that file, so a
//! GIF keeps its animation; any other tool's image (a screenshot, an MCP
//! tool's render) comes with its bytes, which have no file to load from.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;

/// How much of the transcript's end is read: image results are large, and a
/// turn's images sit near its end.
const TAIL_BYTES: u64 = 8 * 1024 * 1024;
/// An image with no file larger than this (as base64) is left out.
const MAX_INLINE: usize = 3 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnImage {
    /// The file the agent read, when it read one.
    pub path: Option<String>,
    pub media_type: String,
    /// The image's bytes as base64, only for an image with no file.
    pub data: Option<String>,
    /// The tool that produced it.
    pub tool: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnImages {
    /// Names the turn by the tool call of its first image, which stays the
    /// same however much of the transcript is read, so the window can tell a
    /// new turn's images from ones the user already closed.
    pub turn: String,
    pub images: Vec<TurnImage>,
}

fn is_image_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|ext| lower.ends_with(ext))
}

/// A prompt the user typed: a user record that is not a tool result, a
/// subagent's, or one Claude Code adds itself.
fn is_prompt(record: &Value) -> bool {
    if record["type"] != "user" || record["isMeta"] == true || record["isSidechain"] == true {
        return false;
    }
    match &record["message"]["content"] {
        Value::String(_) => true,
        Value::Array(blocks) => !blocks.iter().any(|b| b["type"] == "tool_result"),
        _ => false,
    }
}

/// The latest turn in these transcript lines (oldest first) that showed an image.
pub fn latest_turn_images(lines: &[String]) -> Option<TurnImages> {
    let mut tools: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut found: Option<TurnImages> = None;
    let mut turn = String::new();
    let mut current: Vec<TurnImage> = Vec::new();
    let finish = |turn: &mut String, current: &mut Vec<TurnImage>, found: &mut Option<TurnImages>| {
        if !current.is_empty() {
            *found = Some(TurnImages { turn: std::mem::take(turn), images: std::mem::take(current) });
        }
        turn.clear();
    };
    for line in lines {
        let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
        if record["isSidechain"] == true {
            continue;
        }
        if is_prompt(&record) {
            finish(&mut turn, &mut current, &mut found);
            continue;
        }
        let Some(blocks) = record["message"]["content"].as_array() else { continue };
        for block in blocks {
            match block["type"].as_str() {
                Some("tool_use") => {
                    let Some(id) = block["id"].as_str() else { continue };
                    let name = block["name"].as_str().unwrap_or("").to_string();
                    let file = block["input"]["file_path"].as_str().filter(|p| is_image_path(p)).map(str::to_string);
                    tools.insert(id.to_string(), (name, file));
                }
                Some("tool_result") => {
                    let Some(content) = block["content"].as_array() else { continue };
                    let call = block["tool_use_id"].as_str().unwrap_or_default();
                    let (tool, file) = tools.get(call).cloned().unwrap_or_default();
                    for image in content.iter().filter(|c| c["type"] == "image") {
                        let media_type = image["source"]["media_type"].as_str().unwrap_or("image/png").to_string();
                        let entry = if tool == "Read" && file.is_some() {
                            if current.iter().any(|i| i.path == file) {
                                continue;
                            }
                            TurnImage { path: file.clone(), media_type, data: None, tool: tool.clone() }
                        } else {
                            let Some(data) = image["source"]["data"].as_str().filter(|d| d.len() <= MAX_INLINE) else {
                                continue;
                            };
                            TurnImage { path: None, media_type, data: Some(data.to_string()), tool: tool.clone() }
                        };
                        if current.is_empty() {
                            turn = call.to_string();
                        }
                        current.push(entry);
                    }
                }
                _ => {}
            }
        }
    }
    finish(&mut turn, &mut current, &mut found);
    found
}

/// Each transcript's size when it was last read, and what it held.
type Cache = Mutex<HashMap<std::path::PathBuf, (u64, Option<TurnImages>)>>;

/// The latest turn that showed images in a transcript, read again only when
/// the file has grown.
pub fn transcript_turn_images(path: &Path) -> Option<TurnImages> {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let len = std::fs::metadata(path).ok()?.len();
    if let Some((seen, images)) = cache.lock().ok()?.get(path) {
        if *seen == len {
            return images.clone();
        }
    }
    let (lines, len) = super::tail_lines(path, TAIL_BYTES)?;
    let images = latest_turn_images(&lines);
    cache.lock().ok()?.insert(path.to_path_buf(), (len, images.clone()));
    images
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<String> {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/status/turn-images.jsonl")).unwrap();
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn the_latest_turn_with_images_is_kept_past_a_later_turn_without() {
        let found = latest_turn_images(&fixture()).unwrap();
        assert_eq!(found.turn, "t1");
        let shown: Vec<(Option<&str>, &str, bool)> = found
            .images
            .iter()
            .map(|i| (i.path.as_deref(), i.tool.as_str(), i.data.is_some()))
            .collect();
        // The GIF read twice shows once; the text file, the missing file and
        // the subagent's image do not show; the MCP render carries its bytes.
        assert_eq!(
            shown,
            vec![(Some("/designs/coffee/preview.gif"), "Read", false), (None, "mcp__studio__preview", true)]
        );
    }

    #[test]
    fn a_new_turn_with_images_replaces_the_earlier_one() {
        let lines = fixture();
        let first_turn = &lines[..3];
        let found = latest_turn_images(first_turn).unwrap();
        assert_eq!(found.turn, "t0");
        assert_eq!(found.images[0].path.as_deref(), Some("/designs/old.png"));
    }

    #[test]
    fn a_window_that_starts_inside_a_turn_names_it_the_same() {
        let lines = fixture();
        assert_eq!(latest_turn_images(&lines[4..]).unwrap().turn, "t1");
    }

    #[test]
    fn a_transcript_without_images_has_none() {
        let lines = fixture();
        assert_eq!(latest_turn_images(&lines[11..]), None);
    }
}
