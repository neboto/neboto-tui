use super::*;

// ── ElastiCache cluster split pane ─────────────────────────────────────────────

pub(super) fn render_elasticache_split(
    app: &App,
    c: &ElastiCacheCluster,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");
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
        ElastiCacheServerlessDetailSection::Tags => match tags {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(list)) if list.is_empty() => vec![("".to_string(), "No tags".to_string())],
            Some(Lazy::Loaded(list)) => list.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        },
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
        let rows = elasticache_serverless_section_lines(&cache(), ElastiCacheServerlessDetailSection::Overview, None, None);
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
        );
        assert!(rows.iter().any(|(_, v)| v == "· 3 older not shown"));
        assert!(rows.iter().any(|(k, v)| k == "Size" && v.contains("1")));
    }

    #[test]
    fn snapshots_render_all_three_lazy_arms() {
        let c = cache();
        let s = ElastiCacheServerlessDetailSection::Snapshots;
        let loading = elasticache_serverless_section_lines(&c, s, None, None);
        assert!(loading.iter().any(|(_, v)| v == "Loading…"));
        let err = elasticache_serverless_section_lines(&c, s, Some(&Lazy::Error("denied".into())), None);
        assert!(err.iter().any(|(k, _)| k.contains("denied")) || err.iter().any(|(_, v)| v.contains("denied")));
        let empty = elasticache_serverless_section_lines(&c, s, Some(&Lazy::Loaded(vec![])), None);
        assert!(empty.iter().any(|(_, v)| v == "No snapshots"));
    }
}
