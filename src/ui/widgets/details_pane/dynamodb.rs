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

/// A table's lazy results, one per section that fetches.
#[derive(Default)]
pub struct DdbLazy<'a> {
    pub ttl: Option<&'a crate::lazy::Lazy<(bool, Option<String>)>>,
    pub pitr: Option<&'a crate::lazy::Lazy<crate::aws::services::dynamodb::DdbPitr>>,
    pub backups: Option<&'a crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbBackup>>>,
    pub tags: Option<&'a crate::lazy::Lazy<std::collections::HashMap<String, String>>>,
    pub kinesis: Option<&'a crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbKinesisDestination>>>,
    pub insights: Option<&'a crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbInsights>>>,
    pub policy: Option<&'a crate::lazy::Lazy<Option<String>>>,
    pub jobs: Option<&'a crate::lazy::Lazy<crate::aws::services::dynamodb::DdbJobs>>,
    pub autoscaling: Option<&'a crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbReplicaScaling>>>,
    pub app_autoscaling: Option<&'a crate::lazy::Lazy<crate::aws::services::dynamodb::DdbTableScaling>>,
}

pub fn ddb_table_section_lines(table: &DdbTable, section: DdbTableDetailSection, lz: &DdbLazy) -> Vec<(String, String)> {
    let DdbLazy { ttl, pitr, backups, tags, .. } = *lz;
    match section {
        DdbTableDetailSection::Streams => ddb_streams_lines(table, lz.kinesis),
        DdbTableDetailSection::Insights => ddb_insights_lines(table, lz.insights),
        DdbTableDetailSection::Policy => ddb_policy_lines(lz.policy),
        DdbTableDetailSection::Exports => ddb_jobs_lines(lz.jobs, pitr),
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
                rows.push(("Consistency".to_string(), consistency_summary(table.consistency.as_deref())));
                for r in &table.replicas {
                    rows.push((format!("  {}", r.region), replica_summary(r)));
                }
                for (region, status) in &table.witnesses {
                    let status = if status.is_empty() { "—" } else { status };
                    rows.push((format!("  {region}"), format!("witness  ·  {status}")));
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
                rows.push((String::new(), String::new()));
                rows.extend(if table.has_replica_autoscaling() {
                    ddb_replica_scaling_rows(lz.autoscaling)
                } else {
                    ddb_table_scaling_rows(lz.app_autoscaling)
                });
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

/// What a global table's consistency mode means for a write (#403). An
/// unset mode is EVENTUAL, per the API.
fn consistency_summary(mode: Option<&str>) -> String {
    match mode {
        Some("STRONG") => "STRONG — a write is in another Region before it returns (RPO zero)".to_string(),
        Some("EVENTUAL") | None => {
            "EVENTUAL — replicas catch up asynchronously, so a Region outage can lose the latest writes".to_string()
        }
        Some(other) => other.to_string(),
    }
}

/// Streams: the table's own DynamoDB stream, then its Kinesis Data Streams
/// destinations (change data capture).
fn ddb_streams_lines(
    table: &DdbTable,
    kinesis: Option<&crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbKinesisDestination>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("DynamoDB Stream".to_string(), String::new())];
    rows.push((
        "Status".to_string(),
        if table.stream_enabled { "enabled".to_string() } else { "disabled".to_string() },
    ));
    if table.stream_enabled {
        rows.push(("View Type".to_string(), table.stream_view_type.clone().unwrap_or_else(|| "—".to_string())));
    }
    rows.push((String::new(), String::new()));
    match kinesis {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("Kinesis Data Streams".to_string(), String::new()));
            rows.push((String::new(), "Loading…".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.push(("Kinesis Data Streams".to_string(), String::new()));
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(list)) => {
            rows.push((format!("Kinesis Data Streams ({})", list.len()), String::new()));
            if list.is_empty() {
                rows.push((String::new(), "None — changes go to no Kinesis stream".to_string()));
            }
            for d in list {
                rows.push((String::new(), String::new()));
                rows.push(("Stream".to_string(), d.stream_arn.clone()));
                rows.push(("Status".to_string(), if d.status.is_empty() { "—".to_string() } else { d.status.clone() }));
                if !d.detail.is_empty() {
                    rows.push(("Detail".to_string(), d.detail.clone()));
                }
                if !d.precision.is_empty() {
                    rows.push(("Timestamps".to_string(), d.precision.to_lowercase()));
                }
            }
        }
    }
    rows
}

fn insights_mode(mode: &str) -> &str {
    match mode {
        "ACCESSED_AND_THROTTLED_KEYS" => "most-accessed and throttled keys",
        "THROTTLED_KEYS" => "throttled keys only",
        other => other,
    }
}

/// Contributor Insights on the table and each index. One with no entry has
/// never had it turned on, which reads the same as DISABLED.
fn ddb_insights_lines(
    table: &DdbTable,
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbInsights>>>,
) -> Vec<(String, String)> {
    let list = match state {
        None | Some(crate::lazy::Lazy::Loading) => return vec![("Contributor Insights".to_string(), "Loading…".to_string())],
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(l)) => l,
    };
    let mut rows = vec![("Contributor Insights".to_string(), String::new())];
    rows.push(("  · a CloudWatch rule per table or index: its most-used keys".to_string(), String::new()));
    let line = |index: Option<&str>| -> String {
        match list.iter().find(|c| c.index.as_deref() == index) {
            Some(c) if c.status == "ENABLED" && !c.mode.is_empty() => format!("ENABLED  ·  {}", insights_mode(&c.mode)),
            Some(c) if !c.status.is_empty() => c.status.clone(),
            _ => "DISABLED".to_string(),
        }
    };
    rows.push(("Table".to_string(), line(None)));
    let names: Vec<&str> = table.gsis.iter().map(|g| g.name.as_str()).collect();
    for name in &names {
        rows.push((format!("  {name}"), line(Some(name))));
    }
    // Entries for indexes DescribeTable no longer lists (dropped since).
    for c in list {
        if let Some(i) = &c.index {
            if !names.contains(&i.as_str()) {
                rows.push((format!("  {i}"), line(Some(i))));
            }
        }
    }
    rows
}

/// The table's resource-based policy, pretty-printed (rendered as JSON).
fn ddb_policy_lines(state: Option<&crate::lazy::Lazy<Option<String>>>) -> Vec<(String, String)> {
    match state {
        None | Some(crate::lazy::Lazy::Loading) => vec![("Policy".to_string(), "Loading…".to_string())],
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(None)) => {
            vec![(String::new(), "No resource-based policy — IAM policies alone decide access".to_string())]
        }
        Some(crate::lazy::Lazy::Loaded(Some(p))) => serde_json::from_str::<serde_json::Value>(p)
            .ok()
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
            .unwrap_or_else(|| p.clone())
            .lines()
            .map(|l| (format!(" {l}"), String::new()))
            .collect(),
    }
}

