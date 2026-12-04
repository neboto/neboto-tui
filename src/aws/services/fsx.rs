use std::any::Any;
use std::collections::HashMap;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::services::ec2::MetricsTimeRange;
use crate::error::Result;
use crate::event::{Event, LoadProgress};

type FsxClient = aws_sdk_fsx::Client;

// ═══════════════════════════════════════════════════════════════════════════════
// Service
// ═══════════════════════════════════════════════════════════════════════════════

pub struct FsxService {
    client: FsxClient,
}

impl FsxService {
    pub fn new(clients: &AwsClients) -> Self {
        Self {
            client: clients.fsx_client(),
        }
    }
}

#[async_trait]
impl AwsService for FsxService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Fsx
    }

    fn name(&self) -> &str {
        "FSx"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;
        let send = |batch: Vec<Box<dyn Resource>>, total: &mut usize| {
            *total += batch.len();
            if !batch.is_empty() {
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: batch,
                    progress: LoadProgress {
                        loaded_count: *total,
                        total_count: None,
                        status_message: None,
                    },
                });
            }
        };
        let warn = |what: &str, msg: String| {
            let _ = event_tx.send(Event::ResourceLoadWarning {
                service: service_type,
                warning: format!("{}: {}", what, msg),
            });
        };

        let mut paginator = self.client.describe_file_systems().into_paginator().send();
        while let Some(result) = paginator.next().await {
            match result {
                Ok(page) => send(
                    page.file_systems()
                        .iter()
                        .map(|fs| Box::new(FsxFileSystem::from_sdk(fs)) as Box<dyn Resource>)
                        .collect(),
                    &mut total,
                ),
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!(
                            "Failed to list FSx file systems: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    return Ok(());
                }
            }
        }

        // Volumes (ONTAP/OpenZFS) as first-class resources for the Volumes
        // sub-tab. Describe-only here (fast); live usage + graphs are lazy/`m`.
        let mut vol_paginator = self.client.describe_volumes().into_paginator().send();
        while let Some(result) = vol_paginator.next().await {
            match result {
                Ok(page) => send(
                    page.volumes()
                        .iter()
                        .map(|v| Box::new(FsxVolume::from_sdk(v)) as Box<dyn Resource>)
                        .collect(),
                    &mut total,
                ),
                // Volumes are best-effort — don't fail the whole FSx load.
                Err(_) => break,
            }
        }

        // The phases below list nothing in an account without that engine
        // (an empty list, not an error), so a failure is worth a warning:
        // usually a missing IAM action.

        // ONTAP storage virtual machines for the SVMs sub-tab.
        let mut svm_paginator = self
            .client
            .describe_storage_virtual_machines()
            .into_paginator()
            .send();
        while let Some(result) = svm_paginator.next().await {
            match result {
                Ok(page) => send(
                    page.storage_virtual_machines()
                        .iter()
                        .map(|s| Box::new(FsxSvm::from_sdk(s)) as Box<dyn Resource>)
                        .collect(),
                    &mut total,
                ),
                Err(e) => {
                    warn("SVMs", crate::error::sdk_error_message(&e));
                    break;
                }
            }
        }

        // OpenZFS volume snapshots for the Snapshots sub-tab.
        let mut snap_paginator = self.client.describe_snapshots().into_paginator().send();
        while let Some(result) = snap_paginator.next().await {
            match result {
                Ok(page) => send(
                    page.snapshots()
                        .iter()
                        .map(|s| Box::new(FsxSnapshot::from_sdk(s)) as Box<dyn Resource>)
                        .collect(),
                    &mut total,
                ),
                Err(e) => {
                    warn("Snapshots", crate::error::sdk_error_message(&e));
                    break;
                }
            }
        }

        // Lustre (and File Cache) data repository associations: the S3 or
        // NFS paths linked into the file system.
        let mut dra_paginator = self
            .client
            .describe_data_repository_associations()
            .into_paginator()
            .send();
        while let Some(result) = dra_paginator.next().await {
            match result {
                Ok(page) => send(
                    page.associations()
                        .iter()
                        .map(|a| Box::new(FsxDataRepo::from_sdk(a)) as Box<dyn Resource>)
                        .collect(),
                    &mut total,
                ),
                Err(e) => {
                    warn("Data repositories", crate::error::sdk_error_message(&e));
                    break;
                }
            }
        }

        let _ = event_tx.send(Event::ResourcesFullyLoaded {
            service: service_type,
            total_count: total,
        });
        Ok(())
    }

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Resource
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
pub struct FsxFileSystem {
    pub file_system_id: String,
    pub arn: String,
    pub fs_name: String,
    pub file_system_type: String,
    /// Lustre's version (`2.15`); empty for the other types.
    pub type_version: String,
    pub lifecycle: String,
    pub storage_capacity_gib: i32,
    pub storage_type: String,
    pub dns_name: String,
    pub vpc_id: String,
    pub subnet_ids: Vec<String>,
    pub network_interface_ids: Vec<String>,
    pub kms_key_id: String,
    pub creation_time: String,
    pub failure_details: String,
    pub deployment_type: String,
    /// Provisioned throughput in MB/s; 0 when the type sizes it per TiB
    /// (Lustre persistent) or doesn't say.
    pub throughput_mbps: i32,
    /// How clients and admins reach it: DNS names and IPs, per type (ONTAP
    /// management / intercluster, Windows' remote admin endpoint and
    /// aliases, Lustre's mount target). Shown on the Overview and Network.
    pub endpoint_rows: Vec<(String, String)>,
    /// Network type, preferred subnet, route tables, endpoint IP ranges.
    pub network_rows: Vec<(String, String)>,
    /// The Configuration section, built at ingestion per type (the
    /// GuardDuty `*_rows` precedent): the four configurations share almost
    /// nothing, and every field is display-only.
    pub config_rows: Vec<(String, String)>,
    /// Updates AWS is applying or has applied (`AdministrativeActions`).
    pub admin_actions: Vec<FsxAdminAction>,
    pub tags: HashMap<String, String>,
}

/// One `AdministrativeAction`: a throughput, storage or alias change and
/// how far it has got.
#[derive(Debug, Clone)]
pub struct FsxAdminAction {
    pub kind: String,
    pub status: String,
    pub progress: Option<i32>,
    pub requested: String,
    pub message: String,
}

impl FsxAdminAction {
    fn from_sdk(a: &aws_sdk_fsx::types::AdministrativeAction) -> Self {
        Self {
            kind: a
                .administrative_action_type()
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            status: a.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            progress: a.progress_percent(),
            requested: a.request_time().map(fmt_time).unwrap_or_default(),
            message: a
                .failure_details()
                .and_then(|f| f.message())
                .or(a.message())
                .unwrap_or_default()
                .to_string(),
        }
    }

    /// Still being applied: AWS lists finished ones too.
    pub fn in_flight(&self) -> bool {
        !matches!(self.status.as_str(), "COMPLETED" | "FAILED" | "CANCELLED")
    }

    /// The value column: `IN_PROGRESS 42%`, `✗ FAILED: reason`.
    pub fn summary(&self) -> String {
        let mut s = match self.status.as_str() {
            "FAILED" => format!("✗ {}", self.status),
            _ => self.status.clone(),
        };
        if let Some(p) = self.progress.filter(|_| self.in_flight()) {
            s.push_str(&format!(" {}%", p));
        }
        if !self.requested.is_empty() {
            s.push_str(&format!(" · requested {}", self.requested));
        }
        if !self.message.is_empty() {
            s.push_str(&format!(": {}", self.message));
        }
        s
    }
}

fn fmt_time(d: &aws_smithy_types::DateTime) -> String {
    d.fmt(aws_smithy_types::date_time::Format::DateTime)
        .unwrap_or_default()
}

/// `d:HH:MM` (1 = Monday) → `Sun 05:00 UTC`; anything else as given.
fn fmt_weekly_window(s: &str) -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    match s.split_once(':') {
        Some((d, hm)) => match d.parse::<usize>() {
            Ok(n) if (1..=7).contains(&n) => format!("{} {} UTC", DAYS[n - 1], hm),
            _ => s.to_string(),
        },
        None => s.to_string(),
    }
}

fn on_off(b: Option<bool>) -> String {
    match b {
        Some(true) => "on".to_string(),
        Some(false) => "off".to_string(),
        None => String::new(),
    }
}

fn disk_iops(c: Option<&aws_sdk_fsx::types::DiskIopsConfiguration>) -> String {
    let Some(c) = c else { return String::new() };
    match (c.iops(), c.mode()) {
        (Some(i), Some(m)) => format!("{} ({})", i, m.as_str()),
        (Some(i), None) => i.to_string(),
        (None, Some(m)) => m.as_str().to_string(),
        (None, None) => String::new(),
    }
}

/// Collects rows into titled groups, dropping empty values and groups
/// that end up with nothing in them.
#[derive(Default)]
struct Rows(Vec<(String, String)>);

impl Rows {
    fn kv(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if !v.is_empty() {
            self.0.push((k.to_string(), v));
        }
    }
    fn group(&mut self, title: &str, body: Rows) {
        if body.0.is_empty() {
            return;
        }
        if !self.0.is_empty() {
            self.0.push((String::new(), String::new()));
        }
        self.0.push((title.to_string(), String::new()));
        self.0.extend(body.0);
    }
}

fn backup_group(retention: Option<i32>, start: Option<&str>, copy_tags: Option<bool>) -> Rows {
    let mut r = Rows::default();
    r.kv(
        "Automatic Backups",
        match retention {
            Some(0) => "off".to_string(),
            Some(d) => format!("kept {} days", d),
            None => String::new(),
        },
    );
    if retention != Some(0) {
        r.kv("Daily Start", start.map(|s| format!("{} UTC", s)).unwrap_or_default());
    }
    r.kv("Copy Tags to Backups", on_off(copy_tags));
    r
}

fn endpoint_rows(r: &mut Rows, label: &str, e: Option<&aws_sdk_fsx::types::FileSystemEndpoint>) {
    let Some(e) = e else { return };
    r.kv(&format!("{} DNS", label), e.dns_name().unwrap_or_default());
    r.kv(&format!("{} IPs", label), e.ip_addresses().join(", "));
}

/// A self-managed AD join, shared by Windows file systems and ONTAP SVMs.
fn self_managed_ad_rows(r: &mut Rows, s: &aws_sdk_fsx::types::SelfManagedActiveDirectoryAttributes) {
    r.kv("Domain", s.domain_name().unwrap_or_default());
    r.kv("DNS Servers", s.dns_ips().join(", "));
    r.kv("OU", s.organizational_unit_distinguished_name().unwrap_or_default());
    r.kv("Admins Group", s.file_system_administrators_group().unwrap_or_default());
    r.kv("Service Account", s.user_name().unwrap_or_default());
    // A Secrets Manager reference: shown, never resolved.
    r.kv("Service Account Secret", s.domain_join_service_account_secret().unwrap_or_default());
}

