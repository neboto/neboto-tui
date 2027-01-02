//! #403: a DynamoDB table's consistency mode, Kinesis destinations,
//! Contributor Insights and resource policy.

use super::*;
use crate::aws::services::dynamodb::*;
use crate::lazy::Lazy;
use crate::ui::widgets::details_pane::resource_jump_target;

const T: &str = "orders";

fn table() -> DdbTable {
    let mut t = DdbTable::test_table(T);
    t.gsis = vec![DdbIndex {
        name: "by-customer".into(),
        keys: "customer (HASH)".into(),
        projection: "ALL".into(),
        status: "ACTIVE".into(),
        read_capacity: None,
        write_capacity: None,
        pk_name: "customer".into(),
        pk_type: "S".into(),
        sk_name: None,
        sk_type: None,
    }];
    t
}

fn has(body: &[(String, String)], k: &str, v: &str) -> bool {
    body.iter().any(|(bk, bv)| bk == k && bv == v)
}

async fn open(t: DdbTable, section: DdbTableDetailSection) -> (crate::app::App, Vec<(String, String)>) {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::DynamoDb, Box::new(t));
    app.details_focused = true;
    app.set_detail_section(section as usize, &tx);
    let body = app.get_detail_lines();
    (app, body)
}

#[tokio::test]
async fn a_strong_global_table_says_so_and_lists_its_witness() {
    let mut t = table();
    t.replicas = vec![DdbReplica {
        region: "us-east-2".into(),
        status: "ACTIVE".into(),
        detail: String::new(),
        table_class: "STANDARD".into(),
    }];
    t.consistency = Some("STRONG".into());
    t.witnesses = vec![("us-west-2".into(), "ACTIVE".into())];
    let (_app, body) = open(t.clone(), DdbTableDetailSection::Overview).await;
    assert!(has(&body, "Consistency", "STRONG — a write is in another Region before it returns (RPO zero)"), "{body:#?}");
    assert!(has(&body, "  us-west-2", "witness  ·  ACTIVE"), "{body:#?}");

    // Unset is EVENTUAL, per the API.
    t.consistency = None;
    t.witnesses.clear();
    let (_app, body) = open(t, DdbTableDetailSection::Overview).await;
    assert!(body.iter().any(|(k, v)| k == "Consistency" && v.starts_with("EVENTUAL")), "{body:#?}");

    // Not a global table: no consistency row.
    let (_app, body) = open(table(), DdbTableDetailSection::Overview).await;
    assert!(!body.iter().any(|(k, _)| k == "Consistency"), "{body:#?}");
}

#[tokio::test]
async fn streams_lists_kinesis_destinations_that_jump() {
    let (mut app, body) = open(table(), DdbTableDetailSection::Streams).await;
    assert!(matches!(app.lazy.ddb_kinesis.get(T), Some(Lazy::Loading)), "entering Streams fetches");
    assert!(has(&body, "", "Loading…"), "{body:#?}");

    let arn = "arn:aws:kinesis:us-east-1:123456789012:stream/orders-cdc";
    app.lazy.ddb_kinesis.apply(
        T.into(),
        Ok(vec![DdbKinesisDestination {
            stream_arn: arn.into(),
            status: "ACTIVE".into(),
            detail: String::new(),
            precision: "MICROSECOND".into(),
        }]),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "Stream", arn) && has(&body, "Timestamps", "microsecond"), "{body:#?}");
    let t = resource_jump_target("Stream", arn, ServiceType::DynamoDb).expect("the stream jumps");
    assert_eq!(t.service, ServiceType::Kinesis);
    assert_eq!(t.id, "orders-cdc");
    assert!(
        resource_jump_target("Stream", &format!("{arn}/consumer/c1:1"), ServiceType::DynamoDb).is_none(),
        "a consumer isn't a stream"
    );

    app.lazy.ddb_kinesis.apply(T.into(), Ok(Vec::new()));
    assert!(has(&app.get_detail_lines(), "", "None — changes go to no Kinesis stream"));
}

