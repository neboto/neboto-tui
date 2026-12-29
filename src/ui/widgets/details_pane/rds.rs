use super::*;

pub(super) fn render_rds_snapshot_split(app: &App, snap: &RdsSnapshot, area: Rect, frame: &mut Frame) {
    let subtitle = format!("{} {}", snap.engine, snap.engine_version);
    render_simple_split(
        app,
        area,
        frame,
        snap.resource_type(),
        &snap.id,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_SNAPSHOT_SECTIONS),
    );
}

pub fn rds_snapshot_section_lines(
    snap: &RdsSnapshot,
    section: RdsSnapshotDetailSection,
) -> Vec<(String, String)> {
    match section {
        RdsSnapshotDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("Snapshot ID".to_string(), snap.id.clone()),
                (
                    if snap.is_cluster {
                        "Source Cluster".to_string()
                    } else {
                        "Source DB".to_string()
                    },
                    snap.source.clone(),
                ),
                ("Type".to_string(), snap.snapshot_type.clone()),
                (
                    "Engine".to_string(),
                    format!("{} {}", snap.engine, snap.engine_version),
                ),
                ("Status".to_string(), snap.status.clone()),
            ];
            if snap.status == "creating" {
                rows.push(("Progress".to_string(), format!("⚠ {}%", snap.percent_progress)));
            }
            if let Some(src) = &snap.copy_source {
                rows.push(("Copied From".to_string(), src.clone()));
            }
            if snap.allocated_storage > 0 {
                rows.push((
                    "Allocated Storage".to_string(),
                    format!("{} GiB", snap.allocated_storage),
                ));
            }
            if let Some(st) = &snap.storage_type {
                rows.push(("Storage Type".to_string(), st.clone()));
            }
            if let Some(tp) = snap.storage_throughput {
                rows.push(("Storage Throughput".to_string(), format!("{} MiB/s", tp)));
            }
            if let Some(lm) = &snap.license_model {
                rows.push(("License Model".to_string(), lm.clone()));
            }
            rows.push((
                "IAM Auth".to_string(),
                if snap.iam_auth_enabled { "Enabled".to_string() } else { "Disabled".to_string() },
            ));

            rows.push((String::new(), String::new()));
            if let Some(vpc) = &snap.vpc_id {
                rows.push(("VPC".to_string(), vpc.clone()));
            }
            if let Some(az) = &snap.availability_zone {
                rows.push(("Availability Zone".to_string(), az.clone()));
            }
            if let Some(port) = snap.port {
                if port > 0 {
                    rows.push(("Port".to_string(), port.to_string()));
                }
            }

            rows.push((String::new(), String::new()));
            if let Some(c) = &snap.created {
                rows.push(("Created".to_string(), c.clone()));
            }
            if let Some(c) = &snap.source_created {
                rows.push((
                    if snap.is_cluster {
                        "Cluster Created".to_string()
                    } else {
                        "Instance Created".to_string()
                    },
                    c.clone(),
                ));
            }
            rows
        }
        RdsSnapshotDetailSection::Encryption => {
            let mut rows = vec![
                (String::new(), String::new()),
                (
                    "Encrypted".to_string(),
                    if snap.encrypted {
                        "✓ yes".to_string()
                    } else {
                        "✗ no".to_string()
                    },
                ),
            ];
            if let Some(k) = &snap.kms_key_id {
                rows.push(("KMS Key".to_string(), k.clone()));
            }
            if !snap.encrypted {
                rows.push((String::new(), String::new()));
                rows.push((
                    "  Snapshot storage is not encrypted at rest.".to_string(),
                    String::new(),
                ));
            }
            rows
        }
        RdsSnapshotDetailSection::Tags => tag_rows(&snap.tags),
    }
}

pub(super) fn render_rds_param_group_split(
    app: &App,
    pg: &crate::aws::services::rds::RdsParamGroup,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!(
        "{} · {}",
        pg.family,
        if pg.is_cluster { "cluster" } else { "instance" },
    );
    render_simple_split(
        app,
        area,
        frame,
        pg.resource_type(),
        &pg.name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_PARAM_GROUP_SECTIONS),
    );
}

pub fn rds_param_group_section_lines(
    pg: &crate::aws::services::rds::RdsParamGroup,
    section: crate::aws::services::rds::RdsParamGroupDetailSection,
    params_state: Option<
        &crate::lazy::Lazy<(Vec<crate::aws::services::rds::RdsParameter>, usize)>,
    >,
) -> Vec<(String, String)> {
    use crate::aws::services::rds::RdsParamGroupDetailSection;
    let mut rows = vec![(String::new(), String::new())];
    match section {
        RdsParamGroupDetailSection::Overview => {
            rows.push(("Name".to_string(), pg.name.clone()));
            rows.push((
                "Kind".to_string(),
                if pg.is_cluster {
                    "cluster parameter group".to_string()
                } else {
                    "instance parameter group".to_string()
                },
            ));
            rows.push(("Family".to_string(), pg.family.clone()));
            rows.push(("Description".to_string(), pg.description.clone()));
            if !pg.arn.is_empty() {
                rows.push(("ARN".to_string(), pg.arn.clone()));
            }
            if pg.name.starts_with("default.") {
                rows.push((String::new(), String::new()));
                rows.push((
                    "  · engine default — not modifiable".to_string(),
                    String::new(),
                ));
            }
        }
        RdsParamGroupDetailSection::Parameters => match params_state {
            None | Some(crate::lazy::Lazy::Loading) => {
                rows.push(("  Loading…".to_string(), String::new()));
            }
            Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
            Some(crate::lazy::Lazy::Loaded((params, total))) => {
                let modified = params.iter().filter(|p| p.source == "user").count();
                let header = if *total > params.len() {
                    format!(
                        "Parameters — {} modified · showing {} of {}",
                        modified,
                        params.len(),
                        total
                    )
                } else {
                    format!("Parameters ({}) — {} modified", params.len(), modified)
                };
                rows.push((header, String::new()));
                rows.push((String::new(), String::new()));
                if params.is_empty() {
                    rows.push(("  No parameters".to_string(), String::new()));
                }
                // The fetch sorts user-overridden first; split the two blocks
                // with group headers when both exist.
                if modified > 0 {
                    rows.push(("Modified".to_string(), String::new()));
                    rows.push((String::new(), String::new()));
                }
                let mut in_defaults = modified == 0;
                for p in params {
                    if !in_defaults && p.source != "user" {
                        in_defaults = true;
                        rows.push((String::new(), String::new()));
                        rows.push(("Engine Defaults".to_string(), String::new()));
                        rows.push((String::new(), String::new()));
                    }
                    let value = match &p.value {
                        Some(v) if !v.is_empty() => v.clone(),
                        _ => "—".to_string(),
                    };
                    let mut label = format!("  {}", p.name);
                    if p.apply_type == "static" {
                        // Static params need a reboot to apply.
                        label.push_str(" ·static");
                    }
                    rows.push((label, value));
                }
            }
        },
        RdsParamGroupDetailSection::Tags => rows.extend(tag_rows(&pg.tags)),
    }
    rows.push((String::new(), String::new()));
    rows
}

// ── RDS Proxy split pane ──────────────────────────────────────────────────────

pub(super) fn render_rds_proxy_split(
    app: &App,
    proxy: &crate::aws::services::rds::RdsProxy,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!("{} · {}", proxy.engine_family, proxy.status);
    render_simple_split(
        app,
        area,
        frame,
        "RDS Proxy",
        &proxy.name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_PROXY_SECTIONS),
    );
}

pub fn rds_proxy_section_lines(
    proxy: &crate::aws::services::rds::RdsProxy,
    section: crate::aws::services::rds::RdsProxyDetailSection,
    targets_state: Option<&crate::lazy::Lazy<crate::aws::services::rds::RdsProxyTargets>>,
) -> Vec<(String, String)> {
    use crate::aws::services::rds::RdsProxyDetailSection;
    let mut rows = vec![(String::new(), String::new())];
    match section {
        RdsProxyDetailSection::Overview => rows.extend(rds_proxy_overview_rows(proxy)),
        RdsProxyDetailSection::Targets => match targets_state {
            None | Some(crate::lazy::Lazy::Loading) => {
                rows.push((String::new(), "Loading…".to_string()));
            }
            Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
            Some(crate::lazy::Lazy::Loaded(t)) => rows.extend(rds_proxy_target_rows(t)),
        },
        RdsProxyDetailSection::Endpoints => rows.extend(rds_proxy_endpoint_rows(proxy)),
        RdsProxyDetailSection::Tags => rows.extend(tag_rows(&proxy.tags)),
    }
    rows.push((String::new(), String::new()));
    rows
}

