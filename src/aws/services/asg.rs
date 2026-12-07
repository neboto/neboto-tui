use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_autoscaling::Client as AsgClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

pub struct AutoScalingService {
    client: AsgClient,
}

impl AutoScalingService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.asg_client(),
        }
    }
}

#[async_trait]
impl AwsService for AutoScalingService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Asg
    }

    fn name(&self) -> &str {
        "Auto Scaling"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Asg).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;

        let mut paginator = self
            .client
            .describe_auto_scaling_groups()
            .into_paginator()
            .send();
        while let Some(result) = paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .auto_scaling_groups()
                        .iter()
                        .map(|g| Box::new(AsgGroup::from_sdk(g)) as Box<dyn Resource>)
                        .collect();
                    let count = batch.len();
                    if count == 0 {
                        continue;
                    }
                    total += count;
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total,
                            total_count: None,
                            status_message: Some("Loading Auto Scaling groups…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list Auto Scaling groups: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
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

// ── AsgGroup ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct AsgInstance {
    pub instance_id: String,
    pub instance_type: Option<String>,
    pub availability_zone: String,
    pub lifecycle_state: String,
    pub health_status: String,
}

#[derive(Debug, Clone)]
pub struct AsgGroup {
    pub name: String,
    /// Full ARN (contains a UUID, so it can't be rebuilt from the name) —
    /// needed by the Compute Optimizer lens.
    pub arn: String,
    pub min_size: i32,
    pub max_size: i32,
    pub desired_capacity: i32,
    pub default_cooldown: i32,
    pub health_check_type: String,
    pub health_check_grace_period: Option<i32>,
    pub launch_template: Option<String>,
    pub launch_configuration: Option<String>,
    pub mixed_instances_policy: bool,
    pub availability_zones: Vec<String>,
    pub vpc_zone_identifier: Option<String>,
    pub load_balancer_names: Vec<String>,
    pub target_group_count: usize,
    pub suspended_processes: Vec<String>,
    pub status: Option<String>,
    pub created_time: String,
    pub instances: Vec<AsgInstance>,
    pub tags: HashMap<String, String>,
    /// Which instances a scale-in removes first, in evaluation order.
    pub termination_policies: Vec<String>,
    /// `NewInstancesProtectedFromScaleIn`.
    pub scale_in_protection: bool,
}

impl AsgGroup {
    pub fn from_sdk(g: &aws_sdk_autoscaling::types::AutoScalingGroup) -> Self {
        let tags: HashMap<String, String> = g
            .tags()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
            .collect();

        let launch_template = g.launch_template().map(|lt| {
            let name = lt.launch_template_name().unwrap_or("").to_string();
            match lt.version() {
                Some(v) => format!("{} (v{})", name, v),
                None => name,
            }
        });

        let instances: Vec<AsgInstance> = g
            .instances()
            .iter()
            .map(|i| AsgInstance {
                instance_id: i.instance_id().unwrap_or("").to_string(),
                instance_type: i.instance_type().map(|s| s.to_string()),
                availability_zone: i.availability_zone().unwrap_or("").to_string(),
                lifecycle_state: i
                    .lifecycle_state()
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_default(),
                health_status: i.health_status().unwrap_or("").to_string(),
            })
            .collect();

        Self {
            arn: g.auto_scaling_group_arn().unwrap_or_default().to_string(),
            name: g.auto_scaling_group_name().unwrap_or("").to_string(),
            min_size: g.min_size().unwrap_or(0),
            max_size: g.max_size().unwrap_or(0),
            desired_capacity: g.desired_capacity().unwrap_or(0),
            default_cooldown: g.default_cooldown().unwrap_or(0),
            health_check_type: g.health_check_type().unwrap_or("").to_string(),
            health_check_grace_period: g.health_check_grace_period(),
            launch_template,
            launch_configuration: g.launch_configuration_name().map(|s| s.to_string()),
            mixed_instances_policy: g.mixed_instances_policy().is_some(),
            availability_zones: g.availability_zones().to_vec(),
            vpc_zone_identifier: g.vpc_zone_identifier().map(|s| s.to_string()),
            load_balancer_names: g.load_balancer_names().to_vec(),
            target_group_count: g.traffic_sources().len(),
            suspended_processes: g
                .suspended_processes()
                .iter()
                .filter_map(|p| p.process_name().map(|s| s.to_string()))
                .collect(),
            status: g.status().map(|s| s.to_string()),
            created_time: g
                .created_time()
                .map(|t| {
                    let s = t.to_string();
                    s.split('.').next().unwrap_or(&s).replace('T', " ")
                })
                .unwrap_or_default(),
            instances,
            tags,
            termination_policies: g.termination_policies().to_vec(),
            scale_in_protection: g.new_instances_protected_from_scale_in().unwrap_or(false),
        }
    }