#[tokio::test]
async fn insights_covers_the_table_and_every_index() {
    let (mut app, _) = open(table(), DdbTableDetailSection::Insights).await;
    assert!(matches!(app.lazy.ddb_insights.get(T), Some(Lazy::Loading)));
    app.lazy.ddb_insights.apply(
        T.into(),
        Ok(vec![
            DdbInsights { index: None, status: "ENABLED".into(), mode: "THROTTLED_KEYS".into() },
            DdbInsights { index: Some("dropped-index".into()), status: "DISABLING".into(), mode: String::new() },
        ]),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "Table", "ENABLED  ·  throttled keys only"), "{body:#?}");
    assert!(has(&body, "  by-customer", "DISABLED"), "an index with no entry never had it: {body:#?}");
    assert!(has(&body, "  dropped-index", "DISABLING"), "{body:#?}");

    app.lazy.ddb_insights.apply(T.into(), Err("AccessDeniedException: no".into()));
    assert!(app.get_detail_lines().iter().any(|(k, _)| k.contains("⚠ AccessDeniedException")));
}

#[tokio::test]
async fn policy_is_pretty_printed_or_says_there_is_none() {
    let (mut app, _) = open(table(), DdbTableDetailSection::Policy).await;
    assert!(matches!(app.lazy.ddb_policy.get(T), Some(Lazy::Loading)));
    app.lazy.ddb_policy.apply(T.into(), Ok(Some(r#"{"Version":"2012-10-17","Statement":[]}"#.into())));
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k == "   \"Version\": \"2012-10-17\","), "{body:#?}");

    app.lazy.ddb_policy.apply(T.into(), Ok(None));
    assert!(has(&app.get_detail_lines(), "", "No resource-based policy — IAM policies alone decide access"));
}

// ── Exports and replica auto scaling (#403) ─────────────────────────────────

fn global(t: &mut DdbTable) {
    t.replicas = vec![DdbReplica {
        region: "us-east-2".into(),
        status: "ACTIVE".into(),
        detail: String::new(),
        table_class: "STANDARD".into(),
    }];
}

#[tokio::test]
async fn exports_lists_export_and_import_jobs_and_each_half_fails_alone() {
    let (mut app, body) = open(table(), DdbTableDetailSection::Exports).await;
    assert!(matches!(app.lazy.ddb_jobs.get(T), Some(Lazy::Loading)), "entering Exports fetches");
    assert!(matches!(app.lazy.ddb_pitr.get(T), Some(Lazy::Loading)), "and PITR, which an export needs");
    assert!(body.iter().any(|(_, v)| v == "Loading…"), "{body:#?}");

    app.lazy.ddb_jobs.apply(
        T.into(),
        Ok(DdbJobs {
            exports: Ok(vec![DdbExport {
                arn: "arn:aws:dynamodb:us-east-1:123456789012:table/orders/export/01".into(),
                status: "FAILED".into(),
                kind: "INCREMENTAL_EXPORT".into(),
                destination: "s3://lake/orders/".into(),
                window: Some("2026-12-01 00:00:00 → 2026-12-02 00:00:00".into()),
                started: Some("2026-12-02 01:00:00".into()),
                failure: "S3NoSuchBucket: The bucket does not exist".into(),
                ..Default::default()
            }]),
            imports: Err("AccessDenied: not allowed".into()),
            more_exports: true,
            more_imports: false,
        }),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "Incremental export  ·  2026-12-02 01:00:00", ""), "{body:#?}");
    assert!(has(&body, "Window", "2026-12-01 00:00:00 → 2026-12-02 00:00:00"), "{body:#?}");
    assert!(has(&body, "Destination", "s3://lake/orders/"), "{body:#?}");
    assert!(has(&body, "Failure", "⚠ S3NoSuchBucket: The bucket does not exist"), "{body:#?}");
    assert!(has(&body, "", "· first 20 shown"), "{body:#?}");
    assert!(body.iter().any(|(k, _)| k.contains("⚠ AccessDenied")), "the imports error stays inline: {body:#?}");

    // No exports while PITR is off says why.
    app.lazy.ddb_jobs.apply(
        T.into(),
        Ok(DdbJobs { exports: Ok(vec![]), imports: Ok(vec![]), more_exports: false, more_imports: false }),
    );
    app.lazy.ddb_pitr.apply(
        T.into(),
        Ok(DdbPitr { enabled: false, status: "DISABLED".into(), retention_days: None, earliest: None, latest: None }),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "", "No exports — an export needs point-in-time recovery, which is off"), "{body:#?}");
    assert!(has(&body, "", "None — this table wasn't created by an S3 import"), "{body:#?}");
}

