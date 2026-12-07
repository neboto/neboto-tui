use super::*;

// ── ElastiCache cluster split pane ─────────────────────────────────────────────

pub(super) fn render_elasticache_split(
    app: &App,
    c: &ElastiCacheCluster,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 6, "");
    let mut block = theme::pane_block("ElastiCache", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state_color = match c.status.as_str() {
        "available" => theme::success(),
        "creating" | "modifying" | "snapshotting" => theme::warning(),
        "create-failed" | "incompatible-network" | "restore-failed" => theme::error(),
        _ => theme::text_dim(),
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                c.name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(c.engine_summary(), Style::default().fg(theme::text_dim())),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(c.status.clone(), Style::default().fg(state_color)),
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
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn elasticache_section_lines(
    c: &ElastiCacheCluster,
    section: ElastiCacheDetailSection,
    updates: Option<&Lazy<Vec<ElastiCacheUpdate>>>,
    events: Option<&Lazy<Vec<ElastiCacheEvent>>>,
    tags: Option<&Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    match section {
        ElastiCacheDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), c.name.clone()),
                ("Cache ID".to_string(), c.id.clone()),
                (
                    "Type".to_string(),
                    match c.kind {
                        CacheKind::ReplicationGroup => "Replication Group".to_string(),
                        CacheKind::CacheCluster => "Cache Cluster".to_string(),
                    },
                ),
                ("Engine".to_string(), c.engine_summary()),
                ("Status".to_string(), c.status.clone()),
                ("Node Type".to_string(), c.node_type.clone()),
                ("Nodes".to_string(), c.num_nodes.to_string()),
            ];
            if let Some(d) = &c.description {
                rows.push(("Description".to_string(), d.clone()));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Endpoints".to_string(), String::new())); // group header
            rows.push((
                "  Primary".to_string(),
                c.endpoint.clone().unwrap_or_else(|| "—".to_string()),
            ));
            if let Some(r) = &c.reader_endpoint {
                rows.push(("  Reader".to_string(), r.clone()));
            }

            if c.kind == CacheKind::ReplicationGroup {
                rows.push((String::new(), String::new()));
                rows.push(("Availability".to_string(), String::new())); // group header
                rows.push((
                    "  Cluster Mode".to_string(),
                    if c.cluster_mode_enabled {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    },
                ));
                if let Some(m) = &c.multi_az {
                    rows.push(("  Multi-AZ".to_string(), m.clone()));
                }
                if let Some(f) = &c.automatic_failover {
                    rows.push(("  Automatic Failover".to_string(), f.clone()));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Security".to_string(), String::new())); // group header
            rows.push((
                "  Encryption at Rest".to_string(),
                if c.at_rest_encryption {
                    "✓ Enabled".to_string()
                } else {
                    "✗ Disabled".to_string()
                },
            ));
            rows.push((
                "  Encryption in Transit".to_string(),
                if c.transit_encryption {
                    "✓ Enabled".to_string()
                } else {
                    "✗ Disabled".to_string()
                },
            ));
            rows.push((
                "  Auth Token (AUTH)".to_string(),
                if c.auth_token_enabled {
                    "✓ Enabled".to_string()
                } else {
                    "✗ Disabled".to_string()
                },
            ));

            rows.push((String::new(), String::new()));
            rows.push(("Maintenance".to_string(), String::new())); // group header
            rows.push((
                "  Snapshot Retention".to_string(),
                match c.snapshot_retention {
                    Some(0) | None => "disabled".to_string(),
                    Some(d) => format!("{} day(s)", d),
                },
            ));
            if let Some(w) = &c.maintenance_window {
                rows.push(("  Window".to_string(), w.clone()));
            }
            if let Some(created) = &c.created {
                rows.push(("  Created".to_string(), created.clone()));
            }
            if !c.arn.is_empty() {
                rows.push(("  ARN".to_string(), c.arn.clone()));
            }
            rows
        }
        ElastiCacheDetailSection::Nodes => {
            if c.nodes.is_empty() {
                return vec![("".to_string(), "No node detail available".to_string())];
            }
            let mut rows = Vec::new();
            for n in &c.nodes {
                let label = match &n.role {
                    Some(role) if !role.is_empty() => format!("{} ({})", n.cache_cluster_id, role),
                    _ => n.cache_cluster_id.clone(),
                };
                rows.push((label, String::new())); // group header
                if !n.node_id.is_empty() {
                    rows.push(("  Node ID".to_string(), n.node_id.clone()));
                }
                if !n.status.is_empty() {
                    rows.push(("  Status".to_string(), n.status.clone()));
                }
                if let Some(az) = &n.az {
                    rows.push(("  Availability Zone".to_string(), az.clone()));
                }
                if let Some(ep) = &n.endpoint {
                    rows.push(("  Endpoint".to_string(), ep.clone()));
                }
                rows.push((String::new(), String::new()));
            }
            rows
        }
        ElastiCacheDetailSection::Network => {
            let mut rows = Vec::new();
            rows.push((
                "Subnet Group".to_string(),
                c.subnet_group.clone().unwrap_or_else(|| "—".to_string()),
            ));
            rows.push((
                "Parameter Group".to_string(),
                c.parameter_group.clone().unwrap_or_else(|| "—".to_string()),
            ));
            if let Some(kms) = &c.kms_key_id {
                rows.push(("KMS Key".to_string(), kms.clone())); // arn → jumpable
            }
            rows.push((String::new(), String::new()));
            rows.push(("Security Groups".to_string(), String::new())); // group header
            if c.security_group_ids.is_empty() {
                rows.push(("  ".to_string(), "None".to_string()));
            } else {
                for sg in &c.security_group_ids {
                    rows.push(("  Security Group".to_string(), sg.clone())); // sg- → jumpable
                }
            }
            rows
        }
        ElastiCacheDetailSection::Updates => elasticache_update_rows(updates),
        ElastiCacheDetailSection::Events => elasticache_event_rows(events),
        ElastiCacheDetailSection::Tags => match tags {
            None | Some(Lazy::Loading) => {
                vec![("".to_string(), "Loading tags…".to_string())]
            }
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(list)) => {
                if list.is_empty() {
                    return vec![("".to_string(), "No tags".to_string())];
                }
                list.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            }
        },
    }
}

