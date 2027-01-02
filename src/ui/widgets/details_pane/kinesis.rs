use super::*;

// ── Kinesis stream split pane ──────────────────────────────────────────────────

pub(super) fn render_kinesis_split(app: &App, st: &KinesisStream, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 3, "");
    let mut block = theme::pane_block("Kinesis Stream", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state_color = match st.status.as_str() {
        "ACTIVE" => theme::success(),
        "CREATING" | "UPDATING" => theme::warning(),
        "DELETING" => theme::text_dim(),
        _ => theme::text_dim(),
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                st.name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{} · {} shard(s)", st.mode, st.open_shard_count),
                Style::default().fg(theme::text_dim()),
            ),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(st.status.clone(), Style::default().fg(state_color)),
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
        &descriptor_tabs(app, &crate::aws::services::kinesis::KINESIS_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn kinesis_section_lines(
    st: &KinesisStream,
    section: KinesisDetailSection,
    consumers: Option<&Lazy<Vec<crate::aws::services::kinesis::KinesisConsumer>>>,
    tags: Option<&Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    match section {
        KinesisDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), st.name.clone()),
                ("Status".to_string(), st.status.clone()),
                ("Capacity Mode".to_string(), st.mode.clone()),
                ("Open Shards".to_string(), st.open_shard_count.to_string()),
                ("Retention".to_string(), st.retention_label()),
            ];
            if let Some(n) = st.consumer_count {
                rows.push(("Fan-Out Consumers".to_string(), n.to_string()));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Encryption".to_string(), String::new())); // group header
            rows.push((
                "  At Rest".to_string(),
                if st.is_encrypted() {
                    "✓ KMS".to_string()
                } else {
                    "✗ None".to_string()
                },
            ));
            if let Some(kms) = &st.kms_key_id {
                rows.push(("  KMS Key".to_string(), kms.clone())); // jumpable
            }

            if !st.enhanced_metrics.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Enhanced (Shard-Level) Metrics".to_string(), String::new())); // group header
                for m in &st.enhanced_metrics {
                    rows.push(("  ".to_string(), m.clone()));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Other".to_string(), String::new())); // group header
            if let Some(c) = &st.created {
                rows.push(("  Created".to_string(), c.clone()));
            }
            if !st.arn.is_empty() {
                rows.push(("  ARN".to_string(), st.arn.clone()));
            }
            rows
        }
        KinesisDetailSection::Consumers => match consumers {
            None | Some(Lazy::Loading) => {
                vec![("".to_string(), "Loading consumers…".to_string())]
            }
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(list)) => {
                if list.is_empty() {
                    return vec![(
                        "".to_string(),
                        "No enhanced fan-out consumers registered".to_string(),
                    )];
                }
                let mut rows = Vec::new();
                for c in list {
                    rows.push((c.name.clone(), String::new())); // group header
                    rows.push(("  Status".to_string(), c.status.clone()));
                    if let Some(created) = &c.created {
                        rows.push(("  Created".to_string(), created.clone()));
                    }
                    rows.push(("  ARN".to_string(), c.arn.clone()));
                    rows.push((String::new(), String::new()));
                }
                rows
            }
        },
        KinesisDetailSection::Tags => match tags {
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

// ── Firehose delivery stream split pane ────────────────────────────────────────

pub(super) fn render_firehose_split(app: &App, st: &FirehoseStream, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");
    let mut block = theme::pane_block("Firehose Delivery Stream", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state_color = match st.status.as_str() {
        "ACTIVE" => theme::success(),
        "CREATING" => theme::warning(),
        s if s.ends_with("_FAILED") => theme::error(),
        _ => theme::text_dim(),
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                st.name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("→ {}", st.dest.kind),
                Style::default().fg(theme::text_dim()),
            ),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(st.status.clone(), Style::default().fg(state_color)),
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
        &descriptor_tabs(app, &crate::aws::services::kinesis::FIREHOSE_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

/// The end-of-support rows of a destination AWS is retiring (Snowflake,
/// #469); nothing for any other.
fn destination_support_rows(st: &FirehoseStream, today: chrono::NaiveDate) -> Vec<(String, String)> {
    let Some(end) = st.destination_support_ends() else {
        return Vec::new();
    };
    let kind = &st.dest.kind;
    let text = match (end - today).num_days() {
        d if d < 0 => format!("⚠ Firehose ended support for {kind} destinations on {end}"),
        0 => format!("⚠ Firehose support for {kind} destinations ends today ({end})"),
        1 => format!("⚠ Firehose support for {kind} destinations ends {end} (in 1 day)"),
        d => format!("⚠ Firehose support for {kind} destinations ends {end} (in {d} days)"),
    };
    vec![
        ("Support".to_string(), text),
        ("Migration".to_string(), crate::aws::services::kinesis::SNOWFLAKE_EOS_URL.to_string()),
    ]
}

/// `today` is injected so the end-of-support countdown stays testable.
pub fn firehose_section_lines(
    st: &FirehoseStream,
    section: FirehoseDetailSection,
    today: chrono::NaiveDate,
    tags: Option<&Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    match section {
        FirehoseDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), st.name.clone()),
                ("Status".to_string(), st.status.clone()),
                ("Type".to_string(), st.stream_type.clone()),
            ];
            rows.extend(destination_support_rows(st, today));
            if let Some(src) = &st.source {
                rows.push(("Source".to_string(), src.clone())); // jumpable (Kinesis/MSK ARN)
            }

            if let Some(db) = &st.database_source {
                rows.push((String::new(), String::new()));
                rows.push(("Database Source".to_string(), String::new())); // group header
                if let Some(e) = &db.engine {
                    rows.push(("  Engine".to_string(), e.clone()));
                }
                if let Some(ep) = &db.endpoint {
                    let port = db.port.map(|p| format!(":{p}")).unwrap_or_default();
                    rows.push(("  Endpoint".to_string(), format!("{ep}{port}")));
                }
                if let Some(m) = &db.ssl_mode {
                    rows.push(("  SSL".to_string(), m.clone()));
                }
                if let Some(svc) = &db.vpc_endpoint_service {
                    rows.push(("  VPC Endpoint Service".to_string(), svc.clone()));
                }
                for (label, include, exclude) in &db.filters {
                    let mut parts = Vec::new();
                    if !include.is_empty() {
                        parts.push(format!("include {}", include.join(", ")));
                    }
                    if !exclude.is_empty() {
                        parts.push(format!("exclude {}", exclude.join(", ")));
                    }
                    if !parts.is_empty() {
                        rows.push((format!("  {label}"), parts.join(" · ")));
                    }
                }
                if let Some(t) = &db.watermark_table {
                    rows.push(("  Watermark Table".to_string(), t.clone()));
                }
                for (table, status, failure) in &db.snapshots {
                    let status = match (status.as_str(), failure) {
                        (_, Some(f)) => format!("✗ {status} — {f}"),
                        ("COMPLETE", None) => format!("✓ {status}"),
                        _ => status.clone(),
                    };
                    rows.push((format!("  Snapshot {table}"), status));
                }
            }

            if let Some((kind, details)) = &st.failure {
                rows.push((String::new(), String::new()));
                rows.push(("Failure".to_string(), String::new())); // group header
                rows.push(("  Type".to_string(), format!("✗ {}", kind)));
                rows.push(("  Details".to_string(), details.clone()));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Encryption".to_string(), String::new())); // group header
            rows.push((
                "  At Rest".to_string(),
                match &st.encryption {
                    Some(kt) => format!("✓ {}", kt),
                    None => "✗ Not enabled".to_string(),
                },
            ));
            if let Some(k) = &st.kms_key_arn {
                rows.push(("  KMS Key".to_string(), k.clone())); // jumpable
            }

            rows.push((String::new(), String::new()));
            rows.push(("Error Logging".to_string(), String::new())); // group header
            match st.error_log_group() {
                Some(g) => {
                    rows.push(("  CloudWatch Group".to_string(), g.to_string()));
                    rows.push(("  Tail".to_string(), "t  live-tail error logs".to_string()));
                }
                None => rows.push((
                    "  CloudWatch".to_string(),
                    match st.dest.unread_reason() {
                        Some(why) => format!("— {why}"),
                        None => "✗ Not enabled".to_string(),
                    },
                )),
            }

            rows.push((String::new(), String::new()));
            rows.push(("Other".to_string(), String::new())); // group header
            if let Some(c) = &st.created {
                rows.push(("  Created".to_string(), c.clone()));
            }
            rows.push(("  Version".to_string(), st.version_id.clone()));
            if !st.arn.is_empty() {
                rows.push(("  ARN".to_string(), st.arn.clone()));
            }
            rows
        }
        FirehoseDetailSection::Destination => {
            let d = &st.dest;
            let mut rows = vec![("Destination".to_string(), d.kind.clone())];
            rows.extend(destination_support_rows(st, today));
            if let Some(arn) = &d.arn {
                rows.push(("Target ARN".to_string(), arn.clone())); // jumpable (bucket/domain)
            }
            for (k, v) in &d.extra {
                rows.push((k.clone(), v.clone()));
            }
            if let Some(vpc) = &d.vpc {
                rows.push((String::new(), String::new()));
                rows.push(("VPC Delivery".to_string(), String::new())); // group header
                rows.push(("  VPC".to_string(), vpc.vpc_id.clone()));
                rows.push(("  Subnets".to_string(), vpc.subnets.join(", ")));
                rows.push(("  Security Groups".to_string(), vpc.security_groups.join(", ")));
                rows.push(("  Role".to_string(), vpc.role_arn.clone())); // jumpable
            }

            rows.push((String::new(), String::new()));
            rows.push(("Delivery".to_string(), String::new())); // group header
            rows.push((
                "  Buffering".to_string(),
                match (st.buffering_label(), d.unread_reason()) {
                    (Some(b), _) => b,
                    (None, Some(why)) => format!("— {why}"),
                    (None, None) => "—".to_string(),
                },
            ));
            if let Some(c) = &d.compression {
                rows.push(("  Compression".to_string(), c.clone()));
            }
            if let Some(p) = &d.prefix {
                rows.push(("  Prefix".to_string(), p.clone()));
            }
            if let Some(e) = &d.error_prefix {
                rows.push(("  Error Output Prefix".to_string(), e.clone()));
            }

            if let Some(b) = &d.backup {
                rows.push((String::new(), String::new()));
                rows.push(("S3 Backup".to_string(), String::new())); // group header
                let buffering = b.buffering.map(crate::aws::services::kinesis::firehose_buffering_label);
                for (label, value) in [
                    ("  Mode", &b.mode),
                    ("  Bucket", &b.bucket_arn), // jumpable
                    ("  Buffering", &buffering),
                    ("  Compression", &b.compression),
                    ("  Prefix", &b.prefix),
                    ("  Error Output Prefix", &b.error_prefix),
                ] {
                    if let Some(v) = value {
                        rows.push((label.to_string(), v.clone()));
                    }
                }
            }

            // Extended-S3 features (only shown when present).
            if d.format_conversion.is_some() || d.dynamic_partitioning || d.s3_backup.is_some() {
                rows.push((String::new(), String::new()));
                rows.push(("S3 Features".to_string(), String::new())); // group header
                if let Some(fc) = &d.format_conversion {
                    rows.push(("  Format Conversion".to_string(), format!("✓ {}", fc)));
                }
                if d.dynamic_partitioning {
                    rows.push(("  Dynamic Partitioning".to_string(), "✓ Enabled".to_string()));
                }
                if let Some(b) = &d.s3_backup {
                    rows.push(("  Source-Record Backup".to_string(), format!("✓ {}", b)));
                }
            }
            rows
        }
        FirehoseDetailSection::Processing => {
            if let Some(why) = st.dest.unread_reason() {
                return vec![("".to_string(), format!("Record processing {why}"))];
            }
            let procs = &st.dest.processors;
            if procs.is_empty() {
                return vec![(
                    "".to_string(),
                    "No record processing configured".to_string(),
                )];
            }
            let mut rows = Vec::new();
            for p in procs {
                rows.push((p.kind.clone(), String::new())); // group header
                if let Some(arn) = &p.lambda_arn {
                    rows.push(("  Lambda".to_string(), arn.clone())); // jumpable
                }
                for (k, v) in &p.params {
                    rows.push((format!("  {}", k), v.clone()));
                }
                rows.push((String::new(), String::new()));
            }
            rows
        }
        FirehoseDetailSection::Tags => match tags {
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

#[cfg(test)]
mod firehose_support_tests {
    use super::*;
    use aws_sdk_firehose::types as t;

    fn snowflake() -> FirehoseStream {
        FirehoseStream::from_sdk(
            &t::DeliveryStreamDescription::builder()
                .delivery_stream_name("orders")
                .delivery_stream_arn("arn:aws:firehose:us-east-1:1:deliverystream/orders")
                .delivery_stream_status(t::DeliveryStreamStatus::Active)
                .delivery_stream_type(t::DeliveryStreamType::DirectPut)
                .version_id("1")
                .destinations(
                    t::DestinationDescription::builder()
                        .destination_id("d-1")
                        .snowflake_destination_description(t::SnowflakeDestinationDescription::builder().build())
                        .build()
                        .unwrap(),
                )
                .has_more_destinations(false)
                .build()
                .unwrap(),
        )
    }

    #[test]
    fn unread_settings_never_render_as_off() {
        let today = "2027-01-01".parse().unwrap();
        let mut st = snowflake();
        st.dest = crate::aws::services::kinesis::FirehoseDestination {
            kind: "Unknown".into(),
            ..Default::default()
        };
        for section in [
            FirehoseDetailSection::Overview,
            FirehoseDetailSection::Destination,
            FirehoseDetailSection::Processing,
        ] {
            let rows = firehose_section_lines(&st, section, today, None);
            assert!(rows.iter().any(|(_, v)| v.contains("not read")), "{rows:?}");
            let off = |v: &str| v == "✗ Not enabled" || v.starts_with("No record processing");
            assert!(!rows.iter().any(|(k, v)| k != "  At Rest" && off(v)), "{rows:?}");
        }
        // A type that was read, with logging really off, still says so.
        let rows = firehose_section_lines(&snowflake(), FirehoseDetailSection::Overview, today, None);
        assert!(rows.contains(&("  CloudWatch".into(), "✗ Not enabled".into())), "{rows:?}");
    }

    #[test]
    fn a_snowflake_stream_counts_down_on_overview_and_destination() {
        let day = |s: &str| s.parse::<chrono::NaiveDate>().unwrap();
        for section in [FirehoseDetailSection::Overview, FirehoseDetailSection::Destination] {
            let support = |today: &str| {
                let rows = firehose_section_lines(&snowflake(), section, day(today), None);
                assert!(rows.iter().any(|(k, v)| k == "Migration" && v.starts_with("https://")), "{rows:?}");
                rows.into_iter().find(|(k, _)| k == "Support").unwrap().1
            };
            assert!(support("2027-12-05").contains("ends 2027-12-15 (in 10 days)"));
            assert!(support("2027-12-15").contains("ends today"));
            assert!(support("2027-12-16").contains("ended support for Snowflake destinations on 2027-12-15"));
            assert!(support("2027-12-16").starts_with('⚠'), "drawn in the warning colour");
        }
        let mut s3 = snowflake();
        s3.dest.kind = "Amazon S3".into();
        let rows = firehose_section_lines(&s3, FirehoseDetailSection::Overview, day("2027-12-05"), None);
        assert!(rows.iter().all(|(k, _)| k != "Support" && k != "Migration"), "{rows:?}");
    }
}
