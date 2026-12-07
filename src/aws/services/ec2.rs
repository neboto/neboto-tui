use crate::aws::client::AwsClients;
use crate::aws::resource::sg_refs;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_ec2::Client as Ec2Client;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// A role contained in an EC2 instance profile (from `iam:GetInstanceProfile`).
#[derive(Clone, Debug)]
pub struct InstanceProfileRole {
    pub role_name: String,
    pub role_arn: String,
}

/// Resolve the role(s) inside an instance profile via `iam:GetInstanceProfile`.
/// Keyed by instance-profile name (the trailing segment of the profile ARN).
pub async fn fetch_instance_profile_roles(
    client: aws_sdk_iam::Client,
    profile_name: String,
) -> Result<Vec<InstanceProfileRole>> {
    let resp = client
        .get_instance_profile()
        .instance_profile_name(&profile_name)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut roles = Vec::new();
    if let Some(profile) = resp.instance_profile() {
        for r in profile.roles() {
            roles.push(InstanceProfileRole {
                role_name: r.role_name().to_string(),
                role_arn: r.arn().to_string(),
            });
        }
    }

    Ok(roles)
}

/// An instance's launch user data via `DescribeInstanceAttribute`
/// (`Attribute=userData`) — it isn't part of `DescribeInstances`, so it's a
/// separate lazy call. The API returns it base64-encoded; decode to the
/// human-readable script/cloud-config (gunzipping if needed, see
/// `decode_user_data`), falling back to the raw value if it still isn't
/// UTF-8 text. `Ok(None)` means the instance has no user data configured.
pub async fn fetch_instance_user_data(
    client: aws_sdk_ec2::Client,
    instance_id: String,
) -> Result<Option<String>> {
    let resp = client
        .describe_instance_attribute()
        .instance_id(&instance_id)
        .attribute(aws_sdk_ec2::types::InstanceAttributeName::UserData)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let raw = resp
        .user_data()
        .and_then(|av| av.value())
        .filter(|s| !s.is_empty());

    Ok(raw.map(decode_user_data))
}

/// Burstable (T-family: t2, t3, t3a, t4g…) — the only types with a CPU credit
/// specification. `t1.micro` predates CPU credits and has none; `trn1` is
/// Trainium, not T.
pub fn is_burstable(instance_type: &str) -> bool {
    let mut chars = instance_type.chars();
    chars.next() == Some('t')
        && chars.next().is_some_and(|c| c.is_ascii_digit() && c != '1')
}

/// Whether the Details section shows (and fetches) a CPU Credits row: a
/// burstable instance that still exists — a terminated one has nothing to
/// describe.
pub fn shows_cpu_credits(instance: &Ec2Instance) -> bool {
    is_burstable(&instance.instance_type) && instance.state != "terminated"
}

/// `standard` or `unlimited` for a burstable instance. The credit *balance*
/// is the CloudWatch `CPUCreditBalance` metric, not part of this call.
pub async fn fetch_instance_credit_spec(
    client: aws_sdk_ec2::Client,
    instance_id: String,
) -> Result<String> {
    let resp = client
        .describe_instance_credit_specifications()
        .instance_ids(&instance_id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    Ok(resp
        .instance_credit_specifications()
        .first()
        .and_then(|c| c.cpu_credits())
        .unwrap_or("unknown")
        .to_string())
}

/// One check from `DescribeInstanceStatus` (system, instance or attached EBS):
/// the overall status (`ok`, `impaired`, `insufficient-data`, `not-applicable`,
/// `initializing`) and the per-check details, e.g. `reachability: passed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusCheck {
    pub status: String,
    pub details: Vec<String>,
}

/// A scheduled event on an instance (retirement, reboot, stop, maintenance).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledEvent {
    pub code: String,
    pub description: String,
    pub not_before: Option<String>,
    pub not_after: Option<String>,
}

/// An instance's status checks and scheduled events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceStatusInfo {
    pub system: Option<StatusCheck>,
    pub instance: Option<StatusCheck>,
    pub attached_ebs: Option<StatusCheck>,
    pub events: Vec<ScheduledEvent>,
}

fn status_details(d: &[aws_sdk_ec2::types::InstanceStatusDetails]) -> Vec<String> {
    d.iter()
        .map(|x| {
            format!(
                "{}: {}",
                x.name().map(|n| n.as_str()).unwrap_or("check"),
                x.status().map(|n| n.as_str()).unwrap_or("unknown")
            )
        })
        .collect()
}

/// Lazy `DescribeInstanceStatus` for one instance. Per-instance rather than
/// batched at list time: it only answers for running instances, and the
/// answer changes minute to minute, so a list-time call would be an extra
/// request on every load and watch tick for data most people never open.
/// `None` = AWS returned no status row (we don't ask for `IncludeAllInstances`).
pub async fn fetch_instance_status(
    client: aws_sdk_ec2::Client,
    instance_id: String,
) -> Result<Option<InstanceStatusInfo>> {
    let resp = client
        .describe_instance_status()
        .instance_ids(&instance_id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    Ok(resp.instance_statuses().first().map(|st| InstanceStatusInfo {
        system: st.system_status().and_then(|c| {
            c.status().map(|s| StatusCheck {
                status: s.as_str().to_string(),
                details: status_details(c.details()),
            })
        }),
        instance: st.instance_status().and_then(|c| {
            c.status().map(|s| StatusCheck {
                status: s.as_str().to_string(),
                details: status_details(c.details()),
            })
        }),
        attached_ebs: st.attached_ebs_status().and_then(|c| {
            c.status().map(|s| StatusCheck {
                status: s.as_str().to_string(),
                details: c
                    .details()
                    .iter()
                    .map(|x| {
                        format!(
                            "{}: {}",
                            x.name().map(|n| n.as_str()).unwrap_or("check"),
                            x.status().map(|n| n.as_str()).unwrap_or("unknown")
                        )
                    })
                    .collect(),
            })
        }),
        events: st
            .events()
            .iter()
            .map(|e| ScheduledEvent {
                code: e.code().map(|c| c.as_str().to_string()).unwrap_or_default(),
                description: e.description().unwrap_or_default().to_string(),
                not_before: e.not_before().map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs())),
                not_after: e.not_after().map(|t| crate::aws::services::cloudwatch::fmt_epoch_secs(t.secs())),
            })
            .collect(),
    }))
}

/// The latest `DescribeVolumesModifications` entry for a volume: what is being
/// (or was just) changed and how far along it is. AWS keeps entries for about
/// 24 hours after completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeModification {
    /// `modifying`, `optimizing`, `completed` or `failed`.
    pub state: String,
    pub progress: Option<i64>,
    pub status_message: Option<String>,
    /// Pre-formatted `old → new` pairs for the fields that actually changed.
    pub changes: Vec<String>,
}

fn change_pair<T: PartialEq + std::fmt::Display>(
    label: &str,
    old: Option<T>,
    new: Option<T>,
    unit: &str,
) -> Option<String> {
    match (old, new) {
        (Some(o), Some(n)) if o != n => Some(format!("{label} {o}{unit} → {n}{unit}")),
        _ => None,
    }
}

/// Lazy `DescribeVolumesModifications` for one volume. `None` = never
/// modified (or modified long enough ago for AWS to have dropped the entry).
pub async fn fetch_volume_modification(
    client: aws_sdk_ec2::Client,
    volume_id: String,
) -> Result<Option<VolumeModification>> {
    // A `volume-id` filter, not `VolumeIds`: asked by id, AWS answers a volume
    // that was never modified with `InvalidVolumeModification.NotFound`
    // instead of an empty list. Treat that code as "none" too, in case.
    let resp = match client
        .describe_volumes_modifications()
        .filters(
            aws_sdk_ec2::types::Filter::builder()
                .name("volume-id")
                .values(&volume_id)
                .build(),
        )
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            use aws_sdk_ec2::error::ProvideErrorMetadata;
            if e.code() == Some("InvalidVolumeModification.NotFound") {
                return Ok(None);
            }
            return Err(crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)));
        }
    };
    Ok(resp.volumes_modifications().first().map(|m| {
        let changes = [
            change_pair("size", m.original_size(), m.target_size(), " GiB"),
            change_pair(
                "type",
                m.original_volume_type().map(|t| t.as_str()),
                m.target_volume_type().map(|t| t.as_str()),
                "",
            ),
            change_pair("IOPS", m.original_iops(), m.target_iops(), ""),
            change_pair("throughput", m.original_throughput(), m.target_throughput(), " MiB/s"),
        ]
        .into_iter()
        .flatten()
        .collect();
        VolumeModification {
            state: m
                .modification_state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            progress: m.progress(),
            status_message: m.status_message().filter(|s| !s.is_empty()).map(str::to_string),
            changes,
        }
    }))
}

/// Ceiling on gunzipped user data. AWS caps user data at 16 KB *encoded*, but
/// gzip can expand that a thousandfold, and the result goes into the pane.
const USER_DATA_MAX_BYTES: u64 = 1024 * 1024;

/// Base64 user data → the script / cloud-config a person wrote. Gzip payloads
/// (`H4sI…`, the default for Terraform's `cloudinit_config`, which cloud-init
/// accepts) are gunzipped first. Anything that still isn't UTF-8 text, or
/// gunzips past `USER_DATA_MAX_BYTES`, comes back as the raw base64 value, so
/// the row is never empty and never a wall of mojibake.
pub fn decode_user_data(b64: &str) -> String {
    use std::io::Read;
    let text = aws_smithy_types::base64::decode(b64).ok().and_then(|bytes| {
        if bytes.starts_with(&[0x1f, 0x8b]) {
            let mut out = Vec::new();
            let mut gz = flate2::read::GzDecoder::new(bytes.as_slice()).take(USER_DATA_MAX_BYTES + 1);
            gz.read_to_end(&mut out).ok()?;
            if out.len() as u64 > USER_DATA_MAX_BYTES {
                return None;
            }
            String::from_utf8(out).ok()
        } else {
            String::from_utf8(bytes).ok()
        }
    });
    text.unwrap_or_else(|| b64.to_string())
}

/// An instance's system console output (`GetConsoleOutput`) — the kernel /
/// boot log the console shows under *Get system log*.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleOutput {
    /// When AWS captured the buffer, formatted (`2026-09-21T10:15:00Z`).
    pub captured_at: Option<String>,
    /// The same instant as epoch seconds, for the relative-age row.
    pub captured_secs: Option<i64>,
    /// Decoded, sanitised output, one entry per line.
    pub lines: Vec<String>,
}

/// Fetch an instance's system console output. `latest = true` asks for the
/// most recent 64 KiB rather than the buffer posted after the last state
/// transition; AWS documents it as Nitro-only, so a rejection retries the
/// plain call rather than failing the section. `Ok(None)` means AWS has no
/// output for the instance yet (it appears minutes after a start/reboot).
pub async fn fetch_instance_console_output(
    client: aws_sdk_ec2::Client,
    instance_id: String,
) -> Result<Option<ConsoleOutput>> {
    use aws_sdk_ec2::error::ProvideErrorMetadata;

    let latest = client
        .get_console_output()
        .instance_id(&instance_id)
        .latest(true)
        .send()
        .await;
    let resp = match latest {
        Ok(resp) => resp,
        Err(e)
            if matches!(
                e.code(),
                Some("UnsupportedOperation")
                    | Some("InvalidParameterCombination")
                    | Some("InvalidParameterValue")
            ) =>
        {
            client
                .get_console_output()
                .instance_id(&instance_id)
                .send()
                .await
                .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?
        }
        Err(e) => {
            return Err(crate::error::Error::AwsSdk(
                crate::error::sdk_error_message(&e),
            ));
        }
    };

    let Some(raw) = resp.output().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let captured_at = resp.timestamp().and_then(|t| {
        t.fmt(aws_sdk_ec2::primitives::DateTimeFormat::DateTime)
            .ok()
    });
    Ok(Some(ConsoleOutput {
        captured_at,
        captured_secs: resp.timestamp().map(|t| t.secs()),
        lines: decode_console_output(raw),
    }))
}

/// Base64-decode a console buffer into display lines. Falls back to the raw
/// text when it isn't base64 (emulators hand it back plain). Each line is
/// run through [`sanitize_console_line`] so a raw kernel line can't break
/// the pane.
pub fn decode_console_output(raw: &str) -> Vec<String> {
    let text = aws_smithy_types::base64::decode(raw.trim())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_else(|_| raw.to_string());
    text.lines().map(sanitize_console_line).collect()
}

/// Strip what a terminal would otherwise interpret: a trailing `\r`, ANSI
/// escape sequences (`ESC [ … m` colour codes, `ESC ( B` charset selects)
/// and other C0 control bytes. Tabs become four spaces so columns line up
/// with the pane's own indentation.
pub fn sanitize_console_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: ESC [ params… final byte in 0x40..=0x7E.
                Some('[') => {
                    for n in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&n) {
                            break;
                        }
                    }
                }
                // Charset selects (ESC ( B, ESC ) 0) carry one more byte.
                Some('(') | Some(')') => {
                    chars.next();
                }
                // Single-byte escapes (ESC =, ESC >, ESC c): already consumed.
                _ => {}
            },
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// SSM Session Manager connectability for an EC2 instance, derived from
/// `ssm:DescribeInstanceInformation`. Only instances with the SSM agent
/// registered appear in that call at all; an instance absent from the map
/// is "not managed" and cannot be connected to via Session Manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SsmInstanceStatus {
    Online,
    ConnectionLost,
    Inactive,
}

