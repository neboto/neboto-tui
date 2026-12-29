use super::*;

// ── Inspector finding split pane ─────────────────────────────────────────────────

pub(super) fn render_insp_finding_split(app: &App, finding: &InspFinding, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 4, "");
    let mut block = theme::pane_block("Inspector Finding", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let sev_color = severity_color(&finding.severity_label);
    // The do-now signal: exploitable + fix available.
    let actionable = finding.is_actionable();
    let mut sev_line = vec![
        Span::raw("  "),
        Span::styled("● ", Style::default().fg(sev_color)),
        Span::styled(
            finding.severity_display(),
            Style::default().fg(sev_color).add_modifier(Modifier::BOLD),
        ),
        Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
        Span::styled(finding.finding_type.clone(), Style::default().fg(theme::text_dim())),
    ];
    if let Some(epss) = finding.epss {
        sev_line.push(Span::styled(
            format!("  ·  EPSS {:.1}%", epss * 100.0),
            Style::default().fg(theme::text_dim()),
        ));
    }
    if actionable {
        sev_line.push(Span::styled(
            "  ·  ⚡ exploit + fix",
            Style::default().fg(theme::error()).add_modifier(Modifier::BOLD),
        ));
    }
    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                finding.name().to_string(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(sev_line),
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
    render_section_tab_bar(app, 
        chunks[2],
        frame,
        &descriptor_tabs(app, &crate::aws::services::inspector::INSP_FINDING_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn insp_finding_section_lines(
    finding: &InspFinding,
    section: InspFindingDetailSection,
    intel: Option<&crate::lazy::Lazy<Option<crate::aws::services::inspector::InspThreatIntel>>>,
) -> Vec<(String, String)> {
    match section {
        InspFindingDetailSection::ThreatIntel => insp_threat_intel_lines(finding, intel),
        InspFindingDetailSection::Overview => {
            let mut rows = vec![
                ("Finding ARN".to_string(), finding.arn.clone()),
                ("Title".to_string(), finding.title.clone()),
                ("Type".to_string(), finding.finding_type.clone()),
            ];
            if !finding.cve.is_empty() {
                rows.push(("CVE".to_string(), finding.cve.clone()));
            }
            if !finding.related_vulnerabilities.is_empty() {
                rows.push(("Related".to_string(), finding.related_vulnerabilities.join(", ")));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Risk".to_string(), String::new()));
            rows.push(("Severity".to_string(), finding.severity_display()));
            if finding.inspector_score.is_none() {
                // Without a CVSS there's no Inspector score; say where the
                // severity came from instead of printing a fake 0.0.
                rows.push((
                    String::new(),
                    "· not scored by Inspector yet (no CVSS) — see Vendor Severity".to_string(),
                ));
            }
            if !finding.vendor_severity.is_empty() {
                rows.push(("Vendor Severity".to_string(), finding.vendor_severity.clone()));
            }
            if let Some(e) = finding.epss_display() {
                rows.push(("EPSS".to_string(), e));
            }
            if !finding.cve.is_empty() {
                rows.push(("CISA KEV".to_string(), kev_summary(intel)));
            }
            rows.push(("Fix Available".to_string(), finding.fix_available.clone()));
            rows.push(("Exploit Available".to_string(), finding.exploit_available.clone()));
            if let Some(x) = &finding.last_known_exploit {
                rows.push(("Last Known Exploit".to_string(), x.clone()));
            }
            rows.push(("Status".to_string(), finding.status.clone()));

            rows.push((String::new(), String::new()));
            rows.push(("Affected".to_string(), String::new()));
            rows.push(("Resource".to_string(), finding.resource_display()));
            if !finding.aws_account_id.is_empty() {
                rows.push(("Account".to_string(), finding.aws_account_id.clone()));
            }
            if !finding.resource_region.is_empty() {
                rows.push(("Region".to_string(), finding.resource_region.clone()));
            }
            const PKG_PREVIEW: usize = 8;
            for p in finding.packages.iter().take(PKG_PREVIEW) {
                rows.push(("Package".to_string(), p.clone()));
            }
            if finding.packages.len() > PKG_PREVIEW {
                rows.push((
                    String::new(),
                    format!("· {} more — 2 Vulnerability", finding.packages.len() - PKG_PREVIEW),
                ));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Timeline".to_string(), String::new()));
            if let Some(f) = &finding.first_observed {
                rows.push(("First Observed".to_string(), f.clone()));
            }
            if let Some(l) = &finding.last_observed {
                rows.push(("Last Observed".to_string(), l.clone()));
            }
            if let Some(u) = &finding.updated_at {
                rows.push(("Updated".to_string(), u.clone()));
            }
            if !finding.description.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Description".to_string(), String::new())); // group header
                for line in wrap_plain(&finding.description, 64) {
                    rows.push((format!("  {}", line), String::new()));
                }
            }
            rows
        }
        InspFindingDetailSection::Vulnerability => {
            if finding.vuln_rows.is_empty() {
                return vec![(" No vulnerability detail on this finding".to_string(), String::new())];
            }
            finding.vuln_rows.clone()
        }
        InspFindingDetailSection::Resource => {
            let mut rows = vec![("Resource Type".to_string(), finding.resource_type.clone())];
            if !finding.aws_account_id.is_empty() {
                rows.push(("Account".to_string(), finding.aws_account_id.clone()));
            }
            if !finding.resource_region.is_empty() {
                rows.push(("Region".to_string(), finding.resource_region.clone()));
            }
            rows.push((String::new(), String::new()));
            if finding.resource_id.is_empty() {
                rows.push((" No affected resource".to_string(), String::new()));
            } else {
                // Container images: lead with the human-readable repo/tags; keep
                // the digest ARN as the (jumpable) Resource ID row below.
                if !finding.repository.is_empty() {
                    rows.push(("Repository".to_string(), finding.repository.clone()));
                }
                if !finding.image_tags.is_empty() {
                    rows.push(("Image Tags".to_string(), finding.image_tags.join(", ")));
                }
                // ARN/id row is a cross-service jump anchor (EC2 instance / Lambda / …).
                rows.push(("Resource ID".to_string(), finding.resource_id.clone()));
                rows.extend(finding.resource_rows.iter().cloned());
            }
            rows.push((String::new(), String::new()));
            rows.push(("Tags".to_string(), String::new()));
            rows.extend(tag_rows(&finding.tags));
            rows
        }
        InspFindingDetailSection::Remediation => {
            let mut rows = Vec::new();
            rows.push(("Fix Available".to_string(), finding.fix_available.clone()));
            if finding.remediation_text.is_empty() && finding.remediation_url.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push((" No remediation guidance on this finding".to_string(), String::new()));
                return rows;
            }
            rows.push((String::new(), String::new()));
            rows.push(("Recommendation".to_string(), String::new())); // group header
            if !finding.remediation_text.is_empty() {
                for line in wrap_plain(&finding.remediation_text, 64) {
                    rows.push((format!("  {}", line), String::new()));
                }
            }
            if !finding.remediation_url.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("URL".to_string(), finding.remediation_url.clone()));
            }
            rows
        }
    }
}

// ── Threat intel (BatchGetFindingDetails) ────────────────────────────────────

/// The Overview's one-line CISA KEV answer.
fn kev_summary(intel: Option<&crate::lazy::Lazy<Option<crate::aws::services::inspector::InspThreatIntel>>>) -> String {
    use crate::lazy::Lazy;
    match intel {
        None | Some(Lazy::Loading) => "…".to_string(),
        Some(Lazy::Error(e)) => format!("⚠ {e}"),
        Some(Lazy::Loaded(None)) => "— Inspector has no threat intel for this finding".to_string(),
        Some(Lazy::Loaded(Some(t))) if t.in_kev() => match &t.cisa_due {
            Some(due) => format!("⚠ known exploited · remediation due {due}"),
            None => "⚠ known exploited".to_string(),
        },
        Some(Lazy::Loaded(Some(_))) => "not listed".to_string(),
    }
}

fn insp_threat_intel_lines(
    finding: &InspFinding,
    intel: Option<&crate::lazy::Lazy<Option<crate::aws::services::inspector::InspThreatIntel>>>,
) -> Vec<(String, String)> {
    use crate::lazy::Lazy;
    if finding.cve.is_empty() {
        return vec![(String::new(), "No threat intel — this finding isn't a CVE".to_string())];
    }
    let t = match intel {
        None | Some(Lazy::Loading) => return vec![("Threat intel".to_string(), "Loading…".to_string())],
        Some(Lazy::Error(e)) => return error_rows(e),
        Some(Lazy::Loaded(None)) => {
            return vec![
                (String::new(), "Inspector has no threat intel for this finding".to_string()),
                (String::new(), "· that says nothing about CISA KEV — check the CVE there".to_string()),
            ];
        }
        Some(Lazy::Loaded(Some(t))) => t,
    };
    let mut rows = vec![("CISA KEV".to_string(), String::new())];
    if t.in_kev() {
        rows.push(("Listed".to_string(), format!("⚠ {}", t.cisa_added.clone().unwrap_or_else(|| "yes".to_string()))));
        if let Some(d) = &t.cisa_due {
            rows.push(("Remediation due".to_string(), d.clone()));
        }
        if !t.cisa_action.is_empty() {
            rows.push(("Required action".to_string(), t.cisa_action.clone()));
        }
    } else {
        rows.push((String::new(), "Not on CISA's Known Exploited Vulnerabilities catalogue".to_string()));
    }
    rows.push((String::new(), String::new()));
    rows.push(("Exploitation".to_string(), String::new()));
    match (&t.exploit_first, &t.exploit_last) {
        (None, None) => rows.push((String::new(), "None observed".to_string())),
        (first, last) => {
            if let Some(f) = first {
                rows.push(("First seen".to_string(), f.clone()));
            }
            if let Some(l) = last {
                rows.push(("Last seen".to_string(), l.clone()));
            }
        }
    }
    if let Some(e) = t.epss {
        rows.push(("EPSS".to_string(), format!("{:.4} ({:.1}%)", e, e * 100.0)));
    }
    if let Some(r) = t.risk_score {
        rows.push(("Risk score".to_string(), r.to_string()));
    }
    if !t.ttps.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push((format!("Techniques ({})", t.ttps.len()), String::new()));
        for x in t.ttps.iter().take(20) {
            rows.push((format!("  {x}"), String::new()));
        }
    }
    if !t.tools.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push((format!("Tools ({})", t.tools.len()), String::new()));
        for x in t.tools.iter().take(20) {
            rows.push((format!("  {x}"), String::new()));
        }
    }
    if !t.evidence.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push((format!("Evidence ({})", t.evidence.len()), String::new()));
        for (rule, detail, sev) in t.evidence.iter().take(20) {
            let key = if rule.is_empty() { "Evidence".to_string() } else { rule.clone() };
            let v = match (detail.is_empty(), sev.is_empty()) {
                (false, false) => format!("{sev} · {detail}"),
                (false, true) => detail.clone(),
                (true, false) => sev.clone(),
                (true, true) => "—".to_string(),
            };
            rows.push((key, v));
        }
    }
    if !t.cwes.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push(("CWEs".to_string(), t.cwes.join(", ")));
    }
    if !t.references.is_empty() {
        rows.push((String::new(), String::new()));
        rows.push((format!("References ({})", t.references.len()), String::new()));
        for r in t.references.iter().take(10) {
            rows.push(("Reference".to_string(), r.clone()));
        }
        if t.references.len() > 10 {
            rows.push((String::new(), format!("· {} more", t.references.len() - 10)));
        }
    }
    rows
}

