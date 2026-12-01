//! `Ctrl-Y` copies a `neboto open …` link to where you are: the resource,
//! from the list, the detail pane and the charts, and not while typing.

use super::*;
use crate::aws::services::ec2::Ec2Instance;

fn ec2_rows(app: &mut App, ids: &[&str]) {
    app.current_service = Some(ServiceType::EC2);
    app.resources = ids
        .iter()
        .map(|id| -> Box<dyn Resource> {
            Box::new(Ec2Instance::from_sdk(&aws_sdk_ec2::types::Instance::builder().instance_id(*id).build()))
        })
        .collect();
    app.filtered_resources = (0..ids.len()).collect();
    app.selected_index = Some(0);
}

fn ctrl_y() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL)
}

async fn send(app: &mut App, tx: &mpsc::UnboundedSender<Event>, k: KeyEvent) {
    app.handle_event(Event::Key(k), tx).await.unwrap();
}

fn copied(app: &App) -> String {
    app.clipboard_last().expect("something was copied").to_string()
}

#[tokio::test]
async fn ctrl_y_links_the_selected_resource() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a", "i-b"]);
    app.selected_index = Some(1);
    send(&mut app, &tx, ctrl_y()).await;
    let link = copied(&app);
    assert!(link.starts_with("neboto -r "), "{link}");
    assert!(link.ends_with(" open ec2 i-b"), "{link}");
}

#[tokio::test]
async fn ctrl_y_in_a_section_names_it() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a"]);
    send(&mut app, &tx, key(KeyCode::Enter)).await;
    assert!(app.details_focused);
    send(&mut app, &tx, key(KeyCode::Char('2'))).await;
    let section = app.active_detail_section_name().expect("a section").to_lowercase();
    send(&mut app, &tx, ctrl_y()).await;
    assert!(copied(&app).ends_with(&format!("open ec2 i-a --section {}", crate::aws::resource::shell_quote(&section))));
}

#[tokio::test]
async fn ctrl_y_over_the_charts_links_them() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a"]);
    send(&mut app, &tx, key(KeyCode::Char('m'))).await;
    assert!(app.metrics_in_pane.is_some());
    send(&mut app, &tx, ctrl_y()).await;
    assert!(copied(&app).contains("open ec2 i-a --charts "), "{}", copied(&app));
    assert!(app.metrics_in_pane.is_some(), "the charts stay open");
}

#[tokio::test]
async fn ctrl_y_while_searching_copies_nothing() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a"]);
    send(&mut app, &tx, key(KeyCode::Char('/'))).await;
    send(&mut app, &tx, ctrl_y()).await;
    assert!(app.clipboard_last().is_none());
}
