use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_firehose::Client as FirehoseClient;
use aws_sdk_kinesis::Client as KinesisClient;
use futures::stream::{self, StreamExt};
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// Kinesis service — two sub-tabs (Streams / Firehose). **Data Streams** are the
/// primary list: an N+1 streaming load (`ListStreams` then a bounded-concurrency
/// `DescribeStreamSummary` per stream — summary, not the full shard list, so it's
/// cheap even for high-shard streams) with a Details / Consumers / Tags split
/// pane. **Firehose delivery streams** stream as a second batch
/// (`ListDeliveryStreams` + `DescribeDeliveryStream` per stream — source,
/// destination, buffering, compression, error-output prefix) with an Overview /
/// Destination / Tags split pane. Both support `m` metrics (`AWS/Kinesis` /
/// `AWS/Firehose`) and error-tolerant loads (one tab failing never blanks the
/// other). Enhanced fan-out consumers and tags are the lazy sections.
pub struct KinesisService {
    client: KinesisClient,
    firehose: FirehoseClient,
}

impl KinesisService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.kinesis_client(),
            firehose: aws_clients.firehose_client(),
        }
    }
}

#[async_trait]
impl AwsService for KinesisService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Kinesis
    }

    fn name(&self) -> &str {
        "Kinesis"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Kinesis).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;

        // ── Kinesis Data Streams ──────────────────────────────────────────────
        // ListStreams (paginated) → stream names. Error-tolerant: a failure here
        // records the error but still lets Firehose load.
        let mut names: Vec<String> = Vec::new();
        let mut streams_error: Option<String> = None;
        let mut paginator = self.client.list_streams().into_paginator().send();
        while let Some(page) = paginator.next().await {
            match page {
                Ok(p) => names.extend(p.stream_names().iter().cloned()),
                Err(e) => {
                    let warning = format!("Kinesis streams: {}", crate::error::sdk_error_message(&e));
                    streams_error = Some(warning.clone());
                    let _ = event_tx.send(Event::ResourceLoadWarning { service: service_type, warning });
                    break;
                }
            }
        }

        if !names.is_empty() {
            // DescribeStreamSummary per stream, bounded concurrency.
            let streams: Vec<KinesisStream> = stream::iter(names)
                .map(|name| {
                    let client = self.client.clone();
                    async move {
                        client
                            .describe_stream_summary()
                            .stream_name(&name)
                            .send()
                            .await
                            .ok()
                            .and_then(|r| r.stream_description_summary().cloned())
                            .map(|s| KinesisStream::from_sdk(&s))
                    }
                })
                .buffer_unordered(8)
                .filter_map(|s| async move { s })
                .collect()
                .await;

            total += streams.len();
            let batch: Vec<Box<dyn Resource>> = streams
                .into_iter()
                .map(|s| Box::new(s) as Box<dyn Resource>)
                .collect();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: Some("Loading Firehose…".to_string()),
                },
            });
        }

        // ── Firehose delivery streams (second batch) ──────────────────────────
        // ListDeliveryStreams has no fluent paginator — hand-rolled loop via
        // `has_more_delivery_streams` + `exclusive_start_delivery_stream_name`.
        let mut fh_names: Vec<String> = Vec::new();
        let mut start: Option<String> = None;
        let mut fh_list_ok = true;
        loop {
            let mut req = self.firehose.list_delivery_streams().limit(100);
            if let Some(s) = &start {
                req = req.exclusive_start_delivery_stream_name(s);
            }
            match req.send().await {
                Ok(resp) => {
                    let page: Vec<String> = resp.delivery_stream_names().to_vec();
                    let more = resp.has_more_delivery_streams();
                    start = page.last().cloned();
                    fh_names.extend(page);
                    if !more || start.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    let warning = format!("Firehose delivery streams: {}", crate::error::sdk_error_message(&e));
                    // Neither list answered: a failed load, not an empty
                    // one — `@audit` would read the empty list as clean.
                    if let (Some(streams), 0, true) = (&streams_error, total, fh_names.is_empty()) {
                        let _ = event_tx.send(Event::ResourceLoadError {
                            service: service_type,
                            error: format!("{streams} · {warning}"),
                        });
                        return Ok(());
                    }
                    let _ = event_tx.send(Event::ResourceLoadWarning { service: service_type, warning });
                    fh_list_ok = false;
                    break;
                }
            }
        }

        if fh_list_ok && !fh_names.is_empty() {
            // DescribeDeliveryStream per stream, bounded concurrency. A stream
            // that can't be described is counted and warned about: dropped
            // silently, `@audit` would read clean without having looked.
            let described: Vec<std::result::Result<FirehoseStream, String>> = stream::iter(fh_names)
                .map(|name| {
                    let client = self.firehose.clone();
                    async move {
                        client
                            .describe_delivery_stream()
                            .delivery_stream_name(&name)
                            .send()
                            .await
                            .map_err(|e| crate::error::sdk_error_message(&e))?
                            .delivery_stream_description()
                            .map(FirehoseStream::from_sdk)
                            .ok_or_else(|| format!("{name}: empty description"))
                    }
                })
                .buffer_unordered(8)
                .collect()
                .await;
            let (ok, failed): (Vec<_>, Vec<_>) = described.into_iter().partition(|r| r.is_ok());
            let fh_streams: Vec<FirehoseStream> = ok.into_iter().flatten().collect();
            if let Some(Err(first)) = failed.first() {
                let _ = event_tx.send(Event::ResourceLoadWarning {
                    service: service_type,
                    warning: format!("Firehose: {} stream(s) not described: {first}", failed.len()),
                });
            }

            total += fh_streams.len();
            let batch: Vec<Box<dyn Resource>> = fh_streams
                .into_iter()
                .map(|s| Box::new(s) as Box<dyn Resource>)
                .collect();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: Some(total),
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

// ── Resource ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct KinesisStream {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub mode: String, // PROVISIONED / ON_DEMAND
    pub retention_hours: i32,
    pub encryption_type: Option<String>,
    pub kms_key_id: Option<String>,
    pub open_shard_count: i32,
    pub consumer_count: Option<i32>,
    pub enhanced_metrics: Vec<String>,
    pub created: Option<String>,
    pub tags: HashMap<String, String>,
}

