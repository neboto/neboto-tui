//! `d` on a Lambda function or layer: the download menu opens from either
//! pane and any section, lists versions lazily, steps between them, offers
//! "with layers" only when there are some, and saves functions and layers
//! in separate trees under the download dir.

use super::*;
use crate::app::LambdaView;
use crate::aws::services::lambda::{LambdaDetailSection, LambdaFunction, LambdaLayer, LambdaLayerVersion, LambdaQualifier};
use crate::lazy::Lazy;

const ARN: &str = "arn:aws:lambda:us-east-1:123456789012:function:orders";

fn func() -> Box<dyn Resource> {
    Box::new(LambdaFunction::from_sdk(
        &aws_sdk_lambda::types::FunctionConfiguration::builder()
            .function_name("orders")
            .function_arn(ARN)
            .build(),
    ))
}

async fn press(app: &mut App, tx: &mpsc::UnboundedSender<Event>, code: KeyCode) {
    app.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)), tx).await.unwrap();
}

fn screen_of(app: &App) -> String {
    let backend = TestBackend::new(140, 40);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
    let buf = terminal.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn d_opens_the_menu_from_the_list_and_any_section() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Lambda, func());

    press(&mut app, &tx, KeyCode::Char('d')).await;
    let menu = app.lambda_download.as_ref().expect("d in the list pane opens the menu");
    assert_eq!(menu.name(), "orders");
    assert!(matches!(app.lazy.lambda_qualifiers.get(ARN), Some(Lazy::Loading)), "versions load on open");
    let screen = screen_of(&app);
    for needle in ["Download · orders", "$LATEST", "Extract and open", "Save .zip"] {
        assert!(screen.contains(needle), "missing {needle:?} in:\n{screen}");
    }
    press(&mut app, &tx, KeyCode::Esc).await;
    assert!(app.lambda_download.is_none());

    // Not just the Code section any more.
    app.details_focused = true;
    app.set_detail_section(LambdaDetailSection::Triggers as usize, &tx);
    press(&mut app, &tx, KeyCode::Char('d')).await;
    assert!(app.lambda_download.is_some(), "d on Triggers opens it too");
    press(&mut app, &tx, KeyCode::Esc).await;

    // `gd` in the detail pane is still its own chord.
    press(&mut app, &tx, KeyCode::Char('g')).await;
    press(&mut app, &tx, KeyCode::Char('d')).await;
    assert!(app.lambda_download.is_none(), "gd isn't a download");
}

#[tokio::test]
async fn the_version_line_steps_through_aliases_and_versions() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Lambda, func());
    press(&mut app, &tx, KeyCode::Char('d')).await;
    app.lazy.lambda_qualifiers.apply(
        ARN.to_string(),
        Ok(vec![
            LambdaQualifier { qualifier: "live".into(), label: "live → v7".into() },
            LambdaQualifier { qualifier: "7".into(), label: "v7 · 2026-11-30".into() },
        ]),
    );
    press(&mut app, &tx, KeyCode::Right).await;
    let screen = screen_of(&app);
    assert!(screen.contains("live → v7") && screen.contains("2 of 3"), "{screen}");
    press(&mut app, &tx, KeyCode::Left).await;
    press(&mut app, &tx, KeyCode::Left).await;
    assert!(screen_of(&app).contains("v7 · 2026-11-30"), "← wraps to the oldest entry");
}

#[tokio::test]
async fn downloads_are_kept_apart_by_account_and_region() {
    let (mut app, _tx, _rx) = test_app().await;
    app.download_dir = Some("/tmp/neboto-dl".into());
    app.account_id = Some("123456789012".into());
    assert_eq!(
        app.lambda_code_dir("orders"),
        std::path::Path::new("/tmp/neboto-dl/lambda/123456789012").join(app.current_region.as_str()).join("orders")
    );
}

const LAYER: &str = "arn:aws:lambda:us-east-1:123456789012:layer:utils";

fn layer() -> Box<dyn Resource> {
    Box::new(LambdaLayer::from_sdk(
        &aws_sdk_lambda::types::LayersListItem::builder()
            .layer_name("utils")
            .layer_arn(LAYER)
            .latest_matching_version(
                aws_sdk_lambda::types::LayerVersionsListItem::builder()
                    .version(3)
                    .layer_version_arn(format!("{LAYER}:3"))
                    .build(),
            )
            .build(),
    ))
}

fn version(v: i64) -> LambdaLayerVersion {
    LambdaLayerVersion {
        version: v,
        arn: format!("{LAYER}:{v}"),
        description: String::new(),
        created: format!("2026-11-0{v}T10:00:00Z"),
        runtimes: vec![],
        architectures: vec![],
        license: String::new(),
    }
}

#[tokio::test]
async fn d_on_a_layer_downloads_one_of_its_versions() {
    let (mut app, tx, _rx) = test_app().await;
    app.lambda_view = LambdaView::Layers;
    select_mock(&mut app, ServiceType::Lambda, layer());
    press(&mut app, &tx, KeyCode::Char('d')).await;
    assert!(app.lambda_download.is_some(), "d on a layer opens the menu");
    assert!(matches!(app.lazy.lambda_layer_versions.get(LAYER), Some(Lazy::Loading)));
    // Before the list arrives, the row's own latest version is on offer.
    let screen = screen_of(&app);
    for needle in ["Download layer · utils", "v3", "loading versions…", "open the folder in $EDITOR"] {
        assert!(screen.contains(needle), "missing {needle:?} in:\n{screen}");
    }
    assert!(!screen.contains("with layers"), "{screen}");

    app.lazy.lambda_layer_versions.apply(LAYER.to_string(), Ok(vec![version(3), version(2), version(1)]));
    press(&mut app, &tx, KeyCode::Right).await;
    let screen = screen_of(&app);
    assert!(screen.contains("v2 · 2026-11-02") && screen.contains("2 of 3"), "{screen}");

    app.download_dir = Some("/tmp/neboto-dl".into());
    assert_eq!(
        app.lambda_layer_dir("123456789012", "utils"),
        std::path::Path::new("/tmp/neboto-dl/lambda-layers/123456789012").join(app.current_region.as_str()).join("utils")
    );
}

#[tokio::test]
async fn a_function_with_layers_offers_them() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(
        &mut app,
        ServiceType::Lambda,
        Box::new(LambdaFunction::from_sdk(
            &aws_sdk_lambda::types::FunctionConfiguration::builder()
                .function_name("orders")
                .function_arn(ARN)
                .layers(aws_sdk_lambda::types::Layer::builder().arn(format!("{LAYER}:3")).build())
                .build(),
        )),
    );
    press(&mut app, &tx, KeyCode::Char('d')).await;
    let screen = screen_of(&app);
    assert!(screen.contains("Extract with layers") && screen.contains("its 1 layer,"), "{screen}");
}