// ── ElastiCache serverless split pane ──────────────────────────────────────────

pub(super) fn render_elasticache_serverless_split(
    app: &App,
    c: &ElastiCacheServerless,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache Serverless",
        &c.name,
        &c.engine_summary(),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_SERVERLESS_SECTIONS),
    );
}

pub fn elasticache_serverless_section_lines(
    c: &ElastiCacheServerless,
    section: ElastiCacheServerlessDetailSection,
    snapshots: Option<&Lazy<Vec<ServerlessSnapshot>>>,
    events: Option<&Lazy<Vec<ElastiCacheEvent>>>,
    tags: Option<&Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    let or_dash = |v: &str| if v.is_empty() { "—".to_string() } else { v.to_string() };
    match section {
        ElastiCacheServerlessDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), c.name.clone()),
                ("ARN".to_string(), or_dash(&c.arn)),
                ("Engine".to_string(), c.engine_summary()),
                ("Status".to_string(), or_dash(&c.status)),
            ];
            if !c.description.is_empty() {
                rows.push(("Description".to_string(), c.description.clone()));
            }
            if !c.created.is_empty() {
                rows.push(("Created".to_string(), c.created.clone()));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Endpoints".to_string(), String::new()));
            rows.push(("Primary".to_string(), c.endpoint.clone().unwrap_or_else(|| "—".to_string())));
            if let Some(r) = &c.reader_endpoint {
                rows.push(("Reader".to_string(), r.clone()));
            }
            rows.push((
                "Connection".to_string(),
                if c.is_public() {
                    "⚠ public (reachable from the internet)".to_string()
                } else {
                    or_dash(&c.connection_type)
                },
            ));

            rows.push((String::new(), String::new()));
            rows.push(("Usage Limits".to_string(), String::new()));
            rows.push((
                "Data Storage".to_string(),
                if c.data_storage_limit.is_empty() { "no limit".to_string() } else { c.data_storage_limit.clone() },
            ));
            rows.push((
                "ECPU".to_string(),
                if c.ecpu_limit.is_empty() { "no limit".to_string() } else { c.ecpu_limit.clone() },
            ));

            rows.push((String::new(), String::new()));
            rows.push(("Security".to_string(), String::new()));
            rows.push((
                "Encryption at Rest".to_string(),
                match c.storage_encryption.as_str() {
                    "sse-kms" => "✓ customer-managed KMS key".to_string(),
                    _ => "✓ AWS-managed key".to_string(),
                },
            ));
            if !c.kms_key_id.is_empty() {
                rows.push(("KMS Key".to_string(), c.kms_key_id.clone()));
            }
            rows.push(("Encryption in Transit".to_string(), "✓ always (TLS)".to_string()));
            rows.push(("User Group".to_string(), or_dash(&c.user_group_id)));

            if let Some((status, cutover, endpoint)) = &c.migration {
                rows.push((String::new(), String::new()));
                rows.push(("Migration".to_string(), String::new()));
                rows.push(("Status".to_string(), or_dash(status)));
                if !cutover.is_empty() {
                    rows.push(("Cutover".to_string(), cutover.clone()));
                }
                if !endpoint.is_empty() {
                    rows.push(("Endpoint".to_string(), endpoint.clone()));
                }
            }
            if !c.integrations.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Integrations".to_string(), String::new()));
                for (kind, status) in &c.integrations {
                    rows.push((or_dash(kind), or_dash(status)));
                }
            }
            rows
        }
        ElastiCacheServerlessDetailSection::Network => {
            let mut rows = vec![
                ("Connection Type".to_string(), or_dash(&c.connection_type)),
                ("Network Type".to_string(), or_dash(&c.network_type)),
            ];
            rows.push((String::new(), String::new()));
            rows.push(("Subnets".to_string(), String::new()));
            if c.subnet_ids.is_empty() {
                rows.push(("".to_string(), "None".to_string()));
            }
            for s in &c.subnet_ids {
                rows.push(("Subnet".to_string(), s.clone())); // subnet- → jumpable
            }
            rows.push((String::new(), String::new()));
            rows.push(("Security Groups".to_string(), String::new()));
            if c.security_group_ids.is_empty() {
                rows.push(("".to_string(), "None".to_string()));
            }
            for sg in &c.security_group_ids {
                rows.push(("Security Group".to_string(), sg.clone())); // sg- → jumpable
            }
            rows
        }
        ElastiCacheServerlessDetailSection::Snapshots => {
            let mut rows = vec![
                (
                    "Retention".to_string(),
                    match c.snapshot_retention {
                        Some(0) | None => "disabled".to_string(),
                        Some(d) => format!("{} day(s)", d),
                    },
                ),
                ("Daily Snapshot".to_string(), or_dash(&c.daily_snapshot_time)),
            ];
            rows.push((String::new(), String::new()));
            match snapshots {
                None | Some(Lazy::Loading) => rows.push(("".to_string(), "Loading…".to_string())),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded(list)) if list.is_empty() => {
                    rows.push(("".to_string(), "No snapshots".to_string()))
                }
                Some(Lazy::Loaded(list)) => {
                    for s in list.iter().take(SERVERLESS_SNAPSHOT_CAP) {
                        rows.push((s.name.clone(), String::new())); // group header
                        rows.push(("Type".to_string(), or_dash(&s.snapshot_type)));
                        rows.push(("Status".to_string(), or_dash(&s.status)));
                        rows.push(("Created".to_string(), or_dash(&s.created)));
                        if !s.expires.is_empty() {
                            rows.push(("Expires".to_string(), s.expires.clone()));
                        }
                        if let Ok(b) = s.size_bytes.parse::<i64>() {
                            rows.push(("Size".to_string(), crate::aws::services::efs::fmt_bytes(b)));
                        }
                        rows.push((String::new(), String::new()));
                    }
                    if list.len() > SERVERLESS_SNAPSHOT_CAP {
                        rows.push((
                            "".to_string(),
                            format!("· {} older not shown", list.len() - SERVERLESS_SNAPSHOT_CAP),
                        ));
                    }
                }
            }
            rows
        }
        ElastiCacheServerlessDetailSection::Events => elasticache_event_rows(events),
        ElastiCacheServerlessDetailSection::Tags => match tags {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(list)) if list.is_empty() => vec![("".to_string(), "No tags".to_string())],
            Some(Lazy::Loaded(list)) => list.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        },
    }
}

