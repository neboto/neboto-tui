//! AWS Context (issue #475): what a denied list, a review window, a working
//! copy and a restricted change read as, what is never shown, and the jumps.

use super::*;
use crate::app::{BedrockView, ContextView, GlueView, JumpView, RedshiftView};
use crate::aws::client::AwsClients;
use crate::aws::services::context::*;
use crate::ui::widgets::details_pane::resource_jump_target;
use aws_sdk_context::types as t;
use aws_smithy_types::DateTime;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn context() -> AgentContext {
    AgentContext::from_sdk(
        &t::AgentContextSummary::builder()
            .id("ctx-1")
            .arn("arn:aws:context:us-east-1:123456789012:agent-context/ctx-1")
            .name("storefront")
            .status(t::AgentContextStatus::Active)
            .updated_at(DateTime::from_secs(0))
            .build()
            .unwrap(),
    )
}

fn proposal(expires: Option<i64>, acl: t::AccessControl) -> ContextProposal {
    ContextProposal::from_sdk(
        &t::CurationProposalSummary::builder()
            .id("prop-1")
            .agent_context_id("ctx-1")
            .change_set_id("cs-1")
            .title("Add 'orders'")
            .revision_id("r")
            .status(t::CurationProposalStatus::PendingReview)
            .access_control(acl)
            .set_expires_at(expires.map(DateTime::from_secs))
            .created_at(DateTime::from_secs(0))
            .updated_at(DateTime::from_secs(0))
            .build()
            .unwrap(),
        "storefront",
    )
}

fn policy() -> ContextPolicy {
    ContextPolicy::from_sdk(
        &t::CurationPolicySummary::builder()
            .id("cp-1")
            .arn("arn:aws:context:us-east-1:123456789012:curation-policy/cp-1")
            .name("review")
            .last_published_version("2")
            .revision_id("r")
            .status(t::CurationPolicyStatus::Active)
            .created_at(DateTime::from_secs(0))
            .updated_at(DateTime::from_secs(0))
            .build()
            .unwrap(),
    )
}

fn select(app: &mut App, resources: Vec<Box<dyn Resource>>) {
    select_mock(app, ServiceType::Context, resources[0].clone_box());
    app.resources = resources;
    app.detail_section_idx = 0;
}

fn value<'a>(rows: &'a [(String, String)], k: &str) -> &'a str {
    rows.iter().find(|(rk, _)| rk.trim() == k).map(|(_, v)| v.as_str()).unwrap_or_else(|| panic!("no {k}: {rows:#?}"))
}

fn has(rows: &[(String, String)], what: &str) -> bool {
    rows.iter().any(|(k, v)| k.contains(what) || v.contains(what))
}

#[tokio::test]
async fn proposals_that_could_not_be_read_are_never_none() {
    let (mut app, _tx, _rx) = test_app().await;
    let mut c = context();
    c.proposals = Listed::Failed("AccessDeniedException: no".into());
    c.policies = Err("AccessDeniedException: no".into());
    c.detail_error = Some("AccessDeniedException: no".into());
    assert_eq!(c.list_summary().as_deref(), Some("proposals unreadable"));
    select(&mut app, vec![Box::new(c)]);
    let rows = app.get_detail_lines();
    assert_eq!(value(&rows, "Curation Proposals"), "⚠ AccessDeniedException: no");
    // Settings that couldn't be read aren't "not set up".
    assert!(!rows.iter().any(|(k, _)| k == "Trace Analysis"), "{rows:#?}");
    for s in [AgentContextSection::Connections, AgentContextSection::Ontologies, AgentContextSection::Curation] {
        app.detail_section_idx = s as usize;
        let rows = app.get_detail_lines();
        assert!(has(&rows, "AccessDenied") && !has(&rows, "None"), "{rows:#?}");
    }
    // …and the empty Curation tab says so too.
    app.context_view = ContextView::Curation;
    app.update_search();
    assert!(app.filtered_resources.is_empty());
    let screen = screen_of(&app);
    assert!(screen.contains("Couldn't read curation proposals"), "{screen}");
}

