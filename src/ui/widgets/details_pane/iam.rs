use super::*;

// ── Access Analyzer finding split pane ────────────────────────────────────

pub(super) fn render_access_analyzer_split(
    app: &App,
    finding: &AccessAnalyzerFinding,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 2, "");

    let mut block = theme::pane_block("Access Analyzer Finding", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (state_color, state_dot) = match finding.status.as_str() {
        "ACTIVE" if finding.is_public => (theme::error(), "● "),
        "ACTIVE" => (theme::warning(), "◌ "),
        _ => (theme::success(), "● "),
    };
    let header_lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                finding.resource.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(state_dot.to_string(), Style::default().fg(state_color)),
            Span::styled(
                finding.finding_type.clone(),
                Style::default().fg(state_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(finding.resource_type.clone(), Style::default().fg(theme::aws_orange())),
        ]),
        Line::raw(""),
    ];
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
    render_access_analyzer_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_access_analyzer_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::ACCESS_ANALYZER_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn access_analyzer_section_lines(
    finding: &AccessAnalyzerFinding,
    section: AccessAnalyzerDetailSection,
) -> Vec<(String, String)> {
    match section {
        AccessAnalyzerDetailSection::Overview => {
            let mut rows: Vec<(String, String)> = Vec::new();
            rows.push(("Finding".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            rows.push(("  Type".to_string(), finding.finding_type.clone()));
            rows.push(("  Status".to_string(), finding.status.clone()));
            rows.push((
                "  Public".to_string(),
                if finding.is_public { "✗ yes".to_string() } else { "✓ no".to_string() },
            ));
            rows.push(("".to_string(), "".to_string()));
            rows.push(("Resource".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            // The resource ARN carries the value so `Enter` jumps to it.
            rows.push(("  Resource".to_string(), finding.resource.clone()));
            rows.push(("  Resource type".to_string(), finding.resource_type.clone()));
            rows.push(("".to_string(), "".to_string()));
            if let Some(a) = &finding.analyzed_at {
                rows.push(("  Analyzed".to_string(), a.clone()));
            }
            if let Some(u) = &finding.updated_at {
                rows.push(("  Updated".to_string(), u.clone()));
            }
            rows.push(("  Analyzer".to_string(), finding.analyzer_arn.clone()));
            rows
        }
        AccessAnalyzerDetailSection::Access => {
            let mut rows: Vec<(String, String)> = Vec::new();
            rows.push(("Granted to".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            if finding.external_principal.is_empty() {
                rows.push(("  Principal".to_string(), "(none)".to_string()));
            } else {
                rows.push(("  Principal".to_string(), finding.external_principal.clone()));
            }

            rows.push(("".to_string(), "".to_string()));
            rows.push((
                format!("Actions ({})", finding.actions.len()),
                "".to_string(),
            ));
            rows.push(("".to_string(), "".to_string()));
            if finding.actions.is_empty() {
                rows.push(("  (none listed)".to_string(), "".to_string()));
            } else {
                for a in &finding.actions {
                    rows.push((format!("  {}", a), "".to_string()));
                }
            }

            if !finding.condition.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Conditions".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                for (k, v) in &finding.condition {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
            rows
        }
    }
}

// ── Access Analyzer unused-access finding split pane ──────────────────────

pub(super) fn render_access_analyzer_unused_split(
    app: &App,
    finding: &AccessAnalyzerUnusedFinding,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 2, "");

    let mut block = theme::pane_block("Access Analyzer Finding", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (state_color, state_dot) = match finding.status.as_str() {
        "ACTIVE" => (theme::warning(), "◌ "),
        _ => (theme::success(), "● "),
    };
    let header_lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                finding.resource.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(state_dot.to_string(), Style::default().fg(state_color)),
            Span::styled(
                finding.finding_type.clone(),
                Style::default().fg(state_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ·  ", Style::default().fg(theme::text_dim())),
            Span::styled(finding.resource_type.clone(), Style::default().fg(theme::aws_orange())),
        ]),
        Line::raw(""),
    ];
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
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::ACCESS_ANALYZER_UNUSED_SECTIONS);
    render_section_tab_bar(app, chunks[2], frame, &tabs);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

/// Cap on the unused actions one permission finding lists.
const UNUSED_ACTIONS_CAP: usize = 100;
/// Cap on the lines of a recommended policy shown inline.
const RECOMMENDED_POLICY_LINES_CAP: usize = 80;

fn unused_last_accessed_row(
    details: Option<&Lazy<UnusedFindingDetails>>,
) -> Vec<(String, String)> {
    match details {
        None | Some(Lazy::Loading) => vec![("Last accessed".to_string(), "Loading…".to_string())],
        // A failed fetch leaves it unknown, never "none recorded".
        Some(Lazy::Error(_)) => vec![("Last accessed".to_string(), "unknown — see ⚠ in Unused access".to_string())],
        Some(Lazy::Loaded(d)) => vec![(
            "Last accessed".to_string(),
            d.last_accessed.clone().unwrap_or_else(|| "none recorded".to_string()),
        )],
    }
}

pub fn access_analyzer_unused_section_lines(
    finding: &AccessAnalyzerUnusedFinding,
    section: AccessAnalyzerUnusedDetailSection,
    details: Option<&Lazy<UnusedFindingDetails>>,
    recommendation: Option<&Lazy<FindingRecommendation>>,
    archive_rules: Option<&Lazy<Vec<AnalyzerArchiveRule>>>,
) -> Vec<(String, String)> {
    let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
    let blank = || (String::new(), String::new());
    match section {
        AccessAnalyzerUnusedDetailSection::Overview => {
            let mut rows = vec![
                kv("Finding", ""),
                kv("Type", &finding.finding_type),
                kv("Status", &finding.status),
            ];
            rows.extend(unused_last_accessed_row(details));
            rows.push(kv("Analyzed", &finding.analyzed_at));
            rows.push(kv("Updated", &finding.updated_at));
            if let Some(e) = &finding.error {
                rows.push(kv("Analysis error", e));
            }
            rows.push(blank());
            rows.push(kv("Affected resource", ""));
            // The ARN carries the value so `Enter` jumps to the role / user.
            rows.push(kv("Resource", &finding.resource));
            rows.push(kv("Resource type", &finding.resource_type));
            rows.push(kv("Owner account", &finding.owner_account));
            rows.push(blank());
            rows.push(kv("Analyzer", &finding.analyzer_arn));
            rows
        }
        AccessAnalyzerUnusedDetailSection::Unused => {
            let mut rows = Vec::new();
            match details {
                None | Some(Lazy::Loading) => rows.push(kv("", "Loading…")),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded(d)) => {
                    rows.push(kv("Usage", ""));
                    rows.push(kv(
                        "Last accessed",
                        d.last_accessed.as_deref().unwrap_or("none recorded"),
                    ));
                    if let Some(k) = &d.access_key_id {
                        rows.push(kv("Access key id", k));
                    }
                    if let Some(ns) = &d.service_namespace {
                        rows.push(kv("Service", ns));
                    }
                    if !d.actions.is_empty() {
                        rows.push(blank());
                        rows.push(kv(&format!("Unused actions ({})", d.actions.len()), ""));
                        for (action, last) in d.actions.iter().take(UNUSED_ACTIONS_CAP) {
                            rows.push((
                                format!("  {action}"),
                                last.clone().unwrap_or_else(|| "never".to_string()),
                            ));
                        }
                        if d.actions.len() > UNUSED_ACTIONS_CAP {
                            rows.push(kv("", &format!("· {} more not shown", d.actions.len() - UNUSED_ACTIONS_CAP)));
                        }
                    }
                }
            }
            if finding.has_recommendation() {
                rows.push(blank());
                rows.push(kv("Recommendation", ""));
                match recommendation {
                    None | Some(Lazy::Loading) => rows.push(kv("", "Loading…")),
                    Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                    Some(Lazy::Loaded(r)) if r.not_generated => rows.push(kv(
                        "",
                        "· none generated yet — neboto only reads; generate one from the console",
                    )),
                    Some(Lazy::Loaded(r)) => {
                        rows.push(kv("Status", &r.status));
                        if let Some(c) = &r.completed_at {
                            rows.push(kv("Completed", c));
                        }
                        if let Some(e) = &r.error {
                            rows.push(kv("  ⚠ Recommendation error", e));
                        }
                        for (i, s) in r.steps.iter().enumerate() {
                            rows.push(blank());
                            rows.push(kv(&format!("Step {}", i + 1), ""));
                            rows.push(kv("Action", &s.action));
                            if let Some(id) = &s.existing_policy_id {
                                rows.push(kv("Existing policy", id));
                            }
                            if let Some(u) = &s.policy_updated_at {
                                rows.push(kv("Policy updated", u));
                            }
                            if let Some(p) = &s.recommended_policy {
                                rows.push(kv("Recommended policy", ""));
                                let lines: Vec<&str> = p.lines().collect();
                                for l in lines.iter().take(RECOMMENDED_POLICY_LINES_CAP) {
                                    rows.push((format!("  {l}"), String::new()));
                                }
                                if lines.len() > RECOMMENDED_POLICY_LINES_CAP {
                                    rows.push(kv(
                                        "",
                                        &format!("· {} more lines not shown", lines.len() - RECOMMENDED_POLICY_LINES_CAP),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            rows
        }
        AccessAnalyzerUnusedDetailSection::ArchiveRules => {
            let mut rows = vec![
                kv("Analyzer", crate::aws::services::iam::analyzer_name_from_arn(&finding.analyzer_arn)),
                blank(),
            ];
            match archive_rules {
                None | Some(Lazy::Loading) => rows.push(kv("", "Loading…")),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded(rules)) if rules.is_empty() => {
                    rows.push(kv("", "No archive rules — nothing is archived on arrival"));
                }
                Some(Lazy::Loaded(rules)) => {
                    rows.push(kv(
                        "",
                        "· findings matching a rule are archived as they arrive, so they never reach the list",
                    ));
                    for r in rules {
                        rows.push(blank());
                        rows.push(kv(&r.name, ""));
                        if r.filter.is_empty() {
                            rows.push(kv("Matches", "everything"));
                        }
                        for (field, cond) in &r.filter {
                            rows.push((format!("  {field}"), cond.clone()));
                        }
                        rows.push(kv("Created", &r.created_at));
                        rows.push(kv("Updated", &r.updated_at));
                    }
                }
            }
            rows
        }
    }
}

#[cfg(test)]
mod access_analyzer_unused_tests {
    use super::*;
    use crate::aws::services::iam::RecommendationStep;

    fn finding(kind: &str) -> AccessAnalyzerUnusedFinding {
        AccessAnalyzerUnusedFinding {
            id: "f-1".into(),
            analyzer_arn: "arn:aws:access-analyzer:us-east-1:123456789012:analyzer/unused".into(),
            finding_type: kind.into(),
            resource: "arn:aws:iam::123456789012:role/legacy".into(),
            resource_type: "AWS::IAM::Role".into(),
            owner_account: "123456789012".into(),
            status: "ACTIVE".into(),
            analyzed_at: "2026-01-01 00:00 UTC".into(),
            updated_at: "2026-01-02 00:00 UTC".into(),
            error: None,
            tags: Default::default(),
        }
    }

    fn val<'a>(rows: &'a [(String, String)], key: &str) -> &'a str {
        rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("<missing>")
    }

    const OV: AccessAnalyzerUnusedDetailSection = AccessAnalyzerUnusedDetailSection::Overview;
    const UN: AccessAnalyzerUnusedDetailSection = AccessAnalyzerUnusedDetailSection::Unused;
    const AR: AccessAnalyzerUnusedDetailSection = AccessAnalyzerUnusedDetailSection::ArchiveRules;

    #[test]
    fn overview_carries_the_resource_arn_for_the_jump_and_last_accessed_once_loaded() {
        let f = finding("UnusedIAMRole");
        let d = Lazy::Loaded(UnusedFindingDetails { last_accessed: Some("2025-06-01 00:00 UTC".into()), ..Default::default() });
        let rows = access_analyzer_unused_section_lines(&f, OV, Some(&d), None, None);
        assert_eq!(val(&rows, "Resource"), "arn:aws:iam::123456789012:role/legacy");
        assert_eq!(val(&rows, "Last accessed"), "2025-06-01 00:00 UTC");
        let loading = access_analyzer_unused_section_lines(&f, OV, None, None, None);
        assert_eq!(val(&loading, "Last accessed"), "Loading…");
    }

    #[test]
    fn a_failed_details_fetch_reads_unknown_not_none_recorded() {
        let f = finding("UnusedIAMRole");
        let e = Lazy::Error("Finding details unavailable: denied".into());
        let ov = access_analyzer_unused_section_lines(&f, OV, Some(&e), None, None);
        assert!(val(&ov, "Last accessed").starts_with("unknown"));
        let un = access_analyzer_unused_section_lines(&f, UN, Some(&e), None, None);
        assert!(un.iter().any(|(k, _)| k.contains("⚠") && k.contains("denied")));
        assert!(!un.iter().any(|(_, v)| v == "none recorded"));
    }

    #[test]
    fn unused_access_lists_actions_and_only_permission_findings_get_a_recommendation() {
        let d = Lazy::Loaded(UnusedFindingDetails {
            last_accessed: None,
            service_namespace: Some("s3".into()),
            actions: vec![("s3:GetObject".into(), None), ("s3:PutObject".into(), Some("2025-01-01 00:00 UTC".into()))],
            ..Default::default()
        });
        let role = access_analyzer_unused_section_lines(&finding("UnusedIAMRole"), UN, Some(&d), None, None);
        assert!(!role.iter().any(|(k, _)| k == "Recommendation"));
        assert_eq!(val(&role, "  s3:GetObject"), "never");
        assert_eq!(val(&role, "Last accessed"), "none recorded");
        let perm = access_analyzer_unused_section_lines(&finding("UnusedPermission"), UN, Some(&d), None, None);
        assert!(perm.iter().any(|(k, _)| k == "Recommendation"));
        assert!(perm.iter().any(|(_, v)| v == "Loading…"));
    }

    #[test]
    fn the_recommendation_renders_all_three_lazy_arms_and_the_not_generated_case() {
        let f = finding("UnusedPermission");
        let none = Lazy::Loaded(UnusedFindingDetails::default());
        let rows = |r: Option<&Lazy<FindingRecommendation>>| access_analyzer_unused_section_lines(&f, UN, Some(&none), r, None);
        assert!(rows(Some(&Lazy::Error("Recommendation unavailable: x".into()))).iter().any(|(k, _)| k.contains("x")));
        let ng = Lazy::Loaded(FindingRecommendation { not_generated: true, ..Default::default() });
        assert!(rows(Some(&ng)).iter().any(|(_, v)| v.contains("none generated")));
        let ok = Lazy::Loaded(FindingRecommendation {
            status: "SUCCEEDED".into(),
            steps: vec![RecommendationStep {
                action: "CREATE_POLICY".into(),
                recommended_policy: Some("{\n  \"Version\": \"2012-10-17\"\n}".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        let r = rows(Some(&ok));
        assert_eq!(val(&r, "Action"), "CREATE_POLICY");
        assert!(r.iter().any(|(k, _)| k.contains("2012-10-17")));
    }

    #[test]
    fn archive_rules_render_all_three_lazy_arms() {
        let f = finding("UnusedIAMRole");
        let rows = |s: Option<&Lazy<Vec<AnalyzerArchiveRule>>>| access_analyzer_unused_section_lines(&f, AR, None, None, s);
        assert!(rows(None).iter().any(|(_, v)| v == "Loading…"));
        assert!(rows(Some(&Lazy::Error("Archive rules unavailable: x".into()))).iter().any(|(k, _)| k.contains("x")));
        assert!(rows(Some(&Lazy::Loaded(vec![]))).iter().any(|(_, v)| v.starts_with("No archive rules")));
        let rule = AnalyzerArchiveRule {
            name: "ignore-ci".into(),
            filter: vec![("resource".into(), "contains ci-".into())],
            created_at: "c".into(),
            updated_at: "u".into(),
        };
        let r = rows(Some(&Lazy::Loaded(vec![rule])));
        assert!(r.iter().any(|(k, v)| k == "ignore-ci" && v.is_empty()));
        assert_eq!(val(&r, "  resource"), "contains ci-");
    }
}

// ── IAM Role split pane ───────────────────────────────────────────────────

pub(super) fn render_iam_role_split(app: &App, role: &IamRole, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;

    let on_policy_row = focused
        && IamRoleDetailSection::from_index(app.detail_section_index()) == IamRoleDetailSection::Permissions
        && {
            let rows = app.get_detail_lines_filtered();
            app.details_selected_index
                .and_then(|i| rows.get(i))
                .map(|(k, v)| iam_permissions_row_target(k, v).is_some())
                .unwrap_or(false)
        };

    let footer = detail_footer(
        app,
        focused,
        crate::aws::services::iam::IAM_ROLE_SECTIONS.len(),
        if on_policy_row { "⏎ open · e edit" } else { "e edit" },
    );

    let mut block = theme::pane_block("IAM Role", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_iam_role_header_lines(role);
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
    render_iam_role_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_iam_role_header_lines(role: &IamRole) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            role.role_name.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(role.arn.clone(), Style::default().fg(theme::text_dim())),
    ]));

    if let Some(created) = &role.create_date {
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("Created {}", created),
                Style::default().fg(theme::text_dim()),
            ),
        ]));
    }

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_iam_role_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_ROLE_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn iam_role_section_lines(
    role: &IamRole,
    section: IamRoleDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamRoleDetails>>,
    docs_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDocs>>,
    instance_profiles: &[(String, String)],
    last_accessed: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamLastAccessed>>,
) -> Vec<(String, String)> {
    match section {
        IamRoleDetailSection::Overview => {
            let mut rows = iam_role_overview_lines(role, details_state);
            rows.extend(iam_role_instance_profile_rows(instance_profiles));
            rows
        }
        IamRoleDetailSection::TrustPolicy => iam_role_trust_policy_lines(role),
        IamRoleDetailSection::Permissions => iam_role_permissions_lines(details_state),
        IamRoleDetailSection::Policies => iam_policy_docs_lines(docs_state),
        IamRoleDetailSection::Tags => lazy_tag_lines(details_state, |d| &d.tags),
        IamRoleDetailSection::LastAccessed => iam_last_accessed_lines(last_accessed, &role.arn),
    }
}

/// Tags rendered off a lazy detail bundle — the IAM `List*` calls omit Tags
/// (documented API behavior), so the section waits on the per-resource Get.
pub(super) fn lazy_tag_lines<T>(
    state: Option<&crate::lazy::Lazy<T>>,
    tags_of: impl Fn(&T) -> &std::collections::HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("".to_string(), "Loading…".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(d)) => {
            let tags = tags_of(d);
            if tags.is_empty() {
                rows.push(("  No tags".to_string(), "".to_string()));
            } else {
                let mut sorted: Vec<(&String, &String)> = tags.iter().collect();
                sorted.sort_by_key(|(k, _)| k.as_str());
                for (k, v) in sorted {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

/// Access Advisor: every service the principal (or policy) grants, most
/// recently used first, then the ones not used in IAM's 400-day tracking
/// period — the least-privilege signal. `subject_arn` hides the "by" column
/// when the last user is the subject itself (always, for a role or user).
pub fn iam_last_accessed_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamLastAccessed>>,
    subject_arn: &str,
) -> Vec<(String, String)> {
    let mut rows = vec![(String::new(), String::new())];
    let report = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(crate::lazy::Lazy::Loaded(r)) => r,
    };
    let (used, unused): (Vec<_>, Vec<_>) =
        report.services.iter().partition(|s| s.last_authenticated_secs.is_some());

    rows.push(("Summary".to_string(), String::new()));
    rows.push((String::new(), String::new()));
    rows.push(("  Services granted".to_string(), report.services.len().to_string()));
    rows.push(("  Accessed".to_string(), used.len().to_string()));
    rows.push((
        "  Not accessed".to_string(),
        if unused.is_empty() {
            "0".to_string()
        } else {
            format!("⚠ {} — candidates to remove", unused.len())
        },
    ));
    if let Some(c) = &report.completed {
        rows.push(("  Report generated".to_string(), c.clone()));
    }
    rows.push((String::new(), String::new()));

    if report.services.is_empty() {
        rows.push((String::new(), "No services granted".to_string()));
        rows.push((String::new(), String::new()));
        return rows;
    }

    if !used.is_empty() {
        rows.push((format!("Accessed ({})", used.len()), String::new()));
        rows.push((String::new(), String::new()));
        for s in &used {
            let secs = s.last_authenticated_secs.unwrap_or_default();
            let mut value = format!("{} · {}", super::ec2::console_age(secs), crate::aws::services::iam::fmt_epoch_secs(secs));
            if let Some(region) = &s.region {
                value.push_str(&format!(" · {region}"));
            }
            if let Some(entity) = s.entity.as_deref().filter(|e| *e != subject_arn) {
                value.push_str(&format!(" · by {}", entity.rsplit('/').next().unwrap_or(entity)));
            }
            if let Some(n) = s.total_entities.filter(|n| *n > 1) {
                value.push_str(&format!(" ({n} principals)"));
            }
            rows.push((format!("  {}", s.service_name), value));
        }
        rows.push((String::new(), String::new()));
    }

    if !unused.is_empty() {
        rows.push((format!("Not accessed in 400 days ({})", unused.len()), String::new()));
        rows.push((String::new(), String::new()));
        for s in &unused {
            rows.push((format!("  {}", s.service_name), s.namespace.clone()));
        }
        rows.push((String::new(), String::new()));
    }
    rows.push((
        String::new(),
        "· IAM tracks 400 days of access; regions added to tracking later report less".to_string(),
    ));
    rows.push((String::new(), String::new()));
    rows
}

/// Identity + configuration at a glance. The ARN row is `y`-copyable, which is
/// the whole point — it's the section users land on.
pub(super) fn iam_role_overview_lines(
    role: &IamRole,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamRoleDetails>>,
) -> Vec<(String, String)> {
    let mut rows = vec![
        ("Identity".to_string(), "".to_string()),
        ("".to_string(), "".to_string()),
        ("  Role Name".to_string(), role.role_name.clone()),
        ("  ARN".to_string(), role.arn.clone()),
        ("  Role ID".to_string(), role.role_id.clone()),
        ("  Path".to_string(), role.path.clone()),
    ];
    if let Some(desc) = role.description.as_deref().filter(|d| !d.is_empty()) {
        rows.push(("  Description".to_string(), desc.to_string()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows.push(("Configuration".to_string(), "".to_string()));
    rows.push(("".to_string(), "".to_string()));
    rows.push((
        "  Created".to_string(),
        role.create_date.clone().unwrap_or_else(|| "—".to_string()),
    ));
    if let Some(d) = role.max_session_duration {
        rows.push((
            "  Max Session".to_string(),
            format!("{}h ({}s)", d / 3600, d),
        ));
    }
    // Last-used rides the lazy GetRole (ListRoles omits RoleLastUsed).
    match details_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Last Activity".to_string(), "Loading…".to_string()));
        }
        Some(crate::lazy::Lazy::Error(_)) => {
            // The Permissions section renders the fetch error in full.
            rows.push(("  Last Activity".to_string(), "—".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(d)) => {
            let activity = match (&d.last_used_date, &d.last_used_region) {
                (Some(date), Some(region)) => format!("{} ({})", date, region),
                (Some(date), None) => date.clone(),
                _ => "Not tracked (or never used)".to_string(),
            };
            rows.push(("  Last Activity".to_string(), activity));
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

/// The instance profiles wrapping this role — what an EC2 instance shows
/// instead of the role. Rows are `("  {name}", profile ARN)`, which the IAM
/// ARN classifier makes jumpable to the Profiles sub-tab.
fn iam_role_instance_profile_rows(profiles: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows = vec![("Instance Profiles".to_string(), String::new()), (String::new(), String::new())];
    if profiles.is_empty() {
        rows.push(("  (none)".to_string(), String::new()));
    }
    for (name, arn) in profiles {
        rows.push((format!("  {name}"), arn.clone()));
    }
    rows.push((String::new(), String::new()));
    rows
}

/// A short read of the role's OIDC web-identity statements (provider,
/// audience, subject conditions, `sts:RoleAuthorizedByIdp`) for the top of the
/// Trust Policy section. Empty when the trust policy has none.
/// The provider row is `("  Provider", arn)`, which `⏎` jumps on.
fn iam_role_web_identity_rows(role: &IamRole) -> Vec<(String, String)> {
    use crate::audit::oidc_trust::{analyze, ClaimCondition};
    let trusts = role.trust_policy_raw.as_deref().map(analyze).unwrap_or_default();
    let cond = |c: &ClaimCondition| format!("{}  {}", c.operator, c.values.join(", "));
    let mut rows = Vec::new();
    for t in &trusts {
        rows.push(("Web Identity".to_string(), String::new()));
        rows.push((String::new(), String::new()));
        rows.push(("  Provider".to_string(), t.provider_arn.clone()));
        let aud: Vec<_> = t.claims.iter().filter(|c| c.claim == "aud").collect();
        if aud.is_empty() {
            rows.push(("  Audience".to_string(), "— (not checked)".to_string()));
        }
        for c in aud {
            rows.push(("  Audience".to_string(), cond(c)));
        }
        let subject: Vec<_> = t.claims.iter().filter(|c| c.claim != "aud").collect();
        if subject.is_empty() {
            rows.push(("  Subject".to_string(), "— (not checked)".to_string()));
        }
        for c in subject {
            rows.push((format!("  {}", c.claim), cond(c)));
        }
        for c in &t.authorized_by_idp {
            rows.push(("  sts:RoleAuthorizedByIdp".to_string(), cond(c)));
        }
        match &t.open_reason {
            Some(r) => rows.push((format!("  ⚠ {r}"), String::new())),
            None => rows.push(("  ✓ the identity is restricted".to_string(), String::new())),
        }
        rows.push((String::new(), String::new()));
    }
    if !rows.is_empty() {
        rows.push(("Trust Policy".to_string(), String::new()));
    }
    rows
}

pub(super) fn iam_role_trust_policy_lines(role: &IamRole) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    rows.extend(iam_role_web_identity_rows(role));
    let doc = role
        .trust_policy_raw
        .as_deref()
        .map(crate::aws::services::iam::pretty_policy_document)
        .unwrap_or_else(|| "No trust policy".to_string());
    for line in doc.lines() {
        rows.push((format!("  {}", line), "".to_string()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

/// What a selected row in the Permissions section refers to: `e` fetches
/// that policy's document, `⏎` goes to it (a managed row's `→` jump, an
/// inline row's document in the Policies section).
pub enum IamPermissionsRowTarget {
    Managed { arn: String },
    Inline { name: String },
}

/// Classify a Permissions-section row by its key/value shape:
/// managed policy rows are `("  {name}", "{arn}")`, inline rows are
/// `("  {name}", "inline")` (`iam_policy_attachment_rows` — change the two
/// together). Group headers and blank spacers don't start with two spaces,
/// so they're naturally excluded.
pub fn iam_permissions_row_target(key: &str, value: &str) -> Option<IamPermissionsRowTarget> {
    if !key.starts_with("  ") {
        return None;
    }
    let name = key.trim().to_string();
    if name.is_empty() || name == "(none)" {
        return None;
    }
    if value.starts_with("arn:") {
        Some(IamPermissionsRowTarget::Managed { arn: value.to_string() })
    } else if value == "inline" {
        Some(IamPermissionsRowTarget::Inline { name })
    } else {
        None
    }
}

pub(super) fn iam_role_permissions_lines(
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamRoleDetails>>,
) -> Vec<(String, String)> {
    match details_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            vec![("".to_string(), "Loading permissions…".to_string())]
        }
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => {
            let mut rows = iam_policy_attachment_rows(&d.managed_policies, &d.inline_policy_names);
            rows.push(("".to_string(), "".to_string()));
            if let Some(boundary) = &d.permissions_boundary {
                rows.push(("Permissions Boundary".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                rows.push(("  Boundary".to_string(), boundary.clone()));
                rows.push(("".to_string(), "".to_string()));
            }
            rows
        }
    }
}

// ── IAM Policy split pane ─────────────────────────────────────────────────

pub(super) fn render_iam_policy_split(app: &App, policy: &IamPolicy, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;

    let footer = detail_footer(app, focused, crate::aws::services::iam::IAM_POLICY_SECTIONS.len(), "");

    let mut block = theme::pane_block("IAM Policy", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = build_iam_policy_header_lines(policy);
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
    render_iam_policy_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn build_iam_policy_header_lines(policy: &IamPolicy) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            policy.policy_name.clone(),
            Style::default()
                .fg(crate::ui::theme::text_primary())
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(policy.policy_arn.clone(), Style::default().fg(theme::text_dim())),
    ]));

    lines.push(Line::from(vec![
        Span::raw("  "),
        Span::styled(
            format!("{} attachments", policy.attachment_count),
            Style::default().fg(theme::text_dim()),
        ),
    ]));

    if let Some(created) = &policy.create_date {
        let updated_suffix = policy
            .update_date
            .as_deref()
            .map(|u| format!("  ·  Updated {}", u))
            .unwrap_or_default();
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("Created {}{}", created, updated_suffix),
                Style::default().fg(theme::text_dim()),
            ),
        ]));
    }

    lines.push(Line::raw(""));
    lines
}

pub(super) fn render_iam_policy_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_POLICY_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn iam_policy_section_lines(
    policy: &IamPolicy,
    section: IamPolicyDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDetails>>,
    last_accessed: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamLastAccessed>>,
) -> Vec<(String, String)> {
    match section {
        IamPolicyDetailSection::Overview => iam_policy_overview_lines(policy),
        IamPolicyDetailSection::Document => iam_policy_document_lines(details_state),
        IamPolicyDetailSection::AttachedTo => iam_policy_attached_to_lines(details_state),
        IamPolicyDetailSection::Tags if policy.is_aws_managed() => {
            vec![("  AWS-managed policies can't be tagged".to_string(), "".to_string())]
        }
        IamPolicyDetailSection::Tags => lazy_tag_lines(details_state, |d| &d.tags),
        IamPolicyDetailSection::LastAccessed => iam_last_accessed_lines(last_accessed, &policy.policy_arn),
    }
}

/// Identity + attachment summary at a glance, with the ARN row `y`-copyable.
pub(super) fn iam_policy_overview_lines(policy: &IamPolicy) -> Vec<(String, String)> {
    let mut rows = vec![
        ("Identity".to_string(), "".to_string()),
        ("".to_string(), "".to_string()),
        ("  Policy Name".to_string(), policy.policy_name.clone()),
        ("  ARN".to_string(), policy.policy_arn.clone()),
        ("  Policy ID".to_string(), policy.policy_id.clone()),
        ("  Path".to_string(), policy.path.clone()),
        (
            "  Managed By".to_string(),
            if policy.is_aws_managed() { "AWS" } else { "this account" }.to_string(),
        ),
    ];
    if let Some(desc) = policy.description.as_deref().filter(|d| !d.is_empty()) {
        rows.push(("  Description".to_string(), desc.to_string()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows.push(("Configuration".to_string(), "".to_string()));
    rows.push(("".to_string(), "".to_string()));
    rows.push((
        "  Attachments".to_string(),
        policy.attachment_count.to_string(),
    ));
    rows.push((
        "  Default Version".to_string(),
        policy.default_version_id.clone(),
    ));
    rows.push((
        "  Created".to_string(),
        policy.create_date.clone().unwrap_or_else(|| "—".to_string()),
    ));
    if let Some(updated) = &policy.update_date {
        rows.push(("  Updated".to_string(), updated.clone()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn iam_policy_document_lines(
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDetails>>,
) -> Vec<(String, String)> {
    match details_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            vec![("".to_string(), "Loading policy document…".to_string())]
        }
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => {
            let mut rows = vec![("".to_string(), "".to_string())];
            for line in d.document_json.lines() {
                rows.push((format!("  {}", line), "".to_string()));
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

pub(super) fn iam_policy_attached_to_lines(
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDetails>>,
) -> Vec<(String, String)> {
    match details_state {
        None | Some(crate::lazy::Lazy::Loading) => {
            vec![("".to_string(), "Loading attachments…".to_string())]
        }
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => {
            let mut rows = vec![];

            if d.attached_roles.is_empty() {
                rows.push(("Roles".to_string(), "None".to_string()));
            } else {
                rows.push(("Roles".to_string(), format!("({})", d.attached_roles.len())));
                for name in &d.attached_roles {
                    rows.push((format!("  {}", name), "".to_string()));
                }
            }
            rows.push(("".to_string(), "".to_string()));

            if d.attached_users.is_empty() {
                rows.push(("Users".to_string(), "None".to_string()));
            } else {
                rows.push(("Users".to_string(), format!("({})", d.attached_users.len())));
                for name in &d.attached_users {
                    rows.push((format!("  {}", name), "".to_string()));
                }
            }
            rows.push(("".to_string(), "".to_string()));

            if d.attached_groups.is_empty() {
                rows.push(("Groups".to_string(), "None".to_string()));
            } else {
                rows.push(("Groups".to_string(), format!("({})", d.attached_groups.len())));
                for name in &d.attached_groups {
                    rows.push((format!("  {}", name), "".to_string()));
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── IAM User split pane ───────────────────────────────────────────────────

pub(super) fn render_iam_user_split(app: &App, user: &IamUser, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, crate::aws::services::iam::IAM_USER_SECTIONS.len(), "");
    let mut block = theme::pane_block("IAM User", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut header_lines: Vec<Line<'static>> = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                user.user_name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
    ];
    if let Some(c) = &user.create_date {
        header_lines.push(header_kv("Created", c));
    }
    header_lines.push(header_kv("Path", &user.path));
    header_lines.push(Line::raw(""));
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
    render_iam_user_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_iam_user_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_USER_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

/// Render managed (name → ARN, a jump target) + inline policy names — shared by
/// the IAM user and group Permissions sections.
pub(super) fn iam_policy_attachment_rows(
    managed: &[(String, String)],
    inline: &[String],
) -> Vec<(String, String)> {
    // Both groups are always headers without a count in the label, so an
    // export's keys don't change with the number of policies
    // (`"Managed Policies": {…}`). An empty one says `(none)` under its
    // header: a `Inline Policies: None` row after the managed group would
    // export *inside* it, the exporter having no way to tell it isn't one
    // of the group's rows.
    // Inline rows say `inline` — `iam_permissions_row_target` keys on it.
    let mut rows = vec![("Managed Policies".to_string(), "".to_string())];
    if managed.is_empty() {
        rows.push(("  (none)".to_string(), "".to_string()));
    }
    for (name, arn) in managed {
        rows.push((format!("  {}", name), arn.clone()));
    }
    rows.push(("".to_string(), "".to_string()));
    rows.push(("Inline Policies".to_string(), "".to_string()));
    if inline.is_empty() {
        rows.push(("  (none)".to_string(), "".to_string()));
    }
    for name in inline {
        rows.push((format!("  {}", name), "inline".to_string()));
    }
    rows
}

/// The Policies section: each attached and inline policy under its own
/// header, with its type, ARN and the document itself — what the principal
/// can actually do, which Permissions only names.
pub(super) fn iam_policy_docs_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDocs>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    let docs = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("".to_string(), "Loading policy documents…".to_string()));
            return rows;
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };
    if docs.docs.is_empty() {
        rows.push(("".to_string(), "No policies attached".to_string()));
        return rows;
    }
    for doc in &docs.docs {
        rows.push((doc.name.clone(), "".to_string()));
        match &doc.arn {
            Some(arn) => {
                let kind = if arn.contains(":aws:policy/") { "AWS managed" } else { "Customer managed" };
                rows.push(("  Type".to_string(), kind.to_string()));
                rows.push(("  ARN".to_string(), arn.clone()));
            }
            None => rows.push(("  Type".to_string(), "Inline".to_string())),
        }
        match &doc.document {
            Ok(body) => {
                rows.push(("".to_string(), "".to_string()));
                for line in body.lines() {
                    rows.push((format!("  {}", line), "".to_string()));
                }
            }
            Err(e) => rows.extend(error_rows(e)),
        }
        rows.push(("".to_string(), "".to_string()));
    }
    if docs.omitted > 0 {
        rows.push((
            "".to_string(),
            format!(
                "· {} more not fetched (first {} shown) — see Permissions for the full list",
                docs.omitted,
                crate::aws::services::iam::MAX_POLICY_DOCS
            ),
        ));
    }
    rows
}

pub fn iam_user_section_lines(
    user: &IamUser,
    section: IamUserDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamUserDetails>>,
    docs_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDocs>>,
    last_accessed: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamLastAccessed>>,
) -> Vec<(String, String)> {
    if section == IamUserDetailSection::Policies {
        return iam_policy_docs_lines(docs_state);
    }
    if section == IamUserDetailSection::LastAccessed {
        return iam_last_accessed_lines(last_accessed, &user.arn);
    }
    let mut rows = vec![("".to_string(), "".to_string())];
    match section {
        IamUserDetailSection::Access => {
            rows.push(("Identity".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            rows.push(("  User name".to_string(), user.user_name.clone()));
            rows.push(("  ARN".to_string(), user.arn.clone()));
            rows.push(("  User ID".to_string(), user.user_id.clone()));
            if let Some(c) = &user.create_date {
                rows.push(("  Created".to_string(), c.clone()));
            }
            rows.push(("".to_string(), "".to_string()));
            match details_state {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("".to_string(), "Loading…".to_string()));
                }
                Some(crate::lazy::Lazy::Error(e)) => {
                    rows.extend(error_rows(e));
                }
                Some(crate::lazy::Lazy::Loaded(d)) => {
                    rows.push(("Console & MFA".to_string(), "".to_string()));
                    rows.push(("".to_string(), "".to_string()));
                    rows.push((
                        "  Console login".to_string(),
                        if d.has_console_login { "✓ Enabled" } else { "✗ None" }.to_string(),
                    ));
                    let pw = user.password_last_used.as_deref().unwrap_or("never");
                    rows.push(("  Password last used".to_string(), pw.to_string()));
                    rows.push((
                        "  MFA".to_string(),
                        if d.mfa_devices.is_empty() {
                            "✗ Not enabled".to_string()
                        } else {
                            format!("✓ {} device(s)", d.mfa_devices.len())
                        },
                    ));
                    for m in &d.mfa_devices {
                        rows.push((format!("    {}", m), "".to_string()));
                    }

                    rows.push(("".to_string(), "".to_string()));
                    rows.push((format!("Access keys ({})", d.access_keys.len()), "".to_string()));
                    rows.push(("".to_string(), "".to_string()));
                    if d.access_keys.is_empty() {
                        rows.push(("  (none)".to_string(), "".to_string()));
                    } else {
                        rows.push((
                            format!(
                                "  {:<20}  {:<9}  {:<16}  {}",
                                "Key ID", "Status", "Created", "Last used"
                            ),
                            "".to_string(),
                        ));
                        rows.push((
                            format!(
                                "  {:<20}  {:<9}  {:<16}  {}",
                                "────────────────────", "─────────", "────────────────", "────────────────"
                            ),
                            "".to_string(),
                        ));
                        for k in &d.access_keys {
                            let created = k.created.as_deref().unwrap_or("?");
                            let last = k.last_used.as_deref().unwrap_or("never");
                            rows.push((
                                format!("  {:<20}  {:<9}  {:<16}  {}", k.id, k.status, created, last),
                                "".to_string(),
                            ));
                        }
                    }
                }
            }
        }
        IamUserDetailSection::Permissions => match details_state {
            None | Some(crate::lazy::Lazy::Loading) => {
                rows.push(("".to_string(), "Loading…".to_string()));
            }
            Some(crate::lazy::Lazy::Error(e)) => {
                rows.extend(error_rows(e));
            }
            Some(crate::lazy::Lazy::Loaded(d)) => {
                rows.extend(iam_policy_attachment_rows(&d.managed_policies, &d.inline_policy_names));
                if let Some(boundary) = &d.permissions_boundary {
                    rows.push(("".to_string(), "".to_string()));
                    rows.push(("Permissions Boundary".to_string(), "".to_string()));
                    rows.push(("".to_string(), "".to_string()));
                    rows.push(("  Boundary".to_string(), boundary.clone()));
                }
            }
        },
        // Handled by the early return above.
        IamUserDetailSection::Policies | IamUserDetailSection::LastAccessed => {}
        IamUserDetailSection::Groups => match details_state {
            None | Some(crate::lazy::Lazy::Loading) => {
                rows.push(("".to_string(), "Loading…".to_string()));
            }
            Some(crate::lazy::Lazy::Error(e)) => {
                rows.extend(error_rows(e));
            }
            Some(crate::lazy::Lazy::Loaded(d)) => {
                rows.push((format!("Group memberships ({})", d.groups.len()), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                if d.groups.is_empty() {
                    rows.push(("  (none)".to_string(), "".to_string()));
                } else {
                    for g in &d.groups {
                        rows.push((format!("  {}", g), "".to_string()));
                    }
                }
            }
        },
        IamUserDetailSection::Tags => {
            // ListUsers omits Tags — they arrive on the lazy GetUser.
            return lazy_tag_lines(details_state, |d| &d.tags);
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

// ── IAM Group split pane ──────────────────────────────────────────────────

pub(super) fn render_iam_group_split(app: &App, group: &IamGroup, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, crate::aws::services::iam::IAM_GROUP_SECTIONS.len(), "");
    let mut block = theme::pane_block("IAM Group", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut header_lines: Vec<Line<'static>> = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                group.group_name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::raw(""),
    ];
    if let Some(c) = &group.create_date {
        header_lines.push(header_kv("Created", c));
    }
    header_lines.push(header_kv("Path", &group.path));
    header_lines.push(Line::raw(""));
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
    render_iam_group_section_tabs(app, chunks[2], frame);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_iam_group_section_tabs(app: &App, area: Rect, frame: &mut Frame) {
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_GROUP_SECTIONS);
    render_section_tab_bar(app, area, frame, &tabs);
}

pub fn iam_group_section_lines(
    group: &IamGroup,
    section: IamGroupDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamGroupDetails>>,
    docs_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamPolicyDocs>>,
    last_accessed: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamLastAccessed>>,
) -> Vec<(String, String)> {
    if section == IamGroupDetailSection::LastAccessed {
        return iam_last_accessed_lines(last_accessed, &group.arn);
    }
    // Overview is eager (no fetch) — handle it before the load-state arms so it
    // never shows a spurious "Loading…". Policies has its own fetch.
    if section == IamGroupDetailSection::Overview {
        return iam_group_overview_lines(group);
    }
    if section == IamGroupDetailSection::Policies {
        return iam_policy_docs_lines(docs_state);
    }
    let mut rows = vec![("".to_string(), "".to_string())];
    match (section, details_state) {
        (_, None) | (_, Some(crate::lazy::Lazy::Loading)) => {
            rows.push(("".to_string(), "Loading…".to_string()));
        }
        (_, Some(crate::lazy::Lazy::Error(e))) => {
            rows.extend(error_rows(e));
        }
        (IamGroupDetailSection::Members, Some(crate::lazy::Lazy::Loaded(d))) => {
            rows.push((format!("Members ({})", d.members.len()), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            if d.members.is_empty() {
                rows.push(("  (none)".to_string(), "".to_string()));
            } else {
                for m in &d.members {
                    rows.push((format!("  {}", m), "".to_string()));
                }
            }
        }
        (IamGroupDetailSection::Permissions, Some(crate::lazy::Lazy::Loaded(d))) => {
            rows.extend(iam_policy_attachment_rows(&d.managed_policies, &d.inline_policy_names));
        }
        // Overview and Policies are handled by the early returns above.
        (
            IamGroupDetailSection::Overview
            | IamGroupDetailSection::Policies
            | IamGroupDetailSection::LastAccessed,
            _,
        ) => {}
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

/// Identity at a glance, with the ARN row `y`-copyable. IAM groups don't carry
/// tags, so this is the group's identity home.
pub(super) fn iam_group_overview_lines(group: &IamGroup) -> Vec<(String, String)> {
    vec![
        ("Identity".to_string(), "".to_string()),
        ("".to_string(), "".to_string()),
        ("  Group Name".to_string(), group.group_name.clone()),
        ("  ARN".to_string(), group.arn.clone()),
        ("  Group ID".to_string(), group.group_id.clone()),
        ("  Path".to_string(), group.path.clone()),
        (
            "  Created".to_string(),
            group.create_date.clone().unwrap_or_else(|| "—".to_string()),
        ),
        ("".to_string(), "".to_string()),
    ]
}

// ── IAM Identity Provider split pane ──────────────────────────────────────

pub(super) fn render_iam_idp_split(app: &App, idp: &IamIdentityProvider, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 2, "");
    let mut block = theme::pane_block("Identity Provider", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut header_lines: Vec<Line<'static>> = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                idp.provider_name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(idp.arn.clone(), Style::default().fg(theme::text_dim())),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                if idp.kind == "SAML" { "SAML 2.0" } else { "OpenID Connect" }.to_string(),
                Style::default().fg(theme::text_dim()),
            ),
        ]),
        Line::raw(""),
    ];
    if header_lines.len() as u16 > inner.height {
        header_lines.truncate(inner.height as usize);
    }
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
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_IDP_SECTIONS);
    render_section_tab_bar(app, chunks[2], frame, &tabs);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn iam_idp_section_lines(
    idp: &IamIdentityProvider,
    section: IamIdpDetailSection,
    details_state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamIdpDetails>>,
) -> Vec<(String, String)> {
    match section {
        IamIdpDetailSection::Tags => lazy_tag_lines(details_state, |d| &d.tags),
        IamIdpDetailSection::Overview => {
            let mut rows = vec![
                ("Identity".to_string(), "".to_string()),
                ("".to_string(), "".to_string()),
                ("  Provider".to_string(), idp.provider_name.clone()),
                ("  ARN".to_string(), idp.arn.clone()),
                (
                    "  Type".to_string(),
                    if idp.kind == "SAML" { "SAML 2.0" } else { "OpenID Connect" }.to_string(),
                ),
                ("".to_string(), "".to_string()),
                ("Configuration".to_string(), "".to_string()),
                ("".to_string(), "".to_string()),
            ];
            match details_state {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("".to_string(), "Loading…".to_string()));
                }
                Some(crate::lazy::Lazy::Error(e)) => {
                    rows.extend(error_rows(e));
                }
                Some(crate::lazy::Lazy::Loaded(d)) => {
                    rows.push((
                        "  Created".to_string(),
                        d.create_date.clone().unwrap_or_else(|| "—".to_string()),
                    ));
                    if idp.kind == "SAML" {
                        rows.push((
                            "  Valid Until".to_string(),
                            d.valid_until.clone().unwrap_or_else(|| "—".to_string()),
                        ));
                        if let Some(len) = d.metadata_len {
                            rows.push((
                                "  Metadata Document".to_string(),
                                format!("{} bytes", len),
                            ));
                        }
                    } else {
                        rows.push((
                            "  Provider URL".to_string(),
                            d.url.clone().unwrap_or_else(|| "—".to_string()),
                        ));
                        rows.push(("".to_string(), "".to_string()));
                        rows.push((
                            format!("Audiences ({})", d.client_ids.len()),
                            "".to_string(),
                        ));
                        rows.push(("".to_string(), "".to_string()));
                        if d.client_ids.is_empty() {
                            rows.push(("  (none)".to_string(), "".to_string()));
                        } else {
                            for c in &d.client_ids {
                                rows.push((format!("  {}", c), "".to_string()));
                            }
                        }
                        if !d.thumbprints.is_empty() {
                            rows.push(("".to_string(), "".to_string()));
                            rows.push((
                                format!("Thumbprints ({})", d.thumbprints.len()),
                                "".to_string(),
                            ));
                            rows.push(("".to_string(), "".to_string()));
                            for t in &d.thumbprints {
                                rows.push((format!("  {}", t), "".to_string()));
                            }
                        }
                    }
                }
            }
            rows.push(("".to_string(), "".to_string()));
            rows
        }
    }
}

// ── IAM Account Settings split pane ───────────────────────────────────────

pub(super) fn render_iam_account_split(app: &App, settings: &IamAccountSettings, area: Rect, frame: &mut Frame) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, crate::aws::services::iam::IAM_ACCOUNT_SECTIONS.len(), "");
    let mut block = theme::pane_block("IAM Account Settings", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let alias = if settings.aliases.is_empty() {
        "no account alias".to_string()
    } else {
        settings.aliases.join(", ")
    };
    let header_lines: Vec<Line<'static>> = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                "Account settings".to_string(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(alias, Style::default().fg(theme::text_dim())),
        ]),
        Line::raw(""),
    ];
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
    let tabs = descriptor_tabs(app, &crate::aws::services::iam::IAM_ACCOUNT_SECTIONS);
    render_section_tab_bar(app, chunks[2], frame, &tabs);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn iam_account_section_lines(
    settings: &IamAccountSettings,
    section: IamAccountDetailSection,
    credential_report: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamCredentialReport>>,
) -> Vec<(String, String)> {
    if section == IamAccountDetailSection::CredentialReport {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default();
        return iam_credential_report_lines(credential_report, now);
    }
    let mut rows = vec![("".to_string(), "".to_string())];
    match section {
        IamAccountDetailSection::Overview => {
            rows.push(("Account".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            rows.push((
                "  Alias".to_string(),
                if settings.aliases.is_empty() {
                    "— (none set)".to_string()
                } else {
                    settings.aliases.join(", ")
                },
            ));
            rows.push(("".to_string(), "".to_string()));
            rows.push(("Root User Security".to_string(), "".to_string()));
            rows.push(("".to_string(), "".to_string()));
            if let Some(e) = &settings.summary_error {
                rows.extend(error_rows(e));
            } else {
                let flag = |v: Option<i32>, on: &str, off: &str| match v {
                    Some(0) => off.to_string(),
                    Some(_) => on.to_string(),
                    None => "—".to_string(),
                };
                rows.push((
                    "  Root MFA".to_string(),
                    flag(
                        settings.summary_value("AccountMFAEnabled"),
                        "✓ Enabled",
                        "✗ Not enabled",
                    ),
                ));
                rows.push((
                    "  Root Access Keys".to_string(),
                    flag(
                        settings.summary_value("AccountAccessKeysPresent"),
                        "⚠ Present — root should have none",
                        "✓ None",
                    ),
                ));
                rows.push((
                    "  Root Signing Certs".to_string(),
                    flag(
                        settings.summary_value("AccountSigningCertificatesPresent"),
                        "⚠ Present",
                        "✓ None",
                    ),
                ));
                if let Some(v) = settings.summary_value("GlobalEndpointTokenVersion") {
                    rows.push((
                        "  STS Token Version".to_string(),
                        format!(
                            "v{}{}",
                            v,
                            if v >= 2 { " (valid in all regions)" } else { " (global endpoint only)" }
                        ),
                    ));
                }
            }
        }
        IamAccountDetailSection::PasswordPolicy => {
            if let Some(e) = &settings.pw_policy_error {
                rows.extend(error_rows(e));
            } else if let Some(p) = &settings.password_policy {
                let yn = |b: bool| if b { "✓ Yes" } else { "✗ No" }.to_string();
                rows.push(("Requirements".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                rows.push((
                    "  Minimum Length".to_string(),
                    p.minimum_length.map(|v| v.to_string()).unwrap_or_else(|| "—".to_string()),
                ));
                rows.push(("  Require Symbols".to_string(), yn(p.require_symbols)));
                rows.push(("  Require Numbers".to_string(), yn(p.require_numbers)));
                rows.push(("  Require Uppercase".to_string(), yn(p.require_uppercase)));
                rows.push(("  Require Lowercase".to_string(), yn(p.require_lowercase)));
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Rotation".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                rows.push((
                    "  Users Can Change".to_string(),
                    yn(p.allow_users_to_change),
                ));
                rows.push(("  Passwords Expire".to_string(), yn(p.expire_passwords)));
                if let Some(age) = p.max_age {
                    rows.push(("  Max Age".to_string(), format!("{} days", age)));
                }
                if let Some(n) = p.reuse_prevention {
                    rows.push(("  Reuse Prevention".to_string(), format!("last {} remembered", n)));
                }
                rows.push((
                    "  Hard Expiry".to_string(),
                    if p.hard_expiry {
                        "✓ Admin reset required after expiry".to_string()
                    } else {
                        "✗ Users can self-renew".to_string()
                    },
                ));
            } else {
                rows.push((
                    "  · No custom policy — the AWS default applies (8+ chars, three character classes)".to_string(),
                    "".to_string(),
                ));
            }
        }
        // Handled by the early return above.
        IamAccountDetailSection::CredentialReport => {}
        IamAccountDetailSection::Usage => {
            if let Some(e) = &settings.summary_error {
                rows.extend(error_rows(e));
            } else if settings.summary.is_empty() {
                rows.push(("  No summary data".to_string(), "".to_string()));
            } else {
                // Pair every `K` with its `KQuota` sibling ("used of quota");
                // whatever doesn't pair renders raw at the end.
                rows.push(("Entities".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                let mut consumed: Vec<&str> = Vec::new();
                for (key, value) in &settings.summary {
                    if key.ends_with("Quota") {
                        continue;
                    }
                    let quota_key = format!("{}Quota", key);
                    if let Some(q) = settings.summary_value(&quota_key) {
                        consumed.push(key.as_str());
                        rows.push((format!("  {}", key), format!("{} of {}", value, q)));
                    }
                }
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Other".to_string(), "".to_string()));
                rows.push(("".to_string(), "".to_string()));
                for (key, value) in &settings.summary {
                    if key.ends_with("Quota")
                        && consumed.contains(&&key[..key.len() - "Quota".len()])
                    {
                        continue;
                    }
                    if consumed.contains(&key.as_str()) {
                        continue;
                    }
                    rows.push((format!("  {}", key), value.to_string()));
                }
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

#[cfg(test)]
mod iam_permissions_tests {
    use super::*;
    use crate::aws::services::iam::{IamPolicyDoc, IamPolicyDocs};

    #[test]
    fn classifier_finds_exactly_the_policy_rows() {
        // The Permissions rows and the Enter/`e` classifier are keyed
        // on each other's shape; this is the contract between them.
        let rows = iam_policy_attachment_rows(
            &[("orders-dynamodb".into(), "arn:aws:iam::1:policy/orders-dynamodb".into())],
            &["sqs-consume-orders".into()],
        );
        let hits: Vec<String> = rows
            .iter()
            .filter_map(|(k, v)| match iam_permissions_row_target(k, v)? {
                IamPermissionsRowTarget::Managed { arn } => Some(format!("managed {arn}")),
                IamPermissionsRowTarget::Inline { name } => Some(format!("inline {name}")),
            })
            .collect();
        assert_eq!(hits, ["managed arn:aws:iam::1:policy/orders-dynamodb", "inline sqs-consume-orders"]);
        // Headers carry no count, so export keys are stable.
        assert!(rows.contains(&("Managed Policies".into(), "".into())));
        assert!(rows.contains(&("Inline Policies".into(), "".into())));

        let none = iam_policy_attachment_rows(&[], &[]);
        assert!(none.contains(&("Managed Policies".into(), "".into())));
        assert!(none.contains(&("  (none)".into(), "".into())));
        assert!(none.iter().all(|(k, v)| iam_permissions_row_target(k, v).is_none()));
        // A group's Members rows (`("  alice", "")`) aren't inline policies.
        assert!(iam_permissions_row_target("  alice", "").is_none());
    }

    #[test]
    fn policies_section_nests_each_document_under_its_name() {
        let docs = IamPolicyDocs {
            docs: vec![
                IamPolicyDoc {
                    name: "AdministratorAccess".into(),
                    arn: Some("arn:aws:iam::aws:policy/AdministratorAccess".into()),
                    document: Ok("{\n  \"Statement\": []\n}".into()),
                },
                IamPolicyDoc { name: "broken".into(), arn: None, document: Err("AccessDenied".into()) },
            ],
            omitted: 3,
        };
        let rows = iam_policy_docs_lines(Some(&crate::lazy::Lazy::Loaded(docs)));
        let v = crate::export::detail_value_for_test(&rows);
        assert_eq!(v["AdministratorAccess"]["Type"], "AWS managed");
        assert_eq!(v["AdministratorAccess"]["content"][0], "{");
        assert_eq!(v["broken"]["Type"], "Inline");
        assert!(rows.iter().any(|(k, val)| k.contains("AccessDenied") || val.contains("AccessDenied")));
        assert!(rows.iter().any(|(_, val)| val.contains("3 more not fetched")));
    }
}

/// "Unused" / "old" threshold for the credential report — the common
/// least-privilege audit line (CIS uses 90 days for key rotation and 45 for
/// unused credentials; 90 for both keeps the summary to one number to learn).
const CRED_STALE_SECS: i64 = 90 * 86_400;

/// The Credential Report section. `now` is a parameter so tests can pin it.
/// No report (never generated, expired, generating) is a dim hint, not an
/// error: neboto never generates one, so that's the usual state.
pub fn iam_credential_report_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::iam::IamCredentialReport>>,
    now: i64,
) -> Vec<(String, String)> {
    use crate::aws::services::iam::IamCredentialReport;
    let blank = || (String::new(), String::new());
    let mut rows = vec![blank()];
    let hint = |text: &str| vec![blank(), (String::new(), format!("· {text}")), blank()];
    let (generated, users) = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push((String::new(), "Loading…".to_string()));
            return rows;
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
            return rows;
        }
        Some(crate::lazy::Lazy::Loaded(IamCredentialReport::NotPresent)) => {
            return hint("No credential report has been generated — run `aws iam generate-credential-report`, then press r");
        }
        Some(crate::lazy::Lazy::Loaded(IamCredentialReport::Expired)) => {
            return hint("The last credential report has expired (reports last ~4h) — run `aws iam generate-credential-report`, then press r");
        }
        Some(crate::lazy::Lazy::Loaded(IamCredentialReport::InProgress)) => {
            return hint("A credential report is being generated — press r in a minute");
        }
        Some(crate::lazy::Lazy::Loaded(IamCredentialReport::Present { generated, users })) => (generated, users),
    };

    let stale = |t: Option<i64>| t.is_none_or(|t| now - t >= CRED_STALE_SECS);
    let age = |t: i64| {
        let secs = (now - t).max(0);
        if secs < 3600 {
            format!("{}m ago", secs / 60)
        } else if secs < 86_400 {
            format!("{}h ago", secs / 3600)
        } else {
            format!("{}d ago", secs / 86_400)
        }
    };
    let iam_users: Vec<_> = users.iter().filter(|u| !u.is_root).collect();
    let no_mfa = iam_users.iter().filter(|u| u.password_enabled && !u.mfa_active).count();
    let active_keys: Vec<_> = iam_users.iter().flat_map(|u| u.keys.iter().filter(|k| k.active)).collect();
    let old_keys = active_keys.iter().filter(|k| stale(k.last_rotated)).count();
    let unused_keys = active_keys.iter().filter(|k| stale(k.last_used)).count();
    let unused_pw = iam_users
        .iter()
        .filter(|u| u.password_enabled && stale(u.password_last_used))
        .count();
    let warn_count = |n: usize| if n == 0 { "0".to_string() } else { format!("⚠ {n}") };

    rows.push(("Summary".to_string(), String::new()));
    rows.push(blank());
    if let Some(g) = generated {
        rows.push((
            "  Report generated".to_string(),
            format!("{} · {}", crate::aws::services::iam::fmt_epoch_secs(*g), age(*g)),
        ));
    }
    rows.push(("  IAM users".to_string(), iam_users.len().to_string()));
    rows.push(("  Console users without MFA".to_string(), warn_count(no_mfa)));
    rows.push(("  Active keys older than 90d".to_string(), warn_count(old_keys)));
    rows.push(("  Active keys unused 90d+".to_string(), warn_count(unused_keys)));
    rows.push(("  Passwords unused 90d+".to_string(), warn_count(unused_pw)));
    rows.push(blank());

    rows.push((format!("Users ({})", users.len()), String::new()));
    rows.push(blank());
    for u in users {
        let mut problems = false;
        let mut parts: Vec<String> = Vec::new();
        if u.password_enabled {
            match u.password_last_used {
                Some(t) => parts.push(format!("console {}", age(t))),
                None => parts.push("console never used".to_string()),
            }
            if u.mfa_active {
                parts.push("MFA ✓".to_string());
            } else {
                parts.push("no MFA".to_string());
                problems = true;
            }
            if !u.is_root && stale(u.password_last_used) {
                problems = true;
            }
        } else {
            parts.push("no console".to_string());
        }
        let active: Vec<_> = u.keys.iter().filter(|k| k.active).collect();
        if active.is_empty() {
            parts.push("no active keys".to_string());
        }
        for k in active {
            let rotated = k.last_rotated.map(age).unwrap_or_else(|| "?".to_string());
            let used = k.last_used.map(age).unwrap_or_else(|| "never".to_string());
            parts.push(format!("key{} rotated {rotated}, used {used}", k.slot));
            // Any active root key is a finding; for users, old or unused ones.
            if u.is_root || stale(k.last_rotated) || stale(k.last_used) {
                problems = true;
            }
        }
        let value = parts.join(" · ");
        rows.push((
            format!("  {}", u.user),
            if problems { format!("⚠ {value}") } else { value },
        ));
    }
    rows.push(blank());
    rows
}

#[cfg(test)]
mod credential_report_tests {
    use super::*;
    use crate::aws::services::iam::{parse_credential_report, IamCredentialReport};
    use crate::lazy::Lazy;

    // 2026-10-15T00:00:00Z
    const NOW: i64 = 1_792_022_400;

    const CSV: &str = "user,arn,user_creation_time,password_enabled,password_last_used,password_last_changed,password_next_rotation,mfa_active,access_key_1_active,access_key_1_last_rotated,access_key_1_last_used_date,access_key_1_last_used_region,access_key_1_last_used_service,access_key_2_active,access_key_2_last_rotated,access_key_2_last_used_date,access_key_2_last_used_region,access_key_2_last_used_service,cert_1_active,cert_1_last_rotated,cert_2_active,cert_2_last_rotated
jsmith,arn:aws:iam::123456789012:user/jsmith,2025-01-01T00:00:00+00:00,true,2026-10-14T00:00:00+00:00,2025-01-01T00:00:00+00:00,N/A,false,false,N/A,N/A,N/A,N/A,false,N/A,N/A,N/A,N/A,false,N/A,false,N/A
<root_account>,arn:aws:iam::123456789012:root,2024-01-01T00:00:00+00:00,not_supported,2026-01-01T00:00:00+00:00,not_supported,not_supported,true,false,N/A,N/A,N/A,N/A,false,N/A,N/A,N/A,N/A,false,N/A,false,N/A
deploy-bot,arn:aws:iam::123456789012:user/deploy-bot,2024-06-01T00:00:00+00:00,false,N/A,N/A,N/A,false,true,2025-01-01T00:00:00+00:00,2026-10-14T00:00:00+00:00,us-east-1,s3,false,N/A,N/A,N/A,N/A,false,N/A,false,N/A
";

    fn value<'a>(rows: &'a [(String, String)], key: &str) -> &'a str {
        rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no row {key}"))
    }

    #[test]
    fn parses_by_header_name_with_root_first() {
        let users = parse_credential_report(CSV);
        assert_eq!(users.iter().map(|u| u.user.as_str()).collect::<Vec<_>>(), ["<root_account>", "deploy-bot", "jsmith"]);
        let root = &users[0];
        assert!(root.is_root && root.password_enabled && root.mfa_active);
        let bot = &users[1];
        assert!(!bot.password_enabled && bot.keys[0].active && !bot.keys[1].active);
        assert!(bot.keys[0].last_rotated.is_some() && bot.keys[1].last_rotated.is_none());
    }

    #[test]
    fn summary_flags_missing_mfa_and_old_keys() {
        let report = Lazy::Loaded(IamCredentialReport::Present { generated: Some(NOW - 3600), users: parse_credential_report(CSV) });
        let rows = iam_credential_report_lines(Some(&report), NOW);
        assert_eq!(value(&rows, "  IAM users"), "2");
        assert_eq!(value(&rows, "  Console users without MFA"), "⚠ 1");
        assert_eq!(value(&rows, "  Active keys older than 90d"), "⚠ 1");
        assert_eq!(value(&rows, "  Active keys unused 90d+"), "0");
        assert!(value(&rows, "  jsmith").starts_with("⚠ console 1d ago · no MFA"));
        assert!(value(&rows, "  deploy-bot").starts_with("⚠ no console · key1 rotated"));
        assert!(!value(&rows, "  <root_account>").starts_with('⚠'));
    }

    #[test]
    fn no_usable_report_is_a_hint_not_an_error() {
        for state in [IamCredentialReport::Expired, IamCredentialReport::NotPresent, IamCredentialReport::InProgress] {
            let rows = iam_credential_report_lines(Some(&Lazy::Loaded(state)), NOW);
            assert!(rows.iter().any(|(k, v)| k.is_empty() && v.starts_with("· ")), "{rows:?}");
            assert!(!rows.iter().any(|(_, v)| v.starts_with('⚠')));
        }
    }
}
