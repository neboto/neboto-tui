//! CloudWatch Synthetics (issue #96): a failing canary reads as failing, the
//! Overview's last run and lazy recent-runs preview, the Runs section, the
//! Configuration rows' jumps, and the `m` / `t` gates.

use super::*;
use crate::aws::services::synthetics::{SynCanary, SynCanaryDetailSection, SynRun};
use crate::lazy::Lazy;
use crate::ui::widgets::details_pane::resource_jump_target;

const FUNCTION_ARN: &str = "arn:aws:lambda:us-east-1:123456789012:function:cwsyn-checkout-1a2b3c:7";
const LAYER_ARN: &str = "arn:aws:lambda:us-east-1:123456789012:layer:cwsyn-checkout-1a2b3c:7";
const ROLE_ARN: &str = "arn:aws:iam::123456789012:role/service-role/CloudWatchSyntheticsRole-checkout";

fn run(state: &str, started: i64, reason: Option<&str>) -> SynRun {
    SynRun {
        id: format!("run-{started}"),
        state: state.into(),
        reason: reason.map(str::to_string),
        started: Some(format!("2026-12-01 10:{started:02}")),
        started_secs: Some(started),
        duration_ms: Some(4200),
        ..Default::default()
    }
}

fn canary() -> SynCanary {
    SynCanary {
        id: "0a1b2c3d-canary".into(),
        name: "checkout".into(),
        state: "RUNNING".into(),
        runtime_version: Some("syn-nodejs-puppeteer-9.1".into()),
        schedule: "rate(5 minutes)".into(),
        handler: Some("index.handler".into()),
        source_location_arn: Some(LAYER_ARN.into()),
        execution_role_arn: Some(ROLE_ARN.into()),
        engine_arn: Some(FUNCTION_ARN.into()),
        vpc_id: Some("vpc-0aaa".into()),
        subnets: vec!["subnet-0aaa".into()],
        security_groups: vec!["sg-0aaa".into()],
        artifact_s3_location: Some("cw-syn-results-123456789012-us-east-1/canary/checkout".into()),
        last_run: Some(run("FAILED", 50, Some("Timeout waiting for selector #pay"))),
        ..Default::default()
    }
}

fn screen_of(app: &App) -> String {
    let backend = TestBackend::new(170, 60);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
    let buf = terminal.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn a_failing_canary_shows_its_last_run_and_loads_recent_runs() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Synthetics, Box::new(canary()));
    app.details_focused = true;
    app.layout_mode = crate::app::LayoutMode::DetailsOnly;
    app.reset_detail_section_to_default(&tx);

    // The Overview shares the Runs hook, so opening the canary fetches them.
    assert!(matches!(app.lazy.synthetics_runs.get("checkout"), Some(Lazy::Loading)));
    let screen = screen_of(&app);
    for needle in ["Synthetics Canary", "failing", "✗ failed · 4.2s · Timeout waiting for selector #pay"] {
        assert!(screen.contains(needle), "missing {needle:?} in:\n{screen}");
    }

    let mut runs: Vec<SynRun> = (0..10).map(|i| run("PASSED", 40 - i, None)).collect();
    runs.insert(0, run("FAILED", 50, Some("Timeout")));
    app.lazy.synthetics_runs.apply("checkout".to_string(), Ok(runs));
    let lines = app.get_detail_lines();
    assert!(lines.iter().any(|(k, v)| k == "  Pass Rate" && v == "90% passed (10 of 11)"), "{lines:?}");
    assert!(lines.iter().any(|(_, v)| v == "· 3 more — 2 Runs"), "capped at 8: {lines:?}");

    app.set_detail_section(SynCanaryDetailSection::Runs as usize, &tx);
    let lines = app.get_detail_lines();
    assert_eq!(lines.iter().filter(|(_, v)| v.starts_with('✓') || v.starts_with('✗')).count(), 11, "{lines:?}");

    assert!(app.supports_metrics_overlay());
    assert_eq!(
        app.selected_metric_target().unwrap().dimensions,
        [("CanaryName".to_string(), "checkout".to_string())]
    );
    assert!(app.supports_log_tail(), "tails /aws/lambda/cwsyn-checkout-1a2b3c");
}

#[tokio::test]
async fn configuration_rows_jump_to_the_function_role_and_network() {
    for (value, service, id) in [
        (FUNCTION_ARN, ServiceType::Lambda, "cwsyn-checkout-1a2b3c"),
        (ROLE_ARN, ServiceType::IAM, "CloudWatchSyntheticsRole-checkout"),
    ] {
        let t = resource_jump_target("  Execution Role", value, ServiceType::Synthetics).unwrap_or_else(|| panic!("{value}"));
        assert_eq!((t.service, t.id.as_str()), (service, id));
    }
    // A layer ARN doesn't jump from here (only a function's own Layer rows
    // resolve one) — and never to a function called "layer".
    assert!(resource_jump_target("  Source Layer", LAYER_ARN, ServiceType::Synthetics).is_none());

    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Synthetics, Box::new(canary()));
    app.details_focused = true;
    app.layout_mode = crate::app::LayoutMode::DetailsOnly;
    app.set_detail_section(SynCanaryDetailSection::Configuration as usize, &tx);
    let screen = screen_of(&app);
    for key in ["Lambda Function", "Execution Role", "VPC", "Subnet", "Security Group"] {
        let row = screen
            .lines()
            .find(|l| l.contains(&format!("{key} ")) || l.contains(&format!("{key}:")))
            .unwrap_or_else(|| panic!("no {key} row:\n{screen}"));
        assert!(row.contains('→'), "no arrow on {row:?}");
    }
}

#[tokio::test]
async fn a_stopped_canary_is_not_failing_and_offers_start() {
    let (mut app, _tx, _rx) = test_app().await;
    let mut c = canary();
    c.state = "STOPPED".into();
    select_mock(&mut app, ServiceType::Synthetics, Box::new(c));
    let r = app.get_selected_resource().unwrap();
    assert_eq!(r.state_label(), "stopped");
    let labels: Vec<String> = r.cli_actions().into_iter().map(|a| a.label).collect();
    assert_eq!(labels, ["get-canary-runs", "start-canary"]);
}