    /// Count of instances currently in the InService lifecycle state.
    pub fn in_service_count(&self) -> usize {
        self.instances
            .iter()
            .filter(|i| i.lifecycle_state == "InService")
            .count()
    }
}

crate::sections! {
    pub enum AsgGroupDetailSection,
    pub static ASG_GROUP_SECTIONS = [
        Capacity "Capacity",
        Instances "Instances",
        Activities "Activities" => crate::app::App::trigger_asg_activities_load,
        Tags "Tags",
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
        Lifecycle "Lifecycle" => crate::app::App::trigger_asg_lifecycle_load,
        Scaling "Scaling" => crate::app::App::trigger_asg_scaling_load,
    ]
}

impl Resource for AsgGroup {
    fn references(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.launch_template { r("Launch Template", x); }
        if let Some(x) = &self.launch_configuration { r("Launch Configuration", x); }
        if let Some(zones) = &self.vpc_zone_identifier {
            for x in zones.split(',') { r("Subnet", x.trim()); }
        }
        for x in &self.load_balancer_names { r("Load Balancer", x); }
        for i in &self.instances { r("Instance", &i.instance_id); }
        v
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ASG_GROUP_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws autoscaling describe-auto-scaling-groups --auto-scaling-group-names {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn cli_actions(&self) -> Vec<crate::aws::cli_actions::CliAction> {
        use crate::aws::cli_actions::{CliAction, CliTier};
        use crate::aws::resource::shell_quote;
        let name = shell_quote(&self.name);
        vec![
            CliAction::batchable(
                CliTier::Inspect,
                "describe-auto-scaling-groups",
                "aws autoscaling describe-auto-scaling-groups --auto-scaling-group-names",
                &self.name,
                "",
            ),
            CliAction::new(
                CliTier::Inspect,
                "describe-scaling-activities",
                format!(
                    "aws autoscaling describe-scaling-activities --auto-scaling-group-name {} --max-items 20",
                    name
                ),
            ),
            CliAction::new(
                CliTier::Change,
                "set-desired-capacity",
                format!(
                    "aws autoscaling set-desired-capacity --auto-scaling-group-name {} --desired-capacity {}",
                    name, self.desired_capacity
                ),
            )
            .with_note(format!(
                "prefilled with the current capacity ({}; min {}, max {}) — edit before running",
                self.desired_capacity, self.min_size, self.max_size
            )),
            CliAction::new(
                CliTier::Change,
                "start-instance-refresh",
                format!("aws autoscaling start-instance-refresh --auto-scaling-group-name {}", name),
            )
            .with_note("rolls every instance onto the current launch template"),
        ]
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "Auto Scaling Group"
    }

    fn state(&self) -> ResourceState {
        // A group with no status string is steady-state; a status string means
        // it's being deleted/updated.
        match &self.status {
            Some(_) => ResourceState::Pending,
            None => ResourceState::Running,
        }
    }

    fn state_label(&self) -> String {
        // The console's Status column is blank for a steady group.
        match &self.status {
            Some(s) => native_state_label(s, || self.state()),
            None => "steady".to_string(),
        }
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {}",
            self.name,
            self.launch_template.clone().unwrap_or_default(),
            self.availability_zones.join(" ")
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            (
                "Capacity".to_string(),
                format!(
                    "{} desired ({} min / {} max)",
                    self.desired_capacity, self.min_size, self.max_size
                ),
            ),
            (
                "Instances".to_string(),
                format!("{} in service / {}", self.in_service_count(), self.instances.len()),
            ),
            ("Health Check".to_string(), self.health_check_type.clone()),
        ]
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/ec2/home?region={}#AutoScalingGroupDetails:id={};view=details",
            region, region, self.name
        ))
    }
}

