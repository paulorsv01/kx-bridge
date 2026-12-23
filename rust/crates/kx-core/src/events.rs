//! Event log cursors and retention constants (api/events.md §3).

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// Rule 8: entries older than this are pruned.
pub const RETENTION_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Rule 8: at most this many entries are kept.
pub const RETENTION_MAX_ENTRIES: u64 = 20_000;
/// Rule 4: a page scans at most this many times `limit` entries.
pub const SCAN_BUDGET_FACTOR: usize = 10;

/// A decoded cursor: the last log position the server scanned.
///
/// Rule 1: on the wire it is `base64url("v1:<epoch>:<seq>")` without padding,
/// opaque to clients (`api/fixtures/v2/events-page.*.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub epoch: String,
    pub seq: u64,
}

impl Cursor {
    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("v1:{}:{}", self.epoch, self.seq))
    }

    /// `None` for anything that is not a cursor this server wrote (rule 7).
    pub fn decode(raw: &str) -> Option<Self> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let rest = text.strip_prefix("v1:")?;
        let (epoch, seq) = rest.rsplit_once(':')?;
        if epoch.is_empty() || !epoch.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        if seq.is_empty() || !seq.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self { epoch: epoch.to_owned(), seq: seq.parse().ok()? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Catches a cursor encoding that drifts from the contract examples.
    #[test]
    fn cursor_matches_contract_fixture_encoding() {
        let cursor = Cursor { epoch: "k7f3q9".into(), seq: 95 };
        assert_eq!(cursor.encode(), "djE6azdmM3E5Ojk1");
        assert_eq!(Cursor::decode("djE6azdmM3E5OjEy"), Some(Cursor { epoch: "k7f3q9".into(), seq: 12 }));
    }

    /// Scope item 47: malformed cursors are rejected, never guessed.
    #[test]
    fn malformed_cursors_do_not_decode() {
        for raw in ["", "!!!", "djE6", &URL_SAFE_NO_PAD.encode("v2:abc:1"), &URL_SAFE_NO_PAD.encode("v1:abc:x")] {
            assert_eq!(Cursor::decode(raw), None, "{raw}");
        }
    }
}
