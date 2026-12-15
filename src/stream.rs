//! Append-only Markdown parsing.

use crate::block::{BlockParser, StreamState};
use crate::{Document, Options};

/// Incrementally parses the UTF-8 text of a streaming Markdown document.
///
/// Call [`push`](Self::push) with decoded text chunks, and call
/// [`preview`](Self::preview) when the output needs to be refreshed. Chunk
/// boundaries have no effect on how the accumulated Markdown is interpreted.
#[derive(Default)]
pub struct StreamParser {
    options: Options,
    source: String,
    state: StreamState,
    stable_end: usize,
    lf_end: usize,
}

impl StreamParser {
    /// Creates an empty stream with the given parsing options.
    pub fn new(options: Options) -> Self {
        Self {
            options,
            ..Self::default()
        }
    }

    /// Appends a text chunk. A chunk may end anywhere within a Markdown construct.
    pub fn push(&mut self, chunk: &str) {
        let old_len = self.source.len();
        if chunk.as_bytes().contains(&0) {
            self.source.push_str(&chunk.replace('\0', "\u{FFFD}"));
        } else {
            self.source.push_str(chunk);
        }

        let bytes = self.source.as_bytes();
        if let Some(lf) = bytes[old_len..].iter().rposition(|&b| b == b'\n') {
            self.lf_end = old_len + lf + 1;
        }
        // CR may be split from its LF by a chunk boundary.
        let start = old_len - usize::from(old_len > 0 && bytes[old_len - 1] == b'\r');
        let end = bytes.len() - usize::from(bytes.last() == Some(&b'\r'));
        if let Some(line_end) = bytes[start..end]
            .iter()
            .rposition(|&b| matches!(b, b'\r' | b'\n'))
        {
            self.stable_end = start + line_end + 1;
        }
    }

    /// Returns a provisional AST, closing unfinished Markdown for display.
    ///
    /// Later chunks may change earlier output, for example by defining a link
    /// reference. Render each snapshot as a replacement for the previous one.
    ///
    /// A preview costs about as much as parsing the text received so far.
    /// Call it at a fixed pace (once per frame, or every 50 to 100 ms) rather
    /// than after every chunk, so that a long stream stays linear.
    pub fn preview(&mut self) -> Document<'_> {
        BlockParser::new_stream(&self.source, &self.options).stream_preview(
            &mut self.state,
            self.stable_end,
            self.lf_end,
        )
    }

    /// Finishes the stream with the same AST as [`parse_with`](crate::parse_with)
    /// on the concatenated chunks.
    pub fn finish(self) -> Document<'static> {
        BlockParser::new_stream(&self.source, &self.options)
            .stream_finish(self.state)
            .into_owned()
    }
}
