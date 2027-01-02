use crate::aws::client::AwsClients;
use crate::aws::pagination::next_page_token;
use crate::aws::resource::{native_state_label, shell_quote, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::services::cloudwatch::fmt_epoch_secs;
use crate::aws::services::inspector::severity_to_state;
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_continuum::types as t;
use aws_sdk_continuum::Client;
use futures::StreamExt;
use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// Resource types, as the sub-tab filters and row jumps match them.
pub const ENV_TYPE: &str = "Continuum Environment";
pub const ISSUE_TYPE: &str = "Continuum Issue";
pub const FINDING_TYPE: &str = "Continuum Finding";
pub const POLICY_TYPE: &str = "Continuum Policy";
pub const EXCEPTION_TYPE: &str = "Continuum Policy Exception";
pub const DECISION_TYPE: &str = "Continuum Package Decision";
pub const PENTEST_TYPE: &str = "Continuum Pentest";
pub const INTEGRATION_TYPE: &str = "Continuum Integration";
pub const COLLECTOR_TYPE: &str = "Continuum Collector";

/// Issues / findings read **per environment**. The environment row carries
/// whether its cap was hit, so a count is never quietly partial.
pub const MAX_ISSUES: usize = 200;
pub const MAX_FINDINGS: usize = 300;
/// Package decisions: every package install makes one and the API can't
/// filter by outcome, so the read is bounded by time and by count.
pub const DECISION_DAYS: i64 = 7;
pub const MAX_DECISIONS: usize = 1000;
const MAX_SCANS: usize = 50;
const MAX_ARTIFACTS: usize = 100;
const MAX_RUNS: usize = 50;
const MAX_PENTEST_FINDINGS: usize = 200;
/// Every call shares one 10-requests-per-second quota per account.
const ENV_FAN_OUT: usize = 3;

/// What a connection-level failure reads as. Continuum is in few regions,
/// and the host doesn't resolve in the others; supply-chain decisions live on
/// a second host (`data-continuum.…`) offered in fewer still.
pub const NO_ENDPOINT: &str = "no AWS Continuum endpoint answered in this region (or the network is down)";

type Fetch<T> = std::result::Result<T, String>;

fn fail<E, R>(e: &aws_smithy_runtime_api::client::result::SdkError<E, R>) -> String
where
    E: std::error::Error + Send + Sync + 'static,
    R: std::fmt::Debug,
    aws_smithy_runtime_api::client::result::SdkError<E, R>: aws_smithy_types::error::metadata::ProvideErrorMetadata,
{
    use aws_smithy_runtime_api::client::result::SdkError;
    match e {
        SdkError::DispatchFailure(_) => NO_ENDPOINT.to_string(),
        // The default text dumps the raw body, and a finding's holds the
        // vulnerable code.
        SdkError::ResponseError(_) => {
            let why = std::error::Error::source(e).map(|s| s.to_string()).unwrap_or_default();
            format!("AWS's answer couldn't be read: {why}")
        }
        _ => crate::error::sdk_error_message(e),
    }
}

/// Read a paged list up to `$cap` rows: `(rows, more)`, `more` when the cap
/// cut something off.
macro_rules! read_pages {
    ($req:expr, $items:ident, $cap:expr, $map:expr) => {{
        let req = $req;
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = req.clone().set_next_token(token.clone()).send().await.map_err(|e| fail(&e))?;
            out.extend(resp.$items().iter().filter_map($map));
            token = next_page_token(resp.next_token(), &token);
            if out.len() > $cap || (out.len() == $cap && token.is_some()) {
                out.truncate($cap);
                break (out, true);
            }
            if token.is_none() {
                break (out, false);
            }
        }
    }};
}

fn when(d: &aws_smithy_types::DateTime) -> String {
    fmt_epoch_secs(d.secs())
}

fn text(v: Option<&str>) -> Option<String> {
    v.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `NOT_PURSUED` → `not pursued`.
pub fn words(v: &str) -> String {
    v.to_lowercase().replace('_', " ")
}

/// Worst first; unscored after LOW.
pub fn severity_rank(s: &str) -> u8 {
    match s {
        "FATAL" => 0,
        "CRITICAL" => 1,
        "HIGH" => 2,
        "MEDIUM" => 3,
        "LOW" => 4,
        "INFORMATIONAL" => 5,
        _ => 6,
    }
}

fn severity_state(s: &str) -> ResourceState {
    severity_to_state(if s == "FATAL" { "CRITICAL" } else { s })
}

/// `1 critical · 3 high` over any severities, worst first.
pub fn severity_counts<'a>(sevs: impl Iterator<Item = &'a str>) -> String {
    let mut n: BTreeMap<(u8, &str), usize> = BTreeMap::new();
    for s in sevs {
        *n.entry((severity_rank(s), s)).or_default() += 1;
    }
    n.into_iter()
        .map(|((_, s), c)| format!("{c} {}", if s.is_empty() { "unscored".to_string() } else { words(s) }))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn console_home(region: &str) -> String {
    format!("https://console.aws.amazon.com/continuum/home?region={region}")
}

macro_rules! resource_common {
    ($rtype:expr) => {
        fn id(&self) -> &str {
            &self.id
        }
        fn resource_type(&self) -> &str {
            $rtype
        }
        fn console_url(&self, region: &str) -> Option<String> {
            Some(console_home(region))
        }
        fn clone_box(&self) -> Box<dyn Resource> {
            Box::new(self.clone())
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn tags(&self) -> &HashMap<String, String> {
            &self.tags
        }
    };
}

fn boxed<T: Resource + 'static>(v: Vec<T>) -> Vec<Box<dyn Resource>> {
    v.into_iter().map(|r| Box::new(r) as Box<dyn Resource>).collect()
}

fn kv(k: &str, v: impl Into<String>) -> (String, String) {
    (k.to_string(), v.into())
}

// ── Service ───────────────────────────────────────────────────────────────────

/// AWS Continuum: code vulnerabilities (environments, issues, findings),
/// software supply chain (policies, exceptions, package decisions) and
/// penetration tests.
pub struct ContinuumService {
    client: Client,
}

impl ContinuumService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self { client: aws_clients.continuum_client() }
    }

    /// Environments, then everything listed under each one. They're sent
    /// together: an environment's row says whether its issues could be read.
    async fn load_code(&self, out: &Out) -> Vec<Phase> {
        let envs = match list_environments(&self.client).await {
            Ok(e) => e,
            Err(e) => return vec![Phase::failed("Environments", e)],
        };
        let mut loaded = futures::stream::iter(envs.into_iter().map(|e| load_environment(self.client.clone(), e)))
            .buffered(ENV_FAN_OUT)
            .collect::<Vec<_>>()
            .await;
        // The same failure in several environments (a missing permission) is
        // one warning, not one per environment.
        let mut failed: BTreeMap<(&'static str, String), usize> = BTreeMap::new();
        let (mut envs, mut issues, mut findings, mut pentests) = (vec![], vec![], vec![], vec![]);
        for l in &mut loaded {
            for (what, e) in l.failures.drain(..) {
                *failed.entry((what, e)).or_default() += 1;
            }
            issues.append(&mut l.issues);
            findings.append(&mut l.findings);
            pentests.append(&mut l.pentests);
        }
        envs.extend(loaded.into_iter().map(|l| l.env));
        let cut = |f: fn(&ContinuumEnvironment) -> &Listed| {
            envs.iter().filter(|e| *f(e) == Listed::Read { more: true }).count()
        };
        let capped = [("Issues", MAX_ISSUES, cut(|e| &e.issues)), ("Findings", MAX_FINDINGS, cut(|e| &e.findings))];
        issues.sort_by(|a, b| {
            severity_rank(&a.severity).cmp(&severity_rank(&b.severity)).then(b.created_secs.cmp(&a.created_secs))
        });
        // Findings Continuum set aside go after the ones it's pursuing.
        findings.sort_by(|a: &ContinuumFinding, b: &ContinuumFinding| {
            a.set_aside()
                .cmp(&b.set_aside())
                .then(severity_rank(&a.severity).cmp(&severity_rank(&b.severity)))
                .then(b.created_secs.cmp(&a.created_secs))
        });
        out.send(boxed(envs));
        out.send(boxed(issues));
        out.send(boxed(findings));
        out.send(boxed(pentests));
        for (what, cap, n) in capped {
            if n > 0 {
                let s = if n == 1 { "" } else { "s" };
                out.warn(format!("{what}: only the first {cap} were read in {n} environment{s}"));
            }
        }
        let mut phases = vec![Phase::ok()];
        phases.extend(failed.into_iter().map(|((what, e), n)| {
            Phase::failed(what, if n > 1 { format!("{e} ({n} environments)") } else { e })
        }));
        phases
    }

    async fn load_shared(&self, out: &Out) -> Vec<Phase> {
        let c = &self.client;
        let (policies, exceptions, decisions, integrations, collectors) = tokio::join!(
            list_policies(c),
            list_exceptions(c),
            list_decisions(c),
            list_integrations(c),
            list_collectors(c),
        );
        let mut phases = Vec::new();
        phases.push(out.phase("Supply chain policies", policies));
        phases.push(out.phase("Policy exceptions", exceptions));
        phases.push(match decisions {
            Ok((rows, more)) => {
                out.send(boxed(rows));
                if more {
                    out.warn(format!(
                        "Package decisions: showing {MAX_DECISIONS} of the last {DECISION_DAYS} days' (the API can't filter by outcome)"
                    ));
                }
                Phase::ok()
            }
            Err(e) => Phase::failed("Package decisions", e),
        });
        phases.push(out.phase("Integrations", integrations));
        phases.push(out.phase("Collectors", collectors));
        phases
    }
}

