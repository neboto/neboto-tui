use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_elasticache::Client as ElastiCacheClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// ElastiCache service — single-list of *logical caches*: Redis OSS / Valkey
/// replication groups and standalone Memcached (or legacy single-node Redis)
/// cache clusters. Both shapes collapse into one `ElastiCacheCluster` row with a
/// split detail pane (Details / Nodes / Network / Tags). Tags need a separate
/// `ListTagsForResource` call, so they're the one lazy section; `m` charts the
/// `AWS/ElastiCache` engine/memory/connection metrics for the primary node.
pub struct ElastiCacheService {
    client: ElastiCacheClient,
}

impl ElastiCacheService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.elasticache_client(),
        }
    }
}

#[async_trait]
impl AwsService for ElastiCacheService {
    fn service_type(&self) -> ServiceType {
        ServiceType::ElastiCache
    }

    fn name(&self) -> &str {
        "ElastiCache"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::ElastiCache)
            .await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        // Phase 1: every cache cluster (node-level info included). This is both
        // the source of standalone Memcached rows AND the enrichment map for
        // replication-group rows (engine/version/subnet group/params/SGs live on
        // the member cache clusters, not on the replication group itself).
        let mut clusters: Vec<aws_sdk_elasticache::types::CacheCluster> = Vec::new();
        let mut paginator = self
            .client
            .describe_cache_clusters()
            .show_cache_node_info(true)
            .into_paginator()
            .items()
            .send();
        while let Some(item) = paginator.next().await {
            match item {
                Ok(cc) => clusters.push(cc),
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!(
                            "Failed to list ElastiCache clusters: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    return Ok(());
                }
            }
        }

        let cluster_map: HashMap<String, aws_sdk_elasticache::types::CacheCluster> = clusters
            .iter()
            .filter_map(|c| c.cache_cluster_id().map(|id| (id.to_string(), c.clone())))
            .collect();

        let mut total = 0usize;

