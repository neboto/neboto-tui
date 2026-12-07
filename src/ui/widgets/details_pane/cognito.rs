use super::*;

// ── Cognito user pool split pane ─────────────────────────────────────────────────

pub(super) fn render_cognito_user_pool_split(
    app: &App,
    pool: &CognitoUserPool,
    area: Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(
        app,
        focused,
        crate::aws::services::cognito::COGNITO_USER_POOL_SECTIONS.len(),
        "",
    );
    let mut block = theme::pane_block("Cognito User Pool", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                pool.name.clone(),
                Style::default().fg(crate::ui::theme::text_primary()).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(pool.id.clone(), Style::default().fg(theme::text_dim())),
            Span::styled("  ·  MFA ", Style::default().fg(theme::text_dim())),
            Span::styled(
                pool.mfa_config.clone(),
                Style::default().fg(if pool.mfa_config == "OFF" {
                    theme::text_dim()
                } else {
                    theme::success()
                }),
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
    render_section_tab_bar(app, 
        chunks[2],
        frame,
        &descriptor_tabs(app, &crate::aws::services::cognito::COGNITO_USER_POOL_SECTIONS),
    );
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub fn cognito_user_pool_section_lines(
    pool: &CognitoUserPool,
    section: CognitoUserPoolDetailSection,
    clients: Option<&crate::lazy::Lazy<Vec<crate::aws::services::cognito::CognitoAppClient>>>,
    groups: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoGroups>>,
    security: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoSecurity>>,
    federation: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoFederation>>,
) -> Vec<(String, String)> {
    match section {
        CognitoUserPoolDetailSection::Overview => {
            let mut rows = vec![
                ("Name".to_string(), pool.name.clone()),
                ("Pool ID".to_string(), pool.id.clone()),
                ("MFA".to_string(), pool.mfa_config.clone()),
                (
                    "Username Attributes".to_string(),
                    if pool.username_attributes.is_empty() {
                        "username".to_string()
                    } else {
                        pool.username_attributes.join(", ")
                    },
                ),
                (
                    "Estimated Users".to_string(),
                    format!("{} (approx)", pool.estimated_users),
                ),
            ];
            if let Some(d) = &pool.domain {
                rows.push(("Domain".to_string(), d.clone()));
            }
            if let Some(c) = &pool.created {
                rows.push(("Created".to_string(), c.clone()));
            }
            rows.push((String::new(), String::new()));
            rows.push(("ARN".to_string(), pool.arn.clone()));
            // Lambda triggers
            if !pool.lambda_triggers.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Lambda Triggers".to_string(), String::new())); // group header
                for (trigger_name, fn_name) in &pool.lambda_triggers {
                    rows.push((format!("  {}", trigger_name), fn_name.clone()));
                }
            }
            rows
        }
        CognitoUserPoolDetailSection::AppClients => match clients {
            None | Some(crate::lazy::Lazy::Loading) => {
                vec![("".to_string(), "Loading app clients…".to_string())]
            }
            Some(crate::lazy::Lazy::Error(e)) => {
                error_rows(e)
            }
            Some(crate::lazy::Lazy::Loaded(list)) => {
                if list.is_empty() {
                    return vec![("".to_string(), "No app clients".to_string())];
                }
                let mut rows = vec![(format!("App Clients ({})", list.len()), String::new())];
                rows.push((String::new(), String::new()));
                for c in list {
                    rows.push((c.name.clone(), String::new())); // group header
                    rows.push(("  Client ID".to_string(), c.id.clone()));
                    rows.push((
                        "  Secret".to_string(),
                        if c.has_secret { "✓ confidential".to_string() } else { "public".to_string() },
                    ));
                    if !c.explicit_auth_flows.is_empty() {
                        rows.push(("  Auth Flows".to_string(), c.explicit_auth_flows.join(", ")));
                    }
                    for (i, url) in c.callback_urls.iter().enumerate() {
                        let label = if i == 0 { "  Callback URLs".to_string() } else { "  ".to_string() };
                        rows.push((label, url.clone()));
                    }
                    rows.push((String::new(), String::new()));
                }
                rows
            }
        },
        CognitoUserPoolDetailSection::Policies => {
            vec![
                ("Password Policy".to_string(), String::new()), // group header
                (format!("  {}", pool.policies_summary), String::new()),
            ]
        }
        CognitoUserPoolDetailSection::Tags => tag_rows(&pool.tags),
        CognitoUserPoolDetailSection::Groups => cognito_group_lines(groups),
        CognitoUserPoolDetailSection::Security => cognito_security_lines(security),
        CognitoUserPoolDetailSection::Federation => cognito_federation_lines(federation),
    }
}

fn on_off(b: bool) -> String {
    if b { "enabled".to_string() } else { "off".to_string() }
}

/// MFA methods, then pool-level threat protection. Each half renders its own
/// `⚠` when its call failed. The SMS role ARN row jumps through the IAM
/// classifier.
fn cognito_security_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoSecurity>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cognito::ip_ranges_summary;
    let data = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![(String::new(), "Loading…".to_string())];
        }
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };
    let mut rows = vec![("Multi-factor authentication".to_string(), String::new())];
    match &data.mfa {
        Err(e) => rows.push(("  ".to_string(), format!("⚠ {e}"))),
        Ok(m) => {
            rows.push(("  Mode".to_string(), m.mode.clone()));
            rows.push(("  Authenticator app (TOTP)".to_string(), on_off(m.totp)));
            rows.push(("  SMS".to_string(), on_off(m.sms)));
            if let Some(role) = &m.sms_role_arn {
                rows.push(("  SMS IAM Role".to_string(), role.clone()));
            }
            rows.push(("  Email".to_string(), on_off(m.email)));
            match &m.webauthn {
                None => rows.push(("  Passkeys (WebAuthn)".to_string(), "off".to_string())),
                Some((rp, uv, factor)) => {
                    rows.push(("  Passkeys (WebAuthn)".to_string(), "enabled".to_string()));
                    rows.push(("    Relying Party".to_string(), rp.clone()));
                    rows.push(("    User Verification".to_string(), uv.clone()));
                    rows.push(("    Factor".to_string(), factor.clone()));
                }
            }
        }
    }
    rows.push((String::new(), String::new()));
    rows.push(("Threat protection".to_string(), String::new()));
    match &data.risk {
        Err(e) => rows.push(("  ".to_string(), format!("⚠ {e}"))),
        Ok(r) if !r.configured() => {
            rows.push(("  ".to_string(), "Not configured at the pool level".to_string()));
        }
        Ok(r) => {
            if let Some(a) = &r.compromised_action {
                rows.push(("  Compromised credentials".to_string(), a.clone()));
                if !r.compromised_events.is_empty() {
                    rows.push(("    Events".to_string(), r.compromised_events.join(", ")));
                }
            }
            for (level, action, notify) in &r.takeover {
                let note = if *notify { " · notify" } else { "" };
                rows.push((format!("  Account takeover, {level} risk"), format!("{action}{note}")));
            }
            if !r.blocked_ips.is_empty() {
                rows.push(("  Always block".to_string(), ip_ranges_summary(&r.blocked_ips)));
            }
            if !r.skipped_ips.is_empty() {
                rows.push(("  Always allow".to_string(), ip_ranges_summary(&r.skipped_ips)));
            }
        }
    }
    rows
}