impl FsxFileSystem {
    fn from_sdk(fs: &aws_sdk_fsx::types::FileSystem) -> Self {
        let tags: HashMap<String, String> = fs
            .tags()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or_default().to_string())))
            .collect();

        let fs_name = tags
            .get("Name")
            .cloned()
            .unwrap_or_else(|| fs.file_system_id().unwrap_or_default().to_string());
        let dns_name = fs.dns_name().unwrap_or_default().to_string();

        let mut endpoints = Rows::default();
        let mut network = Rows::default();
        let mut config = Rows::default();
        let mut deployment_type = String::new();
        let mut throughput_mbps = 0;

        network.kv(
            "Network Type",
            fs.network_type().map(|n| n.as_str().to_string()).unwrap_or_default(),
        );

        if let Some(w) = fs.windows_configuration() {
            deployment_type = w.deployment_type().map(|d| d.as_str().to_string()).unwrap_or_default();
            throughput_mbps = w.throughput_capacity().unwrap_or(0);

            endpoints.kv("DNS Name", dns_name.clone());
            endpoints.kv("Preferred File Server IP", w.preferred_file_server_ip().unwrap_or_default());
            endpoints.kv("Remote Admin Endpoint", w.remote_administration_endpoint().unwrap_or_default());
            for a in w.aliases() {
                let name = a.name().unwrap_or_default();
                let value = match a.lifecycle().map(|l| l.as_str()) {
                    Some("AVAILABLE") | None => name.to_string(),
                    Some(l) => format!("{} ({})", name, l),
                };
                endpoints.kv("Alias", value);
            }
            network.kv("Preferred Subnet", w.preferred_subnet_id().unwrap_or_default());

            let mut perf = Rows::default();
            perf.kv("Deployment Type", deployment_type.clone());
            perf.kv("Throughput", w.throughput_capacity().map(|t| format!("{} MB/s", t)).unwrap_or_default());
            perf.kv("SSD IOPS", disk_iops(w.disk_iops_configuration()));
            config.group("Windows File Server", perf);

            let mut ad = Rows::default();
            ad.kv("AWS Managed AD", w.active_directory_id().unwrap_or_default());
            if let Some(s) = w.self_managed_active_directory_configuration() {
                self_managed_ad_rows(&mut ad, s);
            }
            config.group("Active Directory", ad);

            let mut audit = Rows::default();
            if let Some(a) = w.audit_log_configuration() {
                audit.kv("File Access", a.file_access_audit_log_level().map(|l| l.as_str().to_string()).unwrap_or_default());
                audit.kv("Share Access", a.file_share_access_audit_log_level().map(|l| l.as_str().to_string()).unwrap_or_default());
                audit.kv("Destination", a.audit_log_destination().unwrap_or_default());
            }
            if let Some(f) = w.fsrm_configuration() {
                audit.kv("FSRM", on_off(f.fsrm_service_enabled()));
                audit.kv("FSRM Event Log", f.event_log_destination().unwrap_or_default());
            }
            config.group("Auditing", audit);

            config.group(
                "Backups",
                backup_group(w.automatic_backup_retention_days(), w.daily_automatic_backup_start_time(), w.copy_tags_to_backups()),
            );
            let mut maint = Rows::default();
            maint.kv("Weekly Window", w.weekly_maintenance_start_time().map(fmt_weekly_window).unwrap_or_default());
            let ops: Vec<&str> = w.maintenance_operations_in_progress().iter().map(|o| o.as_str()).collect();
            maint.kv("In Progress", ops.join(", "));
            config.group("Maintenance", maint);
        } else if let Some(l) = fs.lustre_configuration() {
            deployment_type = l.deployment_type().map(|d| d.as_str().to_string()).unwrap_or_default();
            throughput_mbps = l.throughput_capacity().unwrap_or(0);
            let mount = l.mount_name().unwrap_or_default();

            endpoints.kv("DNS Name", dns_name.clone());
            endpoints.kv("Mount Name", mount);
            if !dns_name.is_empty() && !mount.is_empty() {
                endpoints.kv("Mount Target", format!("{}@tcp:/{}", dns_name, mount));
            }

            let mut perf = Rows::default();
            perf.kv("Deployment Type", deployment_type.clone());
            perf.kv(
                "Throughput",
                match (l.per_unit_storage_throughput(), l.throughput_capacity()) {
                    (Some(p), _) if p > 0 => format!("{} MB/s/TiB", p),
                    (_, Some(t)) if t > 0 => format!("{} MB/s", t),
                    _ => String::new(),
                },
            );
            if let Some(m) = l.metadata_configuration() {
                perf.kv(
                    "Metadata IOPS",
                    match (m.iops(), m.mode()) {
                        (Some(i), Some(mode)) => format!("{} ({})", i, mode.as_str()),
                        (None, Some(mode)) => mode.as_str().to_string(),
                        (Some(i), None) => i.to_string(),
                        _ => String::new(),
                    },
                );
            }
            perf.kv("Compression", l.data_compression_type().map(|c| c.as_str().to_string()).unwrap_or_default());
            perf.kv("Drive Cache", l.drive_cache_type().map(|c| c.as_str().to_string()).unwrap_or_default());
            if let Some(c) = l.data_read_cache_configuration() {
                perf.kv(
                    "Read Cache",
                    match (c.sizing_mode(), c.size_gib()) {
                        (Some(m), Some(g)) => format!("{} GiB ({})", g, m.as_str()),
                        (Some(m), None) => m.as_str().to_string(),
                        (None, Some(g)) => format!("{} GiB", g),
                        _ => String::new(),
                    },
                );
            }
            perf.kv("EFA", on_off(l.efa_enabled()));
            config.group("Lustre", perf);

            let mut access = Rows::default();
            if let Some(r) = l.root_squash_configuration() {
                access.kv("Root Squash", r.root_squash().unwrap_or_default());
                access.kv("No-Squash NIDs", r.no_squash_nids().join(", "));
            }
            if let Some(lg) = l.log_configuration() {
                access.kv("Logging", lg.level().map(|v| v.as_str().to_string()).unwrap_or_default());
                access.kv("Log Destination", lg.destination().unwrap_or_default());
            }
            config.group("Access & Logging", access);

            // The pre-2.12 S3 link on the file system itself. Newer file
            // systems use data repository associations, a separate API.
            if let Some(d) = l.data_repository_configuration() {
                let mut repo = Rows::default();
                repo.kv("Import Path", d.import_path().unwrap_or_default());
                repo.kv("Export Path", d.export_path().unwrap_or_default());
                repo.kv("Auto Import", d.auto_import_policy().map(|p| p.as_str().to_string()).unwrap_or_default());
                repo.kv("Chunk Size", d.imported_file_chunk_size().map(|c| format!("{} MiB", c)).unwrap_or_default());
                repo.kv("Lifecycle", d.lifecycle().map(|v| v.as_str().to_string()).unwrap_or_default());
                repo.kv(
                    "Failure",
                    d.failure_details().and_then(|f| f.message()).map(|m| format!("✗ {}", m)).unwrap_or_default(),
                );
                config.group("Data Repository (S3)", repo);
            }

            config.group(
                "Backups",
                backup_group(l.automatic_backup_retention_days(), l.daily_automatic_backup_start_time(), l.copy_tags_to_backups()),
            );
            let mut maint = Rows::default();
            maint.kv("Weekly Window", l.weekly_maintenance_start_time().map(fmt_weekly_window).unwrap_or_default());
            config.group("Maintenance", maint);
        } else if let Some(o) = fs.ontap_configuration() {
            deployment_type = o.deployment_type().map(|d| d.as_str().to_string()).unwrap_or_default();
            throughput_mbps = o.throughput_capacity().unwrap_or(0);

            let eps = o.endpoints();
            endpoint_rows(&mut endpoints, "Management", eps.and_then(|e| e.management()));
            endpoint_rows(&mut endpoints, "Intercluster", eps.and_then(|e| e.intercluster()));

            network.kv("Preferred Subnet", o.preferred_subnet_id().unwrap_or_default());
            network.kv("Endpoint IP Range", o.endpoint_ip_address_range().unwrap_or_default());
            network.kv("Route Tables", o.route_table_ids().join(", "));

            // `fsx_admin_password` is never read: AWS doesn't return it,
            // and it would be a secret if it did.
            let mut perf = Rows::default();
            perf.kv("Deployment Type", deployment_type.clone());
            perf.kv("Throughput", o.throughput_capacity().map(|t| format!("{} MB/s", t)).unwrap_or_default());
            perf.kv("HA Pairs", o.ha_pairs().map(|h| h.to_string()).unwrap_or_default());
            perf.kv(
                "Throughput per HA Pair",
                o.throughput_capacity_per_ha_pair().map(|t| format!("{} MB/s", t)).unwrap_or_default(),
            );
            perf.kv("SSD IOPS", disk_iops(o.disk_iops_configuration()));
            config.group("ONTAP", perf);

            config.group(
                "Backups",
                backup_group(o.automatic_backup_retention_days(), o.daily_automatic_backup_start_time(), None),
            );
            let mut maint = Rows::default();
            maint.kv("Weekly Window", o.weekly_maintenance_start_time().map(fmt_weekly_window).unwrap_or_default());
            config.group("Maintenance", maint);
        } else if let Some(z) = fs.open_zfs_configuration() {
            deployment_type = z.deployment_type().map(|d| d.as_str().to_string()).unwrap_or_default();
            throughput_mbps = z.throughput_capacity().unwrap_or(0);

            endpoints.kv("DNS Name", dns_name.clone());
            endpoints.kv("Endpoint IP", z.endpoint_ip_address().unwrap_or_default());

            network.kv("Preferred Subnet", z.preferred_subnet_id().unwrap_or_default());
            network.kv("Endpoint IP Range", z.endpoint_ip_address_range().unwrap_or_default());
            network.kv("Route Tables", z.route_table_ids().join(", "));

            let mut perf = Rows::default();
            perf.kv("Deployment Type", deployment_type.clone());
            perf.kv("Throughput", z.throughput_capacity().map(|t| format!("{} MB/s", t)).unwrap_or_default());
            perf.kv("SSD IOPS", disk_iops(z.disk_iops_configuration()));
            if let Some(c) = z.read_cache_configuration() {
                perf.kv(
                    "Read Cache",
                    match (c.sizing_mode(), c.size_gib()) {
                        (Some(m), Some(g)) => format!("{} GiB ({})", g, m.as_str()),
                        (Some(m), None) => m.as_str().to_string(),
                        (None, Some(g)) => format!("{} GiB", g),
                        _ => String::new(),
                    },
                );
            }
            perf.kv("Root Volume", z.root_volume_id().unwrap_or_default());
            perf.kv("Copy Tags to Volumes", on_off(z.copy_tags_to_volumes()));
            config.group("OpenZFS", perf);

            config.group(
                "Backups",
                backup_group(z.automatic_backup_retention_days(), z.daily_automatic_backup_start_time(), z.copy_tags_to_backups()),
            );
            let mut maint = Rows::default();
            maint.kv("Weekly Window", z.weekly_maintenance_start_time().map(fmt_weekly_window).unwrap_or_default());
            config.group("Maintenance", maint);
        } else {
            endpoints.kv("DNS Name", dns_name.clone());
        }

        Self {
            file_system_id: fs.file_system_id().unwrap_or_default().to_string(),
            arn: fs.resource_arn().unwrap_or_default().to_string(),
            fs_name,
            file_system_type: fs
                .file_system_type()
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            type_version: fs.file_system_type_version().unwrap_or_default().to_string(),
            lifecycle: fs
                .lifecycle()
                .map(|l| l.as_str().to_string())
                .unwrap_or_default(),
            storage_capacity_gib: fs.storage_capacity().unwrap_or(0),
            storage_type: fs
                .storage_type()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default(),
            dns_name,
            vpc_id: fs.vpc_id().unwrap_or_default().to_string(),
            subnet_ids: fs.subnet_ids().iter().map(|s| s.to_string()).collect(),
            network_interface_ids: fs
                .network_interface_ids()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            kms_key_id: fs.kms_key_id().unwrap_or_default().to_string(),
            creation_time: fs.creation_time().map(fmt_time).unwrap_or_default(),
            failure_details: fs
                .failure_details()
                .and_then(|f| f.message())
                .unwrap_or_default()
                .to_string(),
            deployment_type,
            throughput_mbps,
            endpoint_rows: endpoints.0,
            network_rows: network.0,
            config_rows: config.0,
            admin_actions: fs.administrative_actions().iter().map(FsxAdminAction::from_sdk).collect(),
            tags,
        }
    }
}

crate::sections! {
    pub enum FsxDetailSection,
    pub static FSX_FS_SECTIONS = [
        Overview "Overview",
        Volumes "Volumes" => crate::app::App::trigger_fsx_volumes_load,
        Backups "Backups" => crate::app::App::trigger_fsx_backups_load,
        Network "Network",
        Configuration "Configuration",
        Tags "Tags",
    ]
}