fn screen_of(app: &App) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|f| crate::render_app(app, f)).unwrap();
    terminal.backend().to_string()
}

#[tokio::test]
async fn a_pending_proposal_says_when_aws_will_reject_it() {
    let (mut app, _tx, _rx) = test_app().await;
    let p = proposal(Some(now() + 6 * 3600 + 60), t::AccessControl::NoAcl);
    assert_eq!(p.list_summary().as_deref(), Some("auto-rejects in 6h · storefront"));
    let mut c = context();
    c.pending = 1;
    c.next_auto_reject = p.expires_secs;
    assert_eq!(c.pending_text(), "⚠ 1 waiting for review · next auto-rejects in 6h");
    // The cap drops the oldest, which close first.
    c.proposals = Listed::Read { more: true };
    assert_eq!(c.pending_text(), "⚠ 1+ waiting for review · next auto-rejects in 6h or sooner");
    select(&mut app, vec![Box::new(p)]);
    let rows = app.get_detail_lines();
    assert!(value(&rows, "Review Window").starts_with("auto-rejects in 6h ("), "{rows:#?}");
    assert!(has(&rows, "accept or reject"));

    select(&mut app, vec![Box::new(proposal(None, t::AccessControl::NoAcl))]);
    assert_eq!(value(&app.get_detail_lines(), "Review Window"), "no limit");
}

#[tokio::test]
async fn a_policys_rules_are_the_published_ones() {
    let (mut app, _tx, _rx) = test_app().await;
    let detail = |enforced: Option<std::result::Result<&str, String>>, working: &str| ContextPolicyDetail {
        description: None,
        working: working.to_string(),
        working_auto_reject: Some(14 * 86_400),
        enforced: enforced.map(|e| {
            e.map(|rules| EnforcedPolicy { rules: rules.to_string(), auto_reject: Some(30 * 86_400) })
        }),
    };
    select(&mut app, vec![Box::new(policy())]);
    app.lazy.context_policy.apply("cp-1".into(), Ok(detail(Some(Ok("permit(a);")), "permit(b);")));
    assert!(value(&app.get_detail_lines(), "Working Copy").contains("aren't enforced"));
    // The window too: the list's own value can be the working copy's.
    assert_eq!(value(&app.get_detail_lines(), "Auto-reject After"), "30d without a decision");
    app.detail_section_idx = ContextPolicySection::Rules as usize;
    let rows = app.get_detail_lines();
    let at = |s: &str| rows.iter().position(|(k, _)| k.contains(s)).unwrap_or_else(|| panic!("no {s}: {rows:#?}"));
    assert!(at("Enforced (version 2)") < at("permit(a);"));
    assert!(at("permit(a);") < at("Working copy (not enforced)"));
    assert!(at("Working copy (not enforced)") < at("permit(b);"));
    assert!(policy().cli_command().unwrap().ends_with("--curation-policy-version 2"));

    // The enforced version unreadable: never stand the working copy in for it.
    app.lazy.context_policy = Default::default();
    app.lazy.context_policy.apply("cp-1".into(), Ok(detail(Some(Err("AccessDenied".into())), "permit(b);")));
    let rows = app.get_detail_lines();
    assert!(has(&rows, "AccessDenied") && has(&rows, "Working copy (not enforced)"), "{rows:#?}");
}

