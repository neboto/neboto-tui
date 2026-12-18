//! Live CloudWatch Logs tail, rendered **in the detail pane** (the canonical
//! "rich detail-pane view + `Z` full-width" pattern, like the S3 object browser
//! and metrics overlays). A background loop polls `filter_log_events` and sends
//! `LogTailBatch` events; this view appends them.
//!
//! The pane has a cursor on one **event** (a record plus its continuation
//! rows — a stack trace or pretty JSON is one event). While following, the
//! cursor sits on the newest event and the view pins to the bottom; moving
//! up pauses there, and only `f` / `G` resume — moving back down to the
//! newest event stays paused (#387). `⏎` opens the event in full, `V` marks a range, `y` copies the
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
    /// While a live tail is paused: how many buffer lines it had when it
    /// paused. Only those are shown, walked and counted — a paused screen
    /// doesn't change (#387) — until `f` / `G` resume. `None` while
    /// following, and always in search mode, whose results aren't a stream.
    pub frozen_len: Option<usize>,
    pub filter: String,
    pub filter_active: bool,
    /// `/` prompt mode, toggled with `Tab`: false filters (hides lines that
    /// don't match), true finds (every event stays, matches are highlighted
    /// and `n`/`N` step between them). Sticks until the pane closes.
    pub find: bool,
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

    /// Indices (into `lines`) that pass the current filter. Find mode hides
    /// nothing: the text only highlights and steps.
    pub fn filtered(&self) -> Vec<usize> {
        let shown = &self.lines[..self.shown_len()];
        if self.filter.is_empty() || self.find {
            return (0..shown.len()).collect();
        }
        let needle = self.filter.to_lowercase();
        shown
            .iter()
            .enumerate()
            .filter(|(_, l)| Self::line_matches(l, &needle))
            .map(|(i, _)| i)
            .collect()
    }

    /// How many buffer lines are on show: all of them, except while a live
    /// tail is paused (`frozen_len`).
    pub fn shown_len(&self) -> usize {
        self.frozen_len.unwrap_or(self.lines.len()).min(self.lines.len())
    }

    /// Find mode: how many events that arrived while paused hold a match
    /// (the header's `+N new` beside the count). They join the count when
    /// the tail resumes.
    pub fn new_matches_while_paused(&self) -> usize {
        if !self.find || self.filter.is_empty() {
            return 0;
        }
        let needle = self.filter.to_lowercase();
        let mut n = 0;
        let mut in_matching_event = false;
        for l in &self.lines[self.shown_len()..] {
            if !l.continuation {
                in_matching_event = false;
            }
            if !in_matching_event && Self::line_matches(l, &needle) {
                n += 1;
                in_matching_event = true;
            }
        }
        n
    }

    /// Stop following: freeze what's on show (live tail only).
    fn stop_following(&mut self) {
        if self.follow {
            self.follow = false;
            self.new_while_paused = 0;
            if self.mode == LogPaneMode::Tail {
                self.frozen_len = Some(self.lines.len());
            }
        }
    }

    /// How many events `batch` adds to what's on screen: with a `/` filter
    /// only matching lines show, and a matching continuation row whose line
    /// above is hidden is an event of its own (as in `event_view`). So the
    /// paused `▼ +N new` counts what going live would actually show.
    fn shown_events_in(&self, batch: &[LogTailLine]) -> usize {
        let needle = (!self.filter.is_empty() && !self.find).then(|| self.filter.to_lowercase());
        let shown = |l: &LogTailLine| needle.as_deref().is_none_or(|n| Self::line_matches(l, n));
        let mut prev_shown = self.lines.last().is_some_and(shown);
        let mut n = 0;
        for l in batch {
            let s = shown(l);
            if s && (!l.continuation || !prev_shown) {
                n += 1;
            }
            prev_shown = s;
        }
        n
    }

    fn line_matches(l: &LogTailLine, needle: &str) -> bool {
        l.message.to_lowercase().contains(needle) || l.stream.to_lowercase().contains(needle)
    }

    /// Find mode with text typed: the events (indices into `v.events`) that
    /// hold a matching line, oldest first. Empty otherwise.
    pub fn match_events(&self, v: &EventView) -> Vec<usize> {
        if !self.find || self.filter.is_empty() {
            return Vec::new();
        }
        let needle = self.filter.to_lowercase();
        (0..v.events.len())
            .filter(|&e| v.indices[v.events[e].clone()].iter().any(|&i| Self::line_matches(&self.lines[i], &needle)))
            .collect()
    }

    /// `n` / `N` in find mode: the cursor to the next / previous matching
    /// event, wrapping at the ends (as the detail pane's `/` does). Pauses a
    /// live tail, as `k` does. Returns false when there is nothing to step to.
    pub fn step_match(&mut self, forward: bool) -> bool {
        let v = self.event_view();
        let m = self.match_events(&v);
        let (Some(cur), false) = (self.selected_event(&v), m.is_empty()) else {
            return false;
        };
        let next = if forward {
            m.iter().copied().find(|&e| e > cur).unwrap_or(m[0])
        } else {
            m.iter().rev().copied().find(|&e| e < cur).unwrap_or(m[m.len() - 1])
        };
        self.place(&v, next);
        true
    }

    /// `⏎` on a find (#387): reading matches, so stop the view moving. A
    /// live tail pauses on the newest match; a paused one moves to the first
    /// match at or after the cursor (wrapping), like `/` in an editor. With
    /// no matches nothing changes — a live tail keeps tailing until one
    /// arrives. Returns false when there is no match.
    pub fn settle_on_match(&mut self) -> bool {
        let v = self.event_view();
        let m = self.match_events(&v);
        let Some(&newest) = m.last() else {
            return false;
        };
        let target = match (self.follow, self.selected_event(&v)) {
            (false, Some(cur)) => m.iter().copied().find(|&e| e >= cur).unwrap_or(m[0]),
            _ => newest,
        };
        self.place(&v, target);
        true
    }

    /// `(position, total)` of find matches; position is the 1-based rank of
    /// the selected event when it is itself a match.
    pub fn match_position(&self, v: &EventView) -> (Option<usize>, usize) {
        let m = self.match_events(v);
        let pos = self
            .selected_event(v)
            .and_then(|sel| m.iter().position(|&e| e == sel))
            .map(|p| p + 1);
        (pos, m.len())
    }

    /// Whether the buffer spans more than one (UTC) day, so a time alone
    /// would be ambiguous — a search or a wide window can reach back days.
    /// Lines arrive in time order, so the ends decide.
    pub fn dated(&self) -> bool {
        let day = |l: &LogTailLine| l.ts_ms.div_euclid(86_400_000);
        match (self.lines.first(), self.lines.last()) {
            (Some(a), Some(b)) => day(a) != day(b),
            _ => false,
        }
    }

    /// Events in the buffer (a stack trace counts once).
    pub fn event_count(&self) -> usize {
        self.lines.iter().filter(|l| !l.continuation).count()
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
            self.new_while_paused += self.shown_events_in(&batch);
        }
        self.lines.append(&mut batch);
        match self.frozen_len {
            // Paused: what's on screen stays put. A busy group would
            // otherwise trim the frozen lines away under the reader, one per
            // arrival. What waits is capped on its own, dropping its oldest;
            // resuming trims the rest (`resume`), so no gap survives.
            Some(f) => {
                let waiting = self.lines.len() - f;
                if waiting > MAX_LINES {
                    self.lines.drain(f..f + waiting - MAX_LINES);
                }
            }
            None => self.trim(),
        }
    }

    /// Keep the newest `MAX_LINES`. Everything that points into the buffer
    /// shifts with it.
    fn trim(&mut self) {
        if self.lines.len() > MAX_LINES {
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
        self.frozen_len = None;
        self.trim();
    }

    /// Stop following, the cursor staying on the event it's on.
    pub fn pause(&mut self) {
        if self.follow {
            let v = self.event_view();
            self.stop_following();
            self.cursor = v.last().map_or(0, |e| v.head(e));
        }
    }

    /// Put the cursor on event `e`, paused. Moving never starts the view
    /// following again — only `f` or `G` do (`resume`), so stepping down to
    /// read the newest line doesn't set it scrolling (#387).
    fn place(&mut self, v: &EventView, e: usize) {
        let Some(last) = v.last() else {
            self.stop_following();
            return;
        };
        self.stop_following();
        self.cursor = v.head(e.min(last));
    }

    /// `j` / `k`: one event down or up.
    pub fn move_by(&mut self, delta: isize) {
        // Following, the cursor is already on the newest event: down has
        // nowhere to go, so it leaves the tail live.
        if self.follow && delta > 0 {
            return;
        }
        let v = self.event_view();
        let Some(cur) = self.selected_event(&v) else {
            if delta < 0 {
                self.stop_following();
            }
            return;
        };
        let last = v.last().unwrap_or(0) as isize;
        let e = (cur as isize + delta).clamp(0, last) as usize;
        self.place(&v, e);
    }

    /// Move the cursor about `rows` screen rows down (`dir` 1) or up (-1),
    /// counting wrapped rows — `Ctrl-D`/`Ctrl-U` pass half the body, the
    /// page keys all of it.
    pub fn page(&mut self, dir: isize, rows: usize) {
        if self.follow && dir > 0 {
            return;
        }
        let v = self.event_view();
        let Some(mut e) = self.selected_event(&v) else {
            if dir < 0 {
                self.stop_following();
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
        self.place(&v, e);
    }

    pub fn goto_top(&mut self) {
        let v = self.event_view();
        self.place(&v, 0);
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
            self.place(&v, last);
        }
    }

    /// A click on event `e`: select it, pausing.
    pub fn select_event(&mut self, e: usize) {
        let v = self.event_view();
        self.place(&v, e);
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
        let dated = self.dated();
        let text = (lo..=hi)
            .flat_map(|e| v.indices[v.events[e].clone()].iter())
            .map(|&i| plain_line(&self.lines[i], dated))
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
        let dated = self.dated();
        self.expanded = Some(ExpandedEvent {
            // Opened on its own, an event always says which day.
            ts: ts_label(lines[0], true),
            stream: lines[0].stream.clone(),
            text: pretty_message(&message),
            copy: lines.iter().map(|l| plain_line(l, dated)).collect::<Vec<_>>().join("\n"),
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
            .map(|&i| line_row_count(&self.lines[i], width, self.wrap, self.dated()))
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
pub fn plain_line(l: &LogTailLine, dated: bool) -> String {
    if l.continuation {
        l.message.clone()
    } else if l.stream.is_empty() {
        format!("{} {}", ts_label(l, dated), l.message)
    } else {
        format!("{} [{}] {}", ts_label(l, dated), l.stream, l.message)
    }
}

/// A line's time, with its `MM-DD` in front when the buffer spans days.
pub fn ts_label(l: &LogTailLine, dated: bool) -> String {
    match chrono::DateTime::from_timestamp_millis(l.ts_ms).filter(|_| dated) {
        Some(d) => format!("{} {}", d.format("%m-%d"), l.ts),
        None => l.ts.clone(),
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
fn prefix_width(l: &LogTailLine, dated: bool) -> usize {
    let mut w = ts_label(l, dated).chars().count() + 1;
    if !l.continuation && !l.stream.is_empty() {
        w += l.stream.chars().count() + 3; // "[…] "
    }
    w
}

/// Screen rows this line occupies at `width` — 1 when clipping; with wrap on,
/// wrapped rows hang under the message column so every chunk gets the same
/// available width.
fn line_row_count(l: &LogTailLine, width: usize, wrap: bool, dated: bool) -> usize {
    if !wrap {
        return 1;
    }
    let avail = width.saturating_sub(prefix_width(l, dated)).max(1);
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

/// How a row is drawn beyond the line itself.
struct RowStyle<'a> {
    width: usize,
    wrap: bool,
    dated: bool,
    level: Option<Level>,
    /// The `/` filter, lower-cased: its matches are marked in the message.
    needle: &'a [char],
}

/// The filter match marker. `bar` leaves spans with this style alone, so a
/// match still shows under the cursor.
fn match_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(theme::warning())
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
}

/// Which chars of `chars` fall inside a (case-insensitive) match of
/// `needle`.
fn match_mask(chars: &[char], needle: &[char]) -> Vec<bool> {
    let mut mask = vec![false; chars.len()];
    if needle.is_empty() || needle.len() > chars.len() {
        return mask;
    }
    let lower: Vec<char> = chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let mut i = 0;
    while i + needle.len() <= lower.len() {
        if lower[i..i + needle.len()] == *needle {
            mask[i..i + needle.len()].iter_mut().for_each(|m| *m = true);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    mask
}

/// `chars` as spans in `base`, with the masked runs in `match_style`.
fn message_spans(chars: &[char], mask: &[bool], base: Style) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut start = 0;
    for i in 1..=chars.len() {
        if i == chars.len() || mask[i] != mask[start] {
            let text: String = chars[start..i].iter().collect();
            spans.push(Span::styled(text, if mask[start] { match_style() } else { base }));
            start = i;
        }
    }
    spans
}

/// Render one buffer line into screen rows. Clipping mode emits a single
/// row; wrap mode chunks the message at the available width and indents
/// wrapped rows to the message column (hanging indent — the same visual
/// convention multi-line events already use for their continuation rows, so
/// a wrapped record reads as one block).
fn push_line_rows(rows: &mut Vec<Line<'static>>, l: &LogTailLine, rs: &RowStyle) {
    let ts = ts_label(l, rs.dated);
    let mut first = if l.continuation {
        vec![Span::raw(" ".repeat(ts.chars().count() + 1))]
    } else {
        vec![Span::styled(format!("{ts} "), Style::default().fg(theme::text_dim()))]
    };
    if !l.continuation && !l.stream.is_empty() {
        first.push(Span::styled(format!("[{}] ", l.stream), Style::default().fg(theme::accent())));
    }
    let msg_style = level_style(rs.level);
    let pw = prefix_width(l, rs.dated);
    let avail = rs.width.saturating_sub(pw).max(1);
    let chars: Vec<char> = l.message.chars().collect();
    let mask = match_mask(&chars, rs.needle);
    if !rs.wrap || chars.len() <= avail {
        first.extend(message_spans(&chars, &mask, msg_style));
        rows.push(Line::from(first));
        return;
    }
    for (n, (chunk, m)) in chars.chunks(avail).zip(mask.chunks(avail)).enumerate() {
        let spans = message_spans(chunk, m, msg_style);
        if n == 0 {
            let mut head = std::mem::take(&mut first);
            head.extend(spans);
            rows.push(Line::from(head));
        } else {
            let mut row = vec![Span::raw(" ".repeat(pw))];
            row.extend(spans);
            rows.push(Line::from(row));
        }
    }
}

/// Paint a row with a selection bar, padded to the full width so the bar
/// reads as a bar and not a highlight on the text alone. Filter matches keep
/// their own marker.
fn bar(line: Line<'static>, style: Style, width: usize) -> Line<'static> {
    let used = line.width();
    let keep = match_style();
    let mut spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|s| {
            if s.style == keep {
                return s;
            }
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

/// Lay `groups` out left to right, in priority order, skipping any that no
/// longer fit `width` — a narrow pane drops whole facts instead of cutting
/// the last one mid-word.
fn fit(groups: Vec<Vec<Span<'static>>>, width: usize) -> Line<'static> {
    let mut used = 0;
    let mut out = Vec::new();
    for g in groups {
        let w: usize = g.iter().map(|s| s.width()).sum();
        if used + w <= width {
            used += w;
            out.extend(g);
        }
    }
    Line::from(out)
}

/// How a paused tail goes live again, for the header: only `f` or `G`
/// (moving never resumes). With a `V` range marked, `G` extends the range
/// and stays paused, so only `f` (which drops the mark) is offered.
fn paused_cue(st: &LogTailState) -> &'static str {
    if st.anchor.is_some() {
        "  · f to follow"
    } else {
        "  · f or G to follow"
    }
}

/// Header, most important first: mode badge, title, what just happened
/// (copied, an error, new events while paused, a marked range), then the
/// filter, search state, window and counts.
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
    let one = |text: String, style: Style| vec![Span::styled(text, style)];
    let dim = Style::default().fg(theme::text_dim());
    let accent = Style::default().fg(theme::accent());
    let warn = Style::default().fg(theme::warning());

    let mut groups = vec![
        vec![badge, Span::raw(" ")],
        one(st.title.clone(), Style::default().fg(theme::aws_orange()).add_modifier(Modifier::BOLD)),
    ];
    if let Some(m) = &st.message {
        groups.push(one(format!("  ✓ {m}"), Style::default().fg(theme::success()).add_modifier(Modifier::BOLD)));
    }
    if let Some(e) = &st.error {
        groups.push(one(format!("  ⚠ {e}"), Style::default().fg(theme::error())));
    }
    if !search_mode && !st.follow && st.new_while_paused > 0 {
        groups.push(one(format!("  ▼ +{} new", st.new_while_paused), warn.add_modifier(Modifier::BOLD)));
    }
    if !search_mode && !st.follow {
        groups.push(one(paused_cue(st).to_string(), dim));
    }
    if let Some((lo, hi)) = st.marked(v) {
        groups.push(one(format!("  · {} selected", hi - lo + 1), accent.add_modifier(Modifier::BOLD)));
    }
    if st.find && !st.filter.is_empty() {
        let (pos, n) = st.match_position(v);
        let text = match (pos, n) {
            (_, 0) => "0 matches".to_string(),
            (Some(p), n) => format!("match {p}/{n}"),
            (None, n) => format!("{n} match{}", if n == 1 { "" } else { "es" }),
        };
        let fresh = st.new_matches_while_paused();
        let text = if fresh > 0 { format!("{text} · +{fresh} new") } else { text };
        groups.push(one(format!("  find /{} ({text})", st.filter), warn));
    } else if !st.filter.is_empty() {
        let n = v.events.len();
        groups.push(one(format!("  /{} ({n} match{})", st.filter, if n == 1 { "" } else { "es" }), warn));
    }
    if search_mode {
        if st.searching {
            groups.push(one(format!("  {} searching…", theme::spinner(app.tick_count)), warn));
        } else if st.capped {
            groups.push(one("  ⚠ capped".to_string(), warn));
        }
        let pat = if st.query.is_empty() { "(all)" } else { st.query.as_str() };
        groups.push(one(format!("  pattern: {pat}"), warn));
        groups.push(one(format!("  · {}", st.range.label()), accent));
    } else {
        // The lookback window the tail is seeded from (console-style).
        groups.push(one(format!("  · last {}", st.range.label()), accent));
    }
    let n = st.event_count();
    groups.push(one(format!("  {n} event{}", if n == 1 { "" } else { "s" }), dim));
    if st.wrap {
        groups.push(one("  · wrap".to_string(), accent));
    }
    frame.render_widget(Paragraph::new(fit(groups, area.width as usize)), area);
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
    let dated = st.dated();
    let needle: Vec<char> = st.filter.to_lowercase().chars().collect();

    let mut rows: Vec<(Line<'static>, usize)> = Vec::with_capacity(viewport + 4);
    let mut buf = Vec::new();
    for e in first..v.events.len() {
        let lines = &v.indices[v.events[e].clone()];
        let level = event_level(&st.lines[lines[0]].message);
        // A marked range is painted like the cursor, as the DynamoDB item
        // view's `V` is — the dim bar all but vanishes on dark themes.
        let in_range = marked.is_some_and(|(lo, hi)| (lo..=hi).contains(&e));
        let style = (e == sel || in_range).then(|| theme::selection_style(true));
        let rs = RowStyle { width, wrap: st.wrap, dated, level, needle: &needle };
        for &i in lines {
            push_line_rows(&mut buf, &st.lines[i], &rs);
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

/// Footer: the pattern/filter input line, or key hints in priority order —
/// those that don't fit the pane are dropped.
fn render_footer(st: &LogTailState, area: Rect, frame: &mut Frame) {
    let warn = Style::default().fg(theme::warning());
    let dim = Style::default().fg(theme::text_dim());
    let hints = |pairs: &[(&'static str, &'static str)]| {
        let mut groups = vec![vec![Span::raw(" ")]];
        groups.extend(
            pairs.iter().map(|(k, d)| vec![Span::styled(format!(" {k}"), warn), Span::styled(format!(" {d} "), dim)]),
        );
        fit(groups, area.width as usize)
    };
    let footer = if st.query_active {
        Line::from(vec![
            Span::styled("  pattern ", Style::default().fg(theme::accent())),
            Span::styled("❯ ", warn),
            Span::styled(st.query.clone(), Style::default().fg(theme::text_primary())),
            Span::styled("█", warn),
            Span::styled("   ⏎ run · ⇥ find in results · Esc cancel", dim),
        ])
    } else if st.filter_active {
        let (mode, other) = if st.find { ("find", "filter") } else { ("filter", "find") };
        Line::from(vec![
            Span::styled(format!("  {mode} "), Style::default().fg(theme::accent())),
            Span::styled("/", warn),
            Span::styled(st.filter.clone(), Style::default().fg(theme::text_primary())),
            Span::styled("█", warn),
            Span::styled(format!("   ⇥ {other} · ⏎ keep · Esc clear"), dim),
        ])
    } else if st.expanded.is_some() {
        hints(&[("j/k", "scroll"), ("y", "copy"), ("Esc", "back"), ("Z", "width")])
    } else {
        let finding = st.find && !st.filter.is_empty();
        let mut h: Vec<(&'static str, &'static str)> = if st.mode == LogPaneMode::Search {
            vec![
                ("j/k", "move"),
                ("⏎", "open"),
                ("/", "pattern"),
                ("⇥", "range"),
                ("y", "copy"),
                ("Esc", if finding || st.anchor.is_some() || !st.filter.is_empty() { "clear" } else { "close" }),
                ("r", "re-run"),
                ("V", "select"),
                ("Y", "copy all"),
                ("e", "editor"),
                ("w", "wrap"),
                ("Z", "width"),
            ]
        } else {
            let esc = if st.anchor.is_some() || !st.filter.is_empty() { "clear" } else { "stop" };
            vec![
                ("j/k", "move"),
                ("⏎", "open"),
                ("f", if st.follow { "pause" } else { "follow" }),
                ("/", "filter · find"),
                ("y", "copy"),
                ("Esc", esc),
                ("V", "select"),
                ("[/]", "window"),
                ("s", "search"),
                ("Y", "copy all"),
                ("e", "editor"),
                ("w", "wrap"),
                ("c", "clear"),
                ("Z", "width"),
            ]
        };
        if finding {
            h.insert(2, ("n/N", "next match"));
        }
        hints(&h)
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

    fn finder() -> LogTailState {
        let mut st = LogTailState::open("t".into());
        st.append(vec![line("1", "err a"), line("2", "ok"), line("3", "err b"), cont("  at x"), line("4", "ok"), line("5", "err c")]);
        st.filter = "err".into();
        st.find = true;
        st
    }

    #[test]
    fn find_keeps_every_event_and_filter_hides_them() {
        let mut st = finder();
        assert_eq!(st.event_view().events.len(), 5, "find hides nothing");
        st.find = false;
        assert_eq!(st.event_view().events.len(), 3, "filter hides non-matches");
    }

    #[test]
    fn n_steps_through_matches_wrapping_and_pauses() {
        let mut st = finder();
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(3), 3), "following sits on the newest, a match");
        assert!(st.step_match(true));
        assert!(!st.follow, "stepping pauses a live tail");
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(1), 3), "n wraps to the first match");
        st.step_match(true);
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), Some(2));
        st.step_match(false);
        st.step_match(false);
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(3), 3), "N wraps to the last match");
    }

    #[test]
    fn matches_arriving_while_paused_show_as_new_until_resumed() {
        let mut st = finder();
        st.step_match(true);
        let v = st.event_view();
        assert_eq!(st.match_position(&v).1, 3);
        st.append(vec![line("6", "ok"), line("7", "err d"), cont("  err in trace")]);
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(1), 3), "the count stays what's on screen");
        assert_eq!(st.new_matches_while_paused(), 1, "one new matching event (its trace row is the same event)");
        assert_eq!(st.selected_event(&v), Some(0), "cursor stays put");
        st.resume();
        let v = st.event_view();
        assert_eq!(st.match_events(&v).len(), 4, "resuming folds them into the count");
    }

    #[test]
    fn new_while_paused_counts_only_what_the_filter_shows() {
        let mut st = state();
        st.filter = "http".into();
        st.move_by(-1);
        st.append(vec![line("4", "GET /x HTTP/1.1"), line("5", "debug"), line("6", "HTTP 500"), cont("  at handler")]);
        assert_eq!(st.new_while_paused, 2, "the two HTTP lines; the hidden debug line and the trace row don't count");
        // A matching trace row under a hidden head is its own event on screen.
        st.append(vec![line("7", "boom"), cont("  http client error")]);
        assert_eq!(st.new_while_paused, 3);
        // Find hides nothing, so everything counts.
        st.find = true;
        st.append(vec![line("8", "debug"), cont("  more")]);
        assert_eq!(st.new_while_paused, 4);
    }

    #[test]
    fn confirming_a_find_pauses_on_a_match() {
        // Live: the newest match, paused. Newest event `err c` is a match.
        let mut st = finder();
        assert!(st.settle_on_match());
        let v = st.event_view();
        assert!(!st.follow, "a confirmed find stops the view moving");
        assert_eq!(st.match_position(&v), (Some(3), 3));
        // Live, newest event not a match: still the newest match.
        let mut st = finder();
        st.append(vec![line("6", "ok")]);
        st.settle_on_match();
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(3), 3));
        // Paused on a non-match: the next match at or after the cursor.
        let mut st = finder();
        st.move_by(-3); // event 1, "ok"
        st.settle_on_match();
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(2), 3));
        // No matches: a live tail keeps tailing.
        let mut st = finder();
        st.filter = "zzz".into();
        assert!(!st.settle_on_match());
        assert!(st.follow);
    }

    #[test]
    fn a_paused_tail_shows_only_what_it_had() {
        let mut st = finder();
        st.settle_on_match();
        assert_eq!(st.event_view().events.len(), 5);
        st.append(vec![line("6", "err d"), line("7", "ok")]);
        assert_eq!(st.event_view().events.len(), 5, "new lines aren't shown while paused");
        assert_eq!(st.new_while_paused, 2);
        assert_eq!(st.new_matches_while_paused(), 1);
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(3), 3), "the count is what's on screen");
        st.move_by(9);
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), Some(4), "j stops at the last line from before the pause");
        st.step_match(true);
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (Some(1), 3), "n wraps within what's shown");
        st.goto_bottom();
        assert!(st.follow);
        assert_eq!(st.event_view().events.len(), 7, "G shows everything again");
        assert_eq!(st.new_matches_while_paused(), 0);
    }

    #[test]
    fn a_search_pane_never_freezes() {
        let mut st = LogTailState::open_search("s".into(), "g".into(), vec![]);
        st.append(vec![line("1", "a"), line("2", "b")]);
        st.move_by(-1);
        st.append(vec![line("3", "c")]);
        assert_eq!(st.event_view().events.len(), 3, "search results aren't a stream to freeze");
    }

    #[test]
    fn no_matches_means_no_step() {
        let mut st = finder();
        st.filter = "zzz".into();
        let v = st.event_view();
        assert_eq!(st.match_position(&v), (None, 0));
        assert!(!st.step_match(true));
    }

    #[test]
    fn continuation_rows_belong_to_their_event() {
        let v = state().event_view();
        assert_eq!(v.events, vec![0..1, 1..4, 4..5]);
        assert_eq!(v.event_at(3), 1, "a stack-trace row selects its head's event");
    }

    #[test]
    fn the_paused_header_says_how_to_go_live() {
        let mut st = state();
        st.move_by(-1);
        assert_eq!(paused_cue(&st), "  · f or G to follow");
        st.toggle_mark();
        assert_eq!(paused_cue(&st), "  · f to follow", "with a mark, the bottom stays paused");
    }

    #[test]
    fn moving_pauses_and_only_f_or_g_resumes() {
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
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), v.last(), "down reaches the newest event…");
        assert!(!st.follow, "…and stays paused there (#387)");
        st.move_by(1);
        st.page(1, 50);
        assert!(!st.follow, "more down at the bottom still doesn't resume");
        st.goto_bottom();
        assert!(st.follow, "G follows again");
        st.move_by(1);
        st.page(1, 50);
        assert!(st.follow, "down while following has nowhere to go and stays live");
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
    fn a_paused_full_buffer_keeps_what_it_shows() {
        // A busy group (VPC flow logs) fills the buffer; pausing on a find
        // must not let new arrivals trim the frozen lines away.
        let mut st = LogTailState::open("t".into());
        st.append((0..MAX_LINES).map(|i| line("t", &format!("{i} {}", if i % 1000 == 0 { "dpt=3389" } else { "ok" }))).collect());
        st.filter = "dpt=3389".into();
        st.find = true;
        st.select_event(0);
        st.append((0..2 * MAX_LINES).map(|i| line("t", &format!("new {i}"))).collect());
        let v = st.event_view();
        assert_eq!(v.events.len(), MAX_LINES, "the paused screen is unchanged");
        assert_eq!(st.match_position(&v), (Some(1), 10), "and so are its matches");
        assert_eq!(st.lines[v.head(st.selected_event(&v).unwrap())].message, "0 dpt=3389");
        assert_eq!(st.new_while_paused, 2 * MAX_LINES);
        assert!(st.lines.len() <= 2 * MAX_LINES, "what waits is capped too");
        st.resume();
        assert_eq!(st.lines.len(), MAX_LINES, "going live keeps the newest");
        assert_eq!(st.lines.last().unwrap().message, format!("new {}", 2 * MAX_LINES - 1));
        assert_eq!(st.lines[0].message, format!("new {MAX_LINES}"), "no gap left behind");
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
        let v = st.event_view();
        assert_eq!(st.selected_event(&v), Some(99), "paging back down reaches the newest event");
        assert!(!st.follow, "and stays paused: only f or G resume (#387)");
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

    #[test]
    fn a_buffer_spanning_days_shows_the_date() {
        let at = |ms: i64| LogTailLine { ts_ms: ms, ..line("23:59:59", "x") };
        let mut st = LogTailState::open("t".into());
        st.append(vec![at(86_400_000 - 1000), at(86_400_000 - 500)]);
        assert!(!st.dated(), "one day: the time alone");
        assert_eq!(plain_line(&st.lines[0], st.dated()), "23:59:59 [s] x");
        st.append(vec![at(86_400_000 + 1000)]);
        assert!(st.dated());
        assert_eq!(plain_line(&st.lines[0], st.dated()), "01-01 23:59:59 [s] x");
        assert_eq!(st.event_count(), 3);
    }

    #[test]
    fn filter_matches_are_marked_case_insensitively() {
        let chars: Vec<char> = "Timeout then TIMEOUT".chars().collect();
        let needle: Vec<char> = "timeout".chars().collect();
        let mask = match_mask(&chars, &needle);
        assert!(mask[..7].iter().all(|m| *m) && !mask[7] && mask[13..].iter().all(|m| *m));
        let spans = message_spans(&chars, &mask, Style::default());
        assert_eq!(spans.iter().map(|s| s.content.as_ref()).collect::<Vec<_>>(), ["Timeout", " then ", "TIMEOUT"]);
        assert_eq!(spans[0].style, match_style());
        let barred = bar(Line::from(spans), theme::selection_style(true), 30);
        assert_eq!(barred.spans[0].style, match_style(), "a match still shows under the cursor");
    }

    #[test]
    fn fit_drops_whole_facts_that_do_not_fit() {
        let g = |t: &str| vec![Span::raw(t.to_string())];
        let line = fit(vec![g("LIVE "), g("a-long-title "), g("tiny")], 10);
        assert_eq!(line.to_string(), "LIVE tiny", "the title didn't fit; a later short fact still does");
    }
}
