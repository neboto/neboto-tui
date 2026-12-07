use super::*;

// ── FSx File System split pane ─────────────────────────────────────────────────

/// Rows past this in an FSx file-system group get a `· N more` line.
const FSX_GROUP_CAP: usize = 8;

/// The Endpoints group: how clients and admins reach the file system.
/// Shared by the Overview and Network so the two can't drift.
fn fsx_endpoint_rows(fs: &crate::aws::services::fsx::FsxFileSystem) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if fs.endpoint_rows.is_empty() {
        return rows;
    }
    rows.push((String::new(), String::new()));
    rows.push(("Endpoints".to_string(), String::new()));
    rows.extend(fs.endpoint_rows.iter().cloned());
    if fs.file_system_type == "ONTAP" {
        rows.push((String::new(), "· NFS, SMB and iSCSI endpoints are on each SVM (sub-tab 3)".to_string()));
    }
    rows
}

/// An Updates group over `actions`, capped.
fn fsx_action_rows<'a>(
    title: &str,
    actions: impl Iterator<Item = &'a crate::aws::services::fsx::FsxAdminAction>,
) -> Vec<(String, String)> {
    let all: Vec<_> = actions.collect();
    if all.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![(String::new(), String::new()), (title.to_string(), String::new())];
    for a in all.iter().take(FSX_GROUP_CAP) {
        rows.push((a.kind.clone(), a.summary()));
    }
    if all.len() > FSX_GROUP_CAP {
        rows.push((String::new(), format!("· {} more", all.len() - FSX_GROUP_CAP)));
    }
    rows
}

pub fn fsx_section_lines(
    fs: &crate::aws::services::fsx::FsxFileSystem,
    section: FsxDetailSection,
    volumes: Option<&crate::lazy::Lazy<Vec<crate::aws::services::fsx::FsxVolume>>>,
    backups: Option<&crate::lazy::Lazy<Vec<crate::aws::services::fsx::FsxBackup>>>,
    repos: &[&crate::aws::services::fsx::FsxDataRepo],
) -> Vec<(String, String)> {
    let opt = |k: &str, v: &str, rows: &mut Vec<(String, String)>| {
        if !v.is_empty() {
            rows.push((k.to_string(), v.to_string()));
        }
    };
    match section {
        FsxDetailSection::Volumes => fsx_volumes_lines(volumes),
        FsxDetailSection::Backups => fsx_backups_lines(backups),
        FsxDetailSection::Overview => {
            let mut rows = vec![
                ("File System ID".to_string(), fs.file_system_id.clone()),
                ("Name".to_string(), fs.fs_name.clone()),
                ("ARN".to_string(), fs.arn.clone()),
            ];
            let ty = if fs.type_version.is_empty() {
                fs.file_system_type.clone()
            } else {
                format!("{} {}", fs.file_system_type, fs.type_version)
            };
            rows.push(("Type".to_string(), ty));
            rows.push(("Lifecycle".to_string(), fs.lifecycle.clone()));
            if !fs.failure_details.is_empty() {
                rows.push(("Failure Reason".to_string(), format!("✗ {}", fs.failure_details)));
            }
            opt("Deployment Type", &fs.deployment_type, &mut rows);
            rows.push(("Storage Capacity".to_string(), format!("{} GiB", fs.storage_capacity_gib)));
            rows.push(("Storage Type".to_string(), fs.storage_type.clone()));
            if fs.throughput_mbps > 0 {
                rows.push(("Throughput".to_string(), format!("{} MB/s", fs.throughput_mbps)));
            }
            opt("KMS Key", &fs.kms_key_id, &mut rows);
            rows.push(("Created".to_string(), fs.creation_time.clone()));
            rows.extend(fsx_endpoint_rows(fs));
            rows.extend(fsx_action_rows("Updates in Progress", fs.admin_actions.iter().filter(|a| a.in_flight())));
            if !repos.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push((format!("Data Repositories ({})", repos.len()), String::new()));
                for r in repos.iter().take(FSX_GROUP_CAP) {
                    rows.push(fsx_data_repo_row(r));
                }
                if repos.len() > FSX_GROUP_CAP {
                    rows.push((String::new(), format!("· {} more — Data Repositories tab (5)", repos.len() - FSX_GROUP_CAP)));
                }
            }
            rows
        }
        FsxDetailSection::Network => {
            let mut rows = vec![];
            opt("VPC", &fs.vpc_id, &mut rows);
            rows.extend(fs.network_rows.iter().cloned());
            if !fs.subnet_ids.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Subnets".to_string(), "".to_string()));
                for s in &fs.subnet_ids {
                    rows.push(("  ".to_string(), s.clone()));
                }
            }
            if !fs.network_interface_ids.is_empty() {
                rows.push(("".to_string(), "".to_string()));
                rows.push(("Network Interfaces".to_string(), "".to_string()));
                for eni in &fs.network_interface_ids {
                    rows.push(("  ".to_string(), eni.clone()));
                }
            }
            rows.extend(fsx_endpoint_rows(fs));
            rows
        }
        FsxDetailSection::Configuration => {
            let mut rows = fs.config_rows.clone();
            if rows.is_empty() {
                rows.push((String::new(), "No configuration for this file system type".to_string()));
            }
            rows.extend(fsx_action_rows("Updates", fs.admin_actions.iter()));
            rows
        }
        FsxDetailSection::Tags => tag_rows(&fs.tags),
    }
}