/// How one part of the load went.
struct Phase {
    error: Option<(&'static str, String)>,
}

impl Phase {
    fn ok() -> Self {
        Self { error: None }
    }
    fn failed(what: &'static str, e: String) -> Self {
        Self { error: Some((what, e)) }
    }
}

/// The load's event stream, shared by the two halves that run side by side.
struct Out {
    tx: mpsc::UnboundedSender<Event>,
    service: ServiceType,
    total: AtomicUsize,
}

impl Out {
    fn send(&self, batch: Vec<Box<dyn Resource>>) {
        if batch.is_empty() {
            return;
        }
        let loaded_count = self.total.fetch_add(batch.len(), Ordering::Relaxed) + batch.len();
        let _ = self.tx.send(Event::ResourcesPartiallyLoaded {
            service: self.service,
            resources: batch,
            progress: LoadProgress { loaded_count, total_count: None, status_message: None },
        });
    }

    fn warn(&self, warning: String) {
        let _ = self.tx.send(Event::ResourceLoadWarning { service: self.service, warning });
    }

    fn phase<T: Resource + 'static>(&self, what: &'static str, r: Fetch<Vec<T>>) -> Phase {
        match r {
            Ok(rows) => {
                self.send(boxed(rows));
                Phase::ok()
            }
            Err(e) => Phase::failed(what, e),
        }
    }
}

/// What the load reports: fatal only when nothing at all could be read.
/// Decisions having no endpoint is expected wherever supply chain isn't
/// offered, so that one stays quiet (the tab's empty state explains it).
#[derive(Debug, PartialEq)]
enum Report {
    Fatal(String),
    Warn(Vec<String>),
}

fn report(phases: Vec<Phase>) -> Report {
    if phases.iter().all(|p| p.error.is_some()) {
        let first = phases.into_iter().find_map(|p| p.error).map(|(_, e)| e).unwrap_or_default();
        return Report::Fatal(format!("Failed to list AWS Continuum: {first}"));
    }
    Report::Warn(
        phases
            .into_iter()
            .filter_map(|p| p.error)
            .filter(|(what, e)| !(*what == "Package decisions" && e == NO_ENDPOINT))
            .map(|(what, e)| format!("{what}: {e}"))
            .collect(),
    )
}

#[async_trait]
impl AwsService for ContinuumService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Continuum
    }

    fn name(&self) -> &str {
        "Continuum"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Continuum).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let out = Out { tx: event_tx, service: service_type, total: AtomicUsize::new(0) };
        let (mut phases, shared) = tokio::join!(self.load_code(&out), self.load_shared(&out));
        phases.extend(shared);
        match report(phases) {
            Report::Fatal(error) => {
                let _ = out.tx.send(Event::ResourceLoadError { service: service_type, error });
                return Ok(());
            }
            Report::Warn(ws) => ws.into_iter().for_each(|w| out.warn(w)),
        }
        let _ = out.tx.send(Event::ResourcesFullyLoaded {
            service: service_type,
            total_count: out.total.load(Ordering::Relaxed),
        });
        Ok(())
    }

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

// ── List calls ────────────────────────────────────────────────────────────────

async fn list_environments(client: &Client) -> Fetch<Vec<ContinuumEnvironment>> {
    let (rows, _) =
        read_pages!(client.list_environments(), items, usize::MAX, |e| Some(ContinuumEnvironment::from_entry(e)));
    Ok(rows)
}

struct LoadedEnvironment {
    env: ContinuumEnvironment,
    issues: Vec<ContinuumIssue>,
    findings: Vec<ContinuumFinding>,
    pentests: Vec<ContinuumPentest>,
    failures: Vec<(&'static str, String)>,
}

async fn load_environment(client: Client, mut env: ContinuumEnvironment) -> LoadedEnvironment {
    let mut failures = Vec::new();
    match client.get_environment().environment_id(&env.id).send().await {
        Ok(d) => env.apply_detail(&d),
        Err(e) => {
            let e = fail(&e);
            env.detail_error = Some(e.clone());
            failures.push(("Environment settings", e));
        }
    }
    let issues = match list_issues(&client, &env).await {
        Ok((rows, more)) => {
            env.issues = Listed::Read { more };
            rows
        }
        Err(e) => {
            env.issues = Listed::Failed(e.clone());
            failures.push(("Issues", e));
            vec![]
        }
    };
    let findings = match list_findings(&client, &env).await {
        Ok((rows, more)) => {
            env.findings = Listed::Read { more };
            rows
        }
        Err(e) => {
            env.findings = Listed::Failed(e.clone());
            failures.push(("Findings", e));
            vec![]
        }
    };
    let pentests = list_pentests(&client, &env).await.unwrap_or_else(|e| {
        failures.push(("Pentests", e));
        vec![]
    });
    LoadedEnvironment { env, issues, findings, pentests, failures }
}

async fn list_issues(client: &Client, env: &ContinuumEnvironment) -> Fetch<(Vec<ContinuumIssue>, bool)> {
    Ok(read_pages!(client.list_code_issues().environment_id(&env.id), items, MAX_ISSUES, |i| Some(
        ContinuumIssue::from_sdk(i, &env.id, &env.name)
    )))
}

async fn list_findings(client: &Client, env: &ContinuumEnvironment) -> Fetch<(Vec<ContinuumFinding>, bool)> {
    Ok(read_pages!(client.list_code_findings().environment_id(&env.id), items, MAX_FINDINGS, |f| Some(
        ContinuumFinding::from_sdk(f, &env.name)
    )))
}

async fn list_pentests(client: &Client, env: &ContinuumEnvironment) -> Fetch<Vec<ContinuumPentest>> {
    let (rows, _) = read_pages!(
        client.list_pentests().environment_id(&env.id),
        pentest_summaries,
        usize::MAX,
        |p| Some(ContinuumPentest::from_sdk(p, &env.name))
    );
    Ok(rows)
}

async fn list_policies(client: &Client) -> Fetch<Vec<ContinuumPolicy>> {
    let (rows, _) =
        read_pages!(client.list_supply_chain_policies(), policies, usize::MAX, ContinuumPolicy::from_sdk);
    Ok(rows)
}

async fn list_exceptions(client: &Client) -> Fetch<Vec<ContinuumException>> {
    let (rows, _) = read_pages!(client.list_supply_chain_policy_exceptions(), exceptions, usize::MAX, |e| Some(
        ContinuumException::from_sdk(e)
    ));
    Ok(rows)
}

/// The last week's decisions: denied first, then the ones only an audit rule
/// matched, then allowed; newest first within each.
async fn list_decisions(client: &Client) -> Fetch<(Vec<ContinuumDecision>, bool)> {
    let since = aws_smithy_types::DateTime::from_secs(now_secs() - DECISION_DAYS * 86_400);
    let (mut rows, more) = read_pages!(
        client.list_package_decisions().completed_after(since).max_results(100),
        decisions,
        MAX_DECISIONS,
        |d| Some(ContinuumDecision::from_sdk(d))
    );
    rows.sort_by(|a: &ContinuumDecision, b: &ContinuumDecision| {
        a.rank().cmp(&b.rank()).then(b.evaluated_secs.cmp(&a.evaluated_secs))
    });
    Ok((rows, more))
}

async fn list_integrations(client: &Client) -> Fetch<Vec<ContinuumIntegration>> {
    let (rows, _) = read_pages!(client.list_integrations(), items, usize::MAX, |i| Some(
        ContinuumIntegration::from_sdk(i)
    ));
    Ok(rows)
}

/// The account's collectors (one per region by quota) and the environments
/// each one feeds.
async fn list_collectors(client: &Client) -> Fetch<Vec<ContinuumCollector>> {
    let resp = client.list_collectors().send().await.map_err(|e| fail(&e))?;
    let mut out = Vec::new();
    for c in resp.items() {
        let mut col = ContinuumCollector::from_sdk(c);
        col.environments = collector_environments(client, &col.id, &col.arn).await;
        out.push(col);
    }
    Ok(out)
}

async fn collector_environments(client: &Client, id: &str, own: &str) -> Fetch<Vec<(String, String)>> {
    let (rows, _) = read_pages!(
        client.list_associated_environments().collector_id(id),
        associated_environments,
        usize::MAX,
        |e| Some(collector_environment(e, own))
    );
    Ok(rows)
}

/// `(name, id)`, the name saying which account when it isn't the
/// collector's own: a collector can feed several accounts, whose
/// environments often share a name.
pub fn collector_environment(e: &t::AssociatedEnvironment, collector_arn: &str) -> (String, String) {
    let account = |arn: &str| arn.split(':').nth(4).unwrap_or_default().to_string();
    let owner = account(e.environment_arn());
    let name = if owner.is_empty() || owner == account(collector_arn) {
        e.name().to_string()
    } else {
        format!("{} (account {owner})", e.name())
    };
    (name, e.environment_id().to_string())
}

// ── Environment ───────────────────────────────────────────────────────────────

/// Whether an environment's issues / findings could be read, and whether the
/// cap cut them short. Without this a denied call reads as "no issues".
#[derive(Debug, Clone, PartialEq)]
pub enum Listed {
    Read { more: bool },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumScan {
    pub id: String,
    pub status: String,
    pub origin: String,
    pub created: String,
    pub created_secs: i64,
    pub completed: Option<String>,
    pub failure: Option<String>,
}

impl ContinuumScan {
    pub fn from_sdk(s: &t::CodeScanSummary) -> Self {
        let stage = s.failure_stage().map(|f| format!("failed while {}", words(f.as_str())));
        let failure = match (stage, text(s.failure_message())) {
            (Some(a), Some(b)) => Some(format!("{a}: {b}")),
            (a, b) => a.or(b),
        };
        Self {
            id: s.scan_run_id().to_string(),
            status: s.status().as_str().to_string(),
            origin: s.origin().as_str().to_string(),
            created: when(s.created_at()),
            created_secs: s.created_at().secs(),
            completed: s.completed_at().map(when),
            failure,
        }
    }

