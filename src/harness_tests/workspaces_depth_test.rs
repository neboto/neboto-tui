//! WorkSpaces (issue #467): the fields a WorkSpace already carried, the
//! directory's access and identity settings, Pools, images and bundles,
//! IP access groups and aliases, and the jumps between the six tabs.

use super::*;
use crate::app::{JumpView, WorkspacesView};
use crate::aws::services::workspaces::{
    AliasAssociation, ConnectionAlias, Workspace, WorkspaceBundle, WorkspaceDirectory, WorkspaceDetailSection,
    WorkspaceImage, WorkspaceSnapshots, WorkspacesIpGroup, WorkspacesPool, WsAliasDetailSection,
    WsDirectoryDetailSection, WsImageDetailSection, WsPoolDetailSection, WsPoolSession,
};
use crate::lazy::Lazy;
use crate::ui::widgets::details_pane::resource_jump_target;
use aws_sdk_workspaces::types as t;

const DIR: &str = "d-90670b1234";
const IPG: &str = "wsipg-office01";

fn workspace() -> Workspace {
    let w = t::Workspace::builder()
        .workspace_id("ws-abc123def")
        .workspace_name("Finance desk")
        .user_name("jdoe")
        .directory_id(DIR)
        .bundle_id("wsb-custom01")
        .state(t::WorkspaceState::Unhealthy)
        .error_code("ResourceLimitExceeded")
        .error_message("The WorkSpace could not be restarted")
        .ip_address("10.0.1.20")
        .ipv6_address("2600:1f18::20")
        .subnet_id("subnet-0abc")
        .workspace_properties(
            t::WorkspaceProperties::builder()
                .running_mode(t::RunningMode::AutoStop)
                .protocols(t::Protocol::Wsp)
                .protocols(t::Protocol::Pcoip)
                .operating_system_name(t::OperatingSystemName::Windows11)
                .build(),
        )
        .related_workspaces(
            t::RelatedWorkspaceProperties::builder()
                .workspace_id("ws-standby99")
                .region("us-west-2")
                .state(t::WorkspaceState::Stopped)
                .r#type(t::StandbyWorkspaceRelationshipType::Standby)
                .build(),
        )
        .data_replication_settings(
            t::DataReplicationSettings::builder().data_replication(t::DataReplication::PrimaryAsSource).build(),
        )
        .build();
    Workspace::from_sdk(&w, &HashMap::new(), &HashMap::from([(DIR.to_string(), "corp".to_string())]))
}

fn directory(ip_groups: &[&str]) -> WorkspaceDirectory {
    let mut b = t::WorkspaceDirectory::builder()
        .directory_id(DIR)
        .alias("corp")
        .directory_type(t::WorkspaceDirectoryType::AdConnector)
        .state(t::WorkspaceDirectoryState::Registered)
        .registration_code("SLiad+ABC123")
        .workspace_type(t::WorkspaceType::Personal)
        .workspace_access_properties(
            t::WorkspaceAccessProperties::builder()
                .device_type_windows(t::AccessPropertyValue::Allow)
                .device_type_web(t::AccessPropertyValue::Deny)
                .device_type_ios(t::AccessPropertyValue::Allow)
                .build(),
        )
        .selfservice_permissions(
            t::SelfservicePermissions::builder().rebuild_workspace(t::ReconnectEnum::Disabled).build(),
        )
        .saml_properties(t::SamlProperties::builder().status(t::SamlStatusEnum::Enabled).build())
        .microsoft_entra_config(
            t::MicrosoftEntraConfig::builder()
                .tenant_id("tenant-1")
                .application_config_secret_arn("arn:aws:secretsmanager:us-east-1:123456789012:secret:entra-AbCd")
                .build(),
        );
    for g in ip_groups {
        b = b.ip_group_ids(*g);
    }
    WorkspaceDirectory::from_sdk(&b.build())
}

fn ip_group() -> WorkspacesIpGroup {
    WorkspacesIpGroup::from_sdk(
        &t::WorkspacesIpGroup::builder()
            .group_id(IPG)
            .group_name("office")
            .user_rules(t::IpRuleItem::builder().ip_rule("203.0.113.0/24").rule_desc("HQ").build())
            .user_rules(t::IpRuleItem::builder().ip_rule("198.51.100.7/32").build())
            .build(),
    )
}

