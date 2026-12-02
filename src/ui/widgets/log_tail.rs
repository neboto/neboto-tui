//! Live CloudWatch Logs tail, rendered **in the detail pane** (the canonical
//! "rich detail-pane view + `Z` full-width" pattern, like the S3 object browser
//! and metrics overlays). A background loop polls `filter_log_events` and sends
//! `LogTailBatch` events; this view appends them.
//!
//! The pane has a cursor on one **event** (a record plus its continuation
//! rows — a stack trace or pretty JSON is one event). While following, the
//! cursor sits on the newest event and the view pins to the bottom; moving
//! up pauses there, and moving back onto the newest event (or `G` / `f`)
//! resumes. `⏎` opens the event in full, `V` marks a range, `y` copies the
//! event (or range) and `Y` the whole buffer.

use crate::aws::services::cloudwatch::{LogSearchRange, LogTailLine};
use crate::theme;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Frame;
use std::cell::Cell;
use std::ops::Range;

/// Keep the buffer bounded — a chatty service would grow it without limit.
const MAX_LINES: usize = 10_000;

/// Whether the pane is a live tail or a one-shot historical search. Both render
/// identically; only the header/footer chrome and the input handling differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogPaneMode {
    #[default]
    Tail,
    Search,
}

/// How loud an event is, read from its text (see `event_level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
}

/// The event `⏎` opened, copied out of the buffer so trimming the buffer
/// under it (the 10k cap) can't pull it away.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpandedEvent {
    pub ts: String,
    pub stream: String,
    /// The event's text, JSON laid out over lines (`pretty_message`).
    pub text: String,
    /// What `y` copies: the event as the pane shows it.
    pub copy: String,
    pub level: Option<Level>,
}

/// The filtered buffer split into events: `indices` are the lines that pass
/// the filter (into `lines`), each `events` entry a range of `indices`.
pub struct EventView {
    pub indices: Vec<usize>,
    pub events: Vec<Range<usize>>,
}

impl EventView {
    /// The buffer index of event `e`'s first line.
    pub fn head(&self, e: usize) -> usize {
        self.indices[self.events[e].start]
    }

    /// The event holding buffer line `abs` — or, when that line is filtered
    /// out, the nearest one above it.
    pub fn event_at(&self, abs: usize) -> usize {
        self.events.partition_point(|r| self.indices[r.start] <= abs).saturating_sub(1)
    }

    pub fn last(&self) -> Option<usize> {
        self.events.len().checked_sub(1)
    }
}

#[derive(Debug, Clone, Default)]
pub struct LogTailState {
    pub visible: bool,
    pub title: String,
    pub lines: Vec<LogTailLine>,
    /// The selected event, as the buffer index of a line in it (its head).
    /// Only read while paused — following, the cursor is the newest event.
    pub cursor: usize,
    /// `V`: the other end of a marked range of events (a buffer index).
    pub anchor: Option<usize>,
    /// Buffer index of the first event the renderer drew last frame. Paused,
    /// the view keeps it until the cursor leaves the screen. A `Cell`
    /// because widgets render from `&App` (the `click_regions` pattern).
    pub top: Cell<usize>,
    /// The body's size last frame, so paging moves by a real screenful.
    pub view_rows: Cell<usize>,
    pub view_width: Cell<usize>,
    /// Follow the newest event. Cleared by moving up, `f`, `V`, a click.
    pub follow: bool,
    /// Events that arrived while paused (the header's `+N new`).
    pub new_while_paused: usize,
    pub filter: String,
    pub filter_active: bool,
    pub error: Option<String>,
    /// Transient status (e.g. "copied"), shown in the header.
    pub message: Option<String>,
    /// Wrap long lines onto continuation rows (hanging indent under the
    /// message column) instead of clipping at the pane edge. Seeded from
    /// `App.log_wrap` on open; `w` toggles.
    pub wrap: bool,
    /// `⏎`: one event shown in full, in place of the list.
    pub expanded: Option<ExpandedEvent>,
    pub expand_scroll: usize,
    /// The furthest `expand_scroll` can go, from the last frame.
    pub expand_max: Cell<usize>,