fn rds_proxy_overview_rows(p: &crate::aws::services::rds::RdsProxy) -> Vec<(String, String)> {
    let kv = |k: &str, v: String| (format!("  {k}"), v);
    let mut rows = vec![
        ("Proxy".to_string(), String::new()),
        (String::new(), String::new()),
        kv("Name", p.name.clone()),
        kv("Status", p.status.clone()),
        kv("Engine Family", p.engine_family.clone()),
    ];
    if let Some(e) = &p.endpoint {
        rows.push(kv("Endpoint", e.clone()));
    }
    if !p.arn.is_empty() {
        rows.push(kv("ARN", p.arn.clone()));
    }
    if let Some(c) = &p.created {
        rows.push(kv("Created", c.clone()));
    }
    if let Some(u) = &p.updated {
        rows.push(kv("Updated", u.clone()));
    }

    rows.push((String::new(), String::new()));
    rows.push(("Network".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    if let Some(v) = &p.vpc_id {
        rows.push(kv("VPC", v.clone()));
    }
    for s in &p.subnet_ids {
        rows.push(kv("Subnet", s.clone()));
    }
    for sg in &p.security_group_ids {
        rows.push(kv("Security Group", sg.clone()));
    }
    if let Some(t) = &p.endpoint_network_type {
        rows.push(kv("Endpoint Network", t.clone()));
    }
    if let Some(t) = &p.target_network_type {
        rows.push(kv("Target Network", t.clone()));
    }

    rows.push((String::new(), String::new()));
    rows.push(("Security".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    rows.push(kv(
        "Require TLS",
        if p.require_tls { "✓ yes" } else { "✗ no — clients may connect in plaintext" }.to_string(),
    ));
    if let Some(r) = &p.role_arn {
        rows.push(kv("IAM Role", r.clone()));
    }
    if let Some(s) = &p.default_auth_scheme {
        rows.push(kv("Default Auth Scheme", s.clone()));
    }
    if let Some(t) = p.idle_client_timeout {
        rows.push(kv("Idle Client Timeout", idle_timeout_text(t)));
    }
    rows.push(kv(
        "Debug Logging",
        if p.debug_logging {
            // AWS's own warning: it logs SQL statement text, sensitive data included.
            "⚠ on — logs SQL statement text".to_string()
        } else {
            "off".to_string()
        },
    ));

    rows.push((String::new(), String::new()));
    rows.push((format!("Authentication ({})", p.auth.len()), String::new()));
    rows.push((String::new(), String::new()));
    if p.auth.is_empty() {
        rows.push((String::new(), "No credentials configured".to_string()));
    }
    for a in &p.auth {
        let who = a
            .user_name
            .clone()
            .or_else(|| a.description.clone())
            .unwrap_or_else(|| "any database user".to_string());
        let mut how: Vec<String> = Vec::new();
        if let Some(s) = &a.auth_scheme {
            how.push(s.clone());
        }
        if let Some(i) = &a.iam_auth {
            how.push(format!("IAM {}", i.to_lowercase()));
        }
        if let Some(c) = &a.client_password_auth_type {
            how.push(c.clone());
        }
        rows.push((format!("  {who}"), how.join(" · ")));
        // A reference only — neboto never resolves the secret's value.
        if let Some(s) = &a.secret_arn {
            rows.push(("    Secret".to_string(), s.clone()));
        }
    }

    // Preview of the Endpoints tab (section 3), capped like every Overview
    // preview, through the tab's own line formatter.
    if !p.endpoints.is_empty() {
        const PREVIEW: usize = 8;
        rows.push((String::new(), String::new()));
        rows.push((format!("Endpoints ({})", p.endpoints.len()), String::new()));
        rows.push((String::new(), String::new()));
        rows.extend(p.endpoints.iter().take(PREVIEW).map(rds_proxy_endpoint_line));
        if p.endpoints.len() > PREVIEW {
            rows.push((
                format!("  · {} more — 3 <Tab>", p.endpoints.len() - PREVIEW),
                String::new(),
            ));
        }
    }
    rows
}

/// One endpoint's summary row, shared by the Overview preview and the tab.
fn rds_proxy_endpoint_line(e: &crate::aws::services::rds::RdsProxyEndpoint) -> (String, String) {
    let role = match e.target_role.as_deref() {
        Some("READ_ONLY") => "read-only",
        Some("READ_WRITE") => "read/write",
        Some(other) => other,
        None => "—",
    };
    let status = if e.status == "available" || e.status.is_empty() {
        String::new()
    } else {
        format!(" · ⚠ {}", e.status)
    };
    (format!("  {}", e.name), format!("{role}{status}"))
}

fn rds_proxy_endpoint_rows(p: &crate::aws::services::rds::RdsProxy) -> Vec<(String, String)> {
    let kv = |k: &str, v: String| (format!("    {k}"), v);
    let mut rows = Vec::new();
    if let Some(e) = &p.endpoints_error {
        rows.extend(error_rows(e));
        return rows;
    }
    rows.push(("Default".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    rows.push(("  Endpoint".to_string(), p.endpoint.clone().unwrap_or_else(|| "—".to_string())));
    rows.push(("  Role".to_string(), "read/write".to_string()));
    rows.push((String::new(), String::new()));
    rows.push((format!("Additional ({})", p.endpoints.len()), String::new()));
    rows.push((String::new(), String::new()));
    if p.endpoints.is_empty() {
        rows.push((String::new(), "No additional endpoints — clients use the default".to_string()));
    }
    for e in &p.endpoints {
        rows.push(rds_proxy_endpoint_line(e));
        if let Some(h) = &e.endpoint {
            rows.push(kv("Endpoint", h.clone()));
        }
        if let Some(v) = &e.vpc_id {
            rows.push(kv("VPC", v.clone()));
            if p.vpc_id.as_ref().is_some_and(|pv| pv != v) {
                rows.push(("    · another VPC than the proxy's".to_string(), String::new()));
            }
        }
        for s in &e.subnet_ids {
            rows.push(kv("Subnet", s.clone()));
        }
        for sg in &e.security_group_ids {
            rows.push(kv("Security Group", sg.clone()));
        }
        if let Some(t) = &e.network_type {
            rows.push(kv("Network", t.clone()));
        }
        if !e.arn.is_empty() {
            rows.push(kv("ARN", e.arn.clone()));
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

fn rds_proxy_target_rows(t: &crate::aws::services::rds::RdsProxyTargets) -> Vec<(String, String)> {
    let kv = |k: &str, v: String| (format!("  {k}"), v);
    let mut rows = Vec::new();
    for g in &t.groups {
        let label = if g.is_default {
            format!("Target Group: {} (default)", g.name)
        } else {
            format!("Target Group: {}", g.name)
        };
        rows.push((label, String::new()));
        rows.push((String::new(), String::new()));
        if let Some(s) = &g.status {
            rows.push(kv("Status", s.clone()));
        }
        if let Some(n) = g.max_connections_percent {
            rows.push(kv("Max Connections", format!("{n}% of the database's max_connections")));
        }
        if let Some(n) = g.max_idle_connections_percent {
            rows.push(kv("Max Idle Connections", format!("{n}%")));
        }
        if let Some(n) = g.borrow_timeout_secs {
            rows.push(kv("Borrow Timeout", format!("{n}s")));
        }
        if !g.session_pinning_filters.is_empty() {
            rows.push(kv("Session Pinning Filters", g.session_pinning_filters.join(", ")));
        }
        if let Some(q) = &g.init_query {
            rows.push(kv("Init Query", q.clone()));
        }
        rows.push((String::new(), String::new()));
    }

    let unhealthy = t
        .targets
        .iter()
        // Only UNAVAILABLE is a fault: REGISTERING is transient (a new proxy or
        // target) and UNUSED is a target the proxy isn't routing to.
        .filter(|x| x.health_state.as_deref() == Some("UNAVAILABLE"))
        .count();
    let header = if unhealthy > 0 {
        format!("Targets ({}) — ⚠ {} not available", t.targets.len(), unhealthy)
    } else {
        format!("Targets ({})", t.targets.len())
    };
    rows.push((header, String::new()));
    rows.push((String::new(), String::new()));
    if t.targets.is_empty() {
        rows.push((String::new(), "No targets registered — the proxy has nothing to route to".to_string()));
    }
    for x in &t.targets {
        // Row labels are keyed by `rds_row_jump_target`: "Target DB" →
        // Instances, "Cluster" → Clusters.
        let label = match x.kind.as_str() {
            "TRACKED_CLUSTER" => "Cluster",
            "RDS_INSTANCE" => "Target DB",
            _ => "Endpoint",
        };
        let id = x
            .resource_id
            .clone()
            .or_else(|| x.endpoint.clone())
            .unwrap_or_else(|| "—".to_string());
        rows.push((format!("  {label}"), id));
        let health = match x.health_state.as_deref() {
            Some("AVAILABLE") => "✓ available".to_string(),
            Some(state) => {
                let mut v = if state == "UNAVAILABLE" {
                    format!("⚠ {}", state.to_lowercase())
                } else {
                    // Dimmed annotation (`· ` prefix), not a warning.
                    format!("· {}", state.to_lowercase())
                };
                if let Some(r) = &x.health_reason {
                    v.push_str(&format!(" · {r}"));
                }
                if let Some(d) = &x.health_description {
                    v.push_str(&format!(" — {d}"));
                }
                v
            }
            // Tracked clusters carry no health of their own; their instances do.
            None => "—".to_string(),
        };
        rows.push(("    Health".to_string(), health));
        if let Some(r) = &x.role {
            rows.push(("    Role".to_string(), r.clone()));
        }
        if let (Some(e), "RDS_INSTANCE") = (&x.endpoint, x.kind.as_str()) {
            let ep = match x.port {
                Some(p) => format!("{e}:{p}"),
                None => e.clone(),
            };
            rows.push(("    Endpoint".to_string(), ep));
        }
        if let Some(c) = x.tracked_cluster.as_ref().filter(|_| x.kind != "TRACKED_CLUSTER") {
            rows.push(("    Tracked Cluster".to_string(), c.clone()));
        }
    }
    rows
}

// ── RDS Instance Split Pane ───────────────────────────────────────────────────

pub(super) fn render_rds_instance_split(app: &App, db: &RdsInstance, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let extras = if crate::aws::services::rds::RdsInstanceDetailSection::from_index(
        app.detail_section_index(),
    ) == crate::aws::services::rds::RdsInstanceDetailSection::Logs
    {
        "e open file"
    } else {
        ""
    };
    let footer = detail_footer(app, focused, 9, extras);

    let mut block = theme::pane_block(db.resource_type(), focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_rds_header_lines(db);
    let header_lines = one_row_header(app, header_lines, area.width.saturating_sub(2) as usize);
    let header_h = header_lines.len() as u16;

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

    frame.render_widget(Paragraph::new(header_lines), chunks[0]);
    render_hr(chunks[1], frame);
    render_rds_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_rds_header_lines(db: &RdsInstance) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            db.db_identifier.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::raw(""));
    lines.push(header_kv(
        "Engine",
        &format!("{} {}", db.engine, db.engine_version),
    ));
    lines.push(header_kv("Class", &db.db_instance_class));
    lines.push(header_kv("Status", &db.status));
    if let Some(addr) = &db.endpoint_address {
        let port_str = db.endpoint_port.map(|p| format!(":{}", p)).unwrap_or_default();
        lines.push(header_kv("Endpoint", &format!("{}{}", addr, port_str)));
    }
    lines.push(header_kv("AZ", &db.availability_zone));

    if !db.pending_modifications.is_empty() {
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!(
                    "⚠ {} pending modification{}",
                    db.pending_modifications.len(),
                    if db.pending_modifications.len() == 1 { "" } else { "s" },
                ),
                Style::default().fg(theme::warning()),
            ),
        ]));
    }

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_rds_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(
        app,
        area,
        frame,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_INSTANCE_SECTIONS),
    );
}

pub fn rds_instance_section_lines(
    db: &RdsInstance,
    section: RdsInstanceDetailSection,
    pi_state: Option<&crate::lazy::Lazy<crate::aws::services::rds::RdsPiData>>,
    snapshots: &[&RdsSnapshot],
    maint_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsPendingAction>>>,
    events_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsEvent>>>,
    logs_state: Option<
        &crate::lazy::Lazy<(Vec<crate::aws::services::rds::RdsLogFile>, usize)>,
    >,
    today: chrono::NaiveDate,
    cluster_setting: Option<&str>,
) -> Vec<(String, String)> {
    match section {
        RdsInstanceDetailSection::Overview => rds_config_lines(db, today, cluster_setting),
        RdsInstanceDetailSection::Storage => rds_storage_lines(db),
        RdsInstanceDetailSection::Network => rds_network_lines(db),
        RdsInstanceDetailSection::PerfInsights => rds_pi_lines(db, pi_state),
        RdsInstanceDetailSection::Backups => rds_instance_backups_lines(db, snapshots),
        RdsInstanceDetailSection::Maintenance => rds_maintenance_lines(
            &db.preferred_maintenance_window,
            db.auto_minor_version_upgrade,
            db.ca_certificate_identifier.as_deref(),
            db.ca_valid_till.as_deref(),
            &db.pending_modifications,
            maint_state,
        ),
        RdsInstanceDetailSection::Events => rds_events_lines(events_state),
        RdsInstanceDetailSection::Logs => rds_logs_lines(logs_state),
        RdsInstanceDetailSection::Tags => rds_tags_lines(db),
        // Answered by `get_detail_lines` (it owns the lazy state); kept
        // exhaustive here so a direct call still renders.
        RdsInstanceDetailSection::Recommendations => rds_recommendation_lines(db.engine_family(), None),
    }
}

/// The instance Logs section: native DB log files (error/, postgresql.log.*)
/// from `DescribeDBLogFiles` — `e` on a "Log File" row downloads its tail
/// into `$EDITOR`.
pub(super) fn rds_logs_lines(
    logs_state: Option<&crate::lazy::Lazy<(Vec<crate::aws::services::rds::RdsLogFile>, usize)>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];

    match logs_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(crate::lazy::Lazy::Loaded((files, total))) => {
            let header = if *total > files.len() {
                format!("Log Files — latest {} of {}", files.len(), total)
            } else {
                format!("Log Files ({})", files.len())
            };
            rows.push((header, String::new()));
            rows.push((String::new(), String::new()));
            if files.is_empty() {
                rows.push(("  No log files reported".to_string(), String::new()));
            } else {
                rows.push((
                    "  · e on a row opens the file's tail in $EDITOR".to_string(),
                    String::new(),
                ));
                rows.push((String::new(), String::new()));
                for f in files {
                    rows.push(("  Log File".to_string(), f.name.clone()));
                    let mut info = format!("    · {}", fmt_bytes(f.size_bytes));
                    if let Some(w) = &f.last_written {
                        info.push_str(&format!(" · last written {}", w));
                    }
                    rows.push((info, String::new()));
                }
            }
        }
    }

    rows.push((String::new(), String::new()));
    rows
}

/// The sibling-snapshot listing both Backups sections share — one jumpable
/// "Snapshot" row per snapshot (newest first) plus a dim annotation line.
pub(super) fn rds_snapshot_rows(snapshots: &[&RdsSnapshot]) -> Vec<(String, String)> {
    let mut rows = vec![
        (String::new(), String::new()),
        (format!("Snapshots ({})", snapshots.len()), String::new()),
        (String::new(), String::new()),
    ];
    if snapshots.is_empty() {
        rows.push(("  No snapshots for this database".to_string(), String::new()));
        return rows;
    }
    let mut sorted: Vec<&&RdsSnapshot> = snapshots.iter().collect();
    sorted.sort_by(|a, b| b.created.cmp(&a.created));
    for s in sorted {
        rows.push(("  Snapshot".to_string(), s.id.clone()));
        let mut info = format!("    · {} · {}", s.snapshot_type, s.status);
        if s.allocated_storage > 0 {
            info.push_str(&format!(" · {} GiB", s.allocated_storage));
        }
        if let Some(c) = &s.created {
            info.push_str(&format!(" · {}", c));
        }
        rows.push((info, String::new()));
    }
    rows
}

/// The Maintenance section both RDS panes share: window + auto-upgrade + CA
/// certificate, the eager pending-modification rows, and the lazy pending
/// maintenance actions.
pub(super) fn rds_maintenance_lines(
    maintenance_window: &str,
    auto_minor_upgrade: bool,
    ca_cert: Option<&str>,
    ca_valid_till: Option<&str>,
    pending_modifications: &[(String, String)],
    maint_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsPendingAction>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];

    rows.push(("Maintenance Window".to_string(), maintenance_window.to_string()));
    rows.push((
        "Auto Minor Upgrade".to_string(),
        if auto_minor_upgrade { "✓ enabled".to_string() } else { "disabled".to_string() },
    ));
    if let Some(cert) = ca_cert {
        rows.push(("CA Certificate".to_string(), cert.to_string()));
        if let Some(till) = ca_valid_till {
            rows.push(("  Valid Until".to_string(), till.to_string()));
        }
    }

    rows.push((String::new(), String::new()));
    rows.push((
        format!("Pending Modifications ({})", pending_modifications.len()),
        String::new(),
    ));
    rows.push((String::new(), String::new()));
    if pending_modifications.is_empty() {
        rows.push(("  · none".to_string(), String::new()));
    } else {
        for (k, v) in pending_modifications {
            rows.push((format!("  ⚠ {}", k), v.clone()));
        }
    }

    rows.push((String::new(), String::new()));
    rows.push(("Pending Maintenance Actions".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    match maint_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(crate::lazy::Lazy::Loaded(actions)) => {
            if actions.is_empty() {
                rows.push(("  · none scheduled".to_string(), String::new()));
            } else {
                for a in actions {
                    rows.push((format!("  ⚠ {}", a.action), String::new()));
                    if let Some(d) = &a.description {
                        rows.push((format!("    · {}", d), String::new()));
                    }
                    if let Some(d) = &a.current_apply_date {
                        rows.push(("    Applies".to_string(), d.clone()));
                    }
                    if let Some(d) = &a.auto_applied_after {
                        rows.push(("    Auto-Applied After".to_string(), d.clone()));
                    }
                    if let Some(d) = &a.forced_apply_date {
                        rows.push(("    Forced By".to_string(), d.clone()));
                    }
                    if let Some(s) = &a.opt_in_status {
                        if !s.is_empty() {
                            rows.push(("    Opt-In Status".to_string(), s.clone()));
                        }
                    }
                    rows.push((String::new(), String::new()));
                }
            }
        }
    }

    rows.push((String::new(), String::new()));
    rows
}

/// The lazy Events section both RDS panes share (last 14 days, newest first).
pub(super) fn rds_events_lines(
    events_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsEvent>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];

    match events_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(crate::lazy::Lazy::Loaded(events)) => {
            rows.push((
                format!("Events — last 14 days ({})", events.len()),
                String::new(),
            ));
            rows.push((String::new(), String::new()));
            if events.is_empty() {
                rows.push(("  No events in the window".to_string(), String::new()));
            } else {
                for e in events {
                    // "failure"-category events get the warning glyph so they pop.
                    let warn = e.categories.iter().any(|c| c.contains("failure"));
                    let msg = if warn {
                        format!("⚠ {}", e.message)
                    } else {
                        e.message.clone()
                    };
                    rows.push((format!("  {}", e.date), msg));
                    if !e.categories.is_empty() {
                        rows.push((format!("    · {}", e.categories.join(", ")), String::new()));
                    }
                }
            }
        }
    }

    rows.push((String::new(), String::new()));
    rows
}