/// Detail body for a selected FSx **volume** resource (Volumes sub-tab):
/// describe info + a live snapshot (used/utilization/latency) fetched lazily.
pub fn fsx_volume_section_lines(
    vol: &crate::aws::services::fsx::FsxVolume,
    section: FsxVolumeDetailSection,
    detail: Option<&crate::lazy::Lazy<crate::aws::services::fsx::FsxVolumeSnapshot>>,
    snapshots: &[&crate::aws::services::fsx::FsxSnapshot],
) -> Vec<(String, String)> {
    use crate::aws::services::efs::fmt_bytes;

    match section {
        FsxVolumeDetailSection::Overview => {
            let mut rows = vec![
                (String::new(), String::new()),
                ("Volume ID".to_string(), vol.volume_id.clone()),
                ("Name".to_string(), vol.name.clone()),
                ("File System".to_string(), vol.file_system_id.clone()),
                ("Type".to_string(), vol.volume_type.clone()),
                ("Lifecycle".to_string(), vol.lifecycle.clone()),
            ];
            if vol.size_bytes > 0 {
                rows.push(("Size".to_string(), fmt_bytes(vol.size_bytes)));
            }
            if !vol.path.is_empty() {
                rows.push(("Path".to_string(), vol.path.clone()));
            }
            if !vol.svm_id.is_empty() {
                rows.push(("SVM".to_string(), vol.svm_id.clone()));
            }
            rows.extend(vol.config_rows.iter().cloned());
            rows
        }
        FsxVolumeDetailSection::Live => {
            let mut rows = vec![(String::new(), String::new())];
            match detail {
                None | Some(crate::lazy::Lazy::Loading) => {
                    rows.push(("  Loading…".to_string(), "".to_string()));
                }
                Some(crate::lazy::Lazy::Loaded(s)) => {
                    match s.used_bytes {
                        Some(u) => {
                            let of = if vol.size_bytes > 0 {
                                format!(" / {}", fmt_bytes(vol.size_bytes))
                            } else {
                                String::new()
                            };
                            rows.push(("Used".to_string(), format!("{}{}", fmt_bytes(u), of)));
                        }
                        None => rows.push(("Used".to_string(), "—".to_string())),
                    }
                    if let Some(pct) = s.utilization_pct {
                        let marker = if pct >= 90.0 {
                            "✗ "
                        } else if pct >= 75.0 {
                            "⚠ "
                        } else {
                            ""
                        };
                        rows.push((
                            "Utilization".to_string(),
                            format!("{}{:.1}%", marker, pct),
                        ));
                    }
                    let lat =
                        |label: &str, v: Option<f64>, rows: &mut Vec<(String, String)>| {
                            if let Some(ms) = v {
                                rows.push((label.to_string(), format!("{:.2} ms", ms)));
                            }
                        };
                    lat("Read Latency", s.read_latency_ms, &mut rows);
                    lat("Write Latency", s.write_latency_ms, &mut rows);
                    lat("Metadata Latency", s.metadata_latency_ms, &mut rows);
                }
                Some(crate::lazy::Lazy::Error(e)) => {
                    rows.extend(error_rows(e));
                }
            }
            rows.push((String::new(), String::new()));
            rows.push((
                "  press m for usage / latency / tier graphs".to_string(),
                String::new(),
            ));
            rows
        }
        FsxVolumeDetailSection::Snapshots => {
            if snapshots.is_empty() {
                let why = if vol.volume_type == "ONTAP" {
                    "ONTAP snapshots are kept inside ONTAP; FSx's API doesn't list them"
                } else {
                    "No snapshots of this volume"
                };
                return vec![(String::new(), why.to_string())];
            }
            snapshots.iter().map(|s| fsx_snapshot_row(s)).collect()
        }
        FsxVolumeDetailSection::Tags => tag_rows(&vol.tags),
    }
}

