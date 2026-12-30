//! Finds the cells in the text of a delimited file.

use std::ops::Range;
use std::path::Path;

use super::{
    BindQuotesMode, DELIMITED_CANCEL_STRIDE, Offsets, StripQuotesMode, UTF8_BOM,
    collapse_unquoted_delimiters, csv_parse_error,
};
use crate::parallel::for_each_task;
use crate::session::{CancelToken, SessionError};

/// How the text is cut into cells.
#[derive(Debug, Clone, Copy)]
pub(super) struct CellRules {
    pub(super) delim: u8,
    pub(super) collapse_delim: bool,
    pub(super) bind_quotes: BindQuotesMode,
    pub(super) strip_quotes: StripQuotesMode,
}

/// Where the cells of some lines are in their text. `bindquotes(strict)` has records instead of
/// lines, and among them no blank ones.
#[derive(Debug, Default)]
pub(super) struct BlockCells {
    /// For a line with n cells n + 1 places: where its first cell starts, and for each cell one past
    /// its end. The delimiter or the line end is there, and the next cell of the line starts there. A
    /// blank line has no places.
    places: Offsets,
    /// The number of places up to and including each line.
    line_ends: Offsets,
    /// The lines that are not blank.
    n_rows: usize,
    /// The cells of the longest line.
    max_width: usize,
}

impl BlockCells {
    pub(super) fn n_lines(&self) -> usize {
        self.line_ends.len()
    }

    /// Which places belong to a line.
    #[inline]
    pub(super) fn places(&self, line: usize) -> Range<usize> {
        self.line_ends.span(line)
    }

    /// Cell `col` of the line with these places, if the line is that long.
    #[inline]
    pub(super) fn cell(&self, places: Range<usize>, col: usize) -> Option<Range<usize>> {
        let place = places.start.saturating_add(col);
        (place.saturating_add(1) < places.end)
            .then(|| self.places.get(place)..self.places.get(place + 1) - 1)
    }

    /// The number of cells of a line.
    pub(super) fn width(&self, line: usize) -> usize {
        self.places(line).len().saturating_sub(1)
    }

    pub(super) fn max_width(&self) -> usize {
        self.max_width
    }

    /// How many of `lines` are not blank.
    pub(super) fn n_rows(&self, lines: Range<usize>) -> usize {
        if self.n_rows == self.n_lines() {
            return lines.len();
        }
        let rows = lines.filter(|&line| !self.places(line).is_empty());
        rows.count()
    }
}

/// Collects the cells of a block from its first to its last.
struct CellWriter {
    cells: BlockCells,
    /// The first place of the line being read.
    line_places: usize,
}

impl CellWriter {
    fn for_text(len: usize) -> Self {
        let cells = BlockCells {
            places: Offsets::with_capacity(len / 8 + 2),
            line_ends: Offsets::with_capacity(len / 64 + 1),
            ..BlockCells::default()
        };
        Self {
            cells,
            line_places: 0,
        }
    }

    /// The line being read has no cell yet.
    #[inline]
    fn line_is_empty(&self) -> bool {
        self.cells.places.len() == self.line_places
    }

    /// Adds a cell. Unless it is the first one of its line, it starts one past the end of the one
    /// before.
    #[inline]
    fn end_cell(&mut self, start: usize, end: usize) {
        if self.line_is_empty() {
            self.cells.places.push(start);
        }
        self.cells.places.push(end + 1);
    }

    #[inline]
    fn end_line(&mut self) {
        let places = self.cells.places.len();
        if places > self.line_places {
            self.cells.n_rows += 1;
            self.cells.max_width = self.cells.max_width.max(places - self.line_places - 1);
        }
        self.cells.line_ends.push(places);
        self.line_places = places;
    }

    fn finish(mut self) -> BlockCells {
        for offsets in [&mut self.cells.places, &mut self.cells.line_ends] {
            offsets.low.shrink_to_fit();
            offsets.high.shrink_to_fit();
        }
        self.cells
    }
}

/// Eight bytes that are all `b`.
const fn all_bytes(b: u8) -> u64 {
    u64::from_ne_bytes([b; 8])
}

/// The top bit of each byte of `word` that is equal to the byte `all` is made of.
#[inline]
const fn equal_bytes(word: u64, all: u64) -> u64 {
    const LOW_BITS: u64 = all_bytes(0x7f);
    let differs = word ^ all;
    !(((differs & LOW_BITS) + LOW_BITS) | differs | LOW_BITS)
}

