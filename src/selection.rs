use std::collections::HashMap;

use crate::content::ContentSource;

/// A single character on a PDF page with its bounding box in PDF points.
#[derive(Debug, Clone)]
pub struct CharInfo {
    pub ch: char,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub line_idx: usize,
    pub block_idx: usize,
}

/// A line of characters on a PDF page, referencing a contiguous slice of `PageText::chars`.
#[derive(Debug, Clone)]
pub struct LineInfo {
    pub block_idx: usize,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub char_start: usize,
    pub char_end: usize,
}

/// Extracted character and line geometry for a single page (in PDF points, top-left origin).
#[derive(Debug, Clone, Default)]
pub struct PageText {
    pub chars: Vec<CharInfo>,
    pub lines: Vec<LineInfo>,
}

/// A character position in the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CharPos {
    pub page: usize,
    pub char_idx: usize,
}

/// A highlight rectangle in PDF points for rendering selected text.
#[derive(Debug, Clone, Copy)]
pub struct SelectionRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Word,
    Whitespace,
    Punct,
}

fn word_class(ch: char) -> WordClass {
    if ch.is_alphanumeric() || ch == '_' {
        WordClass::Word
    } else if ch.is_whitespace() {
        WordClass::Whitespace
    } else {
        WordClass::Punct
    }
}

impl PageText {
    /// Extract character and line geometry from a MuPDF page.
    pub fn from_mupdf_page(page: &mupdf::Page) -> crate::error::Result<Self> {
        let text_page = page.to_text_page(mupdf::TextPageFlags::empty())?;
        let mut chars = Vec::new();
        let mut lines = Vec::new();

        for (block_idx, block) in text_page.blocks().enumerate() {
            if block.r#type() != mupdf::text_page::TextBlockType::Text {
                continue;
            }
            for line in block.lines() {
                let line_idx = lines.len();
                let char_start = chars.len();
                let mut lx0 = f32::INFINITY;
                let mut ly0 = f32::INFINITY;
                let mut lx1 = f32::NEG_INFINITY;
                let mut ly1 = f32::NEG_INFINITY;

                for tc in line.chars() {
                    let Some(ch) = tc.char() else {
                        continue;
                    };
                    if ch == '\0' {
                        continue;
                    }
                    let q = tc.quad();
                    let x0 = q.ul.x.min(q.ll.x).min(q.ur.x).min(q.lr.x);
                    let y0 = q.ul.y.min(q.ur.y).min(q.ll.y).min(q.lr.y);
                    let x1 = q.ur.x.max(q.lr.x).max(q.ul.x).max(q.ll.x);
                    let y1 = q.ll.y.max(q.lr.y).max(q.ul.y).max(q.ur.y);

                    lx0 = lx0.min(x0);
                    ly0 = ly0.min(y0);
                    lx1 = lx1.max(x1);
                    ly1 = ly1.max(y1);

                    chars.push(CharInfo {
                        ch,
                        x0,
                        y0,
                        x1,
                        y1,
                        line_idx,
                        block_idx,
                    });
                }

                let char_end = chars.len();
                if char_end > char_start {
                    let b = line.bounds();
                    let (x0, y0, x1, y1) = if b.x1 > b.x0 && b.y1 > b.y0 {
                        (b.x0, b.y0, b.x1, b.y1)
                    } else {
                        (lx0, ly0, lx1, ly1)
                    };
                    lines.push(LineInfo {
                        block_idx,
                        x0,
                        y0,
                        x1,
                        y1,
                        char_start,
                        char_end,
                    });
                }
            }
        }

