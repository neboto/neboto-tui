use super::*;

// ── DynamoDB table split pane ──────────────────────────────────────────────────

pub(super) fn render_ddb_table_split(app: &App, table: &DdbTable, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "i items");
    let mut block = theme::pane_block("DynamoDB Table", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state_color = match table.status.as_str() {
        "ACTIVE" => theme::success(),
        "CREATING" | "UPDATING" => theme::warning(),
        "DELETING" => theme::error(),
        _ => theme::text_dim(),
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                table.name.clone(),
                Style::default()
                    .fg(crate::ui::theme::text_primary())
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(table.status.clone(), Style::default().fg(state_color)),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(table.billing_mode.clone(), Style::default().fg(theme::text_dim())),
        ]),
        Line::raw(""),
    ];
    let header = one_row_header(app, header, area.width.saturating_sub(2) as usize);
    let header_h = header.len() as u16;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_h),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);
    frame.render_widget(Paragraph::new(header), chunks[0]);
    render_hr(chunks[1], frame);
    render_section_tab_bar(
        app,
        chunks[2],
        frame,
        &descriptor_tabs(app, &crate::aws::services::dynamodb::DDB_TABLE_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn ddb_table_section_lines(
    table: &DdbTable,
    section: DdbTableDetailSection,
    ttl: Option<&crate::lazy::Lazy<(bool, Option<String>)>>,
    pitr: Option<&crate::lazy::Lazy<crate::aws::services::dynamodb::DdbPitr>>,
    backups: Option<&crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbBackup>>>,
    tags: Option<&crate::lazy::Lazy<std::collections::HashMap<String, String>>>,
) -> Vec<(String, String)> {
    match section {
        DdbTableDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), table.name.clone()),
                ("Status".to_string(), table.status.clone()),
                ("Billing Mode".to_string(), table.billing_mode.clone()),
                (
                    "Items (approx)".to_string(),
                    format!("{}  (≈, ~6h stale)", table.item_count),
                ),
                ("Size".to_string(), fmt_bytes(table.size_bytes)),
                (String::new(), String::new()),
                ("Partition Key".to_string(), format!("{} ({})", table.partition_key, table.partition_key_type)),
            ];
            if let (Some(sk), Some(skt)) = (&table.sort_key, &table.sort_key_type) {
                rows.push(("Sort Key".to_string(), format!("{} ({})", sk, skt)));
            }
            rows.push((String::new(), String::new()));
            rows.push((
                "Stream".to_string(),
                if table.stream_enabled {
                    table
                        .stream_view_type
                        .clone()
                        .unwrap_or_else(|| "enabled".to_string())
                } else {
                    "disabled".to_string()
                },
            ));
            let ttl_text = match ttl {
                None | Some(crate::lazy::Lazy::Loading) => "…".to_string(),
                Some(crate::lazy::Lazy::Error(e)) => format!("⚠ {}", e),
                Some(crate::lazy::Lazy::Loaded((enabled, attribute))) => {
                    if *enabled {
                        format!("enabled ({})", attribute.clone().unwrap_or_default())
                    } else {
                        "disabled".to_string()
                    }
                }
            };
            rows.push(("TTL".to_string(), ttl_text));
            let pitr_text = match pitr {
                None | Some(crate::lazy::Lazy::Loading) => "…".to_string(),
                Some(crate::lazy::Lazy::Error(e)) => format!("⚠ {}", e),
                Some(crate::lazy::Lazy::Loaded(p)) => pitr_summary(p),
            };
            rows.push(("PITR".to_string(), pitr_text));
            if !table.replicas.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push((format!("Global table replicas ({})", table.replicas.len()), String::new()));
                for r in &table.replicas {
                    rows.push((format!("  {}", r.region), replica_summary(r)));
                }
                rows.push((String::new(), String::new()));
            }
            if let Some(c) = &table.created {
                rows.push(("Created".to_string(), c.clone()));
            }
            rows.push(("ARN".to_string(), table.arn.clone()));
            rows
        }
        DdbTableDetailSection::Indexes => {
            let mut rows = Vec::new();
            rows.push((format!("Global Secondary Indexes ({})", table.gsis.len()), String::new()));
            rows.push((String::new(), String::new()));
            if table.gsis.is_empty() {
                rows.push(("  none".to_string(), String::new()));
            } else {
                for g in &table.gsis {
                    rows.push((g.name.clone(), String::new())); // group header
                    rows.push(("Keys".to_string(), g.keys.clone()));
                    rows.push(("Projection".to_string(), g.projection.clone()));
                    if !g.status.is_empty() {
                        rows.push(("Status".to_string(), g.status.clone()));
                    }
                    if let (Some(r), Some(w)) = (g.read_capacity, g.write_capacity) {
                        rows.push(("Capacity".to_string(), format!("{} RCU / {} WCU", r, w)));
                    }
                    rows.push((String::new(), String::new()));
                }
            }
            rows.push((format!("Local Secondary Indexes ({})", table.lsis.len()), String::new()));
            rows.push((String::new(), String::new()));
            if table.lsis.is_empty() {
                rows.push(("  none".to_string(), String::new()));
            } else {
                for l in &table.lsis {
                    rows.push((l.name.clone(), String::new()));
                    rows.push(("Keys".to_string(), l.keys.clone()));
                    rows.push(("Projection".to_string(), l.projection.clone()));
                    rows.push((String::new(), String::new()));
                }
            }
            rows
        }
        DdbTableDetailSection::Capacity => {
            let mut rows = vec![("Billing Mode".to_string(), table.billing_mode.clone())];
            if table.billing_mode == "PAY_PER_REQUEST" {
                rows.push((
                    "Mode".to_string(),
                    "On-demand — capacity scales automatically".to_string(),
                ));
            } else {
                rows.push((
                    "Table RCU".to_string(),
                    table.read_capacity.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
                ));
                rows.push((
                    "Table WCU".to_string(),
                    table.write_capacity.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
                ));
                let provisioned_gsis: Vec<&crate::aws::services::dynamodb::DdbIndex> = table
                    .gsis
                    .iter()
                    .filter(|g| g.read_capacity.is_some())
                    .collect();
                if !provisioned_gsis.is_empty() {
                    rows.push((String::new(), String::new()));
                    rows.push(("Per-GSI capacity".to_string(), String::new())); // group header
                    for g in provisioned_gsis {
                        rows.push((
                            format!("  {}", g.name),
                            format!(
                                "{} RCU / {} WCU",
                                g.read_capacity.unwrap_or(0),
                                g.write_capacity.unwrap_or(0)
                            ),
                        ));
                    }
                }
            }
            rows
        }
        DdbTableDetailSection::Backups => {
            let mut rows = Vec::new();
            rows.push(("Point-in-time recovery".to_string(), String::new()));
            match pitr {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("Status".to_string(), "Loading…".to_string()))
                }
                Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(crate::lazy::Lazy::Loaded(p)) => {
                    rows.push((
                        "Status".to_string(),
                        if p.status.is_empty() { "—".to_string() } else { p.status.clone() },
                    ));
                    if p.enabled {
                        if let Some(d) = p.retention_days {
                            rows.push(("Retention".to_string(), format!("{} days", d)));
                        }
                        rows.push((
                            "Earliest restorable".to_string(),
                            p.earliest.clone().unwrap_or_else(|| "—".to_string()),
                        ));
                        rows.push((
                            "Latest restorable".to_string(),
                            p.latest.clone().unwrap_or_else(|| "—".to_string()),
                        ));
                    }
                }
            }
            rows.push((String::new(), String::new()));
            match backups {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("Backups".to_string(), String::new()));
                    rows.push(("".to_string(), "Loading…".to_string()));
                }
                Some(crate::lazy::Lazy::Error(e)) => {
                    rows.push(("Backups".to_string(), String::new()));
                    rows.extend(error_rows(e));
                }
                Some(crate::lazy::Lazy::Loaded(list)) => {
                    rows.push((format!("Backups ({})", list.len()), String::new()));
                    if list.is_empty() {
                        rows.push(("".to_string(), "No on-demand backups".to_string()));
                    }
                    for b in list {
                        rows.push((b.name.clone(), String::new()));
                        rows.push((
                            "Status".to_string(),
                            if b.kind.is_empty() {
                                b.status.clone()
                            } else {
                                format!("{}  ·  {}", b.status, b.kind)
                            },
                        ));
                        if let Some(sz) = b.size_bytes {
                            rows.push(("Size".to_string(), fmt_bytes(sz)));
                        }
                        if let Some(c) = &b.created {
                            rows.push(("Created".to_string(), c.clone()));
                        }
                        if let Some(x) = &b.expires {
                            rows.push(("Expires".to_string(), x.clone()));
                        }
                    }
                    if list.len() >= crate::aws::services::dynamodb::DDB_BACKUP_CAP {
                        rows.push((
                            "".to_string(),
                            format!(
                                "· newest {} shown",
                                crate::aws::services::dynamodb::DDB_BACKUP_CAP
                            ),
                        ));
                    }
                }
            }
            rows
        }
        DdbTableDetailSection::Tags => match tags {
            None | Some(crate::lazy::Lazy::Loading) => {
                vec![("".to_string(), "Loading tags…".to_string())]
            }
            Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
            Some(crate::lazy::Lazy::Loaded(t)) => tag_rows(t),
        },
    }
}

