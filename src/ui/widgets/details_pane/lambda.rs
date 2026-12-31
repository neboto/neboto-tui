use super::*;

// ── Lambda Layer (eager Overview + Used By, lazy Versions) ─────────────────

/// Used By row label for a consuming function — `lambda_row_jump_target`
/// keys on it, so the jump and the row change together.
pub const LAMBDA_LAYER_ROW_FUNCTION: &str = "  Function";

pub fn lambda_layer_section_lines(
    layer: &crate::aws::services::lambda::LambdaLayer,
    section: crate::aws::services::lambda::LambdaLayerDetailSection,
    versions: Option<&Lazy<Vec<crate::aws::services::lambda::LambdaLayerVersion>>>,
    sharing: Option<&Lazy<crate::aws::services::lambda::LayerSharing>>,
    functions: &[&LambdaFunction],
) -> Vec<(String, String)> {
    use crate::aws::services::lambda::LambdaLayerDetailSection as S;
    let kv = |k: &str, v: String| (k.to_string(), v);
    let blank = || (String::new(), String::new());
    let or_dash = |v: &str| if v.is_empty() { "—".to_string() } else { v.to_string() };
    let mut rows = vec![blank()];
    match section {
        S::Overview => {
            rows.push(kv("Layer Name", layer.name.clone()));
            rows.push(kv("ARN", layer.arn.clone()));
            rows.push(blank());
            rows.push(kv("Latest Version", layer.latest_version.to_string()));
            rows.push(kv("Version ARN", layer.latest_version_arn.clone()));
            rows.push(kv("Description", or_dash(&layer.description)));
            rows.push(kv("Created", or_dash(layer.created.split('.').next().unwrap_or(""))));
            rows.push(kv("Runtimes", or_dash(&layer.runtimes.join(", "))));
            rows.push(kv("Architectures", or_dash(&layer.architectures.join(", "))));
            rows.push(kv("License", or_dash(&layer.license)));
            let used = crate::aws::services::lambda::layer_usage(&layer.arn, functions);
            let n: usize = used.iter().map(|(_, f)| f.len()).sum();
            rows.push(blank());
            rows.push(kv("Used By", format!("{n} loaded function{}", if n == 1 { "" } else { "s" })));
        }
        S::Versions => match versions {
            None | Some(Lazy::Loading) => rows.push(kv("", "Loading…".to_string())),
            Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
            Some(Lazy::Loaded(vs)) if vs.is_empty() => rows.push(kv("", "No versions".to_string())),
            Some(Lazy::Loaded(vs)) => {
                let used = crate::aws::services::lambda::layer_usage(&layer.arn, functions);
                for (i, v) in vs.iter().enumerate() {
                    if i > 0 {
                        rows.push(blank());
                    }
                    rows.push((format!("Version {}", v.version), String::new()));
                    rows.push(kv("ARN", v.arn.clone()));
                    rows.push(kv("Created", or_dash(v.created.split('.').next().unwrap_or(""))));
                    if !v.description.is_empty() {
                        rows.push(kv("Description", v.description.clone()));
                    }
                    rows.push(kv("Runtimes", or_dash(&v.runtimes.join(", "))));
                    rows.push(kv("Architectures", or_dash(&v.architectures.join(", "))));
                    if !v.license.is_empty() {
                        rows.push(kv("License", v.license.clone()));
                    }
                    let n = used.iter().find(|(ver, _)| *ver == v.version).map_or(0, |(_, f)| f.len());
                    rows.push(kv("Used By", format!("{n} loaded function{}", if n == 1 { "" } else { "s" })));
                }
            }
        },
        S::UsedBy => {
            let used = crate::aws::services::lambda::layer_usage(&layer.arn, functions);
            if used.is_empty() {
                rows.push(kv("", "No loaded function uses this layer".to_string()));
            }
            for (i, (version, fns)) in used.iter().enumerate() {
                if i > 0 {
                    rows.push(blank());
                }
                let latest = if *version == layer.latest_version { " (latest)" } else { "" };
                rows.push((format!("Version {version}{latest}"), String::new()));
                for f in fns {
                    rows.push(kv(LAMBDA_LAYER_ROW_FUNCTION, f.function_name.clone()));
                }
            }
            rows.push(blank());
            // No AWS API lists a layer's consumers: this is the functions in
            // this load (region + account) whose layer list names it.
            rows.push(kv(
                "",
                "· functions in this region and account only — other accounts may use it too".to_string(),
            ));
        }
        S::Sharing => rows.extend(lambda_layer_sharing_lines(sharing)),
    }
    rows.push(blank());
    rows
}

/// Who may use each version. Sharing is granted per version, so versions
/// nobody was given are listed together instead of one empty group each. That
/// row comes first: after a group it would read as part of that version.
fn lambda_layer_sharing_lines(
    sharing: Option<&Lazy<crate::aws::services::lambda::LayerSharing>>,
) -> Vec<(String, String)> {
    let note = |v: String| (String::new(), v);
    let s = match sharing {
        None | Some(Lazy::Loading) => return vec![note("Loading…".to_string())],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(s)) => s,
    };
    let mut groups = Vec::new();
    let mut private = Vec::new();
    for v in &s.versions {
        let shown = match &v.policy {
            Ok(None) => {
                private.push(v.version.to_string());
                continue;
            }
            Ok(Some(doc)) => crate::aws::services::lambda::layer_grantees(doc)
                .into_iter()
                .map(|g| ("  Shared With".to_string(), g))
                .collect(),
            Err(e) => error_rows(e),
        };
        groups.push((format!("Version {}", v.version), String::new()));
        if shown.is_empty() {
            groups.push(("  Shared With".to_string(), "a policy neboto couldn't read".to_string()));
        }
        groups.extend(shown);
        groups.push(note(String::new()));
    }
    let mut rows = Vec::new();
    if s.versions.is_empty() {
        rows.push(note("No versions".to_string()));
    } else if private.len() == s.versions.len() && s.skipped == 0 {
        rows.push(note("Not shared — only this account can use it".to_string()));
    } else if !private.is_empty() {
        rows.push(("Not Shared".to_string(), format!("version{} {}", if private.len() == 1 { "" } else { "s" }, private.join(", "))));
    }
    if s.skipped > 0 {
        rows.push(note(format!("· {} older version{} not checked", s.skipped, if s.skipped == 1 { "" } else { "s" })));
    }
    if !rows.is_empty() && !groups.is_empty() {
        rows.push(note(String::new()));
    }
    rows.extend(groups);
    rows
}

