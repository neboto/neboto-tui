use crate::aws::client::AwsClients;
use crate::aws::pagination::next_page_token;
use crate::aws::resource::{shell_quote, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::aws::services::cloudwatch::fmt_epoch_secs;
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_context::types as t;
use aws_sdk_context::Client;
use futures::StreamExt;
use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

/// Resource types, as the sub-tab filters and row jumps match them.
pub const AGENT_CONTEXT_TYPE: &str = "Agent Context";
pub const CONNECTION_TYPE: &str = "Context Connection";
pub const ONTOLOGY_TYPE: &str = "Context Ontology";
pub const INDUCTION_TYPE: &str = "Context Ontology Induction";
pub const PROPOSAL_TYPE: &str = "Context Curation Proposal";
pub const POLICY_TYPE: &str = "Context Curation Policy";
pub const CHANGE_SET_TYPE: &str = "Context Change Set";
pub const TASK_TYPE: &str = "Context Task";

/// Rows read **per agent context**. The context's row carries whether its
/// cap was hit, so a count is never quietly partial.
pub const MAX_PROPOSALS: usize = 200;
/// Per status, not in all: `ListChangeSets` takes one status per request.
pub const MAX_CHANGE_SETS: usize = 50;
pub const MAX_TASKS: usize = 200;
/// Decided proposals per status, in a context's Curation section.
pub const MAX_DECIDED: usize = 20;
pub const MAX_OPERATIONS: usize = 100;
/// Agent contexts read side by side; each one is ten calls in a row.
const CONTEXT_FAN_OUT: usize = 3;

/// Where AWS offers the service. Only used to tell "not offered here" from
/// "the network is down": a call that answers elsewhere is believed.
pub const REGIONS: [&str; 3] = ["us-east-1", "us-west-2", "eu-west-1"];

/// What a connection-level failure reads as.
pub const NO_ENDPOINT: &str = "no AWS Context endpoint answered in this region (or the network is down)";

type Fetch<T> = std::result::Result<T, String>;

fn fail<E, R>(e: &aws_smithy_runtime_api::client::result::SdkError<E, R>) -> String
where
    E: std::error::Error + Send + Sync + 'static,
    R: std::fmt::Debug,
    aws_smithy_runtime_api::client::result::SdkError<E, R>: aws_smithy_types::error::metadata::ProvideErrorMetadata,
{
    use aws_smithy_runtime_api::client::result::SdkError;
    use aws_smithy_types::error::metadata::ProvideErrorMetadata;
    match e {
        SdkError::DispatchFailure(_) => NO_ENDPOINT.to_string(),
        // The default text dumps the raw body, which can be graph content. A
        // body that doesn't parse is a `ServiceError` with no code.
        SdkError::ResponseError(_) | SdkError::ServiceError(_) if e.code().is_none() => {
            let mut why: &dyn std::error::Error = e;
            while let Some(s) = why.source() {
                why = s;
            }
            format!("AWS's answer couldn't be read: {why}")
        }
        _ => crate::error::sdk_error_message(e),
    }
}

/// Read a paged list up to `$cap` rows: `(rows, more)`, `more` when the cap
/// cut something off. A page can be empty and still have a next one.
macro_rules! read_pages {
    ($req:expr, $cap:expr, $map:expr) => {{
        let req = $req;
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let resp = req.clone().set_next_token(token.clone()).send().await.map_err(|e| fail(&e))?;
            out.extend(resp.items().iter().map($map));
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

/// `PENDING_REVIEW` → `pending review`.
pub fn words(v: &str) -> String {
    v.to_lowercase().replace('_', " ")
}

/// The bare id: the API takes and returns either an id or an ARN.
pub fn bare_id(v: &str) -> &str {
    if v.starts_with("arn:") { v.rsplit('/').next().unwrap_or(v) } else { v }
}

/// `45m`, `6h`, `3d`.
pub fn span_text(secs: i64) -> String {
    match secs.max(0) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 2 * 86_400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

/// `auto-rejects in 6h`: AWS closes an undecided proposal at that time.
pub fn auto_reject_text(expires_secs: i64) -> String {
    match expires_secs - now_secs() {
        left if left <= 0 => "auto-reject due".to_string(),
        left => format!("auto-rejects in {}", span_text(left)),
    }
}

macro_rules! resource_common {
    ($rtype:expr) => {
        fn id(&self) -> &str {
            &self.id
        }
        fn resource_type(&self) -> &str {
            $rtype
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

/// AWS Context: agent contexts (graphs agents retrieve from), the
/// connections and ontologies that build them, and the curation around them.
/// Never the graph's own query calls: they return customer data and are billed.
pub struct ContextService {
    client: Client,
    /// A connection failure here means "not offered", not "broken".
    offered: bool,
}

impl ContextService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        let client = aws_clients.context_client();
        let region = client.config().region().map(|r| r.as_ref().to_string()).unwrap_or_default();
        let offered = aws_clients.current_endpoint().is_some() || REGIONS.contains(&region.as_str());
        Self { client, offered }
    }

    /// Agent contexts, then everything listed under each one. They're sent
    /// together: a context's row says whether its proposals could be read.
    async fn load_contexts(&self, out: &Out) -> Vec<Phase> {
        let contexts = match list_contexts(&self.client).await {
            Ok(c) => c,
            Err(e) => return vec![Phase::failed("Agent contexts", e)],
        };
        let mut loaded = futures::stream::iter(contexts.into_iter().map(|c| load_context(self.client.clone(), c)))
            .buffered(CONTEXT_FAN_OUT)
            .collect::<Vec<_>>()
            .await;
        // The same failure in several contexts (a missing permission) is one
        // warning, not one per context.
        let mut failed: BTreeMap<(&'static str, String), usize> = BTreeMap::new();
        let (mut contexts, mut proposals, mut change_sets, mut tasks) = (vec![], vec![], vec![], vec![]);
        for l in &mut loaded {
            for (what, e) in l.failures.drain(..) {
                *failed.entry((what, e)).or_default() += 1;
            }
            proposals.append(&mut l.proposals);
            change_sets.append(&mut l.change_sets);
            tasks.append(&mut l.tasks);
        }
        contexts.extend(loaded.into_iter().map(|l| l.context));
        let cut = |f: fn(&AgentContext) -> &Listed| {
            contexts.iter().filter(|c| *f(c) == Listed::Read { more: true }).count()
        };
        let capped = [
            ("Curation proposals", MAX_PROPOSALS, "", cut(|c| &c.proposals)),
            ("Change sets", MAX_CHANGE_SETS, " of a status", cut(|c| &c.change_sets)),
            ("Tasks", MAX_TASKS, "", cut(|c| &c.tasks)),
        ];
        // The ones AWS will close soonest first; no window last.
        proposals.sort_by_key(|p: &ContextProposal| (p.expires_secs.unwrap_or(i64::MAX), p.created_secs));
        change_sets.sort_by_key(|c: &ContextChangeSet| std::cmp::Reverse(c.created_secs));
        tasks.sort_by_key(|k: &ContextTask| std::cmp::Reverse(k.created_secs));
        out.send(boxed(contexts));
        out.send(boxed(proposals));
        out.send(boxed(change_sets));
        out.send(boxed(tasks));
        for (what, cap, per, n) in capped {
            if n > 0 {
                let s = if n == 1 { "" } else { "s" };
                out.warn(format!("{what}: only the first {cap}{per} were read in {n} agent context{s}"));
            }
        }
        let mut phases = vec![Phase::ok()];
        phases.extend(failed.into_iter().map(|((what, e), n)| {
            Phase::failed(what, if n > 1 { format!("{e} ({n} agent contexts)") } else { e })
        }));
        phases
    }

    async fn load_shared(&self, out: &Out) -> Vec<Phase> {
        let c = &self.client;
        let (connections, ontologies, inductions, policies) =
            tokio::join!(list_connections(c), list_ontologies(c), list_inductions(c), list_policies(c));
        vec![
            out.phase("Connections", connections),
            out.phase("Ontologies", ontologies),
            out.phase("Ontology inductions", inductions),
            out.phase("Curation policies", policies),
        ]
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

/// What the load reports: fatal only when nothing at all could be read. No
/// endpoint in a region AWS doesn't offer is the expected answer in most of
/// them, so that stays quiet and the empty state explains it.
#[derive(Debug, PartialEq)]
enum Report {
    Fatal(String),
    Warn(Vec<String>),
}

fn report(phases: Vec<Phase>, offered: bool) -> Report {
    let mut errors: Vec<_> = Vec::new();
    let n = phases.len();
    errors.extend(phases.into_iter().filter_map(|p| p.error));
    if errors.len() == n {
        if !offered && errors.iter().all(|(_, e)| e == NO_ENDPOINT) {
            return Report::Warn(vec![]);
        }
        let first = errors.into_iter().next().map(|(_, e)| e).unwrap_or_default();
        return Report::Fatal(format!("Failed to list AWS Context: {first}"));
    }
    Report::Warn(errors.into_iter().map(|(what, e)| format!("{what}: {e}")).collect())
}

#[async_trait]
impl AwsService for ContextService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Context
    }

    fn name(&self) -> &str {
        "AWS Context"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Context).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let out = Out { tx: event_tx, service: service_type, total: AtomicUsize::new(0) };
        let (mut phases, shared) = tokio::join!(self.load_contexts(&out), self.load_shared(&out));
        phases.extend(shared);
        match report(phases, self.offered) {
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

async fn list_contexts(client: &Client) -> Fetch<Vec<AgentContext>> {
    Ok(read_pages!(client.list_agent_contexts(), usize::MAX, AgentContext::from_sdk).0)
}

async fn list_connections(client: &Client) -> Fetch<Vec<ContextConnection>> {
    Ok(read_pages!(client.list_connections(), usize::MAX, ContextConnection::from_sdk).0)
}

async fn list_ontologies(client: &Client) -> Fetch<Vec<ContextOntology>> {
    Ok(read_pages!(client.list_ontologies(), usize::MAX, ContextOntology::from_sdk).0)
}

async fn list_inductions(client: &Client) -> Fetch<Vec<ContextInduction>> {
    Ok(read_pages!(client.list_ontology_inductions(), usize::MAX, ContextInduction::from_sdk).0)
}

async fn list_policies(client: &Client) -> Fetch<Vec<ContextPolicy>> {
    Ok(read_pages!(client.list_curation_policies(), usize::MAX, ContextPolicy::from_sdk).0)
}

/// One status per request: the API requires it.
async fn list_proposals(
    client: &Client,
    context: (&str, &str),
    status: t::CurationProposalStatus,
    cap: usize,
) -> Fetch<(Vec<ContextProposal>, bool)> {
    Ok(read_pages!(client.list_curation_proposals().agent_context_id(context.0).status(status), cap, |p| {
        ContextProposal::from_sdk(p, context.1)
    }))
}

struct LoadedContext {
    context: AgentContext,
    proposals: Vec<ContextProposal>,
    change_sets: Vec<ContextChangeSet>,
    tasks: Vec<ContextTask>,
    failures: Vec<(&'static str, String)>,
}

/// Unwrap one of a context's lists, leaving how it went in `slot`.
fn keep<T>(
    r: Fetch<(Vec<T>, bool)>,
    what: &'static str,
    slot: &mut Listed,
    failures: &mut Vec<(&'static str, String)>,
) -> Vec<T> {
    match r {
        Ok((rows, more)) => {
            *slot = Listed::Read { more };
            rows
        }
        Err(e) => {
            *slot = Listed::Failed(e.clone());
            failures.push((what, e));
            vec![]
        }
    }
}

async fn load_context(client: Client, mut c: AgentContext) -> LoadedContext {
    let mut failures = Vec::new();
    match client.get_agent_context().agent_context_id(&c.id).send().await {
        Ok(d) => c.apply_detail(&d),
        Err(e) => {
            let e = fail(&e);
            c.detail_error = Some(e.clone());
            failures.push(("Agent context settings", e));
        }
    }
    let (id, name) = (c.id.clone(), c.name.clone());
    let pending = list_proposals(&client, (&id, &name), t::CurationProposalStatus::PendingReview, MAX_PROPOSALS).await;
    let proposals = keep(pending, "Curation proposals", &mut c.proposals, &mut failures);
    c.pending = proposals.len();
    c.next_auto_reject = proposals.iter().filter_map(|p| p.expires_secs).min();
    let (change_sets, more, error) = list_change_sets(&client, &id, &name).await;
    c.change_sets = match error {
        None => Listed::Read { more },
        Some(e) => {
            failures.push(("Change sets", e.clone()));
            Listed::Failed(e)
        }
    };
    let tasks = keep(list_tasks(&client, &id, &name).await, "Tasks", &mut c.tasks, &mut failures);
    c.policies = context_policies(&client, &id).await;
    if let Err(e) = &c.policies {
        failures.push(("Curation policies per agent context", e.clone()));
    }
    LoadedContext { context: c, proposals, change_sets, tasks, failures }
}

/// `(rows, more, the first error)`: one status failing keeps the others.
async fn list_change_sets(client: &Client, id: &str, name: &str) -> (Vec<ContextChangeSet>, bool, Option<String>) {
    use t::ChangeSetStatus as S;
    let (mut rows, mut more, mut error) = (Vec::new(), false, None);
    for s in [S::Pending, S::Failed, S::Draft, S::Authorized, S::Published, S::Suppressed] {
        match change_sets_with(client, (id, name), s).await {
            Ok((page, cut)) => {
                rows.extend(page);
                more |= cut;
            }
            Err(e) => error = error.or(Some(e)),
        }
    }
    (rows, more, error)
}

async fn change_sets_with(
    client: &Client,
    context: (&str, &str),
    status: t::ChangeSetStatus,
) -> Fetch<(Vec<ContextChangeSet>, bool)> {
    Ok(read_pages!(client.list_change_sets().agent_context_id(context.0).status(status), MAX_CHANGE_SETS, |c| {
        ContextChangeSet::from_sdk(c, context.1)
    }))
}

async fn list_tasks(client: &Client, id: &str, name: &str) -> Fetch<(Vec<ContextTask>, bool)> {
    Ok(read_pages!(client.list_tasks().agent_context_id(id), MAX_TASKS, |k| ContextTask::from_sdk(k, name)))
}

/// `(id, name)` of the curation policies an agent context enforces.
async fn context_policies(client: &Client, id: &str) -> Fetch<Vec<(String, String)>> {
    Ok(read_pages!(client.list_curation_policies().agent_context_id(id), usize::MAX, |p| {
        (p.id().to_string(), p.name().to_string())
    })
    .0)
}

/// Any resource's tags, by ARN.
pub async fn fetch_context_tags(client: Client, arn: String) -> Fetch<HashMap<String, String>> {
    let resp = client.list_tags_for_resource().resource_arn(arn).send().await.map_err(|e| fail(&e))?;
    Ok(resp.tags().clone())
}

// ── Agent context ─────────────────────────────────────────────────────────────

/// Whether one of a context's lists could be read, and whether the cap cut
/// it short. Without this a denied call reads as "none waiting".
#[derive(Debug, Clone, PartialEq)]
pub enum Listed {
    Read { more: bool },
    Failed(String),
}

/// One connection an agent context draws from, with the ontologies that
/// shape what's extracted from it.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMapping {
    /// As AWS returned it: an id or an ARN.
    pub connection: String,
    pub ontologies: Vec<String>,
    pub path: Option<String>,
    pub filters: usize,
    pub extraction_depth: Option<String>,
}

fn path_text(p: &[t::PathSegment]) -> String {
    p.iter().map(|s| s.id()).collect::<Vec<_>>().join(" / ")
}

#[derive(Debug, Clone)]
pub struct AgentContext {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub created: Option<String>,
    pub updated: String,
    pub sign_in: Option<String>,
    pub sign_in_url: Option<String>,
    /// `GetAgentContext` failed: the settings are unknown, not unset.
    pub detail_error: Option<String>,
    pub mappings: Vec<ContextMapping>,
    pub encryption: Option<String>,
    pub key_arn: Option<String>,
    pub trace_analysis: Option<String>,
    pub trace_role: Option<String>,
    pub built_in_traces: Option<String>,
    pub entity_resolution: Option<String>,
    pub mcp_url: Option<String>,
    pub trusted_identities: Vec<String>,
    pub proposals: Listed,
    pub change_sets: Listed,
    pub tasks: Listed,
    pub policies: Fetch<Vec<(String, String)>>,
    /// Proposals waiting for review (of the ones read).
    pub pending: usize,
    pub next_auto_reject: Option<i64>,
    pub tags: HashMap<String, String>,
}

impl AgentContext {
    pub fn from_sdk(c: &t::AgentContextSummary) -> Self {
        let sign_in = c.workforce_sign_in_config();
        Self {
            id: c.id().to_string(),
            arn: c.arn().unwrap_or_default().to_string(),
            name: text(c.name()).unwrap_or_else(|| c.id().to_string()),
            description: text(c.description()),
            status: c.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            created: c.created_at().map(when),
            updated: when(c.updated_at()),
            sign_in: sign_in.and_then(|s| s.status()).map(|s| s.as_str().to_string()),
            sign_in_url: sign_in.and_then(|s| text(s.sign_in_url())),
            detail_error: None,
            mappings: vec![],
            encryption: None,
            key_arn: None,
            trace_analysis: None,
            trace_role: None,
            built_in_traces: None,
            entity_resolution: None,
            mcp_url: None,
            trusted_identities: vec![],
            proposals: Listed::Read { more: false },
            change_sets: Listed::Read { more: false },
            tasks: Listed::Read { more: false },
            policies: Ok(vec![]),
            pending: 0,
            next_auto_reject: None,
            tags: HashMap::new(),
        }
    }

    pub fn apply_detail(&mut self, d: &aws_sdk_context::operation::get_agent_context::GetAgentContextOutput) {
        self.arn = d.arn().to_string();
        self.status = d.status().as_str().to_string();
        self.mappings = d
            .connection_mappings()
            .iter()
            .map(|m| ContextMapping {
                connection: m.connection_id().to_string(),
                ontologies: m.ontology_mappings().iter().map(|o| o.ontology_id().to_string()).collect(),
                path: Some(path_text(m.path_segments())).filter(|p| !p.is_empty()),
                filters: m.data_filter().map_or(0, |f| f.filters().len()),
                extraction_depth: text(m.extraction_depth()),
            })
            .collect();
        if let Some(e) = d.encryption_config() {
            self.encryption = Some(e.encryption_mode().as_str().to_string());
            self.key_arn = text(e.key_arn());
        }
        if let Some(tr) = d.trace_analysis_config() {
            self.trace_analysis = tr.status().map(|s| s.as_str().to_string());
            self.trace_role = text(tr.trace_analysis_role());
            self.built_in_traces = tr.include_context_agent_traces().map(|s| s.as_str().to_string());
        }
        self.entity_resolution =
            d.entity_resolution_config().and_then(|e| e.status()).map(|s| s.as_str().to_string());
        self.mcp_url = text(d.mcp_server_url());
        self.trusted_identities = d
            .trusted_identity_sources()
            .iter()
            .map(|s| match s {
                t::TrustedIdentitySource::IdentityProviderArn(a) | t::TrustedIdentitySource::IdentityStoreArn(a) => {
                    a.clone()
                }
                _ => "(a kind this version doesn't know)".to_string(),
            })
            .collect();
    }

    /// `3 waiting for review · next auto-rejects in 6h`, or why it's unknown.
    pub fn pending_text(&self) -> String {
        match &self.proposals {
            Listed::Failed(e) => format!("⚠ {e}"),
            Listed::Read { .. } if self.pending == 0 => "none waiting".to_string(),
            Listed::Read { more } => {
                let plus = if *more { "+" } else { "" };
                // The cap cuts off the oldest, which AWS closes first.
                let sooner = if *more { " or sooner" } else { "" };
                let next = self
                    .next_auto_reject
                    .map(|s| format!(" · next {}{sooner}", auto_reject_text(s)))
                    .unwrap_or_default();
                format!("⚠ {}{plus} waiting for review{next}", self.pending)
            }
        }
    }
}

crate::sections! {
    pub enum AgentContextSection,
    pub static AGENT_CONTEXT_SECTIONS = [
        Overview "Overview",
        Connections "Connections",
        Ontologies "Ontologies",
        Curation "Curation" => crate::app::App::trigger_context_decided_load,
        Policy "Policy" => crate::app::App::trigger_context_resource_policy_load,
        Tags "Tags" => crate::app::App::trigger_context_tags_load,
    ]
}

/// ACTIVE / CREATING / UPDATING / DELETING / FAILED, shared by contexts and
/// connections.
fn lifecycle_state(s: &str) -> ResourceState {
    match s {
        "ACTIVE" => ResourceState::Available,
        "CREATING" | "UPDATING" => ResourceState::Creating,
        "DELETING" => ResourceState::Deleting,
        "FAILED" => ResourceState::Unavailable,
        other => ResourceState::Unknown(other.to_string()),
    }
}

impl Resource for AgentContext {
    resource_common!(AGENT_CONTEXT_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&AGENT_CONTEXT_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        let waiting = match &self.proposals {
            Listed::Failed(_) => "proposals unreadable".to_string(),
            Listed::Read { .. } if self.pending == 0 => return self.description.clone(),
            Listed::Read { more } => {
                let s = if self.pending == 1 { "" } else { "s" };
                format!("{}{} proposal{s} waiting", self.pending, if *more { "+" } else { "" })
            }
        };
        Some(waiting)
    }
    fn state(&self) -> ResourceState {
        lifecycle_state(&self.status)
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.name,
            self.id,
            self.state_label(),
            self.description.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Agent Context ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws context get-agent-context --agent-context-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut r = Vec::new();
        for m in &self.mappings {
            r.push(kv("Connection", bare_id(&m.connection)));
            r.extend(m.ontologies.iter().map(|o| kv("Ontology", bare_id(o))));
        }
        r.extend(self.policies.iter().flatten().map(|(id, _)| kv("Curation Policy", id.as_str())));
        r.extend(self.key_arn.iter().map(|a| kv("KMS Key", a.as_str())));
        r.extend(self.trace_role.iter().map(|a| kv("Trace Analysis Role", a.as_str())));
        r.extend(self.trusted_identities.iter().map(|a| kv("Trusted Identity Source", a.as_str())));
        r
    }
}

/// An agent context's resource policy, `None` when it has none.
pub async fn fetch_context_resource_policy(client: Client, arn: String) -> Fetch<Option<String>> {
    match client.get_resource_policy().resource_arn(arn).send().await {
        Ok(p) => Ok(Some(p.policy().to_string())),
        Err(e) => {
            // "No policy" and "no such agent context" are the same error,
            // told apart by the type it names.
            let none = e
                .as_service_error()
                .is_some_and(|s| matches!(s, aws_sdk_context::operation::get_resource_policy::GetResourcePolicyError::ResourceNotFoundException(x)
                    if x.resource_type().is_some_and(|t| t.as_str() == "resource-policy")));
            if none { Ok(None) } else { Err(fail(&e)) }
        }
    }
}

/// Proposals already decided, by status; each status is its own request.
#[derive(Debug, Clone)]
pub struct ContextDecided {
    pub by_status: Vec<(String, Fetch<(Vec<ContextProposal>, bool)>)>,
}

pub async fn fetch_context_decided(client: Client, id: String, name: String) -> Fetch<ContextDecided> {
    use t::CurationProposalStatus as S;
    let mut by_status = Vec::new();
    // What an operator acts on first: an approval that never landed.
    for s in [S::Failed, S::Publishing, S::Approved, S::Rejected, S::Superseded, S::Archived] {
        let rows = list_proposals(&client, (&id, &name), s.clone(), MAX_DECIDED).await;
        by_status.push((s.as_str().to_string(), rows));
    }
    Ok(ContextDecided { by_status })
}

// ── Connection ────────────────────────────────────────────────────────────────

/// `GLUE_DATA_CATALOG` → `Glue Data Catalog`.
pub fn source_text(kind: &str) -> String {
    match kind {
        "GLUE_DATA_CATALOG" => "Glue Data Catalog".to_string(),
        "BEDROCK_KNOWLEDGE_BASE" => "Bedrock knowledge base".to_string(),
        "SNOWFLAKE" => "Snowflake".to_string(),
        "DATABRICKS" => "Databricks".to_string(),
        other => words(other),
    }
}

#[derive(Debug, Clone)]
pub struct ContextConnection {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    /// The ARN of what it reads.
    pub source: Option<String>,
    /// Each selected part of the source, as `(level, id)` from the root.
    pub scope: Vec<Vec<(String, String)>>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub tags: HashMap<String, String>,
}

fn segments(p: &[t::PathSegment]) -> Vec<(String, String)> {
    p.iter().map(|s| (s.level().to_string(), s.id().to_string())).collect()
}

impl ContextConnection {
    pub fn from_sdk(c: &t::ConnectionSummary) -> Self {
        Self {
            id: c.id().to_string(),
            arn: c.arn().unwrap_or_default().to_string(),
            name: text(c.name()).unwrap_or_else(|| c.id().to_string()),
            kind: c
                .r#type()
                .or_else(|| c.data_source().map(|d| d.r#type()))
                .map(|k| k.as_str().to_string())
                .unwrap_or_default(),
            status: c.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            source: c.data_source().and_then(|d| d.location()).and_then(|l| text(Some(l.arn()))),
            scope: c.scope().map(|s| s.selectors().iter().map(|x| segments(x.path())).collect()).unwrap_or_default(),
            created: c.created_at().map(when),
            updated: c.updated_at().map(when),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextConnectionSection,
    pub static CONTEXT_CONNECTION_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_connection_load,
        UsedBy "Used By",
        Tags "Tags" => crate::app::App::trigger_context_tags_load,
    ]
}

impl Resource for ContextConnection {
    resource_common!(CONNECTION_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_CONNECTION_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(source_text(&self.kind)).filter(|s| !s.is_empty())
    }
    fn state(&self) -> ResourceState {
        lifecycle_state(&self.status)
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        let scope: Vec<&str> = self.scope.iter().flatten().map(|(_, id)| id.as_str()).collect();
        format!(
            "{} {} {} {} {} {}",
            self.name,
            self.id,
            source_text(&self.kind),
            self.state_label(),
            self.source.as_deref().unwrap_or_default(),
            scope.join(" ")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Connection ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws context get-connection --connection-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut r: Vec<_> = self.source.iter().map(|a| kv("Data Source", a.as_str())).collect();
        r.extend(self.scope.iter().flatten().map(|(level, id)| kv(level, id.as_str())));
        r
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextConnectionDetail {
    pub failure: Option<(String, String)>,
    pub progress: Option<String>,
    pub role: Option<String>,
    pub ingestion_role: Option<String>,
    pub sync: Option<String>,
    /// `(path, Glue connection ARN)`; the path is where a Redshift namespace
    /// or an RDS instance behind a Glue connection is named.
    pub glue: Vec<(Vec<(String, String)>, String)>,
}

impl ContextConnectionDetail {
    pub fn from_sdk(d: &aws_sdk_context::operation::get_connection::GetConnectionOutput) -> Self {
        Self {
            failure: d.failure().map(|f| (f.code().as_str().to_string(), f.message().to_string())),
            progress: d.sub_status().map(|s| words(s.as_str())),
            role: match d.access_config() {
                Some(t::AccessConfig::IamRole(r)) => text(Some(r.role_arn())),
                _ => None,
            },
            ingestion_role: d.ingestion_config().and_then(|i| text(Some(i.role_arn()))),
            sync: match d.sync_schedule() {
                Some(t::SyncSchedule::Frequency(f)) => Some(words(f.as_str())),
                Some(t::SyncSchedule::CronExpression(c)) => Some(c.clone()),
                _ => None,
            },
            glue: d
                .glue_connection_mappings()
                .iter()
                .map(|m| (segments(m.path()), m.glue_connection_arn().to_string()))
                .collect(),
        }
    }
}

pub async fn fetch_context_connection(client: Client, id: String) -> Fetch<ContextConnectionDetail> {
    let d = client.get_connection().connection_id(id).send().await.map_err(|e| fail(&e))?;
    Ok(ContextConnectionDetail::from_sdk(&d))
}

// ── Ontology ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ContextOntology {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub default_version: Option<String>,
    pub published: Option<String>,
    pub updated: String,
    pub node_types: Option<i64>,
    pub edge_types: Option<i64>,
    pub induction_id: Option<String>,
    pub tags: HashMap<String, String>,
}

impl ContextOntology {
    pub fn from_sdk(o: &t::OntologySummary) -> Self {
        Self {
            id: o.id().to_string(),
            arn: o.arn().to_string(),
            name: text(o.name()).unwrap_or_else(|| o.id().to_string()),
            description: text(o.description()),
            status: o.status().as_str().to_string(),
            default_version: text(o.default_version()),
            published: o.published_at().map(when),
            updated: when(o.updated_at()),
            node_types: o.node_type_count(),
            edge_types: o.edge_type_count(),
            induction_id: text(o.ontology_induction_id()),
            tags: HashMap::new(),
        }
    }

    pub fn draft(&self) -> bool {
        self.status == "DRAFT"
    }
}

crate::sections! {
    pub enum ContextOntologySection,
    pub static CONTEXT_ONTOLOGY_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_ontology_load,
        UsedBy "Used By",
        Template "Template" => crate::app::App::trigger_context_ontology_load,
        Tags "Tags" => crate::app::App::trigger_context_tags_load,
    ]
}

impl Resource for ContextOntology {
    resource_common!(ONTOLOGY_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_ONTOLOGY_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        let version = self.default_version.as_ref().map(|v| format!("v{v}"));
        let types = self.node_types.map(|n| format!("{n} node types"));
        let s = version.into_iter().chain(types).collect::<Vec<_>>().join(" · ");
        Some(s).filter(|s| !s.is_empty())
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "PUBLISHED" => ResourceState::Available,
            "DRAFT" => ResourceState::Pending,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} ontology",
            self.name,
            self.id,
            self.state_label(),
            self.description.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Ontology ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws context get-ontology --ontology-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        self.induction_id.iter().map(|i| kv("Induction", i.as_str())).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextOntologyDetail {
    pub version: String,
    /// `CODE: message (line 12, subject)`.
    pub issues: Vec<String>,
    /// The version's node and edge types as pretty JSON.
    pub template: Option<String>,
}

pub fn issue_text(i: &t::OntologyValidationIssue) -> String {
    let place: Vec<String> =
        i.line().map(|l| format!("line {l}")).into_iter().chain(i.subject().map(str::to_string)).collect();
    let place = if place.is_empty() { String::new() } else { format!(" ({})", place.join(", ")) };
    format!("{}: {}{place}", i.code(), i.message())
}

pub async fn fetch_context_ontology(client: Client, id: String) -> Fetch<ContextOntologyDetail> {
    let d = client.get_ontology().ontology_id(id).send().await.map_err(|e| fail(&e))?;
    Ok(ContextOntologyDetail {
        version: d.version().to_string(),
        issues: d.validation_issues().iter().map(issue_text).collect(),
        template: text(d.template()).map(|s| {
            serde_json::from_str::<serde_json::Value>(&s)
                .and_then(|v| serde_json::to_string_pretty(&v))
                .unwrap_or(s)
        }),
    })
}

// ── Ontology induction ────────────────────────────────────────────────────────

/// A run that drafts an ontology from uploaded documents.
#[derive(Debug, Clone)]
pub struct ContextInduction {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub description: Option<String>,
    pub ontology_id: Option<String>,
    pub status: String,
    pub created: String,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContextInduction {
    pub fn from_sdk(i: &t::OntologyInductionSummary) -> Self {
        Self {
            id: i.id().to_string(),
            arn: i.arn().to_string(),
            name: text(i.ontology_name()).unwrap_or_else(|| i.id().to_string()),
            description: text(i.ontology_description()),
            ontology_id: text(i.ontology_id()),
            status: i.status().as_str().to_string(),
            created: when(i.created_at()),
            updated: when(i.updated_at()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextInductionSection,
    pub static CONTEXT_INDUCTION_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_induction_load,
        Tags "Tags" => crate::app::App::trigger_context_tags_load,
    ]
}

impl Resource for ContextInduction {
    resource_common!(INDUCTION_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_INDUCTION_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("induction · {}", self.created))
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "INDUCING" => ResourceState::Creating,
            "DRAFT" => ResourceState::Available,
            "FAILED" => ResourceState::Unavailable,
            "CANCELLED" => ResourceState::Stopped,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    /// DRAFT is an induction's *success*: it produced a draft ontology.
    fn state_label(&self) -> String {
        if self.status == "DRAFT" { "draft created".to_string() } else { words(&self.status) }
    }
    fn search_text(&self) -> String {
        format!("{} {} {} ontology induction", self.name, self.id, self.state_label())
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Induction ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!("aws context get-ontology-induction --ontology-induction-id {}", shell_quote(&self.id)))
    }
    fn references(&self) -> Vec<(String, String)> {
        self.ontology_id.iter().map(|o| kv("Ontology", o.as_str())).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextInductionDetail {
    pub failure: Option<(String, String)>,
    pub seed: Option<String>,
    pub prompt: Option<String>,
    /// `(name, type and size)`.
    pub documents: Vec<(String, String)>,
}

fn document_text(kind: Option<&str>, bytes: Option<i64>) -> String {
    let size = bytes.map(crate::ui::widgets::details_pane::fmt_bytes);
    kind.map(str::to_string).into_iter().chain(size).collect::<Vec<_>>().join(" · ")
}

pub async fn fetch_context_induction(client: Client, id: String) -> Fetch<ContextInductionDetail> {
    let d = client.get_ontology_induction().ontology_induction_id(id).send().await.map_err(|e| fail(&e))?;
    Ok(ContextInductionDetail {
        failure: d.failure().map(|f| (f.code().to_string(), f.message().to_string())),
        seed: text(d.seed_ontology_id()),
        prompt: text(d.prompt()),
        documents: match d.input_config() {
            Some(t::OntologyInductionInputConfigSummary::Documents(docs)) => docs
                .iter()
                .map(|x| (x.name().to_string(), document_text(x.content_type().map(|c| c.as_str()), x.size_bytes())))
                .collect(),
            _ => vec![],
        },
    })
}

// ── Curation policy ───────────────────────────────────────────────────────────

/// Decides whether a change to an agent context applies by itself, waits for
/// review or is dropped.
#[derive(Debug, Clone)]
pub struct ContextPolicy {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub status: String,
    pub published_version: Option<String>,
    /// The list's value, which can be the working copy's: for a published
    /// policy show [`EnforcedPolicy::auto_reject`].
    pub auto_reject_secs: Option<i64>,
    pub created: String,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContextPolicy {
    pub fn from_sdk(p: &t::CurationPolicySummary) -> Self {
        Self {
            id: p.id().to_string(),
            arn: p.arn().to_string(),
            name: p.name().to_string(),
            status: p.status().as_str().to_string(),
            published_version: text(p.last_published_version()),
            auto_reject_secs: p.auto_reject_after_seconds(),
            created: when(p.created_at()),
            updated: when(p.updated_at()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextPolicySection,
    pub static CONTEXT_POLICY_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_policy_load,
        Rules "Rules" => crate::app::App::trigger_context_policy_load,
        UsedBy "Used By",
        Tags "Tags" => crate::app::App::trigger_context_tags_load,
    ]
}

impl Resource for ContextPolicy {
    resource_common!(POLICY_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_POLICY_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(match &self.published_version {
            Some(v) => format!("policy · version {v}"),
            None => "policy · never published".to_string(),
        })
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "DRAFT" => ResourceState::Idle,
            "DELETED" => ResourceState::Terminated,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!("{} {} {} curation policy", self.name, self.id, self.state_label())
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Curation Policy ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    /// The published version: without one named, AWS prints the working
    /// copy, which nothing enforces.
    fn cli_command(&self) -> Option<String> {
        let version = self
            .published_version
            .as_ref()
            .map(|v| format!(" --curation-policy-version {}", shell_quote(v)))
            .unwrap_or_default();
        Some(format!("aws context get-curation-policy --curation-policy-id {}{version}", shell_quote(&self.id)))
    }
}

#[derive(Debug, Clone)]
pub struct ContextPolicyDetail {
    pub description: Option<String>,
    /// The editable copy. `GetCurationPolicy` returns it by default; nothing
    /// enforces it.
    pub working: String,
    pub working_auto_reject: Option<i64>,
    /// The published version agent contexts enforce; `None` before the first.
    pub enforced: Option<Fetch<EnforcedPolicy>>,
}

#[derive(Debug, Clone)]
pub struct EnforcedPolicy {
    pub rules: String,
    pub auto_reject: Option<i64>,
}

impl ContextPolicyDetail {
    /// The working copy has edits that aren't published.
    pub fn unpublished_changes(&self) -> bool {
        matches!(&self.enforced, Some(Ok(e))
            if e.rules.trim() != self.working.trim() || e.auto_reject != self.working_auto_reject)
    }
}

pub async fn fetch_context_policy(
    client: Client,
    id: String,
    published: Option<String>,
) -> Fetch<ContextPolicyDetail> {
    let working = client.get_curation_policy().curation_policy_id(&id).send().await.map_err(|e| fail(&e))?;
    let enforced = match published {
        None => None,
        Some(v) => Some(
            client
                .get_curation_policy()
                .curation_policy_id(&id)
                .version(v)
                .send()
                .await
                .map(|p| EnforcedPolicy {
                    rules: p.policy_document().to_string(),
                    auto_reject: p.auto_reject_after_seconds(),
                })
                .map_err(|e| fail(&e)),
        ),
    };
    Ok(ContextPolicyDetail {
        description: text(working.description()),
        working: working.policy_document().to_string(),
        working_auto_reject: working.auto_reject_after_seconds(),
        enforced,
    })
}

// ── Curation proposal ─────────────────────────────────────────────────────────

/// A change a curation policy held for a person to accept or reject.
#[derive(Debug, Clone)]
pub struct ContextProposal {
    pub id: String,
    pub context_id: String,
    pub context_name: String,
    pub change_set_id: String,
    pub title: String,
    pub generated_by: Option<String>,
    pub status: String,
    pub status_reason: Option<String>,
    /// Only an allowed end user can read what it changes.
    pub restricted: bool,
    pub expires: Option<String>,
    pub expires_secs: Option<i64>,
    pub created: String,
    pub created_secs: i64,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

fn is_restricted(a: Option<&t::AccessControl>) -> bool {
    a.is_some_and(|a| a.as_str() == "ACL_RESTRICTED")
}

impl ContextProposal {
    pub fn from_sdk(p: &t::CurationProposalSummary, context_name: &str) -> Self {
        Self {
            id: p.id().to_string(),
            context_id: p.agent_context_id().to_string(),
            context_name: context_name.to_string(),
            change_set_id: p.change_set_id().to_string(),
            title: text(p.title()).unwrap_or_else(|| format!("(untitled) {}", p.id())),
            generated_by: p.generated_by().map(|a| words(a.as_str())),
            status: p.status().as_str().to_string(),
            status_reason: p
                .status_reason()
                .map(|r| r.message().to_string())
                .or_else(|| p.status_reason_code().map(|c| words(c.as_str()))),
            restricted: is_restricted(p.access_control()),
            expires: p.expires_at().map(when),
            expires_secs: p.expires_at().map(|d| d.secs()),
            created: when(p.created_at()),
            created_secs: p.created_at().secs(),
            updated: when(p.updated_at()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextProposalSection,
    pub static CONTEXT_PROPOSAL_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_proposal_load,
        Changes "Changes" => crate::app::App::trigger_context_operations_load,
    ]
}

impl Resource for ContextProposal {
    resource_common!(PROPOSAL_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_PROPOSAL_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.title
    }
    fn list_summary(&self) -> Option<String> {
        let expiry = self.expires_secs.map(auto_reject_text);
        Some(expiry.into_iter().chain([self.context_name.clone()]).collect::<Vec<_>>().join(" · "))
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "PENDING_REVIEW" => ResourceState::Pending,
            "PUBLISHING" => ResourceState::Creating,
            "APPROVED" => ResourceState::Available,
            "FAILED" => ResourceState::Unavailable,
            "REJECTED" | "SUPERSEDED" | "ARCHIVED" => ResourceState::Stopped,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} curation proposal",
            self.title,
            self.id,
            self.state_label(),
            self.context_name,
            self.generated_by.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Proposal ID", self.id.as_str()), kv("Agent Context", self.context_name.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws context get-curation-proposal --agent-context-id {} --curation-proposal-id {}",
            shell_quote(&self.context_id),
            shell_quote(&self.id)
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Agent Context", self.context_id.as_str()), kv("Change Set", self.change_set_id.as_str())]
    }
}

/// The curation policies that held a proposal for review.
pub async fn fetch_context_proposal(client: Client, context: String, id: String) -> Fetch<Vec<String>> {
    let d = client
        .get_curation_proposal()
        .agent_context_id(context)
        .curation_proposal_id(id)
        .send()
        .await
        .map_err(|e| fail(&e))?;
    Ok(d.triggering_policies().iter().map(|p| bare_id(p.policy_id()).to_string()).collect())
}

// ── Change set ────────────────────────────────────────────────────────────────

/// One batch of edits to an agent context's graph.
#[derive(Debug, Clone)]
pub struct ContextChangeSet {
    pub id: String,
    pub context_id: String,
    pub context_name: String,
    pub status: String,
    pub generated_by: Option<String>,
    pub status_reason: Option<String>,
    pub restricted: bool,
    pub created: String,
    pub created_secs: i64,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContextChangeSet {
    pub fn from_sdk(c: &t::ChangeSetSummary, context_name: &str) -> Self {
        Self {
            id: c.id().to_string(),
            context_id: c.agent_context_id().to_string(),
            context_name: context_name.to_string(),
            status: c.status().as_str().to_string(),
            generated_by: c.generated_by().map(|a| words(a.as_str())),
            status_reason: c.status_reason().map(|r| r.message().to_string()),
            restricted: is_restricted(c.access_control()),
            created: when(c.created_at()),
            created_secs: c.created_at().secs(),
            updated: when(c.updated_at()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextChangeSetSection,
    pub static CONTEXT_CHANGE_SET_SECTIONS = [
        Overview "Overview",
        Changes "Changes" => crate::app::App::trigger_context_operations_load,
    ]
}

impl Resource for ContextChangeSet {
    resource_common!(CHANGE_SET_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_CHANGE_SET_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.id
    }
    fn list_summary(&self) -> Option<String> {
        let by = self.generated_by.clone();
        Some(by.into_iter().chain([self.context_name.clone(), self.created.clone()]).collect::<Vec<_>>().join(" · "))
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "PENDING" => ResourceState::Pending,
            "DRAFT" | "AUTHORIZED" => ResourceState::Creating,
            "PUBLISHED" => ResourceState::Available,
            "SUPPRESSED" => ResourceState::Stopped,
            "FAILED" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} change set",
            self.id,
            self.state_label(),
            self.context_name,
            self.generated_by.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Change Set ID", self.id.as_str()), kv("Agent Context", self.context_name.as_str())]
    }
    /// The metadata call; the operations are graph content.
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws context get-change-set --agent-context-id {} --change-set-id {}",
            shell_quote(&self.context_id),
            shell_quote(&self.id)
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Agent Context", self.context_id.as_str())]
    }
}

/// One edit, without the values it writes: AWS calls those customer content.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextOperation {
    pub verb: &'static str,
    /// `node customer "Acme"` / `edge PLACES a → b`.
    pub target: String,
    pub properties: Vec<String>,
}

impl ContextOperation {
    pub fn from_sdk(o: &t::ChangeSetOperation) -> Self {
        let none = HashMap::new();
        let (verb, entity, props) = match o {
            t::ChangeSetOperation::Put(p) => ("put", p.entity(), p.properties()),
            t::ChangeSetOperation::Update(u) => ("update", u.entity(), u.properties()),
            t::ChangeSetOperation::Delete(d) => ("delete", d.entity(), d.properties().unwrap_or(&none)),
            _ => ("unknown", None, &none),
        };
        let prop = |k: &str| match props.get(k) {
            Some(t::AnyValue::StringValue(s)) => Some(s.as_str()),
            _ => None,
        };
        let target = match entity {
            Some(t::Entity::EdgeId(e)) => {
                format!("edge {} {} → {}", prop("edgeType").unwrap_or("(untyped)"), e.from(), e.to())
            }
            Some(t::Entity::NodeId(id)) => {
                // A new node's id is a placeholder (`~operations/3`).
                let id = Some(id.as_str()).filter(|i| !i.starts_with('~'));
                let name = prop("nodeName").map(|n| format!("\"{n}\"")).or(id.map(str::to_string));
                let kind = prop("nodeType").unwrap_or_default().to_string();
                ["node".to_string(), kind, name.unwrap_or_default()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            _ => "(a kind this version doesn't know)".to_string(),
        };
        let mut properties: Vec<String> =
            props.keys().filter(|k| !matches!(k.as_str(), "nodeType" | "nodeName" | "edgeType")).cloned().collect();
        properties.sort();
        Self { verb, target, properties }
    }
}

pub async fn fetch_context_operations(
    client: Client,
    context: String,
    change_set: String,
) -> Fetch<(Vec<ContextOperation>, bool)> {
    Ok(read_pages!(
        client.list_change_set_operations().agent_context_id(context).change_set_id(change_set),
        MAX_OPERATIONS,
        ContextOperation::from_sdk
    ))
}

// ── Task ──────────────────────────────────────────────────────────────────────

/// An import into an agent context: a data dictionary, ontologies or
/// verified queries.
#[derive(Debug, Clone)]
pub struct ContextTask {
    pub id: String,
    pub arn: String,
    pub context_id: String,
    pub context_name: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub reason_code: Option<String>,
    pub message: Option<String>,
    pub documents_analyzed: Option<i64>,
    pub change_sets_created: Option<i64>,
    pub change_sets_auto_approved: Option<i64>,
    pub created: String,
    pub created_secs: i64,
    pub updated: String,
    pub tags: HashMap<String, String>,
}

impl ContextTask {
    pub fn from_sdk(k: &t::TaskSummary, context_name: &str) -> Self {
        let kind = words(k.r#type().as_str());
        let stats = k.statistics();
        Self {
            id: k.id().to_string(),
            arn: k.arn().to_string(),
            context_id: k.agent_context_id().to_string(),
            context_name: context_name.to_string(),
            name: text(k.description()).unwrap_or_else(|| kind.clone()),
            kind,
            status: k.status().as_str().to_string(),
            reason_code: k.status_reason_code().map(|c| c.as_str().to_string()),
            message: text(k.status_message()),
            documents_analyzed: stats.and_then(|s| s.number_of_documents_analyzed()),
            change_sets_created: stats.and_then(|s| s.number_of_change_sets_created()),
            change_sets_auto_approved: stats.and_then(|s| s.number_of_change_sets_auto_approved()),
            created: when(k.created_at()),
            created_secs: k.created_at().secs(),
            updated: when(k.updated_at()),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum ContextTaskSection,
    pub static CONTEXT_TASK_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_context_task_load,
    ]
}

impl Resource for ContextTask {
    resource_common!(TASK_TYPE);
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&CONTEXT_TASK_SECTIONS)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} · {} · {}", self.kind, self.context_name, self.created))
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "PENDING" => ResourceState::Pending,
            "IN_PROGRESS" => ResourceState::Creating,
            "CANCELLING" => ResourceState::Deleting,
            "COMPLETED" => ResourceState::Available,
            "FAILED" => ResourceState::Unavailable,
            "CANCELLED" => ResourceState::Stopped,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        words(&self.status)
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} task",
            self.name,
            self.id,
            self.kind,
            self.state_label(),
            self.context_name,
            self.reason_code.as_deref().unwrap_or_default()
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![kv("Task ID", self.id.as_str()), kv("ARN", self.arn.as_str())]
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws context get-task --agent-context-id {} --task-id {}",
            shell_quote(&self.context_id),
            shell_quote(&self.id)
        ))
    }
    fn references(&self) -> Vec<(String, String)> {
        vec![kv("Agent Context", self.context_id.as_str())]
    }
}

#[derive(Debug, Clone, Default)]
pub struct ContextTaskDetail {
    /// `(name, type and size)`.
    pub documents: Vec<(String, String)>,
    /// `(ontology id, version)`.
    pub ontologies: Vec<(String, Option<String>)>,
    pub change_sets: Vec<String>,
}

pub async fn fetch_context_task(client: Client, context: String, id: String) -> Fetch<ContextTaskDetail> {
    use t::TaskInputConfigurationSummary as In;
    let d = client.get_task().agent_context_id(context).task_id(id).send().await.map_err(|e| fail(&e))?;
    let docs = |v: &[t::TaskDocument]| {
        v.iter()
            .map(|x| (x.name().to_string(), document_text(Some(x.content_type().as_str()), Some(x.size_bytes()))))
            .collect()
    };
    let mut out = ContextTaskDetail::default();
    match d.input_configuration() {
        Some(In::ImportDataDictionary(c)) => out.documents = docs(c.documents()),
        Some(In::ImportVerifiedQueries(c)) => out.documents = docs(c.documents()),
        Some(In::ImportOntology(c)) => {
            out.ontologies = c
                .ontologies()
                .iter()
                .map(|o| (bare_id(o.ontology_arn()).to_string(), text(o.ontology_version())))
                .collect();
        }
        _ => {}
    }
    out.change_sets = d
        .outputs()
        .iter()
        .filter_map(|o| match o {
            t::TaskOutput::ChangeSet(c) => Some(c.change_set_id().to_string()),
            _ => None,
        })
        .collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    use aws_smithy_runtime_api::client::http::{http_client_fn, HttpConnector, HttpConnectorFuture, SharedHttpConnector};
    use aws_smithy_runtime_api::client::orchestrator::{HttpRequest, HttpResponse};
    use aws_smithy_types::body::SdkBody;

    /// Answers every request with `f(request body)`: status and CBOR body.
    #[derive(Debug)]
    struct Canned(fn(&[u8]) -> (u16, Vec<u8>));

    impl HttpConnector for Canned {
        fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
            let (status, body) = (self.0)(request.body().bytes().unwrap_or_default());
            let mut resp = HttpResponse::new(status.try_into().unwrap(), SdkBody::from(body));
            resp.headers_mut().insert("content-type", "application/cbor");
            resp.headers_mut().insert("smithy-protocol", "rpc-v2-cbor");
            HttpConnectorFuture::ready(Ok(resp))
        }
    }

    fn canned(f: fn(&[u8]) -> (u16, Vec<u8>)) -> Client {
        Client::from_conf(
            aws_sdk_context::Config::builder()
                .behavior_version(aws_sdk_context::config::BehaviorVersion::latest())
                .region(aws_sdk_context::config::Region::new("us-east-1"))
                .credentials_provider(aws_sdk_context::config::Credentials::new("a", "b", None, None, "test"))
                .retry_config(aws_sdk_context::config::retry::RetryConfig::disabled())
                .http_client(http_client_fn(move |_, _| SharedHttpConnector::new(Canned(f))))
                .build(),
        )
    }

    fn cbor(json: &str) -> Vec<u8> {
        crate::demo::cbor::from_json(json).unwrap()
    }

    #[tokio::test]
    async fn one_change_set_status_failing_keeps_the_others() {
        let client = canned(|body| {
            if body.windows(6).any(|w| w == b"FAILED") {
                return (403, cbor(r#"{"__type":"AccessDeniedException","message":"no"}"#));
            }
            let item = r#"{"items":[{"id":"cs-1","agentContextId":"ac-1","status":"PUBLISHED","createdAt":{"$timestamp":1},"updatedAt":{"$timestamp":1}}]}"#;
            (200, cbor(if body.windows(9).any(|w| w == b"PUBLISHED") { item } else { r#"{"items":[]}"# }))
        });
        let (rows, _, error) = list_change_sets(&client, "ac-1", "ctx").await;
        assert_eq!(rows.len(), 1, "{error:?}");
        assert!(error.unwrap().contains("AccessDenied"));
    }

    /// An answer cut off mid-way is an error that must not quote the answer.
    #[tokio::test]
    async fn an_unreadable_answer_is_never_quoted() {
        let client = canned(|_| (200, b"\xa1eitems\x81\xa1dnamelcustomer".to_vec()));
        let e = list_contexts(&client).await.unwrap_err();
        assert!(e.starts_with("AWS's answer couldn't be read: "), "{e}");
        assert!(!e.contains("customer") && !e.contains("SdkBody"), "{e}");
    }

    fn failed(e: &str) -> Phase {
        Phase::failed("Agent contexts", e.to_string())
    }

    #[test]
    fn a_region_without_the_service_is_quiet_but_a_dead_network_is_not() {
        assert_eq!(report(vec![failed(NO_ENDPOINT), failed(NO_ENDPOINT)], false), Report::Warn(vec![]));
        assert!(matches!(report(vec![failed(NO_ENDPOINT)], true), Report::Fatal(_)));
        // A denied call is never "not offered".
        assert!(matches!(report(vec![failed("AccessDeniedException: no")], false), Report::Fatal(_)));
        assert_eq!(
            report(vec![Phase::ok(), failed("AccessDeniedException: no")], true),
            Report::Warn(vec!["Agent contexts: AccessDeniedException: no".into()])
        );
    }

    #[test]
    fn a_denied_list_is_recorded_on_the_context_not_dropped() {
        let (mut slot, mut failures) = (Listed::Read { more: false }, vec![]);
        let rows = keep::<ContextTask>(Err("denied".into()), "Tasks", &mut slot, &mut failures);
        assert!(rows.is_empty());
        assert_eq!(slot, Listed::Failed("denied".into()));
        assert_eq!(failures, [("Tasks", "denied".to_string())]);
        keep::<ContextTask>(Ok((vec![], true)), "Tasks", &mut slot, &mut failures);
        assert_eq!(slot, Listed::Read { more: true });
    }

    #[test]
    fn ids_and_spans() {
        assert_eq!(bare_id("arn:aws:context:us-east-1:1:connection/conn-1"), "conn-1");
        assert_eq!(bare_id("conn-1"), "conn-1");
        assert_eq!(span_text(1800), "30m");
        assert_eq!(span_text(6 * 3600), "6h");
        assert_eq!(span_text(3 * 86_400), "3d");
        assert_eq!(auto_reject_text(0), "auto-reject due");
    }
}
