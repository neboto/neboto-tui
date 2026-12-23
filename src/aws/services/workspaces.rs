use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::services::cloudwatch::fmt_epoch_secs;
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_workspaces::Client as WorkspacesClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

pub struct WorkspacesService {
    client: WorkspacesClient,
}

/// Resource types, as the sub-tab filters and row jumps match them.
pub const WS_TYPE: &str = "WorkSpace";
pub const DIR_TYPE: &str = "WorkSpaces Directory";
pub const POOL_TYPE: &str = "WorkSpaces Pool";
pub const IMAGE_TYPE: &str = "WorkSpaces Image";
pub const BUNDLE_TYPE: &str = "WorkSpaces Bundle";
pub const IP_GROUP_TYPE: &str = "WorkSpaces IP Group";
pub const ALIAS_TYPE: &str = "WorkSpaces Connection Alias";

/// Whether `rtype` is one of this service's types: every one of them is a
/// `DescribeTags` resource id, so the Tags section is shared.
pub fn is_workspaces_type(rtype: &str) -> bool {
    matches!(rtype, WS_TYPE | DIR_TYPE | POOL_TYPE | IMAGE_TYPE | BUNDLE_TYPE | IP_GROUP_TYPE | ALIAS_TYPE)
}

fn s(v: Option<&str>) -> String {
    v.unwrap_or_default().to_string()
}

fn opt(v: Option<&str>) -> Option<String> {
    v.filter(|s| !s.is_empty()).map(str::to_string)
}

fn dt(v: Option<&aws_smithy_types::DateTime>) -> Option<String> {
    v.map(|d| fmt_epoch_secs(d.secs()))
}

type Phase<T> = std::result::Result<Vec<T>, String>;

impl WorkspacesService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.workspaces_client(),
        }
    }

    /// `DescribeWorkspaceBundles`: the account's own bundles with no owner,
    /// AWS's with `AMAZON`.
    async fn fetch_bundles(&self, owner: Option<&str>) -> Phase<aws_sdk_workspaces::types::WorkspaceBundle> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = self
                .client
                .describe_workspace_bundles()
                .set_owner(owner.map(str::to_string))
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            out.extend(resp.bundles().iter().cloned());
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    async fn fetch_directories(&self) -> Phase<WorkspaceDirectory> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = self
                .client
                .describe_workspace_directories()
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            out.extend(resp.directories().iter().map(WorkspaceDirectory::from_sdk));
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    async fn fetch_pools(&self) -> Phase<WorkspacesPool> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = self
                .client
                .describe_workspaces_pools()
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            out.extend(resp.workspaces_pools().iter().map(WorkspacesPool::from_sdk));
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    /// Owned and shared-with-me images: `DescribeWorkspaceImages` returns one
    /// kind per `ImageType`.
    async fn fetch_images(&self) -> Phase<WorkspaceImage> {
        use aws_sdk_workspaces::types::ImageType;
        let mut out: Vec<WorkspaceImage> = Vec::new();
        for kind in [ImageType::Owned, ImageType::Shared] {
            let mut token: Option<String> = None;
            loop {
                let resp = self
                    .client
                    .describe_workspace_images()
                    .image_type(kind.clone())
                    .set_next_token(token.clone())
                    .send()
                    .await
                    .map_err(|e| crate::error::sdk_error_message(&e))?;
                for i in resp.images() {
                    let img = WorkspaceImage::from_sdk(i);
                    if !out.iter().any(|o| o.id == img.id) {
                        out.push(img);
                    }
                }
                token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                if token.is_none() {
                    break;
                }
            }
        }
        Ok(out)
    }

    async fn fetch_ip_groups(&self) -> Phase<WorkspacesIpGroup> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = self
                .client
                .describe_ip_groups()
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            out.extend(resp.result().iter().map(WorkspacesIpGroup::from_sdk));
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                return Ok(out);
            }
        }
    }

    async fn fetch_aliases(&self) -> Phase<ConnectionAlias> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = self
                .client
                .describe_connection_aliases()
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            out.extend(resp.connection_aliases().iter().map(ConnectionAlias::from_sdk));
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                return Ok(out);
            }
        }
    }
}

