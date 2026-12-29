use crate::aws::client::AwsClients;
use crate::aws::resource::sg_refs;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::services::cloudwatch::fmt_epoch_secs;
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_ecs::types::{
    ClusterField, DesiredStatus, ServiceField, TaskDefinitionField, TaskField,
};
use aws_sdk_ecs::Client as EcsClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

pub struct EcsService {
    client: EcsClient,
}

impl EcsService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.ecs_client(),
        }
    }
}

#[async_trait]
impl AwsService for EcsService {
    fn service_type(&self) -> ServiceType {
        ServiceType::ECS
    }

    fn name(&self) -> &str {
        "ECS"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::ECS).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;

        // Phase 1: List and describe clusters
        let mut cluster_arns: Vec<String> = Vec::new();
        let mut cluster_pager = self.client.list_clusters().into_paginator().items().send();
        while let Some(result) = cluster_pager.next().await {
            match result {
                Ok(arn) => cluster_arns.push(arn),
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list ECS clusters: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }

        let mut cluster_resources: Vec<Box<dyn Resource>> = Vec::new();
        for batch in cluster_arns.chunks(100) {
            match self
                .client
                .describe_clusters()
                .set_clusters(Some(batch.to_vec()))
                .include(ClusterField::Tags)
                .include(ClusterField::Settings)
                .include(ClusterField::Statistics)
                .send()
                .await
            {
                Ok(resp) => {
                    for cluster in resp.clusters() {
                        cluster_resources.push(Box::new(EcsCluster::from_sdk(cluster)));
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to describe ECS clusters: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }

        let cluster_count = cluster_resources.len();
        total += cluster_count;

        if !cluster_resources.is_empty() {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: cluster_resources,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some(format!(
                        "Loaded {} clusters. Loading services...",
                        cluster_count
                    )),
                },
            });
        }

        // Phase 2: Load services for each cluster
        let mut all_service_resources: Vec<Box<dyn Resource>> = Vec::new();
        for cluster_arn in &cluster_arns {
            let mut svc_arns: Vec<String> = Vec::new();
            let mut svc_pager = self
                .client
                .list_services()
                .cluster(cluster_arn)
                .into_paginator()
                .items()
                .send();
            while let Some(result) = svc_pager.next().await {
                match result {
                    Ok(arn) => svc_arns.push(arn),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "services in {}: {}",
                                cluster_arn.rsplit('/').next().unwrap_or(cluster_arn),
                                crate::error::sdk_error_message(&e)
                            ),
                        });
                        break;
                    }
                }
            }

            // describe_services accepts up to 10 at a time
            for batch in svc_arns.chunks(10) {
                if let Ok(resp) = self
                    .client
                    .describe_services()
                    .cluster(cluster_arn)
                    .set_services(Some(batch.to_vec()))
                    .include(ServiceField::Tags)
                    .send()
                    .await
                {
                    for svc in resp.services() {
                        all_service_resources.push(Box::new(EcsServiceInfo::from_sdk(svc)));
                    }
                }
            }
        }

        let svc_count = all_service_resources.len();
        total += svc_count;

        if !all_service_resources.is_empty() {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: all_service_resources,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some(format!(
                        "Loaded {} services. Loading task definitions...",
                        svc_count
                    )),
                },
            });
        }

        // Phase 3: List active task definition ARNs (parse family/revision from ARN — full
        // container detail is fetched lazily on detail-pane open via describe_task_definition).
        let mut taskdef_resources: Vec<Box<dyn Resource>> = Vec::new();
        let mut taskdef_pager = self
            .client
            .list_task_definitions()
            .status(aws_sdk_ecs::types::TaskDefinitionStatus::Active)
            .into_paginator()
            .items()
            .send();
        while let Some(result) = taskdef_pager.next().await {
            match result {
                Ok(arn) => taskdef_resources.push(Box::new(EcsTaskDefinition::from_arn(&arn))),
                Err(_) => break,
            }
        }

        let taskdef_count = taskdef_resources.len();
        total += taskdef_count;

        if !taskdef_resources.is_empty() {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: taskdef_resources,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some(format!(
                        "Loaded {} task definitions. Loading tasks...",
                        taskdef_count
                    )),
                },
            });
        }

        // Phase 4: Load tasks per cluster. We fetch RUNNING tasks plus a capped
        // window of recently-STOPPED tasks (ECS retains stopped tasks ~1h) so a
        // failed / cycled-out task stays visible long enough to inspect its stop
        // reason and container exit codes, instead of vanishing the moment it
        // dies. Stopped tasks are sorted most-recent-first and capped per
        // cluster so a crash-looping service can't flood the list.
        const MAX_STOPPED_TASKS_PER_CLUSTER: usize = 100;
        let mut task_resources: Vec<Box<dyn Resource>> = Vec::new();
        for cluster_arn in &cluster_arns {
            // Running tasks (default desiredStatus=RUNNING).
            let mut running_arns: Vec<String> = Vec::new();
            let mut running_pager = self
                .client
                .list_tasks()
                .cluster(cluster_arn)
                .into_paginator()
                .items()
                .send();
            while let Some(result) = running_pager.next().await {
                match result {
                    Ok(arn) => running_arns.push(arn),
                    Err(_) => break,
                }
            }

            for batch in running_arns.chunks(100) {
                if let Ok(resp) = self
                    .client
                    .describe_tasks()
                    .cluster(cluster_arn)
                    .set_tasks(Some(batch.to_vec()))
                    .include(TaskField::Tags)
                    .send()
                    .await
                {
                    for task in resp.tasks() {
                        task_resources.push(Box::new(EcsTask::from_sdk(task)));
                    }
                }
            }

            // Recently-stopped tasks, capped.
            let mut stopped_arns: Vec<String> = Vec::new();
            let mut stopped_pager = self
                .client
                .list_tasks()
                .cluster(cluster_arn)
                .desired_status(DesiredStatus::Stopped)
                .into_paginator()
                .items()
                .send();
            while let Some(result) = stopped_pager.next().await {
                match result {
                    Ok(arn) => {
                        stopped_arns.push(arn);
                        if stopped_arns.len() >= MAX_STOPPED_TASKS_PER_CLUSTER {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }

            let mut stopped: Vec<(i64, EcsTask)> = Vec::new();
            for batch in stopped_arns.chunks(100) {
                if let Ok(resp) = self
                    .client
                    .describe_tasks()
                    .cluster(cluster_arn)
                    .set_tasks(Some(batch.to_vec()))
                    .include(TaskField::Tags)
                    .send()
                    .await
                {
                    for task in resp.tasks() {
                        let epoch = task.stopped_at().map(|d| d.secs()).unwrap_or(0);
                        stopped.push((epoch, EcsTask::from_sdk(task)));
                    }
                }
            }
            // Most-recently-stopped first.
            stopped.sort_by_key(|x| std::cmp::Reverse(x.0));
            for (_, task) in stopped {
                task_resources.push(Box::new(task));
            }
        }

        total += task_resources.len();

        if !task_resources.is_empty() {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: task_resources,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading daemons...".to_string()),
                },
            });
        }

        // Phase 5: daemons, per cluster. A cluster with none answers an empty
        // list, so a failure here is unusual and warns.
        let mut daemon_resources: Vec<Box<dyn Resource>> = Vec::new();
        let mut tag_failures = 0usize;
        // A denied `ecs:ListDaemons` fails the same way for every cluster.
        let mut failures: Vec<(String, String)> = Vec::new();
        for cluster_arn in &cluster_arns {
            match fetch_cluster_daemons(&self.client, cluster_arn).await {
                Ok(list) => {
                    tag_failures += list.tag_failures;
                    if let Some(gap) = list.gap() {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("daemons in {}: {}", short_arn(cluster_arn), gap),
                        });
                    }
                    for d in list.daemons {
                        daemon_resources.push(Box::new(d));
                    }
                }
                Err(e) => failures.push((short_arn(cluster_arn).to_string(), e)),
            }
        }
        for warning in daemon_failure_warnings(&failures) {
            let _ = event_tx.send(Event::ResourceLoadWarning { service: service_type, warning });
        }
        if tag_failures > 0 {
            let _ = event_tx.send(Event::ResourceLoadWarning {
                service: service_type,
                warning: format!("tags of {tag_failures} daemon(s) unavailable (ecs:ListTagsForResource)"),
            });
        }

        total += daemon_resources.len();

        if !daemon_resources.is_empty() {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: daemon_resources,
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

    async fn get_resource_details(&self, id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::ResourceNotFound(id.to_string()))
    }
}

/// Format an optional SDK DateTime (epoch seconds) into a readable string.
fn fmt_opt_secs(secs: Option<i64>) -> String {
    secs.map(fmt_epoch_secs).unwrap_or_default()
}

/// Short name from an ARN or family:revision string (last path segment).
fn short_arn(arn: &str) -> String {
    arn.rsplit('/').next().unwrap_or(arn).to_string()
}

// ── ECS Cluster ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EcsCluster {
    pub cluster_arn: String,
    pub cluster_name: String,
    pub status: String,
    pub running_tasks: i32,
    pub pending_tasks: i32,
    pub active_services: i32,
    pub container_instances: i32,
    pub container_insights: Option<String>,
    pub capacity_providers: Vec<String>,
    pub default_strategy: Vec<String>,
    pub settings: Vec<(String, String)>,
    pub statistics: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl EcsCluster {
    pub fn from_sdk(cluster: &aws_sdk_ecs::types::Cluster) -> Self {
        let mut tags = HashMap::new();
        for tag in cluster.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        let mut settings = Vec::new();
        let mut container_insights = None;
        for s in cluster.settings() {
            if let (Some(name), Some(value)) = (s.name(), s.value()) {
                let name = name.as_str().to_string();
                if name == "containerInsights" {
                    container_insights = Some(value.to_string());
                }
                settings.push((name, value.to_string()));
            }
        }

        let statistics = cluster
            .statistics()
            .iter()
            .filter_map(|kv| match (kv.name(), kv.value()) {
                (Some(n), Some(v)) => Some((n.to_string(), v.to_string())),
                _ => None,
            })
            .collect();

        let default_strategy = cluster
            .default_capacity_provider_strategy()
            .iter()
            .map(|item| {
                format!(
                    "{} (base={}, weight={})",
                    item.capacity_provider(),
                    item.base(),
                    item.weight()
                )
            })
            .collect();

        Self {
            cluster_arn: cluster.cluster_arn().unwrap_or_default().to_string(),
            cluster_name: cluster.cluster_name().unwrap_or_default().to_string(),
            status: cluster.status().unwrap_or_default().to_string(),
            running_tasks: cluster.running_tasks_count(),
            pending_tasks: cluster.pending_tasks_count(),
            active_services: cluster.active_services_count(),
            container_instances: cluster.registered_container_instances_count(),
            container_insights,
            capacity_providers: cluster
                .capacity_providers()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            default_strategy,
            settings,
            statistics,
            tags,
        }
    }
}

crate::sections! {
    pub enum EcsClusterDetailSection,
    pub static ECS_CLUSTER_SECTIONS = [
        Overview "Overview",
        Settings "Settings",
        Tags "Tags",
        CapacityProviders "Capacity Providers" => crate::app::App::trigger_ecs_capacity_providers_load,
        Instances "Container Instances" => crate::app::App::trigger_ecs_container_instances_load,
    ]
}

impl Resource for EcsCluster {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ECS_CLUSTER_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ecs describe-clusters --clusters {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.cluster_arn
    }

    fn name(&self) -> &str {
        &self.cluster_name
    }

