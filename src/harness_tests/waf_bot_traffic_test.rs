//! #352: a web ACL's Bots section — the top paths bots hit, which bots, and
//! each bot category's top paths — from `GetTopPathStatisticsByTraffic`.

use super::*;
use crate::aws::services::waf::*;
use crate::lazy::Lazy;
use aws_sdk_wafv2::operation::get_top_path_statistics_by_traffic::GetTopPathStatisticsByTrafficOutput;
use aws_sdk_wafv2::types::{BotStatistics, FilterSource, PathStatistics};

const ID: &str = "acl-0001";

fn acl() -> WafWebAcl {
    WafWebAcl {
        id: ID.into(),
        name: "storefront".into(),
        arn: format!("arn:aws:wafv2:us-east-1:123456789012:regional/webacl/storefront/{ID}"),
        description: String::new(),
        scope: "REGIONAL".into(),
    }
}

fn bot(name: &str, n: i64, pct: f64) -> BotStatistics {
    BotStatistics::builder().bot_name(name).request_count(n).percentage(pct).build().unwrap()
}

fn path(p: &str, n: i64, pct: f64, bots: Vec<BotStatistics>, category: Option<&str>) -> PathStatistics {
    let mut b = PathStatistics::builder().path(p).request_count(n).percentage(pct).set_top_bots(Some(bots));
    if let Some(c) = category {
        b = b.source(FilterSource::builder().bot_category(c).build());
    }
    b.build().unwrap()
}

fn output(more: bool) -> GetTopPathStatisticsByTrafficOutput {
    let mut b = GetTopPathStatisticsByTrafficOutput::builder()
        .total_request_count(2_000_000)
        .path_statistics(path("/docs/", 500_000, 25.0, vec![bot("gptbot", 100_000, 20.0), bot("claudebot", 50_000, 10.0)], None))
        .path_statistics(path("/a/very/long/path/that/goes/on/and/on/and/on", 1_000, 0.05, vec![], None))
        // Grouped by category, in the API's order.
        .top_categories(path("/docs/", 380_000, 19.0, vec![], Some("ai")))
        .top_categories(path("/api/", 100_000, 5.0, vec![], Some("search_engine")))
        .top_categories(path("/blog/", 270_000, 13.5, vec![], Some("ai")));
    if more {
        b = b.next_marker("m1");
    }
    b.build().unwrap()
}

fn bots_body(app: &mut crate::app::App, tx: &tokio::sync::mpsc::UnboundedSender<crate::event::Event>) -> Vec<(String, String)> {
    app.set_detail_section(WafWebAclDetailSection::Bots as usize, tx);
    app.get_detail_lines()
}

#[tokio::test]
async fn bots_lists_paths_with_their_bots_and_categories_with_their_paths() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Waf, Box::new(acl()));
    app.details_focused = true;
    let body = bots_body(&mut app, &tx);
    assert!(matches!(app.lazy.waf_bot_traffic.get(ID), Some(Lazy::Loading)), "entering Bots fetches it");
    assert!(body.contains(&("Bots".to_string(), "Loading…".to_string())), "{body:#?}");

    app.lazy.waf_bot_traffic.apply(ID.to_string(), Ok(WafBotTraffic::from_sdk(&output(false))));
    let body = app.get_detail_lines();
    assert!(body.contains(&("Requests".to_string(), "2.0M from bots".to_string())), "{body:#?}");
    assert!(
        body.contains(&("ai".to_string(), "/docs/ 19.0% · /blog/ 13.5%".to_string())),
        "a category's paths are one row, even when the API splits them: {body:#?}"
    );
    assert!(body.contains(&("search_engine".to_string(), "/api/ 5.0%".to_string())), "{body:#?}");
    let docs = body.iter().map(|(k, _)| k).find(|k| k.trim_start().starts_with("/docs/")).expect("docs row");
    assert!(docs.contains("500.0K") && docs.contains("25.0%") && docs.ends_with("gptbot 20% · claudebot 10%"), "{docs}");
    assert!(body.iter().any(|(k, _)| k.contains("/a/very/long/path/that/…")), "long paths are cut: {body:#?}");
    assert!(!body.iter().any(|(k, _)| k.contains("console's AI traffic dashboard")), "no more-note on one page");

    app.lazy.waf_bot_traffic.apply(ID.to_string(), Ok(WafBotTraffic::from_sdk(&output(true))));
    assert!(app.get_detail_lines().iter().any(|(k, _)| k.contains("console's AI traffic dashboard has the rest")));
}

#[tokio::test]
async fn a_plan_without_it_explains_instead_of_erroring() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Waf, Box::new(acl()));
    app.details_focused = true;
    bots_body(&mut app, &tx);
    app.lazy.waf_bot_traffic.apply(ID.to_string(), Ok(WafBotTraffic::NotInPlan));
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(_, v)| v.contains("isn't in this web ACL's CloudFront pricing plan")), "{body:#?}");
    assert!(!body.iter().any(|(k, _)| k.contains('⚠')), "{body:#?}");

    // Any other failure stays inline.
    app.lazy.waf_bot_traffic.apply(ID.to_string(), Err("AccessDeniedException: no".into()));
    assert!(app.get_detail_lines().iter().any(|(k, _)| k.contains("⚠ AccessDeniedException")));
}

#[tokio::test]
async fn no_bot_traffic_says_so() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Waf, Box::new(acl()));
    app.details_focused = true;
    bots_body(&mut app, &tx);
    let empty = GetTopPathStatisticsByTrafficOutput::builder()
        .total_request_count(0)
        .set_path_statistics(Some(Vec::new()))
        .build()
        .unwrap();
    app.lazy.waf_bot_traffic.apply(ID.to_string(), Ok(WafBotTraffic::from_sdk(&empty)));
    let body = app.get_detail_lines();
    assert!(body.contains(&(String::new(), "No bot traffic in the last 7 days".to_string())), "{body:#?}");
    assert!(!body.iter().any(|(k, _)| k.starts_with("Top Paths")), "{body:#?}");
}
