//! AWS Continuum (issue #386): what a denied call, a cap, a set-aside finding
//! and an audit-mode match read as, what is never shown, and the jumps.

use super::*;
use crate::app::{ContinuumView, JumpView};
use crate::aws::services::continuum::*;
use aws_sdk_continuum::operation::get_code_finding::GetCodeFindingOutput;
use aws_sdk_continuum::types as t;
use aws_smithy_types::DateTime;

fn at(s: i64) -> DateTime {
    DateTime::from_secs(s)
}

fn env() -> ContinuumEnvironment {
    ContinuumEnvironment::from_entry(
        &t::EnvironmentListEntry::builder()
            .environment_id("env-1")
            .environment_arn("arn:aws:continuum:us-east-1:123456789012:environments/env-1")
            .name("storefront")
            .status(t::EnvironmentStatus::Active)
            .created_at(at(0))
            .build()
            .unwrap(),
    )
}

fn issue(id: &str, status: t::IssueStatus) -> ContinuumIssue {
    ContinuumIssue::from_sdk(
        &t::IssueSummary::builder()
            .issue_id(id)
            .issue_arn(format!("arn:aws:continuum:us-east-1:123456789012:environments/env-1/code-issues/{id}"))
            .name("SQL injection in search")
            .severity(t::IssueSeverity::Critical)
            .status(status)
            .status_updated_at(at(0))
            .created_at(at(0))
            .build()
            .unwrap(),
        "env-1",
        "storefront",
    )
}

fn finding(status: t::FindingStatus) -> ContinuumFinding {
    ContinuumFinding::from_sdk(
        &t::FindingSummary::builder()
            .finding_id("f-1")
            .finding_arn("arn:aws:continuum:us-east-1:123456789012:environments/env-1/code-findings/f-1")
            .environment_id("env-1")
            .r#type(t::FindingType::ContinuumCodeVuln).source("continuum")
            .source_finding_id("s")
            .reported_at(at(0))
            .status(status)
            .status_updated_at(at(0))
            .created_at(at(0))
            .title("Hard-coded API key")
            .severity(t::FindingSeverityId::Critical)
            .created_issue_id("i-1")
            .build()
            .unwrap(),
        "storefront",
    )
}

fn select(app: &mut App, resources: Vec<Box<dyn Resource>>) {
    select_mock(app, ServiceType::Continuum, resources[0].clone_box());
    app.resources = resources;
}

fn value<'a>(rows: &'a [(String, String)], k: &str) -> &'a str {
    rows.iter().find(|(rk, _)| rk.trim() == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}: {rows:#?}"))
}

#[tokio::test]
async fn an_environment_whose_issues_could_not_be_read_never_says_none() {
    let (mut app, _tx, _rx) = test_app().await;
    let mut e = env();
    e.issues = Listed::Failed("AccessDeniedException: no".into());
    e.detail_error = Some("AccessDeniedException: no".into());
    select(&mut app, vec![Box::new(e)]);
    let rows = app.get_detail_lines();
    assert_eq!(value(&rows, "Issues"), "⚠ AccessDeniedException: no");
    assert_eq!(value(&rows, "Findings"), "none");
    // Settings that couldn't be read aren't "no cap".
    assert!(!rows.iter().any(|(k, _)| k == "Issue Budget" || k == "Latest Scan"), "{rows:#?}");
    app.detail_section_idx = ContinuumEnvSection::Issues as usize;
    assert!(app.get_detail_lines().iter().any(|(k, _)| k.contains("AccessDenied")));

    app.detail_section_idx = 0;
    let mut capped = env();
    capped.issues = Listed::Read { more: true };
    select(&mut app, vec![Box::new(capped), Box::new(issue("i-1", t::IssueStatus::Created))]);
    assert_eq!(value(&app.get_detail_lines(), "Issues"), "1 critical (of the first 200 read)");
}

