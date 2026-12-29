use crate::aws::client::AwsClients;
use crate::aws::resource::sg_refs;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_rds::Client as RdsClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// Which console "product" a row belongs to. DocumentDB and Neptune are
/// served by the RDS API (same operations, same `rds:` IAM actions, same
/// `arn:aws:rds:` ARNs) and differ only by `Engine`, so `@docdb` and
/// `@neptune` are this service listed with an engine filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdsFamily {
    Rds,
    DocDb,
    Neptune,
}

impl RdsFamily {
    /// The family an engine name belongs to. Everything that isn't
    /// DocumentDB or Neptune is RDS proper (Aurora included).
    pub fn from_engine(engine: &str) -> Self {
        match engine {
            "docdb" => RdsFamily::DocDb,
            "neptune" => RdsFamily::Neptune,
            _ => RdsFamily::Rds,
        }
    }

    /// From a parameter group family (`docdb5.0`, `neptune1.3`, `postgres16`).
    pub fn from_param_family(family: &str) -> Self {
        if family.starts_with("docdb") {
            RdsFamily::DocDb
        } else if family.starts_with("neptune") {
            RdsFamily::Neptune
        } else {
            RdsFamily::Rds
        }
    }

    pub fn service_type(self) -> ServiceType {
        match self {
            RdsFamily::Rds => ServiceType::RDS,
            RdsFamily::DocDb => ServiceType::DocumentDB,
            RdsFamily::Neptune => ServiceType::Neptune,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS",
            RdsFamily::DocDb => "DocumentDB",
            RdsFamily::Neptune => "Neptune",
        }
    }

    /// The AWS CLI service a copied command uses, and the segment in the
    /// CloudWatch log group (`/aws/docdb/<cluster>/audit`).
    pub fn cli(self) -> &'static str {
        match self {
            RdsFamily::Rds => "rds",
            RdsFamily::DocDb => "docdb",
            RdsFamily::Neptune => "neptune",
        }
    }

    pub fn metric_namespace(self) -> &'static str {
        match self {
            RdsFamily::Rds => "AWS/RDS",
            RdsFamily::DocDb => "AWS/DocDB",
            RdsFamily::Neptune => "AWS/Neptune",
        }
    }

    /// The `engine` filter value for the list calls. `None` for RDS: `@rds`
    /// keeps listing every engine, as the RDS console does.
    fn engine_filter(self) -> Option<&'static str> {
        match self {
            RdsFamily::Rds => None,
            RdsFamily::DocDb => Some("docdb"),
            RdsFamily::Neptune => Some("neptune"),
        }
    }

    /// Whether a row of this engine belongs in this family's list. RDS
    /// takes all of them.
    fn lists(self, row: RdsFamily) -> bool {
        self == RdsFamily::Rds || self == row
    }

    pub fn instance_type(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS Instance",
            RdsFamily::DocDb => "DocumentDB Instance",
            RdsFamily::Neptune => "Neptune Instance",
        }
    }

    pub fn cluster_type(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS Cluster",
            RdsFamily::DocDb => "DocumentDB Cluster",
            RdsFamily::Neptune => "Neptune Cluster",
        }
    }

    pub fn snapshot_type(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS Snapshot",
            RdsFamily::DocDb => "DocumentDB Snapshot",
            RdsFamily::Neptune => "Neptune Snapshot",
        }
    }

    pub fn param_group_type(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS Parameter Group",
            RdsFamily::DocDb => "DocumentDB Parameter Group",
            RdsFamily::Neptune => "Neptune Parameter Group",
        }
    }

    pub fn subnet_group_type(self) -> &'static str {
        match self {
            RdsFamily::Rds => "RDS Subnet Group",
            RdsFamily::DocDb => "DocumentDB Subnet Group",
            RdsFamily::Neptune => "Neptune Subnet Group",
        }
    }
}

pub struct RdsService {
    client: RdsClient,
    family: RdsFamily,
}

impl RdsService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self::for_family(aws_clients, RdsFamily::Rds)
    }

    /// `@docdb` / `@neptune`: the same client and calls, filtered to one
    /// engine.
    pub fn for_family(aws_clients: &AwsClients, family: RdsFamily) -> Self {
        Self {
            client: aws_clients.rds_client(),
            family,
        }
    }
}

#[async_trait]
impl AwsService for RdsService {
    fn service_type(&self) -> ServiceType {
        self.family.service_type()
    }

    fn name(&self) -> &str {
        self.family.label()
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, self.family.service_type()).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;
        let fam = self.family;
        let rds_only = fam == RdsFamily::Rds;
        // Server-side for the four calls that take an `engine` filter; every
        // batch is also checked client-side (`fam.lists`), which is what
        // holds when the filter is ignored (emulators, demo fixtures).
        let engine_filter = fam.engine_filter().map(|e| {
            vec![aws_sdk_rds::types::Filter::builder()
                .name("engine")
                .values(e)
                .build()]
        });

        // Blue/green deployments, joined onto their source and target
        // instances/clusters below. One account-wide call; a failure warns and
        // the rows just carry no deployment.
        let blue_green_map = if rds_only {
            fetch_blue_green_map(&self.client).await
        } else {
            Ok(HashMap::new())
        };
        let mut blue_green = match blue_green_map {
            Ok(m) => m,
            Err(e) => {
                let _ = event_tx.send(Event::ResourceLoadWarning {
                    service: service_type,
                    warning: format!("Blue/green deployments: {e}"),
                });
                HashMap::new()
            }
        };