// ── Lambda Capacity Provider (eager Overview, lazy Functions) ──────────────

/// Functions row label — `lambda_row_jump_target` keys on it.
pub const LAMBDA_CAPACITY_PROVIDER_ROW_FUNCTION: &str = "Function";

pub fn lambda_capacity_provider_section_lines(
    p: &crate::aws::services::lambda::LambdaCapacityProvider,
    section: crate::aws::services::lambda::LambdaCapacityProviderDetailSection,
    functions: Option<&Lazy<Vec<crate::aws::services::lambda::CapacityProviderFunctionVersion>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::lambda::LambdaCapacityProviderDetailSection as S;
    match section {
        S::Overview => capacity_provider_overview_rows(p, functions),
        S::Functions => capacity_provider_function_rows(functions),
    }
}

fn capacity_provider_overview_rows(
    p: &crate::aws::services::lambda::LambdaCapacityProvider,
    functions: Option<&Lazy<Vec<crate::aws::services::lambda::CapacityProviderFunctionVersion>>>,
) -> Vec<(String, String)> {
    let kv = |k: &str, v: String| (k.to_string(), v);
    let blank = || (String::new(), String::new());
    let or = |v: &str, none: &str| if v.is_empty() { none.to_string() } else { v.to_string() };
    let mut rows = vec![
        blank(),
        kv("Capacity Provider", p.name.clone()),
        kv("ARN", p.arn.clone()),
        kv("State", if p.status == "Failed" { format!("✗ {}", p.status) } else { p.status.clone() }),
        kv("Last Modified", or(p.last_modified.split('.').next().unwrap_or(""), "—")),
        blank(),
        kv("Runs", match functions {
            None | Some(Lazy::Loading) => "Loading…".to_string(),
            Some(Lazy::Error(e)) => format!("⚠ {e}"),
            Some(Lazy::Loaded(vs)) if vs.is_empty() => "No function versions".to_string(),
            Some(Lazy::Loaded(vs)) => {
                let mut names: Vec<&str> = vs.iter().map(|v| v.function.as_str()).collect();
                names.dedup();
                let s = |n: usize| if n == 1 { "" } else { "s" };
                format!(
                    "{} version{} of {} function{} (see Functions)",
                    vs.len(), s(vs.len()), names.len(), s(names.len())
                )
            }
        }),
        blank(),
        kv("Instances", String::new()),
        kv("Architectures", or(&p.architectures.join(", "), "—")),
    ];
    if p.allowed_instance_types.is_empty() && p.excluded_instance_types.is_empty() {
        rows.push(kv("Instance Types", "Any — Lambda chooses".to_string()));
    }
    if !p.allowed_instance_types.is_empty() {
        rows.push(kv("Allowed Types", p.allowed_instance_types.join(", ")));
    }
    if !p.excluded_instance_types.is_empty() {
        rows.push(kv("Excluded Types", p.excluded_instance_types.join(", ")));
    }
    rows.push(kv("KMS Key", or(&p.kms_key_arn, "AWS managed key")));
    rows.push(kv("Operator Role", or(&p.operator_role, "—")));

    rows.push(blank());
    rows.push(kv("Scaling", String::new()));
    rows.push(kv("Mode", or(&p.scaling_mode, "—")));
    rows.push(kv("Max vCPUs", p.max_vcpus.map_or("—".to_string(), |n| n.to_string())));
    for (metric, target) in &p.scaling_policies {
        rows.push(kv(metric, format!("target {target}%")));
    }

    // One row per id, so each one jumps. AWS allows 16 subnets.
    rows.push(blank());
    rows.push(kv("Network", String::new()));
    for id in &p.subnet_ids {
        rows.push(kv("Subnet", id.clone()));
    }
    for id in &p.security_group_ids {
        rows.push(kv("Security Group", id.clone()));
    }
    if p.subnet_ids.is_empty() && p.security_group_ids.is_empty() {
        rows.push(kv("", "No VPC configuration returned".to_string()));
    }

    rows.push(blank());
    rows.push(kv("System Logs", String::new()));
    rows.push(kv("Log Group", p.log_group.clone()));
    rows.push(kv("Log Level", or(&p.system_log_level, "—")));

    rows.push(blank());
    rows.push(kv("Tags on Instances", String::new()));
    rows.push(kv("Propagation", or(&p.propagate_tags_mode, "None")));
    const MAX_TAGS: usize = 8;
    for (k, v) in p.propagated_tags.iter().take(MAX_TAGS) {
        rows.push((format!("  {k}"), or(v, "—")));
    }
    if p.propagated_tags.len() > MAX_TAGS {
        rows.push(kv("", format!("· {} more", p.propagated_tags.len() - MAX_TAGS)));
    }
    rows.push(blank());
    rows
}