impl Resource for FsxFileSystem {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FSX_FS_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws fsx describe-file-systems --file-system-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.file_system_id
    }
    fn name(&self) -> &str {
        &self.fs_name
    }
    fn resource_type(&self) -> &str {
        "FSx File System"
    }
    fn state(&self) -> ResourceState {
        match self.lifecycle.as_str() {
            "AVAILABLE" => ResourceState::Available,
            "CREATING" => ResourceState::Creating,
            "UPDATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
            "FAILED" | "MISCONFIGURED" | "MISCONFIGURED_UNAVAILABLE" => {
                ResourceState::Unavailable
            }
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.lifecycle, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        // Endpoint DNS names and IPs too, so a management or file-server IP
        // from a ticket finds its file system.
        let mut s = format!(
            "{} {} {} {} {} {}",
            self.file_system_id, self.fs_name, self.file_system_type,
            self.dns_name, self.vpc_id, self.storage_type
        );
        for (_, v) in &self.endpoint_rows {
            s.push(' ');
            s.push_str(v);
        }
        s
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("File System ID".to_string(), self.file_system_id.clone()),
            ("Name".to_string(), self.fs_name.clone()),
            ("Type".to_string(), self.file_system_type.clone()),
            ("Lifecycle".to_string(), self.lifecycle.clone()),
            ("Deployment Type".to_string(), self.deployment_type.clone()),
            ("Storage Capacity".to_string(), format!("{} GiB", self.storage_capacity_gib)),
            ("Storage Type".to_string(), self.storage_type.clone()),
            ("DNS Name".to_string(), self.dns_name.clone()),
            ("VPC".to_string(), self.vpc_id.clone()),
            ("Created".to_string(), self.creation_time.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/fsx/home?region={}#file-system-details/{}",
            region, region, self.file_system_id
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Storage virtual machines (ONTAP)
// ═══════════════════════════════════════════════════════════════════════════════

/// An ONTAP storage virtual machine: what clients actually connect to. Its
/// NFS / SMB / iSCSI / management endpoints are here, not on the file
/// system, and its volumes are the Volumes tab's rows with this `svm_id`.
#[derive(Debug, Clone)]
pub struct FsxSvm {
    pub svm_id: String,
    pub name: String,
    pub arn: String,
    pub file_system_id: String,
    pub lifecycle: String,
    pub subtype: String,
    pub root_volume_security_style: String,
    pub uuid: String,
    pub creation_time: String,
    pub transition_reason: String,
    /// Management / NFS / SMB / iSCSI DNS names and IPs.
    pub endpoint_rows: Vec<(String, String)>,
    /// NetBIOS name and the self-managed AD join; empty when not joined.
    pub ad_rows: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl FsxSvm {
    fn from_sdk(s: &aws_sdk_fsx::types::StorageVirtualMachine) -> Self {
        let tags: HashMap<String, String> = s
            .tags()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or_default().to_string())))
            .collect();

        let mut endpoints = Rows::default();
        if let Some(e) = s.endpoints() {
            for (label, ep) in [
                ("NFS", e.nfs()),
                ("SMB", e.smb()),
                ("iSCSI", e.iscsi()),
                ("Management", e.management()),
            ] {
                let Some(ep) = ep else { continue };
                endpoints.kv(&format!("{} DNS", label), ep.dns_name().unwrap_or_default());
                endpoints.kv(&format!("{} IPs", label), ep.ip_addresses().join(", "));
                endpoints.kv(&format!("{} IPv6", label), ep.ipv6_addresses().join(", "));
            }
        }

        let mut ad = Rows::default();
        if let Some(a) = s.active_directory_configuration() {
            ad.kv("NetBIOS Name", a.net_bios_name().unwrap_or_default());
            if let Some(sm) = a.self_managed_active_directory_configuration() {
                self_managed_ad_rows(&mut ad, sm);
            }
        }

        Self {
            svm_id: s.storage_virtual_machine_id().unwrap_or_default().to_string(),
            name: s.name().unwrap_or_default().to_string(),
            arn: s.resource_arn().unwrap_or_default().to_string(),
            file_system_id: s.file_system_id().unwrap_or_default().to_string(),
            lifecycle: s.lifecycle().map(|l| l.as_str().to_string()).unwrap_or_default(),
            subtype: s.subtype().map(|t| t.as_str().to_string()).unwrap_or_default(),
            root_volume_security_style: s
                .root_volume_security_style()
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            uuid: s.uuid().unwrap_or_default().to_string(),
            creation_time: s.creation_time().map(fmt_time).unwrap_or_default(),
            transition_reason: s
                .lifecycle_transition_reason()
                .and_then(|r| r.message())
                .unwrap_or_default()
                .to_string(),
            endpoint_rows: endpoints.0,
            ad_rows: ad.0,
            tags,
        }
    }
}

crate::sections! {
    pub enum FsxSvmDetailSection,
    pub static FSX_SVM_SECTIONS = [
        Overview "Overview",
        Volumes "Volumes",
        Tags "Tags",
    ]
}

impl Resource for FsxSvm {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FSX_SVM_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws fsx describe-storage-virtual-machines --storage-virtual-machine-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }
    fn id(&self) -> &str {
        &self.svm_id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.svm_id
        } else {
            &self.name
        }
    }
    fn resource_type(&self) -> &str {
        "FSx SVM"
    }
    fn state(&self) -> ResourceState {
        match self.lifecycle.as_str() {
            "CREATED" => ResourceState::Available,
            "CREATING" | "PENDING" => ResourceState::Creating,
            "DELETING" => ResourceState::Deleting,
            "FAILED" | "MISCONFIGURED" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.lifecycle, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        // Endpoint DNS names and IPs, so an NFS or SMB address finds its SVM.
        let mut s = format!("{} {} {} {}", self.name, self.svm_id, self.file_system_id, self.subtype);
        for (_, v) in self.endpoint_rows.iter().chain(&self.ad_rows) {
            s.push(' ');
            s.push_str(v);
        }
        s
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("SVM ID".to_string(), self.svm_id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("File System".to_string(), self.file_system_id.clone()),
            ("Lifecycle".to_string(), self.lifecycle.clone()),
        ];
        rows.extend(self.endpoint_rows.iter().cloned());
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/fsx/home?region={}#svm-details/{}/{}",
            region, region, self.file_system_id, self.svm_id
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}


// ═══════════════════════════════════════════════════════════════════════════════
// Snapshots (OpenZFS)
// ═══════════════════════════════════════════════════════════════════════════════

/// An OpenZFS volume snapshot (`DescribeSnapshots` is OpenZFS-only; ONTAP
/// snapshots live inside ONTAP and never reach this API).
#[derive(Debug, Clone)]
pub struct FsxSnapshot {
    pub snapshot_id: String,
    pub name: String,
    pub arn: String,
    pub volume_id: String,
    pub lifecycle: String,
    pub creation_time: String,
    /// For newest-first ordering in a volume's Snapshots section.
    pub created_secs: i64,
    pub transition_reason: String,
    pub admin_actions: Vec<FsxAdminAction>,
    pub tags: HashMap<String, String>,
}

impl FsxSnapshot {
    fn from_sdk(s: &aws_sdk_fsx::types::Snapshot) -> Self {
        Self {
            snapshot_id: s.snapshot_id().unwrap_or_default().to_string(),
            name: s.name().unwrap_or_default().to_string(),
            arn: s.resource_arn().unwrap_or_default().to_string(),
            volume_id: s.volume_id().unwrap_or_default().to_string(),
            lifecycle: s.lifecycle().map(|l| l.as_str().to_string()).unwrap_or_default(),
            creation_time: s.creation_time().map(fmt_time).unwrap_or_default(),
            created_secs: s.creation_time().map(|d| d.secs()).unwrap_or(0),
            transition_reason: s
                .lifecycle_transition_reason()
                .and_then(|r| r.message())
                .unwrap_or_default()
                .to_string(),
            admin_actions: s.administrative_actions().iter().map(FsxAdminAction::from_sdk).collect(),
            tags: s
                .tags()
                .iter()
                .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or_default().to_string())))
                .collect(),
        }
    }
}

crate::sections! {
    pub enum FsxSnapshotDetailSection,
    pub static FSX_SNAPSHOT_SECTIONS = [
        Overview "Overview",
        Tags "Tags",
    ]
}

impl Resource for FsxSnapshot {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FSX_SNAPSHOT_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws fsx describe-snapshots --snapshot-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }
    fn id(&self) -> &str {
        &self.snapshot_id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.snapshot_id
        } else {
            &self.name
        }
    }
    fn resource_type(&self) -> &str {
        "FSx Snapshot"
    }
    fn state(&self) -> ResourceState {
        match self.lifecycle.as_str() {
            "AVAILABLE" => ResourceState::Available,
            "CREATING" | "PENDING" => ResourceState::Creating,
            "DELETING" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.lifecycle, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.snapshot_id, self.volume_id)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Snapshot ID".to_string(), self.snapshot_id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("Volume".to_string(), self.volume_id.clone()),
            ("Lifecycle".to_string(), self.lifecycle.clone()),
            ("Created".to_string(), self.creation_time.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/fsx/home?region={}#snapshot-details/{}",
            region, region, self.snapshot_id
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Data repository associations (Lustre, File Cache)
// ═══════════════════════════════════════════════════════════════════════════════

/// A link between a path in a Lustre file system (or File Cache) and an S3
/// prefix or NFS export, with what syncs automatically each way.
#[derive(Debug, Clone)]
pub struct FsxDataRepo {
    pub association_id: String,
    pub arn: String,
    pub file_system_id: String,
    pub file_cache_id: String,
    pub lifecycle: String,
    pub failure: String,
    /// The path inside the file system (`/ns1`), or the cache's path.
    pub local_path: String,
    /// `s3://bucket/prefix` or `nfs://host/path`.
    pub repository_path: String,
    pub creation_time: String,
    /// Sync, chunk size, subdirectories, NFS version: built at ingestion.
    pub config_rows: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

fn event_list(events: &[aws_sdk_fsx::types::EventType]) -> String {
    let v: Vec<&str> = events.iter().map(|e| e.as_str()).collect();
    if v.is_empty() {
        "off".to_string()
    } else {
        v.join(", ")
    }
}

impl FsxDataRepo {
    fn from_sdk(a: &aws_sdk_fsx::types::DataRepositoryAssociation) -> Self {
        let mut cfg = Rows::default();
        let mut sync = Rows::default();
        if let Some(s3) = a.s3() {
            sync.kv("Auto Import", s3.auto_import_policy().map(|p| event_list(p.events())).unwrap_or_else(|| "off".to_string()));
            sync.kv("Auto Export", s3.auto_export_policy().map(|p| event_list(p.events())).unwrap_or_else(|| "off".to_string()));
        }
        if let Some(n) = a.nfs() {
            sync.kv("Auto Export", n.auto_export_policy().map(|p| event_list(p.events())).unwrap_or_else(|| "off".to_string()));
        }
        cfg.group("Sync", sync);

        let mut more = Rows::default();
        more.kv("Import Metadata on Create", on_off(a.batch_import_meta_data_on_create()));
        more.kv("Chunk Size", a.imported_file_chunk_size().map(|c| format!("{} MiB", c)).unwrap_or_default());
        more.kv("Subdirectories", a.data_repository_subdirectories().join(", "));
        if let Some(n) = a.nfs() {
            more.kv("NFS Version", n.version().map(|v| v.as_str().to_string()).unwrap_or_default());
            more.kv("DNS Servers", n.dns_ips().join(", "));
        }
        cfg.group("Settings", more);

        Self {
            association_id: a.association_id().unwrap_or_default().to_string(),
            arn: a.resource_arn().unwrap_or_default().to_string(),
            file_system_id: a.file_system_id().unwrap_or_default().to_string(),
            file_cache_id: a.file_cache_id().unwrap_or_default().to_string(),
            lifecycle: a.lifecycle().map(|l| l.as_str().to_string()).unwrap_or_default(),
            failure: a
                .failure_details()
                .and_then(|f| f.message())
                .unwrap_or_default()
                .to_string(),
            local_path: a
                .file_system_path()
                .or(a.file_cache_path())
                .unwrap_or_default()
                .to_string(),
            repository_path: a.data_repository_path().unwrap_or_default().to_string(),
            creation_time: a.creation_time().map(fmt_time).unwrap_or_default(),
            config_rows: cfg.0,
            tags: a
                .tags()
                .iter()
                .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or_default().to_string())))
                .collect(),
        }
    }

    /// `/ns1 → s3://bucket/prefix`: the one line that says what it links.
    pub fn link(&self) -> String {
        format!("{} → {}", self.local_path, self.repository_path)
    }
}

crate::sections! {
    pub enum FsxDataRepoDetailSection,
    pub static FSX_DATA_REPO_SECTIONS = [
        Overview "Overview",
        Tags "Tags",
    ]
}

