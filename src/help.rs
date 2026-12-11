//! In-app keyboard shortcut reference (`?`), with `/` filtering.
//!
//! [`SECTIONS`] is the single source of truth for the shortcut list: it feeds
//! both the help overlay and the KEYBINDINGS part of `tui-pdf --help`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph, Widget};

/// `(section title, [(keys, description)])`.
pub type Section = (&'static str, &'static [(&'static str, &'static str)]);

pub const SECTIONS: &[Section] = &[
    (
        "Navigation",
        &[
            ("j / k, Up / Down", "Scroll down / up"),
            ("n / p, Right / Left", "Next / previous page"),
            ("PgDn / PgUp", "Next / previous page"),
            ("Home / End", "First / last page"),
            ("g", "Go to page number"),
            ("Mouse wheel", "Scroll"),
            ("t", "Toggle table of contents (j/k: move, Enter: jump)"),
        ],
    ),
    (
        "View",
        &[
            ("+ / =", "Zoom in"),
            ("-", "Zoom out"),
            ("w", "Fit to width"),
            ("i", "Toggle color inversion"),
            ("a", "Toggle reMarkable annotation overlay (if any)"),
        ],
    ),
    (
        "Search",
        &[
            ("/", "Search text in the document"),
            ("n / p", "Next / previous match (while a search is active)"),
            ("Esc", "Clear the search"),
        ],
    ),
    (
        "Links",
        &[
            ("l", "Enter link mode on the current page"),
            ("j / k (link mode)", "Select next / previous link"),
            ("Enter (link mode)", "Follow the selected link"),
            ("b", "Go back after following a link"),
        ],
    ),
    (
        "Mouse selection",
        &[
            ("Click + drag", "Select text and copy it to the clipboard"),
            ("Double / triple click", "Select word / line"),
            ("y / c / Ctrl+C", "Copy the selection again"),
            ("Esc", "Clear the selection"),
        ],
    ),
    (
        "Keyboard selection (caret mode)",
        &[
            ("v", "Enter / leave caret mode"),
            ("Arrows / h j k l", "Move the caret"),
            ("Shift+Arrows / H J K L", "Extend the selection and copy it"),
            ("Ctrl+Left / Ctrl+Right", "Jump by word (add Shift to select)"),
            ("Home / End", "Line start / end (add Shift to select)"),
            ("Esc", "Clear the selection, then leave caret mode"),
        ],
    ),
    (
        "Documents & sessions",
        &[
            ("e", "Open a file from the filesystem"),
            ("d", "Document picker (Enter: switch, x: close)"),
            ("Tab / Shift+Tab", "Cycle between open documents"),
            ("x", "Close the current document"),
            ("S", "Save session (prompts for a name the first time)"),
            ("q", "Quit"),
        ],
    ),
    (
        "Zotero",
        &[
            ("o", "Open the Zotero library browser"),
            ("O", "Open the latest Zotero PDF"),
            ("m", "Show metadata for the current document"),
            ("c (metadata view)", "Copy BibTeX to the clipboard"),
            ("u (metadata view)", "Open the document's URL or DOI"),
        ],
    ),
    (
        "Browsers (Zotero & files)",
        &[
            ("j / k, Up / Down", "Move"),
            ("Enter", "Open paper / file, or enter collection / folder"),
            ("Backspace", "Go back / up a level"),
            ("/", "Filter the list"),
            ("m (Zotero)", "Show metadata of the highlighted paper"),
            (". (files)", "Toggle hidden files"),
            ("Esc", "Close the browser"),
        ],
    ),
    (
        "SyncTeX",
        &[
            ("Ctrl+Click", "Reverse search: jump to the source line in neovim"),
            ("s", "Keyboard reverse search: numbered badges, type a number + Enter"),
        ],
    ),
    (
        "reMarkable",
        &[
            ("R", "Send PDF to reMarkable (SSH, or USB web interface)"),
            ("C", "Send PDF to reMarkable cloud (rmapi)"),
        ],
    ),
    (
        "Help",
        &[
            ("?", "Show / hide this help"),
            ("/ (in help)", "Search the shortcuts"),
            ("j / k, PgDn / PgUp", "Scroll the help"),
            ("Esc / q", "Close help (Esc clears a search first)"),
        ],
    ),
];