/// Identity providers (name and type) then OAuth resource servers with their
/// scopes. Provider settings are never read: they can hold a client secret.
fn cognito_federation_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoFederation>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cognito::MAX_COGNITO_FEDERATION;
    let data = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![(String::new(), "Loading…".to_string())];
        }
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };
    let mut rows = vec![("Identity providers".to_string(), String::new())];
    match &data.providers {
        Err(e) => rows.push(("  ".to_string(), format!("⚠ {e}"))),
        Ok(list) if list.is_empty() => rows.push(("  ".to_string(), "None".to_string())),
        Ok(list) => {
            if data.providers_truncated {
                rows.push((String::new(), format!("· first {MAX_COGNITO_FEDERATION} providers shown")));
            }
            for p in list {
                rows.push((format!("  {}", p.name), p.kind.clone()));
            }
        }
    }
    rows.push((String::new(), String::new()));
    rows.push(("Resource servers".to_string(), String::new()));
    match &data.servers {
        Err(e) => rows.push(("  ".to_string(), format!("⚠ {e}"))),
        Ok(list) if list.is_empty() => rows.push(("  ".to_string(), "None".to_string())),
        Ok(list) => {
            if data.servers_truncated {
                rows.push((String::new(), format!("· first {MAX_COGNITO_FEDERATION} servers shown")));
            }
            for s in list {
                rows.push((format!("  {}", s.name), String::new()));
                rows.push(("    Identifier".to_string(), s.identifier.clone()));
                for (scope, desc) in &s.scopes {
                    rows.push((format!("    {}/{}", s.identifier, scope), desc.clone()));
                }
            }
        }
    }
    rows
}