        Ok(Self { chars, lines })
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// Find the best line index for `(x, y)` in PDF points.
    /// Handles multi-column layouts, short lines, and margin drags.
    fn find_line(&self, x: f32, y: f32) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }

        // 1. Exact bounding box hit (handles overlapping columns unambiguously).
        let mut exact_best: Option<(usize, f32)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            if x >= l.x0 && x <= l.x1 && y >= l.y0 && y <= l.y1 {
                let cy = (l.y0 + l.y1) * 0.5;
                let dist = (y - cy).abs();
                if exact_best.map_or(true, |(_, d)| dist < d) {
                    exact_best = Some((i, dist));
                }
            }
        }
        if let Some((idx, _)) = exact_best {
            return Some(idx);
        }

        // 2. Cursor is vertically within a line's span and to the right of it
        // (e.g. clicking/dragging past the end of a short line). Pick the closest
        // such line to the left of `x`.
        let mut right_of_line: Option<(usize, f32)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            if y >= l.y0 && y <= l.y1 && x > l.x1 {
                let dx = x - l.x1;
                if right_of_line.map_or(true, |(_, d)| dx < d) {
                    right_of_line = Some((i, dx));
                }
            }
        }
        if let Some((idx, _)) = right_of_line {
            return Some(idx);
        }

        // Check whether a column horizontally containing `x` has a nearby line
        // vertically (e.g. passing through a paragraph gap in the left column of a
        // two-column paper while the right column has a line at this exact `y`).
        let has_nearby_same_col = self.lines.iter().any(|l| {
            let dy = (l.y0 - y).max(0.0).max(y - l.y1);
            x >= l.x0 - 12.0 && x <= l.x1 + 12.0 && dy <= 28.0
        });

        // 3. Cursor is vertically within a line's span and to its left (e.g. left margin),
        // provided we aren't inside a paragraph gap of another column at `x`.
        if !has_nearby_same_col {
            let mut left_of_line: Option<(usize, f32)> = None;
            for (i, l) in self.lines.iter().enumerate() {
                if y >= l.y0 && y <= l.y1 && x < l.x0 {
                    let dx = l.x0 - x;
                    if left_of_line.map_or(true, |(_, d)| dx < d) {
                        left_of_line = Some((i, dx));
                    }
                }
            }
            if let Some((idx, _)) = left_of_line {
                return Some(idx);
            }
        }

        // 4. General fallback: minimize weighted vertical + horizontal distance
        // to the line bbox, keeping drags inside the current column.
        let mut best: Option<(usize, f32)> = None;
        for (i, l) in self.lines.iter().enumerate() {
            let dy = (l.y0 - y).max(0.0).max(y - l.y1);
            let dx = (l.x0 - x).max(0.0).max(x - l.x1);
            let score = dy * 3.0 + dx;
            if best.map_or(true, |(_, s)| score < s) {
                best = Some((i, score));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Map `(x, y)` in PDF points to the closest character index on this page.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<usize> {
        let line_idx = self.find_line(x, y)?;
        let line = &self.lines[line_idx];
        self.nearest_char_in_line(line, x)
    }

    /// Map `(x, y)` to a character index only if `(x, y)` is actually near text
    /// (used for double/triple click so clicking far in empty whitespace doesn't
    /// select distant text).
    pub fn hit_test_strict(&self, x: f32, y: f32, max_dist_pt: f32) -> Option<usize> {
        let line_idx = self.find_line(x, y)?;
        let line = &self.lines[line_idx];
        let dy = (line.y0 - y).max(0.0).max(y - line.y1);
        let dx = (line.x0 - x).max(0.0).max(x - line.x1);
        if dy > max_dist_pt || dx > max_dist_pt {
            return None;
        }
        self.nearest_char_in_line(line, x)
    }

    fn nearest_char_in_line(&self, line: &LineInfo, x: f32) -> Option<usize> {
        if line.char_start >= line.char_end {
            return None;
        }
        let mut best_idx = line.char_start;
        let mut best_dist = f32::INFINITY;
        for idx in line.char_start..line.char_end {
            let c = &self.chars[idx];
            let dist = if x >= c.x0 && x <= c.x1 {
                0.0
            } else {
                let mid = (c.x0 + c.x1) * 0.5;
                (x - mid).abs()
            };
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
            }
        }
        Some(best_idx)
    }

    /// Expand a character index to the surrounding word within the same line.
    pub fn word_bounds(&self, char_idx: usize) -> (usize, usize) {
        let c = &self.chars[char_idx];
        let line = &self.lines[c.line_idx];
        let cls = word_class(c.ch);

        let mut start = char_idx;
        while start > line.char_start && word_class(self.chars[start - 1].ch) == cls {
            start -= 1;
        }
        let mut end = char_idx;
        while end + 1 < line.char_end && word_class(self.chars[end + 1].ch) == cls {
            end += 1;
        }
        (start, end)
    }

    /// Return the character index range `(start, end)` (inclusive) for the line containing `char_idx`.
    pub fn line_bounds(&self, char_idx: usize) -> (usize, usize) {
        let line = &self.lines[self.chars[char_idx].line_idx];
        (line.char_start, line.char_end.saturating_sub(1))
    }
}