/// The custom-endpoint block of a cluster's Endpoints section. A failed fetch
/// is an inline warning, never an empty list: "no custom endpoints" is a
/// definite answer only when the call succeeded.
pub(super) fn rds_custom_endpoint_rows(
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsClusterEndpoint>>>,
    port: &str,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];
    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("Custom Endpoints".to_string(), String::new()));
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.push(("Custom Endpoints".to_string(), String::new()));
            rows.extend(error_rows(e).into_iter().skip(1));
        }
        Some(crate::lazy::Lazy::Loaded(eps)) => {
            rows.push((format!("Custom Endpoints ({})", eps.len()), String::new()));
            if eps.is_empty() {
                rows.push(("  (none)".to_string(), String::new()));
            }
            for e in eps {
                rows.push((String::new(), String::new()));
                let kind = if e.kind.is_empty() { "custom" } else { e.kind.as_str() };
                rows.push((format!("  {}", e.id), format!("{} · {}", kind, e.status)));
                rows.push(("    Endpoint".to_string(), format!("{}{}", e.endpoint, port)));
                // Empty static list = every instance except the excluded ones.
                let included = if e.static_members.is_empty() {
                    "all instances".to_string()
                } else {
                    e.static_members.join(", ")
                };
                rows.push(("    Members".to_string(), included));
                if !e.excluded_members.is_empty() {
                    rows.push(("    Excluded".to_string(), e.excluded_members.join(", ")));
                }
            }
        }
    }
    rows
}