// ── Updates and events (lazy sections on the cache panes) ─────────────────────

/// Pending service updates for a node-based cache. Settled ones (applied, or
/// not applicable) are only counted: what matters is what still needs doing.
fn elasticache_update_rows(updates: Option<&Lazy<Vec<ElastiCacheUpdate>>>) -> Vec<(String, String)> {
    let or_dash = |v: &str| if v.is_empty() { "—".to_string() } else { v.to_string() };
    match updates {
        None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(list)) => {
            let pending: Vec<&ElastiCacheUpdate> = list.iter().filter(|u| !u.is_settled()).collect();
            let settled = list.len() - pending.len();
            let mut rows = Vec::new();
            if pending.is_empty() {
                rows.push(("".to_string(), "No pending service updates".to_string()));
            }
            for u in pending {
                rows.push((u.name.clone(), String::new())); // group header
                rows.push(("Status".to_string(), or_dash(&u.status)));
                rows.push((
                    "Severity".to_string(),
                    if u.severity.eq_ignore_ascii_case("critical") || u.severity.eq_ignore_ascii_case("important") {
                        format!("⚠ {}", u.severity)
                    } else {
                        or_dash(&u.severity)
                    },
                ));
                rows.push(("Type".to_string(), or_dash(&u.update_type)));
                rows.push(("Released".to_string(), or_dash(&u.released)));
                if !u.apply_by.is_empty() {
                    rows.push(("Apply By".to_string(), u.apply_by.clone()));
                }
                if !u.nodes_updated.is_empty() {
                    rows.push(("Nodes Updated".to_string(), u.nodes_updated.clone()));
                }
                if !u.estimated_time.is_empty() {
                    rows.push(("Estimated Time".to_string(), u.estimated_time.clone()));
                }
                rows.push((String::new(), String::new()));
            }
            if settled > 0 {
                rows.push((
                    "".to_string(),
                    format!("· {settled} already applied or not applicable"),
                ));
            }
            rows
        }
    }
}

/// The last 14 days of events, newest first, capped.
fn elasticache_event_rows(events: Option<&Lazy<Vec<ElastiCacheEvent>>>) -> Vec<(String, String)> {
    match events {
        None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(list)) if list.is_empty() => {
            vec![("".to_string(), "No events in the last 14 days".to_string())]
        }
        Some(Lazy::Loaded(list)) => {
            let mut rows: Vec<(String, String)> = list
                .iter()
                .take(ELASTICACHE_EVENT_CAP)
                .map(|e| (e.date.clone(), e.message.clone()))
                .collect();
            if list.len() > ELASTICACHE_EVENT_CAP {
                rows.push((
                    "".to_string(),
                    format!("· {} older not shown", list.len() - ELASTICACHE_EVENT_CAP),
                ));
            }
            rows
        }
    }
}

// ── Sub-tab types: row labels the jump classifier keys on ──────────────────────

/// `App::elasticache_row_jump_target` matches these exact key texts. Change a
/// row and the classifier together.
pub const EC_ROW_CACHE: &str = "Cache";
pub const EC_ROW_SUBNET_GROUP: &str = "Subnet Group";
pub const EC_ROW_PARAM_GROUP: &str = "Parameter Group";
pub const EC_ROW_USER_GROUP: &str = "User Group";
pub const EC_ROW_USER: &str = "User";
/// A Global Datastore member in the *current* region (a remote one is
/// `Remote Replication Group`, which doesn't jump: it lives in another region).
pub const EC_ROW_MEMBER: &str = "Replication Group";

/// How many "Used By" caches an Overview lists before summarising.
const EC_USED_BY_CAP: usize = 10;

fn ec_or_dash(v: &str) -> String {
    if v.is_empty() {
        "—".to_string()
    } else {
        v.to_string()
    }
}

fn ec_used_by_rows(used_by: &[String]) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new()), ("Used By".to_string(), String::new())];
    if used_by.is_empty() {
        rows.push(("".to_string(), "No cache uses it".to_string()));
    }
    for id in used_by.iter().take(EC_USED_BY_CAP) {
        rows.push((EC_ROW_CACHE.to_string(), id.clone()));
    }
    if used_by.len() > EC_USED_BY_CAP {
        rows.push(("".to_string(), format!("· {} more", used_by.len() - EC_USED_BY_CAP)));
    }
    rows
}

// ── Snapshots ─────────────────────────────────────────────────────────────────

pub(super) fn render_elasticache_snapshot_split(
    app: &App,
    s: &ElastiCacheSnapshot,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache Snapshot",
        &s.name,
        &format!("{} · {}", s.kind_label(), s.source_cache),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_SNAPSHOT_SECTIONS),
    );
}