/// Manages mouse text selection state, cached page text geometry, highlight
/// rectangles, and extracted selected text.
pub struct SelectionState {
    anchor: Option<CharPos>,
    focus: Option<CharPos>,
    /// Drag start point in PDF space, used to distinguish a plain click from a drag.
    drag_start_point: Option<(usize, f32, f32)>,
    dragging: bool,
    moved: bool,
    active: bool,
    /// Whether the current selection was already auto-copied to the clipboard.
    pub copied: bool,
    /// Cached extracted page text geometry keyed by 0-based page index.
    page_cache: HashMap<usize, PageText>,
    /// Precomputed per-line highlight rectangles grouped by page index.
    rects_by_page: HashMap<usize, Vec<SelectionRect>>,
    /// Extracted selected text.
    text: String,
    /// Monotonically increasing version bumped whenever visible highlights change.
    version: u64,
}

impl SelectionState {
    pub fn new() -> Self {
        Self {
            anchor: None,
            focus: None,
            drag_start_point: None,
            dragging: false,
            moved: false,
            active: false,
            copied: false,
            page_cache: HashMap::new(),
            rects_by_page: HashMap::new(),
            text: String::new(),
            version: 0,
        }
    }

    /// Ensure `page` is present in `page_cache`.
    fn ensure_page(&mut self, source: &ContentSource, page: usize) {
        if !self.page_cache.contains_key(&page) {
            let pt = source.extract_page_text(page);
            self.page_cache.insert(page, pt);
        }
    }

    /// Whether there is a non-empty active selection.
    pub fn is_active(&self) -> bool {
        self.active && !self.text.is_empty()
    }

    /// Whether a mouse drag is currently in progress.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Monotonic version number for change detection by `PdfViewState::update_image`.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Currently selected text (empty if no active selection).
    pub fn text(&self) -> &str {
        if self.active {
            &self.text
        } else {
            ""
        }
    }

    /// Number of Unicode scalar values in the current selection.
    pub fn char_count(&self) -> usize {
        if self.active {
            self.text.chars().count()
        } else {
            0
        }
    }

    /// Highlight rectangles for a given page (in PDF points).
    pub fn rects_on_page(&self, page: usize) -> &[SelectionRect] {
        if !self.active {
            return &[];
        }
        self.rects_by_page.get(&page).map_or(&[], Vec::as_slice)
    }