#[tokio::test]
async fn a_completed_issue_does_not_claim_a_merged_fix() {
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(issue("i-1", t::IssueStatus::Completed))]);
    let rows = app.get_detail_lines();
    assert_eq!(value(&rows, "Processing"), "completed");
    assert!(rows.iter().any(|(_, v)| v.contains("doesn't mean a fix was merged")), "{rows:#?}");
    assert!(rows.iter().any(|(_, v)| v == "Loading…"), "headless --wait needs it: {rows:#?}");
}

#[test]
fn a_discarded_critical_does_not_answer_to_critical() {
    let f = finding(t::FindingStatus::Discarded);
    assert_eq!(f.state_label(), "discarded");
    assert_eq!(finding(t::FindingStatus::Confirmed).state_label(), "critical");
}

#[tokio::test]
async fn a_finding_gives_the_place_but_never_the_code() {
    let secret = "AKIA-NOT-REAL";
    let f = finding(t::FindingStatus::Confirmed);
    let out = GetCodeFindingOutput::builder()
        .title("Hard-coded API key")
        .severity(t::FindingSeverityId::Critical)
        .file_path("src/pay.rs")
        .line_number(12)
        .end_line(14)
        .vulnerable_code(format!("let key = \"{secret}\";"))
        .validation(
            t::FindingValidation::builder()
                .verdict(t::FindingVerdict::TruePositive)
                .evidence(t::FindingEvidence::builder().file("src/pay.rs").line(12).snippet(secret).build())
                .build()
                .unwrap(),
        )
        .vulnerabilities(t::FindingVulnerability::builder().title("CWE-798").code(secret).build())
        .resources(
            t::FindingResource::builder()
                .name("orders-api")
                .uid("arn:aws:lambda:us-east-1:123456789012:function:orders-api")
                .build(),
        )
        .finding_id("f-1")
        .finding_arn("arn")
        .environment_id("env-1")
        .r#type(t::FindingType::ContinuumCodeVuln).source("continuum")
        .source_finding_id("s")
        .reported_at(at(0))
        .status(t::FindingStatus::Confirmed)
        .status_updated_at(at(0))
        .created_at(at(0))
        .build()
        .unwrap();
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(f)]);
    app.lazy.continuum_finding.apply("f-1".into(), Ok(ContinuumFindingDetail::from_sdk(&out)));
    let mut all = Vec::new();
    for idx in 0..CONTINUUM_FINDING_SECTIONS.len() {
        app.detail_section_idx = idx;
        all.extend(app.get_detail_lines());
    }
    assert_eq!(value(&all, "Location"), "src/pay.rs:12-14");
    assert!(all.iter().any(|(_, v)| v == "src/pay.rs:12"), "evidence location: {all:#?}");
    assert!(!all.iter().any(|(k, v)| k.contains(secret) || v.contains(secret)), "{all:#?}");
    let t = crate::ui::widgets::details_pane::resource_jump_target(
        "  orders-api",
        value(&all, "orders-api"),
        ServiceType::Continuum,
    );
    assert_eq!(t.map(|t| t.service), Some(ServiceType::Lambda));
}

#[tokio::test]
async fn an_audit_match_says_the_package_was_let_through() {
    let d = ContinuumDecision::from_sdk(
        &t::PackageDecisionSummary::builder()
            .decision_id("d-1")
            .evaluated_at(at(0))
            .completed_at(at(0))
            .canonical_purl("pkg:npm/left-pad@1.3.0")
            .evaluated_action(t::PackageAction::Deny)
            .enforcement_action(t::PackageAction::Allow)
            .enforcement_mode(t::EnforcementMode::Audit)
            .reason(t::DecisionReason::PolicyRuleMatched)
            .build()
            .unwrap(),
    );
    assert_eq!(d.state_label(), "audit only");
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(d)]);
    let rows = app.get_detail_lines();
    assert!(rows.iter().any(|(_, v)| v.contains("let through")), "{rows:#?}");
}

