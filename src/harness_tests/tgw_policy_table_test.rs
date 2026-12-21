//! #461: a TGW policy table (policy-based routing) lists its rules in
//! evaluation order and the attachments it steers; each rule's route table
//! and each attachment jump; an attachment's pane says a policy table picks
//! its route table first.

use super::*;
use crate::app::{JumpView, TgwView};
use crate::aws::services::transit_gateway::*;
use crate::lazy::Lazy;
use crate::ui::widgets::details_pane::resource_jump_target;

const TGW: &str = "tgw-0aaaaaaaaaaaaaaa1";
const PTB: &str = "tgw-ptb-0aaaaaaaaaaaaaaa1";
const ATT: &str = "tgw-attach-0aaaaaaaaaaaaaaa1";
const RT_INSPECT: &str = "tgw-rtb-0aaaaaaaaaaaaaaa1";
const RT_DIRECT: &str = "tgw-rtb-0bbbbbbbbbbbbbbb2";

fn has(body: &[(String, String)], k: &str, v: &str) -> bool {
    body.iter().any(|(bk, bv)| bk == k && bv == v)
}

fn table(associations: std::result::Result<Vec<TgwPolicyAssociation>, String>) -> TgwPolicyTable {
    TgwPolicyTable::from_sdk(
        &aws_sdk_ec2::types::TransitGatewayPolicyTable::builder()
            .transit_gateway_policy_table_id(PTB)
            .transit_gateway_id(TGW)
            .state(aws_sdk_ec2::types::TransitGatewayPolicyTableState::Available)
            .build(),
        associations,
    )
}

fn assoc() -> TgwPolicyAssociation {
    TgwPolicyAssociation {
        attachment_id: ATT.into(),
        resource_id: "vpc-0app".into(),
        resource_type: "vpc".into(),
        state: "associated".into(),
    }
}

fn rule(number: &str, dst_ports: &str, proto: &str, target: &str) -> TgwPolicyRule {
    TgwPolicyRule::from_sdk(
        &aws_sdk_ec2::types::TransitGatewayPolicyTableEntry::builder()
            .policy_rule_number(number)
            .policy_rule(
                aws_sdk_ec2::types::TransitGatewayPolicyRule::builder()
                    .source_cidr_block("10.0.0.0/16")
                    .destination_cidr_block("0.0.0.0/0")
                    .destination_port_range(dst_ports)
                    .protocol(proto)
                    .build(),
            )
            .target_route_table_id(target)
            .state(aws_sdk_ec2::types::TransitGatewayPolicyTableEntryState::Active)
            .build(),
    )
}

#[tokio::test]
async fn rules_read_in_order_and_jump_to_their_route_table() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::TransitGateway, Box::new(table(Ok(vec![assoc()]))));
    app.details_focused = true;
    app.reset_detail_section_to_default(&tx);
    assert!(matches!(app.lazy.tgw_policy_rules.get(PTB), Some(Lazy::Loading)), "the Overview fetches the rules");
    let body = app.get_detail_lines();
    assert!(has(&body, "Associations", "1 attachment (1 vpc) — its rules pick their route table"), "{body:#?}");
    assert!(has(&body, "Rules", "Loading…"), "{body:#?}");

    // Out of order from the API, and numbered as strings: 10 sorts after 2.
    let mut rules = vec![rule("10", "", "", RT_DIRECT), rule("2", "443", "6", RT_INSPECT)];
    sort_policy_rules(&mut rules);
    app.lazy.tgw_policy_rules.apply(PTB.to_string(), Ok(rules));
    let body = app.get_detail_lines();
    assert!(has(&body, "Rules", "2 → 2 route tables"), "{body:#?}");
    let lines: Vec<&String> = body.iter().map(|(k, _)| k).filter(|k| k.contains("tgw-rtb-")).collect();
    assert_eq!(lines.len(), 2, "{body:#?}");
    assert!(lines[0].starts_with("  2 ") && lines[0].contains("10.0.0.0/16 to 0.0.0.0/0:443") && lines[0].contains(" tcp "), "{lines:#?}");
    assert!(lines[1].starts_with("  10 ") && lines[1].contains("10.0.0.0/16 to 0.0.0.0/0 ") && lines[1].contains(" any "), "unset fields match anything: {lines:#?}");

    // ⏎ on a rule goes to the route table it names, not the gateway.
    let t = resource_jump_target(lines[0], "", ServiceType::TransitGateway).expect("rule jumps");
    assert_eq!(t.id, RT_INSPECT);
    assert!(matches!(t.view, JumpView::Tgw(TgwView::RouteTables)));
    // A policy table id lands on its own tab, not the gateways'.
    let t = resource_jump_target("Policy Table", PTB, ServiceType::TransitGateway).expect("ptb jumps");
    assert!(matches!(t.view, JumpView::Tgw(TgwView::PolicyTables)));
}

#[tokio::test]
async fn a_failed_association_fetch_stays_inline() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::TransitGateway, Box::new(table(Err("UnauthorizedOperation: denied".into()))));
    app.details_focused = true;
    app.set_detail_section(TgwPolicyTableDetailSection::Associations as usize, &tx);
    let body = app.get_detail_lines();
    assert!(body.iter().any(|(k, _)| k.contains("⚠ UnauthorizedOperation")), "{body:#?}");
    assert_eq!(app.resources[0].list_summary().as_deref(), Some(TGW), "no count when it's unknown");
}

#[tokio::test]
async fn an_attachment_says_a_policy_table_steers_it() {
    let (mut app, tx, _rx) = test_app().await;
    let att = TgwAttachment::from_sdk(
        &aws_sdk_ec2::types::TransitGatewayAttachment::builder()
            .transit_gateway_attachment_id(ATT)
            .transit_gateway_id(TGW)
            .resource_type(aws_sdk_ec2::types::TransitGatewayAttachmentResourceType::Vpc)
            .resource_id("vpc-0app")
            .build(),
    );
    select_mock(&mut app, ServiceType::TransitGateway, Box::new(att));
    app.resources.push(Box::new(table(Ok(vec![assoc()]))));
    app.details_focused = true;
    app.reset_detail_section_to_default(&tx);
    let row = ("Policy Table".to_string(), format!("{PTB} — its rules pick the route table"));
    let body = app.get_detail_lines();
    assert!(body.contains(&row), "{body:#?}");
    // It has a policy table instead of a route table, so it doesn't claim
    // its traffic matches no table.
    assert!(!body.iter().any(|(k, _)| k == "Route Table"), "{body:#?}");
    app.set_detail_section(TgwAttachmentDetailSection::Association as usize, &tx);
    let body = app.get_detail_lines();
    assert!(body.contains(&row), "{body:#?}");
    assert!(!body.iter().any(|(_, v)| v.contains("Not associated")), "{body:#?}");

    // Not associated with either: no Policy Table row, and the no-table note.
    app.resources[1] = Box::new(table(Ok(Vec::new())));
    app.set_detail_section(TgwAttachmentDetailSection::Overview as usize, &tx);
    let body = app.get_detail_lines();
    assert!(!body.iter().any(|(k, _)| k == "Policy Table"), "{body:#?}");
    assert!(has(&body, "Route Table", "none — traffic from it matches no table"), "{body:#?}");
}

#[tokio::test]
async fn key_4_opens_the_policy_tables_tab() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::TransitGateway, Box::new(table(Ok(Vec::new()))));
    app.handle_key(key(KeyCode::Char('4')), &tx).await.unwrap();
    assert_eq!(app.tgw_view, TgwView::PolicyTables);
    assert_eq!(app.filtered_resources, vec![0], "the table is listed there");
}
