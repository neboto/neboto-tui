use super::*;
use crate::aws::services::continuum::{
    self as csvc, severity_counts, words, ContinuumDecision, ContinuumEnvironment, ContinuumEvidence,
    ContinuumException, ContinuumFinding, ContinuumFindingDetail, ContinuumIssue, ContinuumIssueDetail,
    ContinuumPentest, ContinuumPentestDetail, ContinuumPolicy, ContinuumPolicyDetail, Listed,
};

type Rows = Vec<(String, String)>;

/// Overview previews stop here.
const PREVIEW: usize = 8;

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

fn loading() -> (String, String) {
    note("Loading…")
}

fn siblings<T: 'static>(all: &[Box<dyn Resource>]) -> impl Iterator<Item = &T> {
    all.iter().filter_map(|r| r.as_any().downcast_ref::<T>())
}

/// A titled block of prose; nothing when there's no text.
fn prose(rows: &mut Rows, title: &str, body: Option<&str>) {
    if let Some(b) = body {
        rows.push(blank());
        rows.push(header(title));
        rows.extend(b.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(note));
    }
}

/// A titled list; nothing when it's empty.
fn list(rows: &mut Rows, title: &str, items: &[String]) {
    if !items.is_empty() {
        rows.push(blank());
        rows.push(header(format!("{title} ({})", items.len())));
        rows.extend(items.iter().map(note));
    }
}

fn opt_row(rows: &mut Rows, k: &str, v: Option<&str>) {
    rows.extend(v.map(|v| kv(k, v)));
}

pub(super) fn render_continuum_split(app: &App, r: &dyn Resource, area: Rect, frame: &mut Frame) {
    let Some(desc) = r.detail_sections() else { return };
    let any = r.as_any();
    let (title, facts): (&str, Vec<String>) = if any.is::<ContinuumEnvironment>() {
        ("Continuum Environment", vec![r.state_label()])
    } else if let Some(i) = any.downcast_ref::<ContinuumIssue>() {
        ("Continuum Issue", vec![i.severity.clone(), i.progress(), i.env_name.clone()])
    } else if let Some(f) = any.downcast_ref::<ContinuumFinding>() {
        ("Continuum Finding", vec![f.severity.clone(), words(&f.status), f.env_name.clone()])
    } else if any.is::<ContinuumPolicy>() {
        ("Supply Chain Policy", r.list_summary().into_iter().collect())
    } else if any.is::<ContinuumDecision>() {
        ("Package Decision", std::iter::once(r.state_label()).chain(r.list_summary()).collect())
    } else {
        ("Continuum Pentest", r.list_summary().into_iter().collect())
    };
    let subtitle = facts.into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(" · ");
    render_simple_split(app, area, frame, title, r.name(), &subtitle, &descriptor_tabs(app, desc));
}

