use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::domain::FileEntry;

use super::host::Host;

const MAX_SEARCH_MATCHES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Terminal,
    Sftp,
    Rdp,
}

#[derive(Clone, Copy, Debug)]
pub struct SftpColumnWidths {
    pub perm: f32,
    pub owner: f32,
    pub size: f32,
    pub date: f32,
}

impl Default for SftpColumnWidths {
    fn default() -> Self {
        Self {
            perm: 90.0,
            owner: 72.0,
            size: 62.0,
            date: 140.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpSortColumn {
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpSortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SftpSort {
    pub column: SftpSortColumn,
    pub direction: SftpSortDirection,
}

impl Default for SftpSort {
    fn default() -> Self {
        Self {
            column: SftpSortColumn::Name,
            direction: SftpSortDirection::Ascending,
        }
    }
}

impl SftpSort {
    pub fn toggle(&mut self, column: SftpSortColumn) {
        if self.column == column {
            self.direction = match self.direction {
                SftpSortDirection::Ascending => SftpSortDirection::Descending,
                SftpSortDirection::Descending => SftpSortDirection::Ascending,
            };
        } else {
            self.column = column;
            self.direction = SftpSortDirection::Ascending;
        }
    }
}

#[derive(Clone, Debug)]
pub struct SessionTab {
    pub id: u64,
    pub session_uid: String,
    pub kind: TabKind,
    pub host_id: u64,
    pub title: String,
    pub input: String,
    pub last_command: String,
    pub cwd: String,
    pub pending_cd: Option<String>,
    pub local_cwd: String,
    pub remote_cwd: String,
    pub left_host_id: Option<u64>,
    pub left_session_id: Option<u64>,
    pub left_loading: bool,
    pub left_request_path: String,
    pub local_path_input: String,
    pub remote_path_input: String,
    pub local_path_suggestions: Vec<String>,
    pub remote_path_suggestions: Vec<String>,
    pub local_rename: Option<SftpRename>,
    pub remote_rename: Option<SftpRename>,
    pub local_rename_pending: Option<(String, std::time::Instant)>,
    pub remote_rename_pending: Option<(String, std::time::Instant)>,
    pub local_selected: Vec<String>,
    pub remote_selected: Vec<String>,
    pub local_anchor: Option<usize>,
    pub remote_anchor: Option<usize>,
    pub local_columns: SftpColumnWidths,
    pub remote_columns: SftpColumnWidths,
    pub local_sort: SftpSort,
    pub remote_sort: SftpSort,
    pub sync_browse: bool,
    pub follow_terminal: bool,
    pub followed_cwd: String,
    pub scroll_to_bottom: bool,
    pub local_entries: Vec<FileEntry>,
    pub remote_entries: Vec<FileEntry>,
    pub remote_loading: bool,
    pub local_error: Option<String>,
    pub remote_error: Option<String>,
    pub remote_request_path: String,
    pub terminal: TerminalBuffer,
    pub terminal_selection: Option<TerminalSelection>,
    pub terminal_search: TerminalSearch,
}

impl SessionTab {
    pub fn terminal(id: u64, host: &Host) -> Self {
        Self {
            id,
            session_uid: new_session_uid(),
            kind: TabKind::Terminal,
            host_id: host.id,
            title: host.name.clone(),
            input: String::new(),
            last_command: String::new(),
            cwd: "~".to_owned(),
            pending_cd: None,
            local_cwd: "~".to_owned(),
            remote_cwd: "/".to_owned(),
            left_host_id: None,
            left_session_id: None,
            left_loading: false,
            left_request_path: String::new(),
            local_path_input: "~".to_owned(),
            remote_path_input: "/".to_owned(),
            local_path_suggestions: Vec::new(),
            remote_path_suggestions: Vec::new(),
            local_rename: None,
            remote_rename: None,
            local_rename_pending: None,
            remote_rename_pending: None,
            local_selected: Vec::new(),
            remote_selected: Vec::new(),
            local_anchor: None,
            remote_anchor: None,
            local_columns: SftpColumnWidths::default(),
            remote_columns: SftpColumnWidths::default(),
            local_sort: SftpSort::default(),
            remote_sort: SftpSort::default(),
            sync_browse: false,
            follow_terminal: false,
            followed_cwd: String::new(),
            scroll_to_bottom: true,
            local_entries: Vec::new(),
            remote_entries: Vec::new(),
            remote_loading: false,
            local_error: None,
            remote_error: None,
            remote_request_path: String::new(),
            terminal: TerminalBuffer::new(36, 120),
            terminal_selection: None,
            terminal_search: TerminalSearch::default(),
        }
    }

    pub fn sftp(id: u64, host: &Host) -> Self {
        Self {
            id,
            session_uid: new_session_uid(),
            kind: TabKind::Sftp,
            host_id: host.id,
            title: host.name.clone(),
            input: String::new(),
            last_command: String::new(),
            cwd: "~".to_owned(),
            pending_cd: None,
            local_cwd: crate::local_fs::display_path(&crate::local_fs::home_dir()),
            remote_cwd: "/".to_owned(),
            left_host_id: None,
            left_session_id: None,
            left_loading: false,
            left_request_path: String::new(),
            local_path_input: crate::local_fs::display_path(&crate::local_fs::home_dir()),
            remote_path_input: String::new(),
            local_path_suggestions: Vec::new(),
            remote_path_suggestions: Vec::new(),
            local_rename: None,
            remote_rename: None,
            local_rename_pending: None,
            remote_rename_pending: None,
            local_selected: Vec::new(),
            remote_selected: Vec::new(),
            local_anchor: None,
            remote_anchor: None,
            local_columns: SftpColumnWidths::default(),
            remote_columns: SftpColumnWidths::default(),
            local_sort: SftpSort::default(),
            remote_sort: SftpSort::default(),
            sync_browse: false,
            follow_terminal: true,
            followed_cwd: String::new(),
            scroll_to_bottom: false,
            local_entries: Vec::new(),
            remote_entries: Vec::new(),
            remote_loading: false,
            local_error: None,
            remote_error: None,
            remote_request_path: String::new(),
            terminal: TerminalBuffer::new(36, 120),
            terminal_selection: None,
            terminal_search: TerminalSearch::default(),
        }
    }

    pub fn rdp(id: u64, host: &Host) -> Self {
        let mut tab = Self::terminal(id, host);
        tab.kind = TabKind::Rdp;
        tab
    }
}

fn new_session_uid() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}", std::process::id())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSelection {
    pub anchor_row: u16,
    pub anchor_col: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
}

impl TerminalSelection {
    pub fn ordered(self) -> ((u16, u16), (u16, u16)) {
        let anchor = (self.anchor_row, self.anchor_col);
        let cursor = (self.cursor_row, self.cursor_col);
        if anchor <= cursor {
            (anchor, cursor)
        } else {
            (cursor, anchor)
        }
    }
}

#[derive(Clone, Debug)]
pub struct SftpRename {
    pub name: String,
    pub input: String,
    pub focus_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSearchMatch {
    pub line: usize,
    pub start_col: u16,
    pub end_col: u16,
}

#[derive(Clone, Debug, Default)]
pub struct TerminalSearch {
    pub open: bool,
    pub query: String,
    pub matched_query: String,
    pub matches: Vec<TerminalSearchMatch>,
    pub current: usize,
    pub history_len: usize,
    pub generation: u64,
    pub focus_pending: bool,
    pub last_checked: f64,
}

impl SessionTab {
    pub fn search_step(&mut self, forward: bool) {
        let count = self.terminal_search.matches.len();
        if count == 0 {
            return;
        }
        let current = self.terminal_search.current.min(count - 1);
        let next = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        self.terminal_search.current = next;
        let line = self.terminal_search.matches[next].line;
        self.terminal.scroll_to_line(line);
        self.scroll_to_bottom = false;
    }
}

#[derive(Clone)]
pub struct TerminalBuffer {
    parser: Arc<Mutex<vt100::Parser>>,
    generation: Arc<AtomicU64>,
}

impl std::fmt::Debug for TerminalBuffer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TerminalBuffer")
            .field("size", &self.size())
            .finish()
    }
}

impl TerminalBuffer {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 4_000))),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn process(&self, bytes: &[u8]) {
        if let Ok(mut parser) = self.parser.lock() {
            parser.process(bytes);
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn write_text(&self, text: &str) {
        if text.contains("\r\n") {
            self.process(text.as_bytes());
        } else {
            self.process(text.replace('\n', "\r\n").as_bytes());
        }
    }

    /// Starts subsequent output on a fresh line when the previous session
    /// stopped mid-line, for example right after a shell prompt.
    pub fn ensure_new_line(&self) {
        let column = self
            .with_screen(|screen| screen.cursor_position().1)
            .unwrap_or(0);
        if column > 0 {
            self.process(b"\r\n");
        }
    }

    pub fn size(&self) -> (u16, u16) {
        self.parser
            .lock()
            .map(|parser| parser.screen().size())
            .unwrap_or((36, 120))
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        if let Ok(mut parser) = self.parser.lock() {
            parser.screen_mut().set_size(rows.max(8), cols.max(20));
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn with_screen<R>(&self, read: impl FnOnce(&vt100::Screen) -> R) -> Option<R> {
        self.parser.lock().ok().map(|parser| read(parser.screen()))
    }

    pub fn with_screen_mut<R>(&self, write: impl FnOnce(&mut vt100::Screen) -> R) -> Option<R> {
        self.parser
            .lock()
            .ok()
            .map(|mut parser| write(parser.screen_mut()))
    }

    pub fn refresh_search(&self, search: &mut TerminalSearch) -> bool {
        if !search.open {
            return false;
        }
        let generation = self.generation();
        let query_changed = search.query != search.matched_query;
        if !query_changed && search.generation == generation {
            return false;
        }
        let (matches, history_len) = self.search(&search.query);
        search.matches = matches;
        search.history_len = history_len;
        search.generation = generation;
        search.matched_query = search.query.clone();
        search.current = if search.matches.is_empty() || query_changed {
            0
        } else {
            search.current.min(search.matches.len() - 1)
        };
        if query_changed && !search.matches.is_empty() {
            let line = search.matches[search.current].line;
            self.scroll_to_line(line);
            return true;
        }
        false
    }

    pub fn search(&self, query: &str) -> (Vec<TerminalSearchMatch>, usize) {
        let needle = query.to_ascii_lowercase();
        let Ok(mut parser) = self.parser.lock() else {
            return (Vec::new(), 0);
        };
        let screen = parser.screen_mut();
        let (rows, cols) = screen.size();
        let saved_offset = screen.scrollback();
        screen.set_scrollback(usize::MAX);
        let history_len = screen.scrollback();
        screen.set_scrollback(saved_offset);
        if needle.is_empty() {
            return (Vec::new(), history_len);
        }
        let mut matches = Vec::new();
        'lines: for line in 0..history_len + usize::from(rows) {
            let row = if line < history_len {
                screen.set_scrollback(history_len - line);
                0
            } else {
                screen.set_scrollback(0);
                (line - history_len) as u16
            };
            let mut text = String::new();
            let mut columns = Vec::new();
            for col in 0..cols {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                columns.push((text.len(), col));
                let contents = cell.contents();
                if contents.is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(contents);
                }
            }
            let haystack = text.trim_end().to_ascii_lowercase();
            if haystack.is_empty() {
                continue;
            }
            for (start, matched) in haystack.match_indices(&needle) {
                let end = start + matched.len();
                matches.push(TerminalSearchMatch {
                    line,
                    start_col: byte_to_column(&columns, start),
                    end_col: byte_to_column(&columns, end.saturating_sub(1)),
                });
                if matches.len() >= MAX_SEARCH_MATCHES {
                    break 'lines;
                }
            }
        }
        screen.set_scrollback(saved_offset);
        (matches, history_len)
    }

    pub fn scroll_to_line(&self, line: usize) {
        let Ok(mut parser) = self.parser.lock() else {
            return;
        };
        let screen = parser.screen_mut();
        let (rows, _) = screen.size();
        screen.set_scrollback(usize::MAX);
        let history_len = screen.scrollback();
        if line >= history_len {
            screen.set_scrollback(0);
            return;
        }
        let target_top = line.saturating_sub(usize::from(rows / 3));
        screen.set_scrollback(history_len.saturating_sub(target_top));
    }

    pub fn clear(&self) {
        if let Ok(mut parser) = self.parser.lock() {
            let (rows, cols) = parser.screen().size();
            *parser = vt100::Parser::new(rows, cols, 4_000);
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn byte_to_column(columns: &[(usize, u16)], byte: usize) -> u16 {
    if columns.is_empty() {
        return 0;
    }
    match columns.binary_search_by_key(&byte, |(offset, _)| *offset) {
        Ok(index) => columns[index].1,
        Err(index) => columns[index.saturating_sub(1)].1,
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalBuffer, TerminalSearchMatch};

    #[test]
    fn ensure_new_line_moves_output_below_a_prompt() {
        let buffer = TerminalBuffer::new(10, 40);
        buffer.write_text("slobber@host:~$ ");
        buffer.ensure_new_line();
        assert_eq!(
            buffer.with_screen(|screen| screen.cursor_position()),
            Some((1, 0))
        );

        buffer.ensure_new_line();
        assert_eq!(
            buffer.with_screen(|screen| screen.cursor_position()),
            Some((1, 0)),
            "an empty current line must not produce extra blank lines"
        );
    }

    #[test]
    fn search_covers_screen_and_scrollback() {
        let buffer = TerminalBuffer::new(3, 20);
        buffer.process(b"alpha\r\nbeta\r\ngamma\r\ndelta");

        let (matches, history_len) = buffer.search("beta");
        assert_eq!(history_len, 1);
        assert_eq!(
            matches,
            vec![TerminalSearchMatch {
                line: 1,
                start_col: 0,
                end_col: 3,
            }]
        );

        let (matches, _) = buffer.search("ALPHA");
        assert_eq!(
            matches,
            vec![TerminalSearchMatch {
                line: 0,
                start_col: 0,
                end_col: 4,
            }]
        );
    }

    #[test]
    fn search_maps_wide_characters_to_cell_columns() {
        let buffer = TerminalBuffer::new(3, 20);
        buffer.process("你好abc".as_bytes());

        let (matches, _) = buffer.search("abc");
        assert_eq!(
            matches,
            vec![TerminalSearchMatch {
                line: 0,
                start_col: 4,
                end_col: 6,
            }]
        );

        let (matches, _) = buffer.search("好a");
        assert_eq!(
            matches,
            vec![TerminalSearchMatch {
                line: 0,
                start_col: 2,
                end_col: 4,
            }]
        );
    }

    #[test]
    fn refresh_search_reveals_the_first_match_and_tracks_output() {
        let buffer = TerminalBuffer::new(3, 20);
        buffer.process(b"alpha\r\nbeta\r\ngamma\r\ndelta");
        let mut search = super::TerminalSearch {
            open: true,
            query: "alpha".to_owned(),
            ..Default::default()
        };

        assert!(buffer.refresh_search(&mut search));
        assert_eq!(search.matches.len(), 1);
        assert_eq!(
            buffer.with_screen(|screen| screen.scrollback()),
            Some(1),
            "the match on the saved line should be revealed"
        );

        buffer.process(b"\r\nepsilon");
        assert!(!buffer.refresh_search(&mut search));
        assert_eq!(search.matches.len(), 1);
        assert_eq!(search.current, 0);
    }
}