#[tokio::test]
async fn rows_naming_another_continuum_resource_jump_to_its_tab() {
    let (mut app, _tx, _rx) = test_app().await;
    select(
        &mut app,
        vec![
            Box::new(finding(t::FindingStatus::Confirmed)),
            Box::new(issue("i-1", t::IssueStatus::Created)),
            Box::new(env()),
        ],
    );
    let t = app.continuum_row_jump_target("Issue ID", "i-1").expect("the finding's issue");
    assert!(matches!(t.view, JumpView::Continuum(ContinuumView::Issues)));
    let t = app.continuum_row_jump_target("Environment ID", "env-1").expect("its environment");
    assert!(matches!(t.view, JumpView::Continuum(ContinuumView::Environments)));
    assert!(app.continuum_row_jump_target("Finding ID", "f-1").is_none(), "never to itself");
    assert!(app.continuum_row_jump_target("Duplicate Of", "i-gone").is_none(), "not listed");

    for (arn, view, id) in [
        ("arn:aws:continuum:us-east-1:1:environments/env-1", ContinuumView::Environments, "env-1"),
        ("arn:aws:continuum:us-east-1:1:environments/env-1/code-issues/iss-1", ContinuumView::Issues, "iss-1"),
        ("arn:aws:continuum:us-east-1:1:supply-chain-policy-exception/x", ContinuumView::SupplyChain, "x"),
    ] {
        let t = crate::ui::widgets::details_pane::resource_jump_target("Policy", arn, ServiceType::Continuum)
            .unwrap_or_else(|| panic!("{arn}"));
        assert!(matches!(t.view, JumpView::Continuum(v) if v == view), "{arn}");
        assert_eq!(t.id, id);
    }
}

#[tokio::test]
async fn an_expired_gitlab_token_shows_on_the_row() {
    let i = |secs: i64, rot| {
        ContinuumIntegration::from_sdk(
            &t::IntegrationSummary::builder()
                .integration_id("int-1")
                .integration_arn("arn")
                .name("gitlab")
                .integration_type(t::IntegrationType::Gitlab)
                .provider_details(t::ProviderDetails::Gitlab(
                    t::GitLabDetails::builder()
                        .instance_url("https://gitlab.example.com")
                        .target_type(t::GitLabTargetType::Group)
                        .target_path("acme")
                        .token_rotation(rot)
                        .expires_at(at(secs))
                        .build()
                        .unwrap(),
                ))
                .created_at(at(0))
                .updated_at(at(0))
                .build()
                .unwrap(),
        )
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let soon = now + 5 * 86_400;
    assert_eq!(i(1, t::GitLabTokenRotation::Automatic).state_label(), "token expired");
    assert_eq!(i(soon, t::GitLabTokenRotation::None).state_label(), "token expiring");
    let fine = i(soon, t::GitLabTokenRotation::Automatic);
    assert_eq!(fine.state_label(), "");
    // No state is no row, not an empty "State" heading.
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(fine)]);
    let rows = app.get_detail_lines();
    assert!(!rows.iter().any(|(k, _)| k == "State"), "{rows:#?}");
}

/// Findings name an image by an ARN that ends in its digest.
#[test]
fn an_image_arn_with_a_digest_jumps_to_its_repository() {
    for (arn, repo) in [
        ("arn:aws:ecr:us-east-1:1:repository/team/app/sha256:5fe3", "team/app"),
        ("arn:aws:ecr:us-east-1:1:repository/team/app", "team/app"),
    ] {
        let t = crate::ui::widgets::details_pane::resource_jump_target("  app", arn, ServiceType::Continuum)
            .unwrap_or_else(|| panic!("{arn}"));
        assert_eq!((t.service, t.id.as_str()), (ServiceType::Ecr, repo));
    }
}

#[test]
fn the_copied_command_does_not_print_the_code() {
    let c = finding(t::FindingStatus::Confirmed).cli_command().unwrap();
    assert!(c.contains("list-code-findings") && !c.contains("get-code-finding"), "{c}");
}