// ── Cognito identity pool split pane ─────────────────────────────────────────

pub(super) fn render_cognito_identity_pool_split(
    app: &App,
    pool: &crate::aws::services::cognito::CognitoIdentityPool,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = if pool.allow_unauthenticated {
        "Unauthenticated access allowed"
    } else {
        "Unauthenticated access denied"
    };
    render_simple_split(
        app,
        area,
        frame,
        "Cognito Identity Pool",
        &pool.name,
        subtitle,
        &descriptor_tabs(app, &crate::aws::services::cognito::COGNITO_IDENTITY_POOL_SECTIONS),
    );
}

pub fn cognito_identity_pool_section_lines(
    pool: &crate::aws::services::cognito::CognitoIdentityPool,
    section: crate::aws::services::cognito::CognitoIdentityPoolDetailSection,
    roles: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoIdentityRoles>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cognito::CognitoIdentityPoolDetailSection as S;
    match section {
        S::Overview => {
            // The flat rows minus Tags, which have their own section.
            let mut rows = pool.details();
            if let Some(i) = rows.iter().position(|(k, _)| k == "Tags") {
                rows.truncate(i.saturating_sub(1));
            }
            rows
        }
        S::Roles => cognito_identity_roles_lines(roles),
        S::Tags => tag_rows(&pool.tags),
    }
}

/// The two IAM roles the pool hands out, then any per-provider role mappings.
/// Role ARN values jump to the IAM role through the ARN classifier.
fn cognito_identity_roles_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoIdentityRoles>>,
) -> Vec<(String, String)> {
    let data = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![(String::new(), "Loading…".to_string())];
        }
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };
    let none = || "none".to_string();
    let mut rows = vec![
        ("Authenticated Role".to_string(), data.authenticated.clone().unwrap_or_else(none)),
        ("Unauthenticated Role".to_string(), data.unauthenticated.clone().unwrap_or_else(none)),
    ];
    for m in &data.mappings {
        rows.push((String::new(), String::new()));
        rows.push((m.provider.clone(), String::new()));
        rows.push(("  Mapping".to_string(), m.kind.clone()));
        if let Some(a) = &m.ambiguous {
            rows.push(("  When no rule matches".to_string(), a.clone()));
        }
        for r in &m.rules {
            rows.push((format!("  {} {} {}", r.claim, r.match_type, r.value), r.role_arn.clone()));
        }
    }
    rows
}