impl Resource for FsxDataRepo {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FSX_DATA_REPO_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws fsx describe-data-repository-associations --association-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }
    fn id(&self) -> &str {
        &self.association_id
    }
    fn name(&self) -> &str {
        if self.local_path.is_empty() {
            &self.association_id
        } else {
            &self.local_path
        }
    }
    fn list_summary(&self) -> Option<String> {
        (!self.repository_path.is_empty()).then(|| self.repository_path.clone())
    }
    fn resource_type(&self) -> &str {
        "FSx Data Repository"
    }
    fn state(&self) -> ResourceState {
        match self.lifecycle.as_str() {
            "AVAILABLE" => ResourceState::Available,
            "CREATING" => ResourceState::Creating,
            "UPDATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
            "FAILED" | "MISCONFIGURED" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.lifecycle, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.association_id, self.local_path, self.repository_path, self.file_system_id, self.file_cache_id
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Association ID".to_string(), self.association_id.clone()),
            ("File System Path".to_string(), self.local_path.clone()),
            ("Repository".to_string(), self.repository_path.clone()),
            ("Lifecycle".to_string(), self.lifecycle.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        let fs = if self.file_system_id.is_empty() { &self.file_cache_id } else { &self.file_system_id };
        Some(format!(
            "https://{}.console.aws.amazon.com/fsx/home?region={}#file-system-details/{}",
            region, region, fs
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}


// ═══════════════════════════════════════════════════════════════════════════════
// Volumes (ONTAP / OpenZFS) — lazy section
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
pub struct FsxVolume {
    pub volume_id: String,
    pub name: String,
    pub file_system_id: String,
    pub volume_type: String, // ONTAP | OPENZFS
    pub lifecycle: String,
    /// Configured size in bytes (ONTAP size_in_bytes / OpenZFS quota GiB).
    pub size_bytes: i64,
    /// Junction path (ONTAP) or volume path (OpenZFS).
    pub path: String,
    /// ONTAP storage virtual machine id (empty for OpenZFS).
    pub svm_id: String,
    /// Extra type-specific notes (tiering, storage efficiency, compression …),
    /// one line each in the file system's Volumes section.
    pub notes: Vec<String>,
    /// The volume pane's full configuration, built at ingestion: ONTAP's
    /// style, tiering, SnapLock and aggregates, OpenZFS's NFS exports and
    /// quotas, and any update in flight.
    pub config_rows: Vec<(String, String)>,
    /// Live storage usage from CloudWatch (latest datapoint), if available.
    pub used_bytes: Option<i64>,
    pub utilization_pct: Option<f64>,
    pub tags: HashMap<String, String>,
}

/// Rows past this in one volume group get a `· N more` line.
const VOLUME_GROUP_CAP: usize = 8;

fn capped(r: &mut Rows, items: Vec<(String, String)>) {
    let n = items.len();
    for (k, v) in items.into_iter().take(VOLUME_GROUP_CAP) {
        r.0.push((k, v));
    }
    if n > VOLUME_GROUP_CAP {
        r.0.push((String::new(), format!("· {} more", n - VOLUME_GROUP_CAP)));
    }
}

/// `30 DAYS`, `infinite`; empty when unset.
fn fmt_period(kind: Option<&str>, value: Option<i32>) -> String {
    match (kind, value) {
        (Some("INFINITE"), _) => "infinite".to_string(),
        (Some("UNSPECIFIED"), _) => "unspecified".to_string(),
        (Some("NONE"), _) => "none".to_string(),
        (Some(k), Some(v)) => format!("{} {}", v, k),
        (Some(k), None) => k.to_string(),
        (None, Some(v)) => v.to_string(),
        (None, None) => String::new(),
    }
}

fn volume_config_rows(v: &aws_sdk_fsx::types::Volume) -> Vec<(String, String)> {
    let mut out = Rows::default();

    let mut id = Rows::default();
    id.kv("ARN", v.resource_arn().unwrap_or_default());
    id.kv("Created", v.creation_time().map(fmt_time).unwrap_or_default());
    id.kv(
        "Last Transition",
        v.lifecycle_transition_reason()
            .and_then(|r| r.message())
            .map(|m| format!("⚠ {}", m))
            .unwrap_or_default(),
    );
    out.0.extend(id.0);

    if let Some(o) = v.ontap_configuration() {
        let mut g = Rows::default();
        g.kv("Volume Style", o.volume_style().map(|s| s.as_str().to_string()).unwrap_or_default());
        g.kv("ONTAP Type", o.ontap_volume_type().map(|s| s.as_str().to_string()).unwrap_or_default());
        g.kv("Security Style", o.security_style().map(|s| s.as_str().to_string()).unwrap_or_default());
        g.kv("Storage Efficiency", on_off(o.storage_efficiency_enabled()));
        if let Some(t) = o.tiering_policy() {
            let name = t.name().map(|n| n.as_str().to_string()).unwrap_or_default();
            g.kv(
                "Tiering Policy",
                match t.cooling_period() {
                    Some(d) if !name.is_empty() => format!("{}, cools after {} days", name, d),
                    _ => name,
                },
            );
        }
        g.kv("Snapshot Policy", o.snapshot_policy().unwrap_or_default());
        g.kv("Copy Tags to Backups", on_off(o.copy_tags_to_backups()));
        if o.storage_virtual_machine_root() == Some(true) {
            g.kv("SVM Root", "yes");
        }
        g.kv("FlexCache", o.flex_cache_endpoint_type().map(|s| s.as_str()).filter(|s| *s != "NONE").unwrap_or_default());
        g.kv("UUID", o.uuid().unwrap_or_default());
        out.group("ONTAP", g);

        if let Some(a) = o.aggregate_configuration() {
            let mut g = Rows::default();
            g.kv("Aggregates", a.aggregates().join(", "));
            g.kv("Constituents", a.total_constituents().map(|c| c.to_string()).unwrap_or_default());
            out.group("Aggregates", g);
        }

        if let Some(s) = o.snaplock_configuration() {
            let period = |p: Option<&aws_sdk_fsx::types::RetentionPeriod>| {
                p.map(|p| fmt_period(p.r#type().map(|t| t.as_str()), p.value())).unwrap_or_default()
            };
            let mut g = Rows::default();
            g.kv("Type", s.snaplock_type().map(|t| t.as_str().to_string()).unwrap_or_default());
            if let Some(r) = s.retention_period() {
                g.kv("Default Retention", period(r.default_retention()));
                g.kv("Minimum Retention", period(r.minimum_retention()));
                g.kv("Maximum Retention", period(r.maximum_retention()));
            }
            g.kv(
                "Autocommit",
                s.autocommit_period()
                    .map(|p| fmt_period(p.r#type().map(|t| t.as_str()), p.value()))
                    .unwrap_or_default(),
            );
            g.kv("Privileged Delete", s.privileged_delete().map(|p| p.as_str().to_string()).unwrap_or_default());
            g.kv("Audit Log Volume", on_off(s.audit_log_volume()));
            g.kv("Append Mode", on_off(s.volume_append_mode_enabled()));
            out.group("SnapLock", g);
        }
    } else if let Some(z) = v.open_zfs_configuration() {
        let gib = |g: Option<i32>| g.filter(|g| *g > 0).map(|g| format!("{} GiB", g)).unwrap_or_default();
        let mut g = Rows::default();
        g.kv("Parent Volume", z.parent_volume_id().unwrap_or_default());
        g.kv("Quota", gib(z.storage_capacity_quota_gib()));
        g.kv("Reservation", gib(z.storage_capacity_reservation_gib()));
        g.kv("Record Size", z.record_size_kib().map(|k| format!("{} KiB", k)).unwrap_or_default());
        g.kv("Compression", z.data_compression_type().map(|c| c.as_str().to_string()).unwrap_or_default());
        g.kv("Read Only", on_off(z.read_only()));
        g.kv("Copy Tags to Snapshots", on_off(z.copy_tags_to_snapshots()));
        if let Some(o) = z.origin_snapshot() {
            g.kv("Origin Snapshot", o.snapshot_arn().unwrap_or_default());
            g.kv("Copy Strategy", o.copy_strategy().map(|c| c.as_str().to_string()).unwrap_or_default());
        }
        out.group("OpenZFS", g);

        // Who can mount it: each client spec with its export options.
        let exports: Vec<(String, String)> = z
            .nfs_exports()
            .iter()
            .flat_map(|e| e.client_configurations())
            .map(|c| (c.clients().unwrap_or("—").to_string(), c.options().join(",")))
            .collect();
        let mut g = Rows::default();
        capped(&mut g, exports);
        out.group("NFS Exports", g);

        let quotas: Vec<(String, String)> = z
            .user_and_group_quotas()
            .iter()
            .map(|q| {
                (
                    format!(
                        "{} {}",
                        q.r#type().map(|t| t.as_str()).unwrap_or("?"),
                        q.id().map(|i| i.to_string()).unwrap_or_default()
                    ),
                    q.storage_capacity_quota_gib().map(|g| format!("{} GiB", g)).unwrap_or_else(|| "—".to_string()),
                )
            })
            .collect();
        let mut g = Rows::default();
        capped(&mut g, quotas);
        out.group("User & Group Quotas", g);
    }

    let actions: Vec<(String, String)> = v
        .administrative_actions()
        .iter()
        .map(FsxAdminAction::from_sdk)
        .map(|a| (a.kind.clone(), a.summary()))
        .collect();
    let mut g = Rows::default();
    capped(&mut g, actions);
    out.group("Updates", g);

    out.0
}

impl FsxVolume {
    fn from_sdk(v: &aws_sdk_fsx::types::Volume) -> Self {
        let tags: HashMap<String, String> = v
            .tags()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or_default().to_string())))
            .collect();
        let volume_type = v
            .volume_type()
            .map(|t| t.as_str().to_string())
            .unwrap_or_default();
        let lifecycle = v
            .lifecycle()
            .map(|l| l.as_str().to_string())
            .unwrap_or_default();

        let mut size_bytes = 0i64;
        let mut path = String::new();
        let mut svm_id = String::new();
        let mut notes: Vec<String> = Vec::new();
        let config_rows = volume_config_rows(v);

        if let Some(o) = v.ontap_configuration() {
            size_bytes = o
                .size_in_bytes()
                .or_else(|| o.size_in_megabytes().map(|m| m as i64 * 1024 * 1024))
                .unwrap_or(0);
            path = o.junction_path().unwrap_or_default().to_string();
            svm_id = o.storage_virtual_machine_id().unwrap_or_default().to_string();
            if let Some(t) = o.ontap_volume_type() {
                notes.push(format!("volume type {}", t.as_str()));
            }
            if o.storage_efficiency_enabled() == Some(true) {
                notes.push("storage efficiency on".to_string());
            }
            if let Some(t) = o.tiering_policy().and_then(|t| t.name()) {
                notes.push(format!("tiering {}", t.as_str()));
            }
            if let Some(p) = o.snapshot_policy() {
                if !p.is_empty() {
                    notes.push(format!("snapshot policy {}", p));
                }
            }
            if let Some(s) = o.security_style() {
                notes.push(format!("security {}", s.as_str()));
            }
        } else if let Some(z) = v.open_zfs_configuration() {
            size_bytes = z
                .storage_capacity_quota_gib()
                .map(|g| g as i64 * 1024 * 1024 * 1024)
                .unwrap_or(0);
            path = z.volume_path().unwrap_or_default().to_string();
            if let Some(r) = z.storage_capacity_reservation_gib() {
                if r > 0 {
                    notes.push(format!("reservation {} GiB", r));
                }
            }
            if let Some(c) = z.data_compression_type() {
                notes.push(format!("compression {}", c.as_str()));
            }
            if z.read_only() == Some(true) {
                notes.push("read-only".to_string());
            }
        }

        Self {
            volume_id: v.volume_id().unwrap_or_default().to_string(),
            name: v.name().unwrap_or_default().to_string(),
            file_system_id: v.file_system_id().unwrap_or_default().to_string(),
            volume_type,
            lifecycle,
            size_bytes,
            path,
            svm_id,
            notes,
            config_rows,
            used_bytes: None,
            utilization_pct: None,
            tags,
        }
    }
}

crate::sections! {
    pub enum FsxVolumeDetailSection,
    pub static FSX_VOLUME_SECTIONS = [
        // The live snapshot loads on drill-in (Overview is the default
        // section) and again on Live, which renders it — both idempotent.
        Overview "Overview" => crate::app::App::trigger_fsx_volume_detail_load,
        Live "Live" => crate::app::App::trigger_fsx_volume_detail_load,
        Snapshots "Snapshots",
        Tags "Tags",
    ]
}

impl Resource for FsxVolume {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FSX_VOLUME_SECTIONS)
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws fsx describe-volumes --volume-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.volume_id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.volume_id
        } else {
            &self.name
        }
    }
    fn resource_type(&self) -> &str {
        "FSx Volume"
    }
    fn state(&self) -> ResourceState {
        match self.lifecycle.as_str() {
            "CREATED" | "AVAILABLE" => ResourceState::Available,
            "CREATING" | "PENDING" | "RESTORING" => ResourceState::Creating,
            "DELETING" => ResourceState::Deleting,
            "FAILED" | "MISCONFIGURED" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.lifecycle, || self.state())
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {}",
            self.name, self.volume_id, self.file_system_id, self.volume_type, self.path, self.svm_id
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        // Rendered via the split pane (fsx_volume_section_lines); this is the
        // flat fallback.
        let mut rows = vec![
            ("Volume ID".to_string(), self.volume_id.clone()),
            ("File System".to_string(), self.file_system_id.clone()),
            ("Type".to_string(), self.volume_type.clone()),
            ("Lifecycle".to_string(), self.lifecycle.clone()),
        ];
        if self.size_bytes > 0 {
            rows.push((
                "Size".to_string(),
                crate::aws::services::efs::fmt_bytes(self.size_bytes),
            ));
        }
        if !self.path.is_empty() {
            rows.push(("Path".to_string(), self.path.clone()));
        }
        if !self.svm_id.is_empty() {
            rows.push(("SVM".to_string(), self.svm_id.clone()));
        }
        if let Some(used) = self.used_bytes {
            rows.push((
                "Used".to_string(),
                crate::aws::services::efs::fmt_bytes(used),
            ));
        }
        if let Some(pct) = self.utilization_pct {
            rows.push(("Utilization".to_string(), format!("{:.1}%", pct)));
        }
        for note in &self.notes {
            rows.push(("  ".to_string(), note.clone()));
        }
        rows.push((String::new(), String::new()));
        rows.push((
            "  press m for usage / latency / tier graphs".to_string(),
            String::new(),
        ));
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/fsx/home?region={}#volume-details/{}",
            region, region, self.volume_id
        ))
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Live snapshot for a volume's detail pane (latest CloudWatch datapoints).
#[derive(Debug, Clone)]
pub struct FsxVolumeSnapshot {
    pub used_bytes: Option<i64>,
    pub utilization_pct: Option<f64>,
    pub read_latency_ms: Option<f64>,
    pub write_latency_ms: Option<f64>,
    pub metadata_latency_ms: Option<f64>,
}

/// One-shot live snapshot of a volume: latest used/utilization and latest
/// read/write/metadata latency (ms = 1000 × `*OperationTime` seconds ÷
/// `*Operations`).
pub async fn fetch_fsx_volume_detail(
    cw: aws_sdk_cloudwatch::Client,
    volume_id: String,
    capacity_bytes: i64,
) -> FsxVolumeSnapshot {
    use aws_sdk_cloudwatch::types::Statistic;
    let published = fewest_by_name(&discover_fsx_metrics(&cw, "VolumeId", &volume_id).await);
    let pick = |candidates: &[&str]| -> Option<(String, Vec<aws_sdk_cloudwatch::types::Dimension>)> {
        candidates
            .iter()
            .find_map(|n| published.get(*n).map(|d| (n.to_string(), d.clone())))
    };

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let start_dt = aws_sdk_cloudwatch::primitives::DateTime::from_secs(now - 3 * 3600);
    let end_dt = aws_sdk_cloudwatch::primitives::DateTime::from_secs(now);

    let (used, util, rt, ro, wt, wo, mt, mo) = tokio::join!(
        latest_value(cw.clone(), pick(&["StorageUsed", "UsedStorageCapacity"]), Statistic::Average, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["StorageCapacityUtilization"]), Statistic::Average, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["DataReadOperationTime"]), Statistic::Sum, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["DataReadOperations"]), Statistic::Sum, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["DataWriteOperationTime"]), Statistic::Sum, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["DataWriteOperations"]), Statistic::Sum, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["MetadataOperationTime"]), Statistic::Sum, start_dt, end_dt),
        latest_value(cw.clone(), pick(&["MetadataOperations"]), Statistic::Sum, start_dt, end_dt),
    );

    // `*OperationTime` is in seconds (the ONTAP guide), not microseconds.
    let lat = |time_s: Option<f64>, ops: Option<f64>| match (time_s, ops) {
        (Some(t), Some(o)) if o > 0.0 => Some(t / o * 1000.0),
        _ => None,
    };
    let used_bytes = used.map(|v| v as i64);
    let utilization_pct = util.or_else(|| match (used, capacity_bytes) {
        (Some(u), c) if c > 0 => Some((u / c as f64) * 100.0),
        _ => None,
    });
    FsxVolumeSnapshot {
        used_bytes,
        utilization_pct,
        read_latency_ms: lat(rt, ro),
        write_latency_ms: lat(wt, wo),
        metadata_latency_ms: lat(mt, mo),
    }
}