// ── CIS scan split pane ──────────────────────────────────────────────────────

pub(super) fn render_insp_cis_scan_split(
    app: &App,
    scan: &crate::aws::services::inspector::InspCisScan,
    area: Rect,
    frame: &mut Frame,
) {
    let mut subtitle = if scan.status.is_empty() { "—".to_string() } else { scan.status.clone() };
    if let Some(c) = scan.checks_summary() {
        subtitle.push_str(&format!(" · {c}"));
    }
    if !scan.level.is_empty() {
        subtitle.push_str(&format!(" · {}", scan.level));
    }
    render_simple_split(
        app,
        area,
        frame,
        "CIS Scan",
        scan.name(),
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::inspector::INSP_CIS_SCAN_SECTIONS),
    );
}

/// One check row: `✗ 3 failed · 12 passed  Ensure MFA is enabled…`.
fn cis_check_row(c: &crate::aws::services::inspector::InspCisCheck) -> (String, String) {
    let mark = if c.failed > 0 { "✗" } else if c.passed > 0 { "✓" } else { "·" };
    let mut v = format!("{mark} {} failed · {} passed", c.failed, c.passed);
    if c.skipped > 0 {
        v.push_str(&format!(" · {} skipped", c.skipped));
    }
    if !c.title.is_empty() {
        v.push_str(&format!("  {}", c.title));
    }
    (if c.check_id.is_empty() { "—".to_string() } else { c.check_id.clone() }, v)
}