    /// Normalized `(start, end)` inclusive character positions if active.
    pub fn range(&self) -> Option<(CharPos, CharPos)> {
        if !self.active {
            return None;
        }
        let (a, b) = (self.anchor?, self.focus?);
        if a <= b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    /// Start a left-button drag at `(page, pdf_x, pdf_y)`.
    /// Clears any prior selection; visual selection only activates once the mouse moves.
    pub fn begin_drag(&mut self, source: &ContentSource, page: usize, pdf_x: f32, pdf_y: f32) {
        let was_active = self.active;
        self.ensure_page(source, page);
        let hit = self
            .page_cache
            .get(&page)
            .and_then(|pt| pt.hit_test(pdf_x, pdf_y))
            .map(|char_idx| CharPos { page, char_idx });

        self.anchor = hit;
        self.focus = hit;
        self.drag_start_point = Some((page, pdf_x, pdf_y));
        self.dragging = true;
        self.moved = false;
        self.active = false;
        self.copied = false;
        self.rects_by_page.clear();
        self.text.clear();

        if was_active {
            self.version += 1;
        }
    }

    /// Extend the active drag to `(page, pdf_x, pdf_y)`.
    pub fn update_drag(&mut self, source: &ContentSource, page: usize, pdf_x: f32, pdf_y: f32) {
        if !self.dragging {
            return;
        }
        self.ensure_page(source, page);
        let Some(char_idx) = self
            .page_cache
            .get(&page)
            .and_then(|pt| pt.hit_test(pdf_x, pdf_y))
        else {
            return;
        };
        let pos = CharPos { page, char_idx };

        // If the drag began on a page with no text, anchor at the first text hit.
        if self.anchor.is_none() {
            self.anchor = Some(pos);
        }

        // Check whether the user has actually moved enough to count as a drag.
        let moved_enough = if self.anchor != Some(pos) {
            true
        } else if let Some((sp, sx, sy)) = self.drag_start_point {
            sp != page || (pdf_x - sx).abs() > 2.0 || (pdf_y - sy).abs() > 2.0
        } else {
            false
        };

        if !moved_enough && !self.moved {
            return;
        }

        if self.moved && self.focus == Some(pos) && self.active {
            return;
        }

        self.moved = true;
        self.focus = Some(pos);
        self.active = true;
        self.copied = false;
        self.recompute(source);
    }

    /// Finish the current drag. Returns `true` if a non-empty selection is active.
    pub fn end_drag(&mut self) -> bool {
        self.dragging = false;
        self.drag_start_point = None;
        if !self.moved {
            self.clear();
            return false;
        }
        self.is_active()
    }

    /// Select the word under `(page, pdf_x, pdf_y)` (double-click).
    /// Returns `true` if a word was selected.
    pub fn select_word(&mut self, source: &ContentSource, page: usize, pdf_x: f32, pdf_y: f32) -> bool {
        self.ensure_page(source, page);
        let bounds = self.page_cache.get(&page).and_then(|pt| {
            let idx = pt.hit_test_strict(pdf_x, pdf_y, 18.0)?;
            Some(pt.word_bounds(idx))
        });

        self.dragging = false;
        self.drag_start_point = None;
        if let Some((start, end)) = bounds {
            self.anchor = Some(CharPos { page, char_idx: start });
            self.focus = Some(CharPos { page, char_idx: end });
            self.moved = true;
            self.active = true;
            self.copied = false;
            self.recompute(source);
            self.is_active()
        } else {
            self.clear();
            false
        }
    }

    /// Select the line under `(page, pdf_x, pdf_y)` (triple-click).
    /// Returns `true` if a line was selected.
    pub fn select_line(&mut self, source: &ContentSource, page: usize, pdf_x: f32, pdf_y: f32) -> bool {
        self.ensure_page(source, page);
        let bounds = self.page_cache.get(&page).and_then(|pt| {
            let idx = pt.hit_test_strict(pdf_x, pdf_y, 18.0)?;
            Some(pt.line_bounds(idx))
        });

        self.dragging = false;
        self.drag_start_point = None;
        if let Some((start, end)) = bounds {
            self.anchor = Some(CharPos { page, char_idx: start });
            self.focus = Some(CharPos { page, char_idx: end });
            self.moved = true;
            self.active = true;
            self.copied = false;
            self.recompute(source);
            self.is_active()
        } else {
            self.clear();
            false
        }
    }

    /// Clear the active selection (keeps cached page text geometry).
    pub fn clear(&mut self) {
        let was_active = self.active || !self.rects_by_page.is_empty();
        self.anchor = None;
        self.focus = None;
        self.drag_start_point = None;
        self.dragging = false;
        self.moved = false;
        self.active = false;
        self.copied = false;
        self.rects_by_page.clear();
        self.text.clear();
        if was_active {
            self.version += 1;
        }
    }

    /// Clear selection AND drop all cached page text (call on document reload).
    pub fn clear_cache(&mut self) {
        self.clear();
        self.page_cache.clear();
    }

    /// Recompute `rects_by_page` and `text` from `(anchor, focus)`.
    fn recompute(&mut self, source: &ContentSource) {
        self.rects_by_page.clear();
        self.text.clear();

        let Some((start, end)) = self.range() else {
            self.active = false;
            self.version += 1;
            return;
        };

        // Ensure all spanned pages are cached.
        for p in start.page..=end.page {
            self.ensure_page(source, p);
        }

        let mut out = String::new();
        for p in start.page..=end.page {
            let Some(pt) = self.page_cache.get(&p) else {
                continue;
            };
            if pt.chars.is_empty() {
                continue;
            }
            let first = if p == start.page {
                start.char_idx.min(pt.chars.len() - 1)
            } else {
                0
            };
            let last = if p == end.page {
                end.char_idx.min(pt.chars.len() - 1)
            } else {
                pt.chars.len() - 1
            };
            if first > last {
                continue;
            }

            if !out.is_empty() {
                out.push_str("\n\n");
            }

            let mut page_rects: Vec<SelectionRect> = Vec::new();
            let mut prev_line: Option<usize> = None;
            let mut prev_block: Option<usize> = None;

            for c in &pt.chars[first..=last] {
                if let Some(pl) = prev_line {
                    if c.line_idx != pl {
                        if prev_block != Some(c.block_idx) {
                            out.push_str("\n\n");
                        } else {
                            out.push('\n');
                        }
                    }
                }
                out.push(c.ch);

                // Merge contiguous characters on the same line into a single rect.
                let same_line = prev_line == Some(c.line_idx);
                if same_line {
                    if let Some(last_rect) = page_rects.last_mut() {
                        last_rect.x0 = last_rect.x0.min(c.x0);
                        last_rect.y0 = last_rect.y0.min(c.y0);
                        last_rect.x1 = last_rect.x1.max(c.x1);
                        last_rect.y1 = last_rect.y1.max(c.y1);
                    }
                } else {
                    page_rects.push(SelectionRect {
                        x0: c.x0,
                        y0: c.y0,
                        x1: c.x1,
                        y1: c.y1,
                    });
                }

                prev_line = Some(c.line_idx);
                prev_block = Some(c.block_idx);
            }

            if !page_rects.is_empty() {
                self.rects_by_page.insert(p, page_rects);
            }
        }

        self.text = out;
        if self.text.is_empty() {
            self.active = false;
        }
        self.version += 1;
    }
}

impl Default for SelectionState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use std::path::PathBuf;