    /// `✓ SUCCEEDED · scheduled · 2026-12-29 02:00 → 2026-12-29 02:41`.
    pub fn summary(&self) -> String {
        let mark = match self.status.as_str() {
            "SUCCEEDED" => "✓ ",
            "FAILED" => "✗ ",
            _ => "",
        };
        let end = self.completed.as_ref().map(|c| format!(" → {c}")).unwrap_or_default();
        format!("{mark}{} · {} · {}{end}", self.status, words(&self.origin), self.created)
    }
}

/// Where an environment's code comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumSource {
    pub integration_id: String,
    pub what: String,
}

#[derive(Debug, Clone)]
pub struct ContinuumEnvironment {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub status: String,
    pub status_message: Option<String>,
    pub created: String,
    pub updated: Option<String>,
    /// `GetEnvironment` failed: the settings are unknown, not unset.
    pub detail_error: Option<String>,
    pub sources: Vec<ContinuumSource>,
    pub scan_frequency: Option<String>,
    pub patch_policy: Option<String>,
    pub focus_mode: Option<String>,
    pub issue_budget: Option<i32>,
    pub allowed_domains: Vec<String>,
    pub collector_role: Option<String>,
    pub latest_scan: Option<ContinuumScan>,
    /// What pentests in this environment may reach, as `(label, ARN / name)`.
    pub pentest_resources: Vec<(String, String)>,
    pub target_domains: Vec<String>,
    pub issues: Listed,
    pub findings: Listed,
    pub tags: HashMap<String, String>,
}

impl ContinuumEnvironment {
    pub fn from_entry(e: &t::EnvironmentListEntry) -> Self {
        Self {
            id: e.environment_id().to_string(),
            arn: e.environment_arn().to_string(),
            name: e.name().to_string(),
            status: e.status().as_str().to_string(),
            status_message: None,
            created: when(e.created_at()),
            updated: None,
            detail_error: None,
            sources: vec![],
            scan_frequency: None,
            patch_policy: None,
            focus_mode: None,
            issue_budget: None,
            allowed_domains: vec![],
            collector_role: None,
            latest_scan: None,
            pentest_resources: vec![],
            target_domains: vec![],
            issues: Listed::Read { more: false },
            findings: Listed::Read { more: false },
            tags: HashMap::new(),
        }
    }

    pub fn apply_detail(&mut self, d: &aws_sdk_continuum::operation::get_environment::GetEnvironmentOutput) {
        self.status = d.status().as_str().to_string();
        self.status_message = text(d.status_message());
        self.updated = Some(when(d.updated_at()));
        self.tags = d.tags().cloned().unwrap_or_default();
        let Some(cfg) = d.configuration() else { return };
        if let Some(code) = cfg.code_configuration() {
            self.collector_role = code.collector_details().and_then(|c| text(c.collector_data_access_role_arn()));
            self.latest_scan = code.latest_scan().map(ContinuumScan::from_sdk);
            if let Some(src) = code.source_configuration() {
                for r in src.repository_sources() {
                    let branch = r.default_branch().map(|b| format!(" @ {b}")).unwrap_or_default();
                    self.sources.push(ContinuumSource {
                        integration_id: r.integration_id().to_string(),
                        what: format!("{}{branch}", r.repository()),
                    });
                }
                for s in src.s3_sources() {
                    let mut what = format!("S3 code: {}", s.code_prefix().unwrap_or("(whole bucket)"));
                    if let Some(c) = s.context_prefix() {
                        what.push_str(&format!(" · context: {c}"));
                    }
                    self.sources.push(ContinuumSource { integration_id: s.integration_id().to_string(), what });
                }
            }
            if let Some(e) = code.environment_configuration() {
                self.scan_frequency = text(e.scan_frequency());
                self.patch_policy = e.patch_creation_policy().map(|p| p.as_str().to_string());
                self.focus_mode = e.focus_mode().map(|f| f.as_str().to_string());
                self.issue_budget = e.issue_budget().map(|b| b.max_issues_per_scan());
                self.allowed_domains = e.network().map(|n| n.allowed_domains().to_vec()).unwrap_or_default();
            }
        }
        if let Some(p) = cfg.pentest_configuration() {
            self.target_domains = p.target_domain_ids().to_vec();
            if let Some(r) = p.aws_resources() {
                let rows = &mut self.pentest_resources;
                for v in r.vpcs() {
                    rows.push(kv("VPC", v.vpc_arn()));
                    rows.extend(v.subnet_arns().iter().map(|a| kv("Subnet", a.as_str())));
                    rows.extend(v.security_group_arns().iter().map(|a| kv("Security Group", a.as_str())));
                }
                rows.extend(r.iam_roles().iter().map(|a| kv("IAM Role", a.as_str())));
                rows.extend(r.lambda_function_arns().iter().map(|a| kv("Lambda Function", a.as_str())));
                rows.extend(r.secret_arns().iter().map(|a| kv("Secret", a.as_str())));
                rows.extend(r.log_groups().iter().map(|a| kv("Log Group", a.as_str())));
                rows.extend(r.s3_buckets().iter().map(|a| kv("S3 Bucket", a.as_str())));
            }
        }
    }

    fn scan_failed(&self) -> bool {
        self.latest_scan.as_ref().is_some_and(|s| s.status == "FAILED")
    }
}

crate::sections! {
    pub enum ContinuumEnvSection,
    pub static CONTINUUM_ENV_SECTIONS = [
        Overview "Overview",
        Issues "Issues",
        Sources "Sources",
        Scans "Scans" => crate::app::App::trigger_continuum_scans_load,
        Tags "Tags",
    ]
}

impl Resource for ContinuumEnvironment {
    resource_common!(ENV_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_ENV_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        let scan = self.latest_scan.as_ref()?;
        Some(format!("scan {} {}", words(&scan.status), scan.completed.as_ref().unwrap_or(&scan.created)))
    }
    /// An active environment whose last scan failed is finding nothing new.
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            _ if self.scan_failed() => ResourceState::Unavailable,
            "ACTIVE" => ResourceState::Available,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        if self.scan_failed() {
            "scan failed".to_string()
        } else {
            native_state_label(&self.status, || self.state())
        }
    }
    fn search_text(&self) -> String {
        let src: Vec<&str> = self.sources.iter().map(|s| s.what.as_str()).collect();
        let tags: Vec<String> = self.tags.iter().map(|(k, v)| format!("{k}:{v}")).collect();
        format!("{} {} {} {} {}", self.name, self.id, self.state_label(), src.join(" "), tags.join(" "))
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Environment ID", self.id.as_str()), kv("ARN", self.arn.as_str()), kv("Status", self.status.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws continuum get-environment --environment-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut r: Vec<_> = self.sources.iter().map(|s| kv("Source", s.integration_id.as_str())).collect();
        r.extend(self.collector_role.iter().map(|a| kv("Collector Role", a.as_str())));
        r.extend(self.pentest_resources.iter().cloned());
        r
    }
}

/// `ListCodeScans`, newest first.
pub async fn fetch_continuum_scans(client: Client, env: String) -> Fetch<(Vec<ContinuumScan>, bool)> {
    let (mut rows, more) = read_pages!(client.list_code_scans().environment_id(env), scans, MAX_SCANS, |s| Some(
        ContinuumScan::from_sdk(s)
    ));
    rows.sort_by_key(|s: &ContinuumScan| std::cmp::Reverse(s.created_secs));
    Ok((rows, more))
}

// ── Issue ─────────────────────────────────────────────────────────────────────

/// `GITHUB acme/storefront @ main (9f2c1ab)`.
/// `P1D` → `every day (P1D)`. Anything but a plain day, week or hour count
/// stays as AWS wrote it.
pub fn frequency_text(raw: &str) -> String {
    let count = |prefix: &str, unit: char| -> Option<u32> { raw.strip_prefix(prefix)?.strip_suffix(unit)?.parse().ok() };
    let (n, unit) = match (count("PT", 'H'), count("P", 'D'), count("P", 'W')) {
        (Some(n), _, _) => (n, "hour"),
        (_, Some(n), _) => (n, "day"),
        (_, _, Some(n)) => (n, "week"),
        _ => return raw.to_string(),
    };
    if n == 1 { format!("every {unit} ({raw})") } else { format!("every {n} {unit}s ({raw})") }
}

fn repo_text(r: &t::CodeSourceRepository) -> String {
    let mut s = format!("{} {}", r.provider().as_str(), r.repository());
    if let Some(b) = r.branch() {
        s.push_str(&format!(" @ {b}"));
    }
    if let Some(c) = r.commit_sha() {
        s.push_str(&format!(" ({})", c.chars().take(7).collect::<String>()));
    }
    s
}