/// Body rows for every Continuum type with a split pane; `None` for the rest.
pub fn continuum_section_lines(
    r: &dyn Resource,
    idx: usize,
    all: &[Box<dyn Resource>],
    lazy: &crate::lazy::LazyStore,
) -> Option<Rows> {
    let any = r.as_any();
    if let Some(e) = any.downcast_ref::<ContinuumEnvironment>() {
        use csvc::ContinuumEnvSection as S;
        return Some(match S::from_index(idx) {
            S::Overview => env_overview(e, all),
            S::Issues => env_issues(e, all),
            S::Sources => env_sources(e, all),
            S::Scans => env_scans(lazy.continuum_scans.get(&e.id)),
            S::Tags => match &e.detail_error {
                Some(err) => error_rows(err),
                None => tag_rows(&e.tags),
            },
        });
    }
    if let Some(i) = any.downcast_ref::<ContinuumIssue>() {
        use csvc::ContinuumIssueSection as S;
        let d = lazy.continuum_issue.get(&i.id);
        return Some(match S::from_index(idx) {
            S::Overview => issue_overview(i, d),
            S::Findings => issue_findings(d, all),
            S::Patches => issue_patches(d),
        });
    }
    if let Some(f) = any.downcast_ref::<ContinuumFinding>() {
        use csvc::ContinuumFindingSection as S;
        let d = lazy.continuum_finding.get(&f.id);
        return Some(match S::from_index(idx) {
            S::Overview => finding_overview(f, d),
            S::Validation => finding_validation(f, d),
            S::Fix => finding_fix(d),
        });
    }
    if let Some(p) = any.downcast_ref::<ContinuumPolicy>() {
        use csvc::ContinuumPolicySection as S;
        let d = lazy.continuum_policy.get(&p.id);
        return Some(match S::from_index(idx) {
            S::Overview => policy_overview(p, d),
            S::Exceptions => policy_exceptions(p, all),
            S::Tags if p.managed_by.is_some() => vec![note("AWS manages this policy; it has no tags of yours")],
            S::Tags => match d {
                None | Some(Lazy::Loading) => vec![loading()],
                Some(Lazy::Error(e)) => error_rows(e),
                Some(Lazy::Loaded(d)) => tag_rows(&d.tags),
            },
        });
    }
    if let Some(d) = any.downcast_ref::<ContinuumDecision>() {
        use csvc::ContinuumDecisionSection as S;
        let evidence = lazy.continuum_evidence.get(&d.id);
        return Some(match S::from_index(idx) {
            S::Overview => decision_facts(d).into_iter().chain(evidence_rows(evidence)).collect(),
            S::Evidence => evidence_rows(evidence),
        });
    }
    if let Some(p) = any.downcast_ref::<ContinuumPentest>() {
        use csvc::ContinuumPentestSection as S;
        let d = lazy.continuum_pentest.get(&p.id);
        let section = S::from_index(idx);
        if section == S::Overview {
            return Some(pentest_overview(p, d));
        }
        return Some(match d {
            None | Some(Lazy::Loading) => vec![loading()],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(d)) => match section {
                S::Findings => pentest_findings(d, usize::MAX),
                S::Runs => pentest_runs(d),
                _ => match &d.scope {
                    Ok(rows) if rows.is_empty() => vec![note("The pentest has no saved settings")],
                    Ok(rows) => rows.clone(),
                    Err(e) => error_rows(e),
                },
            },
        });
    }
    None
}

// ── Environment ───────────────────────────────────────────────────────────────

fn issues_of<'a>(e: &ContinuumEnvironment, all: &'a [Box<dyn Resource>]) -> Vec<&'a ContinuumIssue> {
    let id = e.id.clone();
    siblings::<ContinuumIssue>(all).filter(|i| i.env_id == id).collect()
}

/// `HIGH  SQL injection in search`, with the id `⏎` jumps by as the value.
fn issue_row(i: &ContinuumIssue) -> (String, String) {
    let sev = if i.severity.is_empty() { "unscored" } else { &i.severity };
    (format!("  {sev}  {}", i.name), i.id.clone())
}

/// A count, or why there isn't one: a call that failed is never "none".
fn listed_text(l: &Listed, counts: String, cap: usize) -> String {
    match l {
        Listed::Failed(e) => format!("⚠ {e}"),
        Listed::Read { .. } if counts.is_empty() => "none".to_string(),
        Listed::Read { more: true } => format!("{counts} (of the first {cap} read)"),
        Listed::Read { more: false } => counts,
    }
}

