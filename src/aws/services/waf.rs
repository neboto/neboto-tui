use crate::aws::client::AwsClients;
use crate::aws::resource::{Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_cloudwatch::primitives::DateTime as CwDateTime;
use aws_sdk_wafv2::Client as WafClient;
use aws_sdk_wafv2::types::Scope;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum WafScope {
    CloudFront,
    Regional,
}

impl WafScope {
    pub fn sdk_scope(&self) -> Scope {
        match self {
            WafScope::CloudFront => Scope::Cloudfront,
            WafScope::Regional => Scope::Regional,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            WafScope::CloudFront => "CLOUDFRONT",
            WafScope::Regional => "REGIONAL",
        }
    }
}

pub struct WafService {
    client: WafClient,
    scope: WafScope,
}

impl WafService {
    pub fn new(aws_clients: &AwsClients, scope: WafScope) -> Self {
        let client = match scope {
            WafScope::CloudFront => aws_clients.wafv2_cloudfront_client(),
            WafScope::Regional => aws_clients.wafv2_client(),
        };
        Self { client, scope }
    }
}

#[async_trait]
impl AwsService for WafService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Waf
    }

    fn name(&self) -> &str {
        "WAF"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Waf).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;
        let scope = self.scope.sdk_scope();
        let scope_label = self.scope.label().to_string();

        // Web ACLs
        let mut acls = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let mut req = self.client.list_web_acls().scope(scope.clone());
            if let Some(m) = &marker {
                req = req.next_marker(m);
            }
            match req.send().await {
                Ok(resp) => {
                    for s in resp.web_acls() {
                        acls.push(Box::new(WafWebAcl {
                            id: s.id().unwrap_or_default().to_string(),
                            name: s.name().unwrap_or_default().to_string(),
                            arn: s.arn().unwrap_or_default().to_string(),
                            description: s.description().unwrap_or_default().to_string(),
                            scope: scope_label.clone(),
                        }) as Box<dyn Resource>);
                    }
                    marker = crate::aws::pagination::next_page_token(resp.next_marker(), &marker);
                    if marker.is_none() { break; }
                }
                Err(e) => {
                    let _ = event_tx.send(Event::ResourceLoadError {
                        service: service_type,
                        error: format!("Failed to list Web ACLs: {}", crate::error::sdk_error_message(&e)),
                    });
                    return Ok(());
                }
            }
        }
        if !acls.is_empty() {
            total += acls.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: acls,
                progress: LoadProgress { loaded_count: total, total_count: None, status_message: Some("Loading IP sets…".to_string()) },
            });
        }

        // IP Sets
        let mut ipsets = Vec::new();
        marker = None;
        loop {
            let mut req = self.client.list_ip_sets().scope(scope.clone());
            if let Some(m) = &marker {
                req = req.next_marker(m);
            }
            match req.send().await {
                Ok(resp) => {
                    for s in resp.ip_sets() {
                        ipsets.push(Box::new(WafIpSet {
                            id: s.id().unwrap_or_default().to_string(),
                            name: s.name().unwrap_or_default().to_string(),
                            arn: s.arn().unwrap_or_default().to_string(),
                            description: s.description().unwrap_or_default().to_string(),
                            scope: scope_label.clone(),
                        }) as Box<dyn Resource>);
                    }
                    marker = crate::aws::pagination::next_page_token(resp.next_marker(), &marker);
                    if marker.is_none() { break; }
                }
                Err(_) => break,
            }
        }
        if !ipsets.is_empty() {
            total += ipsets.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: ipsets,
                progress: LoadProgress { loaded_count: total, total_count: None, status_message: Some("Loading rule groups…".to_string()) },
            });
        }

        // Rule Groups
        let mut rulegroups = Vec::new();
        marker = None;
        loop {
            let mut req = self.client.list_rule_groups().scope(scope.clone());
            if let Some(m) = &marker {
                req = req.next_marker(m);
            }
            match req.send().await {
                Ok(resp) => {
                    for s in resp.rule_groups() {
                        rulegroups.push(Box::new(WafRuleGroup {
                            id: s.id().unwrap_or_default().to_string(),
                            name: s.name().unwrap_or_default().to_string(),
                            arn: s.arn().unwrap_or_default().to_string(),
                            description: s.description().unwrap_or_default().to_string(),
                            scope: scope_label.clone(),
                        }) as Box<dyn Resource>);
                    }
                    marker = crate::aws::pagination::next_page_token(resp.next_marker(), &marker);
                    if marker.is_none() { break; }
                }
                Err(_) => break,
            }
        }
        if !rulegroups.is_empty() {
            total += rulegroups.len();
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: rulegroups,
                progress: LoadProgress { loaded_count: total, total_count: None, status_message: None },
            });
        }

        let _ = event_tx.send(Event::ResourcesFullyLoaded { service: service_type, total_count: total });
        Ok(())
    }

    async fn get_resource_details(&self, _id: &str) -> Result<Box<dyn Resource>> {
        Err(crate::error::Error::NotImplemented)
    }
}

// ── WafWebAcl ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct WafWebAcl {
    pub id: String,
    pub name: String,
    pub arn: String,
    pub description: String,
    pub scope: String,
}

crate::sections! {
    pub enum WafWebAclDetailSection,
    pub static WAF_WEB_ACL_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_waf_web_acl_detail_load,
        Rules "Rules" => crate::app::App::trigger_waf_web_acl_detail_load,
        Associated "Associated" => crate::app::App::trigger_waf_web_acl_detail_load,
        Logging "Logging" => crate::app::App::trigger_waf_web_acl_detail_load,
        Traffic "Traffic" => crate::app::App::hook_waf_web_acl_traffic,
        Insights "Insights" => crate::app::App::hook_waf_web_acl_insights,
        Bots "Bots" => crate::app::App::trigger_waf_bot_traffic_load,
    ]
}

