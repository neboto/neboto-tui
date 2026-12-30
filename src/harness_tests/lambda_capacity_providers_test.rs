//! Lambda Capacity Providers tab (#483): sub-tab keys, the jumps between a
//! function and the provider it runs on, and what a denied list call does.

use super::*;
use crate::app::LambdaView;
use crate::aws::services::lambda::{
    CapacityProviderFunctionVersion, LambdaCapacityProvider, LambdaFunction, LambdaService,
};
use aws_sdk_lambda::types as t;

const PROVIDER: &str = "arn:aws:lambda:us-east-1:123456789012:capacity-provider:steady";

fn provider() -> LambdaCapacityProvider {
    LambdaCapacityProvider::from_sdk(
        &t::CapacityProvider::builder()
            .capacity_provider_arn(PROVIDER)
            .state(t::CapacityProviderState::Active)
            .vpc_config(
                t::CapacityProviderVpcConfig::builder()
                    .subnet_ids("subnet-0aaa")
                    .security_group_ids("sg-0bbb")
                    .build()
                    .unwrap(),
            )
            .build()
            .unwrap(),
    )
}

fn func(name: &str, provider: Option<&str>) -> LambdaFunction {
    let mut b = t::FunctionConfiguration::builder()
        .function_name(name)
        .function_arn(format!("arn:aws:lambda:us-east-1:123456789012:function:{name}"));
    if let Some(p) = provider {
        b = b.capacity_provider_config(
            t::CapacityProviderConfig::builder()
                .lambda_managed_instances_capacity_provider_config(
                    t::LambdaManagedInstancesCapacityProviderConfig::builder()
                        .capacity_provider_arn(p)
                        .per_execution_environment_max_concurrency(16)
                        .build()
                        .unwrap(),
                )
                .build(),
        );
    }
    LambdaFunction::from_sdk(&b.build())
}

fn load(app: &mut App, view: LambdaView) {
    select_mock(app, ServiceType::Lambda, Box::new(provider()));
    app.resources =
        vec![Box::new(func("plain", None)), Box::new(func("enrich", Some(PROVIDER))), Box::new(provider())];
    app.lambda_view = view;
    app.update_search();
    app.selected_index = Some(0);
}

/// Focus the pane, put the cursor on the row and press Enter.
async fn enter_on(app: &mut App, tx: &tokio::sync::mpsc::UnboundedSender<Event>, k: &str, v: &str) {
    app.details_focused = true;
    let rows = app.get_detail_lines();
    let at = rows.iter().position(|(a, b)| a == k && b == v);
    app.details_selected_index = Some(at.unwrap_or_else(|| panic!("no {k}: {v} row in {rows:?}")));
    app.handle_event(Event::Key(key(KeyCode::Enter)), tx).await.unwrap();
}

#[tokio::test]
async fn sub_tab_keys_cycle_both_ways() {
    let (mut app, tx, _rx) = test_app().await;
    load(&mut app, LambdaView::Functions);
    use LambdaView::*;
    for (code, want) in [
        (KeyCode::Char('3'), CapacityProviders),
        (KeyCode::Tab, Functions),
        (KeyCode::BackTab, CapacityProviders),
        (KeyCode::BackTab, Layers),
        (KeyCode::BackTab, Functions),
    ] {
        app.handle_event(Event::Key(key(code)), &tx).await.unwrap();
        assert_eq!(app.lambda_view, want, "after {code:?}");
    }
}

#[tokio::test]
async fn a_function_jumps_to_its_provider() {
    let (mut app, tx, _rx) = test_app().await;
    load(&mut app, LambdaView::Functions);
    app.selected_index = Some(1);
    app.reset_detail_section_to_default(&tx);
    // Exports nest rows under the group header above them.
    let rows = app.get_detail_lines();
    let at = |k: &str| rows.iter().position(|(a, _)| a == k).unwrap_or_else(|| panic!("no {k} row"));
    let group = at("Managed Instances ($LATEST)");
    for k in ["Handler", "IAM Role", "Log Group", "VPC"] {
        assert!(at(k) < group, "{k} would move under the group in JSON");
    }
    // Read as a function ARN this would look for one called
    // "capacity-provider".
    enter_on(&mut app, &tx, "Capacity Provider", PROVIDER).await;
    assert_eq!(app.lambda_view, LambdaView::CapacityProviders);
    assert_eq!(app.get_selected_resource().unwrap().id(), PROVIDER);
}