fn env_overview(e: &ContinuumEnvironment, all: &[Box<dyn Resource>]) -> Rows {
    let issues = issues_of(e, all);
    let findings: Vec<&ContinuumFinding> =
        siblings::<ContinuumFinding>(all).filter(|f| f.env_id == e.id).collect();
    let mut rows = vec![
        kv("Environment ID", e.id.as_str()),
        kv("Name", e.name.as_str()),
        kv("ARN", e.arn.as_str()),
        kv("Status", e.status.as_str()),
    ];
    opt_row(&mut rows, "Status Message", e.status_message.as_deref());
    // Dates go above every group header: JSON output nests a row under the
    // header before it, so after the prose their path would vary.
    rows.push(kv("Created", e.created.as_str()));
    opt_row(&mut rows, "Updated", e.updated.as_deref());

    rows.push(blank());
    let sev = severity_counts(issues.iter().map(|i| i.severity.as_str()));
    rows.push(kv("Issues", listed_text(&e.issues, sev, csvc::MAX_ISSUES)));
    let mut by_status = std::collections::BTreeMap::<&str, usize>::new();
    for f in &findings {
        *by_status.entry(f.status.as_str()).or_default() += 1;
    }
    let st = by_status.iter().map(|(s, n)| format!("{n} {}", words(s))).collect::<Vec<_>>().join(" · ");
    rows.push(kv("Findings", listed_text(&e.findings, st, csvc::MAX_FINDINGS)));
    match &e.latest_scan {
        Some(s) => {
            rows.push(kv("Latest Scan", s.summary()));
            rows.extend(s.failure.iter().map(|f| kv("Scan Failure", format!("✗ {f}"))));
        }
        None if e.detail_error.is_none() => rows.push(kv("Latest Scan", "none yet")),
        None => {}
    }

    if !issues.is_empty() {
        rows.push(blank());
        rows.push(header("Top Issues"));
        rows.extend(issues.iter().take(PREVIEW).map(|i| issue_row(i)));
        if issues.len() > PREVIEW {
            rows.push(note(format!("· {} more — 2 Issues", issues.len() - PREVIEW)));
        }
    }

    rows.push(blank());
    rows.push(header("Settings"));
    if let Some(err) = &e.detail_error {
        rows.push(note(format!("⚠ {err}")));
    } else {
        rows.push(kv("Scan Frequency", e.scan_frequency.as_deref().map_or("—".to_string(), csvc::frequency_text)));
        rows.push(kv(
            "Focus Mode",
            match e.focus_mode.as_deref() {
                Some("FOCUSED") => "FOCUSED (medium and below aren't pursued)".to_string(),
                Some("COMPREHENSIVE") => "COMPREHENSIVE (every severity)".to_string(),
                // The API documents this default for an unset mode.
                None => "COMPREHENSIVE by default (every severity)".to_string(),
                Some(other) => other.to_string(),
            },
        ));
        rows.push(kv(
            "Issue Budget",
            match e.issue_budget {
                Some(n) if n > 0 => format!("{n} new issues per scan"),
                _ => "no cap".to_string(),
            },
        ));
        if e.focus_mode.as_deref() == Some("FOCUSED") || e.issue_budget.is_some_and(|n| n > 0) {
            rows.push(note("· AWS never lists the scan findings these two settings skip"));
        }
        rows.push(kv("Patch Creation", e.patch_policy.as_deref().unwrap_or("—")));
        rows.extend(e.allowed_domains.iter().map(|d| kv("Allowed Domain", d.as_str())));
        opt_row(&mut rows, "Collector Role", e.collector_role.as_deref());
    }
    rows
}

fn env_issues(e: &ContinuumEnvironment, all: &[Box<dyn Resource>]) -> Rows {
    if let Listed::Failed(err) = &e.issues {
        return error_rows(err);
    }
    let issues = issues_of(e, all);
    if issues.is_empty() {
        return vec![note("No issues in this environment")];
    }
    let mut rows: Rows = issues.iter().map(|i| issue_row(i)).collect();
    if e.issues == (Listed::Read { more: true }) {
        rows.push(note(format!("· only the first {} were read", csvc::MAX_ISSUES)));
    }
    rows
}

fn env_sources(e: &ContinuumEnvironment, all: &[Box<dyn Resource>]) -> Rows {
    if let Some(err) = &e.detail_error {
        return error_rows(err);
    }
    let mut rows = vec![header(format!("Code ({})", e.sources.len()))];
    if e.sources.is_empty() {
        rows.push(note("No repository or bucket: there is nothing to scan"));
    }
    for s in &e.sources {
        let via = siblings::<csvc::ContinuumIntegration>(all).find(|i| i.id == s.integration_id);
        let via = via.map(|i| format!("  ·  {}", i.name)).unwrap_or_default();
        rows.push((format!("  {}{via}", s.what), s.integration_id.clone()));
    }
    if !e.pentest_resources.is_empty() || !e.target_domains.is_empty() {
        rows.push(blank());
        rows.push(header("Pentests may use"));
        rows.extend(e.target_domains.iter().map(|d| kv("Target Domain ID", d.as_str())));
        rows.extend(e.pentest_resources.iter().cloned());
    }
    rows
}

