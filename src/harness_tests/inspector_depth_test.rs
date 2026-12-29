//! #408: Inspector's CIS scans, a finding's threat intel, the Accounts tab's
//! scan types, and the clusters running an ECR image.

use super::*;
use crate::aws::services::inspector::*;
use crate::lazy::Lazy;

fn has(body: &[(String, String)], k: &str, v: &str) -> bool {
    body.iter().any(|(bk, bv)| bk == k && bv == v)
}

fn finding(cve: Option<&str>) -> InspFinding {
    use aws_sdk_inspector2::types as t;
    let mut b = t::Finding::builder()
        .finding_arn("arn:aws:inspector2:us-east-1:123456789012:finding/abc")
        .aws_account_id("123456789012")
        .r#type(if cve.is_some() { t::FindingType::PackageVulnerability } else { t::FindingType::NetworkReachability })
        .description("d")
        .severity(t::Severity::Critical)
        .status(t::FindingStatus::Active)
        .first_observed_at(aws_smithy_types::DateTime::from_secs(1_704_067_200))
        .last_observed_at(aws_smithy_types::DateTime::from_secs(1_704_067_200))
        .resources(t::Resource::builder().r#type(t::ResourceType::AwsEc2Instance).id("i-1").build().unwrap());
    if let Some(c) = cve {
        b = b.package_vulnerability_details(
            t::PackageVulnerabilityDetails::builder().vulnerability_id(c).source("NVD").build().unwrap(),
        );
    }
    InspFinding::from_sdk(&b.build().unwrap())
}

async fn open(
    service: ServiceType,
    r: Box<dyn Resource>,
    section: usize,
) -> (crate::app::App, Vec<(String, String)>) {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, service, r);
    app.details_focused = true;
    app.set_detail_section(section, &tx);
    let body = app.get_detail_lines();
    (app, body)
}

#[tokio::test]
async fn a_kev_finding_says_so_on_the_overview_and_in_threat_intel() {
    let f = finding(Some("CVE-2024-3094"));
    let arn = f.arn.clone();
    let (mut app, body) = open(ServiceType::Inspector, Box::new(f), InspFindingDetailSection::Overview as usize).await;
    assert!(matches!(app.lazy.insp_threat_intel.get(&arn), Some(Lazy::Loading)), "the Overview fetches threat intel");
    assert!(has(&body, "CISA KEV", "…"), "{body:#?}");

    app.lazy.insp_threat_intel.apply(
        arn.clone(),
        Ok(Some(InspThreatIntel {
            cisa_added: Some("2024-04-01 00:00 UTC".into()),
            cisa_due: Some("2024-04-22 00:00 UTC".into()),
            cisa_action: "Apply mitigations per vendor instructions".into(),
            exploit_last: Some("2024-12-01 00:00 UTC".into()),
            ttps: vec!["T1190".into()],
            evidence: vec![("Exploit".into(), "Public PoC".into(), "HIGH".into())],
            ..Default::default()
        })),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "CISA KEV", "⚠ known exploited · remediation due 2024-04-22 00:00 UTC"), "{body:#?}");

    app.detail_section_idx = InspFindingDetailSection::ThreatIntel as usize;
    let body = app.get_detail_lines();
    assert!(has(&body, "Required action", "Apply mitigations per vendor instructions"), "{body:#?}");
    assert!(has(&body, "Last seen", "2024-12-01 00:00 UTC"), "{body:#?}");
    assert!(has(&body, "  T1190", ""), "{body:#?}");
    assert!(has(&body, "Exploit", "HIGH · Public PoC"), "{body:#?}");

    // Not listed reads as such, not as an empty section.
    app.lazy.insp_threat_intel.apply(arn.clone(), Ok(Some(InspThreatIntel::default())));
    let body = app.get_detail_lines();
    assert!(has(&body, "", "Not on CISA's Known Exploited Vulnerabilities catalogue"), "{body:#?}");
    assert!(has(&body, "", "None observed"), "{body:#?}");

    // No details is not "not listed": Log4Shell answers this way as well.
    app.lazy.insp_threat_intel.apply(arn, Ok(None));
    let body = app.get_detail_lines();
    assert!(!body.iter().any(|(_, v)| v.contains("Not on CISA")), "{body:#?}");
    app.detail_section_idx = InspFindingDetailSection::Overview as usize;
    let body = app.get_detail_lines();
    assert!(has(&body, "CISA KEV", "— Inspector has no threat intel for this finding"), "{body:#?}");
}

#[tokio::test]
async fn a_non_cve_finding_makes_no_threat_intel_call() {
    let f = finding(None);
    let arn = f.arn.clone();
    let (app, body) = open(ServiceType::Inspector, Box::new(f), InspFindingDetailSection::ThreatIntel as usize).await;
    assert!(app.lazy.insp_threat_intel.get(&arn).is_none());
    assert!(has(&body, "", "No threat intel — this finding isn't a CVE"), "{body:#?}");
}

fn scan() -> InspCisScan {
    InspCisScan {
        arn: "arn:aws:inspector2:us-east-1:123456789012:owner/123456789012/cis-scan/s1".into(),
        name: "weekly-l1".into(),
        status: "COMPLETED".into(),
        failed: Some(1),
        total: Some(3),
        level: "LEVEL_1".into(),
        ..Default::default()
    }
}

fn check(id: &str, failed: i32, passed: i32) -> InspCisCheck {
    InspCisCheck { check_id: id.into(), title: format!("check {id}"), failed, passed, ..Default::default() }
}