/// A cluster's Integrations section: one block per zero-ETL integration.
/// The target row is label-keyed (`Target`) for `rds_row_jump_target`.
pub(super) fn rds_integration_lines(
    family: crate::aws::services::rds::RdsFamily,
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsIntegration>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];
    if family != crate::aws::services::rds::RdsFamily::Rds {
        rows.push(("  Zero-ETL integrations are an RDS / Aurora feature".to_string(), String::new()));
        return rows;
    }
    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("Integrations".to_string(), String::new()));
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.push(("Integrations".to_string(), String::new()));
            rows.extend(error_rows(e).into_iter().skip(1));
        }
        Some(crate::lazy::Lazy::Loaded(ints)) => {
            rows.push((format!("Integrations ({})", ints.len()), String::new()));
            if ints.is_empty() {
                rows.push(("  (none)".to_string(), String::new()));
            }
            for i in ints {
                rows.push((String::new(), String::new()));
                let name = if i.name.is_empty() { "(unnamed)" } else { i.name.as_str() };
                let mark = match i.status.as_str() {
                    _ if i.is_active() => "✓ ",
                    "failed" => "✗ ",
                    // Someone has to act (AWS: "needs_attention").
                    "needs_attention" => "⚠ ",
                    _ => "",
                };
                rows.push((format!("  {}", name), format!("{}{}", mark, i.status)));
                rows.push(("    Target".to_string(), i.target_arn.clone()));
                if let Some(f) = &i.data_filter {
                    rows.push(("    Data Filter".to_string(), f.clone()));
                }
                if let Some(k) = &i.kms_key_id {
                    rows.push(("    KMS Key".to_string(), k.clone()));
                }
                if let Some(d) = &i.description {
                    rows.push(("    Description".to_string(), d.clone()));
                }
                if let Some(t) = &i.create_time {
                    rows.push(("    Created".to_string(), t.clone()));
                }
                for e in &i.errors {
                    rows.extend(error_rows(e));
                }
            }
        }
    }
    rows
}

/// The instance Backups section: automated-backup posture + sibling snapshots.
pub(super) fn rds_instance_backups_lines(db: &RdsInstance, snapshots: &[&RdsSnapshot]) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];

    rows.push(("Automated Backups".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    if db.backup_retention_days > 0 {
        rows.push(("  Retention".to_string(), format!("{} days", db.backup_retention_days)));
        rows.push(("  Backup Window".to_string(), db.preferred_backup_window.clone()));
        if let Some(t) = &db.latest_restorable_time {
            rows.push(("  Latest Restorable".to_string(), t.clone()));
        }
    } else {
        rows.push((
            "  ⚠ Automated backups are disabled (retention 0)".to_string(),
            String::new(),
        ));
    }
    rows.push((
        "  Copy Tags to Snapshot".to_string(),
        if db.copy_tags_to_snapshot { "✓ yes".to_string() } else { "no".to_string() },
    ));
    if let Some(t) = &db.backup_target {
        if t != "region" {
            rows.push(("  Backup Target".to_string(), t.clone()));
        }
    }
    if !db.backup_replications.is_empty() {
        rows.push(("  Replicated To".to_string(), db.backup_replications.join(", ")));
    }

    rows.extend(rds_snapshot_rows(snapshots));
    rows.push((String::new(), String::new()));
    rows
}

pub(super) fn rds_pi_lines(
    db: &RdsInstance,
    pi_state: Option<&crate::lazy::Lazy<crate::aws::services::rds::RdsPiData>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];

    if !db.performance_insights_enabled {
        rows.push(("  Performance Insights is not enabled".to_string(), String::new()));
        rows.push((String::new(), String::new()));
        rows.push((
            "  Enable Database Insights on the instance to see its load, the".to_string(),
            String::new(),
        ));
        rows.push(("  waits behind it and the top SQL.".to_string(), String::new()));
        return rows;
    }

    match pi_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), String::new()));
        }
        Some(crate::lazy::Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(crate::lazy::Lazy::Loaded(data)) => rows.extend(rds_pi_loaded_rows(db, data)),
    }
    rows
}

/// "15 months" for PI's month-multiple retentions (31 days each), else days.
fn pi_retention(days: i32) -> String {
    if days > 7 && days % 31 == 0 {
        let m = days / 31;
        format!("{m} month{}", if m == 1 { "" } else { "s" })
    } else {
        format!("{days} days")
    }
}

/// A SQL digest on one line, capped (the full text is behind `e`).
fn pi_one_line(sql: &str, max: usize) -> String {
    let flat = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat
    }
}

fn pi_bar(share: f64) -> String {
    "█".repeat((share * 10.0).round().clamp(0.0, 10.0) as usize)
}

/// Average the series into at most `width` buckets for a one-row sparkline.
fn pi_buckets(series: &[f64], width: usize) -> Vec<f64> {
    if series.len() <= width || width == 0 {
        return series.to_vec();
    }
    let per = series.len().div_ceil(width);
    series.chunks(per).map(|c| c.iter().sum::<f64>() / c.len() as f64).collect()
}

pub(super) fn rds_pi_loaded_rows(db: &RdsInstance, data: &crate::aws::services::rds::RdsPiData) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let share = |v: f64| if data.total_load > 0.0 { v / data.total_load } else { 0.0 };

    rows.push(("DB Load (last hour)".to_string(), String::new()));
    let mut avg = format!("{:.2} active sessions", data.total_load);
    if let Some(v) = data.vcpus {
        avg.push_str(&format!(" · {} vCPUs", v.round()));
    }
    rows.push(("Average".to_string(), avg));
    if let Some((peak, at)) = &data.peak {
        rows.push(("Peak".to_string(), format!("{peak:.2} at {at}")));
    }
    if data.series.iter().any(|v| *v > 0.0) {
        rows.push((
            "Over Time".to_string(),
            crate::aws::services::cost::sparkline(&pi_buckets(&data.series, 40)),
        ));
    }
    if let (Some(v), Some((peak, _))) = (data.vcpus, &data.peak) {
        if *peak > v {
            rows.push((
                String::new(),
                format!("· peaked above the {} vCPUs: some sessions were waiting, not running", v.round()),
            ));
        }
    }
    let mut mode = Vec::new();
    if let Some(m) = &db.database_insights_mode {
        mode.push(format!("Database Insights {m}"));
    }
    if let Some(d) = db.pi_retention_days {
        mode.push(format!("{} retention", pi_retention(d)));
    }
    if !mode.is_empty() {
        rows.push(("Mode".to_string(), mode.join(" · ")));
    }

    rows.push((String::new(), String::new()));
    rows.push(("Top Waits".to_string(), String::new()));
    if data.waits.is_empty() {
        rows.push((String::new(), "· no wait-event activity in the window".to_string()));
    }
    for (name, load) in &data.waits {
        let s = share(*load);
        rows.push((name.clone(), format!("{load:.3} · {:>3.0}% {}", s * 100.0, pi_bar(s))));
    }

    rows.push((String::new(), String::new()));
    rows.push(("Top SQL (by load, literals normalised)".to_string(), String::new()));
    match &data.top_sql {
        Err(e) => rows.extend(error_rows(e)),
        Ok(keys) if keys.is_empty() => {
            rows.push((String::new(), "· no statements in the window".to_string()));
        }
        Ok(keys) => {
            rows.push((
                String::new(),
                "· e on a statement opens one recent execution, with its values, in $EDITOR".to_string(),
            ));
            for (i, k) in keys.iter().enumerate() {
                rows.push((
                    format!("#{}", i + 1),
                    format!("{:.2} · {:>3.0}% · {}", k.load, share(k.load) * 100.0, pi_one_line(&k.label, 200)),
                ));
                if let Some((wait, ws)) = &k.top_wait {
                    rows.push((format!("    · mostly {wait} ({:.0}%)", ws * 100.0), String::new()));
                }
            }
        }
    }

    for (title, keys) in [("Top Users", &data.top_users), ("Top Hosts", &data.top_hosts)] {
        rows.push((String::new(), String::new()));
        rows.push((title.to_string(), String::new()));
        match keys {
            Err(e) => rows.extend(error_rows(e)),
            Ok(keys) if keys.is_empty() => rows.push((String::new(), "· none in the window".to_string())),
            Ok(keys) => {
                for k in keys {
                    rows.push((k.label.clone(), format!("{:.2} · {:>3.0}%", k.load, share(k.load) * 100.0)));
                }
            }
        }
    }

    match &data.reports {
        None => {}
        Some(Err(e)) => {
            rows.push((String::new(), String::new()));
            rows.push(("Analysis Reports".to_string(), String::new()));
            rows.extend(error_rows(e));
        }
        Some(Ok(reports)) if reports.is_empty() => {}
        Some(Ok(reports)) => {
            rows.push((String::new(), String::new()));
            rows.push((format!("Analysis Reports ({})", reports.len()), String::new()));
            for r in reports.iter().take(8) {
                rows.push((r.start.clone(), format!("→ {} · {} · {}", r.end, r.status, r.id)));
            }
            if reports.len() > 8 {
                rows.push((String::new(), format!("· {} more in the console", reports.len() - 8)));
            }
        }
    }
    rows
}

/// The blue/green deployment this instance or cluster is part of — which
/// side it is, the deployment's status, and the other side (jumpable ARN).
/// Nothing when there's no deployment.
/// After a switchover the source is no longer production (AWS renames both
/// sides), so a finished deployment is labelled as history, not as roles.
fn blue_green_role(bg: &crate::aws::services::rds::RdsBlueGreen) -> &'static str {
    match (bg.is_switched_over(), bg.is_source) {
        (false, true) => "blue — source (production)",
        (false, false) => "green — staging copy",
        (true, true) => "was blue (source) — switched over",
        (true, false) => "was green (target) — switched over",
    }
}