        // Standard / Extended Support dates, one call per region for every
        // database. A failure warns and the rows just carry no support line.
        let lifecycles = if rds_only {
            match fetch_engine_lifecycles(&self.client).await {
                Ok(l) => l,
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("Engine support dates: {e}"),
                    });
                    EngineLifecycles::default()
                }
            }
        } else {
            EngineLifecycles::default()
        };

        let mut inst_paginator = self
            .client
            .describe_db_instances()
            .set_filters(engine_filter.clone())
            .into_paginator()
            .send();
        while let Some(result) = inst_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_instances()
                        .iter()
                        .filter(|db| fam.lists(RdsFamily::from_engine(db.engine().unwrap_or(""))))
                        .map(|db| {
                            let mut inst = RdsInstance::from_sdk(db).listed(fam);
                            inst.blue_green = blue_green.remove(&inst.arn);
                            inst.support = lifecycles.lookup(&inst.engine, &inst.engine_version);
                            Box::new(inst) as Box<dyn Resource>
                        })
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
                            status_message: Some("Loading instances…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list {} instances: {}", fam.label(), crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }

        let mut cluster_paginator = self
            .client
            .describe_db_clusters()
            .set_filters(engine_filter.clone())
            .into_paginator()
            .send();
        while let Some(result) = cluster_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_clusters()
                        .iter()
                        .filter(|c| fam.lists(RdsFamily::from_engine(c.engine().unwrap_or(""))))
                        .map(|c| {
                            let mut cluster = RdsCluster::from_sdk(c).listed(fam);
                            cluster.blue_green = blue_green.remove(&cluster.arn);
                            cluster.support = lifecycles.lookup(&cluster.engine, &cluster.engine_version);
                            Box::new(cluster) as Box<dyn Resource>
                        })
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
                            status_message: Some("Loading clusters…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list {} clusters: {}", fam.label(), crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }

        // Snapshots (instance + cluster). Self-owned only — the APIs default to
        // your own snapshots. Error-tolerant: a snapshot failure never aborts the
        // (already-sent) instances/clusters.
        if rds_only {
            let mut snap_paginator = self.client.describe_db_snapshots().into_paginator().send();
            while let Some(result) = snap_paginator.next().await {
                match result {
                    Ok(page) => {
                        let batch: Vec<Box<dyn Resource>> = page
                            .db_snapshots()
                            .iter()
                            .map(|s| Box::new(RdsSnapshot::from_db(s)) as Box<dyn Resource>)
                            .collect();
                        if batch.is_empty() {
                            continue;
                        }
                        total += batch.len();
                        let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                            service: service_type,
                            resources: batch,
                            progress: LoadProgress {
                                loaded_count: total,
                                total_count: None,
                                status_message: Some("Loading snapshots…".to_string()),
                            },
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("DB snapshots: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
        }

        let mut csnap_paginator = self
            .client
            .describe_db_cluster_snapshots()
            .set_filters(engine_filter.clone())
            .into_paginator()
            .send();
        while let Some(result) = csnap_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_cluster_snapshots()
                        .iter()
                        .filter(|s| fam.lists(RdsFamily::from_engine(s.engine().unwrap_or(""))))
                        .map(|s| Box::new(RdsSnapshot::from_cluster(s).listed(fam)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total,
                            total_count: None,
                            status_message: Some("Loading cluster snapshots…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("DB cluster snapshots: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }

        // Parameter groups (instance + cluster, one phase, unified like the
        // snapshots), then option groups, then subnet groups — all best-effort.
        let mut pg_paginator = self.client.describe_db_parameter_groups().into_paginator().send();
        while let Some(result) = pg_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_parameter_groups()
                        .iter()
                        .filter(|g| {
                            fam.lists(RdsFamily::from_param_family(g.db_parameter_group_family().unwrap_or("")))
                        })
                        .map(|g| Box::new(RdsParamGroup::from_sdk(g).listed(fam)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total,
                            total_count: None,
                            status_message: Some("Loading parameter groups…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("DB parameter groups: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }

        let mut cpg_paginator = self
            .client
            .describe_db_cluster_parameter_groups()
            .into_paginator()
            .send();
        while let Some(result) = cpg_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_cluster_parameter_groups()
                        .iter()
                        .filter(|g| {
                            fam.lists(RdsFamily::from_param_family(g.db_parameter_group_family().unwrap_or("")))
                        })
                        .map(|g| Box::new(RdsParamGroup::from_cluster_sdk(g).listed(fam)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total,
                            total_count: None,
                            status_message: Some("Loading parameter groups…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("Cluster parameter groups: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }

        if rds_only {
            let mut og_paginator = self.client.describe_option_groups().into_paginator().send();
            while let Some(result) = og_paginator.next().await {
                match result {
                    Ok(page) => {
                        let batch: Vec<Box<dyn Resource>> = page
                            .option_groups_list()
                            .iter()
                            .map(|g| Box::new(RdsOptionGroup::from_sdk(g)) as Box<dyn Resource>)
                            .collect();
                        if batch.is_empty() {
                            continue;
                        }
                        total += batch.len();
                        let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                            service: service_type,
                            resources: batch,
                            progress: LoadProgress {
                                loaded_count: total,
                                total_count: None,
                                status_message: Some("Loading option groups…".to_string()),
                            },
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Option groups: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
        }

        let mut sg_paginator = self.client.describe_db_subnet_groups().into_paginator().send();
        while let Some(result) = sg_paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .db_subnet_groups()
                        .iter()
                        .map(|g| Box::new(RdsSubnetGroup::from_sdk(g).listed(fam)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total,
                            total_count: None,
                            status_message: Some("Loading subnet groups…".to_string()),
                        },
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("DB subnet groups: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }

        // RDS Proxy — best-effort like the groups above; accounts without
        // proxies just list none.
        if rds_only {
            let mut proxies: Vec<RdsProxy> = Vec::new();
            let mut proxy_paginator = self.client.describe_db_proxies().into_paginator().send();
            while let Some(result) = proxy_paginator.next().await {
                match result {
                    Ok(page) => proxies.extend(page.db_proxies().iter().map(RdsProxy::from_sdk)),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("DB proxies: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
            // One region-wide DescribeDBProxyEndpoints (no proxy name) covers
            // every proxy, so `security_group_ids()` can include the endpoints'
            // groups for `N` — a lazy per-proxy fetch couldn't feed that.
            if !proxies.is_empty() {
                match fetch_rds_proxy_endpoints(&self.client).await {
                    Ok(endpoints) => attach_proxy_endpoints(&mut proxies, endpoints),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("DB proxy endpoints: {e}"),
                        });
                        for p in &mut proxies {
                            p.endpoints_error = Some(e.clone());
                        }
                    }
                }
                total += proxies.len();
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: proxies.into_iter().map(|p| Box::new(p) as Box<dyn Resource>).collect(),
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: None,
                        status_message: Some("Loading proxies…".to_string()),
                    },
                });
            }
        }

        // Aurora global databases — best-effort; accounts without any list none.
        if rds_only {
            let mut globals: Vec<Box<dyn Resource>> = Vec::new();
            let mut paginator = self.client.describe_global_clusters().into_paginator().send();
            while let Some(result) = paginator.next().await {
                match result {
                    Ok(page) => globals.extend(
                        page.global_clusters()
                            .iter()
                            .map(|g| Box::new(RdsGlobalCluster::from_sdk(g)) as Box<dyn Resource>),
                    ),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Global databases: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
            if !globals.is_empty() {
                total += globals.len();
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: globals,
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: None,
                        status_message: Some("Loading global databases…".to_string()),
                    },
                });
            }
        }

        // Automated backups that outlive their database (`retained`) or
        // were replicated here from another Region (`replicating`): the
        // restore sources nothing else lists. A live database's own
        // `active` backup is already on its pane, so it's skipped.
        if rds_only {
            let mut backups: Vec<Box<dyn Resource>> = Vec::new();
            let mut paginator = self.client.describe_db_instance_automated_backups().into_paginator().send();
            while let Some(result) = paginator.next().await {
                match result {
                    Ok(page) => backups.extend(
                        page.db_instance_automated_backups()
                            .iter()
                            .map(RdsAutomatedBackup::from_instance)
                            .filter(|b| b.is_restore_source())
                            .map(|b| Box::new(b) as Box<dyn Resource>),
                    ),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Retained automated backups: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
            let mut paginator = self.client.describe_db_cluster_automated_backups().into_paginator().send();
            while let Some(result) = paginator.next().await {
                match result {
                    Ok(page) => backups.extend(
                        page.db_cluster_automated_backups()
                            .iter()
                            .map(RdsAutomatedBackup::from_cluster)
                            .filter(|b| b.is_restore_source())
                            .map(|b| Box::new(b) as Box<dyn Resource>),
                    ),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "Retained cluster automated backups: {}",
                                crate::error::sdk_error_message(&e)
                            ),
                        });
                        break;
                    }
                }
            }
            if !backups.is_empty() {
                total += backups.len();
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: backups,
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: None,
                        status_message: Some("Loading retained backups…".to_string()),
                    },
                });
            }

            // Event subscriptions — account-level; most accounts have few.
            let mut subs: Vec<Box<dyn Resource>> = Vec::new();
            let mut paginator = self.client.describe_event_subscriptions().into_paginator().send();
            while let Some(result) = paginator.next().await {
                match result {
                    Ok(page) => subs.extend(
                        page.event_subscriptions_list()
                            .iter()
                            .map(|e| Box::new(RdsEventSubscription::from_sdk(e)) as Box<dyn Resource>),
                    ),
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Event subscriptions: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
            if !subs.is_empty() {
                total += subs.len();
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: subs,
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: None,
                        status_message: Some("Loading event subscriptions…".to_string()),
                    },
                });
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

// ── Engine support lifecycle (#438) ───────────────────────────────────────────

/// `EngineLifecycleSupport` value that turns Extended Support off: the
/// database is upgraded when standard support ends instead of being charged.
/// Every other value (the API's default, `open-source-rds-extended-support`,
/// included) means Extended Support applies once standard support is over —
/// the setting alone says nothing about *now*, so it is combined with dates.
pub const EXTENDED_SUPPORT_OFF: &str = "open-source-rds-extended-support-disabled";

const STANDARD_SUPPORT: &str = "open-source-rds-standard-support";
const EXTENDED_SUPPORT: &str = "open-source-rds-extended-support";

/// Engines whose lifecycles the pane and `@audit` read (the open-source
/// engines the API reports Extended Support for; MariaDB has no extended
/// phase and commercial engines no lifecycle at all).
fn has_extended_support(engine: &str) -> bool {
    matches!(engine, "mysql" | "postgres" | "aurora-mysql" | "aurora-postgresql")
}

/// One major engine version's support dates, all calendar days (UTC). `None`
/// where the API gave no date for that phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineSupportDates {
    pub standard_end: Option<chrono::NaiveDate>,
    pub extended_start: Option<chrono::NaiveDate>,
    pub extended_end: Option<chrono::NaiveDate>,
}

/// Where a database stands on a given day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportStatus {
    /// In standard support (to `ends`, when the API said).
    Standard { ends: Option<chrono::NaiveDate> },
    /// Past standard support with Extended Support on: charged.
    Extended {
        since: Option<chrono::NaiveDate>,
        until: Option<chrono::NaiveDate>,
    },
    /// Past standard support with Extended Support turned off.
    EndedNoExtended { ended: chrono::NaiveDate },
}

impl EngineSupportDates {
    /// `setting` is the database's (Aurora: its cluster's)
    /// `EngineLifecycleSupport`; `today` is injected so this stays pure.
    pub fn status(&self, setting: Option<&str>, today: chrono::NaiveDate) -> SupportStatus {
        // The day before Extended Support starts is the last standard day,
        // whichever of the two dates the API filled in.
        let std_end = self.standard_end.or_else(|| self.extended_start.and_then(|d| d.pred_opt()));
        match std_end {
            Some(end) if today > end => {
                if setting == Some(EXTENDED_SUPPORT_OFF) {
                    SupportStatus::EndedNoExtended { ended: end }
                } else {
                    SupportStatus::Extended {
                        since: self.extended_start.or_else(|| end.succ_opt()),
                        until: self.extended_end,
                    }
                }
            }
            _ => SupportStatus::Standard { ends: std_end },
        }
    }
}

/// Every covered `(engine, major version)` and its dates for one region.
#[derive(Debug, Clone, Default)]
pub struct EngineLifecycles(HashMap<(String, String), EngineSupportDates>);

impl EngineLifecycles {
    pub fn insert(&mut self, engine: &str, major: &str, dates: EngineSupportDates) {
        self.0.insert((engine.to_string(), major.to_string()), dates);
    }

    /// The dates for a full engine version (`8.0.35`, `5.7.mysql_aurora.2.11.2`,
    /// `14.10`): the longest listed major version that is the whole version or
    /// a dotted prefix of it. A version the API doesn't list (commercial
    /// engines, retired versions) answers None.
    pub fn lookup(&self, engine: &str, version: &str) -> Option<EngineSupportDates> {
        if !has_extended_support(engine) {
            return None;
        }
        self.0
            .iter()
            .filter(|((e, major), _)| {
                e == engine
                    && (version == major || version.strip_prefix(major.as_str()).is_some_and(|r| r.starts_with('.')))
            })
            .max_by_key(|((_, major), _)| major.len())
            .map(|(_, d)| *d)
    }
}

fn smithy_date(t: &aws_sdk_rds::primitives::DateTime) -> Option<chrono::NaiveDate> {
    chrono::DateTime::from_timestamp(t.secs(), 0).map(|d| d.date_naive())
}

/// Fold one `DbMajorEngineVersion` into the table.
fn add_major_version(out: &mut EngineLifecycles, v: &aws_sdk_rds::types::DbMajorEngineVersion) {
    let (Some(engine), Some(major)) = (v.engine(), v.major_engine_version()) else {
        return;
    };
    let mut dates = EngineSupportDates {
        standard_end: None,
        extended_start: None,
        extended_end: None,
    };
    for l in v.supported_engine_lifecycles() {
        match l.lifecycle_support_name().map(|n| n.as_str()) {
            Some(STANDARD_SUPPORT) => dates.standard_end = l.lifecycle_support_end_date().and_then(smithy_date),
            Some(EXTENDED_SUPPORT) => {
                dates.extended_start = l.lifecycle_support_start_date().and_then(smithy_date);
                dates.extended_end = l.lifecycle_support_end_date().and_then(smithy_date);
            }
            _ => {}
        }
    }
    if dates.standard_end.is_some() || dates.extended_start.is_some() {
        out.insert(engine, major, dates);
    }
}

/// `DescribeDBMajorEngineVersions`: one paginated call per region covering
/// every database (a read, no per-database fan-out).
pub async fn fetch_engine_lifecycles(client: &RdsClient) -> std::result::Result<EngineLifecycles, String> {
    let mut out = EngineLifecycles::default();
    let mut pages = client.describe_db_major_engine_versions().into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        for v in page.db_major_engine_versions() {
            add_major_version(&mut out, v);
        }
    }
    Ok(out)
}

/// The Overview "Support" row for a database: `(value, is_charged)`. Charged
/// rows are drawn in the warning colour. None = nothing to say (no dates).
pub fn support_row(
    dates: Option<&EngineSupportDates>,
    setting: Option<&str>,
    today: chrono::NaiveDate,
) -> Option<(String, bool)> {
    let d = |x: chrono::NaiveDate| x.format("%Y-%m-%d").to_string();
    Some(match dates?.status(setting, today) {
        SupportStatus::Standard { ends: Some(end) } => (format!("standard support until {}", d(end)), false),
        SupportStatus::Standard { ends: None } => ("standard support".to_string(), false),
        SupportStatus::Extended { since, until } => {
            let mut s = "Extended Support".to_string();
            if let Some(since) = since {
                s.push_str(&format!(" since {}", d(since)));
            }
            if let Some(until) = until {
                s.push_str(&format!(", until {}", d(until)));
            }
            (s, true)
        }
        SupportStatus::EndedNoExtended { ended } => (
            format!("standard support ended {}; Extended Support is off", d(ended)),
            false,
        ),
    })
}

#[cfg(test)]
mod support_tests {
    use super::*;
    use chrono::NaiveDate;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn mysql_80() -> EngineSupportDates {
        EngineSupportDates {
            standard_end: Some(day("2026-07-31")),
            extended_start: Some(day("2026-08-01")),
            extended_end: Some(day("2029-07-31")),
        }
    }

    #[test]
    fn standard_support_names_its_end_and_is_not_charged() {
        let row = support_row(Some(&mysql_80()), None, day("2026-03-01")).unwrap();
        assert_eq!(row, ("standard support until 2026-07-31".to_string(), false));
    }

    #[test]
    fn the_last_standard_day_is_still_standard() {
        let st = mysql_80().status(None, day("2026-07-31"));
        assert!(matches!(st, SupportStatus::Standard { .. }));
        let st = mysql_80().status(None, day("2026-08-01"));
        assert!(matches!(st, SupportStatus::Extended { .. }));
    }

    #[test]
    fn extended_support_is_charged_and_shows_both_dates() {
        // The default setting (open-source-rds-extended-support) and an
        // absent one read the same once the dates say standard is over.
        for setting in [None, Some("open-source-rds-extended-support")] {
            let row = support_row(Some(&mysql_80()), setting, day("2026-12-12")).unwrap();
            assert_eq!(row, ("Extended Support since 2026-08-01, until 2029-07-31".to_string(), true));
        }
    }

    #[test]
    fn extended_support_turned_off_is_not_a_charge() {
        let row = support_row(Some(&mysql_80()), Some(EXTENDED_SUPPORT_OFF), day("2026-12-12")).unwrap();
        assert!(!row.1);
        assert!(row.0.contains("ended 2026-07-31"), "{row:?}");
    }

    #[test]
    fn the_setting_alone_is_not_enough_in_standard_support() {
        // EngineLifecycleSupport defaults to extended-support even while the
        // version is still in standard support: no charge.
        let row = support_row(Some(&mysql_80()), Some("open-source-rds-extended-support"), day("2026-01-01")).unwrap();
        assert!(!row.1);
    }

    #[test]
    fn a_missing_standard_end_falls_back_to_the_day_before_extended_starts() {
        let d = EngineSupportDates { standard_end: None, extended_start: Some(day("2026-08-01")), extended_end: None };
        assert_eq!(d.status(None, day("2026-07-31")), SupportStatus::Standard { ends: Some(day("2026-07-31")) });
        assert!(matches!(d.status(None, day("2026-08-01")), SupportStatus::Extended { .. }));
    }

    #[test]
    fn no_dates_means_no_row() {
        assert_eq!(support_row(None, None, day("2026-01-01")), None);
    }

    fn table() -> EngineLifecycles {
        let mut t = EngineLifecycles::default();
        t.insert("mysql", "8.0", mysql_80());
        t.insert("mysql", "5.7", EngineSupportDates { standard_end: Some(day("2024-02-29")), extended_start: Some(day("2024-03-01")), extended_end: None });
        t.insert("postgres", "14", mysql_80());
        t.insert("postgres", "1", EngineSupportDates { standard_end: Some(day("2000-01-01")), extended_start: None, extended_end: None });
        t.insert("aurora-mysql", "5.7", mysql_80());
        t
    }

    #[test]
    fn a_full_version_finds_its_major_by_dotted_prefix() {
        let t = table();
        assert!(t.lookup("mysql", "8.0.35").is_some());
        assert!(t.lookup("mysql", "5.7.44-rds.20240408").is_some());
        assert!(t.lookup("aurora-mysql", "5.7.mysql_aurora.2.11.2").is_some());
        assert!(t.lookup("postgres", "14.10").is_some());
        // "14" must not match major "1", and a bare major matches itself.
        assert_eq!(t.lookup("postgres", "14.10").unwrap().standard_end, Some(day("2026-07-31")));
        assert!(t.lookup("postgres", "14").is_some());
    }

    #[test]
    fn commercial_and_unlisted_engines_have_no_lifecycle() {
        let t = table();
        assert!(t.lookup("oracle-ee", "19.0.0.0.ru-2024-01.rur-2024-01.r1").is_none());
        assert!(t.lookup("sqlserver-se", "15.00.4345.5.v1").is_none());
        assert!(t.lookup("mysql", "9.9.1").is_none());
        // Aurora MySQL 3 reports "8.0.mysql_aurora.3.05.2": not in this table.
        assert!(t.lookup("aurora-mysql", "8.0.mysql_aurora.3.05.2").is_none());
    }

    #[test]
    fn an_aurora_instance_reads_its_clusters_setting() {
        // The instance carries the dates (same engine version as its cluster);
        // the cluster supplies the setting.
        let dates = mysql_80();
        let off = support_row(Some(&dates), Some(EXTENDED_SUPPORT_OFF), day("2026-12-12")).unwrap();
        let on = support_row(Some(&dates), Some("open-source-rds-extended-support"), day("2026-12-12")).unwrap();
        assert!(!off.1 && on.1);
    }
}
// ── RdsInstance ───────────────────────────────────────────────────────────────

/// Render an SDK timestamp as `YYYY-MM-DD HH:MM:SS` (drop sub-seconds/zone).
fn fmt_dt(t: &aws_sdk_rds::primitives::DateTime) -> String {
    let s = t.to_string();
    s.split('.').next().unwrap_or(&s).replace('T', " ").replace('Z', "")
}

#[derive(Debug, Clone)]
pub struct RdsInstance {
    /// The service that listed this row (`@rds` lists every engine, so a
    /// DocumentDB instance is an "RDS Instance" there). Decides the type name
    /// and so the sub-tab; the engine decides everything else.
    pub listed_as: RdsFamily,
    /// Set by the list load when a blue/green deployment names this ARN.
    pub blue_green: Option<RdsBlueGreen>,
    /// Standard/Extended Support dates for this engine version, joined by the
    /// list load from `DescribeDBMajorEngineVersions`. None for engines it
    /// doesn't cover (commercial ones) or when that call failed.
    pub support: Option<EngineSupportDates>,
    /// `EngineLifecycleSupport` as the API reports it (RDS MySQL/PostgreSQL;
    /// Aurora keeps it on the cluster).
    pub lifecycle_setting: Option<String>,
    pub db_identifier: String,
    pub arn: String,
    pub db_instance_class: String,
    pub engine: String,
    pub engine_version: String,
    pub status: String,
    pub endpoint_address: Option<String>,
    pub endpoint_port: Option<i32>,
    pub allocated_storage_gb: i32,
    /// Storage-autoscaling ceiling (None = autoscaling disabled).
    pub max_allocated_storage_gb: Option<i32>,
    /// gp3 provisioned throughput (MiB/s).
    pub storage_throughput: Option<i32>,
    pub multi_az: bool,
    pub publicly_accessible: bool,
    pub storage_type: String,
    pub iops: Option<i32>,
    pub storage_encrypted: bool,
    pub kms_key_id: Option<String>,
    pub master_username: String,
    pub db_name: Option<String>,
    pub availability_zone: String,
    pub secondary_availability_zone: Option<String>,
    pub network_type: Option<String>,
    pub license_model: Option<String>,
    pub cluster_identifier: Option<String>,
    pub subnet_group: Option<String>,
    pub vpc_id: Option<String>,
    pub subnet_ids: Vec<String>,
    pub vpc_security_groups: Vec<String>,
    pub deletion_protection: bool,
    pub iam_auth_enabled: bool,
    pub backup_retention_days: i32,
    pub preferred_backup_window: String,
    pub preferred_maintenance_window: String,
    pub auto_minor_version_upgrade: bool,
    pub copy_tags_to_snapshot: bool,
    /// "region" (default) or "outposts".
    pub backup_target: Option<String>,
    pub latest_restorable_time: Option<String>,
    pub ca_certificate_identifier: Option<String>,
    pub ca_valid_till: Option<String>,
    /// (parameter group name, apply status — e.g. in-sync/pending-reboot).
    pub parameter_groups: Vec<(String, String)>,
    /// (option group name, status).
    pub option_groups: Vec<(String, String)>,
    /// Source instance id when this is a read replica.
    pub replica_source: Option<String>,
    /// Read replicas of this instance.
    pub replica_ids: Vec<String>,
    pub replica_mode: Option<String>,
    /// Enhanced Monitoring granularity in seconds (0 = disabled).
    pub monitoring_interval: i32,
    pub monitoring_role_arn: Option<String>,
    pub pi_retention_days: Option<i32>,
    /// `PendingModifiedValues` pre-flattened to display rows; empty = none.
    pub pending_modifications: Vec<(String, String)>,
    pub create_time: String,
    /// Log types exported to CloudWatch Logs (e.g. error/general/slowquery/
    /// postgresql); each maps to `/aws/rds/instance/<id>/<type>`.
    pub enabled_log_exports: Vec<String>,
    pub performance_insights_enabled: bool,
    /// `standard` / `advanced` (CloudWatch Database Insights), when reported.
    pub database_insights_mode: Option<String>,
    /// The Performance Insights resource identifier (`db-XXXX…`) — the
    /// `identifier` arg for `pi:GetResourceMetrics`, distinct from the DB id.
    pub dbi_resource_id: Option<String>,
    /// Regions this instance's automated backups replicate to (from
    /// `DBInstanceAutomatedBackupsReplications`, the ARNs' region field).
    pub backup_replications: Vec<String>,
    pub tags: HashMap<String, String>,
}

/// Flatten a DB instance's `PendingModifiedValues` into display rows. Only
/// set fields appear, so an empty Vec means "no pending modifications".
fn instance_pending_rows(p: &aws_sdk_rds::types::PendingModifiedValues) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let yes_no = |b: bool| if b { "Yes".to_string() } else { "No".to_string() };
    if let Some(v) = p.db_instance_class() {
        rows.push(("Instance Class".to_string(), v.to_string()));
    }
    if let Some(v) = p.engine() {
        rows.push(("Engine".to_string(), v.to_string()));
    }
    if let Some(v) = p.engine_version() {
        rows.push(("Engine Version".to_string(), v.to_string()));
    }
    if let Some(v) = p.allocated_storage() {
        rows.push(("Allocated Storage".to_string(), format!("{} GiB", v)));
    }
    if let Some(v) = p.storage_type() {
        rows.push(("Storage Type".to_string(), v.to_string()));
    }
    if let Some(v) = p.iops() {
        rows.push(("IOPS".to_string(), v.to_string()));
    }
    if let Some(v) = p.storage_throughput() {
        rows.push(("Storage Throughput".to_string(), format!("{} MiB/s", v)));
    }
    if p.master_user_password().is_some() {
        rows.push(("Master Password".to_string(), "(change pending)".to_string()));
    }
    if let Some(v) = p.port() {
        rows.push(("Port".to_string(), v.to_string()));
    }
    if let Some(v) = p.backup_retention_period() {
        rows.push(("Backup Retention".to_string(), format!("{} days", v)));
    }
    if let Some(v) = p.multi_az() {
        rows.push(("Multi-AZ".to_string(), yes_no(v)));
    }
    if let Some(v) = p.db_instance_identifier() {
        rows.push(("New Identifier".to_string(), v.to_string()));
    }
    if let Some(v) = p.license_model() {
        rows.push(("License Model".to_string(), v.to_string()));
    }
    if let Some(v) = p.ca_certificate_identifier() {
        rows.push(("CA Certificate".to_string(), v.to_string()));
    }
    if let Some(v) = p.db_subnet_group_name() {
        rows.push(("Subnet Group".to_string(), v.to_string()));
    }
    if let Some(v) = p.iam_database_authentication_enabled() {
        rows.push(("IAM Auth".to_string(), yes_no(v)));
    }
    if let Some(v) = p.dedicated_log_volume() {
        rows.push(("Dedicated Log Volume".to_string(), yes_no(v)));
    }
    if let Some(v) = p.multi_tenant() {
        rows.push(("Multi-Tenant".to_string(), yes_no(v)));
    }
    if let Some(cw) = p.pending_cloudwatch_logs_exports() {
        if !cw.log_types_to_enable().is_empty() {
            rows.push((
                "Log Exports (enable)".to_string(),
                cw.log_types_to_enable().join(", "),
            ));
        }
        if !cw.log_types_to_disable().is_empty() {
            rows.push((
                "Log Exports (disable)".to_string(),
                cw.log_types_to_disable().join(", "),
            ));
        }
    }
    rows
}

/// Flatten a cluster's `ClusterPendingModifiedValues` the same way.
fn cluster_pending_rows(
    p: &aws_sdk_rds::types::ClusterPendingModifiedValues,
) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let yes_no = |b: bool| if b { "Yes".to_string() } else { "No".to_string() };
    if let Some(v) = p.db_cluster_identifier() {
        rows.push(("New Identifier".to_string(), v.to_string()));
    }
    if let Some(v) = p.engine_version() {
        rows.push(("Engine Version".to_string(), v.to_string()));
    }
    if p.master_user_password().is_some() {
        rows.push(("Master Password".to_string(), "(change pending)".to_string()));
    }
    if let Some(v) = p.backup_retention_period() {
        rows.push(("Backup Retention".to_string(), format!("{} days", v)));
    }
    if let Some(v) = p.allocated_storage() {
        rows.push(("Allocated Storage".to_string(), format!("{} GiB", v)));
    }
    if let Some(v) = p.storage_type() {
        rows.push(("Storage Type".to_string(), v.to_string()));
    }
    if let Some(v) = p.iops() {
        rows.push(("IOPS".to_string(), v.to_string()));
    }
    if let Some(v) = p.iam_database_authentication_enabled() {
        rows.push(("IAM Auth".to_string(), yes_no(v)));
    }
    if let Some(cw) = p.pending_cloudwatch_logs_exports() {
        if !cw.log_types_to_enable().is_empty() {
            rows.push((
                "Log Exports (enable)".to_string(),
                cw.log_types_to_enable().join(", "),
            ));
        }
        if !cw.log_types_to_disable().is_empty() {
            rows.push((
                "Log Exports (disable)".to_string(),
                cw.log_types_to_disable().join(", "),
            ));
        }
    }
    rows
}

/// The blue/green deployment an instance or cluster takes part in, seen from
/// its side: blue (the source, production) or green (the staging copy).
#[derive(Debug, Clone)]
pub struct RdsBlueGreen {
    pub id: String,
    pub name: String,
    pub status: String,
    pub status_details: Option<String>,
    /// True on the blue (source) side.
    pub is_source: bool,
    /// The other side's ARN — jumpable.
    pub counterpart: Option<String>,
    pub created: Option<String>,
}

impl RdsBlueGreen {
    /// Still in flight (or waiting to switch over). The finished and failed
    /// states stay listed until someone deletes the deployment.
    pub fn is_active(&self) -> bool {
        matches!(self.status.as_str(), "PROVISIONING" | "AVAILABLE" | "SWITCHOVER_IN_PROGRESS")
    }

    /// Source/target describe the databases *before* switchover (the SDK's
    /// own wording); a switchover renames both sides, so after it "blue is
    /// production" no longer holds and the labels have to say so.
    pub fn is_switched_over(&self) -> bool {
        self.status == "SWITCHOVER_COMPLETED"
    }
}

/// Keep one deployment per ARN, preferring an active one: an old completed
/// deployment and a new one can both name the same database, and the page
/// order decides nothing.
fn insert_blue_green(map: &mut HashMap<String, RdsBlueGreen>, arn: &str, side: RdsBlueGreen) {
    if map.get(arn).is_some_and(|existing| existing.is_active() && !side.is_active()) {
        return;
    }
    map.insert(arn.to_string(), side);
}

/// `DescribeBlueGreenDeployments` keyed by both the source and the target
/// ARN, so either side's row finds it.
pub async fn fetch_blue_green_map(
    client: &aws_sdk_rds::Client,
) -> std::result::Result<HashMap<String, RdsBlueGreen>, String> {
    let mut map = HashMap::new();
    let mut pages = client.describe_blue_green_deployments().into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        for d in page.blue_green_deployments() {
            let side = |is_source: bool, counterpart: Option<&str>| RdsBlueGreen {
                id: d.blue_green_deployment_identifier().unwrap_or_default().to_string(),
                name: d.blue_green_deployment_name().unwrap_or_default().to_string(),
                status: d.status().unwrap_or_default().to_string(),
                status_details: d.status_details().filter(|s| !s.is_empty()).map(str::to_string),
                is_source,
                counterpart: counterpart.map(str::to_string),
                created: d.create_time().map(|t| t.to_string()),
            };
            if let Some(src) = d.source() {
                insert_blue_green(&mut map, src, side(true, d.target()));
            }
            if let Some(tgt) = d.target() {
                insert_blue_green(&mut map, tgt, side(false, d.source()));
            }
        }
    }
    Ok(map)
}

impl RdsInstance {
    pub fn listed(mut self, family: RdsFamily) -> Self {
        self.listed_as = family;
        self
    }

    /// RDS, DocumentDB or Neptune, by engine — whichever service listed it.
    pub fn engine_family(&self) -> RdsFamily {
        RdsFamily::from_engine(&self.engine)
    }

    pub fn from_sdk(db: &aws_sdk_rds::types::DbInstance) -> Self {
        let tags: HashMap<String, String> = db
            .tag_list()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
            .collect();

        let vpc_security_groups: Vec<String> = db
            .vpc_security_groups()
            .iter()
            .filter_map(|sg| sg.vpc_security_group_id().map(|s| s.to_string()))
            .collect();

        Self {
            listed_as: RdsFamily::Rds,
            blue_green: None,
            support: None,
            lifecycle_setting: db.engine_lifecycle_support().map(str::to_string),
            db_identifier: db.db_instance_identifier().unwrap_or("").to_string(),
            arn: db.db_instance_arn().unwrap_or("").to_string(),
            db_instance_class: db.db_instance_class().unwrap_or("").to_string(),
            engine: db.engine().unwrap_or("").to_string(),
            engine_version: db.engine_version().unwrap_or("").to_string(),
            status: db.db_instance_status().unwrap_or("").to_string(),
            endpoint_address: db.endpoint().and_then(|e| e.address()).map(|s| s.to_string()),
            endpoint_port: db.endpoint().and_then(|e| e.port()),
            allocated_storage_gb: db.allocated_storage().unwrap_or(0),
            max_allocated_storage_gb: db.max_allocated_storage(),
            storage_throughput: db.storage_throughput(),
            multi_az: db.multi_az().unwrap_or(false),
            publicly_accessible: db.publicly_accessible().unwrap_or(false),
            storage_type: db.storage_type().unwrap_or("").to_string(),
            iops: db.iops(),
            storage_encrypted: db.storage_encrypted().unwrap_or(false),
            kms_key_id: db.kms_key_id().map(|s| s.to_string()),
            master_username: db.master_username().unwrap_or("").to_string(),
            db_name: db.db_name().map(|s| s.to_string()),
            availability_zone: db.availability_zone().unwrap_or("").to_string(),
            secondary_availability_zone: db
                .secondary_availability_zone()
                .map(|s| s.to_string()),
            network_type: db.network_type().map(|s| s.to_string()),
            license_model: db.license_model().map(|s| s.to_string()),
            cluster_identifier: db.db_cluster_identifier().map(|s| s.to_string()),
            subnet_group: db
                .db_subnet_group()
                .and_then(|sg| sg.db_subnet_group_name())
                .map(|s| s.to_string()),
            vpc_id: db
                .db_subnet_group()
                .and_then(|sg| sg.vpc_id())
                .map(|s| s.to_string()),
            subnet_ids: db
                .db_subnet_group()
                .map(|sg| {
                    sg.subnets()
                        .iter()
                        .filter_map(|s| s.subnet_identifier().map(|i| i.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            vpc_security_groups,
            deletion_protection: db.deletion_protection().unwrap_or(false),
            iam_auth_enabled: db.iam_database_authentication_enabled().unwrap_or(false),
            backup_retention_days: db.backup_retention_period().unwrap_or(0),
            preferred_backup_window: db.preferred_backup_window().unwrap_or("").to_string(),
            preferred_maintenance_window: db
                .preferred_maintenance_window()
                .unwrap_or("")
                .to_string(),
            auto_minor_version_upgrade: db.auto_minor_version_upgrade().unwrap_or(false),
            copy_tags_to_snapshot: db.copy_tags_to_snapshot().unwrap_or(false),
            backup_target: db.backup_target().map(|s| s.to_string()),
            latest_restorable_time: db.latest_restorable_time().map(fmt_dt),
            ca_certificate_identifier: db.ca_certificate_identifier().map(|s| s.to_string()),
            ca_valid_till: db
                .certificate_details()
                .and_then(|c| c.valid_till())
                .map(fmt_dt),
            parameter_groups: db
                .db_parameter_groups()
                .iter()
                .map(|g| {
                    (
                        g.db_parameter_group_name().unwrap_or("").to_string(),
                        g.parameter_apply_status().unwrap_or("").to_string(),
                    )
                })
                .collect(),
            option_groups: db
                .option_group_memberships()
                .iter()
                .map(|g| {
                    (
                        g.option_group_name().unwrap_or("").to_string(),
                        g.status().unwrap_or("").to_string(),
                    )
                })
                .collect(),
            replica_source: db
                .read_replica_source_db_instance_identifier()
                .map(|s| s.to_string()),
            replica_ids: db
                .read_replica_db_instance_identifiers()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            replica_mode: db.replica_mode().map(|m| m.to_string()),
            monitoring_interval: db.monitoring_interval().unwrap_or(0),
            monitoring_role_arn: db.monitoring_role_arn().map(|s| s.to_string()),
            pi_retention_days: db.performance_insights_retention_period(),
            pending_modifications: db
                .pending_modified_values()
                .map(instance_pending_rows)
                .unwrap_or_default(),
            enabled_log_exports: db
                .enabled_cloudwatch_logs_exports()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            performance_insights_enabled: db.performance_insights_enabled().unwrap_or(false),
            database_insights_mode: db.database_insights_mode().map(|m| m.as_str().to_string()),
            dbi_resource_id: db.dbi_resource_id().map(|s| s.to_string()),
            backup_replications: db
                .db_instance_automated_backups_replications()
                .iter()
                .filter_map(|r| r.db_instance_automated_backups_arn())
                .map(|a| a.split(':').nth(3).filter(|r| !r.is_empty()).unwrap_or(a).to_string())
                .collect(),
            create_time: db.instance_create_time().map(fmt_dt).unwrap_or_default(),
            tags,
        }
    }

    /// The CloudWatch Logs group + log-type label for the most useful enabled
    /// export, if any (instances publish to `/aws/rds/instance/<id>/<type>`).
    pub fn preferred_log_group(&self) -> Option<(String, String)> {
        let t = pick_log_export(&self.enabled_log_exports)?;
        let group = match self.engine_family() {
            RdsFamily::Rds => format!("/aws/rds/instance/{}/{}", self.db_identifier, t),
            // DocumentDB and Neptune export per cluster, never per instance.
            fam => format!("/aws/{}/{}/{}", fam.cli(), self.cluster_identifier.as_deref()?, t),
        };
        Some((group, t.clone()))
    }

    pub fn endpoint_display(&self) -> String {
        match (&self.endpoint_address, self.endpoint_port) {
            (Some(addr), Some(port)) => format!("{}:{}", addr, port),
            (Some(addr), None) => addr.clone(),
            _ => "-".to_string(),
        }
    }
}

crate::sections! {
    pub enum RdsInstanceDetailSection,
    pub static RDS_INSTANCE_SECTIONS = [
        Overview "Overview",
        Storage "Storage",
        Network "Network",
        PerfInsights "Perf Insights" => crate::app::App::trigger_rds_pi_load,
        Backups "Backups",
        Maintenance "Maintenance" => crate::app::App::trigger_rds_maintenance_load,
        Events "Events" => crate::app::App::trigger_rds_events_load,
        Logs "Logs" => crate::app::App::trigger_rds_log_files_load,
        Recommendations "Recommendations" => crate::app::App::trigger_rds_recommendations_load,
        Tags "Tags",
    ]
}

impl Resource for RdsInstance {
    /// `postgres 16.3 · db.r6g.large`.
    fn list_summary(&self) -> Option<String> {
        let engine = format!("{} {}", self.engine, self.engine_version);
        let parts: Vec<&str> =
            [engine.trim(), self.db_instance_class.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        for x in &self.subnet_ids { r("Subnet", x); }
        if let Some(x) = &self.vpc_id { r("VPC", x); }
        if let Some(x) = &self.subnet_group { r("Subnet Group", x); }
        if let Some(x) = &self.kms_key_id { r("KMS Key", x); }
        if let Some(x) = &self.cluster_identifier { r("Cluster", x); }
        for (pg, _) in &self.parameter_groups { r("Parameter Group", pg); }
        for (og, _) in &self.option_groups { r("Option Group", og); }
        if let Some(x) = &self.replica_source { r("Replica Source", x); }
        for x in &self.replica_ids { r("Read Replica", x); }
        if let Some(x) = &self.monitoring_role_arn { r("Monitoring Role", x); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.vpc_security_groups.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_INSTANCE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws {} describe-db-instances --db-instance-identifier {}",
            self.engine_family().cli(),
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.db_identifier
    }

    fn name(&self) -> &str {
        &self.db_identifier
    }

    fn resource_type(&self) -> &str {
        self.listed_as.instance_type()
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Running,
            "stopped" | "stopping" => ResourceState::Stopped,
            _ => ResourceState::Pending,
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
            self.db_identifier, self.engine, self.engine_version, self.db_instance_class,
            self.status,
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Identifier".to_string(), self.db_identifier.clone()),
            (
                "Engine".to_string(),
                format!("{} {}", self.engine, self.engine_version),
            ),
            ("Class".to_string(), self.db_instance_class.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Endpoint".to_string(), self.endpoint_display()),
        ]
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(match self.engine_family() {
            RdsFamily::DocDb => format!(
                "https://{}.console.aws.amazon.com/docdb/home?region={}#instance-details/{}",
                region, region, self.db_identifier
            ),
            fam => format!(
                "https://{}.console.aws.amazon.com/{}/home?region={}#database:id={};is-cluster=false",
                region,
                fam.cli(),
                region,
                self.db_identifier
            ),
        })
    }
}

// ── RdsCluster ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct RdsCluster {
    /// See `RdsInstance::listed_as`.
    pub listed_as: RdsFamily,
    /// `DbClusterResourceId` (`cluster-…`): what `DescribeDBRecommendations`
    /// filters on.
    pub resource_id: Option<String>,
    /// Set by the list load when a blue/green deployment names this ARN.
    pub blue_green: Option<RdsBlueGreen>,
    /// See `RdsInstance::support`.
    pub support: Option<EngineSupportDates>,
    /// See `RdsInstance::lifecycle_setting`.
    pub lifecycle_setting: Option<String>,
    pub cluster_identifier: String,
    pub arn: String,
    pub engine: String,
    pub engine_version: String,
    pub status: String,
    pub endpoint: Option<String>,
    pub reader_endpoint: Option<String>,
    pub port: Option<i32>,
    pub multi_az: bool,
    pub engine_mode: String,
    pub master_username: String,
    pub db_name: Option<String>,
    pub deletion_protection: bool,
    pub storage_encrypted: bool,
    pub kms_key_id: Option<String>,
    pub iam_auth_enabled: bool,
    pub backup_retention_days: i32,
    pub preferred_backup_window: String,
    pub preferred_maintenance_window: String,
    pub auto_minor_version_upgrade: bool,
    pub copy_tags_to_snapshot: bool,
    pub earliest_restorable_time: Option<String>,
    pub latest_restorable_time: Option<String>,
    /// Aurora MySQL backtrack window (seconds; None/0 = disabled).
    pub backtrack_window_secs: Option<i64>,
    /// Aurora Serverless v2 capacity range (min, max ACU).
    pub serverless_v2_acu: Option<(f64, f64)>,
    pub cluster_parameter_group: Option<String>,
    /// "aurora" / "aurora-iopt1" / gp3+io1 for Multi-AZ DB clusters.
    pub storage_type: Option<String>,
    /// Only set for Multi-AZ DB clusters (Aurora reports storage dynamically).
    pub allocated_storage_gb: Option<i32>,
    pub iops: Option<i32>,
    pub network_type: Option<String>,
    pub subnet_group: Option<String>,
    pub vpc_security_groups: Vec<String>,
    /// Source cluster/instance when this cluster is a replica.
    pub replication_source: Option<String>,
    pub read_replica_identifiers: Vec<String>,
    pub global_write_forwarding_status: Option<String>,
    pub availability_zones: Vec<String>,
    /// (instance id, is writer).
    pub members: Vec<(String, bool)>,
    /// `ClusterPendingModifiedValues` pre-flattened; empty = none.
    pub pending_modifications: Vec<(String, String)>,
    pub create_time: String,
    /// Log types exported to CloudWatch Logs; each maps to
    /// `/aws/rds/cluster/<id>/<type>`.
    pub enabled_log_exports: Vec<String>,
    pub tags: HashMap<String, String>,
}

impl RdsCluster {
    pub fn listed(mut self, family: RdsFamily) -> Self {
        self.listed_as = family;
        self
    }

    /// RDS, DocumentDB or Neptune, by engine — whichever service listed it.
    pub fn engine_family(&self) -> RdsFamily {
        RdsFamily::from_engine(&self.engine)
    }

    pub fn from_sdk(c: &aws_sdk_rds::types::DbCluster) -> Self {
        let tags: HashMap<String, String> = c
            .tag_list()
            .iter()
            .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
            .collect();

        let members: Vec<(String, bool)> = c
            .db_cluster_members()
            .iter()
            .filter_map(|m| {
                m.db_instance_identifier()
                    .map(|s| (s.to_string(), m.is_cluster_writer().unwrap_or(false)))
            })
            .collect();

        let availability_zones: Vec<String> =
            c.availability_zones().iter().map(|az| az.to_string()).collect();

        Self {
            listed_as: RdsFamily::Rds,
            blue_green: None,
            support: None,
            lifecycle_setting: c.engine_lifecycle_support().map(str::to_string),
            resource_id: c.db_cluster_resource_id().map(str::to_string),
            cluster_identifier: c.db_cluster_identifier().unwrap_or("").to_string(),
            arn: c.db_cluster_arn().unwrap_or("").to_string(),
            engine: c.engine().unwrap_or("").to_string(),
            engine_version: c.engine_version().unwrap_or("").to_string(),
            status: c.status().unwrap_or("").to_string(),
            endpoint: c.endpoint().map(|s| s.to_string()),
            reader_endpoint: c.reader_endpoint().map(|s| s.to_string()),
            port: c.port(),
            multi_az: c.multi_az().unwrap_or(false),
            engine_mode: c
                .engine_mode()
                .map(|m| m.to_string())
                .unwrap_or_default(),
            master_username: c.master_username().unwrap_or("").to_string(),
            db_name: c.database_name().map(|s| s.to_string()),
            deletion_protection: c.deletion_protection().unwrap_or(false),
            storage_encrypted: c.storage_encrypted().unwrap_or(false),
            kms_key_id: c.kms_key_id().map(|s| s.to_string()),
            iam_auth_enabled: c.iam_database_authentication_enabled().unwrap_or(false),
            backup_retention_days: c.backup_retention_period().unwrap_or(0),
            preferred_backup_window: c.preferred_backup_window().unwrap_or("").to_string(),
            preferred_maintenance_window: c
                .preferred_maintenance_window()
                .unwrap_or("")
                .to_string(),
            auto_minor_version_upgrade: c.auto_minor_version_upgrade().unwrap_or(false),
            copy_tags_to_snapshot: c.copy_tags_to_snapshot().unwrap_or(false),
            earliest_restorable_time: c.earliest_restorable_time().map(fmt_dt),
            latest_restorable_time: c.latest_restorable_time().map(fmt_dt),
            backtrack_window_secs: c.backtrack_window(),
            serverless_v2_acu: c.serverless_v2_scaling_configuration().and_then(|s| {
                Some((s.min_capacity()?, s.max_capacity()?))
            }),
            cluster_parameter_group: c.db_cluster_parameter_group().map(|s| s.to_string()),
            storage_type: c.storage_type().map(|s| s.to_string()),
            allocated_storage_gb: c.allocated_storage(),
            iops: c.iops(),
            network_type: c.network_type().map(|s| s.to_string()),
            subnet_group: c.db_subnet_group().map(|s| s.to_string()),
            vpc_security_groups: c
                .vpc_security_groups()
                .iter()
                .filter_map(|sg| sg.vpc_security_group_id().map(|s| s.to_string()))
                .collect(),
            replication_source: c.replication_source_identifier().map(|s| s.to_string()),
            read_replica_identifiers: c
                .read_replica_identifiers()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            global_write_forwarding_status: c
                .global_write_forwarding_status()
                .map(|s| s.to_string()),
            availability_zones,
            members,
            pending_modifications: c
                .pending_modified_values()
                .map(cluster_pending_rows)
                .unwrap_or_default(),
            create_time: c.cluster_create_time().map(fmt_dt).unwrap_or_default(),
            enabled_log_exports: c
                .enabled_cloudwatch_logs_exports()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tags,
        }
    }
}

impl RdsCluster {
    /// The CloudWatch Logs group + log-type label for the most useful enabled
    /// export, if any (clusters publish to `/aws/rds/cluster/<id>/<type>`).
    pub fn preferred_log_group(&self) -> Option<(String, String)> {
        let t = pick_log_export(&self.enabled_log_exports)?;
        let group = match self.engine_family() {
            RdsFamily::Rds => format!("/aws/rds/cluster/{}/{}", self.cluster_identifier, t),
            // `/aws/docdb/<cluster>/audit`, `/aws/neptune/<cluster>/audit`.
            fam => format!("/aws/{}/{}/{}", fam.cli(), self.cluster_identifier, t),
        };
        Some((group, t.clone()))
    }
}

/// Pick the most useful log export to tail (errors first), else the first one.
fn pick_log_export(exports: &[String]) -> Option<&String> {
    const PREFERRED: &[&str] = &[
        "error",
        "postgresql",
        "general",
        "slowquery",
        "audit",
        "upgrade",
    ];
    PREFERRED
        .iter()
        .find_map(|p| exports.iter().find(|e| e.as_str() == *p))
        .or_else(|| exports.first())
}

crate::sections! {
    pub enum RdsClusterDetailSection,
    pub static RDS_CLUSTER_SECTIONS = [
        Overview "Overview",
        Endpoints "Endpoints" => crate::app::App::trigger_rds_cluster_endpoints_load,
        Members "Members",
        Backups "Backups",
        Maintenance "Maintenance" => crate::app::App::trigger_rds_maintenance_load,
        Events "Events" => crate::app::App::trigger_rds_events_load,
        Integrations "Integrations" => crate::app::App::trigger_rds_integrations_load,
        Recommendations "Recommendations" => crate::app::App::trigger_rds_recommendations_load,
        Tags "Tags",
    ]
}

impl Resource for RdsCluster {
    /// `aurora-postgresql 16.4`, plus the mode when it isn't the default.
    fn list_summary(&self) -> Option<String> {
        let mut s = format!("{} {}", self.engine, self.engine_version).trim().to_string();
        if !self.engine_mode.is_empty() && self.engine_mode != "provisioned" {
            s.push_str(&format!(" · {}", self.engine_mode));
        }
        (!s.is_empty()).then_some(s)
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.kms_key_id { r("KMS Key", x); }
        if let Some(x) = &self.subnet_group { r("Subnet Group", x); }
        if let Some(x) = &self.cluster_parameter_group { r("Parameter Group", x); }
        for (m, _) in &self.members { r("Member", m); }
        if let Some(x) = &self.replication_source { r("Replication Source", x); }
        for x in &self.read_replica_identifiers { r("Read Replica", x); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.vpc_security_groups.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_CLUSTER_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws {} describe-db-clusters --db-cluster-identifier {}",
            self.engine_family().cli(),
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.cluster_identifier
    }

    fn name(&self) -> &str {
        &self.cluster_identifier
    }

    fn resource_type(&self) -> &str {
        self.listed_as.cluster_type()
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Running,
            "stopped" | "stopping" => ResourceState::Stopped,
            _ => ResourceState::Pending,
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
            self.cluster_identifier, self.engine, self.engine_version, self.engine_mode,
            self.status,
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Cluster".to_string(), self.cluster_identifier.clone()),
            (
                "Engine".to_string(),
                format!("{} {}", self.engine, self.engine_version),
            ),
            ("Mode".to_string(), self.engine_mode.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Members".to_string(), self.members.len().to_string()),
        ]
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(match self.engine_family() {
            RdsFamily::DocDb => format!(
                "https://{}.console.aws.amazon.com/docdb/home?region={}#cluster-details/{}",
                region, region, self.cluster_identifier
            ),
            fam => format!(
                "https://{}.console.aws.amazon.com/{}/home?region={}#database:id={};is-cluster=true",
                region,
                fam.cli(),
                region,
                self.cluster_identifier
            ),
        })
    }
}

// ── RdsSnapshot ───────────────────────────────────────────────────────────────

/// A DB snapshot — instance (`DescribeDBSnapshots`) or cluster
/// (`DescribeDBClusterSnapshots`). Both APIs default to self-owned snapshots
/// (manual + automated), which is what we want; shared/public are excluded.
#[derive(Debug, Clone)]
pub struct RdsSnapshot {
    /// See `RdsInstance::listed_as`.
    pub listed_as: RdsFamily,
    pub id: String,
    /// Source DB instance or cluster identifier.
    pub source: String,
    pub is_cluster: bool,
    pub engine: String,
    pub engine_version: String,
    /// "manual" / "automated" / "awsbackup" / …
    pub snapshot_type: String,
    pub allocated_storage: i32,
    pub status: String,
    /// 0–100; only meaningful while `status` is "creating".
    pub percent_progress: i32,
    pub encrypted: bool,
    pub created: Option<String>,
    pub kms_key_id: Option<String>,
    pub port: Option<i32>,
    pub vpc_id: Option<String>,
    /// Instance snapshots only (cluster snapshots span AZs).
    pub availability_zone: Option<String>,
    pub license_model: Option<String>,
    pub iam_auth_enabled: bool,
    pub storage_type: Option<String>,
    pub storage_throughput: Option<i32>,
    /// When the source DB/cluster was created (restore-vintage signal).
    pub source_created: Option<String>,
    /// The snapshot this one was copied from, when it's a copy.
    pub copy_source: Option<String>,
    pub tags: HashMap<String, String>,
}

impl RdsSnapshot {
    pub fn listed(mut self, family: RdsFamily) -> Self {
        self.listed_as = family;
        self
    }

    pub fn from_db(s: &aws_sdk_rds::types::DbSnapshot) -> Self {
        Self {
            listed_as: RdsFamily::Rds,
            id: s.db_snapshot_identifier().unwrap_or("").to_string(),
            source: s.db_instance_identifier().unwrap_or("").to_string(),
            is_cluster: false,
            engine: s.engine().unwrap_or("").to_string(),
            engine_version: s.engine_version().unwrap_or("").to_string(),
            snapshot_type: s.snapshot_type().unwrap_or("").to_string(),
            allocated_storage: s.allocated_storage().unwrap_or(0),
            status: s.status().unwrap_or("").to_string(),
            percent_progress: s.percent_progress().unwrap_or(0),
            encrypted: s.encrypted().unwrap_or(false),
            created: s.snapshot_create_time().map(fmt_dt),
            kms_key_id: s.kms_key_id().map(|s| s.to_string()),
            port: s.port(),
            vpc_id: s.vpc_id().map(|s| s.to_string()),
            availability_zone: s.availability_zone().map(|s| s.to_string()),
            license_model: s.license_model().map(|s| s.to_string()),
            iam_auth_enabled: s.iam_database_authentication_enabled().unwrap_or(false),
            storage_type: s.storage_type().map(|s| s.to_string()),
            storage_throughput: s.storage_throughput(),
            source_created: s.instance_create_time().map(fmt_dt),
            copy_source: s.source_db_snapshot_identifier().map(|s| s.to_string()),
            tags: s
                .tag_list()
                .iter()
                .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
                .collect(),
        }
    }

    pub fn from_cluster(s: &aws_sdk_rds::types::DbClusterSnapshot) -> Self {
        Self {
            listed_as: RdsFamily::Rds,
            id: s.db_cluster_snapshot_identifier().unwrap_or("").to_string(),
            source: s.db_cluster_identifier().unwrap_or("").to_string(),
            is_cluster: true,
            engine: s.engine().unwrap_or("").to_string(),
            engine_version: s.engine_version().unwrap_or("").to_string(),
            snapshot_type: s.snapshot_type().unwrap_or("").to_string(),
            allocated_storage: s.allocated_storage().unwrap_or(0),
            status: s.status().unwrap_or("").to_string(),
            percent_progress: s.percent_progress().unwrap_or(0),
            encrypted: s.storage_encrypted().unwrap_or(false),
            created: s.snapshot_create_time().map(fmt_dt),
            kms_key_id: s.kms_key_id().map(|s| s.to_string()),
            port: s.port(),
            vpc_id: s.vpc_id().map(|s| s.to_string()),
            availability_zone: None,
            license_model: s.license_model().map(|s| s.to_string()),
            iam_auth_enabled: s.iam_database_authentication_enabled().unwrap_or(false),
            storage_type: s.storage_type().map(|s| s.to_string()),
            storage_throughput: None,
            source_created: s.cluster_create_time().map(fmt_dt),
            copy_source: s.source_db_cluster_snapshot_arn().map(|s| s.to_string()),
            tags: s
                .tag_list()
                .iter()
                .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
                .collect(),
        }
    }
}

crate::sections! {
    pub enum RdsSnapshotDetailSection,
    pub static RDS_SNAPSHOT_SECTIONS = [
        Overview "Overview",
        Encryption "Encryption",
        Tags "Tags",
    ]
}

impl Resource for RdsSnapshot {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_SNAPSHOT_SECTIONS)
    }

    fn cli_command(&self) -> Option<String> {
        Some(if self.is_cluster {
            format!(
                "aws {} describe-db-cluster-snapshots --db-cluster-snapshot-identifier {}",
                RdsFamily::from_engine(&self.engine).cli(),
                crate::aws::resource::shell_quote(&self.id)
            )
        } else {
            format!(
                "aws rds describe-db-snapshots --db-snapshot-identifier {}",
                crate::aws::resource::shell_quote(&self.id)
            )
        })
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.id
    }

    fn resource_type(&self) -> &str {
        self.listed_as.snapshot_type()
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Available,
            "creating" => ResourceState::Creating,
            "deleting" | "deleted" => ResourceState::Deleting,
            "failed" | "incompatible-restore" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    /// System-generated snapshots (automated daily / AWS Backup) are the bulk
    /// of most accounts' lists — `a` hides them, like Redshift's automated
    /// snapshots. Manual snapshots always show.
    fn is_noise(&self) -> bool {
        self.snapshot_type != "manual"
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.id.clone(),
            self.source.clone(),
            self.engine.clone(),
            self.snapshot_type.clone(),
        ];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Snapshot ID".to_string(), self.id.clone()),
            (
                if self.is_cluster { "Source Cluster".to_string() } else { "Source DB".to_string() },
                self.source.clone(),
            ),
            ("Type".to_string(), self.snapshot_type.clone()),
            ("Engine".to_string(), format!("{} {}", self.engine, self.engine_version)),
            ("Status".to_string(), self.status.clone()),
            ("Allocated Storage".to_string(), format!("{} GiB", self.allocated_storage)),
            (
                "Encrypted".to_string(),
                if self.encrypted { "✓ yes".to_string() } else { "✗ no".to_string() },
            ),
        ];
        // Surface the encrypting KMS key (jumpable to KMS via the generic classifier).
        if let Some(kms) = &self.kms_key_id {
            rows.push(("KMS Key".to_string(), kms.clone()));
        }
        rows.push((
            "Created".to_string(),
            self.created.clone().unwrap_or_else(|| "—".to_string()),
        ));
        rows
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/rds/home?region={}#db-snapshot:id={}",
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

// ── Retained automated backups (#401) ───────────────────────────────────────

/// An automated backup that is a restore source with no live database
/// behind it here: `retained` (its instance or cluster was deleted with
/// backups kept) or `replicating` (copied into this Region from another).
/// Listed on the Snapshots tab beside the snapshots.
#[derive(Debug, Clone)]
pub struct RdsAutomatedBackup {
    pub arn: String,
    /// The deleted (or remote) instance / cluster identifier.
    pub source: String,
    pub source_arn: Option<String>,
    pub is_cluster: bool,
    /// `retained` / `replicating` / `active` / `creating` / `pending`.
    pub status: String,
    /// For `replicating`: the Region the source database lives in.
    pub source_region: Option<String>,
    pub engine: String,
    pub engine_version: String,
    pub earliest_restorable: Option<String>,
    pub latest_restorable: Option<String>,
    pub retention_days: Option<i32>,
    pub allocated_storage: Option<i32>,
    pub storage_type: Option<String>,
    /// `None` when the answer doesn't say — not the same as unencrypted.
    pub encrypted: Option<bool>,
    pub kms_key_id: Option<String>,
    /// The source database's VPC: for `replicating`, one in another Region.
    pub vpc_id: Option<String>,
    pub port: Option<i32>,
    pub source_created: Option<String>,
    pub backup_target: Option<String>,
    pub aws_backup_recovery_point: Option<String>,
    pub tags: HashMap<String, String>,
}

fn tag_map(tags: &[aws_sdk_rds::types::Tag]) -> HashMap<String, String> {
    tags.iter()
        .filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string())))
        .collect()
}

impl RdsAutomatedBackup {
    pub fn from_instance(b: &aws_sdk_rds::types::DbInstanceAutomatedBackup) -> Self {
        let w = b.restore_window();
        Self {
            arn: b.db_instance_automated_backups_arn().unwrap_or_default().to_string(),
            source: b.db_instance_identifier().unwrap_or_default().to_string(),
            source_arn: b.db_instance_arn().map(str::to_string),
            is_cluster: false,
            status: b.status().unwrap_or_default().to_string(),
            source_region: b.region().map(str::to_string),
            engine: b.engine().unwrap_or_default().to_string(),
            engine_version: b.engine_version().unwrap_or_default().to_string(),
            earliest_restorable: w.and_then(|w| w.earliest_time()).map(fmt_dt),
            latest_restorable: w.and_then(|w| w.latest_time()).map(fmt_dt),
            retention_days: b.backup_retention_period(),
            allocated_storage: b.allocated_storage(),
            storage_type: b.storage_type().map(str::to_string),
            encrypted: b.encrypted(),
            kms_key_id: b.kms_key_id().map(str::to_string),
            vpc_id: b.vpc_id().map(str::to_string),
            port: b.port(),
            source_created: b.instance_create_time().map(fmt_dt),
            backup_target: b.backup_target().map(str::to_string),
            aws_backup_recovery_point: b.aws_backup_recovery_point_arn().map(str::to_string),
            tags: tag_map(b.tag_list()),
        }
    }

    pub fn from_cluster(b: &aws_sdk_rds::types::DbClusterAutomatedBackup) -> Self {
        let w = b.restore_window();
        Self {
            arn: b.db_cluster_automated_backups_arn().unwrap_or_default().to_string(),
            source: b.db_cluster_identifier().unwrap_or_default().to_string(),
            source_arn: b.db_cluster_arn().map(str::to_string),
            is_cluster: true,
            status: b.status().unwrap_or_default().to_string(),
            source_region: b.region().map(str::to_string),
            engine: b.engine().unwrap_or_default().to_string(),
            engine_version: b.engine_version().unwrap_or_default().to_string(),
            earliest_restorable: w.and_then(|w| w.earliest_time()).map(fmt_dt),
            latest_restorable: w.and_then(|w| w.latest_time()).map(fmt_dt),
            retention_days: b.backup_retention_period(),
            allocated_storage: b.allocated_storage(),
            storage_type: b.storage_type().map(str::to_string),
            encrypted: b.storage_encrypted(),
            kms_key_id: b.kms_key_id().map(str::to_string),
            vpc_id: b.vpc_id().map(str::to_string),
            port: b.port(),
            source_created: b.cluster_create_time().map(fmt_dt),
            backup_target: None,
            aws_backup_recovery_point: b.aws_backup_recovery_point_arn().map(str::to_string),
            tags: tag_map(b.tag_list()),
        }
    }

    /// Worth its own row: the database is gone (`retained`) or lives in
    /// another Region (`replicating`). A live database's `active` backup
    /// is on that database's pane already.
    pub fn is_restore_source(&self) -> bool {
        matches!(self.status.as_str(), "retained" | "replicating")
    }

    /// `postgres 16.3`, or `—` when the answer names no engine.
    pub fn engine_label(&self) -> String {
        match format!("{} {}", self.engine, self.engine_version).trim() {
            "" => "—".to_string(),
            s => s.to_string(),
        }
    }

    /// Whether a jump from this pane into `service` can land. A retained
    /// backup's database is deleted (one of that name now is a different
    /// one), and a replicated backup's VPC is in the source's Region.
    pub fn jump_can_land(&self, service: ServiceType) -> bool {
        match self.status.as_str() {
            "retained" => service != ServiceType::RDS,
            "replicating" => service != ServiceType::VPC,
            _ => true,
        }
    }
}

crate::sections! {
    pub enum RdsAutomatedBackupDetailSection,
    pub static RDS_AUTOMATED_BACKUP_SECTIONS = [
        Overview "Overview",
        Tags "Tags",
    ]
}

impl Resource for RdsAutomatedBackup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_AUTOMATED_BACKUP_SECTIONS)
    }

    fn list_summary(&self) -> Option<String> {
        Some(match (&self.latest_restorable, self.status.as_str()) {
            (Some(t), _) => format!("restorable to {t}"),
            (None, s) => s.to_string(),
        })
    }

    fn cli_command(&self) -> Option<String> {
        Some(if self.is_cluster {
            format!(
                "aws rds describe-db-cluster-automated-backups --db-cluster-identifier {}",
                crate::aws::resource::shell_quote(&self.source)
            )
        } else {
            format!(
                "aws rds describe-db-instance-automated-backups --db-instance-automated-backups-arn {}",
                crate::aws::resource::shell_quote(&self.arn)
            )
        })
    }

    fn id(&self) -> &str {
        &self.arn
    }

    fn name(&self) -> &str {
        &self.source
    }

    fn resource_type(&self) -> &str {
        "RDS Automated Backup"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "retained" => ResourceState::Stopped,
            "replicating" | "active" => ResourceState::Available,
            "creating" | "pending" => ResourceState::Creating,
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
        let mut parts = vec![
            self.arn.clone(),
            self.source.clone(),
            self.engine.clone(),
            self.status.clone(),
            "automated backup".to_string(),
        ];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Automated Backup ARN".to_string(), self.arn.clone()),
            (if self.is_cluster { "Source Cluster" } else { "Source DB" }.to_string(), self.source.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Engine".to_string(), self.engine_label()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/rds/home?region={region}#automatedbackups:"
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Event subscriptions (#401) ──────────────────────────────────────────────

/// An RDS event subscription: which events, from which sources, go to
/// which SNS topic.
#[derive(Debug, Clone)]
pub struct RdsEventSubscription {
    pub name: String,
    pub arn: String,
    /// `active` / `no-permission` / `topic-not-exist` / `creating` / …
    pub status: String,
    pub enabled: bool,
    pub sns_topic_arn: Option<String>,
    /// `db-instance` / `db-cluster` / `db-snapshot` / … ; `None` = every
    /// source type.
    pub source_type: Option<String>,
    /// Empty = every source of that type.
    pub source_ids: Vec<String>,
    /// Empty = every category.
    pub categories: Vec<String>,
    pub created: Option<String>,
    pub tags: HashMap<String, String>,
}

impl RdsEventSubscription {
    pub fn from_sdk(e: &aws_sdk_rds::types::EventSubscription) -> Self {
        Self {
            name: e.cust_subscription_id().unwrap_or_default().to_string(),
            arn: e.event_subscription_arn().unwrap_or_default().to_string(),
            status: e.status().unwrap_or_default().to_string(),
            // Only an explicit `false` is disabled; absent isn't.
            enabled: e.enabled() != Some(false),
            sns_topic_arn: e.sns_topic_arn().map(str::to_string),
            source_type: e.source_type().filter(|s| !s.is_empty()).map(str::to_string),
            source_ids: e.source_ids_list().to_vec(),
            categories: e.event_categories_list().to_vec(),
            // A string on the wire (ISO 8601), unlike the other timestamps.
            created: e.subscription_creation_time().map(|t| {
                chrono::DateTime::parse_from_rfc3339(t)
                    .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_else(|_| t.to_string())
            }),
            tags: HashMap::new(),
        }
    }

    /// Why the subscription isn't delivering, when its status says so.
    pub fn status_problem(&self) -> Option<&'static str> {
        match self.status.as_str() {
            "no-permission" => Some("RDS can't publish to the topic — check the topic's access policy"),
            "topic-not-exist" => Some("the SNS topic was deleted"),
            _ => None,
        }
    }

    /// The jump-classifier key for one source id (`Source DB` → Instances,
    /// `Source Cluster` → Clusters, `Snapshot` → Snapshots, `Parameter
    /// Group` → Param Groups); other source types get a plain label.
    pub fn source_key(&self) -> &'static str {
        match self.source_type.as_deref() {
            Some("db-instance") => "Source DB",
            Some("db-cluster") => "Source Cluster",
            Some("db-snapshot") | Some("db-cluster-snapshot") => "Snapshot",
            Some("db-parameter-group") | Some("db-cluster-parameter-group") => "Parameter Group",
            Some("db-proxy") => "Proxy",
            _ => "Source",
        }
    }
}

crate::sections! {
    pub enum RdsEventSubscriptionDetailSection,
    pub static RDS_EVENT_SUBSCRIPTION_SECTIONS = [
        Overview "Overview",
        Sources "Sources",
    ]
}

impl Resource for RdsEventSubscription {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_EVENT_SUBSCRIPTION_SECTIONS)
    }

    fn list_summary(&self) -> Option<String> {
        let what = self.source_type.as_deref().unwrap_or("all sources");
        let n = if self.source_ids.is_empty() { "all".to_string() } else { self.source_ids.len().to_string() };
        Some(format!("{what} · {n}"))
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws rds describe-event-subscriptions --subscription-name {}",
            crate::aws::resource::shell_quote(&self.name)
        ))
    }

    fn id(&self) -> &str {
        &self.arn
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "RDS Event Subscription"
    }

    fn state(&self) -> ResourceState {
        if self.status_problem().is_some() {
            return ResourceState::Unavailable;
        }
        match self.status.as_str() {
            "active" if self.enabled => ResourceState::Available,
            "active" => ResourceState::Idle,
            "creating" | "modifying" => ResourceState::Pending,
            "deleting" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        if self.status == "active" && !self.enabled {
            return "disabled".to_string();
        }
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![self.name.clone(), self.arn.clone(), self.status.clone()];
        parts.extend(self.sns_topic_arn.clone());
        parts.extend(self.source_type.clone());
        parts.extend(self.source_ids.iter().cloned());
        parts.extend(self.categories.iter().cloned());
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("SNS Topic".to_string(), self.sns_topic_arn.clone().unwrap_or_else(|| "—".to_string())),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/rds/home?region={region}#event-subscriptions:"
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Recommendations (lazy, #401) ────────────────────────────────────────────

/// One `DescribeDBRecommendations` entry for a database.
#[derive(Debug, Clone, Default)]
pub struct RdsRecommendation {
    pub id: String,
    pub severity: String,
    pub status: String,
    pub category: Option<String>,
    /// The short issue ("detection") and fix ("recommendation") lines.
    pub detection: Option<String>,
    pub recommendation: Option<String>,
    pub reason: Option<String>,
    pub impact: Option<String>,
    /// `(title, description)` per recommended action.
    pub actions: Vec<(String, Option<String>)>,
    pub links: Vec<(String, String)>,
    pub updated: Option<String>,
}

/// Recommendation text arrives as Markdown; rows are plain text.
pub fn strip_markdown(s: &str) -> String {
    s.replace("**", "").replace('`', "").replace('\n', " ").trim().to_string()
}

impl RdsRecommendation {
    pub fn from_sdk(r: &aws_sdk_rds::types::DbRecommendation) -> Self {
        let md = |o: Option<&str>| o.map(strip_markdown).filter(|s| !s.is_empty());
        Self {
            id: r.recommendation_id().unwrap_or_default().to_string(),
            severity: r.severity().unwrap_or_default().to_string(),
            status: r.status().unwrap_or_default().to_string(),
            category: r.category().map(str::to_string),
            detection: md(r.detection()).or_else(|| md(r.type_detection())),
            recommendation: md(r.recommendation()).or_else(|| md(r.type_recommendation())),
            reason: md(r.reason()),
            impact: md(r.impact()),
            actions: r
                .recommended_actions()
                .iter()
                .map(|a| (a.title().map(strip_markdown).unwrap_or_default(), md(a.description())))
                .collect(),
            links: r
                .links()
                .iter()
                .filter_map(|l| Some((l.text().unwrap_or("link").to_string(), l.url()?.to_string())))
                .collect(),
            updated: r.updated_time().map(fmt_dt),
        }
    }

    /// Sort key: high first, informational last.
    pub fn severity_rank(&self) -> u8 {
        match self.severity.as_str() {
            "high" => 0,
            "medium" => 1,
            "low" => 2,
            _ => 3,
        }
    }
}

/// Active and pending recommendations for one database: `filter_name` is
/// `dbi-resource-id` (instance) or `cluster-resource-id` (cluster). Most
/// severe first.
pub async fn fetch_rds_recommendations(
    client: RdsClient,
    filter_name: &'static str,
    resource_id: String,
) -> Result<Vec<RdsRecommendation>> {
    let filters = vec![
        aws_sdk_rds::types::Filter::builder().name(filter_name).values(resource_id).build(),
        aws_sdk_rds::types::Filter::builder().name("status").values("active").values("pending").build(),
    ];
    let mut out = Vec::new();
    let mut paginator = client.describe_db_recommendations().set_filters(Some(filters)).into_paginator().send();
    while let Some(page) = paginator.next().await {
        let page = page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.extend(page.db_recommendations().iter().map(RdsRecommendation::from_sdk));
    }
    out.sort_by_key(|r| r.severity_rank());
    Ok(out)
}

// ── Performance Insights (lazy, `pi:*`) ──────────────────────────────────────
//
// The Perf Insights section is the console's dashboard in rows: DB load over
// the last hour (`db.load.avg`, average active sessions) against the vCPU
// count, the waits behind it, and the top SQL / users / hosts by load
// (`DescribeDimensionKeys`). Only meaningful when Performance Insights (now
// CloudWatch Database Insights) is enabled on the instance. PI calls take the
// instance's `DbiResourceId`, not its identifier.
//
// Top SQL is listed **tokenized** (literals replaced by `?`): a concrete
// statement can carry values (emails, a `PASSWORD '…'`), so the full text of
// one recent execution is fetched only on `e` (`fetch_rds_pi_sql_text`) and
// goes to `$EDITOR`, never into a row.

/// One ranked key from `DescribeDimensionKeys`: a SQL digest, user or host.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PiKey {
    /// The dimension's id (`db.sql_tokenized.id`) — what `e` resolves to the
    /// full text. `None` for users and hosts.
    pub id: Option<String>,
    pub label: String,
    /// Average active sessions over the window.
    pub load: f64,
    /// The wait this key spent most of its load on, and that wait's share
    /// of the key's load (0–1). Only for SQL.
    pub top_wait: Option<(String, f64)>,
}

/// An existing on-demand analysis report (`ListPerformanceAnalysisReports`).
/// neboto lists them; it never creates one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PiReport {
    pub id: String,
    pub status: String,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone)]