/// Each function once, with its versions under it: the API lists versions,
/// and several are often the same function.
fn capacity_provider_function_rows(
    functions: Option<&Lazy<Vec<crate::aws::services::lambda::CapacityProviderFunctionVersion>>>,
) -> Vec<(String, String)> {
    let note = |v: &str| (String::new(), v.to_string());
    let versions = match functions {
        None | Some(Lazy::Loading) => return vec![note("Loading…")],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(vs)) if vs.is_empty() => {
            return vec![
                note("No function versions"),
                note("· a function runs here once a version of it is published"),
            ]
        }
        Some(Lazy::Loaded(vs)) => vs,
    };
    let mut rows = Vec::new();
    let mut last: Option<&str> = None;
    for v in versions {
        if last != Some(v.function.as_str()) {
            rows.push(note(""));
            rows.push((LAMBDA_CAPACITY_PROVIDER_ROW_FUNCTION.to_string(), v.function.clone()));
            last = Some(&v.function);
        }
        let label = match v.version.as_str() {
            "" => "  Unqualified".to_string(),
            q if q.starts_with('$') => format!("  {q}"),
            n => format!("  Version {n}"),
        };
        let state = match v.state.as_str() {
            "Active" => "✓ Active".to_string(),
            "Failed" => "✗ Failed".to_string(),
            "ActiveNonInvocable" => "⚠ Active, but can't be invoked".to_string(),
            other => other.to_string(),
        };
        rows.push((label, state));
    }
    rows.push(note(""));
    rows
}

// ── Lambda Function Split Pane ────────────────────────────────────────────────

pub(super) fn render_lambda_function_split(
    app: &App,
    func: &LambdaFunction,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let extras = if LambdaDetailSection::from_index(app.detail_section_index()) == LambdaDetailSection::Code {
        "d download"
    } else {
        ""
    };
    let footer = detail_footer(app, focused, 6, extras);

    let mut block = theme::pane_block("Lambda Function", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_lambda_header_lines(func);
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
    render_lambda_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_lambda_header_lines(func: &LambdaFunction) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            func.function_name.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    if !func.description.is_empty() {
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                func.description.clone(),
                Style::default().fg(theme::text_dim()),
            ),
        ]));
    }

    lines.push(Line::raw(""));
    lines.push(header_kv("Runtime", &func.runtime));
    lines.push(header_kv(
        "Memory / Timeout",
        &format!("{} MB  ·  {} s", func.memory_size, func.timeout),
    ));
    lines.push(header_kv("Code Size", &func.formatted_code_size()));
    if let Some(last_mod) = func.last_modified.split('.').next() {
        lines.push(header_kv("Last Modified", last_mod));
    }

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_lambda_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(
        app,
        area,
        frame,
        &descriptor_tabs(app, &crate::aws::services::lambda::LAMBDA_SECTIONS),
    );
}

pub fn lambda_section_lines(
    func: &LambdaFunction,
    section: LambdaDetailSection,
    code_state: Option<&crate::lazy::Lazy<Box<crate::aws::services::lambda::LambdaCodeInfo>>>,
    esm_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::lambda::LambdaEsmInfo>>>,
    eb_rules_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::eventbridge::EbRule>>>,
    conc_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaConcurrency>>,
    access_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccess>>,
    account_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccountSettings>>,
    log_streams: Option<&crate::lazy::Lazy<Vec<crate::aws::services::cloudwatch::CwLogStream>>>,
    downloading: bool,
    optimizer: Option<&Lazy<Option<crate::aws::services::computeoptimizer::OptimizerRec>>>,
    enrollment: Option<&crate::aws::services::computeoptimizer::CoEnrollment>,
) -> Vec<(String, String)> {
    match section {
        LambdaDetailSection::Overview => lambda_config_lines(func, conc_state, access_state, account_state, log_streams),
        LambdaDetailSection::Code => lambda_code_lines(code_state, downloading),
        LambdaDetailSection::Triggers => lambda_triggers_lines(esm_state, eb_rules_state),
        LambdaDetailSection::Environment => lambda_env_lines(func),
        LambdaDetailSection::Tags => lambda_tags_lines(func, code_state),
        LambdaDetailSection::Optimizer => optimizer_lines(optimizer, enrollment),
        LambdaDetailSection::Access => lambda_access_lines(access_state),
    }
}