/// `DescribeVolumes` filtered to one file system (ONTAP/OpenZFS only; other
/// types return an empty list), then enriches each volume with its live storage
/// usage (latest CloudWatch datapoint) under bounded concurrency.
pub async fn fetch_fsx_volumes(
    client: FsxClient,
    cw: aws_sdk_cloudwatch::Client,
    file_system_id: String,
) -> Result<Vec<FsxVolume>> {
    use aws_sdk_fsx::types::{VolumeFilter, VolumeFilterName};
    use futures::stream::StreamExt;

    let filter = VolumeFilter::builder()
        .name(VolumeFilterName::FileSystemId)
        .values(file_system_id)
        .build();

    let mut volumes = Vec::new();
    let mut paginator = client
        .describe_volumes()
        .filters(filter)
        .into_paginator()
        .send();
    while let Some(page) = paginator.next().await {
        let page = page.map_err(|e| {
            crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))
        })?;
        for v in page.volumes() {
            volumes.push(FsxVolume::from_sdk(v));
        }
    }
    volumes.sort_by(|a, b| a.name.cmp(&b.name));

    // Live usage per volume (best-effort; missing metrics just leave None).
    // Collect owned (id, capacity) first so the futures don't borrow `volumes`.
    let keys: Vec<(String, i64)> =
        volumes.iter().map(|v| (v.volume_id.clone(), v.size_bytes)).collect();
    let usages = futures::stream::iter(keys.into_iter().map(|(id, cap)| {
        let cw = cw.clone();
        async move { fetch_fsx_volume_usage(cw, id, cap).await }
    }))
    .buffer_unordered(8)
    .collect::<Vec<_>>()
    .await;
    for (vol, (used, util)) in volumes.iter_mut().zip(usages) {
        vol.used_bytes = used;
        vol.utilization_pct = util;
    }

    Ok(volumes)
}

/// Latest (used_bytes, utilization_pct) for one volume from `AWS/FSx`
/// (`VolumeId` dimension), discovering the real metric names/dims. Utilization
/// falls back to used/capacity when the percentage metric isn't published.
async fn fetch_fsx_volume_usage(
    cw: aws_sdk_cloudwatch::Client,
    volume_id: String,
    capacity_bytes: i64,
) -> (Option<i64>, Option<f64>) {
    use aws_sdk_cloudwatch::types::Statistic;

    let published = fewest_by_name(&discover_fsx_metrics(&cw, "VolumeId", &volume_id).await);
    let pick = |candidates: &[&str]| -> Option<(String, Vec<aws_sdk_cloudwatch::types::Dimension>)> {
        candidates
            .iter()
            .find_map(|n| published.get(*n).map(|d| (n.to_string(), d.clone())))
    };
    let used_m = pick(&["StorageUsed", "UsedStorageCapacity"]);
    let util_m = pick(&["StorageCapacityUtilization"]);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Last ~3h, 5-min period — take the most recent datapoint.
    let start_dt = aws_sdk_cloudwatch::primitives::DateTime::from_secs(now - 3 * 3600);
    let end_dt = aws_sdk_cloudwatch::primitives::DateTime::from_secs(now);

    let (used, util) = tokio::join!(
        latest_value(cw.clone(), used_m, Statistic::Average, start_dt, end_dt),
        latest_value(cw.clone(), util_m, Statistic::Average, start_dt, end_dt),
    );

    let used_bytes = used.map(|v| v as i64);
    let utilization_pct = util.or_else(|| match (used, capacity_bytes) {
        (Some(u), c) if c > 0 => Some((u / c as f64) * 100.0),
        _ => None,
    });
    (used_bytes, utilization_pct)
}

/// Most-recent datapoint value for a discovered metric, or `None`.
async fn latest_value(
    cw: aws_sdk_cloudwatch::Client,
    metric: Option<(String, Vec<aws_sdk_cloudwatch::types::Dimension>)>,
    stat: aws_sdk_cloudwatch::types::Statistic,
    start_dt: aws_sdk_cloudwatch::primitives::DateTime,
    end_dt: aws_sdk_cloudwatch::primitives::DateTime,
) -> Option<f64> {
    let (name, dims) = metric?;
    let resp = cw
        .get_metric_statistics()
        .namespace("AWS/FSx")
        .metric_name(&name)
        .set_dimensions(Some(dims))
        .start_time(start_dt)
        .end_time(end_dt)
        .period(300)
        .set_statistics(Some(vec![stat]))
        .send()
        .await
        .ok()?;
    // Pick the datapoint with the latest timestamp.
    resp.datapoints()
        .iter()
        .filter_map(|dp| Some((dp.timestamp()?.secs(), dp.average().or_else(|| dp.sum())?)))
        .max_by_key(|(ts, _)| *ts)
        .map(|(_, v)| v)
}

// ═══════════════════════════════════════════════════════════════════════════════
// Backups — lazy section
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone)]
pub struct FsxBackup {
    pub backup_id: String,
    pub backup_type: String, // AUTOMATIC | USER_INITIATED | AWS_BACKUP
    pub lifecycle: String,
    pub progress_percent: i32,
    pub creation_time: String,
    pub volume_id: String, // for ONTAP/OpenZFS volume backups
}

impl FsxBackup {
    fn from_sdk(b: &aws_sdk_fsx::types::Backup) -> Self {
        Self {
            backup_id: b.backup_id().unwrap_or_default().to_string(),
            backup_type: b.r#type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            lifecycle: b.lifecycle().map(|l| l.as_str().to_string()).unwrap_or_default(),
            progress_percent: b.progress_percent().unwrap_or(0),
            creation_time: b
                .creation_time()
                .map(|t| t.to_string())
                .unwrap_or_default(),
            volume_id: b
                .volume()
                .and_then(|v| v.volume_id())
                .unwrap_or_default()
                .to_string(),
        }
    }
}

/// `DescribeBackups` filtered server-side to one file system (`file-system-id`),
/// so it doesn't scan every backup in the account. Page count is capped
/// defensively. Returns newest-first.
pub async fn fetch_fsx_backups(client: FsxClient, file_system_id: String) -> Result<Vec<FsxBackup>> {
    use aws_sdk_fsx::types::{Filter, FilterName};
    let filter = Filter::builder()
        .name(FilterName::FileSystemId)
        .values(file_system_id)
        .build();

    let mut backups = Vec::new();
    let mut paginator = client
        .describe_backups()
        .filters(filter)
        .into_paginator()
        .send();
    let mut pages = 0;
    while let Some(page) = paginator.next().await {
        let page = page.map_err(|e| {
            crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))
        })?;
        for b in page.backups() {
            backups.push(FsxBackup::from_sdk(b));
        }
        pages += 1;
        if pages >= 20 {
            break;
        }
    }
    // Newest first.
    backups.sort_by(|a, b| b.creation_time.cmp(&a.creation_time));
    Ok(backups)
}

// ═══════════════════════════════════════════════════════════════════════════════
// CloudWatch metrics (`m`, the spec view — `aws::metrics::FSX_*`)
// ═══════════════════════════════════════════════════════════════════════════════

/// What `m` charts for a file system. ONTAP and OpenZFS add a breakdown:
/// read/write per volume (`⏎` charts one) and, for ONTAP, storage by tier.
pub fn file_system_metric_target(fs: &FsxFileSystem, volumes: &[(String, String)]) -> crate::aws::metrics::MetricTarget {
    use crate::aws::metrics as m;
    let (kind, specs, volume_specs): (&str, &'static [m::MetricSpec], &'static [m::MetricSpec]) =
        match fs.file_system_type.as_str() {
            "LUSTRE" => ("FSx Lustre", m::FSX_LUSTRE, &[]),
            "ONTAP" => ("FSx ONTAP", m::FSX_ONTAP, m::FSX_ONTAP_VOLUME),
            "OPENZFS" => ("FSx OpenZFS", m::FSX_OPENZFS, m::FSX_OPENZFS_VOLUME),
            _ => ("FSx Windows", m::FSX_WINDOWS, &[]),
        };
    let dimensions = vec![("FileSystemId".to_string(), fs.file_system_id.clone())];
    let breakdown = (!volume_specs.is_empty()).then(|| {
        m::Breakdown::Fsx(FsxBreakdown {
            file_system_id: fs.file_system_id.clone(),
            volume_id: None,
            names: volumes.to_vec(),
            volume_specs,
            tiers: fs.file_system_type == "ONTAP",
        })
    });
    m::MetricTarget {
        title: format!("{kind} · {}", fs.name()),
        namespace: "AWS/FSx".to_string(),
        dimensions: dimensions.clone(),
        specs,
        home: None,
        hint: None,
        extra: Vec::new(),
        breakdown,
        resolve: Some(m::Resolve::Fsx { dimensions, capacity_bytes: fs.storage_capacity_gib as i64 * (1 << 30) }),
        fixed_range: None,
    }
}