        // Phase 2: replication groups (Redis OSS / Valkey caches).
        let mut rg_paginator = self
            .client
            .describe_replication_groups()
            .into_paginator()
            .items()
            .send();
        let mut rg_batch: Vec<Box<dyn Resource>> = Vec::new();
        while let Some(item) = rg_paginator.next().await {
            match item {
                Ok(rg) => {
                    rg_batch.push(Box::new(ElastiCacheCluster::from_replication_group(
                        &rg,
                        &cluster_map,
                    )) as Box<dyn Resource>);
                }
                Err(e) => {
                    // Replication groups are optional (a pure-Memcached account
                    // has none, and the permission may be missing); don't abort
                    // the whole load over it.
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!(
                            "replication groups: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    break;
                }
            }
        }
        if !rg_batch.is_empty() {
            total += rg_batch.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: rg_batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // Phase 3: standalone cache clusters (Memcached / legacy single-node
        // Redis) — those not owned by a replication group.
        let standalone: Vec<Box<dyn Resource>> = clusters
            .iter()
            .filter(|c| c.replication_group_id().is_none())
            .map(|c| Box::new(ElastiCacheCluster::from_cache_cluster(c)) as Box<dyn Resource>)
            .collect();
        if !standalone.is_empty() {
            total += standalone.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: standalone,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // Phase 4: serverless caches. A separate API with its own shape (no
        // nodes; usage limits instead of a node type), so its own row type.
        let mut serverless: Vec<Box<dyn Resource>> = Vec::new();
        let mut sl_paginator = self
            .client
            .describe_serverless_caches()
            .into_paginator()
            .items()
            .send();
        while let Some(item) = sl_paginator.next().await {
            match item {
                Ok(c) => {
                    serverless.push(Box::new(ElastiCacheServerless::from_sdk(&c)) as Box<dyn Resource>);
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!(
                            "serverless caches: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    break;
                }
            }
        }
        if !serverless.is_empty() {
            total += serverless.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: serverless,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // Phases 5+: the lists behind the other sub-tabs. Every one is optional
        // (a role without the permission, or a region without Global Datastore,
        // must not drop the caches above), so a failure warns and the load goes on.
        macro_rules! phase {
            ($label:expr, $pager:expr, $out:ident, $map:expr) => {{
                let mut pager = $pager;
                while let Some(item) = pager.next().await {
                    match item {
                        Ok(v) => $out.push($map(&v)),
                        Err(e) => {
                            let _ = event_tx.send(Event::ResourceLoadWarning {
                                service: service_type,
                                warning: format!(
                                    "{}: {}",
                                    $label,
                                    crate::error::sdk_error_message(&e)
                                ),
                            });
                            break;
                        }
                    }
                }
            }};
        }
        let send_batch = |batch: Vec<Box<dyn Resource>>, total: &mut usize| {
            if batch.is_empty() {
                return;
            }
            *total += batch.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: *total,
                    total_count: None,
                    status_message: None,
                },
            });
        };

        // Backups: node-based snapshots and serverless snapshots, one list.
        let mut snaps: Vec<ElastiCacheSnapshot> = Vec::new();
        phase!(
            "snapshots",
            self.client.describe_snapshots().into_paginator().items().send(),
            snaps,
            ElastiCacheSnapshot::from_node
        );
        phase!(
            "serverless snapshots",
            self.client.describe_serverless_cache_snapshots().into_paginator().items().send(),
            snaps,
            ElastiCacheSnapshot::from_serverless
        );
        snaps.sort_by_key(|s| std::cmp::Reverse(s.created_secs));
        send_batch(snaps.into_iter().map(|s| Box::new(s) as Box<dyn Resource>).collect(), &mut total);

        // Access control: users and user groups (never any password material).
        let mut users: Vec<ElastiCacheUser> = Vec::new();
        phase!(
            "users",
            self.client.describe_users().into_paginator().items().send(),
            users,
            ElastiCacheUser::from_sdk
        );
        let mut groups: Vec<ElastiCacheUserGroup> = Vec::new();
        phase!(
            "user groups",
            self.client.describe_user_groups().into_paginator().items().send(),
            groups,
            ElastiCacheUserGroup::from_sdk
        );
        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
        batch.extend(users.into_iter().map(|u| Box::new(u) as Box<dyn Resource>));
        batch.extend(groups.into_iter().map(|g| Box::new(g) as Box<dyn Resource>));
        send_batch(batch, &mut total);

        let mut subnet_groups: Vec<ElastiCacheSubnetGroup> = Vec::new();
        phase!(
            "subnet groups",
            self.client.describe_cache_subnet_groups().into_paginator().items().send(),
            subnet_groups,
            ElastiCacheSubnetGroup::from_sdk
        );
        send_batch(
            subnet_groups.into_iter().map(|g| Box::new(g) as Box<dyn Resource>).collect(),
            &mut total,
        );

        let mut param_groups: Vec<ElastiCacheParamGroup> = Vec::new();
        phase!(
            "parameter groups",
            self.client.describe_cache_parameter_groups().into_paginator().items().send(),
            param_groups,
            ElastiCacheParamGroup::from_sdk
        );
        send_batch(
            param_groups.into_iter().map(|g| Box::new(g) as Box<dyn Resource>).collect(),
            &mut total,
        );

        // Global Datastores. The API is region-agnostic but answers from the
        // current region; a region without the feature errors, which warns
        // like any other optional phase.
        // Global Datastores: silent on failure, unlike the phases above.
        // The feature isn't offered in every region, and a warning there would
        // sit on every load; the tab's empty state explains it instead.
        let mut globals: Vec<ElastiCacheGlobal> = Vec::new();
        let mut gpager = self
            .client
            .describe_global_replication_groups()
            .show_member_info(true)
            .into_paginator()
            .items()
            .send();
        while let Some(item) = gpager.next().await {
            match item {
                Ok(g) => globals.push(ElastiCacheGlobal::from_sdk(&g)),
                Err(_) => break,
            }
        }
        send_batch(
            globals.into_iter().map(|g| Box::new(g) as Box<dyn Resource>).collect(),
            &mut total,
        );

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

// ── Resource ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum CacheKind {
    ReplicationGroup,
    CacheCluster,
}

#[derive(Debug, Clone)]
pub struct ElastiCacheNode {
    pub cache_cluster_id: String,
    pub node_id: String,
    pub role: Option<String>, // primary / replica (replication groups)
    pub status: String,
    pub az: Option<String>,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ElastiCacheCluster {
    pub id: String,
    pub name: String,
    pub kind: CacheKind,
    pub engine: String,
    pub engine_version: String,
    pub status: String,
    pub node_type: String,
    pub num_nodes: i32,
    pub cluster_mode_enabled: bool,
    pub multi_az: Option<String>,
    pub automatic_failover: Option<String>,
    pub endpoint: Option<String>,
    pub reader_endpoint: Option<String>,
    pub at_rest_encryption: bool,
    pub transit_encryption: bool,
    pub auth_token_enabled: bool,
    pub kms_key_id: Option<String>,
    pub subnet_group: Option<String>,
    pub parameter_group: Option<String>,
    pub security_group_ids: Vec<String>,
    pub maintenance_window: Option<String>,
    pub snapshot_retention: Option<i32>,
    pub created: Option<String>,
    pub arn: String,
    pub description: Option<String>,
    /// The `CacheClusterId` CloudWatch dimension to chart (the primary node).
    pub metric_cache_cluster_id: Option<String>,
    pub nodes: Vec<ElastiCacheNode>,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheCluster {
    pub fn from_replication_group(
        rg: &aws_sdk_elasticache::types::ReplicationGroup,
        cluster_map: &HashMap<String, aws_sdk_elasticache::types::CacheCluster>,
    ) -> Self {
        let id = rg.replication_group_id().unwrap_or_default().to_string();
        let cluster_mode_enabled = rg.cluster_enabled().unwrap_or(false);

        // Flatten node groups into a node list; remember the primary node's
        // cache-cluster id for metrics + enrichment from the member describe.
        let mut nodes = Vec::new();
        let mut primary_cc_id: Option<String> = None;
        let mut endpoint = None;
        let mut reader_endpoint = None;
        for ng in rg.node_groups() {
            if endpoint.is_none() {
                endpoint = fmt_endpoint(ng.primary_endpoint());
            }
            if reader_endpoint.is_none() {
                reader_endpoint = fmt_endpoint(ng.reader_endpoint());
            }
            for m in ng.node_group_members() {
                let role = m.current_role().map(|s| s.to_string());
                let cc_id = m.cache_cluster_id().unwrap_or_default().to_string();
                if primary_cc_id.is_none()
                    && role.as_deref().map(|r| r.eq_ignore_ascii_case("primary")) == Some(true)
                {
                    primary_cc_id = Some(cc_id.clone());
                }
                nodes.push(ElastiCacheNode {
                    cache_cluster_id: cc_id,
                    node_id: m.cache_node_id().unwrap_or_default().to_string(),
                    role,
                    status: String::new(),
                    az: m.preferred_availability_zone().map(|s| s.to_string()),
                    endpoint: fmt_endpoint(m.read_endpoint()),
                });
            }
        }
        // Cluster-mode-enabled groups expose a single configuration endpoint.
        if cluster_mode_enabled {
            if let Some(cfg) = fmt_endpoint(rg.configuration_endpoint()) {
                endpoint = Some(cfg);
            }
        }
        let metric_cache_cluster_id = primary_cc_id
            .clone()
            .or_else(|| nodes.first().map(|n| n.cache_cluster_id.clone()))
            .or_else(|| rg.member_clusters().first().map(|s| s.to_string()));

        // Enrich from the primary member cache cluster (engine, network).
        let member = primary_cc_id
            .as_deref()
            .or_else(|| rg.member_clusters().first().map(|s| s.as_str()))
            .and_then(|cc| cluster_map.get(cc));

        let engine = member
            .and_then(|m| m.engine())
            .unwrap_or("redis")
            .to_string();
        let engine_version = member
            .and_then(|m| m.engine_version())
            .unwrap_or_default()
            .to_string();
        let (subnet_group, parameter_group, security_group_ids, maintenance_window, created) =
            match member {
                Some(m) => (
                    m.cache_subnet_group_name().map(|s| s.to_string()),
                    m.cache_parameter_group()
                        .and_then(|p| p.cache_parameter_group_name())
                        .map(|s| s.to_string()),
                    m.security_groups()
                        .iter()
                        .filter_map(|sg| sg.security_group_id().map(|s| s.to_string()))
                        .collect(),
                    m.preferred_maintenance_window().map(|s| s.to_string()),
                    m.cache_cluster_create_time()
                        .map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs())),
                ),
                None => (None, None, Vec::new(), None, None),
            };

        Self {
            name: id.clone(),
            id,
            kind: CacheKind::ReplicationGroup,
            engine,
            engine_version,
            status: rg.status().unwrap_or_default().to_string(),
            node_type: rg.cache_node_type().unwrap_or_default().to_string(),
            num_nodes: rg.member_clusters().len() as i32,
            cluster_mode_enabled,
            multi_az: rg.multi_az().map(|m| m.as_str().to_string()),
            automatic_failover: rg.automatic_failover().map(|a| a.as_str().to_string()),
            endpoint,
            reader_endpoint,
            at_rest_encryption: rg.at_rest_encryption_enabled().unwrap_or(false),
            transit_encryption: rg.transit_encryption_enabled().unwrap_or(false),
            auth_token_enabled: rg.auth_token_enabled().unwrap_or(false),
            kms_key_id: rg.kms_key_id().map(|s| s.to_string()),
            subnet_group,
            parameter_group,
            security_group_ids,
            maintenance_window,
            snapshot_retention: rg.snapshot_retention_limit(),
            created,
            arn: rg.arn().unwrap_or_default().to_string(),
            description: rg
                .description()
                .filter(|d| !d.is_empty() && *d != " ")
                .map(|s| s.to_string()),
            metric_cache_cluster_id,
            nodes,
            tags: HashMap::new(),
        }
    }

    pub fn from_cache_cluster(cc: &aws_sdk_elasticache::types::CacheCluster) -> Self {
        let id = cc.cache_cluster_id().unwrap_or_default().to_string();

        let nodes: Vec<ElastiCacheNode> = cc
            .cache_nodes()
            .iter()
            .map(|n| ElastiCacheNode {
                cache_cluster_id: id.clone(),
                node_id: n.cache_node_id().unwrap_or_default().to_string(),
                role: None,
                status: n.cache_node_status().unwrap_or_default().to_string(),
                az: n.customer_availability_zone().map(|s| s.to_string()),
                endpoint: fmt_endpoint(n.endpoint()),
            })
            .collect();

        // Memcached exposes a configuration endpoint; single-node Redis exposes
        // its node endpoint.
        let endpoint = fmt_endpoint(cc.configuration_endpoint())
            .or_else(|| nodes.first().and_then(|n| n.endpoint.clone()));

        Self {
            name: id.clone(),
            id: id.clone(),
            kind: CacheKind::CacheCluster,
            engine: cc.engine().unwrap_or_default().to_string(),
            engine_version: cc.engine_version().unwrap_or_default().to_string(),
            status: cc.cache_cluster_status().unwrap_or_default().to_string(),
            node_type: cc.cache_node_type().unwrap_or_default().to_string(),
            num_nodes: cc.num_cache_nodes().unwrap_or(0),
            cluster_mode_enabled: false,
            multi_az: None,
            automatic_failover: None,
            endpoint,
            reader_endpoint: None,
            at_rest_encryption: cc.at_rest_encryption_enabled().unwrap_or(false),
            transit_encryption: cc.transit_encryption_enabled().unwrap_or(false),
            auth_token_enabled: cc.auth_token_enabled().unwrap_or(false),
            kms_key_id: None,
            subnet_group: cc.cache_subnet_group_name().map(|s| s.to_string()),
            parameter_group: cc
                .cache_parameter_group()
                .and_then(|p| p.cache_parameter_group_name())
                .map(|s| s.to_string()),
            security_group_ids: cc
                .security_groups()
                .iter()
                .filter_map(|sg| sg.security_group_id().map(|s| s.to_string()))
                .collect(),
            maintenance_window: cc.preferred_maintenance_window().map(|s| s.to_string()),
            snapshot_retention: cc.snapshot_retention_limit(),
            created: cc
                .cache_cluster_create_time()
                .map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs())),
            arn: cc.arn().unwrap_or_default().to_string(),
            description: None,
            metric_cache_cluster_id: Some(id),
            nodes,
            tags: HashMap::new(),
        }
    }