pub struct RdsPiData {
    /// (wait event name, average active sessions), highest first.
    pub waits: Vec<(String, f64)>,
    /// Average total DB load (active sessions) over the window.
    pub total_load: f64,
    /// Total DB load per period, oldest first (gaps as 0).
    pub series: Vec<f64>,
    /// The highest period's load and when it was ("HH:MM UTC").
    pub peak: Option<(f64, String)>,
    /// `os.general.numVCPUs` — the console's "Max vCPU" line. `None` when
    /// PI didn't report it (it comes from the OS counters).
    pub vcpus: Option<f64>,
    pub top_sql: std::result::Result<Vec<PiKey>, String>,
    pub top_users: std::result::Result<Vec<PiKey>, String>,
    pub top_hosts: std::result::Result<Vec<PiKey>, String>,
    /// `None` when the engine doesn't offer on-demand analysis (the call
    /// fails for a whole class of instance, so that stays silent); an
    /// `Err` only for a denial.
    pub reports: Option<std::result::Result<Vec<PiReport>, String>>,
}

/// The PI dimension groups for an engine's statements: `(tokenized,
/// concrete)`. DocumentDB reports queries, not SQL.
pub fn pi_statement_groups(engine: &str) -> (&'static str, &'static str) {
    if engine.starts_with("docdb") {
        ("db.query_tokenized", "db.query")
    } else {
        ("db.sql_tokenized", "db.sql")
    }
}

