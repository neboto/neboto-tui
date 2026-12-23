use super::*;
use crate::aws::services::workspaces::{
    self as wsvc, ConnectionAlias, WorkspaceBundle, WorkspaceDirectory, WorkspaceImage, WorkspacesIpGroup,
    WorkspacesPool,
};

type Rows = Vec<(String, String)>;

/// Overview previews (a directory's WorkSpaces, a bundle's) stop here.
const WS_OVERVIEW_PREVIEW: usize = 8;

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

fn blank() -> (String, String) {
    (String::new(), String::new())
}

fn header(k: &str) -> (String, String) {
    (k.to_string(), String::new())
}

fn note(v: impl Into<String>) -> (String, String) {
    (String::new(), v.into())
}

fn yes_no(b: bool) -> String {
    if b { "✓ Yes".to_string() } else { "✗ No".to_string() }
}

/// `ENABLED` / `ALLOW` read ✓, `DISABLED` / `DENY` read ✗.
fn flag(v: &str) -> String {
    match v {
        "ENABLED" | "ALLOW" | "ENABLED_WITH_DIRECTORY_LOGIN_FALLBACK" => format!("✓ {v}"),
        "DISABLED" | "DENY" => format!("✗ {v}"),
        _ => v.to_string(),
    }
}

/// `3600` → `1h`, `5400` → `1h 30m`, `90` → `1m 30s`.
pub(crate) fn ws_duration(secs: i32) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h}h"));
    }
    if m > 0 {
        parts.push(format!("{m}m"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(format!("{s}s"));
    }
    parts.join(" ")
}

fn siblings<T: 'static>(all: &[Box<dyn Resource>]) -> impl Iterator<Item = &T> {
    all.iter().filter_map(|r| r.as_any().downcast_ref::<T>())
}

/// A WorkSpace as one row: who it's for and its state on the key, its id —
/// what `⏎` jumps by — as the value.
fn ws_row(w: &wsvc::Workspace) -> (String, String) {
    let who = w
        .workspace_name
        .as_deref()
        .filter(|_| w.user_name.is_empty())
        .unwrap_or(&w.user_name);
    (format!("  {who}  ·  {}", w.state), w.id.clone())
}

fn more_row(n: usize, digit: usize, label: &str) -> (String, String) {
    note(format!("· {n} more — {digit} {label}"))
}

// ── WorkSpace split pane ───────────────────────────────────────────────────────

pub(super) fn render_workspace_split(
    app: &App,
    ws: &crate::aws::services::workspaces::Workspace,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, wsvc::WORKSPACE_SECTIONS.len(), "");

    let mut block = theme::pane_block("WorkSpace", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_workspace_header_lines(ws);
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
    render_workspace_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_workspace_header_lines(
    ws: &crate::aws::services::workspaces::Workspace,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];

    let display_name = if ws.user_name.is_empty() {
        ws.workspace_name.clone().unwrap_or_else(|| ws.id.clone())
    } else {
        ws.user_name.clone()
    };
    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            display_name,
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    let state_color = match ws.state.as_str() {
        "AVAILABLE" => theme::success(),
        "STOPPED" | "SUSPENDED" => theme::text_dim(),
        "ERROR" | "UNHEALTHY" | "IMPAIRED" => theme::error(),
        "TERMINATING" | "TERMINATED" => theme::text_dim(),
        _ => theme::warning(),
    };
    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(ws.state.clone(), Style::default().fg(state_color)),
        Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
        Span::styled(ws.id.clone(), Style::default().fg(theme::text_dim())),
        Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
        Span::styled(
            ws.running_mode.clone(),
            Style::default().fg(theme::text_dim()),
        ),
    ]));

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_workspace_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    render_section_tab_bar(
        app,
        area,
        frame,
        &descriptor_tabs(app, &crate::aws::services::workspaces::WORKSPACE_SECTIONS),
    );
}

pub fn workspace_section_lines(
    ws: &crate::aws::services::workspaces::Workspace,
    section: WorkspaceDetailSection,
    connection: Option<&Lazy<crate::aws::services::workspaces::WorkspaceConnection>>,
    snapshots: Option<&Lazy<crate::aws::services::workspaces::WorkspaceSnapshots>>,
    tags: Option<&Lazy<std::collections::HashMap<String, String>>>,
) -> Vec<(String, String)> {
    match section {
        WorkspaceDetailSection::Overview => workspace_details_lines(ws),
        WorkspaceDetailSection::Connection => workspace_connection_lines(connection),
        WorkspaceDetailSection::Snapshots => workspace_snapshot_lines(snapshots),
        WorkspaceDetailSection::Tags => workspace_tags_lines(tags),
    }
}

/// `ErrorCode: ErrorMessage` as one ✗ value, or `None` when the API gave neither.
pub(crate) fn ws_error_value(code: Option<&str>, message: Option<&str>) -> Option<String> {
    match (code, message) {
        (Some(c), Some(m)) => Some(format!("✗ {c}: {m}")),
        (Some(x), None) | (None, Some(x)) => Some(format!("✗ {x}")),
        (None, None) => None,
    }
}

