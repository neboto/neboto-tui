use super::*;
use crate::aws::services::context::{
    self as csvc, bare_id, source_text, words, AgentContext, ContextChangeSet, ContextConnection,
    ContextConnectionDetail, ContextDecided, ContextInduction, ContextInductionDetail, ContextOntology,
    ContextOntologyDetail, ContextOperation, ContextPolicy, ContextPolicyDetail, ContextProposal, ContextTask,
    ContextTaskDetail, Listed,
};

type Rows = Vec<(String, String)>;

/// An ontology's template can run to thousands of lines; `e` opens it whole.
const TEMPLATE_LINES: usize = 400;

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

fn blank() -> (String, String) {
    (String::new(), String::new())
}

fn header(k: impl Into<String>) -> (String, String) {
    (k.into(), String::new())
}

fn note(v: impl Into<String>) -> (String, String) {
    (String::new(), v.into())
}

fn opt_row(rows: &mut Rows, k: &str, v: Option<&str>) {
    rows.extend(v.map(|v| kv(k, v)));
}

fn siblings<T: 'static>(all: &[Box<dyn Resource>]) -> impl Iterator<Item = &T> {
    all.iter().filter_map(|r| r.as_any().downcast_ref::<T>())
}

/// Append a lazy fetch's rows, or its loading / error line.
fn lazy_rows<T>(rows: &mut Rows, state: Option<&Lazy<T>>, f: impl FnOnce(&mut Rows, &T)) {
    match state {
        None | Some(Lazy::Loading) => rows.push(note("Loading…")),
        Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(Lazy::Loaded(v)) => f(rows, v),
    }
}

/// A block of multi-line text as content rows, indentation kept.
fn text_block(rows: &mut Rows, body: &str) {
    rows.extend(body.lines().map(|l| (format!("  {l}"), String::new())));
}

pub(super) fn render_context_split(app: &App, r: &dyn Resource, area: Rect, frame: &mut Frame) {
    let Some(desc) = r.detail_sections() else { return };
    let subtitle = std::iter::once(r.state_label())
        .chain(r.list_summary())
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    render_simple_split(app, area, frame, r.resource_type(), r.name(), &subtitle, &descriptor_tabs(app, desc));
}

/// Body rows for every `@context` type; `None` for anything else.
pub fn context_section_lines(
    r: &dyn Resource,
    idx: usize,
    all: &[Box<dyn Resource>],
    lazy: &crate::lazy::LazyStore,
) -> Option<Rows> {
    let any = r.as_any();
    let tags = |arn: &str| {
        let mut rows = Vec::new();
        lazy_rows(&mut rows, lazy.context_tags.get(arn), |rows, t| rows.extend(tag_rows(t)));
        rows
    };
    if let Some(c) = any.downcast_ref::<AgentContext>() {
        use csvc::AgentContextSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => context_overview(c, all),
            S::Connections => context_connections(c, all),
            S::Ontologies => context_ontologies(c, all),
            S::Curation => context_curation(c, all, lazy.context_decided.get(&c.id)),
            S::Policy => resource_policy(lazy.context_resource_policy.get(&c.arn)),
            S::Tags => tags(&c.arn),
        });
    }
    if let Some(c) = any.downcast_ref::<ContextConnection>() {
        use csvc::ContextConnectionSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => connection_overview(c, lazy.context_connection.get(&c.id)),
            S::UsedBy => used_by(all, "connection", |x| x.mappings.iter().any(|m| bare_id(&m.connection) == c.id)),
            S::Tags => tags(&c.arn),
        });
    }
    if let Some(o) = any.downcast_ref::<ContextOntology>() {
        use csvc::ContextOntologySection as S;
        let d = lazy.context_ontology.get(&o.id);
        return Some(match S::from_index(idx) {
            S::Overview => ontology_overview(o, d),
            S::UsedBy => used_by(all, "ontology", |x| {
                x.mappings.iter().flat_map(|m| &m.ontologies).any(|i| bare_id(i) == o.id)
            }),
            S::Template => ontology_template(o, d),
            S::Tags => tags(&o.arn),
        });
    }
    if let Some(i) = any.downcast_ref::<ContextInduction>() {
        use csvc::ContextInductionSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => induction_overview(i, lazy.context_induction.get(&i.id)),
            S::Tags => tags(&i.arn),
        });
    }
    if let Some(p) = any.downcast_ref::<ContextPolicy>() {
        use csvc::ContextPolicySection as S;
        let d = lazy.context_policy.get(&p.id);
        return Some(match S::from_index(idx) {
            S::Overview => policy_overview(p, d),
            S::Rules => policy_rules(p, d),
            S::UsedBy => policy_used_by(p, all),
            S::Tags => tags(&p.arn),
        });
    }
    if let Some(p) = any.downcast_ref::<ContextProposal>() {
        use csvc::ContextProposalSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => proposal_overview(p, all, lazy.context_proposal.get(&p.id)),
            S::Changes => operations(p.restricted, lazy.context_operations.get(&p.change_set_id)),
        });
    }
    if let Some(c) = any.downcast_ref::<ContextChangeSet>() {
        use csvc::ContextChangeSetSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => change_set_overview(c, all),
            S::Changes => operations(c.restricted, lazy.context_operations.get(&c.id)),
        });
    }
    if let Some(k) = any.downcast_ref::<ContextTask>() {
        use csvc::ContextTaskSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => task_overview(k, lazy.context_task.get(&k.id)),
        });
    }
    None
}