    // ── Search mode ──
    pub mode: LogPaneMode,
    /// The log group + streams the pane is bound to (so search can re-run and
    /// the tail can flip to search without re-resolving). Empty for tail sources
    /// whose group is resolved asynchronously (ECS/NFW/CodeBuild).
    pub group: String,
    pub streams: Vec<String>,
    /// The CloudWatch Logs filter pattern being edited / last run.
    pub query: String,
    pub query_active: bool,
    pub range: LogSearchRange,
    /// A search request is in flight.
    pub searching: bool,
    /// The last search hit the result cap (so results are incomplete).
    pub capped: bool,
}

impl LogTailState {
    pub fn open(title: String) -> Self {
        Self {
            visible: true,
            title,
            follow: true,
            view_rows: Cell::new(20),
            view_width: Cell::new(80),
            ..Self::default()
        }
    }

    /// Open the pane in search mode bound to a specific log group + streams.
    pub fn open_search(title: String, group: String, streams: Vec<String>) -> Self {
        Self {
            mode: LogPaneMode::Search,
            group,
            streams,
            searching: true,
            ..Self::open(title)
        }
    }

    /// Indices (into `lines`) that pass the current filter.
    pub fn filtered(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.lines.len()).collect();
        }
        let needle = self.filter.to_lowercase();
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.message.to_lowercase().contains(&needle)
                    || l.stream.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The filtered buffer grouped into events. A continuation row joins the
    /// event above only when that row's line is also shown; a filter that
    /// keeps a stack-trace line but not its head makes it its own event.
    pub fn event_view(&self) -> EventView {
        let indices = self.filtered();
        let mut events = Vec::new();
        let mut start = 0;
        for k in 1..indices.len() {
            if !self.lines[indices[k]].continuation || indices[k] != indices[k - 1] + 1 {
                events.push(start..k);
                start = k;
            }
        }
        if !indices.is_empty() {
            events.push(start..indices.len());
        }
        EventView { indices, events }
    }

    /// The selected event (index into `v.events`); `None` while empty.
    pub fn selected_event(&self, v: &EventView) -> Option<usize> {
        let last = v.last()?;
        Some(if self.follow { last } else { v.event_at(self.cursor).min(last) })
    }

    /// The marked `V` range, inclusive, in event indices.
    pub fn marked(&self, v: &EventView) -> Option<(usize, usize)> {
        let a = v.event_at(self.anchor?);
        let c = self.selected_event(v)?;
        Some((a.min(c), a.max(c)))
    }

    pub fn append(&mut self, mut batch: Vec<LogTailLine>) {
        if batch.is_empty() {
            return;
        }
        if !self.follow {
            self.new_while_paused += batch.iter().filter(|l| !l.continuation).count();
        }
        self.lines.append(&mut batch);
        if self.lines.len() > MAX_LINES {
            // Everything that points into the buffer shifts with it.
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(0..drop);
            self.cursor = self.cursor.saturating_sub(drop);
            self.anchor = self.anchor.map(|a| a.saturating_sub(drop));
            self.top.set(self.top.get().saturating_sub(drop));
        }
    }

    /// Back to the newest event, following. Drops a `V` mark.
    pub fn resume(&mut self) {
        self.follow = true;
        self.anchor = None;
        self.new_while_paused = 0;
    }

    /// Stop following, the cursor staying on the event it's on.
    pub fn pause(&mut self) {
        if self.follow {
            let v = self.event_view();
            self.follow = false;
            self.new_while_paused = 0;
            self.cursor = v.last().map_or(0, |e| v.head(e));
        }
    }

    /// Put the cursor on event `e`. Landing on the newest event resumes
    /// following only when moving down into it (`may_resume`) and no range
    /// is marked — `k` or a click never starts the view moving.
    fn place(&mut self, v: &EventView, e: usize, may_resume: bool) {
        let Some(last) = v.last() else {
            self.follow = false;
            return;
        };
        let e = e.min(last);
        if may_resume && e == last && self.anchor.is_none() {
            self.resume();
        } else {
            if self.follow {
                self.new_while_paused = 0;
            }
            self.follow = false;
            self.cursor = v.head(e);
        }
    }

    /// `j` / `k`: one event down or up.
    pub fn move_by(&mut self, delta: isize) {
        let v = self.event_view();
        let Some(cur) = self.selected_event(&v) else {
            if delta < 0 {
                self.follow = false;
            }
            return;
        };
        let last = v.last().unwrap_or(0) as isize;
        let e = (cur as isize + delta).clamp(0, last) as usize;
        self.place(&v, e, delta > 0);
    }

    /// Move the cursor about `rows` screen rows down (`dir` 1) or up (-1),
    /// counting wrapped rows — `Ctrl-D`/`Ctrl-U` pass half the body, the
    /// page keys all of it.
    pub fn page(&mut self, dir: isize, rows: usize) {
        let v = self.event_view();
        let Some(mut e) = self.selected_event(&v) else {
            if dir < 0 {
                self.follow = false;
            }
            return;
        };
        let last = v.last().unwrap_or(0);
        let width = self.view_width.get();
        let mut moved = 0;
        while moved < rows.max(1) {
            if dir < 0 {
                if e == 0 {
                    break;
                }
                e -= 1;
            } else {
                if e >= last {
                    break;
                }
                e += 1;
            }
            moved += self.event_rows(&v, e, width);
        }
        self.place(&v, e, dir > 0);
    }

    pub fn goto_top(&mut self) {
        let v = self.event_view();
        self.place(&v, 0, false);
    }

    /// `G`: the newest event. Following again — unless a `V` range is
    /// marked, which then runs to the bottom and stays put (`gg V G`
    /// marks everything).
    pub fn goto_bottom(&mut self) {
        if self.anchor.is_none() {
            return self.resume();
        }
        let v = self.event_view();
        if let Some(last) = v.last() {
            self.place(&v, last, false);
        }
    }

    /// A click on event `e`: select it, pausing.
    pub fn select_event(&mut self, e: usize) {
        let v = self.event_view();
        self.place(&v, e, false);
    }

    /// `V`: mark a range from here, or drop the mark.
    pub fn toggle_mark(&mut self) {
        if self.anchor.take().is_some() {
            return;
        }
        self.pause();
        let v = self.event_view();
        self.anchor = self.selected_event(&v).map(|e| v.head(e));
    }

    /// The selected event — or the marked range — as plain text, plus how
    /// many events that is.
    pub fn selection_text(&self) -> Option<(String, usize)> {
        let v = self.event_view();
        let (lo, hi) = self.marked(&v).or_else(|| self.selected_event(&v).map(|e| (e, e)))?;
        let text = (lo..=hi)
            .flat_map(|e| v.indices[v.events[e].clone()].iter())
            .map(|&i| plain_line(&self.lines[i]))
            .collect::<Vec<_>>()
            .join("\n");
        Some((text, hi - lo + 1))
    }

    /// `⏎`: open the selected event in full.
    pub fn expand_selected(&mut self) {
        let v = self.event_view();
        let Some(e) = self.selected_event(&v) else { return };
        let lines: Vec<&LogTailLine> = v.indices[v.events[e].clone()].iter().map(|&i| &self.lines[i]).collect();
        let message = lines.iter().map(|l| l.message.as_str()).collect::<Vec<_>>().join("\n");
        self.expanded = Some(ExpandedEvent {
            ts: lines[0].ts.clone(),
            stream: lines[0].stream.clone(),
            text: pretty_message(&message),
            copy: lines.iter().map(|l| plain_line(l)).collect::<Vec<_>>().join("\n"),
            level: event_level(&lines[0].message),
        });
        self.expand_scroll = 0;
    }

    pub fn expand_scroll_by(&mut self, delta: isize) {
        let max = self.expand_max.get() as isize;
        self.expand_scroll = (self.expand_scroll as isize + delta).clamp(0, max) as usize;
    }

    /// Screen rows event `e` takes at `width`.
    fn event_rows(&self, v: &EventView, e: usize, width: usize) -> usize {
        v.indices[v.events[e].clone()]
            .iter()
            .map(|&i| line_row_count(&self.lines[i], width, self.wrap))
            .sum()
    }

    /// The first event to draw while following: enough events, counted
    /// bottom-up by wrapped rows, to fill `viewport` with the newest last.
    fn follow_top(&self, v: &EventView, viewport: usize, width: usize) -> usize {
        let mut rows = 0;
        let mut e = v.events.len();
        while e > 0 && rows < viewport {
            e -= 1;
            rows += self.event_rows(v, e, width);
        }
        e
    }

    /// The first event to draw while paused: last frame's, moved only as far
    /// as it takes to keep the cursor's event on screen, and pulled up when
    /// the events below it no longer fill the body.
    fn paused_top(&self, v: &EventView, sel: usize, viewport: usize, width: usize) -> usize {
        let rows = |e| self.event_rows(v, e, width);
        let mut top = v.event_at(self.top.get()).min(sel);
        let mut used: usize = (top..=sel).map(rows).sum();
        while used > viewport && top < sel {
            used -= rows(top);
            top += 1;
        }
        let mut below = 0;
        for e in top..v.events.len() {
            below += rows(e);
            if below >= viewport {
                return top;
            }
        }
        while top > 0 && below + rows(top - 1) <= viewport {
            top -= 1;
            below += rows(top);
        }
        top
    }
}