pub(super) fn workspace_details_lines(
    ws: &crate::aws::services::workspaces::Workspace,
) -> Vec<(String, String)> {
    let dash = || "—".to_string();
    let mut rows = vec![kv("WorkSpace ID", ws.id.clone())];
    if let Some(n) = &ws.workspace_name {
        rows.push(kv("Name", n.clone()));
    }
    rows.push(kv("User", if ws.user_name.is_empty() { dash() } else { ws.user_name.clone() }));
    rows.push(blank());
    rows.push(kv("State", ws.state.clone()));
    // Why it's unhealthy: the first thing someone opening an ERROR row wants.
    if let Some(e) = ws_error_value(ws.error_code.as_deref(), ws.error_message.as_deref()) {
        rows.push(kv("Error", e));
    }
    rows.push(blank());

    // The Directory ID / Bundle ID rows jump to those tabs when they're listed.
    rows.push(kv("Directory", ws.directory_alias.clone()));
    rows.push(kv("Directory ID", ws.directory_id.clone()));
    rows.push(kv("Bundle", ws.bundle_name.clone()));
    rows.push(kv("Bundle ID", ws.bundle_id.clone()));
    rows.push(blank());

    // Running mode + auto-stop timeout (the operational signal).
    let mut running = ws.running_mode.clone();
    if ws.running_mode == "AUTO_STOP" {
        if let Some(t) = ws.running_mode_timeout_min {
            running = format!("{} (auto-stop after {} min)", running, t);
        }
    }
    rows.push(kv("Running Mode", running));
    rows.push(kv("Compute Type", ws.compute_type.clone()));
    if let Some(os) = &ws.operating_system {
        rows.push(kv("Operating System", os.clone()));
    }
    if !ws.protocols.is_empty() {
        rows.push(kv("Protocols", ws.protocols.join(", ")));
    }
    if ws.nested_virtualization == Some(true) {
        rows.push(kv("Nested Virtualization", "✓ Enabled"));
    }
    rows.push(blank());

    rows.push(kv("IP Address", ws.ip_address.clone()));
    if let Some(v6) = &ws.ipv6_address {
        rows.push(kv("IPv6 Address", v6.clone()));
    }
    rows.push(kv("Computer Name", ws.computer_name.clone()));
    // subnet- token in the value → resource_jump_target lights up the `→`.
    rows.push(kv("Subnet", ws.subnet_id.clone()));
    if let Some(g) = &ws.global_accelerator {
        rows.push(kv("Global Accelerator", g.clone()));
    }
    rows.push(blank());

    rows.push(kv("Root Volume", ws.root_volume_gb.map(|v| format!("{} GiB", v)).unwrap_or_else(dash)));
    rows.push(kv("User Volume", ws.user_volume_gb.map(|v| format!("{} GiB", v)).unwrap_or_else(dash)));
    rows.push(kv("Root Volume Encrypted", yes_no(ws.root_volume_encryption)));
    rows.push(kv("User Volume Encrypted", yes_no(ws.user_volume_encryption)));
    if let Some(key) = &ws.volume_encryption_key {
        // KMS arn/id in the value → arn_jump_target lights up the `→`.
        rows.push(kv("Encryption Key", key.clone()));
    }

    // Multi-Region resilience: the standby pair and its replication.
    if !ws.related.is_empty() || !ws.standby.is_empty() || ws.data_replication.is_some() {
        rows.push(blank());
        rows.push(header("Resilience"));
        if let Some(d) = &ws.data_replication {
            rows.push(kv("Data Replication", d.clone()));
        }
        if let Some(t) = &ws.recovery_snapshot_time {
            rows.push(kv("Recovery Snapshot", t.clone()));
        }
        for r in &ws.related {
            let kind = if r.kind.is_empty() { "Related" } else { r.kind.as_str() };
            let mut v = format!("{}  ·  {}", r.id, r.region);
            if !r.state.is_empty() {
                v.push_str(&format!("  ·  {}", r.state));
            }
            rows.push(kv(&format!("  {}", title_case(kind)), v));
        }
        for (id, repl) in &ws.standby {
            if ws.related.iter().any(|r| &r.id == id) {
                continue;
            }
            let v = match repl {
                Some(d) => format!("{id}  ·  {d}"),
                None => id.clone(),
            };
            rows.push(kv("  Standby", v));
        }
    }

    if !ws.modification_states.is_empty() {
        rows.push(blank());
        rows.push(header("Modification States"));
        for m in &ws.modification_states {
            rows.push((format!("  {}", m), "".to_string()));
        }
    }

    rows.push(blank());
    rows
}

fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub(super) fn workspace_connection_lines(
    state: Option<&Lazy<crate::aws::services::workspaces::WorkspaceConnection>>,
) -> Vec<(String, String)> {
    match state {
        None | Some(Lazy::Loading) => {
            vec![("".to_string(), "Loading connection status…".to_string())]
        }
        Some(Lazy::Error(e)) => {
            error_rows(e)
        }
        Some(Lazy::Loaded(c)) => {
            // CONNECTED renders green via the ✓ prefix; DISCONNECTED neutral.
            let cs = match c.connection_state.as_str() {
                "CONNECTED" => format!("✓ {}", c.connection_state),
                _ => c.connection_state.clone(),
            };
            let mut rows = vec![("Connection State".to_string(), cs)];
            rows.push((
                "Last Active".to_string(),
                c.last_active.clone().unwrap_or_else(|| "—".to_string()),
            ));
            rows.push((
                "Last User Connection".to_string(),
                c.last_known_user_connection
                    .clone()
                    .unwrap_or_else(|| "—".to_string()),
            ));
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

pub(super) fn workspace_snapshot_lines(state: Option<&Lazy<wsvc::WorkspaceSnapshots>>) -> Rows {
    match state {
        None | Some(Lazy::Loading) => vec![note("Loading…")],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(s)) if s.restore.is_empty() && s.rebuild.is_empty() => {
            vec![note("No snapshots to restore or rebuild from")]
        }
        Some(Lazy::Loaded(s)) => {
            let mut rows = Vec::new();
            for (label, list) in [("Restore points", &s.restore), ("Rebuild points", &s.rebuild)] {
                rows.push(header(&format!("{label} ({})", list.len())));
                if list.is_empty() {
                    rows.push(note("None"));
                }
                rows.extend(list.iter().map(|t| (format!("  {t}"), String::new())));
                rows.push(blank());
            }
            rows
        }
    }
}

pub(super) fn workspace_tags_lines(state: Option<&Lazy<std::collections::HashMap<String, String>>>) -> Vec<(String, String)> {
    match state {
        None | Some(Lazy::Loading) => {
            vec![("".to_string(), "Loading tags…".to_string())]
        }
        Some(Lazy::Error(e)) => {
            error_rows(e)
        }
        Some(Lazy::Loaded(tags)) => {
            if tags.is_empty() {
                return vec![("".to_string(), "No tags".to_string())];
            }
            let mut sorted: Vec<(&String, &String)> = tags.iter().collect();
            sorted.sort_by_key(|(k, _)| k.as_str());
            let mut rows: Vec<(String, String)> = sorted
                .into_iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── The other WorkSpaces types: one skeleton, one dispatch ────────────────────

/// The pane title and header facts for a directory, pool, image, bundle, IP
/// group or alias.
fn ws_other_header(r: &dyn Resource) -> (&'static str, Vec<String>) {
    let any = r.as_any();
    if let Some(d) = any.downcast_ref::<WorkspaceDirectory>() {
        let mut f = vec![d.id.clone(), d.directory_type.clone()];
        if let Some(t) = &d.workspace_type {
            f.push(t.to_lowercase());
        }
        return ("WorkSpaces Directory", f);
    }
    if let Some(p) = any.downcast_ref::<WorkspacesPool>() {
        let mut f = vec![p.id.clone()];
        if let Some((desired, _, active, _)) = p.capacity {
            f.push(format!("{active}/{desired} sessions"));
        }
        return ("WorkSpaces Pool", f);
    }
    if let Some(i) = any.downcast_ref::<WorkspaceImage>() {
        let mut f = vec![i.id.clone()];
        f.extend(i.os_type.clone());
        return ("WorkSpaces Image", f);
    }
    if let Some(b) = any.downcast_ref::<WorkspaceBundle>() {
        let mut f = vec![b.id.clone()];
        f.extend(b.compute_type.clone());
        return ("WorkSpaces Bundle", f);
    }
    if let Some(g) = any.downcast_ref::<WorkspacesIpGroup>() {
        return ("IP Access Group", vec![g.id.clone(), r.list_summary().unwrap_or_default()]);
    }
    if let Some(a) = any.downcast_ref::<ConnectionAlias>() {
        return ("Connection Alias", vec![a.id.clone()]);
    }
    ("WorkSpaces", vec![r.id().to_string()])
}

pub(super) fn render_ws_other_split(app: &App, r: &dyn Resource, area: Rect, frame: &mut Frame) {
    let Some(desc) = r.detail_sections() else { return };
    let (title, facts) = ws_other_header(r);
    let subtitle = facts.into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(" · ");
    render_simple_split(app, area, frame, title, r.name(), &subtitle, &descriptor_tabs(app, desc));
}

/// Body rows for every WorkSpaces type except the WorkSpace itself. `None`
/// when `r` isn't one of them.
pub fn ws_other_section_lines(
    r: &dyn Resource,
    idx: usize,
    all: &[Box<dyn Resource>],
    lazy: &crate::lazy::LazyStore,
    account: Option<&str>,
) -> Option<Rows> {
    let any = r.as_any();
    let tags = || workspace_tags_lines(lazy.workspace_tags.get(r.id()));
    if let Some(d) = any.downcast_ref::<WorkspaceDirectory>() {
        use wsvc::WsDirectoryDetailSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => ws_directory_overview(d, all),
            S::Access => ws_directory_access(d, all),
            S::Identity => ws_directory_identity(d),
            S::Settings => ws_directory_settings(d, lazy.ws_client_properties.get(&d.id)),
            S::WorkSpaces => ws_directory_workspaces(d, all),
            S::Tags => tags(),
        });
    }
    if let Some(p) = any.downcast_ref::<WorkspacesPool>() {
        use wsvc::WsPoolDetailSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => ws_pool_overview(p, all),
            S::Sessions => ws_pool_sessions(lazy.ws_pool_sessions.get(&p.id)),
            S::Tags => tags(),
        });
    }
    if let Some(i) = any.downcast_ref::<WorkspaceImage>() {
        use wsvc::WsImageDetailSection as S;
        let shared_from = crate::aws::resource::shared_owner(i, account);
        return Some(match S::from_index(idx) {
            S::Overview => ws_image_overview(i, all),
            S::Bundles => ws_image_bundles(i, all),
            S::Sharing => ws_image_sharing(shared_from, lazy.ws_image_permissions.get(&i.id)),
            S::Tags => tags(),
        });
    }
    if let Some(b) = any.downcast_ref::<WorkspaceBundle>() {
        use wsvc::WsBundleDetailSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => ws_bundle_overview(b, all),
            S::WorkSpaces => ws_bundle_workspaces(b, all),
            S::Tags => tags(),
        });
    }
    if let Some(g) = any.downcast_ref::<WorkspacesIpGroup>() {
        use wsvc::WsIpGroupDetailSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => ws_ip_group_overview(g, all),
            S::Directories => ws_ip_group_directories(g, all),
            S::Tags => tags(),
        });
    }
    if let Some(a) = any.downcast_ref::<ConnectionAlias>() {
        use wsvc::WsAliasDetailSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => ws_alias_overview(a, all),
            S::Sharing => ws_alias_sharing(lazy.ws_alias_permissions.get(&a.id)),
            S::Tags => tags(),
        });
    }
    None
}