fn env_scans(state: Option<&Lazy<(Vec<csvc::ContinuumScan>, bool)>>) -> Rows {
    match state {
        None | Some(Lazy::Loading) => vec![loading()],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded((scans, _))) if scans.is_empty() => vec![note("No scans yet")],
        Some(Lazy::Loaded((scans, more))) => {
            let mut rows = Vec::new();
            for s in scans {
                rows.push(kv(&s.id, s.summary()));
                rows.extend(s.failure.iter().map(|f| kv("  Failure", format!("✗ {f}"))));
            }
            if *more {
                rows.push(note(format!("· only {} scans were read", scans.len())));
            }
            rows
        }
    }
}

// ── Issue ─────────────────────────────────────────────────────────────────────

fn issue_overview(i: &ContinuumIssue, state: Option<&Lazy<ContinuumIssueDetail>>) -> Rows {
    let mut rows = vec![
        kv("Issue ID", i.id.as_str()),
        kv("Name", i.name.as_str()),
        kv("ARN", i.arn.as_str()),
        kv("Environment", i.env_name.as_str()),
        kv("Environment ID", i.env_id.as_str()),
        blank(),
        kv("Severity", if i.severity.is_empty() { "not scored yet" } else { &i.severity }),
    ];
    rows.extend(i.confidence.map(|c| kv("Confidence", c.to_string())));
    rows.push(kv("Processing", i.progress()));
    if i.status == "COMPLETED" {
        rows.push(note("· Continuum has finished with it; that doesn't mean a fix was merged"));
    }
    opt_row(&mut rows, "Status Reason", i.status_reason.as_deref());
    opt_row(&mut rows, "Status Message", i.status_message.as_deref());
    opt_row(&mut rows, "Repository", i.repository.as_deref());
    opt_row(&mut rows, "Integration ID", i.integration_id.as_deref());
    rows.push(kv("Created", i.created.as_str()));
    opt_row(&mut rows, "Updated", i.updated.as_deref());
    match state {
        None | Some(Lazy::Loading) => rows.push(loading()),
        Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(Lazy::Loaded(d)) => {
            rows.push(kv("Patches", patch_text(d)));
            rows.push(kv("Findings", d.finding_ids.len().to_string()));
            prose(&mut rows, "Synopsis", Some(d.synopsis.as_str()).filter(|s| !s.is_empty()));
            prose(&mut rows, "Risk Assessment", d.severity_reasoning.as_deref());
            prose(&mut rows, "Summary", d.summary.as_deref());
        }
    }
    rows
}

/// `✓ SUCCEEDED · 2 of 2 delivered`: a delivered patch is a pull request
/// opened (or an object written), not a merge.
fn patch_text(d: &ContinuumIssueDetail) -> String {
    match &d.patch {
        None => "none".to_string(),
        Some(p) => {
            let mark = match p.status.as_str() {
                "SUCCEEDED" => "✓ ",
                "FAILED" => "✗ ",
                _ => "",
            };
            format!("{mark}{} · {} of {} delivered", p.status, p.succeeded, p.total)
        }
    }
}

fn issue_findings(state: Option<&Lazy<ContinuumIssueDetail>>, all: &[Box<dyn Resource>]) -> Rows {
    match state {
        None | Some(Lazy::Loading) => vec![loading()],
        Some(Lazy::Error(e)) => error_rows(e),
        Some(Lazy::Loaded(d)) if d.finding_ids.is_empty() => vec![note("No findings behind this issue")],
        Some(Lazy::Loaded(d)) => d
            .finding_ids
            .iter()
            .map(|id| match siblings::<ContinuumFinding>(all).find(|f| &f.id == id) {
                Some(f) => (format!("  {}  {}", f.severity, f.title), id.clone()),
                None => kv("  (not among the findings read)", id.as_str()),
            })
            .collect(),
    }
}