#[async_trait]
impl AwsService for WorkspacesService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Workspaces
    }

    fn name(&self) -> &str {
        "WorkSpaces"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Workspaces).await?;
        Ok(vec![])
    }

    /// Directories first (they name the WorkSpaces), then the WorkSpaces page
    /// by page, then Pools, images and bundles, IP groups and aliases. Only
    /// the WorkSpaces failing with the directories is fatal; every other
    /// failed phase is a warning.
    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let warn = |what: &str, e: String| {
            let _ = event_tx.send(Event::ResourceLoadWarning {
                service: service_type,
                warning: format!("{what}: {e}"),
            });
        };
        let mut total = 0usize;
        let send = |batch: Vec<Box<dyn Resource>>, total: &mut usize| {
            if batch.is_empty() {
                return;
            }
            *total += batch.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress { loaded_count: *total, total_count: None, status_message: None },
            });
        };

        // Bundle names: the account's own bundles (also listed) and AWS's.
        let mut bundle_map: HashMap<String, String> = HashMap::new();
        let own_bundles = self.fetch_bundles(None).await;
        if let Ok(amazon) = self.fetch_bundles(Some("AMAZON")).await {
            for b in amazon {
                if let (Some(id), Some(name)) = (b.bundle_id(), b.name()) {
                    bundle_map.insert(id.to_string(), name.to_string());
                }
            }
        }
        if let Ok(own) = &own_bundles {
            for b in own {
                if let (Some(id), Some(name)) = (b.bundle_id(), b.name()) {
                    bundle_map.insert(id.to_string(), name.to_string());
                }
            }
        }

        let dirs = self.fetch_directories().await;
        let directory_map: HashMap<String, String> = dirs
            .as_ref()
            .map(|ds| ds.iter().map(|d| (d.id.clone(), d.display_name().to_string())).collect())
            .unwrap_or_default();
        let dirs_failed = match dirs {
            Ok(ds) => {
                send(ds.into_iter().map(|d| Box::new(d) as Box<dyn Resource>).collect(), &mut total);
                None
            }
            Err(e) => Some(e),
        };

        let mut token: Option<String> = None;
        loop {
            let resp = match self.client.describe_workspaces().set_next_token(token.clone()).send().await {
                Ok(r) => r,
                Err(e) => {
                    let msg = crate::error::sdk_error_message(&e);
                    if total == 0 && dirs_failed.is_some() {
                        let _ = event_tx.send(Event::ResourceLoadError {
                            service: service_type,
                            error: format!("Failed to list WorkSpaces: {msg}"),
                        });
                        return Ok(());
                    }
                    warn("WorkSpaces", msg);
                    break;
                }
            };
            let batch = resp
                .workspaces()
                .iter()
                .map(|w| Box::new(Workspace::from_sdk(w, &bundle_map, &directory_map)) as Box<dyn Resource>)
                .collect();
            send(batch, &mut total);
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            if token.is_none() {
                break;
            }
        }
        if let Some(e) = dirs_failed {
            warn("Directories", e);
        }

        match self.fetch_pools().await {
            Ok(ps) => send(
                ps.into_iter()
                    .map(|mut p| {
                        p.directory_name = directory_map.get(&p.directory_id).cloned();
                        p.bundle_name = bundle_map.get(&p.bundle_id).cloned();
                        Box::new(p) as Box<dyn Resource>
                    })
                    .collect(),
                &mut total,
            ),
            Err(e) => warn("Pools", e),
        }
        match self.fetch_images().await {
            Ok(is) => send(is.into_iter().map(|i| Box::new(i) as Box<dyn Resource>).collect(), &mut total),
            Err(e) => warn("Images", e),
        }
        match own_bundles {
            Ok(bs) => send(
                bs.iter().map(|b| Box::new(WorkspaceBundle::from_sdk(b)) as Box<dyn Resource>).collect(),
                &mut total,
            ),
            Err(e) => warn("Bundles", e),
        }
        match self.fetch_ip_groups().await {
            Ok(gs) => send(gs.into_iter().map(|g| Box::new(g) as Box<dyn Resource>).collect(), &mut total),
            Err(e) => warn("IP access groups", e),
        }
        match self.fetch_aliases().await {
            Ok(as_) => send(as_.into_iter().map(|a| Box::new(a) as Box<dyn Resource>).collect(), &mut total),
            Err(e) => warn("Connection aliases", e),
        }

        let _ = event_tx.send(Event::ResourcesFullyLoaded { service: service_type, total_count: total });
        Ok(())
    }

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

/// `ws_console_url` for the types without a deep link of their own: the
/// service's home in the region.
fn console_home(region: &str) -> String {
    format!("https://{region}.console.aws.amazon.com/workspaces/v2/home?region={region}")
}