// ── Directory ─────────────────────────────────────────────────────────────────

fn ws_directory_overview(d: &WorkspaceDirectory, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![kv("Directory ID", d.id.clone()), kv("Name", d.display_name().to_string())];
    // AD Connector directories often come back with the id as their alias.
    if let Some(a) = d.alias.as_deref().filter(|a| *a != d.display_name() && *a != d.id) {
        rows.push(kv("Alias", a));
    }
    if let Some(n) = d.directory_name.as_deref().filter(|n| *n != d.display_name()) {
        rows.push(kv("Directory Name", n));
    }
    if let Some(desc) = &d.description {
        rows.push(kv("Description", desc.clone()));
    }
    rows.push(blank());
    rows.push(kv("State", d.state.clone()));
    if let Some(e) = &d.error_message {
        rows.push(kv("Error", format!("✗ {e}")));
    }
    rows.push(kv("Directory Type", d.directory_type.clone()));
    if let Some(t) = &d.workspace_type {
        rows.push(kv("WorkSpace Type", t.clone()));
    }
    if let Some(t) = &d.user_identity_type {
        rows.push(kv("User Identity", t.clone()));
    }
    if let Some(t) = &d.tenancy {
        rows.push(kv("Tenancy", t.clone()));
    }
    if let Some(c) = &d.registration_code {
        rows.push(kv("Registration Code", c.clone()));
    }

    // Who can connect, from where: the reason to open a directory.
    rows.push(blank());
    rows.push(header("Access"));
    rows.extend(device_summary(d));
    rows.push(ip_groups_row(d, all));
    if let Some(s) = &d.saml_status {
        rows.push(kv("SAML", flag(s)));
    }
    if let Some(s) = &d.cert_auth_status {
        rows.push(kv("Certificate Auth", flag(s)));
    }

    let wss: Vec<&wsvc::Workspace> = siblings::<wsvc::Workspace>(all).filter(|w| w.directory_id == d.id).collect();
    let pools: Vec<&WorkspacesPool> = siblings::<WorkspacesPool>(all).filter(|p| p.directory_id == d.id).collect();
    if !pools.is_empty() {
        rows.push(blank());
        rows.push(header(&format!("Pools ({})", pools.len())));
        rows.extend(pools.iter().take(WS_OVERVIEW_PREVIEW).map(|p| pool_row(p)));
        if pools.len() > WS_OVERVIEW_PREVIEW {
            rows.push(more_row(pools.len() - WS_OVERVIEW_PREVIEW, 5, "WorkSpaces"));
        }
    }
    if !wss.is_empty() || pools.is_empty() {
        rows.push(blank());
        rows.push(header(&format!("WorkSpaces ({})", wss.len())));
        if wss.is_empty() {
            rows.push(note("None in this Region's list"));
        }
        rows.extend(wss.iter().take(WS_OVERVIEW_PREVIEW).map(|w| ws_row(w)));
        if wss.len() > WS_OVERVIEW_PREVIEW {
            rows.push(more_row(wss.len() - WS_OVERVIEW_PREVIEW, 5, "WorkSpaces"));
        }
    }
    rows
}

fn pool_row(p: &WorkspacesPool) -> (String, String) {
    (format!("  {}  ·  {}", p.name, p.state), p.id.clone())
}

