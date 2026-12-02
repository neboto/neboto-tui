//! Opening an in-pane view from the list focuses the detail pane, so it must
//! also fire the Overview's on-enter hook — otherwise closing the view shows
//! a spinner for a fetch that never started (Lambda's Concurrency row after
//! `t` → `Esc`).

use super::*;
use crate::aws::services::lambda::LambdaFunction;

const ARN: &str = "arn:aws:lambda:us-east-1:123456789012:function:orders";

fn func() -> Box<dyn Resource> {
    Box::new(LambdaFunction::from_sdk(
        &aws_sdk_lambda::types::FunctionConfiguration::builder()
            .function_name("orders")
            .function_arn(ARN)
            .build(),
    ))
}

#[tokio::test]
async fn views_opened_from_the_list_start_the_overview_fetches() {
    for view in ['t', 'W', 'U'] {
        let (mut app, tx, _rx) = test_app().await;
        select_mock(&mut app, ServiceType::Lambda, func());
        app.details_focused = false;
        // Upper-case letters arrive with SHIFT, as a terminal sends them.
        let m = if view.is_ascii_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
        app.handle_key(KeyEvent::new(KeyCode::Char(view), m), &tx).await.unwrap();
        assert!(app.details_focused, "{view} focuses the pane");
        app.handle_key(key(KeyCode::Esc), &tx).await.unwrap();
        assert!(
            app.lazy.lambda_concurrency.get(ARN).is_some(),
            "{view} → Esc left the Overview's concurrency fetch unstarted"
        );
    }
}