macro_rules! ws_resource_common {
    () => {
        fn clone_box(&self) -> Box<dyn Resource> {
            Box::new(self.clone())
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn tags(&self) -> &HashMap<String, String> {
            &self.tags
        }
    };
}

// ── Workspace ─────────────────────────────────────────────────────────────────

/// The other half of a standby / multi-Region pair.
#[derive(Debug, Clone, PartialEq)]
pub struct RelatedWorkspace {
    pub id: String,
    pub region: String,
    pub state: String,
    /// `PRIMARY` or `STANDBY`: what that WorkSpace is.
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub id: String,
    pub workspace_name: Option<String>,
    pub user_name: String,
    pub directory_id: String,
    pub directory_alias: String,
    pub bundle_id: String,
    pub bundle_name: String,
    pub state: String,
    /// `ErrorCode` / `ErrorMessage`: why a WorkSpace is in ERROR or UNHEALTHY.
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub computer_name: String,
    pub ip_address: String,
    pub ipv6_address: Option<String>,
    pub running_mode: String,
    pub running_mode_timeout_min: Option<i32>,
    pub compute_type: String,
    pub protocols: Vec<String>,
    pub operating_system: Option<String>,
    pub global_accelerator: Option<String>,
    pub nested_virtualization: Option<bool>,
    pub root_volume_gb: Option<i32>,
    pub user_volume_gb: Option<i32>,
    pub root_volume_encryption: bool,
    pub user_volume_encryption: bool,
    pub volume_encryption_key: Option<String>,
    pub subnet_id: String,
    pub modification_states: Vec<String>,
    pub related: Vec<RelatedWorkspace>,
    /// `DataReplicationSettings`: `NO_REPLICATION` or `PRIMARY_AS_SOURCE`.
    pub data_replication: Option<String>,
    pub recovery_snapshot_time: Option<String>,
    /// `StandbyWorkspacesProperties`: the standby's id and its replication.
    pub standby: Vec<(String, Option<String>)>,
    pub tags: HashMap<String, String>,
}

impl Workspace {
    pub fn from_sdk(
        w: &aws_sdk_workspaces::types::Workspace,
        bundle_map: &HashMap<String, String>,
        directory_map: &HashMap<String, String>,
    ) -> Self {
        let bundle_id = s(w.bundle_id());
        let directory_id = s(w.directory_id());
        let props = w.workspace_properties();
        let modification_states = w
            .modification_states()
            .iter()
            .map(|m| {
                let res = m.resource().map(|r| r.as_str()).unwrap_or("?");
                let st = m.state().map(|s| s.as_str()).unwrap_or("?");
                format!("{}: {}", res, st)
            })
            .collect();
        let related = w
            .related_workspaces()
            .iter()
            .map(|r| RelatedWorkspace {
                id: s(r.workspace_id()),
                region: s(r.region()),
                state: r.state().map(|s| s.as_str().to_string()).unwrap_or_default(),
                kind: r.r#type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            })
            .collect();
        let standby = w
            .standby_workspaces_properties()
            .iter()
            .filter_map(|p| {
                let id = opt(p.standby_workspace_id())?;
                Some((id, p.data_replication().map(|d| d.as_str().to_string())))
            })
            .collect();
        let global_accelerator = props.and_then(|p| p.global_accelerator()).map(|g| {
            let mode = g.mode().as_str().to_string();
            match g.preferred_protocol() {
                Some(p) => format!("{mode} · {}", p.as_str()),
                None => mode,
            }
        });

        Self {
            id: s(w.workspace_id()),
            workspace_name: opt(w.workspace_name()),
            user_name: s(w.user_name()),
            directory_alias: directory_map.get(&directory_id).cloned().unwrap_or_else(|| directory_id.clone()),
            directory_id,
            bundle_name: bundle_map.get(&bundle_id).cloned().unwrap_or_else(|| bundle_id.clone()),
            bundle_id,
            state: w.state().map(|s| s.as_str().to_string()).unwrap_or_default(),
            error_code: opt(w.error_code()),
            error_message: opt(w.error_message()),
            computer_name: s(w.computer_name()),
            ip_address: s(w.ip_address()),
            ipv6_address: opt(w.ipv6_address()),
            running_mode: props.and_then(|p| p.running_mode()).map(|m| m.as_str().to_string()).unwrap_or_default(),
            running_mode_timeout_min: props.and_then(|p| p.running_mode_auto_stop_timeout_in_minutes()),
            compute_type: props
                .and_then(|p| p.compute_type_name())
                .map(|c| c.as_str().to_string())
                .unwrap_or_default(),
            protocols: props
                .map(|p| p.protocols().iter().map(|x| x.as_str().to_string()).collect())
                .unwrap_or_default(),
            operating_system: props.and_then(|p| p.operating_system_name()).map(|o| o.as_str().to_string()),
            global_accelerator,
            nested_virtualization: props.and_then(|p| p.nested_virtualization_enabled()),
            root_volume_gb: props.and_then(|p| p.root_volume_size_gib()),
            user_volume_gb: props.and_then(|p| p.user_volume_size_gib()),
            root_volume_encryption: w.root_volume_encryption_enabled().unwrap_or(false),
            user_volume_encryption: w.user_volume_encryption_enabled().unwrap_or(false),
            volume_encryption_key: opt(w.volume_encryption_key()),
            subnet_id: s(w.subnet_id()),
            modification_states,
            related,
            data_replication: w
                .data_replication_settings()
                .and_then(|d| d.data_replication())
                .map(|d| d.as_str().to_string()),
            recovery_snapshot_time: dt(w.data_replication_settings().and_then(|d| d.recovery_snapshot_time())),
            standby,
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WorkspaceDetailSection,
    pub static WORKSPACE_SECTIONS = [
        Overview "Overview",
        Connection "Connection" => crate::app::App::trigger_workspace_connection_load,
        Snapshots "Snapshots" => crate::app::App::trigger_workspace_snapshots_load,
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for Workspace {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WORKSPACE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-workspaces --workspace-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        if !self.user_name.is_empty() {
            &self.user_name
        } else if let Some(n) = &self.workspace_name {
            n
        } else {
            &self.id
        }
    }

    fn resource_type(&self) -> &str {
        WS_TYPE
    }

    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "AVAILABLE" => ResourceState::Available,
            "STOPPED" | "SUSPENDED" => ResourceState::Stopped,
            "ERROR" | "UNHEALTHY" | "IMPAIRED" => ResourceState::Unavailable,
            "PENDING" | "REBUILDING" | "STARTING" | "RESTORING" | "MIGRATING" | "UPDATING" | "REBOOTING"
            | "STOPPING" | "MAINTENANCE" | "ADMIN_MAINTENANCE" => ResourceState::Pending,
            "TERMINATING" | "TERMINATED" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {} {}",
            self.id,
            self.user_name,
            self.workspace_name.as_deref().unwrap_or_default(),
            self.computer_name,
            self.ip_address,
            self.directory_alias,
            self.bundle_name,
            self.state,
            self.operating_system.as_deref().unwrap_or_default(),
            self.error_code.as_deref().unwrap_or_default(),
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        let dash = || "—".to_string();
        vec![
            ("WorkSpace ID".to_string(), self.id.clone()),
            ("User".to_string(), self.user_name.clone()),
            ("Directory".to_string(), self.directory_alias.clone()),
            ("Bundle".to_string(), self.bundle_name.clone()),
            ("State".to_string(), self.state.clone()),
            ("Running Mode".to_string(), self.running_mode.clone()),
            ("Compute Type".to_string(), self.compute_type.clone()),
            ("IP Address".to_string(), self.ip_address.clone()),
            ("Computer Name".to_string(), self.computer_name.clone()),
            ("Root Volume (GiB)".to_string(), self.root_volume_gb.map(|v| v.to_string()).unwrap_or_else(dash)),
            ("User Volume (GiB)".to_string(), self.user_volume_gb.map(|v| v.to_string()).unwrap_or_else(dash)),
            ("Root Volume Encrypted".to_string(), self.root_volume_encryption.to_string()),
            ("User Volume Encrypted".to_string(), self.user_volume_encryption.to_string()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/workspaces/v2/workspaces?region={}#/workspaces/{}",
            region, region, self.id
        ))
    }

    ws_resource_common!();
}

// ── Directory ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct WorkspaceDirectory {
    pub id: String,
    pub alias: Option<String>,
    pub directory_name: Option<String>,
    /// The WorkSpaces-side name (`WorkspaceDirectoryName`): set on directories
    /// registered without Directory Service (Entra ID / Identity Center).
    pub workspace_directory_name: Option<String>,
    pub description: Option<String>,
    pub directory_type: String,
    pub state: String,
    /// `PERSONAL` or `POOLS`.
    pub workspace_type: Option<String>,
    pub user_identity_type: Option<String>,
    pub tenancy: Option<String>,
    pub os_user_mode: Option<String>,
    pub registration_code: Option<String>,
    pub error_message: Option<String>,
    pub subnet_ids: Vec<String>,
    pub dns_ip_addresses: Vec<String>,
    pub customer_user_name: Option<String>,
    pub iam_role_id: Option<String>,
    pub security_group_id: Option<String>,
    pub ip_group_ids: Vec<String>,
    /// `(device, ALLOW|DENY)` for every device type the API returned.
    pub device_access: Vec<(&'static str, String)>,
    pub access_endpoints: Vec<String>,
    pub internet_fallback: Vec<String>,
    pub endpoint_encryption_mode: Option<String>,
    /// `(permission, ENABLED|DISABLED)`.
    pub self_service: Vec<(&'static str, String)>,
    /// `(setting, value)`: `WorkspaceCreationProperties`.
    pub creation: Vec<(&'static str, String)>,
    pub saml_status: Option<String>,
    pub saml_user_access_url: Option<String>,
    pub saml_relay_state: Option<String>,
    pub cert_auth_status: Option<String>,
    pub cert_auth_ca_arn: Option<String>,
    pub entra_tenant_id: Option<String>,
    /// A Secrets Manager ARN: shown as a reference, never resolved.
    pub entra_secret_arn: Option<String>,
    pub idc_instance_arn: Option<String>,
    pub idc_application_arn: Option<String>,
    pub ad_domain_name: Option<String>,
    /// A Secrets Manager ARN: shown as a reference, never resolved.
    pub ad_secret_arn: Option<String>,
    /// Pools directories: `(action, permission)` user settings.
    pub user_settings: Vec<(String, String)>,
    pub storage_connectors: Vec<(String, String)>,
    pub streaming_protocol: Option<String>,
    pub tags: HashMap<String, String>,
}

impl WorkspaceDirectory {
    pub fn from_sdk(d: &aws_sdk_workspaces::types::WorkspaceDirectory) -> Self {
        let mut device_access = Vec::new();
        let mut access_endpoints = Vec::new();
        let mut internet_fallback = Vec::new();
        if let Some(a) = d.workspace_access_properties() {
            for (name, v) in [
                ("Windows", a.device_type_windows()),
                ("macOS", a.device_type_osx()),
                ("Linux", a.device_type_linux()),
                ("Web", a.device_type_web()),
                ("iOS", a.device_type_ios()),
                ("Android", a.device_type_android()),
                ("ChromeOS", a.device_type_chrome_os()),
                ("Zero client", a.device_type_zero_client()),
                ("Thin Client", a.device_type_work_spaces_thin_client()),
            ] {
                if let Some(v) = v {
                    device_access.push((name, v.as_str().to_string()));
                }
            }
            if let Some(c) = a.access_endpoint_config() {
                access_endpoints = c
                    .access_endpoints()
                    .iter()
                    .map(|e| {
                        let kind = e.access_endpoint_type().map(|t| t.as_str()).unwrap_or("?");
                        match e.vpc_endpoint_id() {
                            Some(v) => format!("{kind} {v}"),
                            None => kind.to_string(),
                        }
                    })
                    .collect();
                internet_fallback = c.internet_fallback_protocols().iter().map(|p| p.as_str().to_string()).collect();
            }
        }
        let mut self_service = Vec::new();
        if let Some(p) = d.selfservice_permissions() {
            for (name, v) in [
                ("Restart", p.restart_workspace()),
                ("Rebuild", p.rebuild_workspace()),
                ("Increase volume size", p.increase_volume_size()),
                ("Change compute type", p.change_compute_type()),
                ("Switch running mode", p.switch_running_mode()),
                ("Nested virtualization", p.nested_virtualization()),
                ("End-user advisor", p.enable_end_user_advisor()),
            ] {
                if let Some(v) = v {
                    self_service.push((name, v.as_str().to_string()));
                }
            }
        }
        let mut creation = Vec::new();
        if let Some(c) = d.workspace_creation_properties() {
            let yn = |b: bool| if b { "✓ Yes".to_string() } else { "✗ No".to_string() };
            if let Some(b) = c.enable_internet_access() {
                creation.push(("Internet access", yn(b)));
            }
            if let Some(b) = c.user_enabled_as_local_administrator() {
                creation.push(("Local administrator", yn(b)));
            }
            if let Some(b) = c.enable_maintenance_mode() {
                creation.push(("Maintenance mode", yn(b)));
            }
            if let Some(ou) = opt(c.default_ou()) {
                creation.push(("Default OU", ou));
            }
            if let Some(sg) = opt(c.custom_security_group_id()) {
                creation.push(("Custom security group", sg));
            }
            if let Some(r) = opt(c.instance_iam_role_arn()) {
                creation.push(("Instance role", r));
            }
        }
        let sp = d.streaming_properties();
        Self {
            id: s(d.directory_id()),
            alias: opt(d.alias()),
            directory_name: opt(d.directory_name()),
            workspace_directory_name: opt(d.workspace_directory_name()),
            description: opt(d.workspace_directory_description()),
            directory_type: d.directory_type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            state: d.state().map(|t| t.as_str().to_string()).unwrap_or_default(),
            workspace_type: d.workspace_type().map(|t| t.as_str().to_string()),
            user_identity_type: d.user_identity_type().map(|t| t.as_str().to_string()),
            tenancy: d.tenancy().map(|t| t.as_str().to_string()),
            os_user_mode: d.workspace_os_user_mode().map(|t| t.as_str().to_string()),
            registration_code: opt(d.registration_code()),
            error_message: opt(d.error_message()),
            subnet_ids: d.subnet_ids().to_vec(),
            dns_ip_addresses: d.dns_ip_addresses().to_vec(),
            customer_user_name: opt(d.customer_user_name()),
            iam_role_id: opt(d.iam_role_id()),
            security_group_id: opt(d.workspace_security_group_id()),
            ip_group_ids: d.ip_group_ids().to_vec(),
            device_access,
            access_endpoints,
            internet_fallback,
            endpoint_encryption_mode: d.endpoint_encryption_mode().map(|t| t.as_str().to_string()),
            self_service,
            creation,
            saml_status: d.saml_properties().and_then(|p| p.status()).map(|t| t.as_str().to_string()),
            saml_user_access_url: d.saml_properties().and_then(|p| opt(p.user_access_url())),
            saml_relay_state: d.saml_properties().and_then(|p| opt(p.relay_state_parameter_name())),
            cert_auth_status: d
                .certificate_based_auth_properties()
                .and_then(|p| p.status())
                .map(|t| t.as_str().to_string()),
            cert_auth_ca_arn: d.certificate_based_auth_properties().and_then(|p| opt(p.certificate_authority_arn())),
            entra_tenant_id: d.microsoft_entra_config().and_then(|c| opt(c.tenant_id())),
            entra_secret_arn: d.microsoft_entra_config().and_then(|c| opt(c.application_config_secret_arn())),
            idc_instance_arn: d.idc_config().and_then(|c| opt(c.instance_arn())),
            idc_application_arn: d.idc_config().and_then(|c| opt(c.application_arn())),
            ad_domain_name: d.active_directory_config().and_then(|c| opt(Some(c.domain_name()))),
            ad_secret_arn: d.active_directory_config().and_then(|c| opt(Some(c.service_account_secret_arn()))),
            user_settings: sp
                .map(|p| {
                    p.user_settings()
                        .iter()
                        .map(|u| (u.action().as_str().to_string(), u.permission().as_str().to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            storage_connectors: sp
                .map(|p| {
                    p.storage_connectors()
                        .iter()
                        .map(|c| (c.connector_type().as_str().to_string(), c.status().as_str().to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            streaming_protocol: sp
                .and_then(|p| p.streaming_experience_preferred_protocol())
                .map(|t| t.as_str().to_string()),
            tags: HashMap::new(),
        }
    }

    /// The name a person recognises: WorkSpaces' own name, then the
    /// directory's, then its alias, then the id.
    pub fn display_name(&self) -> &str {
        self.workspace_directory_name
            .as_deref()
            .or(self.directory_name.as_deref())
            .or(self.alias.as_deref())
            .unwrap_or(&self.id)
    }
}

crate::sections! {
    pub enum WsDirectoryDetailSection,
    pub static WS_DIRECTORY_SECTIONS = [
        Overview "Overview",
        Access "Access",
        Identity "Identity",
        Settings "Settings" => crate::app::App::trigger_ws_client_properties_load,
        WorkSpaces "WorkSpaces",
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for WorkspaceDirectory {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_DIRECTORY_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-workspace-directories --directory-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        self.display_name()
    }
    fn resource_type(&self) -> &str {
        DIR_TYPE
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "REGISTERED" => ResourceState::Available,
            "REGISTERING" | "DEREGISTERING" => ResourceState::Pending,
            "DEREGISTERED" => ResourceState::Deleting,
            "ERROR" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn list_summary(&self) -> Option<String> {
        let kind = match self.workspace_type.as_deref() {
            Some("POOLS") => "pools",
            _ => "personal",
        };
        Some(format!("{kind} · {}", self.directory_type))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {}",
            self.id,
            self.display_name(),
            self.alias.as_deref().unwrap_or_default(),
            self.directory_name.as_deref().unwrap_or_default(),
            self.directory_type,
            self.workspace_type.as_deref().unwrap_or_default(),
            self.registration_code.as_deref().unwrap_or_default(),
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Directory ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.display_name().to_string()),
            ("Type".to_string(), self.directory_type.clone()),
            ("State".to_string(), self.state.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── Pool ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct WorkspacesPool {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub description: Option<String>,
    pub state: String,
    pub created: Option<String>,
    pub running_mode: String,
    pub directory_id: String,
    pub directory_name: Option<String>,
    pub bundle_id: String,
    pub bundle_name: Option<String>,
    /// `(desired, actual, active, available)` user sessions.
    pub capacity: Option<(i32, i32, i32, i32)>,
    pub disconnect_timeout_s: Option<i32>,
    pub idle_disconnect_timeout_s: Option<i32>,
    pub max_user_duration_s: Option<i32>,
    pub app_settings_status: Option<String>,
    pub app_settings_group: Option<String>,
    pub app_settings_bucket: Option<String>,
    pub errors: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl WorkspacesPool {
    pub fn from_sdk(p: &aws_sdk_workspaces::types::WorkspacesPool) -> Self {
        let t = p.timeout_settings();
        let a = p.application_settings();
        Self {
            id: p.pool_id().to_string(),
            arn: p.pool_arn().to_string(),
            name: p.pool_name().to_string(),
            description: opt(p.description()),
            state: p.state().as_str().to_string(),
            created: Some(fmt_epoch_secs(p.created_at().secs())),
            running_mode: p.running_mode().as_str().to_string(),
            directory_id: p.directory_id().to_string(),
            directory_name: None,
            bundle_id: p.bundle_id().to_string(),
            bundle_name: None,
            capacity: p.capacity_status().map(|c| {
                (
                    c.desired_user_sessions(),
                    c.actual_user_sessions(),
                    c.active_user_sessions(),
                    c.available_user_sessions(),
                )
            }),
            disconnect_timeout_s: t.and_then(|t| t.disconnect_timeout_in_seconds()),
            idle_disconnect_timeout_s: t.and_then(|t| t.idle_disconnect_timeout_in_seconds()),
            max_user_duration_s: t.and_then(|t| t.max_user_duration_in_seconds()),
            app_settings_status: a.map(|a| a.status().as_str().to_string()),
            app_settings_group: a.and_then(|a| opt(a.settings_group())),
            app_settings_bucket: a.and_then(|a| opt(a.s3_bucket_name())),
            errors: p
                .errors()
                .iter()
                .map(|e| {
                    (
                        e.error_code().map(|c| c.as_str().to_string()).unwrap_or_default(),
                        s(e.error_message()),
                    )
                })
                .collect(),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WsPoolDetailSection,
    pub static WS_POOL_SECTIONS = [
        Overview "Overview",
        Sessions "Sessions" => crate::app::App::trigger_ws_pool_sessions_load,
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for WorkspacesPool {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_POOL_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-workspaces-pools --pool-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        POOL_TYPE
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "RUNNING" => ResourceState::Running,
            "STOPPED" => ResourceState::Stopped,
            "CREATING" | "STARTING" | "STOPPING" | "UPDATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn list_summary(&self) -> Option<String> {
        self.capacity.map(|(desired, _, active, _)| format!("{active}/{desired} sessions"))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.id,
            self.name,
            self.state,
            self.directory_name.as_deref().unwrap_or(&self.directory_id),
            self.bundle_name.as_deref().unwrap_or(&self.bundle_id),
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Pool ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("State".to_string(), self.state.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── Image ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct WorkspaceImage {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub os_type: Option<String>,
    pub state: String,
    pub required_tenancy: Option<String>,
    pub created: Option<String>,
    pub owner_account_id: Option<String>,
    pub update_available: Option<bool>,
    pub update_description: Option<String>,
    /// `ErrorCode: ErrorMessage`, then each of `ErrorDetails`.
    pub errors: Vec<String>,
    pub tags: HashMap<String, String>,
}

impl WorkspaceImage {
    pub fn from_sdk(i: &aws_sdk_workspaces::types::WorkspaceImage) -> Self {
        let mut errors = Vec::new();
        match (opt(i.error_code()), opt(i.error_message())) {
            (Some(c), Some(m)) => errors.push(format!("{c}: {m}")),
            (Some(c), None) => errors.push(c),
            (None, Some(m)) => errors.push(m),
            (None, None) => {}
        }
        for e in i.error_details() {
            let code = e.error_code().map(|c| c.as_str()).unwrap_or("?");
            errors.push(match e.error_message() {
                Some(m) => format!("{code}: {m}"),
                None => code.to_string(),
            });
        }
        Self {
            id: s(i.image_id()),
            name: s(i.name()),
            description: opt(i.description()),
            os_type: i.operating_system().and_then(|o| o.r#type()).map(|t| t.as_str().to_string()),
            state: i.state().map(|t| t.as_str().to_string()).unwrap_or_default(),
            required_tenancy: i.required_tenancy().map(|t| t.as_str().to_string()),
            created: dt(i.created()),
            owner_account_id: opt(i.owner_account_id()),
            update_available: i.updates().and_then(|u| u.update_available()),
            update_description: i.updates().and_then(|u| opt(u.description())),
            errors,
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WsImageDetailSection,
    pub static WS_IMAGE_SECTIONS = [
        Overview "Overview",
        Bundles "Bundles",
        Sharing "Sharing" => crate::app::App::trigger_ws_image_permissions_load,
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for WorkspaceImage {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_IMAGE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-workspace-images --image-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }
    fn resource_type(&self) -> &str {
        IMAGE_TYPE
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "AVAILABLE" => ResourceState::Available,
            "PENDING" => ResourceState::Pending,
            "ERROR" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn owner_account(&self) -> Option<&str> {
        self.owner_account_id.as_deref()
    }
    fn list_summary(&self) -> Option<String> {
        self.os_type.clone().map(|o| format!("image · {}", o.to_lowercase()))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.id,
            self.name,
            self.state,
            self.os_type.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Image ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("State".to_string(), self.state.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── Bundle (the account's own) ───────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct WorkspaceBundle {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub owner: Option<String>,
    pub image_id: Option<String>,
    pub compute_type: Option<String>,
    pub root_storage_gb: Option<String>,
    pub user_storage_gb: Option<String>,
    pub state: String,
    pub bundle_type: Option<String>,
    pub created: Option<String>,
    pub last_updated: Option<String>,
    pub tags: HashMap<String, String>,
}

impl WorkspaceBundle {
    pub fn from_sdk(b: &aws_sdk_workspaces::types::WorkspaceBundle) -> Self {
        Self {
            id: s(b.bundle_id()),
            name: s(b.name()),
            description: opt(b.description()),
            owner: opt(b.owner()),
            image_id: opt(b.image_id()),
            compute_type: b.compute_type().and_then(|c| c.name()).map(|c| c.as_str().to_string()),
            root_storage_gb: b.root_storage().map(|r| r.capacity().to_string()),
            user_storage_gb: b.user_storage().map(|u| u.capacity().to_string()),
            state: b.state().map(|t| t.as_str().to_string()).unwrap_or_default(),
            bundle_type: b.bundle_type().map(|t| t.as_str().to_string()),
            created: dt(b.creation_time()),
            last_updated: dt(b.last_updated_time()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WsBundleDetailSection,
    pub static WS_BUNDLE_SECTIONS = [
        Overview "Overview",
        WorkSpaces "WorkSpaces",
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for WorkspaceBundle {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_BUNDLE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-workspace-bundles --bundle-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }
    fn resource_type(&self) -> &str {
        BUNDLE_TYPE
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "AVAILABLE" | "" => ResourceState::Available,
            "PENDING" => ResourceState::Pending,
            "ERROR" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn list_summary(&self) -> Option<String> {
        Some(match &self.compute_type {
            Some(c) => format!("bundle · {}", c.to_lowercase()),
            None => "bundle".to_string(),
        })
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.id,
            self.name,
            self.compute_type.as_deref().unwrap_or_default(),
            self.image_id.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Bundle ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.name.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── IP access group ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct WorkspacesIpGroup {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// `(CIDR, description)`.
    pub rules: Vec<(String, Option<String>)>,
    pub tags: HashMap<String, String>,
}

impl WorkspacesIpGroup {
    pub fn from_sdk(g: &aws_sdk_workspaces::types::WorkspacesIpGroup) -> Self {
        Self {
            id: s(g.group_id()),
            name: s(g.group_name()),
            description: opt(g.group_desc()),
            rules: g.user_rules().iter().map(|r| (s(r.ip_rule()), opt(r.rule_desc()))).collect(),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WsIpGroupDetailSection,
    pub static WS_IP_GROUP_SECTIONS = [
        Overview "Overview",
        Directories "Directories",
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for WorkspacesIpGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_IP_GROUP_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-ip-groups --group-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() { &self.id } else { &self.name }
    }
    fn resource_type(&self) -> &str {
        IP_GROUP_TYPE
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn list_summary(&self) -> Option<String> {
        Some(match self.rules.len() {
            1 => "1 rule".to_string(),
            n => format!("{n} rules"),
        })
    }
    fn search_text(&self) -> String {
        let cidrs: Vec<&str> = self.rules.iter().map(|(c, _)| c.as_str()).collect();
        format!("{} {} {}", self.id, self.name, cidrs.join(" "))
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Group ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.name.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── Connection alias ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AliasAssociation {
    pub resource_id: String,
    pub account_id: Option<String>,
    pub status: String,
    pub connection_identifier: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionAlias {
    pub id: String,
    pub connection_string: String,
    pub state: String,
    pub owner_account_id: Option<String>,
    pub associations: Vec<AliasAssociation>,
    pub tags: HashMap<String, String>,
}

impl ConnectionAlias {
    pub fn from_sdk(a: &aws_sdk_workspaces::types::ConnectionAlias) -> Self {
        Self {
            id: s(a.alias_id()),
            connection_string: s(a.connection_string()),
            state: a.state().map(|t| t.as_str().to_string()).unwrap_or_default(),
            owner_account_id: opt(a.owner_account_id()),
            associations: a
                .associations()
                .iter()
                .map(|x| AliasAssociation {
                    resource_id: s(x.resource_id()),
                    account_id: opt(x.associated_account_id()),
                    status: x.association_status().map(|t| t.as_str().to_string()).unwrap_or_default(),
                    connection_identifier: opt(x.connection_identifier()),
                })
                .collect(),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum WsAliasDetailSection,
    pub static WS_ALIAS_SECTIONS = [
        Overview "Overview",
        Sharing "Sharing" => crate::app::App::trigger_ws_alias_permissions_load,
        Tags "Tags" => crate::app::App::trigger_workspace_tags_load,
    ]
}

impl Resource for ConnectionAlias {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WS_ALIAS_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws workspaces describe-connection-aliases --alias-ids {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.connection_string.is_empty() { &self.id } else { &self.connection_string }
    }
    fn resource_type(&self) -> &str {
        ALIAS_TYPE
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "CREATED" => ResourceState::Available,
            "CREATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn owner_account(&self) -> Option<&str> {
        self.owner_account_id.as_deref()
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.id, self.connection_string, self.state)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Alias ID".to_string(), self.id.clone()),
            ("Connection String".to_string(), self.connection_string.clone()),
            ("State".to_string(), self.state.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(console_home(region))
    }
    ws_resource_common!();
}

// ── Lazy-loaded state types ───────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct WorkspaceConnection {
    pub connection_state: String,
    pub last_active: Option<String>,
    pub last_known_user_connection: Option<String>,
}

/// `DescribeWorkspaceSnapshots`: the points a WorkSpace can be rebuilt or
/// restored to, newest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkspaceSnapshots {
    pub rebuild: Vec<String>,
    pub restore: Vec<String>,
}

/// `DescribeClientProperties` for a directory.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WsClientProperties {
    pub reconnect: Option<String>,
    pub log_upload: Option<String>,
    pub experience_policy: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WsPoolSession {
    pub session_id: String,
    pub user_id: String,
    pub state: Option<String>,
    pub auth: Option<String>,
    pub start: Option<String>,
    pub expires: Option<String>,
}

// ── Lazy fetch functions ──────────────────────────────────────────────────────

/// Fetch a workspace's live connection status via
/// `DescribeWorkspacesConnectionStatus(WorkspaceIds=[id])`.
pub async fn fetch_workspace_connection(client: WorkspacesClient, id: String) -> Result<WorkspaceConnection> {
    let resp = client
        .describe_workspaces_connection_status()
        .workspace_ids(&id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let status = resp
        .workspaces_connection_status()
        .iter()
        .find(|s| s.workspace_id() == Some(id.as_str()))
        .or_else(|| resp.workspaces_connection_status().first());

    let conn = match status {
        Some(s) => WorkspaceConnection {
            connection_state: s
                .connection_state()
                .map(|c| c.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            last_active: s.connection_state_check_timestamp().map(|d| fmt_epoch_secs(d.secs())),
            last_known_user_connection: s.last_known_user_connection_timestamp().map(|d| fmt_epoch_secs(d.secs())),
        },
        None => WorkspaceConnection {
            connection_state: "UNKNOWN".to_string(),
            last_active: None,
            last_known_user_connection: None,
        },
    };
    Ok(conn)
}

/// Fetch any WorkSpaces resource's tags via `DescribeTags(ResourceId=id)`.
/// NOTE: it takes the **resource id** (a WorkSpace, directory, bundle,
/// image, IP group, alias or pool id), not an ARN.
pub async fn fetch_workspace_tags(client: WorkspacesClient, id: String) -> Result<HashMap<String, String>> {
    let resp = client
        .describe_tags()
        .resource_id(&id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut tags = HashMap::new();
    for t in resp.tag_list() {
        tags.insert(t.key().to_string(), t.value().unwrap_or_default().to_string());
    }
    Ok(tags)
}

/// `DescribeWorkspaceSnapshots(WorkspaceId)`, each list newest first.
pub async fn fetch_workspace_snapshots(
    client: WorkspacesClient,
    id: String,
) -> std::result::Result<WorkspaceSnapshots, String> {
    let resp = client.describe_workspace_snapshots().workspace_id(&id).send().await.map_err(|e| crate::error::sdk_error_message(&e))?;
    let times = |v: &[aws_sdk_workspaces::types::Snapshot]| {
        let mut t: Vec<i64> = v.iter().filter_map(|s| s.snapshot_time().map(|d| d.secs())).collect();
        t.sort_unstable_by(|a, b| b.cmp(a));
        t.into_iter().map(fmt_epoch_secs).collect()
    };
    Ok(WorkspaceSnapshots { rebuild: times(resp.rebuild_snapshots()), restore: times(resp.restore_snapshots()) })
}

/// `DescribeClientProperties(ResourceIds=[directory])`. `None` when the
/// directory has none set.
pub async fn fetch_ws_client_properties(
    client: WorkspacesClient,
    directory_id: String,
) -> std::result::Result<Option<WsClientProperties>, String> {
    let resp = client
        .describe_client_properties()
        .resource_ids(&directory_id)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    Ok(resp
        .client_properties_list()
        .iter()
        .find(|r| r.resource_id() == Some(directory_id.as_str()))
        .or_else(|| resp.client_properties_list().first())
        .and_then(|r| r.client_properties())
        .map(|p| WsClientProperties {
            reconnect: p.reconnect_enabled().map(|x| x.as_str().to_string()),
            log_upload: p.log_upload_enabled().map(|x| x.as_str().to_string()),
            experience_policy: opt(p.client_experience_policy()),
        }))
}

/// `DescribeWorkspacesPoolSessions(PoolId)`, every page.
pub async fn fetch_ws_pool_sessions(
    client: WorkspacesClient,
    pool_id: String,
) -> std::result::Result<Vec<WsPoolSession>, String> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_workspaces_pool_sessions()
            .pool_id(&pool_id)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(resp.sessions().iter().map(|x| WsPoolSession {
            session_id: x.session_id().to_string(),
            user_id: x.user_id().to_string(),
            state: x.connection_state().map(|c| c.as_str().to_string()),
            auth: x.authentication_type().map(|c| c.as_str().to_string()),
            start: dt(x.start_time()),
            expires: dt(x.expiration_time()),
        }));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            return Ok(out);
        }
    }
}

/// `DescribeWorkspaceImagePermissions(ImageId)`: the accounts an image is
/// shared with.
pub async fn fetch_ws_image_permissions(
    client: WorkspacesClient,
    image_id: String,
) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_workspace_image_permissions()
            .image_id(&image_id)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(resp.image_permissions().iter().filter_map(|p| opt(p.shared_account_id())));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            return Ok(out);
        }
    }
}

/// `DescribeConnectionAliasPermissions(AliasId)`: `(account, may associate)`.
pub async fn fetch_ws_alias_permissions(
    client: WorkspacesClient,
    alias_id: String,
) -> std::result::Result<Vec<(String, bool)>, String> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_connection_alias_permissions()
            .alias_id(&alias_id)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(
            resp.connection_alias_permissions()
                .iter()
                .map(|p| (p.shared_account_id().to_string(), p.allow_association())),
        );
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            return Ok(out);
        }
    }
}