// ── Scaling activities (lazy-loaded via describe_scaling_activities) ───────────

#[derive(Debug, Clone)]
pub struct ScalingActivity {
    pub start_time: String,
    /// Epoch seconds of `start_time` (0 when absent) — the timeline sorts on it.
    pub start_secs: i64,
    pub status_code: String,
    pub description: String,
    pub cause: String,
    pub progress: Option<i32>,
    pub status_message: Option<String>,
}

/// One lifecycle hook: the pause AWS inserts on launch or terminate.
#[derive(Debug, Clone)]
pub struct AsgLifecycleHook {
    pub name: String,
    pub transition: String,
    pub heartbeat_timeout: Option<i32>,
    pub global_timeout: Option<i32>,
    pub default_result: Option<String>,
    pub notification_target: Option<String>,
    pub role_arn: Option<String>,
    pub metadata: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AsgWarmInstance {
    pub instance_id: String,
    pub lifecycle_state: String,
    pub az: Option<String>,
    pub instance_type: Option<String>,
    pub health: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AsgWarmPool {
    pub pool_state: String,
    pub status: Option<String>,
    pub min_size: Option<i32>,
    pub max_prepared_capacity: Option<i32>,
    pub reuse_on_scale_in: Option<bool>,
    pub instances: Vec<AsgWarmInstance>,
}

/// The Lifecycle section: hooks and warm pool, fetched independently so a
/// denial of one still shows the other.
#[derive(Debug, Clone)]
pub struct AsgLifecycle {
    pub hooks: std::result::Result<Vec<AsgLifecycleHook>, String>,
    /// `Ok(None)` = the group has no warm pool.
    pub warm_pool: std::result::Result<Option<AsgWarmPool>, String>,
}

pub async fn fetch_asg_lifecycle(client: AsgClient, group_name: String) -> Result<AsgLifecycle> {
    let (hooks, warm_pool) = tokio::join!(
        fetch_lifecycle_hooks(&client, &group_name),
        fetch_warm_pool(&client, &group_name)
    );
    Ok(AsgLifecycle { hooks, warm_pool })
}

async fn fetch_lifecycle_hooks(
    client: &AsgClient,
    group_name: &str,
) -> std::result::Result<Vec<AsgLifecycleHook>, String> {
    // Unpaginated: a group holds at most 50 hooks.
    let resp = client
        .describe_lifecycle_hooks()
        .auto_scaling_group_name(group_name)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    let mut hooks: Vec<AsgLifecycleHook> = resp
        .lifecycle_hooks()
        .iter()
        .map(|h| AsgLifecycleHook {
            name: h.lifecycle_hook_name().unwrap_or_default().to_string(),
            transition: h.lifecycle_transition().unwrap_or_default().to_string(),
            heartbeat_timeout: h.heartbeat_timeout(),
            global_timeout: h.global_timeout(),
            default_result: h.default_result().map(str::to_string),
            notification_target: h
                .notification_target_arn()
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            role_arn: h.role_arn().filter(|s| !s.is_empty()).map(str::to_string),
            metadata: h.notification_metadata().filter(|s| !s.is_empty()).map(str::to_string),
        })
        .collect();
    // Launching before Terminating, then by name.
    hooks.sort_by(|a, b| a.transition.cmp(&b.transition).then_with(|| a.name.cmp(&b.name)));
    Ok(hooks)
}

async fn fetch_warm_pool(
    client: &AsgClient,
    group_name: &str,
) -> std::result::Result<Option<AsgWarmPool>, String> {
    let mut pool: Option<AsgWarmPool> = None;
    let mut instances = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_warm_pool()
            .auto_scaling_group_name(group_name)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        if pool.is_none() {
            // No configuration = no warm pool (the call still succeeds).
            pool = resp.warm_pool_configuration().map(|c| AsgWarmPool {
                pool_state: c.pool_state().map(|s| s.as_str().to_string()).unwrap_or_default(),
                status: c.status().map(|s| s.as_str().to_string()),
                min_size: c.min_size(),
                // -1 is PutWarmPool's "reset to default"; read it as unset too.
                max_prepared_capacity: c.max_group_prepared_capacity().filter(|n| *n >= 0),
                reuse_on_scale_in: c.instance_reuse_policy().and_then(|p| p.reuse_on_scale_in()),
                instances: Vec::new(),
            });
        }
        instances.extend(resp.instances().iter().map(|i| AsgWarmInstance {
            instance_id: i.instance_id().unwrap_or_default().to_string(),
            lifecycle_state: i
                .lifecycle_state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default(),
            az: i.availability_zone().map(str::to_string),
            instance_type: i.instance_type().map(str::to_string),
            health: i.health_status().map(str::to_string),
        }));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    Ok(pool.map(|mut p| {
        p.instances = instances;
        p
    }))
}

/// One scaling policy, flattened to what the Scaling section prints.
#[derive(Debug, Clone)]
pub struct AsgPolicy {
    pub name: String,
    /// `TargetTrackingScaling`, `StepScaling`, `SimpleScaling`, `PredictiveScaling`.
    pub policy_type: String,
    pub enabled: bool,
    /// Indented `(key, value)` facts, in print order.
    pub facts: Vec<(String, String)>,
    /// The CloudWatch alarms that fire the policy: `(name, arn)`.
    pub alarms: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct AsgScheduledAction {
    pub name: String,
    /// The cron recurrence, or the one-off time.
    pub schedule: String,
    pub start: Option<String>,
    pub end: Option<String>,
    pub time_zone: Option<String>,
    pub min_size: Option<i32>,
    pub max_size: Option<i32>,
    pub desired: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct AsgInstanceRefresh {
    pub id: String,
    pub status: String,
    pub reason: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub percent: Option<i32>,
    pub instances_to_update: Option<i32>,
}

/// One SNS topic and the event types it is notified of.
#[derive(Debug, Clone)]
pub struct AsgNotification {
    pub topic_arn: String,
    pub types: Vec<String>,
}

/// The Scaling section: four independent calls, each keeping its own result
/// so a denial of one doesn't hide the others.
#[derive(Debug, Clone)]
pub struct AsgScaling {
    pub policies: std::result::Result<Vec<AsgPolicy>, String>,
    pub scheduled: std::result::Result<Vec<AsgScheduledAction>, String>,
    pub refreshes: std::result::Result<Vec<AsgInstanceRefresh>, String>,
    pub notifications: std::result::Result<Vec<AsgNotification>, String>,
}

/// Most refreshes shown (AWS keeps the last 100; the newest are the news).
const MAX_REFRESHES: i32 = 10;

fn fmt_time(t: &aws_smithy_types::DateTime) -> String {
    let s = t.to_string();
    s.split('.').next().unwrap_or(&s).replace('T', " ")
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

impl AsgPolicy {
    pub fn from_sdk(p: &aws_sdk_autoscaling::types::ScalingPolicy) -> Self {
        let policy_type = p.policy_type().unwrap_or_default().to_string();
        let mut facts: Vec<(String, String)> = Vec::new();
        if let Some(tt) = p.target_tracking_configuration() {
            if let Some(v) = tt.target_value() {
                facts.push(("  Target value".into(), fmt_num(v)));
            }
            if let Some(m) = tt.predefined_metric_specification() {
                let mut s = m
                    .predefined_metric_type()
                    .map(|t| t.as_str().to_string())
                    .unwrap_or_default();
                if let Some(l) = m.resource_label().filter(|l| !l.is_empty()) {
                    s.push_str(&format!(" ({l})"));
                }
                facts.push(("  Metric".into(), s));
            } else if let Some(m) = tt.customized_metric_specification() {
                let name = match (m.namespace(), m.metric_name()) {
                    (Some(ns), Some(n)) => format!("{ns} / {n}"),
                    (_, Some(n)) => n.to_string(),
                    _ => "custom metric math".to_string(),
                };
                let stat = m.statistic().map(|s| format!(" ({})", s.as_str())).unwrap_or_default();
                facts.push(("  Metric".into(), format!("{name}{stat}")));
            }
            if tt.disable_scale_in() == Some(true) {
                facts.push(("  Scale-in".into(), "disabled".into()));
            }
        }
        if let Some(w) = p.estimated_instance_warmup() {
            facts.push(("  Instance warmup".into(), format!("{w}s")));
        }
        if let Some(c) = p.cooldown() {
            facts.push(("  Cooldown".into(), format!("{c}s")));
        }
        if let Some(a) = p.scaling_adjustment() {
            facts.push(("  Adjustment".into(), adjustment(a, p.adjustment_type())));
        }
        for s in p.step_adjustments() {
            let lo = s.metric_interval_lower_bound().map(fmt_num);
            let hi = s.metric_interval_upper_bound().map(fmt_num);
            let range = match (lo, hi) {
                (Some(l), Some(h)) => format!("{l} to {h}"),
                (Some(l), None) => format!("{l} and above"),
                (None, Some(h)) => format!("below {h}"),
                (None, None) => "any".to_string(),
            };
            facts.push((
                format!("  Step {range}"),
                adjustment(s.scaling_adjustment().unwrap_or(0), p.adjustment_type()),
            ));
        }
        if let Some(c) = p.predictive_scaling_configuration() {
            let mode = c
                .mode()
                .map(|m| m.as_str().to_string())
                .unwrap_or_else(|| "ForecastOnly".to_string());
            facts.push(("  Mode".into(), mode));
        }
        let alarms = p
            .alarms()
            .iter()
            .map(|a| {
                (
                    a.alarm_name().unwrap_or_default().to_string(),
                    a.alarm_arn().unwrap_or_default().to_string(),
                )
            })
            .collect();
        Self {
            name: p.policy_name().unwrap_or_default().to_string(),
            policy_type,
            // `Enabled` is absent on very old policies, which are on.
            enabled: p.enabled().unwrap_or(true),
            facts,
            alarms,
        }
    }
}

/// `+2 instances`, `-10%`, `set to 4` for a policy's adjustment.
fn adjustment(n: i32, kind: Option<&str>) -> String {
    match kind {
        Some("PercentChangeInCapacity") => format!("{n:+}%"),
        Some("ExactCapacity") => format!("set to {n}"),
        _ => format!("{n:+} instance{}", if n.abs() == 1 { "" } else { "s" }),
    }
}

impl AsgScheduledAction {
    pub fn from_sdk(a: &aws_sdk_autoscaling::types::ScheduledUpdateGroupAction) -> Self {
        let schedule = a
            .recurrence()
            .filter(|r| !r.is_empty())
            .map(|r| format!("cron {r}"))
            .or_else(|| a.time().map(fmt_time))
            .unwrap_or_else(|| "—".to_string());
        Self {
            name: a.scheduled_action_name().unwrap_or_default().to_string(),
            schedule,
            start: a.start_time().map(fmt_time),
            end: a.end_time().map(fmt_time),
            time_zone: a.time_zone().filter(|z| !z.is_empty()).map(str::to_string),
            min_size: a.min_size(),
            max_size: a.max_size(),
            desired: a.desired_capacity(),
        }
    }
}

impl AsgInstanceRefresh {
    pub fn from_sdk(r: &aws_sdk_autoscaling::types::InstanceRefresh) -> Self {
        Self {
            id: r.instance_refresh_id().unwrap_or_default().to_string(),
            status: r.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            reason: r.status_reason().filter(|s| !s.is_empty()).map(str::to_string),
            start: r.start_time().map(fmt_time),
            end: r.end_time().map(fmt_time),
            percent: r.percentage_complete(),
            instances_to_update: r.instances_to_update(),
        }
    }
}

pub async fn fetch_asg_scaling(client: AsgClient, group_name: String) -> Result<AsgScaling> {
    let (policies, scheduled, refreshes, notifications) = tokio::join!(
        fetch_policies(&client, &group_name),
        fetch_scheduled_actions(&client, &group_name),
        fetch_refreshes(&client, &group_name),
        fetch_notifications(&client, &group_name),
    );
    Ok(AsgScaling { policies, scheduled, refreshes, notifications })
}

async fn fetch_policies(
    client: &AsgClient,
    group: &str,
) -> std::result::Result<Vec<AsgPolicy>, String> {
    let mut out = Vec::new();
    let mut p = client
        .describe_policies()
        .auto_scaling_group_name(group)
        .into_paginator()
        .send();
    while let Some(page) = p.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(page.scaling_policies().iter().map(AsgPolicy::from_sdk));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

async fn fetch_scheduled_actions(
    client: &AsgClient,
    group: &str,
) -> std::result::Result<Vec<AsgScheduledAction>, String> {
    let mut out = Vec::new();
    let mut p = client
        .describe_scheduled_actions()
        .auto_scaling_group_name(group)
        .into_paginator()
        .send();
    while let Some(page) = p.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(page.scheduled_update_group_actions().iter().map(AsgScheduledAction::from_sdk));
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

async fn fetch_refreshes(
    client: &AsgClient,
    group: &str,
) -> std::result::Result<Vec<AsgInstanceRefresh>, String> {
    // One page: the API returns newest first, which is the order we want.
    let resp = client
        .describe_instance_refreshes()
        .auto_scaling_group_name(group)
        .max_records(MAX_REFRESHES)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    Ok(resp.instance_refreshes().iter().map(AsgInstanceRefresh::from_sdk).collect())
}

async fn fetch_notifications(
    client: &AsgClient,
    group: &str,
) -> std::result::Result<Vec<AsgNotification>, String> {
    let mut by_topic: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut p = client
        .describe_notification_configurations()
        .auto_scaling_group_names(group)
        .into_paginator()
        .send();
    while let Some(page) = p.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        for n in page.notification_configurations() {
            by_topic
                .entry(n.topic_arn().unwrap_or_default().to_string())
                .or_default()
                .push(n.notification_type().unwrap_or_default().to_string());
        }
    }
    Ok(by_topic
        .into_iter()
        .map(|(topic_arn, mut types)| {
            types.sort();
            AsgNotification { topic_arn, types }
        })
        .collect())
}

pub async fn fetch_scaling_activities(
    client: AsgClient,
    group_name: String,
) -> Result<Vec<ScalingActivity>> {
    let resp = client
        .describe_scaling_activities()
        .auto_scaling_group_name(&group_name)
        .max_records(50)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let activities: Vec<ScalingActivity> = resp
        .activities()
        .iter()
        .map(|a| ScalingActivity {
            start_time: a
                .start_time()
                .map(|t| {
                    let s = t.to_string();
                    s.split('.').next().unwrap_or(&s).replace('T', " ")
                })
                .unwrap_or_default(),
            start_secs: a.start_time().map(|t| t.secs()).unwrap_or(0),
            status_code: a
                .status_code()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default(),
            description: a.description().unwrap_or("").to_string(),
            cause: a.cause().unwrap_or("").to_string(),
            progress: a.progress(),
            status_message: a.status_message().map(|s| s.to_string()),
        })
        .collect();

    Ok(activities)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn termination_policies_keep_their_evaluation_order() {
        let g = AsgGroup::from_sdk(
            &aws_sdk_autoscaling::types::AutoScalingGroup::builder()
                .auto_scaling_group_name("web")
                .termination_policies("OldestLaunchTemplate")
                .termination_policies("ClosestToNextInstanceHour")
                .new_instances_protected_from_scale_in(true)
                .build(),
        );
        assert_eq!(g.termination_policies, ["OldestLaunchTemplate", "ClosestToNextInstanceHour"]);
        assert!(g.scale_in_protection);
    }
}