impl SsmInstanceStatus {
    /// Human-readable label for the detail pane.
    pub fn label(&self) -> &'static str {
        match self {
            SsmInstanceStatus::Online => "Online",
            SsmInstanceStatus::ConnectionLost => "Connection lost",
            SsmInstanceStatus::Inactive => "Inactive",
        }
    }

    /// Whether a Session Manager session is likely to succeed right now.
    pub fn is_connectable(&self) -> bool {
        matches!(self, SsmInstanceStatus::Online)
    }
}

/// Fetch SSM-managed instance status for every registered instance in the
/// region, keyed by instance id. Instances not registered with SSM simply
/// won't appear in the returned map.
pub async fn fetch_ssm_instance_info(
    client: aws_sdk_ssm::Client,
) -> Result<HashMap<String, SsmInstanceStatus>> {
    use aws_sdk_ssm::types::PingStatus;

    let mut out: HashMap<String, SsmInstanceStatus> = HashMap::new();
    let mut next_token: Option<String> = None;

    loop {
        let resp = client
            .describe_instance_information()
            .max_results(50)
            .set_next_token(next_token.clone())
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

        for info in resp.instance_information_list() {
            if let Some(id) = info.instance_id() {
                let status = match info.ping_status() {
                    Some(PingStatus::Online) => SsmInstanceStatus::Online,
                    Some(PingStatus::ConnectionLost) => SsmInstanceStatus::ConnectionLost,
                    _ => SsmInstanceStatus::Inactive,
                };
                out.insert(id.to_string(), status);
            }
        }

        match resp.next_token() {
            Some(t) if !t.is_empty() => next_token = Some(t.to_string()),
            _ => break,
        }
    }

    Ok(out)
}

fn format_port_range(from: Option<i32>, to: Option<i32>, protocol: &str) -> String {
    if protocol == "-1" {
        return "All".to_string();
    }
    match (from, to) {
        (Some(f), Some(t)) if f == t => f.to_string(),
        (Some(f), Some(t)) => format!("{}-{}", f, t),
        _ => "All".to_string(),
    }
}

pub struct Ec2Service {
    client: Ec2Client,
}

impl Ec2Service {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.ec2_client(),
        }
    }
}

#[async_trait]
impl AwsService for Ec2Service {
    fn service_type(&self) -> ServiceType {
        ServiceType::EC2
    }

    fn name(&self) -> &str {
        "EC2 Instances"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let mut resources: Vec<Box<dyn Resource>> = Vec::new();

        // Paginated like the streaming path — one page caps at 1000 instances.
        let mut pages = self.client.describe_instances().into_paginator().send();
        while let Some(page) = pages.next().await {
            for reservation in page?.reservations() {
                for instance in reservation.instances() {
                    let ec2_instance = Ec2Instance::from_sdk(instance);
                    resources.push(Box::new(ec2_instance) as Box<dyn Resource>);
                }
            }
        }

        // AMIs (self-owned only).
        {
            let mut token: Option<String> = None;
            loop {
                let resp = self
                    .client
                    .describe_images()
                    .owners("self")
                    .set_next_token(token.clone())
                    .send()
                    .await;
                match resp {
                    Ok(resp) => {
                        for img in resp.images() {
                            resources.push(Box::new(Ami::from_sdk(img)) as Box<dyn Resource>);
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        // Snapshots (self-owned only).
        {
            let mut fast_restore = fetch_fast_restore_map(&self.client).await.ok();
            let mut token: Option<String> = None;
            loop {
                let resp = self
                    .client
                    .describe_snapshots()
                    .owner_ids("self")
                    .set_next_token(token.clone())
                    .send()
                    .await;
                match resp {
                    Ok(resp) => {
                        for s in resp.snapshots() {
                            let mut snap = EbsSnapshot::from_sdk(s);
                            snap.fast_restore =
                                fast_restore.as_mut().map(|m| m.remove(&snap.snapshot_id).unwrap_or_default());
                            resources.push(Box::new(snap) as Box<dyn Resource>);
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        // Launch Templates (versions lazy).
        {
            let mut token: Option<String> = None;
            loop {
                let resp = self
                    .client
                    .describe_launch_templates()
                    .set_next_token(token.clone())
                    .send()
                    .await;
                match resp {
                    Ok(resp) => {
                        for lt in resp.launch_templates() {
                            resources
                                .push(Box::new(LaunchTemplate::from_sdk(lt)) as Box<dyn Resource>);
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        Ok(resources)
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        use std::collections::HashSet;

        let mut total_loaded = 0;

        // Phase 1: Instances
        {
            let mut paginator = self.client.describe_instances().into_paginator().send();
            let mut seen_ids: HashSet<String> = HashSet::new();

            while let Some(result) = paginator.next().await {
                match result {
                    Ok(output) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for reservation in output.reservations() {
                            for instance in reservation.instances() {
                                let id = instance.instance_id().unwrap_or("unknown").to_string();
                                if seen_ids.insert(id) {
                                    batch.push(Box::new(Ec2Instance::from_sdk(instance)));
                                    total_loaded += 1;
                                }
                            }
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some(format!(
                                        "Loaded {} instances…",
                                        total_loaded
                                    )),
                                },
                            });
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadError {
                            service: service_type,
                            error: crate::error::sdk_error_message(&e),
                        });
                        return Err(e.into());
                    }
                }
            }
        }

        // Phase 2: Network Interfaces (paginated — ENIs are the resource
        // most likely to exceed one 1000-item page: every Lambda-in-VPC /
        // ELB node / EKS pod mints them, and a bare `.send()` truncated).
        // Runs ahead of security groups so the same scan collects which
        // groups are attached: the SG phase marks the rest `unused`.
        let mut attached: Option<std::collections::HashSet<String>> =
            Some(std::collections::HashSet::new());
        {
            let mut pages = self
                .client
                .describe_network_interfaces()
                .into_paginator()
                .send();
            while let Some(page) = pages.next().await {
                match page {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for eni in resp.network_interfaces() {
                            if let Some(ids) = attached.as_mut() {
                                add_eni_group_ids(ids, eni);
                            }
                            batch.push(Box::new(NetworkInterface::from_sdk(eni)));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some(
                                        "Loading network interfaces…".to_string(),
                                    ),
                                },
                            });
                        }
                    }
                    Err(e) => {
                        // A partial set would mark attached groups unused.
                        attached = None;
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "Network interfaces: {}",
                                crate::error::sdk_error_message(&e)
                            ),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 3: Security Groups (paginated — a bare `.send()` caps at
        // 1000 and >1000 SGs is common in older accounts)
        {
            let mut pages = self
                .client
                .describe_security_groups()
                .into_paginator()
                .send();
            while let Some(page) = pages.next().await {
                match page {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for sg in resp.security_groups() {
                            let mut group = SecurityGroup::from_sdk(sg);
                            if let Some(ids) = &attached {
                                group.unused = sg_is_unused(&group.group_name, &group.group_id, ids);
                            }
                            batch.push(Box::new(group));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some(
                                        "Loading security groups…".to_string(),
                                    ),
                                },
                            });
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "Security groups: {}",
                                crate::error::sdk_error_message(&e)
                            ),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 4: EBS Volumes (paginated — one page caps at 1000 volumes)
        {
            let mut pages = self.client.describe_volumes().into_paginator().send();
            while let Some(page) = pages.next().await {
                match page {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for vol in resp.volumes() {
                            batch.push(Box::new(EbsVolume::from_sdk(vol)));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some("Loading EBS volumes…".to_string()),
                                },
                            });
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "EBS volumes: {}",
                                crate::error::sdk_error_message(&e)
                            ),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 5: AMIs (self-owned only — public/Amazon AMIs are enormous).
        {
            let mut token: Option<String> = None;
            loop {
                match self
                    .client
                    .describe_images()
                    .owners("self")
                    .set_next_token(token.clone())
                    .send()
                    .await
                {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for img in resp.images() {
                            batch.push(Box::new(Ami::from_sdk(img)));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some("Loading AMIs…".to_string()),
                                },
                            });
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("AMIs: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 6: Snapshots (self-owned only), with fast snapshot restore
        // state joined in — one account-wide call ahead of the snapshot pages.
        {
            let mut fast_restore = match fetch_fast_restore_map(&self.client).await {
                Ok(m) => Some(m),
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("Fast snapshot restore: {e}"),
                    });
                    None
                }
            };
            let mut token: Option<String> = None;
            loop {
                match self
                    .client
                    .describe_snapshots()
                    .owner_ids("self")
                    .set_next_token(token.clone())
                    .send()
                    .await
                {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for s in resp.snapshots() {
                            let mut snap = EbsSnapshot::from_sdk(s);
                            snap.fast_restore =
                                fast_restore.as_mut().map(|m| m.remove(&snap.snapshot_id).unwrap_or_default());
                            batch.push(Box::new(snap));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some("Loading snapshots…".to_string()),
                                },
                            });
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Snapshots: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 7: Launch Templates (versions are lazy — see fetch_launch_template_versions).
        {
            let mut token: Option<String> = None;
            loop {
                match self
                    .client
                    .describe_launch_templates()
                    .set_next_token(token.clone())
                    .send()
                    .await
                {
                    Ok(resp) => {
                        let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                        for lt in resp.launch_templates() {
                            batch.push(Box::new(LaunchTemplate::from_sdk(lt)));
                            total_loaded += 1;
                        }
                        if !batch.is_empty() {
                            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                                service: service_type,
                                resources: batch,
                                progress: LoadProgress {
                                    loaded_count: total_loaded,
                                    total_count: None,
                                    status_message: Some("Loading launch templates…".to_string()),
                                },
                            });
                        }
                        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
                        if token.is_none() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("Launch templates: {}", crate::error::sdk_error_message(&e)),
                        });
                        break;
                    }
                }
            }
        }

        // Phase 8: Elastic IPs (DescribeAddresses returns all in one call — no paginator).
        match self.client.describe_addresses().send().await {
            Ok(resp) => {
                let mut batch: Vec<Box<dyn Resource>> = Vec::new();
                for addr in resp.addresses() {
                    batch.push(Box::new(ElasticIp::from_sdk(addr)));
                    total_loaded += 1;
                }
                if !batch.is_empty() {
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: total_loaded,
                            total_count: None,
                            status_message: Some("Loading Elastic IPs…".to_string()),
                        },
                    });
                }
            }
            Err(e) => {
                let _ = event_tx.send(Event::ResourceLoadWarning {
                    service: service_type,
                    warning: format!("Elastic IPs: {}", crate::error::sdk_error_message(&e)),
                });
            }
        }

        let _ = event_tx.send(Event::ResourcesFullyLoaded {
            service: service_type,
            total_count: total_loaded,
        });

        Ok(())
    }

    async fn get_resource_details(&self, id: &str) -> Result<Box<dyn Resource>> {
        let response = self
            .client
            .describe_instances()
            .instance_ids(id)
            .send()
            .await?;

        for reservation in response.reservations() {
            if let Some(instance) = reservation.instances().first() {
                let ec2_instance = Ec2Instance::from_sdk(instance);
                return Ok(Box::new(ec2_instance) as Box<dyn Resource>);
            }
        }

        Err(crate::error::Error::ResourceNotFound(id.to_string()))
    }
}

/// A network interface embedded in an EC2 instance (from describe_instances, no extra API call).
#[derive(Clone, Debug, Default)]
pub struct EmbeddedNic {
    pub interface_id: String,
    pub description: String,
    pub status: String,
    pub private_ip: Option<String>,
    pub public_ip: Option<String>,
    pub subnet_id: Option<String>,
    pub vpc_id: Option<String>,
    pub mac_address: Option<String>,
    pub security_groups: Vec<(String, String)>, // (id, name)
}

/// A block device mapping embedded in an EC2 instance (from describe_instances).
#[derive(Clone, Debug, Default)]
pub struct EmbeddedVolume {
    pub device_name: String,
    pub volume_id: String,
    pub status: String,
    pub delete_on_termination: bool,
    pub is_root: bool,
}

#[derive(Clone, Debug)]
pub struct Ec2Instance {
    pub instance_id: String,
    pub instance_type: String,
    pub state: String,
    pub public_ip: Option<String>,
    pub private_ip: Option<String>,
    pub tags: HashMap<String, String>,
    pub launch_time: Option<String>,
    pub availability_zone: Option<String>,
    pub vpc_id: Option<String>,
    pub subnet_id: Option<String>,
    pub cost: Option<f64>,
    // Extended metadata (all from describe_instances — no extra API calls)
    pub ami_id: Option<String>,
    pub key_name: Option<String>,
    pub architecture: Option<String>,
    pub platform: Option<String>,
    /// `PlatformDetails` — the AMI's platform and licensing label
    /// (`Linux/UNIX`, `Red Hat Enterprise Linux`, `Ubuntu Pro`, `Windows with
    /// SQL Server Standard`, …). Set for every instance, unlike `platform`
    /// (`windows` or nothing). It is what the image is billed as, not the OS
    /// the instance actually runs.
    pub platform_details: Option<String>,
    pub monitoring_state: Option<String>,
    pub iam_profile_arn: Option<String>,
    #[allow(dead_code)] // used during from_sdk to compute block_devices[].is_root
    pub root_device_name: Option<String>,
    pub root_device_type: Option<String>,
    pub security_groups: Vec<(String, String)>, // (id, name)
    pub network_interfaces: Vec<EmbeddedNic>,
    pub block_devices: Vec<EmbeddedVolume>,
    /// `default` / `dedicated` / `host` (Placement.Tenancy).
    pub tenancy: Option<String>,
    pub placement_group: Option<String>,
    /// (cores, threads per core).
    pub cpu_options: Option<(i32, i32)>,
    /// `spot` / `scheduled` / `capacity-block`; None is on-demand.
    pub lifecycle: Option<String>,
    pub spot_request_id: Option<String>,
    pub capacity_reservation_id: Option<String>,
    pub metadata: Option<InstanceMetadata>,
}

/// The instance's IMDS settings (`MetadataOptions`) — `http_tokens =
/// required` is IMDSv2-only, the hardening most audits ask about first.
#[derive(Debug, Clone, Default)]
pub struct InstanceMetadata {
    pub http_tokens: Option<String>,
    pub http_endpoint: Option<String>,
    pub hop_limit: Option<i32>,
    pub instance_metadata_tags: Option<String>,
}

impl Ec2Instance {
    pub fn from_sdk(instance: &aws_sdk_ec2::types::Instance) -> Self {
        let instance_id = instance.instance_id().unwrap_or("unknown").to_string();

        let instance_type = instance
            .instance_type()
            .map(|t| t.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());

        let state = instance
            .state()
            .and_then(|s| s.name())
            .map(|n| n.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());

        let public_ip = instance.public_ip_address().map(|ip| ip.to_string());

        let private_ip = instance.private_ip_address().map(|ip| ip.to_string());

        let launch_time = instance
            .launch_time()
            .and_then(|t| {
                t.fmt(aws_sdk_ec2::primitives::DateTimeFormat::DateTime)
                    .ok()
            })
            .map(|s| s.to_string());

        let availability_zone = instance
            .placement()
            .and_then(|p| p.availability_zone())
            .map(|az| az.to_string());

        let vpc_id = instance.vpc_id().map(|id| id.to_string());

        let subnet_id = instance.subnet_id().map(|id| id.to_string());

        let ami_id = instance.image_id().map(|s| s.to_string());
        let key_name = instance.key_name().map(|s| s.to_string());
        let architecture = instance.architecture().map(|a| a.as_str().to_string());
        let platform = instance.platform().map(|p| p.as_str().to_string());
        let platform_details = instance.platform_details().filter(|s| !s.is_empty()).map(|s| s.to_string());
        let monitoring_state = instance
            .monitoring()
            .and_then(|m| m.state())
            .map(|s| s.as_str().to_string());
        let iam_profile_arn = instance
            .iam_instance_profile()
            .and_then(|p| p.arn())
            .map(|s| s.to_string());
        let root_device_name = instance.root_device_name().map(|s| s.to_string());
        let root_device_type = instance
            .root_device_type()
            .map(|t| t.as_str().to_string());

        let security_groups: Vec<(String, String)> = instance
            .security_groups()
            .iter()
            .map(|sg| {
                (
                    sg.group_id().unwrap_or("").to_string(),
                    sg.group_name().unwrap_or("").to_string(),
                )
            })
            .collect();

        let network_interfaces: Vec<EmbeddedNic> = instance
            .network_interfaces()
            .iter()
            .map(|ni| EmbeddedNic {
                interface_id: ni.network_interface_id().unwrap_or("").to_string(),
                description: ni.description().unwrap_or("").to_string(),
                status: ni
                    .status()
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_default(),
                private_ip: ni.private_ip_address().map(|s| s.to_string()),
                public_ip: ni
                    .association()
                    .and_then(|a| a.public_ip())
                    .map(|s| s.to_string()),
                subnet_id: ni.subnet_id().map(|s| s.to_string()),
                vpc_id: ni.vpc_id().map(|s| s.to_string()),
                mac_address: ni.mac_address().map(|s| s.to_string()),
                security_groups: ni
                    .groups()
                    .iter()
                    .map(|g| {
                        (
                            g.group_id().unwrap_or("").to_string(),
                            g.group_name().unwrap_or("").to_string(),
                        )
                    })
                    .collect(),
            })
            .collect();

        let root_dev = root_device_name.as_deref().unwrap_or("");
        let block_devices: Vec<EmbeddedVolume> = instance
            .block_device_mappings()
            .iter()
            .map(|bdm| EmbeddedVolume {
                is_root: bdm.device_name().unwrap_or("") == root_dev,
                device_name: bdm.device_name().unwrap_or("").to_string(),
                volume_id: bdm
                    .ebs()
                    .and_then(|e| e.volume_id())
                    .unwrap_or("")
                    .to_string(),
                status: bdm
                    .ebs()
                    .and_then(|e| e.status())
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_default(),
                delete_on_termination: bdm
                    .ebs()
                    .and_then(|e| e.delete_on_termination())
                    .unwrap_or(false),
            })
            .collect();

        let tenancy = instance
            .placement()
            .and_then(|p| p.tenancy())
            .map(|t| t.as_str().to_string());
        let placement_group = instance
            .placement()
            .and_then(|p| p.group_name())
            .filter(|g| !g.is_empty())
            .map(|g| g.to_string());
        let cpu_options = instance
            .cpu_options()
            .and_then(|c| Some((c.core_count()?, c.threads_per_core()?)));
        let lifecycle = instance.instance_lifecycle().map(|l| l.as_str().to_string());
        let spot_request_id = instance.spot_instance_request_id().map(|s| s.to_string());
        let capacity_reservation_id = instance.capacity_reservation_id().map(|s| s.to_string());
        let metadata = instance.metadata_options().map(|m| InstanceMetadata {
            http_tokens: m.http_tokens().map(|t| t.as_str().to_string()),
            http_endpoint: m.http_endpoint().map(|t| t.as_str().to_string()),
            hop_limit: m.http_put_response_hop_limit(),
            instance_metadata_tags: m.instance_metadata_tags().map(|t| t.as_str().to_string()),
        });

        // Parse tags
        let mut tags = HashMap::new();
        for tag in instance.tags() {
            if let (Some(key), Some(value)) = (tag.key(), tag.value()) {
                tags.insert(key.to_string(), value.to_string());
            }
        }

        Self {
            instance_id,
            instance_type,
            state,
            public_ip,
            private_ip,
            tags,
            launch_time,
            availability_zone,
            vpc_id,
            subnet_id,
            cost: None,
            ami_id,
            key_name,
            architecture,
            platform,
            platform_details,
            monitoring_state,
            iam_profile_arn,
            root_device_name,
            root_device_type,
            security_groups,
            network_interfaces,
            block_devices,
            tenancy,
            placement_group,
            cpu_options,
            lifecycle,
            spot_request_id,
            capacity_reservation_id,
            metadata,
        }
    }
}

crate::sections! {
    pub enum Ec2InstanceDetailSection,
    pub static EC2_INSTANCE_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_ec2_overview_load,
        Security "Security" => crate::app::App::trigger_ec2_instance_profile_roles_load,
        Networking "Networking",
        LoadBalancing "Load Balancing" => crate::app::App::trigger_ec2_instance_lb_load,
        Storage "Storage",
        UserData "User Data" => crate::app::App::trigger_ec2_instance_user_data_load,
        Console "Console" => crate::app::App::trigger_ec2_instance_console_load,
        Tags "Tags",
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
    ]
}

/// The OS family an EC2 platform label belongs to: everything AWS bills as
/// non-Windows is a Linux distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsFamily {
    Windows,
    Linux,
}

impl OsFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            OsFamily::Windows => "Windows",
            OsFamily::Linux => "Linux",
        }
    }
}