impl Resource for WafWebAcl {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WAF_WEB_ACL_SECTIONS)
    }
    fn id(&self) -> &str { &self.id }
    fn name(&self) -> &str { &self.name }
    fn resource_type(&self) -> &str { "WAF Web ACL" }
    fn state(&self) -> ResourceState { ResourceState::Available }
    fn tags(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);
        &EMPTY
    }
    fn search_text(&self) -> String {
        format!("{} {} {} {}", self.name, self.id, self.description, self.scope)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("ID".to_string(), self.id.clone()),
            ("ARN".to_string(), self.arn.clone()),
            ("Scope".to_string(), self.scope.clone()),
            ("Description".to_string(), self.description.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        let r = if self.scope == "CLOUDFRONT" { "us-east-1" } else { region };
        Some(format!(
            "https://{}.console.aws.amazon.com/wafv2/homev2/web-acl/{}/{}/overview?region={}",
            r, self.name, self.id, r
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> { Box::new(self.clone()) }
    fn as_any(&self) -> &dyn Any { self }
}

// ── WafIpSet ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct WafIpSet {
    pub id: String,
    pub name: String,
    pub arn: String,
    pub description: String,
    pub scope: String,
}

crate::sections! {
    pub enum WafIpSetDetailSection,
    pub static WAF_IP_SET_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_waf_ip_set_load,
        Addresses "Addresses" => crate::app::App::trigger_waf_ip_set_load,
        Tags "Tags" => crate::app::App::trigger_waf_ip_set_load,
    ]
}

impl Resource for WafIpSet {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WAF_IP_SET_SECTIONS)
    }
    fn id(&self) -> &str { &self.id }
    fn name(&self) -> &str { &self.name }
    fn resource_type(&self) -> &str { "WAF IP Set" }
    fn state(&self) -> ResourceState { ResourceState::Available }
    fn tags(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);
        &EMPTY
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.id, self.description)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("ID".to_string(), self.id.clone()),
            ("ARN".to_string(), self.arn.clone()),
            ("Scope".to_string(), self.scope.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        let r = if self.scope == "CLOUDFRONT" { "us-east-1" } else { region };
        Some(format!(
            "https://{}.console.aws.amazon.com/wafv2/homev2/ip-sets/{}/{}/details?region={}",
            r, self.name, self.id, r
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> { Box::new(self.clone()) }
    fn as_any(&self) -> &dyn Any { self }
}

// ── WafRuleGroup ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct WafRuleGroup {
    pub id: String,
    pub name: String,
    pub arn: String,
    pub description: String,
    pub scope: String,
}

crate::sections! {
    pub enum WafRuleGroupDetailSection,
    pub static WAF_RULE_GROUP_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_waf_rule_group_load,
        Rules "Rules" => crate::app::App::trigger_waf_rule_group_load,
        Tags "Tags" => crate::app::App::trigger_waf_rule_group_load,
    ]
}

impl Resource for WafRuleGroup {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&WAF_RULE_GROUP_SECTIONS)
    }
    fn id(&self) -> &str { &self.id }
    fn name(&self) -> &str { &self.name }
    fn resource_type(&self) -> &str { "WAF Rule Group" }
    fn state(&self) -> ResourceState { ResourceState::Available }
    fn tags(&self) -> &HashMap<String, String> {
        static EMPTY: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);
        &EMPTY
    }
    fn search_text(&self) -> String {
        format!("{} {} {}", self.name, self.id, self.description)
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Name".to_string(), self.name.clone()),
            ("ID".to_string(), self.id.clone()),
            ("ARN".to_string(), self.arn.clone()),
            ("Scope".to_string(), self.scope.clone()),
        ]
    }
    fn console_url(&self, region: &str) -> Option<String> {
        let r = if self.scope == "CLOUDFRONT" { "us-east-1" } else { region };
        Some(format!(
            "https://{}.console.aws.amazon.com/wafv2/homev2/rule-groups/{}/{}/details?region={}",
            r, self.name, self.id, r
        ))
    }
    fn clone_box(&self) -> Box<dyn Resource> { Box::new(self.clone()) }
    fn as_any(&self) -> &dyn Any { self }
}

// ── WAF Metrics ───────────────────────────────────────────────────────────────

/// Range totals for one Rule- or label-dimension series (a top-level rule, a
/// managed rule-group rollup, `Default_Action`, a bot category…), or the
/// web ACL's own `Rule=ALL` totals.
#[derive(Debug, Clone, Default)]
pub struct WafRuleTraffic {
    pub name: String,
    pub allowed: f64,
    pub blocked: f64,
    pub counted: f64,
    pub captcha: f64,
    pub challenge: f64,
}

impl WafRuleTraffic {
    pub fn total(&self) -> f64 {
        self.allowed + self.blocked + self.counted + self.captcha + self.challenge
    }

    /// In [`WAF_ACTIONS`] order.
    pub fn values(&self) -> [f64; 5] {
        [self.allowed, self.blocked, self.counted, self.captcha, self.challenge]
    }
}

/// A web ACL's traffic over a window: the `Rule=ALL` totals plus one row per
/// rule and per label, both sorted by total, descending.
#[derive(Debug, Clone, Default)]
pub struct WafTraffic {
    pub totals: WafRuleTraffic,
    pub rules: Vec<WafRuleTraffic>,
    pub labels: Vec<WafRuleTraffic>,
}

/// The table columns' names, in [`WafRuleTraffic::values`] order.
pub const WAF_ACTIONS: [&str; 5] = ["Allow", "Block", "Count", "CAPTCHA", "Chlng"];

impl WafTraffic {
    /// Requests that ended in the ACL: allowed, blocked, CAPTCHA'd or
    /// challenged. Count doesn't end a request (a counted one is allowed or
    /// blocked after), so it is never part of a percentage.
    pub fn requests(&self) -> f64 {
        let t = &self.totals;
        t.allowed + t.blocked + t.captcha + t.challenge
    }

    /// `182.4K requests · 96.6% allowed · 3.2% blocked · 220 counted`: the
    /// web ACL's own totals, the line above its tables.
    pub fn summary(&self) -> Option<String> {
        let total = self.requests();
        if total <= 0.0 && self.totals.counted <= 0.0 {
            return None;
        }
        let t = &self.totals;
        let mut parts = vec![format!("{} requests", crate::aws::metrics::fmt_count(total))];
        for (v, what) in [(t.allowed, "allowed"), (t.blocked, "blocked"), (t.captcha, "CAPTCHA"), (t.challenge, "challenged")] {
            if v > 0.0 || what == "allowed" || what == "blocked" {
                parts.push(format!("{} {what}", pct(v, total)));
            }
        }
        if t.counted > 0.0 {
            parts.push(format!("{} counted", crate::aws::metrics::fmt_count(t.counted)));
        }
        Some(parts.join(" · "))
    }