fn rds_blue_green_rows(bg: Option<&crate::aws::services::rds::RdsBlueGreen>) -> Vec<(String, String)> {
    let Some(bg) = bg else {
        return Vec::new();
    };
    let mut rows = vec![
        (String::new(), String::new()),
        ("Blue/Green Deployment".to_string(), String::new()),
        ("  Name".to_string(), bg.name.clone()),
        ("  Deployment ID".to_string(), bg.id.clone()),
        ("  Role".to_string(), blue_green_role(bg).to_string()),
        ("  Status".to_string(), bg.status.clone()),
    ];
    if let Some(d) = &bg.status_details {
        rows.push(("  Status Details".to_string(), d.clone()));
    }
    if let Some(other) = &bg.counterpart {
        let label = if bg.is_source { "  Green (target)" } else { "  Blue (source)" };
        rows.push((label.to_string(), other.clone()));
    }
    if bg.is_switched_over() {
        rows.push((
            String::new(),
            "· sides as they were before the switchover, which renamed both — delete the deployment once you're done with it".to_string(),
        ));
    }
    if let Some(c) = &bg.created {
        rows.push(("  Created".to_string(), c.clone()));
    }
    rows
}

/// The Overview "Support" row (#438): nothing for engines without a
/// lifecycle; charged Extended Support reads in the warning colour (`⚠`).
fn rds_support_rows(
    dates: Option<&crate::aws::services::rds::EngineSupportDates>,
    setting: Option<&str>,
    today: chrono::NaiveDate,
) -> Vec<(String, String)> {
    match crate::aws::services::rds::support_row(dates, setting, today) {
        Some((text, true)) => vec![("Support".to_string(), format!("⚠ {text}"))],
        Some((text, false)) => vec![("Support".to_string(), text)],
        None => vec![],
    }
}

