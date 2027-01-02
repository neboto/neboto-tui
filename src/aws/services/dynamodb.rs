use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_dynamodb::types::AttributeValue;
use aws_sdk_dynamodb::Client as DdbClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

pub mod query;


pub struct DynamoDbService {
    client: DdbClient,
}

impl DynamoDbService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.dynamodb_client(),
        }
    }
}

#[async_trait]
impl AwsService for DynamoDbService {
    fn service_type(&self) -> ServiceType {
        ServiceType::DynamoDb
    }

    fn name(&self) -> &str {
        "DynamoDB"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::DynamoDb).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        // Phase 1: list_tables is names-only (paginated).
        let mut names: Vec<String> = Vec::new();
        let mut start: Option<String> = None;
        loop {
            let mut req = self.client.list_tables();
            if let Some(s) = &start {
                req = req.exclusive_start_table_name(s);
            }
            match req.send().await {
                Ok(resp) => {
                    names.extend(resp.table_names().iter().cloned());
                    start = crate::aws::pagination::next_page_token(resp.last_evaluated_table_name(), &start);
                    if start.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: friendly_error(&crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }

        // Phase 2: describe_table per table, bounded concurrency.
        let mut total = 0usize;
        for chunk in names.chunks(8) {
            let futs = chunk.iter().map(|name| {
                let client = self.client.clone();
                let name = name.clone();
                async move {
                    client
                        .describe_table()
                        .table_name(&name)
                        .send()
                        .await
                        .ok()
                        .and_then(|r| r.table)
                        .map(|t| DdbTable::from_sdk(&t))
                }
            });
            let batch: Vec<Box<dyn Resource>> = futures::future::join_all(futs)
                .await
                .into_iter()
                .flatten()
                .map(|t| Box::new(t) as Box<dyn Resource>)
                .collect();
            let count = batch.len();
            if count > 0 {
                total += count;
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: batch,
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: Some(names.len()),
                        status_message: None,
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

fn friendly_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("expiredtoken")
        || low.contains("expired")
        || low.contains("unable to locate credentials")
        || low.contains("the security token")
    {
        "AWS credentials are expired or missing — refresh them and reload (r).".to_string()
    } else if low.contains("accessdenied") || low.contains("not authorized") {
        "Access denied — need dynamodb:ListTables and dynamodb:DescribeTable.".to_string()
    } else {
        format!("Failed to load DynamoDB tables: {}", raw)
    }
}

// ── Key-schema helper ─────────────────────────────────────────────────────────

/// Pull (pk_name, pk_type, sk_name, sk_type) out of a key schema + attribute
/// type map. Types are the DynamoDB scalar codes: S / N / B.
fn key_pair(
    schema: &[aws_sdk_dynamodb::types::KeySchemaElement],
    types: &HashMap<String, String>,
) -> (String, String, Option<String>, Option<String>) {
    let mut pk = String::new();
    let mut pk_t = "S".to_string();
    let mut sk = None;
    let mut sk_t = None;
    for k in schema {
        let name = k.attribute_name().to_string();
        let ty = types.get(&name).cloned().unwrap_or_else(|| "S".to_string());
        match k.key_type() {
            aws_sdk_dynamodb::types::KeyType::Hash => {
                pk = name;
                pk_t = ty;
            }
            aws_sdk_dynamodb::types::KeyType::Range => {
                sk = Some(name);
                sk_t = Some(ty);
            }
            _ => {}
        }
    }
    (pk, pk_t, sk, sk_t)
}

// ── DdbTable ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct DdbIndex {
    pub name: String,
    pub keys: String,       // "pk (HASH) / sk (RANGE)" display
    pub projection: String, // ALL / KEYS_ONLY / INCLUDE(...)
    pub status: String,
    pub read_capacity: Option<i64>,
    pub write_capacity: Option<i64>,
    // For querying the index:
    pub pk_name: String,
    pub pk_type: String,
    pub sk_name: Option<String>,
    pub sk_type: Option<String>,
}

/// One global-table replica, as `DescribeTable` reports it (no extra call).
#[derive(Debug, Clone, PartialEq)]
pub struct DdbReplica {
    pub region: String,
    pub status: String,
    /// `ReplicaStatusDescription`, e.g. why a replica is inaccessible.
    pub detail: String,
    pub table_class: String,
}

#[derive(Debug, Clone)]
pub struct DdbTable {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub item_count: i64,
    pub size_bytes: i64,
    pub billing_mode: String, // PROVISIONED / PAY_PER_REQUEST
    pub read_capacity: Option<i64>,
    pub write_capacity: Option<i64>,
    pub partition_key: String,
    pub partition_key_type: String,
    pub sort_key: Option<String>,
    pub sort_key_type: Option<String>,
    pub gsis: Vec<DdbIndex>,
    pub lsis: Vec<DdbIndex>,
    pub stream_enabled: bool,
    pub stream_view_type: Option<String>,
    pub created: Option<String>,
    pub replicas: Vec<DdbReplica>,
    /// `MultiRegionConsistency` (EVENTUAL / STRONG) for a global table.
    pub consistency: Option<String>,
    /// An MRSC global table's witness Regions: (region, status).
    pub witnesses: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
}

impl DdbTable {
    pub fn from_sdk(t: &aws_sdk_dynamodb::types::TableDescription) -> Self {
        let types: HashMap<String, String> = t
            .attribute_definitions()
            .iter()
            .map(|a| (a.attribute_name().to_string(), a.attribute_type().as_str().to_string()))
            .collect();

        let (partition_key, partition_key_type, sort_key, sort_key_type) =
            key_pair(t.key_schema(), &types);

        let billing_mode = t
            .billing_mode_summary()
            .and_then(|b| b.billing_mode())
            .map(|m| m.as_str().to_string())
            .unwrap_or_else(|| "PROVISIONED".to_string());

        let pt = t.provisioned_throughput();
        let read_capacity = pt.and_then(|p| p.read_capacity_units()).filter(|v| *v > 0);
        let write_capacity = pt.and_then(|p| p.write_capacity_units()).filter(|v| *v > 0);

        let mk_index = |name: String,
                        schema: &[aws_sdk_dynamodb::types::KeySchemaElement],
                        proj: Option<&aws_sdk_dynamodb::types::Projection>,
                        status: String,
                        rcu: Option<i64>,
                        wcu: Option<i64>|
         -> DdbIndex {
            let (pk_name, pk_type, sk_name, sk_type) = key_pair(schema, &types);
            let keys = match &sk_name {
                Some(sk) => format!("{} (HASH) / {} (RANGE)", pk_name, sk),
                None => format!("{} (HASH)", pk_name),
            };
            let projection = proj
                .map(|p| {
                    let kind = p
                        .projection_type()
                        .map(|t| t.as_str().to_string())
                        .unwrap_or_default();
                    if kind == "INCLUDE" {
                        format!("INCLUDE({})", p.non_key_attributes().join(", "))
                    } else {
                        kind
                    }
                })
                .unwrap_or_default();
            DdbIndex {
                name,
                keys,
                projection,
                status,
                read_capacity: rcu,
                write_capacity: wcu,
                pk_name,
                pk_type,
                sk_name,
                sk_type,
            }
        };

        let gsis = t
            .global_secondary_indexes()
            .iter()
            .map(|g| {
                let pt = g.provisioned_throughput();
                mk_index(
                    g.index_name().unwrap_or_default().to_string(),
                    g.key_schema(),
                    g.projection(),
                    g.index_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                    pt.and_then(|p| p.read_capacity_units()).filter(|v| *v > 0),
                    pt.and_then(|p| p.write_capacity_units()).filter(|v| *v > 0),
                )
            })
            .collect();

        let lsis = t
            .local_secondary_indexes()
            .iter()
            .map(|l| {
                mk_index(
                    l.index_name().unwrap_or_default().to_string(),
                    l.key_schema(),
                    l.projection(),
                    String::new(),
                    None,
                    None,
                )
            })
            .collect();

        let stream = t.stream_specification();
        Self {
            name: t.table_name().unwrap_or_default().to_string(),
            arn: t.table_arn().unwrap_or_default().to_string(),
            status: t.table_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            item_count: t.item_count().unwrap_or(0),
            size_bytes: t.table_size_bytes().unwrap_or(0),
            billing_mode,
            read_capacity,
            write_capacity,
            partition_key,
            partition_key_type,
            sort_key,
            sort_key_type,
            gsis,
            lsis,
            stream_enabled: stream.map(|s| s.stream_enabled()).unwrap_or(false),
            stream_view_type: stream
                .and_then(|s| s.stream_view_type())
                .map(|v| v.as_str().to_string()),
            created: t.creation_date_time().map(|d| fmt_epoch_secs(d.secs())),
            replicas: t
                .replicas()
                .iter()
                .map(|r| DdbReplica {
                    region: r.region_name().unwrap_or_default().to_string(),
                    status: r
                        .replica_status()
                        .map(|s| s.as_str().to_string())
                        .unwrap_or_default(),
                    detail: r.replica_status_description().unwrap_or_default().to_string(),
                    table_class: r
                        .replica_table_class_summary()
                        .and_then(|c| c.table_class())
                        .map(|c| c.as_str().to_string())
                        .unwrap_or_default(),
                })
                .collect(),
            consistency: t.multi_region_consistency().map(|c| c.as_str().to_string()),
            witnesses: t
                .global_table_witnesses()
                .iter()
                .map(|w| {
                    (
                        w.region_name().unwrap_or_default().to_string(),
                        w.witness_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
                    )
                })
                .collect(),
            tags: HashMap::new(),
        }
    }

    /// A provisioned global table: the only kind `DescribeTableReplicaAutoScaling`
    /// is documented for.
    pub fn has_replica_autoscaling(&self) -> bool {
        self.billing_mode != "PAY_PER_REQUEST" && !self.replicas.is_empty()
    }

    /// A provisioned single-Region table: its auto scaling, if any, is in
    /// Application Auto Scaling.
    pub fn has_app_autoscaling(&self) -> bool {
        self.billing_mode != "PAY_PER_REQUEST" && self.replicas.is_empty()
    }

    /// The table + each GSI as a queryable index. The first entry (`(table)`)
    /// has an empty `name` meaning the base table (no IndexName).
    pub fn queryable_indexes(&self) -> Vec<DdbIndex> {
        let mut out = vec![DdbIndex {
            name: String::new(),
            keys: String::new(),
            projection: String::new(),
            status: String::new(),
            read_capacity: None,
            write_capacity: None,
            pk_name: self.partition_key.clone(),
            pk_type: self.partition_key_type.clone(),
            sk_name: self.sort_key.clone(),
            sk_type: self.sort_key_type.clone(),
        }];
        out.extend(self.gsis.iter().cloned());
        out.extend(self.lsis.iter().cloned());
        out
    }
}

crate::sections! {
    pub enum DdbTableDetailSection,
    pub static DDB_TABLE_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_ddb_overview_load,
        Indexes "Indexes",
        Capacity "Capacity" => crate::app::App::trigger_ddb_autoscaling_load,
        Backups "Backups" => crate::app::App::trigger_ddb_backups_load,
        Streams "Streams" => crate::app::App::trigger_ddb_kinesis_load,
        Insights "Insights" => crate::app::App::trigger_ddb_insights_load,
        Policy "Policy" => crate::app::App::trigger_ddb_policy_load,
        Exports "Exports" => crate::app::App::trigger_ddb_jobs_load,
        Tags "Tags" => crate::app::App::trigger_ddb_tags_load,
    ]
}

impl Resource for DdbTable {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&DDB_TABLE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws dynamodb describe-table --table-name {}",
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
        "DynamoDB Table"
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "CREATING" | "UPDATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
            "INACCESSIBLE_ENCRYPTION_CREDENTIALS" | "ARCHIVING" | "ARCHIVED" => {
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
        format!("{} {} {}", self.name, self.partition_key, self.billing_mode)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Billing Mode".to_string(), self.billing_mode.clone()),
            ("Items (approx)".to_string(), self.item_count.to_string()),
            ("Partition Key".to_string(), self.partition_key.clone()),
            (
                "Sort Key".to_string(),
                self.sort_key.clone().unwrap_or_else(|| "—".to_string()),
            ),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/dynamodbv2/home?region={region}#table?name={}",
            self.name
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Streams, Contributor Insights, resource policy (#403) ─────────────────────

/// One Kinesis Data Streams destination (change data capture).
#[derive(Debug, Clone, PartialEq)]
pub struct DdbKinesisDestination {
    pub stream_arn: String,
    pub status: String,
    /// Why a destination isn't active, when AWS says.
    pub detail: String,
    /// `MILLISECOND` / `MICROSECOND`.
    pub precision: String,
}

pub async fn fetch_ddb_kinesis(client: DdbClient, table: String) -> std::result::Result<Vec<DdbKinesisDestination>, String> {
    let out = client
        .describe_kinesis_streaming_destination()
        .table_name(&table)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    Ok(out
        .kinesis_data_stream_destinations()
        .iter()
        .map(|d| DdbKinesisDestination {
            stream_arn: d.stream_arn().unwrap_or_default().to_string(),
            status: d.destination_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            detail: d.destination_status_description().unwrap_or_default().to_string(),
            precision: d
                .approximate_creation_date_time_precision()
                .map(|p| p.as_str().to_string())
                .unwrap_or_default(),
        })
        .collect())
}

/// Contributor Insights on the table (`index: None`) or one of its indexes.
#[derive(Debug, Clone, PartialEq)]
pub struct DdbInsights {
    pub index: Option<String>,
    /// ENABLED / DISABLED / ENABLING / DISABLING / FAILED.
    pub status: String,
    /// `ACCESSED_AND_THROTTLED_KEYS` / `THROTTLED_KEYS`.
    pub mode: String,
}

/// `ListContributorInsights` for one table: an entry for the table and each
/// index it has been set on. An index with no entry has never had it.
pub async fn fetch_ddb_insights(client: DdbClient, table: String) -> std::result::Result<Vec<DdbInsights>, String> {
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .list_contributor_insights()
            .table_name(&table)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(resp.contributor_insights_summaries().iter().map(|c| DdbInsights {
            index: c.index_name().filter(|i| !i.is_empty()).map(str::to_string),
            status: c.contributor_insights_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            mode: c.contributor_insights_mode().map(|m| m.as_str().to_string()).unwrap_or_default(),
        }));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    Ok(out)
}

/// The table's resource-based policy; `None` when it has none
/// (`PolicyNotFoundException`, the normal case).
pub async fn fetch_ddb_policy(client: DdbClient, arn: String) -> std::result::Result<Option<String>, String> {
    match client.get_resource_policy().resource_arn(arn).send().await {
        Ok(out) => Ok(out.policy().filter(|p| !p.is_empty()).map(str::to_string)),
        Err(e) if e.as_service_error().is_some_and(|s| s.is_policy_not_found_exception()) => Ok(None),
        Err(e) => Err(crate::error::sdk_error_message(&e)),
    }
}

// ── S3 export / import jobs and replica auto scaling (#403) ───────────────────

/// Export and import jobs described per table (newest first).
pub const DDB_JOB_CAP: usize = 20;

/// One `ExportTableToPointInTime` job, from `DescribeExport` (or only its
/// `ListExports` summary when the describe failed).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DdbExport {
    pub arn: String,
    /// `IN_PROGRESS` / `COMPLETED` / `FAILED`.
    pub status: String,
    /// `FULL_EXPORT` / `INCREMENTAL_EXPORT`.
    pub kind: String,
    /// `s3://bucket/prefix`.
    pub destination: String,
    /// `DYNAMODB_JSON` / `ION`.
    pub format: String,
    /// The point in time a full export captures.
    pub export_time: Option<String>,
    /// An incremental export's window, `from → to`.
    pub window: Option<String>,
    pub started: Option<String>,
    pub ended: Option<String>,
    pub started_secs: i64,
    pub item_count: Option<i64>,
    pub billed_bytes: Option<i64>,
    /// `FailureCode: FailureMessage` for a failed job.
    pub failure: String,
}

impl DdbExport {
    pub fn from_summary(s: &aws_sdk_dynamodb::types::ExportSummary) -> Self {
        Self {
            arn: s.export_arn().unwrap_or_default().to_string(),
            status: s.export_status().map(|v| v.as_str().to_string()).unwrap_or_default(),
            kind: s.export_type().map(|v| v.as_str().to_string()).unwrap_or_default(),
            ..Default::default()
        }
    }

    pub fn from_sdk(d: &aws_sdk_dynamodb::types::ExportDescription) -> Self {
        let secs = |t: Option<&aws_smithy_types::DateTime>| t.map(|t| fmt_epoch_secs(t.secs()));
        let window = d.incremental_export_specification().map(|i| {
            format!(
                "{} → {}",
                secs(i.export_from_time()).unwrap_or_else(|| "—".into()),
                secs(i.export_to_time()).unwrap_or_else(|| "—".into())
            )
        });
        Self {
            arn: d.export_arn().unwrap_or_default().to_string(),
            status: d.export_status().map(|v| v.as_str().to_string()).unwrap_or_default(),
            kind: d.export_type().map(|v| v.as_str().to_string()).unwrap_or_default(),
            destination: s3_url(d.s3_bucket().unwrap_or_default(), d.s3_prefix()),
            format: d.export_format().map(|v| v.as_str().to_string()).unwrap_or_default(),
            export_time: secs(d.export_time()),
            window,
            started: secs(d.start_time()),
            ended: secs(d.end_time()),
            started_secs: d.start_time().map(|t| t.secs()).unwrap_or(0),
            item_count: d.item_count(),
            billed_bytes: d.billed_size_bytes(),
            failure: failure_text(d.failure_code(), d.failure_message()),
        }
    }
}

/// One `ImportTable` job whose target is this table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DdbImport {
    pub arn: String,
    /// `IN_PROGRESS` / `COMPLETED` / `CANCELLING` / `CANCELLED` / `FAILED`.
    pub status: String,
    /// `s3://bucket/prefix`.
    pub source: String,
    /// `CSV` / `DYNAMODB_JSON` / `ION`.
    pub format: String,
    pub started: Option<String>,
    pub ended: Option<String>,
    pub started_secs: i64,
    pub imported: Option<i64>,
    pub processed: Option<i64>,
    pub errors: i64,
    pub log_group: String,
    pub failure: String,
}

impl DdbImport {
    pub fn from_summary(s: &aws_sdk_dynamodb::types::ImportSummary) -> Self {
        let secs = |t: Option<&aws_smithy_types::DateTime>| t.map(|t| fmt_epoch_secs(t.secs()));
        Self {
            arn: s.import_arn().unwrap_or_default().to_string(),
            status: s.import_status().map(|v| v.as_str().to_string()).unwrap_or_default(),
            source: s
                .s3_bucket_source()
                .map(|b| s3_url(b.s3_bucket(), b.s3_key_prefix()))
                .unwrap_or_default(),
            format: s.input_format().map(|v| v.as_str().to_string()).unwrap_or_default(),
            started: secs(s.start_time()),
            ended: secs(s.end_time()),
            started_secs: s.start_time().map(|t| t.secs()).unwrap_or(0),
            log_group: s.cloud_watch_log_group_arn().unwrap_or_default().to_string(),
            ..Default::default()
        }
    }

    /// The summary, plus what only `DescribeImport` returns: item counts,
    /// the error count and why a job failed.
    pub fn with_description(mut self, d: &aws_sdk_dynamodb::types::ImportTableDescription) -> Self {
        self.imported = Some(d.imported_item_count());
        self.processed = Some(d.processed_item_count());
        self.errors = d.error_count();
        self.failure = failure_text(d.failure_code(), d.failure_message());
        self
    }
}

fn s3_url(bucket: &str, prefix: Option<&str>) -> String {
    if bucket.is_empty() {
        return String::new();
    }
    match prefix.map(|p| p.trim_matches('/')).filter(|p| !p.is_empty()) {
        Some(p) => format!("s3://{bucket}/{p}/"),
        None => format!("s3://{bucket}/"),
    }
}

fn failure_text(code: Option<&str>, message: Option<&str>) -> String {
    match (code.filter(|c| !c.is_empty()), message.filter(|m| !m.is_empty())) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (Some(c), None) => c.to_string(),
        (None, Some(m)) => m.to_string(),
        (None, None) => String::new(),
    }
}

/// A table's export and import jobs. Each half fails on its own, so a denied
/// `ListImports` still shows the exports.
#[derive(Debug, Clone, PartialEq)]
pub struct DdbJobs {
    pub exports: std::result::Result<Vec<DdbExport>, String>,
    pub imports: std::result::Result<Vec<DdbImport>, String>,
    /// More jobs existed than [`DDB_JOB_CAP`].
    pub more_exports: bool,
    pub more_imports: bool,
}

pub async fn fetch_ddb_jobs(client: DdbClient, arn: String) -> std::result::Result<DdbJobs, String> {
    let (exports, imports) = tokio::join!(
        fetch_ddb_exports(client.clone(), arn.clone()),
        fetch_ddb_imports(client, arn)
    );
    let (exports, more_exports) = match exports {
        Ok((l, more)) => (Ok(l), more),
        Err(e) => (Err(e), false),
    };
    let (imports, more_imports) = match imports {
        Ok((l, more)) => (Ok(l), more),
        Err(e) => (Err(e), false),
    };
    Ok(DdbJobs { exports, imports, more_exports, more_imports })
}

/// `ListExports(TableArn)` until [`DDB_JOB_CAP`] + 1 summaries, then
/// `DescribeExport` on the first [`DDB_JOB_CAP`] (the summary carries no
/// time, so the list's own order decides which). A failed describe keeps the
/// summary's status and type.
async fn fetch_ddb_exports(client: DdbClient, arn: String) -> std::result::Result<(Vec<DdbExport>, bool), String> {
    use futures::stream::{self, StreamExt};
    let mut summaries = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .list_exports()
            .table_arn(&arn)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        summaries.extend(resp.export_summaries().iter().cloned());
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() || summaries.len() > DDB_JOB_CAP {
            break;
        }
    }
    let more = summaries.len() > DDB_JOB_CAP;
    summaries.truncate(DDB_JOB_CAP);
    let mut out: Vec<DdbExport> = stream::iter(summaries)
        .map(|s| {
            let client = client.clone();
            async move {
                match client.describe_export().export_arn(s.export_arn().unwrap_or_default()).send().await {
                    Ok(d) => d.export_description().map(DdbExport::from_sdk).unwrap_or_else(|| DdbExport::from_summary(&s)),
                    Err(_) => DdbExport::from_summary(&s),
                }
            }
        })
        .buffered(5)
        .collect()
        .await;
    out.sort_by_key(|e| std::cmp::Reverse(e.started_secs));
    Ok((out, more))
}

/// `ListImports(TableArn)` — imports *into* this table, which is the table
/// `ImportTable` created, so most tables have none.
async fn fetch_ddb_imports(client: DdbClient, arn: String) -> std::result::Result<(Vec<DdbImport>, bool), String> {
    use futures::stream::{self, StreamExt};
    let mut summaries = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .list_imports()
            .table_arn(&arn)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        summaries.extend(resp.import_summary_list().iter().map(DdbImport::from_summary));
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() || summaries.len() > DDB_JOB_CAP {
            break;
        }
    }
    summaries.sort_by_key(|i| std::cmp::Reverse(i.started_secs));
    let more = summaries.len() > DDB_JOB_CAP;
    summaries.truncate(DDB_JOB_CAP);
    let out = stream::iter(summaries)
        .map(|s| {
            let client = client.clone();
            async move {
                match client.describe_import().import_arn(&s.arn).send().await {
                    Ok(d) => match d.import_table_description() {
                        Some(desc) => s.with_description(desc),
                        None => s,
                    },
                    Err(_) => s,
                }
            }
        })
        .buffered(5)
        .collect()
        .await;
    Ok((out, more))
}

/// One direction's auto scaling, from `AutoScalingSettingsDescription` (global
/// tables) or an Application Auto Scaling target and its policies.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DdbScaling {
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub disabled: bool,
    /// The target-tracking policy's utilisation target, in percent.
    pub target: Option<f64>,
    /// What else limits it, e.g. `scale-in suspended`.
    pub notes: Vec<String>,
}