pub fn elasticache_snapshot_section_lines(
    s: &ElastiCacheSnapshot,
    section: ElastiCacheSnapshotDetailSection,
) -> Vec<(String, String)> {
    match section {
        ElastiCacheSnapshotDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), s.name.clone()),
                ("Type".to_string(), s.kind_label().to_string()),
                (EC_ROW_CACHE.to_string(), ec_or_dash(&s.source_cache)),
                ("Status".to_string(), ec_or_dash(&s.status)),
                ("Taken".to_string(), ec_or_dash(&s.snapshot_type)),
                ("Created".to_string(), ec_or_dash(&s.created)),
            ];
            if !s.expires.is_empty() {
                rows.push(("Expires".to_string(), s.expires.clone()));
            }
            if let Ok(b) = s.size_bytes.parse::<i64>() {
                rows.push(("Size".to_string(), crate::aws::services::efs::fmt_bytes(b)));
            }
            rows.push(("Engine".to_string(), {
                let e = format!("{} {}", s.engine, s.engine_version);
                ec_or_dash(e.trim())
            }));
            if !s.kms_key_id.is_empty() {
                rows.push(("KMS Key".to_string(), s.kms_key_id.clone()));
            }
            if !s.arn.is_empty() {
                rows.push(("ARN".to_string(), s.arn.clone()));
            }
            rows
        }
        ElastiCacheSnapshotDetailSection::Configuration => {
            if s.serverless {
                return vec![(
                    "".to_string(),
                    "A serverless snapshot carries no node configuration: it restores into a serverless cache".to_string(),
                )];
            }
            let mut rows = vec![
                ("Node Type".to_string(), ec_or_dash(&s.node_type)),
                (
                    "Nodes".to_string(),
                    s.num_nodes.map(|n| n.to_string()).unwrap_or_else(|| "—".to_string()),
                ),
                (
                    "Shards".to_string(),
                    s.num_shards.map(|n| n.to_string()).unwrap_or_else(|| "—".to_string()),
                ),
                (
                    "Port".to_string(),
                    s.port.map(|n| n.to_string()).unwrap_or_else(|| "—".to_string()),
                ),
                ("Automatic Failover".to_string(), ec_or_dash(&s.automatic_failover)),
            ];
            rows.push((String::new(), String::new()));
            rows.push(("Network".to_string(), String::new()));
            rows.push(("VPC".to_string(), ec_or_dash(&s.vpc_id)));
            rows.push((EC_ROW_SUBNET_GROUP.to_string(), ec_or_dash(&s.subnet_group)));
            rows.push((EC_ROW_PARAM_GROUP.to_string(), ec_or_dash(&s.parameter_group)));
            rows.push((String::new(), String::new()));
            rows.push(("Schedule".to_string(), String::new()));
            rows.push((
                "Retention".to_string(),
                match s.retention {
                    Some(0) | None => "—".to_string(),
                    Some(d) => format!("{d} day(s)"),
                },
            ));
            rows.push(("Snapshot Window".to_string(), ec_or_dash(&s.snapshot_window)));
            rows
        }
    }
}

// ── Users and user groups ─────────────────────────────────────────────────────

pub(super) fn render_elasticache_user_split(
    app: &App,
    u: &ElastiCacheUser,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache User",
        &u.id,
        &format!("{} · {}", u.engine, u.auth_type),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_USER_SECTIONS),
    );
}

pub fn elasticache_user_section_lines(
    u: &ElastiCacheUser,
    section: ElastiCacheUserDetailSection,
) -> Vec<(String, String)> {
    match section {
        ElastiCacheUserDetailSection::Overview => {
            let mut rows = vec![
                ("User ID".to_string(), u.id.clone()),
                ("User Name".to_string(), ec_or_dash(&u.name)),
                ("Status".to_string(), ec_or_dash(&u.status)),
                ("Engine".to_string(), ec_or_dash(&u.engine)),
            ];
            if !u.minimum_engine_version.is_empty() {
                rows.push(("Minimum Engine".to_string(), u.minimum_engine_version.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Authentication".to_string(), String::new()));
            rows.push((
                "Mode".to_string(),
                if u.has_no_password() {
                    "⚠ no password (anyone who can reach the cache can use this user)".to_string()
                } else {
                    ec_or_dash(&u.auth_type)
                },
            ));
            // Only the count: the API never returns a password, and neither do we.
            if let Some(n) = u.password_count {
                rows.push(("Passwords".to_string(), n.to_string()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Access".to_string(), String::new()));
            rows.push((
                "Summary".to_string(),
                if u.is_full_access() {
                    "⚠ full access (every key, every command)".to_string()
                } else if u.access_string.is_empty() {
                    "—".to_string()
                } else {
                    "restricted · see the Access tab".to_string()
                },
            ));
            rows.push((String::new(), String::new()));
            rows.push(("User Groups".to_string(), String::new()));
            if u.user_group_ids.is_empty() {
                rows.push(("".to_string(), "In no user group".to_string()));
            }
            for g in &u.user_group_ids {
                rows.push((EC_ROW_USER_GROUP.to_string(), g.clone()));
            }
            if !u.arn.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("ARN".to_string(), u.arn.clone()));
            }
            rows
        }
        ElastiCacheUserDetailSection::Access => {
            if u.access_string.is_empty() {
                return vec![("".to_string(), "No access string".to_string())];
            }
            let mut state = Vec::new();
            let mut keys = Vec::new();
            let mut channels = Vec::new();
            let mut commands = Vec::new();
            let mut other = Vec::new();
            for tok in u.access_string.split_whitespace() {
                match tok.chars().next() {
                    // `>pw` / `#hash` are password rules. The API doesn't put
                    // them here, but a password never goes on screen.
                    Some('>') | Some('#') => other.push("(password rule hidden)".to_string()),
                    Some('~') | Some('%') => keys.push(tok.to_string()),
                    Some('&') => channels.push(tok.to_string()),
                    Some('+') | Some('-') => commands.push(tok.to_string()),
                    _ if matches!(tok, "on" | "off") => state.push(tok.to_string()),
                    _ => other.push(tok.to_string()),
                }
            }
            let mut rows = Vec::new();
            for (title, list) in [
                ("State", state),
                ("Keys", keys),
                ("Channels", channels),
                ("Commands", commands),
                ("Other", other),
            ] {
                if list.is_empty() {
                    continue;
                }
                rows.push((String::new(), String::new()));
                rows.push((title.to_string(), String::new()));
                for t in list {
                    rows.push((format!("  {t}"), String::new()));
                }
            }
            rows
        }
    }
}

pub(super) fn render_elasticache_user_group_split(
    app: &App,
    g: &ElastiCacheUserGroup,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache User Group",
        &g.id,
        &format!("{} · {} users", g.engine, g.user_ids.len()),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_USER_GROUP_SECTIONS),
    );
}

pub fn elasticache_user_group_section_lines(
    g: &ElastiCacheUserGroup,
    section: ElastiCacheUserGroupDetailSection,
) -> Vec<(String, String)> {
    match section {
        ElastiCacheUserGroupDetailSection::Overview => {
            let mut rows = vec![
                ("User Group ID".to_string(), g.id.clone()),
                ("Status".to_string(), ec_or_dash(&g.status)),
                ("Engine".to_string(), ec_or_dash(&g.engine)),
            ];
            if !g.minimum_engine_version.is_empty() {
                rows.push(("Minimum Engine".to_string(), g.minimum_engine_version.clone()));
            }
            rows.push(("Users".to_string(), g.user_ids.len().to_string()));
            rows.push(("Caches".to_string(), g.caches().count().to_string()));
            if !g.pending_add.is_empty() || !g.pending_remove.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Pending Changes".to_string(), String::new()));
                for id in &g.pending_add {
                    rows.push(("To Add".to_string(), id.clone()));
                }
                for id in &g.pending_remove {
                    rows.push(("To Remove".to_string(), id.clone()));
                }
            }
            if !g.arn.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("ARN".to_string(), g.arn.clone()));
            }
            rows
        }
        ElastiCacheUserGroupDetailSection::Users => {
            if g.user_ids.is_empty() {
                return vec![("".to_string(), "No users in the group".to_string())];
            }
            g.user_ids.iter().map(|id| (EC_ROW_USER.to_string(), id.clone())).collect()
        }
        ElastiCacheUserGroupDetailSection::Caches => {
            if g.caches().next().is_none() {
                return vec![("".to_string(), "Attached to no cache".to_string())];
            }
            let mut rows = Vec::new();
            for (title, list) in [
                ("Replication Groups", &g.replication_groups),
                ("Serverless Caches", &g.serverless_caches),
            ] {
                if list.is_empty() {
                    continue;
                }
                rows.push((title.to_string(), String::new()));
                for id in list {
                    rows.push((EC_ROW_CACHE.to_string(), id.clone()));
                }
                rows.push((String::new(), String::new()));
            }
            rows
        }
    }
}