/// `Allowed` / `Denied` device lists, one row each.
fn device_summary(d: &WorkspaceDirectory) -> Rows {
    if d.device_access.is_empty() {
        return vec![kv("Devices", "—")];
    }
    let pick = |want: &str| {
        d.device_access
            .iter()
            .filter(|(_, v)| v == want)
            .map(|(n, _)| *n)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (allow, deny) = (pick("ALLOW"), pick("DENY"));
    let mut rows = Vec::new();
    rows.push(kv("Allowed Devices", if allow.is_empty() { "✗ none".to_string() } else { allow }));
    if !deny.is_empty() {
        rows.push(kv("Denied Devices", deny));
    }
    rows
}

/// The IP restriction in one row: no groups means any address may connect.
fn ip_groups_row(d: &WorkspaceDirectory, all: &[Box<dyn Resource>]) -> (String, String) {
    if d.ip_group_ids.is_empty() {
        return kv("IP Access Groups", "⚠ none — clients can connect from any IP address");
    }
    let rules: usize = siblings::<WorkspacesIpGroup>(all)
        .filter(|g| d.ip_group_ids.contains(&g.id))
        .map(|g| g.rules.len())
        .sum();
    let n = d.ip_group_ids.len();
    let groups = if n == 1 { "1 group".to_string() } else { format!("{n} groups") };
    kv("IP Access Groups", format!("{groups}, {rules} rules — 2 Access"))
}

fn ws_directory_access(d: &WorkspaceDirectory, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![header("Devices")];
    if d.device_access.is_empty() {
        rows.push(note("The API returned no device access settings"));
    }
    for (name, v) in &d.device_access {
        rows.push(kv(&format!("  {name}"), flag(v)));
    }
    if !d.access_endpoints.is_empty() || !d.internet_fallback.is_empty() {
        rows.push(blank());
        rows.push(header("Access Endpoints"));
        for e in &d.access_endpoints {
            rows.push(kv("  Endpoint", e.clone()));
        }
        if !d.internet_fallback.is_empty() {
            rows.push(kv("  Internet Fallback", d.internet_fallback.join(", ")));
        }
    }
    if let Some(m) = &d.endpoint_encryption_mode {
        rows.push(blank());
        rows.push(kv("Endpoint Encryption", m.clone()));
    }

    rows.push(blank());
    rows.push(header(&format!("IP Access Groups ({})", d.ip_group_ids.len())));
    if d.ip_group_ids.is_empty() {
        rows.push(note("⚠ None — clients can connect from any IP address"));
    }
    for id in &d.ip_group_ids {
        match siblings::<WorkspacesIpGroup>(all).find(|g| &g.id == id) {
            Some(g) => {
                rows.push(kv(&format!("  {}", g.name), g.id.clone()));
                rows.extend(g.rules.iter().map(|r| ip_rule_line(r, "    ")));
            }
            // Not listed (a permission gap or a failed phase): the id alone.
            None => rows.push(kv("  —", id.clone())),
        }
    }
    rows
}

/// One allow rule, nested under its group: the range and what it's for.
fn ip_rule_line((cidr, desc): &(String, Option<String>), indent: &str) -> (String, String) {
    (format!("{indent}{cidr}"), desc.clone().unwrap_or_else(|| "—".to_string()))
}

fn ws_directory_identity(d: &WorkspaceDirectory) -> Rows {
    let mut rows = Vec::new();
    if let Some(t) = &d.user_identity_type {
        rows.push(kv("User Identity", t.clone()));
    }
    if let Some(m) = &d.os_user_mode {
        rows.push(kv("OS User Mode", m.clone()));
    }
    if let Some(u) = &d.customer_user_name {
        rows.push(kv("Service Account", u.clone()));
    }
    if !d.dns_ip_addresses.is_empty() {
        rows.push(kv("DNS Servers", d.dns_ip_addresses.join(", ")));
    }

    rows.push(blank());
    rows.push(header("SAML 2.0"));
    rows.push(kv("Status", d.saml_status.as_deref().map(flag).unwrap_or_else(|| "—".to_string())));
    if let Some(u) = &d.saml_user_access_url {
        rows.push(kv("User Access URL", u.clone()));
    }
    if let Some(r) = &d.saml_relay_state {
        rows.push(kv("Relay State Parameter", r.clone()));
    }

    rows.push(blank());
    rows.push(header("Certificate-Based Auth"));
    rows.push(kv("Status", d.cert_auth_status.as_deref().map(flag).unwrap_or_else(|| "—".to_string())));
    if let Some(ca) = &d.cert_auth_ca_arn {
        rows.push(kv("Private CA", ca.clone()));
    }

    // Secrets are shown as their ARN and never resolved.
    if d.entra_tenant_id.is_some() || d.entra_secret_arn.is_some() {
        rows.push(blank());
        rows.push(header("Microsoft Entra ID"));
        if let Some(t) = &d.entra_tenant_id {
            rows.push(kv("Tenant ID", t.clone()));
        }
        if let Some(s) = &d.entra_secret_arn {
            rows.push(kv("App Config Secret", s.clone()));
        }
    }
    if d.idc_instance_arn.is_some() || d.idc_application_arn.is_some() {
        rows.push(blank());
        rows.push(header("IAM Identity Center"));
        if let Some(i) = &d.idc_instance_arn {
            rows.push(kv("Instance", i.clone()));
        }
        if let Some(a) = &d.idc_application_arn {
            rows.push(kv("Application", a.clone()));
        }
    }
    if d.ad_domain_name.is_some() || d.ad_secret_arn.is_some() {
        rows.push(blank());
        rows.push(header("Active Directory"));
        if let Some(n) = &d.ad_domain_name {
            rows.push(kv("Domain", n.clone()));
        }
        if let Some(s) = &d.ad_secret_arn {
            rows.push(kv("Service Account Secret", s.clone()));
        }
    }
    rows
}

fn ws_directory_settings(d: &WorkspaceDirectory, client: Option<&Lazy<Option<wsvc::WsClientProperties>>>) -> Rows {
    let mut rows = vec![header("Self-Service Permissions")];
    if d.self_service.is_empty() {
        rows.push(note("—"));
    }
    for (name, v) in &d.self_service {
        rows.push(kv(&format!("  {name}"), flag(v)));
    }

    rows.push(blank());
    rows.push(header("New WorkSpaces"));
    if d.creation.is_empty() {
        rows.push(note("—"));
    }
    for (name, v) in &d.creation {
        rows.push(kv(&format!("  {name}"), v.clone()));
    }

    rows.push(blank());
    rows.push(header("Network"));
    rows.push(kv("  Security Group", d.security_group_id.clone().unwrap_or_else(|| "—".to_string())));
    if let Some(r) = &d.iam_role_id {
        rows.push(kv("  IAM Role", r.clone()));
    }
    for s in &d.subnet_ids {
        rows.push(kv("  Subnet", s.clone()));
    }

    if !d.user_settings.is_empty() || !d.storage_connectors.is_empty() || d.streaming_protocol.is_some() {
        rows.push(blank());
        rows.push(header("Streaming (Pools)"));
        if let Some(p) = &d.streaming_protocol {
            rows.push(kv("  Preferred Protocol", p.clone()));
        }
        for (action, perm) in &d.user_settings {
            rows.push(kv(&format!("  {}", title_case(&action.replace('_', " "))), flag(perm)));
        }
        for (kind, status) in &d.storage_connectors {
            rows.push(kv(&format!("  {} storage", title_case(&kind.replace('_', " "))), flag(status)));
        }
    }

    rows.push(blank());
    rows.push(header("Client"));
    match client {
        None | Some(Lazy::Loading) => rows.push(kv("  Client Properties", "Loading…")),
        Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(Lazy::Loaded(None)) => rows.push(note("No client properties set")),
        Some(Lazy::Loaded(Some(c))) => {
            if let Some(r) = &c.reconnect {
                rows.push(kv("  Reconnect", flag(r)));
            }
            if let Some(l) = &c.log_upload {
                rows.push(kv("  Log Upload", flag(l)));
            }
            if let Some(p) = &c.experience_policy {
                rows.push(kv("  Experience Policy", p.clone()));
            }
        }
    }
    rows
}

fn ws_directory_workspaces(d: &WorkspaceDirectory, all: &[Box<dyn Resource>]) -> Rows {
    let wss: Vec<&wsvc::Workspace> = siblings::<wsvc::Workspace>(all).filter(|w| w.directory_id == d.id).collect();
    let pools: Vec<&WorkspacesPool> = siblings::<WorkspacesPool>(all).filter(|p| p.directory_id == d.id).collect();
    let mut rows = Vec::new();
    if !pools.is_empty() {
        rows.push(header(&format!("Pools ({})", pools.len())));
        rows.extend(pools.iter().map(|p| pool_row(p)));
        rows.push(blank());
    }
    rows.push(header(&format!("WorkSpaces ({})", wss.len())));
    if wss.is_empty() {
        rows.push(note("None in this Region's list"));
    }
    rows.extend(wss.iter().map(|w| ws_row(w)));
    rows
}

// ── Pool ──────────────────────────────────────────────────────────────────────

fn ws_pool_overview(p: &WorkspacesPool, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![kv("Pool ID", p.id.clone()), kv("Name", p.name.clone()), kv("ARN", p.arn.clone())];
    if let Some(d) = &p.description {
        rows.push(kv("Description", d.clone()));
    }
    rows.push(blank());
    rows.push(kv("State", p.state.clone()));
    rows.push(kv("Running Mode", p.running_mode.clone()));
    if let Some(c) = &p.created {
        rows.push(kv("Created", c.clone()));
    }
    for (code, msg) in &p.errors {
        rows.push(kv("Error", ws_error_value(Some(code.as_str()).filter(|c| !c.is_empty()), Some(msg.as_str()).filter(|m| !m.is_empty())).unwrap_or_default()));
    }

    rows.push(blank());
    rows.push(header("Capacity"));
    match p.capacity {
        Some((desired, actual, active, available)) => {
            rows.push(kv("  Desired Sessions", desired.to_string()));
            rows.push(kv("  Actual Sessions", actual.to_string()));
            rows.push(kv("  Active Sessions", active.to_string()));
            rows.push(kv("  Available Sessions", available.to_string()));
        }
        None => rows.push(note("—")),
    }

    rows.push(blank());
    let dir_name = siblings::<WorkspaceDirectory>(all)
        .find(|d| d.id == p.directory_id)
        .map(|d| d.display_name().to_string())
        .or_else(|| p.directory_name.clone());
    if let Some(n) = dir_name {
        rows.push(kv("Directory", n));
    }
    rows.push(kv("Directory ID", p.directory_id.clone()));
    if let Some(n) = &p.bundle_name {
        rows.push(kv("Bundle", n.clone()));
    }
    rows.push(kv("Bundle ID", p.bundle_id.clone()));

    rows.push(blank());
    rows.push(header("Timeouts"));
    let t = |v: Option<i32>| v.map(ws_duration).unwrap_or_else(|| "—".to_string());
    rows.push(kv("  Disconnect", t(p.disconnect_timeout_s)));
    rows.push(kv("  Idle Disconnect", t(p.idle_disconnect_timeout_s)));
    rows.push(kv("  Max Session", t(p.max_user_duration_s)));

    if p.app_settings_status.is_some() {
        rows.push(blank());
        rows.push(header("Application Settings"));
        if let Some(s) = &p.app_settings_status {
            rows.push(kv("  Persistence", flag(s)));
        }
        if let Some(g) = &p.app_settings_group {
            rows.push(kv("  Settings Group", g.clone()));
        }
        if let Some(b) = &p.app_settings_bucket {
            rows.push(kv("  S3 Bucket", b.clone()));
        }
    }
    rows
}

fn ws_pool_sessions(state: Option<&Lazy<Vec<wsvc::WsPoolSession>>>) -> Rows {
    match state {
        None | Some(Lazy::Loading) => vec![note("Loading…")],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(v)) if v.is_empty() => vec![note("No active sessions")],
        Some(Lazy::Loaded(v)) => {
            let mut rows = vec![header(&format!("Sessions ({})", v.len()))];
            for s in v {
                let mut val = s.state.clone().unwrap_or_else(|| "—".to_string());
                if let Some(st) = &s.start {
                    val.push_str(&format!("  ·  since {st}"));
                }
                rows.push(kv(&format!("  {}", s.user_id), val));
                // The instance id is AWS-managed (not in this account), so
                // it isn't shown: a row holding it would offer an EC2 jump.
                let mut facts = vec![s.session_id.clone()];
                facts.extend(s.auth.clone());
                if let Some(e) = &s.expires {
                    facts.push(format!("expires {e}"));
                }
                rows.push(kv("    Session", facts.join("  ·  ")));
            }
            rows
        }
    }
}