    /// "Valkey 7.2 (cluster mode enabled)" — engine + version + mode summary.
    pub fn engine_summary(&self) -> String {
        let mut s = self.engine.clone();
        if !self.engine_version.is_empty() {
            s.push(' ');
            s.push_str(&self.engine_version);
        }
        if self.kind == CacheKind::ReplicationGroup {
            s.push_str(if self.cluster_mode_enabled {
                " (cluster mode enabled)"
            } else {
                " (cluster mode disabled)"
            });
        }
        s
    }
}

crate::sections! {
    pub enum ElastiCacheDetailSection,
    pub static ELASTICACHE_SECTIONS = [
        Overview "Overview",
        Nodes "Nodes",
        Network "Network",
        Updates "Updates" => crate::app::App::trigger_elasticache_updates_load,
        Events "Events" => crate::app::App::trigger_elasticache_events_load,
        Tags "Tags" => crate::app::App::trigger_elasticache_tags_load,
    ]
}

impl Resource for ElastiCacheCluster {
    fn security_group_ids(&self) -> Vec<String> {
        self.security_group_ids.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "ElastiCache Cluster"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Available,
            "creating" => ResourceState::Creating,
            "modifying" | "snapshotting" | "rebooting cache cluster nodes" => ResourceState::Pending,
            "deleting" | "deleted" => ResourceState::Deleting,
            "create-failed" | "incompatible-network" | "restore-failed" => {
                ResourceState::Unavailable
            }
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.name, self.id, self.engine, self.node_type, self.arn,
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Engine".to_string(), self.engine_summary()),
            ("Status".to_string(), self.status.clone()),
            ("Node Type".to_string(), self.node_type.clone()),
            ("Nodes".to_string(), self.num_nodes.to_string()),
            (
                "Endpoint".to_string(),
                self.endpoint.clone().unwrap_or_else(|| "—".to_string()),
            ),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        let tab = match (self.kind.clone(), self.engine.as_str()) {
            (CacheKind::CacheCluster, "memcached") => "memcached",
            _ => "redis",
        };
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/{}/{}",
            region, region, tab, self.id
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Serverless caches ─────────────────────────────────────────────────────────

/// A serverless cache (`DescribeServerlessCaches`). No nodes or node type:
/// capacity is the usage limits (data storage and ECPU/s), and AWS places it
/// across the subnets it was given. Always encrypted at rest and in transit.
#[derive(Debug, Clone)]
pub struct ElastiCacheServerless {
    pub name: String,
    pub arn: String,
    pub description: String,
    pub status: String,
    pub engine: String,
    pub major_engine_version: String,
    pub full_engine_version: String,
    pub created: String,
    /// "1–10 GB", "up to 10 GB"; empty when unlimited.
    pub data_storage_limit: String,
    /// "1000–5000 ECPU/s"; empty when unlimited.
    pub ecpu_limit: String,
    pub endpoint: Option<String>,
    pub reader_endpoint: Option<String>,
    /// `vpc` or `public`.
    pub connection_type: String,
    pub network_type: String,
    pub security_group_ids: Vec<String>,
    pub subnet_ids: Vec<String>,
    pub user_group_id: String,
    /// `sse-elasticache` or `sse-kms`.
    pub storage_encryption: String,
    pub kms_key_id: String,
    pub snapshot_retention: Option<i32>,
    pub daily_snapshot_time: String,
    /// (status, cutover mode, migration endpoint) while a migration is on.
    pub migration: Option<(String, String, String)>,
    /// (type, status), e.g. ("dynamodb", "enabled").
    pub integrations: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheServerless {
    pub fn from_sdk(c: &aws_sdk_elasticache::types::ServerlessCache) -> Self {
        let s = |v: Option<&str>| v.unwrap_or_default().to_string();
        let limits = c.cache_usage_limits();
        let data_storage_limit = limits
            .and_then(|l| l.data_storage())
            .map(|d| {
                let unit = d.unit().map(|u| u.as_str().to_string()).unwrap_or_else(|| "GB".to_string());
                fmt_range(d.minimum(), d.maximum(), &unit)
            })
            .unwrap_or_default();
        let ecpu_limit = limits
            .and_then(|l| l.ecpu_per_second())
            .map(|e| fmt_range(e.minimum(), e.maximum(), "ECPU/s"))
            .unwrap_or_default();
        Self {
            name: s(c.serverless_cache_name()),
            arn: s(c.arn()),
            description: s(c.description()).trim().to_string(),
            status: s(c.status()),
            engine: s(c.engine()),
            major_engine_version: s(c.major_engine_version()),
            full_engine_version: s(c.full_engine_version()),
            created: c
                .create_time()
                .map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs()))
                .unwrap_or_default(),
            data_storage_limit,
            ecpu_limit,
            endpoint: fmt_endpoint(c.endpoint()),
            reader_endpoint: fmt_endpoint(c.reader_endpoint()),
            connection_type: c.connection_type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            network_type: c.network_type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            security_group_ids: c.security_group_ids().to_vec(),
            subnet_ids: c.subnet_ids().to_vec(),
            user_group_id: s(c.user_group_id()),
            storage_encryption: c
                .storage_encryption_type()
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            kms_key_id: s(c.kms_key_id()),
            snapshot_retention: c.snapshot_retention_limit(),
            daily_snapshot_time: s(c.daily_snapshot_time()),
            migration: c.migration().map(|m| {
                (
                    s(m.status()),
                    s(m.cutover_mode()),
                    fmt_endpoint(m.migration_endpoint()).unwrap_or_default(),
                )
            }),
            integrations: c
                .integrations()
                .iter()
                .map(|i| {
                    (
                        i.integration_type().map(|t| t.as_str().to_string()).unwrap_or_default(),
                        i.status().map(|t| t.as_str().to_string()).unwrap_or_default(),
                    )
                })
                .collect(),
            tags: HashMap::new(),
        }
    }

    /// "Valkey 8 (serverless)", with the full version when AWS gives one.
    pub fn engine_summary(&self) -> String {
        let version = if self.full_engine_version.is_empty() {
            &self.major_engine_version
        } else {
            &self.full_engine_version
        };
        let mut s = self.engine.clone();
        if !version.is_empty() {
            s.push(' ');
            s.push_str(version);
        }
        s.push_str(" (serverless)");
        s
    }

    pub fn is_public(&self) -> bool {
        self.connection_type.eq_ignore_ascii_case("public")
    }
}

/// "1–10 GB", "up to 10 GB", "at least 1 GB"; empty when neither bound is set.
fn fmt_range(min: Option<i32>, max: Option<i32>, unit: &str) -> String {
    match (min, max) {
        (Some(lo), Some(hi)) => format!("{}–{} {}", lo, hi, unit),
        (None, Some(hi)) => format!("up to {} {}", hi, unit),
        (Some(lo), None) => format!("at least {} {}", lo, unit),
        (None, None) => String::new(),
    }
}

crate::sections! {
    pub enum ElastiCacheServerlessDetailSection,
    pub static ELASTICACHE_SERVERLESS_SECTIONS = [
        Overview "Overview",
        Network "Network",
        Snapshots "Snapshots" => crate::app::App::trigger_elasticache_serverless_snapshots_load,
        Events "Events" => crate::app::App::trigger_elasticache_events_load,
        Tags "Tags" => crate::app::App::trigger_elasticache_tags_load,
    ]
}

impl Resource for ElastiCacheServerless {
    fn security_group_ids(&self) -> Vec<String> {
        self.security_group_ids.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_SERVERLESS_SECTIONS)
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "ElastiCache Serverless Cache"
    }

