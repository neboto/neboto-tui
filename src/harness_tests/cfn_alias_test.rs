//! #462: a CloudFormation stack's alias shows beside its name and finds it
//! in search; `C` keeps the real name.

use super::*;
use crate::aws::services::cloudformation::CfnStack;

fn stack(name: &str, alias: Option<&str>) -> CfnStack {
    let mut b = aws_sdk_cloudformation::types::Stack::builder()
        .stack_id(format!("arn:aws:cloudformation:us-east-1:123456789012:stack/{name}/1"))
        .stack_name(name)
        .stack_status(aws_sdk_cloudformation::types::StackStatus::CreateComplete);
    if let Some(a) = alias {
        b = b.alias_name(a);
    }
    CfnStack::from_sdk(&b.build())
}

fn screen_of(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(160, 30)).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
    let buf = terminal.backend().buffer().clone();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn the_alias_shows_in_the_header_and_overview() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::CloudFormation, Box::new(stack("payments-api-prod", Some("prod-payments-api"))));
    app.focus_details_panel(&tx);
    let body = app.get_detail_lines();
    assert_eq!(body[1], ("Alias".into(), "prod-payments-api".into()), "{body:#?}");
    assert!(screen_of(&app).contains("Alias prod-payments-api"), "{}", screen_of(&app));
    let c = app.resources[0].cli_command().unwrap();
    assert!(c.ends_with("--stack-name payments-api-prod"), "C keeps the real name: {c}");

    select_mock(&mut app, ServiceType::CloudFormation, Box::new(stack("plain", None)));
    app.focus_details_panel(&tx);
    assert!(!app.get_detail_lines().iter().any(|(k, _)| k == "Alias"), "no row without an alias");
}

#[tokio::test]
async fn search_finds_a_stack_by_its_alias() {
    let (mut app, _tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::CloudFormation, Box::new(stack("payments-api-prod", Some("prod-payments-api"))));
    app.resources.push(Box::new(stack("orders-api-prod", None)));
    app.search_query = "prod-payments".into();
    app.update_search();
    let names: Vec<_> = app.filtered_resources.iter().map(|&i| app.resources[i].name().to_string()).collect();
    assert_eq!(names, vec!["payments-api-prod"]);
}