    fn resource_type(&self) -> &str {
        "ECS Cluster"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "INACTIVE" => ResourceState::Unavailable,
            "PROVISIONING" => ResourceState::Creating,
            "DEPROVISIONING" => ResourceState::Deleting,
            _ => ResourceState::Unknown(self.status.clone()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.cluster_arn.clone(),
            self.cluster_name.clone(),
            self.status.clone(),
        ];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Cluster ARN".to_string(), self.cluster_arn.clone()),
            ("Cluster Name".to_string(), self.cluster_name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Running Tasks".to_string(), self.running_tasks.to_string()),
            ("Pending Tasks".to_string(), self.pending_tasks.to_string()),
            (
                "Active Services".to_string(),
                self.active_services.to_string(),
            ),
            (
                "Container Instances".to_string(),
                self.container_instances.to_string(),
            ),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ecs/v2/clusters/{}/services?region={region}",
            self.cluster_name
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── ECS Service ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EcsDeployment {
    pub status: String,
    pub task_definition: String,
    pub desired: i32,
    pub pending: i32,
    pub running: i32,
    pub failed: i32,
    pub rollout_state: Option<String>,
    pub rollout_state_reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Epoch seconds of `updated_at` — for the timeline lens.
    pub updated_at_secs: i64,
}

/// Service Connect as the PRIMARY deployment runs it: the Cloud Map
/// namespace, and per exposed port the discovery name and the `dns:port`
/// aliases clients reach it by.
#[derive(Clone, Debug)]
pub struct EcsServiceConnect {
    pub namespace: Option<String>,
    /// (port name, discovery name, client aliases as `dns:port`).
    pub services: Vec<(String, Option<String>, Vec<String>)>,
}

#[derive(Clone, Debug)]
pub struct EcsServiceEvent {
    pub created_at: String,
    /// Epoch seconds of `created_at` — for the timeline lens.
    pub created_at_secs: i64,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct EcsServiceLb {
    pub target_group_name: String, // readable name (for display + the ELB jump)
    pub load_balancer_name: String,
    pub container_name: String,
    pub container_port: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct EcsServiceInfo {
    pub service_arn: String,
    pub service_name: String,
    #[allow(dead_code)]
    pub cluster_arn: String,
    pub cluster_name: String,
    pub status: String,
    pub desired_count: i32,
    pub running_count: i32,
    pub pending_count: i32,
    pub task_definition: String,
    pub launch_type: String,
    pub platform_version: Option<String>,
    pub scheduling_strategy: Option<String>,
    pub deployment_controller: Option<String>,
    pub created_at: String,
    pub role_arn: Option<String>,
    pub propagate_tags: Option<String>,
    pub enable_execute_command: bool,
    // Deployment configuration
    pub min_healthy_percent: Option<i32>,
    pub max_percent: Option<i32>,
    pub circuit_breaker: Option<(bool, bool)>, // (enable, rollback)
    pub deployments: Vec<EcsDeployment>,
    // Networking
    pub load_balancers: Vec<EcsServiceLb>,
    pub service_registries: Vec<String>,
    /// The PRIMARY deployment's Service Connect config (None when off).
    pub service_connect: Option<EcsServiceConnect>,
    pub awsvpc_subnets: Vec<String>,
    pub awsvpc_security_groups: Vec<String>,
    pub assign_public_ip: Option<String>,
    pub capacity_provider_strategy: Vec<String>,
    pub events: Vec<EcsServiceEvent>,
    pub tags: HashMap<String, String>,
    /// An **Express Mode** service (`resourceManagementType = ECS`): ECS
    /// owns its load balancer, scaling and networking, and
    /// `DescribeExpressGatewayService` holds that config. These get
    /// `ECS_EXPRESS_SERVICE_SECTIONS` (an extra Express section).
    pub express: bool,
}

impl EcsServiceInfo {
    pub fn from_sdk(svc: &aws_sdk_ecs::types::Service) -> Self {
        let mut tags = HashMap::new();
        for tag in svc.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        let cluster_name = short_arn(svc.cluster_arn().unwrap_or_default());
        let task_definition = short_arn(svc.task_definition().unwrap_or_default());

        let (min_healthy_percent, max_percent, circuit_breaker) = match svc.deployment_configuration()
        {
            Some(dc) => (
                dc.minimum_healthy_percent(),
                dc.maximum_percent(),
                dc.deployment_circuit_breaker()
                    .map(|cb| (cb.enable(), cb.rollback())),
            ),
            None => (None, None, None),
        };

        let service_connect = svc
            .deployments()
            .iter()
            .find(|d| d.status() == Some("PRIMARY"))
            .and_then(|d| d.service_connect_configuration())
            .filter(|c| c.enabled())
            .map(|c| EcsServiceConnect {
                namespace: c.namespace().map(short_arn),
                services: c
                    .services()
                    .iter()
                    .map(|s| {
                        let aliases = s
                            .client_aliases()
                            .iter()
                            .map(|a| format!("{}:{}", a.dns_name().unwrap_or(s.port_name()), a.port()))
                            .collect();
                        (s.port_name().to_string(), s.discovery_name().map(|d| d.to_string()), aliases)
                    })
                    .collect(),
            });

        let deployments = svc
            .deployments()
            .iter()
            .map(|d| EcsDeployment {
                status: d.status().unwrap_or_default().to_string(),
                task_definition: short_arn(d.task_definition().unwrap_or_default()),
                desired: d.desired_count(),
                pending: d.pending_count(),
                running: d.running_count(),
                failed: d.failed_tasks(),
                rollout_state: d.rollout_state().map(|s| s.as_str().to_string()),
                rollout_state_reason: d.rollout_state_reason().map(|s| s.to_string()),
                created_at: fmt_opt_secs(d.created_at().map(|dt| dt.secs())),
                updated_at: fmt_opt_secs(d.updated_at().map(|dt| dt.secs())),
                updated_at_secs: d.updated_at().map(|dt| dt.secs()).unwrap_or(0),
            })
            .collect();

        let load_balancers = svc
            .load_balancers()
            .iter()
            .map(|lb| {
                // Target group ARN = `…:targetgroup/NAME/id`; the *name* is the
                // segment after `targetgroup/` (short_arn would give the id).
                let target_group_name = lb
                    .target_group_arn()
                    .and_then(|arn| {
                        arn.split_once(":targetgroup/")
                            .and_then(|(_, rest)| rest.split('/').next())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                EcsServiceLb {
                    target_group_name,
                    load_balancer_name: lb.load_balancer_name().unwrap_or_default().to_string(),
                    container_name: lb.container_name().unwrap_or_default().to_string(),
                    container_port: lb.container_port(),
                }
            })
            .collect();

        let service_registries = svc
            .service_registries()
            .iter()
            .filter_map(|r| r.registry_arn().map(short_arn))
            .collect();

        let (awsvpc_subnets, awsvpc_security_groups, assign_public_ip) =
            match svc.network_configuration().and_then(|n| n.awsvpc_configuration()) {
                Some(c) => (
                    c.subnets().to_vec(),
                    c.security_groups().to_vec(),
                    c.assign_public_ip().map(|a| a.as_str().to_string()),
                ),
                None => (Vec::new(), Vec::new(), None),
            };

        let capacity_provider_strategy = svc
            .capacity_provider_strategy()
            .iter()
            .map(|item| {
                format!(
                    "{} (base={}, weight={})",
                    item.capacity_provider(),
                    item.base(),
                    item.weight()
                )
            })
            .collect();

        let events = svc
            .events()
            .iter()
            .take(50)
            .map(|e| EcsServiceEvent {
                created_at: fmt_opt_secs(e.created_at().map(|dt| dt.secs())),
                created_at_secs: e.created_at().map(|dt| dt.secs()).unwrap_or(0),
                message: e.message().unwrap_or_default().to_string(),
            })
            .collect();

        Self {
            service_arn: svc.service_arn().unwrap_or_default().to_string(),
            service_name: svc.service_name().unwrap_or_default().to_string(),
            cluster_arn: svc.cluster_arn().unwrap_or_default().to_string(),
            cluster_name,
            status: svc.status().unwrap_or_default().to_string(),
            desired_count: svc.desired_count(),
            running_count: svc.running_count(),
            pending_count: svc.pending_count(),
            task_definition,
            launch_type: svc
                .launch_type()
                .map(|lt| lt.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            platform_version: svc.platform_version().map(|s| s.to_string()),
            scheduling_strategy: svc.scheduling_strategy().map(|s| s.as_str().to_string()),
            deployment_controller: svc
                .deployment_controller()
                .map(|c| c.r#type().as_str().to_string()),
            created_at: fmt_opt_secs(svc.created_at().map(|dt| dt.secs())),
            role_arn: svc.role_arn().map(|s| s.to_string()),
            propagate_tags: svc.propagate_tags().map(|p| p.as_str().to_string()),
            enable_execute_command: svc.enable_execute_command(),
            min_healthy_percent,
            max_percent,
            circuit_breaker,
            deployments,
            load_balancers,
            service_registries,
            service_connect,
            awsvpc_subnets,
            awsvpc_security_groups,
            assign_public_ip,
            capacity_provider_strategy,
            events,
            tags,
            express: svc.resource_management_type()
                == Some(&aws_sdk_ecs::types::ResourceManagementType::Ecs),
        }
    }
}

crate::sections! {
    pub enum EcsServiceDetailSection,
    pub static ECS_SERVICE_SECTIONS = [
        Overview "Overview",
        Deployments "Deployments",
        Tasks "Tasks" => crate::app::App::trigger_ecs_service_tasks_load,
        Networking "Networking",
        Events "Events",
        Tags "Tags",
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
        History "Deploy History" => crate::app::App::trigger_ecs_service_history_load,
    ]
}

// An Express Mode service's table: the standard one, then `Express`. The
// first eight entries must match `ECS_SERVICE_SECTIONS` (a test holds
// that), because the renderer reads indices 0–7 through
// `EcsServiceDetailSection` and only index 8 as Express. The Overview
// shares the Express hook so it can show the service's endpoint.
crate::sections! {
    pub enum EcsExpressServiceDetailSection,
    pub static ECS_EXPRESS_SERVICE_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_ecs_express_load,
        Deployments "Deployments",
        Tasks "Tasks" => crate::app::App::trigger_ecs_service_tasks_load,
        Networking "Networking",
        Events "Events",
        Tags "Tags",
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
        History "Deploy History" => crate::app::App::trigger_ecs_service_history_load,
        Express "Express" => crate::app::App::trigger_ecs_express_load,
    ]
}

impl EcsServiceInfo {
    /// Switched off on purpose: nothing desired, nothing running. It has
    /// "reached desired count", so without its own state it reads as a
    /// healthy green service in the list.
    fn scaled_to_zero(&self) -> bool {
        self.desired_count == 0 && self.running_count == 0
    }
}

impl Resource for EcsServiceInfo {
    /// `2/3 running`, plus pending tasks while a rollout or a crash loop has
    /// some. The id is the service ARN, which the name already says.
    fn list_summary(&self) -> Option<String> {
        let mut s = format!("{}/{} running", self.running_count, self.desired_count);
        if self.pending_count > 0 {
            s.push_str(&format!(" · {} pending", self.pending_count));
        }
        Some(s)
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        for x in &self.awsvpc_subnets { r("Subnet", x); }
        r("Cluster", &self.cluster_arn);
        r("Cluster", &self.cluster_name);
        r("Task Definition", &self.task_definition);
        if let Some(x) = &self.role_arn { r("Role", x); }
        for lb in &self.load_balancers {
            r("Target Group", &lb.target_group_name);
            r("Load Balancer", &lb.load_balancer_name);
        }
        for x in &self.service_registries { r("Service Registry", x); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.awsvpc_security_groups.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        if self.express {
            Some(&ECS_EXPRESS_SERVICE_SECTIONS)
        } else {
            Some(&ECS_SERVICE_SECTIONS)
        }
    }
    fn cli_command(&self) -> Option<String> {
        if self.express {
            return Some(format!(
                "aws ecs describe-express-gateway-service --service-arn {}",
                crate::aws::resource::shell_quote(&self.service_arn)
            ));
        }
        Some(format!(
            "aws ecs describe-services --cluster {} --services {}",
            crate::aws::resource::shell_quote(&self.cluster_name),
            crate::aws::resource::shell_quote(&self.service_name)
        ))
    }

    fn cli_actions(&self) -> Vec<crate::aws::cli_actions::CliAction> {
        use crate::aws::cli_actions::{CliAction, CliTier};
        use crate::aws::resource::shell_quote;
        let cluster = shell_quote(&self.cluster_name);
        let service = shell_quote(&self.service_name);
        vec![
            CliAction::new(
                CliTier::Inspect,
                "list-tasks",
                format!("aws ecs list-tasks --cluster {} --service-name {}", cluster, service),
            ),
            CliAction::new(
                CliTier::Change,
                "force new deployment",
                format!(
                    "aws ecs update-service --cluster {} --service {} --force-new-deployment",
                    cluster, service
                ),
            )
            .with_note("replaces every task with the same task definition"),
            // Prefilled with the current count: a blind paste is a no-op, the
            // number is there to edit.
            CliAction::new(
                CliTier::Change,
                "scale (desired count)",
                format!(
                    "aws ecs update-service --cluster {} --service {} --desired-count {}",
                    cluster, service, self.desired_count
                ),
            )
            .with_note(format!("prefilled with the current desired count ({}) — edit before running", self.desired_count)),
        ]
    }

    fn id(&self) -> &str {
        &self.service_arn
    }

    fn name(&self) -> &str {
        &self.service_name
    }

    fn resource_type(&self) -> &str {
        "ECS Service"
    }

    fn state(&self) -> ResourceState {
        // Surface deployment rollout health at a glance: a failed rollout reads
        // red and an in-progress one yellow, so a bad deploy is obvious in the
        // list without opening the service. Falls back to service status.
        if let Some(primary) = self.deployments.iter().find(|d| d.status == "PRIMARY") {
            match primary.rollout_state.as_deref() {
                Some("FAILED") => return ResourceState::Unavailable,
                Some("IN_PROGRESS") => return ResourceState::Pending,
                _ => {}
            }
            // No explicit rollout state (non-ECS deployment controller) but more
            // than one active deployment means the old one is still draining.
            if self.deployments.len() > 1 {
                return ResourceState::Pending;
            }
        }
        match self.status.as_str() {
            "ACTIVE" if self.scaled_to_zero() => ResourceState::Idle,
            "ACTIVE" => ResourceState::Available,
            "INACTIVE" => ResourceState::Unavailable,
            _ => ResourceState::Unknown(self.status.clone()),
        }
    }

    fn state_label(&self) -> String {
        // Mirrors state(): rollout health first, then the service status.
        if let Some(primary) = self.deployments.iter().find(|d| d.status == "PRIMARY") {
            match primary.rollout_state.as_deref() {
                Some("FAILED") => return "rollout failed".to_string(),
                Some("IN_PROGRESS") => return "rollout in progress".to_string(),
                _ => {}
            }
            if self.deployments.len() > 1 {
                return "draining".to_string();
            }
        }
        if self.state() == ResourceState::Idle {
            return "scaled to 0".to_string();
        }
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.service_arn.clone(),
            self.service_name.clone(),
            self.cluster_name.clone(),
            self.status.clone(),
            self.task_definition.clone(),
            self.launch_type.clone(),
        ];
        if self.express {
            parts.push("express".to_string());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Service ARN".to_string(), self.service_arn.clone()),
            ("Service Name".to_string(), self.service_name.clone()),
            ("Cluster".to_string(), self.cluster_name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Desired Count".to_string(), self.desired_count.to_string()),
            ("Running Count".to_string(), self.running_count.to_string()),
            ("Pending Count".to_string(), self.pending_count.to_string()),
            ("Task Definition".to_string(), self.task_definition.clone()),
            ("Launch Type".to_string(), self.launch_type.clone()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ecs/v2/clusters/{}/services/{}/health?region={region}",
            self.cluster_name, self.service_name
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── ECS Task Definition ───────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EcsTaskDefinition {
    pub arn: String,
    pub family: String,
    pub revision: i32,
    pub status: String,
    pub tags: HashMap<String, String>,
}

impl EcsTaskDefinition {
    /// Parse family and revision from the ARN to avoid per-definition describe API calls
    /// during the list phase. Full container detail is fetched lazily on detail-pane open.
    /// ARN format: arn:aws:ecs:region:account:task-definition/family:revision
    pub fn from_arn(arn: &str) -> Self {
        let last_part = arn.rsplit('/').next().unwrap_or_default();
        let mut parts = last_part.splitn(2, ':');
        let family = parts.next().unwrap_or(last_part).to_string();
        let revision = parts
            .next()
            .and_then(|r| r.parse::<i32>().ok())
            .unwrap_or(0);

        Self {
            arn: arn.to_string(),
            family,
            revision,
            status: "ACTIVE".to_string(),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum EcsTaskDefDetailSection,
    pub static ECS_TASKDEF_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_ecs_taskdef_details_load,
        Containers "Containers" => crate::app::App::trigger_ecs_taskdef_details_load,
        Volumes "Volumes" => crate::app::App::trigger_ecs_taskdef_details_load,
        Tags "Tags" => crate::app::App::trigger_ecs_taskdef_details_load,
    ]
}

impl Resource for EcsTaskDefinition {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ECS_TASKDEF_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ecs describe-task-definition --task-definition {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.arn
    }

    fn name(&self) -> &str {
        &self.family
    }

    fn resource_type(&self) -> &str {
        "Task Definition"
    }

    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!("{} {} {}", self.arn, self.family, self.revision)
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("ARN".to_string(), self.arn.clone()),
            ("Family".to_string(), self.family.clone()),
            ("Revision".to_string(), self.revision.to_string()),
            ("Status".to_string(), self.status.clone()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ecs/v2/task-definitions/{}/{revision}?region={region}",
            self.family,
            revision = self.revision
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── ECS Task Definition lazy detail ─────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EcsContainerDef {
    pub name: String,
    pub image: String,
    pub cpu: i32,
    pub memory: Option<i32>,
    pub memory_reservation: Option<i32>,
    pub essential: bool,
    pub port_mappings: Vec<String>,
    pub entry_point: Vec<String>,
    pub command: Vec<String>,
    pub environment: Vec<(String, String)>,
    pub secrets: Vec<(String, String)>, // (name, value_from)
    pub log_driver: Option<String>,
    pub log_options: Vec<(String, String)>,
    pub has_health_check: bool,
    pub mount_points: usize,
}

#[derive(Clone, Debug)]
pub struct EcsVolumeDef {
    pub name: String,
    pub kind: String, // host / efs / docker / configured-at-launch
}

#[derive(Clone, Debug)]
pub struct EcsTaskDefinitionDetails {
    pub task_role_arn: Option<String>,
    pub execution_role_arn: Option<String>,
    pub network_mode: Option<String>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub requires_compatibilities: Vec<String>,
    pub cpu_architecture: Option<String>,
    pub os_family: Option<String>,
    pub pid_mode: Option<String>,
    pub ipc_mode: Option<String>,
    pub registered_at: String,
    pub containers: Vec<EcsContainerDef>,
    pub volumes: Vec<EcsVolumeDef>,
    pub tags: Vec<(String, String)>,
}

/// Lazy-load full task-definition detail (containers, roles, network mode, …) keyed by ARN.
/// The AWS-managed Fargate providers: no Auto Scaling group, nothing to describe.
pub fn is_fargate_provider(name: &str) -> bool {
    name == "FARGATE" || name == "FARGATE_SPOT"
}

/// Managed scaling on an ASG capacity provider.
#[derive(Debug, Clone)]
pub struct EcsManagedScaling {
    pub status: String,
    pub target_capacity: Option<i32>,
    pub min_step: Option<i32>,
    pub max_step: Option<i32>,
    pub warmup_secs: Option<i32>,
}

/// One capacity provider from `DescribeCapacityProviders`.
#[derive(Debug, Clone)]
pub struct EcsCapacityProviderInfo {
    pub name: String,
    pub status: String,
    /// `EC2_AUTOSCALING`, `MANAGED_INSTANCES`, … (absent on older providers).
    pub kind: Option<String>,
    pub update_status: Option<String>,
    pub update_reason: Option<String>,
    pub asg_arn: Option<String>,
    pub managed_scaling: Option<EcsManagedScaling>,
    pub termination_protection: Option<String>,
    pub draining: Option<String>,
    /// ECS Managed Instances: the role ECS uses to run the instances.
    pub infrastructure_role: Option<String>,
}

/// Describe a cluster's capacity providers. The Fargate pair are skipped (the
/// pane explains them without a call); with nothing else, no call is made.
/// `DescribeCapacityProviders` takes up to 100 names per call.
pub async fn fetch_capacity_providers(
    client: EcsClient,
    names: Vec<String>,
) -> Result<Vec<EcsCapacityProviderInfo>> {
    let names: Vec<String> = names.into_iter().filter(|n| !is_fargate_provider(n)).collect();
    let mut out = Vec::new();
    for chunk in names.chunks(100) {
        let resp = client
            .describe_capacity_providers()
            .set_capacity_providers(Some(chunk.to_vec()))
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for cp in resp.capacity_providers() {
            let asg = cp.auto_scaling_group_provider();
            out.push(EcsCapacityProviderInfo {
                name: cp.name().unwrap_or_default().to_string(),
                status: cp.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                kind: cp.r#type().map(|t| t.as_str().to_string()),
                update_status: cp.update_status().map(|s| s.as_str().to_string()),
                update_reason: cp.update_status_reason().filter(|r| !r.is_empty()).map(str::to_string),
                asg_arn: asg.map(|a| a.auto_scaling_group_arn().to_string()).filter(|a| !a.is_empty()),
                managed_scaling: asg.and_then(|a| a.managed_scaling()).map(|m| EcsManagedScaling {
                    status: m.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                    target_capacity: m.target_capacity(),
                    min_step: m.minimum_scaling_step_size(),
                    max_step: m.maximum_scaling_step_size(),
                    warmup_secs: m.instance_warmup_period(),
                }),
                termination_protection: asg
                    .and_then(|a| a.managed_termination_protection())
                    .map(|t| t.as_str().to_string()),
                draining: asg.and_then(|a| a.managed_draining()).map(|d| d.as_str().to_string()),
                infrastructure_role: cp
                    .managed_instances_provider()
                    .and_then(|m| m.infrastructure_role_arn())
                    .map(str::to_string),
            });
        }
    }
    Ok(out)
}

/// Most container instances one Container Instances section loads (two
/// `DescribeContainerInstances` calls). A cluster can hold thousands.
pub const MAX_CONTAINER_INSTANCES: usize = 200;

/// One EC2 container instance from `DescribeContainerInstances`.
#[derive(Debug, Clone)]
pub struct EcsContainerInstance {
    pub arn: String,
    pub ec2_instance_id: Option<String>,
    /// `ACTIVE`, `DRAINING`, `REGISTERING`, `DEREGISTERING`, …
    pub status: String,
    pub status_reason: Option<String>,
    pub agent_connected: bool,
    pub running_tasks: i32,
    pub pending_tasks: i32,
    pub agent_version: Option<String>,
    pub docker_version: Option<String>,
    pub capacity_provider: Option<String>,
    /// `PENDING`, `STAGED`, `UPDATING`, `FAILED`, … (absent when never updated).
    pub agent_update_status: Option<String>,
    pub health: Option<String>,
    pub registered_secs: Option<i64>,
    pub cpu_registered: Option<i64>,
    pub cpu_remaining: Option<i64>,
    pub memory_registered: Option<i64>,
    pub memory_remaining: Option<i64>,
}

/// A `CPU` / `MEMORY` resource's integer value (ECS reports them as INTEGER).
fn instance_resource(list: &[aws_sdk_ecs::types::Resource], name: &str) -> Option<i64> {
    list.iter().find(|r| r.name() == Some(name)).map(|r| {
        if r.integer_value() != 0 {
            r.integer_value() as i64
        } else {
            r.long_value()
        }
    })
}

impl EcsContainerInstance {
    pub fn from_sdk(ci: &aws_sdk_ecs::types::ContainerInstance) -> Self {
        let version = ci.version_info();
        Self {
            arn: ci.container_instance_arn().unwrap_or_default().to_string(),
            ec2_instance_id: ci.ec2_instance_id().filter(|s| !s.is_empty()).map(str::to_string),
            status: ci.status().unwrap_or_default().to_string(),
            status_reason: ci.status_reason().filter(|s| !s.is_empty()).map(str::to_string),
            agent_connected: ci.agent_connected(),
            running_tasks: ci.running_tasks_count(),
            pending_tasks: ci.pending_tasks_count(),
            agent_version: version.and_then(|v| v.agent_version()).map(str::to_string),
            docker_version: version.and_then(|v| v.docker_version()).map(str::to_string),
            capacity_provider: ci.capacity_provider_name().filter(|s| !s.is_empty()).map(str::to_string),
            agent_update_status: ci.agent_update_status().map(|s| s.as_str().to_string()),
            health: ci
                .health_status()
                .and_then(|h| h.overall_status())
                .map(|s| s.as_str().to_string()),
            registered_secs: ci.registered_at().map(|d| d.secs()),
            cpu_registered: instance_resource(ci.registered_resources(), "CPU"),
            cpu_remaining: instance_resource(ci.remaining_resources(), "CPU"),
            memory_registered: instance_resource(ci.registered_resources(), "MEMORY"),
            memory_remaining: instance_resource(ci.remaining_resources(), "MEMORY"),
        }
    }

    /// The uuid-ish tail of the container instance ARN.
    pub fn short_id(&self) -> String {
        short_arn(&self.arn)
    }
}

/// A cluster's container instances (first [`MAX_CONTAINER_INSTANCES`]) and
/// whether the cluster has more than that.
#[derive(Debug, Clone)]
pub struct EcsContainerInstances {
    pub items: Vec<EcsContainerInstance>,
    pub truncated: bool,
}

/// `ListContainerInstances` then `DescribeContainerInstances` in batches of
/// up to 100. Instances whose agent is down or that are draining sort first,
/// since those are what you open the section to find.
pub async fn fetch_container_instances(
    client: EcsClient,
    cluster_arn: String,
) -> Result<EcsContainerInstances> {
    let mut arns: Vec<String> = Vec::new();
    let mut token: Option<String> = None;
    let mut truncated = false;
    loop {
        let resp = client
            .list_container_instances()
            .cluster(&cluster_arn)
            .max_results(100)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        arns.extend(resp.container_instance_arns().iter().cloned());
        let next = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if arns.len() >= MAX_CONTAINER_INSTANCES {
            truncated = arns.len() > MAX_CONTAINER_INSTANCES || next.is_some();
            arns.truncate(MAX_CONTAINER_INSTANCES);
            break;
        }
        match next {
            Some(t) => token = Some(t),
            None => break,
        }
    }
    let mut items = Vec::new();
    for chunk in arns.chunks(100) {
        let resp = client
            .describe_container_instances()
            .cluster(&cluster_arn)
            .set_container_instances(Some(chunk.to_vec()))
            .include(aws_sdk_ecs::types::ContainerInstanceField::ContainerInstanceHealth)
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        items.extend(resp.container_instances().iter().map(EcsContainerInstance::from_sdk));
    }
    sort_container_instances(&mut items);
    Ok(EcsContainerInstances { items, truncated })
}

/// Trouble first (agent down, then draining), then by EC2 id.
fn sort_container_instances(items: &mut [EcsContainerInstance]) {
    items.sort_by(|a, b| {
        let rank = |i: &EcsContainerInstance| (i.agent_connected, i.status != "DRAINING");
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.ec2_instance_id.cmp(&b.ec2_instance_id))
            .then_with(|| a.arn.cmp(&b.arn))
    });
}

/// Most deployments one Deploy History section shows (one describe call).
pub const MAX_SERVICE_DEPLOYMENTS: usize = 20;

/// One entry of a service's deployment history.
#[derive(Debug, Clone)]
pub struct EcsServiceDeployment {
    pub arn: String,
    /// `SUCCESSFUL`, `IN_PROGRESS`, `ROLLBACK_SUCCESSFUL`, `STOPPED`, …
    pub status: String,
    pub status_reason: Option<String>,
    pub lifecycle_stage: Option<String>,
    pub created_secs: Option<i64>,
    pub finished_secs: Option<i64>,
    pub target_revision_arn: Option<String>,
    /// The task definition of the target revision (from `DescribeServiceRevisions`;
    /// absent when that best-effort call failed).
    pub target_task_definition: Option<String>,
    pub source_revision_count: usize,
    pub requested: i32,
    pub running: i32,
    pub pending: i32,
    /// `reason` and the revision rolled back to.
    pub rollback: Option<(Option<String>, Option<String>)>,
    pub circuit_breaker: Option<String>,
    pub triggered_alarms: Vec<String>,
}

impl EcsServiceDeployment {
    pub fn from_sdk(d: &aws_sdk_ecs::types::ServiceDeployment) -> Self {
        let target = d.target_service_revision();
        Self {
            arn: d.service_deployment_arn().unwrap_or_default().to_string(),
            status: d.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            status_reason: d.status_reason().filter(|s| !s.is_empty()).map(str::to_string),
            lifecycle_stage: d.lifecycle_stage().map(|s| s.as_str().to_string()),
            created_secs: d.created_at().map(|t| t.secs()),
            finished_secs: d.finished_at().or(d.stopped_at()).map(|t| t.secs()),
            target_revision_arn: target.and_then(|t| t.arn()).map(str::to_string),
            target_task_definition: None,
            source_revision_count: d.source_service_revisions().len(),
            requested: target.map(|t| t.requested_task_count()).unwrap_or(0),
            running: target.map(|t| t.running_task_count()).unwrap_or(0),
            pending: target.map(|t| t.pending_task_count()).unwrap_or(0),
            rollback: d.rollback().map(|r| {
                (
                    r.reason().filter(|s| !s.is_empty()).map(str::to_string),
                    r.service_revision_arn().map(str::to_string),
                )
            }),
            circuit_breaker: d.deployment_circuit_breaker().map(|c| {
                format!(
                    "{} · {}/{} failed tasks",
                    c.status().map(|s| s.as_str()).unwrap_or("—"),
                    c.failure_count(),
                    c.threshold()
                )
            }),
            triggered_alarms: d
                .alarms()
                .map(|a| a.triggered_alarm_names().to_vec())
                .unwrap_or_default(),
        }
    }
}

/// A service's newest [`MAX_SERVICE_DEPLOYMENTS`] deployments, newest first:
/// `ListServiceDeployments` (already ordered newest first), then
/// `DescribeServiceDeployments` for the detail, then a best-effort
/// `DescribeServiceRevisions` to name each target's task definition (a failure
/// there just leaves the revision ARN).
pub async fn fetch_service_deployments(
    client: EcsClient,
    cluster_arn: String,
    service_arn: String,
) -> Result<Vec<EcsServiceDeployment>> {
    let list = client
        .list_service_deployments()
        .cluster(&cluster_arn)
        .service(&service_arn)
        .max_results(MAX_SERVICE_DEPLOYMENTS as i32)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let arns: Vec<String> = list
        .service_deployments()
        .iter()
        .filter_map(|d| d.service_deployment_arn().map(str::to_string))
        .take(MAX_SERVICE_DEPLOYMENTS)
        .collect();
    if arns.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .describe_service_deployments()
        .set_service_deployment_arns(Some(arns.clone()))
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let mut out: Vec<EcsServiceDeployment> =
        resp.service_deployments().iter().map(EcsServiceDeployment::from_sdk).collect();
    // DescribeServiceDeployments promises no order; keep the list's.
    out.sort_by_key(|d| arns.iter().position(|a| *a == d.arn).unwrap_or(usize::MAX));

    let mut revs: Vec<String> = out.iter().filter_map(|d| d.target_revision_arn.clone()).collect();
    revs.sort();
    revs.dedup();
    if !revs.is_empty() {
        if let Ok(r) = client
            .describe_service_revisions()
            .set_service_revision_arns(Some(revs))
            .send()
            .await
        {
            let td: HashMap<&str, &str> = r
                .service_revisions()
                .iter()
                .filter_map(|v| Some((v.service_revision_arn()?, v.task_definition()?)))
                .collect();
            for d in &mut out {
                d.target_task_definition = d
                    .target_revision_arn
                    .as_deref()
                    .and_then(|a| td.get(a))
                    .map(|s| s.to_string());
            }
        }
    }
    Ok(out)
}

// ── Express Mode (DescribeExpressGatewayService) ────────────────────────────

/// One active configuration (service revision) of an Express service.
/// There are two while a deployment replaces one with the next.
#[derive(Debug, Clone, Default)]
pub struct EcsExpressConfig {
    pub revision_arn: Option<String>,
    pub task_definition_arn: Option<String>,
    pub execution_role_arn: Option<String>,
    pub task_role_arn: Option<String>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub cpu_architecture: Option<String>,
    pub image: Option<String>,
    pub container_port: Option<i32>,
    pub log_group: Option<String>,
    pub health_check_path: Option<String>,
    /// `(access type, endpoint)`: `PUBLIC` / `PRIVATE` and the URL.
    pub ingress: Vec<(String, String)>,
    pub subnets: Vec<String>,
    pub security_groups: Vec<String>,
    /// `(min, max, metric, target value)`.
    pub scaling: Option<(Option<i32>, Option<i32>, Option<String>, Option<i32>)>,
    pub environment: Vec<(String, String)>,
    /// `(name, value_from)`: a Secrets Manager / Parameter Store reference,
    /// never a value.
    pub secrets: Vec<(String, String)>,
    pub created_secs: Option<i64>,
}

/// An Express service's ECS-managed side, for the Express section.
#[derive(Debug, Clone, Default)]
pub struct EcsExpressService {
    pub status: Option<String>,
    pub status_reason: Option<String>,
    pub infrastructure_role_arn: Option<String>,
    pub current_deployment: Option<String>,
    pub configs: Vec<EcsExpressConfig>,
    pub created_secs: Option<i64>,
    pub updated_secs: Option<i64>,
}

impl EcsExpressService {
    pub fn from_sdk(s: &aws_sdk_ecs::types::EcsExpressGatewayService) -> Self {
        let configs = s
            .active_configurations()
            .iter()
            .map(|c| {
                let container = c.primary_container();
                EcsExpressConfig {
                    revision_arn: c.service_revision_arn().map(str::to_string),
                    task_definition_arn: c.task_definition_arn().map(str::to_string),
                    execution_role_arn: c.execution_role_arn().map(str::to_string),
                    task_role_arn: c.task_role_arn().map(str::to_string),
                    cpu: c.cpu().map(str::to_string),
                    memory: c.memory().map(str::to_string),
                    cpu_architecture: c.cpu_architecture().map(|a| a.as_str().to_string()),
                    image: container.map(|p| p.image().to_string()),
                    container_port: container.and_then(|p| p.container_port()),
                    log_group: container
                        .and_then(|p| p.aws_logs_configuration())
                        .map(|l| l.log_group().to_string()),
                    health_check_path: c.health_check_path().map(str::to_string),
                    ingress: c
                        .ingress_paths()
                        .iter()
                        .map(|i| (i.access_type().as_str().to_string(), i.endpoint().to_string()))
                        .collect(),
                    subnets: c
                        .network_configuration()
                        .map(|n| n.subnets().to_vec())
                        .unwrap_or_default(),
                    security_groups: c
                        .network_configuration()
                        .map(|n| n.security_groups().to_vec())
                        .unwrap_or_default(),
                    scaling: c.scaling_target().map(|t| {
                        (
                            t.min_task_count(),
                            t.max_task_count(),
                            t.auto_scaling_metric().map(|m| m.as_str().to_string()),
                            t.auto_scaling_target_value(),
                        )
                    }),
                    environment: container
                        .map(|p| {
                            p.environment()
                                .iter()
                                .map(|kv| {
                                    (
                                        kv.name().unwrap_or_default().to_string(),
                                        kv.value().unwrap_or_default().to_string(),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    secrets: container
                        .map(|p| {
                            p.secrets()
                                .iter()
                                .map(|s| (s.name().to_string(), s.value_from().to_string()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    created_secs: c.created_at().map(|d| d.secs()),
                }
            })
            .collect();
        Self {
            status: s
                .status()
                .and_then(|st| st.status_code())
                .map(|c| c.as_str().to_string()),
            status_reason: s
                .status()
                .and_then(|st| st.status_reason())
                .filter(|r| !r.is_empty())
                .map(str::to_string),
            infrastructure_role_arn: s.infrastructure_role_arn().map(str::to_string),
            current_deployment: s.current_deployment().map(str::to_string),
            configs,
            created_secs: s.created_at().map(|d| d.secs()),
            updated_secs: s.updated_at().map(|d| d.secs()),
        }
    }

    /// The configuration serving the current deployment: the newest one.
    pub fn current(&self) -> Option<&EcsExpressConfig> {
        self.configs.iter().max_by_key(|c| c.created_secs.unwrap_or(0))
    }
}

/// `DescribeExpressGatewayService` for an Express service's ARN.
pub async fn fetch_express_service(client: EcsClient, service_arn: String) -> Result<EcsExpressService> {
    let resp = client
        .describe_express_gateway_service()
        .service_arn(&service_arn)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    Ok(resp.service().map(EcsExpressService::from_sdk).unwrap_or_default())
}

// ── ECS Daemons ───────────────────────────────────────────────────────────────

/// One capacity provider's coverage under a daemon revision.
#[derive(Debug, Clone)]
pub struct EcsDaemonProvider {
    pub arn: String,
    pub running: i32,
    pub without: i32,
}

/// One of a daemon's current revisions (two while a deployment replaces
/// one), with its per-capacity-provider coverage.
#[derive(Debug, Clone)]
pub struct EcsDaemonCurrentRevision {
    pub arn: String,
    pub running: i32,
    pub without: i32,
    pub providers: Vec<EcsDaemonProvider>,
}

/// A daemon (`DescribeDaemon`): one task on every instance of its
/// capacity providers. Listed per cluster on the Daemons tab.
#[derive(Debug, Clone)]
pub struct EcsDaemon {
    pub arn: String,
    pub name: String,
    pub cluster_arn: String,
    pub cluster_name: String,
    pub status: String,
    pub revisions: Vec<EcsDaemonCurrentRevision>,
    pub deployment_arn: Option<String>,
    pub created_secs: Option<i64>,
    pub updated_secs: Option<i64>,
    pub tags: HashMap<String, String>,
}

impl EcsDaemon {
    pub fn from_sdk(d: &aws_sdk_ecs::types::DaemonDetail) -> Self {
        let arn = d.daemon_arn().unwrap_or_default().to_string();
        let cluster_arn = d.cluster_arn().unwrap_or_default().to_string();
        Self {
            name: short_arn(&arn),
            cluster_name: short_arn(&cluster_arn),
            arn,
            cluster_arn,
            status: d.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            revisions: d
                .current_revisions()
                .iter()
                .map(|r| EcsDaemonCurrentRevision {
                    arn: r.arn().unwrap_or_default().to_string(),
                    running: r.total_running_count(),
                    without: r.total_without_daemon_count(),
                    providers: r
                        .capacity_providers()
                        .iter()
                        .map(|p| EcsDaemonProvider {
                            arn: p.arn().unwrap_or_default().to_string(),
                            running: p.running_count(),
                            without: p.without_daemon_count(),
                        })
                        .collect(),
                })
                .collect(),
            deployment_arn: d.deployment_arn().map(str::to_string),
            created_secs: d.created_at().map(|t| t.secs()),
            updated_secs: d.updated_at().map(|t| t.secs()),
            tags: HashMap::new(),
        }
    }

    /// `(provider ARN, running, without)`, summed over the current revisions:
    /// mid-deployment both the old and the new one name the same provider.
    pub fn provider_coverage(&self) -> Vec<(&str, i32, i32)> {
        let mut out: Vec<(&str, i32, i32)> = Vec::new();
        for p in self.revisions.iter().flat_map(|r| &r.providers) {
            match out.iter_mut().find(|(arn, ..)| *arn == p.arn) {
                Some((_, running, without)) => {
                    *running += p.running;
                    *without += p.without;
                }
                None => out.push((&p.arn, p.running, p.without)),
            }
        }
        out
    }

    /// Instances running the daemon, across every current revision.
    pub fn running(&self) -> i32 {
        self.revisions.iter().map(|r| r.running).sum()
    }

    /// Instances of its capacity providers *without* the daemon task: a
    /// non-critical daemon that failed to start leaves the instance in
    /// service, so this is the number that says the daemon is missing.
    pub fn without(&self) -> i32 {
        self.revisions.iter().map(|r| r.without).sum()
    }
}

crate::sections! {
    pub enum EcsDaemonDetailSection,
    pub static ECS_DAEMON_SECTIONS = [
        Overview "Overview",
        Revisions "Revisions" => crate::app::App::trigger_ecs_daemon_revisions_load,
        Deployments "Deployments" => crate::app::App::trigger_ecs_daemon_deployments_load,
        Tags "Tags",
    ]
}

impl Resource for EcsDaemon {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ECS_DAEMON_SECTIONS)
    }

    fn list_summary(&self) -> Option<String> {
        let mut s = format!("{} running", self.running());
        if self.without() > 0 {
            s.push_str(&format!(" · {} without", self.without()));
        }
        Some(s)
    }

    fn references(&self) -> Vec<(String, String)> {
        vec![
            ("Cluster".to_string(), self.cluster_arn.clone()),
            ("Cluster".to_string(), self.cluster_name.clone()),
        ]
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ecs describe-daemon --daemon-arn {}",
            crate::aws::resource::shell_quote(&self.arn)
        ))
    }

    fn id(&self) -> &str {
        &self.arn
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "ECS Daemon"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" if self.without() > 0 => ResourceState::Pending,
            "ACTIVE" => ResourceState::Available,
            "DELETE_IN_PROGRESS" => ResourceState::Deleting,
            _ => ResourceState::Unknown(self.status.clone()),
        }
    }

    fn state_label(&self) -> String {
        if self.status == "ACTIVE" && self.without() > 0 {
            return format!("missing on {}", self.without());
        }
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.arn.clone(),
            self.name.clone(),
            self.cluster_name.clone(),
            self.status.clone(),
            "daemon".to_string(),
        ];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Daemon ARN".to_string(), self.arn.clone()),
            ("Name".to_string(), self.name.clone()),
            ("Cluster".to_string(), self.cluster_name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Running".to_string(), self.running().to_string()),
            ("Without Daemon".to_string(), self.without().to_string()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ecs/v2/clusters/{}/daemons?region={region}",
            self.cluster_name
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Most daemons one cluster lists, and how many are described at once.
pub const MAX_DAEMONS_PER_CLUSTER: usize = 100;

/// One warning per distinct error, naming the cluster, or how many clusters
/// gave the same one.
fn daemon_failure_warnings(failures: &[(String, String)]) -> Vec<String> {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (cluster, error) in failures {
        match groups.iter_mut().find(|(e, _)| e == error) {
            Some((_, clusters)) => clusters.push(cluster),
            None => groups.push((error, vec![cluster])),
        }
    }
    groups
        .into_iter()
        .map(|(error, clusters)| match clusters.as_slice() {
            [one] => format!("daemons in {one}: {error}"),
            many => format!("daemons in {} clusters: {error}", many.len()),
        })
        .collect()
}

/// One cluster's daemons, and what is missing from them.
#[derive(Debug, Default)]
pub struct ClusterDaemons {
    pub daemons: Vec<EcsDaemon>,
    /// Daemons whose tag call failed.
    pub tag_failures: usize,
    /// One message per daemon that couldn't be described.
    pub errors: Vec<String>,
    /// The cluster has more than [`MAX_DAEMONS_PER_CLUSTER`].
    pub truncated: bool,
}

impl ClusterDaemons {
    /// Why the list is short, if it is. A daemon that isn't listed can be the
    /// one that is missing from instances, so this must reach the user.
    pub fn gap(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.truncated {
            parts.push(format!("showing the first {MAX_DAEMONS_PER_CLUSTER} — more exist"));
        }
        if let Some(first) = self.errors.first() {
            parts.push(format!("{} not described — {first}", self.errors.len()));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// `ListDaemons` for one cluster, then `DescribeDaemon` and
/// `ListTagsForResource` per daemon. `Err` when nothing could be read.
pub async fn fetch_cluster_daemons(
    client: &EcsClient,
    cluster_arn: &str,
) -> std::result::Result<ClusterDaemons, String> {
    use futures::StreamExt;
    let mut arns: Vec<String> = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .list_daemons()
            .cluster_arn(cluster_arn)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        arns.extend(resp.daemon_summaries_list().iter().filter_map(|d| d.daemon_arn().map(str::to_string)));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() || arns.len() >= MAX_DAEMONS_PER_CLUSTER {
            break;
        }
    }
    let truncated = token.is_some() || arns.len() > MAX_DAEMONS_PER_CLUSTER;
    arns.truncate(MAX_DAEMONS_PER_CLUSTER);
    let results: Vec<std::result::Result<(EcsDaemon, bool), String>> = futures::stream::iter(arns)
        .map(|arn| {
            let client = client.clone();
            async move {
                let resp = client
                    .describe_daemon()
                    .daemon_arn(&arn)
                    .send()
                    .await
                    .map_err(|e| format!("{}: {}", short_arn(&arn), crate::error::sdk_error_message(&e)))?;
                let mut daemon = resp
                    .daemon()
                    .map(EcsDaemon::from_sdk)
                    .ok_or_else(|| format!("{}: DescribeDaemon returned nothing", short_arn(&arn)))?;
                let tags_ok = match client.list_tags_for_resource().resource_arn(&arn).send().await {
                    Ok(t) => {
                        for tag in t.tags() {
                            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                                daemon.tags.insert(k.to_string(), v.to_string());
                            }
                        }
                        true
                    }
                    Err(_) => false,
                };
                Ok((daemon, tags_ok))
            }
        })
        .buffered(5)
        .collect()
        .await;
    let mut out = ClusterDaemons { truncated, ..Default::default() };
    for r in results {
        match r {
            Ok((d, tags_ok)) => {
                if !tags_ok {
                    out.tag_failures += 1;
                }
                out.daemons.push(d);
            }
            Err(e) => out.errors.push(e),
        }
    }
    if out.daemons.is_empty() {
        if let Some(gap) = out.gap().filter(|_| !out.errors.is_empty()) {
            return Err(gap);
        }
    }
    Ok(out)
}

/// One container of a daemon task definition.
#[derive(Debug, Clone)]
pub struct EcsDaemonContainer {
    pub name: String,
    pub image: String,
    pub cpu: i32,
    pub memory: Option<i32>,
    pub essential: bool,
    pub privileged: bool,
    pub readonly_root: bool,
    pub log_driver: Option<String>,
    pub environment: Vec<(String, String)>,
    /// `(name, value_from)` references, never values.
    pub secrets: Vec<(String, String)>,
}

/// A daemon task definition (`DescribeDaemonTaskDefinition`).
#[derive(Debug, Clone)]
pub struct EcsDaemonTaskDefinition {
    pub arn: String,
    pub family: String,
    pub revision: i32,
    pub status: Option<String>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
    pub task_role_arn: Option<String>,
    pub execution_role_arn: Option<String>,
    pub pid_mode: Option<String>,
    pub ipc_mode: Option<String>,
    pub containers: Vec<EcsDaemonContainer>,
    pub registered_secs: Option<i64>,
}

impl EcsDaemonTaskDefinition {
    pub fn from_sdk(t: &aws_sdk_ecs::types::DaemonTaskDefinition) -> Self {
        Self {
            arn: t.daemon_task_definition_arn().unwrap_or_default().to_string(),
            family: t.family().unwrap_or_default().to_string(),
            revision: t.revision(),
            status: t.status().map(|s| s.as_str().to_string()),
            cpu: t.cpu().map(str::to_string),
            memory: t.memory().map(str::to_string),
            task_role_arn: t.task_role_arn().map(str::to_string),
            execution_role_arn: t.execution_role_arn().map(str::to_string),
            pid_mode: t.pid_mode().map(|m| m.as_str().to_string()),
            ipc_mode: t.ipc_mode().map(|m| m.as_str().to_string()),
            containers: t
                .container_definitions()
                .iter()
                .map(|c| EcsDaemonContainer {
                    name: c.name().unwrap_or_default().to_string(),
                    image: c.image().to_string(),
                    cpu: c.cpu(),
                    memory: c.memory(),
                    essential: c.essential().unwrap_or(true),
                    privileged: c.privileged().unwrap_or(false),
                    readonly_root: c.readonly_root_filesystem().unwrap_or(false),
                    log_driver: c.log_configuration().map(|l| l.log_driver().as_str().to_string()),
                    environment: c
                        .environment()
                        .iter()
                        .map(|kv| {
                            (
                                kv.name().unwrap_or_default().to_string(),
                                kv.value().unwrap_or_default().to_string(),
                            )
                        })
                        .collect(),
                    secrets: c
                        .secrets()
                        .iter()
                        .map(|s| (s.name().to_string(), s.value_from().to_string()))
                        .collect(),
                })
                .collect(),
            registered_secs: t.registered_at().map(|d| d.secs()),
        }
    }
}

/// A daemon revision (`DescribeDaemonRevisions`) with its task definition.
#[derive(Debug, Clone)]
pub struct EcsDaemonRevision {
    pub arn: String,
    pub task_definition_arn: Option<String>,
    /// `(container, image, digest)`: what the revision actually pinned.
    pub images: Vec<(String, String, Option<String>)>,
    pub critical: Option<bool>,
    pub execute_command: Option<bool>,
    pub propagate_tags: Option<String>,
    pub created_secs: Option<i64>,
    /// `None` when `DescribeDaemonTaskDefinition` failed (the rest still shows).
    pub task_definition: Option<EcsDaemonTaskDefinition>,
}

/// The daemon's current revisions (`DescribeDaemonRevisions`, ≤ 20), each
/// with its daemon task definition. A failed task-definition call leaves
/// that revision's definition empty rather than failing the section.
pub async fn fetch_daemon_revisions(
    client: EcsClient,
    revision_arns: Vec<String>,
) -> Result<Vec<EcsDaemonRevision>> {
    if revision_arns.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .describe_daemon_revisions()
        .set_daemon_revision_arns(Some(revision_arns.iter().take(20).cloned().collect()))
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let mut out: Vec<EcsDaemonRevision> = resp
        .daemon_revisions()
        .iter()
        .map(|r| EcsDaemonRevision {
            arn: r.daemon_revision_arn().unwrap_or_default().to_string(),
            task_definition_arn: r.daemon_task_definition_arn().map(str::to_string),
            images: r
                .container_images()
                .iter()
                .map(|i| {
                    (
                        i.container_name().unwrap_or_default().to_string(),
                        i.image().unwrap_or_default().to_string(),
                        i.image_digest().map(str::to_string),
                    )
                })
                .collect(),
            critical: r.critical(),
            execute_command: r.enable_execute_command(),
            propagate_tags: r.propagate_tags().map(|p| p.as_str().to_string()),
            created_secs: r.created_at().map(|d| d.secs()),
            task_definition: None,
        })
        .collect();
    // Newest revision first.
    out.sort_by_key(|r| std::cmp::Reverse(r.created_secs.unwrap_or(0)));
    for r in &mut out {
        if let Some(td) = &r.task_definition_arn {
            if let Ok(t) = client.describe_daemon_task_definition().daemon_task_definition(td).send().await {
                r.task_definition = t.daemon_task_definition().map(EcsDaemonTaskDefinition::from_sdk);
            }
        }
    }
    Ok(out)
}

/// Most deployments one daemon's Deployments section shows.
pub const MAX_DAEMON_DEPLOYMENTS: usize = 20;

/// One daemon deployment: status, what it replaced, and why it stopped.
#[derive(Debug, Clone)]
pub struct EcsDaemonDeployment {
    pub arn: String,
    pub status: String,
    pub status_reason: Option<String>,
    pub target_revision_arn: Option<String>,
    /// `(running, without, draining)` instances on the target revision.
    pub target_counts: (Option<i32>, Option<i32>, Option<i32>),
    pub source_revisions: usize,
    pub circuit_breaker: Option<String>,
    pub triggered_alarms: Vec<String>,
    /// `(reason, rolled back to)`.
    pub rollback: Option<(Option<String>, Option<String>)>,
    pub drain_percent: Option<f64>,
    pub bake_minutes: Option<i32>,
    pub created_secs: Option<i64>,
    pub finished_secs: Option<i64>,
}

impl EcsDaemonDeployment {
    pub fn from_sdk(d: &aws_sdk_ecs::types::DaemonDeployment) -> Self {
        let target = d.target_daemon_revision();
        Self {
            arn: d.daemon_deployment_arn().unwrap_or_default().to_string(),
            status: d.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            status_reason: d.status_reason().filter(|r| !r.is_empty()).map(str::to_string),
            target_revision_arn: target.and_then(|t| t.arn()).map(str::to_string),
            target_counts: (
                target.and_then(|t| t.total_running_instance_count()),
                target.and_then(|t| t.total_without_daemon_instance_count()),
                target.and_then(|t| t.total_draining_instance_count()),
            ),
            source_revisions: d.source_daemon_revisions().len(),
            circuit_breaker: d.circuit_breaker().and_then(|cb| {
                let status = cb.status()?.as_str();
                Some(if status == "DISABLED" {
                    "disabled".to_string()
                } else {
                    format!("{status} · {} of {} failures", cb.failure_count(), cb.threshold())
                })
            }),
            triggered_alarms: d
                .alarms()
                .map(|a| a.triggered_alarm_names().to_vec())
                .unwrap_or_default(),
            rollback: d.rollback().map(|r| {
                (
                    r.reason().map(str::to_string),
                    r.rollback_target_daemon_revision_arn().map(str::to_string),
                )
            }),
            drain_percent: d.deployment_configuration().and_then(|c| c.drain_percent()),
            bake_minutes: d.deployment_configuration().map(|c| c.bake_time_in_minutes()),
            created_secs: d.created_at().map(|t| t.secs()),
            finished_secs: d.finished_at().or(d.stopped_at()).map(|t| t.secs()),
        }
    }
}

/// A daemon's newest [`MAX_DAEMON_DEPLOYMENTS`] deployments, newest first:
/// `ListDaemonDeployments`, then `DescribeDaemonDeployments` (≤ 20 a call).
pub async fn fetch_daemon_deployments(client: EcsClient, daemon_arn: String) -> Result<Vec<EcsDaemonDeployment>> {
    let list = client
        .list_daemon_deployments()
        .daemon_arn(&daemon_arn)
        .max_results(MAX_DAEMON_DEPLOYMENTS as i32)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let arns: Vec<String> = list
        .daemon_deployments()
        .iter()
        .filter_map(|d| d.daemon_deployment_arn().map(str::to_string))
        .take(MAX_DAEMON_DEPLOYMENTS)
        .collect();
    if arns.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .describe_daemon_deployments()
        .set_daemon_deployment_arns(Some(arns))
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let mut out: Vec<EcsDaemonDeployment> =
        resp.daemon_deployments().iter().map(EcsDaemonDeployment::from_sdk).collect();
    out.sort_by_key(|d| std::cmp::Reverse(d.created_secs.unwrap_or(0)));
    Ok(out)
}

pub async fn fetch_task_definition_details(
    client: EcsClient,
    arn: String,
) -> Result<EcsTaskDefinitionDetails> {
    let resp = client
        .describe_task_definition()
        .task_definition(&arn)
        .include(TaskDefinitionField::Tags)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut tags = Vec::new();
    for tag in resp.tags() {
        if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
            tags.push((k.to_string(), v.to_string()));
        }
    }

    let td = match resp.task_definition() {
        Some(td) => td,
        None => {
            return Err(crate::error::Error::ResourceNotFound(arn));
        }
    };

    let runtime = td.runtime_platform();
    let cpu_architecture = runtime
        .and_then(|r| r.cpu_architecture())
        .map(|a| a.as_str().to_string());
    let os_family = runtime
        .and_then(|r| r.operating_system_family())
        .map(|o| o.as_str().to_string());

    let containers = td
        .container_definitions()
        .iter()
        .map(|c| {
            let port_mappings = c
                .port_mappings()
                .iter()
                .map(|p| {
                    let proto = p
                        .protocol()
                        .map(|pr| pr.as_str().to_string())
                        .unwrap_or_else(|| "tcp".to_string());
                    match (p.container_port(), p.host_port()) {
                        (Some(cp), Some(hp)) if hp != cp => format!("{}:{}/{}", hp, cp, proto),
                        (Some(cp), _) => format!("{}/{}", cp, proto),
                        _ => proto,
                    }
                })
                .collect();

            let environment = c
                .environment()
                .iter()
                .filter_map(|kv| match (kv.name(), kv.value()) {
                    (Some(n), Some(v)) => Some((n.to_string(), v.to_string())),
                    _ => None,
                })
                .collect();

            let secrets = c
                .secrets()
                .iter()
                .map(|s| (s.name().to_string(), short_arn(s.value_from())))
                .collect();

            let (log_driver, log_options) = match c.log_configuration() {
                Some(lc) => (
                    Some(lc.log_driver().as_str().to_string()),
                    lc.options()
                        .map(|o| {
                            let mut v: Vec<(String, String)> =
                                o.iter().map(|(k, val)| (k.clone(), val.clone())).collect();
                            v.sort_by(|a, b| a.0.cmp(&b.0));
                            v
                        })
                        .unwrap_or_default(),
                ),
                None => (None, Vec::new()),
            };

            EcsContainerDef {
                name: c.name().unwrap_or_default().to_string(),
                image: c.image().unwrap_or_default().to_string(),
                cpu: c.cpu(),
                memory: c.memory(),
                memory_reservation: c.memory_reservation(),
                essential: c.essential().unwrap_or(true),
                port_mappings,
                entry_point: c.entry_point().to_vec(),
                command: c.command().to_vec(),
                environment,
                secrets,
                log_driver,
                log_options,
                has_health_check: c.health_check().is_some(),
                mount_points: c.mount_points().len(),
            }
        })
        .collect();

    let volumes = td
        .volumes()
        .iter()
        .map(|v| {
            let kind = if v.efs_volume_configuration().is_some() {
                "EFS".to_string()
            } else if v.host().is_some() {
                "host".to_string()
            } else if v.configured_at_launch().unwrap_or(false) {
                "configured-at-launch".to_string()
            } else {
                "docker".to_string()
            };
            EcsVolumeDef {
                name: v.name().unwrap_or_default().to_string(),
                kind,
            }
        })
        .collect();

    Ok(EcsTaskDefinitionDetails {
        task_role_arn: td.task_role_arn().map(|s| s.to_string()),
        execution_role_arn: td.execution_role_arn().map(|s| s.to_string()),
        network_mode: td.network_mode().map(|n| n.as_str().to_string()),
        cpu: td.cpu().map(|s| s.to_string()),
        memory: td.memory().map(|s| s.to_string()),
        requires_compatibilities: td
            .requires_compatibilities()
            .iter()
            .map(|c| c.as_str().to_string())
            .collect(),
        cpu_architecture,
        os_family,
        pid_mode: td.pid_mode().map(|p| p.as_str().to_string()),
        ipc_mode: td.ipc_mode().map(|i| i.as_str().to_string()),
        registered_at: fmt_opt_secs(td.registered_at().map(|dt| dt.secs())),
        containers,
        volumes,
        tags,
    })
}

/// Fetch recent CloudWatch log events for a running/stopped task's containers.
///
/// The log destination lives on the task *definition* (the container's
/// `awslogs` driver config), so this reads the definition, computes each
/// container's log stream (`{stream-prefix}/{container}/{task-id}`), and pulls
/// the most recent events via `get_log_events`. Only the `awslogs` driver is
/// viewable here — other drivers (awsfirelens, splunk, …) ship logs elsewhere.
pub async fn fetch_task_logs(
    ecs_client: EcsClient,
    logs_client: aws_sdk_cloudwatchlogs::Client,
    task_def: String,
    task_id: String,
    container_names: Vec<String>,
    limit: i32,
) -> Result<String> {
    let resp = ecs_client
        .describe_task_definition()
        .task_definition(&task_def)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let td = resp
        .task_definition()
        .ok_or_else(|| crate::error::Error::ResourceNotFound(task_def.clone()))?;

    let mut out = String::new();

    for cd in td.container_definitions() {
        let cname = cd.name().unwrap_or_default().to_string();
        // Restrict to containers that actually exist on this task, when known.
        if !container_names.is_empty() && !container_names.contains(&cname) {
            continue;
        }

        let lc = match cd.log_configuration() {
            Some(lc) => lc,
            None => {
                out.push_str(&format!("─── {} ───\n  no log configuration\n\n", cname));
                continue;
            }
        };

        let driver = lc.log_driver().as_str();
        if driver != "awslogs" {
            out.push_str(&format!(
                "─── {} ───\n  log driver '{}' not viewable here (only awslogs)\n\n",
                cname, driver
            ));
            continue;
        }

        let opts = lc.options();
        let group = opts.and_then(|o| o.get("awslogs-group")).cloned();
        let prefix = opts.and_then(|o| o.get("awslogs-stream-prefix")).cloned();

        let (group, prefix) = match (group, prefix) {
            (Some(g), Some(p)) => (g, p),
            _ => {
                out.push_str(&format!(
                    "─── {} ───\n  awslogs config missing group or stream-prefix\n\n",
                    cname
                ));
                continue;
            }
        };

        let stream = format!("{}/{}/{}", prefix, cname, task_id);
        out.push_str(&format!("─── {} → {} : {} ───\n", cname, group, stream));

        match logs_client
            .get_log_events()
            .log_group_name(&group)
            .log_stream_name(&stream)
            .limit(limit)
            .start_from_head(false)
            .send()
            .await
        {
            Ok(ev) => {
                let events = ev.events();
                if events.is_empty() {
                    out.push_str("  (no recent log events)\n");
                } else {
                    for e in events {
                        let ts = e
                            .timestamp()
                            .map(|ms| fmt_epoch_secs(ms / 1000))
                            .unwrap_or_default();
                        let msg = e.message().unwrap_or_default();
                        for (i, line) in msg.trim_end().lines().enumerate() {
                            if i == 0 {
                                out.push_str(&format!("{}  {}\n", ts, line));
                            } else {
                                out.push_str(&format!("{}  {}\n", " ".repeat(ts.len()), line));
                            }
                        }
                    }
                }
            }
            Err(e) => {
                out.push_str(&format!("  error fetching logs: {}\n", crate::error::sdk_error_message(&e)));
            }
        }
        out.push('\n');
    }

    if out.is_empty() {
        out.push_str("No containers with log configuration found on this task definition.");
    }
    Ok(out)
}

// ── ECS Task ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EcsTaskContainer {
    pub name: String,
    pub last_status: String,
    pub health_status: Option<String>,
    pub exit_code: Option<i32>,
    pub reason: Option<String>,
    pub image: String,
    /// The digest the image reference resolved to at launch — what a task
    /// actually runs, even after its tag has moved on.
    pub image_digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct EcsTaskEni {
    pub eni_id: Option<String>,
    pub private_ip: Option<String>,
    pub subnet_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct EcsTask {
    pub task_arn: String,
    pub task_id: String,
    /// Readable list label: `service · shortid` for service-managed tasks,
    /// else the full task id.
    pub display_name: String,
    /// Owning ECS service name, parsed from a `service:NAME` group (None for
    /// standalone / run-task tasks).
    pub service_name: Option<String>,
    #[allow(dead_code)]
    pub cluster_arn: String,
    pub cluster_name: String,
    pub task_definition: String,
    pub last_status: String,
    pub desired_status: String,
    pub launch_type: String,
    pub cpu: String,
    pub memory: String,
    pub group: String,
    pub platform_version: Option<String>,
    pub health_status: Option<String>,
    pub availability_zone: Option<String>,
    pub capacity_provider: Option<String>,
    pub started_by: Option<String>,
    pub connectivity: Option<String>,
    pub created_at: String,
    pub started_at: String,
    pub stopped_at: String,
    pub stop_code: Option<String>,
    pub stopped_reason: Option<String>,
    pub containers: Vec<EcsTaskContainer>,
    pub enis: Vec<EcsTaskEni>,
    pub tags: HashMap<String, String>,
}

impl EcsTask {
    pub fn from_sdk(task: &aws_sdk_ecs::types::Task) -> Self {
        let mut tags = HashMap::new();
        for tag in task.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        let task_arn = task.task_arn().unwrap_or_default().to_string();
        let task_id = short_arn(&task_arn);

        // A service-managed task's group is `service:<name>`; surface that so the
        // Tasks list is readable instead of a wall of 32-char ids.
        let group = task.group().unwrap_or_default().to_string();
        let service_name = group
            .strip_prefix("service:")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let short_id: String = task_id.chars().take(8).collect();
        let display_name = match &service_name {
            Some(svc) => format!("{} · {}", svc, short_id),
            None => task_id.clone(),
        };

        let cluster_arn = task.cluster_arn().unwrap_or_default().to_string();
        let cluster_name = short_arn(&cluster_arn);
        let task_definition = short_arn(task.task_definition_arn().unwrap_or_default());

        let containers = task
            .containers()
            .iter()
            .map(|c| EcsTaskContainer {
                name: c.name().unwrap_or_default().to_string(),
                last_status: c.last_status().unwrap_or_default().to_string(),
                health_status: c.health_status().map(|h| h.as_str().to_string()),
                exit_code: c.exit_code(),
                reason: c.reason().map(|s| s.to_string()),
                image: c.image().unwrap_or_default().to_string(),
                image_digest: c.image_digest().map(|s| s.to_string()),
            })
            .collect();

        // Extract ENI details from ElasticNetworkInterface attachments.
        let enis = task
            .attachments()
            .iter()
            .filter(|a| a.r#type() == Some("ElasticNetworkInterface"))
            .map(|a| {
                let lookup = |key: &str| {
                    a.details()
                        .iter()
                        .find(|kv| kv.name() == Some(key))
                        .and_then(|kv| kv.value())
                        .map(|s| s.to_string())
                };
                EcsTaskEni {
                    eni_id: lookup("networkInterfaceId"),
                    private_ip: lookup("privateIPv4Address"),
                    subnet_id: lookup("subnetId"),
                }
            })
            .collect();

        Self {
            task_arn,
            task_id,
            display_name,
            service_name,
            cluster_arn,
            cluster_name,
            task_definition,
            last_status: task.last_status().unwrap_or_default().to_string(),
            desired_status: task.desired_status().unwrap_or_default().to_string(),
            launch_type: task
                .launch_type()
                .map(|lt| lt.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            cpu: task.cpu().unwrap_or_default().to_string(),
            memory: task.memory().unwrap_or_default().to_string(),
            group,
            platform_version: task.platform_version().map(|s| s.to_string()),
            health_status: task.health_status().map(|h| h.as_str().to_string()),
            availability_zone: task.availability_zone().map(|s| s.to_string()),
            capacity_provider: task.capacity_provider_name().map(|s| s.to_string()),
            started_by: task.started_by().map(|s| s.to_string()),
            connectivity: task.connectivity().map(|c| c.as_str().to_string()),
            created_at: fmt_opt_secs(task.created_at().map(|dt| dt.secs())),
            started_at: fmt_opt_secs(task.started_at().map(|dt| dt.secs())),
            stopped_at: fmt_opt_secs(task.stopped_at().map(|dt| dt.secs())),
            stop_code: task.stop_code().map(|c| c.as_str().to_string()),
            stopped_reason: task.stopped_reason().map(|s| s.to_string()),
            containers,
            enis,
            tags,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop_code.is_some() || self.last_status == "STOPPED"
    }
}

crate::sections! {
    pub enum EcsTaskDetailSection,
    pub static ECS_TASK_SECTIONS = [
        Overview "Overview",
        Containers "Containers",
        Networking "Networking",
        Tags "Tags",
    ]
}

impl Resource for EcsTask {
    fn references(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        r("Cluster", &self.cluster_arn);
        r("Cluster", &self.cluster_name);
        r("Task Definition", &self.task_definition);
        if let Some(x) = &self.service_name { r("Service", x); }
        for eni in &self.enis {
            if let Some(x) = &eni.eni_id { r("Network Interface", x); }
            if let Some(x) = &eni.subnet_id { r("Subnet", x); }
        }
        for c in &self.containers { r("Image", &c.image); }
        v
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ECS_TASK_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ecs describe-tasks --cluster {} --tasks {}",
            crate::aws::resource::shell_quote(&self.cluster_name),
            crate::aws::resource::shell_quote(&self.task_arn)
        ))
    }

    fn cli_actions(&self) -> Vec<crate::aws::cli_actions::CliAction> {
        use crate::aws::cli_actions::{CliAction, CliTier};
        use crate::aws::resource::shell_quote;
        let cluster = shell_quote(&self.cluster_name);
        let mut out = vec![CliAction::batchable(
            CliTier::Inspect,
            "describe-tasks",
            format!("aws ecs describe-tasks --cluster {} --tasks", cluster),
            &self.task_arn,
            "",
        )];
        // One exec row per container — the flag is mandatory once a task has
        // more than one, and naming it always is harmless.
        for c in &self.containers {
            out.push(
                CliAction::new(
                    CliTier::Connect,
                    format!("execute-command · {}", c.name),
                    format!(
                        "aws ecs execute-command --cluster {} --task {} --container {} --interactive --command /bin/sh",
                        cluster,
                        shell_quote(&self.task_arn),
                        shell_quote(&c.name)
                    ),
                )
                .with_note("needs ECS Exec enabled on the task + the Session Manager plugin"),
            );
        }
        out
    }

    fn id(&self) -> &str {
        &self.task_arn
    }

    fn name(&self) -> &str {
        &self.display_name
    }

    fn resource_type(&self) -> &str {
        "ECS Task"
    }

    fn state(&self) -> ResourceState {
        match self.last_status.as_str() {
            "RUNNING" => ResourceState::Running,
            "STOPPED" => ResourceState::Stopped,
            "PENDING" | "PROVISIONING" | "ACTIVATING" => ResourceState::Pending,
            "DEPROVISIONING" | "DEACTIVATING" | "STOPPING" => ResourceState::Deleting,
            _ => ResourceState::Unknown(self.last_status.clone()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.last_status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.task_arn.clone(),
            self.task_id.clone(),
            self.cluster_name.clone(),
            self.task_definition.clone(),
            self.last_status.clone(),
            self.launch_type.clone(),
            self.group.clone(),
        ];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut d = vec![
            ("Task ARN".to_string(), self.task_arn.clone()),
            ("Cluster".to_string(), self.cluster_name.clone()),
            ("Task Definition".to_string(), self.task_definition.clone()),
            ("Last Status".to_string(), self.last_status.clone()),
            ("Desired Status".to_string(), self.desired_status.clone()),
            ("Launch Type".to_string(), self.launch_type.clone()),
        ];
        if !self.cpu.is_empty() {
            d.push(("CPU".to_string(), self.cpu.clone()));
        }
        if !self.memory.is_empty() {
            d.push(("Memory".to_string(), self.memory.clone()));
        }
        if !self.group.is_empty() {
            d.push(("Group".to_string(), self.group.clone()));
        }
        d
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ecs/v2/clusters/{}/tasks/{}/configuration?region={region}",
            self.cluster_name, self.task_id
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── ECS service metrics (CloudWatch) ─────────────────────────────────────────

// ── ECS per-task / per-container metrics (enhanced observability) ─────────────

// ── Targeted single-resource refresh (detail-pane `r`) ────────────────────────

/// Re-fetch one ECS service (`describe_services` for a single service) so the
/// detail pane can update in place — e.g. while watching a forced deployment —
/// without reloading every cluster/service.
pub async fn fetch_single_service(
    client: EcsClient,
    cluster_arn: String,
    service_name: String,
) -> Option<EcsServiceInfo> {
    client
        .describe_services()
        .cluster(&cluster_arn)
        .services(&service_name)
        .include(ServiceField::Tags)
        .send()
        .await
        .ok()?
        .services()
        .first()
        .map(EcsServiceInfo::from_sdk)
}

/// Re-fetch one ECS task (`describe_tasks` for a single task ARN) for an
/// in-place detail-pane refresh.
pub async fn fetch_single_task(
    client: EcsClient,
    cluster_arn: String,
    task_arn: String,
) -> Option<EcsTask> {
    client
        .describe_tasks()
        .cluster(&cluster_arn)
        .tasks(&task_arn)
        .include(TaskField::Tags)
        .send()
        .await
        .ok()?
        .tasks()
        .first()
        .map(EcsTask::from_sdk)
}

/// Fetch the tasks belonging to one ECS service for the service detail pane's
/// `Tasks` section: running tasks plus a capped window of recently-stopped ones
/// (so a failed deployment's tasks are visible right where you're debugging,
/// without leaving the service). Running first, then stopped most-recent-first.
pub async fn fetch_service_tasks(
    client: EcsClient,
    cluster_arn: String,
    service_name: String,
) -> Result<Vec<EcsTask>> {
    const MAX_STOPPED: usize = 50;

    async fn list_and_describe(
        client: &EcsClient,
        cluster_arn: &str,
        service_name: &str,
        stopped: bool,
        cap: usize,
    ) -> Vec<EcsTask> {
        let mut builder = client
            .list_tasks()
            .cluster(cluster_arn)
            .service_name(service_name);
        if stopped {
            builder = builder.desired_status(DesiredStatus::Stopped);
        }
        let mut arns: Vec<String> = Vec::new();
        let mut pager = builder.into_paginator().items().send();
        while let Some(result) = pager.next().await {
            match result {
                Ok(arn) => {
                    arns.push(arn);
                    if arns.len() >= cap {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let mut out: Vec<(i64, EcsTask)> = Vec::new();
        for batch in arns.chunks(100) {
            if let Ok(resp) = client
                .describe_tasks()
                .cluster(cluster_arn)
                .set_tasks(Some(batch.to_vec()))
                .include(TaskField::Tags)
                .send()
                .await
            {
                for task in resp.tasks() {
                    let epoch = task.stopped_at().map(|d| d.secs()).unwrap_or(0);
                    out.push((epoch, EcsTask::from_sdk(task)));
                }
            }
        }
        if stopped {
            out.sort_by_key(|x| std::cmp::Reverse(x.0));
        }
        out.into_iter().map(|(_, t)| t).collect()
    }

    let mut tasks = list_and_describe(&client, &cluster_arn, &service_name, false, 200).await;
    let stopped = list_and_describe(&client, &cluster_arn, &service_name, true, MAX_STOPPED).await;
    tasks.extend(stopped);
    Ok(tasks)
}

/// Resolve the CloudWatch Logs group + stream names for one task's `awslogs`
/// containers, for the live tail. Tails the **first** log group found (most
/// tasks share one) with the stream names of every container on that group:
/// `{prefix}/{container}/{task_id}`. Returns the group + its streams.
pub async fn resolve_ecs_task_log_streams(
    ecs_client: EcsClient,
    task_def: String,
    task_id: String,
    container_names: Vec<String>,
) -> Result<(String, Vec<String>)> {
    let resp = ecs_client
        .describe_task_definition()
        .task_definition(&task_def)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let td = resp
        .task_definition()
        .ok_or_else(|| crate::error::Error::ResourceNotFound(task_def.clone()))?;

    let mut group: Option<String> = None;
    let mut streams: Vec<String> = Vec::new();

    for cd in td.container_definitions() {
        let cname = cd.name().unwrap_or_default().to_string();
        if !container_names.is_empty() && !container_names.contains(&cname) {
            continue;
        }
        let lc = match cd.log_configuration() {
            Some(lc) if lc.log_driver().as_str() == "awslogs" => lc,
            _ => continue,
        };
        let opts = lc.options();
        let g = opts.and_then(|o| o.get("awslogs-group")).cloned();
        let p = opts.and_then(|o| o.get("awslogs-stream-prefix")).cloned();
        if let (Some(g), Some(p)) = (g, p) {
            // Only collect streams for the first group we lock onto.
            match &group {
                None => group = Some(g.clone()),
                Some(existing) if *existing != g => continue,
                _ => {}
            }
            streams.push(format!("{}/{}/{}", p, cname, task_id));
        }
    }

    match group {
        Some(g) => Ok((g, streams)),
        None => Err(crate::error::Error::AwsSdk(
            "No awslogs containers on this task".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_sdk_ecs::types::{Deployment, DeploymentRolloutState, Service};
    use crate::ui::theme;

    /// The renderer reads an Express service's indices 0–7 through
    /// `EcsServiceDetailSection`, so the Express table must be the
    /// standard one plus `Express` at the end.
    #[test]
    fn express_sections_extend_the_standard_table() {
        let std = &ECS_SERVICE_SECTIONS.sections;
        let exp = &ECS_EXPRESS_SERVICE_SECTIONS.sections;
        assert_eq!(exp.len(), std.len() + 1);
        for (a, b) in std.iter().zip(exp.iter()) {
            assert_eq!(a.label, b.label);
        }
        assert_eq!(exp[std.len()].label, "Express");
        assert_eq!(
            EcsExpressServiceDetailSection::from_index(std.len()),
            EcsExpressServiceDetailSection::Express
        );
    }

    #[test]
    fn express_services_get_the_express_table() {
        let plain = EcsServiceInfo::from_sdk(&Service::builder().service_name("a").build());
        assert!(!plain.express);
        assert_eq!(plain.detail_sections().unwrap().len(), ECS_SERVICE_SECTIONS.len());
        let customer = EcsServiceInfo::from_sdk(
            &Service::builder()
                .service_name("b")
                .resource_management_type(aws_sdk_ecs::types::ResourceManagementType::Customer)
                .build(),
        );
        assert!(!customer.express);
        let express = EcsServiceInfo::from_sdk(
            &Service::builder()
                .service_name("c")
                .resource_management_type(aws_sdk_ecs::types::ResourceManagementType::Ecs)
                .build(),
        );
        assert!(express.express);
        assert_eq!(express.detail_sections().unwrap().len(), ECS_EXPRESS_SERVICE_SECTIONS.len());
        assert!(express.search_text().contains("express"));
    }

    fn daemon(without: i32) -> EcsDaemon {
        use aws_sdk_ecs::types::{DaemonCapacityProvider, DaemonDetail, DaemonRevisionDetail, DaemonStatus};
        EcsDaemon::from_sdk(
            &DaemonDetail::builder()
                .daemon_arn("arn:aws:ecs:us-east-1:111122223333:daemon/prod/log-agent")
                .cluster_arn("arn:aws:ecs:us-east-1:111122223333:cluster/prod")
                .status(DaemonStatus::Active)
                .current_revisions(
                    DaemonRevisionDetail::builder()
                        .arn("arn:aws:ecs:us-east-1:111122223333:daemon-revision/prod/log-agent/1")
                        .total_running_count(4)
                        .total_without_daemon_count(without)
                        .capacity_providers(
                            DaemonCapacityProvider::builder()
                                .arn("arn:aws:ecs:us-east-1:111122223333:capacity-provider/mi-general")
                                .running_count(4)
                                .without_daemon_count(without)
                                .build(),
                        )
                        .build(),
                )
                .build(),
        )
    }

    #[test]
    fn a_daemon_missing_from_instances_reads_yellow() {
        let ok = daemon(0);
        assert_eq!(ok.name, "log-agent");
        assert_eq!(ok.cluster_name, "prod");
        assert_eq!(ok.state(), ResourceState::Available);
        assert_eq!(ok.list_summary().as_deref(), Some("4 running"));
        let missing = daemon(2);
        assert_eq!(missing.state(), ResourceState::Pending);
        assert_eq!(missing.state_label(), "missing on 2");
        assert_eq!(missing.list_summary().as_deref(), Some("4 running · 2 without"));
    }

    #[test]
    fn a_daemon_mid_deployment_lists_each_provider_once() {
        let mut d = daemon(1);
        let mut old = d.revisions[0].clone();
        old.providers[0].running = 2;
        old.providers[0].without = 0;
        d.revisions.push(old);
        let rows = d.provider_coverage();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].1, rows[0].2), (6, 1));
    }

    #[test]
    fn a_short_daemon_list_says_so() {
        assert_eq!(ClusterDaemons::default().gap(), None);
        let cut = ClusterDaemons { truncated: true, ..Default::default() };
        assert_eq!(cut.gap().as_deref(), Some("showing the first 100 — more exist"));
        let failed = ClusterDaemons {
            errors: vec!["a: denied".to_string(), "b: denied".to_string()],
            ..Default::default()
        };
        assert_eq!(failed.gap().as_deref(), Some("2 not described — a: denied"));
    }

    #[test]
    fn a_denied_daemon_list_warns_once_not_per_cluster() {
        let f = |c: &str, e: &str| (c.to_string(), e.to_string());
        let warnings = daemon_failure_warnings(&[f("a", "denied"), f("b", "throttled"), f("c", "denied")]);
        assert_eq!(warnings, ["daemons in 2 clusters: denied", "daemons in b: throttled"]);
    }

    fn service(desired: i32, running: i32, rollout: Option<DeploymentRolloutState>) -> EcsServiceInfo {
        let mut primary = Deployment::builder().status("PRIMARY");
        if let Some(r) = rollout {
            primary = primary.rollout_state(r);
        }
        EcsServiceInfo::from_sdk(
            &Service::builder()
                .service_name("svc")
                .status("ACTIVE")
                .desired_count(desired)
                .running_count(running)
                .deployments(primary.build())
                .build(),
        )
    }

    #[test]
    fn scaled_to_zero_service_reads_idle_not_healthy() {
        let s = service(0, 0, Some(DeploymentRolloutState::Completed));
        assert_eq!(s.state(), ResourceState::Idle);
        assert_eq!(s.state_label(), "scaled to 0");
        assert_ne!(theme::state_indicator(&s.state()).0, "●");
    }

    #[test]
    fn rollout_health_outranks_scaled_to_zero() {
        let failed = service(0, 0, Some(DeploymentRolloutState::Failed));
        assert_eq!(failed.state(), ResourceState::Unavailable);
        assert_eq!(failed.state_label(), "rollout failed");
        let rolling = service(0, 0, Some(DeploymentRolloutState::InProgress));
        assert_eq!(rolling.state(), ResourceState::Pending);
        assert_eq!(rolling.state_label(), "rollout in progress");
    }

    #[test]
    fn running_service_stays_available() {
        let s = service(2, 2, Some(DeploymentRolloutState::Completed));
        assert_eq!(s.state(), ResourceState::Available);
        assert_eq!(s.state_label(), "active");
    }

    #[test]
    fn inactive_service_at_zero_keeps_its_status() {
        let s = EcsServiceInfo::from_sdk(&Service::builder().status("INACTIVE").build());
        assert_eq!(s.state(), ResourceState::Unavailable);
        assert_eq!(s.state_label(), "inactive");
    }

    #[test]
    fn service_connect_comes_from_the_primary_deployment() {
        use aws_sdk_ecs::types::{ServiceConnectClientAlias, ServiceConnectConfiguration, ServiceConnectService};
        let sc = ServiceConnectConfiguration::builder()
            .enabled(true)
            .namespace("arn:aws:servicediscovery:us-east-1:1:namespace/ns-abc")
            .services(
                ServiceConnectService::builder()
                    .port_name("http")
                    .discovery_name("orders")
                    .client_aliases(ServiceConnectClientAlias::builder().port(80).dns_name("orders.local").build().unwrap())
                    .build()
                    .unwrap(),
            )
            .build();
        let s = EcsServiceInfo::from_sdk(
            &Service::builder()
                .deployments(Deployment::builder().status("ACTIVE").build())
                .deployments(Deployment::builder().status("PRIMARY").service_connect_configuration(sc).build())
                .build(),
        );
        let c = s.service_connect.expect("primary deployment's config");
        assert_eq!(c.namespace.as_deref(), Some("ns-abc"));
        assert_eq!(c.services, vec![("http".to_string(), Some("orders".to_string()), vec!["orders.local:80".to_string()])]);
        // Off → no section at all.
        assert!(service(1, 1, None).service_connect.is_none());
    }

    #[test]
    fn container_instance_reads_capacity_agent_and_versions() {
        use aws_sdk_ecs::types::{ContainerInstance, Resource, VersionInfo};
        let res = |n: &str, v: i32| Resource::builder().name(n).r#type("INTEGER").integer_value(v).build();
        let ci = ContainerInstance::builder()
            .container_instance_arn("arn:aws:ecs:us-east-1:1:container-instance/c/abc123")
            .ec2_instance_id("i-0abc")
            .status("DRAINING")
            .agent_connected(false)
            .running_tasks_count(3)
            .registered_resources(res("CPU", 2048))
            .registered_resources(res("MEMORY", 3926))
            .remaining_resources(res("CPU", 512))
            .remaining_resources(res("MEMORY", 1000))
            .version_info(VersionInfo::builder().agent_version("1.80.0").docker_version("DockerVersion: 25.0.3").build())
            .build();
        let i = EcsContainerInstance::from_sdk(&ci);
        assert_eq!(i.short_id(), "abc123");
        assert_eq!(i.ec2_instance_id.as_deref(), Some("i-0abc"));
        assert_eq!((i.cpu_registered, i.cpu_remaining), (Some(2048), Some(512)));
        assert_eq!((i.memory_registered, i.memory_remaining), (Some(3926), Some(1000)));
        assert_eq!(i.agent_version.as_deref(), Some("1.80.0"));
        assert!(!i.agent_connected);
    }

    #[test]
    fn container_instances_sort_broken_agents_then_draining_first() {
        let mk = |arn: &str, connected: bool, status: &str| EcsContainerInstance {
            arn: arn.into(),
            ec2_instance_id: Some(arn.into()),
            status: status.into(),
            status_reason: None,
            agent_connected: connected,
            running_tasks: 0,
            pending_tasks: 0,
            agent_version: None,
            docker_version: None,
            capacity_provider: None,
            agent_update_status: None,
            health: None,
            registered_secs: None,
            cpu_registered: None,
            cpu_remaining: None,
            memory_registered: None,
            memory_remaining: None,
        };
        let mut v = vec![mk("a", true, "ACTIVE"), mk("b", true, "DRAINING"), mk("c", false, "ACTIVE")];
        sort_container_instances(&mut v);
        let order: Vec<&str> = v.iter().map(|i| i.arn.as_str()).collect();
        assert_eq!(order, ["c", "b", "a"]);
    }

    #[test]
    fn service_deployment_reads_rollback_and_breaker() {
        use aws_sdk_ecs::types::{
            Rollback, ServiceDeployment, ServiceDeploymentCircuitBreaker, ServiceDeploymentRollbackMonitorsStatus,
            ServiceDeploymentStatus, ServiceRevisionSummary,
        };
        let d = ServiceDeployment::builder()
            .service_deployment_arn("arn:d/1")
            .status(ServiceDeploymentStatus::RollbackSuccessful)
            .status_reason("breaker")
            .target_service_revision(ServiceRevisionSummary::builder().arn("arn:rev/2").requested_task_count(2).build())
            .rollback(Rollback::builder().reason("Circuit breaker triggered").service_revision_arn("arn:rev/1").build())
            .deployment_circuit_breaker(
                ServiceDeploymentCircuitBreaker::builder()
                    .status(ServiceDeploymentRollbackMonitorsStatus::Triggered)
                    .failure_count(10)
                    .threshold(10)
                    .build(),
            )
            .build();
        let x = EcsServiceDeployment::from_sdk(&d);
        assert_eq!(x.status, "ROLLBACK_SUCCESSFUL");
        assert_eq!(x.requested, 2);
        assert_eq!(x.rollback, Some((Some("Circuit breaker triggered".into()), Some("arn:rev/1".into()))));
        assert_eq!(x.circuit_breaker.as_deref(), Some("TRIGGERED · 10/10 failed tasks"));
    }
}