    fn list_summary(&self) -> Option<String> {
        Some(format!("{} serverless", self.engine))
    }

    fn state(&self) -> ResourceState {
        match self.status.to_ascii_lowercase().as_str() {
            "available" => ResourceState::Available,
            "creating" => ResourceState::Creating,
            "modifying" => ResourceState::Pending,
            "deleting" => ResourceState::Deleting,
            "create-failed" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!("{} {} serverless {}", self.name, self.engine, self.arn)
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Engine".to_string(), self.engine_summary()),
            ("Status".to_string(), self.status.clone()),
            (
                "Endpoint".to_string(),
                self.endpoint.clone().unwrap_or_else(|| "—".to_string()),
            ),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/serverless/{}",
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

/// One serverless cache snapshot (`DescribeServerlessCacheSnapshots`).
#[derive(Debug, Clone)]
pub struct ServerlessSnapshot {
    pub name: String,
    /// `automated` or `manual`.
    pub snapshot_type: String,
    pub status: String,
    pub created: String,
    pub created_secs: i64,
    pub expires: String,
    /// Bytes, as AWS returns it (a string).
    pub size_bytes: String,
}

/// Newest first; the Snapshots section shows this many.
pub const SERVERLESS_SNAPSHOT_CAP: usize = 50;

pub async fn fetch_serverless_snapshots(
    client: ElastiCacheClient,
    cache_name: String,
) -> Result<Vec<ServerlessSnapshot>> {
    let mut out = Vec::new();
    let mut pages = client
        .describe_serverless_cache_snapshots()
        .serverless_cache_name(&cache_name)
        .into_paginator()
        .items()
        .send();
    while let Some(item) = pages.next().await {
        let snap =
            item.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        let fmt = |t: Option<&aws_smithy_types::DateTime>| {
            t.map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs()))
                .unwrap_or_default()
        };
        out.push(ServerlessSnapshot {
            name: snap.serverless_cache_snapshot_name().unwrap_or_default().to_string(),
            snapshot_type: snap.snapshot_type().unwrap_or_default().to_string(),
            status: snap.status().unwrap_or_default().to_string(),
            created: fmt(snap.create_time()),
            created_secs: snap.create_time().map(|t| t.secs()).unwrap_or(0),
            expires: fmt(snap.expiry_time()),
            size_bytes: snap.bytes_used_for_cache().unwrap_or_default().to_string(),
        });
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.created_secs));
    Ok(out)
}