// ── Image ─────────────────────────────────────────────────────────────────────

fn ws_image_overview(i: &WorkspaceImage, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![kv("Image ID", i.id.clone()), kv("Name", i.name.clone())];
    if let Some(d) = &i.description {
        rows.push(kv("Description", d.clone()));
    }
    rows.push(blank());
    rows.push(kv("State", i.state.clone()));
    for e in &i.errors {
        rows.push(kv("Error", format!("✗ {e}")));
    }
    if let Some(o) = &i.os_type {
        rows.push(kv("Operating System", o.clone()));
    }
    if let Some(t) = &i.required_tenancy {
        rows.push(kv("Required Tenancy", t.clone()));
    }
    if let Some(o) = &i.owner_account_id {
        rows.push(kv("Owner", o.clone()));
    }
    if let Some(c) = &i.created {
        rows.push(kv("Created", c.clone()));
    }
    if let Some(u) = i.update_available {
        let mut v = if u { "⚠ Yes".to_string() } else { "No".to_string() };
        if let Some(d) = &i.update_description {
            v.push_str(&format!(" — {d}"));
        }
        rows.push(kv("Update Available", v));
    }
    let bundles: Vec<&WorkspaceBundle> = image_bundles(i, all);
    rows.push(blank());
    rows.push(header(&format!("Bundles ({})", bundles.len())));
    if bundles.is_empty() {
        rows.push(note("No bundle in this account uses it"));
    }
    rows.extend(bundles.iter().take(WS_OVERVIEW_PREVIEW).map(|b| bundle_row(b)));
    if bundles.len() > WS_OVERVIEW_PREVIEW {
        rows.push(more_row(bundles.len() - WS_OVERVIEW_PREVIEW, 2, "Bundles"));
    }
    rows
}