    /// The rule and label tables, as the metrics view and the Traffic
    /// section both draw them. With the ACL's `WebACL` (+ `Region`) as
    /// `base`, each row can chart its own actions (`⏎` in the view); the
    /// Traffic section passes none.
    pub fn tables(&self, base: &[(String, String)]) -> Vec<crate::aws::metrics::BreakdownTable> {
        use crate::aws::metrics::{BreakdownTable, Drill, WAF_RULE};
        let with = |extra: Vec<(String, String)>| -> Vec<(String, String)> {
            let mut d = base.to_vec();
            d.extend(extra);
            d
        };
        let table = |title: &str, rows: &[WafRuleTraffic], dims: &dyn Fn(&str) -> Option<Vec<(String, String)>>| {
            let drill_dims: Option<Vec<_>> = rows.iter().map(|r| dims(&r.name)).collect();
            BreakdownTable {
                title: title.to_string(),
                columns: &WAF_ACTIONS,
                rows: rows.iter().map(|r| (r.name.clone(), r.values().to_vec())).collect(),
                unit: crate::aws::metrics::Unit::Count,
                drill: drill_dims.filter(|_| !base.is_empty()).map(|dimensions| Drill {
                    namespace: "AWS/WAFV2",
                    specs: WAF_RULE,
                    dimensions,
                }),
            }
        };
        let rule = |name: &str| Some(with(vec![("Rule".to_string(), name.to_string())]));
        // `namespace:name`, split back at the last colon.
        let label = |full: &str| {
            let (ns, name) = full.rsplit_once(':')?;
            Some(with(vec![
                ("LabelNamespace".to_string(), ns.to_string()),
                ("LabelName".to_string(), name.to_string()),
            ]))
        };
        let mut out = vec![table("Requests by rule", &self.rules, &rule)];
        // Absent unless a label fired (bot categories, attack signals).
        if !self.labels.is_empty() {
            out.push(table("Requests by label", &self.labels, &label));
        }
        out
    }
}

/// `96.6%`, or `0%` of nothing.
pub fn pct(v: f64, total: f64) -> String {
    if total > 0.0 {
        format!("{:.1}%", v / total * 100.0)
    } else {
        "0%".to_string()
    }
}

const WAF_METRICS: [&str; 5] = [
    "AllowedRequests",
    "BlockedRequests",
    "CountedRequests",
    "CaptchaRequests",
    "ChallengeRequests",
];

/// The `WebACL` dimension value and whether the ACL publishes at all.
/// AWS's docs say series are keyed by the ACL's `VisibilityConfig` metric
/// name, but v0.10.0's probe found accounts whose data is under the ACL's
/// name, so neither is assumed: CloudWatch is asked which of the two it has
/// `Rule=ALL` series for, and the metric name wins a tie or a miss (an ACL
/// with no traffic in two weeks has no series to find).
pub async fn resolve_metric_name(
    client: &WafClient,
    cw: &aws_sdk_cloudwatch::Client,
    scope: WafScope,
    name: &str,
    id: &str,
    region: Option<&str>,
) -> (String, bool) {
    let resp = client.get_web_acl().name(name).id(id).scope(scope.sdk_scope()).send().await;
    let (metric, enabled) = match resp.ok().as_ref().and_then(|r| r.web_acl()).and_then(|a| a.visibility_config()) {
        Some(vc) => (vc.metric_name().to_string(), vc.cloud_watch_metrics_enabled()),
        None => (name.to_string(), true),
    };
    if metric == name {
        return (metric, enabled);
    }
    let published = published_web_acls(cw, region).await.unwrap_or_default();
    (pick_web_acl_dim(&metric, name, &published).to_string(), enabled)
}

/// The metric name if CloudWatch has it, else the name if it has that,
/// else the metric name.
fn pick_web_acl_dim<'a>(metric: &'a str, name: &'a str, published: &std::collections::HashSet<String>) -> &'a str {
    if !published.contains(metric) && published.contains(name) {
        name
    } else {
        metric
    }
}

/// The `WebACL` values with `Rule=ALL` series in the last two weeks: in
/// `region` for a REGIONAL ACL, or with no `Region` at all for CLOUDFRONT
/// scope (us-east-1 also holds that region's own regional series).
async fn published_web_acls(
    cw: &aws_sdk_cloudwatch::Client,
    region: Option<&str>,
) -> std::result::Result<std::collections::HashSet<String>, String> {
    use aws_sdk_cloudwatch::types::DimensionFilter;
    let mut filters = vec![DimensionFilter::builder().name("Rule").value("ALL").build()];
    if let Some(r) = region {
        filters.push(DimensionFilter::builder().name("Region").value(r).build());
    }
    let mut out = std::collections::HashSet::new();
    let mut token: Option<String> = None;
    for _ in 0..5 {
        let resp = cw
            .list_metrics()
            .namespace("AWS/WAFV2")
            .set_dimensions(Some(filters.clone()))
            .set_next_token(token.clone())
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        for m in resp.metrics() {
            let dims = m.dimensions();
            if region.is_none() && dims.iter().any(|d| d.name() == Some("Region")) {
                continue;
            }
            if let Some(v) = dims.iter().find(|d| d.name() == Some("WebACL")).and_then(|d| d.value()) {
                out.insert(v.to_string());
            }
        }
        token = crate::aws::pagination::next_page_token(resp.next_token(), &token);
        if token.is_none() {
            break;
        }
    }
    Ok(out)
}

