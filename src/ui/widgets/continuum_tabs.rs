use crate::app::{App, ContinuumView};
use crate::ui::widgets::subtab_bar::render_subtab_bar;
use ratatui::{layout::Rect, Frame};

pub fn render_continuum_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let v = app.continuum_view;
    let tabs = [
        ('1', "Environments", v == ContinuumView::Environments),
        ('2', "Issues", v == ContinuumView::Issues),
        ('3', "Findings", v == ContinuumView::Findings),
        ('4', "Supply Chain", v == ContinuumView::SupplyChain),
        ('5', "Decisions", v == ContinuumView::Decisions),
        ('6', "Pentests", v == ContinuumView::Pentests),
        ('7', "Integrations", v == ContinuumView::Integrations),
    ];
    render_subtab_bar(app, area, frame, &tabs);
}