const PI_WINDOW_SECS: u64 = 3600;
const PI_PERIOD_SECS: i32 = 60;
const PI_TOP_SQL: i32 = 10;
const PI_TOP_OTHER: i32 = 5;

fn pi_window() -> (aws_sdk_pi::primitives::DateTime, aws_sdk_pi::primitives::DateTime) {
    let now = std::time::SystemTime::now();
    let start = now - std::time::Duration::from_secs(PI_WINDOW_SECS);
    (
        aws_sdk_pi::primitives::DateTime::from(start),
        aws_sdk_pi::primitives::DateTime::from(now),
    )
}

fn pi_err<E>(e: aws_sdk_pi::error::SdkError<E>) -> String
where
    E: aws_sdk_pi::error::ProvideErrorMetadata + std::error::Error + Send + Sync + 'static,
{
    crate::error::sdk_error_message(&e)
}

fn pi_group(
    group: &str,
    limit: i32,
) -> std::result::Result<aws_sdk_pi::types::DimensionGroup, String> {
    aws_sdk_pi::types::DimensionGroup::builder()
        .group(group)
        .limit(limit)
        .build()
        .map_err(|e| e.to_string())
}

/// Mean of a series, skipping PI's NaN gaps.
fn pi_mean(dps: &[aws_sdk_pi::types::DataPoint]) -> f64 {
    let vals: Vec<f64> = dps.iter().map(|d| d.value()).filter(|v| !v.is_nan()).collect();
    if vals.is_empty() {
        0.0
    } else {
        vals.iter().sum::<f64>() / vals.len() as f64
    }
}

