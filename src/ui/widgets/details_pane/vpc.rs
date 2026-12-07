use super::*;

// ── Subnet Split Pane ─────────────────────────────────────────────────────────

pub(super) fn render_subnet_split(app: &App, subnet: &Subnet, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");

    let mut block = theme::pane_block("Subnet", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_subnet_header_lines(subnet);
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
    render_subnet_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_subnet_header_lines(subnet: &Subnet) -> Vec<Line<'static>> {
    let state_color = match subnet.state.as_str() {
        "available" => theme::success(),
        "pending" => theme::warning(),
        _ => crate::ui::theme::text_muted(),
    };
    let state_dot = match subnet.state.as_str() {
        "available" => "● ",
        _ => "◌ ",
    };
    let name = subnet
        .tags
        .get("Name")
        .map(|s| s.as_str())
        .unwrap_or(&subnet.subnet_id);

    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            name.to_string(),
            Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(subnet.subnet_id.clone(), Style::default().fg(theme::text_dim())),
        Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
        Span::styled(state_dot.to_string(), Style::default().fg(state_color)),
        Span::styled(
            subnet.state.clone(),
            Style::default().fg(state_color).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
        Span::styled(subnet.availability_zone.clone(), Style::default().fg(theme::aws_orange())),
    ]));

    lines.push(Line::raw(""));
    lines.push(header_kv("VPC", &subnet.vpc_id));
    lines.push(header_kv("CIDR", &subnet.cidr_block));
    lines.push(header_kv("Available IPs", &subnet.available_ip_count.to_string()));
    if subnet.default_for_az {
        lines.push(header_kv("Default for AZ", "Yes"));
    }
    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_subnet_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(app, area, frame, &descriptor_tabs(app, &crate::aws::services::vpc::SUBNET_SECTIONS));
}

/// Render a list of route-table entries as a fixed-width Destination / Target
/// / State / Origin table. Shared by the Route Table pane and the Subnet's
/// Routes section. Built-in (local) routes sort first.
/// Routes in the order every route table renders them: the built-in
/// `local` route first, then the rest as AWS returned them.
fn sorted_routes(routes: &[RouteEntry]) -> Vec<&RouteEntry> {
    let mut sorted: Vec<&RouteEntry> = routes.iter().collect();
    sorted.sort_by_key(|r| if r.origin == "Built-in" { 0 } else { 1 });
    sorted
}

fn route_table_header() -> (String, String) {
    (format!("  {:<26}  {:<26}  {:<12}  {}", "Destination", "Target", "State", "Origin"), String::new())
}

/// One route as a fixed-width table line (a plain content line; the
/// target's id stays Enter-jumpable).
fn route_line(route: &RouteEntry) -> (String, String) {
    (
        format!("  {:<26}  {:<26}  {:<12}  {}", route.destination, route.target, route.state, route.origin),
        String::new(),
    )
}

pub(super) fn route_rows(routes: &[RouteEntry]) -> Vec<(String, String)> {
    if routes.is_empty() {
        return vec![(String::new(), "No routes".to_string())];
    }
    let mut rows = vec![route_table_header()];
    rows.push((
        format!("  {:<26}  {:<26}  {:<12}  {}", "──────────────────────────", "──────────────────────────", "────────────", "────────────"),
        "".to_string(),
    ));
    rows.extend(sorted_routes(routes).into_iter().map(route_line));
    rows
}