#[derive(Debug, Clone)]
pub struct ContinuumIssue {
    pub id: String,
    pub arn: String,
    pub env_id: String,
    pub env_name: String,
    pub name: String,
    /// Empty until Continuum has scored it.
    pub severity: String,
    pub confidence: Option<i32>,
    pub status: String,
    pub phase: Option<String>,
    pub status_reason: Option<String>,
    pub status_message: Option<String>,
    pub repository: Option<String>,
    pub integration_id: Option<String>,
    pub created: String,
    pub created_secs: i64,
    pub updated: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ContinuumIssue {
    pub fn from_sdk(i: &t::IssueSummary, env_id: &str, env_name: &str) -> Self {
        Self {
            id: i.issue_id().to_string(),
            arn: i.issue_arn().to_string(),
            env_id: env_id.to_string(),
            env_name: env_name.to_string(),
            name: i.name().to_string(),
            severity: i.severity().map(|s| s.as_str().to_string()).unwrap_or_default(),
            confidence: i.confidence(),
            status: i.status().as_str().to_string(),
            phase: i.phase().map(|p| p.as_str().to_string()),
            status_reason: i.status_reason().map(|r| r.as_str().to_string()),
            status_message: text(i.status_message()),
            repository: i.source_repository().map(repo_text),
            integration_id: i.source_repository().map(|r| r.integration_id().to_string()),
            created: when(i.created_at()),
            created_secs: i.created_at().secs(),
            updated: i.updated_at().map(when),
            tags: HashMap::new(),
        }
    }

    /// How far Continuum has got: `in progress (remediation)`. COMPLETED
    /// means it finished its work, **not** that the fix was merged.
    pub fn progress(&self) -> String {
        match &self.phase {
            Some(p) if self.status != "COMPLETED" => format!("{} ({})", words(&self.status), words(p)),
            _ => words(&self.status),
        }
    }
}

crate::sections! {
    pub enum ContinuumIssueSection,
    pub static CONTINUUM_ISSUE_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_continuum_issue_load,
        Findings "Findings" => crate::app::App::trigger_continuum_issue_load,
        Patches "Patches" => crate::app::App::trigger_continuum_issue_load,
    ]
}