// ── Subnet groups ─────────────────────────────────────────────────────────────

pub(super) fn render_elasticache_subnet_group_split(
    app: &App,
    g: &ElastiCacheSubnetGroup,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache Subnet Group",
        &g.name,
        &format!("{} · {} subnets", g.vpc_id, g.subnets.len()),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_SUBNET_GROUP_SECTIONS),
    );
}

pub fn elasticache_subnet_group_section_lines(
    g: &ElastiCacheSubnetGroup,
    section: ElastiCacheSubnetGroupDetailSection,
    used_by: &[String],
) -> Vec<(String, String)> {
    match section {
        ElastiCacheSubnetGroupDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), g.name.clone()),
                ("Description".to_string(), ec_or_dash(&g.description)),
                ("VPC".to_string(), ec_or_dash(&g.vpc_id)), // vpc- → jumpable
                ("Subnets".to_string(), g.subnets.len().to_string()),
            ];
            if !g.network_types.is_empty() {
                rows.push(("Network Types".to_string(), g.network_types.join(", ")));
            }
            if !g.arn.is_empty() {
                rows.push(("ARN".to_string(), g.arn.clone()));
            }
            rows.extend(ec_used_by_rows(used_by));
            rows
        }
        ElastiCacheSubnetGroupDetailSection::Subnets => {
            if g.subnets.is_empty() {
                return vec![("".to_string(), "No subnets".to_string())];
            }
            let mut rows = Vec::new();
            for (id, az) in &g.subnets {
                rows.push(("Subnet".to_string(), id.clone())); // subnet- → jumpable
                rows.push(("Availability Zone".to_string(), ec_or_dash(az)));
                rows.push((String::new(), String::new()));
            }
            rows
        }
    }
}

// ── Parameter groups ──────────────────────────────────────────────────────────

pub(super) fn render_elasticache_param_group_split(
    app: &App,
    g: &ElastiCacheParamGroup,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache Parameter Group",
        &g.name,
        &g.family,
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_PARAM_GROUP_SECTIONS),
    );
}

pub fn elasticache_param_group_section_lines(
    g: &ElastiCacheParamGroup,
    section: ElastiCacheParamGroupDetailSection,
    used_by: &[String],
    params: Option<&Lazy<(Vec<ElastiCacheParameter>, usize)>>,
) -> Vec<(String, String)> {
    match section {
        ElastiCacheParamGroupDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), g.name.clone()),
                ("Family".to_string(), ec_or_dash(&g.family)),
                ("Description".to_string(), ec_or_dash(&g.description)),
                (
                    "Scope".to_string(),
                    if g.is_global { "global".to_string() } else { "regional".to_string() },
                ),
            ];
            if !g.arn.is_empty() {
                rows.push(("ARN".to_string(), g.arn.clone()));
            }
            if g.is_default() {
                rows.push((String::new(), String::new()));
                rows.push(("".to_string(), "· engine default group: it can't be modified".to_string()));
            }
            rows.extend(ec_used_by_rows(used_by));
            rows
        }
        ElastiCacheParamGroupDetailSection::Parameters => match params {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded((list, total))) => {
                if list.is_empty() {
                    return vec![(
                        "".to_string(),
                        "No parameters changed from the engine default".to_string(),
                    )];
                }
                let header = if *total > list.len() {
                    format!("Changed from default · showing {} of {}", list.len(), total)
                } else {
                    format!("Changed from default ({})", list.len())
                };
                let mut rows = vec![(header, String::new())];
                for p in list {
                    let mut value = if p.value.is_empty() { "—".to_string() } else { p.value.clone() };
                    if p.change_type == "requires-reboot" {
                        value.push_str("  · needs reboot");
                    }
                    rows.push((p.name.clone(), value));
                }
                rows
            }
        },
    }
}

// ── Global Datastores ─────────────────────────────────────────────────────────