    fn sample_source() -> ContentSource {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pdf");
        let doc = Document::open(path).expect("open sample.pdf");
        ContentSource::Pdf(doc)
    }

    fn text_pdf_source(tag: &str) -> ContentSource {
        let path = std::env::temp_dir().join(format!(
            "tui_pdf_sel_test_{}_{}.md",
            std::process::id(),
            tag
        ));
        std::fs::write(
            &path,
            "# Heading Title\n\nFirst paragraph with several words here.\n\nSecond paragraph on another block.\n",
        )
        .expect("write temp markdown");
        let doc = Document::open(&path).expect("open markdown as PDF");
        let _ = std::fs::remove_file(&path);
        ContentSource::Pdf(doc)
    }

    fn make_synthetic_two_col_page() -> PageText {
        // Left column: x=50..250, lines at y=100..112 and y=130..142 (paragraph gap at y=112..130)
        // Right column: x=310..510, line right across that gap at y=115..127
        let mut chars = Vec::new();
        let mut lines = Vec::new();

        let mut push_line = |text: &str, block_idx: usize, x0: f32, y0: f32, y1: f32| {
            let line_idx = lines.len();
            let char_start = chars.len();
            let mut x = x0;
            for ch in text.chars() {
                chars.push(CharInfo {
                    ch,
                    x0: x,
                    y0,
                    x1: x + 8.0,
                    y1,
                    line_idx,
                    block_idx,
                });
                x += 8.0;
            }
            lines.push(LineInfo {
                block_idx,
                x0,
                y0,
                x1: x,
                y1,
                char_start,
                char_end: chars.len(),
            });
        };

        push_line("Left para one", 0, 50.0, 100.0, 112.0);
        push_line("Short", 0, 50.0, 114.0, 126.0);
        push_line("Left para two", 1, 50.0, 146.0, 158.0);
        push_line("Right column line", 2, 310.0, 130.0, 142.0);

        PageText { chars, lines }
    }