fn body(app: &mut App, tx: &tokio::sync::mpsc::UnboundedSender<crate::event::Event>, idx: usize) -> Vec<(String, String)> {
    app.set_detail_section(idx, tx);
    app.get_detail_lines()
}

fn has(rows: &[(String, String)], k: &str, v: &str) -> bool {
    rows.iter().any(|(rk, rv)| rk.trim() == k && rv == v)
}

fn select(app: &mut App, resources: Vec<Box<dyn Resource>>) {
    let first = resources[0].clone_box();
    select_mock(app, ServiceType::Workspaces, first);
    app.resources = resources;
    app.filtered_resources = vec![0];
    app.selected_index = Some(0);
}

#[tokio::test]
async fn a_workspace_says_why_it_is_unhealthy_and_where_its_standby_is() {
    let (mut app, tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(workspace())]);
    let rows = body(&mut app, &tx, WorkspaceDetailSection::Overview as usize);
    assert!(has(&rows, "Error", "✗ ResourceLimitExceeded: The WorkSpace could not be restarted"), "{rows:#?}");
    assert!(has(&rows, "Name", "Finance desk"), "{rows:#?}");
    assert!(has(&rows, "Protocols", "WSP, PCOIP"), "{rows:#?}");
    assert!(has(&rows, "Operating System", "WINDOWS_11"), "{rows:#?}");
    assert!(has(&rows, "IPv6 Address", "2600:1f18::20"), "{rows:#?}");
    assert!(has(&rows, "Data Replication", "PRIMARY_AS_SOURCE"), "{rows:#?}");
    assert!(has(&rows, "Standby", "ws-standby99  ·  us-west-2  ·  STOPPED"), "{rows:#?}");

    // A healthy, single-Region one has neither block.
    let plain = Workspace::from_sdk(
        &t::Workspace::builder().workspace_id("ws-plain").build(),
        &HashMap::new(),
        &HashMap::new(),
    );
    select(&mut app, vec![Box::new(plain)]);
    let rows = body(&mut app, &tx, 0);
    assert!(!rows.iter().any(|(k, _)| k == "Error" || k == "Resilience"), "{rows:#?}");
}

#[tokio::test]
async fn snapshots_fetch_on_entry_and_list_restore_and_rebuild_points() {
    let (mut app, tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(workspace())]);
    app.details_focused = true;
    body(&mut app, &tx, WorkspaceDetailSection::Snapshots as usize);
    assert!(matches!(app.lazy.workspace_snapshots.get("ws-abc123def"), Some(Lazy::Loading)));
    app.lazy.workspace_snapshots.apply(
        "ws-abc123def".into(),
        Ok(WorkspaceSnapshots { restore: vec!["2026-12-21 10:00".into()], rebuild: vec![] }),
    );
    let rows = app.get_detail_lines();
    assert!(rows.iter().any(|(k, _)| k == "Restore points (1)"), "{rows:#?}");
    assert!(rows.iter().any(|(k, _)| k.trim() == "2026-12-21 10:00"), "{rows:#?}");
    assert!(rows.iter().any(|(k, _)| k == "Rebuild points (0)"), "{rows:#?}");
}

