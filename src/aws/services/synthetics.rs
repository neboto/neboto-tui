use crate::aws::cli_actions::{CliAction, CliTier};
use crate::aws::client::AwsClients;
use crate::aws::resource::{native_state_label, shell_quote, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_synthetics::Client as SyntheticsClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// CloudWatch Synthetics — one list: **canaries**. One region-scoped client.
///
/// Load order: `DescribeCanariesLastRun` first (one paginated call for the
/// whole region), then `DescribeCanaries` streamed a page at a time with
/// each canary's last run attached, so a row can say whether it's failing
/// without a per-canary call. A last-run failure is a warning, not fatal:
/// the canaries still list, just without their last result.
///
/// Lazy per-row section: **Runs** (`GetCanaryRuns`, one page of up to
/// [`MAX_RUNS`]), shared with the Overview's recent-runs preview.
///
/// Never read: a canary's script (`GetCanary` returns only where the code
/// lives, and fetching the zip is an S3 read neboto doesn't make), its
/// environment variables (the API never returns them — they can hold
/// secrets), and run artifacts (screenshots, HAR files) in S3.
pub struct SyntheticsService {
    client: SyntheticsClient,
}

impl SyntheticsService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.synthetics_client(),
        }
    }
}

fn fmt_dt(dt: &aws_smithy_types::DateTime) -> String {
    crate::aws::services::cloudwatch::fmt_epoch_secs(dt.secs())
}

/// Most runs the Runs section lists (newest first) — `GetCanaryRuns`' page
/// size, so one call.
pub const MAX_RUNS: usize = 100;

/// `DescribeCanaries`' page-size ceiling.
const CANARY_PAGE: i32 = 20;