/// One group header per group (precedence order), its settings, then its
/// members. The role ARN row is jumpable through the IAM ARN classifier.
fn cognito_group_lines(
    state: Option<&crate::lazy::Lazy<crate::aws::services::cognito::CognitoGroups>>,
) -> Vec<(String, String)> {
    use crate::aws::services::cognito::{MAX_COGNITO_GROUPS, MAX_COGNITO_GROUP_MEMBERS};
    let data = match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            return vec![(String::new(), "Loading…".to_string())];
        }
        Some(crate::lazy::Lazy::Error(e)) => return error_rows(e),
        Some(crate::lazy::Lazy::Loaded(d)) => d,
    };
    if data.groups.is_empty() {
        return vec![(String::new(), "No groups".to_string())];
    }
    let mut rows = Vec::new();
    if data.truncated {
        rows.push((String::new(), format!("· first {MAX_COGNITO_GROUPS} groups shown")));
        rows.push((String::new(), String::new()));
    }
    for g in &data.groups {
        rows.push((g.name.clone(), String::new()));
        if let Some(d) = &g.description {
            rows.push(("  Description".to_string(), d.clone()));
        }
        rows.push((
            "  Precedence".to_string(),
            g.precedence.map(|p| p.to_string()).unwrap_or_else(|| "—".to_string()),
        ));
        if let Some(role) = &g.role_arn {
            rows.push(("  IAM Role".to_string(), role.clone()));
        }
        match &g.members {
            Err(e) => rows.push(("  Members".to_string(), format!("⚠ {e}"))),
            Ok(members) => {
                let count = if g.members_truncated {
                    format!("{}+ (first {MAX_COGNITO_GROUP_MEMBERS} shown)", members.len())
                } else {
                    members.len().to_string()
                };
                rows.push(("  Members".to_string(), count));
                for m in members {
                    let mut state = m.status.clone().unwrap_or_default();
                    if !m.enabled {
                        state = if state.is_empty() {
                            "disabled".to_string()
                        } else {
                            format!("{state} · disabled")
                        };
                    }
                    rows.push((format!("    {}", m.label), state));
                }
            }
        }
        rows.push((String::new(), String::new()));
    }
    rows
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use crate::aws::services::cognito::{CognitoGroup, CognitoGroupMember, CognitoGroups};
    use crate::lazy::Lazy;

    fn member(label: &str, enabled: bool, status: Option<&str>) -> CognitoGroupMember {
        CognitoGroupMember {
            username: label.into(),
            label: label.into(),
            enabled,
            status: status.map(str::to_string),
        }
    }

    fn group(name: &str, members: Result<Vec<CognitoGroupMember>, String>, truncated: bool) -> CognitoGroup {
        CognitoGroup {
            name: name.into(),
            description: None,
            precedence: Some(1),
            role_arn: None,
            members,
            members_truncated: truncated,
        }
    }

    fn lines(groups: Vec<CognitoGroup>, truncated: bool) -> Vec<(String, String)> {
        cognito_group_lines(Some(&Lazy::Loaded(CognitoGroups { groups, truncated })))
    }

    #[test]
    fn no_groups_is_a_note() {
        let rows = lines(vec![], false);
        assert_eq!(rows, vec![(String::new(), "No groups".to_string())]);
    }

    #[test]
    fn truncated_groups_say_so() {
        let rows = lines(vec![group("admins", Ok(vec![]), false)], true);
        assert!(rows.iter().any(|(_, v)| v.starts_with("· first 50 groups")), "{rows:?}");
    }

    #[test]
    fn a_failed_member_call_warns_on_that_group_only() {
        let rows = lines(
            vec![
                group("admins", Err("AccessDenied: no".into()), false),
                group("readers", Ok(vec![member("ana@example.com", true, Some("CONFIRMED"))]), false),
            ],
            false,
        );
        let members: Vec<&String> = rows.iter().filter(|(k, _)| k == "  Members").map(|(_, v)| v).collect();
        assert_eq!(members, vec!["⚠ AccessDenied: no", "1"], "{rows:?}");
        assert!(rows.contains(&("    ana@example.com".into(), "CONFIRMED".into())), "{rows:?}");
    }

    #[test]
    fn truncated_members_show_the_page_size() {
        let rows = lines(vec![group("all", Ok(vec![member("a", true, None)]), true)], false);
        assert!(rows.contains(&("  Members".into(), "1+ (first 60 shown)".into())), "{rows:?}");
    }

    #[test]
    fn disabled_members_are_marked_with_or_without_a_status() {
        let rows = lines(
            vec![group(
                "g",
                Ok(vec![member("a", false, Some("CONFIRMED")), member("b", false, None), member("c", true, None)]),
                false,
            )],
            false,
        );
        assert!(rows.contains(&("    a".into(), "CONFIRMED · disabled".into())), "{rows:?}");
        assert!(rows.contains(&("    b".into(), "disabled".into())), "{rows:?}");
        assert!(rows.contains(&("    c".into(), String::new())), "{rows:?}");
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::aws::services::cognito::*;
    use crate::lazy::Lazy;

    fn sec(mfa: Result<CognitoMfa, String>, risk: Result<CognitoRisk, String>) -> Vec<(String, String)> {
        cognito_security_lines(Some(&Lazy::Loaded(CognitoSecurity { mfa, risk })))
    }

    #[test]
    fn security_covers_all_three_lazy_arms() {
        assert_eq!(cognito_security_lines(None), vec![(String::new(), "Loading…".to_string())]);
        assert_eq!(cognito_security_lines(Some(&Lazy::Loading)), vec![(String::new(), "Loading…".to_string())]);
        let rows = cognito_security_lines(Some(&Lazy::Error("boom".into())));
        assert!(rows.iter().any(|(k, _)| k.contains("⚠ boom")), "{rows:?}");
    }

    #[test]
    fn mfa_methods_and_an_unconfigured_risk_config_read_plainly() {
        let mfa = CognitoMfa {
            mode: "OPTIONAL".into(),
            totp: true,
            sms: true,
            sms_role_arn: Some("arn:aws:iam::123456789012:role/sms".into()),
            email: false,
            webauthn: Some(("example.com".into(), "preferred".into(), "SINGLE_FACTOR".into())),
        };
        let rows = sec(Ok(mfa), Ok(CognitoRisk::default()));
        assert!(rows.contains(&("  Mode".into(), "OPTIONAL".into())), "{rows:?}");
        assert!(rows.contains(&("  SMS IAM Role".into(), "arn:aws:iam::123456789012:role/sms".into())));
        assert!(rows.contains(&("  Email".into(), "off".into())));
        assert!(rows.contains(&("    Relying Party".into(), "example.com".into())));
        assert!(rows.iter().any(|(_, v)| v == "Not configured at the pool level"), "{rows:?}");
    }

    #[test]
    fn one_failed_half_warns_without_hiding_the_other() {
        let risk = CognitoRisk {
            compromised_action: Some("BLOCK".into()),
            compromised_events: vec!["SIGN_IN".into()],
            takeover: vec![("High".into(), "BLOCK".into(), true)],
            blocked_ips: vec!["10.0.0.0/8".into()],
            ..Default::default()
        };
        let rows = sec(Err("AccessDenied".into()), Ok(risk));
        assert!(rows.iter().any(|(_, v)| v == "⚠ AccessDenied"), "{rows:?}");
        assert!(rows.contains(&("  Account takeover, High risk".into(), "BLOCK · notify".into())));
        assert!(rows.contains(&("  Always block".into(), "10.0.0.0/8".into())));
    }

    #[test]
    fn long_ip_lists_are_cut_with_a_count() {
        let ips: Vec<String> = (0..13).map(|i| format!("10.0.{i}.0/24")).collect();
        let s = ip_ranges_summary(&ips);
        assert!(s.ends_with("+3 more"), "{s}");
        assert_eq!(ip_ranges_summary(&ips[..2]), "10.0.0.0/24, 10.0.1.0/24");
    }

    #[test]
    fn federation_lists_providers_by_name_and_type_and_scopes_under_their_server() {
        let fed = CognitoFederation {
            providers: Ok(vec![CognitoIdp { name: "Google".into(), kind: "Google".into() }]),
            providers_truncated: false,
            servers: Ok(vec![CognitoResourceServer {
                identifier: "https://api.example.com".into(),
                name: "api".into(),
                scopes: vec![("read".into(), "Read data".into())],
            }]),
            servers_truncated: false,
        };
        let rows = cognito_federation_lines(Some(&Lazy::Loaded(fed)));
        assert!(rows.contains(&("  Google".into(), "Google".into())), "{rows:?}");
        assert!(rows.contains(&("    https://api.example.com/read".into(), "Read data".into())), "{rows:?}");
        assert_eq!(cognito_federation_lines(None), vec![(String::new(), "Loading…".to_string())]);
        assert!(cognito_federation_lines(Some(&Lazy::Error("x".into()))).iter().any(|(k, _)| k.contains("⚠ x")));
    }

    #[test]
    fn federation_failures_and_caps_show_per_half() {
        let fed = CognitoFederation {
            providers: Err("nope".into()),
            providers_truncated: false,
            servers: Ok(vec![]),
            servers_truncated: true,
        };
        let rows = cognito_federation_lines(Some(&Lazy::Loaded(fed)));
        assert!(rows.iter().any(|(_, v)| v == "⚠ nope"), "{rows:?}");
        assert!(rows.iter().any(|(_, v)| v == "None"), "{rows:?}");
    }

    #[test]
    fn federation_cap_counts_a_further_page_only_at_the_cap() {
        assert!(!capped(MAX_COGNITO_FEDERATION, false));
        assert!(capped(MAX_COGNITO_FEDERATION, true));
        assert!(capped(MAX_COGNITO_FEDERATION + 1, false));
    }
}

