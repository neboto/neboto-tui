use crate::app::{App, ContextView};
use crate::ui::widgets::subtab_bar::render_subtab_bar;
use ratatui::{layout::Rect, Frame};

pub fn render_context_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let v = app.context_view;
    let tabs = [
        ('1', "Agent Contexts", v == ContextView::AgentContexts),
        ('2', "Connections", v == ContextView::Connections),
        ('3', "Ontologies", v == ContextView::Ontologies),
        ('4', "Curation", v == ContextView::Curation),
        ('5', "Change Sets", v == ContextView::ChangeSets),
        ('6', "Tasks", v == ContextView::Tasks),
    ];
    render_subtab_bar(app, area, frame, &tabs);
}