/// One direction's auto scaling: `5–100 units  ·  target 70%`.
fn scaling_line(s: Option<&crate::aws::services::dynamodb::DdbScaling>) -> String {
    let Some(s) = s else {
        return "not set — fixed capacity".to_string();
    };
    if s.disabled {
        return "disabled — fixed capacity".to_string();
    }
    let range = match (s.min, s.max) {
        (Some(a), Some(b)) => format!("{a}–{b} units"),
        (Some(a), None) => format!("min {a} units"),
        (None, Some(b)) => format!("max {b} units"),
        (None, None) => "—".to_string(),
    };
    let mut parts = vec![range];
    parts.extend(s.target.map(|t| format!("target {}% utilisation", (t * 10.0).round() / 10.0)));
    parts.extend(s.notes.iter().cloned());
    parts.join("  ·  ")
}

/// Read and Write for the table or replica, then a pair per index, each index
/// key starting with `indent`. JSON output nests indented rows inside the row
/// above them (the table's Write), so new callers pass `""`.
fn scaling_rows(
    indent: &str,
    read: Option<&crate::aws::services::dynamodb::DdbScaling>,
    write: Option<&crate::aws::services::dynamodb::DdbScaling>,
    indexes: &[(
        String,
        Option<crate::aws::services::dynamodb::DdbScaling>,
        Option<crate::aws::services::dynamodb::DdbScaling>,
    )],
) -> Vec<(String, String)> {
    let mut rows = vec![("Read".to_string(), scaling_line(read)), ("Write".to_string(), scaling_line(write))];
    for (name, read, write) in indexes {
        rows.push((format!("{indent}{name} read"), scaling_line(read.as_ref())));
        rows.push((format!("{indent}{name} write"), scaling_line(write.as_ref())));
    }
    rows
}

/// Capacity's auto scaling block for a provisioned single-Region table.
fn ddb_table_scaling_rows(
    state: Option<&crate::lazy::Lazy<crate::aws::services::dynamodb::DdbTableScaling>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("Auto scaling".to_string(), String::new())];
    match state {
        None | Some(crate::lazy::Lazy::Loading) => rows.push((String::new(), "Loading…".to_string())),
        Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(crate::lazy::Lazy::Loaded(s)) => {
            rows.extend(scaling_rows("", s.read.as_ref(), s.write.as_ref(), &s.indexes));
            if let Some(e) = &s.policy_error {
                rows.extend(error_rows(&format!("Scaling policies unavailable: {e}")));
            }
        }
    }
    rows
}

/// Capacity's auto scaling block for a provisioned global table.
fn ddb_replica_scaling_rows(
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::dynamodb::DdbReplicaScaling>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("Replica auto scaling".to_string(), String::new())];
    let list = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(crate::lazy::Lazy::Loaded(l)) => l,
    };
    if list.is_empty() {
        rows.push((String::new(), "No replicas reported".to_string()));
    }
    for r in list {
        rows.push((String::new(), String::new()));
        let head = if r.status.is_empty() { r.region.clone() } else { format!("{}  ·  {}", r.region, r.status) };
        rows.push((head, String::new()));
        // Indented since v0.18.0: the JSON shape is a contract (docs/HEADLESS.md).
        rows.extend(scaling_rows("  ", r.read.as_ref(), r.write.as_ref(), &r.indexes));
    }
    rows
}