fn pi_hhmm(t: &aws_sdk_pi::primitives::DateTime) -> String {
    chrono::DateTime::from_timestamp(t.secs(), 0)
        .map(|d| d.format("%H:%M UTC").to_string())
        .unwrap_or_default()
}

/// The ungrouped `db.load.avg` series as (values oldest first, peak).
pub fn pi_load_series(points: &[(f64, String)]) -> (Vec<f64>, Option<(f64, String)>) {
    let series: Vec<f64> = points.iter().map(|(v, _)| if v.is_nan() { 0.0 } else { *v }).collect();
    let peak = points
        .iter()
        .filter(|(v, _)| !v.is_nan())
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|(v, _)| *v > 0.0)
        .cloned();
    (series, peak)
}

/// The wait a key spent most of its load on: the largest partition, named
/// by the response's `PartitionKeys` at the same index.
pub fn pi_top_partition(names: &[String], partitions: &[f64], total: f64) -> Option<(String, f64)> {
    let (i, v) = partitions
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.is_nan() && **v > 0.0)
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))?;
    let name = names.get(i)?.clone();
    let share = if total > 0.0 { (v / total).min(1.0) } else { 0.0 };
    Some((name, share))
}

/// Top keys of one dimension group by load over the window. `label_dim` is
/// the dimension that names a row (`db.user.name`); `id_dim` the one `e`
/// resolves (`db.sql_tokenized.id`). With `by_wait`, each key also gets the
/// wait it spent most of its load on.
async fn pi_top_keys(
    pi: &aws_sdk_pi::Client,
    resource_id: &str,
    group: &str,
    limit: i32,
    by_wait: bool,
) -> std::result::Result<Vec<PiKey>, String> {
    let (start, end) = pi_window();
    let mut req = pi
        .describe_dimension_keys()
        .service_type(aws_sdk_pi::types::ServiceType::Rds)
        .identifier(resource_id)
        .start_time(start)
        .end_time(end)
        .metric("db.load.avg")
        .group_by(pi_group(group, limit)?);
    if by_wait {
        req = req.partition_by(pi_group("db.wait_event", 10)?);
    }
    let resp = req.send().await.map_err(pi_err)?;
    let wait_names: Vec<String> = resp
        .partition_keys()
        .iter()
        .map(|k| {
            k.dimensions()
                .get("db.wait_event.name")
                .cloned()
                .unwrap_or_else(|| "unknown".to_string())
        })
        .collect();
    let label_dim = match group {
        "db.user" => "db.user.name".to_string(),
        "db.host" => "db.host.name".to_string(),
        g => format!("{g}.statement"),
    };
    let id_dim = format!("{group}.id");
    let mut keys: Vec<PiKey> = resp
        .keys()
        .iter()
        .map(|k| {
            let dims = k.dimensions();
            let load = k.total().filter(|v| !v.is_nan()).unwrap_or(0.0);
            PiKey {
                id: dims.and_then(|d| d.get(&id_dim)).cloned(),
                label: dims
                    .and_then(|d| d.get(&label_dim).or_else(|| d.values().next()))
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string()),
                load,
                top_wait: if by_wait {
                    pi_top_partition(&wait_names, k.partitions(), load)
                } else {
                    None
                },
            }
        })
        .collect();
    keys.sort_by(|a, b| b.load.partial_cmp(&a.load).unwrap_or(std::cmp::Ordering::Equal));
    Ok(keys)
}

async fn pi_reports(pi: &aws_sdk_pi::Client, resource_id: &str) -> Option<std::result::Result<Vec<PiReport>, String>> {
    let resp = pi
        .list_performance_analysis_reports()
        .service_type(aws_sdk_pi::types::ServiceType::Rds)
        .identifier(resource_id)
        .max_results(25)
        .send()
        .await;
    let resp = match resp {
        Ok(r) => r,
        Err(e) => {
            let msg = pi_err(e);
            // Engines without on-demand analysis reject the call; only a
            // denial is worth a row.
            let denied = msg.contains("AccessDenied") || msg.contains("not authorized");
            return denied.then_some(Err(msg));
        }
    };
    let mut reports: Vec<(i64, PiReport)> = resp
        .analysis_reports()
        .iter()
        .map(|r| {
            let fmt = |t: Option<&aws_sdk_pi::primitives::DateTime>| t.map(fmt_dt).unwrap_or_default();
            (
                r.create_time().map(|t| t.secs()).unwrap_or(0),
                PiReport {
                    id: r.analysis_report_id().unwrap_or_default().to_string(),
                    status: r.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                    start: fmt(r.start_time()),
                    end: fmt(r.end_time()),
                },
            )
        })
        .collect();
    reports.sort_by_key(|r| std::cmp::Reverse(r.0));
    Some(Ok(reports.into_iter().map(|(_, r)| r).collect()))
}

/// The last hour of Performance Insights for one instance: load over time
/// and by wait (the one call whose failure fails the section), plus vCPUs,
/// top SQL / users / hosts and analysis reports, each failing on its own.
pub async fn fetch_rds_pi(pi: aws_sdk_pi::Client, dbi_resource_id: String, engine: String) -> Result<RdsPiData> {
    use aws_sdk_pi::types::{MetricQuery, ServiceType as PiServiceType};
    let to_err = |e: String| crate::error::Error::AwsSdk(e);

    let (start, end) = pi_window();
    let total_q = MetricQuery::builder()
        .metric("db.load.avg")
        .build()
        .map_err(|e| to_err(e.to_string()))?;
    let waits_q = MetricQuery::builder()
        .metric("db.load.avg")
        .group_by(pi_group("db.wait_event", 10).map_err(to_err)?)
        .build()
        .map_err(|e| to_err(e.to_string()))?;
    let load = pi
        .get_resource_metrics()
        .service_type(PiServiceType::Rds)
        .identifier(&dbi_resource_id)
        .metric_queries(total_q)
        .metric_queries(waits_q)
        .start_time(start)
        .end_time(end)
        .period_in_seconds(PI_PERIOD_SECS)
        .send();

    // A separate call: the OS counters aren't there on every engine, and an
    // unknown metric must not fail the load query.
    let vcpus = async {
        let q = MetricQuery::builder().metric("os.general.numVCPUs.avg").build().ok()?;
        let (start, end) = pi_window();
        let resp = pi
            .get_resource_metrics()
            .service_type(PiServiceType::Rds)
            .identifier(&dbi_resource_id)
            .metric_queries(q)
            .start_time(start)
            .end_time(end)
            .period_in_seconds(PI_PERIOD_SECS)
            .send()
            .await
            .ok()?;
        let v = pi_mean(resp.metric_list().first()?.data_points());
        (v > 0.0).then_some(v)
    };

    let (sql_group, _) = pi_statement_groups(&engine);
    let (load, vcpus, top_sql, top_users, top_hosts, reports) = tokio::join!(
        load,
        vcpus,
        pi_top_keys(&pi, &dbi_resource_id, sql_group, PI_TOP_SQL, true),
        pi_top_keys(&pi, &dbi_resource_id, "db.user", PI_TOP_OTHER, false),
        pi_top_keys(&pi, &dbi_resource_id, "db.host", PI_TOP_OTHER, false),
        pi_reports(&pi, &dbi_resource_id),
    );
    let load = load.map_err(|e| to_err(pi_err(e)))?;

    let mut waits: Vec<(String, f64)> = Vec::new();
    let mut total_load = 0.0;
    let mut series = Vec::new();
    let mut peak = None;
    for metric in load.metric_list() {
        match metric.key().and_then(|k| k.dimensions()) {
            // Grouped series carry the wait-event name in the dimension map.
            Some(m) if !m.is_empty() => {
                let name = m
                    .get("db.wait_event.name")
                    .or_else(|| m.values().next())
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string());
                waits.push((name, pi_mean(metric.data_points())));
            }
            // The ungrouped series is the total DB load.
            _ => {
                total_load = pi_mean(metric.data_points());
                let points: Vec<(f64, String)> = metric
                    .data_points()
                    .iter()
                    .map(|d| (d.value(), pi_hhmm(d.timestamp())))
                    .collect();
                (series, peak) = pi_load_series(&points);
            }
        }
    }
    waits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    Ok(RdsPiData {
        waits,
        total_load,
        series,
        peak,
        vcpus,
        top_sql,
        top_users,
        top_hosts,
        reports,
    })
}

/// `e` on a Top SQL row: the full text of one recent execution of the
/// digest, for `$EDITOR`. PI only details concrete statements, so this
/// finds the digest's top `db.sql.id` in the window and asks for its
/// statement. The text can contain literal values, which is why it's never
/// fetched until asked for and never put in a row.
pub async fn fetch_rds_pi_sql_text(
    pi: aws_sdk_pi::Client,
    dbi_resource_id: String,
    engine: String,
    digest_id: String,
    digest: String,
) -> Result<String> {
    let to_err = |e: String| crate::error::Error::AwsSdk(e);
    let (tokenized, concrete) = pi_statement_groups(&engine);
    let (start, end) = pi_window();
    let resp = pi
        .describe_dimension_keys()
        .service_type(aws_sdk_pi::types::ServiceType::Rds)
        .identifier(&dbi_resource_id)
        .start_time(start)
        .end_time(end)
        .metric("db.load.avg")
        .group_by(pi_group(concrete, 1).map_err(to_err)?)
        .filter(format!("{tokenized}.id"), &digest_id)
        .send()
        .await
        .map_err(|e| to_err(pi_err(e)))?;
    let concrete_id = resp
        .keys()
        .first()
        .and_then(|k| k.dimensions())
        .and_then(|d| d.get(&format!("{concrete}.id")))
        .cloned();

    let mut out = format!(
        "-- Performance Insights · top statement digest (literals normalised)\n-- digest id {digest_id}\n\n{digest}\n"
    );
    let Some(concrete_id) = concrete_id else {
        out.push_str("\n-- No execution of this digest in the last hour to show in full.\n");
        return Ok(out);
    };
    let details = pi
        .get_dimension_key_details()
        .service_type(aws_sdk_pi::types::ServiceType::Rds)
        .identifier(&dbi_resource_id)
        .group(concrete)
        .group_identifier(&concrete_id)
        .requested_dimensions("statement")
        .send()
        .await
        .map_err(|e| to_err(pi_err(e)))?;
    let detail = details
        .dimensions()
        .iter()
        .find(|d| d.dimension().is_some_and(|n| n.ends_with(".statement")));
    match detail.and_then(|d| d.value()) {
        Some(text) => {
            out.push_str(&format!("\n-- One recent execution, with its literal values\n\n{text}\n"));
        }
        None => out.push_str("\n-- The full text isn't available for this statement.\n"),
    }
    Ok(out)
}

// ── RdsParamGroup / RdsOptionGroup / RdsSubnetGroup ──────────────────────────
//
// The three supporting resource types the console gives dedicated pages:
// parameter groups (instance + cluster unified, like snapshots), option
// groups, and subnet groups. All stream as best-effort phases after the
// snapshots — a permission gap warns and never breaks the core load.