impl Ec2Instance {
    /// `None` only when AWS returned neither field (an emulator, a very old
    /// response): no guess.
    pub fn os_family(&self) -> Option<OsFamily> {
        let windows = self.platform.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("windows"))
            || self.platform_details.as_deref().is_some_and(|d| d.starts_with("Windows"));
        if windows {
            Some(OsFamily::Windows)
        } else {
            self.platform_details.as_ref().map(|_| OsFamily::Linux)
        }
    }

    /// The short OS label the list shows beside the instance type: the
    /// family, or the distribution when AWS names one.
    pub fn os_label(&self) -> Option<String> {
        let family = self.os_family()?;
        let d = self.platform_details.as_deref().unwrap_or("");
        Some(
            match d {
                "" | "Linux/UNIX" | "Windows" => family.as_str(),
                d if d.starts_with("Red Hat") => "RHEL",
                d if d.starts_with("SUSE") => "SUSE",
                d if d.starts_with("Ubuntu Pro") => "Ubuntu Pro",
                d if d.starts_with("Windows with SQL Server") => "Windows + SQL",
                d if d.starts_with("Linux with SQL Server") => "Linux + SQL",
                d => d,
            }
            .to_string(),
        )
    }
}

impl Resource for Ec2Instance {
    fn list_summary(&self) -> Option<String> {
        if self.instance_type.is_empty() {
            return None;
        }
        let summary = match self.os_label() {
            Some(os) => format!("{} · {os}", self.instance_type),
            None => self.instance_type.clone(),
        };
        Some(crate::aws::resource::summary_with_id(self, &summary))
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.subnet_id { r("Subnet", x); }
        if let Some(x) = &self.vpc_id { r("VPC", x); }
        if let Some(x) = &self.iam_profile_arn { r("IAM Instance Profile", x); }
        if let Some(x) = &self.ami_id { r("AMI", x); }
        if let Some(x) = &self.key_name { r("Key Pair", x); }
        for nic in &self.network_interfaces {
            r("Network Interface", &nic.interface_id);
            if let Some(x) = &nic.subnet_id { r("Subnet", x); }
            for (id, _) in &nic.security_groups { r("Security Group", id); }
        }
        for bd in &self.block_devices { r("Volume", &bd.volume_id); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.security_groups.iter().map(|(id, _)| id.clone()).collect()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&EC2_INSTANCE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-instances --instance-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn cli_actions(&self) -> Vec<crate::aws::cli_actions::CliAction> {
        use crate::aws::cli_actions::{CliAction, CliTier};
        use crate::aws::resource::shell_quote;
        let id = self.id();
        vec![
            // Same text as `cli_command`, declared batchable so a visual
            // selection describes every selected instance at once.
            CliAction::batchable(
                CliTier::Inspect,
                "describe-instances",
                "aws ec2 describe-instances --instance-ids",
                id,
                "",
            ),
            CliAction::new(
                CliTier::Inspect,
                "get-console-output",
                format!(
                    "aws ec2 get-console-output --instance-id {} --latest --output text",
                    shell_quote(id)
                ),
            ),
            CliAction::new(
                CliTier::Connect,
                "ssm start-session",
                format!("aws ssm start-session --target {}", shell_quote(id)),
            )
            .with_note("needs the SSM agent + Session Manager plugin"),
            CliAction::batchable(
                CliTier::Change,
                "start-instances",
                "aws ec2 start-instances --instance-ids",
                id,
                "",
            ),
            CliAction::batchable(
                CliTier::Change,
                "stop-instances",
                "aws ec2 stop-instances --instance-ids",
                id,
                "",
            ),
            CliAction::batchable(
                CliTier::Change,
                "reboot-instances",
                "aws ec2 reboot-instances --instance-ids",
                id,
                "",
            ),
        ]
    }

    fn id(&self) -> &str {
        &self.instance_id
    }

    fn name(&self) -> &str {
        self.tags
            .get("Name")
            .map(|s| s.as_str())
            .unwrap_or(&self.instance_id)
    }

    fn resource_type(&self) -> &str {
        "EC2 Instance"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "running" => ResourceState::Running,
            "stopped" => ResourceState::Stopped,
            "pending" => ResourceState::Pending,
            "stopping" => ResourceState::Pending,
            "shutting-down" => ResourceState::Deleting,
            "terminated" => ResourceState::Terminated,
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
        // Include all searchable fields for EC2 instances
        let mut search_parts = vec![
            self.instance_id.clone(),
            self.name().to_string(),
            self.instance_type.clone(),
            self.state.clone(),
        ];

        if let Some(public_ip) = &self.public_ip {
            search_parts.push(public_ip.clone());
        }

        if let Some(private_ip) = &self.private_ip {
            search_parts.push(private_ip.clone());
        }

        if let Some(az) = &self.availability_zone {
            search_parts.push(az.clone());
        }

        if let Some(vpc_id) = &self.vpc_id {
            search_parts.push(vpc_id.clone());
        }

        if let Some(subnet_id) = &self.subnet_id {
            search_parts.push(subnet_id.clone());
        }

        // The OS: the family word (so "linux" finds Ubuntu Pro too) and
        // AWS's own label (so "sql", "rhel", "suse" find theirs).
        // Lowercase too: the matcher scores an exact-case hit higher, and
        // queries are typed lowercase — "linux" should rank a Linux box
        // above a tag that happens to spell it out.
        if let Some(family) = self.os_family() {
            search_parts.push(family.as_str().to_ascii_lowercase());
            search_parts.push(family.as_str().to_string());
        }
        if let Some(d) = &self.platform_details {
            search_parts.push(d.clone());
        }
        if let Some(label) = self.os_label() {
            search_parts.push(label);
        }

        // Add tags
        for (k, v) in &self.tags {
            search_parts.push(format!("{}:{}", k, v));
        }

        search_parts.join(" ")
    }

    fn estimated_monthly_cost(&self) -> Option<f64> {
        self.cost
    }

    fn cost_trend(&self) -> Option<&str> {
        // Trend will be calculated separately in the UI layer
        // For now, return None
        None
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut details = vec![
            ("Instance ID".to_string(), self.instance_id.clone()),
            ("Type".to_string(), self.instance_type.clone()),
            ("State".to_string(), self.state.clone()),
        ];
        if let Some(p) = self.platform_details.clone().or_else(|| self.os_family().map(|f| f.as_str().to_string())) {
            details.push(("Platform".to_string(), p));
        }

        if let Some(az) = &self.availability_zone {
            details.push(("Availability Zone".to_string(), az.clone()));
        }

        if let Some(launch) = &self.launch_time {
            details.push(("Launch Time".to_string(), launch.clone()));
        }

        if let Some(ip) = &self.public_ip {
            details.push(("Public IP".to_string(), ip.clone()));
        }

        if let Some(ip) = &self.private_ip {
            details.push(("Private IP".to_string(), ip.clone()));
        }

        // Add cost information if available
        if let Some(cost) = self.cost {
            details.push((
                "Estimated Monthly Cost".to_string(),
                format!("${:.2}", cost),
            ));
        }

        // Tags are handled separately by the UI via the tags() method
        // Don't include them in details to avoid duplication

        details
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#Instances:instanceId={}",
            self.instance_id
        ))
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

// ── Security Group ────────────────────────────────────────────────────────────

/// A single, flattened security-group rule: one (protocol, port-range, source)
/// triple. AWS groups rules by protocol+port with multiple sources, so each
/// CIDR / SG reference / prefix-list of an `IpPermission` becomes its own rule.
#[derive(Clone, Debug)]
pub struct SgRule {
    pub protocol: String,             // "All" / "TCP" / "UDP" / "ICMP" / proto num
    pub ports: String,                // "443" / "80-443" / "All"
    pub source: String,               // CIDR, sg-id, or pl-id
    pub source_label: Option<String>, // SG name when the source is an SG reference
    pub description: Option<String>,
}

impl SgRule {
    /// Source is the whole internet (`0.0.0.0/0` or `::/0`).
    pub fn is_world(&self) -> bool {
        self.source == "0.0.0.0/0" || self.source == "::/0"
    }
}

/// A group with any inbound rule open to the world is the one thing a
/// security-group list should make obvious, so it gets a state: red `●`,
/// labelled `open to world` — `F` filters to exactly those, and `z`'s state
/// sort floats them to the top. Everything else stays `stateless()`.
/// Outbound-to-anywhere is the AWS default and deliberately not flagged.
pub const SG_OPEN_TO_WORLD: &str = "open to world";

/// List-level state of a group with no network interface (see
/// `fetch_attached_group_ids`). Not "safe to delete" — the Used By section
/// says why.
pub const SG_UNUSED: &str = "unused";

/// Open-to-world wins over unused: the rule is the risk the moment anything
/// attaches the group, so it stays the red row.
pub fn sg_exposure_state(inbound: &[SgRule], unused: bool) -> ResourceState {
    if inbound.iter().any(SgRule::is_world) {
        ResourceState::Unavailable
    } else if unused {
        ResourceState::Idle
    } else {
        ResourceState::stateless()
    }
}

pub fn sg_exposure_label(inbound: &[SgRule], unused: bool) -> String {
    if inbound.iter().any(SgRule::is_world) {
        SG_OPEN_TO_WORLD.to_string()
    } else if unused {
        SG_UNUSED.to_string()
    } else {
        String::new()
    }
}

/// Every security group id attached to a network interface in the region —
/// one paginated `DescribeNetworkInterfaces`. A group missing from the set
/// has no ENI. All-or-nothing: a failed page returns the error, since a
/// partial set would mark attached groups unused.
pub async fn fetch_attached_group_ids(
    client: &aws_sdk_ec2::Client,
) -> std::result::Result<std::collections::HashSet<String>, String> {
    let mut ids = std::collections::HashSet::new();
    let mut pages = client.describe_network_interfaces().into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        for eni in page.network_interfaces() {
            add_eni_group_ids(&mut ids, eni);
        }
    }
    Ok(ids)
}

pub(crate) fn add_eni_group_ids(
    ids: &mut std::collections::HashSet<String>,
    eni: &aws_sdk_ec2::types::NetworkInterface,
) {
    ids.extend(eni.groups().iter().filter_map(|g| g.group_id()).map(str::to_string));
}

/// Unused = attached to no network interface. The VPC's `default` group is
/// never flagged: it can't be deleted, so the label would be noise.
pub fn sg_is_unused(group_name: &str, group_id: &str, attached: &std::collections::HashSet<String>) -> bool {
    group_name != "default" && !attached.contains(group_id)
}

/// Flatten a list of `IpPermission`s into individual rules, preserving CIDRs,
/// IPv6 ranges, referenced security groups (with name), prefix lists, and
/// per-source descriptions.
pub fn parse_sg_rules(perms: &[aws_sdk_ec2::types::IpPermission]) -> Vec<SgRule> {
    let mut rules = Vec::new();
    for p in perms {
        let proto_raw = p.ip_protocol().unwrap_or("-1");
        let protocol = if proto_raw == "-1" {
            "All".to_string()
        } else {
            proto_raw.to_uppercase()
        };
        let ports = format_port_range(p.from_port(), p.to_port(), proto_raw);

        let mut push = |source: String, label: Option<String>, desc: Option<&str>| {
            rules.push(SgRule {
                protocol: protocol.clone(),
                ports: ports.clone(),
                source,
                source_label: label,
                description: desc.filter(|d| !d.is_empty()).map(|d| d.to_string()),
            });
        };

        for r in p.ip_ranges() {
            if let Some(cidr) = r.cidr_ip() {
                push(cidr.to_string(), None, r.description());
            }
        }
        for r in p.ipv6_ranges() {
            if let Some(cidr) = r.cidr_ipv6() {
                push(cidr.to_string(), None, r.description());
            }
        }
        for g in p.user_id_group_pairs() {
            let id = g.group_id().unwrap_or("sg-?").to_string();
            push(
                id,
                g.group_name().map(|s| s.to_string()),
                g.description(),
            );
        }
        for pl in p.prefix_list_ids() {
            if let Some(plid) = pl.prefix_list_id() {
                push(plid.to_string(), None, pl.description());
            }
        }
    }
    rules
}

/// Entries shown under a prefix-list rule before collapsing to a count —
/// AWS-managed lists (CloudFront origin-facing, S3) run to hundreds.
pub const PL_PREVIEW_ENTRIES: usize = 8;
/// Distinct prefix lists expanded per security group (one fetch each).
pub const MAX_SG_PREFIX_LISTS: usize = 10;

/// The distinct `pl-` ids a group's rules reference, in rule order, capped.
pub fn sg_prefix_list_ids(rules: &[&[SgRule]]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in rules.iter().flat_map(|r| r.iter()) {
        if r.source.starts_with("pl-") && !out.contains(&r.source) {
            out.push(r.source.clone());
        }
    }
    out.truncate(MAX_SG_PREFIX_LISTS);
    out
}

/// Prefix-list entries for the rule rows, by `pl-` id (`LazyStore::pl_entries`,
/// shared with the VPC prefix-list pane).
pub type PlEntries = crate::lazy::LazyMap<Vec<(String, String)>>;

/// Render a set of SG rules as detail rows under a group header, e.g.
/// `Inbound (2 rules)` then `  TCP 443    0.0.0.0/0`, with each rule's
/// description (if any) appended after a tab as a muted inline note.
pub fn sg_rule_rows(label: &str, rules: &[SgRule]) -> Vec<(String, String)> {
    sg_rule_rows_expanded(label, rules, None)
}

/// `Inbound (3 rules)`: the group header over a rule table.
pub fn sg_rules_header(label: &str, n: usize) -> String {
    format!("{label} ({n} rule{})", if n == 1 { "" } else { "s" })
}

/// One rule as a fixed-width table line.
pub fn sg_rule_line(r: &SgRule) -> String {
    // A plain content line (key starts with a space, empty value) so it
    // renders as a fixed-width table rather than a key/value pair. Source
    // goes last so a long IPv6 CIDR or sg-id+name can't break the columns.
    let source = match &r.source_label {
        Some(name) if !name.is_empty() => format!("{} ({})", r.source, name),
        _ => r.source.clone(),
    };
    let rule = format!("  {:<5}  {:<11}  →  {}", r.protocol, r.ports, source);
    // Attach the per-rule description (e.g. "my home ip") to the same line
    // after a tab; `style_detail_row` renders the trailing part as a muted
    // note so it reads as an annotation on the rule, not another data column.
    match &r.description {
        Some(desc) => format!("{rule}\t{desc}"),
        None => rule,
    }
}

/// [`sg_rule_rows`], with each prefix-list rule followed by the CIDRs it
/// stands for — a `pl-` id alone doesn't say what the rule allows. The
/// first [`PL_PREVIEW_ENTRIES`] are listed; past that, a count.
pub fn sg_rule_rows_expanded(
    label: &str,
    rules: &[SgRule],
    pl_entries: Option<&PlEntries>,
) -> Vec<(String, String)> {
    let mut rows = vec![(sg_rules_header(label, rules.len()), String::new()), (String::new(), String::new())];

    if rules.is_empty() {
        rows.push((format!("  No {} rules", label.to_lowercase()), String::new()));
        return rows;
    }

    // Plain content lines (key starts with a space, empty value) so they render
    // as a fixed-width table rather than key/value pairs. Source goes last so a
    // long IPv6 CIDR or sg-id+name can't break column alignment.
    for r in rules {
        rows.push((sg_rule_line(r), String::new()));
        if let (Some(map), true) = (pl_entries, r.source.starts_with("pl-")) {
            rows.extend(pl_entry_rows(map.get(&r.source)));
        }
    }
    rows
}

/// The indented CIDR lines under one prefix-list rule.
fn pl_entry_rows(state: Option<&crate::lazy::Lazy<Vec<(String, String)>>>) -> Vec<(String, String)> {
    use crate::lazy::Lazy;
    const INDENT: &str = "                       ";
    let line = |s: String| (format!("{INDENT}{s}"), String::new());
    match state {
        None | Some(Lazy::Loading) => vec![line("Loading entries…".to_string())],
        Some(Lazy::Error(e)) => vec![line(format!("⚠ entries unavailable: {e}"))],
        Some(Lazy::Loaded(entries)) if entries.is_empty() => vec![line("· empty prefix list".to_string())],
        Some(Lazy::Loaded(entries)) => {
            let mut out: Vec<(String, String)> = entries
                .iter()
                .take(PL_PREVIEW_ENTRIES)
                .map(|(cidr, desc)| {
                    if desc.is_empty() {
                        line(cidr.clone())
                    } else {
                        line(format!("{cidr}\t{desc}"))
                    }
                })
                .collect();
            if entries.len() > PL_PREVIEW_ENTRIES {
                out.push(line(format!(
                    "· … {} more ({} total) — press ⏎ on the rule to open the list",
                    entries.len() - PL_PREVIEW_ENTRIES,
                    entries.len()
                )));
            }
            out
        }
    }
}

#[derive(Clone, Debug)]
pub struct SecurityGroup {
    pub group_id: String,
    pub group_name: String,
    pub description: String,
    pub vpc_id: Option<String>,
    pub inbound_rules: Vec<SgRule>,
    pub outbound_rules: Vec<SgRule>,
    pub tags: HashMap<String, String>,
    /// The owning account — differs from the session's for a group shared
    /// into this VPC (RAM) or referenced across a peering.
    pub owner_id: Option<String>,
    /// No network interface carries it — set by the list load
    /// (`sg_is_unused`); false when the ENI scan didn't complete.
    pub unused: bool,
}

impl SecurityGroup {
    pub fn from_sdk(sg: &aws_sdk_ec2::types::SecurityGroup) -> Self {
        let group_id = sg.group_id().unwrap_or("unknown").to_string();
        let group_name = sg.group_name().unwrap_or("unknown").to_string();
        let description = sg.description().unwrap_or("").to_string();
        let vpc_id = sg.vpc_id().map(|s| s.to_string());
        let owner_id = sg.owner_id().map(|s| s.to_string());

        let mut tags = HashMap::new();
        for tag in sg.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        Self {
            owner_id,
            group_id,
            group_name,
            description,
            vpc_id,
            inbound_rules: parse_sg_rules(sg.ip_permissions()),
            outbound_rules: parse_sg_rules(sg.ip_permissions_egress()),
            tags,
            unused: false,
        }
    }
}

/// What the security group pane reads, borrowed from either group type
/// (`ec2::SecurityGroup` on the EC2 tab, `vpc::VpcSecurityGroup` on the
/// VPC tab) so both render through one header and one set of sections.
pub struct SgView<'a> {
    pub name: &'a str,
    pub group_id: &'a str,
    pub group_name: &'a str,
    pub description: &'a str,
    pub vpc_id: Option<&'a str>,
    pub owner_id: Option<&'a str>,
    pub inbound: &'a [SgRule],
    pub outbound: &'a [SgRule],
    pub tags: &'a HashMap<String, String>,
}