fn export_kind(kind: &str) -> &str {
    match kind {
        "FULL_EXPORT" => "Full export",
        "INCREMENTAL_EXPORT" => "Incremental export",
        "" => "Export",
        other => other,
    }
}

fn dash(s: &str) -> String {
    if s.is_empty() { "—".to_string() } else { s.to_string() }
}

/// Exports: the table's S3 export jobs, then the import that created it.
fn ddb_jobs_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::dynamodb::DdbJobs>>,
    pitr: Option<&crate::lazy::Lazy<crate::aws::services::dynamodb::DdbPitr>>,
) -> Vec<(String, String)> {
    use crate::aws::services::dynamodb::DDB_JOB_CAP;
    let jobs = match state {
        None | Some(crate::lazy::Lazy::Loading) => return vec![("Exports to S3".to_string(), "Loading…".to_string())],
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(j)) => j,
    };
    let mut rows = Vec::new();
    match &jobs.exports {
        Err(e) => {
            rows.push(("Exports to S3".to_string(), String::new()));
            rows.extend(error_rows(e));
        }
        Ok(list) => {
            rows.push((format!("Exports to S3 ({})", list.len()), String::new()));
            if list.is_empty() {
                let pitr_off = matches!(pitr, Some(crate::lazy::Lazy::Loaded(p)) if !p.enabled);
                rows.push((
                    String::new(),
                    if pitr_off {
                        "No exports — an export needs point-in-time recovery, which is off".to_string()
                    } else {
                        "No exports".to_string()
                    },
                ));
            }
            for x in list {
                rows.push((String::new(), String::new()));
                let head = match &x.started {
                    Some(t) => format!("{}  ·  {}", export_kind(&x.kind), t),
                    None => export_kind(&x.kind).to_string(),
                };
                rows.push((head, String::new()));
                rows.push(("Status".to_string(), dash(&x.status)));
                if let Some(t) = &x.export_time {
                    rows.push(("Data as of".to_string(), t.clone()));
                }
                if let Some(w) = &x.window {
                    rows.push(("Window".to_string(), w.clone()));
                }
                if !x.destination.is_empty() {
                    rows.push(("Destination".to_string(), x.destination.clone()));
                }
                if !x.format.is_empty() {
                    rows.push(("Format".to_string(), x.format.clone()));
                }
                if let Some(n) = x.item_count {
                    rows.push(("Items".to_string(), n.to_string()));
                }
                if let Some(b) = x.billed_bytes {
                    rows.push(("Billed size".to_string(), fmt_bytes(b)));
                }
                if let Some(e) = &x.ended {
                    rows.push(("Ended".to_string(), e.clone()));
                }
                if !x.failure.is_empty() {
                    rows.push(("Failure".to_string(), format!("⚠ {}", x.failure)));
                }
                rows.push(("ARN".to_string(), x.arn.clone()));
            }
            if jobs.more_exports {
                rows.push((String::new(), format!("· first {DDB_JOB_CAP} shown")));
            }
        }
    }
    rows.push((String::new(), String::new()));
    match &jobs.imports {
        Err(e) => {
            rows.push(("Imports from S3".to_string(), String::new()));
            rows.extend(error_rows(e));
        }
        Ok(list) => {
            rows.push((format!("Imports from S3 ({})", list.len()), String::new()));
            if list.is_empty() {
                rows.push((String::new(), "None — this table wasn't created by an S3 import".to_string()));
            }
            for i in list {
                rows.push((String::new(), String::new()));
                rows.push((format!("Import  ·  {}", i.started.clone().unwrap_or_else(|| "—".to_string())), String::new()));
                rows.push(("Status".to_string(), dash(&i.status)));
                if !i.source.is_empty() {
                    rows.push(("Source".to_string(), i.source.clone()));
                }
                if !i.format.is_empty() {
                    rows.push(("Format".to_string(), i.format.clone()));
                }
                if let (Some(imp), Some(proc)) = (i.imported, i.processed) {
                    rows.push(("Items".to_string(), format!("{imp} imported of {proc} processed")));
                }
                if i.errors > 0 {
                    rows.push(("Errors".to_string(), format!("⚠ {} items failed — see the log group", i.errors)));
                }
                if !i.log_group.is_empty() {
                    rows.push(("Log group".to_string(), i.log_group.clone()));
                }
                if let Some(e) = &i.ended {
                    rows.push(("Ended".to_string(), e.clone()));
                }
                if !i.failure.is_empty() {
                    rows.push(("Failure".to_string(), format!("⚠ {}", i.failure)));
                }
                rows.push(("ARN".to_string(), i.arn.clone()));
            }
            if jobs.more_imports {
                rows.push((String::new(), format!("· newest {DDB_JOB_CAP} shown")));
            }
        }
    }
    rows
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
        ddb_table_section_lines(t, s, &DdbLazy { pitr: p, backups: b, ..Default::default() })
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