impl Resource for ContinuumIssue {
    resource_common!(ISSUE_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_ISSUE_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {}", self.progress(), self.env_name))
    }
    fn state(&self) -> ResourceState {
        severity_state(&self.severity)
    }
    /// The severity, so `F` filters by it (the API can't).
    fn state_label(&self) -> String {
        if self.severity.is_empty() { "unscored".to_string() } else { self.severity.to_lowercase() }
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {}",
            self.name,
            self.id,
            self.state_label(),
            self.progress(),
            self.env_name,
            self.repository.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Issue ID", self.id.as_str()), kv("ARN", self.arn.as_str()), kv("Severity", self.state_label())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws continuum get-code-issue --environment-id {} --issue-id {}",
            shell_quote(&self.env_id),
            shell_quote(&self.id)
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Environment", self.env_id.as_str())]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumPatchDelivery {
    pub status: String,
    pub total: i32,
    pub succeeded: i32,
    pub failed: i32,
    pub failure_reasons: Vec<String>,
    pub skipped_reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumArtifact {
    pub id: String,
    pub kind: String,
    pub producer: Option<String>,
    pub bytes: i64,
    pub created: String,
}

#[derive(Debug, Clone)]
pub struct ContinuumIssueDetail {
    pub synopsis: String,
    pub summary: Option<String>,
    pub severity_reasoning: Option<String>,
    pub finding_ids: Vec<String>,
    pub evidence: Option<String>,
    pub patch: Option<ContinuumPatchDelivery>,
    pub artifacts: Fetch<(Vec<ContinuumArtifact>, bool)>,
}

impl ContinuumIssueDetail {
    pub fn from_sdk(
        d: &aws_sdk_continuum::operation::get_code_issue::GetCodeIssueOutput,
        artifacts: Fetch<(Vec<ContinuumArtifact>, bool)>,
    ) -> Self {
        let reasons = |rs: &[t::DeliveryReason]| rs.iter().map(|r| r.as_str().to_string()).collect::<Vec<_>>();
        Self {
            synopsis: d.synopsis().to_string(),
            summary: text(d.summary()),
            severity_reasoning: text(d.severity_reasoning()),
            finding_ids: d.finding_ids().to_vec(),
            evidence: d.evidence_availability().map(|e| e.as_str().to_string()),
            patch: d.patch_delivery().map(|p| ContinuumPatchDelivery {
                status: p.status().as_str().to_string(),
                total: p.patch_count(),
                succeeded: p.succeeded_count(),
                failed: p.failed_count(),
                failure_reasons: reasons(p.failure_reasons()),
                skipped_reasons: reasons(p.skipped_reasons()),
            }),
            artifacts,
        }
    }
}

pub async fn fetch_continuum_issue(client: Client, env: String, id: String) -> Fetch<ContinuumIssueDetail> {
    let (detail, artifacts) = tokio::join!(
        client.get_code_issue().environment_id(&env).issue_id(&id).send(),
        list_artifacts(&client, &env, &id),
    );
    Ok(ContinuumIssueDetail::from_sdk(&detail.map_err(|e| fail(&e))?, artifacts))
}

/// What Continuum produced for an issue. Listed only: the contents
/// (`GetCodeIssueArtifact`) hold exploit proofs and patches of private code.
async fn list_artifacts(client: &Client, env: &str, id: &str) -> Fetch<(Vec<ContinuumArtifact>, bool)> {
    Ok(read_pages!(
        client.list_code_issue_artifacts().environment_id(env).issue_id(id),
        items,
        MAX_ARTIFACTS,
        |a| Some(ContinuumArtifact {
            id: a.artifact_id().to_string(),
            kind: a.artifact_type().as_str().to_string(),
            producer: a.producer().map(|p| p.agent().to_string()),
            bytes: a.content_size_bytes(),
            created: when(a.created_at()),
        })
    ))
}

// ── Finding ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContinuumFinding {
    pub id: String,
    pub arn: String,
    pub env_id: String,
    pub env_name: String,
    pub title: String,
    pub severity: String,
    pub status: String,
    pub status_message: Option<String>,
    pub discard_reason: Option<String>,
    pub discard_reasoning: Option<String>,
    pub not_pursued_reason: Option<String>,
    pub duplicate_of: Option<String>,
    pub issue_id: Option<String>,
    pub source: String,
    /// The finding's id in the tool that reported it.
    pub source_id: String,
    pub integration_id: Option<String>,
    /// A customer submitted it, rather than Continuum's own scanner.
    pub submitted: bool,
    pub category: Option<String>,
    pub file_path: Option<String>,
    pub repository: Option<String>,
    pub scan_run_id: Option<String>,
    pub reported: String,
    pub created_secs: i64,
    pub completed: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ContinuumFinding {
    pub fn from_sdk(f: &t::FindingSummary, env_name: &str) -> Self {
        Self {
            id: f.finding_id().to_string(),
            arn: f.finding_arn().to_string(),
            env_id: f.environment_id().to_string(),
            env_name: env_name.to_string(),
            title: f.title().to_string(),
            severity: f.severity().as_str().to_string(),
            status: f.status().as_str().to_string(),
            status_message: text(f.status_message()),
            discard_reason: f.discard_reason().map(|r| r.as_str().to_string()),
            discard_reasoning: text(f.discard_reasoning()),
            not_pursued_reason: f.not_pursued_reason().map(|r| r.as_str().to_string()),
            duplicate_of: text(f.duplicate_of_issue_id()),
            issue_id: text(f.created_issue_id()),
            source: f.source().to_string(),
            source_id: f.source_finding_id().to_string(),
            integration_id: f.source_repository().map(|r| r.integration_id().to_string()),
            submitted: f.r#type().as_str() == "CUSTOMER_CODE_VULN",
            category: text(f.category()),
            file_path: text(f.file_path()),
            repository: f.source_repository().map(repo_text),
            scan_run_id: text(f.scan_run_id()),
            reported: when(f.reported_at()),
            created_secs: f.created_at().secs(),
            completed: f.completed_at().map(when),
            tags: HashMap::new(),
        }
    }

    /// Discarded or not pursued: Continuum isn't working on it, whatever
    /// severity its producer gave it.
    pub fn set_aside(&self) -> bool {
        matches!(self.status.as_str(), "DISCARDED" | "NOT_PURSUED")
    }
}

crate::sections! {
    pub enum ContinuumFindingSection,
    pub static CONTINUUM_FINDING_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_continuum_finding_load,
        Validation "Validation" => crate::app::App::trigger_continuum_finding_load,
        Fix "Fix" => crate::app::App::trigger_continuum_finding_load,
    ]
}

impl Resource for ContinuumFinding {
    resource_common!(FINDING_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_FINDING_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.title
    }
    fn list_summary(&self) -> Option<String> {
        let place = self.file_path.as_deref().or(self.repository.as_deref()).unwrap_or(&self.env_name);
        Some(format!("{} · {place}", words(&self.status)))
    }
    fn state(&self) -> ResourceState {
        if self.set_aside() { ResourceState::Stopped } else { severity_state(&self.severity) }
    }
    /// The severity, or `discarded` / `not pursued`: a critical that turned
    /// out to be a false positive shouldn't answer to `F` critical.
    fn state_label(&self) -> String {
        words(if self.set_aside() { &self.status } else { &self.severity })
    }
    fn search_text(&self) -> String {
        [
            Some(self.title.as_str()),
            Some(self.id.as_str()),
            Some(self.severity.as_str()),
            Some(self.status.as_str()),
            Some(self.source.as_str()),
            Some(self.env_name.as_str()),
            self.submitted.then_some("submitted"),
            self.category.as_deref(),
            self.file_path.as_deref(),
            self.repository.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Finding ID", self.id.as_str()), kv("ARN", self.arn.as_str()), kv("Status", self.status.as_str())]
    }
    /// The list call, not `get-code-finding`: that one prints the vulnerable
    /// code, which can be a credential.
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws continuum list-code-findings --environment-id {} --query {}",
            shell_quote(&self.env_id),
            shell_quote(&format!("items[?findingId=='{}']", self.id))
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut r = vec![kv("Environment", self.env_id.as_str())];
        r.extend(self.issue_id.iter().map(|i| kv("Issue", i.as_str())));
        r.extend(self.duplicate_of.iter().map(|i| kv("Duplicate Of", i.as_str())));
        r
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContinuumValidation {
    pub verdict: String,
    pub blocking_reason: Option<String>,
    pub confidence: Option<f64>,
    pub rationale: Option<String>,
    pub severity_adjustment: Option<String>,
    pub mitigating_controls: Vec<String>,
    pub preconditions: Vec<String>,
    /// `file:line`, never the snippet.
    pub evidence: Vec<String>,
}

/// One entry of an OCSF finding's `vulnerabilities`.
#[derive(Debug, Clone, Default)]
pub struct ContinuumVulnerability {
    pub title: String,
    pub description: Option<String>,
    pub ids: Vec<String>,
    pub cvss: Option<f64>,
    pub fix_coverage: Option<String>,
    pub locations: Vec<String>,
    pub remediation: Option<String>,
    pub references: Vec<String>,
    pub packages: Vec<String>,
}

/// `GetCodeFinding`. The code itself (`vulnerableCode`, evidence snippets,
/// `vulnerabilities[].code`) is deliberately not kept: for a hard-coded
/// credential it **is** the credential.
#[derive(Debug, Clone, Default)]
pub struct ContinuumFindingDetail {
    pub summary: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub cwe: Vec<String>,
    pub owasp: Option<String>,
    pub cve: Option<String>,
    pub cvss: Option<f64>,
    pub mitre: Vec<String>,
    pub location: Option<String>,
    pub has_code: bool,
    pub product: Option<String>,
    pub first_seen: Option<String>,
    pub inputs: Vec<String>,
    pub steps: Vec<String>,
    pub validation: Option<ContinuumValidation>,
    pub mitigation: Option<String>,
    pub references: Vec<String>,
    pub packages: Vec<String>,
    pub vulnerabilities: Vec<ContinuumVulnerability>,
    /// `(name, uid)`: the uid is an ARN for an AWS resource, and jumps.
    pub resources: Vec<(String, String)>,
    pub posture: Vec<(String, String)>,
}

/// `src/a.rs:10-14`.
fn location(path: Option<&str>, start: Option<i32>, end: Option<i32>) -> Option<String> {
    let mut s = path.filter(|p| !p.is_empty())?.to_string();
    if let Some(a) = start {
        s.push_str(&format!(":{a}"));
        if let Some(b) = end.filter(|b| *b != a) {
            s.push_str(&format!("-{b}"));
        }
    }
    Some(s)
}

/// `lodash 4.17.20 → fixed in 4.17.21 (npm)`.
fn package_text(p: &t::AffectedPackage) -> String {
    let mut s = p.name().to_string();
    if let Some(v) = p.version() {
        s.push_str(&format!(" {v}"));
    }
    s.push_str(&match p.fixed_in_version() {
        Some(f) => format!(" → fixed in {f}"),
        None => " · no fixed version given".to_string(),
    });
    if let Some(m) = p.package_manager() {
        s.push_str(&format!(" ({m})"));
    }
    s
}

impl ContinuumFindingDetail {
    pub fn from_sdk(f: &aws_sdk_continuum::operation::get_code_finding::GetCodeFindingOutput) -> Self {
        let category = match (text(f.category()), text(f.sub_category())) {
            (Some(a), Some(b)) => Some(format!("{a} / {b}")),
            (a, b) => a.or(b),
        };
        let product: Vec<&str> =
            [f.product_vendor_name(), f.product_name(), f.product_version()].into_iter().flatten().collect();
        let mut posture = Vec::new();
        if let Some(p) = f.posture() {
            for (k, v) in [
                ("Application", p.application()),
                ("Application ID", p.application_uid()),
                ("Application Version", p.application_version()),
                ("Control", p.control()),
                ("Control Description", p.description()),
                ("Compliance Status", p.status()),
                ("Remediation", p.remediation()),
            ] {
                posture.extend(text(v).map(|v| kv(k, v)));
            }
            posture.extend(p.standards().iter().map(|s| kv("Standard", s.as_str())));
            posture.extend(p.requirements().iter().map(|s| kv("Requirement", s.as_str())));
            posture.extend(p.checks().iter().map(|c| {
                let parts: Vec<&str> = [c.name(), c.description()].into_iter().flatten().collect();
                kv(&format!("Check {}", c.uid().unwrap_or("—")), parts.join(" — "))
            }));
            posture.extend(p.remediation_references().iter().map(|s| kv("Reference", s.as_str())));
        }
        Self {
            summary: text(f.summary()),
            description: text(f.detailed_description()),
            category,
            cwe: f.cwe_ids().to_vec(),
            owasp: text(f.owasp_category()),
            cve: text(f.cve_id()),
            cvss: f.cvss_base_score(),
            mitre: f.mitre_techniques().to_vec(),
            location: location(f.file_path(), f.line_number(), f.end_line()),
            has_code: f.vulnerable_code().is_some_and(|c| !c.is_empty()),
            product: (!product.is_empty()).then(|| product.join(" ")),
            first_seen: f.first_seen_at().map(when),
            inputs: f.relevant_inputs().to_vec(),
            steps: f.steps_to_reproduce().to_vec(),
            validation: f.validation().map(|v| ContinuumValidation {
                verdict: v.verdict().as_str().to_string(),
                blocking_reason: v.blocking_reason().map(|b| b.as_str().to_string()).filter(|b| b != "NONE"),
                confidence: v.confidence(),
                rationale: text(v.rationale()),
                severity_adjustment: v.severity_adjustment().map(|s| s.as_str().to_string()),
                mitigating_controls: v.mitigating_controls().to_vec(),
                preconditions: v.preconditions().to_vec(),
                evidence: v.evidence().iter().filter_map(|e| location(e.file(), e.line(), None)).collect(),
            }),
            mitigation: text(f.mitigation()),
            references: f.remediation_references().to_vec(),
            packages: f.affected_packages().iter().map(package_text).collect(),
            vulnerabilities: f
                .vulnerabilities()
                .iter()
                .map(|v| ContinuumVulnerability {
                    title: v.title().or(v.cve_id()).or(v.cwe_id()).unwrap_or("Vulnerability").to_string(),
                    description: text(v.description()).or_else(|| text(v.details())),
                    ids: [v.cve_id(), v.cwe_id()]
                        .into_iter()
                        .flatten()
                        .map(str::to_string)
                        .chain(v.additional_cwe_ids().iter().cloned())
                        .collect(),
                    cvss: v.cvss_base_score(),
                    fix_coverage: text(v.fix_coverage()),
                    locations: v
                        .locations()
                        .iter()
                        .filter_map(|l| location(l.file_path(), l.start_line(), l.end_line()))
                        .collect(),
                    remediation: text(v.remediation()),
                    references: v.remediation_references().to_vec(),
                    packages: v.affected_packages().iter().map(package_text).collect(),
                })
                .collect(),
            resources: f
                .resources()
                .iter()
                .map(|r| {
                    let mut name = r.name().or(r.uid()).unwrap_or("Resource").to_string();
                    // An image is named by its whole digest: 12 characters
                    // identify it, and the ARN beside it has the rest.
                    if let Some(at) = name.find("@sha256:") {
                        name = name.chars().take(name[..at].chars().count() + 8 + 12).collect();
                    }
                    name.extend(r.r#type().map(|t| format!(" ({t})")));
                    (name, r.uid().or(r.region()).unwrap_or("—").to_string())
                })
                .collect(),
            posture,
        }
    }
}

pub async fn fetch_continuum_finding(client: Client, env: String, id: String) -> Fetch<ContinuumFindingDetail> {
    let resp =
        client.get_code_finding().environment_id(env).finding_id(id).send().await.map_err(|e| fail(&e))?;
    Ok(ContinuumFindingDetail::from_sdk(&resp))
}

// ── Supply chain: policies and exceptions ─────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContinuumPolicy {
    pub id: String,
    pub arn: String,
    pub name: String,
    /// `Some` for a service-managed policy (the malicious-package baseline).
    pub managed_by: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ContinuumPolicy {
    pub fn from_sdk(e: &t::PolicyListEntry) -> Option<Self> {
        match e {
            t::PolicyListEntry::ManagedPolicy(p) => Some(Self {
                id: p.id().to_string(),
                arn: p.arn().to_string(),
                name: p.name().to_string(),
                managed_by: Some(p.managed_by().to_string()),
                created: None,
                updated: None,
                tags: HashMap::new(),
            }),
            t::PolicyListEntry::Policy(p) => Some(Self {
                id: p.id().to_string(),
                arn: p.arn().to_string(),
                name: p.name().to_string(),
                managed_by: None,
                created: Some(when(p.created_at())),
                updated: Some(when(p.updated_at())),
                tags: HashMap::new(),
            }),
            _ => None,
        }
    }
}

crate::sections! {
    pub enum ContinuumPolicySection,
    pub static CONTINUUM_POLICY_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_continuum_policy_load,
        Exceptions "Exceptions",
        Tags "Tags" => crate::app::App::trigger_continuum_policy_load,
    ]
}

impl Resource for ContinuumPolicy {
    resource_common!(POLICY_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_POLICY_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(match &self.managed_by {
            Some(m) => format!("policy · managed by {m}"),
            None => "policy".to_string(),
        })
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn search_text(&self) -> String {
        format!("{} {} policy {}", self.name, self.id, self.managed_by.as_deref().unwrap_or("customer managed"))
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Policy ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        let op = if self.managed_by.is_some() { "get-supply-chain-managed-policy" } else { "get-supply-chain-policy" };
        Some(format!("aws continuum {op} --id {}", shell_quote(&self.id)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumRule {
    pub id: String,
    pub mode: String,
    /// Every one must hold for the rule to deny.
    pub conditions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumPolicyDetail {
    pub description: Option<String>,
    pub rules: Vec<ContinuumRule>,
    pub tags: HashMap<String, String>,
}

/// `inspector severity at least HIGH`, `package identity matches npm/left-pad >=1.0`.
fn condition_text(c: &t::Condition) -> String {
    let value = match c.value() {
        Some(t::ConditionValue::Severity(s)) => s.as_str().to_string(),
        Some(t::ConditionValue::StringValue(s)) => s.clone(),
        Some(t::ConditionValue::StringSet(s)) => s.join(", "),
        Some(t::ConditionValue::PackageIdentity(p)) => {
            let mut s = format!("{}/{}", p.ecosystem(), p.name());
            // Either narrows the match; showing the bare name would overstate it.
            s.extend(p.version().map(|v| format!(" version {v}")));
            s.extend(p.version_range().map(|r| format!(" range {r}")));
            s
        }
        Some(_) => "(a value this version of neboto doesn't know)".to_string(),
        None => String::new(),
    };
    let op = match c.operator().as_str() {
        // `malicious` and `on CISA KEV` already say it.
        "PRESENT" => String::new(),
        "EQUALS" => "is".to_string(),
        "NOT_EQUALS" => "is not".to_string(),
        other => words(other),
    };
    let signal = match c.signal().as_str() {
        "KEV" => "on CISA KEV".to_string(),
        other => words(other),
    };
    [signal, op, value].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

impl ContinuumPolicyDetail {
    pub fn from_policy(p: Option<&t::SupplyChainPolicy>, tags: HashMap<String, String>) -> Self {
        Self {
            description: p.and_then(|p| text(p.description())),
            rules: p
                .map(|p| {
                    p.rules()
                        .iter()
                        .map(|r| ContinuumRule {
                            id: r.rule_id().to_string(),
                            mode: r.enforcement_mode().as_str().to_string(),
                            conditions: r
                                .deny_when()
                                .map(|d| d.all_of().iter().map(condition_text).collect())
                                .unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            tags,
        }
    }
}

pub async fn fetch_continuum_policy(client: Client, id: String, managed: bool) -> Fetch<ContinuumPolicyDetail> {
    if managed {
        let r = client.get_supply_chain_managed_policy().id(id).send().await.map_err(|e| fail(&e))?;
        Ok(ContinuumPolicyDetail::from_policy(r.policy(), HashMap::new()))
    } else {
        let r = client.get_supply_chain_policy().id(id).send().await.map_err(|e| fail(&e))?;
        Ok(ContinuumPolicyDetail::from_policy(r.policy(), r.tags().cloned().unwrap_or_default()))
    }
}

#[derive(Debug, Clone)]
pub struct ContinuumException {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub policy_arn: String,
    pub rule_ids: Vec<String>,
    pub status: String,
    pub expires: String,
    pub expires_secs: i64,
    pub created: String,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContinuumException {
    pub fn from_sdk(e: &t::PolicyExceptionSummary) -> Self {
        Self {
            id: e.id().to_string(),
            arn: e.arn().to_string(),
            name: e.name().to_string(),
            policy_arn: e.policy_arn().to_string(),
            rule_ids: e.rule_ids().to_vec(),
            status: e.status().as_str().to_string(),
            expires: when(e.expires_at()),
            expires_secs: e.expires_at().secs(),
            created: when(e.created_at()),
            updated: when(e.updated_at()),
            tags: HashMap::new(),
        }
    }

    /// Active with under a week left: AWS's console calls it "Expires soon".
    pub fn expires_soon(&self) -> bool {
        self.status == "ACTIVE" && self.expires_secs - now_secs() < 7 * 86_400
    }
}

impl Resource for ContinuumException {
    resource_common!(EXCEPTION_TYPE);
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("exception · until {}", self.expires))
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" if self.expires_soon() => ResourceState::Pending,
            "ACTIVE" => ResourceState::Available,
            "EXPIRED" => ResourceState::Stopped,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        if self.expires_soon() { "expires soon".to_string() } else { words(&self.status) }
    }
    fn search_text(&self) -> String {
        format!("{} {} exception {} {}", self.name, self.id, self.state_label(), self.rule_ids.join(" "))
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            kv("Exception ID", self.id.as_str()),
            kv("Name", self.name.as_str()),
            kv("ARN", self.arn.as_str()),
            kv("Status", self.state_label()),
            kv("Expires", self.expires.as_str()),
            kv("", ""),
            kv("Policy", self.policy_arn.as_str()),
        ];
        rows.extend(self.rule_ids.iter().map(|r| kv("Suppresses Rule", r.as_str())));
        rows.push(kv("", "· it only suppresses these rules; it never allows a package by itself"));
        rows.push(kv("", ""));
        rows.push(kv("Created", self.created.as_str()));
        rows.push(kv("Updated", self.updated.as_str()));
        rows
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws continuum get-supply-chain-policy-exception --id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Policy", self.policy_arn.as_str())]
    }
}

// ── Supply chain: package decisions ───────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContinuumDecision {
    pub id: String,
    /// The package URL: `pkg:npm/left-pad@1.3.0`.
    pub purl: String,
    pub evaluated_action: String,
    pub enforcement_action: String,
    pub mode: String,
    pub reason: String,
    pub evaluated: String,
    pub evaluated_secs: i64,
    pub tags: HashMap<String, String>,
}

impl ContinuumDecision {
    pub fn from_sdk(d: &t::PackageDecisionSummary) -> Self {
        Self {
            id: d.decision_id().to_string(),
            purl: d.canonical_purl().to_string(),
            evaluated_action: d.evaluated_action().as_str().to_string(),
            enforcement_action: d.enforcement_action().as_str().to_string(),
            mode: d.enforcement_mode().as_str().to_string(),
            reason: d.reason().as_str().to_string(),
            evaluated: when(d.evaluated_at()),
            evaluated_secs: d.evaluated_at().secs(),
            tags: HashMap::new(),
        }
    }

    fn rank(&self) -> u8 {
        match (self.enforcement_action.as_str(), self.evaluated_action.as_str()) {
            ("DENY", _) => 0,
            (_, "DENY") => 1,
            _ => 2,
        }
    }
}

crate::sections! {
    pub enum ContinuumDecisionSection,
    pub static CONTINUUM_DECISION_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_continuum_evidence_load,
        Evidence "Evidence" => crate::app::App::trigger_continuum_evidence_load,
    ]
}

impl Resource for ContinuumDecision {
    resource_common!(DECISION_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_DECISION_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.purl
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {}", words(&self.reason), self.evaluated))
    }
    fn state(&self) -> ResourceState {
        match self.rank() {
            0 => ResourceState::Unavailable,
            1 => ResourceState::Pending,
            _ if self.enforcement_action == "ALLOW" => ResourceState::Available,
            _ => ResourceState::Unknown(self.enforcement_action.clone()),
        }
    }
    /// `denied`, `audit only` (a rule said deny but only in audit mode, so
    /// the package was let through), `allowed`.
    fn state_label(&self) -> String {
        match self.rank() {
            0 => "denied".to_string(),
            1 => "audit only".to_string(),
            _ if self.enforcement_action == "ALLOW" => "allowed".to_string(),
            _ => words(&self.enforcement_action),
        }
    }
    fn search_text(&self) -> String {
        format!("{} {} {} {}", self.purl, self.id, self.state_label(), words(&self.reason))
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Package", self.purl.as_str()), kv("Decision", self.state_label())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws continuum list-decision-evidence --decision-id {}", shell_quote(&self.id)))
    }
}

/// Why a decision came out as it did, as ready-made row groups.
#[derive(Debug, Clone, PartialEq)]
pub enum ContinuumEvidence {
    Baseline { arn: String, vulnerabilities: Vec<String> },
    Rule { policy_arn: String, rule_id: String, mode: String },
    Exception { arn: String, policy_arn: String, rule_ids: Vec<String> },
}

impl ContinuumEvidence {
    pub fn from_sdk(e: &t::DecisionEvidence) -> Option<Self> {
        match e {
            t::DecisionEvidence::MandatoryBaseline(b) => Some(Self::Baseline {
                arn: b.baseline_arn().to_string(),
                vulnerabilities: b.vulnerability_ids().to_vec(),
            }),
            t::DecisionEvidence::PolicyRuleMatch(r) => Some(Self::Rule {
                policy_arn: r.policy_arn().to_string(),
                rule_id: r.rule_id().to_string(),
                mode: r.enforcement_mode().as_str().to_string(),
            }),
            t::DecisionEvidence::PolicyException(x) => Some(Self::Exception {
                arn: x.exception_arn().to_string(),
                policy_arn: x.policy_arn().to_string(),
                rule_ids: x.rule_ids().to_vec(),
            }),
            _ => None,
        }
    }
}

pub async fn fetch_continuum_evidence(client: Client, id: String) -> Fetch<Vec<ContinuumEvidence>> {
    let (rows, _) = read_pages!(
        client.list_decision_evidence().decision_id(id),
        evidence,
        usize::MAX,
        ContinuumEvidence::from_sdk
    );
    Ok(rows)
}

// ── Pentests ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContinuumPentest {
    pub id: String,
    pub env_id: String,
    pub env_name: String,
    pub title: String,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ContinuumPentest {
    pub fn from_sdk(p: &t::PentestSummary, env_name: &str) -> Self {
        Self {
            id: p.pentest_id().to_string(),
            env_id: p.environment_id().to_string(),
            env_name: env_name.to_string(),
            title: p.title().to_string(),
            created: p.created_at().map(when),
            updated: p.updated_at().map(when),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContinuumPentestSection,
    pub static CONTINUUM_PENTEST_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_continuum_pentest_load,
        Findings "Findings" => crate::app::App::trigger_continuum_pentest_load,
        Runs "Runs" => crate::app::App::trigger_continuum_pentest_load,
        Scope "Scope" => crate::app::App::trigger_continuum_pentest_load,
    ]
}

impl Resource for ContinuumPentest {
    resource_common!(PENTEST_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTINUUM_PENTEST_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.title
    }
    fn list_summary(&self) -> Option<String> {
        Some(self.env_name.clone())
    }
    /// The saved configuration has no state; its runs do.
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn search_text(&self) -> String {
        format!("{} {} {} pentest", self.title, self.id, self.env_name)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Pentest ID", self.id.as_str()), kv("Environment", self.env_id.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws continuum batch-get-pentests --environment-id {} --pentest-ids {}",
            shell_quote(&self.env_id),
            shell_quote(&self.id)
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Environment", self.env_id.as_str())]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumRun {
    pub id: String,
    pub status: String,
    pub kind: String,
    pub created: String,
    pub created_secs: i64,
    pub updated: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContinuumPentestFinding {
    pub id: String,
    pub name: String,
    pub risk: String,
    pub risk_type: Option<String>,
    pub status: String,
    pub confidence: Option<String>,
    pub validation: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ContinuumPentestDetail {
    /// The saved configuration, flattened to rows.
    pub scope: Fetch<Vec<(String, String)>>,
    /// Newest first.
    pub runs: Vec<ContinuumRun>,
    pub runs_more: bool,
    /// The newest full run's findings, worst first.
    pub findings: Fetch<(Vec<ContinuumPentestFinding>, bool)>,
}

impl ContinuumPentestDetail {
    /// The run whose findings are shown. A REVALIDATION run only rechecks
    /// old findings, so its list isn't the test's result.
    pub fn findings_run(runs: &[ContinuumRun]) -> Option<&ContinuumRun> {
        runs.iter().find(|r| r.kind != "REVALIDATION")
    }
}

/// Every field of the saved test but two: custom header **values** and the
/// MFA forwarding address stay out (a header is often a credential).
pub fn pentest_scope_rows(p: &t::Pentest) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if let Some(a) = p.assets() {
        rows.extend(a.endpoints().iter().filter_map(|e| e.uri()).map(|u| kv("Target", u)));
        for x in a.actors() {
            let mut v = x.identifier().unwrap_or("—").to_string();
            if let Some(d) = x.description() {
                v.push_str(&format!(" — {d}"));
            }
            rows.push(kv("Actor", v));
            rows.extend(x.uris().iter().map(|u| kv("  Actor URL", u.as_str())));
            if let Some(auth) = x.authentication() {
                // The value is a reference (role, function or secret ARN).
                let kind = auth.provider_type().map(|k| words(k.as_str())).unwrap_or_else(|| "unknown".into());
                rows.push(kv(&format!("  Signs In With ({kind})"), auth.value().unwrap_or("—")));
            }
        }
        rows.extend(a.source_code().iter().filter_map(|s| s.s3_location()).map(|s| kv("Source Code", s)));
        rows.extend(a.integrated_repositories().iter().map(|r| {
            let b = r.branch().map(|b| format!(" @ {b}")).unwrap_or_default();
            kv("Repository", format!("{}{b}", r.provider_resource_id()))
        }));
        rows.extend(a.documents().iter().filter_map(|d| d.s3_location()).map(|s| kv("Document", s)));
        rows.extend(a.trusted_ca_certificates().iter().filter_map(|c| c.source()).map(|s| match s {
            t::PentestCaCertificateSource::S3Location(l) => kv("Trusted CA", l.as_str()),
            _ => kv("Trusted CA", "inline PEM"),
        }));
        rows.extend(a.client_certificates().iter().map(|c| kv(&format!("Client Cert {}", c.name()), c.secret_arn())));
    }
    if let Some(v) = p.vpc_config() {
        rows.extend(v.vpc_arn().map(|a| kv("VPC", a)));
        rows.extend(v.subnet_arns().iter().map(|a| kv("Subnet", a.as_str())));
        rows.extend(v.security_group_arns().iter().map(|a| kv("Security Group", a.as_str())));
    }
    if let Some(n) = p.network_traffic_config() {
        rows.extend(n.rules().iter().map(|r| {
            let effect = r.effect().map(|e| e.as_str()).unwrap_or("—");
            kv("Traffic Rule", format!("{effect} {}", r.pattern().unwrap_or("—")))
        }));
        rows.extend(
            n.custom_headers().iter().map(|h| kv("Custom Header", format!("{} (value not shown)", h.name().unwrap_or("—")))),
        );
    }
    rows.extend(p.service_role().map(|r| kv("Service Role", r)));
    rows.extend(p.log_config().and_then(|l| l.log_group()).map(|g| kv("Log Group", g)));
    rows.extend(p.exclude_risk_types().iter().map(|r| kv("Excluded Risk", words(r.as_str()))));
    rows.extend(p.disable_managed_skills().iter().map(|s| kv("Disabled Skill", words(s.as_str()))));
    rows.extend(p.max_task_hours().map(|h| kv("Max Task Hours", h.to_string())));
    rows.extend(p.code_remediation_strategy().map(|s| kv("Code Remediation", words(s.as_str()))));
    rows.extend(p.threat_modeling_strategy().map(|s| kv("Threat Modeling", words(s.as_str()))));
    rows.extend(p.clean_up_strategy().map(|s| kv("Clean Up", words(s.as_str()))));
    rows
}

impl ContinuumPentestFinding {
    pub fn from_sdk(f: &t::PentestFindingSummary) -> Self {
        Self {
            id: f.finding_id().to_string(),
            name: f.name().unwrap_or(f.finding_id()).to_string(),
            risk: f.risk_level().map(|r| r.as_str().to_string()).unwrap_or_default(),
            risk_type: text(f.risk_type()),
            status: f.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            confidence: f.confidence().map(|c| c.as_str().to_string()),
            validation: f.validation_status().map(|v| v.as_str().to_string()),
        }
    }
}

/// The saved test, its runs, and the newest full run's findings.
pub async fn fetch_continuum_pentest(client: Client, env: String, id: String) -> Fetch<ContinuumPentestDetail> {
    let (scope, runs) = tokio::join!(pentest_scope(&client, &env, &id), pentest_runs(&client, &env, &id));
    let (runs, runs_more) = runs?;
    let findings = match ContinuumPentestDetail::findings_run(&runs) {
        Some(run) => pentest_findings(&client, &env, &run.id).await,
        None => Ok((vec![], false)),
    };
    Ok(ContinuumPentestDetail { scope, runs, runs_more, findings })
}

async fn pentest_scope(client: &Client, env: &str, id: &str) -> Fetch<Vec<(String, String)>> {
    let r = client.batch_get_pentests().environment_id(env).pentest_ids(id).send().await.map_err(|e| fail(&e))?;
    match r.pentests().first() {
        Some(p) => Ok(pentest_scope_rows(p)),
        None => Err("AWS no longer has this pentest".to_string()),
    }
}

async fn pentest_runs(client: &Client, env: &str, id: &str) -> Fetch<(Vec<ContinuumRun>, bool)> {
    let (mut rows, more) = read_pages!(
        client.list_pentest_jobs().environment_id(env).pentest_id(id),
        pentest_job_summaries,
        MAX_RUNS,
        |j| Some(ContinuumRun {
            id: j.pentest_job_id().to_string(),
            status: j.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            kind: j.job_type().map(|k| k.as_str().to_string()).unwrap_or_default(),
            created: j.created_at().map(when).unwrap_or_else(|| "—".to_string()),
            created_secs: j.created_at().map(|d| d.secs()).unwrap_or(0),
            updated: j.updated_at().map(when),
        })
    );
    rows.sort_by_key(|r: &ContinuumRun| std::cmp::Reverse(r.created_secs));
    Ok((rows, more))
}

async fn pentest_findings(client: &Client, env: &str, job: &str) -> Fetch<(Vec<ContinuumPentestFinding>, bool)> {
    let (mut rows, more) = read_pages!(
        client.list_pentest_findings().environment_id(env).pentest_job_id(job),
        findings_summaries,
        MAX_PENTEST_FINDINGS,
        |f| Some(ContinuumPentestFinding::from_sdk(f))
    );
    rows.sort_by_key(|f: &ContinuumPentestFinding| severity_rank(&f.risk));
    Ok((rows, more))
}

// ── Integrations and collectors ───────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContinuumIntegration {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub kind: String,
    /// The provider's own rows: organization, group or bucket.
    pub provider: Vec<(String, String)>,
    pub role_arn: Option<String>,
    pub kms_key: Option<String>,
    /// A GitLab token's expiry. `None` when it has none or isn't GitLab.
    pub token_expires_secs: Option<i64>,
    /// `None` when the provider isn't GitLab.
    pub token_rotates: Option<bool>,
    pub created: String,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContinuumIntegration {
    pub fn from_sdk(i: &t::IntegrationSummary) -> Self {
        let mut out = Self {
            id: i.integration_id().to_string(),
            arn: i.integration_arn().to_string(),
            name: i.name().to_string(),
            kind: i.integration_type().as_str().to_string(),
            provider: vec![],
            role_arn: None,
            kms_key: text(i.kms_key_id()),
            token_expires_secs: None,
            token_rotates: None,
            created: when(i.created_at()),
            updated: when(i.updated_at()),
            tags: HashMap::new(),
        };
        match i.provider_details() {
            Some(t::ProviderDetails::Github(g)) => {
                out.provider.extend(g.organization_name().map(|o| kv("Organization", o)));
            }
            Some(t::ProviderDetails::Gitlab(g)) => {
                out.provider.push(kv("Instance", g.instance_url()));
                let label = if g.target_type().as_str() == "GROUP" { "Group" } else { "Project" };
                out.provider.push(kv(label, g.target_path()));
                out.token_expires_secs = g.expires_at().map(|d| d.secs());
                out.token_rotates = Some(g.token_rotation().as_str() == "AUTOMATIC");
            }
            Some(t::ProviderDetails::S3(s)) => {
                out.provider.push(kv("S3 Bucket", s.bucket()));
                out.role_arn = text(Some(s.role_arn()));
            }
            _ => {}
        }
        out
    }

    /// The provider token has expired, or will within 30 days with nothing
    /// set to rotate it. Scans stop when it does.
    pub fn token_state(&self) -> Option<&'static str> {
        let left = self.token_expires_secs? - now_secs();
        if left <= 0 {
            Some("token expired")
        } else if left < 30 * 86_400 && self.token_rotates != Some(true) {
            Some("token expiring")
        } else {
            None
        }
    }
}

impl Resource for ContinuumIntegration {
    resource_common!(INTEGRATION_TYPE);
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        let what = self.provider.last().map(|(_, v)| format!(" · {v}")).unwrap_or_default();
        Some(format!("{}{what}", self.kind))
    }
    fn state(&self) -> ResourceState {
        match self.token_state() {
            Some("token expired") => ResourceState::Unavailable,
            Some(_) => ResourceState::Pending,
            None => ResourceState::stateless(),
        }
    }
    fn state_label(&self) -> String {
        self.token_state().unwrap_or_default().to_string()
    }
    fn search_text(&self) -> String {
        let p: Vec<&str> = self.provider.iter().map(|(_, v)| v.as_str()).collect();
        format!("{} {} {} integration {} {}", self.name, self.id, self.kind, p.join(" "), self.state_label())
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            kv("Integration ID", self.id.as_str()),
            kv("Name", self.name.as_str()),
            kv("ARN", self.arn.as_str()),
            kv("Provider", self.kind.as_str()),
        ];
        rows.extend(self.provider.iter().cloned());
        rows.extend(self.role_arn.iter().map(|r| kv("Role", r.as_str())));
        if let Some(e) = self.token_expires_secs {
            let mark = if self.token_state().is_some() { "⚠ " } else { "" };
            rows.push(kv("Token Expires", format!("{mark}{}", fmt_epoch_secs(e))));
        }
        // AWS gives a token it rotates itself no expiry date.
        rows.extend(self.token_rotates.map(|r| kv("Token Rotation", if r { "automatic" } else { "none" })));
        rows.push(kv("KMS Key", self.kms_key.as_deref().unwrap_or("none (no customer managed key)")));
        rows.push(kv("Created", self.created.as_str()));
        rows.push(kv("Updated", self.updated.as_str()));
        rows
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws continuum get-integration --integration-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut r: Vec<_> = self.role_arn.iter().map(|a| kv("Role", a.as_str())).collect();
        r.extend(self.kms_key.iter().map(|k| kv("KMS Key", k.as_str())));
        r.extend(self.provider.iter().filter(|(k, _)| k == "S3 Bucket").cloned());
        r
    }
}

/// Forwards this account's AWS Config data to its environments.
#[derive(Debug, Clone)]
pub struct ContinuumCollector {
    pub id: String,
    pub arn: String,
    pub kind: String,
    pub status: String,
    pub created: String,
    /// `(name, id)` of the environments it feeds.
    pub environments: Fetch<Vec<(String, String)>>,
    pub tags: HashMap<String, String>,
}

impl ContinuumCollector {
    pub fn from_sdk(c: &t::CollectorSummary) -> Self {
        Self {
            id: c.collector_id().to_string(),
            arn: c.collector_arn().to_string(),
            kind: c.r#type().as_str().to_string(),
            status: c.status().as_str().to_string(),
            created: when(c.created_at()),
            environments: Ok(vec![]),
            tags: HashMap::new(),
        }
    }
}

impl Resource for ContinuumCollector {
    resource_common!(COLLECTOR_TYPE);
    fn name(&self) -> &str {
        &self.id
    }
    fn list_summary(&self) -> Option<String> {
        Some(match &self.environments {
            Ok(e) => format!("AWS Config collector · {} environments", e.len()),
            Err(_) => "AWS Config collector".to_string(),
        })
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "PENDING_DELETION" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            kv("Collector ID", self.id.as_str()),
            kv("ARN", self.arn.as_str()),
            kv("Collector Type", self.kind.as_str()),
            kv("Status", self.status.as_str()),
            kv("Created", self.created.as_str()),
            kv("", ""),
        ];
        match &self.environments {
            Ok(e) => {
                rows.push(kv(&format!("Environments ({})", e.len()), ""));
                if e.is_empty() {
                    rows.push(kv("", "None: nothing uses what it collects"));
                }
                rows.extend(e.iter().map(|(n, id)| kv(&format!("  {n}"), id.as_str())));
            }
            Err(e) => rows.push(kv("Environments", format!("⚠ {e}"))),
        }
        rows
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws continuum get-collector --collector-id {}", shell_quote(&self.id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_is_fatal_only_when_nothing_could_be_read() {
        let denied = || "AccessDeniedException: no".to_string();
        let all = vec![Phase::failed("Environments", denied()), Phase::failed("Integrations", denied())];
        assert_eq!(report(all), Report::Fatal("Failed to list AWS Continuum: AccessDeniedException: no".into()));

        let some = vec![Phase::ok(), Phase::failed("Integrations", denied())];
        assert_eq!(report(some), Report::Warn(vec!["Integrations: AccessDeniedException: no".into()]));
    }

    /// Supply chain is in three regions; the rest have no decisions host.
    /// Only that one failure is expected: a denied call still warns.
    #[test]
    fn decisions_without_an_endpoint_stay_quiet_but_denied_ones_warn() {
        let quiet = vec![Phase::ok(), Phase::failed("Package decisions", NO_ENDPOINT.into())];
        assert_eq!(report(quiet), Report::Warn(vec![]));
        let loud = vec![Phase::ok(), Phase::failed("Package decisions", "AccessDeniedException".into())];
        assert_eq!(report(loud), Report::Warn(vec!["Package decisions: AccessDeniedException".into()]));
        let policies = vec![Phase::ok(), Phase::failed("Supply chain policies", NO_ENDPOINT.into())];
        assert!(matches!(report(policies), Report::Warn(w) if w.len() == 1));
    }

    #[test]
    fn severities_count_worst_first() {
        assert_eq!(severity_counts(["LOW", "", "CRITICAL", "HIGH", "HIGH"].into_iter()), "1 critical · 2 high · 1 low · 1 unscored");
    }

    #[test]
    fn a_condition_reads_as_a_sentence_and_keeps_its_version_range() {
        let c = |signal, op, value| {
            condition_text(&t::Condition::builder().signal(signal).operator(op).set_value(value).build().unwrap())
        };
        assert_eq!(
            c(
                t::Signal::InspectorSeverity,
                t::Operator::AtLeast,
                Some(t::ConditionValue::Severity(t::InspectorSeverity::High))
            ),
            "inspector severity at least HIGH"
        );
        assert_eq!(c(t::Signal::Kev, t::Operator::Present, None), "on CISA KEV");
        let pkg = t::PackageIdentity::builder().ecosystem("npm").name("left-pad").version_range("<1.3").build().unwrap();
        assert_eq!(
            c(t::Signal::PackageIdentity, t::Operator::Matches, Some(t::ConditionValue::PackageIdentity(pkg))),
            "package identity matches npm/left-pad range <1.3"
        );
    }

    #[test]
    fn a_scan_frequency_reads_in_words() {
        assert_eq!(frequency_text("P1D"), "every day (P1D)");
        assert_eq!(frequency_text("P7D"), "every 7 days (P7D)");
        assert_eq!(frequency_text("PT12H"), "every 12 hours (PT12H)");
        assert_eq!(frequency_text("P1DT12H"), "P1DT12H");
        assert_eq!(frequency_text("weekly"), "weekly");
    }

    #[test]
    fn a_revalidation_run_never_supplies_the_findings() {
        let run = |id: &str, kind: &str| ContinuumRun {
            id: id.into(),
            status: "COMPLETED".into(),
            kind: kind.into(),
            created: String::new(),
            created_secs: 0,
            updated: None,
        };
        let runs = [run("r2", "REVALIDATION"), run("r1", "FULL")];
        assert_eq!(ContinuumPentestDetail::findings_run(&runs).map(|r| r.id.as_str()), Some("r1"));
        assert!(ContinuumPentestDetail::findings_run(&runs[..1]).is_none());
    }

    #[test]
    fn pentest_scope_never_shows_a_header_value() {
        let p = t::Pentest::builder()
            .pentest_id("p")
            .title("t")
            .environment_id("e")
            .network_traffic_config(
                t::PentestNetworkTrafficConfig::builder()
                    .custom_headers(t::PentestCustomHeader::builder().name("X-Auth").value("hunter2").build())
                    .build(),
            )
            .build()
            .unwrap();
        let rows = pentest_scope_rows(&p);
        assert_eq!(rows, vec![kv("Custom Header", "X-Auth (value not shown)")]);
    }
}