/// The first of `wanted` in `text` from `from` on, else its length.
#[inline]
fn find_any<const N: usize>(text: &[u8], from: usize, wanted: [u8; N]) -> usize {
    let mut at = from;
    while let Some(word) = text.get(at..).and_then(<[u8]>::first_chunk::<8>) {
        let word = u64::from_le_bytes(*word);
        let marks = (wanted.iter()).fold(0, |marks, &b| marks | equal_bytes(word, all_bytes(b)));
        if marks != 0 {
            return at + marks.trailing_zeros() as usize / 8;
        }
        at += 8;
    }
    let rest = text.get(at..).unwrap_or_default();
    (rest.iter().position(|b| wanted.contains(b))).map_or(text.len(), |i| at + i)
}

/// Where the line goes on behind the line end at `end`, which is `\r\n`, `\n` or `\r`.
#[inline]
fn after_line_end(text: &[u8], end: usize) -> usize {
    end + if text[end..].starts_with(b"\r\n") {
        2
    } else {
        1
    }
}

/// Whether quotes bind more than `max` lines of the text into one record.
///
/// Black-box Stata 19.5 `maxquotedrows()`: every quote opens or closes, also inside a cell. All
/// lines of a record count together, those of several cells too, and what `rowrange()` leaves out
/// counts as well.
pub(super) fn has_longer_record(text: &[u8], max: usize) -> bool {
    if max == usize::MAX {
        return false;
    }
    let mut lines = 1;
    let mut inside = false;
    let mut at = find_any(text, 0, [b'"']);
    while at < text.len() {
        if text[at] == b'"' {
            inside = !inside;
            at += 1;
        } else {
            at = after_line_end(text, at);
            lines = if inside { lines + 1 } else { 1 };
            if lines > max {
                return true;
            }
            if !inside {
                // No line end matters before the next quote.
                at = find_any(text, at, [b'"']);
                continue;
            }
        }
        at = find_any(text, at, [b'"', b'\n', b'\r']);
    }
    false
}

impl CellRules {
    /// Where to cut the text into blocks of about `block_bytes` whose cells are the same as in one
    /// piece: behind line ends, with `bindquotes(strict)` only behind those that end a record.
    pub(super) fn block_ends(&self, text: &[u8], block_bytes: usize, threads: usize) -> Vec<usize> {
        let mut ends = if self.bind_quotes == BindQuotesMode::Strict {
            self.strict_block_ends(text, block_bytes, threads)
        } else {
            let mut ends = Vec::with_capacity(text.len() / block_bytes + 1);
            let mut end = find_any(text, block_bytes, [b'\n', b'\r']);
            while end < text.len() {
                let next = after_line_end(text, end);
                ends.push(next);
                end = find_any(text, next + block_bytes, [b'\n', b'\r']);
            }
            ends
        };
        if ends.last().is_none_or(|&end| end < text.len()) {
            ends.push(text.len());
        }
        ends
    }

    /// A delimiter that also means something else: which comes first is left to the `csv` reader.
    fn is_odd_delimiter(&self) -> bool {
        matches!(self.delim, b'"' | b'\n' | b'\r')
    }