pub(super) fn render_elasticache_global_split(
    app: &App,
    g: &ElastiCacheGlobal,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "ElastiCache Global Datastore",
        &g.id,
        &format!("{} {} · {} regions", g.engine, g.engine_version, g.members.len()),
        &descriptor_tabs(app, &crate::aws::services::elasticache::ELASTICACHE_GLOBAL_SECTIONS),
    );
}

pub fn elasticache_global_section_lines(
    g: &ElastiCacheGlobal,
    section: ElastiCacheGlobalDetailSection,
    current_region: &str,
) -> Vec<(String, String)> {
    let yes_no = |b: bool| if b { "✓ Enabled".to_string() } else { "✗ Disabled".to_string() };
    match section {
        ElastiCacheGlobalDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), g.id.clone()),
                ("Status".to_string(), ec_or_dash(&g.status)),
                ("Engine".to_string(), {
                    let e = format!("{} {}", g.engine, g.engine_version);
                    ec_or_dash(e.trim())
                }),
                ("Node Type".to_string(), ec_or_dash(&g.node_type)),
                (
                    "Cluster Mode".to_string(),
                    if g.cluster_mode { "enabled".to_string() } else { "disabled".to_string() },
                ),
                ("Shards".to_string(), g.shards.to_string()),
            ];
            if !g.description.is_empty() {
                rows.push(("Description".to_string(), g.description.clone()));
            }
            if let Some(p) = g.primary() {
                rows.push(("Primary Region".to_string(), ec_or_dash(&p.region)));
            }
            rows.push(("Members".to_string(), g.members.len().to_string()));
            rows.push((String::new(), String::new()));
            rows.push(("Security".to_string(), String::new()));
            rows.push(("Encryption at Rest".to_string(), yes_no(g.at_rest_encryption)));
            rows.push(("Encryption in Transit".to_string(), yes_no(g.transit_encryption)));
            rows.push(("Auth Token (AUTH)".to_string(), yes_no(g.auth_token_enabled)));
            if !g.arn.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("ARN".to_string(), g.arn.clone()));
            }
            rows
        }
        ElastiCacheGlobalDetailSection::Members => {
            if g.members.is_empty() {
                return vec![("".to_string(), "No member regions reported".to_string())];
            }
            let mut rows = Vec::new();
            for m in &g.members {
                rows.push((
                    format!("{} ({})", ec_or_dash(&m.region), m.role.to_ascii_lowercase()),
                    String::new(),
                ));
                // Only a group in this region is in the loaded list to jump to.
                let key = if m.region == current_region {
                    EC_ROW_MEMBER
                } else {
                    "Remote Replication Group"
                };
                rows.push((key.to_string(), m.replication_group_id.clone()));
                rows.push(("Status".to_string(), ec_or_dash(&m.status)));
                rows.push(("Automatic Failover".to_string(), ec_or_dash(&m.automatic_failover)));
                rows.push((String::new(), String::new()));
            }
            rows
        }
    }
}

#[cfg(test)]
mod sub_tab_tests {
    use super::*;