impl SecurityGroup {
    pub fn view(&self) -> SgView<'_> {
        SgView {
            name: self.name(),
            group_id: &self.group_id,
            group_name: &self.group_name,
            description: &self.description,
            vpc_id: self.vpc_id.as_deref(),
            owner_id: self.owner_id.as_deref(),
            inbound: &self.inbound_rules,
            outbound: &self.outbound_rules,
            tags: &self.tags,
        }
    }
}

crate::sections! {
    pub enum SecurityGroupDetailSection,
    pub static SECURITY_GROUP_SECTIONS = [
        // The ENI count is the one fact here that needs a fetch.
        Overview "Overview" => crate::app::App::trigger_sg_enis_load,
        Inbound "Inbound" => crate::app::App::trigger_sg_prefix_lists_load,
        Outbound "Outbound" => crate::app::App::trigger_sg_prefix_lists_load,
        UsedBy "Used By" => crate::app::App::trigger_sg_enis_load,
        Tags "Tags",
    ]
}

impl Resource for SecurityGroup {
    fn owner_account(&self) -> Option<&str> {
        self.owner_id.as_deref()
    }
    fn security_group_ids(&self) -> Vec<String> {
        vec![self.group_id.clone()]
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&SECURITY_GROUP_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-security-groups --group-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.group_id
    }