#[tokio::test]
async fn capacity_shows_replica_auto_scaling_for_a_provisioned_global_table() {
    let mut t = table();
    t.billing_mode = "PROVISIONED".into();
    t.read_capacity = Some(5);
    t.write_capacity = Some(5);
    global(&mut t);
    let (mut app, body) = open(t, DdbTableDetailSection::Capacity).await;
    assert!(matches!(app.lazy.ddb_autoscaling.get(T), Some(Lazy::Loading)), "entering Capacity fetches");
    assert!(body.iter().any(|(_, v)| v == "Loading…"), "{body:#?}");

    let s = |min, max, target| DdbScaling { min: Some(min), max: Some(max), target: Some(target), ..Default::default() };
    app.lazy.ddb_autoscaling.apply(
        T.into(),
        Ok(vec![DdbReplicaScaling {
            region: "us-east-2".into(),
            status: "ACTIVE".into(),
            read: Some(s(5, 100, 70.0)),
            write: None,
            indexes: vec![("by-customer".into(), Some(s(1, 10, 50.0)), None)],
        }]),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "us-east-2  ·  ACTIVE", ""), "{body:#?}");
    assert!(has(&body, "Read", "5–100 units  ·  target 70% utilisation"), "{body:#?}");
    assert!(has(&body, "Write", "not set — fixed capacity"), "{body:#?}");
    assert!(has(&body, "  by-customer read", "1–10 units  ·  target 50% utilisation"), "{body:#?}");
}

#[tokio::test]
async fn capacity_makes_no_auto_scaling_call_for_an_on_demand_table() {
    // On-demand global table: nothing to scale.
    let mut t = table();
    global(&mut t);
    let (app, body) = open(t, DdbTableDetailSection::Capacity).await;
    assert!(app.lazy.ddb_autoscaling.get(T).is_none());
    assert!(app.lazy.ddb_app_autoscaling.get(T).is_none());
    assert!(!body.iter().any(|(k, _)| k.contains("auto scaling")), "{body:#?}");

    let (app, _) = open(table(), DdbTableDetailSection::Capacity).await;
    assert!(app.lazy.ddb_app_autoscaling.get(T).is_none(), "nor for a single-Region one");
}

#[tokio::test]
async fn capacity_shows_a_single_region_tables_auto_scaling() {
    let mut t = table();
    t.billing_mode = "PROVISIONED".into();
    let (mut app, body) = open(t, DdbTableDetailSection::Capacity).await;
    assert!(app.lazy.ddb_autoscaling.get(T).is_none(), "the replica API is for global tables");
    assert!(matches!(app.lazy.ddb_app_autoscaling.get(T), Some(Lazy::Loading)), "entering Capacity fetches");
    assert!(body.iter().any(|(_, v)| v == "Loading…"), "{body:#?}");

    let s = |min, max, target, notes: &[&str]| DdbScaling {
        min: Some(min),
        max: Some(max),
        disabled: false,
        target,
        notes: notes.iter().map(|n| n.to_string()).collect(),
    };
    app.lazy.ddb_app_autoscaling.apply(
        T.into(),
        Ok(DdbTableScaling {
            read: Some(s(5, 100, Some(70.0), &[])),
            write: None,
            indexes: vec![("by-customer".into(), Some(s(1, 10, Some(50.0), &["scale-in suspended"])), Some(s(2, 20, None, &["policy unknown"])))],
            policy_error: Some("AccessDenied: no".into()),
        }),
    );
    let body = app.get_detail_lines();
    assert!(has(&body, "Read", "5–100 units  ·  target 70% utilisation"), "{body:#?}");
    assert!(has(&body, "Write", "not set — fixed capacity"), "{body:#?}");
    assert!(has(&body, "by-customer read", "1–10 units  ·  target 50% utilisation  ·  scale-in suspended"), "{body:#?}");
    assert!(has(&body, "by-customer write", "2–20 units  ·  policy unknown"), "{body:#?}");
    assert!(body.iter().any(|(k, _)| k.contains("⚠ Scaling policies unavailable: AccessDenied")), "{body:#?}");

    // JSON: index rows sit beside the table's, so Write is always a string.
    let json = crate::export::detail_value_for_test(&body);
    let scaling = &json["Auto scaling"];
    assert_eq!(scaling["Write"], "not set — fixed capacity", "{json:#}");
    assert_eq!(scaling["by-customer write"], "2–20 units  ·  policy unknown", "{json:#}");
    assert!(scaling["content"][0].as_str().is_some_and(|l| l.contains("policies unavailable")), "{json:#}");

    // A denied first call is an error, never "fixed capacity".
    app.lazy.ddb_app_autoscaling.apply(T.into(), Err("AccessDenied: targets".into()));
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k.contains("⚠ AccessDenied: targets")), "{body:#?}");
    assert!(!body.iter().any(|(_, v)| v.contains("fixed capacity")), "{body:#?}");
}