pub(super) fn fsx_volumes_lines(
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::fsx::FsxVolume>>>,
) -> Vec<(String, String)> {
    use crate::aws::services::efs::fmt_bytes;
    let mut rows = vec![("".to_string(), "".to_string())];
    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading volumes…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(vols)) if vols.is_empty() => {
            rows.push((
                "  No volumes (Windows/Lustre file systems have none)".to_string(),
                "".to_string(),
            ));
        }
        Some(crate::lazy::Lazy::Loaded(vols)) => {
            for (i, v) in vols.iter().enumerate() {
                if i > 0 {
                    rows.push(("".to_string(), "".to_string()));
                }
                // Group header: name + type.
                let title = if v.name.is_empty() { v.volume_id.clone() } else { v.name.clone() };
                rows.push((format!("{}  ({})", title, v.volume_type), String::new()));
                rows.push(("Volume ID".to_string(), v.volume_id.clone()));
                rows.push(("Lifecycle".to_string(), v.lifecycle.clone()));
                if v.size_bytes > 0 {
                    rows.push(("Size".to_string(), fmt_bytes(v.size_bytes)));
                }
                // Live usage (CloudWatch). Utilization gets a ⚠/✗ prefix so the
                // row colours (yellow ≥75%, red ≥90%) — spot the full volume fast.
                if let Some(used) = v.used_bytes {
                    let of = if v.size_bytes > 0 {
                        format!(" / {}", fmt_bytes(v.size_bytes))
                    } else {
                        String::new()
                    };
                    rows.push(("Used".to_string(), format!("{}{}", fmt_bytes(used), of)));
                }
                if let Some(pct) = v.utilization_pct {
                    let marker = if pct >= 90.0 {
                        "✗ "
                    } else if pct >= 75.0 {
                        "⚠ "
                    } else {
                        ""
                    };
                    rows.push(("Utilization".to_string(), format!("{}{:.1}%", marker, pct)));
                }
                if !v.path.is_empty() {
                    rows.push(("Path".to_string(), v.path.clone()));
                }
                if !v.svm_id.is_empty() {
                    rows.push(("SVM".to_string(), v.svm_id.clone()));
                }
                for note in &v.notes {
                    rows.push(("  ".to_string(), note.clone()));
                }
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn fsx_backups_lines(
    state: Option<&crate::lazy::Lazy<Vec<crate::aws::services::fsx::FsxBackup>>>,
) -> Vec<(String, String)> {
    let mut rows = vec![("".to_string(), "".to_string())];
    match state {
        None | Some(crate::lazy::Lazy::Loading) => {
            rows.push(("  Loading backups…".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Error(e)) => {
            rows.extend(error_rows(e));
        }
        Some(crate::lazy::Lazy::Loaded(bks)) if bks.is_empty() => {
            rows.push(("  No backups".to_string(), "".to_string()));
        }
        Some(crate::lazy::Lazy::Loaded(bks)) => {
            rows.push(("Backups".to_string(), format!("{} total", bks.len())));
            rows.push(("".to_string(), "".to_string()));
            for (i, b) in bks.iter().enumerate() {
                if i > 0 {
                    rows.push(("".to_string(), "".to_string()));
                }
                rows.push((format!("{}  ({})", b.backup_id, b.backup_type), String::new()));
                rows.push(("Lifecycle".to_string(), b.lifecycle.clone()));
                if b.lifecycle == "CREATING" || b.lifecycle == "PENDING" {
                    rows.push(("Progress".to_string(), format!("{}%", b.progress_percent)));
                }
                if !b.volume_id.is_empty() {
                    rows.push(("Volume".to_string(), b.volume_id.clone()));
                }
                rows.push(("Created".to_string(), b.creation_time.clone()));
            }
        }
    }
    rows.push(("".to_string(), "".to_string()));
    rows
}

pub(super) fn render_fsx_split(
    app: &App,
    fs: &crate::aws::services::fsx::FsxFileSystem,
    area: ratatui::layout::Rect,
    frame: &mut Frame,
) {
    let focused = app.details_focused;
    let footer = detail_footer(app, focused, 6, "");
    let mut block = theme::pane_block("FSx File System", focused);
    block = block.title_bottom(
        Line::from(Span::styled(footer, Style::default().fg(theme::text_dim())))
            .right_aligned(),
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let header_lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                fs.fs_name.clone(),
                Style::default()
                    .fg(crate::ui::theme::text_primary())
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{} · {} · {} GiB {}", fs.file_system_id, fs.file_system_type, fs.storage_capacity_gib, fs.storage_type),
                Style::default().fg(theme::text_dim()),
            ),
        ]),
        Line::raw(""),
    ];
    let header_lines = one_row_header(app, header_lines, area.width.saturating_sub(2) as usize);
    let header_h = header_lines.len() as u16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_h),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);

    frame.render_widget(Paragraph::new(header_lines), chunks[0]);
    render_hr(chunks[1], frame);

    let sections = descriptor_tabs(app, &crate::aws::services::fsx::FSX_FS_SECTIONS);
    render_section_tab_bar(app, chunks[2], frame, &sections);
    render_hr(chunks[3], frame);
    render_split_section_body(app, chunks[4], frame);
}

