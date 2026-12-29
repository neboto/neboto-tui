use crate::aws::client::AwsClients;
use crate::aws::pagination::next_page_token;
use crate::aws::resource::{native_state_label, Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_inspector2::types::{
    FilterCriteria, Finding, SortCriteria, SortField, SortOrder, StringComparison, StringFilter,
};
use aws_sdk_inspector2::Client as InspClient;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

/// Findings fetched per scope are capped to keep memory bounded. Hitting the
/// cap is never silent: the load warns, and every By Resource row says its
/// tally is partial.
const MAX_FINDINGS: usize = 1000;

/// Coverage rows fetched are capped the same way (and warn the same way).
const MAX_COVERAGE: usize = 1000;

/// Severity scope — a variant-cached server-side filter (like GuardDuty/SH).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspSeverityScope {
    Critical,
    High,
    Medium,
    All,
}

impl InspSeverityScope {
    fn labels(&self) -> Option<&'static [&'static str]> {
        match self {
            InspSeverityScope::Critical => Some(&["CRITICAL"]),
            InspSeverityScope::High => Some(&["CRITICAL", "HIGH"]),
            InspSeverityScope::Medium => Some(&["CRITICAL", "HIGH", "MEDIUM"]),
            InspSeverityScope::All => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            InspSeverityScope::Critical => "Critical",
            InspSeverityScope::High => "High+",
            InspSeverityScope::Medium => "Medium+",
            InspSeverityScope::All => "All",
        }
    }
}

/// Amazon Inspector (v2) — continuous vulnerability scanning. Sub-tabs
/// Findings / Coverage. Findings are full from `list_findings` (no per-finding
/// Get), filtered to ACTIVE + severity ≥ scope, severity-ranked. Coverage lists
/// what's being scanned.
pub struct InspectorService {
    client: InspClient,
    scope: InspSeverityScope,
}

impl InspectorService {
    pub fn new(aws_clients: &AwsClients, scope: InspSeverityScope) -> Self {
        Self {
            client: aws_clients.inspector2_client(),
            scope,
        }
    }
}