impl DdbScaling {
    fn from_sdk(s: &aws_sdk_dynamodb::types::AutoScalingSettingsDescription) -> Self {
        Self {
            min: s.minimum_units(),
            max: s.maximum_units(),
            disabled: s.auto_scaling_disabled().unwrap_or(false),
            target: s
                .scaling_policies()
                .iter()
                .find_map(|p| p.target_tracking_scaling_policy_configuration())
                .map(|t| t.target_value()),
            notes: Vec::new(),
        }
    }

    /// A registered scalable target. `policies` is `None` when they couldn't
    /// be read, which must not look like a target with no policy.
    fn from_target(
        t: &aws_sdk_applicationautoscaling::types::ScalableTarget,
        policies: Option<&[aws_sdk_applicationautoscaling::types::ScalingPolicy]>,
    ) -> Self {
        use aws_sdk_applicationautoscaling::types::MetricType;
        let mut target = None;
        let mut notes = Vec::new();
        match policies {
            None => notes.push("policy unknown".to_string()),
            Some(all) => {
                let mine: Vec<_> = all
                    .iter()
                    .filter(|p| p.resource_id() == t.resource_id() && p.scalable_dimension() == t.scalable_dimension())
                    .collect();
                if mine.is_empty() {
                    notes.push("no scaling policy".to_string());
                }
                for p in mine {
                    let Some(c) = p.target_tracking_scaling_policy_configuration() else {
                        notes.push(format!("{} policy {}", p.policy_type().as_str(), p.policy_name()));
                        continue;
                    };
                    // Only these two metrics make the target a percentage.
                    let utilisation = c.predefined_metric_specification().is_some_and(|m| {
                        matches!(
                            m.predefined_metric_type(),
                            MetricType::DynamoDbReadCapacityUtilization | MetricType::DynamoDbWriteCapacityUtilization
                        )
                    });
                    if utilisation && target.is_none() {
                        target = Some(c.target_value());
                    } else {
                        notes.push(format!("policy {} targets {}", p.policy_name(), c.target_value()));
                    }
                    if c.disable_scale_in() == Some(true) {
                        notes.push("scale-in off".to_string());
                    }
                }
            }
        }
        if let Some(s) = t.suspended_state() {
            match (s.dynamic_scaling_in_suspended() == Some(true), s.dynamic_scaling_out_suspended() == Some(true)) {
                (true, true) => notes.push("scaling suspended".to_string()),
                (true, false) => notes.push("scale-in suspended".to_string()),
                (false, true) => notes.push("scale-out suspended".to_string()),
                (false, false) => {}
            }
            if s.scheduled_scaling_suspended() == Some(true) {
                notes.push("scheduled scaling suspended".to_string());
            }
        }
        Self {
            min: Some(t.min_capacity().into()),
            max: Some(t.max_capacity().into()),
            disabled: false,
            target,
            notes,
        }
    }
}