fn issue_patches(state: Option<&Lazy<ContinuumIssueDetail>>) -> Rows {
    let d = match state {
        None | Some(Lazy::Loading) => return vec![loading()],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(d)) => d,
    };
    let mut rows = vec![kv("Patches", patch_text(d))];
    if let Some(p) = &d.patch {
        rows.push(note("· delivered means the pull request or file was created, not merged"));
        if p.failed > 0 {
            rows.push(kv("Failed", p.failed.to_string()));
        }
        rows.extend(p.failure_reasons.iter().map(|r| kv("Failure Reason", format!("✗ {}", words(r)))));
        rows.extend(p.skipped_reasons.iter().map(|r| kv("Skipped Because", words(r))));
    }
    rows.extend(d.evidence.iter().map(|e| kv("Validation Evidence", words(e))));
    rows.push(blank());
    match &d.artifacts {
        Err(e) => {
            rows.push(header("Artifacts"));
            rows.extend(error_rows(e));
        }
        Ok((a, more)) => {
            rows.push(header(format!("Artifacts ({}{})", a.len(), if *more { "+" } else { "" })));
            if a.is_empty() {
                rows.push(note("None"));
            } else {
                rows.push(note("· listed only: their contents (proofs, patches) are never read"));
            }
            for x in a {
                let by = x.producer.as_ref().map(|p| format!(" · {p}")).unwrap_or_default();
                rows.push((
                    format!("  {}", words(&x.kind)),
                    format!("{} · {} bytes{by} · {}", x.created, x.bytes, x.id),
                ));
            }
        }
    }
    rows
}

// ── Finding ───────────────────────────────────────────────────────────────────

fn finding_overview(f: &ContinuumFinding, state: Option<&Lazy<ContinuumFindingDetail>>) -> Rows {
    let mut rows = vec![
        kv("Finding ID", f.id.as_str()),
        kv("Title", f.title.as_str()),
        kv("ARN", f.arn.as_str()),
        kv("Environment", f.env_name.as_str()),
        kv("Environment ID", f.env_id.as_str()),
        blank(),
        kv("Severity", f.severity.as_str()),
        kv("Status", words(&f.status)),
    ];
    opt_row(&mut rows, "Status Message", f.status_message.as_deref());
    rows.extend(f.discard_reason.iter().map(|r| kv("Discarded Because", words(r))));
    rows.extend(f.not_pursued_reason.iter().map(|r| {
        kv(
            "Not Pursued Because",
            match r.as_str() {
                "FOCUS_MODE" => "its severity is below the environment's focus mode".to_string(),
                "ISSUE_BUDGET" => "the scan reached its issue budget".to_string(),
                other => words(other),
            },
        )
    }));
    opt_row(&mut rows, "Issue ID", f.issue_id.as_deref());
    opt_row(&mut rows, "Duplicate Of", f.duplicate_of.as_deref());
    rows.push(blank());
    let detail = match state {
        Some(Lazy::Loaded(d)) => Some(d),
        _ => None,
    };
    let place = detail.and_then(|d| d.location.as_deref()).or(f.file_path.as_deref());
    opt_row(&mut rows, "Location", place);
    opt_row(&mut rows, "Repository", f.repository.as_deref());
    opt_row(&mut rows, "Integration ID", f.integration_id.as_deref());
    let how = if f.submitted { " (submitted to Continuum)" } else { "" };
    rows.push(kv("Reported By", format!("{}{how}", f.source)));
    if f.submitted {
        rows.push(kv("Reporter's ID", f.source_id.as_str()));
    }
    rows.push(kv("Reported", f.reported.as_str()));
    opt_row(&mut rows, "Completed", f.completed.as_deref());
    opt_row(&mut rows, "Scan ID", f.scan_run_id.as_deref());
    match state {
        None | Some(Lazy::Loading) => rows.push(loading()),
        Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(Lazy::Loaded(d)) => {
            opt_row(&mut rows, "Product", d.product.as_deref());
            opt_row(&mut rows, "Category", d.category.as_deref());
            opt_row(&mut rows, "CVE", d.cve.as_deref());
            rows.extend(d.cvss.map(|c| kv("CVSS", c.to_string())));
            if !d.cwe.is_empty() {
                rows.push(kv("CWE", d.cwe.join(", ")));
            }
            opt_row(&mut rows, "OWASP", d.owasp.as_deref());
            if !d.mitre.is_empty() {
                rows.push(kv("MITRE ATT&CK", d.mitre.join(", ")));
            }
            opt_row(&mut rows, "First Seen", d.first_seen.as_deref());
            if d.has_code {
                rows.push(note("· the vulnerable code isn't shown: it can hold a secret"));
            }
            prose(&mut rows, "Summary", d.summary.as_deref());
            prose(&mut rows, "Description", d.description.as_deref());
            if !d.resources.is_empty() {
                rows.push(blank());
                rows.push(header(format!("Resources ({})", d.resources.len())));
                rows.extend(d.resources.iter().map(|(n, uid)| (format!("  {n}"), uid.clone())));
            }
            if !d.posture.is_empty() {
                rows.push(blank());
                rows.push(header("Compliance"));
                rows.extend(d.posture.iter().cloned());
            }
        }
    }
    rows
}