// ── Agent context ─────────────────────────────────────────────────────────────

/// A count, or why there isn't one: a call that failed is never "none".
fn listed_text(l: &Listed, n: usize, cap: &str) -> String {
    match l {
        Listed::Failed(e) => format!("⚠ {e}"),
        Listed::Read { more: true } => format!("{n}+ (only the first {cap} were read)"),
        Listed::Read { more: false } => n.to_string(),
    }
}

fn proposals_of<'a>(id: &str, all: &'a [Box<dyn Resource>]) -> Vec<&'a ContextProposal> {
    let id = id.to_string();
    siblings::<ContextProposal>(all).filter(|p| p.context_id == id).collect()
}

fn context_overview(c: &AgentContext, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![
        kv("Agent Context ID", c.id.as_str()),
        kv("Name", c.name.as_str()),
        kv("ARN", c.arn.as_str()),
        kv("Status", c.status.as_str()),
    ];
    opt_row(&mut rows, "Description", c.description.as_deref());
    opt_row(&mut rows, "Created", c.created.as_deref());
    rows.push(kv("Updated", c.updated.as_str()));

    rows.push(blank());
    rows.push(kv("Curation Proposals", c.pending_text()));
    let mine = siblings::<ContextChangeSet>(all).filter(|x| x.context_id == c.id).count();
    rows.push(kv("Change Sets", listed_text(&c.change_sets, mine, &format!("{} of a status", csvc::MAX_CHANGE_SETS))));
    let mine = siblings::<ContextTask>(all).filter(|x| x.context_id == c.id).count();
    rows.push(kv("Tasks", listed_text(&c.tasks, mine, &csvc::MAX_TASKS.to_string())));

    rows.push(blank());
    rows.push(header("Settings"));
    // The summary carries sign-in, so it's known even when the rest isn't.
    rows.push(kv("Workforce Sign-in", c.sign_in.as_deref().map_or("—".to_string(), words)));
    opt_row(&mut rows, "Sign-in URL", c.sign_in_url.as_deref());
    if let Some(e) = &c.detail_error {
        rows.extend(error_rows(e));
        return rows;
    }
    opt_row(&mut rows, "MCP Server URL", c.mcp_url.as_deref());
    rows.push(kv("Entity Resolution", c.entity_resolution.as_deref().map_or("—".to_string(), words)));
    rows.push(kv("Trace Analysis", c.trace_analysis.as_deref().map_or("not set up".to_string(), words)));
    if c.trace_analysis.as_deref() == Some("ENABLED") {
        rows.extend(c.built_in_traces.iter().map(|t| kv("Built-in Agents' Traces", words(t))));
    }
    opt_row(&mut rows, "Trace Analysis Role", c.trace_role.as_deref());
    rows.push(kv("Encryption", c.encryption.as_deref().map_or("—".to_string(), words)));
    opt_row(&mut rows, "KMS Key", c.key_arn.as_deref());
    rows.extend(c.trusted_identities.iter().map(|a| kv("Trusted Identity Source", a.as_str())));
    rows
}

