//! Pure editor model for the JSON editor: tokenisation, folding, cursor motion,
//! selection, undo/redo and the single-line filter field.
//!
//! Nothing here depends on CPUI, so every rule is covered by ordinary unit tests
//! and the drawing/input layer can stay a thin adapter.

use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Syntax tokens
// ---------------------------------------------------------------------------

/// The five colours the old GPUI editor used for JSON, plus the default ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// Object keys (strings followed by a colon).
    Key,
    /// String values (and strings that are not followed by a colon).
    String,
    /// Numbers, including negative values and exponents.
    Number,
    /// `true`, `false` and `null`.
    Keyword,
    /// `{ } [ ] , :`.
    Punct,
    /// Whitespace, invalid characters and everything else.
    Plain,
}

/// A half-open byte range inside one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenSpan {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

#[derive(Clone, Debug)]
pub struct LineInfo {
    /// Byte offset of the line in the whole document.
    pub start: usize,
    /// Line text without the trailing newline.
    pub text: String,
    /// Token spans covering `text` exactly. Quoted tokens stay separate.
    pub tokens: Vec<TokenSpan>,
}

impl LineInfo {
    /// Document byte offsets for a JSON scalar or key, excluding surrounding quotes.
    pub fn double_click_range_at(&self, byte: usize) -> Option<(usize, usize)> {
        let token = self
            .tokens
            .iter()
            .find(|t| (t.start..t.end).contains(&byte))?;
        match token.kind {
            TokenKind::Number | TokenKind::Keyword => {
                return Some((self.start + token.start, self.start + token.end));
            }
            TokenKind::Punct | TokenKind::Plain => return None,
            TokenKind::Key | TokenKind::String => {}
        }
        // An unfinished string can end in an escaped quote while being edited.
        let inner = self.text[token.start + 1..token.end].strip_suffix('"')?;
        if inner.bytes().rev().take_while(|&b| b == b'\\').count() % 2 != 0 {
            return None;
        }
        Some((self.start + token.start + 1, self.start + token.end - 1))
    }
}

/// Tokenise one line using the rules of the old GPUI `tokenize_line`:
/// a string belongs to `Key` when the next non-whitespace byte is `:`,
/// numbers accept `-`, `.`, `e`, `E`, `+`, and only the three JSON literals
/// count as keywords.
pub fn tokenize_line(line: &str) -> Vec<TokenSpan> {
    let bytes = line.as_bytes();
    let mut tokens: Vec<TokenSpan> = Vec::new();
    let push = |start: usize, end: usize, kind: TokenKind, tokens: &mut Vec<TokenSpan>| {
        if start == end {
            return;
        }
        if let Some(last) = tokens.last_mut()
            && last.end == start
            && last.kind == kind
        {
            last.end = end;
            return;
        }
        tokens.push(TokenSpan { start, end, kind });
    };

    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' => {
                        i += 1;
                        if i < bytes.len() {
                            let ch = line[i..].chars().next().unwrap_or('\\');
                            i += ch.len_utf8();
                        }
                    }
                    b'"' => {
                        i += 1;
                        break;
                    }
                    _ => {
                        let ch = line[i..].chars().next().unwrap_or(' ');
                        i += ch.len_utf8();
                    }
                }
            }
            let mut look = i;
            while look < bytes.len() && (bytes[look] as char).is_whitespace() {
                look += 1;
            }
            let kind = if look < bytes.len() && bytes[look] == b':' {
                TokenKind::Key
            } else {
                TokenKind::String
            };
            tokens.push(TokenSpan {
                start,
                end: i,
                kind,
            });
        } else if byte.is_ascii_digit()
            || (byte == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || matches!(bytes[i], b'.' | b'e' | b'E' | b'+' | b'-'))
            {
                i += 1;
            }
            push(start, i, TokenKind::Number, &mut tokens);
        } else if byte.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let kind = if matches!(&line[start..i], "true" | "false" | "null") {
                TokenKind::Keyword
            } else {
                TokenKind::Plain
            };
            push(start, i, kind, &mut tokens);
        } else if matches!(byte, b'{' | b'}' | b'[' | b']' | b',' | b':') {
            push(i, i + 1, TokenKind::Punct, &mut tokens);
            i += 1;
        } else {
            let ch = line[i..].chars().next().unwrap_or(' ');
            let end = i + ch.len_utf8();
            push(i, end, TokenKind::Plain, &mut tokens);
            i = end;
        }
    }
    tokens
}

/// Split `text` on `\n` and tokenise each line. The returned starts let a
/// byte cursor be mapped back to `(line, byte_in_line)`.
pub fn build_lines(text: &str) -> Vec<LineInfo> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for segment in text.split('\n') {
        lines.push(LineInfo {
            start,
            text: segment.to_string(),
            tokens: tokenize_line(segment),
        });
        start += segment.len() + 1;
    }
    if lines.is_empty() {
        lines.push(LineInfo {
            start: 0,
            text: String::new(),
            tokens: Vec::new(),
        });
    }
    lines
}

// ---------------------------------------------------------------------------
// Offsets, lines and folding
// ---------------------------------------------------------------------------

/// Clamp `offset` into `text` and step back to a UTF-8 character boundary.
pub fn clamp_to_char_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Byte offset of the character before `offset` (0 at the start).
pub fn prev_char_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    text[..offset]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

/// Byte offset after the character at `offset` (`text.len()` at the end).
pub fn next_char_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    if offset >= text.len() {
        return text.len();
    }
    offset
        + text[offset..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(0)
}

/// Number of characters (not bytes) before `byte`.
pub fn char_index_from_byte(text: &str, byte: usize) -> usize {
    let byte = clamp_to_char_boundary(text, byte);
    text[..byte].chars().count()
}

