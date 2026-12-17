//! The images a session's agent showed in its latest turn that showed
//! any: what the window's image strip under the terminal displays.
//!
//! Codex stores inline data URLs in response item tool outputs.
//! In Claude, an image the agent viewed is a `tool_result` whose content holds an image
//! block. When the tool was `Read` on a file, the strip loads that file, so a
//! GIF keeps its animation. The transcript keeps a copy of every image, which
//! stands in for a file that is gone and is all there is for any other tool's
//! image (a screenshot, an MCP tool's render).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

/// How much of a transcript's end is read first. A turn with images that
/// began before it makes the reading wider, up to `MOST_BYTES`.
const FIRST_BYTES: u64 = 8 * 1024 * 1024;
const MOST_BYTES: u64 = 512 * 1024 * 1024;
/// The longest transcript line images are listed and read from, far above
/// what a harness's request can hold.
const MAX_LINE: u64 = 64 * 1024 * 1024;
/// Transcripts whose reading is remembered.
const REMEMBERED: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnImage {
    /// The file the agent read, when it read one.
    pub path: Option<String>,
    pub media_type: String,
    /// The tool that produced it.
    pub tool: String,
    /// The tool call that showed it, and which of that call's images it is.
    pub call: String,
    pub index: usize,
    /// Where the transcript line holding its copy starts.
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnImages {
    /// The tool call of the turn's newest image, which changes whenever the
    /// agent shows another.
    pub latest: String,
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

/// What the transcript lines read so far say about the turns' images.
#[derive(Debug, Default)]
struct Turns {
    /// Tool calls with no result yet: the tool, and the image file it read.
    calls: HashMap<String, (String, Option<String>)>,
    /// Whether a prompt was read, so `current` holds its turn from the start.
    prompted: bool,
    current: Vec<TurnImage>,
    /// The latest earlier turn that showed images, and whether it was read
    /// from its start.
    found: Vec<TurnImage>,
    found_whole: bool,
}

impl Turns {
    /// Read one line, which starts at byte `at`.
    fn read(&mut self, at: u64, line: &[u8]) {
        let Ok(record) = serde_json::from_slice::<Value>(line) else { return };
        let payload = &record["payload"];
        if record["type"] == "response_item" {
            self.read_codex(at, payload);
            return;
        }
        let codex_prompt = record["type"] == "event_msg" && payload["type"] == "task_started";
        // Other records (Claude Code's copies of the requests it sent, say)
        // hold the same blocks again.
        if !codex_prompt && (record["isSidechain"] == true || (record["type"] != "user" && record["type"] != "assistant")) {
            return;
        }
        if codex_prompt || is_prompt(&record) {
            if !self.current.is_empty() {
                self.found = std::mem::take(&mut self.current);
                self.found_whole = self.prompted;
            }
            self.prompted = true;
            return;
        }
        let Some(blocks) = record["message"]["content"].as_array() else { return };
        for block in blocks {
            match block["type"].as_str() {
                Some("tool_use") => {
                    let Some(id) = block["id"].as_str() else { continue };
                    let name = block["name"].as_str().unwrap_or("").to_string();
                    let file = block["input"]["file_path"].as_str().filter(|p| name == "Read" && is_image_path(p));
                    let file = file.map(str::to_string);
                    self.calls.insert(id.to_string(), (name, file));
                }
                Some("tool_result") => {
                    let call = block["tool_use_id"].as_str().unwrap_or_default();
                    // A result whose call was not read: nothing tells
                    // whether it came from a file.
                    let Some((tool, file)) = self.calls.remove(call) else { continue };
                    for (index, image) in result_images(block).enumerate() {
                        if image["source"]["data"].as_str().is_none() && file.is_none() {
                            continue;
                        }
                        self.show(TurnImage {
                            path: file.clone(),
                            media_type: image["source"]["media_type"].as_str().unwrap_or("image/png").to_string(),
                            tool: tool.clone(),
                            call: call.to_string(),
                            index,
                            at,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    fn show(&mut self, image: TurnImage) {
        // A file read again is one picture and the newest.
        if image.path.is_some() {
            self.current.retain(|i| i.path != image.path);
        }
        self.current.push(image);
    }

    fn read_codex(&mut self, at: u64, payload: &Value) {
        let Some(call) = payload["call_id"].as_str() else { return };
        match payload["type"].as_str() {
            Some("function_call" | "custom_tool_call") => {
                let tool = payload["name"].as_str().unwrap_or("Codex");
                let path = if tool == "view_image" {
                    payload["arguments"].as_str()
                        .and_then(|args| serde_json::from_str::<Value>(args).ok())
                        .and_then(|args| args["path"].as_str().filter(|p| Path::new(p).is_absolute() && is_image_path(p)).map(str::to_owned))
                } else {
                    None
                };
                self.calls.insert(call.to_owned(), (tool.to_owned(), path));
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                let (tool, path) = self.calls.remove(call).unwrap_or_else(|| ("Codex".into(), None));
                // A path cannot identify an individual image in a batch.
                let images = codex_images(payload).collect::<Vec<_>>();
                let path = path.filter(|_| images.len() == 1);
                for (index, (media_type, _)) in images.into_iter().enumerate() {
                    self.show(TurnImage {
                        path: path.clone(),
                        media_type: media_type.to_owned(),
                        tool: tool.clone(),
                        call: call.to_owned(),
                        index,
                        at,
                    });
                }
            }
            _ => {}
        }
    }

    fn latest(&self) -> Option<TurnImages> {
        let images = if self.current.is_empty() { &self.found } else { &self.current };
        Some(TurnImages { latest: images.last()?.call.clone(), images: images.clone() })
    }

    /// Whether the latest turn with images was read from its prompt on.
    fn whole(&self) -> bool {
        if self.current.is_empty() { self.found_whole } else { self.prompted }
    }
}

// Only inline tool images, never user attachments or remote URLs.
fn codex_images(payload: &Value) -> impl Iterator<Item = (&str, &str)> {
    payload["output"].as_array().into_iter().flatten().filter_map(|item| {
        if item["type"] != "input_image" {
            return None;
        }
        let url = item["image_url"].as_str()?;
        let (mime, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
        let supported = matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp");
        (supported && !data.is_empty()).then_some((mime, url))
    })
}

/// The image blocks of a tool result.
fn result_images(block: &Value) -> impl Iterator<Item = &Value> {
    block["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "image")
}

/// Give `turns` every complete line from byte `from` on, leaving out the
/// first when `from` may be inside it; the end of the last complete line.
fn read_lines(file: &mut File, from: u64, cut: bool, turns: &mut Turns) -> std::io::Result<u64> {
    file.seek(SeekFrom::Start(from))?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut at = from;
    let mut skip = cut;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Ok(at);
        }
        if !std::mem::take(&mut skip) && read as u64 <= MAX_LINE {
            turns.read(at, &line);
        }
        at += read as u64;
    }
}

/// A transcript's reading: the turns in it, up to byte `end`.
struct Reading {
    /// The file read, by its inode.
    file: u64,
    end: u64,
    turns: Turns,
    /// Whether it began as far back as a reading goes.
    widest: bool,
}

impl Reading {
    /// Read a transcript's last `window` bytes, and more while the latest
    /// turn with images began before them.
    fn first(file: &mut File, len: u64, mut window: u64) -> std::io::Result<Self> {
        loop {
            let start = len.saturating_sub(window);
            let mut turns = Turns::default();
            let end = read_lines(file, start, start > 0, &mut turns)?;
            let widest = start == 0 || window >= MOST_BYTES;
            if widest || turns.whole() {
                return Ok(Reading { file: file.metadata()?.ino(), end, turns, widest });
            }
            window *= 4;
        }
    }
}

/// The latest turn in a transcript that showed images. The first call reads
/// the transcript's end; later ones read only the lines written since.
pub fn turn_images(path: &Path) -> Option<TurnImages> {
    type Readings = Mutex<HashMap<PathBuf, Arc<Mutex<Option<Reading>>>>>;
    static READINGS: OnceLock<Readings> = OnceLock::new();
    let slot = {
        let mut readings = READINGS.get_or_init(Default::default).lock();
        if readings.len() >= REMEMBERED && !readings.contains_key(path) {
            readings.clear();
        }
        readings.entry(path.to_path_buf()).or_default().clone()
    };
    let mut slot = slot.lock();
    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let len = metadata.len();
    // Transcripts only grow: another file in its place, or one shorter than
    // what was read of it, is read afresh.
    let mut reading = match slot.take().filter(|r| r.file == metadata.ino() && r.end <= len) {
        Some(mut reading) => {
            reading.end = read_lines(&mut file, reading.end, false, &mut reading.turns).ok()?;
            reading
        }
        None => Reading::first(&mut file, len, FIRST_BYTES).ok()?,
    };
    // A long turn's first image to be read may not be the first it showed.
    if !reading.widest && !reading.turns.whole() {
        reading = Reading::first(&mut file, len, FIRST_BYTES * 4).ok()?;
    }
    let images = reading.turns.latest();
    *slot = Some(reading);
    images
}

/// The transcript's copy of an image, as a data URL: the `index`th image of
/// `call`'s result, in the line that starts at byte `at`.
pub fn kept_image(path: &Path, at: u64, call: &str, index: usize) -> Option<String> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut line = Vec::new();
    BufReader::new(file.take(MAX_LINE)).read_until(b'\n', &mut line).ok()?;
    let record: Value = serde_json::from_slice(&line).ok()?;
    if record["type"] == "response_item" {
        let payload = &record["payload"];
        if payload["call_id"] != call || !matches!(payload["type"].as_str(), Some("function_call_output" | "custom_tool_call_output")) {
            return None;
        }
        return codex_images(payload).nth(index).map(|(_, url)| url.to_owned());
    }
    let blocks = record["message"]["content"].as_array()?;
    let result = blocks.iter().find(|b| b["type"] == "tool_result" && b["tool_use_id"] == call)?;
    let source = &result_images(result).nth(index)?["source"];
    Some(format!("data:{};base64,{}", source["media_type"].as_str().unwrap_or("image/png"), source["data"].as_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/status/turn-images.jsonl");

    fn fixture() -> Vec<String> {
        std::fs::read_to_string(FIXTURE).unwrap().lines().map(str::to_string).collect()
    }

    fn latest(lines: &[String]) -> Option<TurnImages> {
        let mut turns = Turns::default();
        lines.iter().for_each(|l| turns.read(0, l.as_bytes()));
        turns.latest()
    }

    fn paths(images: &TurnImages) -> Vec<Option<&str>> {
        images.images.iter().map(|i| i.path.as_deref()).collect()
    }

    /// A transcript file, removed with its directory when dropped.
    struct Transcript(PathBuf);

    impl Transcript {
        fn new(text: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("twapp-turn-images-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("t.jsonl"), text).unwrap();
            Transcript(dir.join("t.jsonl"))
        }

        fn append(&self, text: &str) {
            std::fs::OpenOptions::new().append(true).open(&self.0).unwrap().write_all(text.as_bytes()).unwrap();
        }
    }

    impl Drop for Transcript {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn codex_uses_inline_copies_for_relative_paths_and_batches() {
        let t = Transcript::new(r#"{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"response_item","payload":{"type":"function_call","call_id":"a","name":"view_image","arguments":"{\"path\":\"preview.png\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"a","output":[{"type":"input_image","image_url":"data:image/png;base64,YQ=="}]}}
{"type":"response_item","payload":{"type":"function_call","call_id":"b","name":"view_image","arguments":"{\"path\":\"/preview.png\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"b","output":[{"type":"input_image","image_url":"data:image/png;base64,Yg=="},{"type":"input_image","image_url":"data:image/png;base64,Yw=="}]}}
"#);
        let found = turn_images(&t.0).unwrap();
        assert_eq!(paths(&found), vec![None, None, None]);
        for (image, expected) in found.images.iter().zip(["YQ==", "Yg==", "Yw=="]) {
            assert_eq!(kept_image(&t.0, image.at, &image.call, image.index).unwrap(), format!("data:image/png;base64,{expected}"));
        }
    }

    #[test]
    fn codex_rejects_unknown_or_parameterized_image_types() {
        let t = Transcript::new(r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"a","output":[{"type":"input_image","image_url":"data:image/unknown;base64,YQ=="},{"type":"input_image","image_url":"data:image/png;name=file.html;base64,YQ=="}]}}
"#);
        assert!(turn_images(&t.0).is_none());
        assert!(kept_image(&t.0, 0, "a", 0).is_none());
    }

    #[test]
    fn cold_read_finds_codex_images_before_an_empty_tail() {
        let t = Transcript::new(r#"{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"old","output":[{"type":"input_image","image_url":"data:image/png;base64,YQ=="}]}}
{"type":"event_msg","payload":{"type":"task_started"}}
"#);
        t.append(&format!("{}\n", " ".repeat(FIRST_BYTES as usize)));
        assert_eq!(turn_images(&t.0).unwrap().latest, "old");
    }

    #[test]
    fn codex_tool_images_are_kept_by_call_and_index_across_turns() {
        let t = Transcript::new(r#"{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"a","name":"exec"}}
{"type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"a","output":[{"type":"input_image","image_url":"data:image/png;base64,YQ=="},{"type":"input_text","text":"other"},{"type":"input_image","image_url":"data:image/jpeg;base64,Yg=="}]}}
{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,Yw=="}]}}
"#);
        let found = turn_images(&t.0).unwrap();
        assert_eq!(found.images.len(), 2);
        let second = &found.images[1];
        assert_eq!(second.tool, "exec");
        assert_eq!(second.media_type, "image/jpeg");
        assert_eq!(kept_image(&t.0, second.at, "a", second.index).unwrap(), "data:image/jpeg;base64,Yg==");
        assert_eq!(kept_image(&t.0, second.at, "b", 1), None);
        t.append(r#"{"type":"response_item","payload":{"type":"function_call","call_id":"b","name":"view_image","arguments":"{\"path\":\"/sample.png\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"b","output":[{"type":"input_image","image_url":"https://example.com/example.png"},{"type":"input_image","image_url":"data:image/png;base64,Yw=="}]}}
"#);
        let next = turn_images(&t.0).unwrap();
        assert_eq!(next.latest, "b");
        assert_eq!(paths(&next), vec![Some("/sample.png")]);
        assert_eq!(kept_image(&t.0, next.images[0].at, "b", 0).unwrap(), "data:image/png;base64,Yw==");
    }

    #[test]
    fn the_latest_turn_with_images_is_kept_past_a_later_turn_without() {
        let found = latest(&fixture()).unwrap();
        assert_eq!(found.latest, "t4");
        // The GIF read twice is one picture, the newest. The text file, the
        // missing file, the subagent's image and the request's copy of the
        // render are not listed.
        let shown: Vec<_> = found.images.iter().map(|i| (i.path.as_deref(), i.tool.as_str(), i.call.as_str())).collect();
        assert_eq!(
            shown,
            vec![(None, "mcp__studio__preview", "t3"), (Some("/designs/coffee/preview.gif"), "Read", "t4")]
        );
    }

    #[test]
    fn a_new_turn_with_images_replaces_the_earlier_one() {
        let found = latest(&fixture()[..3]).unwrap();
        assert_eq!(found.latest, "t0");
        assert_eq!(paths(&found), vec![Some("/designs/old.png")]);
    }

    #[test]
    fn a_result_whose_call_was_cut_off_is_left_out() {
        // The lines start after the first Read's call: its result alone
        // cannot say which file it showed.
        let found = latest(&fixture()[5..]).unwrap();
        assert_eq!(paths(&found), vec![None, Some("/designs/coffee/preview.gif")]);
    }

    #[test]
    fn a_transcript_without_images_has_none() {
        let lines = fixture();
        let later = lines.iter().position(|l| l.contains("thanks, push the fixes")).unwrap();
        assert_eq!(latest(&lines[later..]), None);
    }

    #[test]
    fn a_turn_that_began_before_the_first_reading_is_read_from_its_start() {
        let lines = fixture();
        let t = Transcript::new(&(lines.join("\n") + "\n"));
        let mut file = File::open(&t.0).unwrap();
        let len = file.metadata().unwrap().len();
        // Starting after the second image result of the turn, and so missing
        // the picture before it.
        let render = lines.iter().position(|l| l.contains("\"uuid\": \"a3\"")).unwrap();
        let tail: usize = lines[render..].iter().map(|l| l.len() + 1).sum();
        let narrow = {
            let mut turns = Turns::default();
            read_lines(&mut file, len - tail as u64, false, &mut turns).unwrap();
            turns
        };
        assert!(!narrow.whole());
        let wide = Reading::first(&mut file, len, tail as u64 + 1).unwrap();
        assert!(wide.turns.whole());
        assert_eq!(wide.turns.latest(), turn_images(&t.0));
    }

    #[test]
    fn lines_written_later_are_added_to_the_reading() {
        let lines = fixture();
        let t = Transcript::new(&(lines[..3].join("\n") + "\n"));
        assert_eq!(turn_images(&t.0).unwrap().latest, "t0");

        // A line is read once it is complete.
        let (half, rest) = lines[5].split_at(40);
        t.append(&(lines[3..5].join("\n") + "\n" + half));
        assert_eq!(turn_images(&t.0).unwrap().latest, "t0");
        t.append(&(rest.to_string() + "\n"));
        assert_eq!(turn_images(&t.0).unwrap().latest, "t1");

        // Reading line by line finds what reading the whole file does.
        t.append(&(lines[6..].join("\n") + "\n"));
        let mut file = File::open(&t.0).unwrap();
        let len = file.metadata().unwrap().len();
        let whole = Reading::first(&mut file, len, len).unwrap();
        assert_eq!(turn_images(&t.0), whole.turns.latest());

        // A shorter file is another transcript, and so is one put in its
        // place, however long.
        std::fs::write(&t.0, lines[..3].join("\n") + "\n").unwrap();
        assert_eq!(turn_images(&t.0).unwrap().latest, "t0");
        let other = t.0.with_extension("new");
        std::fs::write(&other, lines[3..6].join("\n") + "\n" + &lines[..2].join("\n") + "\n").unwrap();
        std::fs::rename(&other, &t.0).unwrap();
        assert_eq!(turn_images(&t.0).unwrap().latest, "t1");
    }

    #[test]
    fn an_image_is_read_from_its_place_in_the_transcript() {
        let t = Transcript::new(&(fixture().join("\n") + "\n"));
        let found = turn_images(&t.0).unwrap();
        for image in &found.images {
            let src = kept_image(&t.0, image.at, &image.call, image.index).unwrap();
            assert!(src.starts_with("data:image/png;base64,iVBOR"), "{src}");
        }
        let image = &found.images[0];
        assert_eq!(kept_image(&t.0, image.at, "t1", image.index), None, "another call's line");
        assert_eq!(kept_image(&t.0, image.at, &image.call, 1), None, "no second image");
        assert_eq!(kept_image(&t.0, image.at + 1, &image.call, 0), None, "not where a line starts");
    }
}