#[derive(Debug, Clone)]
pub struct RdsParamGroup {
    /// See `RdsInstance::listed_as`.
    pub listed_as: RdsFamily,
    pub name: String,
    pub arn: String,
    pub family: String,
    pub description: String,
    /// Cluster parameter group (`DescribeDBClusterParameterGroups`) vs
    /// instance (`DescribeDBParameterGroups`).
    pub is_cluster: bool,
    pub tags: HashMap<String, String>,
}

impl RdsParamGroup {
    pub fn listed(mut self, family: RdsFamily) -> Self {
        self.listed_as = family;
        self
    }

    pub fn from_sdk(g: &aws_sdk_rds::types::DbParameterGroup) -> Self {
        Self {
            listed_as: RdsFamily::Rds,
            name: g.db_parameter_group_name().unwrap_or("").to_string(),
            arn: g.db_parameter_group_arn().unwrap_or("").to_string(),
            family: g.db_parameter_group_family().unwrap_or("").to_string(),
            description: g.description().unwrap_or("").to_string(),
            is_cluster: false,
            tags: HashMap::new(),
        }
    }

    pub fn from_cluster_sdk(g: &aws_sdk_rds::types::DbClusterParameterGroup) -> Self {
        Self {
            listed_as: RdsFamily::Rds,
            name: g.db_cluster_parameter_group_name().unwrap_or("").to_string(),
            arn: g.db_cluster_parameter_group_arn().unwrap_or("").to_string(),
            family: g.db_parameter_group_family().unwrap_or("").to_string(),
            description: g.description().unwrap_or("").to_string(),
            is_cluster: true,
            tags: HashMap::new(),
        }
    }

    /// The `lazy.rds_parameters` key (name alone could collide across kinds).
    pub fn params_key(&self) -> String {
        format!(
            "{}:{}",
            if self.is_cluster { "cluster" } else { "db" },
            self.name
        )
    }
}

crate::sections! {
    pub enum RdsParamGroupDetailSection,
    pub static RDS_PARAM_GROUP_SECTIONS = [
        Overview "Overview",
        Parameters "Parameters" => crate::app::App::trigger_rds_parameters_load,
        Tags "Tags",
    ]
}

impl Resource for RdsParamGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_PARAM_GROUP_SECTIONS)
    }

    fn cli_command(&self) -> Option<String> {
        Some(if self.is_cluster {
            format!(
                "aws {} describe-db-cluster-parameter-groups --db-cluster-parameter-group-name {}",
                RdsFamily::from_param_family(&self.family).cli(),
                crate::aws::resource::shell_quote(&self.name)
            )
        } else {
            format!(
                "aws {} describe-db-parameter-groups --db-parameter-group-name {}",
                RdsFamily::from_param_family(&self.family).cli(),
                crate::aws::resource::shell_quote(&self.name)
            )
        })
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        self.listed_as.param_group_type()
    }

    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }

    /// The engine-default `default.*` groups exist in every account and can't
    /// be modified — `a` hides them.
    fn is_noise(&self) -> bool {
        self.name.starts_with("default.")
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((self.arn.clone(), &mut self.tags))
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.name,
            self.family,
            if self.is_cluster { "cluster" } else { "instance" },
            self.description,
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            (
                "Kind".to_string(),
                if self.is_cluster { "cluster".to_string() } else { "instance".to_string() },
            ),
            ("Family".to_string(), self.family.clone()),
            ("Description".to_string(), self.description.clone()),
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
            "https://{}.console.aws.amazon.com/rds/home?region={}#parameter-groups:",
            region, region
        ))
    }
}

/// One engine parameter (Parameters section rows). Only the fields the pane
/// shows — the full description is available via the CLI command.
#[derive(Debug, Clone)]
pub struct RdsParameter {
    pub name: String,
    pub value: Option<String>,
    /// "user" = explicitly overridden — the signal rows, sorted first.
    pub source: String,
    pub apply_type: String,
    pub is_modifiable: bool,
}

/// Parameter list cap — engine families carry 500+ mostly-default params.
pub const MAX_RDS_PARAMETERS: usize = 500;

/// Fetch a parameter group's parameters, user-overridden first, capped at
/// [`MAX_RDS_PARAMETERS`]. Returns `(params, total_count)` so the pane can
/// report what the cap hid.
pub async fn fetch_rds_parameters(
    client: RdsClient,
    name: String,
    is_cluster: bool,
) -> Result<(Vec<RdsParameter>, usize)> {
    let mut params: Vec<RdsParameter> = Vec::new();

    let from_sdk = |p: &aws_sdk_rds::types::Parameter| RdsParameter {
        name: p.parameter_name().unwrap_or("").to_string(),
        value: p.parameter_value().map(|s| s.to_string()),
        source: p.source().unwrap_or("").to_string(),
        apply_type: p.apply_type().unwrap_or("").to_string(),
        is_modifiable: p.is_modifiable().unwrap_or(false),
    };

    if is_cluster {
        let mut pg = client
            .describe_db_cluster_parameters()
            .db_cluster_parameter_group_name(&name)
            .into_paginator()
            .send();
        while let Some(page) = pg.next().await {
            let page = page
                .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
            params.extend(page.parameters().iter().map(from_sdk));
        }
    } else {
        let mut pg = client
            .describe_db_parameters()
            .db_parameter_group_name(&name)
            .into_paginator()
            .send();
        while let Some(page) = pg.next().await {
            let page = page
                .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
            params.extend(page.parameters().iter().map(from_sdk));
        }
    }

    let total = params.len();
    // User-overridden first (the reason anyone opens this pane), then by name.
    params.sort_by(|a, b| {
        let a_user = a.source == "user";
        let b_user = b.source == "user";
        b_user.cmp(&a_user).then_with(|| a.name.cmp(&b.name))
    });
    params.truncate(MAX_RDS_PARAMETERS);
    Ok((params, total))
}

/// One option inside an option group, pre-flattened for display.
#[derive(Debug, Clone)]
pub struct RdsOption {
    pub name: String,
    pub version: Option<String>,
    pub port: Option<i32>,
    /// (setting name, value) — modified settings only when the group has any.
    pub settings: Vec<(String, String)>,
    pub security_groups: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RdsOptionGroup {
    pub name: String,
    pub arn: String,
    pub description: String,
    pub engine: String,
    pub major_engine_version: String,
    pub vpc_id: Option<String>,
    pub options: Vec<RdsOption>,
    pub tags: HashMap<String, String>,
}

impl RdsOptionGroup {
    pub fn from_sdk(g: &aws_sdk_rds::types::OptionGroup) -> Self {
        let options: Vec<RdsOption> = g
            .options()
            .iter()
            .map(|o| RdsOption {
                name: o.option_name().unwrap_or("").to_string(),
                version: o.option_version().map(|s| s.to_string()),
                port: o.port(),
                settings: o
                    .option_settings()
                    .iter()
                    .filter_map(|s| {
                        Some((s.name()?.to_string(), s.value().unwrap_or("").to_string()))
                    })
                    .collect(),
                security_groups: o
                    .vpc_security_group_memberships()
                    .iter()
                    .filter_map(|m| m.vpc_security_group_id().map(|s| s.to_string()))
                    .collect(),
            })
            .collect();
        Self {
            name: g.option_group_name().unwrap_or("").to_string(),
            arn: g.option_group_arn().unwrap_or("").to_string(),
            description: g.option_group_description().unwrap_or("").to_string(),
            engine: g.engine_name().unwrap_or("").to_string(),
            major_engine_version: g.major_engine_version().unwrap_or("").to_string(),
            vpc_id: g.vpc_id().map(|s| s.to_string()),
            options,
            tags: HashMap::new(),
        }
    }
}

impl Resource for RdsOptionGroup {
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws rds describe-option-groups --option-group-name {}",
            crate::aws::resource::shell_quote(&self.name)
        ))
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "RDS Option Group"
    }

    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }

    /// The engine-default `default:*` groups exist for every engine — `a`
    /// hides them.
    fn is_noise(&self) -> bool {
        self.name.starts_with("default:")
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((self.arn.clone(), &mut self.tags))
    }

    fn search_text(&self) -> String {
        let opts: Vec<&str> = self.options.iter().map(|o| o.name.as_str()).collect();
        format!(
            "{} {} {} {}",
            self.name,
            self.engine,
            self.major_engine_version,
            opts.join(" "),
        )
    }

    // Complete as flat: overview rows + one block per option.
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            (
                "Engine".to_string(),
                format!("{} {}", self.engine, self.major_engine_version),
            ),
            ("Description".to_string(), self.description.clone()),
        ];
        if let Some(vpc) = &self.vpc_id {
            rows.push(("VPC".to_string(), vpc.clone()));
        }
        if !self.arn.is_empty() {
            rows.push(("ARN".to_string(), self.arn.clone()));
        }
        rows.push((String::new(), String::new()));
        rows.push((format!("Options ({})", self.options.len()), String::new()));
        if self.options.is_empty() {
            rows.push(("  · none configured".to_string(), String::new()));
        }
        for o in &self.options {
            rows.push((String::new(), String::new()));
            let title = match &o.version {
                Some(v) => format!("{} ({})", o.name, v),
                None => o.name.clone(),
            };
            rows.push((format!("  Option: {}", title), String::new()));
            if let Some(p) = o.port {
                rows.push(("  Port".to_string(), p.to_string()));
            }
            for sg in &o.security_groups {
                rows.push(("  Security Group".to_string(), sg.clone()));
            }
            for (k, v) in &o.settings {
                rows.push((format!("    {}", k), v.clone()));
            }
        }
        flat_tag_rows(&self.tags, &mut rows);
        rows
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/rds/home?region={}#option-groups:",
            region, region
        ))
    }
}

#[derive(Debug, Clone)]
pub struct RdsSubnetGroup {
    /// See `RdsInstance::listed_as`. Subnet groups have no engine: one group
    /// serves RDS, DocumentDB and Neptune alike, so every list shows them all.
    pub listed_as: RdsFamily,
    pub name: String,
    pub arn: String,
    pub description: String,
    pub vpc_id: Option<String>,
    pub status: String,
    /// (subnet id, AZ, status).
    pub subnets: Vec<(String, String, String)>,
    pub network_types: Vec<String>,
    pub tags: HashMap<String, String>,
}

impl RdsSubnetGroup {
    pub fn listed(mut self, family: RdsFamily) -> Self {
        self.listed_as = family;
        self
    }

    pub fn from_sdk(g: &aws_sdk_rds::types::DbSubnetGroup) -> Self {
        Self {
            listed_as: RdsFamily::Rds,
            name: g.db_subnet_group_name().unwrap_or("").to_string(),
            arn: g.db_subnet_group_arn().unwrap_or("").to_string(),
            description: g.db_subnet_group_description().unwrap_or("").to_string(),
            vpc_id: g.vpc_id().map(|s| s.to_string()),
            status: g.subnet_group_status().unwrap_or("").to_string(),
            subnets: g
                .subnets()
                .iter()
                .map(|s| {
                    (
                        s.subnet_identifier().unwrap_or("").to_string(),
                        s.subnet_availability_zone()
                            .and_then(|z| z.name())
                            .unwrap_or("")
                            .to_string(),
                        s.subnet_status().unwrap_or("").to_string(),
                    )
                })
                .collect(),
            network_types: g
                .supported_network_types()
                .iter()
                .map(|s| s.to_string())
                .collect(),
            tags: HashMap::new(),
        }
    }
}

impl Resource for RdsSubnetGroup {
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws {} describe-db-subnet-groups --db-subnet-group-name {}",
            self.listed_as.cli(),
            crate::aws::resource::shell_quote(&self.name)
        ))
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        self.listed_as.subnet_group_type()
    }

    fn state(&self) -> ResourceState {
        if self.status == "Complete" {
            ResourceState::Available
        } else {
            ResourceState::Pending
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((self.arn.clone(), &mut self.tags))
    }

    fn search_text(&self) -> String {
        let subnets: Vec<&str> = self.subnets.iter().map(|(id, _, _)| id.as_str()).collect();
        format!(
            "{} {} {} {}",
            self.name,
            self.vpc_id.as_deref().unwrap_or(""),
            self.description,
            subnets.join(" "),
        )
    }

    // Complete as flat: subnet ids and the VPC are key-value rows, so the
    // generic classifier makes them Enter-jumpable.
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            ("Description".to_string(), self.description.clone()),
            ("Status".to_string(), self.status.clone()),
        ];
        if let Some(vpc) = &self.vpc_id {
            rows.push(("VPC".to_string(), vpc.clone()));
        }
        if !self.network_types.is_empty() {
            rows.push(("Network Types".to_string(), self.network_types.join(", ")));
        }
        if !self.arn.is_empty() {
            rows.push(("ARN".to_string(), self.arn.clone()));
        }
        rows.push((String::new(), String::new()));
        rows.push((format!("Subnets ({})", self.subnets.len()), String::new()));
        for (id, az, status) in &self.subnets {
            let label = if status == "Active" {
                az.clone()
            } else {
                format!("{} · ⚠ {}", az, status)
            };
            rows.push((format!("  {}", label), id.clone()));
        }
        flat_tag_rows(&self.tags, &mut rows);
        rows
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/rds/home?region={}#db-subnet-groups-list:",
            region, region
        ))
    }
}

// ── Aurora global databases (Global sub-tab) ─────────────────────────────────

/// One regional cluster in a global database.
#[derive(Debug, Clone, PartialEq)]
pub struct RdsGlobalMember {
    pub cluster_arn: String,
    pub is_writer: bool,
    /// `connected` / `pending-resync` / …; None for the writer.
    pub sync_status: Option<String>,
    pub write_forwarding: Option<String>,
    /// Reader clusters fed by this member (their ARNs).
    pub readers: Vec<String>,
}

