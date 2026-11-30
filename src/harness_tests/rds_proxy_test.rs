//! RDS Proxy depth (#228): list-time tags, the additional endpoints, the
//! proxy ARN jump and the `Tracked Cluster` row.

use super::*;
use crate::app::{JumpView, RdsView};
use crate::aws::services::rds::{
    attach_proxy_endpoints, RdsParamGroup, RdsProxy, RdsProxyDetailSection, RdsProxyEndpoint, RDS_PROXY_SECTIONS,
};
use crate::aws::tags::TagIndex;
use crate::ui::widgets::details_pane::resource_jump_target;

const PROXY_ARN: &str = "arn:aws:rds:us-east-1:123456789012:db-proxy:prx-0abc123def4567890";

fn proxy() -> RdsProxy {
    RdsProxy::from_sdk(
        &aws_sdk_rds::types::DbProxy::builder()
            .db_proxy_name("orders-proxy")
            .db_proxy_arn(PROXY_ARN)
            .engine_family("POSTGRESQL")
            .status(aws_sdk_rds::types::DbProxyStatus::Available)
            .vpc_id("vpc-0app")
            .vpc_security_group_ids("sg-0proxy")
            .endpoint("orders-proxy.proxy-x.us-east-1.rds.amazonaws.com")
            .build(),
    )
}

fn endpoint(name: &str, proxy: &str, vpc: &str, sgs: &[&str], default: bool) -> RdsProxyEndpoint {
    RdsProxyEndpoint {
        name: name.into(),
        proxy_name: proxy.into(),
        status: "available".into(),
        endpoint: Some(format!("{name}.endpoint.proxy-x.us-east-1.rds.amazonaws.com")),
        target_role: Some(if default { "READ_WRITE" } else { "READ_ONLY" }.into()),
        vpc_id: Some(vpc.into()),
        subnet_ids: vec!["subnet-0r1".into()],
        security_group_ids: sgs.iter().map(|s| s.to_string()).collect(),
        is_default: default,
        ..Default::default()
    }
}

#[test]
fn endpoints_attach_by_proxy_name_and_add_their_security_groups() {
    let mut proxies = vec![proxy()];
    attach_proxy_endpoints(
        &mut proxies,
        vec![
            endpoint("default", "orders-proxy", "vpc-0app", &["sg-0proxy"], true),
            endpoint("readers", "orders-proxy", "vpc-0analytics", &["sg-0readers", "sg-0proxy"], false),
            endpoint("elsewhere", "other-proxy", "vpc-0app", &["sg-0other"], false),
        ],
    );
    let p = &proxies[0];
    assert_eq!(p.endpoints.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["readers"]);
    // `N` sees the read-only endpoint's group too, once.
    assert_eq!(p.security_group_ids(), vec!["sg-0proxy", "sg-0readers"]);
    assert!(p.search_text().contains("readers.endpoint.proxy-x"));
}

#[tokio::test]
async fn the_endpoints_and_tags_sections_render() {
    let (mut app, _tx, _rx) = test_app().await;
    let mut p = proxy();
    attach_proxy_endpoints(
        std::slice::from_mut(&mut p),
        vec![endpoint("readers", "orders-proxy", "vpc-0analytics", &["sg-0readers"], false)],
    );
    p.tags.insert("team".into(), "payments".into());
    select_mock(&mut app, ServiceType::RDS, Box::new(p));
    app.focus_details_panel(&_tx);

    let overview = app.get_detail_lines();
    assert!(overview.iter().any(|(k, v)| k == "  readers" && v == "read-only"), "{overview:#?}");

    app.detail_section_idx = RdsProxyDetailSection::Endpoints as usize;
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k == "Additional (1)"), "{body:#?}");
    assert!(body.iter().any(|(k, v)| k == "    VPC" && v == "vpc-0analytics"), "{body:#?}");
    assert!(body.iter().any(|(k, _)| k == "    · another VPC than the proxy's"), "{body:#?}");
    assert!(body.iter().any(|(k, v)| k == "    Security Group" && v == "sg-0readers"), "{body:#?}");

    app.detail_section_idx = RdsProxyDetailSection::Tags as usize;
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, v)| k == "team" && v == "payments"), "{body:#?}");
    assert_eq!(RDS_PROXY_SECTIONS.sections.len(), 4);
}

#[tokio::test]
async fn a_failed_endpoint_list_says_so_rather_than_none() {
    let (mut app, tx, _rx) = test_app().await;
    let mut p = proxy();
    p.endpoints_error = Some("AccessDenied: rds:DescribeDBProxyEndpoints".into());
    select_mock(&mut app, ServiceType::RDS, Box::new(p));
    app.focus_details_panel(&tx);
    app.detail_section_idx = RdsProxyDetailSection::Endpoints as usize;
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k.contains("⚠ AccessDenied")), "{body:#?}");
    assert!(!body.iter().any(|(_, v)| v.starts_with("No additional endpoints")));
}

#[test]
fn list_time_tags_reach_proxies_and_groups() {
    let mut idx = TagIndex::default();
    let team: std::collections::HashMap<String, String> = [("team".to_string(), "payments".to_string())].into();
    idx.insert(PROXY_ARN, team.clone());
    let pg_arn = "arn:aws:rds:us-east-1:123456789012:pg:orders-pg";
    idx.insert(pg_arn, team.clone());
    let pg = RdsParamGroup::from_sdk(
        &aws_sdk_rds::types::DbParameterGroup::builder()
            .db_parameter_group_name("orders-pg")
            .db_parameter_group_arn(pg_arn)
            .build(),
    );
    let mut rows: Vec<Box<dyn Resource>> = vec![Box::new(proxy()), Box::new(pg)];
    assert_eq!(idx.apply(&mut rows), 2);
    assert!(rows.iter().all(|r| r.tags() == &team));
}

#[tokio::test]
async fn a_proxy_arn_jumps_to_the_proxy() {
    let t = resource_jump_target("  ARN", PROXY_ARN, ServiceType::Lambda).expect("proxy ARN jumps");
    assert_eq!(t.service, ServiceType::RDS);
    assert!(matches!(t.view, JumpView::Rds(RdsView::Proxies)));

    // End to end: the ARN names `prx-…`, not `orders-proxy`, and still lands.
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::RDS, Box::new(proxy()));
    app.focus_details_panel(&tx);
    let body = app.get_detail_lines();
    let row = body.iter().position(|(k, v)| k == "  ARN" && v == PROXY_ARN).expect("ARN row");
    app.details_selected_index = Some(row);
    assert!(app.trigger_jump(true, &tx));
    assert_eq!(app.pending_jump, None, "resolved");
    assert_eq!(app.get_selected_resource_id().as_deref(), Some("orders-proxy"));
}

#[tokio::test]
async fn a_tracked_cluster_row_jumps_to_clusters() {
    let (mut app, _tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::RDS, Box::new(proxy()));
    let t = app.rds_row_jump_target("    Tracked Cluster", "orders-cluster").expect("Tracked Cluster jumps");
    assert!(matches!(t.view, JumpView::Rds(RdsView::Clusters)));
    assert_eq!(t.id, "orders-cluster");
}