pub(super) fn render_fsx_volume_split(
    app: &App,
    vol: &crate::aws::services::fsx::FsxVolume,
    area: Rect,
    frame: &mut Frame,
) {
    let name = if vol.name.is_empty() {
        &vol.volume_id
    } else {
        &vol.name
    };
    render_simple_split(
        app,
        area,
        frame,
        "FSx Volume",
        name,
        &vol.volume_type,
        &descriptor_tabs(app, &crate::aws::services::fsx::FSX_VOLUME_SECTIONS),
    );
}

// ── FSx SVM split pane ─────────────────────────────────────────────────────────

/// One line per volume: the name keyed, then id · size · junction path ·
/// lifecycle (the id makes `⏎` jump to it). Shared by the Overview preview
/// and the Volumes section so the two can't drift.
fn fsx_svm_volume_row(v: &crate::aws::services::fsx::FsxVolume) -> (String, String) {
    let mut parts = vec![v.volume_id.clone()];
    if v.size_bytes > 0 {
        parts.push(crate::aws::services::efs::fmt_bytes(v.size_bytes));
    }
    if !v.path.is_empty() {
        parts.push(v.path.clone());
    }
    parts.push(v.lifecycle.clone());
    let name = if v.name.is_empty() { v.volume_id.clone() } else { v.name.clone() };
    (name, parts.join(" · "))
}