/// A buffer line as plain text, the way copy and `$EDITOR` get it. A
/// continuation row carries only its text, so a copied stack trace keeps its
/// own indentation.
pub fn plain_line(l: &LogTailLine) -> String {
    if l.continuation {
        l.message.clone()
    } else if l.stream.is_empty() {
        format!("{} {}", l.ts, l.message)
    } else {
        format!("{} [{}] {}", l.ts, l.stream, l.message)
    }
}

/// How loud an event is: a structured `level` / `severity` field when there
/// is one (JSON or logfmt), else an upper-case level word (`ERROR`, `[WARN]`,
/// a Python `Traceback`). Upper-case only, so prose like "0 errors" stays
/// plain; the more severe word wins.
pub fn event_level(msg: &str) -> Option<Level> {
    let head: String = msg.chars().take(400).collect();
    let word_level = |w: &str| match w {
        "error" | "err" | "fatal" | "critical" | "crit" | "panic" | "emerg" | "alert" => Some(Level::Error),
        "warn" | "warning" => Some(Level::Warn),
        _ => None,
    };
    let lower = head.to_ascii_lowercase();
    for key in ["\"level\":", "\"severity\":", "\"levelname\":", "\"loglevel\":", "level="] {
        if let Some(p) = lower.find(key) {
            let rest = lower[p + key.len()..].trim_start().trim_start_matches('"');
            let word: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            if let Some(l) = word_level(&word) {
                return Some(l);
            }
        }
    }
    let mut found = None;
    for w in head.split(|c: char| !c.is_ascii_alphanumeric()) {
        match w {
            "ERROR" | "FATAL" | "CRITICAL" | "PANIC" | "Traceback" => return Some(Level::Error),
            "WARN" | "WARNING" => found = Some(Level::Warn),
            _ => {}
        }
    }
    found
}