#[async_trait]
impl AwsService for InspectorService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Inspector
    }

    fn name(&self) -> &str {
        "Inspector"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Inspector)
            .await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;
        let mut truncated = false;
        // Accumulate every finding so we can also stream a by-resource grouping.
        let mut all_findings: Vec<InspFinding> = Vec::new();

        // ── Findings (full from list_findings, severity-ranked) ──────────────
        let filter = build_filter(self.scope);
        let sort = SortCriteria::builder()
            .field(SortField::Severity)
            .sort_order(SortOrder::Desc)
            .build()
            .ok();

        let mut token: Option<String> = None;
        loop {
            let mut req = self
                .client
                .list_findings()
                .filter_criteria(filter.clone())
                .max_results(100);
            if let Some(s) = &sort {
                req = req.sort_criteria(s.clone());
            }
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            let page = match req.send().await {
                Ok(p) => p,
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: friendly_error(&crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            };

            let mut batch: Vec<InspFinding> =
                page.findings().iter().map(InspFinding::from_sdk).collect();
            batch.sort_by(finding_order);
            if !batch.is_empty() {
                all_findings.extend(batch.iter().cloned());
                let boxed: Vec<Box<dyn Resource>> = batch
                    .into_iter()
                    .map(|f| Box::new(f) as Box<dyn Resource>)
                    .collect();
                total += boxed.len();
                let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                    service: service_type,
                    resources: boxed,
                    progress: LoadProgress {
                        loaded_count: total,
                        total_count: None,
                        status_message: None,
                    },
                });
            }

            token = next_page_token(page.next_token(), &token);
            if token.is_none() {
                break;
            }
            if total >= MAX_FINDINGS {
                truncated = true;
                let _ = event_tx.send(Event::ResourceLoadWarning {
                    service: service_type,
                    warning: format!(
                        "findings: showing the first {} ({} scope) — more exist; `t` narrows the severity scope",
                        total,
                        self.scope.label()
                    ),
                });
                break;
            }
        }

        // ── By-resource grouping (console-style: by instance / image / fn) ───
        let groups = InspResourceGroup::group(&all_findings, self.scope, truncated);
        if !groups.is_empty() {
            let boxed: Vec<Box<dyn Resource>> = groups
                .into_iter()
                .map(|g| Box::new(g) as Box<dyn Resource>)
                .collect();
            total += boxed.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: boxed,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // ── Coverage (what's being scanned) ──────────────────────────────────
        let mut cov_token: Option<String> = None;
        let mut coverage: Vec<Box<dyn Resource>> = Vec::new();
        loop {
            let mut req = self.client.list_coverage().max_results(200);
            if let Some(t) = &cov_token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for c in page.covered_resources() {
                        coverage.push(Box::new(InspCoverage::from_sdk(c)) as Box<dyn Resource>);
                    }
                    cov_token = next_page_token(page.next_token(), &cov_token);
                    if cov_token.is_none() {
                        break;
                    }
                    if coverage.len() >= MAX_COVERAGE {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!(
                                "coverage: showing the first {} resources — more exist",
                                coverage.len()
                            ),
                        });
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!(
                            "coverage: {}",
                            crate::error::sdk_error_message(&e)
                        ),
                    });
                    break;
                }
            }
        }
        if !coverage.is_empty() {
            total += coverage.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: coverage,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // ── Suppression filters (why a finding seems to be missing) ──────────
        let mut filters: Vec<Box<dyn Resource>> = Vec::new();
        let mut f_token: Option<String> = None;
        loop {
            let mut req = self.client.list_filters().max_results(100);
            if let Some(t) = &f_token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for f in page.filters() {
                        filters.push(Box::new(InspFilter::from_sdk(f)) as Box<dyn Resource>);
                    }
                    f_token = next_page_token(page.next_token(), &f_token);
                    if f_token.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("filters: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        if !filters.is_empty() {
            total += filters.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: filters,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // ── Accounts: this one first, then members (administrator only) ─────
        // `BatchGetAccountStatus` with no ids answers for the caller.
        let mut own: Option<InspMember> = match self.client.batch_get_account_status().send().await {
            Ok(out) => out.accounts().first().map(InspMember::own),
            Err(e) => {
                let _ = event_tx.send(Event::ResourceLoadWarning {
                    service: service_type,
                    warning: format!("account status: {}", crate::error::sdk_error_message(&e)),
                });
                None
            }
        };
        let mut members: Vec<InspMember> = Vec::new();
        let mut m_token: Option<String> = None;
        loop {
            // `only_associated(false)` so removed / disassociated members show
            // too: an account that fell out of the org is a coverage gap.
            let mut req = self.client.list_members().only_associated(false).max_results(50);
            if let Some(t) = &m_token {
                req = req.next_token(t);
            }
            match req.send().await {
                Ok(page) => {
                    for m in page.members() {
                        members.push(InspMember::from_sdk(m));
                    }
                    m_token = next_page_token(page.next_token(), &m_token);
                    if m_token.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    // Not being the administrator is expected for most
                    // accounts; stay silent then (the tab's empty state says
                    // so) and warn for anything else.
                    let msg = crate::error::sdk_error_message(&e);
                    if is_not_admin_error(&msg) {
                        if let Some(o) = own.as_mut() {
                            o.members_note = Some(
                                "· member accounts: only the Inspector administrator can list them".to_string(),
                            );
                        }
                    } else {
                        let _ = event_tx.send(Event::ResourceLoadWarning {
                            service: service_type,
                            warning: format!("members: {}", msg),
                        });
                    }
                    break;
                }
            }
        }
        // Each member's scan types, 10 accounts per call (the API's limit).
        members.retain(|m| own.as_ref().is_none_or(|o| o.account_id != m.account_id));
        let ids: Vec<String> = members.iter().map(|m| m.account_id.clone()).collect();
        for chunk in ids.chunks(10) {
            match self.client.batch_get_account_status().set_account_ids(Some(chunk.to_vec())).send().await {
                Ok(out) => {
                    for a in out.accounts() {
                        if let Some(m) = members.iter_mut().find(|m| m.account_id == a.account_id()) {
                            m.apply_status(a);
                        }
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("member account status: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        let accounts: Vec<Box<dyn Resource>> = own
            .into_iter()
            .chain(members)
            .map(|m| Box::new(m) as Box<dyn Resource>)
            .collect();
        if !accounts.is_empty() {
            total += accounts.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: accounts,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        }

        // ── CIS benchmark scan configurations, then the newest scans ─────────
        let mut cis: Vec<Box<dyn Resource>> = Vec::new();
        let mut c_token: Option<String> = None;
        loop {
            match self.client.list_cis_scan_configurations().max_results(100).set_next_token(c_token.clone()).send().await {
                Ok(page) => {
                    cis.extend(
                        page.scan_configurations()
                            .iter()
                            .map(|c| Box::new(InspCisConfig::from_sdk(c)) as Box<dyn Resource>),
                    );
                    c_token = next_page_token(page.next_token(), &c_token);
                    if c_token.is_none() || cis.len() >= MAX_CIS_SCANS {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("CIS scan configurations: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        let mut scans = 0usize;
        let mut s_token: Option<String> = None;
        loop {
            let req = self
                .client
                .list_cis_scans()
                .sort_by(aws_sdk_inspector2::types::ListCisScansSortBy::ScanStartDate)
                .sort_order(aws_sdk_inspector2::types::CisSortOrder::Desc)
                .max_results(50)
                .set_next_token(s_token.clone());
            match req.send().await {
                Ok(page) => {
                    for c in page.scans().iter().take(MAX_CIS_SCANS - scans) {
                        cis.push(Box::new(InspCisScan::from_sdk(c)) as Box<dyn Resource>);
                        scans += 1;
                    }
                    s_token = next_page_token(page.next_token(), &s_token);
                    if s_token.is_none() || scans >= MAX_CIS_SCANS {
                        break;
                    }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadWarning {
                        service: service_type,
                        warning: format!("CIS scans: {}", crate::error::sdk_error_message(&e)),
                    });
                    break;
                }
            }
        }
        if !cis.is_empty() {
            total += cis.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: cis,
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

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

fn eq(value: &str) -> StringFilter {
    StringFilter::builder()
        .comparison(StringComparison::Equals)
        .value(value)
        .build()
        .expect("StringFilter requires comparison + value")
}

fn build_filter(scope: InspSeverityScope) -> FilterCriteria {
    let mut f = FilterCriteria::builder().finding_status(eq("ACTIVE"));
    if let Some(labels) = scope.labels() {
        for l in labels {
            f = f.severity(eq(l));
        }
    }
    f.build()
}

fn friendly_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    if low.contains("accessdenied") || low.contains("not enabled") || low.contains("not authorized") {
        "Amazon Inspector isn't enabled in this region (or read access is missing).".to_string()
    } else {
        format!("Failed to load Inspector: {}", raw)
    }
}

// ── Severity helpers ─────────────────────────────────────────────────────────

fn severity_rank(label: &str) -> u8 {
    match label {
        "CRITICAL" => 5,
        "HIGH" => 4,
        "MEDIUM" => 3,
        "LOW" => 2,
        "INFORMATIONAL" => 1,
        _ => 0, // UNTRIAGED / unknown
    }
}

pub fn severity_to_state(label: &str) -> ResourceState {
    match label {
        "CRITICAL" | "HIGH" => ResourceState::Unavailable,
        "MEDIUM" => ResourceState::Pending,
        _ => ResourceState::Unknown(String::new()),
    }
}

// ── InspFinding ──────────────────────────────────────────────────────────────

/// Reference URLs / network-path steps shown before a `· N more` note.
const MAX_LIST_ROWS: usize = 10;

#[derive(Debug, Clone)]
pub struct InspFinding {
    pub arn: String,
    pub title: String,
    pub description: String,
    pub finding_type: String,
    pub severity_label: String,
    pub status: String,
    /// `None` when Inspector hasn't scored the finding — typically a CVE too
    /// new for NVD to have a CVSS. The severity then stands on its own (the
    /// vendor advisory's), so never render this as `0.0`.
    pub inspector_score: Option<f64>,
    /// The advisory vendor's own rating (`packageVulnerabilityDetails.vendorSeverity`).
    pub vendor_severity: String,
    /// EPSS: probability (0–1) the CVE is exploited in the next 30 days.
    pub epss: Option<f64>,
    pub last_known_exploit: Option<String>,
    pub aws_account_id: String,
    pub resource_region: String,
    pub resource_type: String,
    pub resource_id: String,
    /// ECR container-image findings only: the repository + image tags, so the
    /// resource reads as `repository:tag` instead of a bare image digest.
    pub repository: String,
    pub image_tags: Vec<String>,
    pub cve: String,
    pub related_vulnerabilities: Vec<String>,
    /// Every vulnerable package as `name@version → fixed X`.
    pub packages: Vec<String>,
    pub fix_available: String,
    pub exploit_available: String,
    /// The Vulnerability section (scoring, advisory, packages, references),
    /// built once at ingestion.
    pub vuln_rows: Vec<(String, String)>,
    /// Type-specific resource detail (ECR image / EC2 instance / Lambda).
    pub resource_rows: Vec<(String, String)>,
    pub remediation_text: String,
    pub remediation_url: String,
    pub first_observed: Option<String>,
    pub last_observed: Option<String>,
    pub updated_at: Option<String>,
    /// The affected resource's tags — so `tag:` filters and the ownership
    /// ribbon work on findings.
    pub tags: HashMap<String, String>,
    /// Everything searchable, precomputed (`search_text` runs per keystroke).
    pub search_blob: String,
    pub raw_json: String,
}

fn fmt_dt(d: &aws_smithy_types::DateTime) -> String {
    fmt_epoch_secs(d.secs())
}

/// `0.0423` → `0.0423 (4.2%)`.
fn fmt_epss(p: f64) -> String {
    format!("{:.4} ({:.1}%)", p, p * 100.0)
}

/// Push `(key, value)` when the value is non-empty.
fn push_some(rows: &mut Vec<(String, String)>, key: &str, value: Option<&str>) {
    if let Some(v) = value.filter(|v| !v.is_empty()) {
        rows.push((key.to_string(), v.to_string()));
    }
}

/// A capped list of rows under one key, with the `· N more` note.
fn push_capped(rows: &mut Vec<(String, String)>, key: &str, values: &[String]) {
    for v in values.iter().take(MAX_LIST_ROWS) {
        rows.push((key.to_string(), v.clone()));
    }
    if values.len() > MAX_LIST_ROWS {
        rows.push((String::new(), format!("· {} more", values.len() - MAX_LIST_ROWS)));
    }
}

impl InspFinding {
    pub(crate) fn from_sdk(f: &Finding) -> Self {
        let finding_type = f.r#type().as_str().to_string();
        let severity_label = f.severity().as_str().to_string();
        let status = f.status().as_str().to_string();
        let inspector_score = f.inspector_score();
        let epss = f.epss().map(|e| e.score());
        let last_known_exploit = f
            .exploitability_details()
            .and_then(|e| e.last_known_exploit_at())
            .map(fmt_dt);

        let first_resource = f.resources().first();
        let (resource_type, resource_id) = first_resource
            .map(|r| (r.r#type().as_str().to_string(), r.id().to_string()))
            .unwrap_or_default();
        let resource_region = first_resource
            .and_then(|r| r.region())
            .unwrap_or_default()
            .to_string();
        let tags = first_resource
            .and_then(|r| r.tags())
            .cloned()
            .unwrap_or_default();

        // Container images carry a repository + tags in their resource details;
        // capture them so the resource reads as `repo:tag`, not an image digest.
        let (mut repository, mut image_tags) = (String::new(), Vec::new());
        let mut resource_rows: Vec<(String, String)> = Vec::new();
        if let Some(d) = first_resource.and_then(|r| r.details()) {
            if let Some(img) = d.aws_ecr_container_image() {
                repository = img.repository_name().to_string();
                image_tags = img.image_tags().to_vec();
                push_some(&mut resource_rows, "Registry", Some(img.registry()));
                push_some(&mut resource_rows, "Image Hash", Some(img.image_hash()));
                push_some(&mut resource_rows, "Pushed", img.pushed_at().map(fmt_dt).as_deref());
                push_some(&mut resource_rows, "Author", img.author());
                push_some(&mut resource_rows, "Architecture", img.architecture());
                push_some(&mut resource_rows, "Platform", img.platform());
                if let Some(n) = img.in_use_count() {
                    resource_rows.push(("In Use Count".to_string(), n.to_string()));
                }
                push_some(&mut resource_rows, "Last In Use", img.last_in_use_at().map(fmt_dt).as_deref());
            }
            if let Some(ec2) = d.aws_ec2_instance() {
                push_some(&mut resource_rows, "AMI", ec2.image_id());
                push_some(&mut resource_rows, "Platform", ec2.platform());
                push_some(&mut resource_rows, "VPC", ec2.vpc_id());
                push_some(&mut resource_rows, "Subnet", ec2.subnet_id());
                push_some(&mut resource_rows, "Key Pair", ec2.key_name());
                push_some(&mut resource_rows, "Instance Profile", ec2.iam_instance_profile_arn());
                push_some(&mut resource_rows, "Launched", ec2.launched_at().map(fmt_dt).as_deref());
            }
            if let Some(fun) = d.aws_lambda_function() {
                push_some(&mut resource_rows, "Function", Some(fun.function_name()));
                push_some(&mut resource_rows, "Runtime", Some(fun.runtime().as_str()));
                push_some(&mut resource_rows, "Version", Some(fun.version()));
                push_some(&mut resource_rows, "Package Type", fun.package_type().map(|p| p.as_str()));
                let archs: Vec<&str> = fun.architectures().iter().map(|a| a.as_str()).collect();
                if !archs.is_empty() {
                    resource_rows.push(("Architectures".to_string(), archs.join(", ")));
                }
                push_some(&mut resource_rows, "Execution Role", Some(fun.execution_role_arn()));
                push_some(&mut resource_rows, "Last Modified", fun.last_modified_at().map(fmt_dt).as_deref());
                push_capped(&mut resource_rows, "Layer", fun.layers());
                if let Some(vpc) = fun.vpc_config() {
                    push_some(&mut resource_rows, "VPC", vpc.vpc_id());
                    push_capped(&mut resource_rows, "Subnet", vpc.subnet_ids());
                    push_capped(&mut resource_rows, "Security Group", vpc.security_group_ids());
                }
            }
        }

        let mut cve = String::new();
        let mut vendor_severity = String::new();
        let mut related_vulnerabilities: Vec<String> = Vec::new();
        let mut packages: Vec<String> = Vec::new();
        // Package paths / managers etc. — searchable, not shown in the list.
        let mut package_search: Vec<String> = Vec::new();
        let mut code_search: Vec<String> = Vec::new();

        // ── Scoring (every finding type) ─────────────────────────────────────
        let mut vuln_rows: Vec<(String, String)> = vec![("Scoring".to_string(), String::new())];
        vuln_rows.push((
            "Inspector Score".to_string(),
            match inspector_score {
                Some(s) => format!("{:.1}", s),
                None => "— not scored by Inspector (no CVSS yet)".to_string(),
            },
        ));
        if let Some(pv) = f.package_vulnerability_details() {
            vendor_severity = pv.vendor_severity().unwrap_or_default().to_string();
        }
        push_some(&mut vuln_rows, "Vendor Severity", Some(vendor_severity.as_str()));
        if let Some(p) = epss {
            vuln_rows.push(("EPSS".to_string(), fmt_epss(p)));
        }
        push_some(&mut vuln_rows, "Last Known Exploit", last_known_exploit.as_deref());
        if let Some(adj) = f.inspector_score_details().and_then(|d| d.adjusted_cvss()) {
            let src = match adj.cvss_source() {
                Some(c) if !c.is_empty() => format!("{} via {}", adj.score_source(), c),
                _ => adj.score_source().to_string(),
            };
            vuln_rows.push((
                "Adjusted CVSS".to_string(),
                format!("{} (v{}, {}) {}", adj.score(), adj.version(), src, adj.scoring_vector()),
            ));
            for a in adj.adjustments() {
                vuln_rows.push((format!("    {}", a.metric()), a.reason().to_string()));
            }
        }

        if let Some(pv) = f.package_vulnerability_details() {
            for score in pv.cvss() {
                let key = if score.source().is_empty() {
                    "CVSS".to_string()
                } else {
                    format!("CVSS · {}", score.source())
                };
                vuln_rows.push((
                    key,
                    format!("{} (v{}) {}", score.base_score(), score.version(), score.scoring_vector()),
                ));
            }

            cve = pv.vulnerability_id().to_string();
            related_vulnerabilities = pv.related_vulnerabilities().to_vec();
            vuln_rows.push((String::new(), String::new()));
            vuln_rows.push(("Advisory".to_string(), String::new()));
            vuln_rows.push(("CVE".to_string(), cve.clone()));
            if !related_vulnerabilities.is_empty() {
                vuln_rows.push(("Related".to_string(), related_vulnerabilities.join(", ")));
            }
            push_some(&mut vuln_rows, "Source", Some(pv.source()));
            push_some(&mut vuln_rows, "Source URL", pv.source_url());
            push_some(&mut vuln_rows, "Vendor Published", pv.vendor_created_at().map(fmt_dt).as_deref());
            push_some(&mut vuln_rows, "Vendor Updated", pv.vendor_updated_at().map(fmt_dt).as_deref());

            if !pv.vulnerable_packages().is_empty() {
                vuln_rows.push((String::new(), String::new()));
                vuln_rows.push(("Vulnerable Packages".to_string(), String::new())); // group header
                for p in pv.vulnerable_packages() {
                    let fixed = p.fixed_in_version().unwrap_or("—");
                    let line = format!("{}@{} → fixed {}", p.name(), p.version(), fixed);
                    vuln_rows.push((format!("  {}", line), String::new()));
                    let manager = p.package_manager().map(|m| m.as_str());
                    push_some(&mut vuln_rows, "    Manager", manager);
                    push_some(&mut vuln_rows, "    Arch", p.arch());
                    push_some(&mut vuln_rows, "    Release", p.release());
                    if p.epoch() != 0 {
                        vuln_rows.push(("    Epoch".to_string(), p.epoch().to_string()));
                    }
                    push_some(&mut vuln_rows, "    File", p.file_path());
                    push_some(&mut vuln_rows, "    Remediation", p.remediation());
                    push_some(&mut vuln_rows, "    Image Layer", p.source_layer_hash());
                    push_some(&mut vuln_rows, "    Lambda Layer", p.source_lambda_layer_arn());
                    package_search.extend(
                        [manager, p.file_path(), p.source_lambda_layer_arn(), p.remediation()]
                            .into_iter()
                            .flatten()
                            .map(str::to_string),
                    );
                    packages.push(line);
                }
            }
            if !pv.reference_urls().is_empty() {
                vuln_rows.push((String::new(), String::new()));
                vuln_rows.push(("References".to_string(), String::new()));
                push_capped(&mut vuln_rows, "Reference", pv.reference_urls());
            }
        } else if let Some(nr) = f.network_reachability_details() {
            vuln_rows.push((String::new(), String::new()));
            vuln_rows.push(("Network Reachability".to_string(), String::new()));
            vuln_rows.push(("Protocol".to_string(), nr.protocol().as_str().to_string()));
            if let Some(pr) = nr.open_port_range() {
                vuln_rows.push(("Open Ports".to_string(), format!("{}–{}", pr.begin(), pr.end())));
            }
            if let Some(path) = nr.network_path() {
                let steps = path.steps();
                if !steps.is_empty() {
                    vuln_rows.push((String::new(), String::new()));
                    vuln_rows.push(("Network Path".to_string(), String::new()));
                    for s in steps.iter().take(MAX_LIST_ROWS * 2) {
                        // Value is the component id (sg-/eni-/igw-…), so it's jumpable.
                        vuln_rows.push((format!("  {}", s.component_type()), s.component_id().to_string()));
                        code_search.push(s.component_id().to_string());
                    }
                    if steps.len() > MAX_LIST_ROWS * 2 {
                        vuln_rows.push((String::new(), format!("· {} more", steps.len() - MAX_LIST_ROWS * 2)));
                    }
                }
            }
        } else if let Some(cv) = f.code_vulnerability_details() {
            vuln_rows.push((String::new(), String::new()));
            vuln_rows.push(("Code Vulnerability".to_string(), String::new()));
            vuln_rows.push(("Detector".to_string(), cv.detector_name().to_string()));
            push_some(&mut vuln_rows, "Detector ID", Some(cv.detector_id()));
            push_some(&mut vuln_rows, "Rule ID", cv.rule_id());
            if !cv.cwes().is_empty() {
                vuln_rows.push(("CWEs".to_string(), cv.cwes().join(", ")));
            }
            if !cv.detector_tags().is_empty() {
                vuln_rows.push(("Detector Tags".to_string(), cv.detector_tags().join(", ")));
            }
            if let Some(fp) = cv.file_path() {
                vuln_rows.push((
                    "File".to_string(),
                    format!("{}:{}–{}", fp.file_name(), fp.start_line(), fp.end_line()),
                ));
                push_some(&mut vuln_rows, "Path", Some(fp.file_path()));
                code_search.push(fp.file_path().to_string());
            }
            push_some(&mut vuln_rows, "Lambda Layer", cv.source_lambda_layer_arn());
            if !cv.reference_urls().is_empty() {
                vuln_rows.push((String::new(), String::new()));
                vuln_rows.push(("References".to_string(), String::new()));
                push_capped(&mut vuln_rows, "Reference", cv.reference_urls());
            }
            code_search.push(cv.detector_name().to_string());
            code_search.extend(cv.rule_id().map(str::to_string));
            code_search.extend(cv.cwes().iter().cloned());
            code_search.extend(cv.detector_tags().iter().cloned());
        }

        let fix_available = f
            .fix_available()
            .map(|x| x.as_str().to_string())
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let exploit_available = f
            .exploit_available()
            .map(|x| x.as_str().to_string())
            .unwrap_or_else(|| "UNKNOWN".to_string());

        let (remediation_text, remediation_url) = match f.remediation().and_then(|r| r.recommendation()) {
            Some(rec) => (
                rec.text().unwrap_or_default().to_string(),
                rec.url().unwrap_or_default().to_string(),
            ),
            None => (String::new(), String::new()),
        };

        let title = f.title().unwrap_or_default().to_string();
        let description = f.description().to_string();
        let first_observed = Some(fmt_dt(f.first_observed_at()));
        let last_observed = Some(fmt_dt(f.last_observed_at()));
        let updated_at = f.updated_at().map(fmt_dt);

        let mut search_parts: Vec<String> = vec![
            title.clone(),
            cve.clone(),
            related_vulnerabilities.join(" "),
            severity_label.clone(),
            vendor_severity.clone(),
            finding_type.clone(),
            status.clone(),
            resource_type.clone(),
            resource_id.clone(),
            repository.clone(),
            image_tags.join(" "),
            packages.join(" "),
            package_search.join(" "),
            code_search.join(" "),
            f.aws_account_id().to_string(),
            resource_region.clone(),
            f.finding_arn().to_string(),
        ];
        // Words a triage search reaches for, only when they hold.
        if fix_available == "YES" {
            search_parts.push("fixable fix-available".to_string());
        }
        if exploit_available == "YES" {
            search_parts.push("exploitable exploit-available".to_string());
        }
        if inspector_score.is_none() {
            search_parts.push("unscored".to_string());
        }
        for (k, v) in &tags {
            search_parts.push(format!("{}={}", k, v));
        }
        for (_, v) in &resource_rows {
            search_parts.push(v.clone());
        }
        search_parts.push(description.clone());
        let search_blob = search_parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" ");

        Self {
            arn: f.finding_arn().to_string(),
            title,
            description,
            finding_type,
            severity_label,
            status,
            inspector_score,
            vendor_severity,
            epss,
            last_known_exploit,
            aws_account_id: f.aws_account_id().to_string(),
            resource_region,
            resource_type,
            resource_id,
            repository,
            image_tags,
            cve,
            related_vulnerabilities,
            packages,
            fix_available,
            exploit_available,
            vuln_rows,
            resource_rows,
            remediation_text,
            remediation_url,
            first_observed,
            last_observed,
            updated_at,
            tags,
            search_blob,
            raw_json: raw_json(f),
        }
    }

    /// Exploitable + a fix available = act now.
    pub fn is_actionable(&self) -> bool {
        self.exploit_available == "YES" && self.fix_available == "YES"
    }

    /// `CRITICAL (9.8)`, or `CRITICAL (no score)` when Inspector hasn't scored
    /// it — never `(0.0)`, which reads as a real score of zero.
    pub fn severity_display(&self) -> String {
        match self.inspector_score {
            Some(s) => format!("{} ({:.1})", self.severity_label, s),
            None => format!("{} (no score)", self.severity_label),
        }
    }

    /// The score for sorting; unscored sorts below any scored finding of the
    /// same severity.
    fn sort_score(&self) -> f64 {
        self.inspector_score.unwrap_or(-1.0)
    }

    pub fn epss_display(&self) -> Option<String> {
        self.epss.map(fmt_epss)
    }

    /// A human-friendly label for the affected resource. Container images read
    /// as `repository:tag` (`+N` when multiply-tagged, `repo@sha256:abcd…` when
    /// untagged) instead of the bare image digest; other types keep their id.
    pub fn resource_display(&self) -> String {
        if self.resource_type == "AWS_ECR_CONTAINER_IMAGE" && !self.repository.is_empty() {
            if let Some(tag) = self.image_tags.first() {
                let more = match self.image_tags.len() {
                    0 | 1 => String::new(),
                    n => format!(" +{}", n - 1),
                };
                return format!("{}:{}{}", self.repository, tag, more);
            }
            return format!("{}@{}", self.repository, short_digest(&self.resource_id));
        }
        self.resource_id.clone()
    }
}

/// Severity first, then Inspector score (unscored last), then EPSS.
fn finding_order(a: &InspFinding, b: &InspFinding) -> std::cmp::Ordering {
    severity_rank(&b.severity_label)
        .cmp(&severity_rank(&a.severity_label))
        .then(b.sort_score().partial_cmp(&a.sort_score()).unwrap_or(std::cmp::Ordering::Equal))
        .then(
            b.epss
                .unwrap_or(-1.0)
                .partial_cmp(&a.epss.unwrap_or(-1.0))
                .unwrap_or(std::cmp::Ordering::Equal),
        )
}

/// Truncate an image-digest reference to `sha256:` + the first 12 hex chars.
fn short_digest(id: &str) -> String {
    match id.find("sha256:") {
        Some(idx) => {
            let end = (idx + "sha256:".len() + 12).min(id.len());
            format!("{}…", &id[idx..end])
        }
        None => id.to_string(),
    }
}

crate::sections! {
    pub enum InspFindingDetailSection,
    pub static INSP_FINDING_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_insp_threat_intel_load,
        Vulnerability "Vulnerability",
        ThreatIntel "Threat Intel" => crate::app::App::trigger_insp_threat_intel_load,
        Resource "Resource",
        Remediation "Remediation",
    ]
}

impl Resource for InspFinding {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&INSP_FINDING_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        if self.title.is_empty() {
            &self.cve
        } else {
            &self.title
        }
    }
    fn resource_type(&self) -> &str {
        "Inspector Finding"
    }
    fn list_summary(&self) -> Option<String> {
        Some(self.resource_display()).filter(|s| !s.is_empty())
    }
    fn state(&self) -> ResourceState {
        severity_to_state(&self.severity_label)
    }

    fn state_label(&self) -> String {
        native_state_label(&self.severity_label, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        // Includes the ARN, so a by-resource group can jump to one finding by
        // setting the search query to it (see insp_resource_finding_jump).
        self.search_blob.clone()
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Title".to_string(), self.title.clone()),
            ("Severity".to_string(), self.severity_display()),
            ("CVE".to_string(), self.cve.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/inspector/v2/home?region={}#/findings",
            region, region
        ))
    }
    fn raw_content(&self) -> Option<String> {
        Some(self.raw_json.clone())
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── InspCoverage ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct InspCoverage {
    pub resource_id: String,
    pub resource_type: String,
    pub scan_type: String,
    pub scan_status: String,
    pub tags: HashMap<String, String>,
}

impl InspCoverage {
    fn from_sdk(c: &aws_sdk_inspector2::types::CoveredResource) -> Self {
        Self {
            resource_id: c.resource_id().to_string(),
            resource_type: c.resource_type().as_str().to_string(),
            scan_type: c.scan_type().as_str().to_string(),
            scan_status: c
                .scan_status()
                .map(|s| s.status_code().as_str().to_string())
                .unwrap_or_default(),
            tags: HashMap::new(),
        }
    }
}

impl Resource for InspCoverage {
    fn id(&self) -> &str {
        &self.resource_id
    }
    fn name(&self) -> &str {
        &self.resource_id
    }
    fn resource_type(&self) -> &str {
        "Inspector Coverage"
    }
    fn state(&self) -> ResourceState {
        match self.scan_status.as_str() {
            "ACTIVE" => ResourceState::Available,
            "INACTIVE" => ResourceState::Stopped,
            other => ResourceState::Unknown(other.to_string()),
        }
    }

    fn state_label(&self) -> String {
        native_state_label(&self.scan_status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.resource_id, self.resource_type, self.scan_type, self.scan_status
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Resource".to_string(), self.resource_id.clone()),
            ("Type".to_string(), self.resource_type.clone()),
            ("Scan Type".to_string(), self.scan_type.clone()),
            ("Scan Status".to_string(), self.scan_status.clone()),
        ]
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── InspFilter (suppression and other filters) ───────────────────────────────

/// `ListMembers` is administrator-only; the service says so in words, which is
/// the only signal we get that this account simply isn't one.
fn is_not_admin_error(msg: &str) -> bool {
    let m = msg.to_lowercase();
    m.contains("administrator") || m.contains("delegated") || m.contains("organization")
}

fn fmt_string_filters(fs: &[aws_sdk_inspector2::types::StringFilter]) -> String {
    fs.iter()
        .map(|f| match f.comparison().as_str() {
            "EQUALS" => format!("= {}", f.value()),
            "PREFIX" => format!("starts with {}", f.value()),
            "NOT_EQUALS" => format!("≠ {}", f.value()),
            other => format!("{} {}", other.to_lowercase(), f.value()),
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn fmt_date_filters(fs: &[aws_sdk_inspector2::types::DateFilter]) -> String {
    fs.iter()
        .map(|f| match (f.start_inclusive(), f.end_inclusive()) {
            (Some(a), Some(b)) => format!("{} to {}", fmt_dt(a), fmt_dt(b)),
            (Some(a), None) => format!("from {}", fmt_dt(a)),
            (None, Some(b)) => format!("until {}", fmt_dt(b)),
            (None, None) => "any date".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn fmt_number_filters(fs: &[aws_sdk_inspector2::types::NumberFilter]) -> String {
    fs.iter()
        .map(|f| match (f.lower_inclusive(), f.upper_inclusive()) {
            (Some(a), Some(b)) => format!("{} to {}", a, b),
            (Some(a), None) => format!(">= {}", a),
            (None, Some(b)) => format!("<= {}", b),
            (None, None) => "any".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn fmt_map_filters(fs: &[aws_sdk_inspector2::types::MapFilter]) -> String {
    fs.iter()
        .map(|f| match f.value() {
            Some(v) => format!("{} = {}", f.key(), v),
            None => format!("{} (any value)", f.key()),
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn fmt_port_filters(fs: &[aws_sdk_inspector2::types::PortRangeFilter]) -> String {
    fs.iter()
        .map(|f| match (f.begin_inclusive(), f.end_inclusive()) {
            (Some(a), Some(b)) if a == b => a.to_string(),
            (Some(a), Some(b)) => format!("{}-{}", a, b),
            (Some(a), None) => format!("{}+", a),
            (None, Some(b)) => format!("up to {}", b),
            (None, None) => "any port".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

fn fmt_package_filters(fs: &[aws_sdk_inspector2::types::PackageFilter]) -> String {
    fs.iter()
        .map(|f| {
            let mut parts: Vec<String> = Vec::new();
            let mut s = |label: &str, v: Option<&aws_sdk_inspector2::types::StringFilter>| {
                if let Some(v) = v {
                    parts.push(format!(
                        "{} {}",
                        label,
                        fmt_string_filters(std::slice::from_ref(v))
                    ));
                }
            };
            s("name", f.name());
            s("version", f.version());
            s("release", f.release());
            s("architecture", f.architecture());
            s("layer hash", f.source_layer_hash());
            s("layer ARN", f.source_lambda_layer_arn());
            s("file path", f.file_path());
            if let Some(e) = f.epoch() {
                parts.push(format!("epoch {}", fmt_number_filters(std::slice::from_ref(e))));
            }
            parts.join(", ")
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

/// Every populated criterion of a filter as `(field, condition)` rows. The
/// macro lists the fields once per value shape, and nothing stops at the first
/// populated field: a rule that suppresses on severity *and* package *and*
/// account must read as all three, or it looks broader than it is.
fn flatten_criteria(c: &aws_sdk_inspector2::types::FilterCriteria) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    macro_rules! flat {
        ($fmt:ident: $($field:ident),+ $(,)?) => {
            $(
                if !c.$field().is_empty() {
                    rows.push((stringify!($field).replace('_', " "), $fmt(c.$field())));
                }
            )+
        };
    }
    flat!(fmt_string_filters:
        finding_arn, aws_account_id, finding_type, severity, finding_status, title,
        resource_type, resource_id, ecr_image_architecture, ecr_image_registry,
        ecr_image_repository_name, ecr_image_tags, ecr_image_hash, network_protocol,
        component_id, component_type, vulnerability_id, vulnerability_source,
        vendor_severity, related_vulnerabilities, fix_available, lambda_function_name,
        lambda_function_layers, lambda_function_runtime, lambda_function_execution_role_arn,
        exploit_available, code_vulnerability_detector_name, code_vulnerability_detector_tags,
        code_vulnerability_file_path, code_repository_project_name,
        code_repository_provider_type, machine_image_id, machine_image_name,
        machine_image_owner_account_id, machine_image_platform, cloud_provider,
        cloud_provider_region, cloud_provider_account_id, cloud_provider_org_id,
        cloud_vm_image_reference, cloud_vm_network_id, cloud_vm_subnet_ids,
        cloud_image_repository_name, cloud_image_registry, cloud_image_digest,
        cloud_image_tags, cloud_image_architecture, cloud_serverless_function_name,
        cloud_serverless_function_runtime, cloud_serverless_function_execution_role);
    flat!(fmt_date_filters:
        first_observed_at, last_observed_at, updated_at, ecr_image_pushed_at,
        ecr_image_last_in_use_at, lambda_function_last_modified_at, cloud_image_pushed_at,
        cloud_image_last_in_use_at, cloud_serverless_function_last_modified_at);
    flat!(fmt_number_filters:
        inspector_score, ecr_image_in_use_count, epss_score, cloud_image_in_use_count);
    flat!(fmt_map_filters: resource_tags);
    flat!(fmt_port_filters: port_range);
    flat!(fmt_package_filters: vulnerable_packages);
    rows
}

#[derive(Debug, Clone)]
pub struct InspFilter {
    pub arn: String,
    pub name: String,
    /// `SUPPRESS` hides matching findings; `NONE` is a saved view only.
    pub action: String,
    pub description: String,
    pub reason: String,
    pub owner_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub criteria: Vec<(String, String)>,
    pub tags: HashMap<String, String>,
    pub search_blob: String,
}

impl InspFilter {
    fn from_sdk(f: &aws_sdk_inspector2::types::Filter) -> Self {
        let criteria = f.criteria().map(flatten_criteria).unwrap_or_default();
        let action = f.action().as_str().to_string();
        let description = f.description().unwrap_or_default().to_string();
        let reason = f.reason().unwrap_or_default().to_string();
        let mut blob = format!("{} {} {} {}", f.name(), action, description, reason);
        for (k, v) in &criteria {
            blob.push(' ');
            blob.push_str(k);
            blob.push(' ');
            blob.push_str(v);
        }
        if action == "SUPPRESS" {
            blob.push_str(" suppression suppressed hides");
        }
        Self {
            arn: f.arn().to_string(),
            name: f.name().to_string(),
            action,
            description,
            reason,
            owner_id: f.owner_id().to_string(),
            created_at: fmt_dt(f.created_at()),
            updated_at: fmt_dt(f.updated_at()),
            criteria,
            tags: f.tags().cloned().unwrap_or_default(),
            search_blob: blob,
        }
    }

    pub fn suppresses(&self) -> bool {
        self.action == "SUPPRESS"
    }
}

impl Resource for InspFilter {
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Inspector Filter"
    }
    fn list_summary(&self) -> Option<String> {
        Some(format!("{} criteria", self.criteria.len()))
    }
    /// A suppression rule is hiding findings, so it reads as a warning; a
    /// plain saved filter hides nothing.
    fn state(&self) -> ResourceState {
        if self.suppresses() {
            ResourceState::Pending
        } else {
            ResourceState::Available
        }
    }
    fn state_label(&self) -> String {
        native_state_label(&self.action, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        self.search_blob.clone()
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            (
                "Action".to_string(),
                if self.suppresses() {
                    "SUPPRESS (matching findings are hidden)".to_string()
                } else {
                    self.action.clone()
                },
            ),
        ];
        push_some(&mut rows, "Description", Some(&self.description));
        push_some(&mut rows, "Reason", Some(&self.reason));
        rows.push(("Owner".to_string(), self.owner_id.clone()));
        rows.push(("Created".to_string(), self.created_at.clone()));
        rows.push(("Updated".to_string(), self.updated_at.clone()));
        rows.push(("ARN".to_string(), self.arn.clone()));
        if self.criteria.is_empty() {
            rows.push(("Criteria".to_string(), "none (matches every finding)".to_string()));
        } else {
            for (k, v) in &self.criteria {
                rows.push((format!("Criterion: {}", k), v.clone()));
            }
        }
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/inspector/v2/home?region={region}#/suppression-rules"
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── InspMember (organization member accounts) ────────────────────────────────

/// One row of the Accounts tab: the caller's own account (first, from
/// `BatchGetAccountStatus`), or a member account the administrator lists
/// (`ListMembers`), each with which scan types Inspector runs there.
#[derive(Debug, Clone, Default)]
pub struct InspMember {
    pub account_id: String,
    /// `account_id`, or `account_id (this account)` for the caller's.
    pub display_name: String,
    /// The caller's own account, not a member.
    pub is_self: bool,
    /// A member's `RelationshipStatus` (blank on the caller's own row).
    pub relationship_status: String,
    pub delegated_admin: String,
    pub updated_at: String,
    /// Inspector's own status in the account (`ENABLED` / `DISABLED` / …),
    /// blank until `BatchGetAccountStatus` answers for it.
    pub account_status: String,
    /// (scan type, status — and why, when it isn't enabled).
    pub scan_types: Vec<(String, String)>,
    /// The caller's row only: why no members are listed, when that's known.
    pub members_note: Option<String>,
    pub tags: HashMap<String, String>,
}

impl InspMember {
    fn from_sdk(m: &aws_sdk_inspector2::types::Member) -> Self {
        let account_id = m.account_id().unwrap_or_default().to_string();
        Self {
            display_name: account_id.clone(),
            account_id,
            relationship_status: m
                .relationship_status()
                .map(|s| s.as_str().to_string())
                .unwrap_or_default(),
            delegated_admin: m.delegated_admin_account_id().unwrap_or_default().to_string(),
            updated_at: m.updated_at().map(fmt_dt).unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The caller's own account, from its `AccountState`.
    pub(crate) fn own(a: &aws_sdk_inspector2::types::AccountState) -> Self {
        let mut row = Self {
            account_id: a.account_id().to_string(),
            display_name: format!("{} (this account)", a.account_id()),
            is_self: true,
            ..Default::default()
        };
        row.apply_status(a);
        row
    }

    pub(crate) fn apply_status(&mut self, a: &aws_sdk_inspector2::types::AccountState) {
        self.account_status = a.state().map(|s| s.status().as_str().to_string()).unwrap_or_default();
        self.scan_types = a.resource_state().map(scan_type_rows).unwrap_or_default();
    }

    /// The scan types turned on, for the list's second column.
    pub fn enabled_scan_types(&self) -> Vec<&str> {
        self.scan_types
            .iter()
            .filter(|(_, v)| v == "ENABLED")
            .map(|(k, _)| k.as_str())
            .collect()
    }
}

/// Every scan type `ResourceState` reports, in the console's order.
fn scan_type_rows(r: &aws_sdk_inspector2::types::ResourceState) -> Vec<(String, String)> {
    let one = |s: Option<&aws_sdk_inspector2::types::State>| -> Option<String> {
        let s = s?;
        let status = s.status().as_str().to_string();
        let msg = s.error_message();
        Some(if status != "ENABLED" && !msg.is_empty() { format!("{status} — {msg}") } else { status })
    };
    [
        ("EC2", one(r.ec2())),
        ("ECR", one(r.ecr())),
        ("Lambda", one(r.lambda())),
        ("Lambda code", one(r.lambda_code())),
        ("Code repositories", one(r.code_repository())),
        ("AMI", one(r.ami())),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.map(|v| (k.to_string(), v)))
    .collect()
}

fn account_status_state(status: &str) -> ResourceState {
    match status {
        "ENABLED" => ResourceState::Available,
        "ENABLING" | "DISABLING" | "SUSPENDING" => ResourceState::Pending,
        "DISABLED" | "SUSPENDED" => ResourceState::Unavailable,
        "" => ResourceState::Unknown(String::new()),
        other => ResourceState::Unknown(other.to_string()),
    }
}

impl Resource for InspMember {
    fn id(&self) -> &str {
        &self.account_id
    }
    fn name(&self) -> &str {
        &self.display_name
    }
    fn resource_type(&self) -> &str {
        "Inspector Member"
    }
    fn list_summary(&self) -> Option<String> {
        if self.scan_types.is_empty() {
            return None;
        }
        let on = self.enabled_scan_types();
        Some(if on.is_empty() { "no scan types on".to_string() } else { on.join(" · ") })
    }
    /// The caller's row reads Inspector's own status there; a member's reads
    /// its relationship — anything but `ENABLED` isn't being scanned.
    fn state(&self) -> ResourceState {
        if self.is_self {
            return account_status_state(&self.account_status);
        }
        match self.relationship_status.as_str() {
            "ENABLED" => ResourceState::Available,
            "CREATED" | "INVITED" | "EMAIL_VERIFICATION_IN_PROGRESS" => ResourceState::Pending,
            "" => ResourceState::Unknown(String::new()),
            "DISABLED" | "REMOVED" | "RESIGNED" | "DELETED" | "ACCOUNT_SUSPENDED"
            | "EMAIL_VERIFICATION_FAILED" | "REGION_DISABLED"
            | "CANNOT_CREATE_DETECTOR_IN_ORG_MASTER" => ResourceState::Unavailable,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        let word = if self.is_self { &self.account_status } else { &self.relationship_status };
        native_state_label(word, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        let mut s = format!(
            "{} {} {} {} account",
            self.account_id, self.relationship_status, self.delegated_admin, self.account_status
        );
        s.push_str(if self.is_self { " this own self" } else { " member" });
        for t in self.enabled_scan_types() {
            s.push(' ');
            s.push_str(t);
        }
        s
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![("Account".to_string(), self.account_id.clone())];
        if self.is_self {
            rows.push(("Role".to_string(), "this account (the caller)".to_string()));
        } else {
            rows.push(("Relationship".to_string(), self.relationship_status.clone()));
            push_some(&mut rows, "Delegated Admin", Some(&self.delegated_admin));
            push_some(&mut rows, "Updated", Some(&self.updated_at));
        }
        push_some(&mut rows, "Inspector", Some(&self.account_status));
        if !self.scan_types.is_empty() {
            rows.push((String::new(), String::new()));
            rows.push(("Scan types".to_string(), String::new()));
            rows.extend(self.scan_types.iter().cloned());
        } else if !self.is_self {
            rows.push(("Scan types".to_string(), "— not reported".to_string()));
        }
        if let Some(n) = &self.members_note {
            rows.push((String::new(), String::new()));
            rows.push((String::new(), n.clone()));
        }
        rows
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Threat intel on a finding (`BatchGetFindingDetails`, #408) ───────────────

/// What `BatchGetFindingDetails` adds to a finding beyond `ListFindings`:
/// CISA KEV, when exploitation was observed, the techniques and tools seen
/// with it, and the evidence behind that.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InspThreatIntel {
    /// On CISA's Known Exploited Vulnerabilities catalogue.
    pub cisa_added: Option<String>,
    pub cisa_due: Option<String>,
    pub cisa_action: String,
    pub exploit_first: Option<String>,
    pub exploit_last: Option<String>,
    pub risk_score: Option<i32>,
    pub epss: Option<f64>,
    pub ttps: Vec<String>,
    pub tools: Vec<String>,
    pub cwes: Vec<String>,
    pub references: Vec<String>,
    /// (rule, detail, severity).
    pub evidence: Vec<(String, String, String)>,
}

impl InspThreatIntel {
    pub fn from_sdk(d: &aws_sdk_inspector2::types::FindingDetail) -> Self {
        let cisa = d.cisa_data();
        let seen = d.exploit_observed();
        Self {
            cisa_added: cisa.and_then(|c| c.date_added()).map(fmt_dt),
            cisa_due: cisa.and_then(|c| c.date_due()).map(fmt_dt),
            cisa_action: cisa.and_then(|c| c.action()).unwrap_or_default().to_string(),
            exploit_first: seen.and_then(|e| e.first_seen()).map(fmt_dt),
            exploit_last: seen.and_then(|e| e.last_seen()).map(fmt_dt),
            risk_score: d.risk_score(),
            epss: d.epss_score(),
            ttps: d.ttps().to_vec(),
            tools: d.tools().iter().map(|t| t.to_string()).collect(),
            cwes: d.cwes().to_vec(),
            references: d.reference_urls().to_vec(),
            evidence: d
                .evidences()
                .iter()
                .map(|e| {
                    (
                        e.evidence_rule().unwrap_or_default().to_string(),
                        e.evidence_detail().unwrap_or_default().to_string(),
                        e.severity().unwrap_or_default().to_string(),
                    )
                })
                .collect(),
        }
    }

    pub fn in_kev(&self) -> bool {
        self.cisa_added.is_some() || !self.cisa_action.is_empty()
    }
}

/// One finding's threat intel; `None` when Inspector holds no details for it
/// (`FINDING_DETAILS_NOT_FOUND`). That is not "not on KEV": Log4Shell comes
/// back this way too, so the two must never render alike.
pub async fn fetch_insp_threat_intel(client: InspClient, arn: String) -> std::result::Result<Option<InspThreatIntel>, String> {
    let out = client
        .batch_get_finding_details()
        .finding_arns(&arn)
        .send()
        .await
        .map_err(|e| crate::error::sdk_error_message(&e))?;
    if let Some(d) = out.finding_details().iter().find(|d| d.finding_arn() == Some(arn.as_str())).or(out.finding_details().first()) {
        return Ok(Some(InspThreatIntel::from_sdk(d)));
    }
    match out.errors().first() {
        Some(e) if e.error_code().as_str() == "FINDING_DETAILS_NOT_FOUND" => Ok(None),
        Some(e) => Err(format!("{}: {}", e.error_code().as_str(), e.error_message())),
        None => Ok(None),
    }
}

// ── CIS scans and scan configurations (#408) ─────────────────────────────────

/// Newest CIS scans listed; configurations are listed in full up to this too.
pub const MAX_CIS_SCANS: usize = 50;

/// A `ListCisScans` scan: one run of a CIS benchmark over the targets.
#[derive(Debug, Clone, Default)]
pub struct InspCisScan {
    pub arn: String,
    pub name: String,
    pub config_arn: String,
    /// `IN_PROGRESS` / `COMPLETED` / `FAILED` / `CANCELLED`.
    pub status: String,
    pub scan_date: Option<String>,
    pub failed: Option<i32>,
    pub total: Option<i32>,
    pub level: String,
    pub scheduled_by: String,
    pub target_accounts: Vec<String>,
    pub tags: HashMap<String, String>,
}

impl InspCisScan {
    pub fn from_sdk(c: &aws_sdk_inspector2::types::CisScan) -> Self {
        Self {
            arn: c.scan_arn().to_string(),
            name: c.scan_name().unwrap_or_default().to_string(),
            config_arn: c.scan_configuration_arn().to_string(),
            status: c.status().map(|s| s.as_str().to_string()).unwrap_or_default(),
            scan_date: c.scan_date().map(fmt_dt),
            failed: c.failed_checks(),
            total: c.total_checks(),
            level: c.security_level().map(|l| l.as_str().to_string()).unwrap_or_default(),
            scheduled_by: c.scheduled_by().unwrap_or_default().to_string(),
            target_accounts: c.targets().map(|t| t.account_ids().to_vec()).unwrap_or_default(),
            tags: HashMap::new(),
        }
    }

    /// `3 failed of 120`.
    pub fn checks_summary(&self) -> Option<String> {
        match (self.failed, self.total) {
            (Some(f), Some(t)) => Some(format!("{f} failed of {t}")),
            (Some(f), None) => Some(format!("{f} failed")),
            (None, Some(t)) => Some(format!("{t} checks")),
            (None, None) => None,
        }
    }
}

crate::sections! {
    pub enum InspCisScanDetailSection,
    pub static INSP_CIS_SCAN_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_insp_cis_checks_load,
        Checks "Checks" => crate::app::App::trigger_insp_cis_checks_load,
    ]
}

impl Resource for InspCisScan {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&INSP_CIS_SCAN_SECTIONS)
    }
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        if self.name.is_empty() { &self.arn } else { &self.name }
    }
    fn resource_type(&self) -> &str {
        "Inspector CIS Scan"
    }
    fn list_summary(&self) -> Option<String> {
        let checks = self.checks_summary();
        match (&self.scan_date, checks) {
            (Some(d), Some(c)) => Some(format!("{d} · {c}")),
            (Some(d), None) => Some(d.clone()),
            (None, c) => c,
        }
    }
    /// A completed scan with failed checks reads as a warning: the benchmark
    /// found something.
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "COMPLETED" if self.failed.unwrap_or(0) > 0 => ResourceState::Pending,
            "COMPLETED" => ResourceState::Available,
            "IN_PROGRESS" => ResourceState::Pending,
            "FAILED" => ResourceState::Unavailable,
            "CANCELLED" => ResourceState::Stopped,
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
            "{} {} {} {} {} cis benchmark scan {}",
            self.name,
            self.status,
            self.level,
            self.scheduled_by,
            self.target_accounts.join(" "),
            if self.failed.unwrap_or(0) > 0 { "failed failing" } else { "" }
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Scan".to_string(), self.name.clone()),
            ("Status".to_string(), self.status.clone()),
            ("ARN".to_string(), self.arn.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!("https://{region}.console.aws.amazon.com/inspector/v2/home?region={region}#/cis-scans"))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One CIS check across a scan's targets (`ListCisScanResultsAggregatedByChecks`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InspCisCheck {
    pub check_id: String,
    pub title: String,
    pub level: String,
    pub platform: String,
    pub failed: i32,
    pub passed: i32,
    pub skipped: i32,
}

/// Checks listed per scan, failed first.
pub const MAX_CIS_CHECKS: usize = 300;

pub async fn fetch_insp_cis_checks(client: InspClient, scan_arn: String) -> std::result::Result<(Vec<InspCisCheck>, bool), String> {
    use aws_sdk_inspector2::types::{CisScanResultsAggregatedByChecksSortBy, CisSortOrder};
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .list_cis_scan_results_aggregated_by_checks()
            .scan_arn(&scan_arn)
            .sort_by(CisScanResultsAggregatedByChecksSortBy::FailedCounts)
            .sort_order(CisSortOrder::Desc)
            .max_results(100)
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(resp.check_aggregations().iter().map(|c| {
            let n = c.status_counts();
            InspCisCheck {
                check_id: c.check_id().unwrap_or_default().to_string(),
                title: c.title().unwrap_or_default().to_string(),
                level: c.level().map(|l| l.as_str().to_string()).unwrap_or_default(),
                platform: c.platform().unwrap_or_default().to_string(),
                failed: n.and_then(|n| n.failed()).unwrap_or(0),
                passed: n.and_then(|n| n.passed()).unwrap_or(0),
                skipped: n.and_then(|n| n.skipped()).unwrap_or(0),
            }
        }));
        token = next_page_token(resp.next_token(), &token);
        if token.is_none() || out.len() >= MAX_CIS_CHECKS {
            break;
        }
    }
    let more = token.is_some();
    out.truncate(MAX_CIS_CHECKS);
    // The server sorts, but say it here too: failed first, then by id.
    out.sort_by(|a, b| b.failed.cmp(&a.failed).then_with(|| a.check_id.cmp(&b.check_id)));
    Ok((out, more))
}

/// A CIS scan configuration: what to scan, at which level, on what schedule.
#[derive(Debug, Clone, Default)]
pub struct InspCisConfig {
    pub arn: String,
    pub name: String,
    pub owner_id: String,
    pub level: String,
    pub schedule: String,
    pub target_accounts: Vec<String>,
    pub tags: HashMap<String, String>,
}

/// `daily 02:00 UTC`, `weekly MON, THU 02:00 UTC`, `monthly on the first MON`,
/// `one-time`.
fn schedule_text(s: &aws_sdk_inspector2::types::Schedule) -> String {
    let at = |t: Option<&aws_sdk_inspector2::types::Time>| {
        t.map(|t| format!(" {} {}", t.time_of_day(), t.timezone())).unwrap_or_default()
    };
    if let Ok(d) = s.as_daily() {
        format!("daily{}", at(d.start_time()))
    } else if let Ok(w) = s.as_weekly() {
        let days: Vec<&str> = w.days().iter().map(|d| d.as_str()).collect();
        format!("weekly {}{}", days.join(", "), at(w.start_time()))
    } else if let Ok(m) = s.as_monthly() {
        format!("monthly, first {}{}", m.day().as_str(), at(m.start_time()))
    } else if s.is_one_time() {
        "one-time".to_string()
    } else {
        "—".to_string()
    }
}

impl InspCisConfig {
    pub fn from_sdk(c: &aws_sdk_inspector2::types::CisScanConfiguration) -> Self {
        Self {
            arn: c.scan_configuration_arn().to_string(),
            name: c.scan_name().unwrap_or_default().to_string(),
            owner_id: c.owner_id().unwrap_or_default().to_string(),
            level: c.security_level().map(|l| l.as_str().to_string()).unwrap_or_default(),
            schedule: c.schedule().map(schedule_text).unwrap_or_else(|| "—".to_string()),
            target_accounts: c.targets().map(|t| t.account_ids().to_vec()).unwrap_or_default(),
            tags: c.tags().cloned().unwrap_or_default(),
        }
    }
}

impl Resource for InspCisConfig {
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        if self.name.is_empty() { &self.arn } else { &self.name }
    }
    fn resource_type(&self) -> &str {
        "Inspector CIS Configuration"
    }
    fn list_summary(&self) -> Option<String> {
        Some(self.schedule.clone())
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} cis benchmark configuration",
            self.name,
            self.level,
            self.schedule,
            self.target_accounts.join(" ")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        let mut rows = vec![
            ("Name".to_string(), self.name.clone()),
            ("Level".to_string(), if self.level.is_empty() { "—".to_string() } else { self.level.clone() }),
            ("Schedule".to_string(), self.schedule.clone()),
        ];
        push_some(&mut rows, "Owner", Some(&self.owner_id));
        rows.push(("ARN".to_string(), self.arn.clone()));
        rows.push((String::new(), String::new()));
        rows.push((format!("Target accounts ({})", self.target_accounts.len()), String::new()));
        if self.target_accounts.is_empty() {
            rows.push((String::new(), "—".to_string()));
        }
        // The whole list: a scan's Overview preview points here for the rest.
        rows.extend(self.target_accounts.iter().map(|a| ("Account".to_string(), a.clone())));
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!("https://{region}.console.aws.amazon.com/inspector/v2/home?region={region}#/cis-scans"))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── Clusters running an ECR image (`GetClustersForImage`, #408) ──────────────

/// An ECS or EKS cluster running (or recently running) one image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InspImageCluster {
    pub cluster_arn: String,
    /// `ECS` / `EKS`.
    pub kind: String,
    /// ECS: the service or task group; EKS: the namespace.
    pub group: String,
    /// ECS: the task definition; EKS: the workload names.
    pub detail: String,
    pub running: Option<i64>,
    pub stopped: Option<i64>,
    pub last_in_use: String,
}

pub const MAX_IMAGE_CLUSTERS: usize = 50;

/// `GetClustersForImage` for one image (`resource_id` is its Inspector
/// resource id: `arn:…:ecr:<region>:<account>:repository/<repo>/<digest>`).
pub async fn fetch_insp_image_clusters(client: InspClient, resource_id: String) -> std::result::Result<Vec<InspImageCluster>, String> {
    use aws_sdk_inspector2::types::{ClusterForImageFilterCriteria, ClusterMetadata};
    let filter = ClusterForImageFilterCriteria::builder()
        .resource_id(&resource_id)
        .build()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let resp = client
            .get_clusters_for_image()
            .filter(filter.clone())
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        for c in resp.cluster() {
            for d in c.cluster_details() {
                let (kind, group, detail) = match d.cluster_metadata() {
                    Some(ClusterMetadata::AwsEcsMetadataDetails(e)) => {
                        ("ECS", e.details_group().to_string(), e.task_definition_arn().to_string())
                    }
                    Some(ClusterMetadata::AwsEksMetadataDetails(k)) => (
                        "EKS",
                        k.namespace().unwrap_or_default().to_string(),
                        k.workload_info_list().iter().map(|w| w.name().to_string()).collect::<Vec<_>>().join(", "),
                    ),
                    _ => ("", String::new(), String::new()),
                };
                out.push(InspImageCluster {
                    cluster_arn: c.cluster_arn().to_string(),
                    kind: kind.to_string(),
                    group,
                    detail,
                    running: d.running_unit_count(),
                    stopped: d.stopped_unit_count(),
                    last_in_use: fmt_dt(d.last_in_use()),
                });
            }
        }
        token = next_page_token(resp.next_token(), &token);
        if token.is_none() || out.len() >= MAX_IMAGE_CLUSTERS {
            break;
        }
    }
    out.truncate(MAX_IMAGE_CLUSTERS);
    Ok(out)
}

// ── InspResourceGroup (console-style "by resource" grouping) ─────────────────

/// One row per scanned resource (EC2 instance, container image, Lambda, …),
/// aggregating all of that resource's findings — mirrors the AWS console's
/// "by instance / by container image / by Lambda function" views. Carries the
/// full finding list so the detail pane and `X` export show every vulnerability.
#[derive(Debug, Clone)]
pub struct InspResourceGroup {
    pub resource_id: String,
    pub display_type: String,  // friendly, e.g. "EC2 Instance"
    pub display_id: String,    // friendly, e.g. "my-repo:latest" (else = resource_id)
    pub findings: Vec<InspFinding>,
    /// One group-header line per finding (parallel to `findings`), made
    /// unique within the group — the Enter-jump maps a header back to its
    /// finding, so two findings sharing a title must not share a header.
    headers: Vec<String>,
    pub critical: usize,
    pub high: usize,
    pub medium: usize,
    pub low: usize,
    pub other: usize,
    pub highest_severity: String,
    /// The severity scope the findings were loaded under — the tally only
    /// counts what that scope fetched.
    scope: InspSeverityScope,
    /// The finding load hit `MAX_FINDINGS`, so this tally may be short.
    truncated: bool,
    tags: HashMap<String, String>,
    search_blob: String,
}

impl InspResourceGroup {
    /// Build the per-resource groups from a flat finding list, severity-sorted
    /// within each group and ordered worst-resource-first.
    fn group(findings: &[InspFinding], scope: InspSeverityScope, truncated: bool) -> Vec<InspResourceGroup> {
        let mut map: HashMap<(String, String), Vec<InspFinding>> = HashMap::new();
        for f in findings {
            if f.resource_id.is_empty() {
                continue;
            }
            map.entry((f.resource_type.clone(), f.resource_id.clone()))
                .or_default()
                .push(f.clone());
        }

        let mut groups: Vec<InspResourceGroup> = map
            .into_iter()
            .map(|((resource_type, resource_id), mut fs)| {
                fs.sort_by(finding_order);
                let (mut critical, mut high, mut medium, mut low, mut other) = (0, 0, 0, 0, 0);
                for f in &fs {
                    match f.severity_label.as_str() {
                        "CRITICAL" => critical += 1,
                        "HIGH" => high += 1,
                        "MEDIUM" => medium += 1,
                        "LOW" => low += 1,
                        _ => other += 1,
                    }
                }
                let highest_severity = fs
                    .first()
                    .map(|f| f.severity_label.clone())
                    .unwrap_or_default();
                let display_id = fs
                    .first()
                    .map(|f| f.resource_display())
                    .unwrap_or_else(|| resource_id.clone());
                let tags = fs.first().map(|f| f.tags.clone()).unwrap_or_default();
                let display_type = display_resource_type(&resource_type);
                let mut blob = vec![
                    resource_id.clone(),
                    display_id.clone(),
                    display_type.clone(),
                    resource_type.clone(),
                ];
                // Every finding's own blob, so a group is findable by any CVE,
                // package, title, file path… that any of its findings carries.
                blob.extend(fs.iter().map(|f| f.search_blob.clone()));
                InspResourceGroup {
                    display_type,
                    display_id,
                    resource_id,
                    headers: unique_headers(&fs),
                    findings: fs,
                    critical,
                    high,
                    medium,
                    low,
                    other,
                    highest_severity,
                    scope,
                    truncated,
                    tags,
                    search_blob: blob.join(" "),
                }
            })
            .collect();

        groups.sort_by(|a, b| {
            severity_rank(&b.highest_severity)
                .cmp(&severity_rank(&a.highest_severity))
                .then(b.findings.len().cmp(&a.findings.len()))
                .then(a.resource_id.cmp(&b.resource_id))
        });
        groups
    }

    pub fn total(&self) -> usize {
        self.findings.len()
    }

    /// Find the finding ARN whose detail header equals `header` (for the Enter
    /// jump from a by-resource group row to the individual finding).
    pub fn arn_for_header(&self, header: &str) -> Option<String> {
        self.headers
            .iter()
            .position(|h| h == header)
            .map(|i| self.findings[i].arn.clone())
    }

    /// Compact severity tally for the list row, e.g. "3C 5H 2M".
    pub fn severity_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.critical > 0 {
            parts.push(format!("{}C", self.critical));
        }
        if self.high > 0 {
            parts.push(format!("{}H", self.high));
        }
        if self.medium > 0 {
            parts.push(format!("{}M", self.medium));
        }
        if self.low > 0 {
            parts.push(format!("{}L", self.low));
        }
        if self.other > 0 {
            parts.push(format!("{}·", self.other));
        }
        parts.join(" ")
    }
}

/// The magenta group-header line per finding — `SEVERITY  title` — with a
/// ` #N` suffix on repeats so each maps back to exactly one finding.
fn unique_headers(findings: &[InspFinding]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    findings
        .iter()
        .map(|f| {
            let base = if f.title.is_empty() {
                format!("{}  {}", f.severity_label, f.cve)
            } else {
                format!("{}  {}", f.severity_label, f.title)
            };
            let n = seen.entry(base.clone()).or_insert(0);
            *n += 1;
            if *n == 1 {
                base
            } else {
                format!("{} #{}", base, n)
            }
        })
        .collect()
}

/// Map a raw Inspector resource type to a friendly label.
fn display_resource_type(raw: &str) -> String {
    match raw {
        "AWS_EC2_INSTANCE" => "EC2 Instance".to_string(),
        "AWS_ECR_CONTAINER_IMAGE" => "Container Image".to_string(),
        "AWS_ECR_REPOSITORY" => "ECR Repository".to_string(),
        "AWS_LAMBDA_FUNCTION" => "Lambda Function".to_string(),
        other => other.trim_start_matches("AWS_").replace('_', " "),
    }
}

impl Resource for InspResourceGroup {
    fn id(&self) -> &str {
        &self.resource_id
    }
    fn name(&self) -> &str {
        // Friendly label (`repo:tag` for container images); == resource_id otherwise.
        &self.display_id
    }
    fn resource_type(&self) -> &str {
        "Inspector Resource"
    }
    fn state(&self) -> ResourceState {
        severity_to_state(&self.highest_severity)
    }

    fn state_label(&self) -> String {
        native_state_label(&self.highest_severity, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        self.search_blob.clone()
    }
    fn details(&self) -> Vec<(String, String)> {
        // The generic detail header already shows Resource/Type/State; lead with
        // the finding tally, then a full per-finding report.
        let mut rows: Vec<(String, String)> = vec![(
            "Findings".to_string(),
            format!("{} total · {}", self.total(), self.severity_summary()),
        )];
        if self.scope != InspSeverityScope::All {
            rows.push((
                String::new(),
                format!("· {} scope — lower severities aren't loaded; `t` widens", self.scope.label()),
            ));
        }
        if self.truncated {
            rows.push((
                String::new(),
                format!("⚠ Finding load capped at {} — this tally may be incomplete", MAX_FINDINGS),
            ));
        }
        if let Some(first) = self.findings.first() {
            if !first.aws_account_id.is_empty() {
                rows.push(("Account".to_string(), first.aws_account_id.clone()));
            }
            if !first.resource_region.is_empty() {
                rows.push(("Region".to_string(), first.resource_region.clone()));
            }
            rows.extend(first.resource_rows.iter().cloned());
        }
        rows.push((String::new(), String::new()));

        // Every finding for this resource, with full vulnerability detail — so
        // the pane reads as a per-resource report and `X` export captures it all.
        for (i, f) in self.findings.iter().enumerate() {
            if i > 0 {
                rows.push((String::new(), String::new()));
            }
            // Group header (magenta bold): severity + title.
            rows.push((self.headers[i].clone(), String::new()));
            if !f.cve.is_empty() {
                rows.push(("CVE".to_string(), f.cve.clone()));
            }
            rows.push((
                "Score".to_string(),
                match f.inspector_score {
                    Some(s) => format!("{:.1}", s),
                    None => "— not scored by Inspector (no CVSS yet)".to_string(),
                },
            ));
            if !f.vendor_severity.is_empty() {
                rows.push(("Vendor Severity".to_string(), f.vendor_severity.clone()));
            }
            if let Some(e) = f.epss_display() {
                rows.push(("EPSS".to_string(), e));
            }
            rows.push(("Fix Available".to_string(), f.fix_available.clone()));
            rows.push(("Exploit".to_string(), f.exploit_available.clone()));
            if let Some(x) = &f.last_known_exploit {
                rows.push(("Last Known Exploit".to_string(), x.clone()));
            }
            for p in &f.packages {
                rows.push(("Package".to_string(), p.clone()));
            }
            if let Some(last) = &f.last_observed {
                rows.push(("Last Observed".to_string(), last.clone()));
            }
            if !f.remediation_text.is_empty() {
                rows.push(("Remediation".to_string(), f.remediation_text.clone()));
            }
        }
        rows.push((String::new(), String::new()));
        rows
    }
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{}.console.aws.amazon.com/inspector/v2/home?region={}#/findings",
            region, region
        ))
    }
    fn raw_content(&self) -> Option<String> {
        // Concatenate each finding's raw JSON into a JSON array.
        let items: Vec<String> = self.findings.iter().map(|f| f.raw_json.clone()).collect();
        Some(format!("[\n{}\n]", items.join(",\n")))
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

// ── raw JSON (the SDK finding isn't Serialize) ───────────────────────────────

/// The whole finding as API-shaped JSON (camelCase, as `aws inspector2
/// list-findings` prints it) — every field, so `e` hides nothing.
fn raw_json(f: &Finding) -> String {
    use serde_json::{json, Value};
    fn dt(d: Option<&aws_smithy_types::DateTime>) -> Value {
        d.and_then(|d| d.fmt(aws_smithy_types::date_time::Format::DateTime).ok())
            .map(Value::String)
            .unwrap_or(Value::Null)
    }
    fn s(v: Option<&str>) -> Value {
        v.map(|v| Value::String(v.to_string())).unwrap_or(Value::Null)
    }

    let resources: Vec<Value> = f
        .resources()
        .iter()
        .map(|r| {
            let details = r.details().map(|d| {
                json!({
                    "awsEcrContainerImage": d.aws_ecr_container_image().map(|i| json!({
                        "repositoryName": i.repository_name(),
                        "imageTags": i.image_tags(),
                        "pushedAt": dt(i.pushed_at()),
                        "author": s(i.author()),
                        "architecture": s(i.architecture()),
                        "imageHash": i.image_hash(),
                        "registry": i.registry(),
                        "platform": s(i.platform()),
                        "lastInUseAt": dt(i.last_in_use_at()),
                        "inUseCount": i.in_use_count(),
                    })),
                    "awsEc2Instance": d.aws_ec2_instance().map(|e| json!({
                        "type": s(e.r#type()),
                        "imageId": s(e.image_id()),
                        "ipV4Addresses": e.ipv4_addresses(),
                        "ipV6Addresses": e.ipv6_addresses(),
                        "keyName": s(e.key_name()),
                        "iamInstanceProfileArn": s(e.iam_instance_profile_arn()),
                        "vpcId": s(e.vpc_id()),
                        "subnetId": s(e.subnet_id()),
                        "launchedAt": dt(e.launched_at()),
                        "platform": s(e.platform()),
                    })),
                    "awsLambdaFunction": d.aws_lambda_function().map(|l| json!({
                        "functionName": l.function_name(),
                        "runtime": l.runtime().as_str(),
                        "codeSha256": l.code_sha256(),
                        "version": l.version(),
                        "executionRoleArn": l.execution_role_arn(),
                        "layers": l.layers(),
                        "vpcConfig": l.vpc_config().map(|v| json!({
                            "vpcId": s(v.vpc_id()),
                            "subnetIds": v.subnet_ids(),
                            "securityGroupIds": v.security_group_ids(),
                        })),
                        "packageType": l.package_type().map(|p| p.as_str()),
                        "architectures": l.architectures().iter().map(|a| a.as_str()).collect::<Vec<_>>(),
                        "lastModifiedAt": dt(l.last_modified_at()),
                    })),
                })
            });
            json!({
                "type": r.r#type().as_str(),
                "id": r.id(),
                "partition": s(r.partition()),
                "region": s(r.region()),
                "tags": r.tags(),
                "details": details,
            })
        })
        .collect();

    let package = f.package_vulnerability_details().map(|pv| {
        json!({
            "vulnerabilityId": pv.vulnerability_id(),
            "source": pv.source(),
            "sourceUrl": s(pv.source_url()),
            "vendorSeverity": s(pv.vendor_severity()),
            "vendorCreatedAt": dt(pv.vendor_created_at()),
            "vendorUpdatedAt": dt(pv.vendor_updated_at()),
            "relatedVulnerabilities": pv.related_vulnerabilities(),
            "referenceUrls": pv.reference_urls(),
            "cvss": pv.cvss().iter().map(|c| json!({
                "baseScore": c.base_score(),
                "scoringVector": c.scoring_vector(),
                "version": c.version(),
                "source": c.source(),
            })).collect::<Vec<_>>(),
            "vulnerablePackages": pv.vulnerable_packages().iter().map(|p| json!({
                "name": p.name(),
                "version": p.version(),
                "epoch": p.epoch(),
                "release": s(p.release()),
                "arch": s(p.arch()),
                "packageManager": p.package_manager().map(|m| m.as_str()),
                "filePath": s(p.file_path()),
                "fixedInVersion": s(p.fixed_in_version()),
                "remediation": s(p.remediation()),
                "sourceLayerHash": s(p.source_layer_hash()),
                "sourceLambdaLayerArn": s(p.source_lambda_layer_arn()),
            })).collect::<Vec<_>>(),
        })
    });

    let network = f.network_reachability_details().map(|nr| {
        json!({
            "protocol": nr.protocol().as_str(),
            "openPortRange": nr.open_port_range().map(|p| json!({ "begin": p.begin(), "end": p.end() })),
            "networkPath": nr.network_path().map(|p| p.steps().iter().map(|st| json!({
                "componentId": st.component_id(),
                "componentType": st.component_type(),
                "componentArn": s(st.component_arn()),
            })).collect::<Vec<_>>()),
        })
    });

    let code = f.code_vulnerability_details().map(|cv| {
        json!({
            "detectorId": cv.detector_id(),
            "detectorName": cv.detector_name(),
            "detectorTags": cv.detector_tags(),
            "ruleId": s(cv.rule_id()),
            "cwes": cv.cwes(),
            "referenceUrls": cv.reference_urls(),
            "sourceLambdaLayerArn": s(cv.source_lambda_layer_arn()),
            "filePath": cv.file_path().map(|fp| json!({
                "fileName": fp.file_name(),
                "filePath": fp.file_path(),
                "startLine": fp.start_line(),
                "endLine": fp.end_line(),
            })),
        })
    });

    let adjusted = f.inspector_score_details().and_then(|d| d.adjusted_cvss()).map(|a| {
        json!({
            "scoreSource": a.score_source(),
            "cvssSource": s(a.cvss_source()),
            "version": a.version(),
            "score": a.score(),
            "scoringVector": a.scoring_vector(),
            "adjustments": a.adjustments().iter().map(|x| json!({
                "metric": x.metric(),
                "reason": x.reason(),
            })).collect::<Vec<_>>(),
        })
    });

    let v = json!({
        "findingArn": f.finding_arn(),
        "awsAccountId": f.aws_account_id(),
        "type": f.r#type().as_str(),
        "title": s(f.title()),
        "description": f.description(),
        "severity": f.severity().as_str(),
        "status": f.status().as_str(),
        "inspectorScore": f.inspector_score(),
        "inspectorScoreDetails": adjusted.map(|a| json!({ "adjustedCvss": a })),
        "epss": f.epss().map(|e| json!({ "score": e.score() })),
        "fixAvailable": f.fix_available().map(|x| x.as_str()),
        "exploitAvailable": f.exploit_available().map(|x| x.as_str()),
        "exploitabilityDetails": f.exploitability_details().map(|e| json!({
            "lastKnownExploitAt": dt(e.last_known_exploit_at()),
        })),
        "firstObservedAt": dt(Some(f.first_observed_at())),
        "lastObservedAt": dt(Some(f.last_observed_at())),
        "updatedAt": dt(f.updated_at()),
        "remediation": f.remediation().and_then(|r| r.recommendation()).map(|r| json!({
            "text": s(r.text()),
            "url": s(r.url()),
        })),
        "resources": resources,
        "packageVulnerabilityDetails": package,
        "networkReachabilityDetails": network,
        "codeVulnerabilityDetails": code,
    });
    serde_json::to_string_pretty(&strip_nulls(v)).unwrap_or_else(|_| "{}".to_string())
}

/// Drop null / absent fields so the JSON reads like the API's own output.
fn strip_nulls(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, strip_nulls(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(strip_nulls).collect()),
        other => other,
    }
}

// ── Timestamp helper ─────────────────────────────────────────────────────────

fn fmt_epoch_secs(secs: i64) -> String {
    let days = secs / 86400;
    let time_rem = secs % 86400;
    let h = time_rem / 3600;
    let m = (time_rem % 3600) / 60;
    let (y, mo, d) = epoch_days_to_ymd(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, mo, d, h, m)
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
    for &d in &dm {
        if days < d as i64 {
            break;
        }
        days -= d as i64;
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

    fn finding(resource_type: &str, resource_id: &str, repo: &str, tags: &[&str]) -> InspFinding {
        let mut f = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", None, None));
        f.resource_type = resource_type.to_string();
        f.resource_id = resource_id.to_string();
        f.repository = repo.to_string();
        f.image_tags = tags.iter().map(|t| t.to_string()).collect();
        f
    }

    /// A CRITICAL package finding on an EC2 instance with two packages, the
    /// second of which is the one a search has to reach.
    fn sdk_finding(cve: &str, score: Option<f64>, vendor: Option<&str>) -> Finding {
        use aws_sdk_inspector2::types::{
            FindingStatus, FindingType, PackageVulnerabilityDetails, Resource as SdkResource,
            ResourceType, Severity, VulnerablePackage,
        };
        let pkg = |name: &str| {
            VulnerablePackage::builder()
                .name(name)
                .version("1.0.0")
                .fixed_in_version("1.0.1")
                .file_path(format!("/usr/lib/{name}"))
                .build()
                .unwrap()
        };
        let mut pv = PackageVulnerabilityDetails::builder()
            .vulnerability_id(cve)
            .source("UBUNTU_CVE")
            .vulnerable_packages(pkg("openssl"))
            .vulnerable_packages(pkg("libxml2"))
            .related_vulnerabilities("GHSA-xxxx-yyyy");
        if let Some(v) = vendor {
            pv = pv.vendor_severity(v);
        }
        let mut b = Finding::builder()
            .finding_arn(format!("arn:aws:inspector2:us-east-1:123456789012:finding/{cve}"))
            .aws_account_id("123456789012")
            .r#type(FindingType::PackageVulnerability)
            .title(format!("{cve} - openssl, libxml2"))
            .description("a description")
            .severity(Severity::Critical)
            .status(FindingStatus::Active)
            .first_observed_at(aws_smithy_types::DateTime::from_secs(1_704_067_200))
            .last_observed_at(aws_smithy_types::DateTime::from_secs(1_704_067_200))
            .resources(
                SdkResource::builder()
                    .r#type(ResourceType::AwsEc2Instance)
                    .id("i-0abc123")
                    .tags("team", "payments")
                    .build()
                    .unwrap(),
            )
            .package_vulnerability_details(pv.build().unwrap());
        if let Some(s) = score {
            b = b.inspector_score(s);
        }
        b.build().unwrap()
    }

    #[test]
    fn unscored_finding_never_reads_as_zero() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2026-11147", None, Some("CRITICAL")));
        assert_eq!(f.inspector_score, None);
        assert_eq!(f.severity_display(), "CRITICAL (no score)");
        assert_eq!(f.vendor_severity, "CRITICAL");
        assert!(!f.severity_display().contains("0.0"));
        let grp = &InspResourceGroup::group(&[f], InspSeverityScope::All, false)[0];
        let score = grp.details().into_iter().find(|(k, _)| k == "Score").unwrap();
        assert!(score.1.contains("not scored"), "{score:?}");
    }

    #[test]
    fn scored_finding_shows_its_score() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", Some(9.8), None));
        assert_eq!(f.severity_display(), "CRITICAL (9.8)");
    }

    #[test]
    fn search_reaches_every_package_tag_and_related_id() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", None, None));
        let text = f.search_text();
        for needle in ["libxml2", "/usr/lib/libxml2", "GHSA-xxxx-yyyy", "team=payments", "123456789012", "unscored"] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
        let grp = &InspResourceGroup::group(&[f], InspSeverityScope::All, false)[0];
        assert!(grp.search_text().contains("libxml2"));
        assert_eq!(grp.tags().get("team").map(String::as_str), Some("payments"));
    }

    #[test]
    fn every_package_is_listed_not_just_the_first() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", None, None));
        assert_eq!(f.packages.len(), 2);
        assert!(f.vuln_rows.iter().any(|(k, v)| k.trim() == "File" && v == "/usr/lib/libxml2"));
    }

    #[test]
    fn duplicate_titles_jump_to_distinct_findings() {
        let mut a = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", Some(9.8), None));
        let mut b = a.clone();
        a.arn = "arn-a".to_string();
        b.arn = "arn-b".to_string();
        let grp = &InspResourceGroup::group(&[a, b], InspSeverityScope::All, false)[0];
        let headers: Vec<String> = grp
            .details()
            .into_iter()
            .filter(|(k, v)| v.is_empty() && !k.is_empty() && !k.starts_with(' '))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(headers.len(), 2);
        let arns: Vec<_> = headers.iter().map(|h| grp.arn_for_header(h).unwrap()).collect();
        assert_ne!(arns[0], arns[1]);
    }

    #[test]
    fn partial_tally_says_so() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2024-0001", None, None));
        let grp = &InspResourceGroup::group(&[f], InspSeverityScope::High, true)[0];
        let notes: Vec<String> = grp.details().into_iter().map(|(_, v)| v).collect();
        assert!(notes.iter().any(|v| v.contains("High+ scope")));
        assert!(notes.iter().any(|v| v.contains("capped")));
    }

    #[test]
    fn raw_json_keeps_vendor_severity_and_omits_missing_score() {
        let f = InspFinding::from_sdk(&sdk_finding("CVE-2026-11147", None, Some("CRITICAL")));
        let v: serde_json::Value = serde_json::from_str(&f.raw_json).unwrap();
        assert_eq!(v["packageVulnerabilityDetails"]["vendorSeverity"], "CRITICAL");
        assert!(v.get("inspectorScore").is_none());
        assert_eq!(v["packageVulnerabilityDetails"]["vulnerablePackages"].as_array().unwrap().len(), 2);
    }

    const IMG_ID: &str =
        "arn:aws:ecr:us-east-1:123456789012:repository/my-app/sha256:abcdef0123456789ff";

    #[test]
    fn container_image_reads_as_repo_tag() {
        let f = finding("AWS_ECR_CONTAINER_IMAGE", IMG_ID, "my-app", &["latest"]);
        assert_eq!(f.resource_display(), "my-app:latest");
    }

    #[test]
    fn container_image_multi_tag_shows_overflow() {
        let f = finding("AWS_ECR_CONTAINER_IMAGE", IMG_ID, "my-app", &["latest", "v2", "prod"]);
        assert_eq!(f.resource_display(), "my-app:latest +2");
    }

    #[test]
    fn untagged_image_falls_back_to_short_digest() {
        let f = finding("AWS_ECR_CONTAINER_IMAGE", IMG_ID, "my-app", &[]);
        assert_eq!(f.resource_display(), "my-app@sha256:abcdef012345…");
    }

    #[test]
    fn non_image_keeps_resource_id() {
        let f = finding("AWS_EC2_INSTANCE", "i-0abc123", "", &[]);
        assert_eq!(f.resource_display(), "i-0abc123");
    }

    #[test]
    fn image_without_repository_keeps_resource_id() {
        // Defensive: no repo detail → don't fabricate a label.
        let f = finding("AWS_ECR_CONTAINER_IMAGE", IMG_ID, "", &["latest"]);
        assert_eq!(f.resource_display(), IMG_ID);
    }

    #[test]
    fn short_digest_without_sha_is_unchanged() {
        assert_eq!(short_digest("no-digest-here"), "no-digest-here");
    }

    #[test]
    fn suppression_filter_flattens_every_populated_criterion() {
        use aws_sdk_inspector2::types::{
            DateFilter, Filter, FilterAction, FilterCriteria, NumberFilter, PackageFilter,
        };
        let crit = FilterCriteria::builder()
            .severity(eq("LOW"))
            .severity(eq("INFORMATIONAL"))
            .aws_account_id(eq("111122223333"))
            .resource_id(
                StringFilter::builder()
                    .comparison(StringComparison::Prefix)
                    .value("i-0abc")
                    .build()
                    .unwrap(),
            )
            .inspector_score(
                NumberFilter::builder()
                    .lower_inclusive(1.0)
                    .upper_inclusive(4.0)
                    .build(),
            )
            .first_observed_at(
                DateFilter::builder()
                    .start_inclusive(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                    .build(),
            )
            .vulnerable_packages(PackageFilter::builder().name(eq("openssl")).build())
            .build();
        let f = InspFilter::from_sdk(
            &Filter::builder()
                .arn("arn:aws:inspector2:us-east-1:111122223333:owner/111122223333/filter/abc")
                .owner_id("111122223333")
                .name("ignore-low")
                .action(FilterAction::Suppress)
                .reason("accepted risk")
                .criteria(crit)
                .created_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                .updated_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                .build()
                .unwrap(),
        );
        let get = |k: &str| f.criteria.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("severity"), Some("= LOW or = INFORMATIONAL"));
        assert_eq!(get("aws account id"), Some("= 111122223333"));
        assert_eq!(get("resource id"), Some("starts with i-0abc"));
        assert_eq!(get("inspector score"), Some("1 to 4"));
        assert!(get("first observed at").unwrap().starts_with("from "));
        assert_eq!(get("vulnerable packages"), Some("name = openssl"));
        assert_eq!(f.criteria.len(), 6);
        assert!(f.suppresses());
        assert_eq!(f.state(), ResourceState::Pending);
        assert!(f.search_text().contains("suppression"));
        assert!(f.search_text().contains("accepted risk"));
        assert!(f.details().iter().any(|(k, _)| k == "Criterion: severity"));
    }

    #[test]
    fn filter_without_criteria_says_it_matches_everything() {
        use aws_sdk_inspector2::types::{Filter, FilterAction};
        let f = InspFilter::from_sdk(
            &Filter::builder()
                .arn("a")
                .owner_id("1")
                .name("view")
                .action(FilterAction::None)
                .created_at(aws_smithy_types::DateTime::from_secs(0))
                .updated_at(aws_smithy_types::DateTime::from_secs(0))
                .build()
                .unwrap(),
        );
        assert!(!f.suppresses());
        assert_eq!(f.state(), ResourceState::Available);
        let c = f.details().into_iter().find(|(k, _)| k == "Criteria").unwrap();
        assert!(c.1.contains("every finding"));
    }

    #[test]
    fn member_status_maps_to_state_and_only_enabled_is_green() {
        use aws_sdk_inspector2::types::{Member, RelationshipStatus};
        let m = |s| {
            InspMember::from_sdk(
                &Member::builder()
                    .account_id("222233334444")
                    .relationship_status(s)
                    .delegated_admin_account_id("111122223333")
                    .build(),
            )
        };
        assert_eq!(m(RelationshipStatus::Enabled).state(), ResourceState::Available);
        assert_eq!(m(RelationshipStatus::Invited).state(), ResourceState::Pending);
        assert_eq!(m(RelationshipStatus::Removed).state(), ResourceState::Unavailable);
        assert!(m(RelationshipStatus::Enabled).search_text().contains("111122223333"));
        assert_eq!(m(RelationshipStatus::Removed).state_label(), "removed");
    }

    #[test]
    fn not_admin_errors_are_recognised_by_their_wording() {
        assert!(is_not_admin_error("Account is not the delegated administrator"));
        assert!(!is_not_admin_error("Rate exceeded"));
    }
}