impl KinesisStream {
    pub fn from_sdk(s: &aws_sdk_kinesis::types::StreamDescriptionSummary) -> Self {
        let enhanced_metrics: Vec<String> = s
            .enhanced_monitoring()
            .iter()
            .flat_map(|em| em.shard_level_metrics().iter())
            .map(|m| m.as_str().to_string())
            .filter(|m| m != "ALL")
            .collect();

        Self {
            name: s.stream_name().to_string(),
            arn: s.stream_arn().to_string(),
            status: s.stream_status().as_str().to_string(),
            mode: s
                .stream_mode_details()
                .map(|d| d.stream_mode().as_str().to_string())
                .unwrap_or_else(|| "PROVISIONED".to_string()),
            retention_hours: s.retention_period_hours(),
            encryption_type: s.encryption_type().map(|e| e.as_str().to_string()),
            kms_key_id: s.key_id().map(|s| s.to_string()),
            open_shard_count: s.open_shard_count(),
            consumer_count: s.consumer_count(),
            enhanced_metrics,
            created: Some(crate::aws::services::cloudwatch::fmt_epoch_secs(
                s.stream_creation_timestamp().secs(),
            )),
            tags: HashMap::new(),
        }
    }

    /// "168 h (7 d)" — retention with a friendly day count when it's a round day.
    pub fn retention_label(&self) -> String {
        let h = self.retention_hours;
        if h % 24 == 0 {
            format!("{} h ({} d)", h, h / 24)
        } else {
            format!("{} h", h)
        }
    }

    pub fn is_encrypted(&self) -> bool {
        matches!(self.encryption_type.as_deref(), Some("KMS"))
    }
}

crate::sections! {
    pub enum KinesisDetailSection,
    pub static KINESIS_SECTIONS = [
        Overview "Overview",
        Consumers "Consumers" => crate::app::App::trigger_kinesis_consumers_load,
        Tags "Tags" => crate::app::App::trigger_kinesis_tags_load,
    ]
}