/// Auto scaling for one replica of a global table, and its indexes.
#[derive(Debug, Clone, PartialEq)]
pub struct DdbReplicaScaling {
    pub region: String,
    pub status: String,
    pub read: Option<DdbScaling>,
    pub write: Option<DdbScaling>,
    /// (index, read, write).
    pub indexes: Vec<(String, Option<DdbScaling>, Option<DdbScaling>)>,
}

/// `DescribeTableReplicaAutoScaling`. Only called for a provisioned global
/// table: the API is documented for global tables (version 2019.11.21) only.
pub async fn fetch_ddb_autoscaling(client: DdbClient, table: String) -> std::result::Result<Vec<DdbReplicaScaling>, String> {
    let out = client
        .describe_table_replica_auto_scaling()
        .table_name(&table)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    Ok(out
        .table_auto_scaling_description()
        .map(|t| t.replicas())
        .unwrap_or_default()
        .iter()
        .map(|r| DdbReplicaScaling {
            region: r.region_name().unwrap_or_default().to_string(),
            status: r.replica_status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            read: r.replica_provisioned_read_capacity_auto_scaling_settings().map(DdbScaling::from_sdk),
            write: r.replica_provisioned_write_capacity_auto_scaling_settings().map(DdbScaling::from_sdk),
            indexes: r
                .global_secondary_indexes()
                .iter()
                .map(|g| {
                    (
                        g.index_name().unwrap_or_default().to_string(),
                        g.provisioned_read_capacity_auto_scaling_settings().map(DdbScaling::from_sdk),
                        g.provisioned_write_capacity_auto_scaling_settings().map(DdbScaling::from_sdk),
                    )
                })
                .collect(),
        })
        .collect())
}

