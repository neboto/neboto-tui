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