pub fn fsx_svm_section_lines(
    svm: &crate::aws::services::fsx::FsxSvm,
    section: FsxSvmDetailSection,
    volumes: &[&crate::aws::services::fsx::FsxVolume],
) -> Vec<(String, String)> {
    let opt = |k: &str, v: &str, rows: &mut Vec<(String, String)>| {
        if !v.is_empty() {
            rows.push((k.to_string(), v.to_string()));
        }
    };
    match section {
        FsxSvmDetailSection::Overview => {
            let mut rows = vec![
                ("SVM ID".to_string(), svm.svm_id.clone()),
                ("Name".to_string(), svm.name.clone()),
                ("ARN".to_string(), svm.arn.clone()),
                ("File System".to_string(), svm.file_system_id.clone()),
                ("Lifecycle".to_string(), svm.lifecycle.clone()),
            ];
            if !svm.transition_reason.is_empty() {
                rows.push(("Last Transition".to_string(), format!("⚠ {}", svm.transition_reason)));
            }
            opt("Subtype", &svm.subtype, &mut rows);
            opt("Root Security Style", &svm.root_volume_security_style, &mut rows);
            opt("UUID", &svm.uuid, &mut rows);
            opt("Created", &svm.creation_time, &mut rows);
            if !svm.endpoint_rows.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Endpoints".to_string(), String::new()));
                rows.extend(svm.endpoint_rows.iter().cloned());
            }
            rows.push((String::new(), String::new()));
            rows.push(("Active Directory".to_string(), String::new()));
            if svm.ad_rows.is_empty() {
                rows.push((String::new(), "Not joined to a domain".to_string()));
            } else {
                rows.extend(svm.ad_rows.iter().cloned());
            }
            if !volumes.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push((format!("Volumes ({})", volumes.len()), String::new()));
                for v in volumes.iter().take(FSX_GROUP_CAP) {
                    rows.push(fsx_svm_volume_row(v));
                }
                if volumes.len() > FSX_GROUP_CAP {
                    rows.push((
                        String::new(),
                        format!("· {} more — 2 Volumes", volumes.len() - FSX_GROUP_CAP),
                    ));
                }
            }
            rows
        }
        FsxSvmDetailSection::Volumes => {
            if volumes.is_empty() {
                return vec![(String::new(), "No volumes on this SVM".to_string())];
            }
            volumes.iter().map(|v| fsx_svm_volume_row(v)).collect()
        }
        FsxSvmDetailSection::Tags => tag_rows(&svm.tags),
    }
}

pub(super) fn render_fsx_svm_split(
    app: &App,
    svm: &crate::aws::services::fsx::FsxSvm,
    area: Rect,
    frame: &mut Frame,
) {
    let name = if svm.name.is_empty() { &svm.svm_id } else { &svm.name };
    render_simple_split(
        app,
        area,
        frame,
        "FSx SVM",
        name,
        &svm.file_system_id,
        &descriptor_tabs(app, &crate::aws::services::fsx::FSX_SVM_SECTIONS),
    );
}

// ── FSx snapshot and data repository panes ─────────────────────────────────────

/// A volume's snapshot as one row: name, then id · created · lifecycle (the
/// id makes `⏎` jump to it).
fn fsx_snapshot_row(s: &crate::aws::services::fsx::FsxSnapshot) -> (String, String) {
    let name = if s.name.is_empty() { s.snapshot_id.clone() } else { s.name.clone() };
    (name, format!("{} · {} · {}", s.snapshot_id, s.creation_time, s.lifecycle))
}