#[tokio::test]
async fn a_provider_lists_each_function_once_and_jumps_to_it() {
    let (mut app, tx, _rx) = test_app().await;
    load(&mut app, LambdaView::CapacityProviders);
    app.details_focused = true;
    app.set_detail_section(1, &tx);
    let f = "arn:aws:lambda:us-east-1:123456789012:function:enrich";
    app.lazy.lambda_capacity_provider_functions.apply(
        PROVIDER.to_string(),
        Ok(vec![
            CapacityProviderFunctionVersion::new(&format!("{f}:7"), "Active"),
            CapacityProviderFunctionVersion::new(&format!("{f}:6"), "Failed"),
        ]),
    );
    let rows = app.get_detail_lines();
    let has = |k: &str, v: &str| rows.iter().filter(|(a, b)| a == k && b == v).count();
    assert_eq!(has("Function", "enrich"), 1, "{rows:?}");
    assert_eq!(has("  Version 7", "✓ Active"), 1);
    assert_eq!(has("  Version 6", "✗ Failed"), 1);

    enter_on(&mut app, &tx, "Function", "enrich").await;
    assert_eq!(app.lambda_view, LambdaView::Functions);
    assert_eq!(app.get_selected_resource().unwrap().name(), "enrich");
}

#[tokio::test]
async fn the_lenses_see_a_providers_network() {
    let (mut app, _tx, _rx) = test_app().await;
    load(&mut app, LambdaView::CapacityProviders);
    assert!(app.supports_access_lens(), "N");
    let refs = provider().references();
    for want in ["subnet-0aaa", "sg-0bbb"] {
        assert!(refs.iter().any(|(_, v)| v == want), "U can't find {want}: {refs:?}");
    }
}

/// Answers `ListFunctions` and `ListLayers` with empty lists and denies
/// `ListCapacityProviders`, as an account with an older read policy does.
#[tokio::test]
async fn a_denied_provider_list_is_silent() {
    use aws_smithy_runtime_api::client::http::{
        http_client_fn, HttpConnector, HttpConnectorFuture, SharedHttpConnector,
    };
    use aws_smithy_runtime_api::client::orchestrator::{HttpRequest, HttpResponse};
    use aws_smithy_types::body::SdkBody;

    #[derive(Debug)]
    struct Deny;
    impl HttpConnector for Deny {
        fn call(&self, req: HttpRequest) -> HttpConnectorFuture {
            let denied = req.uri().contains("/capacity-providers");
            let (status, body) = if denied { (403, r#"{"Message":"not authorized"}"#) } else { (200, "{}") };
            let mut resp = HttpResponse::new(status.try_into().unwrap(), SdkBody::from(body));
            if denied {
                resp.headers_mut().insert("x-amzn-errortype", "AccessDeniedException");
            }
            HttpConnectorFuture::ready(Ok(resp))
        }
    }

    let client = aws_sdk_lambda::Client::from_conf(
        aws_sdk_lambda::Config::builder()
            .behavior_version(aws_config::BehaviorVersion::latest())
            .region(aws_config::Region::new("us-east-1"))
            .credentials_provider(aws_sdk_ec2::config::Credentials::new("t", "t", None, None, "t"))
            .http_client(http_client_fn(|_, _| SharedHttpConnector::new(Deny)))
            .build(),
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    use crate::aws::service::AwsService;
    LambdaService::from_client(client).list_resources_streaming(tx, ServiceType::Lambda).await.unwrap();
    let mut finished = false;
    while let Ok(e) = rx.try_recv() {
        match e {
            Event::ResourceLoadWarning { warning, .. } => panic!("warned: {warning}"),
            Event::ResourceLoadError { error, .. } => panic!("failed: {error}"),
            Event::ResourcesFullyLoaded { .. } => finished = true,
            _ => {}
        }
    }
    assert!(finished);
}
