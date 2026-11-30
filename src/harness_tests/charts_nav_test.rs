//! Open `m` charts don't trap you: `⌫` / `Ctrl-O` / `Ctrl-F` and `` ` ``
//! walk history over them, `h` / `←` close them and go to the list, and a
//! left click outside them closes them and then does what it would.

use super::*;
use crate::app::NavLens;
use crate::aws::services::ec2::Ec2Instance;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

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

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

async fn send(app: &mut App, tx: &mpsc::UnboundedSender<Event>, k: KeyEvent) {
    app.handle_event(Event::Key(k), tx).await.unwrap();
}

fn draw(app: &App) {
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
}

fn selected_id(app: &App) -> Option<String> {
    app.pending_jump.clone().or_else(|| app.get_selected_resource().map(|r| r.id().to_string()))
}

/// A → jump → B, charts open on B. Back leaves them (recording B with them
/// open); forward comes back to B with the charts again.
#[tokio::test]
async fn back_leaves_the_charts_and_forward_reopens_them() {
    for back in [key(KeyCode::Backspace), ctrl('o')] {
        let (mut app, tx, _rx) = test_app().await;
        ec2_rows(&mut app, &["i-a", "i-b"]);
        app.record_location();
        app.selected_index = Some(1);
        send(&mut app, &tx, key(KeyCode::Char('m'))).await;
        assert!(app.metrics_in_pane.is_some());

        send(&mut app, &tx, back).await;
        assert!(app.metrics_in_pane.is_none(), "{back:?} left the charts");
        assert_eq!(selected_id(&app).as_deref(), Some("i-a"));
        let ahead = &app.nav_history[app.nav_forward_index().expect("B is ahead")];
        assert_eq!(ahead.selected_id.as_deref(), Some("i-b"));
        assert!(matches!(ahead.lens, Some(NavLens::Metrics { .. })), "B was recorded with its charts");

        send(&mut app, &tx, ctrl('f')).await;
        assert_eq!(selected_id(&app).as_deref(), Some("i-b"));
        assert!(app.metrics_in_pane.is_some(), "forward reopened the charts");
    }
}

/// With nowhere to go back to, the charts stay as they were.
#[tokio::test]
async fn back_with_no_history_keeps_the_charts() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a"]);
    send(&mut app, &tx, key(KeyCode::Char('m'))).await;
    send(&mut app, &tx, key(KeyCode::Backspace)).await;
    assert!(app.metrics_in_pane.is_some());
}

#[tokio::test]
async fn backtick_opens_the_jump_list_over_the_charts() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a", "i-b"]);
    app.record_location();
    app.selected_index = Some(1);
    send(&mut app, &tx, key(KeyCode::Char('m'))).await;
    send(&mut app, &tx, key(KeyCode::Char('`'))).await;
    assert!(app.jump_list_visible);
    // Picking the entry goes there, and the charts close with the move.
    send(&mut app, &tx, key(KeyCode::Enter)).await;
    assert!(app.metrics_in_pane.is_none());
    assert_eq!(selected_id(&app).as_deref(), Some("i-a"));
}

#[tokio::test]
async fn h_and_left_close_the_charts_and_focus_the_list() {
    for code in [KeyCode::Char('h'), KeyCode::Left] {
        let (mut app, tx, _rx) = test_app().await;
        ec2_rows(&mut app, &["i-a"]);
        send(&mut app, &tx, key(KeyCode::Char('m'))).await;
        assert!(app.details_focused);
        send(&mut app, &tx, key(code)).await;
        assert!(app.metrics_in_pane.is_none(), "{code:?}");
        assert!(!app.details_focused, "{code:?}");
    }
}

/// A click on a list row closes the charts and selects that row; a click
/// inside the charts leaves them open.
#[tokio::test]
async fn a_click_outside_the_charts_closes_them_and_acts() {
    let (mut app, tx, _rx) = test_app().await;
    ec2_rows(&mut app, &["i-a", "i-b"]);
    app.selected_index = Some(1);
    send(&mut app, &tx, key(KeyCode::Char('m'))).await;
    draw(&app);
    let charts = app.popup_hits.borrow().charts.expect("the charts record their rect");
    let click = |at: (u16, u16)| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: at.0,
            row: at.1,
            modifiers: KeyModifiers::NONE,
        })
    };
    app.handle_event(click((charts.x + 2, charts.y + 2)), &tx).await.unwrap();
    assert!(app.metrics_in_pane.is_some(), "a click inside keeps them");

    draw(&app);
    let list = app.mouse_geom.get().list_area.expect("the list is drawn beside the charts");
    app.handle_event(click((list.x + 3, list.y + 1)), &tx).await.unwrap();
    assert!(app.metrics_in_pane.is_none());
    assert!(!app.details_focused);
    assert_eq!(app.selected_index, Some(0), "the click selected the row");
}