fn image_bundles<'a>(i: &WorkspaceImage, all: &'a [Box<dyn Resource>]) -> Vec<&'a WorkspaceBundle> {
    siblings::<WorkspaceBundle>(all).filter(|b| b.image_id.as_deref() == Some(i.id.as_str())).collect()
}

fn bundle_row(b: &WorkspaceBundle) -> (String, String) {
    let compute = b.compute_type.as_deref().unwrap_or("—");
    (format!("  {}  ·  {compute}", b.name), b.id.clone())
}

fn ws_image_bundles(i: &WorkspaceImage, all: &[Box<dyn Resource>]) -> Rows {
    let bundles = image_bundles(i, all);
    if bundles.is_empty() {
        return vec![note("No bundle in this account uses this image")];
    }
    let mut rows = vec![header(&format!("Bundles ({})", bundles.len()))];
    rows.extend(bundles.iter().map(|b| bundle_row(b)));
    rows
}

fn ws_image_sharing(shared_from: Option<&str>, perms: Option<&Lazy<Vec<String>>>) -> Rows {
    if let Some(owner) = shared_from {
        return vec![note(format!("Shared with this account by {owner} — its other shares are the owner's to see"))];
    }
    match perms {
        None | Some(Lazy::Loading) => vec![note("Loading…")],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(v)) if v.is_empty() => vec![note("Not shared with any other account")],
        Some(Lazy::Loaded(v)) => {
            let mut rows = vec![header(&format!("Shared With ({})", v.len()))];
            rows.extend(v.iter().map(|a| (format!("  {a}"), String::new())));
            rows
        }
    }
}

// ── Bundle ────────────────────────────────────────────────────────────────────