/// What `m` charts for one volume: its own storage and traffic, and an
/// ONTAP volume's storage by tier and data type.
pub fn volume_metric_target(vol: &FsxVolume) -> crate::aws::metrics::MetricTarget {
    use crate::aws::metrics as m;
    let ontap = vol.volume_type == "ONTAP";
    let specs = if ontap { m::FSX_ONTAP_VOLUME } else { m::FSX_OPENZFS_VOLUME };
    let dimensions = vec![
        ("FileSystemId".to_string(), vol.file_system_id.clone()),
        ("VolumeId".to_string(), vol.volume_id.clone()),
    ];
    let name = if vol.name.is_empty() { &vol.volume_id } else { &vol.name };
    m::MetricTarget {
        title: format!("FSx volume · {name}"),
        namespace: "AWS/FSx".to_string(),
        dimensions: dimensions.clone(),
        specs,
        home: None,
        hint: None,
        extra: Vec::new(),
        breakdown: ontap.then(|| {
            m::Breakdown::Fsx(FsxBreakdown {
                file_system_id: vol.file_system_id.clone(),
                volume_id: Some(vol.volume_id.clone()),
                names: Vec::new(),
                volume_specs: &[],
                tiers: true,
            })
        }),
        resolve: Some(m::Resolve::Fsx { dimensions, capacity_bytes: vol.size_bytes }),
        fixed_range: None,
    }
}

/// How one of a set's metrics is published for this resource.
#[derive(Debug, PartialEq)]
enum Published {
    /// Under exactly the target's dimensions.
    Exact,
    /// Under one other set: re-key the row to it (ONTAP's SSD utilisation
    /// carries `StorageTier` + `DataType`).
    At(Vec<(String, String)>),
    /// Once per storage target or server (Lustre): one series over all of
    /// them, the schema's dimension names.
    Each(Vec<String>),
}

/// The variant of `metric` a row should chart, given every variant
/// `ListMetrics` returned for the target. A file system's own rows never
/// take a volume's variant.
fn published(
    metric: &str,
    variants: &[(String, Vec<(String, String)>)],
    target: &[(String, String)],
) -> Option<Published> {
    let is_volume = target.iter().any(|(n, _)| n == "VolumeId");
    let mut sorted_target = target.to_vec();
    sorted_target.sort();
    let candidates: Vec<Vec<(String, String)>> = variants
        .iter()
        .filter(|(n, d)| n == metric && (is_volume || !d.iter().any(|(k, _)| k == "VolumeId")))
        .map(|(_, d)| {
            let mut d = d.clone();
            d.sort();
            d
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if candidates.contains(&sorted_target) {
        return Some(Published::Exact);
    }
    let extra = |d: &[(String, String)]| d.iter().filter(|kv| !sorted_target.contains(kv)).cloned().collect::<Vec<_>>();
    // Storage tier / data type: pick the whole-of-tier cell (`DataType=All`,
    // the SSD tier), not a sum that would count it twice.
    let tiered = candidates.iter().all(|d| extra(d).iter().all(|(k, _)| k == "StorageTier" || k == "DataType"));
    if tiered || candidates.len() == 1 {
        let score = |d: &Vec<(String, String)>| {
            extra(d)
                .iter()
                .map(|(k, v)| match (k.as_str(), v.as_str()) {
                    ("DataType", "All") | ("StorageTier", "SSD") | ("StorageTier", "All") => 1,
                    _ => 0,
                })
                .sum::<i32>()
        };
        return candidates.iter().max_by_key(|d| score(d)).cloned().map(Published::At);
    }
    // One series per target or server: the schema most of them share.
    let mut schemas: HashMap<Vec<String>, usize> = HashMap::new();
    for d in &candidates {
        *schemas.entry(d.iter().map(|(k, _)| k.clone()).collect()).or_default() += 1;
    }
    schemas.into_iter().max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0))).map(|(s, _)| Published::Each(s))
}

/// The `{Name}` placeholders of a math row.
fn expression_metrics(expr: &str) -> Vec<&str> {
    expr.split('{').skip(1).filter_map(|s| s.split_once('}').map(|(name, _)| name)).collect()
}

/// `Resolve::Fsx`: keep the rows this file system publishes, each under the
/// dimensions it's published with, and fold a per-target metric into one
/// series — the busiest server for a utilisation, the sum otherwise. A math
/// row stays when everything it reads does. When `ListMetrics` fails or
/// finds nothing, the set is left as it is: the fetch then says what's
/// wrong row by row, instead of the view going quiet.
pub async fn resolve_metrics(
    cw: &aws_sdk_cloudwatch::Client,
    target: &[(String, String)],
    capacity_bytes: i64,
    queries: &[crate::aws::metrics::MetricQuery],
) -> crate::aws::metrics::TargetFix {
    use crate::aws::metrics::TargetFix;
    match discover_target_metrics(cw, target).await {
        Ok(variants) if !variants.is_empty() => {
            TargetFix { curated: Some(curate(&variants, target, capacity_bytes, queries)), ..Default::default() }
        }
        _ => TargetFix::default(),
    }
}

/// [`resolve_metrics`] once `ListMetrics` has answered: the set to chart.
fn curate(
    variants: &[(String, Vec<(String, String)>)],
    target: &[(String, String)],
    capacity_bytes: i64,
    queries: &[crate::aws::metrics::MetricQuery],
) -> Vec<crate::aws::metrics::MetricQuery> {
    use crate::aws::metrics::{Agg, MetricQuery, Search, Unit};
    let mut kept: Vec<MetricQuery> = Vec::new();
    for q in queries.iter().filter(|q| q.expression.is_none()) {
        let mut q = q.clone();
        match published(&q.metric, variants, target) {
            None => continue,
            Some(Published::Exact) => {}
            Some(Published::At(dims)) => q.dimensions = dims,
            Some(Published::Each(schema)) => {
                let (agg, note) = if q.unit == Unit::Percent { (Agg::Max, " (max)") } else { (Agg::Sum, "") };
                q.search = Some(Search { agg, schema: Some(schema.join(",")), token: false });
                q.label.push_str(note);
            }
        }
        kept.push(q);
    }
    let has = |kept: &[MetricQuery], name: &str| kept.iter().any(|k| k.metric == name);
    // Back in the set's order, with the math rows whose inputs survived.
    let mut set: Vec<MetricQuery> = Vec::new();
    for q in queries {
        match (&q.expression, q.metric.is_empty()) {
            (Some(expr), true) => {
                if expression_metrics(expr).iter().all(|n| has(&kept, n)) {
                    set.push(q.clone());
                }
            }
            _ => {
                if let Some(k) = kept.iter().find(|k| k.metric == q.metric) {
                    set.push(k.clone());
                }
            }
        }
    }
    // Windows publishes free bytes always, the percentage only above
    // 32 MBps: work it out from the configured size.
    if !set.iter().any(|q| q.label == "Storage used" || q.metric == "StorageCapacityUtilization")
        && has(&set, "FreeStorageCapacity")
        && capacity_bytes > 0
    {
        let free = set.iter().find(|q| q.metric == "FreeStorageCapacity").cloned().unwrap();
        let free = MetricQuery { search: None, ..free };
        set.insert(
            0,
            MetricQuery {
                metric: String::new(),
                label: "Storage used".to_string(),
                unit: Unit::Percent,
                rate: false,
                group: None,
                expression: Some(format!("100*(1-{{FreeStorageCapacity}}/{capacity_bytes})")),
                ..free
            },
        );
    }
    set
}

/// `ListMetrics(AWS/FSx)` for every variant carrying all of the target's
/// dimensions (Lustre: one per storage target, so several pages).
async fn discover_target_metrics(
    cw: &aws_sdk_cloudwatch::Client,
    target: &[(String, String)],
) -> std::result::Result<Vec<(String, Vec<(String, String)>)>, String> {
    use aws_sdk_cloudwatch::types::DimensionFilter;
    let filters: Vec<DimensionFilter> =
        target.iter().map(|(n, v)| DimensionFilter::builder().name(n).value(v).build()).collect();
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..10 {
        let resp = cw
            .list_metrics()
            .namespace("AWS/FSx")
            .set_dimensions(Some(filters.clone()))
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        for metric in resp.metrics() {
            let dims = metric
                .dimensions()
                .iter()
                .map(|d| (d.name().unwrap_or_default().to_string(), d.value().unwrap_or_default().to_string()))
                .collect();
            out.push((metric.metric_name().unwrap_or_default().to_string(), dims));
        }
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    Ok(out)
}

/// An ONTAP / OpenZFS file system's tables beside the chart: read and
/// write per volume over the range, and (ONTAP) used storage by tier and by
/// data type, for the file system or one volume.
#[derive(Debug, Clone)]
pub struct FsxBreakdown {
    pub file_system_id: String,
    /// The volume a volume's own view breaks down; `None` for a file system.
    pub volume_id: Option<String>,
    /// Volume id → name, for the rows (ids the SEARCH finds stay ids).
    pub names: Vec<(String, String)>,
    /// What `⏎` charts for a volume row; empty, no Volumes table.
    pub volume_specs: &'static [crate::aws::metrics::MetricSpec],
    /// ONTAP: StorageUsed by `StorageTier` / `DataType`.
    pub tiers: bool,
}

impl FsxBreakdown {
    pub async fn fetch(
        &self,
        cw: &aws_sdk_cloudwatch::Client,
        range: MetricsTimeRange,
        end: i64,
    ) -> std::result::Result<crate::aws::metrics::BreakdownData, String> {
        use aws_sdk_cloudwatch::types::MetricDataQuery;
        let period = range.period_secs();
        let fs = &self.file_system_id;
        let mut queries = Vec::new();
        if self.volume_id.is_none() && !self.volume_specs.is_empty() {
            for (id, metric) in [("r", "DataReadBytes"), ("w", "DataWriteBytes")] {
                queries.push(
                    MetricDataQuery::builder()
                        .id(id)
                        .expression(format!(
                            "SEARCH('{{AWS/FSx,FileSystemId,VolumeId}} MetricName=\"{metric}\" FileSystemId=\"{fs}\"', 'Sum', {period})"
                        ))
                        .label("${PROP('Dim.VolumeId')}")
                        .build(),
                );
            }
        }
        if self.tiers {
            let (schema, filter) = match &self.volume_id {
                Some(v) => (",VolumeId", format!(" VolumeId=\"{v}\"")),
                None => ("", String::new()),
            };
            queries.push(
                MetricDataQuery::builder()
                    .id("t")
                    .expression(format!(
                        "SEARCH('{{AWS/FSx,DataType,FileSystemId,StorageTier{schema}}} MetricName=\"StorageUsed\" FileSystemId=\"{fs}\"{filter}', 'Average', {period})"
                    ))
                    .label("${PROP('Dim.StorageTier')}|${PROP('Dim.DataType')}")
                    .build(),
            );
        }
        if queries.is_empty() {
            return Ok(Default::default());
        }

        // Range totals for the volumes; the latest value for storage.
        let mut read: HashMap<String, f64> = HashMap::new();
        let mut write: HashMap<String, f64> = HashMap::new();
        let mut stored: HashMap<String, (i64, f64)> = HashMap::new();
        let mut token: Option<String> = None;
        loop {
            let resp = cw
                .get_metric_data()
                .set_metric_data_queries(Some(queries.clone()))
                .start_time(aws_sdk_cloudwatch::primitives::DateTime::from_secs(end - range.duration_secs()))
                .end_time(aws_sdk_cloudwatch::primitives::DateTime::from_secs(end))
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            for r in resp.metric_data_results() {
                let label = r.label().unwrap_or_default().to_string();
                match r.id().unwrap_or_default() {
                    "r" => *read.entry(label).or_default() += r.values().iter().sum::<f64>(),
                    "w" => *write.entry(label).or_default() += r.values().iter().sum::<f64>(),
                    _ => {
                        let latest = r.timestamps().iter().zip(r.values()).max_by_key(|(t, _)| t.secs());
                        if let Some((t, v)) = latest {
                            let slot = stored.entry(label).or_insert((t.secs(), *v));
                            if t.secs() >= slot.0 {
                                *slot = (t.secs(), *v);
                            }
                        }
                    }
                }
            }
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                break;
            }
        }

        let mut tables = Vec::new();
        if self.volume_id.is_none() && !self.volume_specs.is_empty() {
            tables.push(self.volumes_table(&read, &write));
        }
        let cells: Vec<(String, String, f64)> = stored
            .into_iter()
            .filter_map(|(label, (_, v))| {
                let (tier, data) = label.split_once('|')?;
                Some((tier.to_string(), data.to_string(), v))
            })
            .collect();
        let (by_tier, by_type) = fold_storage(&cells);
        for (title, rows) in [("Used by tier · now", by_tier), ("Used by data type · now", by_type)] {
            if !rows.is_empty() {
                tables.push(crate::aws::metrics::BreakdownTable {
                    title: title.to_string(),
                    columns: &["Used"],
                    rows: rows.into_iter().map(|(n, v)| (n, vec![v])).collect(),
                    unit: crate::aws::metrics::Unit::Bytes,
                    drill: None,
                });
            }
        }
        Ok(crate::aws::metrics::BreakdownData { summary: None, tables })
    }

    /// Every volume of the file system, busiest first: the ones the SEARCH
    /// found traffic for, then the known ones it didn't, at zero.
    fn volumes_table(&self, read: &HashMap<String, f64>, write: &HashMap<String, f64>) -> crate::aws::metrics::BreakdownTable {
        use crate::aws::metrics::{BreakdownTable, Drill, Unit};
        let mut ids: Vec<String> = read.keys().chain(write.keys()).cloned().collect();
        ids.extend(self.names.iter().map(|(id, _)| id.clone()));
        ids.sort();
        ids.dedup();
        let total = |id: &String| read.get(id).copied().unwrap_or(0.0) + write.get(id).copied().unwrap_or(0.0);
        ids.sort_by(|a, b| total(b).partial_cmp(&total(a)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.cmp(b)));
        let name = |id: &String| {
            self.names.iter().find(|(i, n)| i == id && !n.is_empty()).map_or_else(|| id.clone(), |(_, n)| n.clone())
        };
        BreakdownTable {
            title: format!("Volumes ({})", ids.len()),
            columns: &["Read", "Write"],
            rows: ids
                .iter()
                .map(|id| (name(id), vec![read.get(id).copied().unwrap_or(0.0), write.get(id).copied().unwrap_or(0.0)]))
                .collect(),
            unit: Unit::Bytes,
            drill: Some(Drill {
                namespace: "AWS/FSx",
                specs: self.volume_specs,
                dimensions: ids
                    .iter()
                    .map(|id| {
                        vec![("FileSystemId".to_string(), self.file_system_id.clone()), ("VolumeId".to_string(), id.clone())]
                    })
                    .collect(),
            }),
        }
    }
}