#[tokio::test]
async fn a_directory_shows_who_can_connect_and_from_where() {
    let (mut app, tx, _rx) = test_app().await;
    // No IP group: anyone, anywhere.
    select(&mut app, vec![Box::new(directory(&[])), Box::new(workspace())]);
    let rows = body(&mut app, &tx, WsDirectoryDetailSection::Overview as usize);
    assert!(has(&rows, "Allowed Devices", "Windows, iOS"), "{rows:#?}");
    assert!(has(&rows, "Denied Devices", "Web"), "{rows:#?}");
    assert!(has(&rows, "IP Access Groups", "⚠ none — clients can connect from any IP address"), "{rows:#?}");
    assert!(has(&rows, "SAML", "✓ ENABLED"), "{rows:#?}");
    assert!(rows.iter().any(|(k, v)| k.contains("jdoe") && v == "ws-abc123def"), "WorkSpaces preview: {rows:#?}");

    // With a group: its rules, read from the listed group.
    select(&mut app, vec![Box::new(directory(&[IPG])), Box::new(ip_group())]);
    let rows = body(&mut app, &tx, 0);
    assert!(has(&rows, "IP Access Groups", "1 group, 2 rules — 2 Access"), "{rows:#?}");
    let rows = body(&mut app, &tx, WsDirectoryDetailSection::Access as usize);
    assert!(has(&rows, "office", IPG), "{rows:#?}");
    assert!(has(&rows, "203.0.113.0/24", "HQ"), "{rows:#?}");
    assert!(has(&rows, "198.51.100.7/32", "—"), "a rule with no description: {rows:#?}");
    assert!(has(&rows, "Web", "✗ DENY"), "{rows:#?}");

    // The Entra secret is a reference, shown and never resolved.
    let rows = body(&mut app, &tx, WsDirectoryDetailSection::Identity as usize);
    assert!(
        has(&rows, "App Config Secret", "arn:aws:secretsmanager:us-east-1:123456789012:secret:entra-AbCd"),
        "{rows:#?}"
    );

    // Settings: self-service from the directory, client properties fetched.
    app.details_focused = true;
    let rows = body(&mut app, &tx, WsDirectoryDetailSection::Settings as usize);
    assert!(has(&rows, "Rebuild", "✗ DISABLED"), "{rows:#?}");
    assert!(matches!(app.lazy.ws_client_properties.get(DIR), Some(Lazy::Loading)));
}

#[tokio::test]
async fn an_unused_ip_group_says_it_restricts_nothing() {
    let (mut app, tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(ip_group())]);
    let rows = body(&mut app, &tx, 0);
    assert!(has(&rows, "Used By", "⚠ no directory — these rules restrict nothing"), "{rows:#?}");
    assert!(has(&rows, "198.51.100.7/32", "—"), "{rows:#?}");

    select(&mut app, vec![Box::new(ip_group()), Box::new(directory(&[IPG]))]);
    let rows = body(&mut app, &tx, 0);
    assert!(has(&rows, "Used By", "1 directory — 2 Directories"), "{rows:#?}");
}

#[tokio::test]
async fn a_pool_shows_capacity_and_fetches_its_sessions() {
    let (mut app, tx, _rx) = test_app().await;
    let pool = WorkspacesPool {
        id: "wspool-abc".into(),
        name: "call-centre".into(),
        state: "RUNNING".into(),
        directory_id: DIR.into(),
        capacity: Some((10, 8, 3, 5)),
        max_user_duration_s: Some(5400),
        ..Default::default()
    };
    select(&mut app, vec![Box::new(pool), Box::new(directory(&[]))]);
    let rows = body(&mut app, &tx, WsPoolDetailSection::Overview as usize);
    assert!(has(&rows, "Active Sessions", "3"), "{rows:#?}");
    assert!(has(&rows, "Max Session", "1h 30m"), "{rows:#?}");
    assert!(has(&rows, "Directory", "corp"), "{rows:#?}");
    assert!(has(&rows, "Directory ID", DIR), "{rows:#?}");

    app.details_focused = true;
    body(&mut app, &tx, WsPoolDetailSection::Sessions as usize);
    assert!(matches!(app.lazy.ws_pool_sessions.get("wspool-abc"), Some(Lazy::Loading)));
    app.lazy.ws_pool_sessions.apply(
        "wspool-abc".into(),
        Ok(vec![WsPoolSession {
            session_id: "sess-1".into(),
            user_id: "alice".into(),
            state: Some("CONNECTED".into()),
            ..Default::default()
        }]),
    );
    let rows = app.get_detail_lines();
    assert!(has(&rows, "alice", "CONNECTED"), "{rows:#?}");
}