/// A single-Region table's auto scaling, and its global indexes'.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DdbTableScaling {
    pub read: Option<DdbScaling>,
    pub write: Option<DdbScaling>,
    /// (index, read, write).
    pub indexes: Vec<(String, Option<DdbScaling>, Option<DdbScaling>)>,
    /// Why a policy couldn't be read; the ranges are still good.
    pub policy_error: Option<String>,
}

/// `DescribeScalableTargets` takes at most this many `ResourceIds`.
const SCALABLE_TARGET_IDS: usize = 50;

/// Application Auto Scaling for a table and its global indexes. Policies are
/// read only for what has a target: that call takes one resource, and without
/// one it lists every DynamoDB policy in the Region.
pub async fn fetch_ddb_app_autoscaling(
    client: aws_sdk_applicationautoscaling::Client,
    table: String,
    indexes: Vec<String>,
) -> std::result::Result<DdbTableScaling, String> {
    use aws_sdk_applicationautoscaling::types::{ScalableDimension, ServiceNamespace};
    use futures::stream::{self, StreamExt};

    let table_id = format!("table/{table}");
    let index_id = |i: &str| format!("table/{table}/index/{i}");
    let mut ids = vec![table_id.clone()];
    ids.extend(indexes.iter().map(|i| index_id(i)));

    let mut targets = Vec::new();
    for chunk in ids.chunks(SCALABLE_TARGET_IDS) {
        let mut token: Option<String> = None;
        loop {
            let resp = client
                .describe_scalable_targets()
                .service_namespace(ServiceNamespace::Dynamodb)
                .set_resource_ids(Some(chunk.to_vec()))
                .set_next_token(token.clone())
                .send()
                .await
                .map_err(|e| crate::error::sdk_error_message(&e))?;
            token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
            targets.extend(resp.scalable_targets.unwrap_or_default());
            if token.is_none() {
                break;
            }
        }
    }

    let scaled: Vec<String> = ids.into_iter().filter(|id| targets.iter().any(|t| t.resource_id() == id)).collect();
    let policies: HashMap<String, std::result::Result<Vec<_>, String>> = stream::iter(scaled)
        .map(|id| {
            let client = client.clone();
            async move {
                let mut out = Vec::new();
                let mut token: Option<String> = None;
                loop {
                    let resp = match client
                        .describe_scaling_policies()
                        .service_namespace(ServiceNamespace::Dynamodb)
                        .resource_id(&id)
                        .set_next_token(token.clone())
                        .send()
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return (id, Err(crate::error::sdk_error_message(&e))),
                    };
                    token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                    out.extend(resp.scaling_policies.unwrap_or_default());
                    if token.is_none() {
                        return (id, Ok(out));
                    }
                }
            }
        })
        .buffered(4)
        .collect()
        .await;

    let find = |id: &str, dimension: ScalableDimension| {
        targets
            .iter()
            .find(|t| t.resource_id() == id && *t.scalable_dimension() == dimension)
            .map(|t| DdbScaling::from_target(t, policies.get(id).and_then(|p| p.as_deref().ok())))
    };
    Ok(DdbTableScaling {
        read: find(&table_id, ScalableDimension::DynamoDbTableReadCapacityUnits),
        write: find(&table_id, ScalableDimension::DynamoDbTableWriteCapacityUnits),
        indexes: indexes
            .iter()
            .map(|i| {
                let id = index_id(i);
                (
                    i.clone(),
                    find(&id, ScalableDimension::DynamoDbIndexReadCapacityUnits),
                    find(&id, ScalableDimension::DynamoDbIndexWriteCapacityUnits),
                )
            })
            .collect(),
        policy_error: policies.values().find_map(|p| p.as_ref().err().cloned()),
    })
}

// ── Lazy TTL + tags ───────────────────────────────────────────────────────────

pub async fn fetch_ddb_ttl(client: DdbClient, table: String) -> Result<(bool, Option<String>)> {
    let resp = client
        .describe_time_to_live()
        .table_name(&table)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let d = resp.time_to_live_description();
    let status = d
        .and_then(|d| d.time_to_live_status())
        .map(|s| s.as_str().to_string())
        .unwrap_or_default();
    let enabled = status == "ENABLED" || status == "ENABLING";
    let attribute = d.and_then(|d| d.attribute_name()).map(|s| s.to_string());
    Ok((enabled, attribute))
}

