use super::*;

// ── ECS split panes ────────────────────────────────────────────────────────

/// Shared scaffold for the ECS split detail panes: fixed header | rule |
/// section tab bar | rule | scrollable body.
pub(super) fn render_ecs_split(
    app: &App,
    title: &str,
    footer: &str,
    header_lines: Vec<Line<'static>>,
    tabs: &[(char, &str, bool)],
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;

    let mut block = theme::pane_block(title, focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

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
    render_ecs_section_tabs(app, chunks[2], tabs, frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_ecs_section_tabs(app: &App, area: Rect, tabs: &[(char, &str, bool)], frame: &mut Frame) {
    render_section_tab_bar(app, area, frame, tabs);
}

pub(super) fn header_name_line(name: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(
            name.to_string(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ])
}

// ── ECS Cluster split pane ──────────────────────────────────────────────────

pub(super) fn render_ecs_cluster_split(app: &App, cluster: &EcsCluster, area: Rect, frame: &mut Frame) {
    let header = build_ecs_cluster_header_lines(cluster);
    let tabs = descriptor_tabs(app, &crate::aws::services::ecs::ECS_CLUSTER_SECTIONS);
    render_ecs_split(
        app,
        "ECS Cluster",
        &detail_footer(
            app,
            app.details_focused,
            crate::aws::services::ecs::ECS_CLUSTER_SECTIONS.len(),
            "",
        ),
        header,
        &tabs,
        area,
        frame,
    );
}

pub(super) fn build_ecs_cluster_header_lines(cluster: &EcsCluster) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), header_name_line(&cluster.cluster_name)];
    lines.push(Line::raw(""));
    lines.push(header_kv("Status", &cluster.status));
    lines.push(header_kv(
        "Tasks",
        &format!("{} running / {} pending", cluster.running_tasks, cluster.pending_tasks),
    ));
    lines.push(header_kv(
        "Services",
        &format!("{} active", cluster.active_services),
    ));
    lines.push(Line::raw(""));
    lines
}