fn finding_validation(f: &ContinuumFinding, state: Option<&Lazy<ContinuumFindingDetail>>) -> Rows {
    let d = match state {
        None | Some(Lazy::Loading) => return vec![loading()],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(d)) => d,
    };
    let mut rows = Vec::new();
    match &d.validation {
        None => rows.push(note("Continuum hasn't validated this finding")),
        Some(v) => {
            rows.push(kv(
                "Verdict",
                match v.verdict.as_str() {
                    "TRUE_POSITIVE" => "✗ true positive (real and actionable)".to_string(),
                    "BENIGN_TRUE_POSITIVE" => "benign true positive (real, but controls cap the risk)".to_string(),
                    "FALSE_POSITIVE" => "✓ false positive (the behavior isn't there)".to_string(),
                    "NEEDS_REVIEW" => "⚠ needs review (no confident verdict)".to_string(),
                    other => words(other),
                },
            ));
            rows.extend(v.confidence.map(|c| kv("Confidence", c.to_string())));
            rows.extend(v.blocking_reason.iter().map(|b| kv("Blocked Because", words(b))));
            rows.extend(v.severity_adjustment.iter().map(|s| kv("Severity Adjustment", words(s))));
            prose(&mut rows, "Rationale", v.rationale.as_deref());
            list(&mut rows, "Preconditions", &v.preconditions);
            list(&mut rows, "Mitigating Controls", &v.mitigating_controls);
            list(&mut rows, "Evidence", &v.evidence);
        }
    }
    prose(&mut rows, "Discard Reasoning", f.discard_reasoning.as_deref());
    list(&mut rows, "Relevant Inputs", &d.inputs);
    list(&mut rows, "Steps to Reproduce", &d.steps);
    rows
}

fn finding_fix(state: Option<&Lazy<ContinuumFindingDetail>>) -> Rows {
    let d = match state {
        None | Some(Lazy::Loading) => return vec![loading()],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(d)) => d,
    };
    let mut rows = Vec::new();
    prose(&mut rows, "Mitigation", d.mitigation.as_deref());
    list(&mut rows, "Affected Packages", &d.packages);
    list(&mut rows, "References", &d.references);
    for v in &d.vulnerabilities {
        rows.push(blank());
        rows.push(header(v.title.as_str()));
        if !v.ids.is_empty() {
            rows.push(kv("IDs", v.ids.join(", ")));
        }
        rows.extend(v.cvss.map(|c| kv("CVSS", c.to_string())));
        opt_row(&mut rows, "Fix Coverage", v.fix_coverage.as_deref());
        rows.extend(v.locations.iter().map(|l| kv("Location", l.as_str())));
        rows.extend(v.packages.iter().map(|p| kv("Package", p.as_str())));
        opt_row(&mut rows, "Description", v.description.as_deref());
        opt_row(&mut rows, "Remediation", v.remediation.as_deref());
        rows.extend(v.references.iter().map(|r| kv("Reference", r.as_str())));
    }
    if rows.is_empty() {
        rows.push(note("No fix given with this finding; its issue may have a patch"));
    }
    rows
}

