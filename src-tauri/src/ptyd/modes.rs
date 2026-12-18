//! A wrapped byte ring may have lost the one-time mode switches that tell
//! xterm where to send input. Track only the evicted prefix. Replaying the
//! retained bytes then applies subsequent changes in their original order.
#[derive(Default, Clone)]
pub(super) struct Modes {
    state: State,
    params: Vec<u8>,
    active: [u16; 6],
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Text,
    Escape,
    Csi,
    String(bool),
    StringEscape(bool),
}

impl Modes {
    fn set(&mut self, mode: u16, enabled: bool) {
        let slot = match mode {
            47 | 1047 | 1049 => 0,
            9 | 1000 | 1002 | 1003 => 1,
            1006 | 1016 => 2,
            1004 => 3,
            2004 => 4,
            1 => 5,
            _ => return,
        };
        self.active[slot] = if enabled { mode } else { 0 };
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) {
        use State::*;
        for &b in bytes {
            self.state = match (self.state, b) {
                (_, 0x18 | 0x1a) | (String(true), 7) | (StringEscape(_), b'\\') => Text,
                (String(osc) | StringEscape(osc), 0x1b) => StringEscape(osc),
                (String(osc) | StringEscape(osc), _) => String(osc),
                (_, 0x1b) => Escape,
                (Escape, b']' | b'P' | b'_' | b'^' | b'X') => String(b == b']'),
                (Escape, b'[') => {
                    self.params.clear();
                    Csi
                }
                (Escape, b'c') => {
                    self.active.fill(0);
                    Text
                }
                (Csi, b'h' | b'l') if self.params.first() == Some(&b'?') => {
                    let params = std::mem::take(&mut self.params);
                    for field in params[1..].split(|&v| v == b';') {
                        if let Some(mode) =
                            std::str::from_utf8(field).ok().and_then(|s| s.parse().ok())
                        {
                            self.set(mode, b == b'h');
                        }
                    }
                    Text
                }
                (Csi, 0x20..=0x3f) if self.params.len() < 128 => {
                    self.params.push(b);
                    Csi
                }
                _ => Text,
            };
        }
    }

    pub(super) fn replay(mut self, bytes: &[u8]) -> Vec<u8> {
        // Keep the old line boundary when possible. Never begin inside a
        // control string, including when a whole redraw has no newlines.
        let mut pos = bytes.iter().position(|&b| b == b'\n').map_or(0, |n| n + 1);
        self.feed(&bytes[..pos]);
        while pos < bytes.len() && !matches!(self.state, State::Text) {
            self.feed(&bytes[pos..pos + 1]);
            pos += 1;
        }
        let mut out = Vec::with_capacity(bytes.len() - pos + 64);
        for mode in self.active.into_iter().filter(|&n| n != 0) {
            out.extend_from_slice(format!("\x1b[?{mode}h").as_bytes());
        }
        out.extend_from_slice(&bytes[pos..]);
        out
    }
}
