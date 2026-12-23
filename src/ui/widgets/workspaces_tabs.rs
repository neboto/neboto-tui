use crate::app::{App, WorkspacesView};
use crate::ui::widgets::subtab_bar::render_subtab_bar;
use ratatui::{layout::Rect, Frame};

pub fn render_workspaces_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let v = app.workspaces_view;
    let tabs = [
        ('1', "WorkSpaces", v == WorkspacesView::Workspaces),
        ('2', "Directories", v == WorkspacesView::Directories),
        ('3', "Pools", v == WorkspacesView::Pools),
        ('4', "Images", v == WorkspacesView::Images),
        ('5', "IP Groups", v == WorkspacesView::IpGroups),
        ('6', "Aliases", v == WorkspacesView::Aliases),
    ];
    render_subtab_bar(app, area, frame, &tabs);
}