/// A data repository as one row: the file system path, then where it
/// links and its id.
fn fsx_data_repo_row(r: &crate::aws::services::fsx::FsxDataRepo) -> (String, String) {
    let mut v = format!("{} · {}", r.repository_path, r.association_id);
    if r.lifecycle != "AVAILABLE" {
        v.push_str(&format!(" · {}", r.lifecycle));
    }
    (r.local_path.clone(), v)
}

pub fn fsx_snapshot_section_lines(
    snap: &crate::aws::services::fsx::FsxSnapshot,
    section: FsxSnapshotDetailSection,
) -> Vec<(String, String)> {
    match section {
        FsxSnapshotDetailSection::Overview => {
            let mut rows = vec![
                ("Snapshot ID".to_string(), snap.snapshot_id.clone()),
                ("Name".to_string(), snap.name.clone()),
                ("ARN".to_string(), snap.arn.clone()),
                ("Volume".to_string(), snap.volume_id.clone()),
                ("Lifecycle".to_string(), snap.lifecycle.clone()),
                ("Created".to_string(), snap.creation_time.clone()),
            ];
            if !snap.transition_reason.is_empty() {
                rows.push(("Last Transition".to_string(), format!("⚠ {}", snap.transition_reason)));
            }
            rows.extend(fsx_action_rows("Updates", snap.admin_actions.iter()));
            rows
        }
        FsxSnapshotDetailSection::Tags => tag_rows(&snap.tags),
    }
}

pub fn fsx_data_repo_section_lines(
    repo: &crate::aws::services::fsx::FsxDataRepo,
    section: FsxDataRepoDetailSection,
) -> Vec<(String, String)> {
    match section {
        FsxDataRepoDetailSection::Overview => {
            let mut rows = vec![("Association ID".to_string(), repo.association_id.clone())];
            if !repo.arn.is_empty() {
                rows.push(("ARN".to_string(), repo.arn.clone()));
            }
            if !repo.file_system_id.is_empty() {
                rows.push(("File System".to_string(), repo.file_system_id.clone()));
            }
            if !repo.file_cache_id.is_empty() {
                rows.push(("File Cache".to_string(), repo.file_cache_id.clone()));
            }
            rows.push(("Lifecycle".to_string(), repo.lifecycle.clone()));
            if !repo.failure.is_empty() {
                rows.push(("Failure".to_string(), format!("✗ {}", repo.failure)));
            }
            rows.push(("Path".to_string(), repo.local_path.clone()));
            rows.push(("Repository".to_string(), repo.repository_path.clone()));
            if !repo.creation_time.is_empty() {
                rows.push(("Created".to_string(), repo.creation_time.clone()));
            }
            if !repo.config_rows.is_empty() {
                rows.push((String::new(), String::new()));
                rows.extend(repo.config_rows.iter().cloned());
            }
            rows
        }
        FsxDataRepoDetailSection::Tags => tag_rows(&repo.tags),
    }
}

pub(super) fn render_fsx_snapshot_split(
    app: &App,
    snap: &crate::aws::services::fsx::FsxSnapshot,
    area: Rect,
    frame: &mut Frame,
) {
    let name = if snap.name.is_empty() { &snap.snapshot_id } else { &snap.name };
    render_simple_split(
        app,
        area,
        frame,
        "FSx Snapshot",
        name,
        &snap.volume_id,
        &descriptor_tabs(app, &crate::aws::services::fsx::FSX_SNAPSHOT_SECTIONS),
    );
}

pub(super) fn render_fsx_data_repo_split(
    app: &App,
    repo: &crate::aws::services::fsx::FsxDataRepo,
    area: Rect,
    frame: &mut Frame,
) {
    render_simple_split(
        app,
        area,
        frame,
        "FSx Data Repository",
        &repo.link(),
        &repo.association_id,
        &descriptor_tabs(app, &crate::aws::services::fsx::FSX_DATA_REPO_SECTIONS),
    );
}