/// Triggers section: the function's event source mappings (poll-based — the
/// answer to "why isn't my queue draining") plus the EventBridge rules that
/// invoke it (push-based). Per-mapping / per-rule group with a jumpable ARN,
/// enabled state, and (for mappings) last processing result.
pub(super) fn lambda_triggers_lines(
    esm_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::lambda::LambdaEsmInfo>>>,
    eb_rules_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::eventbridge::EbRule>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match esm_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading event source mappings…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(esms)) if esms.is_empty() => {
            rows.push(("  No event source mappings".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            rows.push((
                "  Only poll-based triggers (SQS, Kinesis, DynamoDB Streams, Kafka, MQ)"
                    .to_string(),
                "".to_string(),
            ));
            rows.push((
                "  appear here. Other push invokers (API Gateway, S3, SNS) call the"
                    .to_string(),
                "".to_string(),
            ));
            rows.push((
                "  function directly and are configured on the source service."
                    .to_string(),
                "".to_string(),
            ));
        }
        Some(crate::lazy::Lazy::Loaded(esms)) => {
            for (i, esm) in esms.iter().enumerate() {
                if i > 0 {
                    rows.push(("".to_string(), "".to_string()));
                }
                rows.push((esm.source_label().to_string(), "".to_string()));

                if let Some(arn) = &esm.event_source_arn {
                    rows.push(("Source".to_string(), arn.clone()));
                }
                let state_val = if esm.is_enabled() {
                    format!("✓ {}", esm.state)
                } else if esm.state.eq_ignore_ascii_case("Disabled") {
                    format!("✗ {}", esm.state)
                } else {
                    // Creating / Enabling / Disabling / Updating / Deleting
                    format!("⚠ {}", esm.state)
                };
                rows.push(("Status".to_string(), state_val));
                if let Some(reason) = &esm.state_transition_reason {
                    // AWS uses "USER_INITIATED" / "User action" for normal
                    // transitions; anything else is worth reading.
                    if !reason.is_empty()
                        && !reason.eq_ignore_ascii_case("USER_INITIATED")
                        && !reason.eq_ignore_ascii_case("User action")
                    {
                        rows.push(("  Reason".to_string(), reason.clone()));
                    }
                }
                if let Some(result) = &esm.last_processing_result {
                    let val = if result == "OK" {
                        format!("✓ {}", result)
                    } else if result == "No records processed" {
                        result.clone()
                    } else {
                        format!("✗ {}", result)
                    };
                    rows.push(("Last Result".to_string(), val));
                }
                if let Some(modified) = &esm.last_modified {
                    rows.push(("Last Modified".to_string(), modified.clone()));
                }

                if let Some(batch) = esm.batch_size {
                    let mut batching = format!("{} records", batch);
                    if let Some(window) = esm.max_batching_window_secs {
                        if window > 0 {
                            batching.push_str(&format!(" · window {}s", window));
                        }
                    }
                    rows.push(("Batch".to_string(), batching));
                }
                if let Some(pos) = &esm.starting_position {
                    rows.push(("Starting Position".to_string(), pos.clone()));
                }
                if let Some(par) = esm.parallelization_factor {
                    if par > 1 {
                        rows.push(("Parallelization".to_string(), format!("{par} per shard")));
                    }
                }
                if let Some(conc) = esm.max_concurrency {
                    rows.push(("Max Concurrency".to_string(), conc.to_string()));
                }
                if let Some(retries) = esm.maximum_retry_attempts {
                    // -1 = retry until the record expires (the stream default).
                    let val = if retries < 0 {
                        "until record expires".to_string()
                    } else {
                        retries.to_string()
                    };
                    rows.push(("Max Retries".to_string(), val));
                }
                if let Some(age) = esm.maximum_record_age_secs {
                    if age > 0 {
                        rows.push(("Max Record Age".to_string(), format!("{age} s")));
                    }
                }
                if esm.bisect_batch_on_error == Some(true) {
                    rows.push(("Bisect On Error".to_string(), "✓ enabled".to_string()));
                }
                if esm.report_batch_item_failures {
                    rows.push((
                        "Partial Failures".to_string(),
                        "✓ ReportBatchItemFailures".to_string(),
                    ));
                }
                if let Some(dest) = &esm.on_failure_destination {
                    rows.push(("On-Failure Dest".to_string(), dest.clone()));
                }
                if !esm.topics.is_empty() {
                    rows.push(("Topics".to_string(), esm.topics.join(", ")));
                }
                if !esm.queues.is_empty() {
                    rows.push(("Queues".to_string(), esm.queues.join(", ")));
                }
                for pattern in &esm.filter_patterns {
                    rows.push(("Filter".to_string(), pattern.clone()));
                }
                rows.push(("UUID".to_string(), esm.uuid.clone()));
            }
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("EventBridge Rules".to_string(), "".to_string())); // group header

    match eb_rules_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading EventBridge rules…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(rules)) if rules.is_empty() => {
            rows.push(("  No rules target this function".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(rules)) => {
            for (i, rule) in rules.iter().enumerate() {
                if i > 0 {
                    rows.push(("".to_string(), "".to_string()));
                }
                rows.push((rule.name.clone(), "".to_string()));
                let state_val = if rule.state.eq_ignore_ascii_case("ENABLED") {
                    format!("✓ {}", rule.state)
                } else if rule.state.eq_ignore_ascii_case("DISABLED") {
                    format!("✗ {}", rule.state)
                } else {
                    format!("⚠ {}", rule.state)
                };
                rows.push(("Status".to_string(), state_val));
                rows.push(("Bus".to_string(), rule.bus_name.clone()));
                if let Some(sched) = &rule.schedule {
                    rows.push(("Schedule".to_string(), sched.clone()));
                } else if rule.event_pattern.is_some() {
                    rows.push(("Trigger".to_string(), "Event pattern".to_string()));
                }
                if !rule.description.is_empty() {
                    rows.push(("Description".to_string(), rule.description.clone()));
                }
                // Cross-service jump anchor back to the EventBridge rule.
                rows.push(("Rule ARN".to_string(), rule.arn.clone()));
            }
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn lambda_code_lines(
    code_state: Option<&crate::lazy::Lazy<Box<crate::aws::services::lambda::LambdaCodeInfo>>>,
    downloading: bool,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match code_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading code info…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(info)) => {
            if let Some(state) = &info.state {
                let mut v = state.clone();
                if let Some(reason) = &info.state_reason {
                    v.push_str(&format!(" — {}", reason));
                }
                rows.push(("State".to_string(), v));
            }
            if let Some(status) = &info.last_update_status {
                let mut v = status.clone();
                if let Some(reason) = &info.last_update_status_reason {
                    v.push_str(&format!(" — {}", reason));
                }
                rows.push(("Last Update".to_string(), v));
            }
            rows.push(("Package Type".to_string(), info.package_type.clone()));
            if let Some(repo) = &info.repository_type {
                rows.push(("Repository".to_string(), repo.clone()));
            }
            rows.push(("Runtime".to_string(), info.runtime.clone()));
            if !info.handler.is_empty() {
                rows.push(("Handler".to_string(), info.handler.clone()));
            }
            rows.push((
                "Code Size".to_string(),
                fmt_bytes(info.code_size),
            ));
            if let Some(sha) = &info.code_sha256 {
                rows.push(("SHA256".to_string(), sha.clone()));
            }

            rows.push(("".to_string(), "".to_string()));
            if info.is_zip() {
                if downloading {
                    rows.push(("  Downloading & extracting…".to_string(), "".to_string()));
                } else {
                    rows.push((
                        "  Press d to download: extract, open in $EDITOR, or keep the .zip".to_string(),
                        "".to_string(),
                    ));
                }
            } else {
                // Container-image function: no zip; show the image instead.
                if let Some(uri) = &info.image_uri {
                    rows.push(("Image URI".to_string(), uri.clone()));
                }
                rows.push((
                    "  Container-image function — no zip package to download".to_string(),
                    "".to_string(),
                ));
            }
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn lambda_config_lines(
    func: &LambdaFunction,
    conc_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaConcurrency>>,
    access_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccess>>,
    account_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccountSettings>>,
    log_streams: Option<&crate::lazy::Lazy<Vec<crate::aws::services::cloudwatch::CwLogStream>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Function Name".to_string(), func.function_name.clone()));
    rows.push(("ARN".to_string(), func.function_arn.clone()));
    // Always a row, even while loading: headless `get` and the exports wait
    // only on what reads "Loading…", so a silent fetch lost the warning.
    let mut url_row = |v: String| rows.push(("Function URL".to_string(), v));
    match access_state {
        None | Some(crate::lazy::Lazy::Loading) => url_row("Loading…".to_string()),
        Some(crate::lazy::Lazy::Error(e)) => url_row(format!("⚠ {e}")),
        Some(crate::lazy::Lazy::Loaded(a)) => {
            use crate::aws::services::lambda::UrlExposure as E;
            for u in &a.urls {
                let v = match a.url_exposure(u) {
                    E::Iam => "auth AWS_IAM",
                    E::Public => "⚠ public — auth NONE, anyone can invoke",
                    E::Conditional => "⚠ auth NONE — open under the policy's conditions",
                    E::NotGranted => "auth NONE, but no policy grants public access",
                    E::Unknown => "⚠ auth NONE — couldn't read whether its policy makes it public",
                };
                url_row(format!("{v}{}", qualifier_suffix(u)));
            }
            if a.url_failed {
                url_row("⚠ couldn't be read — see Access".to_string());
            } else if a.urls.is_empty() {
                url_row("None".to_string());
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));

    rows.push(("Runtime".to_string(), func.runtime.clone()));
    rows.push(("Handler".to_string(), func.handler.clone()));
    rows.push(("Memory".to_string(), format!("{} MB", func.memory_size)));
    rows.push(("Timeout".to_string(), format!("{} s", func.timeout)));
    rows.push(("Code Size".to_string(), func.formatted_code_size()));

    if !func.description.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Description".to_string(), func.description.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("IAM Role".to_string(), func.role.clone()));

    if !func.log_group.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Log Group".to_string(), func.log_group.clone()));
        // A failed fetch keeps to one row, with the real message: the
        // Overview isn't the place for a full error block about one fact.
        let last = match log_streams {
            None | Some(crate::lazy::Lazy::Loading) => "Loading…".to_string(),
            Some(crate::lazy::Lazy::Loaded(streams)) => crate::aws::services::cloudwatch::last_event_summary(
                streams,
                crate::aws::services::cloudwatch::now_epoch_ms(),
            ),
            Some(crate::lazy::Lazy::Error(e)) => format!("⚠ {e}"),
        };
        rows.push(("Last Event".to_string(), last));
        rows.push(("  ".to_string(), "press t to tail".to_string()));
    }

    if func.vpc_id.is_some() || !func.subnet_ids.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("VPC".to_string(), func.vpc_id.clone().unwrap_or_else(|| "-".to_string())));
        if !func.subnet_ids.is_empty() {
            rows.push(("Subnets".to_string(), func.subnet_ids.join(", ")));
        }
        if !func.security_group_ids.is_empty() {
            rows.push(("Security Groups".to_string(), func.security_group_ids.join(", ")));
        }
    } else {
        rows.push(("".to_string(), "".to_string()));
        let vpc = if func.capacity_provider.is_some() { "The capacity provider's" } else { "Not attached" };
        rows.push(("VPC".to_string(), vpc.to_string()));
    }

    if !func.layers.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Layers".to_string(), format!("{} attached", func.layers.len())));
        let own = crate::aws::services::lambda::arn_account(&func.function_arn);
        let mut external = 0;
        for (i, arn) in func.layers.iter().enumerate() {
            rows.push((format!("  Layer {}", i + 1), arn.clone()));
            let owner = crate::aws::services::lambda::split_layer_version_arn(arn).map(|(_, a, _)| a);
            if owner.is_some() && owner != own {
                external += 1;
            }
        }
        if external > 0 {
            // Shared from another account (AWS-managed, a vendor's): not in
            // this account's ListLayers, so those rows have no jump.
            rows.push((
                "".to_string(),
                format!(
                    "· {external} external layer{} (another account) — not on the Layers tab",
                    if external == 1 { "" } else { "s" }
                ),
            ));
        }
    }

    // Below the ungrouped rows: exports nest everything after a group header
    // under it, and `IAM Role` or `VPC` must not move for these functions.
    if let Some(cp) = &func.capacity_provider {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Managed Instances ($LATEST)".to_string(), "".to_string()));
        rows.push(("Capacity Provider".to_string(), cp.arn.clone()));
        rows.push((
            "Max Concurrency".to_string(),
            cp.max_concurrency
                .map_or("Lambda's default".to_string(), |n| format!("{n} per execution environment")),
        ));
        if let Some(gib) = cp.memory_gib_per_vcpu {
            rows.push(("Memory per vCPU".to_string(), format!("{gib} GiB")));
        }
        // ListFunctions describes $LATEST; an older published version may
        // still be on another provider, or on none.
        rows.push((
            "".to_string(),
            "· only published versions run on the instances — the provider's Functions lists them".to_string(),
        ));
    }

    rows.extend(lambda_concurrency_lines(func, conc_state, account_state));

    rows.push(("".to_string(), "".to_string()));
    rows
}

/// The Config section's Concurrency + Async Invocation groups. Split out
/// because it is the one lazy part of an otherwise eager section.
pub(super) fn lambda_concurrency_lines(
    func: &LambdaFunction,
    conc_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaConcurrency>>,
    account_state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccountSettings>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    rows.push(("Concurrency".to_string(), "".to_string()));

    let conc = match conc_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), "".to_string()));
            None
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            None
        }
        Some(crate::lazy::Lazy::Loaded(c)) => Some(c),
    };

    if let Some(c) = conc {
        match c.reserved {
            // Reserved 0 is a deliberate kill switch, not "unset" — it caps the
            // function at zero concurrent executions and throttles everything.
            Some(0) => rows.push((
                "  Reserved".to_string(),
                "⚠ 0 — every invocation is throttled".to_string(),
            )),
            Some(n) => rows.push((
                "  Reserved".to_string(),
                format!("{n} (carved out of the account pool)"),
            )),
            None => rows.push((
                "  Reserved".to_string(),
                "Not set — shares the account pool".to_string(),
            )),
        }

        if c.provisioned.is_empty() {
            rows.push(("  Provisioned".to_string(), "None".to_string()));
        } else {
            rows.push((
                "  Provisioned".to_string(),
                format!("{} allocation(s)", c.provisioned.len()),
            ));
            for p in &c.provisioned {
                let allocated = p
                    .allocated
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string());
                let requested = p
                    .requested
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string());
                let mark = if p.status.eq_ignore_ascii_case("READY") {
                    "✓"
                } else if p.status.eq_ignore_ascii_case("FAILED") {
                    "✗"
                } else {
                    "⚠"
                };
                rows.push((
                    format!("    {}", p.qualifier),
                    format!(
                        "{mark} {} · {allocated}/{requested} allocated",
                        p.status
                    ),
                ));
                if let Some(reason) = &p.status_reason {
                    rows.push((format!("      ⚠ {reason}"), String::new()));
                }
            }
        }
    }

    rows.extend(lambda_account_lines(account_state));

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Async Invocation".to_string(), "".to_string()));

    // Eager — the DLQ arrives on ListFunctions. Rendered before the lazy rows so
    // it is readable even while the fetch is in flight.
    if let Some(dlq) = &func.dead_letter_arn {
        rows.push(("  Dead Letter Queue".to_string(), dlq.clone()));
    }

    if let Some(c) = conc {
        if let Some(dest) = &c.on_failure {
            rows.push(("  On Failure".to_string(), dest.clone()));
        }
        if let Some(dest) = &c.on_success {
            rows.push(("  On Success".to_string(), dest.clone()));
        }

        // Lambda applies these whether or not an EventInvokeConfig exists; say
        // which are real settings and which are the service defaults.
        let (retries, age, suffix) = if c.has_event_invoke_config {
            (
                c.max_retry_attempts.unwrap_or(2),
                c.max_event_age_secs.unwrap_or(21_600),
                "",
            )
        } else {
            (2, 21_600, " (default)")
        };
        rows.push((
            "  Retry Attempts".to_string(),
            format!("{retries}{suffix}"),
        ));
        rows.push((
            "  Max Event Age".to_string(),
            format!("{}{suffix}", fmt_secs(age as i64)),
        ));

        if func.dead_letter_arn.is_none() && c.on_failure.is_none() {
            rows.push((
                "  · no DLQ or on-failure destination — events are dropped after the last retry"
                    .to_string(),
                String::new(),
            ));
        }

        for w in &c.warnings {
            rows.push((format!("  ⚠ {w}"), String::new()));
        }
    }

    rows
}