/// Plain-text shortcut list for `tui-pdf --help`.
pub fn keybindings_text() -> String {
    let width = SECTIONS
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|(k, _)| k.chars().count()))
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for (i, (title, rows)) in SECTIONS.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("  {}:\n", title));
        for (keys, desc) in rows.iter() {
            out.push_str(&format!("    {:<width$}  {}\n", keys, desc, width = width));
        }
    }
    out
}

/// A rendered row of the help list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpRow {
    Section(&'static str),
    Entry(&'static str, &'static str),
    Blank,
}

/// State of the help overlay.
#[derive(Debug, Default, Clone)]
pub struct HelpState {
    /// First visible row.
    pub scroll: usize,
    /// Current search text (case-insensitive).
    pub query: String,
    /// Whether the `/` prompt is accepting typed characters.
    pub typing: bool,
    /// Number of rows that fit on screen at the last render (for paging).
    pub page_rows: usize,
}

impl HelpState {
    pub fn new() -> Self {
        Self { page_rows: 10, ..Self::default() }
    }

    /// Rows to show for the current query. A section whose title matches shows
    /// all its entries; otherwise only the matching entries are shown.
    pub fn rows(&self) -> Vec<HelpRow> {
        let q = self.query.trim().to_lowercase();
        let mut out = Vec::new();
        for (title, entries) in SECTIONS.iter() {
            let title_hit = !q.is_empty() && title.to_lowercase().contains(&q);
            let shown: Vec<_> = entries
                .iter()
                .filter(|(k, d)| {
                    q.is_empty()
                        || title_hit
                        || k.to_lowercase().contains(&q)
                        || d.to_lowercase().contains(&q)
                })
                .collect();
            if shown.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push(HelpRow::Blank);
            }
            out.push(HelpRow::Section(title));
            out.extend(shown.into_iter().map(|(k, d)| HelpRow::Entry(k, d)));
        }
        out
    }

    /// Number of matching shortcuts (entries, not headings).
    pub fn match_count(&self) -> usize {
        self.rows()
            .iter()
            .filter(|r| matches!(r, HelpRow::Entry(..)))
            .count()
    }

    fn max_scroll(&self) -> usize {
        self.rows().len().saturating_sub(self.page_rows.max(1))
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let next = (self.scroll as isize + delta).max(0) as usize;
        self.scroll = next.min(self.max_scroll());
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll = 0;
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll = self.max_scroll();
    }

    pub fn page(&self) -> isize {
        self.page_rows.saturating_sub(1).max(1) as isize
    }

    /// Start a new search (`/`).
    pub fn start_search(&mut self) {
        self.typing = true;
        self.query.clear();
        self.scroll = 0;
    }

    pub fn push_char(&mut self, c: char) {
        self.query.push(c);
        self.scroll = 0;
    }

    pub fn pop_char(&mut self) {
        self.query.pop();
        self.scroll = 0;
    }

    /// Clear the search and show everything again.
    pub fn clear_search(&mut self) {
        self.query.clear();
        self.typing = false;
        self.scroll = 0;
    }

    /// Text for the status bar while help is open.
    pub fn status_text(&self) -> String {
        if self.typing {
            format!(
                " Search shortcuts: /{}█  ({} matches | Enter: done | Esc: clear) ",
                self.query,
                self.match_count()
            )
        } else if !self.query.is_empty() {
            format!(
                " HELP | \"{}\": {} matches | /: new search | Esc: clear search | j/k, PgDn/PgUp: scroll | ?/q: close ",
                self.query,
                self.match_count()
            )
        } else {
            " HELP | /: search | j/k, PgDn/PgUp, g/G: scroll | Esc/?/q: close ".to_string()
        }
    }
}

/// Split `text` into spans, highlighting case-insensitive occurrences of `q`.
fn highlighted(text: &str, q: &str, base: Style) -> Vec<Span<'static>> {
    let hl = base.fg(Color::Black).bg(Color::Yellow);
    if q.is_empty() {
        return vec![Span::styled(text.to_string(), base)];
    }
    // Lowercasing can change byte lengths for some scripts; only highlight when
    // it doesn't, which covers all of our ASCII shortcut text.
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return vec![Span::styled(text.to_string(), base)];
    }
    let mut spans = Vec::new();
    let mut pos = 0;
    while let Some(off) = lower[pos..].find(q) {
        let start = pos + off;
        let end = start + q.len();
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            break;
        }
        if start > pos {
            spans.push(Span::styled(text[pos..start].to_string(), base));
        }
        spans.push(Span::styled(text[start..end].to_string(), hl));
        pos = end;
        if q.is_empty() {
            break;
        }
    }
    if pos < text.len() {
        spans.push(Span::styled(text[pos..].to_string(), base));
    }
    spans
}