/// A table's point-in-time-recovery state (`DescribeContinuousBackups`).
#[derive(Debug, Clone, PartialEq)]
pub struct DdbPitr {
    pub enabled: bool,
    /// `ENABLED` / `DISABLED` / `ENABLING` (blank when the API omits it).
    pub status: String,
    pub retention_days: Option<i32>,
    pub earliest: Option<String>,
    pub latest: Option<String>,
}

pub async fn fetch_ddb_pitr(client: DdbClient, table: String) -> Result<DdbPitr> {
    let resp = client
        .describe_continuous_backups()
        .table_name(&table)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let p = resp
        .continuous_backups_description()
        .and_then(|c| c.point_in_time_recovery_description());
    let status = p
        .and_then(|p| p.point_in_time_recovery_status())
        .map(|s| s.as_str().to_string())
        .unwrap_or_default();
    Ok(DdbPitr {
        enabled: status == "ENABLED" || status == "ENABLING",
        status,
        retention_days: p.and_then(|p| p.recovery_period_in_days()),
        earliest: p
            .and_then(|p| p.earliest_restorable_date_time())
            .map(|d| fmt_epoch_secs(d.secs())),
        latest: p
            .and_then(|p| p.latest_restorable_date_time())
            .map(|d| fmt_epoch_secs(d.secs())),
    })
}

/// One on-demand or AWS Backup backup of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct DdbBackup {
    pub name: String,
    /// `USER` / `SYSTEM` / `AWS_BACKUP`.
    pub kind: String,
    /// `CREATING` / `AVAILABLE` / `DELETED`.
    pub status: String,
    pub size_bytes: Option<i64>,
    pub created: Option<String>,
    pub expires: Option<String>,
    pub created_secs: i64,
}

impl DdbBackup {
    pub fn from_sdk(b: &aws_sdk_dynamodb::types::BackupSummary) -> Self {
        Self {
            name: b.backup_name().unwrap_or_default().to_string(),
            kind: b.backup_type().map(|t| t.as_str().to_string()).unwrap_or_default(),
            status: b.backup_status().map(|t| t.as_str().to_string()).unwrap_or_default(),
            size_bytes: b.backup_size_bytes(),
            created: b.backup_creation_date_time().map(|d| fmt_epoch_secs(d.secs())),
            expires: b.backup_expiry_date_time().map(|d| fmt_epoch_secs(d.secs())),
            created_secs: b.backup_creation_date_time().map(|d| d.secs()).unwrap_or(0),
        }
    }
}

/// Backups listed per table.
pub const DDB_BACKUP_CAP: usize = 50;

/// A table's backups, newest first, capped at [`DDB_BACKUP_CAP`].
pub async fn fetch_ddb_backups(client: DdbClient, table: String) -> Result<Vec<DdbBackup>> {
    let mut out = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let mut req = client.list_backups().table_name(&table);
        if let Some(t) = &next {
            req = req.exclusive_start_backup_arn(t);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        out.extend(resp.backup_summaries().iter().map(DdbBackup::from_sdk));
        next = crate::aws::pagination::next_page_token(resp.last_evaluated_backup_arn(), &next);
        if next.is_none() {
            break;
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.created_secs));
    out.truncate(DDB_BACKUP_CAP);
    Ok(out)
}

pub async fn fetch_ddb_tags(client: DdbClient, arn: String) -> Result<HashMap<String, String>> {
    let mut tags = HashMap::new();
    let mut next: Option<String> = None;
    loop {
        let mut req = client.list_tags_of_resource().resource_arn(&arn);
        if let Some(t) = &next {
            req = req.next_token(t);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for t in resp.tags() {
            tags.insert(t.key().to_string(), t.value().to_string());
        }
        next = crate::aws::pagination::next_page_token(resp.next_token(), &next);
        if next.is_none() {
            break;
        }
    }
    Ok(tags)
}

#[cfg(test)]
impl DdbTable {
    /// A table keyed `pk` (S) / `sk` (S) with no indexes, for tests.
    pub fn test_table(name: &str) -> Self {
        DdbTable {
            name: name.into(),
            arn: format!("arn:aws:dynamodb:us-east-1:123456789012:table/{}", name),
            status: "ACTIVE".into(),
            item_count: 0,
            size_bytes: 0,
            billing_mode: "PAY_PER_REQUEST".into(),
            read_capacity: None,
            write_capacity: None,
            partition_key: "pk".into(),
            partition_key_type: "S".into(),
            sort_key: Some("sk".into()),
            sort_key_type: Some("S".into()),
            gsis: Vec::new(),
            lsis: Vec::new(),
            stream_enabled: false,
            stream_view_type: None,
            created: None,
            replicas: Vec::new(),
            consistency: None,
            witnesses: Vec::new(),
            tags: HashMap::new(),
        }
    }
}

// ── AttributeValue → JSON (item browser) ──────────────────────────────────────

/// An item as the browser holds it.
pub type DdbItem = HashMap<String, AttributeValue>;

/// A DynamoDB number as JSON: a real number when it survives the round trip
/// (`42`, `1.5`), else the original string, so `12345678901234567890.123`
/// keeps every digit instead of being rounded through an `f64`.
fn number_json(n: &str) -> serde_json::Value {
    use serde_json::Value;
    if let Ok(i) = n.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(u) = n.parse::<u64>() {
        return Value::from(u);
    }
    match n.parse::<f64>().ok().and_then(serde_json::Number::from_f64) {
        Some(num) if num.to_string() == n => Value::Number(num),
        _ => Value::String(n.to_string()),
    }
}

/// Map entries in a stable order (DynamoDB returns them unordered).
fn sorted_entries(m: &HashMap<String, AttributeValue>) -> Vec<(&String, &AttributeValue)> {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    v
}

/// Convert a DynamoDB `AttributeValue` into a `serde_json::Value` for display.
/// Numbers become JSON numbers where that loses nothing (see `number_json`);
/// binary is shown as a `<binary N bytes>` placeholder.
pub fn av_to_json(av: &AttributeValue) -> serde_json::Value {
    use serde_json::Value;
    match av {
        AttributeValue::S(s) => Value::String(s.clone()),
        AttributeValue::N(n) => number_json(n),
        AttributeValue::Bool(b) => Value::Bool(*b),
        AttributeValue::Null(_) => Value::Null,
        AttributeValue::M(m) => Value::Object(
            sorted_entries(m)
                .into_iter()
                .map(|(k, v)| (k.clone(), av_to_json(v)))
                .collect(),
        ),
        AttributeValue::L(l) => Value::Array(l.iter().map(av_to_json).collect()),
        AttributeValue::Ss(ss) => Value::Array(ss.iter().map(|s| Value::String(s.clone())).collect()),
        AttributeValue::Ns(ns) => Value::Array(ns.iter().map(|n| number_json(n)).collect()),
        AttributeValue::B(b) => Value::String(format!("<binary {} bytes>", b.as_ref().len())),
        AttributeValue::Bs(bs) => Value::Array(
            bs.iter()
                .map(|b| Value::String(format!("<binary {} bytes>", b.as_ref().len())))
                .collect(),
        ),
        _ => Value::String("<unknown>".to_string()),
    }
}

/// The item in DynamoDB's own typed JSON (`{"S": "x"}`, `{"N": "1"}`), as
/// `aws dynamodb get-item` prints it — what you paste into a `--key` or
/// `--item`. Binary is base64, as on the wire.
pub fn av_to_ddb_json(av: &AttributeValue) -> serde_json::Value {
    use serde_json::{json, Value};
    let b64 = |b: &aws_sdk_dynamodb::primitives::Blob| aws_smithy_types::base64::encode(b.as_ref());
    match av {
        AttributeValue::S(s) => json!({ "S": s }),
        AttributeValue::N(n) => json!({ "N": n }),
        AttributeValue::Bool(b) => json!({ "BOOL": b }),
        AttributeValue::Null(_) => json!({ "NULL": true }),
        AttributeValue::M(m) => json!({ "M": item_ddb_json(m) }),
        AttributeValue::L(l) => json!({ "L": l.iter().map(av_to_ddb_json).collect::<Vec<_>>() }),
        AttributeValue::Ss(ss) => json!({ "SS": ss }),
        AttributeValue::Ns(ns) => json!({ "NS": ns }),
        AttributeValue::B(b) => json!({ "B": b64(b) }),
        AttributeValue::Bs(bs) => json!({ "BS": bs.iter().map(b64).collect::<Vec<_>>() }),
        _ => Value::Null,
    }
}

/// The inverse of `av_to_ddb_json`: DynamoDB's typed JSON back to an
/// `AttributeValue` (what a request's `ExpressionAttributeValues` and
/// `ExclusiveStartKey` carry). `None` for anything that isn't one.
pub fn av_from_ddb_json(v: &serde_json::Value) -> Option<AttributeValue> {
    use aws_sdk_dynamodb::primitives::Blob;
    let (ty, inner) = v.as_object()?.iter().next()?;
    let strs = |x: &serde_json::Value| -> Option<Vec<String>> {
        x.as_array()?.iter().map(|s| s.as_str().map(str::to_string)).collect()
    };
    let blob = |x: &serde_json::Value| -> Option<Blob> {
        aws_smithy_types::base64::decode(x.as_str()?).ok().map(Blob::new)
    };
    Some(match ty.as_str() {
        "S" => AttributeValue::S(inner.as_str()?.to_string()),
        "N" => AttributeValue::N(inner.as_str()?.to_string()),
        "BOOL" => AttributeValue::Bool(inner.as_bool()?),
        "NULL" => AttributeValue::Null(true),
        "M" => AttributeValue::M(item_from_ddb_json(inner)?),
        "L" => AttributeValue::L(inner.as_array()?.iter().map(av_from_ddb_json).collect::<Option<_>>()?),
        "SS" => AttributeValue::Ss(strs(inner)?),
        "NS" => AttributeValue::Ns(strs(inner)?),
        "B" => AttributeValue::B(blob(inner)?),
        "BS" => AttributeValue::Bs(inner.as_array()?.iter().map(blob).collect::<Option<_>>()?),
        _ => return None,
    })
}

/// `av_from_ddb_json` over a whole item.
pub fn item_from_ddb_json(v: &serde_json::Value) -> Option<DdbItem> {
    v.as_object()?.iter().map(|(k, v)| Some((k.clone(), av_from_ddb_json(v)?))).collect()
}

/// `av_to_ddb_json` over a whole item, keys in stable order.
pub fn item_ddb_json(m: &HashMap<String, AttributeValue>) -> serde_json::Value {
    serde_json::Value::Object(
        sorted_entries(m)
            .into_iter()
            .map(|(k, v)| (k.clone(), av_to_ddb_json(v)))
            .collect(),
    )
}

/// The DynamoDB type descriptor (`S`, `N`, `M`, …) the item view labels a row with.
pub fn av_type(av: &AttributeValue) -> &'static str {
    match av {
        AttributeValue::S(_) => "S",
        AttributeValue::N(_) => "N",
        AttributeValue::Bool(_) => "BOOL",
        AttributeValue::Null(_) => "NULL",
        AttributeValue::M(_) => "M",
        AttributeValue::L(_) => "L",
        AttributeValue::Ss(_) => "SS",
        AttributeValue::Ns(_) => "NS",
        AttributeValue::B(_) => "B",
        AttributeValue::Bs(_) => "BS",
        _ => "?",
    }
}