#[tokio::test]
async fn a_change_shows_names_but_never_the_values() {
    let secret = "30 days from delivery";
    let op = t::ChangeSetOperation::Put(
        t::PutOperation::builder()
            .entity(t::Entity::NodeId("~operations/0".into()))
            .properties("nodeType", t::AnyValue::StringValue("Rule".into()))
            .properties("nodeName", t::AnyValue::StringValue("refund window".into()))
            .properties("description", t::AnyValue::StringValue(secret.into()))
            .build()
            .unwrap(),
    );
    let op = ContextOperation::from_sdk(&op);
    assert_eq!((op.verb, op.target.as_str()), ("put", "node Rule \"refund window\""));
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(proposal(None, t::AccessControl::NoAcl))]);
    app.detail_section_idx = ContextProposalSection::Changes as usize;
    app.lazy.context_operations.apply("cs-1".into(), Ok((vec![op], false)));
    let rows = app.get_detail_lines();
    assert!(has(&rows, "description") && !has(&rows, secret), "{rows:#?}");
}

#[tokio::test]
async fn a_restricted_change_explains_the_denial() {
    let (mut app, _tx, _rx) = test_app().await;
    for (acl, explained) in [(t::AccessControl::AclRestricted, true), (t::AccessControl::NoAcl, false)] {
        select(&mut app, vec![Box::new(proposal(None, acl))]);
        app.detail_section_idx = ContextProposalSection::Changes as usize;
        app.lazy.context_operations = Default::default();
        app.lazy.context_operations.apply("cs-1".into(), Err("AccessDeniedException".into()));
        assert_eq!(has(&app.get_detail_lines(), "this change is restricted"), explained);
    }
}

#[tokio::test]
async fn rows_jump_to_the_data_source_and_to_siblings() {
    let jump = |v: &str| resource_jump_target("Data Source", v, ServiceType::Context);
    let t = jump("arn:aws:bedrock:us-east-1:1:knowledge-base/KB1").unwrap();
    assert!(matches!(t.view, JumpView::Bedrock(BedrockView::KnowledgeBases)) && t.id == "KB1");
    let t = jump("arn:aws:glue:us-east-1:1:connection/wh").unwrap();
    assert!(matches!(t.view, JumpView::Glue(GlueView::Connections)) && t.id == "wh");
    let ns = "arn:aws:redshift:us-east-1:1:namespace:abc";
    let t = jump(ns).unwrap();
    assert!(matches!(t.view, JumpView::Redshift(RedshiftView::Clusters)) && t.id == ns);
    let ns = "arn:aws:redshift-serverless:us-east-1:1:namespace/abc";
    assert!(matches!(jump(ns).unwrap().view, JumpView::Redshift(RedshiftView::Workgroups)));
    // The whole catalog is no row, and AWS's own ontologies are never listed.
    assert!(jump("arn:aws:glue:us-east-1:1:catalog").is_none());
    assert!(jump("arn:aws:context:us-east-1::ontology/data").is_none());
    let t = jump("arn:aws:context:us-east-1:1:agent-context/ctx-1/task/task-1").unwrap();
    assert!(matches!(t.view, JumpView::Context(ContextView::Tasks)) && t.id == "task-1");

    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(proposal(None, t::AccessControl::NoAcl)), Box::new(context()), Box::new(policy())]);
    let t = app.context_row_jump_target("Agent Context ID", "ctx-1").expect("its agent context");
    assert!(matches!(t.view, JumpView::Context(ContextView::AgentContexts)));
    let t = app.context_row_jump_target("  Ontology", "review (cp-1)").expect("the id in brackets");
    assert!(matches!(t.view, JumpView::Context(ContextView::Curation)) && t.id == "cp-1");
    assert!(app.context_row_jump_target("Proposal ID", "prop-1").is_none(), "never to itself");
    assert!(app.context_row_jump_target("Change Set ID", "cs-gone").is_none(), "not listed");
    let t = app.context_row_jump_target("  Glue Database", "orders_lake").unwrap();
    assert!(matches!(t.view, JumpView::Glue(GlueView::Databases)));
}

/// A region AWS doesn't offer it in says where it is.
#[tokio::test]
async fn an_unsupported_region_says_where_the_service_is() {
    let (mut app, _tx, _rx) = test_app().await;
    app.current_service = Some(ServiceType::Context);
    app.resources.clear();
    app.filtered_resources.clear();
    app.selected_index = None;
    app.loading = false;
    app.current_region = crate::aws::region::Region::EuCentral1;
    let screen = screen_of(&app);
    let offered = app.aws_clients.current_endpoint().is_some();
    assert_eq!(screen.contains("isn't offered in eu-central-1"), !offered, "{screen}");
}