fn ontology_label(raw: &str, all: &[Box<dyn Resource>]) -> (String, String) {
    let id = bare_id(raw);
    if let Some(o) = siblings::<ContextOntology>(all).find(|o| o.id == id) {
        return (o.name.clone(), o.id.clone());
    }
    // AWS's own ontologies have no account in their ARN and are never listed.
    let managed = raw.starts_with("arn:") && raw.split(':').nth(4) == Some("");
    (if managed { "AWS managed".to_string() } else { "(not listed)".to_string() }, id.to_string())
}

fn context_connections(c: &AgentContext, all: &[Box<dyn Resource>]) -> Rows {
    if let Some(e) = &c.detail_error {
        return error_rows(e);
    }
    if c.mappings.is_empty() {
        return vec![note("No connections: there is nothing to build the graph from")];
    }
    let mut rows = Vec::new();
    for (i, m) in c.mappings.iter().enumerate() {
        if i > 0 {
            rows.push(blank());
        }
        let id = bare_id(&m.connection);
        let conn = siblings::<ContextConnection>(all).find(|x| x.id == id);
        rows.push(header(conn.map_or(id, |x| x.name.as_str())));
        rows.push(kv("  Connection", id));
        if let Some(x) = conn {
            rows.push(kv("  Data Source", source_text(&x.kind)));
            rows.push(kv("  Status", x.status.as_str()));
        }
        opt_row(&mut rows, "  Limited To", m.path.as_deref());
        if m.filters > 0 {
            rows.push(kv("  Document Filters", m.filters.to_string()));
        }
        opt_row(&mut rows, "  Extraction Depth", m.extraction_depth.as_deref());
        rows.extend(m.ontologies.iter().map(|o| {
            let (name, id) = ontology_label(o, all);
            kv("  Ontology", if name == id { id } else { format!("{name} ({id})") })
        }));
    }
    rows
}