fn fmt_dt(t: Option<&aws_smithy_types::DateTime>) -> String {
    t.map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs()))
        .unwrap_or_default()
}

/// A lower-cased status mapped onto the coarse state; shared by the row types
/// whose API words are `creating` / `modifying` / `deleting` / `active`.
fn lifecycle_state(status: &str) -> ResourceState {
    match status.to_ascii_lowercase().as_str() {
        "available" | "active" => ResourceState::Available,
        "creating" => ResourceState::Creating,
        "modifying" | "updating" | "copying" | "restoring" | "exporting" => ResourceState::Pending,
        "deleting" => ResourceState::Deleting,
        "failed" | "create-failed" => ResourceState::Unavailable,
        other => ResourceState::Unknown(other.to_string()),
    }
}

// ── Backups (node-based and serverless snapshots, one list) ───────────────────

/// One snapshot: a node-based cache's (`DescribeSnapshots`) or a serverless
/// cache's (`DescribeServerlessCacheSnapshots`). The two APIs differ a lot, so
/// the fields only one side has are optional/empty.
#[derive(Debug, Clone)]
pub struct ElastiCacheSnapshot {
    pub name: String,
    pub serverless: bool,
    /// The replication group, cache cluster or serverless cache it was taken from.
    pub source_cache: String,
    pub status: String,
    /// `automated` or `manual`.
    pub snapshot_type: String,
    pub engine: String,
    pub engine_version: String,
    pub created: String,
    pub created_secs: i64,
    pub expires: String,
    /// Bytes, as AWS returns it (serverless only).
    pub size_bytes: String,
    pub arn: String,
    pub kms_key_id: String,
    pub node_type: String,
    pub num_nodes: Option<i32>,
    pub num_shards: Option<i32>,
    pub port: Option<i32>,
    pub subnet_group: String,
    pub parameter_group: String,
    pub vpc_id: String,
    pub retention: Option<i32>,
    pub snapshot_window: String,
    pub automatic_failover: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheSnapshot {
    pub fn from_node(s: &aws_sdk_elasticache::types::Snapshot) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        // The snapshot has no create time of its own; its node snapshots do.
        let created_at = s.node_snapshots().iter().filter_map(|n| n.snapshot_create_time()).max();
        let source = s
            .replication_group_id()
            .or_else(|| s.cache_cluster_id())
            .unwrap_or_default()
            .to_string();
        Self {
            name: st(s.snapshot_name()),
            serverless: false,
            source_cache: source,
            status: st(s.snapshot_status()),
            snapshot_type: st(s.snapshot_source()),
            engine: st(s.engine()),
            engine_version: st(s.engine_version()),
            created: fmt_dt(created_at),
            created_secs: created_at.map(|t| t.secs()).unwrap_or(0),
            expires: String::new(),
            size_bytes: String::new(),
            arn: st(s.arn()),
            kms_key_id: st(s.kms_key_id()),
            node_type: st(s.cache_node_type()),
            num_nodes: s.num_cache_nodes(),
            num_shards: s.num_node_groups(),
            port: s.port(),
            subnet_group: st(s.cache_subnet_group_name()),
            parameter_group: st(s.cache_parameter_group_name()),
            vpc_id: st(s.vpc_id()),
            retention: s.snapshot_retention_limit(),
            snapshot_window: st(s.snapshot_window()),
            automatic_failover: s.automatic_failover().map(|a| a.as_str().to_string()).unwrap_or_default(),
            tags: HashMap::new(),
        }
    }

    pub fn from_serverless(s: &aws_sdk_elasticache::types::ServerlessCacheSnapshot) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        let cfg = s.serverless_cache_configuration();
        let version = cfg.and_then(|c| c.major_engine_version());
        Self {
            name: st(s.serverless_cache_snapshot_name()),
            serverless: true,
            source_cache: st(cfg.and_then(|c| c.serverless_cache_name())),
            status: st(s.status()),
            snapshot_type: st(s.snapshot_type()),
            engine: st(cfg.and_then(|c| c.engine())),
            engine_version: st(version),
            created: fmt_dt(s.create_time()),
            created_secs: s.create_time().map(|t| t.secs()).unwrap_or(0),
            expires: fmt_dt(s.expiry_time()),
            size_bytes: st(s.bytes_used_for_cache()),
            arn: st(s.arn()),
            kms_key_id: st(s.kms_key_id()),
            node_type: String::new(),
            num_nodes: None,
            num_shards: None,
            port: None,
            subnet_group: String::new(),
            parameter_group: String::new(),
            vpc_id: String::new(),
            retention: None,
            snapshot_window: String::new(),
            automatic_failover: String::new(),
            tags: HashMap::new(),
        }
    }

    /// "node-based" / "serverless".
    pub fn kind_label(&self) -> &'static str {
        if self.serverless {
            "serverless"
        } else {
            "node-based"
        }
    }
}

crate::sections! {
    pub enum ElastiCacheSnapshotDetailSection,
    pub static ELASTICACHE_SNAPSHOT_SECTIONS = [
        Overview "Overview",
        Configuration "Configuration",
    ]
}