// ── Supply chain ──────────────────────────────────────────────────────────────

fn policy_overview(p: &ContinuumPolicy, state: Option<&Lazy<ContinuumPolicyDetail>>) -> Rows {
    let mut rows = vec![kv("Policy ID", p.id.as_str()), kv("Name", p.name.as_str()), kv("ARN", p.arn.as_str())];
    rows.push(kv("Managed By", p.managed_by.as_deref().unwrap_or("this account")));
    opt_row(&mut rows, "Created", p.created.as_deref());
    opt_row(&mut rows, "Updated", p.updated.as_deref());
    let d = match state {
        None | Some(Lazy::Loading) => {
            rows.push(loading());
            return rows;
        }
        Some(Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(Lazy::Loaded(d)) => d,
    };
    opt_row(&mut rows, "Description", d.description.as_deref());
    rows.push(blank());
    rows.push(header(format!("Rules ({})", d.rules.len())));
    if d.rules.is_empty() {
        rows.push(note("No rules: this policy denies nothing"));
    }
    for r in &d.rules {
        let effect = match r.mode.as_str() {
            "ENFORCE" => "ENFORCE: denies a package when",
            "AUDIT" => "AUDIT: only records a package when",
            other => other,
        };
        // The id flush and its conditions indented: JSON output nests them
        // under their own rule only in that shape.
        rows.push(kv(&r.id, effect));
        if r.conditions.is_empty() {
            rows.push(kv("    (no conditions given)", ""));
        }
        for (n, c) in r.conditions.iter().enumerate() {
            rows.push(kv(&format!("    {}{c}", if n == 0 { "" } else { "and " }), ""));
        }
    }
    rows
}

fn policy_exceptions(p: &ContinuumPolicy, all: &[Box<dyn Resource>]) -> Rows {
    let rows: Rows = siblings::<ContinuumException>(all)
        .filter(|e| e.policy_arn == p.arn)
        .map(|e| (format!("  {}  ·  {}  ·  {}", e.name, e.state_label(), e.expires), e.id.clone()))
        .collect();
    if rows.is_empty() {
        vec![note("No exceptions listed for this policy")]
    } else {
        rows
    }
}

fn decision_facts(d: &ContinuumDecision) -> Rows {
    let mut rows = vec![
        kv("Decision ID", d.id.as_str()),
        kv("Package", d.purl.as_str()),
        blank(),
        kv("Told the Client To", d.enforcement_action.as_str()),
        kv("Policy Result", d.evaluated_action.as_str()),
        kv("Enforcement Mode", d.mode.as_str()),
        kv("Reason", words(&d.reason)),
    ];
    if d.evaluated_action == "DENY" && d.enforcement_action == "ALLOW" {
        rows.push(note("⚠ an audit-mode rule matched, so the package was let through"));
    }
    rows.push(kv("Evaluated", d.evaluated.as_str()));
    rows.push(blank());
    rows
}

fn evidence_rows(state: Option<&Lazy<Vec<ContinuumEvidence>>>) -> Rows {
    let evidence = match state {
        None | Some(Lazy::Loading) => return vec![loading()],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(e)) if e.is_empty() => return vec![note("No evidence: no rule or baseline matched")],
        Some(Lazy::Loaded(e)) => e,
    };
    let mut rows = Vec::new();
    for e in evidence {
        match e {
            ContinuumEvidence::Baseline { arn, vulnerabilities } => {
                rows.push(header("Malicious-package baseline matched"));
                rows.push(kv("Baseline", arn.as_str()));
                rows.extend(vulnerabilities.iter().map(|v| kv("Vulnerability", v.as_str())));
            }
            ContinuumEvidence::Rule { policy_arn, rule_id, mode } => {
                rows.push(header("Policy rule matched"));
                rows.push(kv("Policy", policy_arn.as_str()));
                rows.push(kv("Rule", format!("{rule_id} ({mode})")));
            }
            ContinuumEvidence::Exception { arn, policy_arn, rule_ids } => {
                rows.push(header("Policy exception applied"));
                rows.push(kv("Exception", arn.as_str()));
                rows.push(kv("Policy", policy_arn.as_str()));
                rows.push(kv("Suppressed Rules", rule_ids.join(", ")));
            }
        }
        rows.push(blank());
    }
    rows
}