/// Every call through the real client, against the demo account.
#[tokio::test]
async fn the_demo_account_loads_and_every_section_settles() {
    let clients = AwsClients::new_demo_for_test().await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let svc = ContextService::new(&clients);
    crate::aws::service::AwsService::list_resources_streaming(&svc, tx, ServiceType::Context).await.unwrap();
    let mut all: Vec<Box<dyn Resource>> = Vec::new();
    while let Ok(e) = rx.try_recv() {
        match e {
            Event::ResourcesPartiallyLoaded { resources, .. } => all.extend(resources),
            Event::ResourceLoadWarning { warning, .. } => panic!("{warning}"),
            Event::ResourceLoadError { error, .. } => panic!("{error}"),
            _ => {}
        }
    }
    let count = |ty: &str| all.iter().filter(|r| r.resource_type() == ty).count();
    assert_eq!(
        [AGENT_CONTEXT_TYPE, CONNECTION_TYPE, ONTOLOGY_TYPE, INDUCTION_TYPE, PROPOSAL_TYPE, POLICY_TYPE, CHANGE_SET_TYPE, TASK_TYPE]
            .map(count),
        [1, 3, 2, 1, 2, 1, 4, 2]
    );
    let c = all.iter().find_map(|r| r.as_any().downcast_ref::<AgentContext>()).unwrap();
    assert_eq!((c.pending, c.mappings.len()), (2, 3));
    assert!(c.pending_text().contains("auto-rejects in 6h"), "{}", c.pending_text());
    // The one closing soonest is listed first.
    let first = all.iter().find_map(|r| r.as_any().downcast_ref::<ContextProposal>()).unwrap();
    assert_eq!(first.id, "prop-a41");

    let cx = || clients.context_client();
    // No policy attached is an answer, not an error.
    assert_eq!(fetch_context_resource_policy(cx(), c.arn.clone()).await, Ok(None));
    let p = fetch_context_policy(cx(), "cp-51f0d7".into(), Some("2".into())).await.unwrap();
    assert!(p.unpublished_changes(), "{p:?}");
    let (ops, _) = fetch_context_operations(cx(), c.id.clone(), "cs-1c9e".into()).await.unwrap();
    assert_eq!(ops.len(), 2);
    assert!(fetch_context_operations(cx(), c.id.clone(), "cs-2d4f".into()).await.unwrap_err().contains("not allowed"));
    let w = fetch_context_connection(cx(), "conn-9b02ce".into()).await.unwrap();
    assert_eq!(w.failure.as_ref().unwrap().0, "GLUE_CONNECTION_UNAVAILABLE");
    assert_eq!(w.glue.len(), 1);
    let d = fetch_context_decided(cx(), c.id.clone(), c.name.clone()).await.unwrap();
    let rejected = &d.by_status.iter().find(|(s, _)| s == "REJECTED").unwrap().1;
    assert_eq!(rejected.as_ref().unwrap().0[0].status_reason.as_deref(), Some("request expired"));
    assert_eq!(fetch_context_task(cx(), c.id.clone(), "task-7c8".into()).await.unwrap().ontologies[0].0, "ont-2e6c10");
    assert_eq!(fetch_context_ontology(cx(), "ont-73d9b4".into()).await.unwrap().issues.len(), 1);
    assert_eq!(fetch_context_induction(cx(), "oi-88ab31".into()).await.unwrap().documents.len(), 1);
    assert_eq!(fetch_context_proposal(cx(), c.id.clone(), "prop-a41".into()).await.unwrap(), ["cp-51f0d7"]);
    assert_eq!(fetch_context_tags(cx(), c.arn.clone()).await.unwrap().len(), 2);
}