pub fn insp_cis_scan_section_lines(
    scan: &crate::aws::services::inspector::InspCisScan,
    section: crate::aws::services::inspector::InspCisScanDetailSection,
    checks: Option<&crate::lazy::Lazy<(Vec<crate::aws::services::inspector::InspCisCheck>, bool)>>,
) -> Vec<(String, String)> {
    use crate::aws::services::inspector::InspCisScanDetailSection as S;
    use crate::lazy::Lazy;
    match section {
        S::Overview => {
            let dash = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
            let mut rows = vec![
                ("Scan".to_string(), dash(&scan.name)),
                ("Status".to_string(), dash(&scan.status)),
                ("Scan date".to_string(), scan.scan_date.clone().unwrap_or_else(|| "—".to_string())),
                ("Checks".to_string(), scan.checks_summary().unwrap_or_else(|| "—".to_string())),
                ("Level".to_string(), dash(&scan.level)),
                ("Scheduled by".to_string(), dash(&scan.scheduled_by)),
                ("Configuration".to_string(), dash(&scan.config_arn)),
                ("ARN".to_string(), scan.arn.clone()),
                (String::new(), String::new()),
                (format!("Target accounts ({})", scan.target_accounts.len()), String::new()),
            ];
            for a in scan.target_accounts.iter().take(8) {
                rows.push(("Account".to_string(), a.clone()));
            }
            if scan.target_accounts.len() > 8 {
                rows.push((String::new(), format!("· {} more — listed on the scan's configuration", scan.target_accounts.len() - 8)));
            }
            rows.push((String::new(), String::new()));
            rows.push(("Failing checks".to_string(), String::new()));
            match checks {
                None | Some(Lazy::Loading) => rows.push((String::new(), "Loading…".to_string())),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded((list, _))) => {
                    let failing: Vec<_> = list.iter().filter(|c| c.failed > 0).collect();
                    if list.is_empty() {
                        // In progress, failed, cancelled: no results isn't a pass.
                        rows.push((String::new(), "No check results for this scan".to_string()));
                    } else if failing.is_empty() {
                        rows.push((String::new(), "None".to_string()));
                    }
                    for c in failing.iter().take(8) {
                        rows.push(cis_check_row(c));
                    }
                    if failing.len() > 8 {
                        rows.push((String::new(), format!("· {} more — 2 Checks", failing.len() - 8)));
                    }
                }
            }
            rows
        }
        S::Checks => {
            let (list, more) = match checks {
                None | Some(Lazy::Loading) => return vec![("Checks".to_string(), "Loading…".to_string())],
                Some(Lazy::Error(e)) => return error_rows(e),
                Some(Lazy::Loaded((l, m))) => (l, *m),
            };
            if list.is_empty() {
                return vec![(String::new(), "No check results for this scan".to_string())];
            }
            let mut rows = Vec::new();
            for (label, keep) in [
                ("Failing", (|c: &crate::aws::services::inspector::InspCisCheck| c.failed > 0) as fn(&_) -> bool),
                ("Passing", |c| c.failed == 0 && c.passed > 0),
                ("Skipped", |c| c.failed == 0 && c.passed == 0),
            ] {
                let group: Vec<_> = list.iter().filter(|c| keep(c)).collect();
                if group.is_empty() {
                    continue;
                }
                rows.push((String::new(), String::new()));
                rows.push((format!("{label} ({})", group.len()), String::new()));
                for c in group {
                    rows.push(cis_check_row(c));
                }
            }
            if more {
                rows.push((String::new(), String::new()));
                rows.push((String::new(), format!("· first {} checks shown", crate::aws::services::inspector::MAX_CIS_CHECKS)));
            }
            rows
        }
    }
}