impl RdsGlobalMember {
    /// The region and cluster name from the ARN
    /// (`arn:aws:rds:<region>:<acct>:cluster:<name>`); empty when it isn't one.
    pub fn region_and_name(&self) -> (String, String) {
        let parts: Vec<&str> = self.cluster_arn.splitn(7, ':').collect();
        match parts.as_slice() {
            [_, _, _, region, _, _, name] => (region.to_string(), name.to_string()),
            _ => (String::new(), self.cluster_arn.clone()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RdsGlobalCluster {
    pub id: String,
    pub arn: String,
    pub status: String,
    pub engine: String,
    pub engine_version: String,
    pub database_name: Option<String>,
    pub storage_encrypted: bool,
    pub deletion_protection: bool,
    /// The writer endpoint that follows the primary across a failover.
    pub endpoint: Option<String>,
    /// `(status, from cluster ARN, to cluster ARN, data loss allowed)` while a
    /// failover or switchover is recorded.
    pub failover: Option<(String, String, String, bool)>,
    pub members: Vec<RdsGlobalMember>,
    pub tags: HashMap<String, String>,
}

impl RdsGlobalCluster {
    pub fn from_sdk(g: &aws_sdk_rds::types::GlobalCluster) -> Self {
        Self {
            id: g.global_cluster_identifier().unwrap_or("").to_string(),
            arn: g.global_cluster_arn().unwrap_or("").to_string(),
            status: g.status().unwrap_or("").to_string(),
            engine: g.engine().unwrap_or("").to_string(),
            engine_version: g.engine_version().unwrap_or("").to_string(),
            database_name: g.database_name().map(|s| s.to_string()),
            storage_encrypted: g.storage_encrypted().unwrap_or(false),
            deletion_protection: g.deletion_protection().unwrap_or(false),
            endpoint: g.endpoint().map(|s| s.to_string()),
            failover: g.failover_state().map(|f| {
                (
                    f.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                    f.from_db_cluster_arn().unwrap_or("").to_string(),
                    f.to_db_cluster_arn().unwrap_or("").to_string(),
                    f.is_data_loss_allowed().unwrap_or(false),
                )
            }),
            members: g
                .global_cluster_members()
                .iter()
                .map(|m| RdsGlobalMember {
                    cluster_arn: m.db_cluster_arn().unwrap_or("").to_string(),
                    is_writer: m.is_writer().unwrap_or(false),
                    sync_status: m.synchronization_status().map(|s| s.as_str().to_string()),
                    write_forwarding: m.global_write_forwarding_status().map(|s| s.as_str().to_string()),
                    readers: m.readers().iter().map(|s| s.to_string()).collect(),
                })
                .collect(),
            tags: g
                .tag_list()
                .iter()
                .filter_map(|t| Some((t.key()?.to_string(), t.value().unwrap_or("").to_string())))
                .collect(),
        }
    }
}

impl Resource for RdsGlobalCluster {
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws rds describe-global-clusters --global-cluster-identifier {}",
            crate::aws::resource::shell_quote(&self.id)
        ))
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.id
    }

    fn resource_type(&self) -> &str {
        "RDS Global Database"
    }

    fn list_summary(&self) -> Option<String> {
        let s = format!("{} {} · {} regions", self.engine, self.engine_version, self.members.len());
        Some(s.trim().to_string())
    }

    fn state(&self) -> ResourceState {
        if self.status == "available" {
            ResourceState::Available
        } else {
            ResourceState::Pending
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let members: Vec<String> = self
            .members
            .iter()
            .map(|m| {
                let (region, name) = m.region_and_name();
                format!("{region} {name}")
            })
            .collect();
        format!("{} {} {} {}", self.id, self.engine, self.engine_version, members.join(" "))
    }

    // Flat: members are key-value rows, the failover state is a few more.
    fn details(&self) -> Vec<(String, String)> {
        let yn = |b: bool| if b { "Yes" } else { "No" }.to_string();
        let mut rows = vec![
            ("Global Database".to_string(), self.id.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Engine".to_string(), format!("{} {}", self.engine, self.engine_version)),
        ];
        if let Some(db) = &self.database_name {
            rows.push(("Database".to_string(), db.clone()));
        }
        rows.push(("Encrypted".to_string(), yn(self.storage_encrypted)));
        rows.push(("Deletion Protection".to_string(), yn(self.deletion_protection)));
        if let Some(e) = &self.endpoint {
            rows.push(("Writer Endpoint".to_string(), e.clone()));
        }
        if !self.arn.is_empty() {
            rows.push(("ARN".to_string(), self.arn.clone()));
        }
        if let Some((status, from, to, loss)) = &self.failover {
            rows.push((String::new(), String::new()));
            rows.push(("Failover".to_string(), String::new()));
            rows.push(("  Status".to_string(), format!("⚠ {status}")));
            rows.push(("  From".to_string(), from.clone()));
            rows.push(("  To".to_string(), to.clone()));
            rows.push(("  Data Loss Allowed".to_string(), yn(*loss)));
        }
        rows.push((String::new(), String::new()));
        rows.push((format!("Members ({})", self.members.len()), String::new()));
        // Writer first, then secondaries by region.
        let mut members: Vec<&RdsGlobalMember> = self.members.iter().collect();
        members.sort_by_key(|m| (!m.is_writer, m.region_and_name()));
        for m in members {
            let (region, name) = m.region_and_name();
            let role = if m.is_writer { "primary" } else { "secondary" };
            rows.push((format!("  {role} · {region}"), name));
            if let Some(s) = &m.sync_status {
                let s = if s == "connected" { s.clone() } else { format!("⚠ {s}") };
                rows.push(("    Sync".to_string(), s));
            }
            if let Some(w) = &m.write_forwarding {
                rows.push(("    Write Forwarding".to_string(), w.clone()));
            }
            for r in &m.readers {
                rows.push(("    Reader".to_string(), r.clone()));
            }
        }
        flat_tag_rows(&self.tags, &mut rows);
        rows
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/rds/home?region={region}#global-databases:"
        ))
    }
}

// ── RDS Proxy (Proxies sub-tab) ──────────────────────────────────────────────

/// One database credential a proxy logs in with. The secret is a Secrets
/// Manager **reference** — shown, never resolved.
#[derive(Debug, Clone)]
pub struct RdsProxyAuth {
    pub description: Option<String>,
    pub user_name: Option<String>,
    pub auth_scheme: Option<String>,
    pub secret_arn: Option<String>,
    pub iam_auth: Option<String>,
    pub client_password_auth_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RdsProxy {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub engine_family: String,
    pub endpoint: Option<String>,
    pub vpc_id: Option<String>,
    pub subnet_ids: Vec<String>,
    pub security_group_ids: Vec<String>,
    pub role_arn: Option<String>,
    pub require_tls: bool,
    pub idle_client_timeout: Option<i32>,
    pub debug_logging: bool,
    pub default_auth_scheme: Option<String>,
    pub auth: Vec<RdsProxyAuth>,
    pub endpoint_network_type: Option<String>,
    pub target_network_type: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    /// The proxy's additional endpoints (the default one is the proxy's own
    /// `endpoint`), from the load's region-wide `DescribeDBProxyEndpoints`.
    pub endpoints: Vec<RdsProxyEndpoint>,
    /// Why `endpoints` couldn't be listed — the section says so rather than
    /// "none".
    pub endpoints_error: Option<String>,
    pub tags: HashMap<String, String>,
}

/// An additional proxy endpoint: often `READ_ONLY`, often in another VPC,
/// with its own subnets and security groups.
#[derive(Debug, Clone, Default)]
pub struct RdsProxyEndpoint {
    pub name: String,
    pub arn: String,
    pub proxy_name: String,
    pub status: String,
    pub endpoint: Option<String>,
    /// `READ_WRITE` / `READ_ONLY`.
    pub target_role: Option<String>,
    pub vpc_id: Option<String>,
    pub subnet_ids: Vec<String>,
    pub security_group_ids: Vec<String>,
    pub network_type: Option<String>,
    pub is_default: bool,
}

impl RdsProxyEndpoint {
    pub fn from_sdk(e: &aws_sdk_rds::types::DbProxyEndpoint) -> Self {
        Self {
            name: e.db_proxy_endpoint_name().unwrap_or_default().to_string(),
            arn: e.db_proxy_endpoint_arn().unwrap_or_default().to_string(),
            proxy_name: e.db_proxy_name().unwrap_or_default().to_string(),
            status: e.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            endpoint: non_empty(e.endpoint()),
            target_role: e.target_role().map(|r| r.as_str().to_string()),
            vpc_id: non_empty(e.vpc_id()),
            subnet_ids: e.vpc_subnet_ids().to_vec(),
            security_group_ids: e.vpc_security_group_ids().to_vec(),
            network_type: e.endpoint_network_type().map(|t| t.as_str().to_string()),
            is_default: e.is_default().unwrap_or(false),
        }
    }
}

/// Every proxy endpoint in the region (`DescribeDBProxyEndpoints` with no
/// proxy name).
async fn fetch_rds_proxy_endpoints(client: &RdsClient) -> std::result::Result<Vec<RdsProxyEndpoint>, String> {
    let mut out = Vec::new();
    let mut pages = client.describe_db_proxy_endpoints().into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(page.db_proxy_endpoints().iter().map(RdsProxyEndpoint::from_sdk));
    }
    Ok(out)
}

/// Give each proxy its additional endpoints, by name. The default endpoint
/// is skipped: it's the proxy's own `endpoint`, in the proxy's own network.
pub fn attach_proxy_endpoints(proxies: &mut [RdsProxy], endpoints: Vec<RdsProxyEndpoint>) {
    for e in endpoints.into_iter().filter(|e| !e.is_default) {
        if let Some(p) = proxies.iter_mut().find(|p| p.name == e.proxy_name) {
            p.endpoints.push(e);
        }
    }
    for p in proxies {
        p.endpoints.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// The tag block a flat `details()` pane ends with (list-time tags, #228).
fn flat_tag_rows(tags: &HashMap<String, String>, rows: &mut Vec<(String, String)>) {
    if tags.is_empty() {
        return;
    }
    rows.push((String::new(), String::new()));
    rows.push((format!("Tags ({})", tags.len()), String::new()));
    let mut sorted: Vec<_> = tags.iter().collect();
    sorted.sort();
    rows.extend(sorted.into_iter().map(|(k, v)| (format!("  {k}"), v.clone())));
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.filter(|v| !v.is_empty()).map(str::to_string)
}

impl RdsProxy {
    pub fn from_sdk(p: &aws_sdk_rds::types::DbProxy) -> Self {
        Self {
            name: p.db_proxy_name().unwrap_or_default().to_string(),
            arn: p.db_proxy_arn().unwrap_or_default().to_string(),
            status: p.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            engine_family: p.engine_family().unwrap_or_default().to_string(),
            endpoint: non_empty(p.endpoint()),
            vpc_id: non_empty(p.vpc_id()),
            subnet_ids: p.vpc_subnet_ids().to_vec(),
            security_group_ids: p.vpc_security_group_ids().to_vec(),
            role_arn: non_empty(p.role_arn()),
            require_tls: p.require_tls().unwrap_or(false),
            idle_client_timeout: p.idle_client_timeout(),
            debug_logging: p.debug_logging().unwrap_or(false),
            default_auth_scheme: non_empty(p.default_auth_scheme()),
            auth: p
                .auth()
                .iter()
                .map(|a| RdsProxyAuth {
                    description: non_empty(a.description()),
                    user_name: non_empty(a.user_name()),
                    auth_scheme: a.auth_scheme().map(|x| x.as_str().to_string()),
                    secret_arn: non_empty(a.secret_arn()),
                    iam_auth: a.iam_auth().map(|x| x.as_str().to_string()),
                    client_password_auth_type: a
                        .client_password_auth_type()
                        .map(|x| x.as_str().to_string()),
                })
                .collect(),
            endpoint_network_type: p.endpoint_network_type().map(|x| x.as_str().to_string()),
            target_network_type: p
                .target_connection_network_type()
                .map(|x| x.as_str().to_string()),
            created: p.created_date().map(fmt_dt),
            updated: p.updated_date().map(fmt_dt),
            endpoints: Vec::new(),
            endpoints_error: None,
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum RdsProxyDetailSection,
    pub static RDS_PROXY_SECTIONS = [
        Overview "Overview",
        Targets "Targets" => crate::app::App::trigger_rds_proxy_targets_load,
        Endpoints "Endpoints",
        Tags "Tags",
    ]
}

impl Resource for RdsProxy {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&RDS_PROXY_SECTIONS)
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        for x in &self.subnet_ids { r("Subnet", x); }
        if let Some(x) = &self.vpc_id { r("VPC", x); }
        if let Some(x) = &self.role_arn { r("IAM Role", x); }
        for a in &self.auth {
            if let Some(x) = &a.secret_arn { r("Secret", x); }
        }
        for e in &self.endpoints {
            for x in &e.subnet_ids { r("Subnet", x); }
            if let Some(x) = &e.vpc_id { r("VPC", x); }
        }
        v
    }

    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((self.arn.clone(), &mut self.tags))
    }

    /// The proxy's own groups, then any its additional endpoints add, so `N`
    /// covers a cross-VPC read-only endpoint too.
    fn security_group_ids(&self) -> Vec<String> {
        let mut ids = self.security_group_ids.clone();
        for sg in self.endpoints.iter().flat_map(|e| &e.security_group_ids) {
            if !ids.contains(sg) {
                ids.push(sg.clone());
            }
        }
        ids
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws rds describe-db-proxies --db-proxy-name {}",
            crate::aws::resource::shell_quote(&self.name)
        ))
    }

    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "RDS Proxy"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Available,
            "creating" => ResourceState::Creating,
            "deleting" => ResourceState::Deleting,
            "modifying" | "reactivating" | "suspending" => ResourceState::Pending,
            "suspended" => ResourceState::Stopped,
            "" => ResourceState::stateless(),
            // incompatible-network / insufficient-resource-limits
            _ => ResourceState::Unavailable,
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.status, || self.state())
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    /// Carries the ARN as a word: a `db-proxy:prx-…` ARN jump resolves
    /// through it (the ARN names the proxy's resource id, not its name).
    fn search_text(&self) -> String {
        let mut s = format!(
            "{} {} {} {} {} {}",
            self.name,
            self.arn,
            self.engine_family,
            self.status,
            self.endpoint.as_deref().unwrap_or(""),
            self.vpc_id.as_deref().unwrap_or(""),
        );
        for e in &self.endpoints {
            s.push(' ');
            s.push_str(&e.name);
            if let Some(h) = &e.endpoint {
                s.push(' ');
                s.push_str(h);
            }
        }
        s
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Engine Family".to_string(), self.engine_family.clone()),
        ];
        if let Some(e) = &self.endpoint {
            rows.push(("Endpoint".to_string(), e.clone()));
        }
        if !self.arn.is_empty() {
            rows.push(("ARN".to_string(), self.arn.clone()));
        }
        rows
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/rds/home?region={}#proxy:id={}",
            region, region, self.name
        ))
    }
}

/// A proxy target group's connection-pool settings (Targets section).
#[derive(Debug, Clone)]
pub struct RdsProxyTargetGroup {
    pub name: String,
    pub is_default: bool,
    pub status: Option<String>,
    pub max_connections_percent: Option<i32>,
    pub max_idle_connections_percent: Option<i32>,
    pub borrow_timeout_secs: Option<i32>,
    pub session_pinning_filters: Vec<String>,
    pub init_query: Option<String>,
}

/// One database a proxy routes to, with its health.
#[derive(Debug, Clone)]
pub struct RdsProxyTarget {
    pub target_group: String,
    /// RDS_INSTANCE / RDS_SERVERLESS_ENDPOINT / TRACKED_CLUSTER.
    pub kind: String,
    /// The instance or cluster identifier (`RdsResourceId`).
    pub resource_id: Option<String>,
    pub tracked_cluster: Option<String>,
    pub endpoint: Option<String>,
    pub port: Option<i32>,
    pub role: Option<String>,
    pub health_state: Option<String>,
    pub health_reason: Option<String>,
    pub health_description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RdsProxyTargets {
    pub groups: Vec<RdsProxyTargetGroup>,
    pub targets: Vec<RdsProxyTarget>,
}

/// `DescribeDBProxyTargetGroups`, then `DescribeDBProxyTargets` per group (a
/// proxy has a single `default` group today, so two calls in practice).
pub async fn fetch_rds_proxy_targets(client: RdsClient, proxy: String) -> Result<RdsProxyTargets> {
    let sdk = crate::error::Error::AwsSdk;
    let mut groups = Vec::new();
    let mut pages = client
        .describe_db_proxy_target_groups()
        .db_proxy_name(&proxy)
        .into_paginator()
        .send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| sdk(crate::error::sdk_error_message(&e)))?;
        for g in page.target_groups() {
            let pool = g.connection_pool_config();
            groups.push(RdsProxyTargetGroup {
                name: g.target_group_name().unwrap_or_default().to_string(),
                is_default: g.is_default().unwrap_or(false),
                status: non_empty(g.status()),
                max_connections_percent: pool.and_then(|p| p.max_connections_percent()),
                max_idle_connections_percent: pool.and_then(|p| p.max_idle_connections_percent()),
                borrow_timeout_secs: pool.and_then(|p| p.connection_borrow_timeout()),
                session_pinning_filters: pool
                    .map(|p| p.session_pinning_filters().to_vec())
                    .unwrap_or_default(),
                init_query: pool.and_then(|p| non_empty(p.init_query())),
            });
        }
    }

    let mut targets = Vec::new();
    for g in &groups {
        let mut pages = client
            .describe_db_proxy_targets()
            .db_proxy_name(&proxy)
            .target_group_name(&g.name)
            .into_paginator()
            .send();
        while let Some(page) = pages.next().await {
            let page = page.map_err(|e| sdk(crate::error::sdk_error_message(&e)))?;
            for t in page.targets() {
                let health = t.target_health();
                targets.push(RdsProxyTarget {
                    target_group: g.name.clone(),
                    kind: t.r#type().map(|x| x.as_str().to_string()).unwrap_or_default(),
                    resource_id: non_empty(t.rds_resource_id()),
                    tracked_cluster: non_empty(t.tracked_cluster_id()),
                    endpoint: non_empty(t.endpoint()),
                    port: t.port(),
                    role: t.role().map(|x| x.as_str().to_string()),
                    health_state: health.and_then(|h| h.state()).map(|x| x.as_str().to_string()),
                    health_reason: health.and_then(|h| h.reason()).map(|x| x.as_str().to_string()),
                    health_description: health.and_then(|h| non_empty(h.description())),
                });
            }
        }
    }
    // Tracked clusters first (they own the instance rows), then by id.
    targets.sort_by(|a, b| {
        (a.kind != "TRACKED_CLUSTER", &a.resource_id).cmp(&(b.kind != "TRACKED_CLUSTER", &b.resource_id))
    });
    Ok(RdsProxyTargets { groups, targets })
}

// ── DB log files (lazy `DescribeDBLogFiles` + on-demand download) ────────────

/// Newest-first cap for the Logs section.
pub const MAX_RDS_LOG_FILES: usize = 100;
/// Lines pulled when opening a log file in the editor.
const RDS_LOG_TAIL_LINES: i32 = 5000;

#[derive(Debug, Clone)]
pub struct RdsLogFile {
    pub name: String,
    pub size_bytes: i64,
    pub last_written: Option<String>,
}

/// List an instance's native DB log files (error/, postgresql.log.*, …),
/// newest first, capped at [`MAX_RDS_LOG_FILES`]. Returns `(files, total)`.
pub async fn fetch_rds_log_files(
    client: RdsClient,
    db_id: String,
) -> Result<(Vec<RdsLogFile>, usize)> {
    let mut files: Vec<(i64, RdsLogFile)> = Vec::new();
    let mut pg = client
        .describe_db_log_files()
        .db_instance_identifier(&db_id)
        .into_paginator()
        .send();
    while let Some(page) = pg.next().await {
        let page =
            page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for f in page.describe_db_log_files() {
            let written_ms = f.last_written().unwrap_or(0);
            files.push((
                written_ms,
                RdsLogFile {
                    name: f.log_file_name().unwrap_or("").to_string(),
                    size_bytes: f.size().unwrap_or(0),
                    last_written: (written_ms > 0).then(|| {
                        fmt_dt(&aws_sdk_rds::primitives::DateTime::from_millis(written_ms))
                    }),
                },
            ));
        }
    }
    let total = files.len();
    files.sort_by_key(|(written, _)| std::cmp::Reverse(*written));
    files.truncate(MAX_RDS_LOG_FILES);
    Ok((files.into_iter().map(|(_, f)| f).collect(), total))
}

/// Download the most recent lines of one log file (the `e`-on-a-log-row
/// editor path). A partial read is prefixed with a truncation note.
pub async fn fetch_rds_log_tail(
    client: RdsClient,
    db_id: String,
    file_name: String,
) -> Result<String> {
    let resp = client
        .download_db_log_file_portion()
        .db_instance_identifier(&db_id)
        .log_file_name(&file_name)
        // With no marker this returns the most recent N lines.
        .number_of_lines(RDS_LOG_TAIL_LINES)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let data = resp.log_file_data().unwrap_or("").to_string();
    if data.is_empty() {
        return Ok(format!("({} is empty)\n", file_name));
    }
    Ok(if resp.additional_data_pending().unwrap_or(false) {
        format!(
            "── {} — most recent {} lines (file continues above) ──\n{}",
            file_name, RDS_LOG_TAIL_LINES, data
        )
    } else {
        format!("── {} ──\n{}", file_name, data)
    })
}

// ── Pending maintenance actions (lazy, `DescribePendingMaintenanceActions`) ──

/// One pending maintenance action on an instance or cluster (OS patch,
/// certificate rotation, engine upgrade …).
#[derive(Debug, Clone)]
pub struct RdsPendingAction {
    pub action: String,
    pub description: Option<String>,
    pub opt_in_status: Option<String>,
    /// The date the action will actually run (the effective schedule).
    pub current_apply_date: Option<String>,
    /// Applied in the next maintenance window after this date.
    pub auto_applied_after: Option<String>,
    /// Hard deadline — applied regardless of windows after this date.
    pub forced_apply_date: Option<String>,
}

/// Fetch the pending maintenance actions for one resource (instance or
/// cluster), addressed by ARN. Empty = nothing scheduled (the common case).
pub async fn fetch_rds_pending_maintenance(
    client: RdsClient,
    arn: String,
) -> Result<Vec<RdsPendingAction>> {
    let resp = client
        .describe_pending_maintenance_actions()
        .resource_identifier(&arn)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut actions = Vec::new();
    for res in resp.pending_maintenance_actions() {
        for a in res.pending_maintenance_action_details() {
            actions.push(RdsPendingAction {
                action: a.action().unwrap_or("").to_string(),
                description: a.description().map(|s| s.to_string()),
                opt_in_status: a.opt_in_status().map(|s| s.to_string()),
                current_apply_date: a.current_apply_date().map(fmt_dt),
                auto_applied_after: a.auto_applied_after_date().map(fmt_dt),
                forced_apply_date: a.forced_apply_date().map(fmt_dt),
            });
        }
    }
    Ok(actions)
}

// ── Custom cluster endpoints (lazy, `DescribeDBClusterEndpoints`) ────────────

/// A user-defined cluster endpoint: a DNS name that targets a chosen subset of
/// the cluster's instances (the built-in writer and reader are on the cluster
/// itself).
#[derive(Debug, Clone, PartialEq)]
pub struct RdsClusterEndpoint {
    pub id: String,
    pub endpoint: String,
    pub status: String,
    /// `READER` (reads balanced over the members) or `ANY` (reads and writes).
    pub kind: String,
    /// Instances always in the endpoint; empty means "every instance not excluded".
    pub static_members: Vec<String>,
    pub excluded_members: Vec<String>,
}