impl Resource for ElastiCacheSnapshot {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_SNAPSHOT_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "ElastiCache Snapshot"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {}", self.kind_label(), self.source_cache))
    }
    fn state(&self) -> ResourceState {
        lifecycle_state(&self.status)
    }
    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.name,
            self.source_cache,
            self.kind_label(),
            self.snapshot_type,
            self.engine
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Cache".to_string(), self.source_cache.clone()),
            ("Type".to_string(), self.kind_label().to_string()),
            ("Status".to_string(), self.status.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/snapshots",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── RBAC users ────────────────────────────────────────────────────────────────

/// An RBAC user (`DescribeUsers`). Passwords are never returned by the API;
/// only how many are set. The access string is the permission policy.
#[derive(Debug, Clone)]
pub struct ElastiCacheUser {
    pub id: String,
    pub name: String,
    pub status: String,
    pub engine: String,
    pub minimum_engine_version: String,
    pub access_string: String,
    /// `password`, `no-password` or `iam`.
    pub auth_type: String,
    pub password_count: Option<i32>,
    pub user_group_ids: Vec<String>,
    pub arn: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheUser {
    pub fn from_sdk(u: &aws_sdk_elasticache::types::User) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        Self {
            id: st(u.user_id()),
            name: st(u.user_name()),
            status: st(u.status()),
            engine: st(u.engine()),
            minimum_engine_version: st(u.minimum_engine_version()),
            access_string: st(u.access_string()),
            auth_type: u
                .authentication()
                .and_then(|a| a.r#type())
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            password_count: u.authentication().and_then(|a| a.password_count()),
            user_group_ids: u.user_group_ids().to_vec(),
            arn: st(u.arn()),
            tags: HashMap::new(),
        }
    }

    /// Whether the access string grants every key and every command.
    pub fn is_full_access(&self) -> bool {
        let tokens: Vec<&str> = self.access_string.split_whitespace().collect();
        tokens.contains(&"on") && tokens.contains(&"~*") && tokens.contains(&"+@all")
    }

    pub fn has_no_password(&self) -> bool {
        self.auth_type.eq_ignore_ascii_case("no-password")
    }
}

crate::sections! {
    pub enum ElastiCacheUserDetailSection,
    pub static ELASTICACHE_USER_SECTIONS = [
        Overview "Overview",
        Access "Access",
    ]
}

impl Resource for ElastiCacheUser {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_USER_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
    fn resource_type(&self) -> &str {
        "ElastiCache User"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("user · {}", self.auth_type))
    }
    fn state(&self) -> ResourceState {
        lifecycle_state(&self.status)
    }
    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} user {} {}", self.id, self.name, self.engine, self.arn)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("User ID".to_string(), self.id.clone()),
            ("User Name".to_string(), self.name.clone()),
            ("Authentication".to_string(), self.auth_type.clone()),
            ("Status".to_string(), self.status.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/users",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An RBAC user group (`DescribeUserGroups`): the unit a cache is attached to.
#[derive(Debug, Clone)]
pub struct ElastiCacheUserGroup {
    pub id: String,
    pub status: String,
    pub engine: String,
    pub minimum_engine_version: String,
    pub user_ids: Vec<String>,
    pub replication_groups: Vec<String>,
    pub serverless_caches: Vec<String>,
    pub pending_add: Vec<String>,
    pub pending_remove: Vec<String>,
    pub arn: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheUserGroup {
    pub fn from_sdk(g: &aws_sdk_elasticache::types::UserGroup) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        Self {
            id: st(g.user_group_id()),
            status: st(g.status()),
            engine: st(g.engine()),
            minimum_engine_version: st(g.minimum_engine_version()),
            user_ids: g.user_ids().to_vec(),
            replication_groups: g.replication_groups().to_vec(),
            serverless_caches: g.serverless_caches().to_vec(),
            pending_add: g
                .pending_changes()
                .map(|p| p.user_ids_to_add().to_vec())
                .unwrap_or_default(),
            pending_remove: g
                .pending_changes()
                .map(|p| p.user_ids_to_remove().to_vec())
                .unwrap_or_default(),
            arn: st(g.arn()),
            tags: HashMap::new(),
        }
    }

    /// Every cache attached to the group (replication groups, then serverless).
    pub fn caches(&self) -> impl Iterator<Item = &String> {
        self.replication_groups.iter().chain(self.serverless_caches.iter())
    }
}

crate::sections! {
    pub enum ElastiCacheUserGroupDetailSection,
    pub static ELASTICACHE_USER_GROUP_SECTIONS = [
        Overview "Overview",
        Users "Users",
        Caches "Caches",
    ]
}

impl Resource for ElastiCacheUserGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_USER_GROUP_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.id
    }
    fn resource_type(&self) -> &str {
        "ElastiCache User Group"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("user group · {} users", self.user_ids.len()))
    }
    fn state(&self) -> ResourceState {
        lifecycle_state(&self.status)
    }
    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} user group {} {}", self.id, self.engine, self.arn)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("User Group ID".to_string(), self.id.clone()),
            ("Engine".to_string(), self.engine.clone()),
            ("Users".to_string(), self.user_ids.len().to_string()),
            ("Status".to_string(), self.status.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/usergroups",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Subnet groups ─────────────────────────────────────────────────────────────

/// A cache subnet group (`DescribeCacheSubnetGroups`).
#[derive(Debug, Clone)]
pub struct ElastiCacheSubnetGroup {
    pub name: String,
    pub description: String,
    pub vpc_id: String,
    /// (subnet id, availability zone)
    pub subnets: Vec<(String, String)>,
    pub network_types: Vec<String>,
    pub arn: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheSubnetGroup {
    pub fn from_sdk(g: &aws_sdk_elasticache::types::CacheSubnetGroup) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        Self {
            name: st(g.cache_subnet_group_name()),
            description: st(g.cache_subnet_group_description()),
            vpc_id: st(g.vpc_id()),
            subnets: g
                .subnets()
                .iter()
                .map(|s| {
                    (
                        st(s.subnet_identifier()),
                        st(s.subnet_availability_zone().and_then(|z| z.name())),
                    )
                })
                .collect(),
            network_types: g.supported_network_types().iter().map(|n| n.as_str().to_string()).collect(),
            arn: st(g.arn()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ElastiCacheSubnetGroupDetailSection,
    pub static ELASTICACHE_SUBNET_GROUP_SECTIONS = [
        Overview "Overview",
        Subnets "Subnets",
    ]
}

impl Resource for ElastiCacheSubnetGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_SUBNET_GROUP_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "ElastiCache Subnet Group"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {} subnets", self.vpc_id, self.subnets.len()))
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.vpc_id, self.description)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("VPC".to_string(), self.vpc_id.clone()),
            ("Subnets".to_string(), self.subnets.len().to_string()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/subnet-groups",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Parameter groups ──────────────────────────────────────────────────────────

/// A cache parameter group (`DescribeCacheParameterGroups`). Its parameters
/// are a lazy section: only the ones changed from the default are fetched.
#[derive(Debug, Clone)]
pub struct ElastiCacheParamGroup {
    pub name: String,
    pub family: String,
    pub description: String,
    pub is_global: bool,
    pub arn: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheParamGroup {
    pub fn from_sdk(g: &aws_sdk_elasticache::types::CacheParameterGroup) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        Self {
            name: st(g.cache_parameter_group_name()),
            family: st(g.cache_parameter_group_family()),
            description: st(g.description()),
            is_global: g.is_global().unwrap_or(false),
            arn: st(g.arn()),
            tags: HashMap::new(),
        }
    }

    /// The engine's own group (`default.redis7`): not editable, no overrides.
    pub fn is_default(&self) -> bool {
        self.name.starts_with("default.")
    }
}

crate::sections! {
    pub enum ElastiCacheParamGroupDetailSection,
    pub static ELASTICACHE_PARAM_GROUP_SECTIONS = [
        Overview "Overview",
        Parameters "Parameters" => crate::app::App::trigger_elasticache_parameters_load,
    ]
}

impl Resource for ElastiCacheParamGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_PARAM_GROUP_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "ElastiCache Parameter Group"
    }
    fn list_summary(&self) -> Option<String> {
        Some(self.family.clone())
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.family, self.description)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Family".to_string(), self.family.clone()),
            ("Description".to_string(), self.description.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/parameter-groups",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One parameter changed from the engine default.
#[derive(Debug, Clone)]
pub struct ElastiCacheParameter {
    pub name: String,
    pub value: String,
    pub data_type: String,
    pub modifiable: bool,
    /// `immediate` or `requires-reboot`.
    pub change_type: String,
}

/// Most parameters shown for one group (a group rarely overrides this many).
pub const ELASTICACHE_PARAM_CAP: usize = 300;

/// The group's **non-default** parameters (`Source=user`), sorted by name.
/// Returns `(shown, total)` so the pane can say what the cap hid.
pub async fn fetch_elasticache_parameters(
    client: ElastiCacheClient,
    group: String,
) -> Result<(Vec<ElastiCacheParameter>, usize)> {
    let mut out = Vec::new();
    let mut pages = client
        .describe_cache_parameters()
        .cache_parameter_group_name(&group)
        .source("user")
        .into_paginator()
        .items()
        .send();
    while let Some(item) = pages.next().await {
        let p = item.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.push(ElastiCacheParameter {
            name: p.parameter_name().unwrap_or_default().to_string(),
            value: p.parameter_value().unwrap_or_default().to_string(),
            data_type: p.data_type().unwrap_or_default().to_string(),
            modifiable: p.is_modifiable().unwrap_or(false),
            change_type: p.change_type().map(|c| c.as_str().to_string()).unwrap_or_default(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    let total = out.len();
    out.truncate(ELASTICACHE_PARAM_CAP);
    Ok((out, total))
}

// ── Global Datastores ─────────────────────────────────────────────────────────

/// One regional replication group inside a Global Datastore.
#[derive(Debug, Clone)]
pub struct GlobalMember {
    pub replication_group_id: String,
    pub region: String,
    /// `PRIMARY` or `SECONDARY`.
    pub role: String,
    pub status: String,
    pub automatic_failover: String,
}

/// A Global Datastore (`DescribeGlobalReplicationGroups`).
#[derive(Debug, Clone)]
pub struct ElastiCacheGlobal {
    pub id: String,
    pub description: String,
    pub status: String,
    pub engine: String,
    pub engine_version: String,
    pub node_type: String,
    pub cluster_mode: bool,
    pub shards: usize,
    pub members: Vec<GlobalMember>,
    pub at_rest_encryption: bool,
    pub transit_encryption: bool,
    pub auth_token_enabled: bool,
    pub arn: String,
    pub tags: HashMap<String, String>,
}

impl ElastiCacheGlobal {
    pub fn from_sdk(g: &aws_sdk_elasticache::types::GlobalReplicationGroup) -> Self {
        let st = |v: Option<&str>| v.unwrap_or_default().to_string();
        Self {
            id: st(g.global_replication_group_id()),
            description: st(g.global_replication_group_description()).trim().to_string(),
            status: st(g.status()),
            engine: st(g.engine()),
            engine_version: st(g.engine_version()),
            node_type: st(g.cache_node_type()),
            cluster_mode: g.cluster_enabled().unwrap_or(false),
            shards: g.global_node_groups().len(),
            members: g
                .members()
                .iter()
                .map(|m| GlobalMember {
                    replication_group_id: st(m.replication_group_id()),
                    region: st(m.replication_group_region()),
                    role: st(m.role()),
                    status: st(m.status()),
                    automatic_failover: m
                        .automatic_failover()
                        .map(|a| a.as_str().to_string())
                        .unwrap_or_default(),
                })
                .collect(),
            at_rest_encryption: g.at_rest_encryption_enabled().unwrap_or(false),
            transit_encryption: g.transit_encryption_enabled().unwrap_or(false),
            auth_token_enabled: g.auth_token_enabled().unwrap_or(false),
            arn: st(g.arn()),
            tags: HashMap::new(),
        }
    }

    pub fn primary(&self) -> Option<&GlobalMember> {
        self.members.iter().find(|m| m.role.eq_ignore_ascii_case("primary"))
    }
}

crate::sections! {
    pub enum ElastiCacheGlobalDetailSection,
    pub static ELASTICACHE_GLOBAL_SECTIONS = [
        Overview "Overview",
        Members "Members",
    ]
}

impl Resource for ElastiCacheGlobal {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ELASTICACHE_GLOBAL_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.id
    }
    fn resource_type(&self) -> &str {
        "ElastiCache Global Datastore"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {} regions", self.engine, self.members.len()))
    }
    fn state(&self) -> ResourceState {
        match self.status.to_ascii_lowercase().as_str() {
            "primary-only" | "no-secondary" => ResourceState::Available,
            _ => lifecycle_state(&self.status),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {} global datastore", self.id, self.description, self.engine)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.id.clone()),
            ("Engine".to_string(), format!("{} {}", self.engine, self.engine_version)),
            ("Members".to_string(), self.members.len().to_string()),
            ("Status".to_string(), self.status.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/elasticache/home?region={}#/global-datastores",
            region, region
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Events and pending updates (lazy sections on the cache panes) ─────────────

/// One `DescribeEvents` entry.
#[derive(Debug, Clone)]
pub struct ElastiCacheEvent {
    pub date: String,
    pub date_secs: i64,
    pub message: String,
}

/// Newest first; the Events section shows this many.
pub const ELASTICACHE_EVENT_CAP: usize = 50;

/// What `DescribeEvents` calls the source: a replication group, a standalone
/// cache cluster or a serverless cache.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventSource {
    ReplicationGroup,
    CacheCluster,
    ServerlessCache,
}

impl EventSource {
    /// Prefix of the lazy-map key, so a group and a cluster that share an id
    /// can't share a cached answer.
    pub fn key(self, id: &str) -> String {
        let p = match self {
            EventSource::ReplicationGroup => "rg",
            EventSource::CacheCluster => "cc",
            EventSource::ServerlessCache => "sl",
        };
        format!("{p}:{id}")
    }

    fn sdk(self) -> aws_sdk_elasticache::types::SourceType {
        use aws_sdk_elasticache::types::SourceType;
        match self {
            EventSource::ReplicationGroup => SourceType::ReplicationGroup,
            EventSource::CacheCluster => SourceType::CacheCluster,
            EventSource::ServerlessCache => SourceType::ServerlessCache,
        }
    }
}

/// The last 14 days (the API's maximum) of events for one cache, newest first.
pub async fn fetch_elasticache_events(
    client: ElastiCacheClient,
    source: EventSource,
    id: String,
) -> Result<Vec<ElastiCacheEvent>> {
    let mut out = Vec::new();
    let mut pages = client
        .describe_events()
        .source_type(source.sdk())
        .source_identifier(&id)
        .duration(14 * 24 * 60)
        .into_paginator()
        .items()
        .send();
    while let Some(item) = pages.next().await {
        let e = item.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.push(ElastiCacheEvent {
            date: fmt_dt(e.date()),
            date_secs: e.date().map(|t| t.secs()).unwrap_or(0),
            message: e.message().unwrap_or_default().to_string(),
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.date_secs));
    Ok(out)
}

/// One service update for a cache (`DescribeUpdateActions`).
#[derive(Debug, Clone)]
pub struct ElastiCacheUpdate {
    pub name: String,
    /// `not-applied`, `waiting-to-start`, `in-progress`, `complete`, …
    pub status: String,
    pub severity: String,
    /// `security-update` or `engine-update`.
    pub update_type: String,
    pub released: String,
    pub apply_by: String,
    pub nodes_updated: String,
    pub estimated_time: String,
}

impl ElastiCacheUpdate {
    /// Complete or not applicable: nothing left to do.
    pub fn is_settled(&self) -> bool {
        matches!(self.status.as_str(), "complete" | "not-applicable")
    }
}

/// Service updates for one replication group (`is_group`) or standalone cluster.
pub async fn fetch_elasticache_updates(
    client: ElastiCacheClient,
    is_group: bool,
    id: String,
) -> Result<Vec<ElastiCacheUpdate>> {
    let mut req = client.describe_update_actions();
    req = if is_group {
        req.replication_group_ids(&id)
    } else {
        req.cache_cluster_ids(&id)
    };
    let mut out = Vec::new();
    let mut pages = req.into_paginator().items().send();
    while let Some(item) = pages.next().await {
        let u = item.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.push(ElastiCacheUpdate {
            name: u.service_update_name().unwrap_or_default().to_string(),
            status: u.update_action_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            severity: u.service_update_severity().map(|s| s.as_str().to_string()).unwrap_or_default(),
            update_type: u.service_update_type().map(|s| s.as_str().to_string()).unwrap_or_default(),
            released: fmt_dt(u.service_update_release_date()),
            apply_by: fmt_dt(u.service_update_recommended_apply_by_date()),
            nodes_updated: u.nodes_updated().unwrap_or_default().to_string(),
            estimated_time: u.estimated_update_time().unwrap_or_default().to_string(),
        });
    }
    // Unsettled first (what needs doing), then by name.
    out.sort_by(|a, b| a.is_settled().cmp(&b.is_settled()).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

// ── Endpoint formatting ───────────────────────────────────────────────────────

fn fmt_endpoint(ep: Option<&aws_sdk_elasticache::types::Endpoint>) -> Option<String> {
    ep.and_then(|e| e.address().map(|a| format!("{}:{}", a, e.port().unwrap_or(0))))
}

// ── Tags (lazy section) ───────────────────────────────────────────────────────

/// `ListTagsForResource` for one cache (keyed by ARN).
pub async fn fetch_elasticache_tags(
    client: ElastiCacheClient,
    arn: String,
) -> Result<Vec<(String, String)>> {
    let resp = client
        .list_tags_for_resource()
        .resource_name(&arn)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let mut out: Vec<(String, String)> = resp
        .tag_list()
        .iter()
        .map(|t| {
            (
                t.key().unwrap_or_default().to_string(),
                t.value().unwrap_or_default().to_string(),
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

// ── CloudWatch metrics (`m` overlay) ──────────────────────────────────────────


#[cfg(test)]
mod tests {
    use super::*;
    use aws_sdk_elasticache::types::{
        CacheUsageLimits, ConnectionType, DataStorage, DataStorageUnit, EcpuPerSecond, Endpoint,
        ServerlessCache,
    };

    fn cache() -> ServerlessCache {
        ServerlessCache::builder()
            .serverless_cache_name("sessions")
            .arn("arn:aws:elasticache:us-east-1:111:serverlesscache:sessions")
            .engine("valkey")
            .major_engine_version("8")
            .status("available")
            .endpoint(Endpoint::builder().address("sessions.serverless.use1.cache.amazonaws.com").port(6379).build())
            .cache_usage_limits(
                CacheUsageLimits::builder()
                    .data_storage(DataStorage::builder().maximum(10).unit(DataStorageUnit::Gb).build())
                    .ecpu_per_second(EcpuPerSecond::builder().minimum(1000).maximum(5000).build())
                    .build(),
            )
            .security_group_ids("sg-0abc")
            .subnet_ids("subnet-0a")
            .build()
    }

    #[test]
    fn a_serverless_cache_reads_its_limits_endpoint_and_network() {
        let c = ElastiCacheServerless::from_sdk(&cache());
        assert_eq!(c.id(), "sessions");
        assert_eq!(c.engine_summary(), "valkey 8 (serverless)");
        assert_eq!(c.list_summary().as_deref(), Some("valkey serverless"));
        assert_eq!(c.data_storage_limit, "up to 10 GB");
        assert_eq!(c.ecpu_limit, "1000–5000 ECPU/s");
        assert_eq!(c.endpoint.as_deref(), Some("sessions.serverless.use1.cache.amazonaws.com:6379"));
        assert_eq!(c.security_group_ids(), vec!["sg-0abc".to_string()]);
        assert_eq!(c.subnet_ids, vec!["subnet-0a".to_string()]);
        assert!(matches!(c.state(), ResourceState::Available));
        assert!(!c.is_public());
    }

    #[test]
    fn status_matching_ignores_case() {
        let mut c = ElastiCacheServerless::from_sdk(&cache());
        c.status = "CREATE-FAILED".to_string();
        assert!(matches!(c.state(), ResourceState::Unavailable));
    }

    #[test]
    fn a_public_connection_is_flagged() {
        let c = ElastiCacheServerless::from_sdk(
            &ServerlessCache::builder().connection_type(ConnectionType::Public).build(),
        );
        assert!(c.is_public());
    }

    #[test]
    fn ranges_name_whichever_bounds_are_set() {
        assert_eq!(fmt_range(Some(1), Some(10), "GB"), "1–10 GB");
        assert_eq!(fmt_range(None, Some(10), "GB"), "up to 10 GB");
        assert_eq!(fmt_range(Some(1), None, "GB"), "at least 1 GB");
        assert_eq!(fmt_range(None, None, "GB"), "");
    }
}