fn ws_bundle_overview(b: &WorkspaceBundle, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![kv("Bundle ID", b.id.clone()), kv("Name", b.name.clone())];
    if let Some(d) = &b.description {
        rows.push(kv("Description", d.clone()));
    }
    rows.push(blank());
    if !b.state.is_empty() {
        rows.push(kv("State", b.state.clone()));
    }
    if let Some(t) = &b.bundle_type {
        rows.push(kv("Bundle Type", t.clone()));
    }
    if let Some(o) = &b.owner {
        rows.push(kv("Owner", o.clone()));
    }
    rows.push(kv("Compute Type", b.compute_type.clone().unwrap_or_else(|| "—".to_string())));
    rows.push(kv("Root Volume", b.root_storage_gb.as_ref().map(|v| format!("{v} GiB")).unwrap_or_else(|| "—".to_string())));
    rows.push(kv("User Volume", b.user_storage_gb.as_ref().map(|v| format!("{v} GiB")).unwrap_or_else(|| "—".to_string())));
    if let Some(img) = &b.image_id {
        if let Some(i) = siblings::<WorkspaceImage>(all).find(|i| &i.id == img) {
            rows.push(kv("Image", i.name.clone()));
        }
        rows.push(kv("Image ID", img.clone()));
    }
    if let Some(c) = &b.created {
        rows.push(kv("Created", c.clone()));
    }
    if let Some(u) = &b.last_updated {
        rows.push(kv("Last Updated", u.clone()));
    }
    let wss: Vec<&wsvc::Workspace> = siblings::<wsvc::Workspace>(all).filter(|w| w.bundle_id == b.id).collect();
    rows.push(blank());
    rows.push(header(&format!("WorkSpaces ({})", wss.len())));
    if wss.is_empty() {
        rows.push(note("None in this Region's list"));
    }
    rows.extend(wss.iter().take(WS_OVERVIEW_PREVIEW).map(|w| ws_row(w)));
    if wss.len() > WS_OVERVIEW_PREVIEW {
        rows.push(more_row(wss.len() - WS_OVERVIEW_PREVIEW, 2, "WorkSpaces"));
    }
    rows
}

fn ws_bundle_workspaces(b: &WorkspaceBundle, all: &[Box<dyn Resource>]) -> Rows {
    let wss: Vec<&wsvc::Workspace> = siblings::<wsvc::Workspace>(all).filter(|w| w.bundle_id == b.id).collect();
    if wss.is_empty() {
        return vec![note("No WorkSpace in this Region's list uses this bundle")];
    }
    let mut rows = vec![header(&format!("WorkSpaces ({})", wss.len()))];
    rows.extend(wss.iter().map(|w| ws_row(w)));
    rows
}

// ── IP access group ───────────────────────────────────────────────────────────

fn ws_ip_group_overview(g: &WorkspacesIpGroup, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![kv("Group ID", g.id.clone()), kv("Name", g.name.clone())];
    if let Some(d) = &g.description {
        rows.push(kv("Description", d.clone()));
    }
    let dirs = ip_group_directories(g, all);
    rows.push(kv(
        "Used By",
        match dirs.len() {
            0 => "⚠ no directory — these rules restrict nothing".to_string(),
            1 => "1 directory — 2 Directories".to_string(),
            n => format!("{n} directories — 2 Directories"),
        },
    ));
    rows.push(blank());
    // A group holds at most 10 rules, so every one is shown.
    rows.push(header(&format!("Allowed Source Ranges ({})", g.rules.len())));
    if g.rules.is_empty() {
        rows.push(note("✗ No rules — a directory using it admits no IP address"));
    }
    rows.extend(g.rules.iter().map(|r| ip_rule_line(r, "  ")));
    rows
}

fn ip_group_directories<'a>(g: &WorkspacesIpGroup, all: &'a [Box<dyn Resource>]) -> Vec<&'a WorkspaceDirectory> {
    siblings::<WorkspaceDirectory>(all).filter(|d| d.ip_group_ids.contains(&g.id)).collect()
}

fn ws_ip_group_directories(g: &WorkspacesIpGroup, all: &[Box<dyn Resource>]) -> Rows {
    let dirs = ip_group_directories(g, all);
    if dirs.is_empty() {
        return vec![note("No directory uses this group")];
    }
    let mut rows = vec![header(&format!("Directories ({})", dirs.len()))];
    rows.extend(dirs.iter().map(|d| (format!("  {}", d.display_name()), d.id.clone())));
    rows
}

// ── Connection alias ─────────────────────────────────────────────────────────

fn ws_alias_overview(a: &ConnectionAlias, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![
        kv("Alias ID", a.id.clone()),
        kv("Connection String", a.connection_string.clone()),
        blank(),
        kv("State", a.state.clone()),
    ];
    if let Some(o) = &a.owner_account_id {
        rows.push(kv("Owner", o.clone()));
    }
    rows.push(blank());
    rows.push(header(&format!("Associations ({})", a.associations.len())));
    if a.associations.is_empty() {
        rows.push(note("Not associated with a directory — the alias redirects nowhere"));
    }
    for x in &a.associations {
        let name = siblings::<WorkspaceDirectory>(all)
            .find(|d| d.id == x.resource_id)
            .map(|d| d.display_name().to_string());
        // The directory id is the value, so the row jumps to it.
        rows.push((format!("  {}", name.unwrap_or_else(|| "Directory".to_string())), x.resource_id.clone()));
        rows.push(kv("    Status", x.status.clone()));
        if let Some(acct) = &x.account_id {
            rows.push(kv("    Account", acct.clone()));
        }
        if let Some(c) = &x.connection_identifier {
            rows.push(kv("    Connection ID", c.clone()));
        }
    }
    rows
}

fn ws_alias_sharing(perms: Option<&Lazy<Vec<(String, bool)>>>) -> Rows {
    match perms {
        None | Some(Lazy::Loading) => vec![note("Loading…")],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(v)) if v.is_empty() => vec![note("Not shared with any other account")],
        Some(Lazy::Loaded(v)) => {
            let mut rows = vec![header(&format!("Shared With ({})", v.len()))];
            rows.extend(v.iter().map(|(acct, allow)| {
                (format!("  {acct}"), if *allow { "✓ may associate".to_string() } else { "✗ may not associate".to_string() })
            }));
            rows
        }
    }
}