impl RdsClusterEndpoint {
    pub fn from_sdk(e: &aws_sdk_rds::types::DbClusterEndpoint) -> Self {
        Self {
            id: e.db_cluster_endpoint_identifier().unwrap_or("").to_string(),
            endpoint: e.endpoint().unwrap_or("").to_string(),
            status: e.status().unwrap_or("").to_string(),
            kind: e.custom_endpoint_type().unwrap_or("").to_string(),
            static_members: e.static_members().iter().map(|s| s.to_string()).collect(),
            excluded_members: e.excluded_members().iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// The custom endpoints of one cluster. The cluster goes in `DBClusterIdentifier`:
/// there is no `db-cluster-id` filter for this operation (the valid names are
/// `db-cluster-endpoint-type` / `-custom-type` / `-id` / `-status`), and AWS
/// rejects an unknown one with `InvalidParameterValue`. The
/// `db-cluster-endpoint-type=custom` filter drops the built-in writer/reader, and
/// a cluster with none answers an empty list (not a not-found error), so an empty
/// result is a real "none".
pub async fn fetch_rds_cluster_endpoints(
    client: RdsClient,
    cluster_id: String,
) -> Result<Vec<RdsClusterEndpoint>> {
    use aws_sdk_rds::types::Filter;
    let filter = |n: &str, v: &str| Filter::builder().name(n).values(v).build();
    let mut out = Vec::new();
    let mut paginator = client
        .describe_db_cluster_endpoints()
        .db_cluster_identifier(&cluster_id)
        .filters(filter("db-cluster-endpoint-type", "custom"))
        .into_paginator()
        .send();
    while let Some(page) = paginator.next().await {
        let page =
            page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.extend(page.db_cluster_endpoints().iter().map(RdsClusterEndpoint::from_sdk));
    }
    Ok(out)
}

// ── Zero-ETL integrations (lazy, `DescribeIntegrations`) ─────────────────────

/// A zero-ETL integration whose source is a cluster: the cluster's data
/// replicating into a target (today a Redshift data warehouse).
#[derive(Debug, Clone, PartialEq)]
pub struct RdsIntegration {
    pub name: String,
    /// `active`, `creating`, `modifying`, `failed`, `needs_attention`,
    /// `syncing`, `deleting` (kept as the API's lowercase string).
    pub status: String,
    pub source_arn: String,
    pub target_arn: String,
    pub data_filter: Option<String>,
    pub kms_key_id: Option<String>,
    pub description: Option<String>,
    pub create_time: Option<String>,
    /// `code: message` per `Errors[]` entry.
    pub errors: Vec<String>,
}

impl RdsIntegration {
    pub fn from_sdk(i: &aws_sdk_rds::types::Integration) -> Self {
        let errors = i
            .errors()
            .iter()
            .map(|e| match (e.error_code(), e.error_message()) {
                (Some(c), Some(m)) if !m.is_empty() => format!("{c}: {m}"),
                (Some(c), _) => c.to_string(),
                (None, Some(m)) => m.to_string(),
                (None, None) => "unknown error".to_string(),
            })
            .collect();
        Self {
            name: i.integration_name().unwrap_or("").to_string(),
            status: i.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            source_arn: i.source_arn().unwrap_or("").to_string(),
            target_arn: i.target_arn().unwrap_or("").to_string(),
            data_filter: i.data_filter().filter(|s| !s.is_empty()).map(str::to_string),
            kms_key_id: i.kms_key_id().filter(|s| !s.is_empty()).map(str::to_string),
            description: i.description().filter(|s| !s.is_empty()).map(str::to_string),
            create_time: i
                .create_time()
                .and_then(|t| chrono::DateTime::from_timestamp(t.secs(), 0))
                .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string()),
            errors,
        }
    }

    pub fn is_active(&self) -> bool {
        self.status == "active"
    }
}

/// Where an integration's target ARN can be followed. One arm per target
/// kind, so a new one (an S3 Tables bucket → `@s3tables`) is one more arm.
/// Anything not listed stays a plain row.
pub fn integration_target_jump(arn: &str) -> Option<crate::app::JumpTarget> {
    use crate::app::{JumpTarget, JumpView, RedshiftView};
    // arn:<partition>:<service>:<region>:<account>:<resource>
    let parts: Vec<&str> = arn.splitn(6, ':').collect();
    if parts.len() < 6 || parts[0] != "arn" {
        return None;
    }
    let resource = parts[5];
    let (view, id) = match parts[2] {
        // Provisioned cluster: `cluster:<identifier>`.
        "redshift" => (RedshiftView::Clusters, resource.strip_prefix("cluster:")?),
        // Serverless namespace: `namespace/<uuid>`. The Serverless rows are
        // workgroups, found by the namespace ARN in their search text.
        "redshift-serverless" => {
            resource.strip_prefix("namespace/")?;
            (RedshiftView::Workgroups, arn)
        }
        _ => return None,
    };
    (!id.is_empty()).then(|| JumpTarget {
        service: ServiceType::Redshift,
        view: JumpView::Redshift(view),
        id: id.to_string(),
    })
}

/// The integrations whose source is `source_arn`. `DescribeIntegrations`
/// documents no filter names (the SDK lists none; `DescribeExportTasks` names
/// `source-arn` but this operation doesn't), so a guessed one risks an
/// `InvalidParameterValue` for nothing: list the region's integrations and
/// keep ours client-side. Zero-ETL integrations per region are few.
pub async fn fetch_rds_integrations(
    client: RdsClient,
    source_arn: String,
) -> Result<Vec<RdsIntegration>> {
    let mut out = Vec::new();
    let mut paginator = client.describe_integrations().into_paginator().send();
    while let Some(page) = paginator.next().await {
        let page =
            page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.extend(
            page.integrations()
                .iter()
                .filter(|i| i.source_arn() == Some(source_arn.as_str()))
                .map(RdsIntegration::from_sdk),
        );
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

// ── Recent events (lazy, `DescribeEvents`) ───────────────────────────────────

/// The API's ceiling is 14 days; that's the window we show.
const RDS_EVENTS_WINDOW_MINUTES: i32 = 14 * 24 * 60;
/// Newest-first display cap.
const MAX_RDS_EVENTS: usize = 100;

#[derive(Debug, Clone)]
pub struct RdsEvent {
    pub date: String,
    /// Epoch seconds of `date` (0 when absent) — the timeline sorts on it.
    pub ts_secs: i64,
    pub message: String,
    pub categories: Vec<String>,
}

/// How far back RDS keeps events — the timeline says so past this.
pub const RDS_EVENTS_RETENTION_DAYS: i64 = 14;

/// Fetch the last 14 days of events for one instance or cluster, newest first.
pub async fn fetch_rds_events(
    client: RdsClient,
    source_id: String,
    is_cluster: bool,
) -> Result<Vec<RdsEvent>> {
    use aws_sdk_rds::types::SourceType;

    let source_type = if is_cluster {
        SourceType::DbCluster
    } else {
        SourceType::DbInstance
    };

    let mut events: Vec<RdsEvent> = Vec::new();
    let mut paginator = client
        .describe_events()
        .source_identifier(&source_id)
        .source_type(source_type)
        .duration(RDS_EVENTS_WINDOW_MINUTES)
        .into_paginator()
        .send();
    while let Some(page) = paginator.next().await {
        let page =
            page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for e in page.events() {
            events.push(RdsEvent {
                date: e.date().map(fmt_dt).unwrap_or_default(),
                ts_secs: e.date().map(|d| d.secs()).unwrap_or(0),
                message: e.message().unwrap_or("").to_string(),
                categories: e.event_categories().iter().map(|c| c.to_string()).collect(),
            });
        }
    }
    // The API returns chronological order; show newest first, capped.
    events.reverse();
    events.truncate(MAX_RDS_EVENTS);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_retained_and_replicated_backups_are_listed() {
        let b = |status: &str| {
            RdsAutomatedBackup::from_instance(
                &aws_sdk_rds::types::DbInstanceAutomatedBackup::builder()
                    .db_instance_identifier("db")
                    .status(status)
                    .build(),
            )
        };
        assert!(b("retained").is_restore_source());
        assert!(b("replicating").is_restore_source());
        assert!(!b("active").is_restore_source());
        assert!(!b("creating").is_restore_source());
        assert_eq!(b("retained").state(), ResourceState::Stopped);
    }

    #[test]
    fn a_subscription_that_cannot_deliver_reads_red() {
        let sub = |status: &str, enabled: bool| {
            RdsEventSubscription::from_sdk(
                &aws_sdk_rds::types::EventSubscription::builder()
                    .cust_subscription_id("s")
                    .status(status)
                    .enabled(enabled)
                    .source_type("db-cluster")
                    .build(),
            )
        };
        assert_eq!(sub("active", true).state(), ResourceState::Available);
        assert_eq!(sub("active", false).state(), ResourceState::Idle);
        assert_eq!(sub("active", false).state_label(), "disabled");
        assert_eq!(sub("topic-not-exist", true).state(), ResourceState::Unavailable);
        assert_eq!(sub("no-permission", true).state(), ResourceState::Unavailable);
        // Source rows are keyed for the RDS jump classifier.
        assert_eq!(sub("active", true).source_key(), "Source Cluster");
        // `Enabled` left out of the answer isn't "disabled".
        let unstated = RdsEventSubscription::from_sdk(
            &aws_sdk_rds::types::EventSubscription::builder().status("active").build(),
        );
        assert_eq!(unstated.state(), ResourceState::Available);
    }

    #[test]
    fn instance_backup_replication_regions_come_from_the_arns() {
        let db = RdsInstance::from_sdk(
            &aws_sdk_rds::types::DbInstance::builder()
                .db_instance_identifier("db")
                .db_instance_automated_backups_replications(
                    aws_sdk_rds::types::DbInstanceAutomatedBackupsReplication::builder()
                        .db_instance_automated_backups_arn("arn:aws:rds:us-west-2:111122223333:auto-backup:ab-x")
                        .build(),
                )
                .build(),
        );
        assert_eq!(db.backup_replications, vec!["us-west-2".to_string()]);
    }

    #[test]
    fn recommendation_text_is_unmarked() {
        assert_eq!(strip_markdown("Use **gp3**\n`storage`"), "Use gp3 storage");
    }

    #[test]
    fn pick_log_export_prefers_error_then_first() {
        // "error" wins over other enabled types regardless of order.
        let exports = vec!["slowquery".to_string(), "error".to_string()];
        assert_eq!(pick_log_export(&exports).map(String::as_str), Some("error"));

        // No preferred type → falls back to the first listed.
        let exports = vec!["audit".to_string(), "general".to_string()];
        assert_eq!(
            pick_log_export(&exports).map(String::as_str),
            Some("general")
        );

        // Postgres-style: only "postgresql" enabled.
        let exports = vec!["postgresql".to_string()];
        assert_eq!(
            pick_log_export(&exports).map(String::as_str),
            Some("postgresql")
        );

        // Nothing enabled → None (caller shows a friendly message).
        assert_eq!(pick_log_export(&[]), None);
    }
}

#[cfg(test)]
mod blue_green_tests {
    use super::*;

    fn bg(id: &str, status: &str) -> RdsBlueGreen {
        RdsBlueGreen {
            id: id.into(),
            name: id.into(),
            status: status.into(),
            status_details: None,
            is_source: true,
            counterpart: None,
            created: None,
        }
    }

    #[test]
    fn an_active_deployment_wins_over_a_finished_one_whatever_the_order() {
        let arn = "arn:aws:rds:us-east-1:123456789012:db:orders";
        for order in [["old", "new"], ["new", "old"]] {
            let mut map = HashMap::new();
            for id in order {
                let status = if id == "old" { "SWITCHOVER_COMPLETED" } else { "AVAILABLE" };
                insert_blue_green(&mut map, arn, bg(id, status));
            }
            assert_eq!(map[arn].id, "new", "{order:?}");
        }
    }

    #[test]
    fn statuses_classify() {
        assert!(bg("a", "SWITCHOVER_IN_PROGRESS").is_active());
        assert!(!bg("a", "SWITCHOVER_FAILED").is_active());
        assert!(bg("a", "SWITCHOVER_COMPLETED").is_switched_over());
        assert!(!bg("a", "AVAILABLE").is_switched_over());
    }
}

/// The `m` chart title and metric table for an instance or cluster, by
/// engine: DocumentDB and Neptune publish under their own namespaces with
/// their own metric names, so the RDS table charts nothing for them.
pub fn rds_metric_title(family: RdsFamily, kind: &str) -> &'static str {
    match (family, kind) {
        (RdsFamily::Rds, "cluster") => "RDS cluster",
        (RdsFamily::Rds, _) => "RDS instance",
        (RdsFamily::DocDb, "cluster") => "DocumentDB cluster",
        (RdsFamily::DocDb, _) => "DocumentDB instance",
        (RdsFamily::Neptune, "cluster") => "Neptune cluster",
        (RdsFamily::Neptune, _) => "Neptune instance",
    }
}

pub fn rds_metric_specs(family: RdsFamily) -> &'static [crate::aws::metrics::MetricSpec] {
    match family {
        RdsFamily::Rds => crate::aws::metrics::RDS_DATABASE,
        RdsFamily::DocDb => crate::aws::metrics::DOCDB_DATABASE,
        RdsFamily::Neptune => crate::aws::metrics::NEPTUNE_DATABASE,
    }
}

#[cfg(test)]
mod endpoint_and_global_tests {
    use super::*;
    use aws_sdk_rds::types::{FailoverState, FailoverStatus, GlobalCluster, GlobalClusterMember};

    #[test]
    fn a_custom_endpoint_reads_its_members_and_type() {
        let e = aws_sdk_rds::types::DbClusterEndpoint::builder()
            .db_cluster_endpoint_identifier("analytics")
            .endpoint("analytics.cluster-custom-x.us-east-1.rds.amazonaws.com")
            .status("available")
            .custom_endpoint_type("READER")
            .static_members("db-1")
            .excluded_members("db-2")
            .build();
        let e = RdsClusterEndpoint::from_sdk(&e);
        assert_eq!(e.id, "analytics");
        assert_eq!(e.kind, "READER");
        assert_eq!(e.static_members, ["db-1"]);
        assert_eq!(e.excluded_members, ["db-2"]);
    }

    fn global() -> RdsGlobalCluster {
        let member = |arn: &str, writer: bool| {
            let b = GlobalClusterMember::builder().db_cluster_arn(arn).is_writer(writer);
            if writer {
                b.build()
            } else {
                b.synchronization_status("connected".into()).build()
            }
        };
        RdsGlobalCluster::from_sdk(
            &GlobalCluster::builder()
                .global_cluster_identifier("orders-global")
                .status("available")
                .engine("aurora-postgresql")
                .engine_version("16.4")
                .global_cluster_members(member("arn:aws:rds:eu-west-1:123456789012:cluster:orders-eu", false))
                .global_cluster_members(member("arn:aws:rds:us-east-1:123456789012:cluster:orders-us", true))
                .build(),
        )
    }

    #[test]
    fn a_global_database_lists_its_writer_first_with_region_and_cluster() {
        let rows = global().details();
        let at = |k: &str| rows.iter().position(|(key, _)| key == k).unwrap();
        let w = at("  primary · us-east-1");
        let r = at("  secondary · eu-west-1");
        assert!(w < r);
        assert_eq!(rows[w].1, "orders-us");
        assert_eq!(rows[r].1, "orders-eu");
    }

    #[test]
    fn a_recorded_failover_is_flagged_on_the_global_database() {
        let g = GlobalCluster::builder()
            .global_cluster_identifier("g")
            .failover_state(
                FailoverState::builder()
                    .status(FailoverStatus::FailingOver)
                    .from_db_cluster_arn("arn:aws:rds:us-east-1:1:cluster:a")
                    .to_db_cluster_arn("arn:aws:rds:eu-west-1:1:cluster:b")
                    .is_data_loss_allowed(false)
                    .build(),
            )
            .build();
        let rows = RdsGlobalCluster::from_sdk(&g).details();
        assert!(rows.iter().any(|(k, v)| k == "  Status" && v.contains("failing-over")));
        let mut quiet = RdsGlobalCluster::from_sdk(&g);
        quiet.failover = None;
        assert!(!quiet.details().iter().any(|(k, _)| k == "Failover"));
    }

    #[test]
    fn a_global_database_is_searchable_by_member_region() {
        assert!(global().search_text().contains("eu-west-1"));
        assert_eq!(global().resource_type(), "RDS Global Database");
    }
}

#[cfg(test)]
mod integration_target_tests {
    use super::*;
    use crate::app::JumpView;

    #[test]
    fn redshift_targets_jump_and_others_do_not() {
        let c = integration_target_jump("arn:aws:redshift:us-east-1:1:cluster:wh").unwrap();
        assert_eq!(c.service, ServiceType::Redshift);
        assert!(matches!(c.view, JumpView::Redshift(crate::app::RedshiftView::Clusters)));
        assert_eq!(c.id, "wh");

        let arn = "arn:aws:redshift-serverless:us-east-1:1:namespace/abc-123";
        let n = integration_target_jump(arn).unwrap();
        assert!(matches!(n.view, JumpView::Redshift(crate::app::RedshiftView::Workgroups)));
        assert_eq!(n.id, arn);

        // A snapshot, an unknown service and junk stay plain rows.
        assert!(integration_target_jump("arn:aws:redshift:us-east-1:1:snapshot:x/y").is_none());
        assert!(integration_target_jump("arn:aws:s3tables:us-east-1:1:bucket/b").is_none());
        assert!(integration_target_jump("nope").is_none());
    }

    #[test]
    fn errors_flatten_to_code_and_message() {
        use aws_sdk_rds::types::{Integration, IntegrationError, IntegrationStatus};
        let i = Integration::builder()
            .integration_name("n")
            .status(IntegrationStatus::Failed)
            .target_arn("t")
            .errors(IntegrationError::builder().error_code("C").error_message("m").build())
            .build();
        let r = RdsIntegration::from_sdk(&i);
        assert_eq!(r.status, "failed");
        assert_eq!(r.errors, vec!["C: m"]);
        assert!(!r.is_active());
    }
}

#[cfg(test)]
mod pi_tests {
    use super::*;

    #[test]
    fn the_load_series_keeps_gaps_as_zero_and_finds_the_peak() {
        let pts = vec![
            (1.0, "14:30 UTC".to_string()),
            (f64::NAN, "14:31 UTC".to_string()),
            (3.5, "14:32 UTC".to_string()),
        ];
        let (series, peak) = pi_load_series(&pts);
        assert_eq!(series, vec![1.0, 0.0, 3.5]);
        assert_eq!(peak, Some((3.5, "14:32 UTC".to_string())));
        assert_eq!(pi_load_series(&[(0.0, "x".into())]).1, None, "an idle hour has no peak");
    }

    #[test]
    fn a_keys_top_wait_is_its_largest_partition_by_index() {
        let names = vec!["CPU".to_string(), "IO:DataFileRead".to_string(), "Lock:tuple".to_string()];
        assert_eq!(
            pi_top_partition(&names, &[0.2, 0.6, f64::NAN], 1.0),
            Some(("IO:DataFileRead".to_string(), 0.6))
        );
        assert_eq!(pi_top_partition(&names, &[0.0, 0.0, 0.0], 0.0), None);
        assert_eq!(pi_top_partition(&names, &[], 1.0), None);
    }

    #[test]
    fn documentdb_reports_queries_not_sql() {
        assert_eq!(pi_statement_groups("postgres"), ("db.sql_tokenized", "db.sql"));
        assert_eq!(pi_statement_groups("aurora-mysql"), ("db.sql_tokenized", "db.sql"));
        assert_eq!(pi_statement_groups("docdb"), ("db.query_tokenized", "db.query"));
    }
}