/// `StorageUsed` cells `(tier, data type, bytes)` as two tables, largest
/// first. By tier reads the `DataType=All` cells; by data type reads the
/// `StorageTier=All` cells when there are any, else sums each type across
/// tiers — either way nothing is counted twice.
fn fold_storage(cells: &[(String, String, f64)]) -> (Vec<(String, f64)>, Vec<(String, f64)>) {
    let all = |s: &str| s.eq_ignore_ascii_case("All");
    let mut by_tier: HashMap<String, f64> = HashMap::new();
    let tier_rollups = cells.iter().any(|(t, d, _)| all(d) && !all(t));
    for (t, _, v) in cells.iter().filter(|(t, d, _)| !all(t) && (all(d) || !tier_rollups)) {
        *by_tier.entry(pretty_tier(t)).or_default() += v;
    }
    let mut by_type: HashMap<String, f64> = HashMap::new();
    let type_rollups = cells.iter().any(|(t, d, _)| all(t) && !all(d));
    for (_, d, v) in cells.iter().filter(|(t, d, _)| !all(d) && (all(t) || !type_rollups)) {
        *by_type.entry(d.clone()).or_default() += v;
    }
    let sorted = |m: HashMap<String, f64>| {
        let mut v: Vec<(String, f64)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));
        v
    };
    (sorted(by_tier), sorted(by_type))
}

fn pretty_tier(t: &str) -> String {
    match t {
        "StandardCapacityPool" => "Capacity Pool".to_string(),
        other => other.to_string(),
    }
}

