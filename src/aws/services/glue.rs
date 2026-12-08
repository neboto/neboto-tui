use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_glue::Client as GlueClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// AWS Glue — five sub-tabs (Databases / Tables / Crawlers / Jobs / Job Runs),
/// one `ServiceType`, browse-only. Each type streams as its own batch and is
/// **error-tolerant**: a permission gap on any one API records a status message
/// and moves on rather than blanking the whole service.
///
/// - **Databases** — `GetDatabases` (name, location URI, description,
///   parameters). Flat details.
/// - **Tables** — first-class, fuzzy-searchable. Streamed eagerly via an N+1
///   `GetTables` per database (capped at [`MAX_TABLES`] total so a big catalog
///   doesn't stall the load). Split pane Overview / Schema / Storage — columns,
///   partition keys, SerDe, and the S3 `location` (jumpable).
/// - **Crawlers** — `GetCrawlers` (state, schedule, last-crawl status/error,
///   targets, output database). Split pane Overview / Targets / Configuration.
/// - **Jobs** — `GetJobs` (role, glue version, worker type, command/script,
///   default arguments). Split pane Overview / Command / Arguments.
/// - **Job Runs** — an N+1 `GetJobRuns` per job (capped, most-recent-first —
///   same shape as the ECS stopped-task window): state, duration, DPU-hours,
///   error. Split pane Overview / Arguments; `t` tails its CloudWatch log group.
pub struct GlueService {
    client: GlueClient,
}

/// Job runs shown per job — a representative recent window, not the full
/// history (browse-only). Matches the ECS stopped-task window shape.
const MAX_JOB_RUNS_PER_JOB: i32 = 20;
/// Soft ceiling on eagerly-loaded tables so a catalog with tens of thousands of
/// tables doesn't turn the initial load into a marathon. When hit, the load
/// stops adding tables and records how many databases went unscanned.
const MAX_TABLES: usize = 2000;
/// Data Quality rulesets whose DQDL body is fetched (one call each); past this
/// the row still lists with its target table and rule count.
const MAX_DQ_RULESET_BODIES: usize = 100;

impl GlueService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.glue_client(),
        }
    }
}