    fn name(&self) -> &str {
        self.tags
            .get("Name")
            .map(|s| s.as_str())
            .unwrap_or(&self.group_name)
    }

    fn resource_type(&self) -> &str {
        "Security Group"
    }

    fn state(&self) -> ResourceState {
        sg_exposure_state(&self.inbound_rules, self.unused)
    }

    fn state_label(&self) -> String {
        sg_exposure_label(&self.inbound_rules, self.unused)
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![
            self.group_id.clone(),
            self.group_name.clone(),
            self.description.clone(),
        ];
        if let Some(vpc) = &self.vpc_id {
            parts.push(vpc.clone());
        }
        if self.inbound_rules.iter().any(SgRule::is_world) {
            parts.push(SG_OPEN_TO_WORLD.to_string());
        }
        if self.unused {
            parts.push(SG_UNUSED.to_string());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut details = vec![
            ("Group ID".to_string(), self.group_id.clone()),
            ("Group Name".to_string(), self.group_name.clone()),
            ("Description".to_string(), self.description.clone()),
        ];
        if let Some(vpc) = &self.vpc_id {
            details.push(("VPC ID".to_string(), vpc.clone()));
        }
        if let Some(owner) = &self.owner_id {
            details.push(("Owner".to_string(), owner.clone()));
        }
        details.push(("".to_string(), "".to_string()));
        details.extend(sg_rule_rows("Inbound", &self.inbound_rules));
        details.push(("".to_string(), "".to_string()));
        details.extend(sg_rule_rows("Outbound", &self.outbound_rules));
        details
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#SecurityGroup:groupId={}",
            self.group_id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

// ── EBS Volume ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct EbsVolume {
    pub volume_id: String,
    pub size_gb: i32,
    pub volume_type: String,
    pub state: String,
    pub availability_zone: String,
    pub encrypted: bool,
    pub iops: Option<i32>,
    pub throughput: Option<i32>,
    pub snapshot_id: Option<String>,
    pub attached_instance_id: Option<String>,
    pub kms_key_id: Option<String>,
    pub create_time: String,
    pub multi_attach: bool,
    pub attachments: Vec<EbsAttachment>,
    pub tags: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct EbsAttachment {
    pub instance_id: String,
    pub device: String,
    pub state: String,
    pub delete_on_termination: bool,
}

impl EbsVolume {
    pub fn from_sdk(vol: &aws_sdk_ec2::types::Volume) -> Self {
        let volume_id = vol.volume_id().unwrap_or("unknown").to_string();
        let size_gb = vol.size().unwrap_or(0);
        let volume_type = vol
            .volume_type()
            .map(|t| t.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let state = vol
            .state()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let availability_zone = vol.availability_zone().unwrap_or("unknown").to_string();
        let encrypted = vol.encrypted().unwrap_or(false);
        let iops = vol.iops();
        let throughput = vol.throughput();
        let snapshot_id = vol.snapshot_id().filter(|s| !s.is_empty()).map(|s| s.to_string());
        let attachments: Vec<EbsAttachment> = vol
            .attachments()
            .iter()
            .map(|a| EbsAttachment {
                instance_id: a.instance_id().unwrap_or_default().to_string(),
                device: a.device().unwrap_or_default().to_string(),
                state: a
                    .state()
                    .map(|s| s.as_str().to_string())
                    .unwrap_or_default(),
                delete_on_termination: a.delete_on_termination().unwrap_or(false),
            })
            .collect();
        let attached_instance_id = attachments.first().map(|a| a.instance_id.clone());

        let mut tags = HashMap::new();
        for tag in vol.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        Self {
            volume_id,
            size_gb,
            volume_type,
            state,
            availability_zone,
            encrypted,
            iops,
            throughput,
            snapshot_id,
            attached_instance_id,
            kms_key_id: vol.kms_key_id().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            create_time: vol
                .create_time()
                .map(|t| t.to_string())
                .unwrap_or_default(),
            multi_attach: vol.multi_attach_enabled().unwrap_or(false),
            attachments,
            tags,
        }
    }
}

crate::sections! {
    pub enum EbsVolumeDetailSection,
    pub static EBS_VOLUME_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_ebs_modification_load,
        Attachments "Attachments",
        Snapshots "Snapshots" => crate::app::App::trigger_ebs_snapshots_load,
        Tags "Tags",
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
    ]
}

impl Resource for EbsVolume {
    fn references(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.attached_instance_id { r("Attached Instance", x); }
        for a in &self.attachments { r("Attached Instance", &a.instance_id); }
        if let Some(x) = &self.kms_key_id { r("KMS Key", x); }
        if let Some(x) = &self.snapshot_id { r("Snapshot", x); }
        v
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&EBS_VOLUME_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-volumes --volume-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.volume_id
    }

    fn name(&self) -> &str {
        self.tags
            .get("Name")
            .map(|s| s.as_str())
            .unwrap_or(&self.volume_id)
    }

    fn resource_type(&self) -> &str {
        "EBS Volume"
    }

    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "available" => ResourceState::Available,
            "in-use" => ResourceState::Running,
            "creating" => ResourceState::Pending,
            "deleting" | "deleted" => ResourceState::Deleting,
            "error" => ResourceState::Unknown("error".to_string()),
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
        let mut parts = vec![
            self.volume_id.clone(),
            self.name().to_string(),
            self.volume_type.clone(),
            self.state.clone(),
            self.availability_zone.clone(),
            format!("{}GiB", self.size_gb),
        ];
        if let Some(inst) = &self.attached_instance_id {
            parts.push(inst.clone());
        }
        if let Some(snap) = &self.snapshot_id {
            parts.push(snap.clone());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut details = vec![
            ("Volume ID".to_string(), self.volume_id.clone()),
            ("Size".to_string(), format!("{} GiB", self.size_gb)),
            ("Type".to_string(), self.volume_type.clone()),
            ("State".to_string(), self.state.clone()),
            ("Availability Zone".to_string(), self.availability_zone.clone()),
            ("Encrypted".to_string(), if self.encrypted { "Yes" } else { "No" }.to_string()),
        ];
        if let Some(iops) = self.iops {
            details.push(("IOPS".to_string(), iops.to_string()));
        }
        if let Some(tp) = self.throughput {
            details.push(("Throughput".to_string(), format!("{} MiB/s", tp)));
        }
        if let Some(snap) = &self.snapshot_id {
            details.push(("Snapshot".to_string(), snap.clone()));
        }
        if let Some(inst) = &self.attached_instance_id {
            details.push(("Attached To".to_string(), inst.clone()));
        }
        details
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#VolumeDetails:volumeId={}",
            self.volume_id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

// ── Network Interface ─────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct NetworkInterface {
    pub interface_id: String,
    pub description: String,
    pub interface_type: String,
    /// Primary private IPv4 — the list-row summary IP.
    pub private_ip: Option<String>,
    pub public_ip: Option<String>,
    /// Every private IPv4 on the interface: (ip, is_primary). Multi-IP ENIs
    /// (EKS nodes, secondary-IP setups) carry many — all searchable.
    pub private_ips: Vec<(String, bool)>,
    pub ipv6_addresses: Vec<String>,
    pub private_dns: Option<String>,
    pub subnet_id: Option<String>,
    pub vpc_id: Option<String>,
    pub availability_zone: Option<String>,
    pub status: String,
    pub attached_instance_id: Option<String>,
    pub attachment: Option<EniAttachment>,
    /// (group id, group name)
    pub security_groups: Vec<(String, String)>,
    pub owner_id: Option<String>,
    /// Who created the interface — managed-service ENIs carry the service's
    /// requester id (e.g. amazon-elb, the Lambda service principal).
    pub requester_id: Option<String>,
    pub requester_managed: bool,
    pub tags: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct EniAttachment {
    pub instance_id: Option<String>,
    /// "amazon-elb" / "amazon-aws" for managed-service attachments.
    pub instance_owner: Option<String>,
    pub device_index: Option<i32>,
    pub status: Option<String>,
    pub delete_on_termination: bool,
}

impl NetworkInterface {
    pub fn from_sdk(eni: &aws_sdk_ec2::types::NetworkInterface) -> Self {
        let interface_id = eni.network_interface_id().unwrap_or("unknown").to_string();
        let description = eni.description().unwrap_or("").to_string();
        let interface_type = eni
            .interface_type()
            .map(|t| t.as_str().to_string())
            .unwrap_or_else(|| "interface".to_string());
        let private_ip = eni.private_ip_address().map(|s| s.to_string());
        let public_ip = eni
            .association()
            .and_then(|a| a.public_ip())
            .map(|s| s.to_string());
        let private_ips: Vec<(String, bool)> = eni
            .private_ip_addresses()
            .iter()
            .filter_map(|p| {
                p.private_ip_address()
                    .map(|ip| (ip.to_string(), p.primary().unwrap_or(false)))
            })
            .collect();
        let ipv6_addresses: Vec<String> = eni
            .ipv6_addresses()
            .iter()
            .filter_map(|a| a.ipv6_address().map(|s| s.to_string()))
            .collect();
        let private_dns = eni
            .private_dns_name()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let subnet_id = eni.subnet_id().map(|s| s.to_string());
        let vpc_id = eni.vpc_id().map(|s| s.to_string());
        let availability_zone = eni.availability_zone().map(|s| s.to_string());
        let status = eni
            .status()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let attachment = eni.attachment().map(|a| EniAttachment {
            instance_id: a.instance_id().map(|s| s.to_string()),
            instance_owner: a.instance_owner_id().map(|s| s.to_string()),
            device_index: a.device_index(),
            status: a.status().map(|s| s.as_str().to_string()),
            delete_on_termination: a.delete_on_termination().unwrap_or(false),
        });
        let attached_instance_id = attachment
            .as_ref()
            .and_then(|a| a.instance_id.clone());
        let security_groups: Vec<(String, String)> = eni
            .groups()
            .iter()
            .map(|g| {
                (
                    g.group_id().unwrap_or_default().to_string(),
                    g.group_name().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let owner_id = eni.owner_id().map(|s| s.to_string());
        let requester_id = eni.requester_id().map(|s| s.to_string());
        let requester_managed = eni.requester_managed().unwrap_or(false);

        let mut tags = HashMap::new();
        for tag in eni.tag_set() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }

        Self {
            interface_id,
            description,
            interface_type,
            private_ip,
            public_ip,
            private_ips,
            ipv6_addresses,
            private_dns,
            subnet_id,
            vpc_id,
            availability_zone,
            status,
            attached_instance_id,
            attachment,
            security_groups,
            owner_id,
            requester_id,
            requester_managed,
            tags,
        }
    }
}

crate::sections! {
    pub enum EniDetailSection,
    pub static ENI_SECTIONS = [
        Overview "Overview",
        Addresses "Addresses",
        Attachment "Attachment",
        Tags "Tags",
    ]
}

impl Resource for NetworkInterface {
    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.subnet_id { r("Subnet", x); }
        if let Some(x) = &self.vpc_id { r("VPC", x); }
        if let Some(x) = &self.attached_instance_id { r("Attached Instance", x); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.security_groups.iter().map(|(id, _)| id.clone()).collect()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&ENI_SECTIONS)
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-network-interfaces --network-interface-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.interface_id
    }

    fn name(&self) -> &str {
        self.tags
            .get("Name")
            .map(|s| s.as_str())
            .unwrap_or(&self.interface_id)
    }

    fn resource_type(&self) -> &str {
        "Network Interface"
    }

    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "available" => ResourceState::Available,
            "in-use" => ResourceState::Running,
            "attaching" | "detaching" => ResourceState::Pending,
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
            self.interface_id.clone(),
            self.description.clone(),
            self.interface_type.clone(),
            self.status.clone(),
        ];
        // Every address — the ENI list is the reverse index for "whose IP
        // is this?", so secondaries and IPv6 must match too.
        if let Some(ip) = &self.private_ip {
            parts.push(ip.clone());
        }
        for (ip, _) in &self.private_ips {
            parts.push(ip.clone());
        }
        parts.extend(self.ipv6_addresses.iter().cloned());
        if let Some(ip) = &self.public_ip {
            parts.push(ip.clone());
        }
        if let Some(dns) = &self.private_dns {
            parts.push(dns.clone());
        }
        if let Some(sub) = &self.subnet_id {
            parts.push(sub.clone());
        }
        if let Some(vpc) = &self.vpc_id {
            parts.push(vpc.clone());
        }
        if let Some(z) = &self.availability_zone {
            parts.push(z.clone());
        }
        if let Some(inst) = &self.attached_instance_id {
            parts.push(inst.clone());
        }
        for (id, name) in &self.security_groups {
            parts.push(id.clone());
            parts.push(name.clone());
        }
        if let Some(r) = &self.requester_id {
            parts.push(r.clone());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut details = vec![
            ("Interface ID".to_string(), self.interface_id.clone()),
            ("Type".to_string(), self.interface_type.clone()),
            ("Status".to_string(), self.status.clone()),
        ];
        if !self.description.is_empty() {
            details.push(("Description".to_string(), self.description.clone()));
        }
        if let Some(ip) = &self.private_ip {
            details.push(("Private IP".to_string(), ip.clone()));
        }
        for (ip, primary) in &self.private_ips {
            if !primary {
                details.push(("Secondary IP".to_string(), ip.clone()));
            }
        }
        if let Some(ip) = &self.public_ip {
            details.push(("Public IP".to_string(), ip.clone()));
        }
        for a in &self.ipv6_addresses {
            details.push(("IPv6".to_string(), a.clone()));
        }
        if let Some(sub) = &self.subnet_id {
            details.push(("Subnet ID".to_string(), sub.clone()));
        }
        if let Some(vpc) = &self.vpc_id {
            details.push(("VPC ID".to_string(), vpc.clone()));
        }
        if let Some(z) = &self.availability_zone {
            details.push(("Availability Zone".to_string(), z.clone()));
        }
        for (id, _) in &self.security_groups {
            details.push(("Security Group".to_string(), id.clone()));
        }
        if let Some(inst) = &self.attached_instance_id {
            details.push(("Attached To".to_string(), inst.clone()));
        }
        details
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#NetworkInterface:networkInterfaceId={}",
            self.interface_id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

// ── EC2 metrics (CloudWatch) ──────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MetricsTimeRange {
    OneHour,
    SixHours,
    TwentyFourHours,
    SevenDays,
    /// The spec view's longest range only; the hand-built kinds' `[`/`]`
    /// never step onto it.
    ThirtyDays,
}

impl MetricsTimeRange {
    pub fn duration_secs(self) -> i64 {
        match self {
            Self::OneHour => 3_600,
            Self::SixHours => 21_600,
            Self::TwentyFourHours => 86_400,
            Self::SevenDays => 604_800,
            Self::ThirtyDays => 2_592_000,
        }
    }

    pub fn period_secs(self) -> i32 {
        match self {
            Self::OneHour => 60,
            Self::SixHours => 300,
            Self::TwentyFourHours => 3_600,
            Self::SevenDays => 3_600,
            Self::ThirtyDays => 3 * 3_600,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OneHour => "1h",
            Self::SixHours => "6h",
            Self::TwentyFourHours => "24h",
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
        }
    }

    pub fn start_label(self) -> &'static str {
        match self {
            Self::OneHour => "1h ago",
            Self::SixHours => "6h ago",
            Self::TwentyFourHours => "24h ago",
            Self::SevenDays => "7d ago",
            Self::ThirtyDays => "30d ago",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::OneHour => Self::SixHours,
            Self::SixHours => Self::TwentyFourHours,
            Self::TwentyFourHours => Self::SevenDays,
            Self::SevenDays | Self::ThirtyDays => Self::OneHour,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::OneHour => Self::SevenDays,
            Self::SixHours => Self::OneHour,
            Self::TwentyFourHours => Self::SixHours,
            Self::SevenDays => Self::TwentyFourHours,
            Self::ThirtyDays => Self::SevenDays,
        }
    }
}

// ── Security Group: lazy "used by" network interfaces ───────────────────────

#[derive(Clone, Debug)]
pub struct SgEni {
    pub eni_id: String,
    pub description: String,
    pub private_ip: String,
    pub attached_to: String, // instance id, or the interface type for AWS-managed ENIs
    pub status: String,
}

/// Fetch the network interfaces a security group is attached to (`group-id`
/// filter) — the "what would I break if I change this" view.
pub async fn fetch_sg_network_interfaces(
    client: Ec2Client,
    group_id: String,
) -> Result<Vec<SgEni>> {
    let mut out = Vec::new();
    let mut pager = client
        .describe_network_interfaces()
        .filters(
            aws_sdk_ec2::types::Filter::builder()
                .name("group-id")
                .values(&group_id)
                .build(),
        )
        .into_paginator()
        .items()
        .send();
    while let Some(result) = pager.next().await {
        match result {
            Ok(eni) => {
                let attached_to = eni
                    .attachment()
                    .and_then(|a| a.instance_id().map(|s| s.to_string()))
                    .or_else(|| eni.interface_type().map(|t| t.as_str().to_string()))
                    .unwrap_or_default();
                out.push(SgEni {
                    eni_id: eni.network_interface_id().unwrap_or_default().to_string(),
                    description: eni.description().unwrap_or_default().to_string(),
                    private_ip: eni.private_ip_address().unwrap_or_default().to_string(),
                    attached_to,
                    status: eni
                        .status()
                        .map(|s| s.as_str().to_string())
                        .unwrap_or_default(),
                });
            }
            Err(e) => return Err(crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))),
        }
    }
    Ok(out)
}

// ── EBS volume: lazy snapshots ──────────────────────────────────────────────

/// One EBS snapshot. Backs both the per-volume lazy Snapshots section on an EBS
/// volume (`fetch_volume_snapshots`, which leaves the extra Option fields None)
/// and the account-wide **Snapshots** sub-tab (`EbsSnapshot::from_sdk`, which
/// fills them).
#[derive(Clone, Debug)]
pub struct EbsSnapshot {
    pub snapshot_id: String,
    pub state: String,
    pub progress: String,
    pub started: String,
    pub size_gb: i32,
    pub description: String,
    pub volume_id: Option<String>,
    pub encrypted: bool,
    pub kms_key_id: Option<String>,
    pub owner_id: Option<String>,
    pub storage_tier: Option<String>,
    pub state_message: Option<String>,
    pub restore_expiry: Option<String>,
    /// Fast snapshot restore, `(AZ, state)` per AZ it's enabled (or
    /// enabling/optimizing/disabling) in — billed per AZ-hour. Filled from one
    /// `DescribeFastSnapshotRestores` per Snapshots load. `None` = not known:
    /// the call failed (or this snapshot wasn't joined), which must not read
    /// as "off" — it's a cost flag.
    pub fast_restore: Option<Vec<(String, String)>>,
    pub tags: HashMap<String, String>,
}

/// Fast snapshot restore state per snapshot, `snapshot id → [(AZ, state)]`.
/// One paginated call for the whole account; `disabled` entries (kept for a
/// while after disabling) are dropped since they no longer bill.
pub async fn fetch_fast_restore_map(
    client: &aws_sdk_ec2::Client,
) -> std::result::Result<HashMap<String, Vec<(String, String)>>, String> {
    let mut map: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_fast_snapshot_restores()
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        for item in resp.fast_snapshot_restores() {
            let state = item.state().map(|s| s.as_str().to_string()).unwrap_or_default();
            if state == "disabled" {
                continue;
            }
            if let (Some(id), Some(az)) = (item.snapshot_id(), item.availability_zone()) {
                map.entry(id.to_string()).or_default().push((az.to_string(), state));
            }
        }
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    for azs in map.values_mut() {
        azs.sort();
    }
    Ok(map)
}

impl EbsSnapshot {
    pub fn from_sdk(s: &aws_sdk_ec2::types::Snapshot) -> Self {
        let mut tags = HashMap::new();
        for tag in s.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }
        Self {
            snapshot_id: s.snapshot_id().unwrap_or_default().to_string(),
            state: s
                .state()
                .map(|st| st.as_str().to_string())
                .unwrap_or_default(),
            progress: s.progress().unwrap_or_default().to_string(),
            started: s.start_time().map(|t| t.to_string()).unwrap_or_default(),
            size_gb: s.volume_size().unwrap_or(0),
            description: s.description().unwrap_or_default().to_string(),
            volume_id: s
                .volume_id()
                .filter(|v| !v.is_empty() && *v != "vol-ffffffff")
                .map(|v| v.to_string()),
            encrypted: s.encrypted().unwrap_or(false),
            kms_key_id: s.kms_key_id().filter(|k| !k.is_empty()).map(|k| k.to_string()),
            owner_id: s.owner_id().filter(|o| !o.is_empty()).map(|o| o.to_string()),
            storage_tier: s.storage_tier().map(|t| t.as_str().to_string()),
            state_message: s
                .state_message()
                .filter(|m| !m.is_empty())
                .map(|m| m.to_string()),
            restore_expiry: s.restore_expiry_time().map(|t| t.to_string()),
            fast_restore: None,
            tags,
        }
    }
}

crate::sections! {
    pub enum SnapshotDetailSection,
    pub static EBS_SNAPSHOT_SECTIONS = [
        Overview "Overview",
        Tags "Tags",
    ]
}

impl Resource for EbsSnapshot {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&EBS_SNAPSHOT_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-snapshots --snapshot-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.snapshot_id
    }

    fn name(&self) -> &str {
        self.tags
            .get("Name")
            .map(|s| s.as_str())
            .unwrap_or(&self.snapshot_id)
    }

    fn resource_type(&self) -> &str {
        "EBS Snapshot"
    }

    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "completed" => ResourceState::Available,
            "pending" => ResourceState::Pending,
            "recoverable" => ResourceState::Stopped,
            "error" => ResourceState::Unknown("error".to_string()),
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
        let mut parts = vec![
            self.snapshot_id.clone(),
            self.name().to_string(),
            self.state.clone(),
            self.description.clone(),
            format!("{}GiB", self.size_gb),
        ];
        if let Some(v) = &self.volume_id {
            parts.push(v.clone());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut d = vec![
            ("Snapshot ID".to_string(), self.snapshot_id.clone()),
            ("State".to_string(), self.state.clone()),
            ("Progress".to_string(), self.progress.clone()),
            ("Size".to_string(), format!("{} GiB", self.size_gb)),
        ];
        if let Some(v) = &self.volume_id {
            d.push(("Volume".to_string(), v.clone()));
        }
        if !self.description.is_empty() {
            d.push(("Description".to_string(), self.description.clone()));
        }
        d
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#SnapshotDetails:snapshotId={}",
            self.snapshot_id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

/// Fetch the snapshots taken from a volume (`volume-id` filter), most recent
/// first.
pub async fn fetch_volume_snapshots(
    client: Ec2Client,
    volume_id: String,
) -> Result<Vec<EbsSnapshot>> {
    let mut out: Vec<(i64, EbsSnapshot)> = Vec::new();
    let mut pager = client
        .describe_snapshots()
        .filters(
            aws_sdk_ec2::types::Filter::builder()
                .name("volume-id")
                .values(&volume_id)
                .build(),
        )
        .into_paginator()
        .items()
        .send();
    while let Some(result) = pager.next().await {
        match result {
            Ok(s) => {
                let epoch = s.start_time().map(|t| t.secs()).unwrap_or(0);
                out.push((epoch, EbsSnapshot::from_sdk(&s)));
            }
            Err(e) => return Err(crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e))),
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    Ok(out.into_iter().map(|(_, s)| s).collect())
}

// ── AMI ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct AmiBlockDevice {
    pub device_name: String,
    pub snapshot_id: Option<String>,
    pub size_gb: i32,
    pub volume_type: String,
    pub delete_on_termination: bool,
}

#[derive(Clone, Debug)]
pub struct Ami {
    pub image_id: String,
    pub name: String,
    pub description: String,
    pub state: String,
    pub architecture: String,
    pub virtualization_type: String,
    pub root_device_type: String,
    pub root_device_name: String,
    pub hypervisor: String,
    pub ena_support: bool,
    pub creation_date: Option<String>,
    pub deprecation_time: Option<String>,
    pub public: bool,
    pub platform: Option<String>,
    pub block_devices: Vec<AmiBlockDevice>,
    pub tags: HashMap<String, String>,
}

impl Ami {
    pub fn from_sdk(img: &aws_sdk_ec2::types::Image) -> Self {
        let mut tags = HashMap::new();
        for tag in img.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }
        let block_devices: Vec<AmiBlockDevice> = img
            .block_device_mappings()
            .iter()
            .filter_map(|m| {
                let ebs = m.ebs()?;
                Some(AmiBlockDevice {
                    device_name: m.device_name().unwrap_or_default().to_string(),
                    snapshot_id: ebs
                        .snapshot_id()
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string()),
                    size_gb: ebs.volume_size().unwrap_or(0),
                    volume_type: ebs
                        .volume_type()
                        .map(|t| t.as_str().to_string())
                        .unwrap_or_default(),
                    delete_on_termination: ebs.delete_on_termination().unwrap_or(false),
                })
            })
            .collect();

        Self {
            image_id: img.image_id().unwrap_or("unknown").to_string(),
            name: img.name().unwrap_or_default().to_string(),
            description: img.description().unwrap_or_default().to_string(),
            state: img
                .state()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default(),
            architecture: img
                .architecture()
                .map(|a| a.as_str().to_string())
                .unwrap_or_default(),
            virtualization_type: img
                .virtualization_type()
                .map(|v| v.as_str().to_string())
                .unwrap_or_default(),
            root_device_type: img
                .root_device_type()
                .map(|t| t.as_str().to_string())
                .unwrap_or_default(),
            root_device_name: img.root_device_name().unwrap_or_default().to_string(),
            hypervisor: img
                .hypervisor()
                .map(|h| h.as_str().to_string())
                .unwrap_or_default(),
            ena_support: img.ena_support().unwrap_or(false),
            creation_date: img
                .creation_date()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            deprecation_time: img
                .deprecation_time()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            public: img.public().unwrap_or(false),
            platform: img
                .platform()
                .map(|p| p.as_str().to_string())
                .filter(|p| !p.is_empty()),
            block_devices,
            tags,
        }
    }
}