/// Past this many characters a nested preview stops descending; the cell
/// truncates to its column anyway, this just bounds the work per cell.
const PREVIEW_BUDGET: usize = 120;

/// Compact single-cell rendering of an attribute for the results table.
/// Nested values preview their contents (`{city: Perth, zip: 6000}`,
/// `[a, b, c]`) rather than just a count.
pub fn av_cell(av: &AttributeValue) -> String {
    let mut out = String::new();
    preview(av, &mut out);
    out
}

fn preview(av: &AttributeValue, out: &mut String) {
    fn seq<'a, T: 'a>(
        out: &mut String,
        open: char,
        close: char,
        items: impl ExactSizeIterator<Item = T>,
        mut each: impl FnMut(T, &mut String),
    ) {
        out.push(open);
        for (i, it) in items.enumerate() {
            if out.len() >= PREVIEW_BUDGET {
                out.push('…');
                break;
            }
            if i > 0 {
                out.push_str(", ");
            }
            each(it, out);
        }
        out.push(close);
    }
    match av {
        AttributeValue::S(s) => out.push_str(s),
        AttributeValue::N(n) => out.push_str(n),
        AttributeValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        AttributeValue::Null(_) => out.push_str("null"),
        AttributeValue::M(m) => {
            let entries = sorted_entries(m);
            seq(out, '{', '}', entries.into_iter(), |(k, v), out| {
                out.push_str(k);
                out.push_str(": ");
                preview(v, out);
            })
        }
        AttributeValue::L(l) => seq(out, '[', ']', l.iter(), preview),
        AttributeValue::Ss(s) => seq(out, '[', ']', s.iter(), |s, out| out.push_str(s)),
        AttributeValue::Ns(n) => seq(out, '[', ']', n.iter(), |n, out| out.push_str(n)),
        AttributeValue::B(b) => out.push_str(&format!("<{} bytes>", b.as_ref().len())),
        AttributeValue::Bs(bs) => out.push_str(&format!("<{} binaries>", bs.len())),
        _ => {}
    }
}

/// Order two attribute values for the browser's column sort: numbers
/// numerically, everything else by its cell text. A missing value sorts
/// last either way (the caller handles direction).
pub fn av_cmp(a: &AttributeValue, b: &AttributeValue) -> std::cmp::Ordering {
    if let (AttributeValue::N(x), AttributeValue::N(y)) = (a, b) {
        if let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>()) {
            return x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
        }
    }
    av_cell(a).cmp(&av_cell(b))
}

// ── Query / Scan execution ────────────────────────────────────────────────────

/// One page of an item read, plus the cursor to fetch the next page.
pub struct DdbPage {
    pub items: Vec<DdbItem>,
    pub last_key: Option<DdbItem>,
    pub scanned: i32,
    /// Read capacity the page consumed (`ReturnConsumedCapacity=TOTAL`).
    pub consumed: f64,
}

/// Read one page of a compiled plan. `limit` caps the items *evaluated*
/// (DynamoDB applies the filter after), which is what bounds the cost.
pub async fn read_page(
    client: &DdbClient,
    table: &str,
    plan: &query::Plan,
    start_key: Option<DdbItem>,
    limit: i32,
) -> Result<DdbPage> {
    use aws_sdk_dynamodb::types::ReturnConsumedCapacity;
    let names = (!plan.names.is_empty()).then(|| plan.names.clone());
    let values = (!plan.values.is_empty()).then(|| plan.values.clone());
    let err = |e: String| crate::error::Error::AwsSdk(friendly_query_error(&e));
    if plan.query {
        let resp = client
            .query()
            .table_name(table)
            .set_index_name(plan.index_name.clone())
            .set_key_condition_expression(plan.key_condition.clone())
            .set_filter_expression(plan.filter.clone())
            .set_expression_attribute_names(names)
            .set_expression_attribute_values(values)
            .set_exclusive_start_key(start_key)
            .limit(limit)
            .return_consumed_capacity(ReturnConsumedCapacity::Total)
            .send()
            .await
            .map_err(|e| err(crate::error::sdk_error_message(&e)))?;
        Ok(DdbPage {
            items: resp.items().to_vec(),
            last_key: resp.last_evaluated_key().cloned(),
            scanned: resp.scanned_count(),
            consumed: resp.consumed_capacity().and_then(|c| c.capacity_units()).unwrap_or(0.0),
        })
    } else {
        let resp = client
            .scan()
            .table_name(table)
            .set_index_name(plan.index_name.clone())
            .set_filter_expression(plan.filter.clone())
            .set_expression_attribute_names(names)
            .set_expression_attribute_values(values)
            .set_exclusive_start_key(start_key)
            .limit(limit)
            .return_consumed_capacity(ReturnConsumedCapacity::Total)
            .send()
            .await
            .map_err(|e| err(crate::error::sdk_error_message(&e)))?;
        Ok(DdbPage {
            items: resp.items().to_vec(),
            last_key: resp.last_evaluated_key().cloned(),
            scanned: resp.scanned_count(),
            consumed: resp.consumed_capacity().and_then(|c| c.capacity_units()).unwrap_or(0.0),
        })
    }
}