/// An event's text with JSON laid out over lines: the whole message when it
/// is JSON, or the JSON object after a prefix (`<time> <request id> INFO
/// {…}`, the Lambda shape). Anything else comes back as it was.
pub fn pretty_message(msg: &str) -> String {
    let t = msg.trim();
    let pretty = |s: &str| {
        serde_json::from_str::<serde_json::Value>(s)
            .ok()
            .filter(|v| v.is_object() || v.is_array())
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
    };
    if let Some(p) = pretty(t) {
        return p;
    }
    if let Some(i) = t.find('{').filter(|&i| i > 0) {
        if let Some(p) = pretty(&t[i..]) {
            return format!("{}\n{p}", t[..i].trim_end());
        }
    }
    msg.to_string()
}

/// Columns the timestamp/stream prefix occupies (continuation rows of a
/// multi-line event pad the same timestamp width, so both shapes share it).
fn prefix_width(l: &LogTailLine) -> usize {
    let mut w = l.ts.chars().count() + 1;
    if !l.continuation && !l.stream.is_empty() {
        w += l.stream.chars().count() + 3; // "[…] "
    }
    w
}

/// Screen rows this line occupies at `width` — 1 when clipping; with wrap on,
/// wrapped rows hang under the message column so every chunk gets the same
/// available width.
fn line_row_count(l: &LogTailLine, width: usize, wrap: bool) -> usize {
    if !wrap {
        return 1;
    }
    let avail = width.saturating_sub(prefix_width(l)).max(1);
    let msg = l.message.chars().count();
    if msg <= avail { 1 } else { msg.div_ceil(avail) }
}