#[cfg(test)]
mod identity_pool_tests {
    use super::*;
    use crate::aws::services::cognito::*;
    use crate::lazy::Lazy;

    fn pool() -> CognitoIdentityPool {
        CognitoIdentityPool {
            id: "us-east-1:abc".into(),
            name: "p".into(),
            allow_unauthenticated: true,
            providers: vec!["social: accounts.google.com".into()],
            tags: [("env".to_string(), "dev".to_string())].into(),
        }
    }

    #[test]
    fn roles_cover_all_three_lazy_arms() {
        assert_eq!(cognito_identity_roles_lines(None), vec![(String::new(), "Loading…".to_string())]);
        assert_eq!(cognito_identity_roles_lines(Some(&Lazy::Loading)), vec![(String::new(), "Loading…".to_string())]);
        let rows = cognito_identity_roles_lines(Some(&Lazy::Error("denied".into())));
        assert!(rows.iter().any(|(k, _)| k.contains("⚠ denied")), "{rows:?}");
    }

    #[test]
    fn roles_show_both_roles_and_the_mapping_rules() {
        let roles = CognitoIdentityRoles {
            authenticated: Some("arn:aws:iam::123456789012:role/auth".into()),
            unauthenticated: None,
            mappings: vec![CognitoRoleMapping {
                provider: "cognito-idp.us-east-1.amazonaws.com/p:c".into(),
                kind: "Rules".into(),
                ambiguous: Some("Deny".into()),
                rules: vec![CognitoRoleRule {
                    claim: "custom:team".into(),
                    match_type: "Equals".into(),
                    value: "ops".into(),
                    role_arn: "arn:aws:iam::123456789012:role/ops".into(),
                }],
            }],
        };
        let rows = cognito_identity_roles_lines(Some(&Lazy::Loaded(roles)));
        assert_eq!(rows[0], ("Authenticated Role".into(), "arn:aws:iam::123456789012:role/auth".into()));
        assert_eq!(rows[1], ("Unauthenticated Role".into(), "none".into()));
        assert!(rows.contains(&("  custom:team Equals ops".into(), "arn:aws:iam::123456789012:role/ops".into())), "{rows:?}");
        assert!(rows.contains(&("  When no rule matches".into(), "Deny".into())));
    }

    #[test]
    fn overview_leaves_tags_to_their_own_section() {
        let rows = cognito_identity_pool_section_lines(&pool(), CognitoIdentityPoolDetailSection::Overview, None);
        assert!(rows.iter().any(|(k, _)| k == "Identity Providers"), "{rows:?}");
        assert!(!rows.iter().any(|(k, _)| k == "Tags" || k.trim() == "env"), "{rows:?}");
        let tags = cognito_identity_pool_section_lines(&pool(), CognitoIdentityPoolDetailSection::Tags, None);
        assert!(tags.iter().any(|(k, v)| k == "env" || v == "dev"), "{tags:?}");
    }

    #[test]
    fn a_role_map_with_only_one_role_leaves_the_other_none() {
        use aws_sdk_cognitoidentity::operation::get_identity_pool_roles::GetIdentityPoolRolesOutput;
        let out = GetIdentityPoolRolesOutput::builder()
            .roles("authenticated", "arn:aws:iam::123456789012:role/a")
            .build();
        let r = CognitoIdentityRoles::from_sdk(&out);
        assert_eq!(r.authenticated.as_deref(), Some("arn:aws:iam::123456789012:role/a"));
        assert!(r.unauthenticated.is_none() && r.mappings.is_empty());
    }
}