crate::sections! {
    pub enum AmiDetailSection,
    pub static AMI_SECTIONS = [
        Overview "Overview",
        BlockDevices "Block Devices",
        Permissions "Permissions" => crate::app::App::trigger_ami_permissions_load,
        Tags "Tags",
    ]
}

impl Resource for Ami {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&AMI_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-images --image-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.image_id
    }

    fn name(&self) -> &str {
        if !self.name.is_empty() {
            &self.name
        } else if let Some(n) = self.tags.get("Name") {
            n
        } else {
            &self.image_id
        }
    }

    fn resource_type(&self) -> &str {
        "AMI"
    }

    fn state(&self) -> ResourceState {
        match self.state.as_str() {
            "available" => ResourceState::Available,
            "pending" | "transient" => ResourceState::Pending,
            "failed" | "invalid" | "error" => ResourceState::Unknown("unavailable".to_string()),
            "deregistered" => ResourceState::Terminated,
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
        let mut parts = vec![
            self.image_id.clone(),
            self.name.clone(),
            self.description.clone(),
            self.state.clone(),
            self.architecture.clone(),
        ];
        if let Some(p) = &self.platform {
            parts.push(p.clone());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut d = vec![
            ("Image ID".to_string(), self.image_id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("State".to_string(), self.state.clone()),
            ("Architecture".to_string(), self.architecture.clone()),
        ];
        if let Some(c) = &self.creation_date {
            d.push(("Created".to_string(), c.clone()));
        }
        d
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#ImageDetails:imageId={}",
            self.image_id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

/// Resolve the launch permissions for an AMI via `DescribeImageAttribute`
/// (`LaunchPermission`): the account ids it is shared with, plus `"public"` if
/// shared with group=all.
pub async fn fetch_ami_launch_permissions(
    client: Ec2Client,
    image_id: String,
) -> Result<Vec<String>> {
    use aws_sdk_ec2::types::ImageAttributeName;
    let resp = client
        .describe_image_attribute()
        .image_id(&image_id)
        .attribute(ImageAttributeName::LaunchPermission)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut out = Vec::new();
    for perm in resp.launch_permissions() {
        if perm.group().is_some() {
            out.push("public".to_string());
        } else if let Some(uid) = perm.user_id() {
            out.push(uid.to_string());
        } else if let Some(org) = perm.organization_arn() {
            out.push(org.to_string());
        } else if let Some(ou) = perm.organizational_unit_arn() {
            out.push(ou.to_string());
        }
    }
    Ok(out)
}

// ── Launch Template ─────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct LaunchTemplate {
    pub id: String,
    pub name: String,
    pub default_version: i64,
    pub latest_version: i64,
    pub created_by: String,
    pub create_time: Option<String>,
    pub tags: HashMap<String, String>,
}

impl LaunchTemplate {
    pub fn from_sdk(lt: &aws_sdk_ec2::types::LaunchTemplate) -> Self {
        let mut tags = HashMap::new();
        for tag in lt.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }
        Self {
            id: lt.launch_template_id().unwrap_or("unknown").to_string(),
            name: lt.launch_template_name().unwrap_or_default().to_string(),
            default_version: lt.default_version_number().unwrap_or(0),
            latest_version: lt.latest_version_number().unwrap_or(0),
            created_by: lt.created_by().unwrap_or_default().to_string(),
            create_time: lt.create_time().map(|t| t.to_string()),
            tags,
        }
    }
}

crate::sections! {
    pub enum LaunchTemplateDetailSection,
    pub static LAUNCH_TEMPLATE_SECTIONS = [
        Overview "Overview",
        // Versions and Data both render from the lazy versions fetch.
        Versions "Versions" => crate::app::App::trigger_lt_versions_load,
        Data "Data" => crate::app::App::trigger_lt_versions_load,
        Tags "Tags",
    ]
}

impl Resource for LaunchTemplate {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&LAUNCH_TEMPLATE_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws ec2 describe-launch-templates --launch-template-ids {}",
            crate::aws::resource::shell_quote(self.id())
        ))
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        if !self.name.is_empty() {
            &self.name
        } else if let Some(n) = self.tags.get("Name") {
            n
        } else {
            &self.id
        }
    }

    fn resource_type(&self) -> &str {
        "Launch Template"
    }

    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![self.id.clone(), self.name.clone(), self.created_by.clone()];
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Template ID".to_string(), self.id.clone()),
            ("Name".to_string(), self.name.clone()),
            ("Default Version".to_string(), self.default_version.to_string()),
            ("Latest Version".to_string(), self.latest_version.to_string()),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#LaunchTemplateDetails:launchTemplateId={}",
            self.id
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