/// `ListMetrics(AWS/FSx)` filtered to one dimension (`FileSystemId` or
/// `VolumeId`), returning every (metric name, dimension set) variant published.
async fn discover_fsx_metrics(
    cw: &aws_sdk_cloudwatch::Client,
    dim_name: &str,
    dim_value: &str,
) -> Vec<(String, Vec<aws_sdk_cloudwatch::types::Dimension>)> {
    use aws_sdk_cloudwatch::types::DimensionFilter;
    let mut out: Vec<(String, Vec<aws_sdk_cloudwatch::types::Dimension>)> = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..5 {
        let mut req = cw.list_metrics().namespace("AWS/FSx").dimensions(
            DimensionFilter::builder()
                .name(dim_name)
                .value(dim_value)
                .build(),
        );
        if let Some(t) = &token {
            req = req.next_token(t);
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(_) => break,
        };
        for m in resp.metrics() {
            if let Some(name) = m.metric_name() {
                out.push((name.to_string(), m.dimensions().to_vec()));
            }
        }
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    out
}

/// Collapse discovery variants to each metric name's most-aggregate
/// (fewest-dimension) variant — the file-system-wide / volume-wide value.
fn fewest_by_name(
    variants: &[(String, Vec<aws_sdk_cloudwatch::types::Dimension>)],
) -> HashMap<String, Vec<aws_sdk_cloudwatch::types::Dimension>> {
    let mut published: HashMap<String, Vec<aws_sdk_cloudwatch::types::Dimension>> = HashMap::new();
    for (name, dims) in variants {
        match published.get(name) {
            Some(existing) if existing.len() <= dims.len() => {}
            _ => {
                published.insert(name.clone(), dims.clone());
            }
        }
    }
    published
}

#[cfg(test)]
mod metrics_tests {
    use super::*;
    use crate::aws::metrics::{self as m, MetricQuery, MetricSpec, MetricTarget};

    const FS: &str = "fs-1";

    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn at(metric: &str, extra: &[(&str, &str)]) -> (String, Vec<(String, String)>) {
        let mut dims = kv(&[("FileSystemId", FS)]);
        dims.extend(kv(extra));
        (metric.to_string(), dims)
    }

    fn set_of(specs: &'static [MetricSpec], dims: Vec<(String, String)>) -> Vec<MetricQuery> {
        MetricTarget {
            title: String::new(),
            namespace: "AWS/FSx".into(),
            dimensions: dims,
            specs,
            home: None,
            hint: None,
            extra: Vec::new(),
            breakdown: None,
            resolve: None,
            fixed_range: None,
        }
        .curated_queries()
    }

    fn labels(set: &[MetricQuery]) -> Vec<&str> {
        set.iter().map(|q| q.label.as_str()).collect()
    }

    /// A Windows file system under 32 MBps publishes only the six basics:
    /// the rest go, and the utilisation it can't publish is worked out
    /// from its free bytes and size.
    #[test]
    fn a_small_windows_file_system_keeps_what_it_publishes() {
        let fs = kv(&[("FileSystemId", FS)]);
        let variants: Vec<_> = ["FreeStorageCapacity", "DataReadBytes", "DataWriteBytes", "DataReadOperations", "DataWriteOperations", "MetadataOperations"]
            .iter()
            .map(|n| at(n, &[]))
            .collect();
        let set = curate(&variants, &fs, 32 << 30, &set_of(m::FSX_WINDOWS, fs.clone()));
        assert_eq!(labels(&set), ["Storage used", "Free storage", "Read", "Write", "Read IOPS", "Write IOPS", "Metadata IOPS"]);
        assert_eq!(set[0].expression.as_deref(), Some("100*(1-{FreeStorageCapacity}/34359738368)"));
        assert!(set[1..].iter().all(|q| q.expression.is_none() && q.dimensions == fs), "published as asked");
    }

    /// Lustre publishes capacity per storage target and utilisation per
    /// server: one series each, summed or the busiest. Charting one target
    /// would show a sliver of the file system.
    #[test]
    fn lustre_folds_each_target_s_series_into_one() {
        let fs = kv(&[("FileSystemId", FS)]);
        let variants = vec![
            at("FreeDataStorageCapacity", &[("StorageTargetId", "OST0000")]),
            at("FreeDataStorageCapacity", &[("StorageTargetId", "OST0001")]),
            at("StorageCapacityUtilization", &[("StorageTargetId", "OST0000")]),
            at("StorageCapacityUtilization", &[("StorageTargetId", "OST0001")]),
            at("NetworkThroughputUtilization", &[("FileServer", "OSS0000")]),
            at("NetworkThroughputUtilization", &[("FileServer", "OSS0002")]),
            at("DataReadBytes", &[]),
        ];
        let set = curate(&variants, &fs, 1200 << 30, &set_of(m::FSX_LUSTRE, fs.clone()));
        assert_eq!(labels(&set), ["Storage used (max)", "Free storage", "Read", "Network (max)"]);
        let free = set.iter().find(|q| q.metric == "FreeDataStorageCapacity").unwrap();
        assert_eq!(
            free.search_expression(300).as_deref(),
            Some("SUM(SEARCH('{AWS/FSx,FileSystemId,StorageTargetId} MetricName=\"FreeDataStorageCapacity\" FileSystemId=\"fs-1\"', 'Average', 300))")
        );
        let net = set.iter().find(|q| q.metric == "NetworkThroughputUtilization").unwrap();
        assert!(net.search_expression(60).unwrap().starts_with("MAX(SEARCH('{AWS/FSx,FileServer,FileSystemId}"), "{net:?}");
        assert!(set.iter().find(|q| q.metric == "DataReadBytes").unwrap().search.is_none());
    }

    /// ONTAP's utilisation is per tier: the SSD tier's, not a sum with the
    /// capacity pool. Latency stays only where its operation time is
    /// published, and a volume's series never stand in for the file
    /// system's.
    #[test]
    fn ontap_charts_the_ssd_tier_and_the_latency_it_can() {
        let fs = kv(&[("FileSystemId", FS)]);
        let variants = vec![
            at("StorageCapacityUtilization", &[("StorageTier", "SSD"), ("DataType", "All")]),
            at("StorageCapacityUtilization", &[("StorageTier", "StandardCapacityPool"), ("DataType", "All")]),
            at("StorageUsed", &[]),
            at("StorageUsed", &[("StorageTier", "SSD"), ("DataType", "All")]),
            at("DataReadOperations", &[]),
            at("DataReadOperationTime", &[]),
            at("DataWriteOperations", &[]),
            at("DataReadBytes", &[("VolumeId", "fsvol-1")]),
        ];
        let set = curate(&variants, &fs, 1 << 40, &set_of(m::FSX_ONTAP, fs.clone()));
        assert_eq!(labels(&set), ["SSD used", "Used storage", "Read IOPS", "Write IOPS", "Read latency", "Read time"]);
        let ssd = &set[0];
        assert!(ssd.dimensions.contains(&("StorageTier".into(), "SSD".into())), "{ssd:?}");
        assert_eq!(set[1].dimensions, fs, "the file system's own StorageUsed");
        assert!(set.last().unwrap().hidden, "the latency's input, last");
    }

    #[test]
    fn a_volume_charts_its_own_series() {
        let vol = kv(&[("FileSystemId", FS), ("VolumeId", "fsvol-1")]);
        let mut used = at("StorageUsed", &[("VolumeId", "fsvol-1")]);
        used.1.reverse();
        let variants = vec![used, at("DataReadBytes", &[("VolumeId", "fsvol-1")])];
        let set = curate(&variants, &vol, 1 << 30, &set_of(m::FSX_ONTAP_VOLUME, vol.clone()));
        assert_eq!(labels(&set), ["Used storage", "Read"], "dimension order doesn't matter");
    }

    #[test]
    fn nothing_published_is_no_row() {
        let fs = kv(&[("FileSystemId", FS)]);
        assert_eq!(published("CPUUtilization", &[at("DataReadBytes", &[])], &fs), None);
    }

    /// Used storage by tier reads the `DataType=All` cells and by data type
    /// sums the tiers: nothing counted twice.
    #[test]
    fn storage_folds_by_tier_and_by_data_type() {
        let cell = |t: &str, d: &str, v: f64| (t.to_string(), d.to_string(), v);
        let cells = vec![
            cell("SSD", "All", 10.0),
            cell("StandardCapacityPool", "All", 30.0),
            cell("SSD", "User", 8.0),
            cell("SSD", "Snapshot", 2.0),
            cell("StandardCapacityPool", "User", 30.0),
        ];
        let (tier, kind) = fold_storage(&cells);
        assert_eq!(tier, [("Capacity Pool".to_string(), 30.0), ("SSD".to_string(), 10.0)]);
        assert_eq!(kind, [("User".to_string(), 38.0), ("Snapshot".to_string(), 2.0)]);
    }

    #[test]
    fn the_volumes_table_lists_every_volume_busiest_first() {
        let b = FsxBreakdown {
            file_system_id: FS.into(),
            volume_id: None,
            names: vec![("fsvol-1".into(), "home".into()), ("fsvol-2".into(), "scratch".into())],
            volume_specs: m::FSX_ONTAP_VOLUME,
            tiers: true,
        };
        let read = HashMap::from([("fsvol-2".to_string(), 5e9), ("fsvol-9".to_string(), 1e9)]);
        let t = b.volumes_table(&read, &HashMap::new());
        let names: Vec<&str> = t.rows.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["scratch", "fsvol-9", "home"], "an unnamed id stays an id; a quiet volume is still listed");
        let drill = t.drill.as_ref().unwrap();
        assert_eq!(drill.dimensions[0], kv(&[("FileSystemId", FS), ("VolumeId", "fsvol-2")]));
        let (header, rows) = t.text(80, 10);
        assert!(header.contains("Read") && rows[0].contains("GB"), "{header} / {rows:?}");
        let quiet = b.volumes_table(&HashMap::new(), &HashMap::new());
        let (header, _) = quiet.text(80, 10);
        assert!(header.contains("Read") && header.contains("Write"), "a quiet table still says what it counts: {header}");
    }

    // ── Ingestion: what the pane shows from DescribeFileSystems / Volumes ──

    fn row<'a>(rows: &'a [(String, String)], key: &str) -> Option<&'a str> {
        rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn ontap_shows_its_management_and_intercluster_endpoints() {
        use aws_sdk_fsx::types::*;
        let ep = |dns: &str, ips: &[&str]| {
            let mut b = FileSystemEndpoint::builder().dns_name(dns);
            for ip in ips {
                b = b.ip_addresses(*ip);
            }
            b.build()
        };
        let fs = FileSystem::builder()
            .file_system_id("fs-1")
            .file_system_type(FileSystemType::Ontap)
            .ontap_configuration(
                OntapFileSystemConfiguration::builder()
                    .deployment_type(OntapDeploymentType::MultiAz1)
                    .throughput_capacity(512)
                    .ha_pairs(1)
                    .endpoints(
                        FileSystemEndpoints::builder()
                            .management(ep("management.fs-1.fsx.aws", &["10.0.1.5"]))
                            .intercluster(ep("intercluster.fs-1.fsx.aws", &["10.0.1.6", "10.0.2.6"]))
                            .build(),
                    )
                    .route_table_ids("rtb-1")
                    .weekly_maintenance_start_time("7:05:00")
                    .automatic_backup_retention_days(0)
                    .build(),
            )
            .administrative_actions(
                AdministrativeAction::builder()
                    .administrative_action_type(AdministrativeActionType::ThroughputOptimization)
                    .status(Status::InProgress)
                    .progress_percent(40)
                    .build(),
            )
            .build();
        let f = FsxFileSystem::from_sdk(&fs);
        assert_eq!(row(&f.endpoint_rows, "Management IPs"), Some("10.0.1.5"));
        assert_eq!(row(&f.endpoint_rows, "Intercluster IPs"), Some("10.0.1.6, 10.0.2.6"));
        assert_eq!(f.throughput_mbps, 512);
        assert_eq!(row(&f.network_rows, "Route Tables"), Some("rtb-1"));
        assert_eq!(row(&f.config_rows, "Weekly Window"), Some("Sun 05:00 UTC"));
        assert_eq!(row(&f.config_rows, "Automatic Backups"), Some("off"));
        assert_eq!(row(&f.config_rows, "Daily Start"), None, "no start time when backups are off");
        assert!(f.search_text().contains("10.0.1.5"), "a management IP finds its file system");
        assert!(f.admin_actions[0].in_flight());
        assert!(f.admin_actions[0].summary().starts_with("IN_PROGRESS 40%"));
    }

    #[test]
    fn windows_shows_self_managed_ad_and_never_drops_the_secret_reference() {
        use aws_sdk_fsx::types::*;
        let fs = FileSystem::builder()
            .file_system_id("fs-2")
            .file_system_type(FileSystemType::Windows)
            .dns_name("amznfsx.corp.example.com")
            .windows_configuration(
                WindowsFileSystemConfiguration::builder()
                    .preferred_file_server_ip("10.0.1.9")
                    .remote_administration_endpoint("amznfsxadmin.corp.example.com")
                    .aliases(Alias::builder().name("files.corp.example.com").lifecycle(AliasLifecycle::Available).build())
                    .self_managed_active_directory_configuration(
                        SelfManagedActiveDirectoryAttributes::builder()
                            .domain_name("corp.example.com")
                            .dns_ips("10.0.0.10")
                            .dns_ips("10.0.0.11")
                            .user_name("svc-fsx")
                            .domain_join_service_account_secret("arn:aws:secretsmanager:us-east-1:123456789012:secret:fsx-join")
                            .build(),
                    )
                    .automatic_backup_retention_days(7)
                    .daily_automatic_backup_start_time("03:00")
                    .build(),
            )
            .build();
        let f = FsxFileSystem::from_sdk(&fs);
        assert_eq!(row(&f.endpoint_rows, "Remote Admin Endpoint"), Some("amznfsxadmin.corp.example.com"));
        assert_eq!(row(&f.endpoint_rows, "Alias"), Some("files.corp.example.com"));
        assert_eq!(row(&f.config_rows, "DNS Servers"), Some("10.0.0.10, 10.0.0.11"));
        assert_eq!(row(&f.config_rows, "Service Account"), Some("svc-fsx"));
        assert!(row(&f.config_rows, "Service Account Secret").unwrap().starts_with("arn:aws:secretsmanager:"));
        assert_eq!(row(&f.config_rows, "Automatic Backups"), Some("kept 7 days"));
        assert_eq!(row(&f.config_rows, "Daily Start"), Some("03:00 UTC"));
    }

    #[test]
    fn lustre_gives_its_mount_target() {
        use aws_sdk_fsx::types::*;
        let fs = FileSystem::builder()
            .file_system_id("fs-3")
            .file_system_type(FileSystemType::Lustre)
            .file_system_type_version("2.15")
            .dns_name("fs-3.fsx.us-east-1.amazonaws.com")
            .lustre_configuration(
                LustreFileSystemConfiguration::builder()
                    .mount_name("abcdefgh")
                    .per_unit_storage_throughput(250)
                    .build(),
            )
            .build();
        let f = FsxFileSystem::from_sdk(&fs);
        assert_eq!(row(&f.endpoint_rows, "Mount Target"), Some("fs-3.fsx.us-east-1.amazonaws.com@tcp:/abcdefgh"));
        assert_eq!(row(&f.config_rows, "Throughput"), Some("250 MB/s/TiB"));
        assert_eq!(f.type_version, "2.15");
        assert!(!f.config_rows.iter().any(|(k, _)| k == "Data Repository (S3)"), "no legacy S3 link, no group");
    }

    #[test]
    fn an_openzfs_volume_lists_who_can_mount_it() {
        use aws_sdk_fsx::types::*;
        let v = Volume::builder()
            .volume_id("fsvol-1")
            .volume_type(VolumeType::Openzfs)
            .open_zfs_configuration(
                OpenZfsVolumeConfiguration::builder()
                    .volume_path("/fsx/data")
                    .record_size_kib(128)
                    .nfs_exports(
                        OpenZfsNfsExport::builder()
                            .client_configurations(
                                OpenZfsClientConfiguration::builder()
                                    .clients("10.0.0.0/16")
                                    .options("rw")
                                    .options("crossmnt")
                                    .build(),
                            )
                            .build(),
                    )
                    .build(),
            )
            .build();
        let vol = FsxVolume::from_sdk(&v);
        assert_eq!(row(&vol.config_rows, "10.0.0.0/16"), Some("rw,crossmnt"));
        assert_eq!(row(&vol.config_rows, "Record Size"), Some("128 KiB"));
        assert!(!vol.config_rows.iter().any(|(k, _)| k == "User & Group Quotas"), "no quotas, no group");
    }

    #[test]
    fn an_ontap_volume_shows_tiering_and_snaplock() {
        use aws_sdk_fsx::types::*;
        let v = Volume::builder()
            .volume_id("fsvol-2")
            .volume_type(VolumeType::Ontap)
            .ontap_configuration(
                OntapVolumeConfiguration::builder()
                    .volume_style(VolumeStyle::Flexgroup)
                    .tiering_policy(TieringPolicy::builder().name(TieringPolicyName::Auto).cooling_period(31).build())
                    .snaplock_configuration(
                        SnaplockConfiguration::builder()
                            .snaplock_type(SnaplockType::Compliance)
                            .retention_period(
                                SnaplockRetentionPeriod::builder()
                                    .default_retention(RetentionPeriod::builder().r#type(RetentionPeriodType::Days).value(30).build())
                                    .minimum_retention(RetentionPeriod::builder().r#type(RetentionPeriodType::Days).value(1).build())
                                    .maximum_retention(RetentionPeriod::builder().r#type(RetentionPeriodType::Infinite).build())
                                    .build(),
                            )
                            .build(),
                    )
                    .build(),
            )
            .build();
        let vol = FsxVolume::from_sdk(&v);
        assert_eq!(row(&vol.config_rows, "Volume Style"), Some("FLEXGROUP"));
        assert_eq!(row(&vol.config_rows, "Tiering Policy"), Some("AUTO, cools after 31 days"));
        assert_eq!(row(&vol.config_rows, "Default Retention"), Some("30 DAYS"));
        assert_eq!(row(&vol.config_rows, "Maximum Retention"), Some("infinite"));
    }

    #[test]
    fn an_svm_shows_its_client_endpoints_and_ad_join() {
        use aws_sdk_fsx::types::*;
        let ep = |dns: &str, ip: &str| SvmEndpoint::builder().dns_name(dns).ip_addresses(ip).build();
        let s = StorageVirtualMachine::builder()
            .storage_virtual_machine_id("svm-1")
            .name("prod")
            .file_system_id("fs-1")
            .lifecycle(StorageVirtualMachineLifecycle::Created)
            .endpoints(
                SvmEndpoints::builder()
                    .nfs(ep("svm-1.fs-1.fsx.aws", "10.0.1.20"))
                    .smb(ep("PROD.corp.example.com", "10.0.1.20"))
                    .management(ep("svm-1.fs-1.fsx.aws", "10.0.1.21"))
                    .build(),
            )
            .active_directory_configuration(
                SvmActiveDirectoryConfiguration::builder()
                    .net_bios_name("PROD")
                    .self_managed_active_directory_configuration(
                        SelfManagedActiveDirectoryAttributes::builder().domain_name("corp.example.com").build(),
                    )
                    .build(),
            )
            .build();
        let svm = FsxSvm::from_sdk(&s);
        assert_eq!(row(&svm.endpoint_rows, "NFS IPs"), Some("10.0.1.20"));
        assert_eq!(row(&svm.endpoint_rows, "SMB DNS"), Some("PROD.corp.example.com"));
        assert_eq!(row(&svm.endpoint_rows, "Management IPs"), Some("10.0.1.21"));
        assert_eq!(row(&svm.endpoint_rows, "iSCSI DNS"), None, "no iSCSI endpoint, no row");
        assert_eq!(row(&svm.ad_rows, "NetBIOS Name"), Some("PROD"));
        assert_eq!(row(&svm.ad_rows, "Domain"), Some("corp.example.com"));
        assert!(svm.search_text().contains("10.0.1.20"), "an NFS IP finds its SVM");
        assert_eq!(svm.state(), ResourceState::Available);
    }

    #[test]
    fn a_data_repository_says_what_syncs_each_way() {
        use aws_sdk_fsx::types::*;
        let a = DataRepositoryAssociation::builder()
            .association_id("dra-1")
            .file_system_id("fs-3")
            .lifecycle(DataRepositoryLifecycle::Available)
            .file_system_path("/ns1")
            .data_repository_path("s3://lake/raw")
            .s3(
                S3DataRepositoryConfiguration::builder()
                    .auto_import_policy(AutoImportPolicy::builder().events(EventType::New).events(EventType::Changed).build())
                    .build(),
            )
            .imported_file_chunk_size(1024)
            .build();
        let r = FsxDataRepo::from_sdk(&a);
        assert_eq!(r.link(), "/ns1 → s3://lake/raw");
        assert_eq!(row(&r.config_rows, "Auto Import"), Some("NEW, CHANGED"));
        assert_eq!(row(&r.config_rows, "Auto Export"), Some("off"), "no policy reads as off, not blank");
        assert_eq!(row(&r.config_rows, "Chunk Size"), Some("1024 MiB"));
        assert_eq!(r.list_summary().as_deref(), Some("s3://lake/raw"));
    }

    #[test]
    fn a_snapshot_keeps_its_volume_and_time() {
        use aws_sdk_fsx::types::*;
        let s = Snapshot::builder()
            .snapshot_id("fsvolsnap-1")
            .name("nightly")
            .volume_id("fsvol-1")
            .lifecycle(SnapshotLifecycle::Available)
            .creation_time(aws_smithy_types::DateTime::from_secs(1_700_000_000))
            .build();
        let snap = FsxSnapshot::from_sdk(&s);
        assert_eq!(snap.volume_id, "fsvol-1");
        assert_eq!(snap.created_secs, 1_700_000_000);
        assert_eq!(snap.state(), ResourceState::Available);
    }
}
