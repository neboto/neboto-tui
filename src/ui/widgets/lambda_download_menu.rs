//! `d` on a Lambda function or layer: what to download and what to do
//! with it.
//!
//! One version line (cycled with `←`/`→`) above what neboto can do with the
//! package. A function's line is `$LATEST`, then its aliases and published
//! versions; a layer's is its versions, newest first. Both lists load when
//! the menu opens, and the first entry works before they arrive (or if
//! listing them is denied).

use crate::app::App;
use crate::aws::services::lambda::LambdaDownloadKind;
use crate::lazy::Lazy;
use crate::ui::theme;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

/// What's being downloaded.
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadTarget {
    Function {
        name: String,
        arn: String,
        /// Layers on the list row — decides whether "with layers" is offered.
        layer_count: usize,
    },
    Layer {
        name: String,
        /// The unversioned layer ARN (the versions list's key).
        arn: String,
        latest_version: i64,
        latest_version_arn: String,
    },
}

/// The open menu. Which versions exist lives on `App.lazy` (keyed by the
/// target's ARN), not here.
#[derive(Debug, Clone)]
pub struct LambdaDownloadMenu {
    pub target: DownloadTarget,
    /// Highlighted action row (index into `actions()`).
    pub selected: usize,
    /// Index into `version_options`.
    pub qualifier: usize,
}

/// One entry on the version line: what the download takes (a function's
/// qualifier — `None` for `$LATEST` — or a layer version ARN) and its label.
#[derive(Debug, Clone, PartialEq)]
pub struct VersionOption {
    pub value: Option<String>,
    pub label: String,
}

impl LambdaDownloadMenu {
    pub fn new(target: DownloadTarget) -> Self {
        Self { target, selected: 0, qualifier: 0 }
    }

    pub fn name(&self) -> &str {
        match &self.target {
            DownloadTarget::Function { name, .. } | DownloadTarget::Layer { name, .. } => name,
        }
    }

    /// The rows this target offers, in order: label + what it does.
    pub fn actions(&self) -> Vec<(LambdaDownloadKind, &'static str, String)> {
        let mut rows = vec![(LambdaDownloadKind::Extract, "Extract", "unzip it and copy the folder's path".to_string())];
        match &self.target {
            DownloadTarget::Function { layer_count, .. } => {
                if *layer_count > 0 {
                    let s = if *layer_count == 1 { "" } else { "s" };
                    rows.push((
                        LambdaDownloadKind::ExtractWithLayers,
                        "Extract with layers",
                        format!("and its {layer_count} layer{s}, beside it"),
                    ));
                }
                rows.push((
                    LambdaDownloadKind::ExtractAndOpen,
                    "Extract and open",
                    "unzip it and open the handler in $EDITOR".to_string(),
                ));
            }
            DownloadTarget::Layer { .. } => rows.push((
                LambdaDownloadKind::ExtractAndOpen,
                "Extract and open",
                "unzip it and open the folder in $EDITOR".to_string(),
            )),
        }
        rows.push((LambdaDownloadKind::ZipOnly, "Save .zip", "keep the package as downloaded".to_string()));
        rows
    }

    pub fn kind(&self) -> LambdaDownloadKind {
        let actions = self.actions();
        actions[self.selected.min(actions.len() - 1)].0
    }

    pub fn move_by(&mut self, delta: isize) {
        let last = self.actions().len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
    }

    /// Step the version line, wrapping, over `len` options.
    pub fn cycle(&mut self, delta: isize, len: usize) {
        let n = len.max(1) as isize;
        self.qualifier = (self.qualifier as isize + delta).rem_euclid(n) as usize;
    }
}