/// `cluster_setting` is the owning cluster's `EngineLifecycleSupport`: an
/// Aurora instance doesn't carry the setting itself.
pub(super) fn rds_config_lines(
    db: &RdsInstance,
    today: chrono::NaiveDate,
    cluster_setting: Option<&str>,
) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Identifier".to_string(), db.db_identifier.clone()));
    rows.push((
        "Engine".to_string(),
        format!("{} {}", db.engine, db.engine_version),
    ));
    let setting = db.lifecycle_setting.as_deref().or(cluster_setting);
    rows.extend(rds_support_rows(db.support.as_ref(), setting, today));
    rows.push(("Instance Class".to_string(), db.db_instance_class.clone()));
    rows.push(("Status".to_string(), db.status.clone()));
    rows.push(("".to_string(), "".to_string()));

    rows.push((
        "Multi-AZ".to_string(),
        if db.multi_az { "Yes".to_string() } else { "No".to_string() },
    ));
    rows.push(("Availability Zone".to_string(), db.availability_zone.clone()));

    if let Some(cluster) = &db.cluster_identifier {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Cluster".to_string(), cluster.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Master Username".to_string(), db.master_username.clone()));
    if let Some(db_name) = &db.db_name {
        rows.push(("DB Name".to_string(), db_name.clone()));
    }

    rows.extend(rds_blue_green_rows(db.blue_green.as_ref()));

    rows.push(("".to_string(), "".to_string()));
    rows.push((
        "IAM Auth".to_string(),
        if db.iam_auth_enabled { "Enabled".to_string() } else { "Disabled".to_string() },
    ));
    rows.push((
        "Deletion Protection".to_string(),
        if db.deletion_protection { "On".to_string() } else { "Off".to_string() },
    ));
    rows.push((
        "Publicly Accessible".to_string(),
        if db.publicly_accessible { "Yes".to_string() } else { "No".to_string() },
    ));
    if let Some(lm) = &db.license_model {
        rows.push(("License Model".to_string(), lm.clone()));
    }

    if !db.parameter_groups.is_empty() || !db.option_groups.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        // Apply status is the reboot-needed signal: "pending-reboot" means a
        // static parameter changed but hasn't taken effect yet.
        for (name, status) in &db.parameter_groups {
            let status = if status == "in-sync" {
                status.clone()
            } else {
                format!("⚠ {}", status)
            };
            rows.push(("Parameter Group".to_string(), format!("{} ({})", name, status)));
        }
        for (name, status) in &db.option_groups {
            rows.push(("Option Group".to_string(), format!("{} ({})", name, status)));
        }
    }

    if db.replica_source.is_some() || !db.replica_ids.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Replication".to_string(), "".to_string()));
        if let Some(src) = &db.replica_source {
            rows.push(("  Replica Source".to_string(), src.clone()));
        }
        if let Some(mode) = &db.replica_mode {
            rows.push(("  Replica Mode".to_string(), mode.clone()));
        }
        for id in &db.replica_ids {
            rows.push(("  Read Replica".to_string(), id.clone()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Monitoring".to_string(), "".to_string()));
    rows.push((
        "  Enhanced Monitoring".to_string(),
        if db.monitoring_interval > 0 {
            format!("✓ every {}s", db.monitoring_interval)
        } else {
            "disabled".to_string()
        },
    ));
    if let Some(role) = &db.monitoring_role_arn {
        rows.push(("  Monitoring Role".to_string(), role.clone()));
    }
    rows.push((
        "  Performance Insights".to_string(),
        if db.performance_insights_enabled {
            match db.pi_retention_days {
                Some(d) => format!("✓ enabled · {} days retention", d),
                None => "✓ enabled".to_string(),
            }
        } else {
            "disabled".to_string()
        },
    ));
    if !db.enabled_log_exports.is_empty() {
        rows.push((
            "  Log Exports".to_string(),
            db.enabled_log_exports.join(", "),
        ));
    }

    if !db.create_time.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Created".to_string(), db.create_time.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn rds_storage_lines(db: &RdsInstance) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Storage Type".to_string(), db.storage_type.clone()));
    rows.push(("Allocated Storage".to_string(), format!("{} GiB", db.allocated_storage_gb)));
    match db.max_allocated_storage_gb {
        Some(max) => rows.push((
            "Storage Autoscaling".to_string(),
            format!("✓ up to {} GiB", max),
        )),
        None => rows.push(("Storage Autoscaling".to_string(), "disabled".to_string())),
    }
    if let Some(iops) = db.iops {
        rows.push(("Provisioned IOPS".to_string(), format!("{}", iops)));
    }
    if let Some(tp) = db.storage_throughput {
        rows.push(("Storage Throughput".to_string(), format!("{} MiB/s", tp)));
    }
    rows.push(("".to_string(), "".to_string()));
    rows.push((
        "Encrypted".to_string(),
        if db.storage_encrypted { "✓ Yes".to_string() } else { "✗ No".to_string() },
    ));
    if let Some(kms) = &db.kms_key_id {
        rows.push(("KMS Key".to_string(), kms.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn rds_network_lines(db: &RdsInstance) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Endpoint".to_string(), db.endpoint_display()));
    if let Some(port) = db.endpoint_port {
        rows.push(("Port".to_string(), format!("{}", port)));
    }
    if let Some(nt) = &db.network_type {
        rows.push(("Network Type".to_string(), nt.clone()));
    }
    rows.push(("Availability Zone".to_string(), db.availability_zone.clone()));
    if let Some(az) = &db.secondary_availability_zone {
        rows.push(("Secondary AZ".to_string(), az.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    if let Some(vpc) = &db.vpc_id {
        rows.push(("VPC".to_string(), vpc.clone()));
    }
    if let Some(sg) = &db.subnet_group {
        rows.push(("Subnet Group".to_string(), sg.clone()));
    }
    for subnet in &db.subnet_ids {
        rows.push(("  Subnet".to_string(), subnet.clone()));
    }

    if !db.vpc_security_groups.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push((
            "Security Groups".to_string(),
            format!("{} attached", db.vpc_security_groups.len()),
        ));
        for sg_id in &db.vpc_security_groups {
            rows.push((format!("  {}", sg_id), "".to_string()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn rds_tags_lines(db: &RdsInstance) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    if db.tags.is_empty() {
        rows.push(("  No tags".to_string(), "".to_string()));
    } else {
        let mut sorted: Vec<(&String, &String)> = db.tags.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        for (key, value) in sorted {
            rows.push((format!("  {}", key), value.clone()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

// ── RDS Cluster split pane ────────────────────────────────────────────────

pub(super) fn render_rds_cluster_split(app: &App, c: &RdsCluster, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 7, "");

    let mut block = theme::pane_block(c.resource_type(), focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut header_lines: Vec<Line<'static>> = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                c.cluster_identifier.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
    ];
    header_lines.push(header_kv("Engine", &format!("{} {}", c.engine, c.engine_version)));
    header_lines.push(header_kv("Mode", &c.engine_mode));
    header_lines.push(header_kv("Status", &c.status));
    header_lines.push(header_kv("Members", &c.members.len().to_string()));
    if !c.pending_modifications.is_empty() {
        header_lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!(
                    "⚠ {} pending modification{}",
                    c.pending_modifications.len(),
                    if c.pending_modifications.len() == 1 { "" } else { "s" },
                ),
                Style::default().fg(theme::warning()),
            ),
        ]));
    }
    header_lines.push(Line::raw(""));
    let header_lines = one_row_header(app, header_lines, area.width.saturating_sub(2) as usize);
    let header_h = header_lines.len() as u16;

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

    frame.render_widget(Paragraph::new(header_lines), chunks[0]);
    render_hr(chunks[1], frame);
    render_rds_cluster_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_rds_cluster_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(
        app,
        area,
        frame,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_CLUSTER_SECTIONS),
    );
}

pub fn rds_cluster_section_lines(
    c: &RdsCluster,
    section: RdsClusterDetailSection,
    snapshots: &[&RdsSnapshot],
    maint_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsPendingAction>>>,
    events_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsEvent>>>,
    endpoints_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsClusterEndpoint>>>,
    integrations_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::rds::RdsIntegration>>>,
    today: chrono::NaiveDate,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    match section {
        // Answered by `get_detail_lines` (it owns the lazy state).
        RdsClusterDetailSection::Recommendations => {
            return rds_recommendation_lines(c.engine_family(), None);
        }
        RdsClusterDetailSection::Maintenance => {
            return rds_maintenance_lines(
                &c.preferred_maintenance_window,
                c.auto_minor_version_upgrade,
                None,
                None,
                &c.pending_modifications,
                maint_state,
            );
        }
        RdsClusterDetailSection::Events => return rds_events_lines(events_state),
        RdsClusterDetailSection::Integrations => {
            return rds_integration_lines(c.listed_as, integrations_state);
        }
        RdsClusterDetailSection::Overview => {
            rows.push(("Cluster ID".to_string(), c.cluster_identifier.clone()));
            rows.push(("Engine".to_string(), format!("{} {}", c.engine, c.engine_version)));
            rows.extend(rds_support_rows(c.support.as_ref(), c.lifecycle_setting.as_deref(), today));
            rows.push(("Mode".to_string(), c.engine_mode.clone()));
            rows.push(("Status".to_string(), c.status.clone()));
            rows.push(("Master User".to_string(), c.master_username.clone()));
            if let Some(db) = &c.db_name {
                rows.push(("Database".to_string(), db.clone()));
            }
            rows.push((
                "Multi-AZ".to_string(),
                if c.multi_az { "Yes" } else { "No" }.to_string(),
            ));
            if let Some((min, max)) = c.serverless_v2_acu {
                rows.push((
                    "Serverless v2".to_string(),
                    format!("{} – {} ACU", min, max),
                ));
            }
            if let Some(pg) = &c.cluster_parameter_group {
                rows.push(("Parameter Group".to_string(), pg.clone()));
            }
            rows.extend(rds_blue_green_rows(c.blue_green.as_ref()));

            rows.push(("".to_string(), "".to_string()));
            rows.push(("Storage".to_string(), "".to_string()));
            if let Some(st) = &c.storage_type {
                rows.push(("  Storage Type".to_string(), st.clone()));
            }
            if let Some(gb) = c.allocated_storage_gb {
                // Aurora reports 1 (storage is dynamic); only Multi-AZ DB
                // clusters carry a real allocation.
                if gb > 1 {
                    rows.push(("  Allocated Storage".to_string(), format!("{} GiB", gb)));
                }
            }
            if let Some(iops) = c.iops {
                rows.push(("  Provisioned IOPS".to_string(), iops.to_string()));
            }
            rows.push((
                "  Encrypted".to_string(),
                if c.storage_encrypted { "✓ Yes" } else { "✗ No" }.to_string(),
            ));
            if let Some(kms) = &c.kms_key_id {
                rows.push(("  KMS Key".to_string(), kms.clone()));
            }

            rows.push(("".to_string(), "".to_string()));
            rows.push((
                "IAM Auth".to_string(),
                if c.iam_auth_enabled { "Enabled" } else { "Disabled" }.to_string(),
            ));
            rows.push((
                "Deletion Protection".to_string(),
                if c.deletion_protection { "✓ On" } else { "✗ Off" }.to_string(),
            ));
            if !c.enabled_log_exports.is_empty() {
                rows.push(("Log Exports".to_string(), c.enabled_log_exports.join(", ")));
            }

            if c.replication_source.is_some()
                || !c.read_replica_identifiers.is_empty()
                || c.global_write_forwarding_status.is_some()
            {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Replication".to_string(), "".to_string()));
                if let Some(src) = &c.replication_source {
                    rows.push(("  Replication Source".to_string(), src.clone()));
                }
                for id in &c.read_replica_identifiers {
                    rows.push(("  Read Replica".to_string(), id.clone()));
                }
                if let Some(fw) = &c.global_write_forwarding_status {
                    rows.push(("  Write Forwarding".to_string(), fw.clone()));
                }
            }

            // Only once the section has loaded: the Overview never fetches.
            if let Some(crate::lazy::Lazy::Loaded(ints)) = integrations_state {
                if !ints.is_empty() {
                    let active = ints.iter().filter(|i| i.is_active()).count();
                    rows.push(("".to_string(), "".to_string()));
                    rows.push((
                        "Integrations".to_string(),
                        format!("{} ({} active)", ints.len(), active),
                    ));
                }
            }

            if !c.create_time.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Created".to_string(), c.create_time.clone()));
            }
        }
        RdsClusterDetailSection::Endpoints => {
            let port = c.port.map(|p| format!(":{}", p)).unwrap_or_default();
            rows.push(("Endpoints".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            match &c.endpoint {
                Some(w) => rows.push(("  Writer".to_string(), format!("{}{}", w, port))),
                None => rows.push(("  Writer".to_string(), "—".to_string())),
            }
            match &c.reader_endpoint {
                Some(r) => rows.push(("  Reader".to_string(), format!("{}{}", r, port))),
                None => rows.push(("  Reader".to_string(), "—".to_string())),
            }
            if let Some(nt) = &c.network_type {
                rows.push(("  Network Type".to_string(), nt.clone()));
            }
            if c.listed_as == crate::aws::services::rds::RdsFamily::Rds {
                rows.extend(rds_custom_endpoint_rows(endpoints_state, &port));
            }
            rows.push(("".to_string(), "".to_string()));
            if let Some(sg) = &c.subnet_group {
                rows.push(("Subnet Group".to_string(), sg.clone()));
            }
            if !c.vpc_security_groups.is_empty() {
                rows.push((
                    "Security Groups".to_string(),
                    format!("{} attached", c.vpc_security_groups.len()),
                ));
                for sg_id in &c.vpc_security_groups {
                    rows.push((format!("  {}", sg_id), "".to_string()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows.push(("Availability Zones".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            if c.availability_zones.is_empty() {
                rows.push(("  (none)".to_string(), "".to_string()));
            } else {
                for az in &c.availability_zones {
                    rows.push((format!("  {}", az), "".to_string()));
                }
            }
        }
        RdsClusterDetailSection::Members => {
            rows.push((format!("Members ({})", c.members.len()), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            if c.members.is_empty() {
                rows.push(("  (none)".to_string(), "".to_string()));
            } else {
                // Writer first; member ids jump to the Instances sub-tab via
                // the label-keyed rds_row_jump_target.
                let mut sorted: Vec<&(String, bool)> = c.members.iter().collect();
                sorted.sort_by_key(|(_, writer)| !writer);
                for (id, is_writer) in sorted {
                    let role = if *is_writer { "  Writer" } else { "  Reader" };
                    rows.push((role.to_string(), id.clone()));
                }
            }
        }
        RdsClusterDetailSection::Backups => {
            rows.push(("Automated Backups".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            rows.push((
                "  Retention".to_string(),
                format!("{} days", c.backup_retention_days),
            ));
            if !c.preferred_backup_window.is_empty() {
                rows.push(("  Backup Window".to_string(), c.preferred_backup_window.clone()));
            }
            if let Some(t) = &c.earliest_restorable_time {
                rows.push(("  Earliest Restorable".to_string(), t.clone()));
            }
            if let Some(t) = &c.latest_restorable_time {
                rows.push(("  Latest Restorable".to_string(), t.clone()));
            }
            rows.push((
                "  Copy Tags to Snapshot".to_string(),
                if c.copy_tags_to_snapshot { "✓ yes".to_string() } else { "no".to_string() },
            ));
            match c.backtrack_window_secs {
                Some(secs) if secs > 0 => {
                    rows.push(("  Backtrack".to_string(), format!("✓ {} h window", secs / 3600)));
                }
                _ => {}
            }
            rows.extend(rds_snapshot_rows(snapshots));
        }
        RdsClusterDetailSection::Tags => {
            if c.tags.is_empty() {
                rows.push(("  No tags".to_string(), "".to_string()));
            } else {
                let mut sorted: Vec<(&String, &String)> = c.tags.iter().collect();
                sorted.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

/// `90s`, `300s (5m)`: minutes only when they're exact, since `t / 60`
/// rounded 90s down to "1m" and anything under a minute to "0m".
fn idle_timeout_text(t: i32) -> String {
    if t >= 60 && t % 60 == 0 {
        format!("{t}s ({}m)", t / 60)
    } else {
        format!("{t}s")
    }
}

#[cfg(test)]
mod rds_proxy_tests {
    use super::*;
    use crate::aws::services::rds::{
        RdsProxy, RdsProxyDetailSection, RdsProxyTarget, RdsProxyTargetGroup, RdsProxyTargets,
    };

    fn target(kind: &str, id: &str, state: Option<&str>) -> RdsProxyTarget {
        RdsProxyTarget {
            target_group: "default".to_string(),
            kind: kind.to_string(),
            resource_id: Some(id.to_string()),
            tracked_cluster: None,
            endpoint: Some(format!("{id}.example")),
            port: Some(5432),
            role: Some("READ_WRITE".to_string()),
            health_state: state.map(str::to_string),
            health_reason: state.filter(|s| *s != "AVAILABLE").map(|_| "AUTH_FAILURE".to_string()),
            health_description: None,
        }
    }

    #[test]
    fn an_unavailable_target_warns_and_rows_keep_their_jump_labels() {
        let proxy = RdsProxy::from_sdk(
            &aws_sdk_rds::types::DbProxy::builder().db_proxy_name("orders-proxy").build(),
        );
        let targets = RdsProxyTargets {
            groups: vec![RdsProxyTargetGroup {
                name: "default".to_string(),
                is_default: true,
                status: Some("available".to_string()),
                max_connections_percent: Some(100),
                max_idle_connections_percent: Some(50),
                borrow_timeout_secs: Some(120),
                session_pinning_filters: vec![],
                init_query: None,
            }],
            targets: vec![
                target("TRACKED_CLUSTER", "orders-cluster", None),
                target("RDS_INSTANCE", "orders-1", Some("AVAILABLE")),
                target("RDS_INSTANCE", "orders-2", Some("UNAVAILABLE")),
            ],
        };
        let rows = rds_proxy_section_lines(
            &proxy,
            RdsProxyDetailSection::Targets,
            Some(&crate::lazy::Lazy::Loaded(targets)),
        );
        let has = |k: &str, v: &str| rows.iter().any(|(rk, rv)| rk == k && rv.contains(v));
        assert!(rows.iter().any(|(k, _)| k == "Targets (3) — ⚠ 1 not available"));
        // `rds_row_jump_target` keys on these exact labels.
        assert!(has("  Cluster", "orders-cluster"));
        assert!(has("  Target DB", "orders-2"));
        assert!(has("    Health", "⚠ unavailable · AUTH_FAILURE"));
        assert!(has("    Health", "✓ available"));
    }

    #[test]
    fn registering_and_unused_targets_are_not_faults() {
        let proxy = RdsProxy::from_sdk(
            &aws_sdk_rds::types::DbProxy::builder().db_proxy_name("orders-proxy").build(),
        );
        let mut registering = target("RDS_INSTANCE", "orders-3", Some("REGISTERING"));
        registering.health_reason = Some("PENDING_PROXY_CAPACITY".to_string());
        let targets = RdsProxyTargets {
            groups: vec![],
            targets: vec![registering, target("RDS_INSTANCE", "orders-4", Some("UNUSED"))],
        };
        let rows = rds_proxy_section_lines(
            &proxy,
            RdsProxyDetailSection::Targets,
            Some(&crate::lazy::Lazy::Loaded(targets)),
        );
        assert!(rows.iter().any(|(k, _)| k == "Targets (2)"), "{rows:?}");
        let health: Vec<&str> =
            rows.iter().filter(|(k, _)| k == "    Health").map(|(_, v)| v.as_str()).collect();
        assert_eq!(health, vec!["· registering · PENDING_PROXY_CAPACITY", "· unused · AUTH_FAILURE"]);
    }

    #[test]
    fn idle_timeout_shows_minutes_only_when_exact() {
        assert_eq!(idle_timeout_text(1800), "1800s (30m)");
        assert_eq!(idle_timeout_text(90), "90s");
        assert_eq!(idle_timeout_text(30), "30s");
    }
}

#[cfg(test)]
mod blue_green_row_tests {
    use super::rds_blue_green_rows;
    use crate::aws::services::rds::RdsBlueGreen;

    fn bg(is_source: bool, status: &str, counterpart: Option<&str>) -> RdsBlueGreen {
        RdsBlueGreen {
            id: "bgd-abc".into(),
            name: "orders-upgrade".into(),
            status: status.into(),
            status_details: None,
            is_source,
            counterpart: counterpart.map(str::to_string),
            created: None,
        }
    }

    fn value<'a>(rows: &'a [(String, String)], key: &str) -> Option<&'a str> {
        rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn no_deployment_adds_nothing() {
        assert!(rds_blue_green_rows(None).is_empty());
    }

    #[test]
    fn each_side_names_itself_and_its_counterpart() {
        let src = rds_blue_green_rows(Some(&bg(true, "AVAILABLE", Some("arn:green"))));
        assert_eq!(value(&src, "  Role"), Some("blue — source (production)"));
        assert_eq!(value(&src, "  Green (target)"), Some("arn:green"));
        let tgt = rds_blue_green_rows(Some(&bg(false, "AVAILABLE", Some("arn:blue"))));
        assert_eq!(value(&tgt, "  Role"), Some("green — staging copy"));
        assert_eq!(value(&tgt, "  Blue (source)"), Some("arn:blue"));
    }

    #[test]
    fn a_switched_over_deployment_reads_as_history() {
        let rows = rds_blue_green_rows(Some(&bg(true, "SWITCHOVER_COMPLETED", None)));
        assert_eq!(value(&rows, "  Role"), Some("was blue (source) — switched over"));
        assert!(rows.iter().any(|(_, v)| v.contains("before the switchover")), "{rows:?}");
        let live = rds_blue_green_rows(Some(&bg(true, "AVAILABLE", None)));
        assert!(!live.iter().any(|(_, v)| v.contains("before the switchover")), "{live:?}");
    }
}

#[cfg(test)]
mod custom_endpoint_tests {
    use super::*;
    use crate::aws::services::rds::RdsClusterEndpoint;
    use crate::lazy::Lazy;

    fn ep() -> RdsClusterEndpoint {
        RdsClusterEndpoint {
            id: "analytics".into(),
            endpoint: "analytics.cluster-custom-x.rds.amazonaws.com".into(),
            status: "available".into(),
            kind: "READER".into(),
            static_members: vec![],
            excluded_members: vec!["db-writer".into()],
        }
    }

    fn text(rows: &[(String, String)]) -> String {
        rows.iter().map(|(k, v)| format!("{k} {v}\n")).collect()
    }

    #[test]
    fn loading_custom_endpoints_say_so_and_never_claim_none() {
        let t = text(&rds_custom_endpoint_rows(None, ":5432"));
        assert!(t.contains("Loading…") && !t.contains("(none)"));
    }

    #[test]
    fn a_failed_custom_endpoint_fetch_warns_instead_of_reading_as_none() {
        let st = Lazy::Error("Custom endpoints unavailable: denied".into());
        let t = text(&rds_custom_endpoint_rows(Some(&st), ":5432"));
        assert!(t.contains("⚠") && !t.contains("(none)"));
    }

    #[test]
    fn loaded_custom_endpoints_show_port_members_and_exclusions() {
        let st = Lazy::Loaded(vec![ep()]);
        let t = text(&rds_custom_endpoint_rows(Some(&st), ":5432"));
        assert!(t.contains("Custom Endpoints (1)"));
        assert!(t.contains("READER · available"));
        assert!(t.contains("rds.amazonaws.com:5432"));
        assert!(t.contains("all instances"));
        assert!(t.contains("db-writer"));
    }

    #[test]
    fn no_custom_endpoints_on_a_successful_call_is_a_definite_none() {
        let st = Lazy::Loaded(vec![]);
        assert!(text(&rds_custom_endpoint_rows(Some(&st), "")).contains("(none)"));
    }
}

#[cfg(test)]
mod integration_row_tests {
    use super::rds_integration_lines;
    use crate::aws::services::rds::{RdsFamily, RdsIntegration};
    use crate::lazy::Lazy;

    fn int(name: &str, status: &str) -> RdsIntegration {
        RdsIntegration {
            name: name.into(),
            status: status.into(),
            source_arn: "arn:aws:rds:us-east-1:1:cluster:c".into(),
            target_arn: "arn:aws:redshift:us-east-1:1:cluster:wh".into(),
            data_filter: None,
            kms_key_id: None,
            description: None,
            create_time: None,
            errors: vec![],
        }
    }

    #[test]
    fn all_lazy_arms_render() {
        let f = RdsFamily::Rds;
        let flat = |r: Vec<(String, String)>| format!("{r:?}");
        assert!(flat(rds_integration_lines(f, None)).contains("Loading…"));
        assert!(flat(rds_integration_lines(f, Some(&Lazy::Loading))).contains("Loading…"));
        let err = Lazy::Error("denied".to_string());
        assert!(flat(rds_integration_lines(f, Some(&err))).contains("⚠ denied"));
        let none = Lazy::Loaded(vec![]);
        assert!(flat(rds_integration_lines(f, Some(&none))).contains("(none)"));
    }

    #[test]
    fn loaded_blocks_show_target_filter_and_errors() {
        let mut bad = int("bad", "failed");
        bad.data_filter = Some("include: a.*.*".into());
        bad.kms_key_id = Some("key-1".into());
        bad.errors = vec!["CODE: boom".into()];
        let st = Lazy::Loaded(vec![int("good", "active"), bad, int("act", "needs_attention"), int("new", "creating")]);
        let rows = rds_integration_lines(RdsFamily::Rds, Some(&st));
        assert!(rows.iter().any(|(k, _)| k == "Integrations (4)"));
        assert_eq!(rows.iter().filter(|(k, _)| k == "    Target").count(), 4);
        assert!(rows.iter().any(|(k, v)| k == "    Data Filter" && v == "include: a.*.*"));
        assert!(rows.iter().any(|(k, v)| k == "    KMS Key" && v == "key-1"));
        assert!(rows.iter().any(|(k, _)| k == "  ⚠ CODE: boom"));
        assert!(rows.iter().any(|(k, v)| k == "  bad" && v == "✗ failed"));
        assert!(rows.iter().any(|(k, v)| k == "  act" && v == "⚠ needs_attention"));
        assert!(rows.iter().any(|(k, v)| k == "  new" && v == "creating"));
    }

    #[test]
    fn non_rds_family_says_so() {
        let rows = rds_integration_lines(RdsFamily::DocDb, None);
        assert!(rows.iter().any(|(k, _)| k.contains("RDS / Aurora")));
    }
}

#[cfg(test)]
mod pi_render_tests {
    use super::*;

    #[test]
    fn retention_reads_in_months_when_it_is_a_month_multiple() {
        assert_eq!(pi_retention(7), "7 days");
        assert_eq!(pi_retention(31), "1 month");
        assert_eq!(pi_retention(465), "15 months");
        assert_eq!(pi_retention(731), "731 days");
    }

    #[test]
    fn the_sparkline_series_is_averaged_down_to_the_width() {
        let s: Vec<f64> = (0..60).map(|i| i as f64).collect();
        let b = pi_buckets(&s, 40);
        assert!(b.len() <= 40 && b.len() >= 20, "{}", b.len());
        assert_eq!(pi_buckets(&[1.0, 2.0], 40), vec![1.0, 2.0]);
    }

    #[test]
    fn a_digest_is_one_capped_line() {
        assert_eq!(pi_one_line("SELECT a,\n   b FROM t", 200), "SELECT a, b FROM t");
        assert_eq!(pi_one_line("SELECT abcdef", 6), "SELECT…");
    }
}

// ── Retained automated backups (#401) ──────────────────────────────────────

pub(super) fn render_rds_automated_backup_split(
    app: &App,
    b: &crate::aws::services::rds::RdsAutomatedBackup,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!("{} · {}", b.engine_label(), b.status);
    render_simple_split(
        app,
        area,
        frame,
        if b.is_cluster { "RDS Cluster Automated Backup" } else { "RDS Automated Backup" },
        &b.source,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_AUTOMATED_BACKUP_SECTIONS),
    );
}

pub fn rds_automated_backup_section_lines(
    b: &crate::aws::services::rds::RdsAutomatedBackup,
    section: crate::aws::services::rds::RdsAutomatedBackupDetailSection,
) -> Vec<(String, String)> {
    use crate::aws::services::rds::RdsAutomatedBackupDetailSection as S;
    match section {
        S::Overview => {
            let mut rows = vec![(String::new(), String::new())];
            rows.push((
                if b.is_cluster { "Cluster" } else { "DB Instance" }.to_string(),
                b.source.clone(),
            ));
            rows.push(("ARN".to_string(), b.arn.clone()));
            let status = match b.status.as_str() {
                "retained" => format!(
                    "retained — the {} was deleted; these backups are what's left to restore it from",
                    if b.is_cluster { "cluster" } else { "instance" }
                ),
                "replicating" => match &b.source_region {
                    Some(r) => format!("replicating — copied here from {r}"),
                    None => "replicating — copied here from another Region".to_string(),
                },
                other => other.to_string(),
            };
            rows.push(("Status".to_string(), status));
            rows.push(("Engine".to_string(), b.engine_label()));
            rows.push((String::new(), String::new()));
            // What people open it for: how far back can it restore?
            rows.push(("Restore Window".to_string(), String::new()));
            rows.push((
                "  Earliest".to_string(),
                b.earliest_restorable.clone().unwrap_or_else(|| "—".to_string()),
            ));
            rows.push((
                "  Latest".to_string(),
                b.latest_restorable.clone().unwrap_or_else(|| "—".to_string()),
            ));
            if let Some(d) = b.retention_days {
                rows.push(("  Retention".to_string(), format!("{d} days")));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Source".to_string(), String::new()));
            if let Some(a) = &b.source_arn {
                rows.push(("  Source ARN".to_string(), a.clone()));
            }
            if let Some(r) = &b.source_region {
                rows.push(("  Source Region".to_string(), r.clone()));
            }
            if let Some(t) = &b.source_created {
                rows.push(("  Created".to_string(), t.clone()));
            }
            if let Some(gb) = b.allocated_storage.filter(|g| *g > 0) {
                let st = b.storage_type.as_deref().map(|t| format!(" · {t}")).unwrap_or_default();
                rows.push(("  Storage".to_string(), format!("{gb} GiB{st}")));
            }
            if let Some(p) = b.port {
                rows.push(("  Port".to_string(), p.to_string()));
            }
            if let Some(v) = &b.vpc_id {
                rows.push(("  VPC".to_string(), v.clone()));
            }
            rows.push((
                "  Encrypted".to_string(),
                match b.encrypted {
                    Some(true) => "✓ yes",
                    Some(false) => "✗ no",
                    None => "—",
                }
                .to_string(),
            ));
            if let Some(k) = &b.kms_key_id {
                rows.push(("  KMS Key".to_string(), k.clone()));
            }
            if let Some(t) = b.backup_target.as_ref().filter(|t| t.as_str() != "region") {
                rows.push(("  Backup Target".to_string(), t.clone()));
            }
            if let Some(rp) = &b.aws_backup_recovery_point {
                rows.push(("  AWS Backup Recovery Point".to_string(), rp.clone()));
            }
            rows
        }
        S::Tags => map_tags_lines(&b.tags),
    }
}

// ── Event subscriptions (#401) ─────────────────────────────────────────────

pub(super) fn render_rds_event_subscription_split(
    app: &App,
    sub: &crate::aws::services::rds::RdsEventSubscription,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!(
        "{} · {}",
        sub.source_type.as_deref().unwrap_or("all sources"),
        sub.state_label()
    );
    render_simple_split(
        app,
        area,
        frame,
        "RDS Event Subscription",
        &sub.name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::rds::RDS_EVENT_SUBSCRIPTION_SECTIONS),
    );
}

/// The source rows, each keyed so `rds_row_jump_target` can follow it.
fn rds_subscription_source_rows(
    sub: &crate::aws::services::rds::RdsEventSubscription,
    cap: Option<usize>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if sub.source_ids.is_empty() {
        rows.push((
            String::new(),
            match &sub.source_type {
                Some(t) => format!("Every {t} in this Region"),
                None => "Every source in this Region".to_string(),
            },
        ));
        return rows;
    }
    let key = sub.source_key();
    let take = cap.unwrap_or(usize::MAX);
    for id in sub.source_ids.iter().take(take) {
        rows.push((format!("  {key}"), id.clone()));
    }
    if sub.source_ids.len() > take {
        rows.push((String::new(), format!("· {} more — 2 <Tab>", sub.source_ids.len() - take)));
    }
    rows
}

pub fn rds_event_subscription_section_lines(
    sub: &crate::aws::services::rds::RdsEventSubscription,
    section: crate::aws::services::rds::RdsEventSubscriptionDetailSection,
) -> Vec<(String, String)> {
    use crate::aws::services::rds::RdsEventSubscriptionDetailSection as S;
    match section {
        S::Overview => {
            let mut rows = vec![(String::new(), String::new())];
            rows.push(("Name".to_string(), sub.name.clone()));
            if !sub.arn.is_empty() {
                rows.push(("ARN".to_string(), sub.arn.clone()));
            }
            let status = match sub.status_problem() {
                None if sub.status.is_empty() => "—".to_string(),
                Some(why) => format!("✗ {} — {why}", sub.status),
                None if !sub.enabled => format!("{} · disabled — sends nothing", sub.status),
                None => format!("✓ {}", sub.status),
            };
            rows.push(("Status".to_string(), status));
            // Jumps to the topic in @sns (the generic ARN classifier).
            rows.push(("SNS Topic".to_string(), sub.sns_topic_arn.clone().unwrap_or_else(|| "—".to_string())));
            if let Some(t) = &sub.created {
                rows.push(("Created".to_string(), t.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("What It Sends".to_string(), String::new()));
            rows.push((
                "  Source Type".to_string(),
                sub.source_type.clone().unwrap_or_else(|| "all".to_string()),
            ));
            rows.push((
                "  Categories".to_string(),
                if sub.categories.is_empty() { "all".to_string() } else { sub.categories.join(", ") },
            ));
            rows.push((String::new(), String::new()));
            rows.push((format!("Sources ({})", if sub.source_ids.is_empty() { "all".to_string() } else { sub.source_ids.len().to_string() }), String::new()));
            rows.extend(rds_subscription_source_rows(sub, Some(8)));
            rows
        }
        S::Sources => {
            let mut rows = vec![(String::new(), String::new())];
            rows.extend(rds_subscription_source_rows(sub, None));
            rows
        }
    }
}

// ── Recommendations (#401) ─────────────────────────────────────────────────

/// A database's active and pending recommendations, most severe first.
pub fn rds_recommendation_lines(
    family: crate::aws::services::rds::RdsFamily,
    recs: Option<&Lazy<Vec<crate::aws::services::rds::RdsRecommendation>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];
    if family != crate::aws::services::rds::RdsFamily::Rds {
        rows.push((
            String::new(),
            format!("RDS recommendations cover RDS and Aurora only, not {}", family.label()),
        ));
        return rows;
    }
    let list = match recs {
        None | Some(Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(Lazy::Loaded(list)) => list,
    };
    if list.is_empty() {
        rows.push((String::new(), "No active or pending recommendations".to_string()));
        return rows;
    }
    for r in list {
        let mark = match r.severity.as_str() {
            "high" => "✗ ",
            "medium" => "⚠ ",
            _ => "",
        };
        // A short group header; the issue text itself is a row (it can be a
        // sentence, too long for a header).
        let header = match &r.category {
            Some(c) => format!("{} · {c}", capitalise(&r.severity)),
            None => capitalise(&r.severity),
        };
        rows.push((header, String::new()));
        rows.push((
            "  Issue".to_string(),
            r.detection.clone().unwrap_or_else(|| r.id.clone()),
        ));
        rows.push(("  Severity".to_string(), format!("{mark}{}", r.severity)));
        if r.status != "active" {
            rows.push(("  Status".to_string(), r.status.clone()));
        }
        if let Some(fix) = &r.recommendation {
            rows.push(("  Recommendation".to_string(), fix.clone()));
        }
        if let Some(why) = &r.reason {
            rows.push(("  Reason".to_string(), why.clone()));
        }
        if let Some(i) = &r.impact {
            rows.push(("  Impact".to_string(), i.clone()));
        }
        for (title, desc) in &r.actions {
            let v = match desc {
                Some(d) if !title.is_empty() => format!("{title} — {d}"),
                Some(d) => d.clone(),
                None => title.clone(),
            };
            if !v.is_empty() {
                rows.push(("  Action".to_string(), v));
            }
        }
        for (text, url) in &r.links {
            rows.push((format!("  {text}"), url.clone()));
        }
        if let Some(t) = &r.updated {
            rows.push(("  Updated".to_string(), t.clone()));
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

/// `high` → `High`.
fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