fn level_style(level: Option<Level>) -> Style {
    Style::default().fg(match level {
        Some(Level::Error) => theme::error(),
        Some(Level::Warn) => theme::warning(),
        None => theme::text_primary(),
    })
}

/// Render one buffer line into screen rows. Clipping mode emits a single
/// row; wrap mode chunks the message at the available width and indents
/// wrapped rows to the message column (hanging indent — the same visual
/// convention multi-line events already use for their continuation rows, so
/// a wrapped record reads as one block).
fn push_line_rows(rows: &mut Vec<Line<'static>>, l: &LogTailLine, width: usize, wrap: bool, level: Option<Level>) {
    let mut first = if l.continuation {
        vec![Span::raw(" ".repeat(l.ts.chars().count() + 1))]
    } else {
        vec![Span::styled(format!("{} ", l.ts), Style::default().fg(theme::text_dim()))]
    };
    if !l.continuation && !l.stream.is_empty() {
        first.push(Span::styled(format!("[{}] ", l.stream), Style::default().fg(theme::accent())));
    }
    let msg_style = level_style(level);
    let pw = prefix_width(l);
    let avail = width.saturating_sub(pw).max(1);
    if !wrap || l.message.chars().count() <= avail {
        first.push(Span::styled(l.message.clone(), msg_style));
        rows.push(Line::from(first));
        return;
    }
    let chars: Vec<char> = l.message.chars().collect();
    for (n, chunk) in chars.chunks(avail).enumerate() {
        let text: String = chunk.iter().collect();
        if n == 0 {
            let mut spans = std::mem::take(&mut first);
            spans.push(Span::styled(text, msg_style));
            rows.push(Line::from(spans));
        } else {
            rows.push(Line::from(vec![Span::raw(" ".repeat(pw)), Span::styled(text, msg_style)]));
        }
    }
}

/// Paint a row with a selection bar, padded to the full width so the bar
/// reads as a bar and not a highlight on the text alone.
fn bar(line: Line<'static>, style: Style, width: usize) -> Line<'static> {
    let used = line.width();
    let mut spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|s| {
            let st = s.style.patch(style);
            s.style(st)
        })
        .collect();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), style));
    }
    Line::from(spans)
}

pub fn render_log_tail(app: &crate::app::App, area: Rect, frame: &mut Frame) {
    app.popup_hits.borrow_mut().record_area(area);
    let st = &app.log_tail;

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme::border_dim()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // header
            Constraint::Min(0),    // body
            Constraint::Length(1), // footer / filter
        ])
        .split(inner);

    let v = st.event_view();
    render_header(app, &v, chunks[0], frame);

    let body_area = chunks[1];
    let viewport = body_area.height as usize;
    let width = body_area.width as usize;
    st.view_rows.set(viewport);
    st.view_width.set(width);

    if let Some(ex) = &st.expanded {
        render_expanded(st, ex, body_area, frame);
    } else {
        render_events(app, &v, body_area, frame);
    }
    render_footer(st, chunks[2], frame);
}