    #[test]
    fn hit_test_short_line_right_margin_stays_on_line() {
        let pt = make_synthetic_two_col_page();
        // Click at y=120 (inside "Short" y=114..126), x=200 (to the right of "Short" x1=90)
        let idx = pt.hit_test(200.0, 120.0).unwrap();
        assert_eq!(pt.chars[idx].line_idx, 1);
        assert_eq!(pt.chars[idx].ch, 't');
    }

    #[test]
    fn hit_test_two_column_paragraph_gap_does_not_jump_to_right_column() {
        let pt = make_synthetic_two_col_page();
        // Click at x=80 (left column), y=136 (in the left-column paragraph gap,
        // vertically aligned with the right-column line at y=130..142).
        let idx = pt.hit_test(80.0, 136.0).unwrap();
        assert!(
            pt.chars[idx].line_idx == 1 || pt.chars[idx].line_idx == 2,
            "should stay in left column, got line {}",
            pt.chars[idx].line_idx
        );
    }

    #[test]
    fn hit_test_right_column_direct() {
        let pt = make_synthetic_two_col_page();
        let idx = pt.hit_test(320.0, 136.0).unwrap();
        assert_eq!(pt.chars[idx].line_idx, 3);
    }

    #[test]
    fn word_and_line_bounds_synthetic() {
        let pt = make_synthetic_two_col_page();
        // "Left para one": index 5..9 is "para"
        let (ws, we) = pt.word_bounds(6);
        let word: String = pt.chars[ws..=we].iter().map(|c| c.ch).collect();
        assert_eq!(word, "para");

        let (ls, le) = pt.line_bounds(6);
        let line: String = pt.chars[ls..=le].iter().map(|c| c.ch).collect();
        assert_eq!(line, "Left para one");
    }

    #[test]
    fn blank_pdf_drag_is_safe_noop() {
        let source = sample_source();
        let pt = source.extract_page_text(0);
        assert!(pt.is_empty());

        let mut sel = SelectionState::new();
        sel.begin_drag(&source, 0, 100.0, 100.0);
        sel.update_drag(&source, 0, 200.0, 200.0);
        assert!(!sel.end_drag());
        assert!(!sel.is_active());
        assert_eq!(sel.text(), "");
    }

    #[test]
    fn real_pdf_drag_forward_and_backward() {
        let source = text_pdf_source("fwd_rev");
        let pt = source.extract_page_text(0);
        assert!(!pt.is_empty(), "rendered markdown PDF should have extractable text");

        // Pick two characters on the first line.
        let line0 = &pt.lines[0];
        let first = &pt.chars[line0.char_start];
        let last = &pt.chars[line0.char_end - 1];
        let expected_line: String = pt.chars[line0.char_start..line0.char_end]
            .iter()
            .map(|c| c.ch)
            .collect();
        assert_eq!(expected_line, "Heading Title");

        let mut sel = SelectionState::new();
        sel.begin_drag(&source, 0, (first.x0 + first.x1) * 0.5, (first.y0 + first.y1) * 0.5);
        assert!(!sel.is_active(), "plain click down should not activate selection yet");

        sel.update_drag(&source, 0, (last.x0 + last.x1) * 0.5, (last.y0 + last.y1) * 0.5);
        assert!(sel.is_active());
        assert_eq!(sel.text(), expected_line);
        assert_eq!(sel.rects_on_page(0).len(), 1, "single line merges into 1 highlight rect");
        assert!(sel.end_drag());

        // Drag backwards from last to first should yield the exact same text!
        let mut sel_rev = SelectionState::new();
        sel_rev.begin_drag(&source, 0, (last.x0 + last.x1) * 0.5, (last.y0 + last.y1) * 0.5);
        sel_rev.update_drag(&source, 0, (first.x0 + first.x1) * 0.5, (first.y0 + first.y1) * 0.5);
        assert!(sel_rev.end_drag());
        assert_eq!(sel_rev.text(), expected_line);
    }