/// An Elastic IP address (`DescribeAddresses`). Unassociated EIPs still bill,
/// so they render with a yellow (Pending) state to make idle spend pop.
#[derive(Clone, Debug)]
pub struct ElasticIp {
    /// Allocation id for VPC EIPs (`eipalloc-…`); falls back to the public IP
    /// for the (rare) EC2-Classic address with no allocation.
    pub id: String,
    pub public_ip: String,
    pub allocation_id: Option<String>,
    pub association_id: Option<String>,
    pub instance_id: Option<String>,
    pub network_interface_id: Option<String>,
    pub private_ip: Option<String>,
    pub domain: String,
    pub public_ipv4_pool: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ElasticIp {
    pub fn from_sdk(a: &aws_sdk_ec2::types::Address) -> Self {
        let mut tags = HashMap::new();
        for tag in a.tags() {
            if let (Some(k), Some(v)) = (tag.key(), tag.value()) {
                tags.insert(k.to_string(), v.to_string());
            }
        }
        let public_ip = a.public_ip().unwrap_or_default().to_string();
        let allocation_id = a.allocation_id().map(|s| s.to_string());
        let id = allocation_id.clone().unwrap_or_else(|| public_ip.clone());
        Self {
            id,
            public_ip,
            allocation_id,
            association_id: a.association_id().map(|s| s.to_string()),
            instance_id: a.instance_id().filter(|s| !s.is_empty()).map(|s| s.to_string()),
            network_interface_id: a
                .network_interface_id()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            private_ip: a.private_ip_address().map(|s| s.to_string()),
            domain: a
                .domain()
                .map(|d| d.as_str().to_string())
                .unwrap_or_else(|| "vpc".to_string()),
            public_ipv4_pool: a.public_ipv4_pool().map(|s| s.to_string()),
            tags,
        }
    }

    /// An EIP that is not attached to anything — billable idle spend.
    pub fn is_unassociated(&self) -> bool {
        self.association_id.is_none() && self.instance_id.is_none()
    }
}

impl Resource for ElasticIp {
    fn references(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        if let Some(x) = &self.instance_id { r("Instance", x); }
        if let Some(x) = &self.network_interface_id { r("Network Interface", x); }
        v
    }

    fn cli_command(&self) -> Option<String> {
        // EC2-Classic addresses have no allocation id to describe by.
        let alloc = self.allocation_id.as_deref()?;
        Some(format!(
            "aws ec2 describe-addresses --allocation-ids {}",
            crate::aws::resource::shell_quote(alloc)
        ))
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        if let Some(n) = self.tags.get("Name") {
            n
        } else {
            &self.public_ip
        }
    }

    fn resource_type(&self) -> &str {
        "Elastic IP"
    }

    fn state(&self) -> ResourceState {
        if self.is_unassociated() {
            // Idle → yellow warning dot so wasted spend is visible in the list.
            ResourceState::Pending
        } else {
            ResourceState::Available
        }
    }

    fn state_label(&self) -> String {
        if self.is_unassociated() {
            "unassociated".to_string()
        } else {
            "associated".to_string()
        }
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        let mut parts = vec![self.id.clone(), self.public_ip.clone()];
        if let Some(i) = &self.instance_id {
            parts.push(i.clone());
        }
        if let Some(e) = &self.network_interface_id {
            parts.push(e.clone());
        }
        if let Some(p) = &self.private_ip {
            parts.push(p.clone());
        }
        for (k, v) in &self.tags {
            parts.push(format!("{}:{}", k, v));
        }
        parts.join(" ")
    }

