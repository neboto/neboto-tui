use super::*;

// ── Load Balancer split pane ──────────────────────────────────────────────

pub(super) fn render_load_balancer_split(app: &App, lb: &LoadBalancer, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");

    let mut block = theme::pane_block("Load Balancer", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_load_balancer_header_lines(lb);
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
    render_load_balancer_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_load_balancer_header_lines(lb: &LoadBalancer) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            lb.name.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::raw(""));
    lines.push(header_kv(
        "Type",
        &format!("{} · {}", lb.lb_type, lb.scheme),
    ));
    lines.push(header_kv("State", &lb.state_code));
    if !lb.dns_name.is_empty() {
        lines.push(header_kv("DNS", &lb.dns_name));
    }

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_load_balancer_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::elb::LOAD_BALANCER_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn load_balancer_section_lines(
    lb: &LoadBalancer,
    section: LoadBalancerDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbDetails>>,
    web_acl: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbWebAcl>>,
) -> Vec<(String, String)> {
    match section {
        LoadBalancerDetailSection::Overview => lb_details_lines(lb, web_acl),
        LoadBalancerDetailSection::Listeners => lb_listeners_lines(details_state),
        LoadBalancerDetailSection::Attributes => lb_attributes_lines(details_state),
        LoadBalancerDetailSection::Tags => lb_tags_lines(lb),
    }
}

/// The ALB's WAF row: the web ACL's name with its ARN beneath (jumpable to
/// the WAF tab), or — for an internet-facing ALB with none — a warning,
/// since that's an unfiltered public entry point.
fn lb_web_acl_rows(
    lb: &LoadBalancer,
    web_acl: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbWebAcl>>,
) -> Vec<(String, String)> {
    use crate::lazy::Lazy;
    let key = "WAF Web ACL".to_string();
    match web_acl {
        None | Some(Lazy::Loading) => vec![(key, "Loading…".to_string())],
        Some(Lazy::Error(e)) => vec![(key, format!("⚠ unknown — {e}"))],
        Some(Lazy::Loaded(Some((name, arn)))) => vec![
            (key, format!("✓ {name}")),
            ("  ARN".to_string(), arn.clone()),
        ],
        Some(Lazy::Loaded(None)) if lb.scheme == "internet-facing" => {
            vec![(key, "⚠ none — internet-facing with no AWS WAF".to_string())]
        }
        Some(Lazy::Loaded(None)) => vec![(key, "none".to_string())],
    }
}

pub(super) fn lb_details_lines(
    lb: &LoadBalancer,
    web_acl: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbWebAcl>>,
) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Name".to_string(), lb.name.clone()));
    rows.push(("Type".to_string(), lb.lb_type.clone()));
    rows.push(("Scheme".to_string(), lb.scheme.clone()));
    rows.push(("State".to_string(), lb.state_code.clone()));
    if let Some(reason) = &lb.state_reason {
        rows.push(("State Reason".to_string(), reason.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    if !lb.dns_name.is_empty() {
        rows.push(("DNS Name".to_string(), lb.dns_name.clone()));
    }
    if let Some(ip) = &lb.ip_address_type {
        rows.push(("IP Address Type".to_string(), ip.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    if let Some(vpc) = &lb.vpc_id {
        rows.push(("VPC".to_string(), vpc.clone()));
    }
    if !lb.availability_zones.is_empty() {
        rows.push((
            "Availability Zones".to_string(),
            format!("{} zones", lb.availability_zones.len()),
        ));
        for az in &lb.availability_zones {
            rows.push((format!("  {}", az), "".to_string()));
        }
    }

    if lb.supports_waf() {
        rows.push(("".to_string(), "".to_string()));
        rows.extend(lb_web_acl_rows(lb, web_acl));
    }

    if !lb.security_groups.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push((
            "Security Groups".to_string(),
            format!("{} attached", lb.security_groups.len()),
        ));
        for sg in &lb.security_groups {
            rows.push((format!("  {}", sg), "".to_string()));
        }
    }

    if !lb.created_time.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push(("Created".to_string(), lb.created_time.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn lb_listeners_lines(state: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbDetails>>) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading listeners…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(details)) => {
            if details.listeners.is_empty() {
                rows.push(("  No listeners".to_string(), "".to_string()));
            } else {
                for l in &details.listeners {
                    let port = l.port.map(|p| p.to_string()).unwrap_or_else(|| "-".to_string());
                    rows.push((format!("{}:{}", l.protocol, port), String::new()));
                    if let Some(policy) = &l.ssl_policy {
                        rows.push(("  SSL Policy".to_string(), policy.clone()));
                    }
                    if l.certificate_count > 0 {
                        rows.push((
                            "  Certificates".to_string(),
                            l.certificate_count.to_string(),
                        ));
                    }
                    // Non-default rules first (most specific routing), then the
                    // default action as the catch-all at the bottom.
                    for rule in &l.rules {
                        rows.push((
                            format!("  [{}]", rule.priority),
                            rule.action.clone(),
                        ));
                        for cond in &rule.conditions {
                            rows.push((format!("      if {}", cond), "".to_string()));
                        }
                    }
                    if !l.default_action.is_empty() {
                        rows.push(("  default".to_string(), l.default_action.clone()));
                    }
                    rows.push(("".to_string(), "".to_string()));
                }
            }
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn lb_attributes_lines(state: Option<&crate::lazy::Lazy<crate::aws::services::elb::LbDetails>>) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading attributes…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(details)) => {
            if details.attributes.is_empty() {
                rows.push(("  No attributes".to_string(), "".to_string()));
            } else {
                rows.extend(lb_key_setting_rows(&details.attributes));
                rows.extend(raw_attribute_rows(&details.attributes));
            }
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn lb_tags_lines(lb: &LoadBalancer) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    if lb.tags.is_empty() {
        rows.push(("  No tags".to_string(), "".to_string()));
    } else {
        let mut sorted: Vec<(&String, &String)> = lb.tags.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        for (key, value) in sorted {
            rows.push((format!("  {}", key), value.clone()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

// ── Target Group split pane ───────────────────────────────────────────────

pub(super) fn render_target_group_split(app: &App, tg: &TargetGroup, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 5, "");

    let mut block = theme::pane_block("Target Group", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_target_group_header_lines(tg);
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
    render_target_group_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_target_group_header_lines(tg: &TargetGroup) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            tg.name.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::raw(""));
    lines.push(header_kv("Protocol", &tg.target_display()));
    lines.push(header_kv("Target Type", &tg.target_type));

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_target_group_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::elb::TARGET_GROUP_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn target_group_section_lines(
    tg: &TargetGroup,
    section: TargetGroupDetailSection,
    health_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::elb::TargetHealthEntry>>>,
    attributes_state: Option<&crate::lazy::Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    match section {
        TargetGroupDetailSection::Overview => target_group_overview_rows(tg, health_state),
        TargetGroupDetailSection::Health => target_group_health_lines(health_state),
        TargetGroupDetailSection::Config => target_group_config_lines(tg),
        TargetGroupDetailSection::Attributes => target_group_attributes_lines(attributes_state),
        TargetGroupDetailSection::Tags => target_group_tags_lines(tg),
    }
}

/// Look up one raw ELB attribute by its dotted key.
fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// `86400` → `86400s (1d)`: the attribute's own unit, plus the reading.
fn secs_label(v: &str) -> String {
    match v.parse::<u64>() {
        Ok(s) if s >= 86_400 && s % 86_400 == 0 => format!("{s}s ({}d)", s / 86_400),
        Ok(s) if s >= 3_600 && s % 3_600 == 0 => format!("{s}s ({}h)", s / 3_600),
        Ok(s) if s >= 60 && s % 60 == 0 => format!("{s}s ({}m)", s / 60),
        _ => format!("{v}s"),
    }
}

fn on_off(v: &str) -> String {
    match v {
        "true" => "✓ enabled".to_string(),
        "false" => "disabled".to_string(),
        other => other.to_string(),
    }
}

/// The settings people look for on a load balancer, by name, above the raw
/// dotted-key list (which stays, for everything else).
fn lb_key_setting_rows(attrs: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows = vec![("Key Settings".to_string(), String::new())];
    if let Some(v) = attr(attrs, "deletion_protection.enabled") {
        rows.push(("  Deletion Protection".to_string(), on_off(v)));
    }
    if let Some(v) = attr(attrs, "load_balancing.cross_zone.enabled") {
        rows.push(("  Cross-Zone".to_string(), on_off(v)));
    }
    if let Some(v) = attr(attrs, "idle_timeout.timeout_seconds") {
        rows.push(("  Idle Timeout".to_string(), secs_label(v)));
    }
    // ALBs also write connection and health-check logs, each to its own
    // bucket/prefix (#451). The `s3://` value jumps to the bucket.
    for (label, kind) in [
        ("Access Logs", "access_logs"),
        ("Connection Logs", "connection_logs"),
        ("Health Check Logs", "health_check_logs"),
    ] {
        let key = |f: &str| format!("{kind}.s3.{f}");
        match (attr(attrs, &key("enabled")), attr(attrs, &key("bucket"))) {
            (Some("true"), Some(b)) => {
                let prefix = attr(attrs, &key("prefix")).unwrap_or_default();
                rows.push((format!("  {label}"), format!("✓ s3://{b}/{prefix}")));
            }
            (Some(v), _) => rows.push((format!("  {label}"), on_off(v))),
            _ => {}
        }
    }
    if rows.len() == 1 {
        return Vec::new();
    }
    rows.push((String::new(), String::new()));
    rows
}

/// The target group's routing behaviour — stickiness, drain time, algorithm,
/// slow start — by name, above the raw list.
fn tg_key_setting_rows(attrs: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows = vec![("Key Settings".to_string(), String::new())];
    if let Some(v) = attr(attrs, "stickiness.enabled") {
        let label = if v == "true" {
            let kind = attr(attrs, "stickiness.type").unwrap_or("lb_cookie");
            let duration = match kind {
                "app_cookie" => attr(attrs, "stickiness.app_cookie.duration_seconds"),
                "source_ip" | "source_ip_dest_ip" | "source_ip_dest_ip_proto" => None,
                _ => attr(attrs, "stickiness.lb_cookie.duration_seconds"),
            };
            let cookie = attr(attrs, "stickiness.app_cookie.cookie_name")
                .filter(|_| kind == "app_cookie")
                .map(|c| format!(" ({c})"))
                .unwrap_or_default();
            match duration {
                Some(d) => format!("✓ {kind}{cookie}, {}", secs_label(d)),
                None => format!("✓ {kind}{cookie}"),
            }
        } else {
            "off".to_string()
        };
        rows.push(("  Stickiness".to_string(), label));
    }
    if let Some(v) = attr(attrs, "deregistration_delay.timeout_seconds") {
        rows.push(("  Deregistration Delay".to_string(), secs_label(v)));
    }
    if let Some(v) = attr(attrs, "load_balancing.algorithm.type") {
        rows.push(("  Algorithm".to_string(), v.to_string()));
    }
    if let Some(v) = attr(attrs, "slow_start.duration_seconds") {
        let label = if v == "0" { "off".to_string() } else { secs_label(v) };
        rows.push(("  Slow Start".to_string(), label));
    }
    if rows.len() == 1 {
        return Vec::new();
    }
    rows.push((String::new(), String::new()));
    rows
}

/// Every attribute as AWS names it, under its own heading.
fn raw_attribute_rows(attrs: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows = vec![("All Attributes".to_string(), String::new())];
    rows.extend(attrs.iter().map(|(k, v)| (format!("  {k}"), v.clone())));
    rows
}

pub(super) fn target_group_attributes_lines(
    state: Option<&crate::lazy::Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading attributes…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(attributes)) => {
            if attributes.is_empty() {
                rows.push(("  No attributes".to_string(), "".to_string()));
            } else {
                rows.extend(tg_key_setting_rows(attributes));
                rows.extend(raw_attribute_rows(attributes));
            }
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

/// Targets, load balancers and problem reasons the Overview lists before
/// pointing at the tab that has them all.
const TG_OVERVIEW_TARGETS: usize = 8;
const TG_OVERVIEW_LBS: usize = 4;
const TG_OVERVIEW_PROBLEMS: usize = 3;

/// The Health tab's table heading and its rule (plain content lines).
fn target_health_table_header() -> [(String, String); 2] {
    [
        (format!(" {:<22}  {:>5}  {:<12}  {:<11}", "Target", "Port", "Zone", "State"), String::new()),
        (
            format!(" {}  {}  {}  {}", "─".repeat(22), "─".repeat(5), "─".repeat(12), "─".repeat(11)),
            String::new(),
        ),
    ]
}

/// One registered target as a table line, shared by Overview and Health so
/// the two can't drift. The id stays in the text, so ⏎ jumps an instance.
fn target_health_line(e: &crate::aws::services::elb::TargetHealthEntry) -> (String, String) {
    let port = e.port.map(|p| p.to_string()).unwrap_or_else(|| "-".to_string());
    let zone = e.availability_zone.clone().unwrap_or_else(|| "-".to_string());
    (format!(" {:<22}  {:>5}  {:<12}  {:<11}", e.target_id, port, zone, e.state), String::new())
}

/// The health check in a line: `HTTP /health :traffic-port every 30s, 5/2`
/// (healthy/unhealthy thresholds), then the success codes.
fn health_check_summary(tg: &TargetGroup) -> String {
    if !tg.health_check_enabled {
        return "disabled".to_string();
    }
    let mut s = if tg.health_check_protocol.is_empty() { tg.protocol.clone() } else { tg.health_check_protocol.clone() };
    if let Some(path) = tg.health_check_path.as_deref().filter(|p| !p.is_empty()) {
        s.push_str(&format!(" {path}"));
    }
    if let Some(port) = tg.health_check_port.as_deref().filter(|p| !p.is_empty()) {
        s.push_str(&format!(" :{port}"));
    }
    if let Some(i) = tg.health_check_interval_secs {
        s.push_str(&format!(" every {i}s"));
    }
    if let (Some(h), Some(u)) = (tg.healthy_threshold, tg.unhealthy_threshold) {
        s.push_str(&format!(", {h}/{u}"));
    }
    if let Some(m) = tg.matcher.as_deref().filter(|m| !m.is_empty()) {
        s.push_str(&format!(", codes {m}"));
    }
    let s = s.trim().to_string();
    if s.is_empty() { "—".to_string() } else { s }
}

/// `3 healthy · 1 unhealthy · 1 draining`: healthy always first (a `0
/// healthy` is the news), then the other states in the order they appear.
fn target_state_counts(entries: &[crate::aws::services::elb::TargetHealthEntry]) -> String {
    let mut counts: Vec<(&str, usize)> = vec![("healthy", 0)];
    for e in entries {
        match counts.iter_mut().find(|(s, _)| *s == e.state) {
            Some((_, n)) => *n += 1,
            None => counts.push((e.state.as_str(), 1)),
        }
    }
    counts.iter().map(|(s, n)| format!("{n} {s}")).collect::<Vec<_>>().join(" · ")
}

/// Targets AWS isn't sending traffic to for a reason someone should read,
/// folded by state + reason so fifty failing instances are one line.
/// `initial` and `draining` are passing states (registering, leaving).
fn target_problem_rows(entries: &[crate::aws::services::elb::TargetHealthEntry]) -> Vec<(String, String)> {
    let mut groups: Vec<(&str, String, Vec<&str>)> = Vec::new();
    for e in entries.iter().filter(|e| !matches!(e.state.as_str(), "healthy" | "initial" | "draining")) {
        let why = e
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .or_else(|| e.reason.clone())
            .unwrap_or_else(|| "no reason given".to_string());
        match groups.iter_mut().find(|(s, w, _)| *s == e.state && *w == why) {
            Some((_, _, ids)) => ids.push(&e.target_id),
            None => groups.push((&e.state, why, vec![&e.target_id])),
        }
    }
    let mut rows: Vec<(String, String)> = groups
        .iter()
        .take(TG_OVERVIEW_PROBLEMS)
        .map(|(state, why, ids)| {
            let who = match ids.as_slice() {
                [one] => one.to_string(),
                many => format!("{} targets", many.len()),
            };
            (format!("  ⚠ {who} {state} — {why}"), String::new())
        })
        .collect();
    if groups.len() > TG_OVERVIEW_PROBLEMS {
        rows.push((
            String::new(),
            format!("· {} more reasons — 2 Health", groups.len() - TG_OVERVIEW_PROBLEMS),
        ));
    }
    rows
}

/// A load balancer's name, from its ARN (`…:loadbalancer/app/NAME/hash`).
fn lb_name_from_arn(arn: &str) -> &str {
    arn.rsplit('/').nth(1).unwrap_or(arn)
}

fn target_group_overview_rows(
    tg: &TargetGroup,
    health: Option<&crate::lazy::Lazy<Vec<crate::aws::services::elb::TargetHealthEntry>>>,
) -> Vec<(String, String)> {
    let or_dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
    // The header repeats the name, but only a body row can be copied with
    // `y` from here.
    let mut rows = vec![
        ("Target Group ARN".to_string(), tg.arn.clone()),
        ("Name".to_string(), or_dash(&tg.name)),
    ];
    let protocol = match &tg.protocol_version {
        Some(v) if !v.is_empty() => format!("{} ({v})", tg.target_display()),
        _ => tg.target_display(),
    };
    rows.push(("Protocol".to_string(), or_dash(&protocol)));
    rows.push(("Target Type".to_string(), or_dash(&tg.target_type)));
    if let Some(vpc) = tg.vpc_id.as_deref().filter(|v| !v.is_empty()) {
        rows.push(("VPC".to_string(), vpc.to_string()));
    }

    rows.push((String::new(), String::new()));
    rows.push(("Health".to_string(), String::new()));
    let entries = match health {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("Targets".to_string(), "Loading…".to_string()));
            None
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            None
        }
        Some(crate::lazy::Lazy::Loaded(list)) if list.is_empty() => {
            rows.push(("Targets".to_string(), "none registered".to_string()));
            None
        }
        Some(crate::lazy::Lazy::Loaded(list)) => {
            rows.push(("Targets".to_string(), target_state_counts(list)));
            rows.extend(target_problem_rows(list));
            Some(list)
        }
    };
    rows.push(("Check".to_string(), health_check_summary(tg)));

    rows.push((String::new(), String::new()));
    rows.push((format!("Load Balancers ({})", tg.load_balancer_arns.len()), String::new()));
    if tg.load_balancer_arns.is_empty() {
        rows.push((String::new(), "Not attached to a load balancer".to_string()));
    }
    // The full ARN in the value is the Enter-able jump (arn_jump_target).
    rows.extend(
        tg.load_balancer_arns
            .iter()
            .take(TG_OVERVIEW_LBS)
            .map(|arn| (lb_name_from_arn(arn).to_string(), arn.clone())),
    );
    if tg.load_balancer_arns.len() > TG_OVERVIEW_LBS {
        rows.push((
            String::new(),
            format!("· {} more — 3 Config", tg.load_balancer_arns.len() - TG_OVERVIEW_LBS),
        ));
    }

    if let Some(list) = entries {
        rows.push((String::new(), String::new()));
        rows.push((format!("Registered Targets ({})", list.len()), String::new()));
        rows.extend(target_health_table_header());
        rows.extend(list.iter().take(TG_OVERVIEW_TARGETS).map(target_health_line));
        if list.len() > TG_OVERVIEW_TARGETS {
            rows.push((String::new(), format!("· {} more — 2 Health", list.len() - TG_OVERVIEW_TARGETS)));
        }
    }
    rows
}

pub(super) fn target_group_health_lines(health_state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::elb::TargetHealthEntry>>>) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    match health_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading target health…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(entries)) => {
            if entries.is_empty() {
                rows.push(("  No registered targets".to_string(), "".to_string()));
            } else {
                let healthy = entries.iter().filter(|e| e.state == "healthy").count();
                rows.push((
                    "Summary".to_string(),
                    format!("{}/{} healthy", healthy, entries.len()),
                ));
                rows.push(("".to_string(), "".to_string()));

                rows.extend(target_health_table_header());
                for e in entries {
                    rows.push(target_health_line(e));
                    if e.state != "healthy" {
                        if let Some(reason) = &e.reason {
                            rows.push((format!("    reason: {}", reason), "".to_string()));
                        }
                        if let Some(desc) = &e.description {
                            rows.push((format!("    {}", desc), "".to_string()));
                        }
                    }
                }
            }
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn target_group_config_lines(tg: &TargetGroup) -> Vec<(String, String)> {
    let mut rows = vec![];

    rows.push(("Name".to_string(), tg.name.clone()));
    rows.push(("Protocol".to_string(), tg.target_display()));
    rows.push(("Target Type".to_string(), tg.target_type.clone()));
    if let Some(pv) = &tg.protocol_version {
        rows.push(("Protocol Version".to_string(), pv.clone()));
    }
    if let Some(vpc) = &tg.vpc_id {
        rows.push(("VPC".to_string(), vpc.clone()));
    }

    rows.push(("".to_string(), "".to_string()));
    rows.push(("Health Check".to_string(), "".to_string()));
    rows.push((
        "  Enabled".to_string(),
        if tg.health_check_enabled { "Yes".to_string() } else { "No".to_string() },
    ));
    if !tg.health_check_protocol.is_empty() {
        rows.push(("  Protocol".to_string(), tg.health_check_protocol.clone()));
    }
    if let Some(port) = &tg.health_check_port {
        rows.push(("  Port".to_string(), port.clone()));
    }
    if let Some(path) = &tg.health_check_path {
        rows.push(("  Path".to_string(), path.clone()));
    }
    if let Some(interval) = tg.health_check_interval_secs {
        rows.push(("  Interval".to_string(), format!("{}s", interval)));
    }
    if let Some(timeout) = tg.health_check_timeout_secs {
        rows.push(("  Timeout".to_string(), format!("{}s", timeout)));
    }
    if let Some(h) = tg.healthy_threshold {
        rows.push(("  Healthy Threshold".to_string(), h.to_string()));
    }
    if let Some(u) = tg.unhealthy_threshold {
        rows.push(("  Unhealthy Threshold".to_string(), u.to_string()));
    }
    if let Some(matcher) = &tg.matcher {
        rows.push(("  Success Codes".to_string(), matcher.clone()));
    }

    if !tg.load_balancer_arns.is_empty() {
        rows.push(("".to_string(), "".to_string()));
        rows.push((
            "Load Balancers".to_string(),
            format!("{} attached", tg.load_balancer_arns.len()),
        ));
        for arn in &tg.load_balancer_arns {
            let name = lb_name_from_arn(arn);
            // Carry the full ARN in the value so the row is an Enter-able jump
            // anchor to the Load Balancers tab (resolved by arn_jump_target).
            rows.push((format!("  {}", name), arn.clone()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn target_group_tags_lines(tg: &TargetGroup) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];

    if tg.tags.is_empty() {
        rows.push(("  No tags".to_string(), "".to_string()));
    } else {
        let mut sorted: Vec<(&String, &String)> = tg.tags.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        for (key, value) in sorted {
            rows.push((format!("  {}", key), value.clone()));
        }
    }

    rows.push(("".to_string(), "".to_string()));
    rows
}

#[cfg(test)]
mod log_setting_tests {
    use super::*;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_string(), v.to_string())
    }

    #[test]
    fn access_connection_and_health_check_logs_read_as_s3_uris() {
        let attrs = vec![
            kv("access_logs.s3.enabled", "true"),
            kv("access_logs.s3.bucket", "acme-alb-logs"),
            kv("access_logs.s3.prefix", "web"),
            kv("connection_logs.s3.enabled", "false"),
            kv("health_check_logs.s3.enabled", "true"),
            kv("health_check_logs.s3.bucket", "acme-hc"),
        ];
        let rows = lb_key_setting_rows(&attrs);
        assert!(rows.contains(&kv("  Access Logs", "✓ s3://acme-alb-logs/web")), "{rows:?}");
        assert!(rows.contains(&kv("  Connection Logs", &on_off("false"))));
        assert!(rows.contains(&kv("  Health Check Logs", "✓ s3://acme-hc/")));
    }
}