#[async_trait]
impl AwsService for SyntheticsService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Synthetics
    }

    fn name(&self) -> &str {
        "CloudWatch Synthetics"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Synthetics).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        // ── Last runs, keyed by canary name ──────────────────────────────────
        let mut last_runs: HashMap<String, SynRun> = HashMap::new();
        let mut pages = self.client.describe_canaries_last_run().max_results(CANARY_PAGE).into_paginator().send();
        while let Some(page) = pages.next().await {
            match page {
                Ok(p) => {
                    for lr in p.canaries_last_run() {
                        if let (Some(name), Some(run)) = (lr.canary_name(), lr.last_run()) {
                            last_runs.insert(name.to_string(), SynRun::from_sdk(run));
                        }
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!(
                            "Synthetics last runs: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    break;
                }
            }
        }

        // ── Canaries, a page at a time ───────────────────────────────────────
        let mut loaded = 0usize;
        let mut pages = self.client.describe_canaries().max_results(CANARY_PAGE).into_paginator().send();
        while let Some(page) = pages.next().await {
            match page {
                Ok(p) => {
                    let batch: Vec<Box<dyn Resource>> = p
                        .canaries()
                        .iter()
                        .map(|c| {
                            let mut canary = SynCanary::from_sdk(c);
                            canary.last_run = last_runs.remove(&canary.name);
                            Box::new(canary) as Box<dyn Resource>
                        })
                        .collect();
                    loaded += batch.len();
                    let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                        service: service_type,
                        resources: batch,
                        progress: LoadProgress {
                            loaded_count: loaded,
                            total_count: None,
                            status_message: None,
                        },
                    });
                }
                Err(e) if loaded == 0 => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Synthetics unavailable: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("Synthetics canaries: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }

        let _ = event_tx.send(Event::ResourcesFullyLoaded {
            service: service_type,
            total_count: loaded,
        });
        Ok(())
    }

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

// ── Run ───────────────────────────────────────────────────────────────────────

/// One canary run, as `DescribeCanariesLastRun` and `GetCanaryRuns` return it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SynRun {
    pub id: String,
    /// `PASSED` / `FAILED` / `RUNNING`.
    pub state: String,
    pub reason: Option<String>,
    pub started: Option<String>,
    pub started_secs: Option<i64>,
    pub duration_ms: Option<i64>,
    /// Set on a retry of a failed scheduled run (1, 2…).
    pub retry_attempt: Option<i32>,
    pub browser: Option<String>,
}

impl SynRun {
    pub fn from_sdk(r: &aws_sdk_synthetics::types::CanaryRun) -> Self {
        let status = r.status();
        let tl = r.timeline();
        let started = tl.and_then(|t| t.started());
        let completed = tl.and_then(|t| t.completed());
        let duration_ms = started.zip(completed).map(|(s, c)| {
            let ms = |d: &aws_smithy_types::DateTime| d.secs() * 1000 + i64::from(d.subsec_nanos() / 1_000_000);
            (ms(c) - ms(s)).max(0)
        });
        Self {
            id: r.id().unwrap_or_default().to_string(),
            state: status.and_then(|s| s.state()).map(|s| s.as_str().to_string()).unwrap_or_default(),
            reason: status.and_then(|s| s.state_reason()).filter(|r| !r.is_empty()).map(str::to_string),
            started: started.map(fmt_dt),
            started_secs: started.map(|s| s.secs()),
            duration_ms,
            retry_attempt: r.retry_attempt().filter(|a| *a > 0),
            browser: r.browser_type().map(|b| b.as_str().to_string()),
        }
    }

    pub fn failed(&self) -> bool {
        self.state == "FAILED"
    }

    /// `✓ passed · 4.2s`, `✗ failed · 31.0s · <reason>`, `running`.
    pub fn summary(&self) -> String {
        let mut out = match self.state.as_str() {
            "PASSED" => "✓ passed".to_string(),
            "FAILED" => "✗ failed".to_string(),
            "" => "—".to_string(),
            other => other.to_lowercase(),
        };
        if let Some(ms) = self.duration_ms.filter(|_| self.state != "RUNNING") {
            out.push_str(&format!(" · {}", fmt_duration_ms(ms)));
        }
        if let Some(a) = self.retry_attempt {
            out.push_str(&format!(" · retry {a}"));
        }
        if let (true, Some(r)) = (self.failed(), &self.reason) {
            out.push_str(&format!(" · {r}"));
        }
        out
    }
}

/// `850ms`, `4.2s`, `2m 05s`.
pub fn fmt_duration_ms(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m {:02}s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// `rate(5 minutes)` reads as is; `rate(0 minutes)` is a canary that runs
/// once when started.
pub fn schedule_label(expression: &str) -> String {
    match expression.trim() {
        "" => "—".to_string(),
        "rate(0 minutes)" | "rate(0 minute)" => "once, when started".to_string(),
        other => other.to_string(),
    }
}

/// Share of `runs` that passed, as `(passed, finished)` — running ones
/// don't count either way.
pub fn pass_count(runs: &[SynRun]) -> (usize, usize) {
    let finished = runs.iter().filter(|r| r.state == "PASSED" || r.failed()).count();
    (runs.iter().filter(|r| r.state == "PASSED").count(), finished)
}

// ── Canary ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct SynCanary {
    pub id: String,
    pub name: String,
    /// `RUNNING`, `STOPPED`, `READY`, `ERROR`…
    pub state: String,
    pub state_reason: Option<String>,
    pub runtime_version: Option<String>,
    pub schedule: String,
    /// How long a schedule keeps running once started; 0 = until stopped.
    pub schedule_duration_secs: Option<i64>,
    pub max_retries: Option<i32>,
    pub handler: Option<String>,
    pub source_location_arn: Option<String>,
    pub dependencies: Vec<String>,
    pub blueprints: Vec<String>,
    pub execution_role_arn: Option<String>,
    /// The Lambda function each run invokes (the first engine for a
    /// multi-browser canary).
    pub engine_arn: Option<String>,
    pub browsers: Vec<String>,
    pub timeout_secs: Option<i32>,
    pub memory_mb: Option<i32>,
    pub ephemeral_storage_mb: Option<i32>,
    pub active_tracing: Option<bool>,
    pub success_retention_days: Option<i32>,
    pub failure_retention_days: Option<i32>,
    pub artifact_s3_location: Option<String>,
    /// `(mode, key)` — `SSE_S3`, or `SSE_KMS` with its key.
    pub artifact_encryption: Option<(String, Option<String>)>,
    pub vpc_id: Option<String>,
    pub subnets: Vec<String>,
    pub security_groups: Vec<String>,
    pub visual_base_run: Option<String>,
    pub created: Option<String>,
    pub last_modified: Option<String>,
    pub last_started: Option<String>,
    pub last_stopped: Option<String>,
    pub last_run: Option<SynRun>,
    pub tags: HashMap<String, String>,
}

impl SynCanary {
    pub fn from_sdk(c: &aws_sdk_synthetics::types::Canary) -> Self {
        let code = c.code();
        let sched = c.schedule();
        let run = c.run_config();
        let vpc = c.vpc_config();
        let tl = c.timeline();
        let engine_arn = c
            .engine_arn()
            .map(str::to_string)
            .or_else(|| c.engine_configs().iter().find_map(|e| e.engine_arn().map(str::to_string)));
        let mut browsers: Vec<String> =
            c.browser_configs().iter().filter_map(|b| b.browser_type()).map(|b| b.as_str().to_string()).collect();
        if browsers.is_empty() {
            browsers = c.engine_configs().iter().filter_map(|e| e.browser_type()).map(|b| b.as_str().to_string()).collect();
        }
        Self {
            id: c.id().unwrap_or_default().to_string(),
            name: c.name().unwrap_or_default().to_string(),
            state: c.status().and_then(|s| s.state()).map(|s| s.as_str().to_string()).unwrap_or_default(),
            state_reason: c.status().and_then(|s| s.state_reason()).filter(|r| !r.is_empty()).map(str::to_string),
            runtime_version: c.runtime_version().map(str::to_string),
            schedule: sched.and_then(|s| s.expression()).unwrap_or_default().to_string(),
            schedule_duration_secs: sched.and_then(|s| s.duration_in_seconds()),
            max_retries: sched.and_then(|s| s.retry_config()).and_then(|r| r.max_retries()),
            handler: code.and_then(|c| c.handler()).map(str::to_string),
            source_location_arn: code.and_then(|c| c.source_location_arn()).map(str::to_string),
            dependencies: code.map(|c| c.dependencies().iter().map(|d| d.reference().to_string()).collect()).unwrap_or_default(),
            blueprints: code.map(|c| c.blueprint_types().to_vec()).unwrap_or_default(),
            execution_role_arn: c.execution_role_arn().map(str::to_string),
            engine_arn,
            browsers,
            timeout_secs: run.and_then(|r| r.timeout_in_seconds()),
            memory_mb: run.and_then(|r| r.memory_in_mb()),
            ephemeral_storage_mb: run.and_then(|r| r.ephemeral_storage()),
            active_tracing: run.and_then(|r| r.active_tracing()),
            success_retention_days: c.success_retention_period_in_days(),
            failure_retention_days: c.failure_retention_period_in_days(),
            artifact_s3_location: c.artifact_s3_location().filter(|s| !s.is_empty()).map(str::to_string),
            artifact_encryption: c.artifact_config().and_then(|a| a.s3_encryption()).and_then(|e| {
                Some((e.encryption_mode()?.as_str().to_string(), e.kms_key_arn().map(str::to_string)))
            }),
            vpc_id: vpc.and_then(|v| v.vpc_id()).filter(|v| !v.is_empty()).map(str::to_string),
            subnets: vpc.map(|v| v.subnet_ids().to_vec()).unwrap_or_default(),
            security_groups: vpc.map(|v| v.security_group_ids().to_vec()).unwrap_or_default(),
            visual_base_run: c.visual_reference().and_then(|v| v.base_canary_run_id()).map(str::to_string),
            created: tl.and_then(|t| t.created()).map(fmt_dt),
            last_modified: tl.and_then(|t| t.last_modified()).map(fmt_dt),
            last_started: tl.and_then(|t| t.last_started()).map(fmt_dt),
            last_stopped: tl.and_then(|t| t.last_stopped()).map(fmt_dt),
            last_run: None,
            tags: c.tags().cloned().unwrap_or_default(),
        }
    }

    /// Scheduled, and its last run failed — what people open the list for.
    pub fn is_failing(&self) -> bool {
        self.state == "RUNNING" && self.last_run.as_ref().is_some_and(SynRun::failed)
    }

    /// The Lambda function behind the canary (`cwsyn-<name>-<uuid>`), from
    /// its engine ARN — `function:NAME[:VERSION]`.
    pub fn function_name(&self) -> Option<String> {
        let arn = self.engine_arn.as_deref()?;
        let rest = arn.split(":function:").nth(1)?;
        rest.split(':').next().filter(|n| !n.is_empty()).map(str::to_string)
    }

    /// Where the canary's runs log: its Lambda function's log group.
    pub fn log_group(&self) -> Option<String> {
        self.function_name().map(|f| format!("/aws/lambda/{f}"))
    }
}

crate::sections! {
    pub enum SynCanaryDetailSection,
    pub static SYN_CANARY_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_synthetics_runs_load,
        Runs "Runs" => crate::app::App::trigger_synthetics_runs_load,
        Configuration "Configuration",
        Tags "Tags",
    ]
}

