//! RDS Perf Insights section (#402): load against vCPUs, waits, top SQL /
//! users / hosts, and `e` on a statement resolving the digest it's on.

use super::*;
use crate::aws::services::rds::{PiKey, PiReport, RdsInstance, RdsInstanceDetailSection, RdsPiData};

fn instance() -> RdsInstance {
    RdsInstance::from_sdk(
        &aws_sdk_rds::types::DbInstance::builder()
            .db_instance_identifier("orders-1")
            .engine("postgres")
            .dbi_resource_id("db-ABCDEFGHIJKLMNOP")
            .performance_insights_enabled(true)
            .performance_insights_retention_period(465)
            .database_insights_mode(aws_sdk_rds::types::DatabaseInsightsMode::Advanced)
            .build(),
    )
}

fn sql(id: &str, label: &str, load: f64, wait: Option<(&str, f64)>) -> PiKey {
    PiKey {
        id: Some(id.into()),
        label: label.into(),
        load,
        top_wait: wait.map(|(w, s)| (w.into(), s)),
    }
}

fn data() -> RdsPiData {
    RdsPiData {
        waits: vec![("CPU".into(), 1.2), ("IO:DataFileRead".into(), 0.8)],
        total_load: 2.4,
        series: vec![1.0, 2.0, 6.1, 1.5],
        peak: Some((6.1, "14:32 UTC".into())),
        vcpus: Some(4.0),
        top_sql: Ok(vec![
            sql("tok-1", "SELECT *\n  FROM orders WHERE customer_id = ?", 1.1, Some(("IO:DataFileRead", 0.62))),
            sql("tok-2", "UPDATE inventory SET qty = qty - ? WHERE sku = ?", 0.4, None),
        ]),
        top_users: Ok(vec![PiKey { label: "app".into(), load: 2.0, ..Default::default() }]),
        top_hosts: Err("AccessDeniedException: not authorized to perform pi:DescribeDimensionKeys".into()),
        reports: Some(Ok(vec![PiReport {
            id: "report-0abc".into(),
            status: "SUCCEEDED".into(),
            start: "2026-12-12 14:00:00".into(),
            end: "2026-12-12 15:00:00".into(),
        }])),
    }
}

async fn app_on_pi() -> (App, tokio::sync::mpsc::UnboundedSender<Event>) {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::RDS, Box::new(instance()));
    app.focus_details_panel(&tx);
    app.lazy.rds_pi.apply("orders-1".into(), Ok(data()));
    app.detail_section_idx = RdsInstanceDetailSection::PerfInsights as usize;
    (app, tx)
}

#[tokio::test]
async fn the_section_reads_like_the_dashboard() {
    let (app, _tx) = app_on_pi().await;
    let body = app.get_detail_lines();
    let has = |k: &str, v: &str| body.iter().any(|(a, b)| a == k && b == v);
    assert!(has("Average", "2.40 active sessions · 4 vCPUs"), "{body:#?}");
    assert!(has("Peak", "6.10 at 14:32 UTC"), "{body:#?}");
    assert!(has("Mode", "Database Insights advanced · 15 months retention"), "{body:#?}");
    assert!(body.iter().any(|(_, v)| v.contains("peaked above the 4 vCPUs")), "{body:#?}");
    assert!(has("CPU", "1.200 ·  50% █████"), "{body:#?}");
    // Digests are one line; the top wait sits under its statement.
    assert!(
        has("#1", "1.10 ·  46% · SELECT * FROM orders WHERE customer_id = ?"),
        "{body:#?}"
    );
    assert!(body.iter().any(|(k, _)| k == "    · mostly IO:DataFileRead (62%)"), "{body:#?}");
    assert!(has("app", "2.00 ·  83%"), "{body:#?}");
    // A denied half stays inline and doesn't read as "none".
    assert!(body.iter().any(|(k, _)| k.contains("⚠ AccessDeniedException")), "{body:#?}");
    assert!(has("2026-12-12 14:00:00", "→ 2026-12-12 15:00:00 · SUCCEEDED · report-0abc"), "{body:#?}");
}

#[tokio::test]
async fn e_resolves_the_statement_under_the_cursor_and_only_there() {
    let (mut app, _tx) = app_on_pi().await;
    let rows = app.get_detail_lines_filtered();
    let at = |pred: &dyn Fn(&(String, String)) -> bool| rows.iter().position(pred).expect("row rendered");

    app.details_selected_index = Some(at(&|(k, _)| k == "#2"));
    assert_eq!(
        app.rds_pi_sql_at_cursor(),
        Some(("tok-2".into(), "UPDATE inventory SET qty = qty - ? WHERE sku = ?".into()))
    );
    // The wait annotation resolves to the statement above it.
    app.details_selected_index = Some(at(&|(k, _)| k.contains("mostly IO:DataFileRead")));
    assert_eq!(app.rds_pi_sql_at_cursor().map(|(id, _)| id), Some("tok-1".into()));
    // Other rows fall through to the default `e`.
    app.details_selected_index = Some(at(&|(k, _)| k == "app"));
    assert_eq!(app.rds_pi_sql_at_cursor(), None);
    app.details_selected_index = Some(at(&|(k, _)| k == "CPU"));
    assert_eq!(app.rds_pi_sql_at_cursor(), None);
}

#[tokio::test]
async fn an_instance_without_pi_says_so_and_never_fetches() {
    let (mut app, tx, _rx) = test_app().await;
    let mut db = instance();
    db.performance_insights_enabled = false;
    select_mock(&mut app, ServiceType::RDS, Box::new(db));
    app.focus_details_panel(&tx);
    app.set_detail_section(RdsInstanceDetailSection::PerfInsights as usize, &tx);
    assert!(app.lazy.rds_pi.get("orders-1").is_none());
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k.contains("Performance Insights is not enabled")), "{body:#?}");
}

/// A database RDS returns without its resource id has nothing to filter
/// recommendations on: the section must say so, not read "Loading…" forever.
#[tokio::test]
async fn recommendations_without_a_resource_id_say_so() {
    let (mut app, tx, mut rx) = test_app().await;
    let bare = RdsInstance::from_sdk(
        &aws_sdk_rds::types::DbInstance::builder().db_instance_identifier("bare").engine("postgres").build(),
    );
    let arn = bare.arn.clone();
    select_mock(&mut app, ServiceType::RDS, Box::new(bare));
    app.trigger_rds_recommendations_load(&tx);
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    app.handle_event(event, &tx).await.unwrap();
    match app.lazy.rds_recommendations.get(&arn) {
        Some(crate::lazy::Lazy::Error(e)) => assert!(e.contains("no resource id"), "{e}"),
        other => panic!("expected a failure, got loaded/loading: {}", other.is_some()),
    }
}