/// Matches one `n` press aims for before it stops reading.
pub const READ_TARGET: usize = 50;
/// Items one `n` press may evaluate, matched or not. A filter that matches
/// rarely would otherwise read the whole table on one key; this is what the
/// plan line's RCU estimate is based on.
pub const READ_BUDGET: usize = 5_000;
/// Per-page `Limit` while filtering (DynamoDB also stops a page at 1 MB).
const FILTER_PAGE: usize = 1_000;

/// The `Limit` for the next page of a read: just enough items when nothing
/// filters them, else a big page bounded by what's left of the budget.
pub fn next_page_limit(filtered: bool, matched: usize, scanned: usize) -> i32 {
    if filtered {
        FILTER_PAGE.min(READ_BUDGET.saturating_sub(scanned)).max(1) as i32
    } else {
        READ_TARGET.saturating_sub(matched).max(1) as i32
    }
}

/// Whether a read should stop after a page.
pub fn read_done(more: bool, matched: usize, scanned: usize) -> bool {
    !more || matched >= READ_TARGET || scanned >= READ_BUDGET
}

/// Eventually-consistent read units to evaluate `items` items of the table's
/// average size: 0.5 RCU per 4 KB. A Scan rounds per page, not per item, so
/// this is close for a Scan and an upper bound for small Query pages.
pub fn estimate_rcu(items: usize, table_items: i64, table_bytes: i64) -> Option<f64> {
    if table_items <= 0 || table_bytes <= 0 {
        return None;
    }
    let avg = table_bytes as f64 / table_items as f64;
    let n = (items as f64).min(table_items as f64);
    Some(((n * avg) / 4096.0).ceil().max(1.0) * 0.5)
}

// ── CLI commands (`C` in the item browser) ────────────────────────────────────

/// JSON object with sorted keys, so a copied command is the same every time.
fn sorted_json<V: serde::Serialize>(m: impl IntoIterator<Item = (String, V)>) -> String {
    let m: std::collections::BTreeMap<String, V> = m.into_iter().collect();
    serde_json::to_string(&m).unwrap_or_default()
}

/// The AWS CLI read that matches `plan` as the browser runs it.
///
/// The CLI paginates on its own, so a bare `scan` would read the whole
/// table; `--max-items` stops it at the browser's 50 and `--page-size` is the
/// `Limit` per call (50 unfiltered, so it reads no more than it shows). The
/// browser's 5,000-item read budget has no CLI flag, which the note says.
pub fn plan_cli_action(table: &str, plan: &query::Plan) -> crate::aws::cli_actions::CliAction {
    use crate::aws::cli_actions::{CliAction, CliTier};
    use crate::aws::resource::shell_quote;
    let op = if plan.query { "query" } else { "scan" };
    let mut c = format!("aws dynamodb {} --table-name {}", op, shell_quote(table));
    if let Some(i) = &plan.index_name {
        c.push_str(&format!(" --index-name {}", shell_quote(i)));
    }
    if let Some(k) = &plan.key_condition {
        c.push_str(&format!(" --key-condition-expression {}", shell_quote(k)));
    }
    if let Some(f) = &plan.filter {
        c.push_str(&format!(" --filter-expression {}", shell_quote(f)));
    }
    if !plan.names.is_empty() {
        let names = sorted_json(plan.names.iter().map(|(k, v)| (k.clone(), v.clone())));
        c.push_str(&format!(" --expression-attribute-names {}", shell_quote(&names)));
    }
    if !plan.values.is_empty() {
        let values = sorted_json(plan.values.iter().map(|(k, v)| (k.clone(), av_to_ddb_json(v))));
        c.push_str(&format!(" --expression-attribute-values {}", shell_quote(&values)));
    }
    let page = if plan.filter.is_some() { FILTER_PAGE } else { READ_TARGET };
    c.push_str(&format!(" --max-items {} --page-size {}", READ_TARGET, page));
    let mut action = CliAction::new(CliTier::Inspect, op, c);
    if plan.filter.is_some() {
        action.note = Some(format!(
            "pages until {} matches with no cap on items read — neboto stops at {}",
            READ_TARGET, READ_BUDGET
        ));
    } else if !plan.query {
        action.note = Some(format!("first {} items, as the browser reads them", READ_TARGET));
    }
    action
}

/// `get-item` for one item by the base table's key — `None` when the item
/// lacks a key attribute (it can't, from the table; a defensive check for
/// odd index projections).
pub fn get_item_cli_action(
    table: &str,
    item: &DdbItem,
    base: &DdbIndex,
) -> Option<crate::aws::cli_actions::CliAction> {
    use crate::aws::cli_actions::{CliAction, CliTier};
    use crate::aws::resource::shell_quote;
    let mut key = vec![(base.pk_name.clone(), av_to_ddb_json(item.get(&base.pk_name)?))];
    if let Some(sk) = &base.sk_name {
        key.push((sk.clone(), av_to_ddb_json(item.get(sk)?)));
    }
    let c = format!(
        "aws dynamodb get-item --table-name {} --key {}",
        shell_quote(table),
        shell_quote(&sorted_json(key))
    );
    Some(CliAction::new(CliTier::Inspect, "get-item", c))
}

fn friendly_query_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("validationexception") && low.contains("key condition") {
        format!("{} — check the key condition's attribute types.", raw)
    } else if low.contains("accessdenied") || low.contains("not authorized") {
        "Access denied — need dynamodb:Query / dynamodb:Scan.".to_string()
    } else {
        raw.to_string()
    }
}

// ── Metrics (AWS/DynamoDB) ────────────────────────────────────────────────────

// ── Timestamp helpers ─────────────────────────────────────────────────────────