pub fn subnet_section_lines(
    subnet: &Subnet,
    section: SubnetDetailSection,
    route_table: Option<&RouteTable>,
) -> Vec<(String, String)> {
    match section {
        SubnetDetailSection::Overview => {
            let mut rows = vec![
                ("  Subnet ID".to_string(), subnet.subnet_id.clone()),
                ("  VPC ID".to_string(), subnet.vpc_id.clone()),
                ("  CIDR Block".to_string(), subnet.cidr_block.clone()),
                ("  Availability Zone".to_string(), subnet.availability_zone.clone()),
                ("  Available IPs".to_string(), subnet.available_ip_count.to_string()),
                ("  State".to_string(), subnet.state.clone()),
                (
                    "  Default for AZ".to_string(),
                    if subnet.default_for_az { "Yes" } else { "No" }.to_string(),
                ),
                (
                    "  Auto-assign Public IP".to_string(),
                    if subnet.map_public_ip { "Yes" } else { "No" }.to_string(),
                ),
            ];
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        SubnetDetailSection::Network => {
            let mut rows = vec![
                (
                    "  Auto-assign Public IPv4".to_string(),
                    if subnet.map_public_ip { "✓ Enabled" } else { "✗ Disabled" }.to_string(),
                ),
                (
                    "  Assign IPv6 on Creation".to_string(),
                    if subnet.assign_ipv6_on_creation { "✓ Enabled" } else { "✗ Disabled" }
                        .to_string(),
                ),
                (
                    "  DNS64".to_string(),
                    if subnet.enable_dns64 { "✓ Enabled" } else { "✗ Disabled" }.to_string(),
                ),
                (
                    "  IPv6 Native".to_string(),
                    if subnet.ipv6_native { "Yes" } else { "No" }.to_string(),
                ),
            ];
            rows.push(("".to_string(), "".to_string()));
            if subnet.ipv6_cidr_blocks.is_empty() {
                rows.push(("  IPv6 CIDRs".to_string(), "None".to_string()));
            } else {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("IPv6 CIDR Blocks".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                for cidr in &subnet.ipv6_cidr_blocks {
                    rows.push((format!("  {}", cidr), "".to_string()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        SubnetDetailSection::Routes => {
            let mut rows = vec![];
            match route_table {
                Some(rt) => {
                    let explicit = rt.associations.iter().any(|a| {
                        a.subnet_id.as_deref() == Some(subnet.subnet_id.as_str())
                    });
                    // rtb- id is a jump target (Enter/gd → Route Tables sub-tab).
                    rows.push(("  Route Table".to_string(), rt.route_table_id.clone()));
                    rows.push((
                        "  Association".to_string(),
                        if explicit {
                            "Explicit".to_string()
                        } else {
                            "Main (implicit default)".to_string()
                        },
                    ));
                    rows.push(("".to_string(), "".to_string()));
                    rows.push(("Routes".to_string(), "".to_string()));
                    rows.push(("".to_string(), "".to_string()));
                    rows.extend(route_rows(&rt.routes));
                }
                None => {
                    rows.push((
                        "  Route Table".to_string(),
                        "Not resolved (load the Route Tables sub-tab)".to_string(),
                    ));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        SubnetDetailSection::Tags => {
            let mut rows = vec![];
            if subnet.tags.is_empty() {
                rows.push((String::new(), "No tags".to_string()));
            } else {
                let mut sorted: Vec<_> = subnet.tags.iter().collect();
                sorted.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── Route Table Split Pane ────────────────────────────────────────────────────

pub(super) fn render_route_table_split(app: &App, rt: &RouteTable, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");

    let mut block = theme::pane_block("Route Table", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_route_table_header_lines(rt);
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
    render_route_table_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_route_table_header_lines(rt: &RouteTable) -> Vec<Line<'static>> {
    let name = rt.tags.get("Name").map(|s| s.as_str()).unwrap_or(&rt.route_table_id);

    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            name.to_string(),
            Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
        ),
    ]));

    let mut id_line = vec![
        Span::raw("  "),
        Span::styled(rt.route_table_id.clone(), Style::default().fg(theme::text_dim())),
    ];
    if rt.is_main {
        id_line.push(Span::styled("  ·  ", Style::default().fg(theme::text_dim())));
        id_line.push(Span::styled(
            "MAIN",
            Style::default().fg(theme::aws_orange()).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(id_line));

    lines.push(Line::raw(""));
    lines.push(header_kv("VPC", &rt.vpc_id));
    lines.push(Line::raw(""));
    lines
}

/// Routes, and subnets, the Overview lists before pointing at the tab
/// that has them all.
const ROUTE_TABLE_OVERVIEW_ROWS: usize = 8;
/// Blackhole routes the Overview warns about one by one.
const ROUTE_TABLE_BLACKHOLE_ROWS: usize = 3;

/// What a default route (`0.0.0.0/0` / `::/0`) sends traffic to, in a
/// line — whether subnets on this table are public, private or neither.
fn default_route_effect(route: Option<&RouteEntry>, ipv6: bool) -> String {
    let Some(r) = route else {
        return if ipv6 {
            "none — no IPv6 internet route".to_string()
        } else {
            "none — isolated: no internet route".to_string()
        };
    };
    if r.state == "blackhole" {
        return format!("⚠ {} — blackhole, the target is gone", r.target);
    }
    let t = r.target.as_str();
    let what = if t.starts_with("igw-") {
        "public: direct internet access"
    } else if t.starts_with("eigw-") {
        "outbound only (egress-only internet gateway)"
    } else if t.starts_with("nat-") {
        "private: outbound only, via NAT"
    } else if t.starts_with("tgw-") {
        "via transit gateway"
    } else if t.starts_with("pcx-") {
        "via VPC peering"
    } else if t.starts_with("vgw-") {
        "via VPN gateway"
    } else if t.starts_with("vpce-") {
        "via gateway load balancer endpoint"
    } else if t.starts_with("eni-") || t.starts_with("i-") {
        "via an appliance (instance / ENI)"
    } else {
        return t.to_string();
    };
    format!("{t} — {what}")
}

fn route_table_overview_rows(rt: &RouteTable) -> Vec<(String, String)> {
    let mut rows = vec![
        ("Route Table ID".to_string(), rt.route_table_id.clone()),
        ("VPC".to_string(), if rt.vpc_id.is_empty() { "—".to_string() } else { rt.vpc_id.clone() }),
        (
            "Main".to_string(),
            if rt.is_main {
                "✓ yes — subnets with no table of their own use it".to_string()
            } else {
                "no".to_string()
            },
        ),
    ];

    // Routing: where the internet-bound traffic goes, then what's broken.
    let default = |dest: &str| rt.routes.iter().find(|r| r.destination == dest);
    rows.push((String::new(), String::new()));
    rows.push(("Routing".to_string(), String::new()));
    rows.push(("IPv4 default".to_string(), default_route_effect(default("0.0.0.0/0"), false)));
    let has_ipv6 = rt.routes.iter().any(|r| r.destination.contains(':'));
    if has_ipv6 {
        rows.push(("IPv6 default".to_string(), default_route_effect(default("::/0"), true)));
    }
    // AWS caps propagating VGWs per table at 5, so no cap needed here.
    for v in &rt.propagating_vgws {
        rows.push(("Propagates from".to_string(), v.clone()));
    }
    let blackholes: Vec<&RouteEntry> = rt.routes.iter().filter(|r| r.state == "blackhole").collect();
    for r in blackholes.iter().take(ROUTE_TABLE_BLACKHOLE_ROWS) {
        rows.push((format!("  ⚠ blackhole  {} → {} (target gone)", r.destination, r.target), String::new()));
    }
    if blackholes.len() > ROUTE_TABLE_BLACKHOLE_ROWS {
        let more = blackholes.len() - ROUTE_TABLE_BLACKHOLE_ROWS;
        rows.push((
            String::new(),
            format!("· {more} more blackhole route{} — 2 Routes", if more == 1 { "" } else { "s" }),
        ));
    }

    rows.push((String::new(), String::new()));
    rows.push((
        format!("Routes ({})", rt.routes.len()),
        String::new(),
    ));
    if rt.routes.is_empty() {
        rows.push((String::new(), "No routes".to_string()));
    } else {
        rows.push(route_table_header());
        rows.extend(sorted_routes(&rt.routes).into_iter().take(ROUTE_TABLE_OVERVIEW_ROWS).map(route_line));
        if rt.routes.len() > ROUTE_TABLE_OVERVIEW_ROWS {
            rows.push((String::new(), format!("· {} more — 2 Routes", rt.routes.len() - ROUTE_TABLE_OVERVIEW_ROWS)));
        }
    }

    // subnet-/igw-/vgw- ids are Enter-jumpable via the generic resource_jump_target.
    let subnets: Vec<&String> = rt.associations.iter().filter_map(|a| a.subnet_id.as_ref()).collect();
    let gateways: Vec<&String> = rt.associations.iter().filter_map(|a| a.gateway_id.as_ref()).collect();
    rows.push((String::new(), String::new()));
    rows.push((format!("Subnets ({})", subnets.len()), String::new()));
    if rt.is_main {
        rows.push((String::new(), "Also every subnet with no explicit association".to_string()));
    } else if subnets.is_empty() {
        rows.push((String::new(), "Not associated with any subnet".to_string()));
    }
    rows.extend(subnets.iter().take(ROUTE_TABLE_OVERVIEW_ROWS).map(|s| (format!("  {s}"), String::new())));
    if subnets.len() > ROUTE_TABLE_OVERVIEW_ROWS {
        rows.push((String::new(), format!("· {} more — 3 Associations", subnets.len() - ROUTE_TABLE_OVERVIEW_ROWS)));
    }
    // Edge associations: one per IGW/VGW at most, so a handful at worst.
    if !gateways.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push(("Edge Associations".to_string(), String::new()));
        rows.extend(gateways.iter().map(|g| ("Gateway".to_string(), g.to_string())));
    }
    rows
}

pub(super) fn render_route_table_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(app, area, frame, &descriptor_tabs(app, &crate::aws::services::vpc::ROUTE_TABLE_SECTIONS));
}

pub fn route_table_section_lines(
    rt: &RouteTable,
    section: RouteTableDetailSection,
) -> Vec<(String, String)> {
    match section {
        RouteTableDetailSection::Overview => route_table_overview_rows(rt),
        RouteTableDetailSection::Routes => {
            let mut rows = route_rows(&rt.routes);
            if !rt.propagating_vgws.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("VGW Route Propagation".to_string(), "".to_string()));
                for v in &rt.propagating_vgws {
                    rows.push(("  Propagating VGW".to_string(), v.clone()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        RouteTableDetailSection::Associations => {
            let mut rows = vec![];
            let subnet_assocs: Vec<_> =
                rt.associations.iter().filter(|a| a.subnet_id.is_some()).collect();
            if rt.is_main {
                rows.push((String::new(), "Main table — implicitly associated with every subnet that has no explicit association".to_string()));
            }
            if subnet_assocs.is_empty() {
                if !rt.is_main {
                    rows.push((String::new(), "Not associated with any subnet".to_string()));
                }
            } else {
                rows.push((
                    format!("  {:<26}  {}", "Subnet ID", "State"),
                    "".to_string(),
                ));
                rows.push((
                    format!("  {:<26}  {}", "──────────────────────────", "──────────────"),
                    "".to_string(),
                ));
                for assoc in subnet_assocs {
                    if let Some(subnet_id) = &assoc.subnet_id {
                        rows.push((
                            format!("  {:<26}  {}", subnet_id, assoc.state),
                            "".to_string(),
                        ));
                    }
                }
            }
            // Edge associations — the table serves an IGW/VGW (ingress
            // routing) instead of a subnet. Key-value rows so the gateway
            // ids stay Enter-jumpable.
            let edge_assocs: Vec<_> = rt
                .associations
                .iter()
                .filter(|a| a.gateway_id.is_some())
                .collect();
            if !edge_assocs.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Edge Associations".to_string(), "".to_string()));
                for a in edge_assocs {
                    if let Some(g) = &a.gateway_id {
                        let val = if a.state == "associated" {
                            g.clone()
                        } else {
                            format!("{} — ⚠ {}", g, a.state)
                        };
                        rows.push(("  Gateway".to_string(), val));
                    }
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        RouteTableDetailSection::Tags => {
            let mut rows = vec![];
            if rt.tags.is_empty() {
                rows.push((String::new(), "No tags".to_string()));
            } else {
                let mut sorted: Vec<_> = rt.tags.iter().collect();
                sorted.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── Network ACL Split Pane ────────────────────────────────────────────────────

pub(super) fn render_network_acl_split(app: &App, acl: &NetworkAcl, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 5, "");

    let mut block = theme::pane_block("Network ACL", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_network_acl_header_lines(acl);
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
    render_network_acl_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_network_acl_header_lines(acl: &NetworkAcl) -> Vec<Line<'static>> {
    let name = acl.tags.get("Name").map(|s| s.as_str()).unwrap_or(&acl.acl_id);

    let mut lines: Vec<Line<'static>> = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            name.to_string(),
            Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
        ),
    ]));

    let mut id_line = vec![
        Span::raw("  "),
        Span::styled(acl.acl_id.clone(), Style::default().fg(theme::text_dim())),
    ];
    if acl.is_default {
        id_line.push(Span::styled("  ·  ", Style::default().fg(theme::text_dim())));
        id_line.push(Span::styled(
            "DEFAULT",
            Style::default().fg(theme::aws_orange()).add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(id_line));

    lines.push(Line::raw(""));
    lines.push(header_kv("VPC", &acl.vpc_id));
    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_network_acl_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(app, area, frame, &descriptor_tabs(app, &crate::aws::services::vpc::NETWORK_ACL_SECTIONS));
}

/// The ACL's rule number AWS gives the implicit catch-all entry, drawn
/// `*` as the console (and the `N` lens) do.
const NACL_CATCH_ALL: i32 = 32767;
/// Rules each way, and subnets, the Overview lists before pointing at
/// the tab that has them all.
const NACL_OVERVIEW_ROWS: usize = 8;

fn acl_table_header() -> (String, String) {
    (format!("  {:>5}  {:<9}  {:<10}  {:<22}  {}", "Rule", "Action", "Protocol", "CIDR", "Ports"), String::new())
}

/// One entry as a fixed-width table line (a plain content line).
fn acl_entry_line(e: &crate::aws::services::vpc::AclEntry) -> (String, String) {
    let action = if e.action == "allow" { "✓ ALLOW" } else { "✗ DENY" };
    let rule = if e.rule_number == NACL_CATCH_ALL { "*".to_string() } else { e.rule_number.to_string() };
    (format!("  {:>5}  {:<9}  {:<10}  {:<22}  {}", rule, action, e.protocol, e.cidr, e.port_range), String::new())
}

/// What one direction does, in a line: rules are evaluated lowest number
/// first and the first match wins, so a first rule covering all traffic
/// from everywhere decides everything.
fn acl_effect(entries: &[crate::aws::services::vpc::AclEntry]) -> String {
    let everywhere = |e: &&crate::aws::services::vpc::AclEntry| {
        e.protocol == "All" && matches!(e.cidr.as_str(), "0.0.0.0/0" | "::/0")
    };
    match entries.first().filter(everywhere) {
        Some(e) if e.rule_number != NACL_CATCH_ALL && e.action == "allow" => {
            format!("allows all traffic (rule {})", e.rule_number)
        }
        Some(_) if entries.iter().all(|e| e.rule_number == NACL_CATCH_ALL) => "denies all traffic (no rules)".to_string(),
        Some(e) if e.action != "allow" => format!("denies all traffic (rule {})", e.rule_number),
        _ => {
            let custom: Vec<_> = entries.iter().filter(|e| e.rule_number != NACL_CATCH_ALL).collect();
            let allow = custom.iter().filter(|e| e.action == "allow").count();
            format!("{allow} allow · {} deny, then deny the rest — first match wins", custom.len() - allow)
        }
    }
}

fn network_acl_overview_rows(acl: &NetworkAcl) -> Vec<(String, String)> {
    let mut rows = vec![
        ("ACL ID".to_string(), acl.acl_id.clone()),
        ("VPC".to_string(), if acl.vpc_id.is_empty() { "—".to_string() } else { acl.vpc_id.clone() }),
        (
            "Default".to_string(),
            if acl.is_default {
                "✓ yes — subnets with no ACL of their own use it".to_string()
            } else {
                "no".to_string()
            },
        ),
    ];

    rows.push((String::new(), String::new()));
    rows.push(("Effect".to_string(), String::new()));
    rows.push(("Inbound".to_string(), acl_effect(&acl.inbound_entries)));
    rows.push(("Outbound".to_string(), acl_effect(&acl.outbound_entries)));

    for (label, entries, key) in [("Inbound", &acl.inbound_entries, '2'), ("Outbound", &acl.outbound_entries, '3')] {
        rows.push((String::new(), String::new()));
        rows.push((format!("{label} ({} rule{})", entries.len(), if entries.len() == 1 { "" } else { "s" }), String::new()));
        if entries.is_empty() {
            rows.push((String::new(), format!("No {} rules", label.to_lowercase())));
            continue;
        }
        rows.push(acl_table_header());
        rows.extend(entries.iter().take(NACL_OVERVIEW_ROWS).map(acl_entry_line));
        if entries.len() > NACL_OVERVIEW_ROWS {
            rows.push((String::new(), format!("· {} more — {key} {label}", entries.len() - NACL_OVERVIEW_ROWS)));
        }
    }

    // subnet- ids are Enter-jumpable via the generic resource_jump_target.
    rows.push((String::new(), String::new()));
    rows.push((format!("Subnets ({})", acl.associations.len()), String::new()));
    if acl.associations.is_empty() {
        rows.push((String::new(), "Not associated with any subnet".to_string()));
    }
    rows.extend(acl.associations.iter().take(NACL_OVERVIEW_ROWS).map(|a| (format!("  {}", a.subnet_id), String::new())));
    if acl.associations.len() > NACL_OVERVIEW_ROWS {
        rows.push((String::new(), format!("· {} more — 4 Associations", acl.associations.len() - NACL_OVERVIEW_ROWS)));
    }
    rows
}

pub fn network_acl_section_lines(
    acl: &NetworkAcl,
    section: NetworkAclDetailSection,
) -> Vec<(String, String)> {
    let render_entries = |entries: &[crate::aws::services::vpc::AclEntry]| {
        let mut rows: Vec<(String, String)> = vec![acl_table_header()];
        rows.push((
            format!("  {:>5}  {:<9}  {:<10}  {:<22}  {}", "─────", "─────────", "──────────", "──────────────────────", "─────────────"),
            "".to_string(),
        ));
        if entries.is_empty() {
            rows.push((String::new(), "No rules".to_string()));
        }
        rows.extend(entries.iter().map(acl_entry_line));
        rows
    };

    match section {
        NetworkAclDetailSection::Overview => network_acl_overview_rows(acl),
        NetworkAclDetailSection::Inbound => render_entries(&acl.inbound_entries),
        NetworkAclDetailSection::Outbound => render_entries(&acl.outbound_entries),
        NetworkAclDetailSection::Associations => {
            let mut rows = vec![];
            if acl.associations.is_empty() {
                rows.push((String::new(), "Not associated with any subnet".to_string()));
            } else {
                rows.push((
                    format!("  {:<24}  {}", "Subnet ID", "Association ID"),
                    "".to_string(),
                ));
                rows.push((
                    format!("  {:<24}  {}", "────────────────────────", "──────────────────────────────"),
                    "".to_string(),
                ));
                for assoc in &acl.associations {
                    rows.push((
                        format!("  {:<24}  {}", assoc.subnet_id, assoc.association_id),
                        "".to_string(),
                    ));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
        NetworkAclDetailSection::Tags => {
            let mut rows = vec![];
            if acl.tags.is_empty() {
                rows.push((String::new(), "No tags".to_string()));
            } else {
                let mut sorted: Vec<_> = acl.tags.iter().collect();
                sorted.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── VPC Endpoint split pane ────────────────────────────────────────────────────

pub(super) fn render_vpc_endpoint_split(app: &App, ep: &VpcEndpoint, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");
    let mut block = theme::pane_block("VPC Endpoint", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let state_color = match ep.state.as_str() {
        "available" => theme::success(),
        "pending" | "pendingAcceptance" => theme::warning(),
        _ => theme::text_dim(),
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                ep.name().to_string(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(ep.id.clone(), Style::default().fg(theme::text_dim())),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(ep.kind.clone(), Style::default().fg(theme::accent())),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(ep.state.clone(), Style::default().fg(state_color)),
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
    render_section_tab_bar(app, chunks[2], frame, &descriptor_tabs(app, &crate::aws::services::vpc::VPC_ENDPOINT_SECTIONS));
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn vpc_endpoint_section_lines(
    ep: &VpcEndpoint,
    section: VpcEndpointDetailSection,
    own_service: Option<&crate::aws::services::vpc::VpcEndpointService>,
) -> Vec<(String, String)> {
    let list_rows = |label: &str, items: &[String]| -> Vec<(String, String)> {
        let mut rows = vec![(label.to_string(), String::new())];
        if items.is_empty() {
            rows.push(("  —".to_string(), String::new()));
        } else {
            for it in items {
                rows.push((format!("  {}", it), String::new()));
            }
        }
        rows.push((String::new(), String::new()));
        rows
    };
    match section {
        VpcEndpointDetailSection::Overview => {
            let mut rows = vec![
                ("Service".to_string(), ep.service_name.clone()),
            ];
            // This account publishes the service: the row jumps to it.
            if let Some(svc) = own_service {
                rows.push(("Endpoint Service".to_string(), svc.id.clone()));
            }
            rows.extend([
                ("Type".to_string(), ep.kind.clone()),
                ("State".to_string(), ep.state.clone()),
                ("VPC".to_string(), ep.vpc_id.clone()),
                (
                    "Private DNS".to_string(),
                    if ep.private_dns_enabled { "✓ enabled" } else { "disabled" }.to_string(),
                ),
            ]);
            if let Some(c) = &ep.creation {
                rows.push(("Created".to_string(), c.clone()));
            }
            rows
        }
        VpcEndpointDetailSection::Network => {
            // Interface vs Gateway expose different fields.
            let mut rows = Vec::new();
            if ep.kind == "Interface" || ep.kind == "GatewayLoadBalancer" {
                rows.extend(list_rows("Subnets", &ep.subnet_ids));
                rows.extend(list_rows("Security Groups", &ep.security_group_ids));
                rows.extend(list_rows("Network Interfaces", &ep.network_interface_ids));
                rows.extend(list_rows("DNS Entries", &ep.dns_entries));
            } else {
                rows.extend(list_rows("Route Tables", &ep.route_table_ids));
            }
            rows
        }
        VpcEndpointDetailSection::Policy => match &ep.policy_document {
            Some(doc) => {
                let pretty = crate::aws::services::iam::pretty_policy_document(doc);
                let mut rows = vec![("Policy".to_string(), String::new()), (String::new(), String::new())];
                for line in pretty.lines() {
                    rows.push((format!(" {}", line), String::new()));
                }
                rows
            }
            None => vec![("".to_string(), "No endpoint policy (full access)".to_string())],
        },
        VpcEndpointDetailSection::Tags => tag_rows(&ep.tags),
    }
}

// ── Endpoint service split pane (PrivateLink, provider side) ────────────────────

pub(super) fn render_vpc_endpoint_service_split(
    app: &App,
    svc: &crate::aws::services::vpc::VpcEndpointService,
    area: Rect,
    frame: &mut Frame,
) {
    let mut subtitle = format!("{} · {}", svc.kind(), svc.state_label());
    if svc.acceptance_required {
        subtitle.push_str(" · acceptance required");
    }
    render_simple_split(
        app,
        area,
        frame,
        "Endpoint Service",
        svc.name(),
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::VPC_ENDPOINT_SERVICE_SECTIONS),
    );
}

/// How many connections the Overview previews before pointing at the tab.
const EPS_OVERVIEW_CONNECTIONS: usize = 8;
const EPS_OVERVIEW_DNS: usize = 8;

/// One connection as a content line — shared by the Overview preview and the
/// Connections tab's group headers so the two read the same.
pub fn eps_connection_line(c: &crate::aws::services::vpc::EpsConnection) -> String {
    let mut s = format!("{}  ·  {}  ·  {}", c.endpoint_id, c.owner, c.state);
    if let Some(r) = &c.region {
        s.push_str(&format!("  ·  {r}"));
    }
    s
}

fn eps_state_rank(state: &str) -> u8 {
    match state {
        "pendingAcceptance" => 0,
        "available" => 1,
        _ => 2,
    }
}

pub fn vpc_endpoint_service_section_lines(
    svc: &crate::aws::services::vpc::VpcEndpointService,
    section: crate::aws::services::vpc::VpcEndpointServiceDetailSection,
    connections: Option<&crate::lazy::Lazy<crate::aws::services::vpc::EpsConnections>>,
    permissions: Option<&crate::lazy::Lazy<Vec<crate::aws::services::vpc::EpsPermission>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::vpc::VpcEndpointServiceDetailSection as S;
    use crate::lazy::Lazy;
    let kv = |k: &str, v: String| (k.to_string(), v);
    let blank = || (String::new(), String::new());
    match section {
        S::Overview => {
            let mut rows = vec![
                kv("Service ID", svc.id.clone()),
                kv("Service Name", svc.service_name.clone()),
                kv("Type", svc.kind()),
                kv("State", svc.state.clone()),
                blank(),
                kv("Access", String::new()),
                kv(
                    "Acceptance",
                    if svc.acceptance_required {
                        "✓ required — each request waits for you to accept it".to_string()
                    } else {
                        "⚠ not required — an allowed principal connects at once".to_string()
                    },
                ),
            ];
            if let Some(p) = &svc.payer {
                rows.push(kv("Payer", p.clone()));
            }
            if !svc.ip_types.is_empty() {
                rows.push(kv("IP Address Types", svc.ip_types.join(", ")));
            }
            if svc.manages_vpc_endpoints {
                rows.push(kv("Endpoints Managed By", "an AWS service".to_string()));
            }
            if let Some(r) = svc.remote_access_enabled {
                rows.push(kv("Remote Access", if r { "✓ enabled" } else { "disabled" }.to_string()));
            }

            rows.push(blank());
            rows.push(kv("Connections", String::new()));
            match connections {
                None | Some(Lazy::Loading) => rows.push(kv("", "Loading…".to_string())),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded(c)) => {
                    if c.connections.is_empty() {
                        rows.push(kv("", "No endpoints connected".to_string()));
                    } else {
                        let pending = c.pending();
                        if pending > 0 {
                            rows.push(kv("Pending Acceptance", format!("⚠ {pending} waiting for you")));
                        }
                        let mut counts: Vec<(&str, usize)> = Vec::new();
                        for conn in &c.connections {
                            match counts.iter_mut().find(|(s, _)| *s == conn.state) {
                                Some((_, n)) => *n += 1,
                                None => counts.push((&conn.state, 1)),
                            }
                        }
                        counts.sort_by_key(|(s, _)| eps_state_rank(s));
                        let summary: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
                        let more = if c.truncated { "+" } else { "" };
                        rows.push(kv("Endpoints", format!("{}{more} ({})", c.connections.len(), summary.join(", "))));
                        for conn in c.connections.iter().take(EPS_OVERVIEW_CONNECTIONS) {
                            rows.push((format!("  {}", eps_connection_line(conn)), String::new()));
                        }
                        if c.connections.len() > EPS_OVERVIEW_CONNECTIONS {
                            rows.push((
                                format!("  · {} more — 2 <Tab>", c.connections.len() - EPS_OVERVIEW_CONNECTIONS),
                                String::new(),
                            ));
                        }
                    }
                }
            }

            rows.push(blank());
            rows.push(kv("Private DNS", String::new()));
            match &svc.private_dns_name {
                None => rows.push(kv("", "No private DNS name".to_string())),
                Some(name) => {
                    rows.push(kv("Name", name.clone()));
                    let state = svc.private_dns_state.clone().unwrap_or_else(|| "—".to_string());
                    let verified = state.eq_ignore_ascii_case("verified");
                    rows.push(kv(
                        "Verification",
                        if verified { format!("✓ {state}") } else { format!("⚠ {state}") },
                    ));
                    if !verified {
                        if let Some((n, v)) = &svc.private_dns_txt {
                            rows.push(kv("TXT Record Name", n.clone()));
                            rows.push(kv("TXT Record Value", v.clone()));
                        }
                    }
                }
            }

            rows.push(blank());
            rows.push(kv("Load Balancers", String::new()));
            if svc.nlb_arns.is_empty() && svc.gwlb_arns.is_empty() {
                rows.push(kv("", "—".to_string()));
            }
            for a in &svc.nlb_arns {
                rows.push(kv("Network LB", a.clone()));
            }
            for a in &svc.gwlb_arns {
                rows.push(kv("Gateway LB", a.clone()));
            }

            rows.push(blank());
            rows.push(kv("Availability Zones", String::new()));
            if svc.availability_zones.is_empty() {
                rows.push(kv("", "—".to_string()));
            } else {
                rows.push((format!("  {}", svc.availability_zones.join(", ")), String::new()));
            }

            if !svc.supported_regions.is_empty() {
                rows.push(blank());
                rows.push(kv("Regions", String::new()));
                for (r, st) in &svc.supported_regions {
                    rows.push(kv(r, st.clone()));
                }
            }

            if !svc.base_dns_names.is_empty() {
                rows.push(blank());
                rows.push(kv("DNS Names", String::new()));
                for d in svc.base_dns_names.iter().take(EPS_OVERVIEW_DNS) {
                    rows.push((format!("  {d}"), String::new()));
                }
                if svc.base_dns_names.len() > EPS_OVERVIEW_DNS {
                    rows.push((format!("  · {} more", svc.base_dns_names.len() - EPS_OVERVIEW_DNS), String::new()));
                }
            }
            rows
        }
        S::Connections => match connections {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(c)) => {
                let mut rows = Vec::new();
                if c.connections.is_empty() {
                    rows.push(kv("", "No endpoints connected or requesting".to_string()));
                }
                // Endpoint ids live in the consumer's account: the header
                // offers a jump only for this account's loaded endpoints
                // (`App::generic_jump_allowed`).
                for conn in &c.connections {
                    rows.push((eps_connection_line(conn), String::new()));
                    let state = if conn.state.eq_ignore_ascii_case("pendingAcceptance") {
                        format!("⚠ {}", conn.state)
                    } else {
                        conn.state.clone()
                    };
                    rows.push(kv("State", state));
                    rows.push(kv("Owner Account", conn.owner.clone()));
                    if let Some(r) = &conn.region {
                        rows.push(kv("Region", r.clone()));
                    }
                    if let Some(t) = &conn.created {
                        rows.push(kv("Created", t.clone()));
                    }
                    if let Some(t) = &conn.ip_type {
                        rows.push(kv("IP Address Type", t.clone()));
                    }
                    for a in &conn.lb_arns {
                        rows.push(kv("Load Balancer", a.clone()));
                    }
                    if let Some(d) = conn.dns_names.first() {
                        rows.push(kv("DNS Name", d.clone()));
                    }
                    rows.push(blank());
                }
                if c.truncated {
                    rows.push(kv("", format!("· showing the first {}", crate::aws::services::vpc::MAX_EPS_CONNECTIONS)));
                    rows.push(blank());
                }
                rows.push(kv("Notifications", String::new()));
                match &c.notifications {
                    Err(e) => rows.extend(error_rows(e)),
                    Ok(n) if n.is_empty() => rows.push(kv("", "No connection notifications".to_string())),
                    Ok(n) => {
                        for x in n {
                            rows.push(kv("SNS Topic", x.topic_arn.clone()));
                            rows.push(kv("  Events", x.events.join(", ")));
                            rows.push(kv("  State", x.state.clone()));
                        }
                    }
                }
                rows
            }
        },
        S::Permissions => match permissions {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(p)) if p.is_empty() => vec![kv(
                "",
                "No allowed principals — no other account can create an endpoint to this service".to_string(),
            )],
            Some(Lazy::Loaded(p)) => {
                let mut rows = vec![kv("Allowed Principals", String::new())];
                // Plain lines: a principal is an ARN in another account, and
                // the generic classifier would offer a jump that can't land.
                for x in p {
                    let line = if x.principal == "*" {
                        format!("⚠ {:<12} * — any AWS principal can request a connection", x.principal_type)
                    } else {
                        format!("  {:<12} {}", x.principal_type, x.principal)
                    };
                    rows.push((line, String::new()));
                }
                if p.iter().any(|x| x.principal == "*") && !svc.acceptance_required {
                    rows.push(blank());
                    rows.push((
                        "⚠ Acceptance is not required, so anyone can connect without review".to_string(),
                        String::new(),
                    ));
                }
                rows
            }
        },
        S::Tags => tag_rows(&svc.tags),
    }
}

// ── VPN Connection split pane ──────────────────────────────────────────────────

pub(super) fn render_vpn_connection_split(app: &App, vpn: &VpnConnection, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");
    let mut block = theme::pane_block("VPN Connection", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let up = vpn.tunnels_up();
    let total = vpn.tunnels.len();
    let tun_color = if total > 0 && up == total {
        theme::success()
    } else if up == 0 {
        theme::error()
    } else {
        theme::warning()
    };
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                vpn.name().to_string(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(vpn.id.clone(), Style::default().fg(theme::text_dim())),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(vpn.state.clone(), Style::default().fg(theme::text_dim())),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(
                format!("{}/{} tunnels up", up, total),
                Style::default().fg(tun_color),
            ),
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
    render_section_tab_bar(app, chunks[2], frame, &descriptor_tabs(app, &crate::aws::services::vpc::VPN_CONNECTION_SECTIONS));
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn vpn_connection_section_lines(
    vpn: &VpnConnection,
    section: VpnConnectionDetailSection,
) -> Vec<(String, String)> {
    match section {
        VpnConnectionDetailSection::Tunnels => {
            let mut rows = Vec::new();
            if vpn.tunnels.is_empty() {
                rows.push(("".to_string(), "No tunnel telemetry".to_string()));
                return rows;
            }
            for (i, t) in vpn.tunnels.iter().enumerate() {
                let mark = if t.status == "UP" { "✓" } else { "✗" };
                rows.push((format!("Tunnel {}", i + 1), String::new()));
                rows.push(("  Outside IP".to_string(), t.outside_ip.clone()));
                rows.push(("  Status".to_string(), format!("{} {}", mark, t.status)));
                rows.push((
                    "  Accepted Routes".to_string(),
                    t.accepted_route_count.to_string(),
                ));
                if let Some(c) = &t.last_status_change {
                    rows.push(("  Last Change".to_string(), c.clone()));
                }
                if !t.status_message.is_empty() {
                    rows.push(("  Message".to_string(), t.status_message.clone()));
                }
                rows.push((String::new(), String::new()));
            }
            rows
        }
        VpnConnectionDetailSection::Routes => {
            if vpn.routing.starts_with("dynamic") {
                return vec![("".to_string(), "Dynamic routing (BGP) — no static routes".to_string())];
            }
            let mut rows = vec![(format!("Static Routes ({})", vpn.routes.len()), String::new())];
            rows.push((String::new(), String::new()));
            if vpn.routes.is_empty() {
                rows.push(("  No static routes".to_string(), String::new()));
            } else {
                for cidr in &vpn.routes {
                    rows.push((format!("  {}", cidr), String::new()));
                }
            }
            rows
        }
        VpnConnectionDetailSection::Details => {
            let mut rows = vec![
                ("State".to_string(), vpn.state.clone()),
                ("Category".to_string(), vpn.category.clone()),
                ("Routing".to_string(), vpn.routing.clone()),
                (String::new(), String::new()),
                ("Customer Gateway".to_string(), String::new()),
                ("  ID".to_string(), vpn.customer_gateway_id.clone()),
            ];
            if let Some(ip) = &vpn.customer_gateway_ip {
                rows.push(("  IP Address".to_string(), ip.clone()));
            }
            if let Some(asn) = &vpn.customer_gateway_asn {
                rows.push(("  BGP ASN".to_string(), asn.clone()));
            }
            rows.push((String::new(), String::new()));
            if let Some(tgw) = &vpn.transit_gateway_id {
                rows.push(("Transit Gateway".to_string(), tgw.clone()));
            } else if let Some(vgw) = &vpn.vpn_gateway_id {
                rows.push(("VPN Gateway".to_string(), vgw.clone()));
            }
            rows
        }
        VpnConnectionDetailSection::Tags => tag_rows(&vpn.tags),
    }
}

pub(super) fn render_vpc_split(app: &App, vpc: &Vpc, area: Rect, frame: &mut Frame) {
    let name = vpc
        .tags
        .get("Name")
        .map(|s| s.as_str())
        .unwrap_or(&vpc.vpc_id);
    let extra = vpc.secondary_cidrs.len() + vpc.ipv6_cidrs.len();
    let subtitle = if extra > 0 {
        format!("{} +{}", vpc.cidr_block, extra)
    } else {
        vpc.cidr_block.clone()
    };
    render_simple_split(
        app,
        area,
        frame,
        "VPC",
        name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::VPC_SECTIONS),
    );
}

#[allow(clippy::too_many_arguments)]
pub fn vpc_section_lines(
    vpc: &Vpc,
    section: VpcDetailSection,
    subnets: &[&Subnet],
    igws: &[&InternetGateway],
    nats: &[&NatGateway],
    endpoints: &[&VpcEndpoint],
    dhcp: Option<&DhcpOptionsSet>,
    flow_logs: Option<&Lazy<Vec<FlowLogInfo>>>,
    dns_attrs: Option<&Lazy<(bool, bool)>>,
) -> Vec<(String, String)> {
    match section {
        VpcDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("VPC ID".to_string(), vpc.vpc_id.clone()),
                ("State".to_string(), vpc.state.clone()),
                ("CIDR Block".to_string(), vpc.cidr_block.clone()),
            ];
            rows.extend(vpc.cidr_rows());
            rows.push((
                "Default VPC".to_string(),
                if vpc.is_default {
                    "✓ yes".to_string()
                } else {
                    "no".to_string()
                },
            ));
            if let Some(owner) = &vpc.owner_id {
                rows.push(("Owner".to_string(), owner.clone()));
            }
            if let Some(t) = &vpc.instance_tenancy {
                rows.push(("Instance Tenancy".to_string(), t.clone()));
            }
            if let Some(d) = &vpc.dhcp_options_id {
                rows.push(("DHCP Options".to_string(), d.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("DNS / DHCP".to_string(), String::new()));
            // The two attribute flags are a lazy DescribeVpcAttribute pair.
            match dns_attrs {
                None | Some(Lazy::Loading) => {
                    rows.push(("  Loading…".to_string(), String::new()));
                }
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded((support, hostnames))) => {
                    let on_off = |on: bool| {
                        if on {
                            "✓ enabled".to_string()
                        } else {
                            "✗ disabled".to_string()
                        }
                    };
                    rows.push(("  DNS Support".to_string(), on_off(*support)));
                    rows.push(("  DNS Hostnames".to_string(), on_off(*hostnames)));
                }
            }
            // Resolved from the sibling DHCP options set — no extra fetch.
            if let Some(d) = dhcp {
                for (k, values) in &d.configs {
                    rows.push((format!("  {}", pretty_dhcp_key(k)), values.join(", ")));
                }
            }
            rows.push((String::new(), String::new()));
            rows.push(("In this VPC".to_string(), String::new()));
            rows.push(("Subnets".to_string(), subnets.len().to_string()));
            rows.push(("Internet Gateways".to_string(), igws.len().to_string()));
            rows.push(("NAT Gateways".to_string(), nats.len().to_string()));
            rows.push(("VPC Endpoints".to_string(), endpoints.len().to_string()));
            rows
        }
        VpcDetailSection::Subnets => {
            let mut rows = vec![(String::new(), String::new())];
            if subnets.is_empty() {
                rows.push(("".to_string(), "No subnets in this VPC".to_string()));
            }
            for s in subnets {
                // IPv6-native subnets have no IPv4 CIDR — show the IPv6 one.
                let cidr = if s.cidr_block == "unknown" {
                    s.ipv6_cidr_blocks
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "—".to_string())
                } else {
                    s.cidr_block.clone()
                };
                rows.push((
                    s.subnet_id.clone(),
                    format!(
                        "{} · {} · {} IPs free",
                        cidr, s.availability_zone, s.available_ip_count
                    ),
                ));
            }
            rows
        }
        VpcDetailSection::Gateways => {
            let mut rows = vec![(String::new(), String::new())];
            rows.push(("Internet Gateways".to_string(), String::new()));
            if igws.is_empty() {
                rows.push(("  none".to_string(), String::new()));
            }
            for g in igws {
                rows.push((g.igw_id.clone(), g.state.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("NAT Gateways".to_string(), String::new()));
            if nats.is_empty() {
                rows.push(("  none".to_string(), String::new()));
            }
            for n in nats {
                let ip = n
                    .public_ip
                    .as_deref()
                    .or(n.private_ip.as_deref())
                    .unwrap_or("—");
                rows.push((n.nat_gateway_id.clone(), format!("{} · {}", n.state, ip)));
            }
            rows.push((String::new(), String::new()));
            rows.push(("VPC Endpoints".to_string(), String::new()));
            if endpoints.is_empty() {
                rows.push(("  none".to_string(), String::new()));
            }
            for e in endpoints {
                rows.push((e.id.clone(), format!("{} · {}", e.kind, e.service_name)));
            }
            rows
        }
        VpcDetailSection::FlowLogs => match flow_logs {
            None | Some(Lazy::Loading) => {
                vec![
                    (String::new(), String::new()),
                    ("  Loading…".to_string(), String::new()),
                ]
            }
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(logs)) => {
                let mut rows = vec![(String::new(), String::new())];
                if logs.is_empty() {
                    rows.push((
                        "  No VPC-level flow logs — traffic is not being captured"
                            .to_string(),
                        String::new(),
                    ));
                    rows.push((
                        "  (subnet- or ENI-level flow logs aren't listed here)".to_string(),
                        String::new(),
                    ));
                    return rows;
                }
                for fl in logs {
                    rows.push((fl.id.clone(), String::new()));
                    rows.push((
                        "  Status".to_string(),
                        if fl.status == "ACTIVE" {
                            "✓ active".to_string()
                        } else {
                            fl.status.clone()
                        },
                    ));
                    rows.push(("  Traffic".to_string(), fl.traffic_type.clone()));
                    rows.push((
                        format!("  Destination ({})", fl.dest_type),
                        fl.destination.clone(),
                    ));
                    if fl.log_format_custom {
                        rows.push(("  Format".to_string(), "custom".to_string()));
                    }
                    if let Some(secs) = fl.aggregation_secs {
                        rows.push(("  Aggregation".to_string(), format!("{}s", secs)));
                    }
                    if let Some(err) = &fl.deliver_error {
                        rows.push((format!("  ⚠ delivery: {}", err), String::new()));
                    }
                    rows.push((String::new(), String::new()));
                }
                rows
            }
        },
        VpcDetailSection::Tags => tag_rows(&vpc.tags),
    }
}

pub(super) fn render_dhcp_options_split(app: &App, dopt: &DhcpOptionsSet, area: Rect, frame: &mut Frame) {
    let name = dopt
        .tags
        .get("Name")
        .map(|s| s.as_str())
        .unwrap_or(&dopt.id);
    let subtitle = dopt
        .values_for("domain-name")
        .unwrap_or_else(|| "DHCP options set".to_string());
    render_simple_split(
        app,
        area,
        frame,
        "DHCP Options",
        name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::DHCP_OPTIONS_SECTIONS),
    );
}

pub fn dhcp_options_section_lines(
    dopt: &DhcpOptionsSet,
    section: DhcpOptionsDetailSection,
    vpcs: &[&Vpc],
) -> Vec<(String, String)> {
    match section {
        DhcpOptionsDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("ID".to_string(), dopt.id.clone()),
            ];
            if let Some(owner) = &dopt.owner_id {
                rows.push(("Owner".to_string(), owner.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Configuration".to_string(), String::new()));
            if dopt.configs.is_empty() {
                rows.push(("  no options configured".to_string(), String::new()));
            }
            for (k, values) in &dopt.configs {
                rows.push((format!("  {}", pretty_dhcp_key(k)), values.join(", ")));
            }
            rows.push((String::new(), String::new()));
            rows.push(("VPCs Using".to_string(), vpcs.len().to_string()));
            rows
        }
        DhcpOptionsDetailSection::Vpcs => {
            let mut rows = vec![(String::new(), String::new())];
            if vpcs.is_empty() {
                rows.push((
                    "  No VPCs use this options set".to_string(),
                    String::new(),
                ));
            }
            for v in vpcs {
                let name = v.tags.get("Name").map(|s| s.as_str()).unwrap_or("—");
                rows.push((v.vpc_id.clone(), format!("{} · {}", name, v.cidr_block)));
            }
            rows
        }
        DhcpOptionsDetailSection::Tags => tag_rows(&dopt.tags),
    }
}

pub(super) fn render_vpc_peering_split(app: &App, peer: &VpcPeering, area: Rect, frame: &mut Frame) {
    let name = peer
        .tags
        .get("Name")
        .map(|s| s.as_str())
        .unwrap_or(&peer.id);
    let subtitle = format!(
        "{} ⇄ {} · {}",
        peer.requester.vpc_id.as_deref().unwrap_or("—"),
        peer.accepter.vpc_id.as_deref().unwrap_or("—"),
        peer.status
    );
    render_simple_split(
        app,
        area,
        frame,
        "Peering Connection",
        name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::VPC_PEERING_SECTIONS),
    );
}

pub fn vpc_peering_section_lines(
    peer: &VpcPeering,
    section: VpcPeeringDetailSection,
) -> Vec<(String, String)> {
    match section {
        VpcPeeringDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("ID".to_string(), peer.id.clone()),
                ("Status".to_string(), peer.status.clone()),
            ];
            if let Some(m) = &peer.status_message {
                if m != &peer.status {
                    rows.push(("  ".to_string() + m, String::new()));
                }
            }
            if let Some(exp) = &peer.expiration_time {
                rows.push(("Expires".to_string(), exp.clone()));
            }
            let side_rows = |rows: &mut Vec<(String, String)>, label: &str, s: &PeeringSide| {
                rows.push((String::new(), String::new()));
                rows.push((label.to_string(), String::new()));
                rows.push((
                    "  VPC".to_string(),
                    s.vpc_id.clone().unwrap_or_else(|| "—".to_string()),
                ));
                if !s.cidrs.is_empty() {
                    rows.push(("  CIDRs".to_string(), s.cidrs.join(", ")));
                }
                if let Some(o) = &s.owner_id {
                    rows.push(("  Owner".to_string(), o.clone()));
                }
                if let Some(r) = &s.region {
                    rows.push(("  Region".to_string(), r.clone()));
                }
                if let Some(dns) = s.allow_remote_dns {
                    rows.push((
                        "  Remote DNS Resolution".to_string(),
                        if dns {
                            "✓ enabled".to_string()
                        } else {
                            "disabled".to_string()
                        },
                    ));
                }
            };
            side_rows(&mut rows, "Requester", &peer.requester);
            side_rows(&mut rows, "Accepter", &peer.accepter);
            // Cross-account / cross-region peers can't resolve locally.
            let local_owner_differs = peer.requester.owner_id.is_some()
                && peer.requester.owner_id != peer.accepter.owner_id;
            let region_differs = peer.requester.region.is_some()
                && peer.requester.region != peer.accepter.region;
            if local_owner_differs || region_differs {
                rows.push((String::new(), String::new()));
                rows.push((
                    "  VPC jumps only resolve in the browsed account/region".to_string(),
                    String::new(),
                ));
            }
            rows
        }
        VpcPeeringDetailSection::Tags => tag_rows(&peer.tags),
    }
}

pub(super) fn render_prefix_list_split(app: &App, pl: &PrefixList, area: Rect, frame: &mut Frame) {
    let subtitle = format!(
        "{} · {}",
        pl.address_family.as_deref().unwrap_or("—"),
        if pl.is_aws_managed() {
            "AWS-managed"
        } else {
            "customer-managed"
        }
    );
    render_simple_split(
        app,
        area,
        frame,
        "Prefix List",
        &pl.name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::PREFIX_LIST_SECTIONS),
    );
}

pub fn prefix_list_section_lines(
    pl: &PrefixList,
    section: PrefixListDetailSection,
    entries: Option<&Lazy<Vec<(String, String)>>>,
) -> Vec<(String, String)> {
    match section {
        PrefixListDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("ID".to_string(), pl.id.clone()),
                ("Name".to_string(), pl.name.clone()),
                ("State".to_string(), pl.state.clone()),
            ];
            if let Some(m) = &pl.state_message {
                rows.push(("  ".to_string() + m, String::new()));
            }
            if let Some(f) = &pl.address_family {
                rows.push(("Address Family".to_string(), f.clone()));
            }
            if let Some(m) = pl.max_entries {
                rows.push(("Max Entries".to_string(), m.to_string()));
            }
            if let Some(v) = pl.version {
                rows.push(("Version".to_string(), v.to_string()));
            }
            rows.push((
                "Owner".to_string(),
                if pl.is_aws_managed() {
                    "AWS (managed list)".to_string()
                } else {
                    pl.owner_id.clone().unwrap_or_else(|| "—".to_string())
                },
            ));
            if let Some(arn) = &pl.arn {
                rows.push(("ARN".to_string(), arn.clone()));
            }
            rows
        }
        PrefixListDetailSection::Entries => match entries {
            None | Some(Lazy::Loading) => {
                vec![
                    (String::new(), String::new()),
                    ("  Loading…".to_string(), String::new()),
                ]
            }
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(list)) => {
                let mut rows = vec![(String::new(), String::new())];
                let cap = pl
                    .max_entries
                    .map(|m| format!(" of max {}", m))
                    .unwrap_or_default();
                rows.push((format!("Entries ({}{})", list.len(), cap), String::new()));
                if list.is_empty() {
                    rows.push(("  no entries".to_string(), String::new()));
                }
                for (cidr, desc) in list {
                    rows.push((format!("  {}", cidr), desc.clone()));
                }
                rows
            }
        },
        PrefixListDetailSection::Tags => tag_rows(&pl.tags),
    }
}

pub(super) fn render_nat_gateway_split(app: &App, nat: &NatGateway, area: Rect, frame: &mut Frame) {
    let subtitle = format!("{} · {}", nat.connectivity_type, nat.state);
    render_simple_split(
        app,
        area,
        frame,
        "NAT Gateway",
        &nat.nat_gateway_id,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::NAT_GATEWAY_SECTIONS),
    );
}

pub fn nat_gateway_section_lines(
    nat: &NatGateway,
    section: NatGatewayDetailSection,
) -> Vec<(String, String)> {
    match section {
        NatGatewayDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("NAT Gateway ID".to_string(), nat.nat_gateway_id.clone()),
                ("State".to_string(), nat.state.clone()),
                ("Connectivity".to_string(), nat.connectivity_type.clone()),
            ];
            if let Some(t) = &nat.create_time {
                rows.push(("Created".to_string(), t.clone()));
            }
            if let Some(code) = &nat.failure_code {
                rows.push((String::new(), String::new()));
                rows.push((
                    format!(
                        "  ⚠ {}: {}",
                        code,
                        nat.failure_message.as_deref().unwrap_or("no message")
                    ),
                    String::new(),
                ));
            }
            rows
        }
        NatGatewayDetailSection::Network => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("VPC".to_string(), nat.vpc_id.clone()),
                ("Subnet".to_string(), nat.subnet_id.clone()),
            ];
            rows.extend(nat.address_rows());
            rows
        }
        NatGatewayDetailSection::Tags => tag_rows(&nat.tags),
    }
}

// ── Client VPN endpoint split pane ─────────────────────────────────────────────

pub(super) fn render_client_vpn_endpoint_split(
    app: &App,
    ep: &crate::aws::services::vpc::ClientVpnEndpoint,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!("{} · {} · {}", ep.state_label(), ep.client_cidr, ep.auth_summary());
    render_simple_split(
        app,
        area,
        frame,
        "Client VPN Endpoint",
        ep.name(),
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::vpc::CLIENT_VPN_ENDPOINT_SECTIONS),
    );
}

/// `"1 rule"` / `"3 rules"`, with a `+` when the fetch hit its cap.
fn cvpn_count(n: usize, truncated: bool, noun: &str) -> String {
    let plus = if truncated { "+" } else { "" };
    format!("{n}{plus} {noun}{}", if n == 1 && !truncated { "" } else { "s" })
}

fn cvpn_rule_who(r: &crate::aws::services::vpc::CvpnRule) -> String {
    match (&r.group_id, r.access_all) {
        (_, true) => "All clients".to_string(),
        (Some(g), false) => format!("Group {g}"),
        (None, false) => "—".to_string(),
    }
}

fn cvpn_status_text(status: &str, message: &Option<String>) -> String {
    match message {
        Some(m) => format!("{status} ({m})"),
        None => status.to_string(),
    }
}

type CvpnLazy<'a, T> = Option<&'a crate::lazy::Lazy<crate::aws::services::vpc::CvpnList<T>>>;

pub fn client_vpn_endpoint_section_lines(
    ep: &crate::aws::services::vpc::ClientVpnEndpoint,
    section: crate::aws::services::vpc::ClientVpnEndpointDetailSection,
    rules: CvpnLazy<crate::aws::services::vpc::CvpnRule>,
    routes: CvpnLazy<crate::aws::services::vpc::CvpnRoute>,
    networks: CvpnLazy<crate::aws::services::vpc::CvpnTarget>,
    connections: CvpnLazy<crate::aws::services::vpc::CvpnConnection>,
) -> Vec<(String, String)> {
    use crate::aws::services::vpc::ClientVpnEndpointDetailSection as S;
    use crate::lazy::Lazy;
    let kv = |k: &str, v: String| (k.to_string(), v);
    let blank = || (String::new(), String::new());
    match section {
        S::Overview => {
            let mut rows = vec![
                kv("Endpoint ID", ep.id.clone()),
                kv("State", cvpn_status_text(&ep.state, &ep.state_message)),
            ];
            if ep.state == "pending-associate" {
                rows.push(kv("", "⚠ No subnet is associated yet, so no client can connect".to_string()));
            }
            if let Some(d) = &ep.description {
                rows.push(kv("Description", d.clone()));
            }
            if let Some(c) = &ep.created {
                rows.push(kv("Created", c.clone()));
            }
            if let Some(d) = &ep.dns_name {
                rows.push(kv("DNS Name", d.clone()));
            }
            if let Some(u) = &ep.self_service_portal_url {
                rows.push(kv("Self-Service Portal", u.clone()));
            }

            rows.push(blank());
            rows.push(kv("Access", String::new()));
            for a in &ep.auth {
                rows.push(kv("Authentication", a.kind.clone()));
                for (label, value) in &a.refs {
                    rows.push(kv(label, value.clone()));
                }
            }
            if ep.auth.is_empty() {
                rows.push(kv("Authentication", "—".to_string()));
            }
            match rules {
                None | Some(Lazy::Loading) => rows.push(kv("Authorization Rules", "Loading…".to_string())),
                Some(Lazy::Error(e)) => {
                    rows.push(kv("Authorization Rules", "unknown — see ⚠ below".to_string()));
                    rows.extend(error_rows(e));
                }
                Some(Lazy::Loaded(l)) => {
                    let open = l
                        .items
                        .iter()
                        .filter(|r| r.status != "failed" && r.is_open_to_all())
                        .count();
                    rows.push(kv("Authorization Rules", cvpn_count(l.items.len(), l.truncated, "rule")));
                    if l.items.is_empty() {
                        rows.push(kv("", "⚠ No rules: no client can reach anything".to_string()));
                    }
                    if open > 0 {
                        rows.push(kv(
                            "Open Access",
                            format!("⚠ {open} rule(s) let every client reach 0.0.0.0/0"),
                        ));
                    }
                }
            }
            rows.push(kv(
                "Session Timeout",
                match ep.session_timeout_hours {
                    Some(h) => format!("{h} h"),
                    None => "—".to_string(),
                },
            ));

            rows.push(blank());
            rows.push(kv("Network", String::new()));
            rows.push(kv("Client CIDR", ep.client_cidr.clone()));
            rows.push(kv(
                "Split Tunnel",
                match ep.split_tunnel {
                    Some(true) => "✓ enabled — only routes in the table go through the VPN".to_string(),
                    Some(false) => "disabled — all client traffic goes through the VPN".to_string(),
                    None => "—".to_string(),
                },
            ));
            rows.push(kv(
                "DNS Servers",
                if ep.dns_servers.is_empty() {
                    "— (the VPC resolver)".to_string()
                } else {
                    ep.dns_servers.join(", ")
                },
            ));
            let proto = [ep.vpn_protocol.clone(), ep.transport_protocol.clone(), ep.vpn_port.map(|p| p.to_string())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            if !proto.is_empty() {
                rows.push(kv("Transport", proto));
            }
            if let Some(v) = &ep.vpc_id {
                rows.push(kv("VPC", v.clone()));
            }
            for sg in &ep.security_group_ids {
                rows.push(kv("Security Group", sg.clone()));
            }

            rows.push(blank());
            rows.push(kv("Logging", String::new()));
            if ep.log_enabled {
                rows.push(kv("Connection Logging", "✓ enabled".to_string()));
                if let Some(g) = &ep.log_group {
                    rows.push(kv("Log Group", g.clone()));
                }
                if let Some(s) = &ep.log_stream {
                    rows.push(kv("Log Stream", s.clone()));
                }
            } else {
                rows.push(kv("Connection Logging", "⚠ disabled — no record of who connected".to_string()));
            }

            if let Some(c) = &ep.server_certificate_arn {
                rows.push(blank());
                rows.push(kv("Server Certificate", c.clone()));
            }
            rows
        }
        S::Authorization => match rules {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) => {
                if l.items.is_empty() {
                    return vec![kv("", "No authorization rules: no client can reach any network".to_string())];
                }
                let mut rows = vec![kv("Rules", cvpn_count(l.items.len(), l.truncated, "rule")), blank()];
                for r in &l.items {
                    let mut v = format!("→ {}  ·  {}", r.destination, cvpn_status_text(&r.status, &r.status_message));
                    if let Some(d) = &r.description {
                        v.push_str(&format!("  ·  {d}"));
                    }
                    if r.is_open_to_all() && r.status != "failed" {
                        v = format!("⚠ {v}");
                    }
                    rows.push(kv(&cvpn_rule_who(r), v));
                }
                rows
            }
        },
        S::Routes => match routes {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) => {
                if l.items.is_empty() {
                    return vec![kv("", "No routes".to_string())];
                }
                let mut rows = vec![kv("Routes", cvpn_count(l.items.len(), l.truncated, "route")), blank()];
                for r in &l.items {
                    let via = r.target_subnet.clone().unwrap_or_else(|| "—".to_string());
                    let mut v = format!(
                        "→ {via}  ·  {}  ·  {}",
                        r.origin,
                        cvpn_status_text(&r.status, &r.status_message)
                    );
                    if let Some(d) = &r.description {
                        v.push_str(&format!("  ·  {d}"));
                    }
                    rows.push(kv(&r.destination, v));
                }
                rows
            }
        },
        S::Networks => match networks {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) => {
                if l.items.is_empty() {
                    return vec![kv("", "No subnets associated: no client can connect".to_string())];
                }
                let mut rows = Vec::new();
                for t in &l.items {
                    rows.push(kv("Subnet", t.subnet_id.clone()));
                    rows.push(kv("  Status", cvpn_status_text(&t.status, &t.status_message)));
                    rows.push(kv("  Association", t.association_id.clone()));
                    if let Some(v) = &t.vpc_id {
                        rows.push(kv("  VPC", v.clone()));
                    }
                    for sg in &t.security_groups {
                        rows.push(kv("  Security Group", sg.clone()));
                    }
                    rows.push(blank());
                }
                if l.truncated {
                    rows.push(kv(
                        "",
                        format!("· list capped at {} associations", crate::aws::services::vpc::MAX_CVPN_TARGETS),
                    ));
                }
                rows
            }
        },
        S::Connections => match connections {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) => {
                if l.items.is_empty() {
                    return vec![kv("", "No connections".to_string())];
                }
                let active = l.items.iter().filter(|c| c.is_active()).count();
                let plus = if l.truncated { "+" } else { "" };
                let mut rows = vec![
                    kv("Connections", format!("{}{plus} ({active} active)", l.items.len())),
                    blank(),
                ];
                for c in &l.items {
                    let who = c
                        .username
                        .clone()
                        .or_else(|| c.common_name.clone())
                        .unwrap_or_else(|| c.id.clone());
                    let mut parts = vec![c.client_ip.clone().unwrap_or_else(|| "—".to_string())];
                    if let Some(t) = &c.established {
                        parts.push(format!("since {t}"));
                    }
                    if let Some(t) = &c.ended {
                        parts.push(format!("ended {t}"));
                    }
                    parts.push(c.status.clone());
                    rows.push(kv(&who, parts.join("  ·  ")));
                }
                if l.truncated {
                    rows.push(blank());
                    rows.push(kv(
                        "",
                        format!("· list capped at {} connections", crate::aws::services::vpc::MAX_CVPN_CONNECTIONS),
                    ));
                }
                rows
            }
        },
        S::Tags => tag_rows(&ep.tags),
    }
}

#[cfg(test)]
mod client_vpn_tests {
    use super::*;
    use crate::aws::services::vpc::{
        ClientVpnEndpoint, ClientVpnEndpointDetailSection as S, CvpnConnection, CvpnList, CvpnRule,
    };
    use crate::lazy::Lazy;

    fn ep() -> ClientVpnEndpoint {
        ClientVpnEndpoint::from_sdk(
            &aws_sdk_ec2::types::ClientVpnEndpoint::builder()
                .client_vpn_endpoint_id("cvpn-endpoint-0abc")
                .client_cidr_block("10.100.0.0/22")
                .build(),
        )
    }

    fn open_rule() -> CvpnRule {
        CvpnRule {
            group_id: None,
            access_all: true,
            destination: "0.0.0.0/0".into(),
            description: None,
            status: "active".into(),
            status_message: None,
        }
    }

    fn lines(
        section: S,
        rules: Option<&Lazy<CvpnList<CvpnRule>>>,
        conns: Option<&Lazy<CvpnList<CvpnConnection>>>,
    ) -> Vec<(String, String)> {
        client_vpn_endpoint_section_lines(&ep(), section, rules, None, None, conns)
    }

    fn text(rows: &[(String, String)]) -> String {
        rows.iter().map(|(k, v)| format!("{k}|{v}")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_authorization_section_covers_loading_error_and_loaded() {
        assert!(text(&lines(S::Authorization, None, None)).contains("Loading…"));
        let err = Lazy::Error("Authorization rules unavailable: denied".into());
        assert!(text(&lines(S::Authorization, Some(&err), None)).contains("⚠ Authorization rules unavailable"));
        let ok = Lazy::Loaded(CvpnList { items: vec![open_rule()], truncated: false });
        let t = text(&lines(S::Authorization, Some(&ok), None));
        assert!(t.contains("All clients|⚠ → 0.0.0.0/0"), "{t}");
    }

    #[test]
    fn a_failed_rules_fetch_reads_unknown_in_the_overview_not_none() {
        let err = Lazy::Error("Authorization rules unavailable: denied".into());
        let t = text(&lines(S::Overview, Some(&err), None));
        assert!(t.contains("Authorization Rules|unknown"), "{t}");
        assert!(!t.contains("No rules"));
    }

    #[test]
    fn the_overview_flags_open_access_and_missing_logging() {
        let ok = Lazy::Loaded(CvpnList { items: vec![open_rule()], truncated: false });
        let t = text(&lines(S::Overview, Some(&ok), None));
        assert!(t.contains("Open Access|⚠ 1 rule(s)"), "{t}");
        assert!(t.contains("Connection Logging|⚠ disabled"), "{t}");
    }

    #[test]
    fn the_connections_section_lists_users_and_flags_the_cap() {
        let c = CvpnConnection {
            id: "cvpn-connection-1".into(),
            username: Some("alice".into()),
            common_name: None,
            client_ip: Some("10.100.0.5".into()),
            established: Some("2024-01-02 03:04".into()),
            ended: None,
            status: "active".into(),
            ingress_bytes: None,
            egress_bytes: None,
        };
        let ok = Lazy::Loaded(CvpnList { items: vec![c], truncated: true });
        let t = text(&lines(S::Connections, None, Some(&ok)));
        assert!(t.contains("alice|10.100.0.5  ·  since 2024-01-02 03:04  ·  active"), "{t}");
        assert!(t.contains("1+ (1 active)") && t.contains("list capped"), "{t}");
        assert!(text(&lines(S::Connections, None, None)).contains("Loading…"));
    }
}