/// Header: mode badge · title · counts · window/pattern · transient message.
fn render_header(app: &crate::app::App, v: &EventView, area: Rect, frame: &mut Frame) {
    let st = &app.log_tail;
    let search_mode = st.mode == LogPaneMode::Search;
    let badge_style = |bg: Color| Style::default().fg(Color::Black).bg(bg).add_modifier(Modifier::BOLD);
    let badge = if search_mode {
        Span::styled(" 🔍 SEARCH ", badge_style(theme::accent()))
    } else if st.follow {
        Span::styled(" ● LIVE ", badge_style(theme::success()))
    } else {
        Span::styled(" ❚❚ PAUSED ", badge_style(theme::warning()))
    };
    let mut header = vec![
        badge,
        Span::raw(" "),
        Span::styled(st.title.clone(), Style::default().fg(theme::aws_orange()).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {} lines", st.lines.len()), Style::default().fg(theme::text_dim())),
    ];
    // The transient message goes first so a narrow pane doesn't clip it.
    if let Some(m) = &st.message {
        header.push(Span::styled(format!("  ✓ {m}"), Style::default().fg(theme::success()).add_modifier(Modifier::BOLD)));
    }
    if !search_mode && !st.follow && st.new_while_paused > 0 {
        header.push(Span::styled(
            format!("  ▼ +{} new", st.new_while_paused),
            Style::default().fg(theme::warning()).add_modifier(Modifier::BOLD),
        ));
    }
    if st.wrap {
        header.push(Span::styled("  · wrap", Style::default().fg(theme::accent())));
    }
    if let Some((lo, hi)) = st.marked(v) {
        header.push(Span::styled(
            format!("  · {} events selected (y copies)", hi - lo + 1),
            Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD),
        ));
    }
    if !search_mode {
        // The lookback window the tail is seeded from (console-style).
        header.push(Span::styled(format!("  · last {}", st.range.label()), Style::default().fg(theme::accent())));
    }
    if search_mode {
        let pat = if st.query.is_empty() { "(all)" } else { st.query.as_str() };
        header.push(Span::styled(format!("  pattern: {pat}"), Style::default().fg(theme::warning())));
        header.push(Span::styled(format!("  range: {}", st.range.label()), Style::default().fg(theme::accent())));
        if st.searching {
            header.push(Span::styled(
                format!("  {} searching…", theme::spinner(app.tick_count)),
                Style::default().fg(theme::warning()),
            ));
        } else if st.capped {
            header.push(Span::styled("  ⚠ capped", Style::default().fg(theme::warning())));
        }
    }
    if !st.filter.is_empty() {
        header.push(Span::styled(
            format!("  /{}  ({} match)", st.filter, v.indices.len()),
            Style::default().fg(theme::warning()),
        ));
    }
    if let Some(e) = &st.error {
        header.push(Span::styled(format!("   ⚠ {e}"), Style::default().fg(theme::error())));
    }
    frame.render_widget(Paragraph::new(Line::from(header)), area);
}

/// The event list: newest at the bottom, the cursor's event under a bar.
fn render_events(app: &crate::app::App, v: &EventView, area: Rect, frame: &mut Frame) {
    let st = &app.log_tail;
    let viewport = area.height as usize;
    let width = area.width as usize;
    let Some(sel) = st.selected_event(v) else {
        let empty = match st.mode {
            LogPaneMode::Search if st.searching => "  Searching…",
            LogPaneMode::Search => "  No matching events in range — edit the pattern (/) or widen the range (⇥)",
            LogPaneMode::Tail => "  Waiting for log events…",
        };
        frame.render_widget(Paragraph::new(Line::styled(empty, Style::default().fg(theme::text_dim()))), area);
        st.top.set(0);
        return;
    };
    // Following, the top is computed bottom-up by wrapped row count, so the
    // newest record stays fully visible (Paragraph::wrap anchors to the top
    // and would clip exactly the rows a tail exists to show).
    let first = if st.follow {
        st.follow_top(v, viewport, width)
    } else {
        st.paused_top(v, sel, viewport, width)
    };
    st.top.set(v.head(first));
    let marked = st.marked(v);

    let mut rows: Vec<(Line<'static>, usize)> = Vec::with_capacity(viewport + 4);
    let mut buf = Vec::new();
    for e in first..v.events.len() {
        let lines = &v.indices[v.events[e].clone()];
        let level = event_level(&st.lines[lines[0]].message);
        // A marked range is painted like the cursor, as the DynamoDB item
        // view's `V` is — the dim bar all but vanishes on dark themes.
        let in_range = marked.is_some_and(|(lo, hi)| (lo..=hi).contains(&e));
        let style = (e == sel || in_range).then(|| theme::selection_style(true));
        for &i in lines {
            push_line_rows(&mut buf, &st.lines[i], width, st.wrap, level);
        }
        for line in buf.drain(..) {
            rows.push((style.map_or(line.clone(), |s| bar(line, s, width)), e));
        }
        if !st.follow && rows.len() >= viewport {
            break;
        }
    }
    if st.follow && rows.len() > viewport {
        // Keep the newest rows (a partial first event shows its tail).
        rows = rows.split_off(rows.len() - viewport);
    } else {
        rows.truncate(viewport);
    }

    // Each drawn row is a click target for its event.
    app.popup_hits.borrow_mut().rows = rows
        .iter()
        .enumerate()
        .map(|(k, (_, e))| (*e, Rect { x: area.x, y: area.y + k as u16, width: area.width, height: 1 }))
        .collect();
    let body: Vec<Line> = rows.into_iter().map(|(l, _)| l).collect();
    frame.render_widget(Paragraph::new(body), area);
}

/// `⏎`: one event in full — its time and stream, then the text with JSON
/// laid out, wrapped at the pane width.
fn render_expanded(st: &LogTailState, ex: &ExpandedEvent, area: Rect, frame: &mut Frame) {
    let width = (area.width as usize).max(1);
    let mut rows: Vec<Line<'static>> = Vec::new();
    let mut head = vec![Span::styled(format!(" {}", ex.ts), Style::default().fg(theme::text_dim()))];
    if !ex.stream.is_empty() {
        head.push(Span::styled(format!("  [{}]", ex.stream), Style::default().fg(theme::accent())));
    }
    rows.push(Line::from(head));
    rows.push(Line::default());
    let style = level_style(ex.level);
    let avail = width.saturating_sub(1).max(1);
    for line in ex.text.lines() {
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            rows.push(Line::default());
        }
        for chunk in chars.chunks(avail) {
            rows.push(Line::from(Span::styled(format!(" {}", chunk.iter().collect::<String>()), style)));
        }
    }
    let max = rows.len().saturating_sub(area.height as usize);
    st.expand_max.set(max);
    let scroll = st.expand_scroll.min(max);
    let body: Vec<Line> = rows.into_iter().skip(scroll).collect();
    frame.render_widget(Paragraph::new(body), area);
}