fn fmt_epoch_secs(secs: i64) -> String {
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, mi) = (rem / 3600, (rem % 3600) / 60);
    let (y, mo, d) = epoch_days_to_ymd(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, mo, d, h, mi)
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
    for &len in &dm {
        if days < len as i64 {
            break;
        }
        days -= len as i64;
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

    #[test]
    fn av_to_json_handles_scalars_and_nesting() {
        use serde_json::json;
        let mut m = HashMap::new();
        m.insert("s".to_string(), AttributeValue::S("hi".into()));
        m.insert("n".to_string(), AttributeValue::N("3".into()));
        m.insert("b".to_string(), AttributeValue::Bool(true));
        m.insert(
            "list".to_string(),
            AttributeValue::L(vec![AttributeValue::S("x".into())]),
        );
        let v = av_to_json(&AttributeValue::M(m));
        assert_eq!(v["n"], json!(3));
        assert_eq!(v["s"], json!("hi"));
        assert_eq!(v["b"], json!(true));
        assert_eq!(v["list"], json!(["x"]));
    }

    #[test]
    fn numbers_keep_their_precision() {
        use serde_json::json;
        assert_eq!(av_to_json(&AttributeValue::N("1.5".into())), json!(1.5));
        assert_eq!(av_to_json(&AttributeValue::N("-7".into())), json!(-7));
        // Too precise for an f64: stays the exact string.
        let big = "12345678901234567890.123";
        assert_eq!(av_to_json(&AttributeValue::N(big.into())), json!(big));
    }

    #[test]
    fn cells_preview_nested_values_in_stable_order() {
        let mut m = HashMap::new();
        m.insert("zip".to_string(), AttributeValue::S("6000".into()));
        m.insert("city".to_string(), AttributeValue::S("Perth".into()));
        assert_eq!(av_cell(&AttributeValue::M(m)), "{city: Perth, zip: 6000}");
        let l = AttributeValue::L(vec![AttributeValue::N("1".into()), AttributeValue::Bool(true)]);
        assert_eq!(av_cell(&l), "[1, true]");
        let long = AttributeValue::L((0..200).map(|i| AttributeValue::N(i.to_string())).collect());
        let cell = av_cell(&long);
        assert!(cell.len() < 200 && cell.ends_with("…]"), "{cell}");
    }

    #[test]
    fn ddb_json_is_typed_like_the_cli() {
        use serde_json::json;
        let mut item = HashMap::new();
        item.insert("pk".to_string(), AttributeValue::S("p".into()));
        item.insert("n".to_string(), AttributeValue::N("3".into()));
        item.insert("tags".to_string(), AttributeValue::Ss(vec!["a".into()]));
        item.insert("bin".to_string(), AttributeValue::B(aws_sdk_dynamodb::primitives::Blob::new(b"hi".to_vec())));
        assert_eq!(
            item_ddb_json(&item),
            json!({"bin": {"B": "aGk="}, "n": {"N": "3"}, "pk": {"S": "p"}, "tags": {"SS": ["a"]}})
        );
    }

    fn base_index() -> DdbIndex {
        DdbTable::test_table("t").queryable_indexes().remove(0)
    }

    #[test]
    fn a_scalable_target_reads_with_its_own_policy_and_limits() {
        use aws_sdk_applicationautoscaling::types::{
            CustomizedMetricSpecification, MetricType, PolicyType, PredefinedMetricSpecification, ScalableDimension,
            ScalableTarget, ScalingPolicy, ServiceNamespace, SuspendedState, TargetTrackingScalingPolicyConfiguration,
        };
        let read = ScalableDimension::DynamoDbTableReadCapacityUnits;
        let target = |suspended: SuspendedState| {
            ScalableTarget::builder()
                .service_namespace(ServiceNamespace::Dynamodb)
                .resource_id("table/t")
                .scalable_dimension(read.clone())
                .min_capacity(5)
                .max_capacity(100)
                .role_arn("r")
                .creation_time(aws_smithy_types::DateTime::from_secs(0))
                .suspended_state(suspended)
                .build()
                .unwrap()
        };
        let policy = |dimension: ScalableDimension, value: f64, custom: bool| {
            let c = TargetTrackingScalingPolicyConfiguration::builder().target_value(value).disable_scale_in(custom);
            let c = if custom {
                c.customized_metric_specification(CustomizedMetricSpecification::builder().build())
            } else {
                c.predefined_metric_specification(
                    PredefinedMetricSpecification::builder()
                        .predefined_metric_type(MetricType::DynamoDbReadCapacityUtilization)
                        .build()
                        .unwrap(),
                )
            };
            ScalingPolicy::builder()
                .policy_arn("a")
                .policy_name("p")
                .service_namespace(ServiceNamespace::Dynamodb)
                .resource_id("table/t")
                .scalable_dimension(dimension)
                .policy_type(PolicyType::TargetTrackingScaling)
                .target_tracking_scaling_policy_configuration(c.build().unwrap())
                .creation_time(aws_smithy_types::DateTime::from_secs(0))
                .build()
                .unwrap()
        };
        let none = SuspendedState::builder().build();
        // The write policy comes back in the same answer and must not be used.
        let write = policy(ScalableDimension::DynamoDbTableWriteCapacityUnits, 40.0, false);
        let s = DdbScaling::from_target(&target(none.clone()), Some(&[write.clone(), policy(read.clone(), 70.0, false)]));
        assert_eq!((s.min, s.max, s.target), (Some(5), Some(100), Some(70.0)));
        assert!(s.notes.is_empty(), "{s:?}");

        let s = DdbScaling::from_target(&target(none.clone()), Some(&[write]));
        assert_eq!((s.target, s.notes), (None, vec!["no scaling policy".to_string()]));
        let s = DdbScaling::from_target(&target(none.clone()), None);
        assert_eq!((s.target, s.notes), (None, vec!["policy unknown".to_string()]));
        // A custom metric's target isn't a percentage.
        let s = DdbScaling::from_target(&target(none), Some(&[policy(read.clone(), 300.0, true)]));
        assert_eq!((s.target, s.notes), (None, vec!["policy p targets 300".to_string(), "scale-in off".to_string()]));

        let out = SuspendedState::builder().dynamic_scaling_out_suspended(true).scheduled_scaling_suspended(true).build();
        let s = DdbScaling::from_target(&target(out), Some(&[policy(read.clone(), 70.0, false)]));
        assert_eq!(s.notes, ["scale-out suspended", "scheduled scaling suspended"]);
    }

    #[test]
    fn a_query_copies_as_a_paste_ready_cli_command() {
        let plan = query::plan(
            r#"pk = "USER#42" and sk begins_with ORDER# and total > 100"#,
            &[base_index()],
            None,
        )
        .unwrap();
        let a = plan_cli_action("orders", &plan);
        assert_eq!(
            a.command,
            "aws dynamodb query --table-name orders \
             --key-condition-expression '#n0 = :v0 AND begins_with(#n1, :v1)' \
             --filter-expression '#n2 > :v2' \
             --expression-attribute-names '{\"#n0\":\"pk\",\"#n1\":\"sk\",\"#n2\":\"total\"}' \
             --expression-attribute-values '{\":v0\":{\"S\":\"USER#42\"},\":v1\":{\"S\":\"ORDER#\"},\":v2\":{\"N\":\"100\"}}' \
             --max-items 50 --page-size 1000"
        );
        assert!(a.note.unwrap().contains("5000"));
    }

    #[test]
    fn an_unfiltered_scan_reads_no_more_than_it_shows() {
        let plan = query::plan("", &[base_index()], None).unwrap();
        let a = plan_cli_action("my table", &plan);
        assert_eq!(a.command, "aws dynamodb scan --table-name 'my table' --max-items 50 --page-size 50");
    }

    #[test]
    fn values_with_quotes_survive_shell_quoting() {
        let plan = query::plan(r#"note = "it's""#, &[base_index()], None).unwrap();
        let a = plan_cli_action("t", &plan);
        assert!(a.command.contains(r#"'{":v0":{"S":"it'\''s"}}'"#), "{}", a.command);
    }

    #[test]
    fn get_item_uses_the_base_table_key() {
        let mut item = HashMap::new();
        item.insert("pk".to_string(), AttributeValue::S("p".into()));
        item.insert("sk".to_string(), AttributeValue::S("s".into()));
        item.insert("other".to_string(), AttributeValue::N("1".into()));
        let a = get_item_cli_action("t", &item, &base_index()).unwrap();
        assert_eq!(a.command, r#"aws dynamodb get-item --table-name t --key '{"pk":{"S":"p"},"sk":{"S":"s"}}'"#);
        item.remove("sk");
        assert!(get_item_cli_action("t", &item, &base_index()).is_none());
    }

    #[test]
    fn reads_stop_at_the_target_or_the_budget() {
        assert_eq!(next_page_limit(false, 0, 0), 50);
        assert_eq!(next_page_limit(false, 30, 30), 20);
        assert_eq!(next_page_limit(true, 0, 4_500), 500);
        assert!(!read_done(true, 10, 1_000));
        assert!(read_done(true, 50, 1_000));
        assert!(read_done(true, 3, READ_BUDGET));
        assert!(read_done(false, 0, 0));
    }

    #[test]
    fn rcu_estimate_uses_the_average_item_size() {
        // 1 KB items: 5,000 of them is 5,000 KB / 4 KB = 1,221 units × 0.5.
        assert_eq!(estimate_rcu(5_000, 10_000, 10_240_000), Some(625.0));
        assert_eq!(estimate_rcu(5_000, 0, 0), None);
        // Never more than the table holds.
        assert_eq!(estimate_rcu(5_000, 10, 40_960), Some(5.0));
    }

    #[test]
    fn ddb_json_round_trips() {
        let mut inner = HashMap::new();
        inner.insert("city".to_string(), AttributeValue::S("Perth".into()));
        let mut item = HashMap::new();
        item.insert("m".to_string(), AttributeValue::M(inner));
        item.insert("l".to_string(), AttributeValue::L(vec![AttributeValue::N("1".into()), AttributeValue::Null(true)]));
        item.insert("ss".to_string(), AttributeValue::Ss(vec!["a".into()]));
        item.insert("b".to_string(), AttributeValue::B(aws_sdk_dynamodb::primitives::Blob::new(b"hi".to_vec())));
        item.insert("t".to_string(), AttributeValue::Bool(true));
        assert_eq!(item_from_ddb_json(&item_ddb_json(&item)), Some(item));
        assert_eq!(av_from_ddb_json(&serde_json::json!({"X": 1})), None);
    }

    #[test]
    fn sort_compares_numbers_numerically() {
        let n = |v: &str| AttributeValue::N(v.into());
        assert_eq!(av_cmp(&n("9"), &n("100")), std::cmp::Ordering::Less);
        let s = |v: &str| AttributeValue::S(v.into());
        assert_eq!(av_cmp(&s("9"), &s("100")), std::cmp::Ordering::Greater);
    }
}
