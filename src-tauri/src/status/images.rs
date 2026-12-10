//! The images a Claude session's agent showed in its latest turn that showed
//! any: what the window's image strip under the terminal displays.
//!
//! An image the agent viewed is a `tool_result` whose content holds an image
//! block. When the tool was `Read` on a file, the strip loads that file, so a
//! GIF keeps its animation; any other tool's image (a screenshot, an MCP
//! tool's render) comes with its bytes, which have no file to load from.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value;

/// How much of the transcript's end is read: image results are large, and a
/// turn's images sit near its end.
const TAIL_BYTES: u64 = 8 * 1024 * 1024;
/// An image with no file larger than this (as base64) is left out: the
/// window would have to hold and draw it, and the transcript keeps it.
const MAX_INLINE: usize = 3 * 1024 * 1024;
/// Transcripts whose last reading is remembered.
const REMEMBERED: usize = 64;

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
    /// The tool call of the turn's newest image. It is at the transcript's
    /// end, so it is the same however much of the transcript is read, and it
    /// changes whenever the agent shows another image.
    pub latest: String,
    pub images: Vec<TurnImage>,
}

/// What the window is sent: the newest image's call, and the pictures only
/// when the window does not hold that call's pictures already, so a
/// transcript that only grows does not send the same bytes again.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnImagesReply {
    pub latest: String,
    pub images: Option<Vec<TurnImage>>,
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

/// The latest turn in these transcript lines (oldest first) that showed an
/// image. A result whose call is not in the lines (cut off at the window's
/// start) is left out, since nothing tells whether it came from a file.
pub fn latest_turn_images(lines: &[String]) -> Option<TurnImages> {
    let mut tools: HashMap<String, (String, Option<String>)> = HashMap::new();
    let mut found: Option<TurnImages> = None;
    let mut latest = String::new();
    let mut current: Vec<TurnImage> = Vec::new();
    let finish = |latest: &mut String, current: &mut Vec<TurnImage>, found: &mut Option<TurnImages>| {
        if !current.is_empty() {
            *found = Some(TurnImages { latest: std::mem::take(latest), images: std::mem::take(current) });
        }
        latest.clear();
    };
    for line in lines {
        let Ok(record) = serde_json::from_str::<Value>(line) else { continue };
        if record["isSidechain"] == true {
            continue;
        }
        if is_prompt(&record) {
            finish(&mut latest, &mut current, &mut found);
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
                    let Some((tool, file)) = tools.get(call).cloned() else { continue };
                    for image in content.iter().filter(|c| c["type"] == "image") {
                        let media_type = image["source"]["media_type"].as_str().unwrap_or("image/png").to_string();
                        let entry = if tool == "Read" && file.is_some() {
                            // A file read again (drawn anew, say) is news to the
                            // user, but one tile for it is enough.
                            latest = call.to_string();
                            if current.iter().any(|i| i.path == file) {
                                continue;
                            }
                            TurnImage { path: file.clone(), media_type, data: None, tool: tool.clone() }
                        } else {
                            let Some(data) = image["source"]["data"].as_str().filter(|d| d.len() <= MAX_INLINE) else {
                                continue;
                            };
                            latest = call.to_string();
                            TurnImage { path: None, media_type, data: Some(data.to_string()), tool: tool.clone() }
                        };
                        current.push(entry);
                    }
                }
                _ => {}
            }
        }
    }
    finish(&mut latest, &mut current, &mut found);
    found
}

/// Each transcript's size and modification time when it was last read, and
/// the newest image call it held.
type Readings = Mutex<HashMap<PathBuf, (u64, Option<SystemTime>, Option<String>)>>;

/// The latest turn that showed images in a transcript, for a window that
/// already holds the pictures of `known` (an earlier reply's `latest`). The
/// transcript is read again only when its size or time changed, or when the
/// window needs pictures it does not hold.
pub fn turn_images(path: &Path, known: Option<&str>) -> Option<TurnImagesReply> {
    static READINGS: OnceLock<Readings> = OnceLock::new();
    let readings = READINGS.get_or_init(Default::default);
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.len(), meta.modified().ok());
    if let Some((len, modified, latest)) = readings.lock().ok()?.get(path) {
        if (*len, *modified) == stamp {
            let latest = latest.clone()?;
            if known == Some(latest.as_str()) {
                return Some(TurnImagesReply { latest, images: None });
            }
        }
    }
    let (lines, _) = super::tail_lines(path, TAIL_BYTES)?;
    let found = latest_turn_images(&lines);
    {
        let mut readings = readings.lock().ok()?;
        if readings.len() >= REMEMBERED && !readings.contains_key(path) {
            readings.clear();
        }
        readings.insert(path.to_path_buf(), (stamp.0, stamp.1, found.as_ref().map(|f| f.latest.clone())));
    }
    let found = found?;
    let images = (known != Some(found.latest.as_str())).then_some(found.images);
    Some(TurnImagesReply { latest: found.latest, images })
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
        // The GIF read again is the turn's newest image.
        assert_eq!(found.latest, "t4");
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
        let found = latest_turn_images(&lines[..3]).unwrap();
        assert_eq!(found.latest, "t0");
        assert_eq!(found.images[0].path.as_deref(), Some("/designs/old.png"));
    }

    #[test]
    fn a_result_whose_call_was_cut_off_is_left_out() {
        let lines = fixture();
        // The window starts after the first Read's call: its result alone
        // cannot say which file it showed.
        let found = latest_turn_images(&lines[5..]).unwrap();
        assert_eq!(found.latest, "t4");
        let paths: Vec<Option<&str>> = found.images.iter().map(|i| i.path.as_deref()).collect();
        assert_eq!(paths, vec![None, Some("/designs/coffee/preview.gif")]);
    }

    #[test]
    fn an_image_too_large_to_hold_is_left_out() {
        let big = "A".repeat(MAX_INLINE + 1);
        let lines = vec![
            r#"{"type":"user","uuid":"p","message":{"content":"take a screenshot"}}"#.to_string(),
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"s","name":"screenshot","input":{}}]}}"#.to_string(),
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"s","content":[{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{}"}}}}]}}]}}}}"#,
                big
            ),
        ];
        assert_eq!(latest_turn_images(&lines), None);
    }

    #[test]
    fn a_transcript_without_images_has_none() {
        let lines = fixture();
        assert_eq!(latest_turn_images(&lines[11..]), None);
    }

    #[test]
    fn a_window_holding_the_newest_pictures_is_not_sent_them_again() {
        let dir = std::env::temp_dir().join(format!("twapp-turn-images-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        std::fs::write(&path, fixture().join("\n")).unwrap();

        let first = turn_images(&path, None).unwrap();
        assert_eq!(first.latest, "t4");
        assert_eq!(first.images.map(|i| i.len()), Some(2));
        // Asked again by a window that holds them: the call alone.
        assert_eq!(turn_images(&path, Some("t4")), Some(TurnImagesReply { latest: "t4".into(), images: None }));
        // A window holding an older turn's pictures is sent the new ones.
        assert_eq!(turn_images(&path, Some("t0")).unwrap().images.map(|i| i.len()), Some(2));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