impl Resource for SynCanary {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&SYN_CANARY_SECTIONS)
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.security_groups.clone()
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> =
            self.security_groups.iter().map(|id| ("Security Group".to_string(), id.clone())).collect();
        out.extend(self.subnets.iter().map(|s| ("Subnet".to_string(), s.clone())));
        if let Some(v) = &self.vpc_id {
            out.push(("VPC".to_string(), v.clone()));
        }
        if let Some(r) = &self.execution_role_arn {
            out.push(("Execution Role".to_string(), r.clone()));
        }
        if let Some(e) = &self.engine_arn {
            out.push(("Lambda Function".to_string(), e.clone()));
        }
        out
    }

    fn cli_command(&self) -> Option<String> {
        Some(format!("aws synthetics get-canary --name {}", shell_quote(&self.name)))
    }

    fn cli_actions(&self) -> Vec<CliAction> {
        let name = shell_quote(&self.name);
        let mut actions = vec![CliAction::new(
            CliTier::Inspect,
            "get-canary-runs",
            format!("aws synthetics get-canary-runs --name {name}"),
        )];
        match self.state.as_str() {
            "RUNNING" => actions.push(CliAction::new(
                CliTier::Change,
                "stop-canary",
                format!("aws synthetics stop-canary --name {name}"),
            )),
            "STOPPED" | "READY" | "ERROR" => actions.push(
                CliAction::new(CliTier::Change, "start-canary", format!("aws synthetics start-canary --name {name}"))
                    .with_note("starts the schedule; every run is billed"),
            ),
            _ => {}
        }
        actions
    }

    // Rows are keyed by name: every Synthetics API takes the name, and the
    // canary's own id (`self.id`, shown on the Overview) appears in none.
    #[allow(clippy::misnamed_getters)]
    fn id(&self) -> &str {
        &self.name
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn resource_type(&self) -> &str {
        "Synthetics Canary"
    }

    fn state(&self) -> ResourceState {
        if self.is_failing() {
            return ResourceState::Unavailable;
        }
        match self.state.as_str() {
            "RUNNING" => ResourceState::Running,
            "STOPPED" | "READY" => ResourceState::Stopped,
            "STARTING" | "UPDATING" | "STOPPING" => ResourceState::Pending,
            "CREATING" => ResourceState::Creating,
            "DELETING" => ResourceState::Deleting,
            "ERROR" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_lowercase()),
        }
    }

    fn state_label(&self) -> String {
        if self.is_failing() {
            return "failing".to_string();
        }
        native_state_label(&self.state, || self.state())
    }

    fn list_summary(&self) -> Option<String> {
        let last = match &self.last_run {
            Some(r) if r.failed() => "last run failed",
            Some(r) if r.state == "PASSED" => "last run passed",
            Some(r) if r.state == "RUNNING" => "running now",
            _ => "no runs",
        };
        Some(format!("{last} · {}", schedule_label(&self.schedule)))
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} synthetics canary",
            self.name,
            self.id,
            self.state,
            if self.is_failing() { "failing" } else { "" },
            self.runtime_version.as_deref().unwrap_or(""),
            self.schedule,
            self.function_name().unwrap_or_default(),
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Canary".to_string(), self.name.clone()),
            ("Canary ID".to_string(), self.id.clone()),
            ("Status".to_string(), self.state_label()),
            ("Schedule".to_string(), schedule_label(&self.schedule)),
        ]
    }

    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/cloudwatch/home?region={region}#synthetics:canary/detail/{}",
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