fn screen_of(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(200, 30)).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
    let buf = terminal.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn an_empty_tab_explains_itself_and_a_denied_list_is_not_none() {
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(env())]);
    // An account that never set Continuum up: nothing on any tab.
    app.resources.clear();
    app.filtered_resources.clear();
    for (view, says) in [
        (ContinuumView::Environments, "No Continuum environments"),
        (ContinuumView::Decisions, "No package decisions in the last 7 days"),
        (ContinuumView::Pentests, "No pentests"),
    ] {
        app.continuum_view = view;
        let s = screen_of(&app);
        assert!(s.contains(says), "{says}: {s}");
    }

    let mut denied = env();
    denied.issues = Listed::Failed("AccessDeniedException: no".into());
    app.resources = vec![Box::new(denied)];
    app.continuum_view = ContinuumView::Issues;
    let s = screen_of(&app);
    assert!(s.contains("Couldn't read issues for 1 of 1 environments"), "{s}");
    assert!(!s.contains("No issues"), "{s}");
    app.continuum_view = ContinuumView::Findings;
    assert!(screen_of(&app).contains("No findings"));
}

/// JSON output nests a row under the group header above it, so dates kept
/// after the prose blocks changed path with which blocks a resource has.
#[tokio::test]
async fn dates_come_before_any_group_header() {
    let (mut app, _tx, _rx) = test_app().await;
    let detail = aws_sdk_continuum::operation::get_code_issue::GetCodeIssueOutput::builder()
        .issue_id("i-1")
        .issue_arn("arn")
        .name("n")
        .synopsis("s")
        .summary("patched")
        .finding_ids("f-1")
        .status(t::IssueStatus::Completed)
        .status_updated_at(at(0))
        .created_at(at(0))
        .build()
        .unwrap();
    app.lazy.continuum_issue.apply("i-1".into(), Ok(ContinuumIssueDetail::from_sdk(&detail, Ok((vec![], false)))));
    let found = GetCodeFindingOutput::builder()
        .title("t")
        .detailed_description("d")
        .summary("s")
        .severity(t::FindingSeverityId::Critical)
        .finding_id("f-1")
        .finding_arn("arn")
        .environment_id("env-1")
        .r#type(t::FindingType::ContinuumCodeVuln)
        .source("continuum")
        .source_finding_id("s")
        .reported_at(at(0))
        .status(t::FindingStatus::Confirmed)
        .status_updated_at(at(0))
        .created_at(at(0))
        .build()
        .unwrap();
    app.lazy.continuum_finding.apply("f-1".into(), Ok(ContinuumFindingDetail::from_sdk(&found)));

    let cases: Vec<(Box<dyn Resource>, &str)> = vec![
        (Box::new(env()), "Created"),
        (Box::new(issue("i-1", t::IssueStatus::Completed)), "Created"),
        (Box::new(finding(t::FindingStatus::Confirmed)), "Reported"),
    ];
    for (r, date) in cases {
        let kind = r.resource_type().to_string();
        select(&mut app, vec![r]);
        let rows = app.get_detail_lines();
        let header = rows.iter().position(|(k, v)| !k.is_empty() && !k.starts_with(' ') && v.is_empty());
        let row = rows.iter().position(|(k, _)| k == date);
        assert!(header.is_some() && row.is_some() && row < header, "{kind}: {rows:#?}");
    }
}