fn context_ontologies(c: &AgentContext, all: &[Box<dyn Resource>]) -> Rows {
    if let Some(e) = &c.detail_error {
        return error_rows(e);
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    for o in c.mappings.iter().flat_map(|m| &m.ontologies) {
        let row = ontology_label(o, all);
        if !seen.contains(&row) {
            seen.push(row);
        }
    }
    if seen.is_empty() {
        return vec![note("No connection here is mapped to an ontology")];
    }
    seen.into_iter().map(|(name, id)| (format!("  {name}"), id)).collect()
}

/// `  Add 'orders' …`, with the id `⏎` jumps by as the value.
fn proposal_row(p: &ContextProposal) -> (String, String) {
    let by = p.generated_by.as_ref().map(|g| format!(" · {g}")).unwrap_or_default();
    (format!("  {}{by}", p.title), p.id.clone())
}

fn context_curation(c: &AgentContext, all: &[Box<dyn Resource>], decided: Option<&Lazy<ContextDecided>>) -> Rows {
    let mut rows = vec![header("Policies")];
    match &c.policies {
        Err(e) => rows.extend(error_rows(e)),
        Ok(p) if p.is_empty() => rows.push(note("No curation policy of yours is associated")),
        Ok(p) => rows.extend(p.iter().map(|(id, name)| (format!("  {name}"), id.clone()))),
    }
    rows.push(blank());
    let pending = proposals_of(&c.id, all);
    rows.push(header("Waiting for review"));
    match &c.proposals {
        Listed::Failed(e) => rows.extend(error_rows(e)),
        Listed::Read { .. } if pending.is_empty() => rows.push(note("None")),
        Listed::Read { more } => {
            for p in &pending {
                rows.push(proposal_row(p));
                if let Some(s) = p.expires_secs {
                    rows.push((format!("    {}", csvc::auto_reject_text(s)), String::new()));
                }
            }
            if *more {
                rows.push(note(format!("· only the first {} were read", csvc::MAX_PROPOSALS)));
            }
        }
    }
    rows.push(blank());
    lazy_rows(&mut rows, decided, |rows, d| {
        let mut any = false;
        for (status, r) in &d.by_status {
            match r {
                Ok((list, _)) if list.is_empty() => {}
                Ok((list, more)) => {
                    any = true;
                    rows.push(header(format!("{} ({}{})", capital(&words(status)), list.len(), if *more { "+" } else { "" })));
                    for p in list {
                        // Not in the Curation tab, so there's no id to jump by.
                        rows.push((format!("  {}  {}", p.updated, p.title), String::new()));
                        rows.extend(p.status_reason.iter().map(|r| (format!("    {r}"), String::new())));
                    }
                    rows.push(blank());
                }
                Err(e) => {
                    any = true;
                    rows.push(header(capital(&words(status))));
                    rows.extend(error_rows(e));
                    rows.push(blank());
                }
            }
        }
        if !any {
            rows.push(note("No proposal has been decided yet"));
        }
    });
    rows
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn resource_policy(state: Option<&Lazy<Option<String>>>) -> Rows {
    let mut rows = Vec::new();
    lazy_rows(&mut rows, state, |rows, p| match p {
        None => rows.push(note("No resource policy: only this account can use the agent context")),
        Some(doc) => rows.extend(super::s3tables::policy_doc_rows("Resource Policy", doc)),
    });
    rows
}

/// The agent contexts matching `uses`. Mappings come from each context's own
/// settings call, so one that failed is named rather than left out.
fn used_by(all: &[Box<dyn Resource>], what: &str, uses: impl Fn(&AgentContext) -> bool) -> Rows {
    let mut rows: Rows =
        siblings::<AgentContext>(all).filter(|c| uses(c)).map(|c| (format!("  {}", c.name), c.id.clone())).collect();
    let unread = siblings::<AgentContext>(all).filter(|c| c.detail_error.is_some()).count();
    if unread > 0 {
        rows.push(note(format!("⚠ {unread} agent contexts' settings couldn't be read, so this may be incomplete")));
    } else if rows.is_empty() {
        rows.push(note(format!("No agent context uses this {what}")));
    }
    rows
}

// ── Connection ────────────────────────────────────────────────────────────────

/// `redshiftNamespace` → `Redshift Namespace`; the value stays AWS's own id,
/// which `context_row_jump_target` and the ARN jumps read.
fn level_text(level: &str) -> String {
    let mut out = String::new();
    for (i, ch) in level.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    let out = capital(&out);
    match out.strip_prefix("Rds ") {
        Some(rest) => format!("RDS {rest}"),
        None => out,
    }
}

fn connection_overview(c: &ContextConnection, state: Option<&Lazy<ContextConnectionDetail>>) -> Rows {
    let mut rows = vec![
        kv("Connection ID", c.id.as_str()),
        kv("Name", c.name.as_str()),
        kv("ARN", c.arn.as_str()),
        kv("Status", c.status.as_str()),
        kv("Source Type", source_text(&c.kind)),
    ];
    if c.status == "ACTIVE" {
        rows.push(note("· active means the source answers, not that it has been read yet"));
    }
    opt_row(&mut rows, "Data Source", c.source.as_deref());
    opt_row(&mut rows, "Created", c.created.as_deref());
    opt_row(&mut rows, "Updated", c.updated.as_deref());
    lazy_rows(&mut rows, state, |rows, d| {
        if let Some((code, message)) = &d.failure {
            rows.push(kv("Failure", format!("✗ {code}")));
            rows.push(kv("Failure Message", message.as_str()));
        }
        opt_row(rows, "Setup Step", d.progress.as_deref());
        opt_row(rows, "Access Role", d.role.as_deref());
        opt_row(rows, "Ingestion Role", d.ingestion_role.as_deref());
        opt_row(rows, "Sync", d.sync.as_deref());
    });
    rows.push(blank());
    rows.push(header("Scope"));
    if c.scope.is_empty() {
        rows.push(note("Everything in the source"));
    }
    for path in &c.scope {
        rows.extend(path.iter().map(|(level, id)| kv(&format!("  {}", level_text(level)), id.as_str())));
    }
    if let Some(Lazy::Loaded(d)) = state {
        if !d.glue.is_empty() {
            rows.push(blank());
            rows.push(header("Read through Glue connections"));
            for (path, arn) in &d.glue {
                rows.extend(path.iter().map(|(level, id)| kv(&format!("  {}", level_text(level)), id.as_str())));
                rows.push(kv("  Glue Connection", arn.as_str()));
            }
        }
    }
    rows
}

// ── Ontology ──────────────────────────────────────────────────────────────────

fn ontology_overview(o: &ContextOntology, state: Option<&Lazy<ContextOntologyDetail>>) -> Rows {
    let count = |n: Option<i64>| n.map_or("—".to_string(), |n| n.to_string());
    let mut rows = vec![
        kv("Ontology ID", o.id.as_str()),
        kv("Name", o.name.as_str()),
        kv("ARN", o.arn.as_str()),
        kv("Status", o.status.as_str()),
    ];
    if o.draft() {
        rows.push(note("⚠ a draft: no agent context can use it until it's published in the console"));
    }
    opt_row(&mut rows, "Description", o.description.as_deref());
    rows.push(kv("Default Version", o.default_version.as_deref().unwrap_or("—")));
    rows.push(kv("Published", o.published.as_deref().unwrap_or("not yet")));
    rows.push(kv("Updated", o.updated.as_str()));
    // A draft's template is empty until it's published.
    if !o.draft() {
        rows.push(kv("Node Types", count(o.node_types)));
        rows.push(kv("Edge Types", count(o.edge_types)));
    }
    opt_row(&mut rows, "Induction ID", o.induction_id.as_deref());
    lazy_rows(&mut rows, state, |rows, d| {
        if !d.issues.is_empty() {
            rows.push(blank());
            rows.push(header(format!("Validation Issues ({})", d.issues.len())));
            rows.extend(d.issues.iter().map(|i| (format!("  ⚠ {i}"), String::new())));
        }
    });
    rows
}

fn ontology_template(o: &ContextOntology, state: Option<&Lazy<ContextOntologyDetail>>) -> Rows {
    if o.draft() {
        return vec![note("A draft's template is empty until it's published")];
    }
    let mut rows = Vec::new();
    lazy_rows(&mut rows, state, |rows, d| match &d.template {
        None => rows.push(note("AWS returned no template")),
        Some(t) => {
            rows.push(kv("Version", d.version.as_str()));
            rows.push(blank());
            let total = t.lines().count();
            let shown: Vec<&str> = t.lines().take(TEMPLATE_LINES).collect();
            text_block(rows, &shown.join("\n"));
            if total > TEMPLATE_LINES {
                rows.push(note(format!("· {} more lines", total - TEMPLATE_LINES)));
            }
        }
    });
    rows
}

fn induction_overview(i: &ContextInduction, state: Option<&Lazy<ContextInductionDetail>>) -> Rows {
    let mut rows = vec![
        kv("Induction ID", i.id.as_str()),
        kv("Ontology Name", i.name.as_str()),
        kv("ARN", i.arn.as_str()),
        kv("Status", i.status.as_str()),
    ];
    opt_row(&mut rows, "Description", i.description.as_deref());
    opt_row(&mut rows, "Ontology ID", i.ontology_id.as_deref());
    rows.push(kv("Created", i.created.as_str()));
    rows.push(kv("Updated", i.updated.as_str()));
    lazy_rows(&mut rows, state, |rows, d| {
        if let Some((code, message)) = &d.failure {
            rows.push(kv("Failure", format!("✗ {code}")));
            rows.push(kv("Failure Message", message.as_str()));
        }
        opt_row(rows, "Seed Ontology", d.seed.as_deref().map(bare_id));
        if !d.documents.is_empty() {
            rows.push(blank());
            rows.push(header(format!("Documents ({})", d.documents.len())));
            rows.extend(d.documents.iter().map(|(n, t)| (format!("  {n}"), t.clone())));
        }
        if let Some(p) = &d.prompt {
            rows.push(blank());
            rows.push(header("Prompt"));
            text_block(rows, p);
        }
    });
    rows
}

// ── Curation ──────────────────────────────────────────────────────────────────

fn policy_overview(p: &ContextPolicy, state: Option<&Lazy<ContextPolicyDetail>>) -> Rows {
    let mut rows = vec![
        kv("Curation Policy ID", p.id.as_str()),
        kv("Name", p.name.as_str()),
        kv("ARN", p.arn.as_str()),
        kv("Status", p.status.as_str()),
        kv("Published Version", p.published_version.as_deref().unwrap_or("none: nothing enforces it")),
        kv("Created", p.created.as_str()),
        kv("Updated", p.updated.as_str()),
    ];
    let window = |s: Option<i64>| s.map_or("never".to_string(), |s| format!("{} without a decision", csvc::span_text(s)));
    if p.published_version.is_none() {
        rows.push(kv("Auto-reject After", window(p.auto_reject_secs)));
    }
    lazy_rows(&mut rows, state, |rows, d| {
        match &d.enforced {
            Some(Ok(e)) => rows.push(kv("Auto-reject After", window(e.auto_reject))),
            Some(Err(e)) => rows.push(kv("Auto-reject After", format!("⚠ {e}"))),
            None => {}
        }
        opt_row(rows, "Description", d.description.as_deref());
        if d.unpublished_changes() {
            rows.push(kv("Working Copy", "⚠ has changes that aren't published, so they aren't enforced"));
        }
    });
    rows
}

fn policy_rules(p: &ContextPolicy, state: Option<&Lazy<ContextPolicyDetail>>) -> Rows {
    let mut rows = Vec::new();
    lazy_rows(&mut rows, state, |rows, d| {
        match &d.enforced {
            Some(Ok(e)) => {
                rows.push(header(format!("Enforced (version {})", p.published_version.as_deref().unwrap_or("?"))));
                text_block(rows, &e.rules);
            }
            Some(Err(e)) => {
                rows.push(header("Enforced"));
                rows.extend(error_rows(e));
            }
            None => rows.push(note("Never published: nothing enforces these rules")),
        }
        if !matches!(&d.enforced, Some(Ok(_))) || d.unpublished_changes() {
            rows.push(blank());
            rows.push(header("Working copy (not enforced)"));
            if matches!(&d.enforced, Some(Ok(e)) if e.auto_reject != d.working_auto_reject) {
                let w = d.working_auto_reject.map_or("never".to_string(), csvc::span_text);
                rows.push(note(format!("· auto-reject after: {w}")));
            }
            text_block(rows, &d.working);
        }
    });
    rows
}

fn policy_used_by(p: &ContextPolicy, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows: Rows = siblings::<AgentContext>(all)
        .filter(|c| c.policies.as_ref().is_ok_and(|l| l.iter().any(|(id, _)| *id == p.id)))
        .map(|c| (format!("  {}", c.name), c.id.clone()))
        .collect();
    let unread = siblings::<AgentContext>(all).filter(|c| c.policies.is_err()).count();
    if unread > 0 {
        rows.push(note(format!("⚠ {unread} agent contexts' policies couldn't be read, so this may be incomplete")));
    } else if rows.is_empty() {
        rows.push(note("No agent context uses this policy"));
    }
    rows
}

fn proposal_overview(p: &ContextProposal, all: &[Box<dyn Resource>], state: Option<&Lazy<Vec<String>>>) -> Rows {
    let mut rows = vec![kv("Status", p.status.as_str())];
    if p.status == "PENDING_REVIEW" {
        rows.push(note("⚠ Waiting for someone to accept or reject it"));
        rows.push(kv(
            "Review Window",
            match (&p.expires, p.expires_secs) {
                (Some(at), Some(s)) => format!("{} ({at})", csvc::auto_reject_text(s)),
                _ => "no limit".to_string(),
            },
        ));
    }
    opt_row(&mut rows, "Status Reason", p.status_reason.as_deref());
    rows.extend([
        kv("Title", p.title.as_str()),
        kv("Proposal ID", p.id.as_str()),
        kv("Agent Context", p.context_name.as_str()),
        kv("Agent Context ID", p.context_id.as_str()),
        kv("Change Set ID", p.change_set_id.as_str()),
        kv("Generated By", p.generated_by.as_deref().unwrap_or("not recorded")),
        kv("Content Access", access_text(p.restricted)),
        kv("Created", p.created.as_str()),
        kv("Updated", p.updated.as_str()),
    ]);
    lazy_rows(&mut rows, state, |rows, ids| {
        rows.push(blank());
        rows.push(header("Held by"));
        if ids.is_empty() {
            rows.push(note("AWS named no policy"));
        }
        for id in ids {
            let name = siblings::<ContextPolicy>(all).find(|x| x.id == *id).map_or("(not listed)", |x| x.name.as_str());
            rows.push((format!("  {name}"), id.clone()));
        }
    });
    rows
}

fn access_text(restricted: bool) -> &'static str {
    if restricted { "restricted to end users allowed to read it" } else { "anyone with access to the agent context" }
}

fn change_set_overview(c: &ContextChangeSet, all: &[Box<dyn Resource>]) -> Rows {
    let mut rows = vec![
        kv("Change Set ID", c.id.as_str()),
        kv("Status", c.status.as_str()),
        kv("Agent Context", c.context_name.as_str()),
        kv("Agent Context ID", c.context_id.as_str()),
        kv("Generated By", c.generated_by.as_deref().unwrap_or("not recorded")),
        kv("Content Access", access_text(c.restricted)),
        kv("Created", c.created.as_str()),
        kv("Updated", c.updated.as_str()),
    ];
    opt_row(&mut rows, "Status Reason", c.status_reason.as_deref());
    match c.status.as_str() {
        "SUPPRESSED" => rows.push(note("· never applied: a policy denied it or its proposal closed unapproved")),
        "FAILED" => rows.push(note("· AWS may still retry it")),
        _ => {}
    }
    if let Some(p) = siblings::<ContextProposal>(all).find(|p| p.change_set_id == c.id) {
        rows.push(blank());
        rows.push(header("Waiting for review"));
        rows.push(proposal_row(p));
    }
    rows
}

fn operations(restricted: bool, state: Option<&Lazy<(Vec<ContextOperation>, bool)>>) -> Rows {
    let mut rows = Vec::new();
    lazy_rows(&mut rows, state, |rows, (ops, more)| {
        if ops.is_empty() {
            rows.push(note("No operations"));
            return;
        }
        rows.push(note("· property names only: the values are your data and aren't shown"));
        for o in ops {
            rows.push((format!("  {:<6} {}", o.verb, o.target), String::new()));
            if !o.properties.is_empty() {
                rows.push((format!("         {}", o.properties.join(", ")), String::new()));
            }
        }
        if *more {
            rows.push(note(format!("· only the first {} were read", csvc::MAX_OPERATIONS)));
        }
    });
    if restricted && matches!(state, Some(Lazy::Error(_))) {
        rows.push(note("· this change is restricted: AWS shows it only to end users allowed to read it"));
    }
    rows
}

// ── Task ──────────────────────────────────────────────────────────────────────

fn task_overview(k: &ContextTask, state: Option<&Lazy<ContextTaskDetail>>) -> Rows {
    let mut rows = vec![
        kv("Task ID", k.id.as_str()),
        kv("Name", k.name.as_str()),
        kv("ARN", k.arn.as_str()),
        kv("Type", k.kind.as_str()),
        kv("Status", k.status.as_str()),
    ];
    if k.reason_code.is_some() || k.message.is_some() {
        rows.push(kv("Failure", format!("✗ {}", k.reason_code.as_deref().unwrap_or("no code given"))));
        opt_row(&mut rows, "Failure Message", k.message.as_deref());
    }
    rows.push(kv("Agent Context", k.context_name.as_str()));
    rows.push(kv("Agent Context ID", k.context_id.as_str()));
    rows.push(kv("Created", k.created.as_str()));
    rows.push(kv("Updated", k.updated.as_str()));
    let mut count = |label: &str, n: Option<i64>| rows.extend(n.map(|n| kv(label, n.to_string())));
    count("Documents Analyzed", k.documents_analyzed);
    count("Change Sets Created", k.change_sets_created);
    count("Applied Without Review", k.change_sets_auto_approved);
    lazy_rows(&mut rows, state, |rows, d| {
        if !d.documents.is_empty() {
            rows.push(blank());
            rows.push(header(format!("Documents ({})", d.documents.len())));
            rows.extend(d.documents.iter().map(|(n, t)| (format!("  {n}"), t.clone())));
        }
        if !d.ontologies.is_empty() {
            rows.push(blank());
            rows.push(header(format!("Ontologies ({})", d.ontologies.len())));
            for (id, v) in &d.ontologies {
                let v = v.as_ref().map_or("default version".to_string(), |v| format!("version {v}"));
                rows.push((format!("  {v}"), id.clone()));
            }
        }
        if !d.change_sets.is_empty() {
            rows.push(blank());
            rows.push(header(format!("Change Sets ({})", d.change_sets.len())));
            rows.extend(d.change_sets.iter().map(|id| kv("  Change Set", id.as_str())));
        }
    });
    rows
}