    fn strict_block_ends(&self, text: &[u8], block_bytes: usize, threads: usize) -> Vec<usize> {
        if text.len() <= block_bytes || self.is_odd_delimiter() {
            return Vec::new();
        }
        // Whether a place is inside quotes follows from the number of quotes before it.
        let mut quotes = vec![0; text.len().div_ceil(block_bytes)];
        for_each_task(
            threads,
            text.chunks(block_bytes).zip(&mut quotes).collect(),
            |(text, n)| *n = text.iter().filter(|&&b| b == b'"').count(),
        );
        let mut ends = vec![None; quotes.len()];
        let mut quotes_before = 0;
        let tasks = (ends.iter_mut().zip(quotes).enumerate())
            .map(|(i, (end, n))| {
                let inside = quotes_before % 2 == 1;
                quotes_before += n;
                (i * block_bytes, inside, end)
            })
            .skip(1);
        for_each_task(threads, tasks.collect(), |(start, mut inside, end)| {
            let stop = text.len().min(start + block_bytes);
            for i in start..stop {
                match text[i] {
                    b'"' => inside = !inside,
                    b'\n' | b'\r' if !inside && after_line_end(text, i) == i + 1 => {
                        // The `csv` reader drops a byte order mark at the start of its text.
                        if !text[i + 1..].starts_with(UTF8_BOM) {
                            *end = Some(i + 1);
                            return;
                        }
                    }
                    _ => {}
                }
            }
        });
        let ends: Vec<usize> = ends.into_iter().flatten().collect();
        if self.strip_quotes == StripQuotesMode::No {
            return ends;
        }
        // The `csv` reader binds only a quote at the start of a cell. Where other quotes led to a
        // place inside a cell, the file is read in one piece.
        let mut closed = vec![true; ends.len()];
        let starts = std::iter::once(0).chain(ends.iter().copied());
        let blocks = starts.zip(&ends).map(|(start, &end)| &text[start..end]);
        for_each_task(
            threads,
            blocks.zip(&mut closed).collect(),
            |(block, closed)| *closed = self.quotes_are_closed(block),
        );
        if closed.contains(&false) {
            return Vec::new();
        }
        ends
    }

    /// Whether the `csv` reader is outside quotes at the end of `text`.
    fn quotes_are_closed(&self, text: &[u8]) -> bool {
        let text = text.strip_prefix(UTF8_BOM).unwrap_or(text);
        let mut at = 0;
        let mut cell_starts = true;
        while at < text.len() {
            if cell_starts && text[at] == b'"' {
                // To the quote that no other quote follows.
                loop {
                    at = find_any(text, at + 1, [b'"']) + 1;
                    if at > text.len() {
                        return false;
                    }
                    if text.get(at) != Some(&b'"') {
                        break;
                    }
                }
                cell_starts = false;
            } else {
                at = find_any(text, at, [self.delim, b'\n', b'\r']) + 1;
                cell_starts = true;
            }
        }
        true
    }

    /// Finds the cells of a block, whose text is changed where a cell loses quotes.
    pub(super) fn find_cells(
        &self,
        text: &mut [u8],
        resolved: &Path,
        cancel: &CancelToken,
    ) -> Result<BlockCells, SessionError> {
        cancel.check()?;
        let mut cells = CellWriter::for_text(text.len());
        if self.bind_quotes != BindQuotesMode::Strict {
            if self.collapse_delim {
                self.collapsed_lines(text, &mut cells, cancel)?;
            } else {
                self.lines(text, false, &mut cells);
            }
        } else if self.strip_quotes == StripQuotesMode::No {
            self.records_with_quotes(text, &mut cells, cancel)?;
        } else if text.contains(&b'"') || text.starts_with(UTF8_BOM) || self.is_odd_delimiter() {
            self.csv_records(text, &mut cells, resolved, cancel)?;
        } else {
            self.lines(text, true, &mut cells);
        }
        Ok(cells.finish())
    }