// ── Pentest ───────────────────────────────────────────────────────────────────

fn pentest_overview(p: &ContinuumPentest, state: Option<&Lazy<ContinuumPentestDetail>>) -> Rows {
    let mut rows = vec![
        kv("Pentest ID", p.id.as_str()),
        kv("Title", p.title.as_str()),
        kv("Environment", p.env_name.as_str()),
        kv("Environment ID", p.env_id.as_str()),
    ];
    opt_row(&mut rows, "Created", p.created.as_deref());
    opt_row(&mut rows, "Updated", p.updated.as_deref());
    rows.push(blank());
    match state {
        None | Some(Lazy::Loading) => rows.push(loading()),
        Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
        Some(Lazy::Loaded(d)) => {
            match d.runs.first() {
                Some(r) => rows.push(kv("Latest Run", run_text(r))),
                None => rows.push(kv("Latest Run", "never run")),
            }
            if let (Some(_), Ok((f, more))) = (ContinuumPentestDetail::findings_run(&d.runs), &d.findings) {
                let n = severity_counts(f.iter().map(|x| x.risk.as_str()));
                let n = if n.is_empty() { "none".to_string() } else { n };
                rows.push(kv("Findings", format!("{n}{}", if *more { " (more not read)" } else { "" })));
            }
            rows.push(blank());
            rows.extend(pentest_findings(d, PREVIEW));
        }
    }
    rows
}

fn run_text(r: &csvc::ContinuumRun) -> String {
    let mark = match r.status.as_str() {
        "COMPLETED" => "✓ ",
        "FAILED" => "✗ ",
        _ => "",
    };
    let kind = if r.kind.is_empty() { String::new() } else { format!(" · {}", words(&r.kind)) };
    format!("{mark}{}{kind} · {}", words(&r.status), r.created)
}

fn pentest_findings(d: &ContinuumPentestDetail, cap: usize) -> Rows {
    let Some(run) = ContinuumPentestDetail::findings_run(&d.runs) else {
        return vec![note("No full run yet, so no findings")];
    };
    let (found, more) = match &d.findings {
        Ok(f) => f,
        Err(e) => return error_rows(e),
    };
    let mut rows = vec![header(format!("Findings of the run from {} ({})", run.created, words(&run.status)))];
    if found.is_empty() {
        rows.push(note(if matches!(run.status.as_str(), "COMPLETED" | "FAILED" | "STOPPED") {
            "None"
        } else {
            "None so far"
        }));
    }
    for f in found.iter().take(cap) {
        let risk = if f.risk.is_empty() { "unrated" } else { &f.risk };
        let facts: Vec<String> = [
            Some(words(&f.status)),
            f.risk_type.as_deref().map(words),
            f.confidence.as_deref().map(|c| format!("confidence: {}", words(c))),
            f.validation.as_deref().map(words),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
        rows.push((format!("  {risk}  {}", f.name), facts.join(" · ")));
    }
    if found.len() > cap {
        rows.push(note(format!("· {} more — 2 Findings", found.len() - cap)));
    } else if *more {
        rows.push(note(format!("· only the first {} were read", found.len())));
    }
    rows
}

fn pentest_runs(d: &ContinuumPentestDetail) -> Rows {
    if d.runs.is_empty() {
        return vec![note("Never run")];
    }
    let mut rows: Rows = d.runs.iter().map(|r| kv(&r.id, run_text(r))).collect();
    if d.runs_more {
        rows.push(note(format!("· only {} runs were read", d.runs.len())));
    }
    rows
}