#[tokio::test]
async fn an_image_lists_its_bundles_and_a_shared_in_one_fetches_no_permissions() {
    let (mut app, tx, _rx) = test_app().await;
    app.account_id = Some("123456789012".into());
    let own = WorkspaceImage {
        id: "wsi-own".into(),
        name: "golden".into(),
        owner_account_id: Some("123456789012".into()),
        ..Default::default()
    };
    let bundle = WorkspaceBundle {
        id: "wsb-custom01".into(),
        name: "golden-bundle".into(),
        image_id: Some("wsi-own".into()),
        compute_type: Some("PERFORMANCE".into()),
        ..Default::default()
    };
    select(&mut app, vec![Box::new(own), Box::new(bundle), Box::new(workspace())]);
    let rows = body(&mut app, &tx, WsImageDetailSection::Overview as usize);
    assert!(rows.iter().any(|(k, v)| k.contains("golden-bundle") && v == "wsb-custom01"), "{rows:#?}");
    app.details_focused = true;
    body(&mut app, &tx, WsImageDetailSection::Sharing as usize);
    assert!(matches!(app.lazy.ws_image_permissions.get("wsi-own"), Some(Lazy::Loading)));

    let shared = WorkspaceImage { id: "wsi-shared".into(), owner_account_id: Some("999999999999".into()), ..Default::default() };
    select(&mut app, vec![Box::new(shared)]);
    app.details_focused = true;
    let rows = body(&mut app, &tx, WsImageDetailSection::Sharing as usize);
    assert!(app.lazy.ws_image_permissions.get("wsi-shared").is_none(), "a shared-in image's shares are the owner's");
    assert!(rows.iter().any(|(_, v)| v.starts_with("Shared with this account by 999999999999")), "{rows:#?}");
}

#[tokio::test]
async fn an_alias_names_its_directory_and_fetches_its_sharing() {
    let (mut app, tx, _rx) = test_app().await;
    let alias = ConnectionAlias {
        id: "wsca-abc".into(),
        connection_string: "desktop.example.com".into(),
        state: "CREATED".into(),
        associations: vec![AliasAssociation {
            resource_id: DIR.into(),
            status: "ASSOCIATED_WITH_OWNER_ACCOUNT".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    select(&mut app, vec![Box::new(alias), Box::new(directory(&[]))]);
    let rows = body(&mut app, &tx, 0);
    assert!(has(&rows, "corp", DIR), "{rows:#?}");
    assert!(has(&rows, "Status", "ASSOCIATED_WITH_OWNER_ACCOUNT"), "{rows:#?}");
    app.details_focused = true;
    body(&mut app, &tx, WsAliasDetailSection::Sharing as usize);
    assert!(matches!(app.lazy.ws_alias_permissions.get("wsca-abc"), Some(Lazy::Loading)));
}

#[tokio::test]
async fn ids_and_arns_jump_between_the_tabs() {
    let (mut app, _tx, _rx) = test_app().await;
    select(&mut app, vec![Box::new(workspace()), Box::new(directory(&[IPG])), Box::new(ip_group())]);
    let t = app.ws_row_jump_target("Directory ID", DIR).expect("directory row");
    assert!(matches!(t.view, JumpView::Workspaces(WorkspacesView::Directories)), "{t:?}");
    // Not listed (an AWS bundle), the WorkSpace's own id, a sentence: nothing.
    assert!(app.ws_row_jump_target("Bundle ID", "wsb-amazon").is_none());
    assert!(app.ws_row_jump_target("WorkSpace ID", "ws-abc123def").is_none());
    assert!(app.ws_row_jump_target("Standby", "ws-standby99  ·  us-west-2").is_none());

    let t = app.ws_row_jump_target("  office", IPG).expect("ip group row");
    assert!(matches!(t.view, JumpView::Workspaces(WorkspacesView::IpGroups)), "{t:?}");

    app.current_service = Some(ServiceType::EC2);
    assert!(app.ws_row_jump_target("Directory ID", DIR).is_none(), "only inside @workspaces");

    for (arn, view, id) in [
        ("arn:aws:workspaces:us-east-1:123456789012:workspace/ws-abc123def", WorkspacesView::Workspaces, "ws-abc123def"),
        ("arn:aws:workspaces:us-east-1:123456789012:workspacespool/wspool-abc", WorkspacesView::Pools, "wspool-abc"),
        ("arn:aws:workspaces:us-east-1:123456789012:workspaceimage/wsi-own", WorkspacesView::Images, "wsi-own"),
        ("arn:aws:workspaces:us-east-1:123456789012:workspaceipgroup/wsipg-office01", WorkspacesView::IpGroups, IPG),
        ("arn:aws:workspaces:us-east-1:123456789012:connectionalias/wsca-abc", WorkspacesView::Aliases, "wsca-abc"),
    ] {
        let t = resource_jump_target("  ARN", arn, ServiceType::Lambda).unwrap_or_else(|| panic!("{arn}"));
        assert_eq!((t.service, t.id.as_str()), (ServiceType::Workspaces, id), "{arn}");
        assert!(matches!(t.view, JumpView::Workspaces(v) if v == view), "{arn}");
    }
}
