use super::*;

// ── Backup vault / plan split panes ──────────────────────────────────────────────

pub(super) fn backup_header(name: &str, subtitle: Vec<Span<'static>>) -> Vec<Line<'static>> {
    let mut second = vec![Span::raw("  ")];
    second.extend(subtitle);
    vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(name.to_string(), Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(second),
        Line::raw(""),
    ]
}

pub(super) fn render_backup_split(
    app: &App,
    title: &str,
    header: Vec<Line<'static>>,
    tabs: &[(char, &str, bool)],
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, tabs.len(), "");
    let mut block = theme::pane_block(title, focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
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
    render_section_tab_bar(app, chunks[2], frame, tabs);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_backup_vault_split(app: &App, vault: &BackupVault, area: Rect, frame: &mut Frame) {
    let mut subtitle = vec![Span::styled(
        format!("{} recovery points", vault.recovery_points),
        Style::default().fg(theme::text_dim()),
    )];
    if vault.locked {
        subtitle.push(Span::styled("  ·  ", Style::default().fg(theme::text_dim())));
        subtitle.push(Span::styled("🔒 locked", Style::default().fg(theme::warning())));
    }
    let header = backup_header(&vault.name, subtitle);
    render_backup_split(
        app,
        "Backup Vault",
        header,
        &descriptor_tabs(app, &crate::aws::services::backup::BACKUP_VAULT_SECTIONS),
        area,
        frame,
    );
}

pub(super) fn render_backup_plan_split(app: &App, plan: &BackupPlan, area: Rect, frame: &mut Frame) {
    let subtitle = vec![Span::styled(
        format!("last run {}", plan.last_execution.as_deref().unwrap_or("—")),
        Style::default().fg(theme::text_dim()),
    )];
    let header = backup_header(&plan.name, subtitle);
    render_backup_split(
        app,
        "Backup Plan",
        header,
        &descriptor_tabs(app, &crate::aws::services::backup::BACKUP_PLAN_SECTIONS),
        area,
        frame,
    );
}

pub(super) fn render_backup_protected_split(
    app: &App,
    res: &ProtectedResource,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = vec![Span::styled(
        format!("{} · last backup {}", res.resource_type, res.last_backup.as_deref().unwrap_or("never")),
        Style::default().fg(theme::text_dim()),
    )];
    let header = backup_header(res.name(), subtitle);
    render_backup_split(
        app,
        "Protected Resource",
        header,
        &descriptor_tabs(app, &crate::aws::services::backup::PROTECTED_RESOURCE_SECTIONS),
        area,
        frame,
    );
}

/// Recovery point rows shared by the vault and protected-resource panes.
fn recovery_point_rows(
    points: Option<&crate::lazy::Lazy<Vec<crate::aws::services::backup::RecoveryPoint>>>,
) -> Vec<(String, String)> {
    match points {
        None | Some(crate::lazy::Lazy::Loading) => {
            vec![("".to_string(), "Loading recovery points…".to_string())]
        }
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(list)) => {
            if list.is_empty() {
                return vec![("".to_string(), "No recovery points".to_string())];
            }
            let mut rows = vec![(format!("Recovery Points ({})", list.len()), String::new())];
            rows.push((String::new(), String::new()));
            for rp in list {
                let size = rp.size.map(crate::aws::services::backup::fmt_bytes).unwrap_or_else(|| "—".to_string());
                let head = if rp.resource_type.is_empty() {
                    rp.status.clone()
                } else {
                    format!("{} · {}", rp.resource_type, rp.status)
                };
                rows.push((head, String::new()));
                rows.push(("  Created".to_string(), rp.created.clone().unwrap_or_else(|| "—".to_string())));
                rows.push(("  Size".to_string(), size));
                if let Some(v) = &rp.vault {
                    rows.push(("  Vault".to_string(), v.clone()));
                }
                rows.push(("  ARN".to_string(), rp.arn.clone()));
                rows.push((String::new(), String::new()));
            }
            rows
        }
    }
}

pub fn backup_protected_section_lines(
    res: &ProtectedResource,
    section: ProtectedResourceDetailSection,
    points: Option<&crate::lazy::Lazy<Vec<crate::aws::services::backup::RecoveryPoint>>>,
) -> Vec<(String, String)> {
    match section {
        ProtectedResourceDetailSection::Overview => vec![
            ("Resource".to_string(), res.arn.clone()),
            ("Type".to_string(), res.resource_type.clone()),
            (
                "Last Backup".to_string(),
                res.last_backup.clone().unwrap_or_else(|| "never".to_string()),
            ),
        ],
        ProtectedResourceDetailSection::RecoveryPoints => recovery_point_rows(points),
    }
}

/// The vault's Access section: resource policy and SNS notifications. A
/// failed half reads as unknown, never as "none".
fn vault_access_rows(
    access: Option<&crate::lazy::Lazy<crate::aws::services::backup::VaultAccess>>,
) -> Vec<(String, String)> {
    match access {
        None | Some(crate::lazy::Lazy::Loading) => vec![("".to_string(), "Loading access…".to_string())],
        Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
        Some(crate::lazy::Lazy::Loaded(a)) => {
            let mut rows = vec![("Access Policy".to_string(), String::new())];
            let mut errs: Vec<String> = Vec::new();
            match &a.policy {
                Ok(None) => rows.push(("  Policy".to_string(), "none attached".to_string())),
                Ok(Some(doc)) => {
                    for line in crate::aws::services::backup::pretty_policy(doc).lines() {
                        rows.push((format!("  {}", line), String::new()));
                    }
                }
                Err(e) => {
                    rows.push(("  Policy".to_string(), "unknown — see ⚠ below".to_string()));
                    errs.push(e.clone());
                }
            }
            rows.push((String::new(), String::new()));
            rows.push(("SNS Notifications".to_string(), String::new()));
            match &a.notifications {
                Ok(None) => rows.push(("  Topic".to_string(), "none configured".to_string())),
                Ok(Some(n)) => {
                    rows.push(("  Topic".to_string(), n.topic_arn.clone()));
                    rows.push(("  Events".to_string(), n.events.join(", ")));
                }
                Err(e) => {
                    rows.push(("  Topic".to_string(), "unknown — see ⚠ below".to_string()));
                    errs.push(e.clone());
                }
            }
            for e in errs {
                rows.extend(error_rows(&e));
            }
            rows
        }
    }
}

pub fn backup_vault_section_lines(
    vault: &BackupVault,
    section: BackupVaultDetailSection,
    points: Option<&crate::lazy::Lazy<Vec<crate::aws::services::backup::RecoveryPoint>>>,
    access: Option<&crate::lazy::Lazy<crate::aws::services::backup::VaultAccess>>,
) -> Vec<(String, String)> {
    match section {
        BackupVaultDetailSection::Overview => {
            let mut rows = vec![
                ("Vault".to_string(), vault.name.clone()),
                ("Recovery Points".to_string(), vault.recovery_points.to_string()),
                ("Locked (Vault Lock)".to_string(), if vault.locked { "yes".to_string() } else { "no".to_string() }),
            ];
            if !vault.encryption_key_arn.is_empty() {
                rows.push(("Encryption Key".to_string(), vault.encryption_key_arn.clone()));
            }
            if let Some(c) = &vault.created {
                rows.push(("Created".to_string(), c.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("ARN".to_string(), vault.arn.clone()));
            rows
        }
        BackupVaultDetailSection::RecoveryPoints => recovery_point_rows(points),
        BackupVaultDetailSection::Access => vault_access_rows(access),
        BackupVaultDetailSection::Tags => tag_rows(&vault.tags),
    }
}

pub fn backup_plan_section_lines(
    plan: &BackupPlan,
    section: BackupPlanDetailSection,
    details: Option<&crate::lazy::Lazy<crate::aws::services::backup::BackupPlanDetails>>,
) -> Vec<(String, String)> {
    match section {
        BackupPlanDetailSection::Rules => match details {
            None | Some(crate::lazy::Lazy::Loading) => {
                vec![("".to_string(), "Loading rules…".to_string())]
            }
            Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
            Some(crate::lazy::Lazy::Loaded(d)) => {
                if d.rules.is_empty() {
                    return vec![("".to_string(), "No rules".to_string())];
                }
                let mut rows = vec![(format!("Rules ({})", d.rules.len()), String::new())];
                rows.push((String::new(), String::new()));
                for r in &d.rules {
                    rows.push((r.name.clone(), String::new())); // group header
                    rows.push(("  Schedule".to_string(), r.schedule.clone()));
                    rows.push(("  Target Vault".to_string(), r.target_vault.clone()));
                    rows.push(("  Lifecycle".to_string(), r.lifecycle.clone()));
                    rows.push(("  Start Window".to_string(), r.start_window.clone()));
                    rows.push((String::new(), String::new()));
                }
                rows
            }
        },
        BackupPlanDetailSection::Selections => match details {
            None | Some(crate::lazy::Lazy::Loading) => {
                vec![("".to_string(), "Loading selections…".to_string())]
            }
            Some(crate::lazy::Lazy::Error(e)) => error_rows(e),
            Some(crate::lazy::Lazy::Loaded(d)) => backup_selection_rows(d),
        },
        BackupPlanDetailSection::Tags => tag_rows(&plan.tags),
    }
}

/// Selection rows: what each selection protects (resources, exclusions, tag
/// conditions) and the role it backs up with.
pub(crate) fn backup_selection_rows(d: &crate::aws::services::backup::BackupPlanDetails) -> Vec<(String, String)> {
    if let Some(e) = &d.selections_error {
        return error_rows(e);
    }
    if d.selections.is_empty() {
        return vec![("".to_string(), "No resource selections".to_string())];
    }
    let mut rows = vec![(format!("Selections ({})", d.selections.len()), String::new())];
    rows.push((String::new(), String::new()));
    for sel in &d.selections {
        rows.push((format!("Selection {}", sel.name), String::new()));
        if let Some(e) = &sel.error {
            rows.push((format!("  ⚠ {}", e), String::new()));
            rows.push((String::new(), String::new()));
            continue;
        }
        rows.push(("  Role".to_string(), sel.role_arn.clone()));
        if sel.resources.is_empty() && sel.tag_conditions.is_empty() && sel.conditions.is_empty() {
            rows.push(("  Resources".to_string(), "none selected".to_string()));
        }
        for r in &sel.resources {
            rows.push(("  Resource".to_string(), r.clone()));
        }
        for r in &sel.not_resources {
            rows.push(("  Excluded".to_string(), r.clone()));
        }
        for c in &sel.tag_conditions {
            rows.push(("  Tag".to_string(), c.clone()));
        }
        for c in &sel.conditions {
            rows.push(("  Condition".to_string(), c.clone()));
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::services::backup::{
        BackupPlanDetails, BackupSelectionInfo, VaultAccess, VaultNotifications,
    };
    use crate::lazy::Lazy;

    fn has(rows: &[(String, String)], k: &str, v: &str) -> bool {
        rows.iter().any(|(rk, rv)| rk.trim() == k && rv == v)
    }

    #[test]
    fn selection_rows_show_resources_exclusions_tags_and_role() {
        let d = BackupPlanDetails {
            rules: vec![],
            selections: vec![BackupSelectionInfo {
                name: "daily".into(),
                id: "s1".into(),
                role_arn: "arn:aws:iam::1:role/backup".into(),
                resources: vec!["arn:aws:ec2:*:*:volume/*".into()],
                not_resources: vec!["arn:aws:ec2:*:*:volume/vol-1".into()],
                tag_conditions: vec!["STRINGEQUALS backup = yes".into()],
                conditions: vec![],
                error: None,
            }],
            selections_error: None,
        };
        let rows = backup_selection_rows(&d);
        assert!(has(&rows, "Role", "arn:aws:iam::1:role/backup"));
        assert!(has(&rows, "Resource", "arn:aws:ec2:*:*:volume/*"));
        assert!(has(&rows, "Excluded", "arn:aws:ec2:*:*:volume/vol-1"));
        assert!(has(&rows, "Tag", "STRINGEQUALS backup = yes"));
    }

    #[test]
    fn a_selection_whose_detail_failed_says_so_instead_of_reading_empty() {
        let d = BackupPlanDetails {
            rules: vec![],
            selections: vec![BackupSelectionInfo {
                name: "daily".into(),
                error: Some("Detail unavailable: denied".into()),
                ..Default::default()
            }],
            selections_error: None,
        };
        let rows = backup_selection_rows(&d);
        assert!(rows.iter().any(|(k, _)| k.contains("⚠ Detail unavailable: denied")));
        assert!(!rows.iter().any(|(_, v)| v == "none selected"));
    }

    #[test]
    fn a_failed_selection_list_is_an_error_not_no_selections() {
        let d = BackupPlanDetails {
            rules: vec![],
            selections: vec![],
            selections_error: Some("Selections unavailable: denied".into()),
        };
        let rows = backup_selection_rows(&d);
        assert!(rows.iter().any(|(k, _)| k.contains("⚠")));
        assert!(!rows.iter().any(|(_, v)| v == "No resource selections"));
    }

    fn access(
        p: Result<Option<String>, String>,
        n: Result<Option<VaultNotifications>, String>,
    ) -> Vec<(String, String)> {
        vault_access_rows(Some(&Lazy::Loaded(VaultAccess { policy: p, notifications: n })))
    }

    #[test]
    fn vault_access_with_nothing_attached_says_none() {
        let rows = access(Ok(None), Ok(None));
        assert!(has(&rows, "Policy", "none attached"));
        assert!(has(&rows, "Topic", "none configured"));
    }

    #[test]
    fn vault_access_failure_reads_unknown_not_none() {
        let rows = access(Err("Access policy unavailable: denied".into()), Ok(None));
        assert!(has(&rows, "Policy", "unknown — see ⚠ below"));
        assert!(!has(&rows, "Policy", "none attached"));
        assert!(rows.iter().any(|(k, _)| k.contains("⚠ Access policy unavailable")));
    }

    #[test]
    fn vault_access_shows_topic_and_events() {
        let rows = access(
            Ok(Some("{\"Version\":\"2012-10-17\"}".into())),
            Ok(Some(VaultNotifications {
                topic_arn: "arn:aws:sns:us-east-1:1:t".into(),
                events: vec!["BACKUP_JOB_FAILED".into(), "RESTORE_JOB_COMPLETED".into()],
            })),
        );
        assert!(has(&rows, "Topic", "arn:aws:sns:us-east-1:1:t"));
        assert!(has(&rows, "Events", "BACKUP_JOB_FAILED, RESTORE_JOB_COMPLETED"));
        assert!(rows.iter().any(|(k, _)| k.contains("\"Version\"")));
    }

    #[test]
    fn vault_access_covers_loading_and_error_arms() {
        assert_eq!(vault_access_rows(None)[0].1, "Loading access…");
        let e: Lazy<VaultAccess> = Lazy::Error("boom".into());
        assert!(vault_access_rows(Some(&e)).iter().any(|(k, _)| k.contains("⚠ boom")));
    }

    #[test]
    fn protected_resource_recovery_points_name_the_holding_vault() {
        use crate::aws::services::backup::RecoveryPoint;
        let l = Lazy::Loaded(vec![RecoveryPoint {
            arn: "arn:rp".into(),
            resource_type: String::new(),
            status: "COMPLETED".into(),
            created: Some("2026-01-01 00:00 UTC".into()),
            size: Some(2048),
            vault: Some("Default".into()),
        }]);
        let rows = recovery_point_rows(Some(&l));
        assert!(has(&rows, "Vault", "Default"));
        assert!(rows.iter().any(|(k, _)| k == "COMPLETED"));
    }
}