#[tokio::test]
async fn a_cis_scan_lists_failing_checks_first() {
    let s = scan();
    let arn = s.arn.clone();
    assert_eq!(s.state(), crate::aws::resource::ResourceState::Pending, "a completed scan with failures warns");
    let (mut app, body) = open(ServiceType::Inspector, Box::new(s), InspCisScanDetailSection::Overview as usize).await;
    assert!(matches!(app.lazy.insp_cis_checks.get(&arn), Some(Lazy::Loading)), "the Overview fetches the checks");
    assert!(has(&body, "Checks", "1 failed of 3"), "{body:#?}");

    app.lazy.insp_cis_checks.apply(arn, Ok((vec![check("1.4", 2, 5), check("1.1", 0, 7), check("2.2", 0, 0)], false)));
    let body = app.get_detail_lines();
    assert!(has(&body, "1.4", "✗ 2 failed · 5 passed  check 1.4"), "{body:#?}");
    assert!(!body.iter().any(|(k, _)| k == "1.1"), "the Overview previews failing checks only: {body:#?}");

    app.detail_section_idx = InspCisScanDetailSection::Checks as usize;
    let body = app.get_detail_lines();
    let order: Vec<&str> = body.iter().map(|(k, _)| k.as_str()).filter(|k| k.ends_with(')')).collect();
    assert_eq!(order, ["Failing (1)", "Passing (1)", "Skipped (1)"], "{body:#?}");
}

#[tokio::test]
async fn a_cis_scan_without_results_never_reads_as_passing() {
    let s = InspCisScan { status: "IN_PROGRESS".into(), failed: None, total: None, ..scan() };
    let arn = s.arn.clone();
    let (mut app, _) = open(ServiceType::Inspector, Box::new(s), InspCisScanDetailSection::Overview as usize).await;
    app.lazy.insp_cis_checks.apply(arn, Ok((Vec::new(), false)));
    let body = app.get_detail_lines();
    assert!(has(&body, "", "No check results for this scan"), "{body:#?}");
    assert!(!has(&body, "", "None"), "{body:#?}");
}

#[tokio::test]
async fn the_cis_tab_shows_scans_and_configurations() {
    let (mut app, tx, _rx) = test_app().await;
    app.current_service = Some(ServiceType::Inspector);
    app.resources = vec![
        Box::new(scan()),
        Box::new(InspCisConfig { arn: "c".into(), name: "weekly".into(), schedule: "weekly MON 02:00 UTC".into(), ..Default::default() }),
        Box::new(finding(Some("CVE-1"))),
    ];
    app.handle_key(key(KeyCode::Char('6')), &tx).await.unwrap();
    assert_eq!(app.inspector_view, crate::app::InspectorView::Cis);
    assert_eq!(app.filtered_resources.len(), 2, "a scan and a configuration, not the finding");
}

#[tokio::test]
async fn the_accounts_tab_reads_this_accounts_scan_types() {
    use aws_sdk_inspector2::types as t;
    let st = |s: t::Status, msg: &str| t::State::builder().status(s).error_code(t::ErrorCode::AccessDenied).error_message(msg).build().unwrap();
    let a = t::AccountState::builder()
        .account_id("123456789012")
        .state(st(t::Status::Enabled, ""))
        .resource_state(
            t::ResourceState::builder()
                .ec2(st(t::Status::Enabled, ""))
                .ecr(st(t::Status::Disabled, "Not enabled by the administrator"))
                .build(),
        )
        .build()
        .unwrap();
    let mut me = InspMember::own(&a);
    me.members_note = Some("· member accounts: only the Inspector administrator can list them".into());
    assert_eq!(me.name(), "123456789012 (this account)");
    assert_eq!(me.list_summary().as_deref(), Some("EC2"));
    assert_eq!(me.state(), crate::aws::resource::ResourceState::Available);
    let d = me.details();
    assert!(has(&d, "ECR", "DISABLED — Not enabled by the administrator"), "{d:#?}");
    assert!(d.iter().any(|(_, v)| v.contains("only the Inspector administrator")), "{d:#?}");
}

#[tokio::test]
async fn an_ecr_images_used_by_lists_the_clusters_inspector_sees() {
    let img = crate::aws::services::ecr::EcrImage::from_sdk(
        &aws_sdk_ecr::types::ImageDetail::builder()
            .registry_id("123456789012")
            .repository_name("web")
            .image_digest("sha256:abc")
            .build(),
        "web",
        "123456789012.dkr.ecr.us-east-1.amazonaws.com/web",
    );
    let key = img.key.clone();
    let (mut app, body) = open(
        ServiceType::Ecr,
        Box::new(img),
        crate::aws::services::ecr::EcrImageDetailSection::UsedBy as usize,
    )
    .await;
    assert!(matches!(app.lazy.ecr_image_clusters.get(&key), Some(Lazy::Loading)), "Used By asks Inspector");
    assert!(body.iter().any(|(k, _)| k == "Clusters (Inspector)"), "{body:#?}");

    app.lazy.ecr_image_clusters.apply(
        key.clone(),
        Ok(vec![InspImageCluster {
            cluster_arn: "arn:aws:eks:us-east-1:123456789012:cluster/prod".into(),
            kind: "EKS".into(),
            group: "web".into(),
            detail: "web-frontend".into(),
            running: Some(3),
            stopped: Some(1),
            last_in_use: "2026-12-28 10:00 UTC".into(),
        }]),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "prod  ·  EKS", ""), "{body:#?}");
    assert!(has(&body, "Namespace", "web"), "{body:#?}");
    assert!(has(&body, "Tasks / pods", "3 running · 1 stopped"), "{body:#?}");

    app.lazy.ecr_image_clusters.apply(key, Err("AccessDeniedException: Inspector is not enabled".into()));
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k.contains("⚠ AccessDeniedException")), "{body:#?}");
}