/// Fold `(query id, series label) → sum` entries with a given id prefix into
/// sorted per-key traffic rows. The digit after the prefix indexes
/// [`WAF_METRICS`]. The `ALL` series is left out of the rows and returned
/// on its own.
fn fold_breakdown(sums: &HashMap<(String, String), f64>, prefix: char) -> (WafRuleTraffic, Vec<WafRuleTraffic>) {
    let mut by_key: HashMap<String, WafRuleTraffic> = HashMap::new();
    for ((id, label), sum) in sums {
        if !id.starts_with(prefix) || *sum <= 0.0 {
            continue;
        }
        let e = by_key.entry(label.clone()).or_insert_with(|| WafRuleTraffic {
            name: label.clone(),
            ..Default::default()
        });
        match &id[1..] {
            "0" => e.allowed += sum,
            "1" => e.blocked += sum,
            "2" => e.counted += sum,
            "3" => e.captcha += sum,
            "4" => e.challenge += sum,
            _ => {}
        }
    }
    let all = by_key.remove("ALL").unwrap_or_default();
    let mut rows: Vec<WafRuleTraffic> = by_key.into_values().collect();
    rows.sort_by(|a, b| {
        b.total()
            .partial_cmp(&a.total())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    (all, rows)
}

/// Per-rule and per-label range totals via one paginated `GetMetricData` —
/// a SEARCH per metric over the `Rule` schema (one series per rule: top-level
/// rules, managed rule-group rollups, `Default_Action`, and `ALL`) and one
/// over the label schema (bot categories, attack signals), without needing
/// the metric names up front. `region` is `None` for CLOUDFRONT-scope ACLs.
pub async fn fetch_traffic(
    cw_client: &aws_sdk_cloudwatch::Client,
    web_acl_dim: &str,
    region: Option<&str>,
    start_secs: i64,
    now_secs: i64,
    period: i32,
) -> std::result::Result<WafTraffic, String> {
    // The SEARCH schema names the exact dimension set — CLOUDFRONT-scope ACLs
    // publish without a Region dimension, so the schema must omit it too.
    let (rule_schema, label_schema, region_filter) = match region {
        Some(rv) => (
            "{AWS/WAFV2,Region,Rule,WebACL}",
            "{AWS/WAFV2,LabelName,LabelNamespace,Region,WebACL}",
            format!(" Region=\"{}\"", rv),
        ),
        None => (
            "{AWS/WAFV2,Rule,WebACL}",
            "{AWS/WAFV2,LabelName,LabelNamespace,WebACL}",
            String::new(),
        ),
    };
    let mut queries = Vec::new();
    for (i, metric) in WAF_METRICS.iter().enumerate() {
        // The dynamic labels carry the Rule / LabelName value back so results
        // group.
        let expr = format!(
            "SEARCH('{} MetricName=\"{}\" WebACL=\"{}\"{}', 'Sum', {})",
            rule_schema, metric, web_acl_dim, region_filter, period
        );
        queries.push(
            aws_sdk_cloudwatch::types::MetricDataQuery::builder()
                .id(format!("e{}", i))
                .expression(expr)
                .label("${PROP('Dim.Rule')}")
                .build(),
        );
        let label_expr = format!(
            "SEARCH('{} MetricName=\"{}\" WebACL=\"{}\"{}', 'Sum', {})",
            label_schema, metric, web_acl_dim, region_filter, period
        );
        queries.push(
            aws_sdk_cloudwatch::types::MetricDataQuery::builder()
                .id(format!("l{}", i))
                .expression(label_expr)
                // The whole label: names repeat across namespaces.
                .label("${PROP('Dim.LabelNamespace')}:${PROP('Dim.LabelName')}")
                .build(),
        );
    }

    // A busy ACL returns many series (and a series can span result pages), so
    // accumulate across the paginated responses.
    let mut sums: HashMap<(String, String), f64> = HashMap::new();
    let mut next: Option<String> = None;
    loop {
        let mut req = cw_client
            .get_metric_data()
            .set_metric_data_queries(Some(queries.clone()))
            .start_time(CwDateTime::from_secs(start_secs))
            .end_time(CwDateTime::from_secs(now_secs));
        if let Some(t) = &next {
            req = req.next_token(t);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| crate::error::sdk_error_message(&e))?;
        for r in resp.metric_data_results() {
            let id = r.id().unwrap_or_default().to_string();
            let label = r.label().unwrap_or_default().to_string();
            let sum: f64 = r.values().iter().sum();
            *sums.entry((id, label)).or_insert(0.0) += sum;
        }
        next = crate::aws::pagination::next_page_token(resp.next_token(), &next);
        if next.is_none() {
            break;
        }
    }

    let (totals, rules) = fold_breakdown(&sums, 'e');
    let (_, labels) = fold_breakdown(&sums, 'l');
    Ok(WafTraffic { totals, rules, labels })
}

#[cfg(test)]
mod traffic_tests {
    use super::*;

    #[test]
    fn the_all_series_is_the_totals_not_a_rule() {
        let sums: HashMap<(String, String), f64> = [
            (("e0", "ALL"), 120.0),
            (("e1", "ALL"), 30.0),
            (("e1", "RateLimit"), 25.0),
            (("e0", "Default_Action"), 120.0),
            (("e1", "BadBots"), 5.0),
            (("l1", "awswaf:managed:aws:bot-control:bot:category:scraper"), 5.0),
        ]
        .into_iter()
        .map(|((id, label), v)| ((id.to_string(), label.to_string()), v))
        .collect();
        let (totals, rules) = fold_breakdown(&sums, 'e');
        assert_eq!((totals.allowed, totals.blocked), (120.0, 30.0));
        let names: Vec<&str> = rules.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Default_Action", "RateLimit", "BadBots"], "by total, ALL left out");
        let (_, labels) = fold_breakdown(&sums, 'l');
        assert_eq!(labels.len(), 1);
    }

    #[test]
    fn samples_never_reach_past_three_hours() {
        let now = 100_000;
        assert_eq!(clip_sample_window(None, now), (now - SAMPLE_WINDOW_SECS, now));
        // A 24h chart: only its last three hours have samples.
        assert_eq!(clip_sample_window(Some((now - 86_400, now)), now), (now - SAMPLE_WINDOW_SECS, now));
        // A 1h chart keeps its hour.
        assert_eq!(clip_sample_window(Some((now - 3_600, now)), now), (now - 3_600, now));
    }

    #[test]
    fn counted_requests_are_never_part_of_a_percentage() {
        let t = WafTraffic {
            totals: WafRuleTraffic { name: "ALL".into(), allowed: 90.0, blocked: 10.0, counted: 50.0, ..Default::default() },
            ..Default::default()
        };
        assert_eq!(t.requests(), 100.0);
        assert_eq!(t.summary().as_deref(), Some("100 requests · 90.0% allowed · 10.0% blocked · 50 counted"));
        assert_eq!(WafTraffic::default().summary(), None);
    }

    #[test]
    fn the_web_acl_dimension_is_whichever_cloudwatch_has() {
        let published = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        assert_eq!(pick_web_acl_dim("prod-metric", "prod", &published(&["prod-metric"])), "prod-metric");
        assert_eq!(pick_web_acl_dim("prod-metric", "prod", &published(&["prod"])), "prod", "v0.10.0's case");
        assert_eq!(pick_web_acl_dim("prod-metric", "prod", &published(&["prod", "prod-metric"])), "prod-metric");
        assert_eq!(pick_web_acl_dim("prod-metric", "prod", &published(&[])), "prod-metric", "nothing published");
    }
}

// ── Sampled Requests ──────────────────────────────────────────────────────────

/// How far back `GetSampledRequests` reaches: AWS keeps samples for three
/// hours, whatever window is asked for.
pub const SAMPLE_WINDOW_SECS: i64 = 3 * 3600;

/// What to sample: one rule (its metric name, as the `Rule` dimension and
/// the metrics view's rule rows carry it), or the ACL's default action.
/// `window` is `(start, end)` epoch seconds, clipped to the last three
/// hours; `None` is all three.
pub async fn fetch_sampled_requests(
    client: WafClient,
    web_acl_arn: String,
    web_acl_name: String,
    web_acl_id: String,
    scope: WafScope,
    rule: Option<String>,
    window: Option<(i64, i64)>,
) -> Result<String> {
    use aws_sdk_wafv2::primitives::DateTime as WafDateTime;

    // The default action is sampled under the ACL's own metric name.
    let metric_name = match &rule {
        Some(r) => r.clone(),
        None => {
            let acl_resp = client
                .get_web_acl()
                .name(&web_acl_name)
                .id(&web_acl_id)
                .scope(scope.sdk_scope())
                .send()
                .await
                .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
            acl_resp
                .web_acl()
                .and_then(|acl| acl.visibility_config())
                .map(|vc| vc.metric_name().to_string())
                .unwrap_or_else(|| web_acl_name.clone())
        }
    };

    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (start_secs, now_secs) = clip_sample_window(window, now_secs);

    let time_window = aws_sdk_wafv2::types::TimeWindow::builder()
        .start_time(WafDateTime::from_secs(start_secs))
        .end_time(WafDateTime::from_secs(now_secs))
        .build()
        .map_err(|e| crate::error::Error::AwsSdk(e.to_string()))?;

    let resp = client
        .get_sampled_requests()
        .web_acl_arn(&web_acl_arn)
        .rule_metric_name(&metric_name)
        .scope(scope.sdk_scope())
        .time_window(time_window)
        .max_items(500)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;

    let mut lines = Vec::new();
    let total = resp.population_size();
    let samples = resp.sampled_requests();

    let what = match &rule {
        Some(r) => format!("rule {r}"),
        None => "default action".to_string(),
    };
    let span = match window {
        None => "last 3 hours".to_string(),
        Some(_) => format!("last {} min", (now_secs - start_secs + 59) / 60),
    };
    lines.push(format!("WAF Sampled Requests — {what} — {span} (AWS keeps 3 hours of samples)"));
    lines.push(format!("Total population: {}  |  Samples shown: {}", total, samples.len()));
    lines.push(String::new());
    lines.push(format!(
        "{:<20} {:<6} {:<16} {:<3} {:<40} {:<10} {}",
        "Timestamp", "Action", "Client IP", "CC", "URI", "Method", "Rule/Labels"
    ));
    lines.push("─".repeat(120));

    for sample in samples {
        let ts = sample
            .timestamp()
            .map(|t| {
                let s = t.secs();
                let days = s / 86400;
                let rem = s % 86400;
                let h = rem / 3600;
                let m = (rem % 3600) / 60;
                let sec = rem % 60;
                // inline ymd
                let mut yr = 1970i32;
                let mut d_rem = days;
                loop {
                    let dy = if (yr % 4 == 0 && yr % 100 != 0) || yr % 400 == 0 { 366 } else { 365 };
                    if d_rem < dy { break; }
                    d_rem -= dy;
                    yr += 1;
                }
                let leap = (yr % 4 == 0 && yr % 100 != 0) || yr % 400 == 0;
                let dm = [31i64, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
                let mut mo = 1u8;
                for &md in &dm {
                    if d_rem < md { break; }
                    d_rem -= md;
                    mo += 1;
                }
                format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", yr, mo, d_rem + 1, h, m, sec)
            })
            .unwrap_or_else(|| "—".to_string());

        let action = sample.action().unwrap_or("—");
        let req = sample.request();
        let ip = req.and_then(|r| r.client_ip()).unwrap_or("—");
        let country = req.and_then(|r| r.country()).unwrap_or("—");
        let uri = req.and_then(|r| r.uri()).unwrap_or("/");
        let method = req.and_then(|r| r.method()).unwrap_or("—");

        let labels: String = sample
            .labels()
            .iter()
            .map(|l| l.name())
            .collect::<Vec<_>>()
            .join(", ");

        let rule_info = if let Some(rule) = sample.rule_name_within_rule_group() {
            if labels.is_empty() {
                rule.to_string()
            } else {
                format!("{} [{}]", rule, labels)
            }
        } else if !labels.is_empty() {
            format!("[{}]", labels)
        } else {
            String::new()
        };

        lines.push(format!(
            "{:<20} {:<6} {:<16} {:<3} {:<40} {:<10} {}",
            ts,
            action,
            ip,
            country,
            if uri.len() > 40 { format!("{}…", &uri[..39]) } else { uri.to_string() },
            method,
            rule_info,
        ));
    }

    if samples.is_empty() {
        lines.push(format!("  No sampled requests for the {what} in the {span}."));
    }

    Ok(lines.join("\n"))
}

/// `window` clipped to what AWS still holds: never before three hours ago,
/// never after now, and at least a minute long.
fn clip_sample_window(window: Option<(i64, i64)>, now: i64) -> (i64, i64) {
    let floor = now - SAMPLE_WINDOW_SECS;
    match window {
        None => (floor, now),
        Some((start, end)) => {
            let end = end.min(now);
            (start.max(floor).min(end - 60), end)
        }
    }
}

// ── Log-tail resolution (`t` on a web ACL) ────────────────────────────────────

/// Resolve the web ACL's CloudWatch Logs destination (`aws-waf-logs-…`) for
/// the live tail. Errs with a human explanation when logging is off or goes
/// to S3/Firehose instead.
pub async fn resolve_waf_log_group(
    client: WafClient,
    web_acl_arn: String,
) -> Result<(String, Vec<String>)> {
    let resp = client
        .get_logging_configuration()
        .resource_arn(&web_acl_arn)
        .send()
        .await
        .map_err(|e| {
            let msg = crate::error::sdk_error_message(&e);
            crate::error::Error::AwsSdk(if msg.contains("onexistent") {
                "Logging is not enabled for this web ACL".to_string()
            } else {
                msg
            })
        })?;
    let dests: Vec<String> = resp
        .logging_configuration()
        .map(|l| l.log_destination_configs().to_vec())
        .unwrap_or_default();

    for d in &dests {
        // arn:aws:logs:<region>:<acct>:log-group:<name>[:*]
        if d.contains(":logs:") {
            if let Some(idx) = d.find(":log-group:") {
                let name = &d[idx + ":log-group:".len()..];
                let name = name.strip_suffix(":*").unwrap_or(name);
                if !name.is_empty() {
                    return Ok((name.to_string(), Vec::new()));
                }
            }
        }
    }
    let kind = if dests.iter().any(|d| d.starts_with("arn:aws:s3")) {
        "S3"
    } else if dests.iter().any(|d| d.contains(":firehose:")) {
        "Kinesis Data Firehose"
    } else if dests.is_empty() {
        return Err(crate::error::Error::AwsSdk(
            "Logging is not enabled for this web ACL".to_string(),
        ));
    } else {
        "a non-CloudWatch destination"
    };
    Err(crate::error::Error::AwsSdk(format!(
        "WAF logs go to {} — no CloudWatch Logs group to tail",
        kind
    )))
}

// ── Sampled-request insights (lazy Insights section) ─────────────────────────

/// Cap on `GetSampledRequests` calls per web ACL (default action + the
/// highest-priority rules) — rules beyond it are reported, not silently
/// dropped.
pub const MAX_INSIGHT_SAMPLERS: usize = 10;
const INSIGHT_TOP_N: usize = 10;

#[derive(Clone, Debug)]
pub struct WafInsightRow {
    pub key: String,
    pub count: u64,
    pub blocked: u64,
}

#[derive(Clone, Debug, Default)]
pub struct WafInsights {
    /// Sum of the samplers' population sizes (requests the samples represent).
    pub population: i64,
    /// Raw samples aggregated.
    pub samples: usize,
    /// Samplers queried (default action + rules).
    pub samplers: usize,
    /// Rules beyond [`MAX_INSIGHT_SAMPLERS`].
    pub skipped_rules: usize,
    /// Rules with sampled requests disabled in their visibility config.
    pub sampling_disabled: usize,
    pub failed_samplers: usize,
    pub actions: Vec<(String, u64)>,
    pub top_ips: Vec<WafInsightRow>,
    pub top_countries: Vec<WafInsightRow>,
    pub top_uris: Vec<WafInsightRow>,
    pub top_agents: Vec<WafInsightRow>,
    pub top_rules: Vec<WafInsightRow>,
    pub top_labels: Vec<WafInsightRow>,
}


// ── Bot traffic (AI traffic analysis, #352) ───────────────────────────────────

/// How far back the Bots section looks. The console's AI traffic dashboard
/// goes back 14 days; a week keeps the window inside it with room to spare.
pub const BOT_WINDOW_DAYS: i64 = 7;
/// Top paths asked for (the API allows 1–100) and bots per path (1–10).
pub const BOT_TOP_PATHS: i32 = 25;
const BOT_TOP_BOTS: i32 = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct WafBotShare {
    pub name: String,
    pub requests: i64,
    pub percentage: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WafBotPath {
    pub path: String,
    pub requests: i64,
    /// Of all bot requests in the window.
    pub percentage: f64,
    /// Of this path's requests, most first.
    pub top_bots: Vec<WafBotShare>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WafBotTraffic {
    Loaded {
        total: i64,
        paths: Vec<WafBotPath>,
        /// Category → its top paths (`name` is the path), in the API's order.
        categories: Vec<(String, Vec<WafBotShare>)>,
        /// More paths than [`BOT_TOP_PATHS`].
        more: bool,
    },
    /// The web ACL's CloudFront flat-rate plan doesn't include it: expected
    /// for a whole class of ACL, so it's an explanation, not an error.
    NotInPlan,
}

impl WafBotTraffic {
    pub fn from_sdk(
        out: &aws_sdk_wafv2::operation::get_top_path_statistics_by_traffic::GetTopPathStatisticsByTrafficOutput,
    ) -> Self {
        let share = |name: &str, requests: i64, percentage: f64| WafBotShare { name: name.to_string(), requests, percentage };
        let paths = out
            .path_statistics()
            .iter()
            .map(|p| WafBotPath {
                path: p.path().to_string(),
                requests: p.request_count(),
                percentage: p.percentage(),
                top_bots: p.top_bots().iter().map(|b| share(b.bot_name(), b.request_count(), b.percentage())).collect(),
            })
            .collect();
        let mut categories: Vec<(String, Vec<WafBotShare>)> = Vec::new();
        for c in out.top_categories() {
            let cat = c.source().and_then(|s| s.bot_category()).filter(|s| !s.is_empty()).unwrap_or("other");
            let entry = share(c.path(), c.request_count(), c.percentage());
            match categories.iter_mut().find(|(k, _)| k == cat) {
                Some((_, v)) => v.push(entry),
                None => categories.push((cat.to_string(), vec![entry])),
            }
        }
        WafBotTraffic::Loaded {
            total: out.total_request_count(),
            paths,
            categories,
            more: out.next_marker().is_some_and(|m| !m.is_empty()),
        }
    }
}

/// `GetTopPathStatisticsByTraffic` over the last [`BOT_WINDOW_DAYS`]: the
/// top paths bots hit, each with its top bots, and each bot category's top
/// paths. One page — it's a top-N, not a list to walk.
pub async fn fetch_bot_traffic(
    client: WafClient,
    web_acl_arn: String,
    scope: WafScope,
) -> std::result::Result<WafBotTraffic, String> {
    use aws_sdk_wafv2::primitives::DateTime as WafDateTime;
    let end = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let window = aws_sdk_wafv2::types::TimeWindow::builder()
        .start_time(WafDateTime::from_secs(end - BOT_WINDOW_DAYS * 86_400))
        .end_time(WafDateTime::from_secs(end))
        .build()
        .map_err(|e| e.to_string())?;
    match client
        .get_top_path_statistics_by_traffic()
        .web_acl_arn(web_acl_arn)
        .scope(scope.sdk_scope())
        .time_window(window)
        .limit(BOT_TOP_PATHS)
        .number_of_top_traffic_bots_per_path(BOT_TOP_BOTS)
        .send()
        .await
    {
        Ok(out) => Ok(WafBotTraffic::from_sdk(&out)),
        Err(e) if e.as_service_error().is_some_and(|s| s.is_waf_feature_not_included_in_pricing_plan_exception()) => {
            Ok(WafBotTraffic::NotInPlan)
        }
        Err(e) => Err(crate::error::sdk_error_message(&e)),
    }
}

#[derive(Default)]
struct InsightAgg(HashMap<String, (u64, u64)>);

impl InsightAgg {
    fn bump(&mut self, key: &str, weight: u64, blocked: bool) {
        let e = self.0.entry(key.to_string()).or_insert((0, 0));
        e.0 += weight;
        if blocked {
            e.1 += weight;
        }
    }
    fn top(self) -> Vec<WafInsightRow> {
        let mut rows: Vec<WafInsightRow> = self
            .0
            .into_iter()
            .map(|(key, (count, blocked))| WafInsightRow { key, count, blocked })
            .collect();
        rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
        rows.truncate(INSIGHT_TOP_N);
        rows
    }
}

/// Aggregate `GetSampledRequests` across the web ACL's samplers (default
/// action + per-rule metric names) into top-N breakdowns — the API-reachable
/// slice of the console's dashboard "top" tables. The sample window is capped
/// at 3 hours by the API itself.
pub async fn fetch_waf_insights(
    client: WafClient,
    web_acl_arn: String,
    web_acl_name: String,
    web_acl_id: String,
    scope: WafScope,
) -> Result<WafInsights> {
    use aws_sdk_wafv2::primitives::DateTime as WafDateTime;

    let acl_resp = client
        .get_web_acl()
        .name(&web_acl_name)
        .id(&web_acl_id)
        .scope(scope.sdk_scope())
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let acl = acl_resp.web_acl();

    // Samplers: the ACL's own metric name (default-action samples) first,
    // then rules by priority. Rules with sampling disabled can't return data.
    let mut samplers: Vec<(String, String)> = Vec::new(); // (display label, metric name)
    let mut sampling_disabled = 0usize;
    if let Some(a) = acl {
        if let Some(vc) = a.visibility_config() {
            if vc.sampled_requests_enabled() {
                samplers.push(("Default action".to_string(), vc.metric_name().to_string()));
            } else {
                sampling_disabled += 1;
            }
        }
        let mut rules: Vec<_> = a.rules().to_vec();
        rules.sort_by_key(|r| r.priority());
        for r in &rules {
            match r.visibility_config() {
                Some(vc) if vc.sampled_requests_enabled() => {
                    samplers.push((r.name().to_string(), vc.metric_name().to_string()));
                }
                _ => sampling_disabled += 1,
            }
        }
    }
    let skipped_rules = samplers.len().saturating_sub(MAX_INSIGHT_SAMPLERS);
    samplers.truncate(MAX_INSIGHT_SAMPLERS);
    if samplers.is_empty() {
        return Err(crate::error::Error::AwsSdk(
            "Sampled requests are disabled for this web ACL (visibility config)".to_string(),
        ));
    }

    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let start_secs = now_secs - 3 * 3600; // API maximum lookback

    let mut population = 0i64;
    let mut samples = 0usize;
    let mut failed_samplers = 0usize;
    let mut first_err: Option<String> = None;
    let mut actions: HashMap<String, u64> = HashMap::new();
    let (mut ips, mut countries, mut uris, mut agents, mut rules_agg, mut labels) = (
        InsightAgg::default(),
        InsightAgg::default(),
        InsightAgg::default(),
        InsightAgg::default(),
        InsightAgg::default(),
        InsightAgg::default(),
    );

    for (label, metric_name) in &samplers {
        let time_window = aws_sdk_wafv2::types::TimeWindow::builder()
            .start_time(WafDateTime::from_secs(start_secs))
            .end_time(WafDateTime::from_secs(now_secs))
            .build()
            .map_err(|e| crate::error::Error::AwsSdk(e.to_string()))?;
        let resp = match client
            .get_sampled_requests()
            .web_acl_arn(&web_acl_arn)
            .rule_metric_name(metric_name)
            .scope(scope.sdk_scope())
            .time_window(time_window)
            .max_items(500)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                failed_samplers += 1;
                if first_err.is_none() {
                    first_err = Some(crate::error::sdk_error_message(&e));
                }
                continue;
            }
        };
        population += resp.population_size();
        for sample in resp.sampled_requests() {
            samples += 1;
            let weight = (sample.weight().max(1)) as u64;
            let action = sample.action().unwrap_or("—").to_string();
            let blocked = action == "BLOCK";
            *actions.entry(action).or_insert(0) += weight;

            let rule_key = match sample.rule_name_within_rule_group() {
                Some(inner) => format!("{} / {}", label, inner),
                None => label.clone(),
            };
            rules_agg.bump(&rule_key, weight, blocked);
            for l in sample.labels() {
                labels.bump(l.name(), weight, blocked);
            }
            if let Some(req) = sample.request() {
                if let Some(ip) = req.client_ip() {
                    ips.bump(ip, weight, blocked);
                }
                if let Some(cc) = req.country() {
                    countries.bump(cc, weight, blocked);
                }
                if let Some(uri) = req.uri() {
                    uris.bump(uri, weight, blocked);
                }
                if let Some(ua) = req
                    .headers()
                    .iter()
                    .find(|h| {
                        h.name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("user-agent"))
                    })
                    .and_then(|h| h.value())
                {
                    agents.bump(ua, weight, blocked);
                }
            }
        }
    }

    if failed_samplers == samplers.len() {
        return Err(crate::error::Error::AwsSdk(
            first_err.unwrap_or_else(|| "all samplers failed".to_string()),
        ));
    }

    let mut actions: Vec<(String, u64)> = actions.into_iter().collect();
    actions.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    Ok(WafInsights {
        population,
        samples,
        samplers: samplers.len(),
        skipped_rules,
        sampling_disabled,
        failed_samplers,
        actions,
        top_ips: ips.top(),
        top_countries: countries.top(),
        top_uris: uris.top(),
        top_agents: agents.top(),
        top_rules: rules_agg.top(),
        top_labels: labels.top(),
    })
}

// ── WAF IP Set / Rule Group lazy detail ─────────────────────────────────────

/// Best-effort: a failure comes back as the error (rendered in the Tags
/// section in place of "(no tags)", #28) rather than failing the bundle.
async fn fetch_waf_tags(client: &WafClient, arn: &str) -> (Vec<(String, String)>, Option<String>) {
    let resp = match client.list_tags_for_resource().resource_arn(arn).send().await {
        Ok(resp) => resp,
        Err(e) => return (Vec::new(), Some(crate::error::sdk_error_message(&e))),
    };
    let mut tags = Vec::new();
    if let Some(info) = resp.tag_info_for_resource() {
        for t in info.tag_list() {
            tags.push((t.key().to_string(), t.value().to_string()));
        }
    }
    (tags, None)
}

#[derive(Clone, Debug)]
pub struct WafIpSetDetail {
    pub ip_address_version: String,
    pub addresses: Vec<String>,
    pub tags: Vec<(String, String)>,
    pub tags_error: Option<String>,
}

/// Fetch an IP set's addresses (`GetIPSet`) + tags, for the Addresses/Tags
/// sections.
pub async fn fetch_ip_set(
    client: WafClient,
    scope: Scope,
    name: String,
    id: String,
    arn: String,
) -> Result<WafIpSetDetail> {
    let resp = client
        .get_ip_set()
        .name(&name)
        .scope(scope)
        .id(&id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let (ip_address_version, addresses) = resp
        .ip_set()
        .map(|s| {
            (
                s.ip_address_version().as_str().to_string(),
                s.addresses().to_vec(),
            )
        })
        .unwrap_or_default();
    let (tags, tags_error) = fetch_waf_tags(&client, &arn).await;
    Ok(WafIpSetDetail {
        ip_address_version,
        addresses,
        tags,
        tags_error,
    })
}

#[derive(Clone, Debug)]
pub struct WafRgRule {
    pub name: String,
    pub priority: i32,
    pub action: String,
}

#[derive(Clone, Debug)]
pub struct WafRuleGroupDetail {
    pub capacity: i64,
    pub rules: Vec<WafRgRule>,
    pub tags: Vec<(String, String)>,
    pub tags_error: Option<String>,
}

fn rule_action_label(a: Option<&aws_sdk_wafv2::types::RuleAction>) -> String {
    match a {
        Some(a) if a.allow().is_some() => "Allow",
        Some(a) if a.block().is_some() => "Block",
        Some(a) if a.count().is_some() => "Count",
        Some(a) if a.captcha().is_some() => "CAPTCHA",
        Some(a) if a.challenge().is_some() => "Challenge",
        _ => "—",
    }
    .to_string()
}

/// Fetch a rule group's capacity + rules (`GetRuleGroup`) + tags.
pub async fn fetch_rule_group(
    client: WafClient,
    scope: Scope,
    name: String,
    id: String,
    arn: String,
) -> Result<WafRuleGroupDetail> {
    let resp = client
        .get_rule_group()
        .name(&name)
        .scope(scope)
        .id(&id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let rg = resp.rule_group();
    let capacity = rg.map(|g| g.capacity()).unwrap_or(0);
    let mut rules: Vec<WafRgRule> = rg
        .map(|g| {
            g.rules()
                .iter()
                .map(|r| WafRgRule {
                    name: r.name().to_string(),
                    priority: r.priority(),
                    action: rule_action_label(r.action()),
                })
                .collect()
        })
        .unwrap_or_default();
    rules.sort_by_key(|r| r.priority);
    let (tags, tags_error) = fetch_waf_tags(&client, &arn).await;
    Ok(WafRuleGroupDetail {
        capacity,
        rules,
        tags,
        tags_error,
    })
}

// ── WAF Web ACL lazy detail (rules / associated / logging) ──────────────────

#[derive(Clone, Debug)]
pub struct WafAclRule {
    pub name: String,
    pub priority: i32,
    pub action: String,
    pub kind: String, // statement kind: Managed rule group / Rule group / IP set / Rate-based / Custom
}

#[derive(Clone, Debug)]
pub struct WafLogging {
    pub destinations: Vec<String>,
    pub redacted_fields: usize,
    pub managed_by_fm: bool,
}

#[derive(Clone, Debug)]
pub struct WafWebAclDetail {
    pub default_action: String,
    pub capacity: i64,
    pub rules: Vec<WafAclRule>,
    pub associated: Vec<String>,
    pub associated_note: Option<String>,
    pub logging: Option<WafLogging>,
}

fn acl_statement_kind(s: Option<&aws_sdk_wafv2::types::Statement>) -> String {
    match s {
        Some(s) if s.managed_rule_group_statement().is_some() => "Managed rule group",
        Some(s) if s.rule_group_reference_statement().is_some() => "Rule group",
        Some(s) if s.ip_set_reference_statement().is_some() => "IP set",
        Some(s) if s.rate_based_statement().is_some() => "Rate-based",
        Some(_) => "Custom",
        None => "—",
    }
    .to_string()
}

fn acl_rule_action(r: &aws_sdk_wafv2::types::Rule) -> String {
    if let Some(a) = r.action() {
        if a.allow().is_some() {
            return "Allow".to_string();
        }
        if a.block().is_some() {
            return "Block".to_string();
        }
        if a.count().is_some() {
            return "Count".to_string();
        }
        if a.captcha().is_some() {
            return "CAPTCHA".to_string();
        }
        if a.challenge().is_some() {
            return "Challenge".to_string();
        }
    }
    if let Some(o) = r.override_action() {
        if o.count().is_some() {
            return "override: Count".to_string();
        }
        if o.none().is_some() {
            return "override: None".to_string();
        }
    }
    "—".to_string()
}

/// Fetch a Web ACL's rules + default action (`GetWebACL`), the resources it
/// protects (`ListResourcesForWebACL`, REGIONAL only), and its logging config
/// (`GetLoggingConfiguration`).
pub async fn fetch_web_acl_detail(
    client: WafClient,
    scope: Scope,
    name: String,
    id: String,
    arn: String,
) -> Result<WafWebAclDetail> {
    let resp = client
        .get_web_acl()
        .name(&name)
        .scope(scope.clone())
        .id(&id)
        .send()
        .await
        .map_err(|e| crate::error::Error::AwsSdk(crate::error::sdk_error_message(&e)))?;
    let acl = resp.web_acl();
    let default_action = acl
        .and_then(|a| a.default_action())
        .map(|d| {
            if d.allow().is_some() {
                "Allow"
            } else if d.block().is_some() {
                "Block"
            } else {
                "—"
            }
        })
        .unwrap_or("—")
        .to_string();
    let capacity = acl.map(|a| a.capacity()).unwrap_or(0);
    let mut rules: Vec<WafAclRule> = acl
        .map(|a| {
            a.rules()
                .iter()
                .map(|r| WafAclRule {
                    name: r.name().to_string(),
                    priority: r.priority(),
                    action: acl_rule_action(r),
                    kind: acl_statement_kind(r.statement()),
                })
                .collect()
        })
        .unwrap_or_default();
    rules.sort_by_key(|r| r.priority);

    let mut associated = Vec::new();
    let mut associated_note = None;
    if scope == Scope::Regional {
        use aws_sdk_wafv2::types::ResourceType;
        for rt in [
            ResourceType::ApplicationLoadBalancer,
            ResourceType::ApiGateway,
            ResourceType::Appsync,
            ResourceType::CognitioUserPool,
            ResourceType::AppRunnerService,
            ResourceType::VerifiedAccessInstance,
            ResourceType::Amplify,
        ] {
            if let Ok(r) = client
                .list_resources_for_web_acl()
                .web_acl_arn(&arn)
                .resource_type(rt)
                .send()
                .await
            {
                for a in r.resource_arns() {
                    associated.push(a.clone());
                }
            }
        }
    } else {
        associated_note = Some("CloudFront distributions — see @cloudfront".to_string());
    }

    let logging = client
        .get_logging_configuration()
        .resource_arn(&arn)
        .send()
        .await
        .ok()
        .and_then(|r| r.logging_configuration().cloned())
        .map(|lc| WafLogging {
            destinations: lc.log_destination_configs().to_vec(),
            redacted_fields: lc.redacted_fields().len(),
            managed_by_fm: lc.managed_by_firewall_manager(),
        });

    Ok(WafWebAclDetail {
        default_action,
        capacity,
        rules,
        associated,
        associated_note,
        logging,
    })
}
