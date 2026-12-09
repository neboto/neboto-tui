use crate::aws::client::AwsClients;
use crate::aws::pagination::next_page_token;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::tags::take_tags;
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_backup::Client as BackupClient;
use std::any::Any;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

/// Jobs and recovery points are high-volume; cap them.
const JOB_WINDOW_DAYS: i64 = 7;
const MAX_JOBS: usize = 200;
const MAX_RECOVERY_POINTS: usize = 300;

/// AWS Backup — sub-tabs Vaults / Plans / Protected Resources / Jobs. Vaults and
/// Plans get split panes (recovery points / rules+selections lazy); Protected
/// Resources and Jobs are flat. Jobs are windowed to the last 7 days.
pub struct BackupService {
    client: BackupClient,
}

impl BackupService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.backup_client(),
        }
    }
}

#[async_trait]
impl AwsService for BackupService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Backup
    }

    fn name(&self) -> &str {
        "AWS Backup"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Backup).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;

        // ── Vaults ───────────────────────────────────────────────────────────
        let mut vaults: Vec<BackupVault> = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut req = self.client.list_backup_vaults();
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for v in page.backup_vault_list() {
                        vaults.push(BackupVault::from_sdk(v));
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list backup vaults: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }
        // Tags per vault, concurrently.
        let vault_tags = futures::future::join_all(
            vaults.iter().map(|v| fetch_tags(&self.client, v.arn.clone())),
        )
        .await;
        let mut tags_warned = false;
        let vault_tags = take_tags(vault_tags, service_type, "vault", &mut tags_warned, &event_tx);
        for (v, tags) in vaults.iter_mut().zip(vault_tags) {
            v.tags = tags;
        }
        if !vaults.is_empty() {
            let batch: Vec<Box<dyn Resource>> = vaults
                .into_iter()
                .map(|v| Box::new(v) as Box<dyn Resource>)
                .collect();
            total += batch.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading plans…".to_string()),
                },
            });
        }

        // ── Plans ────────────────────────────────────────────────────────────
        let mut plans: Vec<BackupPlan> = Vec::new();
        token = None;
        loop {
            let mut req = self.client.list_backup_plans();
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for p in page.backup_plans_list() {
                        plans.push(BackupPlan::from_sdk(p));
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let plan_tags = futures::future::join_all(
            plans.iter().map(|p| fetch_tags(&self.client, p.arn.clone())),
        )
        .await;
        let plan_tags = take_tags(plan_tags, service_type, "plan", &mut tags_warned, &event_tx);
        for (p, tags) in plans.iter_mut().zip(plan_tags) {
            p.tags = tags;
        }
        if !plans.is_empty() {
            let batch: Vec<Box<dyn Resource>> = plans
                .into_iter()
                .map(|p| Box::new(p) as Box<dyn Resource>)
                .collect();
            total += batch.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading protected resources…".to_string()),
                },
            });
        }

        // ── Protected resources ──────────────────────────────────────────────
        let mut protected: Vec<Box<dyn Resource>> = Vec::new();
        token = None;
        loop {
            let mut req = self.client.list_protected_resources();
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for r in page.results() {
                        protected.push(Box::new(ProtectedResource::from_sdk(r)) as Box<dyn Resource>);
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if !protected.is_empty() {
            total += protected.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: protected,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading jobs…".to_string()),
                },
            });
        }

        // ── Jobs (windowed to the last 7 days) ───────────────────────────────
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let since = aws_sdk_backup::primitives::DateTime::from_secs(now - JOB_WINDOW_DAYS * 86400);
        let mut jobs: Vec<Box<dyn Resource>> = Vec::new();
        token = None;
        loop {
            let mut req = self.client.list_backup_jobs().by_created_after(since).max_results(100);
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for j in page.backup_jobs() {
                        jobs.push(Box::new(BackupJob::from_sdk(j)) as Box<dyn Resource>);
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() || jobs.len() >= MAX_JOBS {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if !jobs.is_empty() {
            total += jobs.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: jobs,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading restore and copy jobs…".to_string()),
                },
            });
        }

        // ── Restore jobs and copy jobs (same 7-day window) ───────────────────
        // A later phase: a failure warns and the earlier tabs stay.
        let mut restores: Vec<Box<dyn Resource>> = Vec::new();
        token = None;
        loop {
            let mut req = self.client.list_restore_jobs().by_created_after(since).max_results(100);
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for j in page.restore_jobs() {
                        restores.push(Box::new(RestoreJob::from_sdk(j)) as Box<dyn Resource>);
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() || restores.len() >= MAX_JOBS {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("restore jobs: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        let mut copies: Vec<Box<dyn Resource>> = Vec::new();
        token = None;
        loop {
            let mut req = self.client.list_copy_jobs().by_created_after(since).max_results(100);
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for j in page.copy_jobs() {
                        copies.push(Box::new(CopyJob::from_sdk(j)) as Box<dyn Resource>);
                    }
                    token = next_page_token(page.next_token(), &token);
                    if token.is_none() || copies.len() >= MAX_JOBS {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("copy jobs: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        restores.extend(copies);
        if !restores.is_empty() {
            total += restores.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: restores,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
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

async fn fetch_tags(
    client: &BackupClient,
    arn: String,
) -> std::result::Result<HashMap<String, String>, String> {
    if arn.is_empty() {
        return Ok(HashMap::new());
    }
    client
        .list_tags()
        .resource_arn(&arn)
        .send()
        .await
        .map(|resp| {
            resp.tags()
                .map(|t| t.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default()
        })
        .map_err(|e| crate::error::sdk_error_message(&e))
}

// ── Lazy: plan details (rules + selections) ──────────────────────────────────

#[derive(Debug, Clone)]
pub struct BackupRule {
    pub name: String,
    pub target_vault: String,
    pub schedule: String,
    pub lifecycle: String,
    pub start_window: String,
}

/// One backup selection (what a plan protects), from `GetBackupSelection`.
#[derive(Debug, Clone, Default)]
pub struct BackupSelectionInfo {
    pub name: String,
    pub id: String,
    pub role_arn: String,
    pub resources: Vec<String>,
    pub not_resources: Vec<String>,
    /// `ListOfTags`, rendered `Type key = value`.
    pub tag_conditions: Vec<String>,
    /// `Conditions`, rendered `Operator key = value`.
    pub conditions: Vec<String>,
    /// `GetBackupSelection` failed: only the name is known.
    pub error: Option<String>,
}

impl BackupSelectionInfo {
    pub fn from_sdk(id: &str, s: &aws_sdk_backup::types::BackupSelection) -> Self {
        let tag_conditions = s
            .list_of_tags()
            .iter()
            .map(|c| format!("{} {} = {}", c.condition_type().as_str(), c.condition_key(), c.condition_value()))
            .collect();
        let mut conditions = Vec::new();
        if let Some(c) = s.conditions() {
            for (op, list) in [
                ("StringEquals", c.string_equals()),
                ("StringNotEquals", c.string_not_equals()),
                ("StringLike", c.string_like()),
                ("StringNotLike", c.string_not_like()),
            ] {
                for p in list {
                    conditions.push(format!(
                        "{} {} = {}",
                        op,
                        p.condition_key().unwrap_or("—"),
                        p.condition_value().unwrap_or("—")
                    ));
                }
            }
        }
        Self {
            name: s.selection_name().to_string(),
            id: id.to_string(),
            role_arn: s.iam_role_arn().to_string(),
            resources: s.resources().to_vec(),
            not_resources: s.not_resources().to_vec(),
            tag_conditions,
            conditions,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BackupPlanDetails {
    pub rules: Vec<BackupRule>,
    pub selections: Vec<BackupSelectionInfo>,
    /// `ListBackupSelections` failed: the selections are unknown, not none.
    pub selections_error: Option<String>,
}

/// At most this many selections get a `GetBackupSelection` each.
const MAX_SELECTION_DETAILS: usize = 25;

pub async fn fetch_backup_plan_details(
    client: BackupClient,
    plan_id: String,
) -> Result<BackupPlanDetails> {
    let rules = match client.get_backup_plan().backup_plan_id(&plan_id).send().await {
        Ok(resp) => resp
            .backup_plan()
            .map(|p| p.rules().iter().map(BackupRule::from_sdk).collect())
            .unwrap_or_default(),
        Err(e) => return Err(crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))),
    };

    let mut listed: Vec<(String, String)> = Vec::new(); // (id, name)
    let mut selections_error = None;
    let mut token: Option<String> = None;
    loop {
        let mut req = client.list_backup_selections().backup_plan_id(&plan_id);
        if let Some(t) = &token {
            req = req.next_token(t);
        }
        match req.send().await {
            Ok(page) => {
                for s in page.backup_selections_list() {
                    listed.push((
                        s.selection_id().unwrap_or_default().to_string(),
                        s.selection_name().unwrap_or_default().to_string(),
                    ));
                }
                token = next_page_token(page.next_token(), &token);
                if token.is_none() {
                    break;
                }
            }
            Err(e) => {
                selections_error = Some(format!(
                    "Selections unavailable: {}",
                    crate::error::sdk_error_message(&e)
                ));
                break;
            }
        }
    }

    let mut selections = futures::future::join_all(listed.iter().take(MAX_SELECTION_DETAILS).map(|(id, name)| {
        let client = client.clone();
        let plan_id = plan_id.clone();
        let (id, name) = (id.clone(), name.clone());
        async move {
            match client
                .get_backup_selection()
                .backup_plan_id(&plan_id)
                .selection_id(&id)
                .send()
                .await
            {
                Ok(r) => match r.backup_selection() {
                    Some(sel) => BackupSelectionInfo::from_sdk(&id, sel),
                    None => BackupSelectionInfo { name, id, ..Default::default() },
                },
                Err(e) => BackupSelectionInfo {
                    name,
                    id,
                    error: Some(format!("Detail unavailable: {}", crate::error::sdk_error_message(&e))),
                    ..Default::default()
                },
            }
        }
    }))
    .await;
    for (id, name) in listed.iter().skip(MAX_SELECTION_DETAILS) {
        selections.push(BackupSelectionInfo {
            name: name.clone(),
            id: id.clone(),
            error: Some(format!("Detail not fetched (first {} only)", MAX_SELECTION_DETAILS)),
            ..Default::default()
        });
    }

    Ok(BackupPlanDetails { rules, selections, selections_error })
}

impl BackupRule {
    fn from_sdk(r: &aws_sdk_backup::types::BackupRule) -> Self {
        let lifecycle = r
            .lifecycle()
            .map(|lc| {
                let mut parts = Vec::new();
                if let Some(cold) = lc.move_to_cold_storage_after_days() {
                    parts.push(format!("cold@{}d", cold));
                }
                if let Some(del) = lc.delete_after_days() {
                    parts.push(format!("delete@{}d", del));
                }
                if parts.is_empty() {
                    "—".to_string()
                } else {
                    parts.join(", ")
                }
            })
            .unwrap_or_else(|| "—".to_string());
        Self {
            name: r.rule_name().to_string(),
            target_vault: r.target_backup_vault_name().to_string(),
            schedule: r.schedule_expression().unwrap_or("—").to_string(),
            lifecycle,
            start_window: r
                .start_window_minutes()
                .map(|m| format!("{} min", m))
                .unwrap_or_else(|| "—".to_string()),
        }
    }
}

// ── Lazy: recovery points per vault ──────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct RecoveryPoint {
    pub arn: String,
    pub resource_type: String,
    pub status: String,
    pub created: Option<String>,
    pub size: Option<i64>,
    /// Set for the by-resource list (the vault holding the point).
    pub vault: Option<String>,
}

/// `ListRecoveryPointsByResource` for one protected resource.
pub async fn fetch_recovery_points_by_resource(
    client: BackupClient,
    resource_arn: String,
) -> std::result::Result<Vec<RecoveryPoint>, String> {
    let mut points: Vec<RecoveryPoint> = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut req = client
            .list_recovery_points_by_resource()
            .resource_arn(&resource_arn)
            .max_results(100);
        if let Some(t) = &token {
            req = req.next_token(t);
        }
        let page = req
            .send()
            .await
            .map_err(|e| format!("Recovery points unavailable: {}", crate::error::sdk_error_message(&e)))?;
        for rp in page.recovery_points() {
            points.push(RecoveryPoint {
                arn: rp.recovery_point_arn().unwrap_or_default().to_string(),
                resource_type: String::new(),
                status: rp.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                created: rp.creation_date().map(|d| fmt_epoch_secs(d.secs())),
                size: rp.backup_size_bytes(),
                vault: rp.backup_vault_name().map(str::to_string),
            });
        }
        token = next_page_token(page.next_token(), &token);
        if token.is_none() || points.len() >= MAX_RECOVERY_POINTS {
            break;
        }
    }
    Ok(points)
}

/// A vault's access policy and SNS notifications. Each half is `Err` when its
/// call failed (unknown), `Ok(None)` when the vault has none.
#[derive(Debug, Clone)]
pub struct VaultAccess {
    pub policy: std::result::Result<Option<String>, String>,
    pub notifications: std::result::Result<Option<VaultNotifications>, String>,
}

#[derive(Debug, Clone)]
pub struct VaultNotifications {
    pub topic_arn: String,
    pub events: Vec<String>,
}

pub async fn fetch_vault_access(
    client: BackupClient,
    vault_name: String,
) -> std::result::Result<VaultAccess, String> {
    use aws_sdk_backup::error::ProvideErrorMetadata;
    let (pol, notif) = futures::future::join(
        client.get_backup_vault_access_policy().backup_vault_name(&vault_name).send(),
        client.get_backup_vault_notifications().backup_vault_name(&vault_name).send(),
    )
    .await;
    // "None attached" comes back as ResourceNotFoundException: an answer, not a failure.
    let policy = match pol {
        Ok(r) => Ok(r.policy().filter(|p| !p.is_empty()).map(str::to_string)),
        Err(e) if e.code() == Some("ResourceNotFoundException") => Ok(None),
        Err(e) => Err(format!("Access policy unavailable: {}", crate::error::sdk_error_message(&e))),
    };
    let notifications = match notif {
        Ok(r) => Ok(r.sns_topic_arn().filter(|t| !t.is_empty()).map(|t| VaultNotifications {
            topic_arn: t.to_string(),
            events: r.backup_vault_events().iter().map(|e| e.as_str().to_string()).collect(),
        })),
        Err(e) if e.code() == Some("ResourceNotFoundException") => Ok(None),
        Err(e) => Err(format!("Notifications unavailable: {}", crate::error::sdk_error_message(&e))),
    };
    Ok(VaultAccess { policy, notifications })
}

pub async fn fetch_recovery_points(
    client: BackupClient,
    vault_name: String,
) -> Result<Vec<RecoveryPoint>> {
    let mut points: Vec<RecoveryPoint> = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut req = client
            .list_recovery_points_by_backup_vault()
            .backup_vault_name(&vault_name)
            .max_results(100);
        if let Some(t) = &token {
            req = req.next_token(t);
        }
        match req.send().await {
            Ok(page) => {
                for rp in page.recovery_points() {
                    points.push(RecoveryPoint {
                        arn: rp.recovery_point_arn().unwrap_or_default().to_string(),
                        resource_type: rp.resource_type().unwrap_or_default().to_string(),
                        status: rp
                            .status()
                            .map(|s| s.as_str().to_string())
                            .unwrap_or_default(),
                        created: rp.creation_date().map(|d| fmt_epoch_secs(d.secs())),
                        size: rp.backup_size_in_bytes(),
                        vault: None,
                    });
                }
                token = next_page_token(page.next_token(), &token);
                if token.is_none() || points.len() >= MAX_RECOVERY_POINTS {
                    break;
                }
            }
            Err(e) => return Err(crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))),
        }
    }
    Ok(points)
}

// ── BackupVault ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct BackupVault {
    pub name: String,
    pub arn: String,
    pub recovery_points: i64,
    pub encryption_key_arn: String,
    pub locked: bool,
    pub created: Option<String>,
    pub tags: HashMap<String, String>,
}

impl BackupVault {
    fn from_sdk(v: &aws_sdk_backup::types::BackupVaultListMember) -> Self {
        Self {
            name: v.backup_vault_name().unwrap_or_default().to_string(),
            arn: v.backup_vault_arn().unwrap_or_default().to_string(),
            recovery_points: v.number_of_recovery_points(),
            encryption_key_arn: v.encryption_key_arn().unwrap_or_default().to_string(),
            locked: v.locked().unwrap_or(false),
            created: v.creation_date().map(|d| fmt_epoch_secs(d.secs())),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum BackupVaultDetailSection,
    pub static BACKUP_VAULT_SECTIONS = [
        Overview "Overview",
        RecoveryPoints "Recovery Points" => crate::app::App::trigger_backup_recovery_points_load,
        Access "Access" => crate::app::App::trigger_backup_vault_access_load,
        Tags "Tags",
    ]
}

impl Resource for BackupVault {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&BACKUP_VAULT_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Backup Vault"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {}", self.name, self.arn)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Vault".to_string(), self.name.clone()),
            ("Recovery Points".to_string(), self.recovery_points.to_string()),
            ("Locked".to_string(), self.locked.to_string()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/backup/home?region={}#/backupvaults/details/{}",
            region, region, self.name
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── BackupPlan ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct BackupPlan {
    pub id: String,
    pub name: String,
    pub arn: String,
    pub last_execution: Option<String>,
    pub tags: HashMap<String, String>,
}

impl BackupPlan {
    fn from_sdk(p: &aws_sdk_backup::types::BackupPlansListMember) -> Self {
        Self {
            id: p.backup_plan_id().unwrap_or_default().to_string(),
            name: p.backup_plan_name().unwrap_or_default().to_string(),
            arn: p.backup_plan_arn().unwrap_or_default().to_string(),
            last_execution: p.last_execution_date().map(|d| fmt_epoch_secs(d.secs())),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum BackupPlanDetailSection,
    pub static BACKUP_PLAN_SECTIONS = [
        Rules "Rules" => crate::app::App::trigger_backup_plan_details_load,
        Selections "Selections" => crate::app::App::trigger_backup_plan_details_load,
        Tags "Tags",
    ]
}

impl Resource for BackupPlan {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&BACKUP_PLAN_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Backup Plan"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.id, self.arn)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Plan".to_string(), self.name.clone()),
            ("ID".to_string(), self.id.clone()),
            (
                "Last Run".to_string(),
                self.last_execution.clone().unwrap_or_else(|| "—".to_string()),
            ),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/backup/home?region={}#/backupplans/details/{}",
            region, region, self.id
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── ProtectedResource ────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ProtectedResource {
    pub arn: String,
    pub resource_type: String,
    pub last_backup: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ProtectedResource {
    fn from_sdk(r: &aws_sdk_backup::types::ProtectedResource) -> Self {
        Self {
            arn: r.resource_arn().unwrap_or_default().to_string(),
            resource_type: r.resource_type().unwrap_or_default().to_string(),
            last_backup: r.last_backup_time().map(|d| fmt_epoch_secs(d.secs())),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ProtectedResourceDetailSection,
    pub static PROTECTED_RESOURCE_SECTIONS = [
        Overview "Overview",
        RecoveryPoints "Recovery Points" => crate::app::App::trigger_backup_resource_points_load,
    ]
}

impl Resource for ProtectedResource {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&PROTECTED_RESOURCE_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        // Last path/colon segment is the most readable label.
        self.arn
            .rsplit(['/', ':'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.arn)
    }
    fn resource_type(&self) -> &str {
        "Protected Resource"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {}", self.arn, self.resource_type)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Resource".to_string(), self.arn.clone()),
            ("Type".to_string(), self.resource_type.clone()),
            (
                "Last Backup".to_string(),
                self.last_backup.clone().unwrap_or_else(|| "never".to_string()),
            ),
        ]
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── BackupJob ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct BackupJob {
    pub id: String,
    pub resource_arn: String,
    pub resource_type: String,
    pub state: String,
    pub created: Option<String>,
    pub completed: Option<String>,
    pub vault: String,
    pub bytes: Option<i64>,
    pub tags: HashMap<String, String>,
}

impl BackupJob {
    fn from_sdk(j: &aws_sdk_backup::types::BackupJob) -> Self {
        Self {
            id: j.backup_job_id().unwrap_or_default().to_string(),
            resource_arn: j.resource_arn().unwrap_or_default().to_string(),
            resource_type: j.resource_type().unwrap_or_default().to_string(),
            state: j.state().map(|s| s.as_str().to_string()).unwrap_or_default(),
            created: j.creation_date().map(|d| fmt_epoch_secs(d.secs())),
            completed: j.completion_date().map(|d| fmt_epoch_secs(d.secs())),
            vault: j.backup_vault_name().unwrap_or_default().to_string(),
            bytes: j.backup_size_in_bytes(),
            tags: HashMap::new(),
        }
    }
}

impl Resource for BackupJob {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        let res = self
            .resource_arn
            .rsplit(['/', ':'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.resource_arn);
        // Pair the resource with the job state for a readable list row.
        res
    }
    fn resource_type(&self) -> &str {
        "Backup Job"
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "COMPLETED" => ResourceState::Available,
            "FAILED" | "ABORTED" | "EXPIRED" => ResourceState::Unavailable,
            "RUNNING" | "CREATED" | "PENDING" => ResourceState::Pending,
            "ABORTING" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.resource_arn, self.resource_type, self.state, self.vault
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Resource".to_string(), self.resource_arn.clone()),
            ("Type".to_string(), self.resource_type.clone()),
            ("State".to_string(), self.state.clone()),
            ("Vault".to_string(), self.vault.clone()),
        ];
        if let Some(c) = &self.created {
            rows.push(("Created".to_string(), c.clone()));
        }
        if let Some(c) = &self.completed {
            rows.push(("Completed".to_string(), c.clone()));
        }
        if let Some(b) = self.bytes {
            rows.push(("Size".to_string(), fmt_bytes(b)));
        }
        rows
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── RestoreJob / CopyJob ─────────────────────────────────────────────────────

fn last_segment(arn: &str) -> &str {
    arn.rsplit(['/', ':']).next().filter(|s| !s.is_empty()).unwrap_or(arn)
}

fn job_state(state: &str) -> ResourceState {
    match state {
        "COMPLETED" => ResourceState::Available,
        "FAILED" | "ABORTED" | "EXPIRED" => ResourceState::Unavailable,
        "RUNNING" | "CREATED" | "PENDING" => ResourceState::Pending,
        "ABORTING" => ResourceState::Deleting,
        other => ResourceState::Unknown(other.to_string()),
    }
}

#[derive(Debug, Clone)]
pub struct RestoreJob {
    pub id: String,
    pub recovery_point_arn: String,
    pub source_resource_arn: String,
    pub created_resource_arn: String,
    pub resource_type: String,
    pub state: String,
    pub status_message: String,
    pub percent_done: String,
    pub role_arn: String,
    pub created: Option<String>,
    pub completed: Option<String>,
    pub bytes: Option<i64>,
    pub tags: HashMap<String, String>,
}

impl RestoreJob {
    pub fn from_sdk(j: &aws_sdk_backup::types::RestoreJobsListMember) -> Self {
        Self {
            id: j.restore_job_id().unwrap_or_default().to_string(),
            recovery_point_arn: j.recovery_point_arn().unwrap_or_default().to_string(),
            source_resource_arn: j.source_resource_arn().unwrap_or_default().to_string(),
            created_resource_arn: j.created_resource_arn().unwrap_or_default().to_string(),
            resource_type: j.resource_type().unwrap_or_default().to_string(),
            state: j.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            status_message: j.status_message().unwrap_or_default().to_string(),
            percent_done: j.percent_done().unwrap_or_default().to_string(),
            role_arn: j.iam_role_arn().unwrap_or_default().to_string(),
            created: j.creation_date().map(|d| fmt_epoch_secs(d.secs())),
            completed: j.completion_date().map(|d| fmt_epoch_secs(d.secs())),
            bytes: j.backup_size_in_bytes(),
            tags: HashMap::new(),
        }
    }
}

impl Resource for RestoreJob {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        // The restored resource if it exists, else what it was restored from.
        let arn = if self.created_resource_arn.is_empty() {
            &self.source_resource_arn
        } else {
            &self.created_resource_arn
        };
        if arn.is_empty() {
            &self.id
        } else {
            last_segment(arn)
        }
    }
    fn resource_type(&self) -> &str {
        "Restore Job"
    }
    fn state(&self) -> ResourceState {
        job_state(&self.state)
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.id, self.source_resource_arn, self.created_resource_arn, self.resource_type, self.state
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Restore Job".to_string(), self.id.clone()),
            ("Type".to_string(), self.resource_type.clone()),
            ("State".to_string(), self.state.clone()),
        ];
        if !self.percent_done.is_empty() {
            rows.push(("Progress".to_string(), format!("{}%", self.percent_done.trim_end_matches('%'))));
        }
        if !self.status_message.is_empty() {
            rows.push(("Status Message".to_string(), self.status_message.clone()));
        }
        for (k, v) in [
            ("Source Resource", &self.source_resource_arn),
            ("Restored Resource", &self.created_resource_arn),
            ("Recovery Point", &self.recovery_point_arn),
            ("Role", &self.role_arn),
        ] {
            if !v.is_empty() {
                rows.push((k.to_string(), v.clone()));
            }
        }
        if let Some(c) = &self.created {
            rows.push(("Created".to_string(), c.clone()));
        }
        if let Some(c) = &self.completed {
            rows.push(("Completed".to_string(), c.clone()));
        }
        if let Some(b) = self.bytes {
            rows.push(("Size".to_string(), fmt_bytes(b)));
        }
        rows
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub struct CopyJob {
    pub id: String,
    pub resource_arn: String,
    pub resource_type: String,
    pub state: String,
    pub status_message: String,
    pub source_vault_arn: String,
    pub destination_vault_arn: String,
    pub source_recovery_point_arn: String,
    pub destination_recovery_point_arn: String,
    pub role_arn: String,
    pub created: Option<String>,
    pub completed: Option<String>,
    pub bytes: Option<i64>,
    pub tags: HashMap<String, String>,
}

impl CopyJob {
    pub fn from_sdk(j: &aws_sdk_backup::types::CopyJob) -> Self {
        Self {
            id: j.copy_job_id().unwrap_or_default().to_string(),
            resource_arn: j.resource_arn().unwrap_or_default().to_string(),
            resource_type: j.resource_type().unwrap_or_default().to_string(),
            state: j.state().map(|s| s.as_str().to_string()).unwrap_or_default(),
            status_message: j.status_message().unwrap_or_default().to_string(),
            source_vault_arn: j.source_backup_vault_arn().unwrap_or_default().to_string(),
            destination_vault_arn: j.destination_backup_vault_arn().unwrap_or_default().to_string(),
            source_recovery_point_arn: j.source_recovery_point_arn().unwrap_or_default().to_string(),
            destination_recovery_point_arn: j.destination_recovery_point_arn().unwrap_or_default().to_string(),
            role_arn: j.iam_role_arn().unwrap_or_default().to_string(),
            created: j.creation_date().map(|d| fmt_epoch_secs(d.secs())),
            completed: j.completion_date().map(|d| fmt_epoch_secs(d.secs())),
            bytes: j.backup_size_in_bytes(),
            tags: HashMap::new(),
        }
    }
}

impl Resource for CopyJob {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.resource_arn.is_empty() {
            &self.id
        } else {
            last_segment(&self.resource_arn)
        }
    }
    fn resource_type(&self) -> &str {
        "Copy Job"
    }
    fn state(&self) -> ResourceState {
        job_state(&self.state)
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {}",
            self.id, self.resource_arn, self.resource_type, self.state, self.source_vault_arn, self.destination_vault_arn
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Copy Job".to_string(), self.id.clone()),
            ("Type".to_string(), self.resource_type.clone()),
            ("State".to_string(), self.state.clone()),
        ];
        if !self.status_message.is_empty() {
            rows.push(("Status Message".to_string(), self.status_message.clone()));
        }
        for (k, v) in [
            ("Resource", &self.resource_arn),
            ("Source Vault", &self.source_vault_arn),
            ("Destination Vault", &self.destination_vault_arn),
            ("Source Recovery Point", &self.source_recovery_point_arn),
            ("Destination Recovery Point", &self.destination_recovery_point_arn),
            ("Role", &self.role_arn),
        ] {
            if !v.is_empty() {
                rows.push((k.to_string(), v.clone()));
            }
        }
        if let Some(c) = &self.created {
            rows.push(("Created".to_string(), c.clone()));
        }
        if let Some(c) = &self.completed {
            rows.push(("Completed".to_string(), c.clone()));
        }
        if let Some(b) = self.bytes {
            rows.push(("Size".to_string(), fmt_bytes(b)));
        }
        rows
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A resource policy as indented JSON when it parses, else the raw text.
pub fn pretty_policy(doc: &str) -> String {
    serde_json::from_str::<serde_json::Value>(doc)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or_else(|_| doc.to_string())
}

// ── Helpers ──────────────────────────────────────────────────────────────────

pub fn fmt_bytes(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut b = bytes as f64;
    let mut i = 0;
    while b >= 1024.0 && i < UNITS.len() - 1 {
        b /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", b, UNITS[i])
    }
}

fn fmt_epoch_secs(secs: i64) -> String {
    let days = secs / 86400;
    let time_rem = secs % 86400;
    let h = time_rem / 3600;
    let m = (time_rem % 3600) / 60;
    let (y, mo, d) = epoch_days_to_ymd(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, mo, d, h, m)
}

fn epoch_days_to_ymd(mut days: i64) -> (i32, u8, u8) {
    let mut year = 1970i32;
    loop {
        let dy = if is_leap(year) { 366 } else { 365 };
        if days < dy {
            break;
        }
        days -= dy;
        year += 1;
    }
    let dm = [
        31u8,
        if is_leap(year) { 29 } else { 28 },
        31, 30, 31, 30, 31, 31, 30, 31, 30, 31,
    ];
    let mut month = 1u8;
    for &d in &dm {
        if days < d as i64 {
            break;
        }
        days -= d as i64;
        month += 1;
    }
    (year, month, (days + 1) as u8)
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_sdk_backup::primitives::DateTime;

    #[test]
    fn restore_job_reads_the_restored_resource_and_state() {
        let j = RestoreJob::from_sdk(
            &aws_sdk_backup::types::RestoreJobsListMember::builder()
                .restore_job_id("rj-1")
                .source_resource_arn("arn:aws:ec2:us-east-1:1:volume/vol-src")
                .created_resource_arn("arn:aws:ec2:us-east-1:1:volume/vol-new")
                .status(aws_sdk_backup::types::RestoreJobStatus::Completed)
                .percent_done("100.0")
                .creation_date(DateTime::from_secs(1_700_000_000))
                .build(),
        );
        assert_eq!(j.name(), "vol-new");
        assert_eq!(j.state(), ResourceState::Available);
        assert!(j.details().iter().any(|(k, v)| k == "Progress" && v == "100.0%"));
        assert!(j.created.as_deref().unwrap().starts_with("2023-11-14"));
    }

    #[test]
    fn failed_copy_job_is_unavailable_and_lists_both_vaults() {
        let j = CopyJob::from_sdk(
            &aws_sdk_backup::types::CopyJob::builder()
                .copy_job_id("cj-1")
                .resource_arn("arn:aws:rds:us-east-1:1:db:prod")
                .source_backup_vault_arn("arn:aws:backup:us-east-1:1:backup-vault:a")
                .destination_backup_vault_arn("arn:aws:backup:us-west-2:1:backup-vault:b")
                .state(aws_sdk_backup::types::CopyJobState::Failed)
                .status_message("denied")
                .build(),
        );
        assert_eq!(j.name(), "prod");
        assert_eq!(j.state(), ResourceState::Unavailable);
        let d = j.details();
        assert!(d.iter().any(|(k, v)| k == "Destination Vault" && v.contains("us-west-2")));
        assert!(d.iter().any(|(k, v)| k == "Status Message" && v == "denied"));
    }

    #[test]
    fn selection_info_flattens_tags_and_conditions() {
        let sel = aws_sdk_backup::types::BackupSelection::builder()
            .selection_name("s")
            .iam_role_arn("arn:aws:iam::1:role/r")
            .resources("arn:aws:ec2:*:*:volume/*")
            .list_of_tags(
                aws_sdk_backup::types::Condition::builder()
                    .condition_type(aws_sdk_backup::types::ConditionType::Stringequals)
                    .condition_key("backup")
                    .condition_value("yes")
                    .build()
                    .unwrap(),
            )
            .conditions(
                aws_sdk_backup::types::Conditions::builder()
                    .string_like(
                        aws_sdk_backup::types::ConditionParameter::builder()
                            .condition_key("aws:ResourceTag/env")
                            .condition_value("prod*")
                            .build(),
                    )
                    .build(),
            )
            .build()
            .unwrap();
        let i = BackupSelectionInfo::from_sdk("sid", &sel);
        assert_eq!(i.tag_conditions, vec!["STRINGEQUALS backup = yes"]);
        assert_eq!(i.conditions, vec!["StringLike aws:ResourceTag/env = prod*"]);
        assert_eq!(i.role_arn, "arn:aws:iam::1:role/r");
    }
}
