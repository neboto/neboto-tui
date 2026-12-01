//! `d` on a Lambda function: the download menu opens from either pane and
//! any section, lists versions lazily, steps between them, and saves under
//! `<download dir>/lambda/<account>/<region>/<function>`.

use super::*;
use crate::aws::services::lambda::{LambdaDetailSection, LambdaFunction, LambdaQualifier};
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
    assert_eq!(menu.function_name, "orders");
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