/// The account's limits this function shares with every other one in the
/// Region. A failure keeps to one row: it's context, not the function's own.
fn lambda_account_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccountSettings>>,
) -> Vec<(String, String)> {
    let a = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![("  Account Pool".to_string(), "Loading…".to_string())];
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            return vec![("  Account Pool".to_string(), format!("⚠ {e}"))];
        }
        Some(crate::lazy::Lazy::Loaded(a)) => a,
    };
    let mut rows = Vec::new();
    if let Some(total) = a.concurrency {
        let v = match a.unreserved {
            Some(u) => format!("{u} unreserved of {total}"),
            None => total.to_string(),
        };
        rows.push(("  Account Pool".to_string(), v));
    }
    if let (Some(used), Some(limit)) = (a.code_used, a.code_limit.filter(|l| *l > 0)) {
        let pct = used as f64 * 100.0 / limit as f64;
        rows.push((String::new(), String::new()));
        // Full storage blocks every deployment in the Region.
        rows.push((
            "Account Code Storage".to_string(),
            format!(
                "{}{} of {} used ({pct:.0}%)",
                if pct >= 90.0 { "⚠ " } else { "" },
                fmt_bytes(used),
                fmt_bytes(limit)
            ),
        ));
    }
    rows
}

pub(super) fn lambda_env_lines(func: &LambdaFunction) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    if func.env_vars.is_empty() {
        rows.push(("  No environment variables".to_string(), "".to_string()));
    } else {
        let mut sorted: Vec<(&String, &String)> = func.env_vars.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        for (key, value) in sorted {
            let display_value = if value.len() > 80 {
                format!("{}…", &value[..80])
            } else {
                value.clone()
            };
            rows.push((format!("  {}", key), display_value));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

/// Tags come from the lazy `GetFunction` code info — `ListFunctions`
/// returns none, so `func.tags` is only populated by mocks/tests. The
/// section has the code-load on-enter hook, so viewing it fetches.
pub(super) fn lambda_tags_lines(
    func: &LambdaFunction,
    code_state: Option<&crate::lazy::Lazy<Box<crate::aws::services::lambda::LambdaCodeInfo>>>,
) -> Vec<(String, String)> {
    if !func.tags.is_empty() {
        return map_tags_lines(&func.tags);
    }
    match code_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            vec![
                ("".to_string(), "".to_string()),
                ("  Loading tags…".to_string(), "".to_string()),
            ]
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            let mut rows = vec![("".to_string(), "".to_string())];
            rows.extend(error_rows(e));
            rows
        }
        Some(crate::lazy::Lazy::Loaded(info)) => map_tags_lines(&info.tags),
    }
}

