use crate::app::{App, ElastiCacheView};
use crate::ui::widgets::subtab_bar::render_subtab_bar;
use ratatui::{layout::Rect, Frame};

pub fn render_elasticache_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let v = app.elasticache_view;
    let tabs = [
        ('1', "Caches", v == ElastiCacheView::Caches),
        ('2', "Backups", v == ElastiCacheView::Backups),
        ('3', "Users", v == ElastiCacheView::Users),
        ('4', "Subnet Groups", v == ElastiCacheView::SubnetGroups),
        ('5', "Parameter Groups", v == ElastiCacheView::ParamGroups),
        ('6', "Global Datastores", v == ElastiCacheView::GlobalDatastores),
    ];
    render_subtab_bar(app, area, frame, &tabs);
}