/// Footer: the pattern/filter input line, or key hints.
fn render_footer(st: &LogTailState, area: Rect, frame: &mut Frame) {
    let warn = Style::default().fg(theme::warning());
    let dim = Style::default().fg(theme::text_dim());
    let hints = |pairs: &[(&'static str, &'static str)]| {
        let mut spans = vec![Span::raw("  ")];
        for (k, d) in pairs {
            spans.push(Span::styled(*k, warn));
            spans.push(Span::styled(format!(" {d}  "), dim));
        }
        Line::from(spans)
    };
    let footer = if st.query_active {
        Line::from(vec![
            Span::styled("  pattern ", Style::default().fg(theme::accent())),
            Span::styled("❯ ", warn),
            Span::styled(st.query.clone(), Style::default().fg(theme::text_primary())),
            Span::styled("█", warn),
            Span::styled("   ⏎ run · Esc cancel", dim),
        ])
    } else if st.filter_active {
        Line::from(vec![
            Span::styled("  /", warn),
            Span::styled(st.filter.clone(), Style::default().fg(theme::text_primary())),
            Span::styled("█", warn),
            Span::styled("   Esc clear", dim),
        ])
    } else if st.expanded.is_some() {
        hints(&[("j/k", "scroll"), ("y", "copy"), ("Z", "width"), ("Esc", "back")])
    } else if st.mode == LogPaneMode::Search {
        hints(&[
            ("j/k", "move"),
            ("⏎", "open"),
            ("V", "mark"),
            ("y/Y", "copy/all"),
            ("/", "pattern"),
            ("⇥", "range"),
            ("r", "re-run"),
            ("e", "editor"),
            ("w", "wrap"),
            ("Z", "width"),
            ("Esc", "close"),
        ])
    } else {
        hints(&[
            ("j/k", "move"),
            ("⏎", "open"),
            ("f", if st.follow { "pause" } else { "follow" }),
            ("V", "mark"),
            ("y/Y", "copy/all"),
            ("[/]", "window"),
            ("/", "filter"),
            ("s", "search"),
            ("c", "clear"),
            ("e", "editor"),
            ("w", "wrap"),
            ("Z", "width"),
            ("Esc", "stop"),
        ])
    };
    frame.render_widget(Paragraph::new(footer), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ts: &str, msg: &str) -> LogTailLine {
        LogTailLine { ts_ms: 0, ts: ts.into(), stream: "s".into(), message: msg.into(), continuation: false }
    }

    fn cont(msg: &str) -> LogTailLine {
        LogTailLine { continuation: true, ..line("t", msg) }
    }

    /// Three events: a one-liner, a stack trace (head + two rows), a one-liner.
    fn state() -> LogTailState {
        let mut st = LogTailState::open("t".into());
        st.append(vec![line("1", "a"), line("2", "boom"), cont("  at x"), cont("  at y"), line("3", "c")]);
        st
    }

    #[test]
    fn continuation_rows_belong_to_their_event() {
        let v = state().event_view();
        assert_eq!(v.events, vec![0..1, 1..4, 4..5]);
        assert_eq!(v.event_at(3), 1, "a stack-trace row selects its head's event");
    }

    #[test]
    fn moving_up_pauses_and_moving_back_down_resumes() {
        let mut st = state();
        st.move_by(-1);
        assert!(!st.follow);
        assert_eq!(st.cursor, 1, "up from the newest lands on the stack trace's head");
        st.append(vec![line("4", "d")]);
        assert_eq!(st.new_while_paused, 1);
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), Some(1), "new lines don't move a paused cursor");
        st.move_by(1);
        st.move_by(1);
        assert!(st.follow, "down onto the newest event follows again");
        st.move_by(-9);
        st.move_by(-1);
        assert_eq!((st.cursor, st.follow), (0, false), "k at the top stays paused on it");
    }

    #[test]
    fn a_mark_stays_paused_at_the_bottom_and_copies_the_range() {
        let mut st = state();
        st.move_by(-1);
        st.toggle_mark();
        st.move_by(1);
        assert!(!st.follow, "a marked range doesn't start following");
        let (text, n) = st.selection_text().unwrap();
        assert_eq!(n, 2);
        assert_eq!(text, "2 [s] boom\n  at x\n  at y\n3 [s] c");
    }

    #[test]
    fn gg_v_g_marks_everything() {
        let mut st = state();
        st.goto_top();
        st.toggle_mark();
        st.goto_bottom();
        assert!(!st.follow && st.anchor.is_some(), "G keeps the mark");
        assert_eq!(st.selection_text().unwrap().1, 3);
        st.anchor = None;
        st.goto_bottom();
        assert!(st.follow, "without a mark, G follows again");
    }

    #[test]
    fn trimming_the_buffer_keeps_the_cursor_on_its_event() {
        let mut st = LogTailState::open("t".into());
        st.append((0..MAX_LINES).map(|i| line("t", &i.to_string())).collect());
        st.select_event(500);
        st.append((0..10).map(|i| line("t", &format!("new {i}"))).collect());
        let v = st.event_view();
        let e = st.selected_event(&v).unwrap();
        assert_eq!(st.lines[v.head(e)].message, "500");
    }

    #[test]
    fn paging_moves_by_the_body_height() {
        let mut st = LogTailState::open("t".into());
        st.append((0..100).map(|i| line("t", &i.to_string())).collect());
        st.view_rows.set(30);
        st.page(-1, 30);
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), Some(69));
        st.page(1, 15);
        st.page(1, 15);
        assert!(st.follow, "paging back down to the newest event follows again");
    }

    #[test]
    fn levels_come_from_structured_fields_or_upper_case_words() {
        assert_eq!(event_level(r#"{"level":"error","msg":"x"}"#), Some(Level::Error));
        assert_eq!(event_level("ts=1 level=warn msg=slow"), Some(Level::Warn));
        assert_eq!(event_level("[ERROR] 2024 Runtime.Handler"), Some(Level::Error));
        assert_eq!(event_level("WARN then ERROR"), Some(Level::Error), "the louder word wins");
        assert_eq!(event_level("Traceback (most recent call last):"), Some(Level::Error));
        assert_eq!(event_level("processed 3 items, 0 errors"), None);
    }

    #[test]
    fn json_is_laid_out_even_after_a_prefix() {
        assert_eq!(pretty_message(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_message(r#"2024 abc INFO {"a":1}"#), "2024 abc INFO\n{\n  \"a\": 1\n}");
        assert_eq!(pretty_message("plain {not json"), "plain {not json");
    }

    #[test]
    fn expand_copies_the_event_out_of_the_buffer() {
        let mut st = state();
        st.select_event(1);
        st.expand_selected();
        let ex = st.expanded.clone().unwrap();
        assert_eq!(ex.text, "boom\n  at x\n  at y");
        assert_eq!(ex.copy, "2 [s] boom\n  at x\n  at y");
    }
}