/// One line for the Overview's PITR row.
fn pitr_summary(p: &crate::aws::services::dynamodb::DdbPitr) -> String {
    if !p.enabled {
        return "⚠ disabled".to_string();
    }
    match &p.latest {
        Some(l) => format!("enabled  ·  latest restorable {}", l),
        None => "enabled".to_string(),
    }
}

fn replica_summary(r: &crate::aws::services::dynamodb::DdbReplica) -> String {
    let mut s = if r.status.is_empty() { "—".to_string() } else { r.status.clone() };
    if !r.table_class.is_empty() {
        s.push_str(&format!("  ·  {}", r.table_class));
    }
    if !r.detail.is_empty() {
        s.push_str(&format!("  ·  {}", r.detail));
    }
    s
}

#[cfg(test)]
mod ddb_pitr_tests {
    use super::*;
    use crate::aws::services::dynamodb::{DdbBackup, DdbPitr, DdbReplica, DdbTable};
    use crate::lazy::Lazy;

    fn pitr_on() -> DdbPitr {
        DdbPitr {
            enabled: true,
            status: "ENABLED".into(),
            retention_days: Some(35),
            earliest: Some("2026-11-01 00:00:00".into()),
            latest: Some("2026-12-07 10:00:00".into()),
        }
    }

    fn rows(
        t: &DdbTable,
        s: DdbTableDetailSection,
        p: Option<&Lazy<DdbPitr>>,
        b: Option<&Lazy<Vec<DdbBackup>>>,
    ) -> Vec<(String, String)> {
        ddb_table_section_lines(t, s, None, p, b, None)
    }