/// Byte offset of the `char_index`-th character, clamped to the line end.
pub fn byte_from_char_index(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// Map a byte cursor to `(line index, byte offset inside the line)`.
pub fn locate_line(lines: &[LineInfo], cursor: usize) -> (usize, usize) {
    let mut line_idx = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if line.start <= cursor {
            line_idx = index;
        } else {
            break;
        }
    }
    let line = &lines[line_idx];
    let col = clamp_to_char_boundary(&line.text, cursor.saturating_sub(line.start));
    (line_idx, col)
}

/// For every line, the last line of the bracket block it opens.
///
/// Mirrors the old GPUI `compute_folds`: only `{` / `[` outside strings count,
/// and a fold exists only when the matching closer is on a later line. Nested
/// blocks on one line keep the furthest end, as the old implementation did.
pub fn compute_folds(text: &str) -> Vec<Option<usize>> {
    let line_count = text.split('\n').count().max(1);
    let mut folds: Vec<Option<usize>> = vec![None; line_count];
    let mut stack: Vec<(usize, char)> = Vec::new();
    let mut line = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            } else if ch == '\n' {
                line += 1;
            }
            continue;
        }
        match ch {
            '\n' => line += 1,
            '"' => in_string = true,
            '{' | '[' => stack.push((line, ch)),
            '}' | ']' => {
                let expected = if ch == '}' { '{' } else { '[' };
                if let Some((open_line, open_ch)) = stack.pop() {
                    if open_ch == expected && line > open_line {
                        let slot = &mut folds[open_line];
                        if slot.is_none_or(|end| end < line) {
                            *slot = Some(line);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    folds
}

/// Expand the compact list of visible source lines given the folds and the
/// set of collapsed opening lines.
pub fn visible_rows(
    line_count: usize,
    folds: &[Option<usize>],
    collapsed: &HashSet<usize>,
) -> Vec<usize> {
    let mut rows = Vec::with_capacity(line_count);
    let mut line = 0usize;
    while line < line_count {
        rows.push(line);
        if collapsed.contains(&line)
            && let Some(Some(end)) = folds.get(line)
            && *end > line
        {
            line = *end + 1;
            continue;
        }
        line += 1;
    }
    rows
}

// ---------------------------------------------------------------------------
// Selection and hit-testing helpers
// ---------------------------------------------------------------------------

/// `(start, end)` of the selection, ordered by document position.
pub fn selection_range(cursor: usize, anchor: Option<usize>) -> Option<(usize, usize)> {
    let anchor = anchor?;
    if anchor == cursor {
        return None;
    }
    Some(if anchor < cursor {
        (anchor, cursor)
    } else {
        (cursor, anchor)
    })
}

/// The part of `line` touched by the selection `(start, end)`.
///
/// Returns `(local_start_byte, local_end_byte, covers_newline)`. `covers_newline`
/// is true when the selection continues past the end of this line, so drawing
/// can extend the highlight by a few pixels for the newline (like the old UI).
pub fn line_selection_span(
    line: &LineInfo,
    selection: (usize, usize),
) -> Option<(usize, usize, bool)> {
    let (sel_start, sel_end) = selection;
    let line_start = line.start;
    let line_end = line.start + line.text.len();
    if !(sel_start < sel_end && sel_start <= line_end && sel_end >= line_start) {
        return None;
    }
    let local_start = clamp_to_char_boundary(&line.text, sel_start.saturating_sub(line_start));
    let local_end = clamp_to_char_boundary(&line.text, sel_end.saturating_sub(line_start));
    let covers_newline = sel_end > line_end;
    let touches_end = covers_newline && local_end == line.text.len();
    if local_start < local_end || touches_end {
        Some((local_start, local_end, covers_newline))
    } else {
        None
    }
}

/// x positions (relative to the code column) for every character boundary in
/// `text`, measured with the supplied shaping/metric function.
pub fn x_positions(text: &str, mut measure: impl FnMut(&str) -> f32) -> Vec<f32> {
    let mut xs = Vec::with_capacity(text.chars().count() + 1);
    xs.push(0.0);
    for (index, ch) in text.char_indices() {
        let end = index + ch.len_utf8();
        let mut width = measure(&text[..end]);
        if !width.is_finite() {
            width = 0.0;
        }
        xs.push(width);
    }
    xs
}

/// Character-boundary index closest to `x` in a monotone list of advances.
/// Clicks before the line go to 0 and clicks beyond it go to the line end.
pub fn nearest_boundary(advances: &[f32], x: f32) -> usize {
    if advances.len() <= 1 || !x.is_finite() || x <= 0.0 {
        return 0;
    }
    let last = advances.len() - 1;
    if x >= advances[last] {
        return last;
    }
    for i in 0..last {
        let mid = (advances[i] + advances[i + 1]) * 0.5;
        if x < mid {
            return i;
        }
    }
    last
}

fn visible_page_rows(page_rows: usize) -> usize {
    page_rows.max(1)
}

// ---------------------------------------------------------------------------
// Editable document with cursor, selection, folds and undo/redo
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    collapsed: HashSet<usize>,
    scroll: usize,
}

/// State and editing operations of the main JSON editor.
#[derive(Clone, Debug)]
pub struct Editor {
    pub text: String,
    pub lines: Vec<LineInfo>,
    pub folds: Vec<Option<usize>>,
    pub collapsed: HashSet<usize>,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub preferred_col: Option<usize>,
    pub scroll: usize,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
}

impl Editor {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let lines = build_lines(&text);
        let folds = compute_folds(&text);
        Self {
            text,
            lines,
            folds,
            collapsed: HashSet::new(),
            cursor: 0,
            anchor: None,
            preferred_col: None,
            scroll: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Programmatic load (initial content / query reload): discard undo
    /// history, folds, selection and scroll, and put the caret at `cursor`.
    pub fn reset(&mut self, text: String, cursor: usize) {
        self.text = text;
        self.cursor = clamp_to_char_boundary(&self.text, cursor);
        self.anchor = None;
        self.preferred_col = None;
        self.scroll = 0;
        self.collapsed.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.recompute();
    }

    fn recompute(&mut self) {
        self.lines = build_lines(&self.text);
        self.folds = compute_folds(&self.text);
        let folds = &self.folds;
        self.collapsed
            .retain(|&line| folds.get(line).and_then(|fold| *fold).is_some());
        self.cursor = clamp_to_char_boundary(&self.text, self.cursor);
        if let Some(anchor) = self.anchor {
            self.anchor = Some(clamp_to_char_boundary(&self.text, anchor));
        }
        let rows = visible_rows(self.lines.len(), &self.folds, &self.collapsed);
        self.scroll = self.scroll.min(rows.len().saturating_sub(1));
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
            collapsed: self.collapsed.clone(),
            scroll: self.scroll,
        }
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(self.snapshot());
        self.redo_stack.clear();
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.collapsed = snapshot.collapsed;
        self.scroll = snapshot.scroll;
        self.preferred_col = None;
        self.recompute();
        self.normalize_cursor_to_visible();
    }

    #[cfg(test)]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[cfg(test)]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.snapshot());
        self.restore(previous);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.snapshot());
        self.restore(next);
        true
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        selection_range(self.cursor, self.anchor)
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection()?;
        self.text.get(start..end)
    }

    /// Cut the selection, or one physical line without deleting folded children.
    pub fn cut(&mut self) -> Option<String> {
        if let Some(selected) = self.selected_text().map(str::to_owned) {
            self.backspace();
            return Some(selected);
        }
        if self.text.is_empty() {
            return None;
        }

        let (line, _) = locate_line(&self.lines, self.cursor);
        let start = self.lines[line].start;
        let next = self.lines.get(line + 1);
        let end = next.map_or(self.text.len(), |next| next.start);
        // The last line has no following separator. Remove the preceding LF
        // without prefixing it to the copied text. An empty line copies one LF.
        let remove_from = if next.is_none() {
            start.saturating_sub(1)
        } else {
            start
        };
        let copy_from = if start == end { remove_from } else { start };
        let content = self.text[copy_from..end].to_owned();

        self.push_undo();
        self.text.replace_range(remove_from..end, "");
        self.cursor = remove_from;
        self.anchor = None;
        self.preferred_col = None;
        self.collapsed = self
            .collapsed
            .iter()
            .filter(|&&row| row != line)
            .map(|&row| if row > line { row - 1 } else { row })
            .collect();
        self.finish_edit();
        Some(content)
    }

    pub fn rows(&self) -> Vec<usize> {
        visible_rows(self.lines.len(), &self.folds, &self.collapsed)
    }

    /// Find a collapsed block that hides the line containing `offset`.
    fn hidden_fold_at(&self, offset: usize) -> Option<(usize, usize)> {
        let (line, _) = locate_line(&self.lines, offset);
        for &start in &self.collapsed {
            if let Some(Some(end)) = self.folds.get(start)
                && line > start
                && line <= *end
            {
                return Some((start, *end));
            }
        }
        None
    }

    /// If the caret sits on a line hidden by a collapsed block (after folding
    /// or an edit), move it to the end of the nearest visible line before it.
    fn normalize_cursor_to_visible(&mut self) {
        let rows = self.rows();
        let (line, _) = locate_line(&self.lines, self.cursor);
        if rows.contains(&line) {
            return;
        }
        let target_line = rows
            .iter()
            .rev()
            .find(|&&idx| idx < line)
            .copied()
            .unwrap_or(0);
        let target = &self.lines[target_line];
        self.cursor = target.start + target.text.len();
        self.anchor = None;
        self.preferred_col = None;
    }

    /// Keep the caret's row inside the viewport, scrolling as little as possible.
    pub fn ensure_visible(&mut self, page_rows: usize) {
        let page_rows = visible_page_rows(page_rows);
        self.normalize_cursor_to_visible();
        let rows = self.rows();
        if rows.is_empty() {
            self.scroll = 0;
            return;
        }
        let (line, _) = locate_line(&self.lines, self.cursor);
        let row = rows
            .iter()
            .position(|&idx| idx == line)
            .or_else(|| rows.iter().rposition(|&idx| idx < line))
            .unwrap_or(0);
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + page_rows {
            self.scroll = row + 1 - page_rows;
        }
        self.scroll = self.scroll.min(rows.len().saturating_sub(page_rows.max(1)));
    }

    /// Wheel scrolling in whole rows. `total_rows` is the number of displayed
    /// rows (which differs in read-only filter previews).
    pub fn scroll_by(&mut self, delta_rows: i32, page_rows: usize, total_rows: usize) {
        let page_rows = visible_page_rows(page_rows);
        let max_scroll = total_rows.saturating_sub(page_rows);
        let next = self.scroll as i32 + delta_rows;
        self.scroll = next.clamp(0, max_scroll as i32) as usize;
    }

    pub fn clamp_scroll(&mut self, page_rows: usize, total_rows: usize) {
        let page_rows = visible_page_rows(page_rows);
        let max_scroll = total_rows.saturating_sub(page_rows);
        self.scroll = self.scroll.min(max_scroll);
    }

    /// Toggle one fold, returning `false` when the line cannot be folded.
    pub fn toggle_fold(&mut self, line_idx: usize) -> bool {
        if !matches!(self.folds.get(line_idx), Some(Some(_))) {
            return false;
        }
        if !self.collapsed.remove(&line_idx) {
            self.collapsed.insert(line_idx);
        }
        self.preferred_col = None;
        self.normalize_cursor_to_visible();
        true
    }

    pub fn collapse_all(&mut self) {
        for (line, fold) in self.folds.iter().enumerate() {
            if fold.is_some() {
                self.collapsed.insert(line);
            }
        }
        self.preferred_col = None;
        self.normalize_cursor_to_visible();
    }

    pub fn expand_all(&mut self) {
        self.collapsed.clear();
        self.preferred_col = None;
    }

    fn take_selection(&mut self) -> Option<(usize, usize)> {
        let range = self.selection()?;
        self.text.replace_range(range.0..range.1, "");
        self.cursor = range.0;
        self.anchor = None;
        self.preferred_col = None;
        Some(range)
    }

    fn finish_edit(&mut self) {
        self.recompute();
        self.normalize_cursor_to_visible();
    }

    /// Insert typed, pasted or IME-committed text at the caret, replacing any
    /// selection. Newlines are normalised to `\n`; no auto-indent is added
    /// (matching the old editor's plain newline on Enter).
    pub fn insert(&mut self, raw: &str) -> bool {
        let text = raw.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return false;
        }
        self.push_undo();
        self.take_selection();
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
        self.anchor = None;
        self.preferred_col = None;
        self.finish_edit();
        true
    }

    /// Remove the selection, or the character before the caret.
    pub fn backspace(&mut self) -> bool {
        if self.selection().is_some() {
            self.push_undo();
            self.take_selection();
            self.finish_edit();
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.push_undo();
        let previous = prev_char_boundary(&self.text, self.cursor);
        self.text.replace_range(previous..self.cursor, "");
        self.cursor = previous;
        self.preferred_col = None;
        self.finish_edit();
        true
    }

    /// Remove the selection, or the character after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if self.selection().is_some() {
            self.push_undo();
            self.take_selection();
            self.finish_edit();
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        self.push_undo();
        let next = next_char_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        self.preferred_col = None;
        self.finish_edit();
        true
    }

    fn move_horizontal(&mut self, forward: bool, shift: bool) {
        self.preferred_col = None;
        if !shift && let Some((start, end)) = self.selection() {
            self.cursor = if forward { end } else { start };
            self.anchor = None;
            return;
        }
        if shift {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        let mut target = if forward {
            next_char_boundary(&self.text, self.cursor)
        } else {
            prev_char_boundary(&self.text, self.cursor)
        };
        if target == self.cursor {
            return;
        }
        if let Some((open_line, end_line)) = self.hidden_fold_at(target) {
            target = if forward {
                if end_line + 1 < self.lines.len() {
                    self.lines[end_line + 1].start
                } else {
                    self.text.len()
                }
            } else {
                let line = &self.lines[open_line];
                line.start + line.text.len()
            };
        }
        self.cursor = target;
    }

    pub fn move_left(&mut self, shift: bool) {
        self.move_horizontal(false, shift);
    }

    pub fn move_right(&mut self, shift: bool) {
        self.move_horizontal(true, shift);
    }

    /// Move up/down among visible rows, keeping the preferred character column
    /// across shorter lines (the old `preferred_col` behaviour).
    pub fn move_vertical(&mut self, delta: i32, shift: bool, page_rows: usize) {
        let page_rows = visible_page_rows(page_rows);
        self.normalize_cursor_to_visible();
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let (line_idx, col_bytes) = locate_line(&self.lines, self.cursor);
        let col_bytes = col_bytes.min(self.lines[line_idx].text.len());
        let col_chars = self.lines[line_idx].text[..col_bytes].chars().count();
        let preferred = *self.preferred_col.get_or_insert(col_chars);
        let row = rows.iter().position(|&idx| idx == line_idx).unwrap_or(0);
        let target_row = (row as i32 + delta).clamp(0, rows.len() as i32 - 1) as usize;
        let target = rows[target_row];
        let target_line = &self.lines[target];
        let target_chars = target_line.text.chars().count();
        let col = preferred.min(target_chars);
        let byte_in_line = byte_from_char_index(&target_line.text, col);
        if shift {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = target_line.start + byte_in_line;
        self.ensure_visible(page_rows);
    }

    pub fn move_page(&mut self, pages: i32, shift: bool, page_rows: usize) {
        self.move_vertical(
            pages * visible_page_rows(page_rows) as i32,
            shift,
            page_rows,
        );
    }

    fn move_line_edge(&mut self, to_end: bool, shift: bool) {
        self.preferred_col = None;
        if shift {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        let (line_idx, _) = locate_line(&self.lines, self.cursor);
        let line = &self.lines[line_idx];
        self.cursor = if to_end {
            line.start + line.text.len()
        } else {
            line.start
        };
    }

    pub fn move_home(&mut self, shift: bool) {
        self.move_line_edge(false, shift);
    }

    pub fn move_end(&mut self, shift: bool) {
        self.move_line_edge(true, shift);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
        self.preferred_col = None;
    }

    /// Replace the whole document as a toolbar transform does. Goes through
    /// undo history, resets scroll/folds/selection and puts the caret at 0.
    pub fn replace_with(&mut self, text: String) -> bool {
        self.push_undo();
        self.text = text;
        self.cursor = 0;
        self.anchor = None;
        self.preferred_col = None;
        self.scroll = 0;
        self.collapsed.clear();
        self.recompute();
        true
    }
}

// ---------------------------------------------------------------------------
// Single-line JS filter field
// ---------------------------------------------------------------------------

/// State of the bordered, monospace filter input in the bottom bar.
#[derive(Clone, Debug, Default)]
pub struct FilterField {
    pub text: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
}

impl FilterField {
    pub fn selection(&self) -> Option<(usize, usize)> {
        selection_range(self.cursor, self.anchor)
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection()?;
        self.text.get(start..end)
    }

    fn set_cursor(&mut self, cursor: usize, shift: bool) {
        let cursor = clamp_to_char_boundary(&self.text, cursor);
        if shift {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = cursor;
    }

    /// Insert text; CR/LF are folded to a single space because the filter is
    /// a one-line field (the old UI did the same for typing and pasting).
    pub fn insert(&mut self, raw: &str) -> bool {
        let text = raw.replace(['\n', '\r'], " ");
        if text.is_empty() {
            return false;
        }
        if let Some((start, end)) = self.selection() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
        }
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
        self.anchor = None;
        true
    }

    pub fn backspace(&mut self) -> bool {
        if let Some((start, end)) = self.selection() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let previous = prev_char_boundary(&self.text, self.cursor);
        self.text.replace_range(previous..self.cursor, "");
        self.cursor = previous;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if let Some((start, end)) = self.selection() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        true
    }

    pub fn move_left(&mut self, shift: bool) {
        if !shift && let Some((start, _)) = self.selection() {
            self.set_cursor(start, false);
            return;
        }
        let target = prev_char_boundary(&self.text, self.cursor);
        if target != self.cursor {
            self.set_cursor(target, shift);
        }
    }

    pub fn move_right(&mut self, shift: bool) {
        if !shift && let Some((_, end)) = self.selection() {
            self.set_cursor(end, false);
            return;
        }
        let target = next_char_boundary(&self.text, self.cursor);
        if target != self.cursor {
            self.set_cursor(target, shift);
        }
    }

    pub fn move_home(&mut self, shift: bool) {
        self.set_cursor(0, shift);
    }

    pub fn move_end(&mut self, shift: bool) {
        self.set_cursor(self.text.len(), shift);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.text.is_empty();
        self.text.clear();
        self.cursor = 0;
        self.anchor = None;
        changed
    }

    /// Remove and return the selection, or the whole filter when nothing is
    /// selected (the old filter's Ctrl+X ignored the caret and took all).
    pub fn cut(&mut self) -> Option<String> {
        let cut = if let Some(text) = self.selected_text() {
            text.to_string()
        } else if self.text.is_empty() {
            return None;
        } else {
            self.text.clone()
        };
        if self.selection().is_some() {
            self.backspace();
        } else {
            self.clear();
        }
        Some(cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_at(line: &str, needle: &str) -> TokenKind {
        let start = line.find(needle).expect("needle in line");
        tokenize_line(line)
            .into_iter()
            .find(|token| token.start <= start && start < token.end)
            .map(|token| token.kind)
            .expect("token covers needle")
    }

    #[test]
    fn quoted_ranges_preserve_escapes_and_document_offsets() {
        let text = "{\n  \"中文\": \"a\\\"b c\", \"path\": \"C:\\\\\"\n}";
        let lines = build_lines(text);
        let line = &lines[1];
        for expected in ["中文", r#"a\"b c"#, r"C:\\"] {
            let pos = line.text.find(expected).unwrap();
            for byte in [pos - 1, pos, pos + expected.len()] {
                let (start, end) = line.double_click_range_at(byte).unwrap();
                assert_eq!(&text[start..end], expected);
            }
        }
        assert_eq!(
            line.double_click_range_at(line.text.find(':').unwrap()),
            None
        );
        assert_eq!(
            build_lines("\"\"")[0].double_click_range_at(0),
            Some((1, 1))
        );
        for unfinished in ["\"", "\"abc", "\"abc\\\""] {
            assert_eq!(build_lines(unfinished)[0].double_click_range_at(0), None);
        }
    }

    #[test]
    fn double_click_selects_whole_unquoted_values_without_delimiters() {
        let text = "{\n  \"数据\": [null, true, false, 0, 42, -12.5e+3, 6E-2]\n}";
        let lines = build_lines(text);
        let line = &lines[1];
        for value in ["null", "true", "false", "0", "42", "-12.5e+3", "6E-2"] {
            let start = line.text.find(value).unwrap();
            let end = start + value.len();
            for byte in start..end {
                let (a, b) = line.double_click_range_at(byte).unwrap();
                assert_eq!(&text[a..b], value);
            }
            assert_eq!(line.double_click_range_at(start - 1), None);
            assert_eq!(line.double_click_range_at(end), None);
        }
    }

    #[test]
    fn tokenizes_keys_strings_numbers_keywords_and_punctuation() {
        let line = r#"  "name": "kite", "version": "0.3.4", "native": true, "n": -12.5e+2, "z": null, "f": false,"#;
        assert_eq!(kind_at(line, r#""name""#), TokenKind::Key);
        assert_eq!(kind_at(line, r#""kite""#), TokenKind::String);
        assert_eq!(kind_at(line, r#""version""#), TokenKind::Key);
        assert_eq!(kind_at(line, r#""0.3.4""#), TokenKind::String);
        assert_eq!(kind_at(line, "true"), TokenKind::Keyword);
        assert_eq!(kind_at(line, "-12.5e+2"), TokenKind::Number);
        assert_eq!(kind_at(line, "null"), TokenKind::Keyword);
        assert_eq!(kind_at(line, "false"), TokenKind::Keyword);
        assert_eq!(kind_at(line, ":"), TokenKind::Punct);
    }

    #[test]
    fn token_spans_cover_each_line_exactly() {
        let sample = "{\n  \"键\": \"值\",\n  \"list\": [1, true, null]\n}";
        let lines = build_lines(sample);
        assert_eq!(lines.len(), 4);
        for line in &lines {
            let mut at = 0usize;
            for token in &line.tokens {
                assert_eq!(
                    token.start, at,
                    "tokens must be contiguous in {:?}",
                    line.text
                );
                assert!(token.end > token.start);
                assert!(line.text.is_char_boundary(token.start));
                assert!(line.text.is_char_boundary(token.end));
                at = token.end;
            }
            assert_eq!(at, line.text.len(), "tokens must cover {:?}", line.text);
        }
        assert!(kind_at("  \"键\": \"值\",", "\"键\"") == TokenKind::Key);
    }

    #[test]
    fn colon_lookahead_skips_spaces_and_handles_escapes_and_colons_in_strings() {
        let spaced = r#"  "a"   : 1"#;
        assert_eq!(kind_at(spaced, r#""a""#), TokenKind::Key);

        let escaped = r#"  "a\"b:c": "x:y","#;
        assert_eq!(kind_at(escaped, r#""a\"b:c""#), TokenKind::Key);
        assert_eq!(kind_at(escaped, r#""x:y""#), TokenKind::String);

        // A colon inside the string does not make the next string a key.
        let value_only = r#"  "value": "a:b", "notkey""#;
        assert_eq!(kind_at(value_only, r#""notkey""#), TokenKind::String);
    }

    #[test]
    fn numbers_include_negative_exponents_and_invalid_tails() {
        let nums = tokenize_line("-1 2.5 6e10 -7e-2 8E+3 1.2.3");
        let numbers: Vec<&str> = nums
            .iter()
            .filter(|token| token.kind == TokenKind::Number)
            .map(|token| &"-1 2.5 6e10 -7e-2 8E+3 1.2.3"[token.start..token.end])
            .collect();
        // The spans include the separating spaces? No: the separator is Plain.
        assert!(numbers.contains(&"-1"), "{numbers:?}");
        assert!(numbers.contains(&"2.5"), "{numbers:?}");
        assert!(numbers.contains(&"6e10"), "{numbers:?}");
        assert!(numbers.contains(&"-7e-2"), "{numbers:?}");
        assert!(numbers.contains(&"8E+3"), "{numbers:?}");
        assert!(numbers.contains(&"1.2.3"), "{numbers:?}");
    }

    #[test]
    fn computes_nested_folds_and_hides_collapsed_lines() {
        let text = SAMPLE;
        let folds = compute_folds(text);
        assert_eq!(folds.len(), 10);
        assert_eq!(folds[0], Some(9));
        assert_eq!(folds[4], Some(8));
        assert_eq!(folds[1], None);

        let mut collapsed = HashSet::new();
        collapsed.insert(4);
        assert_eq!(
            visible_rows(folds.len(), &folds, &collapsed),
            vec![0, 1, 2, 3, 4, 9]
        );
        collapsed.insert(0);
        assert_eq!(visible_rows(folds.len(), &folds, &collapsed), vec![0]);
        collapsed.clear();
        assert_eq!(visible_rows(folds.len(), &folds, &collapsed).len(), 10);
    }

    #[test]
    fn brackets_in_strings_and_single_line_blocks_do_not_fold() {
        let text = "{\n  \"brace\": \"{\",\n  \"inline\": {\"a\": 1},\n  \"close\": \"}\"\n}";
        let folds = compute_folds(text);
        assert_eq!(folds[0], Some(4));
        assert_eq!(folds[2], None);
        assert_eq!(folds[1], None);
        assert_eq!(folds[3], None);
    }

    #[test]
    fn vertical_movement_uses_visible_rows_and_preferred_column() {
        let mut editor = Editor::new(SAMPLE);
        // Put the caret on the `"name"` line, after the 8th character.
        let line1 = editor.lines[1].start;
        editor.cursor = line1 + byte_from_char_index(&editor.lines[1].text, 8);
        editor.move_vertical(1, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 2);
        // The next line is longer, so the byte column may differ, but the char
        // column is preserved.
        let (line, byte) = locate_line(&editor.lines, editor.cursor);
        assert_eq!(char_index_from_byte(&editor.lines[line].text, byte), 8);
        // Now jump to the short `]` line: the preferred column is clamped.
        editor.move_vertical(6, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 8);
        let (line, byte) = locate_line(&editor.lines, editor.cursor);
        assert_eq!(byte, editor.lines[line].text.len());
        // Going back up restores the original preferred column.
        editor.move_vertical(-3, false, 5);
        let (line, byte) = locate_line(&editor.lines, editor.cursor);
        assert_eq!(char_index_from_byte(&editor.lines[line].text, byte), 8);
        assert_eq!(line, 5);
    }

    #[test]
    fn collapse_all_expand_all_and_cursor_normalisation() {
        let mut editor = Editor::new(SAMPLE);
        // Place caret inside the nested extensions array.
        editor.cursor = editor.lines[5].start + 4;
        assert!(editor.toggle_fold(4));
        // The caret was hidden: it moves to the end of the fold opener.
        assert_eq!(
            editor.cursor,
            editor.lines[4].start + editor.lines[4].text.len()
        );
        assert_eq!(editor.rows(), vec![0, 1, 2, 3, 4, 9]);

        // Right arrow steps out of the collapsed block to the line after it.
        editor.move_right(false);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 9);
        // Left arrow jumps back to the end of the fold opener.
        editor.move_left(false);
        assert_eq!(
            editor.cursor,
            editor.lines[4].start + editor.lines[4].text.len()
        );
        // Down arrow goes straight to the visible row after the block.
        editor.move_vertical(1, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 9);

        editor.collapse_all();
        assert_eq!(editor.rows(), vec![0]);
        assert_eq!(
            editor.cursor,
            editor.lines[0].start + editor.lines[0].text.len()
        );
        editor.expand_all();
        assert_eq!(editor.rows().len(), 10);
    }

    #[test]
    fn cursor_moves_over_utf8_characters_by_codepoint() {
        let mut editor = Editor::new(r#"{"键":"值"}"#);
        editor.cursor = 0;
        editor.move_right(false);
        assert_eq!(editor.cursor, 1); // after {
        editor.move_right(false);
        assert_eq!(editor.cursor, 2); // after the opening quote
        editor.move_right(false);
        // next char is the multi-byte 键; a cursor must land after all 3 bytes
        assert_eq!(editor.cursor, 5);
        editor.move_left(false);
        assert_eq!(editor.cursor, 2);
        assert!(editor.text.is_char_boundary(editor.cursor));
    }

    #[test]
    fn shift_arrow_extends_selection_and_plain_arrow_collapses_it() {
        let mut editor = Editor::new("abc\ndef");
        editor.cursor = 1;
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((1, 2)));
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((1, 3)));
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((1, 4)));
        // Plain left collapses to the start of the selection.
        editor.move_left(false);
        assert_eq!(editor.cursor, 1);
        assert_eq!(editor.selection(), None);
        // Plain right with a selection moves to its end.
        editor.move_right(true);
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((1, 3)));
        editor.move_right(false);
        assert_eq!(editor.cursor, 3);
        assert_eq!(editor.selection(), None);
    }

    #[test]
    fn shift_vertical_selection_and_home_end() {
        let mut editor = Editor::new("abcd\nefgh\nijkl");
        editor.cursor = 2;
        editor.move_end(false);
        assert_eq!(editor.cursor, 4);
        editor.move_home(false);
        assert_eq!(editor.cursor, 0);
        editor.move_right(true);
        editor.move_right(true);
        assert_eq!(editor.selection(), Some((0, 2)));
        editor.move_vertical(1, true, 10);
        assert_eq!(editor.selection(), Some((0, 7)));
        editor.move_home(true);
        assert_eq!(editor.selection(), Some((0, 5)));
        editor.select_all();
        assert_eq!(editor.selection(), Some((0, editor.text.len())));
    }

    #[test]
    fn page_movement_and_ensure_visible_scrolls_minimally() {
        let text = (0..30)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut editor = Editor::new(text);
        editor.move_page(1, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 5);
        assert_eq!(editor.scroll, 1);
        editor.move_page(1, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 10);
        assert_eq!(editor.scroll, 6);
        editor.move_page(10, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 29);
        assert_eq!(editor.scroll, 25);
        editor.move_page(-10, false, 5);
        assert_eq!(locate_line(&editor.lines, editor.cursor).0, 0);
        assert_eq!(editor.scroll, 0);
    }

    #[test]
    fn hit_testing_uses_advances_and_clamps_to_the_line() {
        let positions = x_positions("abcd", |prefix| prefix.len() as f32 * 8.0);
        assert_eq!(positions, vec![0.0, 8.0, 16.0, 24.0, 32.0]);
        assert_eq!(nearest_boundary(&positions, -10.0), 0);
        assert_eq!(nearest_boundary(&positions, 0.0), 0);
        assert_eq!(nearest_boundary(&positions, 3.9), 0);
        assert_eq!(nearest_boundary(&positions, 4.1), 1);
        assert_eq!(nearest_boundary(&positions, 19.9), 2);
        assert_eq!(nearest_boundary(&positions, 20.0), 3);
        assert_eq!(nearest_boundary(&positions, 999.0), 4);
        assert_eq!(nearest_boundary(&[0.0], 5.0), 0);
    }

    #[test]
    fn line_selection_spans_cover_text_and_newlines() {
        let lines = build_lines("abc\ndef\nghi");
        assert_eq!(line_selection_span(&lines[0], (1, 2)), Some((1, 2, false)));
        assert_eq!(line_selection_span(&lines[0], (1, 5)), Some((1, 3, true)));
        assert_eq!(line_selection_span(&lines[0], (4, 6)), None);
        assert_eq!(line_selection_span(&lines[1], (4, 8)), Some((0, 3, true)));
        assert_eq!(line_selection_span(&lines[1], (4, 6)), Some((0, 2, false)));
        assert_eq!(line_selection_span(&lines[2], (1, 5)), None);
        assert_eq!(line_selection_span(&lines[0], (1, 1)), None);
    }

    #[test]
    fn insert_replaces_selection_and_undo_redo_round_trips() {
        let mut editor = Editor::new("abc");
        editor.anchor = Some(1);
        editor.cursor = 3;
        assert!(editor.insert("XY"));
        assert_eq!(editor.text, "aXY");
        assert_eq!(editor.cursor, 3);
        assert_eq!(editor.selection(), None);

        assert!(editor.undo());
        assert_eq!(editor.text, "abc");
        assert_eq!(editor.cursor, 3);
        assert!(!editor.can_undo());
        assert!(!editor.undo());

        assert!(editor.redo());
        assert_eq!(editor.text, "aXY");
        assert_eq!(editor.cursor, 3);
        assert!(!editor.can_redo());
        assert!(!editor.redo());
    }

    #[test]
    fn typing_new_undo_step_clears_redo_and_normalises_newlines() {
        let mut editor = Editor::new("");
        editor.insert("a\r\nb\rc");
        assert_eq!(editor.text, "a\nb\nc");
        assert_eq!(editor.cursor, editor.text.len());
        assert!(editor.undo());
        assert_eq!(editor.text, "");
        assert!(editor.redo());
        assert_eq!(editor.text, "a\nb\nc");
        editor.insert("!");
        assert!(!editor.can_redo());
        assert_eq!(editor.text, "a\nb\nc!");
    }

    #[test]
    fn backspace_and_delete_remove_whole_utf8_characters() {
        let mut editor = Editor::new("a键b");
        editor.cursor = "a键".len();
        assert!(editor.backspace());
        assert_eq!(editor.text, "ab");
        assert_eq!(editor.cursor, 1);
        assert!(editor.delete_forward());
        assert_eq!(editor.text, "a");
        assert!(!editor.delete_forward());
        assert_eq!(editor.cursor, 1);
        assert!(editor.backspace());
        assert_eq!(editor.text, "");
        assert!(!editor.backspace());
    }

    #[test]
    fn cut_line_preserves_indentation_and_undo_restores_the_original_caret() {
        for (text, cursor, copied, remainder, after) in [
            ("a\nb", 0, "a\n", "b", 0),
            ("a\n  中文\nb", 7, "  中文\n", "a\nb", 2),
            ("a\n\nb", 2, "\n", "a\nb", 2),
            ("a\nb", 3, "b", "a", 1),
            ("a\n", 2, "\n", "a", 1),
            ("唯一行", 3, "唯一行", "", 0),
        ] {
            let mut editor = Editor::new(text);
            editor.cursor = cursor;
            assert_eq!(editor.cut().as_deref(), Some(copied));
            assert_eq!(editor.text, remainder);
            assert_eq!(editor.cursor, after);
            assert!(editor.undo());
            assert_eq!(editor.text, text);
            assert_eq!(editor.cursor, cursor);
            assert!(!editor.can_undo());
            assert!(editor.redo());
            assert_eq!(editor.text, remainder);
        }
        let mut empty = Editor::new("");
        assert_eq!(empty.cut(), None);
        assert!(!empty.can_undo());
    }

    #[test]
    fn cut_line_keeps_later_folds_and_never_cuts_hidden_children() {
        let mut editor = Editor::new("0\n[\n  1\n]");
        editor.toggle_fold(1);
        assert_eq!(editor.cut().as_deref(), Some("0\n"));
        assert!(editor.collapsed.contains(&0));
        assert_eq!(editor.cut().as_deref(), Some("[\n"));
        assert_eq!(editor.text, "  1\n]");
        assert!(editor.undo());
        assert!(editor.collapsed.contains(&0));
    }

    #[test]
    fn deleting_a_selection_is_a_single_undo_step() {
        let mut editor = Editor::new("hello world");
        editor.anchor = Some(0);
        editor.cursor = 5;
        assert!(editor.backspace());
        assert_eq!(editor.text, " world");
        assert_eq!(editor.cursor, 0);
        assert!(editor.undo());
        assert_eq!(editor.text, "hello world");
        assert_eq!(editor.cursor, 5);
    }

    #[test]
    fn replace_with_resets_folds_caret_and_is_undoable() {
        let mut editor = Editor::new("{\n  \"a\": 1\n}");
        editor.cursor = 4;
        editor.toggle_fold(0);
        let caret_after_fold = editor.cursor;
        editor.scroll = 3;
        editor.replace_with("{\n  \"b\": 2\n}".to_string());
        assert_eq!(editor.text, "{\n  \"b\": 2\n}");
        assert_eq!(editor.cursor, 0);
        assert_eq!(editor.scroll, 0);
        assert!(editor.collapsed.is_empty());
        assert_eq!(editor.rows().len(), 3);
        assert!(editor.undo());
        assert_eq!(editor.text, "{\n  \"a\": 1\n}");
        assert_eq!(editor.cursor, caret_after_fold);
        assert!(editor.collapsed.contains(&0));
        // Collapsing the outer object hides its closing brace too (old `visible_rows`).
        assert_eq!(editor.rows(), vec![0]);
    }

    #[test]
    fn filter_field_edits_single_line_with_selection() {
        let mut field = FilterField::default();
        assert!(field.insert(".items\n.map(x => x)"));
        assert_eq!(field.text, ".items .map(x => x)");
        assert_eq!(field.cursor, field.text.len());
        field.move_home(false);
        field.move_right(true);
        field.move_right(true);
        assert_eq!(field.selected_text(), Some(".i"));
        assert!(field.insert("XX"));
        assert_eq!(field.text, "XXtems .map(x => x)");
        assert_eq!(field.cursor, 2);
        assert!(field.backspace());
        assert_eq!(field.text, "Xtems .map(x => x)");
        field.select_all();
        assert_eq!(field.cut().as_deref(), Some("Xtems .map(x => x)"));
        assert_eq!(field.text, "");
        assert!(field.cut().is_none());
    }

    #[test]
    fn filter_field_cursor_moves_by_utf8_character() {
        let mut field = FilterField {
            text: "过滤a".to_string(),
            cursor: "过滤a".len(),
            anchor: None,
        };
        field.move_left(false);
        assert_eq!(field.cursor, "过滤".len());
        field.move_left(true);
        field.move_left(true);
        assert_eq!(field.selected_text(), Some("过滤"));
        assert_eq!(field.cursor, 0);
        assert!(field.delete_forward());
        assert_eq!(field.text, "a");
    }

    const SAMPLE: &str = "{\n  \"name\": \"kite\",\n  \"version\": \"0.3.4\",\n  \"native\": true,\n  \"features\": [\n    \"search\",\n    \"extensions\",\n    \"detached-window\"\n  ]\n}";
}
