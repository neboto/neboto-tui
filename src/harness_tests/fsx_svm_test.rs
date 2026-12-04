//! FSx SVMs: the sub-tab, its Volumes from sibling rows, and the jumps
//! between SVMs, volumes and file systems.

use super::*;
use crate::app::{FsxView, JumpView};
use crate::aws::services::fsx::{FsxSnapshot, FsxSvm, FsxVolume};
use std::collections::HashMap;

fn svm() -> FsxSvm {
    FsxSvm {
        svm_id: "svm-0aaa".to_string(),
        name: "prod".to_string(),
        arn: String::new(),
        file_system_id: "fs-0bbb".to_string(),
        lifecycle: "CREATED".to_string(),
        subtype: "DEFAULT".to_string(),
        root_volume_security_style: "UNIX".to_string(),
        uuid: String::new(),
        creation_time: String::new(),
        transition_reason: String::new(),
        endpoint_rows: vec![("NFS IPs".to_string(), "10.0.1.20".to_string())],
        ad_rows: Vec::new(),
        tags: HashMap::new(),
    }
}

fn volume(id: &str, name: &str, svm_id: &str) -> FsxVolume {
    FsxVolume {
        volume_id: id.to_string(),
        name: name.to_string(),
        file_system_id: "fs-0bbb".to_string(),
        volume_type: "ONTAP".to_string(),
        lifecycle: "CREATED".to_string(),
        size_bytes: 0,
        path: format!("/{name}"),
        svm_id: svm_id.to_string(),
        notes: Vec::new(),
        config_rows: Vec::new(),
        used_bytes: None,
        utilization_pct: None,
        tags: HashMap::new(),
    }
}

#[test]
fn fsx_ids_jump_to_their_sub_tab() {
    use crate::ui::widgets::details_pane::resource_jump_target;
    let t = resource_jump_target("SVM", "svm-0aaa", ServiceType::Fsx).expect("svm");
    assert!(matches!(t.view, JumpView::Fsx(FsxView::Svms)));
    let t = resource_jump_target("data", "fsvol-0ccc · /data · CREATED", ServiceType::Fsx).expect("volume");
    assert_eq!(t.id, "fsvol-0ccc");
    assert!(matches!(t.view, JumpView::Fsx(FsxView::Volumes)));
    let t = resource_jump_target("nightly", "fsvolsnap-0eee · 2026-12-01 · AVAILABLE", ServiceType::Fsx).expect("snapshot");
    assert_eq!(t.id, "fsvolsnap-0eee");
    assert!(matches!(t.view, JumpView::Fsx(FsxView::Snapshots)), "not the fsvol- arm");
    let t = resource_jump_target("/ns1", "s3://lake/raw · dra-0fff", ServiceType::Fsx).expect("data repo");
    assert_eq!(t.id, "dra-0fff", "the association, not the S3 bucket");
    assert!(matches!(t.view, JumpView::Fsx(FsxView::DataRepos)));
    // The pane's own Repository row still goes to the bucket.
    let t = resource_jump_target("Repository", "s3://lake/raw", ServiceType::Fsx).expect("bucket");
    assert_eq!(t.service, ServiceType::S3);
    let t = resource_jump_target("File System", "fs-0bbb", ServiceType::Fsx).expect("file system");
    assert!(matches!(t.view, JumpView::Fsx(FsxView::FileSystems)));
    // EFS ids are `fs-…` too: outside FSx, it isn't ours to claim.
    assert!(!matches!(
        resource_jump_target("File System", "fs-0bbb", ServiceType::Efs).map(|t| t.view),
        Some(JumpView::Fsx(_))
    ));
}

#[tokio::test]
async fn an_svm_lists_its_own_volumes_and_enter_opens_one() {
    let (mut app, tx, _rx) = test_app().await;
    select_mock(&mut app, ServiceType::Fsx, Box::new(svm()));
    app.resources = vec![
        Box::new(svm()),
        Box::new(volume("fsvol-0ccc", "data", "svm-0aaa")),
        Box::new(volume("fsvol-0ddd", "other", "svm-0zzz")),
    ];
    app.fsx_view = FsxView::Svms;
    app.update_search();
    app.selected_index = Some(0);
    app.details_focused = true;
    app.reset_detail_section_to_default(&tx);
    app.handle_event(Event::Key(key(KeyCode::Char('2'))), &tx).await.unwrap();

    let rows = app.get_detail_lines_filtered();
    assert!(rows.iter().any(|(k, _)| k == "data"), "its volume: {rows:?}");
    assert!(!rows.iter().any(|(k, _)| k == "other"), "not another SVM's: {rows:?}");

    let row = rows.iter().position(|(k, _)| k == "data").unwrap();
    app.details_selected_index = Some(row);
    app.handle_event(Event::Key(key(KeyCode::Enter)), &tx).await.unwrap();
    assert_eq!(app.fsx_view, FsxView::Volumes);
    assert_eq!(
        app.get_selected_resource().map(|r| r.id().to_string()).as_deref(),
        Some("fsvol-0ccc")
    );
}

fn snapshot(id: &str, volume_id: &str, secs: i64) -> FsxSnapshot {
    FsxSnapshot {
        snapshot_id: id.to_string(),
        name: id.to_string(),
        arn: String::new(),
        volume_id: volume_id.to_string(),
        lifecycle: "AVAILABLE".to_string(),
        creation_time: String::new(),
        created_secs: secs,
        transition_reason: String::new(),
        admin_actions: Vec::new(),
        tags: HashMap::new(),
    }
}

#[tokio::test]
async fn a_volume_lists_its_own_snapshots_newest_first() {
    let (mut app, tx, _rx) = test_app().await;
    let mut vol = volume("fsvol-0ccc", "data", "");
    vol.volume_type = "OPENZFS".to_string();
    select_mock(&mut app, ServiceType::Fsx, Box::new(vol.clone()));
    app.resources = vec![
        Box::new(vol),
        Box::new(snapshot("fsvolsnap-old", "fsvol-0ccc", 100)),
        Box::new(snapshot("fsvolsnap-new", "fsvol-0ccc", 200)),
        Box::new(snapshot("fsvolsnap-elsewhere", "fsvol-0zzz", 300)),
    ];
    app.fsx_view = FsxView::Volumes;
    app.update_search();
    app.selected_index = Some(0);
    app.details_focused = true;
    app.reset_detail_section_to_default(&tx);
    app.handle_event(Event::Key(key(KeyCode::Char('3'))), &tx).await.unwrap();

    let names: Vec<String> = app.get_detail_lines_filtered().into_iter().map(|(k, _)| k).collect();
    assert_eq!(names, vec!["fsvolsnap-new", "fsvolsnap-old"]);
}