/// The help overlay; renders into the main viewer area.
pub struct HelpOverlay<'a> {
    pub state: &'a mut HelpState,
}

impl Widget for HelpOverlay<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let state = self.state;
        let title = if state.query.is_empty() {
            " Keyboard shortcuts (/: search | Esc/?: close) ".to_string()
        } else {
            format!(" Keyboard shortcuts matching \"{}\" ", state.query)
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Cyan))
            .title(Span::styled(title, Style::default().fg(Color::Cyan)));
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.height == 0 || inner.width == 0 {
            return;
        }

        state.page_rows = inner.height as usize;
        let rows = state.rows();
        state.scroll = state.scroll.min(rows.len().saturating_sub(state.page_rows));

        if rows.is_empty() {
            let msg = format!("  No shortcuts match \"{}\"", state.query);
            Paragraph::new(Line::from(Span::styled(msg, Style::default().fg(Color::Gray))))
                .render(Rect { height: 1, ..inner }, buf);
            return;
        }

        let key_width = rows
            .iter()
            .filter_map(|r| match r {
                HelpRow::Entry(k, _) => Some(k.chars().count()),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let q = state.query.trim().to_lowercase();
        let section_style = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
        let key_style = Style::default().fg(Color::Yellow);
        let desc_style = Style::default().fg(Color::White);

        for (i, row) in rows.iter().skip(state.scroll).take(inner.height as usize).enumerate() {
            let line = match row {
                HelpRow::Blank => Line::default(),
                HelpRow::Section(t) => {
                    let mut spans = vec![Span::raw(" ")];
                    spans.extend(highlighted(t, &q, section_style));
                    Line::from(spans)
                }
                HelpRow::Entry(k, d) => {
                    let pad = key_width.saturating_sub(k.chars().count());
                    let mut spans = vec![Span::raw("   ")];
                    spans.extend(highlighted(k, &q, key_style));
                    spans.push(Span::raw(" ".repeat(pad + 3)));
                    spans.extend(highlighted(d, &q, desc_style));
                    Line::from(spans)
                }
            };
            let row_area = Rect { x: inner.x, y: inner.y + i as u16, width: inner.width, height: 1 };
            Paragraph::new(line).render(row_area, buf);
        }

        // Scroll indicator when the list doesn't fit.
        if rows.len() > inner.height as usize {
            let shown_end = (state.scroll + inner.height as usize).min(rows.len());
            let ind = format!(" {}-{}/{} ", state.scroll + 1, shown_end, rows.len());
            let w = ind.chars().count() as u16;
            if area.width > w + 2 {
                let x = area.x + area.width - w - 2;
                buf.set_string(x, area.y + area.height - 1, ind, Style::default().fg(Color::Cyan));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_lists_everything() {
        let st = HelpState::new();
        let total: usize = SECTIONS.iter().map(|(_, r)| r.len()).sum();
        assert_eq!(st.match_count(), total);
    }

    #[test]
    fn query_filters_entries_and_keeps_section_headings() {
        let mut st = HelpState::new();
        st.start_search();
        for c in "clipboard".chars() {
            st.push_char(c);
        }
        let rows = st.rows();
        assert!(st.match_count() >= 2);
        assert!(rows.iter().all(|r| match r {
            HelpRow::Entry(k, d) => (k.to_string() + d).to_lowercase().contains("clipboard"),
            _ => true,
        }));
        assert!(rows.contains(&HelpRow::Section("Mouse selection")));
    }

    #[test]
    fn section_title_match_shows_whole_section() {
        let mut st = HelpState::new();
        st.query = "remarkable".into();
        let rows = st.rows();
        assert!(rows.contains(&HelpRow::Entry("C", "Send PDF to reMarkable cloud (rmapi)")));
    }

    #[test]
    fn no_match_is_empty() {
        let mut st = HelpState::new();
        st.query = "zzzz-no-such-thing".into();
        assert!(st.rows().is_empty());
        assert_eq!(st.match_count(), 0);
    }

    #[test]
    fn highlight_splits_matches() {
        let spans = highlighted("Zoom in", "zoom", Style::default());
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].content, "Zoom");
        assert_eq!(spans[1].content, " in");
    }

    #[test]
    fn keybindings_text_contains_all_sections() {
        let t = keybindings_text();
        for (title, _) in SECTIONS {
            assert!(t.contains(title));
        }
    }
}