/// Every rule's conditions once landed in one list in JSON output, so a
/// reader couldn't tell which rule they belonged to.
#[tokio::test]
async fn a_policy_rule_keeps_its_own_conditions_in_json() {
    let (mut app, _tx, _rx) = test_app().await;
    let policy = ContinuumPolicy {
        id: "p-1".into(),
        arn: "arn:aws:continuum:us-east-1:123456789012:supply-chain-policy/p-1".into(),
        name: "deps".into(),
        managed_by: None,
        created: None,
        updated: None,
        tags: Default::default(),
    };
    let rule = |id: &str, mode: &str, cs: &[&str]| ContinuumRule {
        id: id.into(),
        mode: mode.into(),
        conditions: cs.iter().map(|c| c.to_string()).collect(),
    };
    app.lazy.continuum_policy.apply(
        "p-1".into(),
        Ok(ContinuumPolicyDetail {
            description: None,
            rules: vec![
                rule("critical-kev", "ENFORCE", &["severity at least CRITICAL", "on CISA KEV"]),
                rule("audit-high", "AUDIT", &["severity is HIGH"]),
            ],
            tags: Default::default(),
        }),
    );
    select(&mut app, vec![Box::new(policy.clone())]);
    let rows = app.get_detail_lines();
    let v = crate::export::detail_value(&policy, &[("Overview".to_string(), rows)]);
    let rules = &v["sections"]["Overview"]["Rules"];
    assert_eq!(
        rules["critical-kev"]["content"],
        serde_json::json!(["severity at least CRITICAL", "and on CISA KEV"]),
        "{v:#}"
    );
    assert_eq!(rules["audit-high"]["content"], serde_json::json!(["severity is HIGH"]), "{v:#}");
}

#[test]
fn a_collector_names_the_account_of_an_environment_elsewhere() {
    let e = |account: &str| {
        t::AssociatedEnvironment::builder()
            .environment_id("env-1")
            .environment_arn(format!("arn:aws:continuum:us-east-1:{account}:environments/env-1"))
            .name("payments")
            .status(t::EnvironmentStatus::Active)
            .created_at(at(0))
            .build()
            .unwrap()
    };
    let own = "arn:aws:continuum:us-east-1:111111111111:collectors/c-1";
    assert_eq!(collector_environment(&e("111111111111"), own).0, "payments");
    assert_eq!(collector_environment(&e("222222222222"), own).0, "payments (account 222222222222)");
}

#[test]
fn a_self_rotating_gitlab_token_says_so_without_an_expiry() {
    let i = ContinuumIntegration::from_sdk(
        &t::IntegrationSummary::builder()
            .integration_id("i-1")
            .integration_arn("arn")
            .name("gitlab")
            .integration_type(t::IntegrationType::Gitlab)
            .provider_details(t::ProviderDetails::Gitlab(
                t::GitLabDetails::builder()
                    .instance_url("https://gitlab.com")
                    .target_type(t::GitLabTargetType::Group)
                    .target_path("acme")
                    .token_rotation(t::GitLabTokenRotation::Automatic)
                    .build()
                    .unwrap(),
            ))
            .created_at(at(0))
            .updated_at(at(0))
            .build()
            .unwrap(),
    );
    assert_eq!(value(&i.details(), "Token Rotation"), "automatic");
    assert_eq!(i.token_state(), None);
}

#[tokio::test]
async fn a_pentest_run_that_ended_is_not_still_finding_things() {
    let (mut app, _tx, _rx) = test_app().await;
    let run = |status: &str| ContinuumRun {
        id: "r-1".into(),
        status: status.into(),
        kind: "FULL".into(),
        created: "2026-01-01 00:00".into(),
        created_secs: 1,
        updated: None,
    };
    let p = ContinuumPentest {
        id: "pt-1".into(),
        env_id: "env-1".into(),
        env_name: "storefront".into(),
        title: "checkout".into(),
        created: None,
        updated: None,
        tags: Default::default(),
    };
    for (runs, want) in [
        (vec![run("FAILED")], "None"),
        (vec![run("IN_PROGRESS")], "None so far"),
        (vec![], "No full run yet, so no findings"),
    ] {
        let never = runs.is_empty();
        app.lazy.continuum_pentest.apply(
            "pt-1".into(),
            Ok(ContinuumPentestDetail { scope: Ok(vec![]), runs, runs_more: false, findings: Ok((vec![], false)) }),
        );
        select(&mut app, vec![Box::new(p.clone())]);
        let rows = app.get_detail_lines();
        assert!(rows.iter().any(|(k, v)| k.is_empty() && v == want), "{want}: {rows:#?}");
        // A test that never ran hasn't found "none".
        assert_eq!(rows.iter().any(|(k, _)| k == "Findings"), !never, "{rows:#?}");
    }
}
