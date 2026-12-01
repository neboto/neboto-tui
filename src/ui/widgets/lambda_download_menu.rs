//! `d` on a Lambda function: what to download and what to do with it.
//!
//! One version line (`$LATEST`, then the function's aliases and published
//! versions, cycled with `←`/`→`) above the three things neboto can do with
//! the package. The versions load when the menu opens; `$LATEST` works
//! before they arrive, or if listing them is denied.

use crate::app::App;
use crate::aws::services::lambda::{LambdaDownloadKind, LambdaQualifier};
use crate::lazy::Lazy;
use crate::ui::theme;
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, List, ListItem, ListState, Paragraph},
    Frame,
};

pub const ACTIONS: [(LambdaDownloadKind, &str, &str); 3] = [
    (LambdaDownloadKind::Extract, "Extract", "unzip it and copy the folder's path"),
    (LambdaDownloadKind::ExtractAndOpen, "Extract and open", "unzip it and open the handler in $EDITOR"),
    (LambdaDownloadKind::ZipOnly, "Save .zip", "keep the package as downloaded"),
];

/// The open menu. Which versions exist lives on `App.lazy.lambda_qualifiers`
/// (keyed by `function_arn`), not here.
#[derive(Debug, Clone)]
pub struct LambdaDownloadMenu {
    pub function_name: String,
    pub function_arn: String,
    /// Highlighted action row (index into [`ACTIONS`]).
    pub selected: usize,
    /// 0 = `$LATEST`; `n` = the loaded list's entry `n - 1`.
    pub qualifier: usize,
}

impl LambdaDownloadMenu {
    pub fn new(function_name: String, function_arn: String) -> Self {
        Self { function_name, function_arn, selected: 0, qualifier: 0 }
    }

    pub fn kind(&self) -> LambdaDownloadKind {
        ACTIONS[self.selected.min(ACTIONS.len() - 1)].0
    }

    pub fn move_by(&mut self, delta: isize) {
        self.selected = (self.selected as isize + delta).clamp(0, ACTIONS.len() as isize - 1) as usize;
    }

    /// Step the version line, wrapping, over `$LATEST` + `loaded` entries.
    pub fn cycle(&mut self, delta: isize, loaded: usize) {
        let n = loaded as isize + 1;
        self.qualifier = (self.qualifier as isize + delta).rem_euclid(n) as usize;
    }

    /// The chosen qualifier: `None` for `$LATEST`.
    pub fn chosen<'a>(&self, loaded: &'a [LambdaQualifier]) -> Option<&'a LambdaQualifier> {
        self.qualifier.checked_sub(1).and_then(|i| loaded.get(i))
    }
}

pub fn render_lambda_download_menu(app: &App, frame: &mut Frame) {
    let Some(menu) = &app.lambda_download else { return };
    let qualifiers = app.lazy.lambda_qualifiers.get(&menu.function_arn);
    let loaded: &[LambdaQualifier] = match qualifiers {
        Some(Lazy::Loaded(q)) => q,
        _ => &[],
    };

    let full = frame.area();
    let width = 64.min(full.width);
    let height = (ACTIONS.len() as u16 + 6).min(full.height);
    let area = Rect {
        x: full.x + (full.width - width) / 2,
        y: full.y + (full.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);
    let block = theme::popup_block(&format!("Download · {}", menu.function_name)).title_bottom(
        theme::hint_line(&[("↑/↓", "action"), ("←/→", "version"), ("⏎", "download"), ("Esc", "close")])
            .centered(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [version_area, _, list_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Length(1), Constraint::Min(1)]).areas(inner);

    let label = menu.chosen(loaded).map_or("$LATEST", |q| q.label.as_str());
    let count = match qualifiers {
        None | Some(Lazy::Loading) => "loading aliases and versions…".to_string(),
        Some(Lazy::Error(_)) => "couldn't list aliases and versions".to_string(),
        Some(Lazy::Loaded(q)) if q.is_empty() => "no aliases or published versions".to_string(),
        Some(Lazy::Loaded(q)) => format!("{} of {}", menu.qualifier + 1, q.len() + 1),
    };
    let dim = Style::default().fg(theme::text_dim());
    let version = vec![
        Line::from(vec![
            Span::styled("  Version  ", dim),
            Span::styled("‹ ", dim),
            Span::styled(label.to_string(), Style::default().fg(theme::accent()).add_modifier(Modifier::BOLD)),
            Span::styled(" ›", dim),
        ]),
        Line::from(Span::styled(format!("           {count}"), dim)),
    ];
    frame.render_widget(Paragraph::new(version), version_area);

    let items: Vec<ListItem> = ACTIONS
        .iter()
        .map(|(_, name, desc)| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("  {name:<18}"),
                    Style::default().fg(theme::text_primary()).add_modifier(Modifier::BOLD),
                ),
                Span::styled(desc.to_string(), dim),
            ]))
        })
        .collect();
    let list = List::new(items).highlight_style(theme::selection_style(true)).highlight_symbol("▌ ");
    let mut state = ListState::default();
    state.select(Some(menu.selected));
    frame.render_stateful_widget(list, list_area, &mut state);
    app.popup_hits.borrow_mut().record_list(area, list_area, state.offset(), ACTIONS.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_line_wraps_and_latest_is_none() {
        let loaded = vec![
            LambdaQualifier { qualifier: "live".into(), label: "live → v2".into() },
            LambdaQualifier { qualifier: "2".into(), label: "v2".into() },
        ];
        let mut m = LambdaDownloadMenu::new("f".into(), "arn".into());
        assert!(m.chosen(&loaded).is_none());
        m.cycle(1, loaded.len());
        assert_eq!(m.chosen(&loaded).unwrap().qualifier, "live");
        m.cycle(-2, loaded.len());
        assert_eq!(m.chosen(&loaded).unwrap().qualifier, "2", "← from live wraps past $LATEST");
        m.move_by(9);
        assert_eq!(m.kind(), LambdaDownloadKind::ZipOnly);
    }
}