fn qualifier_suffix(u: &crate::aws::services::lambda::LambdaFunctionUrl) -> String {
    u.qualifier.as_ref().map(|q| format!(" (alias {q})")).unwrap_or_default()
}

/// One policy document, pretty-printed, flagged when it's open to anyone.
fn lambda_policy_rows(doc: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if crate::aws::services::lambda::policy_allows_anyone(doc) {
        rows.push((
            "  ⚠ a statement allows any principal with no condition".to_string(),
            "".to_string(),
        ));
    }
    rows.push(("".to_string(), "".to_string()));
    let pretty = crate::aws::services::iam::pretty_policy_document(doc);
    rows.extend(pretty.lines().map(|line| (format!("  {line}"), "".to_string())));
    rows
}

/// Access section: function URLs and who they let in, the resource-based
/// policies (the function's and each alias's), and the runtime-update / recursion / code-signing settings.
pub(super) fn lambda_access_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::lambda::LambdaAccess>>,
) -> Vec<(String, String)> {
    use crate::aws::services::lambda::UrlExposure as E;
    let mut rows = vec![("".to_string(), "".to_string())];
    let a = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading…".to_string(), "".to_string()));
            return rows;
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(crate::lazy::Lazy::Loaded(a)) => a,
    };

    rows.push(("Function URL".to_string(), "".to_string()));
    if a.urls.is_empty() {
        let v = if a.url_failed { "unknown — see ⚠ below" } else { "None" };
        rows.push(("  URL".to_string(), v.to_string()));
    }
    for u in &a.urls {
        rows.push(("  URL".to_string(), format!("{}{}", u.url, qualifier_suffix(u))));
        rows.push((
            "  Auth".to_string(),
            match a.url_exposure(u) {
                E::Iam => format!("✓ {}", u.auth_type),
                E::Public => "⚠ NONE — public, anyone on the internet can invoke".to_string(),
                E::Conditional => "⚠ NONE — open under conditions in the policy below".to_string(),
                E::NotGranted => "NONE — but no policy grants public access, so callers get a 403".to_string(),
                E::Unknown => "⚠ NONE — public if its policy allows it, which couldn't be read (see ⚠ below)".to_string(),
            },
        ));
        if let Some(m) = &u.invoke_mode {
            rows.push(("  Invoke Mode".to_string(), m.clone()));
        }
        for (l, v) in &u.cors {
            rows.push((format!("  CORS {l}"), v.clone()));
        }
        rows.push(("".to_string(), "".to_string()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Resource Policy".to_string(), "".to_string()));
    match &a.policy {
        _ if a.no_policy_anywhere() => rows.push((
            "".to_string(),
            "No resource-based policy on the function or its aliases — only its own account can invoke it".to_string(),
        )),
        None if a.policy_failed => rows.push((
            "".to_string(),
            "Unknown — the policy couldn't be read (see ⚠ below)".to_string(),
        )),
        None => rows.push(("".to_string(), "None on the function itself".to_string())),
        Some(doc) => rows.extend(lambda_policy_rows(doc)),
    }
    // An alias's policy is its own: a grant on `live` isn't on the function.
    for (alias, doc) in &a.alias_policies {
        rows.push(("".to_string(), "".to_string()));
        rows.push((format!("Resource Policy — alias {alias}"), "".to_string()));
        rows.extend(lambda_policy_rows(doc));
    }
    if a.aliases_failed {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("".to_string(), "Aliases unknown — one may have its own policy (see ⚠ below)".to_string()));
    } else if !a.aliases_unread.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Policy Not Read".to_string(), format!("alias {}", a.aliases_unread.join(", "))));
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Safeguards".to_string(), "".to_string()));
    rows.push((
        "  Runtime Updates".to_string(),
        a.runtime_update.clone().unwrap_or_else(|| "—".to_string()),
    ));
    if let Some(v) = &a.runtime_version_arn {
        rows.push(("  Runtime Version".to_string(), v.clone()));
    }
    rows.push((
        "  Recursive Loops".to_string(),
        match a.recursive_loop.as_deref() {
            Some("Allow") => "⚠ Allow — a loop is not stopped".to_string(),
            Some(o) => format!("✓ {o}"),
            None => "—".to_string(),
        },
    ));
    match &a.code_signing_arn {
        None => rows.push((
            "  Code Signing".to_string(),
            if a.code_signing_failed { "unknown — see ⚠ below" } else { "None" }.to_string(),
        )),
        Some(arn) => {
            rows.push(("  Code Signing".to_string(), arn.clone()));
            if let Some(p) = &a.code_signing_policy {
                rows.push(("  Untrusted Code".to_string(), p.clone()));
            }
            for p in &a.code_signing_publishers {
                rows.push(("  Signing Profile".to_string(), p.clone()));
            }
        }
    }

    for w in &a.warnings {
        rows.push(("".to_string(), "".to_string()));
        rows.push((format!("  ⚠ {w}"), "".to_string()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use crate::aws::services::lambda::{LambdaAccess, LambdaFunctionUrl};
    use crate::lazy::Lazy;

    fn text(rows: &[(String, String)]) -> String {
        rows.iter().map(|(k, v)| format!("{k}{v}\n")).collect()
    }

    #[test]
    fn the_access_tab_covers_loading_error_and_loaded() {
        assert!(text(&lambda_access_lines(None)).contains("Loading…"));
        assert!(text(&lambda_access_lines(Some(&Lazy::Loading))).contains("Loading…"));
        let e = Lazy::Error("denied".to_string());
        assert!(text(&lambda_access_lines(Some(&e))).contains("denied"));
        let l = Lazy::Loaded(LambdaAccess::default());
        let t = text(&lambda_access_lines(Some(&l)));
        assert!(t.contains("No resource-based policy") && t.contains("None"));
    }

    #[test]
    fn a_failed_call_reads_as_unknown_never_as_none() {
        let a = LambdaAccess {
            url_failed: true,
            policy_failed: true,
            code_signing_failed: true,
            ..Default::default()
        };
        let t = text(&lambda_access_lines(Some(&Lazy::Loaded(a))));
        assert!(!t.contains("No resource-based policy"), "{t}");
        assert!(t.contains("policy couldn't be read"));
        assert_eq!(t.matches("unknown — see ⚠ below").count(), 2, "{t}");
    }

    #[test]
    fn an_alias_policy_is_shown_and_never_reads_as_no_policy() {
        let a = LambdaAccess {
            alias_policies: vec![(
                "live".into(),
                r#"{"Statement":[{"Effect":"Allow","Principal":{"Service":"events.amazonaws.com"}}]}"#.into(),
            )],
            ..Default::default()
        };
        let t = text(&lambda_access_lines(Some(&Lazy::Loaded(a))));
        assert!(t.contains("Resource Policy — alias live") && t.contains("events.amazonaws.com"), "{t}");
        assert!(t.contains("None on the function itself"), "{t}");
        assert!(!t.contains("only its own account"), "{t}");
        // Aliases that weren't read leave the question open too.
        for a in [
            LambdaAccess { aliases_failed: true, ..Default::default() },
            LambdaAccess { aliases_unread: vec!["beta".into()], ..Default::default() },
        ] {
            let t = text(&lambda_access_lines(Some(&Lazy::Loaded(a))));
            assert!(!t.contains("only its own account"), "{t}");
        }
    }

    #[test]
    fn a_none_auth_url_without_a_public_grant_is_not_called_public() {
        let a = LambdaAccess {
            urls: vec![LambdaFunctionUrl { url: "https://x/".into(), auth_type: "NONE".into(), ..Default::default() }],
            ..Default::default()
        };
        let t = text(&lambda_access_lines(Some(&Lazy::Loaded(a))));
        assert!(t.contains("callers get a 403") && !t.contains("anyone on the internet"), "{t}");
    }

    #[test]
    fn the_overview_always_has_a_function_url_row() {
        let func = LambdaFunction::from_sdk(
            &aws_sdk_lambda::types::FunctionConfiguration::builder().function_name("f").build(),
        );
        let row = |s: Option<&Lazy<LambdaAccess>>| {
            let rows = lambda_config_lines(&func, None, s, None, None);
            rows.into_iter().find(|(k, _)| k == "Function URL").expect("a row").1
        };
        // What headless and the exports wait on.
        assert_eq!(row(None), "Loading…");
        assert_eq!(row(Some(&Lazy::Loaded(LambdaAccess::default()))), "None");
        let failed = LambdaAccess { url_failed: true, ..Default::default() };
        assert!(row(Some(&Lazy::Loaded(failed))).contains("couldn't be read"));
    }

    #[test]
    fn layer_sharing_groups_private_versions_and_owns_up_to_gaps() {
        use crate::aws::services::lambda::{LayerSharing, LayerVersionSharing};
        let v = |version, policy| LayerVersionSharing { version, policy };
        let org = r#"{"Statement":[{"Effect":"Allow","Principal":"*","Condition":{"StringEquals":{"aws:PrincipalOrgID":"o-abc"}}}]}"#;
        let t = |s: LayerSharing| text(&lambda_layer_sharing_lines(Some(&Lazy::Loaded(s))));
        let mixed = t(LayerSharing {
            versions: vec![v(3, Ok(Some(org.into()))), v(2, Ok(None)), v(1, Err("denied".into()))],
            skipped: 4,
        });
        assert!(mixed.contains("organization o-abc") && mixed.contains("version 2"), "{mixed}");
        assert!(mixed.contains("denied") && mixed.contains("4 older versions not checked"), "{mixed}");
        let private = t(LayerSharing { versions: vec![v(1, Ok(None))], skipped: 0 });
        assert!(private.contains("only this account can use it"));
        let gap = t(LayerSharing { versions: vec![v(9, Ok(None))], skipped: 1 });
        assert!(!gap.contains("only this account"), "{gap}");
    }

    #[test]
    fn unshared_layer_versions_are_not_listed_inside_a_shared_one() {
        use crate::aws::services::lambda::{LayerSharing, LayerVersionSharing};
        let v = |version, policy| LayerVersionSharing { version, policy };
        let doc = r#"{"Statement":[{"Effect":"Allow","Principal":{"AWS":"arn:aws:iam::111122223333:root"}}]}"#;
        let rows = lambda_layer_sharing_lines(Some(&Lazy::Loaded(LayerSharing {
            versions: vec![v(2, Ok(Some(doc.into()))), v(1, Ok(None))],
            skipped: 3,
        })));
        let json = crate::export::lines_to_json(&rows);
        assert_eq!(json["Not Shared"], "version 1", "{json}");
        assert_eq!(json["note"], "· 3 older versions not checked", "{json}");
        assert_eq!(json["Version 2"], serde_json::json!({"Shared With": "account 111122223333"}), "{json}");
    }

    #[test]
    fn account_limits_show_the_pool_and_flag_full_storage() {
        use crate::aws::services::lambda::LambdaAccountSettings;
        let a = LambdaAccountSettings {
            concurrency: Some(1000),
            unreserved: Some(950),
            code_limit: Some(100),
            code_used: Some(95),
        };
        let t = text(&lambda_account_lines(Some(&Lazy::Loaded(a))));
        assert!(t.contains("950 unreserved of 1000") && t.contains("⚠") && t.contains("(95%)"), "{t}");
        assert!(text(&lambda_account_lines(Some(&Lazy::Error("denied".into())))).contains("⚠ denied"));
    }

    #[test]
    fn a_public_function_url_is_flagged_and_a_policy_is_pretty_printed() {
        let a = LambdaAccess {
            urls: vec![LambdaFunctionUrl {
                url: "https://abc.lambda-url.us-east-1.on.aws/".into(),
                auth_type: "NONE".into(),
                cors: vec![("Origins".into(), "*".into())],
                ..Default::default()
            }],
            policy: Some(r#"{"Statement":[{"Effect":"Allow","Principal":"*","Action":"lambda:InvokeFunctionUrl"}]}"#.into()),
            recursive_loop: Some("Allow".into()),
            ..Default::default()
        };
        let l = Lazy::Loaded(a);
        let t = text(&lambda_access_lines(Some(&l)));
        assert!(t.contains("⚠ NONE"));
        assert!(t.contains("CORS Origins"));
        assert!(t.contains("any principal with no condition"));
        assert!(t.contains("\"Effect\": \"Allow\""));
        assert!(t.contains("⚠ Allow"));
    }
}
