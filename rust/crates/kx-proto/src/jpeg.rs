//! Splits a byte stream of concatenated JPEGs into frames (scope item 67).

use bytes::{Bytes, BytesMut};

const SOI: [u8; 2] = [0xFF, 0xD8];
const EOI: [u8; 2] = [0xFF, 0xD9];
/// A frame larger than this is a broken stream, not a picture.
const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct JpegFramer {
    buffer: BytesMut,
    /// Bytes already searched for the end marker.
    scanned: usize,
}

impl JpegFramer {
    pub fn push(&mut self, chunk: &[u8]) {
        self.buffer.extend_from_slice(chunk);
    }

    /// The next complete frame, markers included.
    pub fn next_frame(&mut self) -> Option<Bytes> {
        if !self.buffer.starts_with(&SOI) {
            match find(&self.buffer, SOI) {
                Some(start) => drop(self.buffer.split_to(start)),
                None => {
                    // Keep a trailing FF: the marker may be split across reads.
                    let keep = usize::from(self.buffer.last() == Some(&SOI[0]));
                    let _ = self.buffer.split_to(self.buffer.len() - keep);
                    self.scanned = 0;
                    return None;
                }
            }
            self.scanned = 0;
        }
        let from = self.scanned.max(SOI.len());
        match self.buffer.get(from..).and_then(|rest| find(rest, EOI)) {
            Some(end) => {
                self.scanned = 0;
                Some(self.buffer.split_to(from + end + EOI.len()).freeze())
            }
            None => {
                if self.buffer.len() > MAX_FRAME {
                    self.buffer.clear();
                }
                self.scanned = self.buffer.len().saturating_sub(1);
                None
            }
        }
    }
}

fn find(haystack: &[u8], marker: [u8; 2]) -> Option<usize> {
    haystack.windows(2).position(|w| w == marker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(chunks: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut framer = JpegFramer::default();
        let mut out = Vec::new();
        for chunk in chunks {
            framer.push(chunk);
            while let Some(frame) = framer.next_frame() {
                out.push(frame.to_vec());
            }
        }
        out
    }

    /// Scope item 67: split markers, garbage and several frames per read.
    #[test]
    fn frames_survive_any_read_boundary() {
        let a = vec![0xFF, 0xD8, 1, 2, 0xFF, 0x00, 3, 0xFF, 0xD9];
        let b = vec![0xFF, 0xD8, 9, 0xFF, 0xD9];
        let stream = [&[7, 7, 0xFF][..], &a, &[5], &b].concat();
        let expected = vec![a, b];
        assert_eq!(frames(&[&stream]), expected, "one read");
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(frames(&bytes), expected, "one byte per read");
        for cut in 1..stream.len() {
            assert_eq!(frames(&[&stream[..cut], &stream[cut..]]), expected, "cut at {cut}");
        }
    }

    #[test]
    fn an_incomplete_frame_is_not_delivered() {
        assert!(frames(&[&[0xFF, 0xD8, 1, 2, 3]]).is_empty());
    }
}