    fn rows_get(rows: &[(String, String)], k: &str) -> Option<String> {
        rows.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone())
    }

    fn user(auth: &str, access: &str) -> ElastiCacheUser {
        ElastiCacheUser::from_sdk(
            &aws_sdk_elasticache::types::User::builder()
                .user_id("app")
                .user_name("app")
                .engine("redis")
                .access_string(access)
                .authentication(
                    aws_sdk_elasticache::types::Authentication::builder()
                        .r#type(aws_sdk_elasticache::types::AuthenticationType::from(auth))
                        .password_count(2)
                        .build(),
                )
                .user_group_ids("team")
                .build(),
        )
    }

    #[test]
    fn a_user_without_a_password_or_with_full_access_is_flagged() {
        let rows = elasticache_user_section_lines(
            &user("no-password", "on ~* +@all"),
            ElastiCacheUserDetailSection::Overview,
        );
        assert!(rows_get(&rows, "Mode").unwrap().starts_with("⚠ no password"));
        assert!(rows_get(&rows, "Summary").unwrap().starts_with("⚠ full access"));
        assert_eq!(rows_get(&rows, EC_ROW_USER_GROUP).as_deref(), Some("team"));
    }

    #[test]
    fn a_users_overview_shows_the_password_count_and_never_a_password() {
        let rows = elasticache_user_section_lines(
            &user("password", "on ~app:* -@all +get"),
            ElastiCacheUserDetailSection::Overview,
        );
        assert_eq!(rows_get(&rows, "Passwords").as_deref(), Some("2"));
        assert_eq!(rows_get(&rows, "Mode").as_deref(), Some("password"));
        assert!(rows_get(&rows, "Summary").unwrap().starts_with("restricted"));
    }

    #[test]
    fn the_access_section_splits_tokens_and_hides_password_rules() {
        let rows = elasticache_user_section_lines(
            &user("password", "on ~app:* &chan +get >hunter2"),
            ElastiCacheUserDetailSection::Access,
        );
        let flat: Vec<&str> = rows.iter().map(|(k, _)| k.trim()).collect();
        assert!(flat.contains(&"Keys") && flat.contains(&"~app:*"));
        assert!(flat.contains(&"Commands") && flat.contains(&"+get"));
        assert!(flat.contains(&"&chan"));
        assert!(!flat.iter().any(|k| k.contains("hunter2")));
        assert!(flat.contains(&"(password rule hidden)"));
    }

    fn snapshot(serverless: bool) -> ElastiCacheSnapshot {
        let mut s = ElastiCacheSnapshot::from_node(
            &aws_sdk_elasticache::types::Snapshot::builder()
                .snapshot_name("nightly")
                .replication_group_id("sessions")
                .snapshot_status("available")
                .snapshot_source("automated")
                .engine("valkey")
                .cache_subnet_group_name("private")
                .build(),
        );
        s.serverless = serverless;
        s
    }

    #[test]
    fn a_snapshot_names_its_cache_and_its_subnet_and_parameter_groups() {
        let s = snapshot(false);
        assert_eq!(s.list_summary().as_deref(), Some("node-based · sessions"));
        let o = elasticache_snapshot_section_lines(&s, ElastiCacheSnapshotDetailSection::Overview);
        assert_eq!(rows_get(&o, EC_ROW_CACHE).as_deref(), Some("sessions"));
        let c = elasticache_snapshot_section_lines(&s, ElastiCacheSnapshotDetailSection::Configuration);
        assert_eq!(rows_get(&c, EC_ROW_SUBNET_GROUP).as_deref(), Some("private"));
        assert_eq!(rows_get(&c, EC_ROW_PARAM_GROUP).as_deref(), Some("—"));
    }

    #[test]
    fn a_serverless_snapshot_has_no_node_configuration() {
        let c = elasticache_snapshot_section_lines(
            &snapshot(true),
            ElastiCacheSnapshotDetailSection::Configuration,
        );
        assert!(c[0].1.contains("serverless snapshot"));
    }

    #[test]
    fn a_user_group_lists_users_and_the_caches_it_is_attached_to() {
        let g = ElastiCacheUserGroup::from_sdk(
            &aws_sdk_elasticache::types::UserGroup::builder()
                .user_group_id("team")
                .engine("redis")
                .user_ids("app")
                .user_ids("default")
                .replication_groups("sessions")
                .serverless_caches("cache-2")
                .build(),
        );
        let users = elasticache_user_group_section_lines(&g, ElastiCacheUserGroupDetailSection::Users);
        assert_eq!(users.iter().filter(|(k, _)| k == EC_ROW_USER).count(), 2);
        let caches = elasticache_user_group_section_lines(&g, ElastiCacheUserGroupDetailSection::Caches);
        assert_eq!(caches.iter().filter(|(k, _)| k == EC_ROW_CACHE).count(), 2);
        let none = ElastiCacheUserGroup::from_sdk(&aws_sdk_elasticache::types::UserGroup::builder().build());
        let empty = elasticache_user_group_section_lines(&none, ElastiCacheUserGroupDetailSection::Caches);
        assert_eq!(empty[0].1, "Attached to no cache");
    }

    #[test]
    fn a_subnet_group_lists_subnets_with_zones_and_who_uses_it() {
        let g = ElastiCacheSubnetGroup::from_sdk(
            &aws_sdk_elasticache::types::CacheSubnetGroup::builder()
                .cache_subnet_group_name("private")
                .vpc_id("vpc-1")
                .subnets(
                    aws_sdk_elasticache::types::Subnet::builder()
                        .subnet_identifier("subnet-a")
                        .subnet_availability_zone(
                            aws_sdk_elasticache::types::AvailabilityZone::builder().name("us-east-1a").build(),
                        )
                        .build(),
                )
                .build(),
        );
        let subnets = elasticache_subnet_group_section_lines(&g, ElastiCacheSubnetGroupDetailSection::Subnets, &[]);
        assert_eq!(rows_get(&subnets, "Subnet").as_deref(), Some("subnet-a"));
        assert_eq!(rows_get(&subnets, "Availability Zone").as_deref(), Some("us-east-1a"));
        let used = vec!["sessions".to_string()];
        let o = elasticache_subnet_group_section_lines(&g, ElastiCacheSubnetGroupDetailSection::Overview, &used);
        assert_eq!(rows_get(&o, "VPC").as_deref(), Some("vpc-1"));
        assert_eq!(rows_get(&o, EC_ROW_CACHE).as_deref(), Some("sessions"));
        let unused = elasticache_subnet_group_section_lines(&g, ElastiCacheSubnetGroupDetailSection::Overview, &[]);
        assert!(unused.iter().any(|(_, v)| v == "No cache uses it"));
    }

    fn param_group(name: &str) -> ElastiCacheParamGroup {
        ElastiCacheParamGroup::from_sdk(
            &aws_sdk_elasticache::types::CacheParameterGroup::builder()
                .cache_parameter_group_name(name)
                .cache_parameter_group_family("redis7")
                .build(),
        )
    }

    #[test]
    fn parameters_render_all_three_lazy_arms() {
        let g = param_group("custom");
        let s = ElastiCacheParamGroupDetailSection::Parameters;
        let loading = elasticache_param_group_section_lines(&g, s, &[], None);
        assert_eq!(loading[0].1, "Loading…");
        let err = elasticache_param_group_section_lines(&g, s, &[], Some(&Lazy::Error("denied".into())));
        assert!(err.iter().any(|(k, _)| k.contains("denied")));
        let empty = elasticache_param_group_section_lines(&g, s, &[], Some(&Lazy::Loaded((vec![], 0))));
        assert_eq!(empty[0].1, "No parameters changed from the engine default");
        let p = ElastiCacheParameter {
            name: "maxmemory-policy".into(),
            value: "allkeys-lru".into(),
            data_type: "string".into(),
            modifiable: true,
            change_type: "requires-reboot".into(),
        };
        let loaded = elasticache_param_group_section_lines(&g, s, &[], Some(&Lazy::Loaded((vec![p], 1))));
        assert_eq!(rows_get(&loaded, "maxmemory-policy").as_deref(), Some("allkeys-lru  · needs reboot"));
    }

    #[test]
    fn an_engine_default_parameter_group_says_it_cannot_be_modified() {
        let o = elasticache_param_group_section_lines(
            &param_group("default.redis7"),
            ElastiCacheParamGroupDetailSection::Overview,
            &[],
            None,
        );
        assert!(o.iter().any(|(_, v)| v.contains("can't be modified")));
    }

    #[test]
    fn a_global_datastore_marks_only_this_regions_member_as_jumpable() {
        let member = |id: &str, region: &str, role: &str| {
            aws_sdk_elasticache::types::GlobalReplicationGroupMember::builder()
                .replication_group_id(id)
                .replication_group_region(region)
                .role(role)
                .status("associated")
                .build()
        };
        let g = ElastiCacheGlobal::from_sdk(
            &aws_sdk_elasticache::types::GlobalReplicationGroup::builder()
                .global_replication_group_id("abcde-global")
                .engine("valkey")
                .status("available")
                .members(member("local", "us-east-1", "PRIMARY"))
                .members(member("far", "eu-west-1", "SECONDARY"))
                .build(),
        );
        assert_eq!(g.primary().map(|m| m.region.as_str()), Some("us-east-1"));
        let rows = elasticache_global_section_lines(&g, ElastiCacheGlobalDetailSection::Members, "us-east-1");
        assert_eq!(rows_get(&rows, EC_ROW_MEMBER).as_deref(), Some("local"));
        assert_eq!(rows_get(&rows, "Remote Replication Group").as_deref(), Some("far"));
        let o = elasticache_global_section_lines(&g, ElastiCacheGlobalDetailSection::Overview, "us-east-1");
        assert_eq!(rows_get(&o, "Primary Region").as_deref(), Some("us-east-1"));
    }

    #[test]
    fn updates_show_what_is_pending_and_count_the_settled_ones() {
        let u = |name: &str, status: &str, sev: &str| ElastiCacheUpdate {
            name: name.into(),
            status: status.into(),
            severity: sev.into(),
            update_type: "security-update".into(),
            released: "2026-11-01 00:00".into(),
            apply_by: String::new(),
            nodes_updated: String::new(),
            estimated_time: String::new(),
        };
        let list = vec![u("elasticache-20261101", "not-applied", "important"), u("old", "complete", "low")];
        let rows = elasticache_section_lines_updates(Some(&Lazy::Loaded(list)));
        assert!(rows.iter().any(|(k, _)| k == "elasticache-20261101"));
        assert_eq!(rows_get(&rows, "Severity").as_deref(), Some("⚠ important"));
        assert!(rows.iter().any(|(_, v)| v == "· 1 already applied or not applicable"));
        let none = elasticache_section_lines_updates(Some(&Lazy::Loaded(vec![u("old", "complete", "low")])));
        assert_eq!(none[0].1, "No pending service updates");
        assert_eq!(elasticache_section_lines_updates(None)[0].1, "Loading…");
        assert!(elasticache_section_lines_updates(Some(&Lazy::Error("denied".into())))
            .iter()
            .any(|(k, _)| k.contains("denied")));
    }

    fn elasticache_section_lines_updates(u: Option<&Lazy<Vec<ElastiCacheUpdate>>>) -> Vec<(String, String)> {
        elasticache_update_rows(u)
    }

    #[test]
    fn events_are_capped_newest_first_and_cover_all_three_lazy_arms() {
        assert_eq!(elasticache_event_rows(None)[0].1, "Loading…");
        assert!(elasticache_event_rows(Some(&Lazy::Error("denied".into())))
            .iter()
            .any(|(k, _)| k.contains("denied")));
        assert_eq!(
            elasticache_event_rows(Some(&Lazy::Loaded(vec![])))[0].1,
            "No events in the last 14 days"
        );
        let list: Vec<ElastiCacheEvent> = (0..ELASTICACHE_EVENT_CAP + 2)
            .map(|i| ElastiCacheEvent { date: format!("d{i}"), date_secs: 0, message: format!("m{i}") })
            .collect();
        let rows = elasticache_event_rows(Some(&Lazy::Loaded(list)));
        assert_eq!(rows.len(), ELASTICACHE_EVENT_CAP + 1);
        assert_eq!(rows.last().unwrap().1, "· 2 older not shown");
    }
}