    /// Physical lines, which end at `\r\n`, `\n` or `\r` even inside quotes. Blank ones are kept as
    /// lines without cells unless `skip_blank`.
    fn lines(&self, text: &mut [u8], skip_blank: bool, cells: &mut CellWriter) {
        let [delims, quotes, newlines, returns] = [self.delim, b'"', b'\n', b'\r'].map(all_bytes);
        let mut line_start = 0;
        let mut cell_start = 0;
        let mut at = 0;
        'words: while at < text.len() {
            let word = if let Some(word) = text[at..].first_chunk::<8>() {
                *word
            } else {
                // Behind the end of the text come copies of its last byte, which are not looked at.
                std::array::from_fn(|i| text[(at + i).min(text.len() - 1)])
            };
            let word = u64::from_le_bytes(word);
            let mut marks = equal_bytes(word, delims)
                | equal_bytes(word, quotes)
                | equal_bytes(word, newlines)
                | equal_bytes(word, returns);
            while marks != 0 {
                let i = at + marks.trailing_zeros() as usize / 8;
                marks &= marks - 1;
                if i < line_start {
                    // The `\n` of `\r\n`.
                    continue;
                }
                if i >= text.len() {
                    break;
                }
                match text[i] {
                    b'"' => {
                        let end = find_any(text, i, [b'\n', b'\r']);
                        self.quoted_cells(text, cell_start..end, cells);
                        cells.end_line();
                        if end == text.len() {
                            return;
                        }
                        line_start = after_line_end(text, end);
                        cell_start = line_start;
                        at = line_start;
                        continue 'words;
                    }
                    b'\n' | b'\r' => {
                        if i > line_start {
                            cells.end_cell(cell_start, i);
                        }
                        if i > line_start || !skip_blank {
                            cells.end_line();
                        }
                        line_start = after_line_end(text, i);
                        cell_start = line_start;
                    }
                    _ => {
                        cells.end_cell(cell_start, i);
                        cell_start = i + 1;
                    }
                }
            }
            at += 8;
        }
        if line_start < text.len() {
            cells.end_cell(cell_start, text.len());
            cells.end_line();
        }
    }

    /// Physical lines whose runs of delimiters count as one.
    fn collapsed_lines(
        &self,
        text: &mut [u8],
        cells: &mut CellWriter,
        cancel: &CancelToken,
    ) -> Result<(), SessionError> {
        let mut at = 0;
        while at < text.len() {
            if (cells.cells.n_lines()).is_multiple_of(DELIMITED_CANCEL_STRIDE) {
                cancel.check()?;
            }
            let end = find_any(text, at, [b'\n', b'\r']);
            if at < end {
                let len = collapse_unquoted_delimiters(&mut text[at..end], self.delim);
                self.quoted_cells(text, at..at + len, cells);
            }
            cells.end_line();
            if end == text.len() {
                break;
            }
            at = after_line_end(text, end);
        }
        Ok(())
    }

    /// The cells of the rest of a line, `line`, which starts where a cell starts.
    ///
    /// Black-box Stata 19.5 `bindquotes(loose|nobind)` x `stripquotes(default|yes|no)`:
    /// - `stripquotes(no)`: preserve every quote verbatim.
    /// - `stripquotes(yes)`: strip every `"` byte from every field after splitting.
    /// - `stripquotes(default)` + `bindquotes(loose)`: any `"` toggles `in_quotes`; while
    ///   `in_quotes`, `""` collapses to a single `"`; at field end, if the field opened with `"`,
    ///   strip that opening `"` and (if the final byte was a closing quote transition, not an
    ///   escaped `""` at EOL) strip the closing `"`.
    /// - `stripquotes(default)` + `bindquotes(nobind)`: collapse runs of consecutive `"` to `"`.
    fn quoted_cells(&self, text: &mut [u8], line: Range<usize>, cells: &mut CellWriter) {
        let (delim, strip) = (self.delim, self.strip_quotes);
        let bind = self.bind_quotes == BindQuotesMode::Loose;
        // Cells are written behind each other from `start` on. A cell never needs more bytes than it
        // was read from, so writing cannot overtake reading.
        let mut start = line.start;
        let mut i = line.start;
        loop {
            let mut end = start;
            let opened = text[i..line.end].first() == Some(&b'"');
            let next = if opened && bind && delim != b'"' && strip != StripQuotesMode::No {
                // Most quotes only enclose a cell.
                let close = i + 1 + find_any(&text[i + 1..line.end], 0, [b'"']);
                let encloses =
                    close < line.end && (close + 1 == line.end || text[close + 1] == delim);
                encloses.then_some((i + 1..close, close + 1))
            } else {
                let next = i + find_any(&text[i..line.end], 0, [delim, b'"']);
                let is_plain = next == line.end || text[next] != b'"';
                is_plain.then_some((i..next, next))
            };
            if let Some((content, next)) = next {
                end += content.len();
                if content.start != start {
                    text.copy_within(content, start);
                }
                i = next;
            } else {
                let mut put = |text: &mut [u8], b: u8| {
                    text[end] = b;
                    end += 1;
                };
                let mut in_quotes = false;
                let mut closed_quote_at_end = false;
                while i < line.end {
                    let b = text[i];
                    let was_closed = std::mem::take(&mut closed_quote_at_end);
                    if in_quotes && b == b'"' {
                        if i + 1 < line.end && text[i + 1] == b'"' {
                            if strip != StripQuotesMode::Yes {
                                put(text, b'"');
                            }
                            if strip == StripQuotesMode::No {
                                put(text, b'"');
                            }
                            i += 2;
                            continue;
                        }
                        in_quotes = false;
                        closed_quote_at_end = true;
                    } else if !in_quotes && bind && b == b'"' {
                        in_quotes = true;
                    } else if !in_quotes && b == delim {
                        closed_quote_at_end = was_closed;
                        break;
                    }
                    put(text, b);
                    i += 1;
                }
                match strip {
                    StripQuotesMode::Default if bind => {
                        if text[start..end].starts_with(b"\"") {
                            text.copy_within(start + 1..end, start);
                            end -= 1;
                            if closed_quote_at_end && end > start {
                                end -= 1;
                            }
                        }
                    }
                    StripQuotesMode::Yes | StripQuotesMode::Default => {
                        let written = std::mem::replace(&mut end, start);
                        let mut after_quote = false;
                        for i in start..written {
                            let b = text[i];
                            let is_quote = b == b'"';
                            if !is_quote || (strip == StripQuotesMode::Default && !after_quote) {
                                text[end] = b;
                                end += 1;
                            }
                            after_quote = is_quote;
                        }
                    }
                    StripQuotesMode::No => {}
                }
            }
            cells.end_cell(start, end);
            if i >= line.end {
                return;
            }
            // Behind the delimiter.
            i += 1;
            start = end + 1;
        }
    }

    /// Multi-line `bindquotes(strict)` records.
    fn csv_records(
        &self,
        text: &mut [u8],
        cells: &mut CellWriter,
        resolved: &Path,
        cancel: &CancelToken,
    ) -> Result<(), SessionError> {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .delimiter(self.delim)
            .flexible(true)
            .from_reader(&*text);
        // The reader borrows its text, so the cells go to another buffer first.
        let mut out = Vec::with_capacity(text.len() + 1);
        let mut record = csv::ByteRecord::new();
        while reader
            .read_byte_record(&mut record)
            .map_err(|e| csv_parse_error(resolved, &e))?
        {
            if (cells.cells.n_lines()).is_multiple_of(DELIMITED_CANCEL_STRIDE) {
                cancel.check()?;
            }
            for field in &record {
                let start = out.len();
                // `\r\n` inside a cell becomes `\r`.
                let mut prev = 0u8;
                for &b in field {
                    let dropped = (b == b'\n' && prev == b'\r')
                        || (b == b'"' && self.strip_quotes == StripQuotesMode::Yes);
                    if !dropped {
                        out.push(b);
                    }
                    prev = b;
                }
                cells.end_cell(start, out.len());
                out.push(b'\n');
            }
            cells.end_line();
        }
        // Behind the last cell of the file there need not be a line end.
        let len = out.len().min(text.len());
        text[..len].copy_from_slice(&out[..len]);
        Ok(())
    }

    /// Multi-line `bindquotes(strict) stripquotes(no)` records: quotes bind across line ends, and
    /// every quote character stays (black-box Stata 19.5).
    fn records_with_quotes(
        &self,
        text: &mut [u8],
        cells: &mut CellWriter,
        cancel: &CancelToken,
    ) -> Result<(), SessionError> {
        let mut in_quotes = false;
        // The cell being written is `start..end`.
        let (mut start, mut end, mut i) = (0, 0, 0);
        while i < text.len() {
            let b = text[i];
            let is_line_end = b == b'\n' || b == b'\r';
            if !in_quotes && b != b'"' && (b == self.delim || is_line_end) {
                let ends_line = b != self.delim;
                if !ends_line || end > start || !cells.line_is_empty() {
                    cells.end_cell(start, end);
                    start = end + 1;
                    end = start;
                }
                if ends_line {
                    if !cells.line_is_empty() {
                        cells.end_line();
                        if (cells.cells.n_lines()).is_multiple_of(DELIMITED_CANCEL_STRIDE) {
                            cancel.check()?;
                        }
                    }
                    i = after_line_end(text, i);
                } else {
                    i += 1;
                }
                continue;
            }
            // Two quotes inside quotes stand for one, and leave the state as it is.
            in_quotes ^= b == b'"';
            text[end] = b;
            end += 1;
            // `\r\n` inside a cell becomes `\r`.
            i = if b == b'\r' {
                after_line_end(text, i)
            } else {
                i + 1
            };
        }
        if end > start || !cells.line_is_empty() {
            cells.end_cell(start, end);
            cells.end_line();
        }
        Ok(())
    }
}