pub fn ecs_cluster_section_lines(
    cluster: &EcsCluster,
    section: EcsClusterDetailSection,
    providers: Option<&crate::lazy::Lazy<Vec<crate::aws::services::ecs::EcsCapacityProviderInfo>>>,
    instances: Option<&crate::lazy::Lazy<crate::aws::services::ecs::EcsContainerInstances>>,
) -> Vec<(String, String)> {
    match section {
        EcsClusterDetailSection::Overview => {
            let mut rows = vec![("".into(), "".into())];
            rows.push(("Cluster Name".into(), cluster.cluster_name.clone()));
            rows.push(("Status".into(), cluster.status.clone()));
            rows.push(("Running Tasks".into(), cluster.running_tasks.to_string()));
            rows.push(("Pending Tasks".into(), cluster.pending_tasks.to_string()));
            rows.push(("Active Services".into(), cluster.active_services.to_string()));
            rows.push((
                "Container Instances".into(),
                cluster.container_instances.to_string(),
            ));
            rows.push(("ARN".into(), cluster.cluster_arn.clone()));

            if !cluster.capacity_providers.is_empty() || !cluster.default_strategy.is_empty() {
                rows.push(("".into(), "".into()));
                rows.push(("Capacity Providers".into(), "".into()));
                if cluster.capacity_providers.is_empty() {
                    rows.push(("  none".into(), "".into()));
                } else {
                    rows.push(("  Providers".into(), cluster.capacity_providers.join(", ")));
                }
                for s in &cluster.default_strategy {
                    rows.push((format!("  default: {}", s), "".into()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsClusterDetailSection::Settings => {
            let mut rows = vec![("".into(), "".into())];
            rows.push((
                "Container Insights".into(),
                cluster
                    .container_insights
                    .clone()
                    .unwrap_or_else(|| "—".into()),
            ));
            let extra: Vec<&(String, String)> = cluster
                .settings
                .iter()
                .filter(|(k, _)| k != "containerInsights")
                .collect();
            for (k, v) in extra {
                rows.push((k.clone(), v.clone()));
            }

            if !cluster.statistics.is_empty() {
                rows.push(("".into(), "".into()));
                rows.push(("Statistics".into(), "".into()));
                for (k, v) in &cluster.statistics {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsClusterDetailSection::Tags => map_tags_lines(&cluster.tags),
        EcsClusterDetailSection::CapacityProviders => ecs_capacity_provider_lines(cluster, providers),
        EcsClusterDetailSection::Instances => ecs_container_instance_lines(cluster, instances),
    }
}

/// The cluster's default strategy, then each provider: the Fargate pair as a
/// note (AWS-managed, no ASG), the rest from `DescribeCapacityProviders` —
/// the backing ASG (jumpable), managed scaling, termination protection and
/// draining.
fn ecs_capacity_provider_lines(
    cluster: &EcsCluster,
    providers: Option<&crate::lazy::Lazy<Vec<crate::aws::services::ecs::EcsCapacityProviderInfo>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::ecs::is_fargate_provider;
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    if cluster.capacity_providers.is_empty() {
        rows.push((
            String::new(),
            "No capacity providers — tasks use the launch type each service or run-task names".to_string(),
        ));
        rows.push((String::new(), String::new()));
        return rows;
    }

    rows.push(("Default Strategy".to_string(), String::new()));
    if cluster.default_strategy.is_empty() {
        rows.push(("  (none — launch type applies)".to_string(), String::new()));
    }
    for s in &cluster.default_strategy {
        rows.push((format!("  {s}"), String::new()));
    }
    rows.push((String::new(), String::new()));

    for name in cluster.capacity_providers.iter().filter(|n| is_fargate_provider(n)) {
        rows.push((name.clone(), String::new()));
        rows.push((
            String::new(),
            if name == "FARGATE_SPOT" {
                "AWS-managed Fargate Spot capacity — no Auto Scaling group; tasks can be interrupted"
            } else {
                "AWS-managed Fargate capacity — no Auto Scaling group"
            }
            .to_string(),
        ));
        rows.push((String::new(), String::new()));
    }

    if cluster.capacity_providers.iter().all(|n| is_fargate_provider(n)) {
        return rows;
    }
    let list = match providers {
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
    for cp in list {
        rows.push((cp.name.clone(), String::new()));
        rows.push(("  Status".to_string(), cp.status.clone()));
        if let Some(k) = &cp.kind {
            rows.push(("  Type".to_string(), k.clone()));
        }
        if let Some(u) = &cp.update_status {
            let value = match &cp.update_reason {
                Some(r) if u.ends_with("FAILED") => format!("✗ {u} — {r}"),
                Some(r) => format!("{u} — {r}"),
                None => u.clone(),
            };
            rows.push(("  Last Update".to_string(), value));
        }
        if let Some(asg) = &cp.asg_arn {
            // autoscaling ARN → Enter jumps to the ASG.
            rows.push(("  Auto Scaling Group".to_string(), asg.clone()));
        }
        if let Some(m) = &cp.managed_scaling {
            let mut v = m.status.clone();
            if m.status == "ENABLED" {
                if let Some(t) = m.target_capacity {
                    v.push_str(&format!(" · target {t}%"));
                }
                if let (Some(lo), Some(hi)) = (m.min_step, m.max_step) {
                    v.push_str(&format!(" · step {lo}–{hi}"));
                }
                if let Some(w) = m.warmup_secs {
                    v.push_str(&format!(" · warm-up {w}s"));
                }
            }
            rows.push(("  Managed Scaling".to_string(), v));
        }
        if let Some(t) = &cp.termination_protection {
            rows.push(("  Termination Protection".to_string(), t.clone()));
        }
        if let Some(d) = &cp.draining {
            rows.push(("  Managed Draining".to_string(), d.clone()));
        }
        if let Some(r) = &cp.infrastructure_role {
            rows.push(("  Infrastructure Role".to_string(), r.clone()));
        }
        rows.push((String::new(), String::new()));
    }
    let missing: Vec<&String> = cluster
        .capacity_providers
        .iter()
        .filter(|n| !is_fargate_provider(n) && !list.iter().any(|cp| &cp.name == *n))
        .collect();
    for n in missing {
        rows.push((n.clone(), String::new()));
        rows.push((String::new(), "⚠ not returned by DescribeCapacityProviders (deleted?)".to_string()));
        rows.push((String::new(), String::new()));
    }
    rows
}

/// `1024 of 2048 units free (50%)`, or `—` when ECS reported neither number.
fn free_of(remaining: Option<i64>, registered: Option<i64>, unit: &str) -> String {
    match (remaining, registered) {
        (Some(r), Some(t)) if t > 0 => {
            format!("{r} of {t} {unit} free ({}%)", r * 100 / t)
        }
        (Some(r), Some(t)) => format!("{r} of {t} {unit} free"),
        (Some(r), None) => format!("{r} {unit} free"),
        _ => "—".to_string(),
    }
}

/// The cluster's EC2 container instances: what you check when tasks won't
/// place — agent connectivity, draining, and CPU / memory left to schedule.
/// A Fargate-only cluster registers none, so it gets a note instead.
fn ecs_container_instance_lines(
    cluster: &EcsCluster,
    instances: Option<&crate::lazy::Lazy<crate::aws::services::ecs::EcsContainerInstances>>,
) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    if cluster.container_instances == 0 && instances.is_none() {
        rows.push((
            String::new(),
            "No container instances — this cluster runs Fargate (or has no EC2 capacity registered). \
             Container instances exist only for EC2-backed capacity."
                .to_string(),
        ));
        rows.push((String::new(), String::new()));
        return rows;
    }
    let found = match instances {
        None | Some(Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(Lazy::Loaded(found)) => found,
    };
    if found.items.is_empty() {
        rows.push((String::new(), "No container instances registered".to_string()));
        rows.push((String::new(), String::new()));
        return rows;
    }
    let down = found.items.iter().filter(|i| !i.agent_connected).count();
    let draining = found.items.iter().filter(|i| i.status == "DRAINING").count();
    rows.push(("Instances".to_string(), found.items.len().to_string()));
    if down > 0 {
        rows.push(("  Agent disconnected".to_string(), format!("✗ {down}")));
    }
    if draining > 0 {
        rows.push(("  Draining".to_string(), draining.to_string()));
    }
    rows.push((String::new(), String::new()));
    for i in &found.items {
        rows.push((i.short_id(), String::new()));
        if let Some(id) = &i.ec2_instance_id {
            // An i-… id, so Enter jumps to the EC2 instance.
            rows.push(("  EC2 Instance".to_string(), id.clone()));
        }
        let status = match &i.status_reason {
            Some(r) => format!("{} — {r}", i.status),
            None => i.status.clone(),
        };
        rows.push(("  Status".to_string(), status));
        rows.push((
            "  Agent".to_string(),
            if i.agent_connected { "✓ connected" } else { "✗ disconnected" }.to_string(),
        ));
        rows.push(("  CPU".to_string(), free_of(i.cpu_remaining, i.cpu_registered, "units")));
        rows.push(("  Memory".to_string(), free_of(i.memory_remaining, i.memory_registered, "MiB")));
        rows.push((
            "  Tasks".to_string(),
            format!("{} running · {} pending", i.running_tasks, i.pending_tasks),
        ));
        if let Some(v) = &i.agent_version {
            let upd = match i.agent_update_status.as_deref() {
                Some("FAILED") => " · ✗ agent update FAILED".to_string(),
                Some(s) => format!(" · update {s}"),
                None => String::new(),
            };
            rows.push(("  Agent Version".to_string(), format!("{v}{upd}")));
        }
        if let Some(v) = &i.docker_version {
            rows.push(("  Docker".to_string(), v.clone()));
        }
        if let Some(h) = &i.health {
            rows.push(("  Health".to_string(), h.clone()));
        }
        if let Some(cp) = &i.capacity_provider {
            rows.push(("  Capacity Provider".to_string(), cp.clone()));
        }
        if let Some(t) = i.registered_secs {
            rows.push((
                "  Registered".to_string(),
                crate::aws::services::cloudwatch::fmt_epoch_secs(t),
            ));
        }
        rows.push((String::new(), String::new()));
    }
    if found.truncated {
        rows.push((
            String::new(),
            format!(
                "· first {} instances only — the cluster has more",
                crate::aws::services::ecs::MAX_CONTAINER_INSTANCES
            ),
        ));
    }
    rows
}

/// Deployment history, newest first: status, when, which task definition,
/// and why a rollout was rolled back or stopped.
fn ecs_service_history_lines(
    history: Option<&crate::lazy::Lazy<Vec<crate::aws::services::ecs::EcsServiceDeployment>>>,
) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    let list = match history {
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
        rows.push((String::new(), "No service deployments recorded for this service".to_string()));
        rows.push((String::new(), String::new()));
        return rows;
    }
    for d in list {
        let when = d
            .created_secs
            .map(crate::aws::services::cloudwatch::fmt_epoch_secs)
            .unwrap_or_else(|| "—".to_string());
        let mark = match d.status.as_str() {
            "SUCCESSFUL" => "✓ ",
            "ROLLBACK_FAILED" | "ROLLBACK_SUCCESSFUL" | "ROLLBACK_IN_PROGRESS" | "ROLLBACK_REQUESTED" | "STOPPED" => "✗ ",
            _ => "",
        };
        rows.push((when, format!("{mark}{}", d.status)));
        if let Some(r) = &d.status_reason {
            rows.push(("  Reason".to_string(), r.clone()));
        }
        if let Some(td) = d.target_task_definition.as_ref().or(d.target_revision_arn.as_ref()) {
            rows.push(("  Target".to_string(), td.clone()));
        }
        rows.push((
            "  Tasks".to_string(),
            format!("{} running / {} requested ({} pending)", d.running, d.requested, d.pending),
        ));
        if let Some(t) = d.finished_secs {
            rows.push(("  Finished".to_string(), crate::aws::services::cloudwatch::fmt_epoch_secs(t)));
        }
        if let Some(stage) = &d.lifecycle_stage {
            if d.status == "IN_PROGRESS" {
                rows.push(("  Stage".to_string(), stage.clone()));
            }
        }
        if let Some((reason, to)) = &d.rollback {
            let to = to.as_deref().map(|a| a.rsplit('/').next().unwrap_or(a)).unwrap_or("previous revision");
            rows.push((
                "  Rolled Back".to_string(),
                match reason {
                    Some(r) => format!("to {to} — {r}"),
                    None => format!("to {to}"),
                },
            ));
        }
        if let Some(cb) = &d.circuit_breaker {
            rows.push(("  Circuit Breaker".to_string(), cb.clone()));
        }
        if !d.triggered_alarms.is_empty() {
            rows.push(("  Alarms Triggered".to_string(), format!("⚠ {}", d.triggered_alarms.join(", "))));
        }
        rows.push((String::new(), String::new()));
    }
    if list.len() >= crate::aws::services::ecs::MAX_SERVICE_DEPLOYMENTS {
        rows.push((
            String::new(),
            format!("· newest {} deployments only", crate::aws::services::ecs::MAX_SERVICE_DEPLOYMENTS),
        ));
    }
    rows
}

// ── ECS Service split pane ──────────────────────────────────────────────────

pub(super) fn render_ecs_service_split(app: &App, svc: &EcsServiceInfo, area: Rect, frame: &mut Frame) {
    let header = build_ecs_service_header_lines(svc);
    let sections = if svc.express {
        &crate::aws::services::ecs::ECS_EXPRESS_SERVICE_SECTIONS
    } else {
        &crate::aws::services::ecs::ECS_SERVICE_SECTIONS
    };
    let tabs = descriptor_tabs(app, sections);
    render_ecs_split(
        app,
        if svc.express { "ECS Service · Express" } else { "ECS Service" },
        &detail_footer(app, app.details_focused, sections.len(), ""),
        header,
        &tabs,
        area,
        frame,
    );
}

pub(super) fn build_ecs_service_header_lines(svc: &EcsServiceInfo) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), header_name_line(&svc.service_name)];
    lines.push(Line::raw(""));
    lines.push(header_kv("Status", &svc.status));
    lines.push(header_kv(
        "Tasks",
        &format!(
            "{} running / {} desired ({} pending)",
            svc.running_count, svc.desired_count, svc.pending_count
        ),
    ));
    lines.push(header_kv("Task Definition", &svc.task_definition));
    lines.push(Line::raw(""));
    lines
}

pub fn ecs_service_section_lines(
    svc: &EcsServiceInfo,
    section: EcsServiceDetailSection,
    express: Option<&Lazy<crate::aws::services::ecs::EcsExpressService>>,
    tasks: Option<&crate::lazy::Lazy<Vec<crate::aws::services::ecs::EcsTask>>>,
    optimizer: Option<&Lazy<Option<crate::aws::services::computeoptimizer::OptimizerRec>>>,
    enrollment: Option<&crate::aws::services::computeoptimizer::CoEnrollment>,
    drift: &[crate::aws::services::ecr::DigestDrift],
    history: Option<&Lazy<Vec<crate::aws::services::ecs::EcsServiceDeployment>>>,
) -> Vec<(String, String)> {
    match section {
        EcsServiceDetailSection::Overview => {
            let mut rows = vec![("".into(), "".into())];
            // Where the outage is felt: a digest gone (or about to go) from
            // its repo fails every new placement of this service.
            rows.extend(drift_rows(drift));
            rows.push(("Service Name".into(), svc.service_name.clone()));
            rows.push(("Cluster".into(), svc.cluster_name.clone()));
            rows.push(("Status".into(), svc.status.clone()));
            rows.push(("Desired Count".into(), svc.desired_count.to_string()));
            rows.push(("Running Count".into(), svc.running_count.to_string()));
            rows.push(("Pending Count".into(), svc.pending_count.to_string()));
            // Jump anchor → the Tasks sub-tab filtered to this service (⏎).
            rows.push((
                "Tasks".into(),
                format!("→ view this service's tasks ({} running)", svc.running_count),
            ));
            rows.push(("Task Definition".into(), svc.task_definition.clone()));
            rows.push(("Launch Type".into(), svc.launch_type.clone()));
            if let Some(pv) = &svc.platform_version {
                rows.push(("Platform Version".into(), pv.clone()));
            }
            if let Some(s) = &svc.scheduling_strategy {
                rows.push(("Scheduling".into(), s.clone()));
            }
            if let Some(c) = &svc.deployment_controller {
                rows.push(("Deploy Controller".into(), c.clone()));
            }
            rows.push((
                "Execute Command".into(),
                if svc.enable_execute_command { "enabled".into() } else { "disabled".into() },
            ));
            if let Some(p) = &svc.propagate_tags {
                rows.push(("Propagate Tags".into(), p.clone()));
            }
            if !svc.created_at.is_empty() {
                rows.push(("Created".into(), svc.created_at.clone()));
            }
            if let Some(r) = &svc.role_arn {
                rows.push(("".into(), "".into()));
                rows.push(("Service Role".into(), r.clone()));
            }
            if svc.express {
                rows.push(("".into(), "".into()));
                rows.extend(ecs_express_overview_rows(express));
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsServiceDetailSection::Deployments => {
            let mut rows = vec![("".into(), "".into())];
            rows.push(("Deployment Config".into(), "".into()));
            if let Some(m) = svc.min_healthy_percent {
                rows.push(("  Min Healthy %".into(), m.to_string()));
            }
            if let Some(m) = svc.max_percent {
                rows.push(("  Max %".into(), m.to_string()));
            }
            if let Some((enable, rollback)) = svc.circuit_breaker {
                rows.push((
                    "  Circuit Breaker".into(),
                    if enable { "enabled".into() } else { "disabled".into() },
                ));
                if enable {
                    rows.push((
                        "  Auto Rollback".into(),
                        if rollback { "enabled".into() } else { "disabled".into() },
                    ));
                }
            }

            rows.push(("".into(), "".into()));
            if svc.deployments.is_empty() {
                rows.push(("  No active deployments".into(), "".into()));
            } else {
                for d in &svc.deployments {
                    rows.push((d.status.clone(), d.task_definition.clone()));
                    rows.push((
                        "  Tasks".into(),
                        format!(
                            "{} running / {} desired ({} pending, {} failed)",
                            d.running, d.desired, d.pending, d.failed
                        ),
                    ));
                    if let Some(rs) = &d.rollout_state {
                        let reason = d
                            .rollout_state_reason
                            .as_deref()
                            .filter(|r| !r.is_empty())
                            .map(|r| format!(" — {}", r))
                            .unwrap_or_default();
                        rows.push(("  Rollout".into(), format!("{}{}", rs, reason)));
                    }
                    if !d.created_at.is_empty() {
                        rows.push(("  Created".into(), d.created_at.clone()));
                    }
                    if !d.updated_at.is_empty() {
                        rows.push(("  Updated".into(), d.updated_at.clone()));
                    }
                    rows.push(("".into(), "".into()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsServiceDetailSection::Tasks => {
            let mut rows = vec![("".into(), "".into())];
            match tasks {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("  Loading…".into(), "".into()));
                }
                Some(crate::lazy::Lazy::Error(e)) => {
                    rows.extend(error_rows(e));
                }
                Some(crate::lazy::Lazy::Loaded(list)) if list.is_empty() => {
                    rows.push(("  No tasks".into(), "".into()));
                }
                Some(crate::lazy::Lazy::Loaded(list)) => {
                    let running: Vec<_> =
                        list.iter().filter(|t| t.last_status != "STOPPED").collect();
                    let stopped: Vec<_> =
                        list.iter().filter(|t| t.last_status == "STOPPED").collect();

                    rows.push((format!("Running / Active ({})", running.len()), "".into()));
                    if running.is_empty() {
                        rows.push(("  none".into(), "".into()));
                    }
                    for t in &running {
                        // value = task id → Enter jumps to the task (⏎ tails logs).
                        rows.push((t.last_status.clone(), t.task_id.clone()));
                        if let Some(h) = &t.health_status {
                            rows.push((format!("  health: {}", h), "".into()));
                        }
                        if !t.started_at.is_empty() {
                            rows.push((format!("  started: {}", t.started_at), "".into()));
                        }
                    }

                    rows.push(("".into(), "".into()));
                    rows.push((format!("Recently Stopped ({})", stopped.len()), "".into()));
                    if stopped.is_empty() {
                        rows.push(("  none".into(), "".into()));
                    }
                    for t in &stopped {
                        rows.push((t.last_status.clone(), t.task_id.clone()));
                        // Why it stopped (stop code + reason).
                        if let Some(code) = &t.stop_code {
                            let reason = t.stopped_reason.as_deref().unwrap_or("");
                            let detail = if reason.is_empty() {
                                code.clone()
                            } else {
                                format!("{} — {}", code, reason)
                            };
                            rows.push((format!("  reason: {}", detail), "".into()));
                        } else if let Some(reason) = &t.stopped_reason {
                            rows.push((format!("  reason: {}", reason), "".into()));
                        }
                        // Per-container exit codes — the usual smoking gun.
                        for c in &t.containers {
                            if let Some(code) = c.exit_code {
                                let cr = c
                                    .reason
                                    .as_deref()
                                    .filter(|r| !r.is_empty())
                                    .map(|r| format!(" ({})", r))
                                    .unwrap_or_default();
                                rows.push((
                                    format!("  {} → exit {}{}", c.name, code, cr),
                                    "".into(),
                                ));
                            } else if let Some(r) = &c.reason {
                                if !r.is_empty() {
                                    rows.push((format!("  {}: {}", c.name, r), "".into()));
                                }
                            }
                        }
                        if !t.stopped_at.is_empty() {
                            rows.push((format!("  stopped: {}", t.stopped_at), "".into()));
                        }
                        rows.push(("".into(), "".into()));
                    }
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsServiceDetailSection::Networking => {
            let mut rows = vec![("".into(), "".into())];

            rows.push(("Load Balancers".into(), "".into()));
            if svc.load_balancers.is_empty() {
                rows.push(("  none".into(), "".into()));
            } else {
                for lb in &svc.load_balancers {
                    let port = lb
                        .container_port
                        .map(|p| format!(":{}", p))
                        .unwrap_or_default();
                    rows.push((
                        "  Container".into(),
                        format!("{}{}", lb.container_name, port),
                    ));
                    // Target group name in the value → the ECS-service jump
                    // classifier turns this row into a hop to the ELB Target
                    // Groups tab (⏎). For a classic ELB, show its name instead.
                    if !lb.target_group_name.is_empty() {
                        rows.push(("  Target Group".into(), lb.target_group_name.clone()));
                    } else if !lb.load_balancer_name.is_empty() {
                        rows.push(("  Load Balancer".into(), lb.load_balancer_name.clone()));
                    }
                    rows.push(("".into(), "".into()));
                }
            }

            rows.push(("".into(), "".into()));
            rows.push(("Service Registries".into(), "".into()));
            if svc.service_registries.is_empty() {
                rows.push(("  none".into(), "".into()));
            } else {
                for r in &svc.service_registries {
                    rows.push((format!("  {}", r), "".into()));
                }
            }

            if let Some(sc) = &svc.service_connect {
                rows.push(("".into(), "".into()));
                rows.push(("Service Connect".into(), "".into()));
                if let Some(ns) = &sc.namespace {
                    rows.push(("  Namespace".into(), ns.clone()));
                }
                if sc.services.is_empty() {
                    rows.push(("  Mode".into(), "client only (exposes no ports)".into()));
                }
                for (port, discovery, aliases) in &sc.services {
                    let name = discovery.as_deref().unwrap_or(port);
                    let reach = if aliases.is_empty() { "—".to_string() } else { aliases.join(", ") };
                    rows.push((format!("  {name} ({port})"), reach));
                }
            }

            if !svc.awsvpc_subnets.is_empty()
                || !svc.awsvpc_security_groups.is_empty()
                || svc.assign_public_ip.is_some()
            {
                rows.push(("".into(), "".into()));
                rows.push(("Network (awsvpc)".into(), "".into()));
                if !svc.awsvpc_subnets.is_empty() {
                    rows.push(("  Subnets".into(), svc.awsvpc_subnets.join(", ")));
                }
                if !svc.awsvpc_security_groups.is_empty() {
                    rows.push((
                        "  Security Groups".into(),
                        svc.awsvpc_security_groups.join(", "),
                    ));
                }
                if let Some(p) = &svc.assign_public_ip {
                    rows.push(("  Public IP".into(), p.clone()));
                }
            }

            if !svc.capacity_provider_strategy.is_empty() {
                rows.push(("".into(), "".into()));
                rows.push(("Capacity Provider Strategy".into(), "".into()));
                for s in &svc.capacity_provider_strategy {
                    rows.push((format!("  {}", s), "".into()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsServiceDetailSection::Events => {
            let mut rows = vec![("".into(), "".into())];
            if svc.events.is_empty() {
                rows.push(("  No recent events".into(), "".into()));
            } else {
                for e in &svc.events {
                    rows.push((e.created_at.clone(), "".into()));
                    rows.push((format!("  {}", e.message), "".into()));
                    rows.push(("".into(), "".into()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsServiceDetailSection::Tags => map_tags_lines(&svc.tags),
        EcsServiceDetailSection::Optimizer => optimizer_lines(optimizer, enrollment),
        EcsServiceDetailSection::History => ecs_service_history_lines(history),
    }
}

// ── ECS Express Mode ─────────────────────────────────────────────────────────

/// The Overview's Express block: who manages it, its status, and where it
/// answers — the endpoint is what people open an Express service for.
fn ecs_express_overview_rows(
    express: Option<&Lazy<crate::aws::services::ecs::EcsExpressService>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("Express Mode".to_string(), String::new())];
    rows.push(("Managed By".to_string(), "ECS (load balancer, scaling and networking)".to_string()));
    let e = match express {
        None | Some(Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(Lazy::Loaded(e)) => e,
    };
    if let Some(st) = &e.status {
        rows.push(("Express Status".to_string(), express_status(st, e.status_reason.as_deref())));
    }
    match e.current() {
        Some(c) if !c.ingress.is_empty() => {
            for (access, url) in &c.ingress {
                rows.push((format!("Endpoint ({})", access.to_lowercase()), url.clone()));
            }
        }
        _ => rows.push(("Endpoint".to_string(), "—".to_string())),
    }
    rows.push((String::new(), "· full configuration — 9".to_string()));
    rows
}

fn express_status(status: &str, reason: Option<&str>) -> String {
    let mark = match status {
        "ACTIVE" => "✓ ",
        "INACTIVE" => "✗ ",
        _ => "",
    };
    match reason {
        Some(r) => format!("{mark}{status} — {r}"),
        None => format!("{mark}{status}"),
    }
}

/// The Express section: the ECS-managed side of an Express Mode service
/// (`DescribeExpressGatewayService`) — endpoint, container, scaling and
/// network, per active configuration (two while a deployment runs).
/// Secrets show their `valueFrom` reference only.
pub fn ecs_express_lines(
    svc: &EcsServiceInfo,
    express: Option<&Lazy<crate::aws::services::ecs::EcsExpressService>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cloudwatch::fmt_epoch_secs;
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    if !svc.express {
        rows.push((String::new(), "Not an Express Mode service — you manage its resources".to_string()));
        return rows;
    }
    let e = match express {
        None | Some(Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(Lazy::Loaded(e)) => e,
    };
    if let Some(st) = &e.status {
        rows.push(("Status".to_string(), express_status(st, e.status_reason.as_deref())));
    }
    if let Some(r) = &e.infrastructure_role_arn {
        rows.push(("Infrastructure Role".to_string(), r.clone()));
    }
    if let Some(d) = &e.current_deployment {
        rows.push(("Current Deployment".to_string(), d.clone()));
    }
    if let Some(t) = e.created_secs {
        rows.push(("Created".to_string(), fmt_epoch_secs(t)));
    }
    if let Some(t) = e.updated_secs {
        rows.push(("Updated".to_string(), fmt_epoch_secs(t)));
    }
    rows.push((String::new(), String::new()));
    if e.configs.is_empty() {
        rows.push((String::new(), "No active configuration".to_string()));
        return rows;
    }
    let mut configs: Vec<&crate::aws::services::ecs::EcsExpressConfig> = e.configs.iter().collect();
    configs.sort_by_key(|c| std::cmp::Reverse(c.created_secs.unwrap_or(0)));
    let many = configs.len() > 1;
    for (i, c) in configs.iter().enumerate() {
        let title = match (many, i) {
            (false, _) => "Configuration".to_string(),
            (true, 0) => "Configuration (newest)".to_string(),
            (true, _) => "Configuration (being replaced)".to_string(),
        };
        rows.push((title, String::new()));
        for (access, url) in &c.ingress {
            rows.push((format!("  Endpoint ({})", access.to_lowercase()), url.clone()));
        }
        if let Some(img) = &c.image {
            rows.push(("  Image".to_string(), img.clone()));
        }
        if let Some(p) = c.container_port {
            rows.push(("  Container Port".to_string(), p.to_string()));
        }
        if let Some(h) = &c.health_check_path {
            rows.push(("  Health Check".to_string(), h.clone()));
        }
        let size = match (&c.cpu, &c.memory) {
            (Some(cpu), Some(mem)) => Some(format!("{cpu} CPU units · {mem} MiB")),
            (Some(cpu), None) => Some(format!("{cpu} CPU units")),
            (None, Some(mem)) => Some(format!("{mem} MiB")),
            _ => None,
        };
        if let Some(sz) = size {
            let arch = c.cpu_architecture.as_deref().map(|a| format!(" · {a}")).unwrap_or_default();
            rows.push(("  Size".to_string(), format!("{sz}{arch}")));
        }
        if let Some((min, max, metric, target)) = &c.scaling {
            let range = match (min, max) {
                (Some(lo), Some(hi)) => format!("{lo}–{hi} tasks"),
                (Some(lo), None) => format!("≥ {lo} tasks"),
                (None, Some(hi)) => format!("≤ {hi} tasks"),
                _ => "—".to_string(),
            };
            let on = match (metric, target) {
                (Some(m), Some(t)) => format!(" · {m} target {t}"),
                (Some(m), None) => format!(" · {m}"),
                _ => String::new(),
            };
            rows.push(("  Scaling".to_string(), format!("{range}{on}")));
        }
        if let Some(td) = &c.task_definition_arn {
            rows.push(("  Task Definition".to_string(), td.rsplit('/').next().unwrap_or(td).to_string()));
        }
        if let Some(r) = &c.task_role_arn {
            rows.push(("  Task Role".to_string(), r.clone()));
        }
        if let Some(r) = &c.execution_role_arn {
            rows.push(("  Execution Role".to_string(), r.clone()));
        }
        if let Some(g) = &c.log_group {
            rows.push(("  Log Group".to_string(), g.clone()));
        }
        if !c.subnets.is_empty() {
            rows.push(("  Subnets".to_string(), c.subnets.join(", ")));
        }
        if !c.security_groups.is_empty() {
            rows.push(("  Security Groups".to_string(), c.security_groups.join(", ")));
        }
        if !c.environment.is_empty() {
            rows.push(("  Environment".to_string(), format!("{} variable(s)", c.environment.len())));
            for (k, v) in &c.environment {
                rows.push((format!("    {k}"), if v.is_empty() { "—".to_string() } else { v.clone() }));
            }
        }
        if !c.secrets.is_empty() {
            rows.push(("  Secrets".to_string(), format!("{} reference(s) — values are never read", c.secrets.len())));
            for (name, from) in &c.secrets {
                rows.push((format!("    {name}"), from.clone()));
            }
        }
        if let Some(r) = &c.revision_arn {
            rows.push(("  Service Revision".to_string(), r.rsplit('/').next().unwrap_or(r).to_string()));
        }
        if let Some(t) = c.created_secs {
            rows.push(("  Created".to_string(), fmt_epoch_secs(t)));
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

// ── ECS Daemon split pane ───────────────────────────────────────────────────

pub(super) fn render_ecs_daemon_split(
    app: &App,
    daemon: &crate::aws::services::ecs::EcsDaemon,
    area: Rect,
    frame: &mut Frame,
) {
    let mut header = vec![Line::raw(""), header_name_line(&daemon.name)];
    header.push(Line::raw(""));
    header.push(header_kv("Status", &daemon.status));
    header.push(header_kv(
        "Instances",
        &format!("{} running · {} without", daemon.running(), daemon.without()),
    ));
    header.push(header_kv("Cluster", &daemon.cluster_name));
    header.push(Line::raw(""));
    let sections = &crate::aws::services::ecs::ECS_DAEMON_SECTIONS;
    let tabs = descriptor_tabs(app, sections);
    render_ecs_split(
        app,
        "ECS Daemon",
        &detail_footer(app, app.details_focused, sections.len(), ""),
        header,
        &tabs,
        area,
        frame,
    );
}

/// `ecs/cp-name` → `cp-name`: capacity provider ARNs end in the name.
fn provider_name(arn: &str) -> &str {
    arn.rsplit('/').next().unwrap_or(arn)
}

pub fn ecs_daemon_section_lines(
    daemon: &crate::aws::services::ecs::EcsDaemon,
    section: crate::aws::services::ecs::EcsDaemonDetailSection,
    revisions: Option<&Lazy<Vec<crate::aws::services::ecs::EcsDaemonRevision>>>,
    deployments: Option<&Lazy<Vec<crate::aws::services::ecs::EcsDaemonDeployment>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cloudwatch::fmt_epoch_secs;
    use crate::aws::services::ecs::EcsDaemonDetailSection as S;
    match section {
        S::Overview => {
            let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
            rows.push(("Name".to_string(), daemon.name.clone()));
            rows.push(("ARN".to_string(), daemon.arn.clone()));
            rows.push(("Cluster".to_string(), daemon.cluster_name.clone()));
            rows.push(("Status".to_string(), daemon.status.clone()));
            if let Some(t) = daemon.created_secs {
                rows.push(("Created".to_string(), fmt_epoch_secs(t)));
            }
            if let Some(t) = daemon.updated_secs {
                rows.push(("Updated".to_string(), fmt_epoch_secs(t)));
            }
            rows.push((String::new(), String::new()));
            // What people open a daemon for: is it on every instance?
            rows.push(("Coverage".to_string(), String::new()));
            let inst = |n: i32| if n == 1 { "1 instance".to_string() } else { format!("{n} instances") };
            rows.push(("  Running On".to_string(), inst(daemon.running())));
            rows.push((
                "  Without Daemon".to_string(),
                if daemon.without() > 0 {
                    format!("⚠ {} — the daemon task failed or isn't placed there", inst(daemon.without()))
                } else {
                    "0".to_string()
                },
            ));
            if daemon.revisions.len() > 1 {
                rows.push((
                    "  Revisions".to_string(),
                    format!("{} — a deployment is replacing one", daemon.revisions.len()),
                ));
            }
            const CAP: usize = 8;
            let providers: Vec<(&str, i32, i32)> = daemon
                .revisions
                .iter()
                .flat_map(|r| r.providers.iter().map(|p| (provider_name(&p.arn), p.running, p.without)))
                .collect();
            if !providers.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Capacity Providers".to_string(), String::new()));
                for (name, running, without) in providers.iter().take(CAP) {
                    let miss = if *without > 0 { format!(" · ⚠ {without} without") } else { String::new() };
                    rows.push((format!("  {name}"), format!("{running} running{miss}")));
                }
                if providers.len() > CAP {
                    rows.push((String::new(), format!("· {} more", providers.len() - CAP)));
                }
            }
            if let Some(d) = &daemon.deployment_arn {
                rows.push((String::new(), String::new()));
                rows.push(("Latest Deployment".to_string(), d.rsplit('/').next().unwrap_or(d).to_string()));
                rows.push((String::new(), "· history — 3 <Tab>".to_string()));
            }
            rows
        }
        S::Revisions => ecs_daemon_revision_lines(daemon, revisions),
        S::Deployments => ecs_daemon_deployment_lines(deployments),
        S::Tags => map_tags_lines(&daemon.tags),
    }
}

fn ecs_daemon_revision_lines(
    daemon: &crate::aws::services::ecs::EcsDaemon,
    revisions: Option<&Lazy<Vec<crate::aws::services::ecs::EcsDaemonRevision>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cloudwatch::fmt_epoch_secs;
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    if daemon.revisions.is_empty() {
        rows.push((String::new(), "No current revision".to_string()));
        return rows;
    }
    let list = match revisions {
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
        rows.push((String::new(), "No revisions returned".to_string()));
        return rows;
    }
    let yn = |b: Option<bool>| match b {
        Some(true) => "yes".to_string(),
        Some(false) => "no".to_string(),
        None => "—".to_string(),
    };
    for r in list {
        rows.push((format!("Revision {}", r.arn.rsplit('/').next().unwrap_or(&r.arn)), String::new()));
        if let Some(cur) = daemon.revisions.iter().find(|c| c.arn == r.arn) {
            rows.push(("  Instances".to_string(), format!("{} running · {} without", cur.running, cur.without)));
        }
        rows.push((
            "  Critical".to_string(),
            match r.critical {
                Some(true) => "yes — a failed daemon task drains its instance".to_string(),
                Some(false) => "no — the instance stays in service without it".to_string(),
                None => "—".to_string(),
            },
        ));
        rows.push(("  Execute Command".to_string(), yn(r.execute_command)));
        if let Some(p) = &r.propagate_tags {
            rows.push(("  Propagate Tags".to_string(), p.clone()));
        }
        for (name, image, digest) in &r.images {
            let pinned = digest.as_deref().map(|d| format!(" @ {}", d)).unwrap_or_default();
            rows.push((format!("  Image ({name})"), format!("{image}{pinned}")));
        }
        if let Some(t) = r.created_secs {
            rows.push(("  Created".to_string(), fmt_epoch_secs(t)));
        }
        match (&r.task_definition, &r.task_definition_arn) {
            (Some(td), _) => {
                rows.push(("  Task Definition".to_string(), format!("{}:{}", td.family, td.revision)));
                if let Some(s) = &td.status {
                    rows.push(("    Status".to_string(), s.clone()));
                }
                let size = [td.cpu.as_ref().map(|c| format!("{c} CPU units")), td.memory.as_ref().map(|m| format!("{m} MiB"))]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                if !size.is_empty() {
                    rows.push(("    Size".to_string(), size.join(" · ")));
                }
                if let Some(r) = &td.task_role_arn {
                    rows.push(("    Task Role".to_string(), r.clone()));
                }
                if let Some(r) = &td.execution_role_arn {
                    rows.push(("    Execution Role".to_string(), r.clone()));
                }
                if let Some(m) = &td.pid_mode {
                    rows.push(("    PID Mode".to_string(), m.clone()));
                }
                if let Some(m) = &td.ipc_mode {
                    rows.push(("    IPC Mode".to_string(), m.clone()));
                }
                for c in &td.containers {
                    rows.push((format!("    {}", c.name), c.image.clone()));
                    let mut facts = vec![format!("cpu {}", c.cpu)];
                    if let Some(m) = c.memory {
                        facts.push(format!("{m} MiB"));
                    }
                    if !c.essential {
                        facts.push("not essential".to_string());
                    }
                    if c.privileged {
                        facts.push("⚠ privileged".to_string());
                    }
                    if c.readonly_root {
                        facts.push("read-only root".to_string());
                    }
                    if let Some(l) = &c.log_driver {
                        facts.push(format!("logs: {l}"));
                    }
                    rows.push(("      Settings".to_string(), facts.join(" · ")));
                    for (k, v) in &c.environment {
                        rows.push((format!("      env {k}"), if v.is_empty() { "—".to_string() } else { v.clone() }));
                    }
                    for (name, from) in &c.secrets {
                        rows.push((format!("      secret {name}"), from.clone()));
                    }
                }
                if let Some(t) = td.registered_secs {
                    rows.push(("    Registered".to_string(), fmt_epoch_secs(t)));
                }
            }
            (None, Some(arn)) => {
                rows.push(("  Task Definition".to_string(), arn.rsplit('/').next().unwrap_or(arn).to_string()));
                rows.push((String::new(), "⚠ DescribeDaemonTaskDefinition failed — only its name is shown".to_string()));
            }
            (None, None) => {}
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

fn ecs_daemon_deployment_lines(
    deployments: Option<&Lazy<Vec<crate::aws::services::ecs::EcsDaemonDeployment>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cloudwatch::fmt_epoch_secs;
    let mut rows: Vec<(String, String)> = vec![(String::new(), String::new())];
    let list = match deployments {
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
        rows.push((String::new(), "No deployments recorded for this daemon".to_string()));
        return rows;
    }
    for d in list {
        let when = d.created_secs.map(fmt_epoch_secs).unwrap_or_else(|| "—".to_string());
        let mark = match d.status.as_str() {
            "SUCCESSFUL" => "✓ ",
            "ROLLBACK_FAILED" | "ROLLBACK_SUCCESSFUL" | "ROLLBACK_IN_PROGRESS" | "STOPPED" => "✗ ",
            _ => "",
        };
        rows.push((when, format!("{mark}{}", d.status)));
        if let Some(r) = &d.status_reason {
            rows.push(("  Reason".to_string(), r.clone()));
        }
        if let Some(t) = &d.target_revision_arn {
            rows.push(("  Target Revision".to_string(), t.rsplit('/').next().unwrap_or(t).to_string()));
        }
        let (running, without, draining) = d.target_counts;
        if running.is_some() || without.is_some() || draining.is_some() {
            let n = |x: Option<i32>| x.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string());
            rows.push((
                "  Instances".to_string(),
                format!("{} running · {} without · {} draining", n(running), n(without), n(draining)),
            ));
        }
        if d.source_revisions > 0 {
            rows.push(("  Replacing".to_string(), format!("{} revision(s)", d.source_revisions)));
        }
        let mut cfg = Vec::new();
        if let Some(p) = d.drain_percent {
            cfg.push(format!("drain {p}% at a time"));
        }
        if let Some(b) = d.bake_minutes.filter(|b| *b > 0) {
            cfg.push(format!("bake {b} min"));
        }
        if !cfg.is_empty() {
            rows.push(("  Rollout".to_string(), cfg.join(" · ")));
        }
        if let Some((reason, to)) = &d.rollback {
            let to = to.as_deref().map(|a| a.rsplit('/').next().unwrap_or(a)).unwrap_or("previous revision");
            rows.push((
                "  Rolled Back".to_string(),
                match reason {
                    Some(r) => format!("to {to} — {r}"),
                    None => format!("to {to}"),
                },
            ));
        }
        if let Some(cb) = &d.circuit_breaker {
            rows.push(("  Circuit Breaker".to_string(), cb.clone()));
        }
        if !d.triggered_alarms.is_empty() {
            rows.push(("  Alarms Triggered".to_string(), format!("⚠ {}", d.triggered_alarms.join(", "))));
        }
        if let Some(t) = d.finished_secs {
            rows.push(("  Finished".to_string(), fmt_epoch_secs(t)));
        }
        rows.push((String::new(), String::new()));
    }
    if list.len() >= crate::aws::services::ecs::MAX_DAEMON_DEPLOYMENTS {
        rows.push((
            String::new(),
            format!("· newest {} deployments only", crate::aws::services::ecs::MAX_DAEMON_DEPLOYMENTS),
        ));
    }
    rows
}

// ── ECS Task Definition split pane ──────────────────────────────────────────

pub(super) fn render_ecs_taskdef_split(app: &App, td: &EcsTaskDefinition, area: Rect, frame: &mut Frame) {
    let header = build_ecs_taskdef_header_lines(td);
    let tabs = descriptor_tabs(app, &crate::aws::services::ecs::ECS_TASKDEF_SECTIONS);
    render_ecs_split(
        app,
        "Task Definition",
        &detail_footer(app, app.details_focused, 4, ""),
        header,
        &tabs,
        area,
        frame,
    );
}

pub(super) fn build_ecs_taskdef_header_lines(td: &EcsTaskDefinition) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::raw(""),
        header_name_line(&format!("{}:{}", td.family, td.revision)),
    ];
    lines.push(Line::raw(""));
    lines.push(header_kv("Family", &td.family));
    lines.push(header_kv("Revision", &td.revision.to_string()));
    lines.push(header_kv("Status", &td.status));
    lines.push(Line::raw(""));
    lines
}

pub fn ecs_taskdef_section_lines(
    td: &EcsTaskDefinition,
    section: EcsTaskDefDetailSection,
    state: Option<&crate::lazy::Lazy<Box<crate::aws::services::ecs::EcsTaskDefinitionDetails>>>,
) -> Vec<(String, String)> {
    let details = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![
                ("".into(), "".into()),
                ("  Loading task definition…".into(), "".into()),
                ("".into(), "".into()),
            ];
        }
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };

    match section {
        EcsTaskDefDetailSection::Overview => {
            let mut rows = vec![("".into(), "".into())];
            rows.push(("Family".into(), td.family.clone()));
            rows.push(("Revision".into(), td.revision.to_string()));
            if let Some(c) = &details.cpu {
                rows.push(("Task CPU".into(), c.clone()));
            }
            if let Some(m) = &details.memory {
                rows.push(("Task Memory".into(), m.clone()));
            }
            if let Some(n) = &details.network_mode {
                rows.push(("Network Mode".into(), n.clone()));
            }
            if !details.requires_compatibilities.is_empty() {
                rows.push((
                    "Compatibilities".into(),
                    details.requires_compatibilities.join(", "),
                ));
            }
            if let Some(a) = &details.cpu_architecture {
                rows.push(("CPU Architecture".into(), a.clone()));
            }
            if let Some(o) = &details.os_family {
                rows.push(("OS Family".into(), o.clone()));
            }
            if let Some(p) = &details.pid_mode {
                rows.push(("PID Mode".into(), p.clone()));
            }
            if let Some(i) = &details.ipc_mode {
                rows.push(("IPC Mode".into(), i.clone()));
            }
            if !details.registered_at.is_empty() {
                rows.push(("Registered".into(), details.registered_at.clone()));
            }
            rows.push(("".into(), "".into()));
            rows.push(("Roles".into(), "".into()));
            rows.push((
                "  Task Role".into(),
                details.task_role_arn.clone().unwrap_or_else(|| "—".into()),
            ));
            rows.push((
                "  Execution Role".into(),
                details
                    .execution_role_arn
                    .clone()
                    .unwrap_or_else(|| "—".into()),
            ));
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDefDetailSection::Containers => {
            let mut rows = vec![("".into(), "".into())];
            if details.containers.is_empty() {
                rows.push(("  No containers".into(), "".into()));
                rows.push(("".into(), "".into()));
                return rows;
            }
            for c in &details.containers {
                let badge = if c.essential { "" } else { " (non-essential)" };
                rows.push((format!("{}{}", c.name, badge), "".into()));
                rows.push(("  Image".into(), c.image.clone()));
                let mut size = Vec::new();
                if c.cpu > 0 {
                    size.push(format!("{} cpu", c.cpu));
                }
                if let Some(m) = c.memory {
                    size.push(format!("{} MiB", m));
                }
                if let Some(m) = c.memory_reservation {
                    size.push(format!("{} MiB reserved", m));
                }
                if !size.is_empty() {
                    rows.push(("  Resources".into(), size.join(", ")));
                }
                if !c.port_mappings.is_empty() {
                    rows.push(("  Ports".into(), c.port_mappings.join(", ")));
                }
                if !c.entry_point.is_empty() {
                    rows.push(("  Entrypoint".into(), c.entry_point.join(" ")));
                }
                if !c.command.is_empty() {
                    rows.push(("  Command".into(), c.command.join(" ")));
                }
                if let Some(d) = &c.log_driver {
                    let grp = c
                        .log_options
                        .iter()
                        .find(|(k, _)| k == "awslogs-group")
                        .map(|(_, v)| format!(" → {}", v))
                        .unwrap_or_default();
                    rows.push(("  Logs".into(), format!("{}{}", d, grp)));
                }
                if c.has_health_check {
                    rows.push(("  Health Check".into(), "configured".into()));
                }
                if c.mount_points > 0 {
                    rows.push(("  Mount Points".into(), c.mount_points.to_string()));
                }
                if !c.environment.is_empty() {
                    rows.push((format!("  Environment ({})", c.environment.len()), "".into()));
                    for (k, v) in &c.environment {
                        rows.push((format!("    {}", k), v.clone()));
                    }
                }
                if !c.secrets.is_empty() {
                    rows.push((format!("  Secrets ({})", c.secrets.len()), "".into()));
                    for (name, from) in &c.secrets {
                        rows.push((format!("    {}", name), from.clone()));
                    }
                }
                rows.push(("".into(), "".into()));
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDefDetailSection::Volumes => {
            let mut rows = vec![("".into(), "".into())];
            if details.volumes.is_empty() {
                rows.push(("  No volumes".into(), "".into()));
            } else {
                for v in &details.volumes {
                    rows.push((v.name.clone(), v.kind.clone()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDefDetailSection::Tags => {
            let mut rows = vec![("".into(), "".into())];
            if details.tags.is_empty() {
                rows.push(("  No tags".into(), "".into()));
            } else {
                let mut sorted = details.tags.clone();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
    }
}

// ── ECS Task split pane ─────────────────────────────────────────────────────

pub(super) fn render_ecs_task_split(app: &App, task: &EcsTask, area: Rect, frame: &mut Frame) {
    let header = build_ecs_task_header_lines(task);
    let tabs = descriptor_tabs(app, &crate::aws::services::ecs::ECS_TASK_SECTIONS);
    render_ecs_split(
        app,
        "ECS Task",
        &detail_footer(app, app.details_focused, 4, "e logs"),
        header,
        &tabs,
        area,
        frame,
    );
}

pub(super) fn build_ecs_task_header_lines(task: &EcsTask) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    let title = if task.is_stopped() {
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                task.task_id.clone(),
                Style::default()
                    .fg(crate::ui::theme::text_primary())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                "[STOPPED]",
                Style::default()
                    .fg(theme::error())
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        header_name_line(&task.task_id)
    };
    lines.push(title);
    lines.push(Line::raw(""));
    lines.push(header_kv("Status", &task.last_status));
    lines.push(header_kv("Task Definition", &task.task_definition));
    if let Some(h) = &task.health_status {
        lines.push(header_kv("Health", h));
    }
    lines.push(Line::raw(""));
    lines
}

pub fn ecs_task_section_lines(
    task: &EcsTask,
    section: EcsTaskDetailSection,
    drift: &[crate::aws::services::ecr::DigestDrift],
) -> Vec<(String, String)> {
    match section {
        EcsTaskDetailSection::Overview => {
            let mut rows = vec![("".into(), "".into())];
            rows.extend(drift_rows(drift));

            // Stop reason is the headline triage info — show it first when stopped.
            if task.is_stopped() {
                rows.push(("Stopped".into(), "".into()));
                if let Some(c) = &task.stop_code {
                    rows.push(("  Stop Code".into(), c.clone()));
                }
                if let Some(r) = &task.stopped_reason {
                    rows.push(("  Reason".into(), r.clone()));
                }
                if !task.stopped_at.is_empty() {
                    rows.push(("  Stopped At".into(), task.stopped_at.clone()));
                }
                rows.push(("".into(), "".into()));
            }

            if let Some(svc) = &task.service_name {
                rows.push(("Service".into(), svc.clone()));
            }
            rows.push(("Last Status".into(), task.last_status.clone()));
            rows.push(("Desired Status".into(), task.desired_status.clone()));
            if let Some(h) = &task.health_status {
                rows.push(("Health".into(), h.clone()));
            }
            rows.push(("Launch Type".into(), task.launch_type.clone()));
            if let Some(p) = &task.platform_version {
                rows.push(("Platform Version".into(), p.clone()));
            }
            if !task.cpu.is_empty() {
                rows.push(("CPU".into(), task.cpu.clone()));
            }
            if !task.memory.is_empty() {
                rows.push(("Memory".into(), task.memory.clone()));
            }
            if !task.group.is_empty() {
                rows.push(("Group".into(), task.group.clone()));
            }
            if let Some(az) = &task.availability_zone {
                rows.push(("Availability Zone".into(), az.clone()));
            }
            if let Some(cp) = &task.capacity_provider {
                rows.push(("Capacity Provider".into(), cp.clone()));
            }
            if let Some(c) = &task.connectivity {
                rows.push(("Connectivity".into(), c.clone()));
            }
            if let Some(s) = &task.started_by {
                rows.push(("Started By".into(), s.clone()));
            }

            rows.push(("".into(), "".into()));
            if !task.created_at.is_empty() {
                rows.push(("Created".into(), task.created_at.clone()));
            }
            if !task.started_at.is_empty() {
                rows.push(("Started".into(), task.started_at.clone()));
            }
            rows.push(("Cluster".into(), task.cluster_name.clone()));
            rows.push(("Task ARN".into(), task.task_arn.clone()));
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDetailSection::Containers => {
            let mut rows = vec![("".into(), "".into())];
            if task.containers.is_empty() {
                rows.push(("  No containers".into(), "".into()));
                rows.push(("".into(), "".into()));
                return rows;
            }
            for c in &task.containers {
                rows.push((c.name.clone(), c.last_status.clone()));
                if let Some(h) = &c.health_status {
                    rows.push(("  Health".into(), h.clone()));
                }
                if let Some(code) = c.exit_code {
                    rows.push(("  Exit Code".into(), code.to_string()));
                }
                if let Some(r) = &c.reason {
                    if !r.is_empty() {
                        rows.push(("  Reason".into(), r.clone()));
                    }
                }
                if !c.image.is_empty() {
                    rows.push(("  Image".into(), c.image.clone()));
                }
                rows.push(("".into(), "".into()));
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDetailSection::Networking => {
            let mut rows = vec![("".into(), "".into())];
            if task.enis.is_empty() {
                rows.push(("  No network interfaces".into(), "".into()));
            } else {
                for eni in &task.enis {
                    rows.push((
                        "ENI".into(),
                        eni.eni_id.clone().unwrap_or_else(|| "—".into()),
                    ));
                    if let Some(ip) = &eni.private_ip {
                        rows.push(("  Private IP".into(), ip.clone()));
                    }
                    if let Some(s) = &eni.subnet_id {
                        rows.push(("  Subnet".into(), s.clone()));
                    }
                    rows.push(("".into(), "".into()));
                }
            }
            rows.push(("".into(), "".into()));
            rows
        }
        EcsTaskDetailSection::Tags => map_tags_lines(&task.tags),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::services::ecs::{EcsContainerInstance, EcsContainerInstances, EcsServiceDeployment};

    fn cluster(registered: i32) -> EcsCluster {
        EcsCluster::from_sdk(
            &aws_sdk_ecs::types::Cluster::builder()
                .cluster_name("c")
                .registered_container_instances_count(registered)
                .build(),
        )
    }

    fn instance() -> EcsContainerInstance {
        EcsContainerInstance {
            arn: "arn:aws:ecs:us-east-1:1:container-instance/c/abc".into(),
            ec2_instance_id: Some("i-0abc".into()),
            status: "ACTIVE".into(),
            status_reason: None,
            agent_connected: false,
            running_tasks: 2,
            pending_tasks: 1,
            agent_version: Some("1.80.0".into()),
            docker_version: None,
            capacity_provider: None,
            agent_update_status: None,
            health: None,
            registered_secs: None,
            cpu_registered: Some(2048),
            cpu_remaining: Some(512),
            memory_registered: Some(4000),
            memory_remaining: None,
        }
    }

    fn text(rows: &[(String, String)]) -> String {
        rows.iter().map(|(k, v)| format!("{k}|{v}")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn fargate_only_cluster_explains_why_there_are_no_container_instances() {
        let t = text(&ecs_container_instance_lines(&cluster(0), None));
        assert!(t.contains("No container instances"), "{t}");
        assert!(!t.contains("Loading"));
    }

    #[test]
    fn container_instances_cover_loading_error_and_loaded() {
        let c = cluster(1);
        assert!(text(&ecs_container_instance_lines(&c, None)).contains("Loading…"));
        assert!(text(&ecs_container_instance_lines(&c, Some(&Lazy::Loading))).contains("Loading…"));
        let err: Lazy<EcsContainerInstances> = Lazy::Error("Container instances unavailable: denied".into());
        assert!(text(&ecs_container_instance_lines(&c, Some(&err))).contains("⚠ Container instances unavailable: denied"));
        let loaded = Lazy::Loaded(EcsContainerInstances { items: vec![instance()], truncated: true });
        let t = text(&ecs_container_instance_lines(&c, Some(&loaded)));
        assert!(t.contains("  EC2 Instance|i-0abc"), "{t}");
        assert!(t.contains("✗ disconnected"));
        assert!(t.contains("512 of 2048 units free (25%)"));
        assert!(t.contains("  Memory|—"), "an unreported number is a dash, not 0");
        assert!(t.contains("2 running · 1 pending"));
        assert!(t.contains("first 200 instances only"));
    }

    #[test]
    fn deploy_history_covers_loading_error_empty_and_loaded() {
        assert!(text(&ecs_service_history_lines(None)).contains("Loading…"));
        let err: Lazy<Vec<EcsServiceDeployment>> = Lazy::Error("Deployment history unavailable: x".into());
        assert!(text(&ecs_service_history_lines(Some(&err))).contains("⚠ Deployment history unavailable: x"));
        let empty = Lazy::Loaded(Vec::new());
        assert!(text(&ecs_service_history_lines(Some(&empty))).contains("No service deployments recorded"));
        let d = EcsServiceDeployment {
            arn: "a".into(),
            status: "ROLLBACK_SUCCESSFUL".into(),
            status_reason: Some("breaker".into()),
            lifecycle_stage: None,
            created_secs: Some(1_700_000_000),
            finished_secs: None,
            target_revision_arn: Some("arn:rev/2".into()),
            target_task_definition: Some("arn:aws:ecs:r:1:task-definition/w:15".into()),
            source_revision_count: 1,
            requested: 2,
            running: 0,
            pending: 0,
            rollback: Some((Some("Circuit breaker triggered".into()), Some("arn:rev/1".into()))),
            circuit_breaker: None,
            triggered_alarms: vec!["high-5xx".into()],
        };
        let t = text(&ecs_service_history_lines(Some(&Lazy::Loaded(vec![d]))));
        assert!(t.contains("2023-11-14 22:13|✗ ROLLBACK_SUCCESSFUL"), "{t}");
        assert!(t.contains("  Target|arn:aws:ecs:r:1:task-definition/w:15"));
        assert!(t.contains("to 1 — Circuit breaker triggered"));
        assert!(t.contains("⚠ high-5xx"));
    }
}