/// The version line's options and a status note (loading / failed / count).
/// The first option is always usable: `$LATEST`, or a layer's latest
/// version from its list row.
pub fn version_options(app: &App, menu: &LambdaDownloadMenu) -> (Vec<VersionOption>, String) {
    let status = |loading: bool, error: bool, empty: bool, n: usize, what: &str| {
        if loading {
            format!("loading {what}…")
        } else if error {
            format!("couldn't list {what}")
        } else if empty {
            format!("no {what}")
        } else {
            format!("{} of {n}", menu.qualifier.min(n.saturating_sub(1)) + 1)
        }
    };
    match &menu.target {
        DownloadTarget::Function { arn, .. } => {
            let state = app.lazy.lambda_qualifiers.get(arn);
            let mut opts = vec![VersionOption { value: None, label: "$LATEST".to_string() }];
            if let Some(Lazy::Loaded(q)) = state {
                opts.extend(q.iter().map(|q| VersionOption { value: Some(q.qualifier.clone()), label: q.label.clone() }));
            }
            let note = status(
                matches!(state, None | Some(Lazy::Loading)),
                matches!(state, Some(Lazy::Error(_))),
                false,
                opts.len(),
                "aliases and versions",
            );
            let note = if opts.len() == 1 && matches!(state, Some(Lazy::Loaded(_))) {
                "no aliases or published versions".to_string()
            } else {
                note
            };
            (opts, note)
        }
        DownloadTarget::Layer { arn, latest_version, latest_version_arn, .. } => {
            let state = app.lazy.lambda_layer_versions.get(arn);
            let opts: Vec<VersionOption> = match state {
                Some(Lazy::Loaded(vs)) if !vs.is_empty() => vs
                    .iter()
                    .map(|v| {
                        let mut label = format!("v{}", v.version);
                        if let Some(date) = v.created.get(..10) {
                            label.push_str(&format!(" · {date}"));
                        }
                        if !v.description.is_empty() {
                            label.push_str(&format!(" · {}", v.description));
                        }
                        VersionOption { value: Some(v.arn.clone()), label }
                    })
                    .collect(),
                _ => vec![VersionOption {
                    value: Some(latest_version_arn.clone()),
                    label: format!("v{latest_version}"),
                }],
            };
            let note = status(
                matches!(state, None | Some(Lazy::Loading)),
                matches!(state, Some(Lazy::Error(_))),
                false,
                opts.len(),
                "versions",
            );
            (opts, note)
        }
    }
}

pub fn render_lambda_download_menu(app: &App, frame: &mut Frame) {
    let Some(menu) = &app.lambda_download else { return };
    let (options, note) = version_options(app, menu);
    let actions = menu.actions();

    let full = frame.area();
    let width = 66.min(full.width);
    let height = (actions.len() as u16 + 6).min(full.height);
    let area = Rect {
        x: full.x + (full.width - width) / 2,
        y: full.y + (full.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let what = match menu.target {
        DownloadTarget::Function { .. } => "Download",
        DownloadTarget::Layer { .. } => "Download layer",
    };
    let block = theme::popup_block(&format!("{what} · {}", menu.name())).title_bottom(
        theme::hint_line(&[("↑/↓", "action"), ("←/→", "version"), ("⏎", "download"), ("Esc", "close")])
            .centered(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [version_area, _, list_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(1), Constraint::Min(1)]).areas(inner);

    let label = options.get(menu.qualifier).or(options.first()).map_or("—", |o| o.label.as_str());
    let dim = Style::default().fg(theme::text_dim());
    let version = vec![
        Line::from(vec![
            Span::styled("  Version  ", dim),
            Span::styled("‹ ", dim),
            Span::styled(label.to_string(), Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD)),
            Span::styled(" ›", dim),
        ]),
        Line::from(Span::styled(format!("           {note}"), dim)),
    ];
    frame.render_widget(Paragraph::new(version), version_area);

    let items: Vec<ListItem> = actions
        .iter()
        .map(|(_, name, desc)| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("  {name:<21}"),
                    Style::default().fg(theme::text_primary()).add_modifier(Modifier::BOLD),
                ),
                Span::styled(desc.clone(), dim),
            ]))
        })
        .collect();
    let list = List::new(items).highlight_style(theme::selection_style(true)).highlight_symbol("▌ ");
    let mut state = ListState::default();
    state.select(Some(menu.selected));
    frame.render_stateful_widget(list, list_area, &mut state);
    app.popup_hits.borrow_mut().record_list(area, list_area, state.offset(), actions.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(layer_count: usize) -> LambdaDownloadMenu {
        LambdaDownloadMenu::new(DownloadTarget::Function { name: "f".into(), arn: "arn".into(), layer_count })
    }

    #[test]
    fn the_version_line_wraps() {
        let mut m = function(0);
        m.cycle(1, 3);
        assert_eq!(m.qualifier, 1);
        m.cycle(-2, 3);
        assert_eq!(m.qualifier, 2, "← from the second entry wraps to the last");
        m.move_by(9);
        assert_eq!(m.kind(), LambdaDownloadKind::ZipOnly);
    }

    #[test]
    fn with_layers_is_offered_only_when_there_are_layers() {
        let kinds = |m: &LambdaDownloadMenu| m.actions().into_iter().map(|a| a.0).collect::<Vec<_>>();
        assert!(!kinds(&function(0)).contains(&LambdaDownloadKind::ExtractWithLayers));
        assert_eq!(kinds(&function(2))[1], LambdaDownloadKind::ExtractWithLayers);
    }
}