impl Resource for KinesisStream {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&KINESIS_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws kinesis describe-stream-summary --stream-name {}",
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
        "Kinesis Stream"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "CREATING" => ResourceState::Creating,
            "UPDATING" => ResourceState::Pending,
            "DELETING" => ResourceState::Deleting,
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
        format!("{} {} {} {}", self.name, self.mode, self.status, self.arn)
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Capacity Mode".to_string(), self.mode.clone()),
            ("Open Shards".to_string(), self.open_shard_count.to_string()),
            ("Retention".to_string(), self.retention_label()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/kinesis/home?region={}#/streams/details/{}/monitoring",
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

// ── Consumers (lazy section) ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct KinesisConsumer {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub created: Option<String>,
}

/// `ListStreamConsumers` — registered enhanced fan-out consumers (keyed by ARN).
pub async fn fetch_kinesis_consumers(
    client: KinesisClient,
    stream_arn: String,
) -> Result<Vec<KinesisConsumer>> {
    let mut out = Vec::new();
    let mut paginator = client
        .list_stream_consumers()
        .stream_arn(&stream_arn)
        .into_paginator()
        .send();
    while let Some(page) = paginator.next().await {
        let page = page.map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for c in page.consumers() {
            out.push(KinesisConsumer {
                name: c.consumer_name().to_string(),
                arn: c.consumer_arn().to_string(),
                status: c.consumer_status().as_str().to_string(),
                created: Some(crate::aws::services::cloudwatch::fmt_epoch_secs(
                    c.consumer_creation_timestamp().secs(),
                )),
            });
        }
    }
    Ok(out)
}

/// `ListTagsForStream` — paginated via `has_more_tags`, capped at a few pages.
pub async fn fetch_kinesis_tags(
    client: KinesisClient,
    stream_name: String,
) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut start: Option<String> = None;
    for _ in 0..10 {
        let mut req = client.list_tags_for_stream().stream_name(&stream_name);
        if let Some(s) = &start {
            req = req.exclusive_start_tag_key(s);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for t in resp.tags() {
            out.push((
                t.key().to_string(),
                t.value().unwrap_or_default().to_string(),
            ));
        }
        if resp.has_more_tags() && !out.is_empty() {
            start = out.last().map(|(k, _)| k.clone());
        } else {
            break;
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

// ── Firehose delivery stream (Firehose sub-tab) ───────────────────────────────

/// One record-processing step (a "processor") on the delivery stream — most
/// commonly a Lambda data-transformation, but also metadata extraction (for
/// dynamic partitioning), decompression, delimiter appending, etc.
#[derive(Debug, Clone)]
pub struct FirehoseProcessor {
    pub kind: String,               // Lambda / MetadataExtraction / Decompression / …
    pub lambda_arn: Option<String>, // jumpable when kind == Lambda
    pub params: Vec<(String, String)>, // buffer hints, retries, query, …
}

/// The resolved destination of a Firehose delivery stream, flattened from the
/// SDK's per-destination-type union into rows the split pane can render. `arn`
/// is the jumpable primary target (S3 bucket / OpenSearch domain); `extra` holds
/// destination-specific rows (HTTP url, Redshift JDBC, index name, …).
#[derive(Debug, Clone, Default)]
pub struct FirehoseDestination {
    pub kind: String,
    pub arn: Option<String>,
    pub buffering: Option<(i32, i32)>, // (size MB, interval sec)
    pub compression: Option<String>,
    pub prefix: Option<String>,
    pub error_prefix: Option<String>,
    pub extra: Vec<(String, String)>,
    // Enrichment (Extended-S3 mostly, plus the S3-backed destinations):
    pub format_conversion: Option<String>, // "Parquet" / "ORC" / "Enabled"
    pub dynamic_partitioning: bool,
    pub s3_backup: Option<String>, // backup mode when != Disabled
    pub processors: Vec<FirehoseProcessor>,
    pub log_group: Option<String>, // CloudWatch error-logging group (enabled)
    pub log_stream: Option<String>,
    /// The VPC an OpenSearch / OpenSearch Serverless / Elasticsearch
    /// destination is reached through.
    pub vpc: Option<FirehoseVpc>,
    /// The S3 bucket behind a destination that isn't S3 itself, where failed
    /// (or all) records go. Its buffering is its own, not the destination's.
    pub backup: Option<FirehoseBackup>,
}

impl FirehoseDestination {
    /// Why logging, buffering and processors are unknown for this destination,
    /// or `None` when they were read. An unread setting must not render as off.
    pub fn unread_reason(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "" => Some("not read: AWS returned no destination"),
            UNKNOWN => Some("not read: neboto doesn't recognise this destination type"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FirehoseBackup {
    /// `FailedDataOnly` / `AllData` (`…Documents…` on the search types).
    pub mode: Option<String>,
    pub bucket_arn: Option<String>,
    pub buffering: Option<(i32, i32)>, // (size MB, interval sec)
    pub compression: Option<String>,
    pub prefix: Option<String>,
    pub error_prefix: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FirehoseVpc {
    pub vpc_id: String,
    pub subnets: Vec<String>,
    pub security_groups: Vec<String>,
    pub role_arn: String,
}

fn firehose_vpc(v: Option<&aws_sdk_firehose::types::VpcConfigurationDescription>) -> Option<FirehoseVpc> {
    v.map(|v| FirehoseVpc {
        vpc_id: v.vpc_id().to_string(),
        subnets: v.subnet_ids().to_vec(),
        security_groups: v.security_group_ids().to_vec(),
        role_arn: v.role_arn().to_string(),
    })
}

/// A database (CDC) source — Firehose reading change data from MySQL /
/// PostgreSQL through a VPC endpoint service.
#[derive(Debug, Clone, Default)]
pub struct FirehoseDbSource {
    pub engine: Option<String>,
    pub endpoint: Option<String>,
    pub port: Option<i32>,
    pub ssl_mode: Option<String>,
    /// (label, include, exclude) for Databases / Tables / Columns.
    pub filters: Vec<(&'static str, Vec<String>, Vec<String>)>,
    pub vpc_endpoint_service: Option<String>,
    pub watermark_table: Option<String>,
    /// (table, status, failure) per snapshot, as listed.
    pub snapshots: Vec<(String, String, Option<String>)>,
}

#[derive(Debug, Clone)]
pub struct FirehoseStream {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub stream_type: String, // DirectPut / KinesisStreamAsSource / MSKAsSource / …
    pub version_id: String,
    pub source: Option<String>, // resolved source label (Kinesis ARN / MSK cluster / Direct PUT)
    pub dest: FirehoseDestination,
    pub encryption: Option<String>, // key type or "AWS owned CMK"
    pub kms_key_arn: Option<String>,
    pub failure: Option<(String, String)>, // (type, details) when *_FAILED
    pub created: Option<String>,
    pub tags: HashMap<String, String>,
    pub database_source: Option<FirehoseDbSource>,
}

impl FirehoseStream {
    pub fn from_sdk(d: &aws_sdk_firehose::types::DeliveryStreamDescription) -> Self {
        let source = d.source().and_then(|s| {
            if let Some(k) = s.kinesis_stream_source_description() {
                k.kinesis_stream_arn().map(|a| a.to_string())
            } else if let Some(m) = s.msk_source_description() {
                match (m.msk_cluster_arn(), m.topic_name()) {
                    (Some(c), Some(t)) => Some(format!("{} (topic {})", c, t)),
                    (Some(c), None) => Some(c.to_string()),
                    _ => None,
                }
            } else if s.direct_put_source_description().is_some() {
                Some("Direct PUT".to_string())
            } else if let Some(db) = s.database_source_description() {
                let engine = db.r#type().map(|t| t.as_str()).unwrap_or("database");
                Some(match db.endpoint() {
                    Some(ep) => format!("{engine} {ep}"),
                    None => engine.to_string(),
                })
            } else {
                None
            }
        });
        let database_source = d
            .source()
            .and_then(|s| s.database_source_description())
            .map(|db| {
                let list = |inc: &[String], exc: &[String]| (inc.to_vec(), exc.to_vec());
                let mut filters = Vec::new();
                if let Some(l) = db.databases() {
                    let (i, e) = list(l.include(), l.exclude());
                    filters.push(("Databases", i, e));
                }
                if let Some(l) = db.tables() {
                    let (i, e) = list(l.include(), l.exclude());
                    filters.push(("Tables", i, e));
                }
                if let Some(l) = db.columns() {
                    let (i, e) = list(l.include(), l.exclude());
                    filters.push(("Columns", i, e));
                }
                FirehoseDbSource {
                    engine: db.r#type().map(|t| t.as_str().to_string()),
                    endpoint: db.endpoint().map(|e| e.to_string()),
                    port: db.port(),
                    ssl_mode: db.ssl_mode().map(|m| m.as_str().to_string()),
                    filters,
                    vpc_endpoint_service: db
                        .database_source_vpc_configuration()
                        .map(|v| v.vpc_endpoint_service_name().to_string()),
                    watermark_table: db.snapshot_watermark_table().map(|t| t.to_string()),
                    snapshots: db
                        .snapshot_info()
                        .iter()
                        .map(|s| {
                            (
                                s.table().to_string(),
                                s.status().as_str().to_string(),
                                s.failure_description().map(|f| f.details().to_string()),
                            )
                        })
                        .collect(),
                }
            });

        // Firehose has exactly one active destination; take the first.
        let dest = d
            .destinations()
            .first()
            .map(parse_destination)
            .unwrap_or_default();

        let (encryption, kms_key_arn) = match d.delivery_stream_encryption_configuration() {
            Some(enc) => {
                let key_type = enc.key_type().map(|k| k.as_str().to_string());
                (key_type, enc.key_arn().map(|a| a.to_string()))
            }
            None => (None, None),
        };

        let failure = d
            .failure_description()
            .map(|f| (f.r#type().as_str().to_string(), f.details().to_string()));

        Self {
            name: d.delivery_stream_name().to_string(),
            arn: d.delivery_stream_arn().to_string(),
            status: d.delivery_stream_status().as_str().to_string(),
            stream_type: d.delivery_stream_type().as_str().to_string(),
            version_id: d.version_id().to_string(),
            source,
            dest,
            encryption,
            kms_key_arn,
            failure,
            created: d.create_timestamp().map(|t| {
                crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs())
            }),
            tags: HashMap::new(),
            database_source,
        }
    }

    pub fn buffering_label(&self) -> Option<String> {
        self.dest.buffering.map(firehose_buffering_label)
    }

    /// The CloudWatch error-logging group, when error logging is enabled — the
    /// tail target for `t` (delivery/transform failures land here).
    pub fn error_log_group(&self) -> Option<&str> {
        self.dest.log_group.as_deref()
    }
}

pub fn firehose_buffering_label((size_mb, interval_s): (i32, i32)) -> String {
    format!("{size_mb} MB / {interval_s} s")
}

/// Buffering / compression / prefix / error-prefix pulled from an S3
/// destination — shared by the direct-S3 destinations, Redshift's intermediate
/// bucket (its real buffering: it has no hints of its own) and the S3 backup
/// of every other type (`firehose_backup`).
struct S3Common {
    buffering: Option<(i32, i32)>,
    compression: Option<String>,
    prefix: Option<String>,
    error_prefix: Option<String>,
}

fn s3_common(s3: &aws_sdk_firehose::types::S3DestinationDescription) -> S3Common {
    let buffering = s3.buffering_hints().and_then(|b| {
        match (b.size_in_mbs(), b.interval_in_seconds()) {
            (Some(sz), Some(iv)) => Some((sz, iv)),
            _ => None,
        }
    });
    S3Common {
        buffering,
        compression: Some(s3.compression_format().as_str().to_string()),
        prefix: s3.prefix().map(|p| p.to_string()),
        error_prefix: s3.error_output_prefix().map(|p| p.to_string()),
    }
}

/// The S3 backup of a non-S3 destination; `None` when AWS returned neither a
/// mode nor a bucket.
fn firehose_backup(
    mode: Option<&str>,
    s3: Option<&aws_sdk_firehose::types::S3DestinationDescription>,
) -> Option<FirehoseBackup> {
    if mode.is_none() && s3.is_none() {
        return None;
    }
    let mut out = FirehoseBackup {
        mode: mode.map(|m| m.to_string()),
        ..Default::default()
    };
    if let Some(s3) = s3 {
        let c = s3_common(s3);
        out.bucket_arn = Some(s3.bucket_arn().to_string());
        out.buffering = c.buffering;
        out.compression = c.compression;
        out.prefix = c.prefix;
        out.error_prefix = c.error_prefix;
    }
    Some(out)
}

/// One Iceberg destination table: `db.table`, then its unique keys (what
/// makes updates and deletes possible) and partition fields when set.
fn iceberg_table_label(t: &aws_sdk_firehose::types::DestinationTableConfiguration) -> String {
    let mut label = format!("{}.{}", t.destination_database_name(), t.destination_table_name());
    if !t.unique_keys().is_empty() {
        label.push_str(&format!(" · unique keys {}", t.unique_keys().join(", ")));
    }
    let fields: Vec<&str> = t
        .partition_spec()
        .map(|p| p.identity().iter().map(|f| f.source_name()).collect())
        .unwrap_or_default();
    if !fields.is_empty() {
        label.push_str(&format!(" · partitioned by {}", fields.join(", ")));
    }
    if let Some(p) = t.s3_error_output_prefix() {
        label.push_str(&format!(" · errors to {p}"));
    }
    label
}

/// Flatten a `ProcessingConfiguration` into displayable processors. Skips the
/// whole thing when processing is disabled or empty. Each processor's Lambda ARN
/// (if any) is split out so the pane can make it jumpable; the rest of the
/// parameters (buffer hints, retries, extraction query, …) become rows.
fn parse_processors(
    pc: Option<&aws_sdk_firehose::types::ProcessingConfiguration>,
) -> Vec<FirehoseProcessor> {
    let Some(pc) = pc else { return Vec::new() };
    if !pc.enabled().unwrap_or(false) {
        return Vec::new();
    }
    pc.processors()
        .iter()
        .map(|p| {
            let mut lambda_arn = None;
            let mut params = Vec::new();
            for pp in p.parameters() {
                let name = pp.parameter_name().as_str().to_string();
                let value = pp.parameter_value().to_string();
                if pp.parameter_name()
                    == &aws_sdk_firehose::types::ProcessorParameterName::LambdaArn
                {
                    lambda_arn = Some(value);
                } else {
                    params.push((name, value));
                }
            }
            FirehoseProcessor {
                kind: p.r#type().as_str().to_string(),
                lambda_arn,
                params,
            }
        })
        .collect()
}

/// CloudWatch error-logging group/stream, when logging is enabled.
fn logging_group(
    cw: Option<&aws_sdk_firehose::types::CloudWatchLoggingOptions>,
) -> (Option<String>, Option<String>) {
    match cw {
        Some(o) if o.enabled().unwrap_or(false) => (
            o.log_group_name().map(|s| s.to_string()),
            o.log_stream_name().map(|s| s.to_string()),
        ),
        _ => (None, None),
    }
}

fn parse_destination(d: &aws_sdk_firehose::types::DestinationDescription) -> FirehoseDestination {
    let mut out = FirehoseDestination::default();
    let row = |k: &str, v: Option<&str>| v.map(|v| (k.to_string(), v.to_string()));

    if let Some(s3) = d.extended_s3_destination_description() {
        out.kind = "Amazon S3".to_string();
        out.arn = Some(s3.bucket_arn().to_string());
        out.buffering = s3.buffering_hints().and_then(|b| {
            match (b.size_in_mbs(), b.interval_in_seconds()) {
                (Some(sz), Some(iv)) => Some((sz, iv)),
                _ => None,
            }
        });
        out.compression = Some(s3.compression_format().as_str().to_string());
        out.prefix = s3.prefix().map(|p| p.to_string());
        out.error_prefix = s3.error_output_prefix().map(|p| p.to_string());
        // Extended-S3-only enrichment.
        out.format_conversion = s3.data_format_conversion_configuration().and_then(|c| {
            if !c.enabled().unwrap_or(false) {
                return None;
            }
            let ser = c
                .output_format_configuration()
                .and_then(|o| o.serializer());
            Some(match ser {
                Some(s) if s.parquet_ser_de().is_some() => "Parquet".to_string(),
                Some(s) if s.orc_ser_de().is_some() => "ORC".to_string(),
                _ => "Enabled".to_string(),
            })
        });
        out.dynamic_partitioning = s3
            .dynamic_partitioning_configuration()
            .map(|c| c.enabled().unwrap_or(false))
            .unwrap_or(false);
        out.s3_backup = s3
            .s3_backup_mode()
            .map(|m| m.as_str().to_string())
            .filter(|m| m != "Disabled");
        out.processors = parse_processors(s3.processing_configuration());
        let (g, s) = logging_group(s3.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = s;
    } else if let Some(s3) = d.s3_destination_description() {
        out.kind = "Amazon S3".to_string();
        out.arn = Some(s3.bucket_arn().to_string());
        let c = s3_common(s3);
        out.buffering = c.buffering;
        out.compression = c.compression;
        out.prefix = c.prefix;
        out.error_prefix = c.error_prefix;
        let (g, st) = logging_group(s3.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = st;
    } else if let Some(rs) = d.redshift_destination_description() {
        out.kind = "Amazon Redshift".to_string();
        out.extra
            .push(("Cluster JDBC".to_string(), rs.cluster_jdbcurl().to_string()));
        if let Some(u) = rs.username() {
            out.extra.push(("Username".to_string(), u.to_string()));
        }
        if let Some(s3) = rs.s3_destination_description() {
            let c = s3_common(s3);
            out.buffering = c.buffering;
            out.compression = c.compression;
            out.prefix = c.prefix;
            out.error_prefix = c.error_prefix;
            out.arn = Some(s3.bucket_arn().to_string());
        }
        out.processors = parse_processors(rs.processing_configuration());
        let (g, s) = logging_group(rs.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = s;
    } else if let Some(os) = d.amazonopensearchservice_destination_description() {
        out.kind = "Amazon OpenSearch".to_string();
        out.arn = os.domain_arn().map(|a| a.to_string());
        if let Some(ep) = os.cluster_endpoint() {
            out.extra.push(("Cluster Endpoint".to_string(), ep.to_string()));
        }
        if let Some(idx) = os.index_name() {
            out.extra.push(("Index".to_string(), idx.to_string()));
        }
        out.buffering = os
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(os.s3_backup_mode().map(|m| m.as_str()), os.s3_destination_description());
        out.processors = parse_processors(os.processing_configuration());
        let (g, s) = logging_group(os.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = s;
        out.vpc = firehose_vpc(os.vpc_configuration_description());
    } else if let Some(http) = d.http_endpoint_destination_description() {
        out.kind = "HTTP Endpoint".to_string();
        if let Some(ep) = http.endpoint_configuration() {
            if let Some(url) = ep.url() {
                out.extra.push(("URL".to_string(), url.to_string()));
            }
            if let Some(n) = ep.name() {
                out.extra.push(("Name".to_string(), n.to_string()));
            }
        }
        out.buffering = http
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(http.s3_backup_mode().map(|m| m.as_str()), http.s3_destination_description());
        out.processors = parse_processors(http.processing_configuration());
        let (g, s) = logging_group(http.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = s;
    } else if let Some(sp) = d.splunk_destination_description() {
        out.kind = "Splunk".to_string();
        if let Some(ep) = sp.hec_endpoint() {
            out.extra.push(("HEC Endpoint".to_string(), ep.to_string()));
        }
        if let Some(t) = sp.hec_endpoint_type() {
            out.extra
                .push(("HEC Endpoint Type".to_string(), t.as_str().to_string()));
        }
        out.buffering = sp
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(sp.s3_backup_mode().map(|m| m.as_str()), sp.s3_destination_description());
        out.processors = parse_processors(sp.processing_configuration());
        let (g, s) = logging_group(sp.cloud_watch_logging_options());
        out.log_group = g;
        out.log_stream = s;
    } else if let Some(sf) = d.snowflake_destination_description() {
        out.kind = SNOWFLAKE.to_string();
        out.extra.extend(row("Account URL", sf.account_url()));
        out.extra.extend(row("Database", sf.database()));
        out.extra.extend(row("Schema", sf.schema()));
        out.extra.extend(row("Table", sf.table()));
        out.buffering = sf
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(sf.s3_backup_mode().map(|m| m.as_str()), sf.s3_destination_description());
        out.processors = parse_processors(sf.processing_configuration());
        (out.log_group, out.log_stream) = logging_group(sf.cloud_watch_logging_options());
    } else if let Some(ice) = d.iceberg_destination_description() {
        out.kind = "Apache Iceberg".to_string();
        if let Some(c) = ice.catalog_configuration() {
            out.extra.extend(row("Catalog", c.catalog_arn()));
            out.extra.extend(row("Warehouse", c.warehouse_location()));
        }
        for t in ice.destination_table_configuration_list() {
            out.extra.push(("Table".to_string(), iceberg_table_label(t)));
        }
        out.buffering = ice
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(ice.s3_backup_mode().map(|m| m.as_str()), ice.s3_destination_description());
        out.processors = parse_processors(ice.processing_configuration());
        (out.log_group, out.log_stream) = logging_group(ice.cloud_watch_logging_options());
    } else if let Some(es) = d.elasticsearch_destination_description() {
        out.kind = "Elasticsearch".to_string();
        out.arn = es.domain_arn().map(|a| a.to_string());
        out.extra.extend(row("Cluster Endpoint", es.cluster_endpoint()));
        out.extra.extend(row("Index", es.index_name()));
        out.buffering = es
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(es.s3_backup_mode().map(|m| m.as_str()), es.s3_destination_description());
        out.processors = parse_processors(es.processing_configuration());
        (out.log_group, out.log_stream) = logging_group(es.cloud_watch_logging_options());
        out.vpc = firehose_vpc(es.vpc_configuration_description());
    } else if let Some(sl) = d.amazon_open_search_serverless_destination_description() {
        out.kind = "OpenSearch Serverless".to_string();
        out.extra.extend(row("Collection Endpoint", sl.collection_endpoint()));
        out.extra.extend(row("Index", sl.index_name()));
        out.buffering = sl
            .buffering_hints()
            .and_then(|b| b.size_in_mbs().zip(b.interval_in_seconds()));
        out.backup = firehose_backup(sl.s3_backup_mode().map(|m| m.as_str()), sl.s3_destination_description());
        out.processors = parse_processors(sl.processing_configuration());
        (out.log_group, out.log_stream) = logging_group(sl.cloud_watch_logging_options());
        out.vpc = firehose_vpc(sl.vpc_configuration_description());
    } else {
        out.kind = UNKNOWN.to_string();
    }

    out
}

/// `FirehoseDestination::kind` of a type this build doesn't know.
const UNKNOWN: &str = "Unknown";

/// `FirehoseDestination::kind` of a Snowflake destination.
const SNOWFLAKE: &str = "Snowflake";

/// AWS's notice and migration guide for the Snowflake destination.
pub const SNOWFLAKE_EOS_URL: &str =
    "https://docs.aws.amazon.com/firehose/latest/dev/firehose-snowflake-end-of-support.html";

/// The last day Firehose supports a Snowflake destination (#469). New
/// customers lose it earlier, on 2027-01-14, which no existing stream feels.
pub fn snowflake_support_ends() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2027, 12, 15).expect("a real date")
}

impl FirehoseStream {
    /// The day support for this stream's destination ends, if AWS has
    /// announced one.
    pub fn destination_support_ends(&self) -> Option<chrono::NaiveDate> {
        (self.dest.kind == SNOWFLAKE).then(snowflake_support_ends)
    }
}

crate::sections! {
    pub enum FirehoseDetailSection,
    pub static FIREHOSE_SECTIONS = [
        Overview "Overview",
        Destination "Destination",
        Processing "Processing",
        Tags "Tags" => crate::app::App::trigger_firehose_tags_load,
    ]
}

impl Resource for FirehoseStream {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&FIREHOSE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws firehose describe-delivery-stream --delivery-stream-name {}",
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
        "Firehose Delivery Stream"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "CREATING" => ResourceState::Creating,
            "DELETING" => ResourceState::Deleting,
            s if s.ends_with("_FAILED") => ResourceState::Unavailable,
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
            "{} {} {} {} firehose",
            self.name, self.stream_type, self.dest.kind, self.arn
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("Type".to_string(), self.stream_type.clone()),
            ("Destination".to_string(), self.dest.kind.clone()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/firehose/home?region={}#/details/{}/monitoring",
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

/// `ListTagsForDeliveryStream` — paginated via `has_more_tags`, capped at a few
/// pages (keyed by delivery-stream name).
pub async fn fetch_firehose_tags(
    client: FirehoseClient,
    stream_name: String,
) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut start: Option<String> = None;
    for _ in 0..10 {
        let mut req = client
            .list_tags_for_delivery_stream()
            .delivery_stream_name(&stream_name);
        if let Some(s) = &start {
            req = req.exclusive_start_tag_key(s);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
        for t in resp.tags() {
            out.push((t.key().to_string(), t.value().unwrap_or_default().to_string()));
        }
        if resp.has_more_tags() && !out.is_empty() {
            start = out.last().map(|(k, _)| k.clone());
        } else {
            break;
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

// ── Firehose CloudWatch metrics (`m` overlay) ─────────────────────────────────

// ── CloudWatch metrics (`m` overlay) ──────────────────────────────────────────

#[cfg(test)]
mod firehose_tests {
    use super::*;
    use aws_sdk_firehose::types as t;

    fn stream(source: Option<t::SourceDescription>, dest: t::DestinationDescription) -> FirehoseStream {
        FirehoseStream::from_sdk(
            &t::DeliveryStreamDescription::builder()
                .delivery_stream_name("cdc")
                .delivery_stream_arn("arn:aws:firehose:us-east-1:1:deliverystream/cdc")
                .delivery_stream_status(t::DeliveryStreamStatus::Active)
                .delivery_stream_type(t::DeliveryStreamType::DatabaseAsSource)
                .version_id("1")
                .set_source(source)
                .destinations(dest)
                .has_more_destinations(false)
                .build()
                .unwrap(),
        )
    }

    #[test]
    fn only_a_snowflake_destination_has_an_end_of_support_date() {
        let dest = |b: t::builders::DestinationDescriptionBuilder| b.destination_id("d-1").build().unwrap();
        let snow = dest(
            t::DestinationDescription::builder()
                .snowflake_destination_description(t::SnowflakeDestinationDescription::builder().build()),
        );
        assert_eq!(stream(None, snow).destination_support_ends().unwrap().to_string(), "2027-12-15");
        let iceberg = dest(
            t::DestinationDescription::builder()
                .iceberg_destination_description(t::IcebergDestinationDescription::builder().build()),
        );
        assert_eq!(stream(None, iceberg).destination_support_ends(), None);
    }

    fn s3_backup() -> t::S3DestinationDescription {
        t::S3DestinationDescription::builder()
            .role_arn("arn:aws:iam::1:role/fh")
            .bucket_arn("arn:aws:s3:::backup")
            .prefix("failed/")
            .error_output_prefix("errors/")
            .buffering_hints(t::BufferingHints::builder().size_in_mbs(5).interval_in_seconds(300).build())
            .compression_format(t::CompressionFormat::Gzip)
            .encryption_configuration(t::EncryptionConfiguration::builder().build())
            .build()
            .unwrap()
    }

    fn logging() -> t::CloudWatchLoggingOptions {
        t::CloudWatchLoggingOptions::builder()
            .enabled(true)
            .log_group_name("/aws/kinesisfirehose/cdc")
            .log_stream_name("DestinationDelivery")
            .build()
    }

    fn lambda_transform() -> t::ProcessingConfiguration {
        t::ProcessingConfiguration::builder()
            .enabled(true)
            .processors(
                t::Processor::builder()
                    .r#type(t::ProcessorType::Lambda)
                    .parameters(
                        t::ProcessorParameter::builder()
                            .parameter_name(t::ProcessorParameterName::LambdaArn)
                            .parameter_value("arn:aws:lambda:us-east-1:1:function:clean")
                            .build()
                            .unwrap(),
                    )
                    .build()
                    .unwrap(),
            )
            .build()
    }

    /// What every destination type must read: logging, its *own* buffering
    /// (1 MB / 60 s, not the backup bucket's 5 / 300), the transform, backup.
    fn assert_settings_read(st: &FirehoseStream, mode: &str) {
        assert_eq!(st.dest.unread_reason(), None);
        assert_eq!(st.error_log_group(), Some("/aws/kinesisfirehose/cdc"));
        assert_eq!(st.dest.log_stream.as_deref(), Some("DestinationDelivery"));
        assert_eq!(st.buffering_label().as_deref(), Some("1 MB / 60 s"));
        assert_eq!(st.dest.processors.len(), 1);
        assert_eq!(
            st.dest.processors[0].lambda_arn.as_deref(),
            Some("arn:aws:lambda:us-east-1:1:function:clean")
        );
        let b = st.dest.backup.as_ref().expect("S3 backup");
        assert_eq!(b.mode.as_deref(), Some(mode));
        assert_eq!(b.bucket_arn.as_deref(), Some("arn:aws:s3:::backup"));
        assert_eq!(b.buffering, Some((5, 300)));
        assert_eq!((b.prefix.as_deref(), b.error_prefix.as_deref()), (Some("failed/"), Some("errors/")));
    }

    fn extra(st: &FirehoseStream) -> Vec<(&str, &str)> {
        st.dest.extra.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    fn dest(b: t::builders::DestinationDescriptionBuilder) -> t::DestinationDescription {
        b.destination_id("d-1").build().unwrap()
    }

    #[test]
    fn snowflake_settings_are_read() {
        let st = stream(None, dest(t::DestinationDescription::builder().snowflake_destination_description(
            t::SnowflakeDestinationDescription::builder()
                .account_url("acme.snowflakecomputing.com")
                .database("ANALYTICS")
                .schema("ORDERS")
                .table("EVENTS")
                .buffering_hints(t::SnowflakeBufferingHints::builder().size_in_mbs(1).interval_in_seconds(60).build())
                .cloud_watch_logging_options(logging())
                .processing_configuration(lambda_transform())
                .s3_backup_mode(t::SnowflakeS3BackupMode::FailedDataOnly)
                .s3_destination_description(s3_backup())
                .build(),
        )));
        assert_settings_read(&st, "FailedDataOnly");
        assert_eq!(
            extra(&st),
            [
                ("Account URL", "acme.snowflakecomputing.com"),
                ("Database", "ANALYTICS"),
                ("Schema", "ORDERS"),
                ("Table", "EVENTS"),
            ]
        );
    }

    #[test]
    fn iceberg_settings_are_read() {
        let table = |name: &str| {
            t::DestinationTableConfiguration::builder()
                .destination_database_name("lake")
                .destination_table_name(name)
        };
        let st = stream(None, dest(t::DestinationDescription::builder().iceberg_destination_description(
            t::IcebergDestinationDescription::builder()
                .catalog_configuration(
                    t::CatalogConfiguration::builder()
                        .catalog_arn("arn:aws:glue:us-east-1:1:catalog")
                        .warehouse_location("s3://lake/wh")
                        .build(),
                )
                .destination_table_configuration_list(
                    table("orders")
                        .unique_keys("order_id")
                        .partition_spec(
                            t::PartitionSpec::builder()
                                .identity(t::PartitionField::builder().source_name("region").build().unwrap())
                                .build(),
                        )
                        .build()
                        .unwrap(),
                )
                .destination_table_configuration_list(table("refunds").build().unwrap())
                .buffering_hints(t::BufferingHints::builder().size_in_mbs(1).interval_in_seconds(60).build())
                .cloud_watch_logging_options(logging())
                .processing_configuration(lambda_transform())
                .s3_backup_mode(t::IcebergS3BackupMode::AllData)
                .s3_destination_description(s3_backup())
                .build(),
        )));
        assert_settings_read(&st, "AllData");
        assert_eq!(
            extra(&st),
            [
                ("Catalog", "arn:aws:glue:us-east-1:1:catalog"),
                ("Warehouse", "s3://lake/wh"),
                ("Table", "lake.orders · unique keys order_id · partitioned by region"),
                ("Table", "lake.refunds"),
            ]
        );
    }

    #[test]
    fn elasticsearch_settings_are_read() {
        let st = stream(None, dest(t::DestinationDescription::builder().elasticsearch_destination_description(
            t::ElasticsearchDestinationDescription::builder()
                .domain_arn("arn:aws:es:us-east-1:1:domain/logs")
                .cluster_endpoint("https://logs.example.com")
                .index_name("events")
                .buffering_hints(t::ElasticsearchBufferingHints::builder().size_in_mbs(1).interval_in_seconds(60).build())
                .cloud_watch_logging_options(logging())
                .processing_configuration(lambda_transform())
                .s3_backup_mode(t::ElasticsearchS3BackupMode::FailedDocumentsOnly)
                .s3_destination_description(s3_backup())
                .build(),
        )));
        assert_settings_read(&st, "FailedDocumentsOnly");
        assert_eq!(st.dest.arn.as_deref(), Some("arn:aws:es:us-east-1:1:domain/logs"));
        assert_eq!(extra(&st), [("Cluster Endpoint", "https://logs.example.com"), ("Index", "events")]);
    }

    #[test]
    fn opensearch_serverless_settings_are_read() {
        let st = stream(None, dest(
            t::DestinationDescription::builder().amazon_open_search_serverless_destination_description(
                t::AmazonOpenSearchServerlessDestinationDescription::builder()
                    .collection_endpoint("https://abc.aoss.amazonaws.com")
                    .index_name("events")
                    .buffering_hints(
                        t::AmazonOpenSearchServerlessBufferingHints::builder()
                            .size_in_mbs(1)
                            .interval_in_seconds(60)
                            .build(),
                    )
                    .cloud_watch_logging_options(logging())
                    .processing_configuration(lambda_transform())
                    .s3_backup_mode(t::AmazonOpenSearchServerlessS3BackupMode::AllDocuments)
                    .s3_destination_description(s3_backup())
                    .build(),
            ),
        ));
        assert_settings_read(&st, "AllDocuments");
        assert_eq!(
            extra(&st),
            [("Collection Endpoint", "https://abc.aoss.amazonaws.com"), ("Index", "events")]
        );
    }

    /// These three showed the backup bucket's buffering as the destination's,
    /// and (HTTP, Splunk) the backup bucket as the delivery target.
    #[test]
    fn opensearch_http_and_splunk_keep_their_own_buffering_apart_from_the_backup() {
        let os = stream(None, dest(
            t::DestinationDescription::builder().amazonopensearchservice_destination_description(
                t::AmazonopensearchserviceDestinationDescription::builder()
                    .domain_arn("arn:aws:es:us-east-1:1:domain/logs")
                    .buffering_hints(
                        t::AmazonopensearchserviceBufferingHints::builder()
                            .size_in_mbs(1)
                            .interval_in_seconds(60)
                            .build(),
                    )
                    .cloud_watch_logging_options(logging())
                    .processing_configuration(lambda_transform())
                    .s3_backup_mode(t::AmazonopensearchserviceS3BackupMode::FailedDocumentsOnly)
                    .s3_destination_description(s3_backup())
                    .build(),
            ),
        ));
        assert_settings_read(&os, "FailedDocumentsOnly");
        assert_eq!(os.dest.arn.as_deref(), Some("arn:aws:es:us-east-1:1:domain/logs"));

        let http = stream(None, dest(t::DestinationDescription::builder().http_endpoint_destination_description(
            t::HttpEndpointDestinationDescription::builder()
                .buffering_hints(
                    t::HttpEndpointBufferingHints::builder().size_in_mbs(1).interval_in_seconds(60).build(),
                )
                .cloud_watch_logging_options(logging())
                .processing_configuration(lambda_transform())
                .s3_backup_mode(t::HttpEndpointS3BackupMode::FailedDataOnly)
                .s3_destination_description(s3_backup())
                .build(),
        )));
        assert_settings_read(&http, "FailedDataOnly");
        assert_eq!(http.dest.arn, None);

        let splunk = stream(None, dest(t::DestinationDescription::builder().splunk_destination_description(
            t::SplunkDestinationDescription::builder()
                .buffering_hints(t::SplunkBufferingHints::builder().size_in_mbs(1).interval_in_seconds(60).build())
                .cloud_watch_logging_options(logging())
                .processing_configuration(lambda_transform())
                .s3_backup_mode(t::SplunkS3BackupMode::FailedEventsOnly)
                .s3_destination_description(s3_backup())
                .build(),
        )));
        assert_settings_read(&splunk, "FailedEventsOnly");
        assert_eq!(splunk.dest.arn, None);
    }

    #[test]
    fn an_unrecognised_destination_is_unread_not_off() {
        let st = stream(None, dest(t::DestinationDescription::builder()));
        assert_eq!(st.dest.kind, "Unknown");
        assert!(st.dest.unread_reason().unwrap().contains("doesn't recognise"));
        assert!(FirehoseDestination::default().unread_reason().unwrap().contains("no destination"));
    }

    #[test]
    fn database_source_and_destination_vpc_come_off_the_description() {
        let db = t::DatabaseSourceDescription::builder()
            .r#type(t::DatabaseType::MySql)
            .endpoint("orders.cluster-x.us-east-1.rds.amazonaws.com")
            .port(3306)
            .databases(t::DatabaseList::builder().include("orders").build())
            .tables(t::DatabaseTableList::builder().include("orders.*").exclude("orders.audit").build())
            .database_source_vpc_configuration(
                t::DatabaseSourceVpcConfiguration::builder()
                    .vpc_endpoint_service_name("com.amazonaws.vpce.us-east-1.vpce-svc-1")
                    .build()
                    .unwrap(),
            )
            .build();
        let vpc = t::VpcConfigurationDescription::builder()
            .vpc_id("vpc-1")
            .subnet_ids("subnet-a")
            .subnet_ids("subnet-b")
            .security_group_ids("sg-1")
            .role_arn("arn:aws:iam::1:role/fh")
            .build()
            .unwrap();
        let dest = t::DestinationDescription::builder()
            .destination_id("d-1")
            .amazon_open_search_serverless_destination_description(
                t::AmazonOpenSearchServerlessDestinationDescription::builder()
                    .collection_endpoint("https://abc.aoss.amazonaws.com")
                    .vpc_configuration_description(vpc)
                    .build(),
            )
            .build()
            .unwrap();
        let st = stream(Some(t::SourceDescription::builder().database_source_description(db).build()), dest);

        assert_eq!(st.source.as_deref(), Some("MySQL orders.cluster-x.us-east-1.rds.amazonaws.com"));
        let db = st.database_source.expect("database source");
        assert_eq!(db.port, Some(3306));
        assert_eq!(db.vpc_endpoint_service.as_deref(), Some("com.amazonaws.vpce.us-east-1.vpce-svc-1"));
        assert_eq!(
            db.filters,
            vec![
                ("Databases", vec!["orders".to_string()], vec![]),
                ("Tables", vec!["orders.*".to_string()], vec!["orders.audit".to_string()]),
            ]
        );
        assert_eq!(st.dest.kind, "OpenSearch Serverless");
        let v = st.dest.vpc.expect("destination VPC");
        assert_eq!((v.vpc_id.as_str(), v.subnets.len(), v.security_groups.as_slice()), ("vpc-1", 2, &["sg-1".to_string()][..]));
    }
}