    fn val<'a>(r: &'a [(String, String)], k: &str) -> Option<&'a str> {
        r.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn overview_warns_when_pitr_is_off_and_shows_replicas() {
        let mut t = DdbTable::test_table("t");
        t.replicas = vec![DdbReplica {
            region: "eu-west-1".into(),
            status: "ACTIVE".into(),
            detail: String::new(),
            table_class: "STANDARD".into(),
        }];
        let off = Lazy::Loaded(DdbPitr {
            enabled: false,
            status: "DISABLED".into(),
            retention_days: None,
            earliest: None,
            latest: None,
        });
        let r = rows(&t, DdbTableDetailSection::Overview, Some(&off), None);
        assert_eq!(val(&r, "PITR"), Some("⚠ disabled"));
        assert_eq!(val(&r, "  eu-west-1"), Some("ACTIVE  ·  STANDARD"));
    }

    #[test]
    fn overview_pitr_row_covers_loading_and_error() {
        let t = DdbTable::test_table("t");
        let r = rows(&t, DdbTableDetailSection::Overview, None, None);
        assert_eq!(val(&r, "PITR"), Some("…"));
        let e: Lazy<DdbPitr> = Lazy::Error("denied".into());
        let r = rows(&t, DdbTableDetailSection::Overview, Some(&e), None);
        assert_eq!(val(&r, "PITR"), Some("⚠ denied"));
    }

    #[test]
    fn backups_section_shows_the_window_and_each_backup() {
        let t = DdbTable::test_table("t");
        let p = Lazy::Loaded(pitr_on());
        let b = Lazy::Loaded(vec![DdbBackup {
            name: "nightly".into(),
            kind: "USER".into(),
            status: "AVAILABLE".into(),
            size_bytes: Some(2048),
            created: Some("2026-12-01 00:00:00".into()),
            expires: None,
            created_secs: 1,
        }]);
        let r = rows(&t, DdbTableDetailSection::Backups, Some(&p), Some(&b));
        assert_eq!(val(&r, "Retention"), Some("35 days"));
        assert_eq!(val(&r, "Latest restorable"), Some("2026-12-07 10:00:00"));
        assert!(r.iter().any(|(k, v)| k == "nightly" && v.is_empty()));
        assert!(r.iter().any(|(k, v)| k == "Status" && v == "AVAILABLE  ·  USER"));
    }

    #[test]
    fn backups_section_covers_loading_error_and_empty() {
        let t = DdbTable::test_table("t");
        let r = rows(&t, DdbTableDetailSection::Backups, None, None);
        assert!(r.iter().any(|(_, v)| v == "Loading…"));
        let e: Lazy<Vec<DdbBackup>> = Lazy::Error("denied".into());
        let r = rows(&t, DdbTableDetailSection::Backups, None, Some(&e));
        // error_rows puts the message in the key: `("  ⚠ denied", "")`.
        assert!(r.iter().any(|(k, _)| k.contains("⚠ denied")));
        let none: Lazy<Vec<DdbBackup>> = Lazy::Loaded(Vec::new());
        let r = rows(&t, DdbTableDetailSection::Backups, None, Some(&none));
        assert!(r.iter().any(|(_, v)| v == "No on-demand backups"));
    }
}