// ── Lazy: run history ─────────────────────────────────────────────────────────

/// A canary's recent runs, newest first, capped at [`MAX_RUNS`] (one page).
pub async fn fetch_canary_runs(client: SyntheticsClient, name: String) -> Result<Vec<SynRun>> {
    let out = client
        .get_canary_runs()
        .name(&name)
        .max_results(MAX_RUNS as i32)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let mut runs: Vec<SynRun> = out.canary_runs().iter().map(SynRun::from_sdk).collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_secs));
    runs.truncate(MAX_RUNS);
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_sdk_synthetics::types::{CanaryRun, CanaryRunState, CanaryRunStatus, CanaryRunTimeline, CanaryState, CanaryStatus};
    use aws_smithy_types::DateTime;

    fn run(state: CanaryRunState, secs: i64, ms: i64) -> SynRun {
        SynRun::from_sdk(
            &CanaryRun::builder()
                .id("r-1")
                .status(CanaryRunStatus::builder().state(state).state_reason("Timeout waiting for selector").build())
                .timeline(
                    CanaryRunTimeline::builder()
                        .started(DateTime::from_secs(secs))
                        .completed(DateTime::from_millis(secs * 1000 + ms))
                        .build(),
                )
                .build(),
        )
    }

    fn canary(state: CanaryState) -> SynCanary {
        SynCanary::from_sdk(
            &aws_sdk_synthetics::types::Canary::builder()
                .name("checkout")
                .status(CanaryStatus::builder().state(state).build())
                .engine_arn("arn:aws:lambda:us-east-1:123456789012:function:cwsyn-checkout-1a2b:7")
                .build(),
        )
    }

    #[test]
    fn a_run_summarises_result_duration_and_reason() {
        assert_eq!(run(CanaryRunState::Passed, 100, 4200).summary(), "✓ passed · 4.2s");
        assert_eq!(
            run(CanaryRunState::Failed, 100, 61_000).summary(),
            "✗ failed · 1m 01s · Timeout waiting for selector"
        );
    }

    #[test]
    fn a_running_canary_whose_last_run_failed_is_failing() {
        let mut c = canary(CanaryState::Running);
        assert_eq!(c.state(), ResourceState::Running);
        c.last_run = Some(run(CanaryRunState::Failed, 1, 1));
        assert_eq!(c.state(), ResourceState::Unavailable);
        assert_eq!(c.state_label(), "failing");
        assert_eq!(c.list_summary().unwrap(), "last run failed · —");
        // A stopped canary's old failure isn't "failing".
        let mut s = canary(CanaryState::Stopped);
        s.last_run = Some(run(CanaryRunState::Failed, 1, 1));
        assert_eq!(s.state(), ResourceState::Stopped);
    }

    #[test]
    fn the_engine_arn_names_the_function_and_its_log_group() {
        let c = canary(CanaryState::Running);
        assert_eq!(c.function_name().as_deref(), Some("cwsyn-checkout-1a2b"));
        assert_eq!(c.log_group().as_deref(), Some("/aws/lambda/cwsyn-checkout-1a2b"));
    }

    #[test]
    fn start_and_stop_follow_the_state() {
        let labels = |c: &SynCanary| c.cli_actions().into_iter().map(|a| a.label).collect::<Vec<_>>();
        assert_eq!(labels(&canary(CanaryState::Running)), ["get-canary-runs", "stop-canary"]);
        assert_eq!(labels(&canary(CanaryState::Stopped)), ["get-canary-runs", "start-canary"]);
        assert_eq!(labels(&canary(CanaryState::Updating)), ["get-canary-runs"]);
    }

    #[test]
    fn pass_count_ignores_running_runs() {
        let runs = [
            run(CanaryRunState::Passed, 3, 1),
            run(CanaryRunState::Failed, 2, 1),
            run(CanaryRunState::Running, 1, 1),
        ];
        assert_eq!(pass_count(&runs), (1, 2));
    }

    #[test]
    fn a_zero_rate_runs_once() {
        assert_eq!(schedule_label("rate(0 minutes)"), "once, when started");
        assert_eq!(schedule_label("rate(5 minutes)"), "rate(5 minutes)");
    }
}