#[cfg(test)]
mod serverless_tests {
    use super::*;
    use crate::aws::services::elasticache::ElastiCacheServerless;

    fn cache() -> ElastiCacheServerless {
        ElastiCacheServerless::from_sdk(
            &aws_sdk_elasticache::types::ServerlessCache::builder()
                .serverless_cache_name("sessions")
                .engine("valkey")
                .connection_type(aws_sdk_elasticache::types::ConnectionType::Public)
                .build(),
        )
    }

    fn snap(name: &str) -> ServerlessSnapshot {
        ServerlessSnapshot {
            name: name.to_string(),
            snapshot_type: "automated".to_string(),
            status: "available".to_string(),
            created: "2026-12-01 05:00".to_string(),
            created_secs: 0,
            expires: String::new(),
            size_bytes: "1048576".to_string(),
        }
    }

    #[test]
    fn overview_warns_about_a_public_cache_and_says_when_limits_are_off() {
        let rows = elasticache_serverless_section_lines(&cache(), ElastiCacheServerlessDetailSection::Overview, None, None, None);
        let get = |k: &str| rows.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        assert_eq!(get("Connection").as_deref(), Some("⚠ public (reachable from the internet)"));
        assert_eq!(get("Data Storage").as_deref(), Some("no limit"));
        assert_eq!(get("Encryption in Transit").as_deref(), Some("✓ always (TLS)"));
    }

    #[test]
    fn snapshots_are_capped_with_a_note() {
        let list: Vec<_> = (0..SERVERLESS_SNAPSHOT_CAP + 3).map(|i| snap(&format!("s{i}"))).collect();
        let rows = elasticache_serverless_section_lines(
            &cache(),
            ElastiCacheServerlessDetailSection::Snapshots,
            Some(&Lazy::Loaded(list)),
            None,
            None,
        );
        assert!(rows.iter().any(|(_, v)| v == "· 3 older not shown"));
        assert!(rows.iter().any(|(k, v)| k == "Size" && v.contains("1")));
    }

    #[test]
    fn snapshots_render_all_three_lazy_arms() {
        let c = cache();
        let s = ElastiCacheServerlessDetailSection::Snapshots;
        let loading = elasticache_serverless_section_lines(&c, s, None, None, None);
        assert!(loading.iter().any(|(_, v)| v == "Loading…"));
        let err = elasticache_serverless_section_lines(&c, s, Some(&Lazy::Error("denied".into())), None, None);
        assert!(err.iter().any(|(k, _)| k.contains("denied")) || err.iter().any(|(_, v)| v.contains("denied")));
        let empty = elasticache_serverless_section_lines(&c, s, Some(&Lazy::Loaded(vec![])), None, None);
        assert!(empty.iter().any(|(_, v)| v == "No snapshots"));
    }
}