#[async_trait]
impl AwsService for GlueService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Glue
    }

    fn name(&self) -> &str {
        "Glue"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Glue).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;

        // Phase failures are non-fatal: warn and keep streaming the rest
        // (a fatal ResourceLoadError would make the app drop later batches).
        let err = |stage: &str, e: &dyn std::fmt::Display| Event::ResourceLoadWarning {
            service: service_type,
            warning: format!("Glue {}: {}", stage, e),
        };
        let emit = |resources: Vec<Box<dyn Resource>>,
                    loaded: usize,
                    status: Option<&str>,
                    done: bool| {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources,
                progress: LoadProgress {
                    loaded_count: loaded,
                    total_count: if done { Some(loaded) } else { None },
                    status_message: status.map(|s| s.to_string()),
                },
            });
        };

        // ── Phase 1: Databases ────────────────────────────────────────────────
        // Collect the names so the Tables phase can iterate them.
        let mut db_names: Vec<String> = Vec::new();
        let mut databases: Vec<GlueDatabase> = Vec::new();
        let mut paginator = self.client.get_databases().into_paginator().send();
        while let Some(page) = paginator.next().await {
            match page {
                Ok(p) => {
                    for d in p.database_list() {
                        db_names.push(d.name().to_string());
                        databases.push(GlueDatabase::from_sdk(d));
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(err("databases", &crate::error::sdk_error_message(&e)));
                    break;
                }
            }
        }
        if !databases.is_empty() {
            total += databases.len();
            let batch: Vec<Box<dyn Resource>> = databases
                .into_iter()
                .map(|d| Box::new(d) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading tables…"), false);
        }

        // ── Phase 2: Tables (per database, capped) ────────────────────────────
        let mut tables: Vec<GlueTable> = Vec::new();
        let mut truncated_dbs = 0usize;
        'dbs: for db in &db_names {
            if tables.len() >= MAX_TABLES {
                truncated_dbs += 1;
                continue;
            }
            let mut t_paginator = self
                .client
                .get_tables()
                .database_name(db)
                .into_paginator()
                .send();
            loop {
                match t_paginator.next().await {
                    Some(Ok(p)) => {
                        for t in p.table_list() {
                            tables.push(GlueTable::from_sdk(db, t));
                            if tables.len() >= MAX_TABLES {
                                // Stop this database mid-stream; the outer loop
                                // will count the rest as unscanned.
                                continue 'dbs;
                            }
                        }
                    }
                    // A federated / Lake Formation-restricted database may deny
                    // GetTables — skip it, keep the rest.
                    Some(Err(_)) => break,
                    None => break,
                }
            }
        }
        if !tables.is_empty() {
            total += tables.len();
            let status = if truncated_dbs > 0 {
                format!(
                    "Loading crawlers… ({} tables cap hit, {} databases unscanned)",
                    MAX_TABLES, truncated_dbs
                )
            } else {
                "Loading crawlers…".to_string()
            };
            let batch: Vec<Box<dyn Resource>> = tables
                .into_iter()
                .map(|t| Box::new(t) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some(&status), false);
        }

        // ── Phase 3: Crawlers ─────────────────────────────────────────────────
        let mut crawlers: Vec<GlueCrawler> = Vec::new();
        let mut c_paginator = self.client.get_crawlers().into_paginator().send();
        loop {
            match c_paginator.next().await {
                Some(Ok(p)) => {
                    for c in p.crawlers() {
                        crawlers.push(GlueCrawler::from_sdk(c));
                    }
                }
                Some(Err(e)) => {
                    let _ = event_tx.send(err("crawlers", &crate::error::sdk_error_message(&e)));
                    break;
                }
                None => break,
            }
        }
        if !crawlers.is_empty() {
            total += crawlers.len();
            let batch: Vec<Box<dyn Resource>> = crawlers
                .into_iter()
                .map(|c| Box::new(c) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading jobs…"), false);
        }

        // ── Phase 4: Jobs ─────────────────────────────────────────────────────
        let mut job_names: Vec<String> = Vec::new();
        let mut jobs: Vec<GlueJob> = Vec::new();
        let mut j_paginator = self.client.get_jobs().into_paginator().send();
        loop {
            match j_paginator.next().await {
                Some(Ok(p)) => {
                    for j in p.jobs() {
                        if let Some(n) = j.name() {
                            job_names.push(n.to_string());
                        }
                        jobs.push(GlueJob::from_sdk(j));
                    }
                }
                Some(Err(e)) => {
                    let _ = event_tx.send(err("jobs", &crate::error::sdk_error_message(&e)));
                    break;
                }
                None => break,
            }
        }
        if !jobs.is_empty() {
            total += jobs.len();
            let batch: Vec<Box<dyn Resource>> = jobs
                .into_iter()
                .map(|j| Box::new(j) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading job runs…"), false);
        }

        // ── Phase 4b: Triggers (a job's schedule usually lives here) ──────────
        let mut triggers: Vec<GlueTrigger> = Vec::new();
        let mut tr_paginator = self.client.get_triggers().into_paginator().send();
        loop {
            match tr_paginator.next().await {
                Some(Ok(p)) => {
                    for t in p.triggers() {
                        triggers.push(GlueTrigger::from_sdk(t));
                    }
                }
                Some(Err(e)) => {
                    let _ = event_tx.send(err("triggers", &crate::error::sdk_error_message(&e)));
                    break;
                }
                None => break,
            }
        }
        if !triggers.is_empty() {
            total += triggers.len();
            let batch: Vec<Box<dyn Resource>> = triggers
                .into_iter()
                .map(|t| Box::new(t) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading workflows…"), false);
        }

        // ── Phase 4c: Workflows (names, then BatchGetWorkflows in chunks) ─────
        let mut wf_names: Vec<String> = Vec::new();
        let mut wl_paginator = self.client.list_workflows().into_paginator().send();
        loop {
            match wl_paginator.next().await {
                Some(Ok(p)) => wf_names.extend(p.workflows().iter().cloned()),
                Some(Err(e)) => {
                    let _ = event_tx.send(err("workflows", &crate::error::sdk_error_message(&e)));
                    break;
                }
                None => break,
            }
        }
        let mut workflows: Vec<GlueWorkflow> = Vec::new();
        // BatchGetWorkflows takes at most 25 names per call.
        for chunk in wf_names.chunks(25) {
            let mut req = self.client.batch_get_workflows().include_graph(true);
            for n in chunk {
                req = req.names(n);
            }
            match req.send().await {
                Ok(resp) => {
                    for w in resp.workflows() {
                        workflows.push(GlueWorkflow::from_sdk(w));
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(err("workflows", &crate::error::sdk_error_message(&e)));
                    break;
                }
            }
        }
        if !workflows.is_empty() {
            total += workflows.len();
            let batch: Vec<Box<dyn Resource>> = workflows
                .into_iter()
                .map(|w| Box::new(w) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading connections…"), false);
        }

        // ── Phase 4d: Connections (passwords hidden by the API *and* by us) ───
        let mut connections: Vec<GlueConnection> = Vec::new();
        let mut cn_paginator = self
            .client
            .get_connections()
            .hide_password(true)
            .into_paginator()
            .send();
        loop {
            match cn_paginator.next().await {
                Some(Ok(p)) => {
                    for c in p.connection_list() {
                        connections.push(GlueConnection::from_sdk(c));
                    }
                }
                Some(Err(e)) => {
                    let _ = event_tx.send(err("connections", &crate::error::sdk_error_message(&e)));
                    break;
                }
                None => break,
            }
        }
        if !connections.is_empty() {
            total += connections.len();
            let batch: Vec<Box<dyn Resource>> = connections
                .into_iter()
                .map(|c| Box::new(c) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading data quality rulesets…"), false);
        }

        // ── Phase 4e: Data Quality rulesets (list, then GetDataQualityRuleset) ─
        let mut dq_summaries: Vec<aws_sdk_glue::types::DataQualityRulesetListDetails> = Vec::new();
        let mut dq_token: Option<String> = None;
        loop {
            let mut req = self.client.list_data_quality_rulesets();
            if let Some(t) = &dq_token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(resp) => {
                    dq_summaries.extend(resp.rulesets().iter().cloned());
                    match crate::aws::pagination::next_page_token(resp.next_token(), &dq_token) {
                        Some(t) => dq_token = Some(t),
                        None => break,
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(err(
                        "data quality rulesets",
                        &crate::error::sdk_error_message(&e),
                    ));
                    break;
                }
            }
        }
        let mut rulesets: Vec<GlueDqRuleset> = Vec::new();
        for (i, summary) in dq_summaries.iter().enumerate() {
            let mut r = GlueDqRuleset::from_summary(summary);
            // The DQDL body needs one GetDataQualityRuleset per set; cap the
            // N+1 and keep the summary row (name, target, rule count) beyond it.
            if i < MAX_DQ_RULESET_BODIES {
                if let Ok(resp) = self
                    .client
                    .get_data_quality_ruleset()
                    .name(&r.name)
                    .send()
                    .await
                {
                    r.ruleset = resp.ruleset().map(|s| s.to_string());
                }
            }
            rulesets.push(r);
        }
        if !rulesets.is_empty() {
            total += rulesets.len();
            let batch: Vec<Box<dyn Resource>> = rulesets
                .into_iter()
                .map(|r| Box::new(r) as Box<dyn Resource>)
                .collect();
            emit(batch, total, Some("Loading job runs…"), false);
        }

        // ── Phase 5: Job Runs (per job, capped, most-recent-first) ────────────
        let mut runs: Vec<GlueJobRun> = Vec::new();
        for job in &job_names {
            match self
                .client
                .get_job_runs()
                .job_name(job)
                .max_results(MAX_JOB_RUNS_PER_JOB)
                .send()
                .await
            {
                Ok(resp) => {
                    for r in resp.job_runs() {
                        runs.push(GlueJobRun::from_sdk(r));
                    }
                }
                Err(_) => continue,
            }
        }
        if !runs.is_empty() {
            // Most-recent-first across all jobs.
            runs.sort_by_key(|x| std::cmp::Reverse(x.started_epoch));
            total += runs.len();
            let batch: Vec<Box<dyn Resource>> = runs
                .into_iter()
                .map(|r| Box::new(r) as Box<dyn Resource>)
                .collect();
            emit(batch, total, None, true);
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

// ── Helpers ──────────────────────────────────────────────────────────────────

fn fmt_epoch(dt: Option<&aws_smithy_types::DateTime>) -> Option<String> {
    dt.map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs()))
}

// ── Databases ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GlueDatabase {
    pub name: String,
    pub description: Option<String>,
    pub location_uri: Option<String>,
    pub catalog_id: Option<String>,
    pub created: Option<String>,
    pub parameters: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl GlueDatabase {
    pub fn from_sdk(d: &aws_sdk_glue::types::Database) -> Self {
        let mut parameters: Vec<(String, String)> = d
            .parameters()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        parameters.sort_by(|a, b| a.0.cmp(&b.0));
        Self {
            name: d.name().to_string(),
            description: d.description().map(|s| s.to_string()),
            location_uri: d.location_uri().map(|s| s.to_string()),
            catalog_id: d.catalog_id().map(|s| s.to_string()),
            created: fmt_epoch(d.create_time()),
            parameters,
            tags: HashMap::new(),
        }
    }
}

impl Resource for GlueDatabase {
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Database"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("database/{}", self.name), &mut self.tags))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} database glue catalog",
            self.name,
            self.description.as_deref().unwrap_or(""),
            self.location_uri.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![("Name".to_string(), self.name.clone())];
        if let Some(d) = &self.description {
            rows.push(("Description".to_string(), d.clone()));
        }
        if let Some(l) = &self.location_uri {
            rows.push(("Location".to_string(), l.clone()));
        }
        if let Some(c) = &self.catalog_id {
            rows.push(("Catalog ID".to_string(), c.clone()));
        }
        if let Some(c) = &self.created {
            rows.push(("Created".to_string(), c.clone()));
        }
        if !self.parameters.is_empty() {
            rows.push((String::new(), String::new()));
            rows.push(("Parameters".to_string(), String::new())); // group header
            for (k, v) in &self.parameters {
                rows.push((format!("  {}", k), v.clone()));
            }
        }
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/data-catalog/databases/view/{}",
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

// ── Tables ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GlueTable {
    pub database: String,
    pub name: String,
    pub description: Option<String>,
    pub owner: Option<String>,
    pub table_type: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub columns: Vec<(String, String, Option<String>)>, // (name, type, comment)
    pub partition_keys: Vec<(String, String)>,          // (name, type)
    pub location: Option<String>,
    pub input_format: Option<String>,
    pub output_format: Option<String>,
    pub serde_library: Option<String>,
    pub compressed: bool,
    pub storage_parameters: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl GlueTable {
    pub fn from_sdk(database: &str, t: &aws_sdk_glue::types::Table) -> Self {
        let sd = t.storage_descriptor();
        let columns = sd
            .map(|s| {
                s.columns()
                    .iter()
                    .map(|c| {
                        (
                            c.name().to_string(),
                            c.r#type().unwrap_or("").to_string(),
                            c.comment().map(|s| s.to_string()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut storage_parameters: Vec<(String, String)> = sd
            .and_then(|s| s.serde_info())
            .and_then(|si| si.parameters())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        storage_parameters.sort_by(|a, b| a.0.cmp(&b.0));
        Self {
            database: database.to_string(),
            name: t.name().to_string(),
            description: t.description().map(|s| s.to_string()),
            owner: t.owner().map(|s| s.to_string()),
            table_type: t.table_type().map(|s| s.to_string()),
            created: fmt_epoch(t.create_time()),
            updated: fmt_epoch(t.update_time()),
            columns,
            partition_keys: t
                .partition_keys()
                .iter()
                .map(|c| (c.name().to_string(), c.r#type().unwrap_or("").to_string()))
                .collect(),
            location: sd.and_then(|s| s.location()).map(|s| s.to_string()),
            input_format: sd.and_then(|s| s.input_format()).map(|s| s.to_string()),
            output_format: sd.and_then(|s| s.output_format()).map(|s| s.to_string()),
            serde_library: sd
                .and_then(|s| s.serde_info())
                .and_then(|si| si.serialization_library())
                .map(|s| s.to_string()),
            compressed: sd.map(|s| s.compressed()).unwrap_or(false),
            storage_parameters,
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum GlueTableDetailSection,
    pub static GLUE_TABLE_SECTIONS = [
        Overview "Overview",
        Schema "Schema",
        Storage "Storage",
    ]
}

impl Resource for GlueTable {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&GLUE_TABLE_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Table"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} table glue",
            self.name,
            self.database,
            self.table_type.as_deref().unwrap_or(""),
            self.location.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Database".to_string(), self.database.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/data-catalog/tables/view/{}?database={}",
            region, region, self.name, self.database
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Crawlers ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GlueCrawler {
    pub name: String,
    pub state: String, // READY / RUNNING / STOPPING
    pub database_name: Option<String>,
    pub role: Option<String>,
    pub description: Option<String>,
    pub table_prefix: Option<String>,
    pub schedule_expression: Option<String>,
    pub schedule_state: Option<String>,
    pub last_crawl_status: Option<String>,
    pub last_crawl_error: Option<String>,
    pub last_crawl_start: Option<String>,
    pub recrawl_behavior: Option<String>,
    pub update_behavior: Option<String>,
    pub delete_behavior: Option<String>,
    pub classifiers: Vec<String>,
    pub security_configuration: Option<String>,
    pub created: Option<String>,
    pub last_updated: Option<String>,
    /// Pre-flattened target rows (label, value) — S3 paths render as `s3://…`
    /// so the generic jump classifier makes them jumpable.
    pub target_rows: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl GlueCrawler {
    pub fn from_sdk(c: &aws_sdk_glue::types::Crawler) -> Self {
        let mut target_rows: Vec<(String, String)> = Vec::new();
        if let Some(t) = c.targets() {
            for s3 in t.s3_targets() {
                if let Some(p) = s3.path() {
                    target_rows.push(("  S3 Path".to_string(), p.to_string()));
                }
            }
            for j in t.jdbc_targets() {
                if let Some(p) = j.path() {
                    let conn = j.connection_name().unwrap_or("");
                    let v = if conn.is_empty() {
                        p.to_string()
                    } else {
                        format!("{} ({})", p, conn)
                    };
                    target_rows.push(("  JDBC Path".to_string(), v));
                }
            }
            for d in t.dynamo_db_targets() {
                if let Some(p) = d.path() {
                    target_rows.push(("  DynamoDB Path".to_string(), p.to_string()));
                }
            }
            for cat in t.catalog_targets() {
                let tables = cat.tables().join(", ");
                target_rows.push((
                    "  Catalog".to_string(),
                    format!("{} / {}", cat.database_name(), tables),
                ));
            }
            for d in t.delta_targets() {
                for tbl in d.delta_tables() {
                    target_rows.push(("  Delta Table".to_string(), tbl.clone()));
                }
            }
            for i in t.iceberg_targets() {
                for p in i.paths() {
                    target_rows.push(("  Iceberg Path".to_string(), p.clone()));
                }
            }
            for m in t.mongo_db_targets() {
                if let Some(p) = m.path() {
                    target_rows.push(("  MongoDB Path".to_string(), p.to_string()));
                }
            }
        }
        let last_crawl = c.last_crawl();
        Self {
            name: c.name().unwrap_or_default().to_string(),
            state: c
                .state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            database_name: c.database_name().map(|s| s.to_string()),
            role: c.role().map(|s| s.to_string()),
            description: c.description().map(|s| s.to_string()),
            table_prefix: c.table_prefix().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            schedule_expression: c
                .schedule()
                .and_then(|s| s.schedule_expression())
                .map(|s| s.to_string()),
            schedule_state: c
                .schedule()
                .and_then(|s| s.state())
                .map(|s| s.as_str().to_string()),
            last_crawl_status: last_crawl
                .and_then(|l| l.status())
                .map(|s| s.as_str().to_string()),
            last_crawl_error: last_crawl
                .and_then(|l| l.error_message())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            last_crawl_start: last_crawl.and_then(|l| fmt_epoch(l.start_time())),
            recrawl_behavior: c
                .recrawl_policy()
                .and_then(|r| r.recrawl_behavior())
                .map(|b| b.as_str().to_string()),
            update_behavior: c
                .schema_change_policy()
                .and_then(|s| s.update_behavior())
                .map(|b| b.as_str().to_string()),
            delete_behavior: c
                .schema_change_policy()
                .and_then(|s| s.delete_behavior())
                .map(|b| b.as_str().to_string()),
            classifiers: c.classifiers().to_vec(),
            security_configuration: c
                .crawler_security_configuration()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            created: fmt_epoch(c.creation_time()),
            last_updated: fmt_epoch(c.last_updated()),
            target_rows,
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum GlueCrawlerDetailSection,
    pub static GLUE_CRAWLER_SECTIONS = [
        Overview "Overview",
        Targets "Targets",
        Configuration "Configuration",
        // Filled at list time by `ListTimeTags` (#179) — no fetch here.
        Tags "Tags",
    ]
}

impl Resource for GlueCrawler {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&GLUE_CRAWLER_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws glue get-crawler --name {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Crawler"
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "READY" => ResourceState::Available,
            "RUNNING" => ResourceState::Pending,
            "STOPPING" => ResourceState::Pending,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("crawler/{}", self.name), &mut self.tags))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} crawler glue",
            self.name,
            self.state,
            self.database_name.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("State".to_string(), self.state.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/data-catalog/crawlers/view/{}",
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

// ── Jobs ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GlueJob {
    pub name: String,
    pub description: Option<String>,
    pub role: Option<String>,
    pub glue_version: Option<String>,
    pub command_name: Option<String>, // glueetl / pythonshell / gluestreaming
    pub script_location: Option<String>,
    pub python_version: Option<String>,
    pub runtime: Option<String>,
    pub worker_type: Option<String>,
    pub number_of_workers: Option<i32>,
    pub max_capacity: Option<f64>,
    pub timeout_min: Option<i32>,
    pub max_retries: i32,
    pub max_concurrent_runs: Option<i32>,
    pub execution_class: Option<String>,
    pub connections: Vec<String>,
    pub default_arguments: Vec<(String, String)>,
    pub created: Option<String>,
    pub last_modified: Option<String>,
    pub tags: HashMap<String, String>,
}

impl GlueJob {
    pub fn from_sdk(j: &aws_sdk_glue::types::Job) -> Self {
        let cmd = j.command();
        let mut default_arguments: Vec<(String, String)> = j
            .default_arguments()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        default_arguments.sort_by(|a, b| a.0.cmp(&b.0));
        Self {
            name: j.name().unwrap_or_default().to_string(),
            description: j.description().map(|s| s.to_string()),
            role: j.role().map(|s| s.to_string()),
            glue_version: j.glue_version().map(|s| s.to_string()),
            command_name: cmd.and_then(|c| c.name()).map(|s| s.to_string()),
            script_location: cmd.and_then(|c| c.script_location()).map(|s| s.to_string()),
            python_version: cmd.and_then(|c| c.python_version()).map(|s| s.to_string()),
            runtime: cmd.and_then(|c| c.runtime()).map(|s| s.to_string()),
            worker_type: j.worker_type().map(|w| w.as_str().to_string()),
            number_of_workers: j.number_of_workers(),
            max_capacity: j.max_capacity(),
            timeout_min: j.timeout(),
            max_retries: j.max_retries(),
            max_concurrent_runs: j.execution_property().map(|e| e.max_concurrent_runs()),
            execution_class: j.execution_class().map(|e| e.as_str().to_string()),
            connections: j
                .connections()
                .map(|c| c.connections().to_vec())
                .unwrap_or_default(),
            default_arguments,
            created: fmt_epoch(j.created_on()),
            last_modified: fmt_epoch(j.last_modified_on()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum GlueJobDetailSection,
    pub static GLUE_JOB_SECTIONS = [
        Overview "Overview",
        Command "Command",
        Arguments "Arguments",
        Tags "Tags",
    ]
}

impl Resource for GlueJob {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&GLUE_JOB_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws glue get-job --job-name {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Job"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("job/{}", self.name), &mut self.tags))
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} job glue etl",
            self.name,
            self.command_name.as_deref().unwrap_or(""),
            self.glue_version.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            (
                "Type".to_string(),
                self.command_name.clone().unwrap_or_default(),
            ),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/etl-configuration/jobs/view/{}",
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

// ── Job Runs ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GlueJobRun {
    pub id: String,
    pub job_name: String,
    pub list_name: String, // "{job}  ·  {started}" for the list row
    pub state: String,     // STARTING / RUNNING / SUCCEEDED / FAILED / TIMEOUT / STOPPED
    pub started: Option<String>,
    pub started_epoch: i64,
    pub completed: Option<String>,
    pub execution_time_secs: i32,
    pub dpu_seconds: Option<f64>,
    pub max_capacity: Option<f64>,
    pub worker_type: Option<String>,
    pub number_of_workers: Option<i32>,
    pub glue_version: Option<String>,
    pub execution_class: Option<String>,
    pub attempt: i32,
    pub trigger_name: Option<String>,
    pub error_message: Option<String>,
    /// The run's CloudWatch log group (`/aws-glue/jobs/output` unless overridden);
    /// the log *stream* is the run id.
    pub log_group_name: Option<String>,
    pub arguments: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl GlueJobRun {
    pub fn from_sdk(r: &aws_sdk_glue::types::JobRun) -> Self {
        let job_name = r.job_name().unwrap_or_default().to_string();
        let started = fmt_epoch(r.started_on());
        let mut arguments: Vec<(String, String)> = r
            .arguments()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        arguments.sort_by(|a, b| a.0.cmp(&b.0));
        let list_name = match &started {
            Some(s) => format!("{}  ·  {}", job_name, s),
            None => job_name.clone(),
        };
        Self {
            id: r.id().unwrap_or_default().to_string(),
            job_name,
            list_name,
            state: r
                .job_run_state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            started,
            started_epoch: r.started_on().map(|t| t.secs()).unwrap_or(0),
            completed: fmt_epoch(r.completed_on()),
            execution_time_secs: r.execution_time(),
            dpu_seconds: r.dpu_seconds(),
            max_capacity: r.max_capacity(),
            worker_type: r.worker_type().map(|w| w.as_str().to_string()),
            number_of_workers: r.number_of_workers(),
            glue_version: r.glue_version().map(|s| s.to_string()),
            execution_class: r.execution_class().map(|e| e.as_str().to_string()),
            attempt: r.attempt(),
            trigger_name: r.trigger_name().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            error_message: r.error_message().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            log_group_name: r.log_group_name().map(|s| s.to_string()),
            arguments,
            tags: HashMap::new(),
        }
    }

    /// DPU-hours consumed (the cost proxy), when the run reports `DPUSeconds`.
    pub fn dpu_hours(&self) -> Option<f64> {
        self.dpu_seconds.map(|s| s / 3600.0)
    }

    /// The CloudWatch log group to tail — the run's own group, else the Glue
    /// default. The log *stream* is the run id.
    pub fn log_group(&self) -> String {
        self.log_group_name
            .clone()
            .unwrap_or_else(|| "/aws-glue/jobs/output".to_string())
    }
}

crate::sections! {
    pub enum GlueJobRunDetailSection,
    pub static GLUE_JOB_RUN_SECTIONS = [
        Overview "Overview",
        Arguments "Arguments",
    ]
}

impl Resource for GlueJobRun {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&GLUE_JOB_RUN_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.list_name
    }
    fn resource_type(&self) -> &str {
        "Glue Job Run"
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "SUCCEEDED" => ResourceState::Available,
            "STARTING" | "RUNNING" | "STOPPING" | "WAITING" => ResourceState::Pending,
            "FAILED" | "ERROR" | "TIMEOUT" => ResourceState::Unavailable,
            "STOPPED" => ResourceState::Stopped,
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
            "{} {} {} job run glue",
            self.job_name, self.state, self.id
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Job".to_string(), self.job_name.clone()),
            ("State".to_string(), self.state.clone()),
            ("Run ID".to_string(), self.id.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/etl-configuration/jobs/view/{}/runs/{}",
            region, region, self.job_name, self.id
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpu_hours_from_seconds() {
        let mut run = GlueJobRun {
            id: "jr_1".into(),
            job_name: "etl".into(),
            list_name: "etl".into(),
            state: "SUCCEEDED".into(),
            started: None,
            started_epoch: 0,
            completed: None,
            execution_time_secs: 0,
            dpu_seconds: Some(7200.0),
            max_capacity: None,
            worker_type: None,
            number_of_workers: None,
            glue_version: None,
            execution_class: None,
            attempt: 0,
            trigger_name: None,
            error_message: None,
            log_group_name: None,
            arguments: Vec::new(),
            tags: HashMap::new(),
        };
        assert_eq!(run.dpu_hours(), Some(2.0));
        assert_eq!(run.log_group(), "/aws-glue/jobs/output");
        run.log_group_name = Some("/custom".into());
        assert_eq!(run.log_group(), "/custom");
    }
}

// ── Job metrics (`m`) ─────────────────────────────────────────────────────────



// ── Triggers, Workflows, Connections, Data Quality rulesets ──────────────────
// Four flat lists (no split pane, no lazy sections): everything comes back from
// the list call, so `details()` is the whole story.

/// A blank spacer, the group header, then its `("  <label>", value)` rows.
/// Nothing at all when the group is empty.
fn push_group(rows: &mut Vec<(String, String)>, header: &str, items: Vec<(String, String)>) {
    if items.is_empty() {
        return;
    }
    rows.push((String::new(), String::new()));
    rows.push((header.to_string(), String::new()));
    rows.extend(items);
}

#[derive(Debug, Clone)]
pub struct GlueTrigger {
    pub name: String,
    pub trigger_type: String, // SCHEDULED / CONDITIONAL / ON_DEMAND / EVENT
    pub state: String,
    pub workflow_name: Option<String>,
    pub description: Option<String>,
    pub schedule: Option<String>,
    /// `Job name` / `Crawler name` entries the trigger starts.
    pub actions: Vec<(String, String)>,
    pub predicate_logical: Option<String>,
    /// What a conditional trigger waits for, e.g. `etl is SUCCEEDED`.
    pub conditions: Vec<(String, String)>,
    pub batch_size: Option<i32>,
    pub batch_window: Option<i32>,
    pub tags: HashMap<String, String>,
}

impl GlueTrigger {
    pub fn from_sdk(t: &aws_sdk_glue::types::Trigger) -> Self {
        let actions = t
            .actions()
            .iter()
            .map(|a| match (a.job_name(), a.crawler_name()) {
                (Some(j), _) => ("  Job".to_string(), j.to_string()),
                (None, Some(c)) => ("  Crawler".to_string(), c.to_string()),
                (None, None) => ("  Action".to_string(), "—".to_string()),
            })
            .collect();
        let conditions = t
            .predicate()
            .map(|p| {
                p.conditions()
                    .iter()
                    .map(|c| match (c.job_name(), c.crawler_name()) {
                        (Some(j), _) => (
                            "  Job".to_string(),
                            format!("{} is {}", j, c.state().map(|s| s.as_str()).unwrap_or("—")),
                        ),
                        (None, Some(cr)) => (
                            "  Crawler".to_string(),
                            format!(
                                "{} is {}",
                                cr,
                                c.crawl_state().map(|s| s.as_str()).unwrap_or("—")
                            ),
                        ),
                        (None, None) => ("  Condition".to_string(), "—".to_string()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            name: t.name().unwrap_or_default().to_string(),
            trigger_type: t
                .r#type()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            state: t
                .state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            workflow_name: t.workflow_name().map(|s| s.to_string()),
            description: t.description().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            schedule: t.schedule().map(|s| s.to_string()),
            actions,
            predicate_logical: t
                .predicate()
                .and_then(|p| p.logical())
                .map(|l| l.as_str().to_string()),
            conditions,
            batch_size: t.event_batching_condition().map(|b| b.batch_size()),
            batch_window: t.event_batching_condition().and_then(|b| b.batch_window()),
            tags: HashMap::new(),
        }
    }
}

impl Resource for GlueTrigger {
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Trigger"
    }
    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "ACTIVATED" => ResourceState::Available,
            // An on-demand trigger is only ever CREATED — that is its normal state.
            "CREATED" => ResourceState::Idle,
            "DEACTIVATED" => ResourceState::Stopped,
            "ACTIVATING" | "UPDATING" | "CREATING" => ResourceState::Pending,
            "DEACTIVATING" | "DELETING" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.state, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("trigger/{}", self.name), &mut self.tags))
    }
    fn list_summary(&self) -> Option<String> {
        Some(match &self.schedule {
            Some(s) => format!("{} {}", self.trigger_type, s),
            None => self.trigger_type.clone(),
        })
    }
    fn search_text(&self) -> String {
        let targets: Vec<&str> = self.actions.iter().map(|(_, v)| v.as_str()).collect();
        format!(
            "{} {} {} {} {} trigger glue",
            self.name,
            self.trigger_type,
            self.schedule.as_deref().unwrap_or(""),
            self.workflow_name.as_deref().unwrap_or(""),
            targets.join(" ")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            ("Type".to_string(), self.trigger_type.clone()),
            ("State".to_string(), self.state.clone()),
        ];
        if let Some(d) = &self.description {
            rows.push(("Description".to_string(), d.clone()));
        }
        if let Some(s) = &self.schedule {
            rows.push(("Schedule".to_string(), s.clone()));
        }
        if let Some(w) = &self.workflow_name {
            rows.push(("Workflow".to_string(), w.clone()));
        }
        push_group(&mut rows, "Starts", self.actions.clone());
        let mut cond_rows = self.conditions.clone();
        if cond_rows.len() > 1 {
            if let Some(l) = &self.predicate_logical {
                cond_rows.insert(0, ("  Logical".to_string(), l.clone()));
            }
        }
        push_group(&mut rows, "When", cond_rows);
        if let Some(n) = self.batch_size {
            let mut b = vec![("  Batch Size".to_string(), n.to_string())];
            if let Some(w) = self.batch_window {
                b.push(("  Batch Window".to_string(), format!("{} s", w)));
            }
            push_group(&mut rows, "Event Batching", b);
        }
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/gluestudio/home?region={}#/triggers",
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

#[derive(Debug, Clone)]
pub struct GlueWorkflow {
    pub name: String,
    pub description: Option<String>,
    pub max_concurrent_runs: Option<i32>,
    pub created: Option<String>,
    pub last_modified: Option<String>,
    pub last_run_status: Option<String>, // RUNNING / COMPLETED / STOPPING / STOPPED / ERROR
    pub last_run_started: Option<String>,
    pub last_run_completed: Option<String>,
    pub last_run_error: Option<String>,
    /// The last run's action counts, non-zero only.
    pub last_run_stats: Vec<(String, String)>,
    /// `  Trigger|Job|Crawler` rows, one per graph node.
    pub nodes: Vec<(String, String)>,
    /// `source → destination` per graph edge, by node name.
    pub edges: Vec<String>,
    pub tags: HashMap<String, String>,
}

impl GlueWorkflow {
    pub fn from_sdk(w: &aws_sdk_glue::types::Workflow) -> Self {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        if let Some(g) = w.graph() {
            let mut by_id: HashMap<&str, &str> = HashMap::new();
            for n in g.nodes() {
                let label = match n.r#type().map(|t| t.as_str()).unwrap_or("") {
                    "TRIGGER" => "  Trigger",
                    "JOB" => "  Job",
                    "CRAWLER" => "  Crawler",
                    _ => "  Node",
                };
                let name = n.name().unwrap_or("—");
                if let Some(id) = n.unique_id() {
                    by_id.insert(id, name);
                }
                nodes.push((label.to_string(), name.to_string()));
            }
            for e in g.edges() {
                let src = e.source_id().unwrap_or("");
                let dst = e.destination_id().unwrap_or("");
                edges.push(format!(
                    "{} → {}",
                    by_id.get(src).copied().unwrap_or(src),
                    by_id.get(dst).copied().unwrap_or(dst)
                ));
            }
        }
        let run = w.last_run();
        let mut last_run_stats = Vec::new();
        if let Some(s) = run.and_then(|r| r.statistics()) {
            for (label, n) in [
                ("  Succeeded", s.succeeded_actions()),
                ("  Failed", s.failed_actions()),
                ("  Errored", s.errored_actions()),
                ("  Timed out", s.timeout_actions()),
                ("  Stopped", s.stopped_actions()),
                ("  Running", s.running_actions()),
                ("  Waiting", s.waiting_actions()),
            ] {
                if n > 0 {
                    last_run_stats
                        .push((label.to_string(), format!("{} of {}", n, s.total_actions())));
                }
            }
        }
        Self {
            name: w.name().unwrap_or_default().to_string(),
            description: w.description().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            max_concurrent_runs: w.max_concurrent_runs(),
            created: fmt_epoch(w.created_on()),
            last_modified: fmt_epoch(w.last_modified_on()),
            last_run_status: run.and_then(|r| r.status()).map(|s| s.as_str().to_string()),
            last_run_started: run.and_then(|r| fmt_epoch(r.started_on())),
            last_run_completed: run.and_then(|r| fmt_epoch(r.completed_on())),
            last_run_error: run
                .and_then(|r| r.error_message())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            last_run_stats,
            nodes,
            edges,
            tags: HashMap::new(),
        }
    }
}

impl Resource for GlueWorkflow {
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Workflow"
    }
    fn state(&self) -> ResourceState {
        match self.last_run_status.as_deref() {
            None => ResourceState::stateless(),
            Some("COMPLETED") => ResourceState::Available,
            Some("RUNNING") => ResourceState::Running,
            Some("STOPPING") => ResourceState::Pending,
            Some("STOPPED") => ResourceState::Stopped,
            Some("ERROR") => ResourceState::Unavailable,
            Some(other) => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        match &self.last_run_status {
            Some(s) => native_state_label(s, || self.state()),
            None => String::new(),
        }
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("workflow/{}", self.name), &mut self.tags))
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} nodes", self.nodes.len()))
    }
    fn search_text(&self) -> String {
        let members: Vec<&str> = self.nodes.iter().map(|(_, v)| v.as_str()).collect();
        format!(
            "{} {} {} workflow glue",
            self.name,
            self.description.as_deref().unwrap_or(""),
            members.join(" ")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![("Name".to_string(), self.name.clone())];
        if let Some(d) = &self.description {
            rows.push(("Description".to_string(), d.clone()));
        }
        if let Some(m) = self.max_concurrent_runs {
            rows.push(("Max Concurrent Runs".to_string(), m.to_string()));
        }
        if let Some(t) = &self.created {
            rows.push(("Created".to_string(), t.clone()));
        }
        if let Some(t) = &self.last_modified {
            rows.push(("Last Modified".to_string(), t.clone()));
        }
        let mut last = Vec::new();
        if let Some(s) = &self.last_run_status {
            last.push(("  Status".to_string(), s.clone()));
        }
        if let Some(t) = &self.last_run_started {
            last.push(("  Started".to_string(), t.clone()));
        }
        if let Some(t) = &self.last_run_completed {
            last.push(("  Completed".to_string(), t.clone()));
        }
        if let Some(e) = &self.last_run_error {
            last.push(("  Error".to_string(), e.clone()));
        }
        last.extend(self.last_run_stats.clone());
        push_group(&mut rows, "Last Run", last);
        push_group(&mut rows, "Graph Nodes", self.nodes.clone());
        push_group(
            &mut rows,
            "Graph Edges",
            self.edges
                .iter()
                .map(|e| ("  Edge".to_string(), e.clone()))
                .collect(),
        );
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/etl-configuration/workflows/view/{}",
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

/// True when a `ConnectionProperties` key carries credential material and must
/// never be rendered, whatever the API handed back. `SECRET_ID` and `*_ARN`
/// keys are **references** (a Secrets Manager id/ARN) and stay visible.
pub fn is_credential_property(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    if k == "SECRET_ID" || k.ends_with("_ARN") {
        return false;
    }
    k.starts_with("ENCRYPTED_")
        || [
            "PASSWORD",
            "SECRET",
            "TOKEN",
            "KEYTAB",
            "CREDENTIAL",
            "PRIVATE",
            "CERT_STRING",
            "PASSPHRASE",
        ]
        .iter()
        .any(|w| k.contains(w))
}

#[derive(Debug, Clone)]
pub struct GlueConnection {
    pub name: String,
    pub connection_type: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub status_reason: Option<String>,
    pub match_criteria: Vec<String>,
    /// Credential-looking keys already removed (see [`is_credential_property`]).
    pub properties: Vec<(String, String)>,
    /// How many properties were withheld, so the pane can say so.
    pub hidden_properties: usize,
    pub subnet_id: Option<String>,
    pub availability_zone: Option<String>,
    pub security_groups: Vec<String>,
    /// Secrets Manager id/ARN reference — shown, never resolved.
    pub secret_arn: Option<String>,
    pub auth_type: Option<String>,
    pub created: Option<String>,
    pub last_updated: Option<String>,
    pub tags: HashMap<String, String>,
}

impl GlueConnection {
    pub fn from_sdk(c: &aws_sdk_glue::types::Connection) -> Self {
        let mut properties = Vec::new();
        let mut hidden = 0usize;
        if let Some(m) = c.connection_properties() {
            for (k, v) in m {
                if is_credential_property(k.as_str()) {
                    hidden += 1;
                } else {
                    properties.push((k.as_str().to_string(), v.clone()));
                }
            }
        }
        properties.sort_by(|a, b| a.0.cmp(&b.0));
        let phys = c.physical_connection_requirements();
        let auth = c.authentication_configuration();
        Self {
            name: c.name().unwrap_or_default().to_string(),
            connection_type: c
                .connection_type()
                .map(|t| t.as_str().to_string())
                .unwrap_or_else(|| "UNKNOWN".to_string()),
            description: c.description().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            status: c.status().map(|s| s.as_str().to_string()),
            status_reason: c
                .status_reason()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            match_criteria: c.match_criteria().to_vec(),
            properties,
            hidden_properties: hidden,
            subnet_id: phys.and_then(|p| p.subnet_id()).map(|s| s.to_string()),
            availability_zone: phys
                .and_then(|p| p.availability_zone())
                .map(|s| s.to_string()),
            security_groups: phys
                .map(|p| p.security_group_id_list().to_vec())
                .unwrap_or_default(),
            secret_arn: auth.and_then(|a| a.secret_arn()).map(|s| s.to_string()),
            auth_type: auth
                .and_then(|a| a.authentication_type())
                .map(|t| t.as_str().to_string()),
            created: fmt_epoch(c.creation_time()),
            last_updated: fmt_epoch(c.last_updated_time()),
            tags: HashMap::new(),
        }
    }
}

impl Resource for GlueConnection {
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Connection"
    }
    fn state(&self) -> ResourceState {
        match self.status.as_deref() {
            Some("READY") => ResourceState::Available,
            Some("IN_PROGRESS") => ResourceState::Pending,
            Some("FAILED") => ResourceState::Unavailable,
            Some(other) => ResourceState::Unknown(other.to_string()),
            None => ResourceState::stateless(),
        }
    }
    fn state_label(&self) -> String {
        match &self.status {
            Some(s) => native_state_label(s, || self.state()),
            None => String::new(),
        }
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("connection/{}", self.name), &mut self.tags))
    }
    fn list_summary(&self) -> Option<String> {
        Some(self.connection_type.clone())
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} connection glue jdbc",
            self.name,
            self.connection_type,
            self.description.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            ("Type".to_string(), self.connection_type.clone()),
        ];
        if let Some(s) = &self.status {
            rows.push(("Status".to_string(), s.clone()));
        }
        if let Some(s) = &self.status_reason {
            rows.push(("Status Reason".to_string(), s.clone()));
        }
        if let Some(d) = &self.description {
            rows.push(("Description".to_string(), d.clone()));
        }
        if !self.match_criteria.is_empty() {
            rows.push(("Match Criteria".to_string(), self.match_criteria.join(", ")));
        }
        let mut net = Vec::new();
        if let Some(s) = &self.subnet_id {
            net.push(("  Subnet".to_string(), s.clone()));
        }
        for sg in &self.security_groups {
            net.push(("  Security Group".to_string(), sg.clone()));
        }
        if let Some(z) = &self.availability_zone {
            net.push(("  Availability Zone".to_string(), z.clone()));
        }
        push_group(&mut rows, "Network", net);
        let mut auth = Vec::new();
        if let Some(t) = &self.auth_type {
            auth.push(("  Type".to_string(), t.clone()));
        }
        if let Some(a) = &self.secret_arn {
            auth.push(("  Secret".to_string(), a.clone())); // reference only
        }
        push_group(&mut rows, "Authentication", auth);
        let mut props: Vec<(String, String)> = self
            .properties
            .iter()
            .map(|(k, v)| (format!("  {}", k), v.clone()))
            .collect();
        if self.hidden_properties > 0 {
            props.push((
                "  (credentials)".to_string(),
                format!("{} hidden", self.hidden_properties),
            ));
        }
        push_group(&mut rows, "Properties", props);
        if self.created.is_some() || self.last_updated.is_some() {
            rows.push((String::new(), String::new()));
            if let Some(t) = &self.created {
                rows.push(("Created".to_string(), t.clone()));
            }
            if let Some(t) = &self.last_updated {
                rows.push(("Last Updated".to_string(), t.clone()));
            }
        }
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/glue/home?region={}#/v2/connections",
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

#[derive(Debug, Clone)]
pub struct GlueDqRuleset {
    pub name: String,
    pub description: Option<String>,
    pub database: Option<String>,
    pub table: Option<String>,
    pub rule_count: Option<i32>,
    pub created: Option<String>,
    pub last_modified: Option<String>,
    /// The DQDL text; `None` when the per-ruleset fetch was capped or denied.
    pub ruleset: Option<String>,
    pub tags: HashMap<String, String>,
}

impl GlueDqRuleset {
    pub fn from_summary(s: &aws_sdk_glue::types::DataQualityRulesetListDetails) -> Self {
        Self {
            name: s.name().unwrap_or_default().to_string(),
            description: s.description().filter(|d| !d.is_empty()).map(|d| d.to_string()),
            database: s.target_table().map(|t| t.database_name().to_string()),
            table: s.target_table().map(|t| t.table_name().to_string()),
            rule_count: s.rule_count(),
            created: fmt_epoch(s.created_on()),
            last_modified: fmt_epoch(s.last_modified_on()),
            ruleset: None,
            tags: HashMap::new(),
        }
    }
}

impl Resource for GlueDqRuleset {
    fn id(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Glue Data Quality Ruleset"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn list_tags_slot(&mut self) -> Option<(String, &mut HashMap<String, String>)> {
        Some((format!("dataQualityRuleset/{}", self.name), &mut self.tags))
    }
    fn list_summary(&self) -> Option<String> {
        match (&self.database, &self.table) {
            (Some(d), Some(t)) => Some(format!("{}.{}", d, t)),
            _ => None,
        }
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} data quality ruleset dqdl glue",
            self.name,
            self.description.as_deref().unwrap_or(""),
            self.database.as_deref().unwrap_or(""),
            self.table.as_deref().unwrap_or("")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![("Name".to_string(), self.name.clone())];
        if let Some(d) = &self.description {
            rows.push(("Description".to_string(), d.clone()));
        }
        if let Some(d) = &self.database {
            rows.push(("Target Database".to_string(), d.clone()));
        }
        if let Some(t) = &self.table {
            rows.push(("Target Table".to_string(), t.clone()));
        }
        if let Some(n) = self.rule_count {
            rows.push(("Rule Count".to_string(), n.to_string()));
        }
        if let Some(t) = &self.created {
            rows.push(("Created".to_string(), t.clone()));
        }
        if let Some(t) = &self.last_modified {
            rows.push(("Last Modified".to_string(), t.clone()));
        }
        match &self.ruleset {
            Some(dqdl) => {
                rows.push((String::new(), String::new()));
                rows.push(("DQDL".to_string(), String::new()));
                for line in dqdl.lines().filter(|l| !l.trim().is_empty()) {
                    rows.push(("  Rule".to_string(), line.trim().to_string()));
                }
            }
            None => {
                rows.push((
                    "DQDL".to_string(),
                    "not loaded (over the cap, or denied)".to_string(),
                ));
            }
        }
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/gluestudio/home?region={}#/data-quality",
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

#[cfg(test)]
mod trigger_workflow_connection_tests {
    use super::*;
    use aws_sdk_glue::types as t;

    #[test]
    fn a_password_property_is_never_rendered() {
        let conn = t::Connection::builder()
            .name("db")
            .connection_type(t::ConnectionType::Jdbc)
            .connection_properties(t::ConnectionPropertyKey::Password, "hunter2")
            .connection_properties(t::ConnectionPropertyKey::EncryptedPassword, "enc-blob")
            .connection_properties(t::ConnectionPropertyKey::KafkaSaslScramPassword, "scram-pw")
            .connection_properties(t::ConnectionPropertyKey::UserName, "admin")
            .connection_properties(t::ConnectionPropertyKey::SecretId, "my/secret")
            .connection_properties(
                t::ConnectionPropertyKey::JdbcConnectionUrl,
                "jdbc:postgresql://h:5432/d",
            )
            .build();
        let c = GlueConnection::from_sdk(&conn);
        let rendered = format!("{:?} {:?}", c.details(), c.search_text());
        for secret in ["hunter2", "enc-blob", "scram-pw"] {
            assert!(!rendered.contains(secret), "leaked {secret}: {rendered}");
        }
        assert_eq!(c.hidden_properties, 3);
        // References and non-secret properties stay.
        assert!(rendered.contains("my/secret"));
        assert!(rendered.contains("admin"));
        assert!(rendered.contains("3 hidden"));
    }

    #[test]
    fn credential_keys_are_told_from_secret_references() {
        for k in [
            "PASSWORD",
            "ENCRYPTED_PASSWORD",
            "KAFKA_CLIENT_KEY_PASSWORD",
            "AUTH_TOKEN",
            "CUSTOM_JDBC_CERT_STRING",
        ] {
            assert!(is_credential_property(k), "{k}");
        }
        for k in [
            "SECRET_ID",
            "KAFKA_SASL_SCRAM_SECRETS_ARN",
            "USERNAME",
            "JDBC_CONNECTION_URL",
            "KAFKA_CLIENT_KEYSTORE",
        ] {
            assert!(!is_credential_property(k), "{k}");
        }
    }

    #[test]
    fn a_scheduled_trigger_shows_its_schedule_and_the_job_it_starts() {
        let trig = t::Trigger::builder()
            .name("nightly")
            .r#type(t::TriggerType::Scheduled)
            .state(t::TriggerState::Activated)
            .schedule("cron(0 2 * * ? *)")
            .actions(t::Action::builder().job_name("etl").build())
            .build();
        let g = GlueTrigger::from_sdk(&trig);
        assert_eq!(g.state(), ResourceState::Available);
        assert_eq!(g.list_summary().as_deref(), Some("SCHEDULED cron(0 2 * * ? *)"));
        let rows = g.details();
        assert!(rows.contains(&("Schedule".to_string(), "cron(0 2 * * ? *)".to_string())));
        assert!(rows.contains(&("  Job".to_string(), "etl".to_string())));
    }

    #[test]
    fn a_conditional_trigger_lists_what_it_waits_for() {
        let trig = t::Trigger::builder()
            .name("after")
            .r#type(t::TriggerType::Conditional)
            .state(t::TriggerState::Deactivated)
            .predicate(
                t::Predicate::builder()
                    .logical(t::Logical::And)
                    .conditions(
                        t::Condition::builder()
                            .job_name("a")
                            .state(t::JobRunState::Succeeded)
                            .build(),
                    )
                    .conditions(
                        t::Condition::builder()
                            .crawler_name("c")
                            .crawl_state(t::CrawlState::Succeeded)
                            .build(),
                    )
                    .build(),
            )
            .build();
        let g = GlueTrigger::from_sdk(&trig);
        assert_eq!(g.state(), ResourceState::Stopped);
        let rows = g.details();
        assert!(rows.contains(&("  Job".to_string(), "a is SUCCEEDED".to_string())));
        assert!(rows.contains(&("  Crawler".to_string(), "c is SUCCEEDED".to_string())));
        assert!(rows.contains(&("  Logical".to_string(), "AND".to_string())));
    }

    #[test]
    fn a_workflow_shows_its_graph_by_name_and_its_last_run() {
        let wf = t::Workflow::builder()
            .name("pipeline")
            .graph(
                t::WorkflowGraph::builder()
                    .nodes(
                        t::Node::builder()
                            .r#type(t::NodeType::Trigger)
                            .name("start")
                            .unique_id("n1")
                            .build(),
                    )
                    .nodes(
                        t::Node::builder()
                            .r#type(t::NodeType::Job)
                            .name("etl")
                            .unique_id("n2")
                            .build(),
                    )
                    .edges(t::Edge::builder().source_id("n1").destination_id("n2").build())
                    .build(),
            )
            .last_run(
                t::WorkflowRun::builder()
                    .status(t::WorkflowRunStatus::Error)
                    .error_message("boom")
                    .statistics(
                        t::WorkflowRunStatistics::builder()
                            .total_actions(3)
                            .failed_actions(1)
                            .succeeded_actions(2)
                            .build(),
                    )
                    .build(),
            )
            .build();
        let w = GlueWorkflow::from_sdk(&wf);
        assert_eq!(w.state(), ResourceState::Unavailable);
        let rows = w.details();
        assert!(rows.contains(&("  Edge".to_string(), "start → etl".to_string())));
        assert!(rows.contains(&("  Job".to_string(), "etl".to_string())));
        assert!(rows.contains(&("  Error".to_string(), "boom".to_string())));
        assert!(rows.contains(&("  Failed".to_string(), "1 of 3".to_string())));
    }

    #[test]
    fn a_ruleset_renders_one_row_per_dqdl_line_or_says_it_is_not_loaded() {
        let s = t::DataQualityRulesetListDetails::builder()
            .name("rs")
            .target_table(
                t::DataQualityTargetTable::builder()
                    .table_name("orders")
                    .database_name("sales")
                    .build()
                    .unwrap(),
            )
            .rule_count(2)
            .build();
        let mut r = GlueDqRuleset::from_summary(&s);
        assert_eq!(r.list_summary().as_deref(), Some("sales.orders"));
        assert!(r
            .details()
            .iter()
            .any(|(k, v)| k == "DQDL" && v.contains("not loaded")));
        r.ruleset = Some("Rules = [\nIsComplete \"id\",\nRowCount > 0\n]".to_string());
        let n = r.details().iter().filter(|(k, _)| k == "  Rule").count();
        assert_eq!(n, 4);
    }
}