    fn details(&self) -> Vec<(String, String)> {
        let mut d = vec![
            ("Public IP".to_string(), self.public_ip.clone()),
            (
                "Association".to_string(),
                if self.is_unassociated() {
                    "⚠ unassociated (billable)".to_string()
                } else {
                    "associated".to_string()
                },
            ),
        ];
        if let Some(a) = &self.allocation_id {
            d.push(("Allocation ID".to_string(), a.clone()));
        }
        if let Some(a) = &self.association_id {
            d.push(("Association ID".to_string(), a.clone()));
        }
        if let Some(i) = &self.instance_id {
            d.push(("Instance".to_string(), i.clone()));
        }
        if let Some(e) = &self.network_interface_id {
            d.push(("Network Interface".to_string(), e.clone()));
        }
        if let Some(p) = &self.private_ip {
            d.push(("Private IP".to_string(), p.clone()));
        }
        d.push(("Scope".to_string(), self.domain.clone()));
        if let Some(p) = &self.public_ipv4_pool {
            d.push(("IPv4 Pool".to_string(), p.clone()));
        }
        d
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/ec2/home?region={region}#ElasticIpDetails:AllocationId={}",
            self.allocation_id.as_deref().unwrap_or(&self.public_ip)
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
}

/// One resolved launch-template version, fetched lazily.
#[derive(Clone, Debug)]
pub struct LaunchTemplateVersion {
    pub version_number: i64,
    pub is_default: bool,
    pub description: String,
    pub created_by: String,
    pub create_time: Option<String>,
    /// The version's `LaunchTemplateData`, serialized to pretty JSON for `v`/`e`.
    pub data_json: String,
}

/// Build a JSON object from the readable fields of a `ResponseLaunchTemplateData`
/// (full SDK serialization isn't derived) for the Data section / `v`/`e`.
fn launch_template_data_json(
    data: &aws_sdk_ec2::types::ResponseLaunchTemplateData,
) -> String {
    use serde_json::{json, Map, Value};
    let mut obj = Map::new();
    if let Some(it) = data.instance_type() {
        obj.insert("InstanceType".to_string(), json!(it.as_str()));
    }
    if let Some(img) = data.image_id() {
        obj.insert("ImageId".to_string(), json!(img));
    }
    if let Some(k) = data.key_name() {
        obj.insert("KeyName".to_string(), json!(k));
    }
    let sg_ids = data.security_group_ids();
    if !sg_ids.is_empty() {
        obj.insert("SecurityGroupIds".to_string(), json!(sg_ids));
    }
    let sgs = data.security_groups();
    if !sgs.is_empty() {
        obj.insert("SecurityGroups".to_string(), json!(sgs));
    }
    if let Some(prof) = data.iam_instance_profile() {
        let mut p = Map::new();
        if let Some(arn) = prof.arn() {
            p.insert("Arn".to_string(), json!(arn));
        }
        if let Some(name) = prof.name() {
            p.insert("Name".to_string(), json!(name));
        }
        if !p.is_empty() {
            obj.insert("IamInstanceProfile".to_string(), Value::Object(p));
        }
    }
    if let Some(mkt) = data.instance_market_options() {
        let mut m = Map::new();
        if let Some(t) = mkt.market_type() {
            m.insert("MarketType".to_string(), json!(t.as_str()));
        }
        if !m.is_empty() {
            obj.insert("InstanceMarketOptions".to_string(), Value::Object(m));
        }
    }
    let bdms: Vec<Value> = data
        .block_device_mappings()
        .iter()
        .map(|m| {
            let mut bm = Map::new();
            if let Some(d) = m.device_name() {
                bm.insert("DeviceName".to_string(), json!(d));
            }
            if let Some(ebs) = m.ebs() {
                let mut e = Map::new();
                if let Some(s) = ebs.volume_size() {
                    e.insert("VolumeSize".to_string(), json!(s));
                }
                if let Some(t) = ebs.volume_type() {
                    e.insert("VolumeType".to_string(), json!(t.as_str()));
                }
                if let Some(snap) = ebs.snapshot_id() {
                    e.insert("SnapshotId".to_string(), json!(snap));
                }
                if let Some(enc) = ebs.encrypted() {
                    e.insert("Encrypted".to_string(), json!(enc));
                }
                if !e.is_empty() {
                    bm.insert("Ebs".to_string(), Value::Object(e));
                }
            }
            Value::Object(bm)
        })
        .collect();
    if !bdms.is_empty() {
        obj.insert("BlockDeviceMappings".to_string(), json!(bdms));
    }
    if let Some(ud) = data.user_data() {
        // The SDK returns user data base64-encoded (and often gzipped); decode
        // to the human-readable script/cloud-config for display.
        obj.insert("UserData".to_string(), json!(decode_user_data(ud)));
    }
    serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_else(|_| "{}".to_string())
}

/// Fetch all versions of a launch template via `DescribeLaunchTemplateVersions`,
/// most-recent-version first. Hand-rolled pagination (token advanced via
/// `next_page_token`).
pub async fn fetch_launch_template_versions(
    client: Ec2Client,
    lt_id: String,
) -> Result<Vec<LaunchTemplateVersion>> {
    let mut out: Vec<LaunchTemplateVersion> = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .describe_launch_template_versions()
            .launch_template_id(&lt_id)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

        for v in resp.launch_template_versions() {
            let data_json = v
                .launch_template_data()
                .map(launch_template_data_json)
                .unwrap_or_else(|| "{}".to_string());
            out.push(LaunchTemplateVersion {
                version_number: v.version_number().unwrap_or(0),
                is_default: v.default_version().unwrap_or(false),
                description: v.version_description().unwrap_or_default().to_string(),
                created_by: v.created_by().unwrap_or_default().to_string(),
                create_time: v.create_time().map(|t| t.to_string()),
                data_json,
            });
        }

        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.version_number));
    Ok(out)
}

#[cfg(test)]
mod console_output_tests {
    use super::*;

    #[test]
    fn decodes_base64_and_splits_lines() {
        let raw = aws_smithy_types::base64::encode(
            "[    0.000000] Linux version 6.1\r\n[    0.001] done\n",
        );
        assert_eq!(
            decode_console_output(&raw),
            vec!["[    0.000000] Linux version 6.1", "[    0.001] done"]
        );
    }

    #[test]
    fn plain_text_passes_through_when_not_base64() {
        assert_eq!(
            decode_console_output("not base64 at all!"),
            vec!["not base64 at all!"]
        );
    }

    #[test]
    fn sanitize_strips_ansi_and_control_bytes() {
        assert_eq!(
            sanitize_console_line("\u{1b}[0;32m  OK  \u{1b}[0m Started\u{7}\r"),
            "  OK   Started"
        );
        assert_eq!(sanitize_console_line("a\tb"), "a    b");
        assert_eq!(sanitize_console_line("\u{1b}(Bplain"), "plain");
    }
}

#[cfg(test)]
mod user_data_tests {
    use super::*;
    use std::io::Write;

    fn b64(bytes: &[u8]) -> String {
        aws_smithy_types::base64::encode(bytes)
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn plain_user_data_decodes() {
        assert_eq!(decode_user_data(&b64(b"#!/bin/bash\necho hi\n")), "#!/bin/bash\necho hi\n");
    }

    #[test]
    fn gzipped_user_data_is_gunzipped() {
        // #133: Terraform's cloudinit_config gzips by default; the encoded
        // value starts `H4sI`.
        let script = "#cloud-config\npackages:\n  - nginx\n";
        let encoded = b64(&gzip(script.as_bytes()));
        assert!(encoded.starts_with("H4sI"));
        assert_eq!(decode_user_data(&encoded), script);
    }

    #[test]
    fn undecodable_user_data_falls_back_to_the_raw_value() {
        // Not base64, binary after decoding, a truncated gzip stream.
        assert_eq!(decode_user_data("not base64!"), "not base64!");
        let binary = b64(&[0xff, 0xfe, 0x00]);
        assert_eq!(decode_user_data(&binary), binary);
        let mut gz = gzip(b"hello world");
        gz.truncate(8);
        let truncated = b64(&gz);
        assert_eq!(decode_user_data(&truncated), truncated);
    }

    #[test]
    fn a_gzip_bomb_is_not_expanded() {
        let big = vec![b'a'; (USER_DATA_MAX_BYTES + 1) as usize];
        let encoded = b64(&gzip(&big));
        assert_eq!(decode_user_data(&encoded), encoded);
    }
}

#[cfg(test)]
mod sg_exposure_tests {
    use super::*;
    use aws_sdk_ec2::types::{IpPermission, IpRange, Ipv6Range, SecurityGroup as SdkSg};

    fn perm(port: i32, v4: &[&str], v6: &[&str]) -> IpPermission {
        let mut p = IpPermission::builder()
            .ip_protocol("tcp")
            .from_port(port)
            .to_port(port);
        for c in v4 {
            p = p.ip_ranges(IpRange::builder().cidr_ip(*c).build());
        }
        for c in v6 {
            p = p.ipv6_ranges(Ipv6Range::builder().cidr_ipv6(*c).build());
        }
        p.build()
    }

    fn sg(inbound: Vec<IpPermission>, outbound: Vec<IpPermission>) -> SdkSg {
        SdkSg::builder()
            .group_id("sg-1")
            .group_name("web")
            .set_ip_permissions(Some(inbound))
            .set_ip_permissions_egress(Some(outbound))
            .build()
    }

    #[test]
    fn world_inbound_flags_the_group_and_nothing_else_does() {
        let open = SecurityGroup::from_sdk(&sg(vec![perm(22, &["0.0.0.0/0"], &[])], vec![]));
        assert_eq!(open.state(), ResourceState::Unavailable);
        assert_eq!(open.state_label(), SG_OPEN_TO_WORLD);
        assert!(open.search_text().contains(SG_OPEN_TO_WORLD));

        // IPv6 any counts too.
        let v6 = SecurityGroup::from_sdk(&sg(vec![perm(443, &[], &["::/0"])], vec![]));
        assert_eq!(v6.state_label(), SG_OPEN_TO_WORLD);

        // A private CIDR, or the default allow-all *egress*, is not exposure.
        let closed = SecurityGroup::from_sdk(&sg(
            vec![perm(22, &["10.0.0.0/8"], &[])],
            vec![perm(443, &["0.0.0.0/0"], &["::/0"])],
        ));
        assert_eq!(closed.state(), ResourceState::stateless());
        assert_eq!(closed.state_label(), "");
        assert!(!closed.search_text().contains(SG_OPEN_TO_WORLD));

        // The VPC view's copy of the type agrees.
        let vpc_open = crate::aws::services::vpc::VpcSecurityGroup::from_sdk(&sg(
            vec![perm(3389, &["0.0.0.0/0"], &[])],
            vec![],
        ));
        assert_eq!(vpc_open.state_label(), SG_OPEN_TO_WORLD);
    }

    #[test]
    fn a_group_on_no_interface_is_unused_except_the_default() {
        let attached: std::collections::HashSet<String> = ["sg-attached".to_string()].into();
        assert!(sg_is_unused("web", "sg-1", &attached));
        assert!(!sg_is_unused("web", "sg-attached", &attached));
        // The VPC default group can't be deleted; flagging it is noise.
        assert!(!sg_is_unused("default", "sg-1", &attached));

        let mut idle = SecurityGroup::from_sdk(&sg(vec![perm(22, &["10.0.0.0/8"], &[])], vec![]));
        idle.unused = true;
        assert_eq!(idle.state(), ResourceState::Idle);
        assert_eq!(idle.state_label(), SG_UNUSED);
        assert!(idle.search_text().contains(SG_UNUSED));

        // Open to the world stays the headline even with nothing attached.
        let mut open = SecurityGroup::from_sdk(&sg(vec![perm(22, &["0.0.0.0/0"], &[])], vec![]));
        open.unused = true;
        assert_eq!(open.state_label(), SG_OPEN_TO_WORLD);

        let mut vpc = crate::aws::services::vpc::VpcSecurityGroup::from_sdk(&sg(vec![], vec![]));
        vpc.unused = true;
        assert_eq!(vpc.state_label(), SG_UNUSED);
    }
}

#[cfg(test)]
mod prefix_list_rule_tests {
    use super::*;

    fn rule(source: &str) -> SgRule {
        SgRule {
            protocol: "TCP".into(),
            ports: "443".into(),
            source: source.into(),
            source_label: None,
            description: None,
        }
    }

    #[test]
    fn distinct_prefix_lists_in_rule_order() {
        let inbound = vec![rule("pl-b"), rule("10.0.0.0/8"), rule("pl-a")];
        let outbound = vec![rule("pl-b"), rule("sg-1")];
        assert_eq!(sg_prefix_list_ids(&[&inbound, &outbound]), vec!["pl-b", "pl-a"]);
    }

    /// A small list shows every CIDR under its rule; a big AWS-managed one
    /// collapses to a count after the preview.
    #[test]
    fn prefix_list_rules_show_their_cidrs() {
        let mut map = PlEntries::default();
        map.apply("pl-small".into(), Ok(vec![("10.1.0.0/16".into(), "corp".into())]));
        let big: Vec<(String, String)> = (0..120).map(|i| (format!("10.{i}.0.0/16"), String::new())).collect();
        map.apply("pl-big".into(), Ok(big));
        let rows = sg_rule_rows_expanded("Inbound", &[rule("pl-small"), rule("pl-big"), rule("pl-cold")], Some(&map));
        let text: Vec<&str> = rows.iter().map(|(k, _)| k.trim()).collect();
        assert!(text.contains(&"10.1.0.0/16\tcorp"), "{text:?}");
        assert!(text.contains(&"10.7.0.0/16"));
        assert!(!text.contains(&"10.8.0.0/16"), "preview stops at {PL_PREVIEW_ENTRIES}");
        assert!(text.iter().any(|t| t.starts_with("· … 112 more (120 total)")), "{text:?}");
        assert!(text.contains(&"Loading entries…"), "an unfetched list says so");
        // ⏎ on the rule line itself goes to the list in @vpc → Routing.
        let rule_line = &sg_rule_rows("Inbound", &[rule("pl-small")])[2].0;
        let target = crate::ui::widgets::details_pane::resource_jump_target(
            rule_line,
            "",
            crate::aws::service::ServiceType::EC2,
        )
        .expect("the pl- rule is jumpable");
        assert_eq!(target.service, crate::aws::service::ServiceType::VPC);
        assert_eq!(target.id, "pl-small");
        // The unexpanded form (flat details) is unchanged.
        assert_eq!(sg_rule_rows("Inbound", &[rule("pl-small")]).len(), 3);
    }
}

#[cfg(test)]
mod burstable_tests {
    use super::is_burstable;

    #[test]
    fn only_t_families_with_cpu_credits_are_burstable() {
        for t in ["t2.micro", "t3.large", "t3a.medium", "t4g.nano"] {
            assert!(is_burstable(t), "{t}");
        }
        // t1 predates CPU credits; trn is Trainium.
        for t in ["t1.micro", "trn1.2xlarge", "r5.xlarge", "m7g.large", ""] {
            assert!(!is_burstable(t), "{t}");
        }
    }
}