    #[test]
    fn real_pdf_plain_click_clears_selection() {
        let source = text_pdf_source("clear");
        let pt = source.extract_page_text(0);
        let line0 = &pt.lines[0];
        let c0 = &pt.chars[line0.char_start];
        let c1 = &pt.chars[line0.char_end - 1];

        let mut sel = SelectionState::new();
        sel.begin_drag(&source, 0, c0.x0, (c0.y0 + c0.y1) * 0.5);
        sel.update_drag(&source, 0, c1.x1, (c1.y0 + c1.y1) * 0.5);
        assert!(sel.end_drag());
        assert!(sel.is_active());

        // Plain click without moving clears the selection.
        let v_before = sel.version();
        sel.begin_drag(&source, 0, c0.x0, (c0.y0 + c0.y1) * 0.5);
        assert!(!sel.end_drag());
        assert!(!sel.is_active());
        assert!(sel.version() > v_before);
        assert!(sel.rects_on_page(0).is_empty());
    }

    #[test]
    fn real_pdf_double_and_triple_click() {
        let source = text_pdf_source("clicks");
        let pt = source.extract_page_text(0);
        let line0 = &pt.lines[0];
        let c = &pt.chars[line0.char_start + 1]; // 'e' in "Heading"
        let cx = (c.x0 + c.x1) * 0.5;
        let cy = (c.y0 + c.y1) * 0.5;

        let mut sel = SelectionState::new();
        assert!(sel.select_word(&source, 0, cx, cy));
        assert!(sel.is_active());
        assert_eq!(sel.text(), "Heading");

        assert!(sel.select_line(&source, 0, cx, cy));
        assert_eq!(sel.text(), "Heading Title");
    }

    #[test]
    fn real_pdf_multiline_selection_produces_multiple_rects() {
        let source = text_pdf_source("multiline");
        let pt = source.extract_page_text(0);
        assert!(pt.lines.len() >= 3, "expected at least 3 lines, got {}", pt.lines.len());
        let c0 = &pt.chars[pt.lines[0].char_start];
        let c1 = &pt.chars[pt.lines[2].char_end - 1];

        let mut sel = SelectionState::new();
        sel.begin_drag(&source, 0, (c0.x0 + c0.x1) * 0.5, (c0.y0 + c0.y1) * 0.5);
        sel.update_drag(&source, 0, (c1.x0 + c1.x1) * 0.5, (c1.y0 + c1.y1) * 0.5);
        assert!(sel.end_drag());
        assert_eq!(sel.rects_on_page(0).len(), 3);
        assert!(sel.text().contains("Heading Title"));
        assert!(sel.text().contains("First paragraph"));
        assert!(sel.text().contains("Second paragraph"));
        assert!(sel.text().contains('\n'));
    }

    #[test]
    fn multipage_selection_spans_pages() {
        let source = sample_source();
        let mut sel = SelectionState::new();
        sel.page_cache.insert(0, make_synthetic_two_col_page());
        sel.page_cache.insert(1, make_synthetic_two_col_page());

        // Start on page 0 line 0 ("Left para one"), end on page 1 line 0.
        sel.begin_drag(&source, 0, 54.0, 106.0);
        sel.update_drag(&source, 1, 78.0, 106.0);
        assert!(sel.end_drag());
        assert!(sel.is_active());
        assert!(!sel.rects_on_page(0).is_empty());
        assert!(!sel.rects_on_page(1).is_empty());
        assert!(sel.text().starts_with("Left para one"));
        assert!(sel.text().ends_with("Left"));
    }
}
