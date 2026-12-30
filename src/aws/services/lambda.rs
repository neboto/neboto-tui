use crate::aws::client::AwsClients;
use crate::aws::resource::sg_refs;
use crate::aws::resource::{Resource, ResourceState};
use crate::aws::service::{AwsService, ServiceType};
use crate::error::Result;
use crate::event::{Event, LoadProgress};
use async_trait::async_trait;
use aws_sdk_lambda::Client as LambdaClient;
use futures::StreamExt;
use std::any::Any;
use std::collections::HashMap;
use tokio::sync::mpsc;

pub struct LambdaService {
    client: LambdaClient,
}

impl LambdaService {
    pub fn new(aws_clients: &AwsClients) -> Self {
        Self {
            client: aws_clients.lambda_client(),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_client(client: LambdaClient) -> Self {
        Self { client }
    }
}

#[async_trait]
impl AwsService for LambdaService {
    fn service_type(&self) -> ServiceType {
        ServiceType::Lambda
    }

    fn name(&self) -> &str {
        "Lambda"
    }

    async fn list_resources(&self) -> Result<Vec<Box<dyn Resource>>> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.list_resources_streaming(tx, ServiceType::Lambda).await?;
        Ok(vec![])
    }

    async fn list_resources_streaming(
        &self,
        event_tx: mpsc::UnboundedSender<Event>,
        service_type: ServiceType,
    ) -> Result<()> {
        let mut total = 0usize;
        let send_batch = |batch: Vec<Box<dyn Resource>>, total: usize| {
            let _ = event_tx.send(Event::ResourcesPartiallyLoaded {
                service: service_type,
                resources: batch,
                progress: LoadProgress {
                    loaded_count: total,
                    total_count: None,
                    status_message: None,
                },
            });
        };

        // Phase 1: functions. A failure here is held back rather than sent as
        // `ResourceLoadError`, which would clear `loading` and drop the
        // Layers batches that follow — it only becomes fatal if layers fail too.
        let mut fn_err: Option<String> = None;
        let mut paginator = self.client.list_functions().into_paginator().send();
        while let Some(result) = paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .functions()
                        .iter()
                        .map(|f| Box::new(LambdaFunction::from_sdk(f)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    send_batch(batch, total);
                }
                Err(e) => {
                    fn_err = Some(format!(
                        "Failed to list Lambda functions: {}",
                        crate::error::sdk_error_message(&e)
                    ));
                    break;
                }
            }
        }

        // Phase 2: this account's layers (Layers tab). `ListLayers` returns
        // each layer with its latest version; older versions are a lazy
        // `ListLayerVersions` from the layer's Versions section.
        let mut layer_err: Option<String> = None;
        let mut paginator = self.client.list_layers().into_paginator().send();
        while let Some(result) = paginator.next().await {
            match result {
                Ok(page) => {
                    let batch: Vec<Box<dyn Resource>> = page
                        .layers()
                        .iter()
                        .map(|l| Box::new(LambdaLayer::from_sdk(l)) as Box<dyn Resource>)
                        .collect();
                    if batch.is_empty() {
                        continue;
                    }
                    total += batch.len();
                    send_batch(batch, total);
                }
                Err(e) => {
                    layer_err = Some(format!(
                        "layers unavailable: {}",
                        crate::error::sdk_error_message(&e)
                    ));
                    break;
                }
            }
        }

        // Phase 3: capacity providers (the tab after Layers). Most accounts
        // have none, and an older read policy denies the call, so a refusal
        // is silent and the tab's empty state names the permission. A call
        // that got no answer (throttled, 5xx, timeout) or a list cut short
        // after some rows *is* unusual, and warns.
        if fn_err.is_none() || layer_err.is_none() {
            let mut listed = 0usize;
            let mut paginator = self.client.list_capacity_providers().into_paginator().send();
            while let Some(result) = paginator.next().await {
                match result {
                    Ok(page) => {
                        let batch: Vec<Box<dyn Resource>> = page
                            .capacity_providers()
                            .iter()
                            .map(|p| Box::new(LambdaCapacityProvider::from_sdk(p)) as Box<dyn Resource>)
                            .collect();
                        if batch.is_empty() {
                            continue;
                        }
                        listed += batch.len();
                        total += batch.len();
                        send_batch(batch, total);
                    }
                    Err(e) => {
                        let what = if listed > 0 {
                            Some(format!("capacity providers cut short at {listed}"))
                        } else if is_unanswered(e.raw_response().map(|r| r.status().as_u16())) {
                            Some("capacity providers".to_string())
                        } else {
                            None
                        };
                        if let Some(what) = what {
                            let _ = event_tx.send(Event::ResourceLoadWarning {
                                service: service_type,
                                warning: format!("{what}: {}", crate::error::sdk_error_message(&e)),
                            });
                        }
                        break;
                    }
                }
            }
        }

        match (fn_err, layer_err) {
            (Some(error), Some(_)) => {
                let _ = event_tx.send(Event::ResourceLoadError { service: service_type, error });
                return Ok(());
            }
            (Some(warning), None) | (None, Some(warning)) => {
                let _ = event_tx.send(Event::ResourceLoadWarning { service: service_type, warning });
            }
            (None, None) => {}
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

// ── LambdaFunction ────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct LambdaFunction {
    pub function_name: String,
    pub function_arn: String,
    pub runtime: String,
    pub role: String,
    pub handler: String,
    pub code_size: i64,
    pub description: String,
    pub timeout: i32,
    pub memory_size: i32,
    pub last_modified: String,
    pub env_vars: HashMap<String, String>,
    pub vpc_id: Option<String>,
    pub subnet_ids: Vec<String>,
    pub security_group_ids: Vec<String>,
    pub layers: Vec<String>,
    /// CloudWatch Logs group the function writes to. Honours an explicit
    /// `LoggingConfig.LogGroup` override, else the default `/aws/lambda/<name>`.
    pub log_group: String,
    /// SQS queue / SNS topic ARN that async invocations land in after every
    /// retry fails. Comes back on `ListFunctions`, so it costs nothing.
    pub dead_letter_arn: Option<String>,
    /// Set when the function runs on Lambda Managed Instances.
    pub capacity_provider: Option<FunctionCapacityProvider>,
    pub tags: HashMap<String, String>,
}

/// The capacity provider a function is configured for. `ListFunctions`
/// describes `$LATEST`, and only published versions run on the instances, so
/// this is what the *next* published version gets.
#[derive(Debug, Clone)]
pub struct FunctionCapacityProvider {
    pub arn: String,
    /// Concurrent invocations per execution environment; `None` = Lambda picks.
    pub max_concurrency: Option<i32>,
    pub memory_gib_per_vcpu: Option<f64>,
}

impl LambdaFunction {
    pub fn from_sdk(f: &aws_sdk_lambda::types::FunctionConfiguration) -> Self {
        let env_vars: HashMap<String, String> = f
            .environment()
            .and_then(|e| e.variables())
            .cloned()
            .unwrap_or_default();

        let vpc_id = f
            .vpc_config()
            .and_then(|v| v.vpc_id())
            .map(|s| s.to_string());
        let subnet_ids: Vec<String> = f
            .vpc_config()
            .map(|v| v.subnet_ids().iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        let security_group_ids: Vec<String> = f
            .vpc_config()
            .map(|v| v.security_group_ids().iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();

        let layers: Vec<String> = f
            .layers()
            .iter()
            .filter_map(|l| l.arn().map(|s| s.to_string()))
            .collect();

        let function_name = f.function_name().unwrap_or("").to_string();
        let log_group = f
            .logging_config()
            .and_then(|l| l.log_group())
            .filter(|g| !g.is_empty())
            .map(|g| g.to_string())
            .unwrap_or_else(|| format!("/aws/lambda/{}", function_name));

        Self {
            function_name: f.function_name().unwrap_or("").to_string(),
            function_arn: f.function_arn().unwrap_or("").to_string(),
            runtime: f
                .runtime()
                .map(|r| r.as_str().to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            role: f.role().unwrap_or("").to_string(),
            handler: f.handler().unwrap_or("").to_string(),
            code_size: f.code_size(),
            description: f.description().unwrap_or("").to_string(),
            timeout: f.timeout().unwrap_or(0),
            memory_size: f.memory_size().unwrap_or(128),
            last_modified: f.last_modified().unwrap_or("").to_string(),
            env_vars,
            vpc_id,
            subnet_ids,
            security_group_ids,
            layers,
            log_group,
            dead_letter_arn: f
                .dead_letter_config()
                .and_then(|d| d.target_arn())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
            capacity_provider: f
                .capacity_provider_config()
                .and_then(|c| c.lambda_managed_instances_capacity_provider_config())
                .map(|c| FunctionCapacityProvider {
                    arn: c.capacity_provider_arn().to_string(),
                    max_concurrency: c.per_execution_environment_max_concurrency(),
                    memory_gib_per_vcpu: c.execution_environment_memory_gib_per_v_cpu(),
                }),
            tags: HashMap::new(),
        }
    }

    pub fn formatted_code_size(&self) -> String {
        let bytes = self.code_size;
        if bytes < 1024 {
            format!("{} B", bytes)
        } else if bytes < 1024 * 1024 {
            format!("{:.1} KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }
}

crate::sections! {
    pub enum LambdaDetailSection,
    pub static LAMBDA_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_lambda_overview_enter,
        Code "Code" => crate::app::App::trigger_lambda_code_load,
        Triggers "Triggers" => crate::app::App::trigger_lambda_triggers_load,
        Environment "Environment",
        Tags "Tags" => crate::app::App::trigger_lambda_code_load,
        Optimizer "Optimizer" => crate::app::App::trigger_optimizer_load,
        Access "Access" => crate::app::App::trigger_lambda_access_load,
    ]
}

impl Resource for LambdaFunction {
    /// The runtime; a container-image function has none ("unknown"), and
    /// keeps the plain id column. The id is the ARN, which the name already
    /// says, so it isn't repeated.
    fn list_summary(&self) -> Option<String> {
        (!self.runtime.is_empty() && self.runtime != "unknown").then(|| self.runtime.clone())
    }

    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| v.push((l.to_string(), x.to_string()));
        for x in &self.subnet_ids { r("Subnet", x); }
        if let Some(x) = &self.vpc_id { r("VPC", x); }
        r("Role", &self.role);
        for x in &self.layers { r("Layer", x); }
        r("Log Group", &self.log_group);
        if let Some(x) = &self.dead_letter_arn { r("Dead Letter Target", x); }
        if let Some(x) = &self.capacity_provider { r("Capacity Provider", &x.arn); }
        for (k, val) in &self.env_vars { r(&format!("Env {}", k), val); }
        v
    }

    fn security_group_ids(&self) -> Vec<String> {
        self.security_group_ids.clone()
    }

    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&LAMBDA_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws lambda get-function --function-name {}",
            crate::aws::resource::shell_quote(&self.function_name)
        ))
    }

    fn id(&self) -> &str {
        &self.function_arn
    }

    fn name(&self) -> &str {
        &self.function_name
    }

    fn resource_type(&self) -> &str {
        "Lambda Function"
    }

    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }

    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }

    fn search_text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.function_name,
            self.function_arn,
            self.runtime,
            self.handler,
        )
    }

    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Function Name".to_string(), self.function_name.clone()),
            ("Runtime".to_string(), self.runtime.clone()),
            ("Handler".to_string(), self.handler.clone()),
            ("Memory".to_string(), format!("{} MB", self.memory_size)),
            ("Timeout".to_string(), format!("{} s", self.timeout)),
            ("Code Size".to_string(), self.formatted_code_size()),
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
            "https://{}.console.aws.amazon.com/lambda/home?region={}#/functions/{}",
            region, region, self.function_name
        ))
    }
}

// ── LambdaLayer ───────────────────────────────────────────────────────────────

/// One row per layer (Layers tab), as `ListLayers` returns it: the layer plus
/// its latest version. Older versions load lazily (`ListLayerVersions`); who
/// uses a version is derived from the loaded functions' `layers` — there is
/// no API that lists a layer's consumers.
#[derive(Debug, Clone)]
pub struct LambdaLayer {
    pub name: String,
    /// The *unversioned* layer ARN (`…:layer:NAME`) — the row id.
    pub arn: String,
    pub latest_version: i64,
    pub latest_version_arn: String,
    pub description: String,
    pub created: String,
    pub runtimes: Vec<String>,
    pub architectures: Vec<String>,
    pub license: String,
    pub tags: HashMap<String, String>,
}

impl LambdaLayer {
    pub fn from_sdk(l: &aws_sdk_lambda::types::LayersListItem) -> Self {
        let v = l.latest_matching_version();
        Self {
            name: l.layer_name().unwrap_or("").to_string(),
            arn: l.layer_arn().unwrap_or("").to_string(),
            latest_version: v.map(|v| v.version()).unwrap_or(0),
            latest_version_arn: v
                .and_then(|v| v.layer_version_arn())
                .unwrap_or("")
                .to_string(),
            description: v.and_then(|v| v.description()).unwrap_or("").to_string(),
            created: v.and_then(|v| v.created_date()).unwrap_or("").to_string(),
            runtimes: v
                .map(|v| v.compatible_runtimes().iter().map(|r| r.as_str().to_string()).collect())
                .unwrap_or_default(),
            architectures: v
                .map(|v| {
                    v.compatible_architectures().iter().map(|a| a.as_str().to_string()).collect()
                })
                .unwrap_or_default(),
            license: v.and_then(|v| v.license_info()).unwrap_or("").to_string(),
            tags: HashMap::new(),
        }
    }
}

crate::sections! {
    pub enum LambdaLayerDetailSection,
    pub static LAMBDA_LAYER_SECTIONS = [
        Overview "Overview",
        Versions "Versions" => crate::app::App::trigger_lambda_layer_versions_load,
        UsedBy "Used By",
        Sharing "Sharing" => crate::app::App::trigger_lambda_layer_sharing_load,
    ]
}

impl Resource for LambdaLayer {
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&LAMBDA_LAYER_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws lambda list-layer-versions --layer-name {}",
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
        "Lambda Layer"
    }
    fn state(&self) -> ResourceState {
        ResourceState::stateless()
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!("{} {} {} {}", self.name, self.arn, self.description, self.runtimes.join(" "))
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Layer Name".to_string(), self.name.clone()),
            ("Latest Version".to_string(), self.latest_version.to_string()),
            ("Runtimes".to_string(), self.runtimes.join(", ")),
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
            "https://{}.console.aws.amazon.com/lambda/home?region={}#/layers/{}",
            region, region, self.name
        ))
    }
}

/// Whether a failed call got no real answer: throttled (429), a server error,
/// or no response at all (timeout, dropped connection). A refusal (403, 404)
/// or an operation the endpoint doesn't have (501) is an answer.
fn is_unanswered(status: Option<u16>) -> bool {
    status.is_none_or(|s| s == 429 || (s >= 500 && s != 501))
}

// ── LambdaCapacityProvider ────────────────────────────────────────────────────

/// A capacity provider: the VPC, instance and scaling settings for the EC2
/// instances Lambda runs functions on (Lambda Managed Instances).
/// `ListCapacityProviders` returns the same shape as `GetCapacityProvider`,
/// so only the function versions on it are a second call.
#[derive(Debug, Clone)]
pub struct LambdaCapacityProvider {
    pub name: String,
    pub arn: String,
    pub status: String,
    pub subnet_ids: Vec<String>,
    pub security_group_ids: Vec<String>,
    pub operator_role: String,
    pub architectures: Vec<String>,
    pub allowed_instance_types: Vec<String>,
    pub excluded_instance_types: Vec<String>,
    pub scaling_mode: String,
    pub max_vcpus: Option<i32>,
    /// `(metric, target)`: "Average CPU utilization", 70.0.
    pub scaling_policies: Vec<(String, f64)>,
    pub kms_key_arn: String,
    pub last_modified: String,
    pub propagate_tags_mode: String,
    /// Tags put on the instances, volumes and ENIs, sorted by key.
    pub propagated_tags: Vec<(String, String)>,
    pub log_group: String,
    pub system_log_level: String,
    pub tags: HashMap<String, String>,
}

impl LambdaCapacityProvider {
    pub fn from_sdk(p: &aws_sdk_lambda::types::CapacityProvider) -> Self {
        let arn = p.capacity_provider_arn().to_string();
        let name = arn.rsplit(':').next().unwrap_or(&arn).to_string();
        let vpc = p.vpc_config();
        let inst = p.instance_requirements();
        let scaling = p.capacity_provider_scaling_config();
        let logging = p.telemetry_config().and_then(|t| t.logging_config());
        let mut propagated_tags: Vec<(String, String)> = p
            .propagate_tags()
            .and_then(|t| t.explicit_tags())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        propagated_tags.sort();
        Self {
            status: p.state().as_str().to_string(),
            subnet_ids: vpc.map(|v| v.subnet_ids().to_vec()).unwrap_or_default(),
            security_group_ids: vpc.map(|v| v.security_group_ids().to_vec()).unwrap_or_default(),
            operator_role: p
                .permissions_config()
                .map(|c| c.capacity_provider_operator_role_arn().to_string())
                .unwrap_or_default(),
            architectures: inst
                .map(|i| i.architectures().iter().map(|a| a.as_str().to_string()).collect())
                .unwrap_or_default(),
            allowed_instance_types: inst.map(|i| i.allowed_instance_types().to_vec()).unwrap_or_default(),
            excluded_instance_types: inst.map(|i| i.excluded_instance_types().to_vec()).unwrap_or_default(),
            scaling_mode: scaling
                .and_then(|s| s.scaling_mode())
                .map(|m| m.as_str().to_string())
                .unwrap_or_default(),
            max_vcpus: scaling.and_then(|s| s.max_v_cpu_count()),
            scaling_policies: scaling
                .map(|s| {
                    s.scaling_policies()
                        .iter()
                        .map(|p| (scaling_metric_label(p.predefined_metric_type().as_str()), p.target_value()))
                        .collect()
                })
                .unwrap_or_default(),
            kms_key_arn: p.kms_key_arn().unwrap_or("").to_string(),
            last_modified: p.last_modified().unwrap_or("").to_string(),
            propagate_tags_mode: p
                .propagate_tags()
                .and_then(|t| t.mode())
                .map(|m| m.as_str().to_string())
                .unwrap_or_default(),
            propagated_tags,
            // Lambda's documented default when none is configured.
            log_group: logging
                .and_then(|l| l.log_group())
                .filter(|g| !g.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("/aws/lambda/capacity-provider/{name}")),
            system_log_level: logging
                .and_then(|l| l.system_log_level())
                .map(|l| l.as_str().to_string())
                .unwrap_or_default(),
            tags: HashMap::new(),
            name,
            arn,
        }
    }
}

/// `LambdaCapacityProviderAverageCPUUtilization` → `Average CPU utilization`.
/// A metric this doesn't know keeps its API name.
fn scaling_metric_label(metric: &str) -> String {
    match metric.strip_prefix("LambdaCapacityProviderAverage").and_then(|m| m.strip_suffix("Utilization")) {
        Some(what) if !what.is_empty() => format!("Average {what} utilization"),
        _ => metric.to_string(),
    }
}

crate::sections! {
    pub enum LambdaCapacityProviderDetailSection,
    pub static LAMBDA_CAPACITY_PROVIDER_SECTIONS = [
        Overview "Overview" => crate::app::App::trigger_lambda_capacity_provider_functions_load,
        Functions "Functions" => crate::app::App::trigger_lambda_capacity_provider_functions_load,
    ]
}

impl Resource for LambdaCapacityProvider {
    fn list_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if !self.architectures.is_empty() {
            parts.push(self.architectures.join("/"));
        }
        if let Some(n) = self.max_vcpus {
            parts.push(format!("max {n} vCPU"));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
    fn references(&self) -> Vec<(String, String)> {
        let mut v = sg_refs(self.security_group_ids());
        let mut r = |l: &str, x: &str| {
            if !x.is_empty() {
                v.push((l.to_string(), x.to_string()));
            }
        };
        for x in &self.subnet_ids {
            r("Subnet", x);
        }
        r("Operator Role", &self.operator_role);
        r("KMS Key", &self.kms_key_arn);
        r("Log Group", &self.log_group);
        v
    }
    fn security_group_ids(&self) -> Vec<String> {
        self.security_group_ids.clone()
    }
    fn detail_sections(&self) -> Option<&'static crate::sections::SectionDescriptor> {
        Some(&LAMBDA_CAPACITY_PROVIDER_SECTIONS)
    }
    fn cli_command(&self) -> Option<String> {
        Some(format!(
            "aws lambda get-capacity-provider --capacity-provider-name {}",
            crate::aws::resource::shell_quote(&self.name)
        ))
    }
    fn trail_lookup_keys(&self) -> Vec<String> {
        vec![self.arn.clone(), self.name.clone()]
    }
    fn id(&self) -> &str {
        &self.arn
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn resource_type(&self) -> &str {
        "Lambda Capacity Provider"
    }
    fn state(&self) -> ResourceState {
        match self.status.as_str() {
            "Active" => ResourceState::Running,
            "Pending" => ResourceState::Pending,
            "Failed" => ResourceState::Unavailable,
            "Deleting" => ResourceState::Deleting,
            other => ResourceState::Unknown(other.to_string()),
        }
    }
    fn state_label(&self) -> String {
        crate::aws::resource::native_state_label(&self.status, || self.state())
    }
    fn tags(&self) -> &HashMap<String, String> {
        &self.tags
    }
    fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.name,
            self.arn,
            self.status,
            self.architectures.join(" "),
            self.allowed_instance_types.join(" ")
        )
    }
    fn details(&self) -> Vec<(String, String)> {
        vec![
            ("Capacity Provider".to_string(), self.name.clone()),
            ("State".to_string(), self.status.clone()),
            ("Architectures".to_string(), self.architectures.join(", ")),
        ]
    }
    fn clone_box(&self) -> Box<dyn Resource> {
        Box::new(self.clone())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    /// The list page: AWS documents no per-provider console URL.
    fn console_url(&self, region: &str) -> Option<String> {
        Some(format!(
            "https://{region}.console.aws.amazon.com/lambda/home?region={region}#/capacity-providers"
        ))
    }
}

/// One function version on a capacity provider.
#[derive(Debug, Clone, PartialEq)]
pub struct CapacityProviderFunctionVersion {
    pub function: String,
    /// A version number or `$LATEST.PUBLISHED`; empty if the ARN had none.
    pub version: String,
    pub state: String,
}

impl CapacityProviderFunctionVersion {
    pub fn new(function_arn: &str, state: &str) -> Self {
        let tail = function_arn.split_once(":function:").map_or(function_arn, |(_, t)| t);
        let (function, version) = tail.split_once(':').unwrap_or((tail, ""));
        Self { function: function.to_string(), version: version.to_string(), state: state.to_string() }
    }
}

/// Every function version on a provider (AWS allows 100), by function name,
/// then newest version first with `$LATEST.PUBLISHED` on top.
pub async fn fetch_capacity_provider_functions(
    client: LambdaClient,
    provider_name: String,
) -> std::result::Result<Vec<CapacityProviderFunctionVersion>, String> {
    let mut out = Vec::new();
    let mut pages = client
        .list_function_versions_by_capacity_provider()
        .capacity_provider_name(provider_name)
        .into_paginator()
        .send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        out.extend(
            page.function_versions()
                .iter()
                .map(|f| CapacityProviderFunctionVersion::new(f.function_arn(), f.state().as_str())),
        );
    }
    sort_capacity_provider_functions(&mut out);
    Ok(out)
}

fn sort_capacity_provider_functions(v: &mut [CapacityProviderFunctionVersion]) {
    v.sort_by_cached_key(|f| {
        let n = f.version.parse::<u64>().unwrap_or(u64::MAX);
        (f.function.clone(), std::cmp::Reverse(n))
    });
}

/// One published version of a layer (Versions section).
#[derive(Debug, Clone)]
pub struct LambdaLayerVersion {
    pub version: i64,
    pub arn: String,
    pub description: String,
    pub created: String,
    pub runtimes: Vec<String>,
    pub architectures: Vec<String>,
    pub license: String,
}

/// Every version of a layer, newest first. `ListLayerVersions` pages are
/// walked to the end: a cut would hide exactly the old versions a function
/// may still be pinned to.
pub async fn fetch_lambda_layer_versions(
    client: LambdaClient,
    layer_name: String,
) -> std::result::Result<Vec<LambdaLayerVersion>, String> {
    let mut out = Vec::new();
    let mut pages = client.list_layer_versions().layer_name(&layer_name).into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| crate::error::sdk_error_message(&e))?;
        for v in page.layer_versions() {
            out.push(LambdaLayerVersion {
                version: v.version(),
                arn: v.layer_version_arn().unwrap_or("").to_string(),
                description: v.description().unwrap_or("").to_string(),
                created: v.created_date().unwrap_or("").to_string(),
                runtimes: v.compatible_runtimes().iter().map(|r| r.as_str().to_string()).collect(),
                architectures: v
                    .compatible_architectures()
                    .iter()
                    .map(|a| a.as_str().to_string())
                    .collect(),
                license: v.license_info().unwrap_or("").to_string(),
            });
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v.version));
    Ok(out)
}

/// Versions whose policy `fetch_lambda_layer_sharing` reads (one call each).
pub const MAX_LAYER_SHARING_VERSIONS: usize = 25;

/// Who one layer version is shared with (`GetLayerVersionPolicy`).
#[derive(Debug, Clone)]
pub struct LayerVersionSharing {
    pub version: i64,
    /// The policy document; `Ok(None)` = none, so only the owner may use it.
    pub policy: std::result::Result<Option<String>, String>,
}

/// A layer's Sharing section: the newest versions' policies.
#[derive(Debug, Clone, Default)]
pub struct LayerSharing {
    pub versions: Vec<LayerVersionSharing>,
    /// Older versions whose policy wasn't read.
    pub skipped: usize,
}

/// Permissions are per *version*, so this is a list then one call per
/// version, newest first and capped.
pub async fn fetch_lambda_layer_sharing(
    client: LambdaClient,
    layer_name: String,
) -> std::result::Result<LayerSharing, String> {
    let all = fetch_lambda_layer_versions(client.clone(), layer_name.clone()).await?;
    let skipped = all.len().saturating_sub(MAX_LAYER_SHARING_VERSIONS);
    let versions = futures::stream::iter(all.into_iter().take(MAX_LAYER_SHARING_VERSIONS))
        .map(|v| {
            let (client, layer_name) = (client.clone(), layer_name.clone());
            async move {
                let r = client
                    .get_layer_version_policy()
                    .layer_name(layer_name)
                    .version_number(v.version)
                    .send()
                    .await;
                let policy = match r {
                    Ok(r) => Ok(r.policy().map(str::to_string)),
                    // The version was just listed, so "not found" is its policy.
                    Err(e) if e.as_service_error().is_some_and(|e| e.is_resource_not_found_exception()) => Ok(None),
                    Err(e) => Err(crate::error::sdk_error_message(&e)),
                };
                LayerVersionSharing { version: v.version, policy }
            }
        })
        .buffered(4)
        .collect()
        .await;
    Ok(LayerSharing { versions, skipped })
}

/// Who a layer version's policy lets use it, one line per grantee: an
/// account id, an organization, or `⚠ everyone`. A condition other than the
/// organization's is quoted, so a grant never reads broader than it is.
pub fn layer_grantees(doc: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for st in policy_statements(doc) {
        if st["Effect"] != "Allow" {
            // Not something add-layer-version-permission writes: say it's there.
            out.push(format!("{} statement — {}", st["Effect"].as_str().unwrap_or("?"), st["Principal"]));
            continue;
        }
        let mut orgs = Vec::new();
        let mut other = Vec::new();
        for (op, keys) in st["Condition"].as_object().into_iter().flatten() {
            for (key, v) in keys.as_object().into_iter().flatten() {
                let vals = json_strings(v);
                if op == "StringEquals" && key.eq_ignore_ascii_case("aws:PrincipalOrgID") {
                    orgs.extend(vals);
                } else {
                    other.push(format!("{op} {key} {}", vals.join(", ")));
                }
            }
        }
        let who: Vec<String> = if any_principal(&st) {
            if !orgs.is_empty() {
                vec![format!("organization {}", orgs.join(", "))]
            } else if other.is_empty() {
                vec!["⚠ everyone — any AWS account".to_string()]
            } else {
                vec!["any AWS account".to_string()]
            }
        } else {
            let org = if orgs.is_empty() { String::new() } else { format!(" in organization {}", orgs.join(", ")) };
            principal_names(&st).into_iter().map(|p| format!("{p}{org}")).collect()
        };
        let cond = if other.is_empty() { String::new() } else { format!(" — only when {}", other.join(" and ")) };
        out.extend(who.into_iter().map(|w| format!("{w}{cond}")));
    }
    out.dedup();
    out
}

/// This Region's Lambda limits and usage (`GetAccountSettings`).
#[derive(Debug, Clone, Default)]
pub struct LambdaAccountSettings {
    pub concurrency: Option<i32>,
    /// What's left for functions with no reserved concurrency.
    pub unreserved: Option<i32>,
    pub code_limit: Option<i64>,
    pub code_used: Option<i64>,
}

pub async fn fetch_lambda_account_settings(
    client: LambdaClient,
) -> std::result::Result<LambdaAccountSettings, String> {
    let r = client.get_account_settings().send().await.map_err(|e| crate::error::sdk_error_message(&e))?;
    let limit = r.account_limit();
    Ok(LambdaAccountSettings {
        concurrency: limit.map(|l| l.concurrent_executions()),
        unreserved: limit.and_then(|l| l.unreserved_concurrent_executions()),
        code_limit: limit.map(|l| l.total_code_size()),
        code_used: r.account_usage().map(|u| u.total_code_size()),
    })
}

/// Split a layer *version* ARN (`arn:…:ACCOUNT:layer:NAME:VERSION`) into the
/// unversioned layer ARN, the owning account and the version. `None` for
/// anything that isn't a versioned layer ARN.
pub fn split_layer_version_arn(arn: &str) -> Option<(&str, &str, i64)> {
    let parts: Vec<&str> = arn.split(':').collect();
    if parts.len() != 8 || parts[0] != "arn" || parts[2] != "lambda" || parts[5] != "layer" {
        return None;
    }
    let version = parts[7].parse().ok()?;
    let cut = arn.len() - parts[7].len() - 1;
    Some((&arn[..cut], parts[4], version))
}

/// The account a Lambda ARN belongs to (5th field).
pub fn arn_account(arn: &str) -> Option<&str> {
    arn.split(':').nth(4).filter(|a| !a.is_empty())
}

/// Function pane, Config section: a `  Layer N` row whose layer lives in the
/// function's own account → that layer on the Layers tab. A layer shared from
/// another account (AWS-managed, a vendor's) isn't in `ListLayers`, so it
/// gets no jump. Label-keyed — `lambda_config_lines` writes the rows.
pub fn function_layer_row_target(
    function_arn: &str,
    key: &str,
    value: &str,
) -> Option<crate::app::JumpTarget> {
    if !key.starts_with("  Layer ") {
        return None;
    }
    let (layer_arn, account, _) = split_layer_version_arn(value.trim())?;
    (Some(account) == arn_account(function_arn)).then(|| crate::app::JumpTarget {
        service: ServiceType::Lambda,
        view: crate::app::JumpView::Lambda(crate::app::LambdaView::Layers),
        id: layer_arn.to_string(),
    })
}

/// Loaded functions using `layer_arn`, grouped by the version they pin:
/// `(version, [(function name, function ARN)])`, newest version first.
pub fn layer_usage<'a>(
    layer_arn: &str,
    functions: &[&'a LambdaFunction],
) -> Vec<(i64, Vec<&'a LambdaFunction>)> {
    let mut by_version: std::collections::BTreeMap<i64, Vec<&'a LambdaFunction>> =
        std::collections::BTreeMap::new();
    for f in functions {
        for l in &f.layers {
            if let Some((arn, _, v)) = split_layer_version_arn(l) {
                if arn == layer_arn {
                    by_version.entry(v).or_default().push(*f);
                }
            }
        }
    }
    by_version.into_iter().rev().collect()
}

// ── Lambda event source mappings (Triggers section) ───────────────────────────

/// One event source mapping from `ListEventSourceMappings` — the poll-based
/// triggers (SQS / Kinesis / DynamoDB Streams / Kafka / MQ / DocumentDB).
#[derive(Debug, Clone)]
pub struct LambdaEsmInfo {
    pub uuid: String,
    /// Absent for self-managed Kafka sources (endpoints live in `topics`).
    pub event_source_arn: Option<String>,
    pub state: String,
    pub state_transition_reason: Option<String>,
    pub last_processing_result: Option<String>,
    pub last_modified: Option<String>,
    pub batch_size: Option<i32>,
    pub max_batching_window_secs: Option<i32>,
    pub starting_position: Option<String>,
    pub maximum_retry_attempts: Option<i32>,
    pub maximum_record_age_secs: Option<i32>,
    pub bisect_batch_on_error: Option<bool>,
    pub parallelization_factor: Option<i32>,
    pub max_concurrency: Option<i32>,
    pub on_failure_destination: Option<String>,
    pub filter_patterns: Vec<String>,
    /// Kafka topics (MSK / self-managed) or MQ queues, whichever the source uses.
    pub topics: Vec<String>,
    pub queues: Vec<String>,
    pub report_batch_item_failures: bool,
}

impl LambdaEsmInfo {
    pub fn from_sdk(m: &aws_sdk_lambda::types::EventSourceMappingConfiguration) -> Self {
        Self {
            uuid: m.uuid().unwrap_or("").to_string(),
            event_source_arn: m.event_source_arn().map(|s| s.to_string()),
            state: m.state().unwrap_or("Unknown").to_string(),
            state_transition_reason: m.state_transition_reason().map(|s| s.to_string()),
            last_processing_result: m.last_processing_result().map(|s| s.to_string()),
            last_modified: m.last_modified().map(|d| {
                d.fmt(aws_smithy_types::date_time::Format::DateTime)
                    .unwrap_or_default()
            }),
            batch_size: m.batch_size(),
            max_batching_window_secs: m.maximum_batching_window_in_seconds(),
            starting_position: m.starting_position().map(|p| p.as_str().to_string()),
            maximum_retry_attempts: m.maximum_retry_attempts(),
            maximum_record_age_secs: m.maximum_record_age_in_seconds(),
            bisect_batch_on_error: m.bisect_batch_on_function_error(),
            parallelization_factor: m.parallelization_factor(),
            max_concurrency: m.scaling_config().and_then(|s| s.maximum_concurrency()),
            on_failure_destination: m
                .destination_config()
                .and_then(|d| d.on_failure())
                .and_then(|f| f.destination())
                .map(|s| s.to_string()),
            filter_patterns: m
                .filter_criteria()
                .map(|c| {
                    c.filters()
                        .iter()
                        .filter_map(|f| f.pattern().map(|p| p.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            topics: m.topics().to_vec(),
            queues: m.queues().to_vec(),
            report_batch_item_failures: m
                .function_response_types()
                .iter()
                .any(|t| t.as_str() == "ReportBatchItemFailures"),
        }
    }

    /// Human label for the source service, derived from the ARN's service
    /// segment (`arn:aws:<service>:…`); self-managed Kafka has no ARN.
    pub fn source_label(&self) -> &'static str {
        let Some(arn) = &self.event_source_arn else {
            return "Self-managed Kafka";
        };
        match arn.split(':').nth(2) {
            Some("sqs") => "SQS",
            Some("kinesis") => "Kinesis",
            Some("dynamodb") => "DynamoDB Streams",
            Some("kafka") => "MSK",
            Some("mq") => "Amazon MQ",
            Some("docdb") | Some("rds") => "DocumentDB",
            _ => "Event source",
        }
    }

    /// Whether the mapping is actively polling. Disabled / Disabling and the
    /// transitional Create/Update states all mean "not (reliably) draining".
    pub fn is_enabled(&self) -> bool {
        self.state.eq_ignore_ascii_case("Enabled")
    }
}

/// `ListEventSourceMappings` for one function (lazy Triggers section).
pub async fn fetch_lambda_esms(
    client: LambdaClient,
    function_name: String,
) -> Result<Vec<LambdaEsmInfo>> {
    let mut out = Vec::new();
    let mut paginator = client
        .list_event_source_mappings()
        .function_name(&function_name)
        .into_paginator()
        .send();
    while let Some(page) = paginator.next().await {
        let page = page?;
        out.extend(page.event_source_mappings().iter().map(LambdaEsmInfo::from_sdk));
    }
    Ok(out)
}

/// Defensive cap on the reverse EventBridge lookup below — in practice a
/// function is targeted by a handful of rules at most.
const MAX_LAMBDA_EB_RULES: usize = 25;

/// EventBridge rules that invoke this function (the push side of Triggers,
/// alongside the poll-based `fetch_lambda_esms` above). `ListTargetsByRule`
/// only answers "what does this rule target", not the reverse, so a naive
/// lookup would mean `ListRules` + `ListTargetsByRule` for every rule in the
/// account. Instead this uses `ListRuleNamesByTarget`, which is server-side
/// filtered by target ARN — one call per event bus (buses are few) rather
/// than one per rule, then a `DescribeRule` per match to get state/schedule/
/// pattern for display.
pub async fn fetch_lambda_eventbridge_rules(
    eb_client: aws_sdk_eventbridge::Client,
    function_arn: String,
) -> Result<Vec<crate::aws::services::eventbridge::EbRule>> {
    use crate::aws::services::eventbridge::EbRule;

    let mut buses: Vec<String> = Vec::new();
    let mut bus_token: Option<String> = None;
    loop {
        let mut req = eb_client.list_event_buses();
        if let Some(t) = &bus_token {
            req = req.next_token(t);
        }
        let page = req.send().await?;
        buses.extend(page.event_buses().iter().filter_map(|b| b.name().map(|s| s.to_string())));
        bus_token = crate::aws::pagination::next_page_token(page.next_token(), &bus_token);
        if bus_token.is_none() {
            break;
        }
    }

    let mut matches: Vec<(String, String)> = Vec::new(); // (bus, rule_name)
    'buses: for bus in &buses {
        let mut token: Option<String> = None;
        loop {
            let mut req = eb_client
                .list_rule_names_by_target()
                .target_arn(&function_arn)
                .event_bus_name(bus);
            if let Some(t) = &token {
                req = req.next_token(t);
            }
            let page = req.send().await?;
            for name in page.rule_names() {
                matches.push((bus.clone(), name.clone()));
                if matches.len() >= MAX_LAMBDA_EB_RULES {
                    break 'buses;
                }
            }
            token = crate::aws::pagination::next_page_token(page.next_token(), &token);
            if token.is_none() {
                break;
            }
        }
    }

    let describe_futs = matches.into_iter().map(|(bus, name)| {
        let client = eb_client.clone();
        async move {
            client
                .describe_rule()
                .name(&name)
                .event_bus_name(&bus)
                .send()
                .await
                .ok()
                .map(|out| EbRule::from_describe(&bus, &out))
        }
    });
    Ok(futures::future::join_all(describe_futs)
        .await
        .into_iter()
        .flatten()
        .collect())
}

// ── Lambda code (GetFunction + package download) ──────────────────────────────

/// One provisioned-concurrency allocation (per alias / version qualifier).
#[derive(Debug, Clone)]
pub struct LambdaProvisionedConcurrency {
    /// The alias or version the allocation is attached to — provisioned
    /// concurrency can never target `$LATEST`, so this is always a qualifier.
    pub qualifier: String,
    pub requested: Option<i32>,
    pub available: Option<i32>,
    pub allocated: Option<i32>,
    pub status: String,
    pub status_reason: Option<String>,
}

/// Concurrency limits + async-invoke handling (lazy, Config section). Three
/// calls bundled into one fetch because they answer one question between them:
/// "why is this function throttling, and where do failed events end up".
#[derive(Debug, Clone, Default)]
pub struct LambdaConcurrency {
    /// `None` = no reserved limit (draws from the account pool). `Some(0)` is
    /// very much not the same thing — it throttles every invocation.
    pub reserved: Option<i32>,
    pub provisioned: Vec<LambdaProvisionedConcurrency>,
    /// Async-invoke config (`GetFunctionEventInvokeConfig`). Absent when the
    /// function has never had one set, which is the common case.
    pub on_success: Option<String>,
    pub on_failure: Option<String>,
    pub max_retry_attempts: Option<i32>,
    pub max_event_age_secs: Option<i32>,
    pub has_event_invoke_config: bool,
    /// Per-call failures, kept rather than surfaced as a whole-section error:
    /// the three calls are independent and a denial on one shouldn't blank the
    /// other two.
    pub warnings: Vec<String>,
}

/// Reserved + provisioned concurrency and the async-invoke destination config.
/// Every call is individually best-effort — see `LambdaConcurrency::warnings`.
pub async fn fetch_lambda_concurrency(
    client: LambdaClient,
    function_name: String,
) -> Result<LambdaConcurrency> {
    let mut out = LambdaConcurrency::default();

    match client
        .get_function_concurrency()
        .function_name(&function_name)
        .send()
        .await
    {
        Ok(resp) => out.reserved = resp.reserved_concurrent_executions(),
        Err(e) => out
            .warnings
            .push(format!("reserved concurrency: {}", crate::error::sdk_error_message(&e))),
    }

    let mut pages = client
        .list_provisioned_concurrency_configs()
        .function_name(&function_name)
        .into_paginator()
        .send();
    loop {
        match pages.try_next().await {
            Ok(Some(page)) => {
                for c in page.provisioned_concurrency_configs() {
                    // The qualifier is only recoverable from the tail of the
                    // returned ARN — the list item carries no separate field.
                    let qualifier = c
                        .function_arn()
                        .and_then(|a| a.rsplit(':').next())
                        .unwrap_or("—")
                        .to_string();
                    out.provisioned.push(LambdaProvisionedConcurrency {
                        qualifier,
                        requested: c.requested_provisioned_concurrent_executions(),
                        available: c.available_provisioned_concurrent_executions(),
                        allocated: c.allocated_provisioned_concurrent_executions(),
                        status: c
                            .status()
                            .map(|s| s.as_str().to_string())
                            .unwrap_or_else(|| "—".to_string()),
                        status_reason: c.status_reason().map(|s| s.to_string()),
                    });
                }
            }
            Ok(None) => break,
            Err(e) => {
                out.warnings.push(format!(
                    "provisioned concurrency: {}",
                    crate::error::sdk_error_message(&e)
                ));
                break;
            }
        }
    }

    // A function with no async-invoke config returns ResourceNotFound. That is
    // the default state, not a problem — leave the section quiet.
    match client
        .get_function_event_invoke_config()
        .function_name(&function_name)
        .send()
        .await
    {
        Ok(resp) => {
            out.has_event_invoke_config = true;
            out.max_retry_attempts = resp.maximum_retry_attempts();
            out.max_event_age_secs = resp.maximum_event_age_in_seconds();
            if let Some(dest) = resp.destination_config() {
                out.on_success = dest
                    .on_success()
                    .and_then(|d| d.destination())
                    .map(|s| s.to_string());
                out.on_failure = dest
                    .on_failure()
                    .and_then(|d| d.destination())
                    .map(|s| s.to_string());
            }
        }
        Err(e) => {
            let msg = crate::error::sdk_error_message(&e);
            if !msg.contains("ResourceNotFound") && !msg.contains("does not have an EventInvokeConfig")
            {
                out.warnings.push(format!("async invoke config: {msg}"));
            }
        }
    }

    Ok(out)
}

/// Code-package metadata from `GetFunction` (lazy detail section).
#[derive(Debug, Clone)]
pub struct LambdaCodeInfo {
    /// `State` / `LastUpdateStatus` (+ reasons) — **only** `GetFunction`
    /// returns these; `ListFunctions` omits them, which is why the list row is
    /// stateless and the pane shows them here.
    pub state: Option<String>,
    pub state_reason: Option<String>,
    pub last_update_status: Option<String>,
    pub last_update_status_reason: Option<String>,
    pub package_type: String, // "Zip" | "Image"
    pub repository_type: Option<String>,
    pub code_location: Option<String>, // presigned URL (Zip packages)
    pub image_uri: Option<String>,     // ECR image (Image packages)
    pub code_sha256: Option<String>,
    pub runtime: String,
    pub handler: String,
    pub code_size: i64,
    /// The layer version ARNs this version of the function uses — read from
    /// `GetFunction`, not the list row, so a qualifier's own layers are used.
    pub layers: Vec<String>,
    /// `GetFunction` is the only place Lambda hands back tags —
    /// `ListFunctions` has none — so the Tags section and the ownership
    /// ribbon both read them from here.
    pub tags: HashMap<String, String>,
}

impl LambdaCodeInfo {
    /// Zip-packaged functions have a downloadable deployment package; container
    /// (Image) functions don't.
    pub fn is_zip(&self) -> bool {
        self.package_type.eq_ignore_ascii_case("Zip")
    }
}

/// `GetFunction` → code-package metadata (incl. the presigned download URL).
/// `qualifier` picks a version or alias; `None` is `$LATEST`.
pub async fn fetch_lambda_code(
    client: LambdaClient,
    function_name: String,
    qualifier: Option<String>,
) -> Result<LambdaCodeInfo> {
    let resp = client
        .get_function()
        .function_name(&function_name)
        .set_qualifier(qualifier)
        .send()
        .await?;

    let code = resp.code();
    let config = resp.configuration();

    Ok(LambdaCodeInfo {
        state: config.and_then(|c| c.state()).map(|v| v.as_str().to_string()),
        state_reason: config.and_then(|c| c.state_reason()).map(|v| v.to_string()),
        last_update_status: config
            .and_then(|c| c.last_update_status())
            .map(|v| v.as_str().to_string()),
        last_update_status_reason: config
            .and_then(|c| c.last_update_status_reason())
            .map(|v| v.to_string()),
        package_type: config
            .and_then(|c| c.package_type())
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| "Zip".to_string()),
        repository_type: code.and_then(|c| c.repository_type()).map(|s| s.to_string()),
        code_location: code.and_then(|c| c.location()).map(|s| s.to_string()),
        image_uri: code.and_then(|c| c.image_uri()).map(|s| s.to_string()),
        code_sha256: config.and_then(|c| c.code_sha256()).map(|s| s.to_string()),
        runtime: config
            .and_then(|c| c.runtime())
            .map(|r| r.as_str().to_string())
            .unwrap_or_else(|| "—".to_string()),
        handler: config.and_then(|c| c.handler()).unwrap_or("").to_string(),
        code_size: config.map(|c| c.code_size()).unwrap_or(0),
        layers: config
            .map(|c| c.layers().iter().filter_map(|l| l.arn().map(str::to_string)).collect())
            .unwrap_or_default(),
        tags: resp.tags().cloned().unwrap_or_default(),
    })
}

/// A version or alias the `d` download menu offers besides `$LATEST`.
#[derive(Debug, Clone, PartialEq)]
pub struct LambdaQualifier {
    /// What `GetFunction`'s `Qualifier` takes: an alias name or a version.
    pub qualifier: String,
    /// What the menu shows: `live → v42`, `v42 · 2026-11-30 · hotfix`.
    pub label: String,
}

/// Aliases (by name) then published versions (newest first) — the choices
/// the download menu cycles through after `$LATEST`. A failure on one list
/// keeps the other; only both failing is an error.
pub async fn fetch_lambda_qualifiers(
    client: LambdaClient,
    function_name: String,
) -> Result<Vec<LambdaQualifier>> {
    let mut aliases = Vec::new();
    let mut pages = client.list_aliases().function_name(&function_name).into_paginator().send();
    let alias_err = loop {
        match pages.try_next().await {
            Ok(Some(page)) => {
                for a in page.aliases() {
                    let Some(name) = a.name() else { continue };
                    let target = a.function_version().unwrap_or("?");
                    aliases.push(LambdaQualifier {
                        qualifier: name.to_string(),
                        label: format!("{name} → v{target}"),
                    });
                }
            }
            Ok(None) => break None,
            Err(e) => break Some(e),
        }
    };
    aliases.sort_by(|a, b| a.qualifier.cmp(&b.qualifier));

    let mut versions: Vec<(u64, LambdaQualifier)> = Vec::new();
    let mut pages = client
        .list_versions_by_function()
        .function_name(&function_name)
        .into_paginator()
        .send();
    let version_err = loop {
        match pages.try_next().await {
            Ok(Some(page)) => {
                for v in page.versions() {
                    let Some(n) = v.version().and_then(|n| n.parse::<u64>().ok()) else {
                        continue; // `$LATEST` — the menu always offers it
                    };
                    versions.push((n, LambdaQualifier { qualifier: n.to_string(), label: version_label(n, v) }));
                }
            }
            Ok(None) => break None,
            Err(e) => break Some(e),
        }
    };
    versions.sort_by_key(|v| std::cmp::Reverse(v.0));

    if let (Some(e), Some(_)) = (alias_err, &version_err) {
        return Err(e.into());
    }
    aliases.extend(versions.into_iter().map(|(_, q)| q));
    Ok(aliases)
}

/// `v42 · 2026-11-30 · hotfix for #12`: number, publish date, description.
fn version_label(n: u64, v: &aws_sdk_lambda::types::FunctionConfiguration) -> String {
    let mut label = format!("v{n}");
    if let Some(date) = v.last_modified().and_then(|d| d.get(..10)) {
        label.push_str(&format!(" · {date}"));
    }
    if let Some(d) = v.description().filter(|d| !d.is_empty()) {
        label.push_str(&format!(" · {d}"));
    }
    label
}

/// What `d` does with the package once it's downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LambdaDownloadKind {
    /// Unzip it and copy the folder's path.
    Extract,
    /// Unzip it, and each layer the function uses into
    /// `<name>.layers/<layer>-v<n>/` beside it (functions only).
    ExtractWithLayers,
    /// Unzip it and open the handler file (else the folder) in `$EDITOR`.
    ExtractAndOpen,
    /// Keep the `.zip` as downloaded, nothing unzipped.
    ZipOnly,
}

/// A finished download. `path` is what the user asked for: the extracted
/// folder, or the `.zip` for [`LambdaDownloadKind::ZipOnly`].
#[derive(Debug, Clone)]
pub struct LambdaDownloaded {
    pub path: std::path::PathBuf,
    /// Files unzipped (0 for a zip-only download).
    pub files: usize,
    /// The package's size in bytes.
    pub bytes: usize,
    /// What `$EDITOR` should open (`ExtractAndOpen` only): the handler's
    /// source file when it's in the package, else the folder.
    pub open: Option<std::path::PathBuf>,
    /// `ExtractWithLayers`: layers unzipped, and the ones that couldn't be
    /// (`name vN: reason` — another account's layer can deny it).
    pub layers: usize,
    pub layer_errors: Vec<String>,
}

/// The file a handler string names, when the package has it: `index.handler`
/// → `index.js`/`.mjs`/…, `src/app.handler` → `src/app.*`, Python's dotted
/// `pkg.mod.handler` → `pkg/mod.py`. Java, .NET and custom runtimes
/// (`com.x.Handler::handle`, `bootstrap`) name no source file: `None`.
pub fn handler_file(dir: &std::path::Path, handler: &str) -> Option<std::path::PathBuf> {
    const EXTS: [&str; 7] = ["js", "mjs", "cjs", "ts", "py", "rb", "ps1"];
    let mut stems: Vec<String> = Vec::new();
    if !handler.contains("::") {
        if let Some((module, _)) = handler.rsplit_once('.') {
            stems.push(module.to_string());
            stems.push(module.replace('.', "/"));
        }
    }
    // Ruby: `function.Module::Class.method` names its file before the first dot.
    if let Some((first, _)) = handler.split_once('.') {
        stems.push(first.to_string());
    }
    stems.dedup();
    stems
        .iter()
        .filter(|s| !s.is_empty() && !s.split('/').any(|part| part == ".." || part.is_empty()))
        .flat_map(|s| EXTS.iter().map(move |e| dir.join(format!("{s}.{e}"))))
        .find(|p| p.is_file())
}

/// The name one download gets inside the function's folder:
/// `20261202-101500-LATEST`, `…-live`, `…-42`. Timestamp first so a listing
/// sorts oldest to newest whatever the qualifier.
pub fn download_name(stamp: &str, qualifier: Option<&str>) -> String {
    let q: String = qualifier
        .unwrap_or("LATEST")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    format!("{stamp}-{q}")
}

/// Download the function's deployment package (presigned URL from a *fresh*
/// `GetFunction`, so it can't have expired) into `fn_dir` as
/// `<name>.zip`, and — unless `kind` is zip-only — unzip it into `<name>/`
/// beside it and point `fn_dir/latest` at that folder.
pub async fn download_lambda_code(
    client: LambdaClient,
    function_name: String,
    qualifier: Option<String>,
    fn_dir: std::path::PathBuf,
    name: String,
    kind: LambdaDownloadKind,
) -> Result<LambdaDownloaded> {
    let info = fetch_lambda_code(client.clone(), function_name, qualifier).await?;
    if !info.is_zip() {
        return Err(crate::error::Error::AwsSdk(
            "Container-image function — no zip package to download".to_string(),
        ));
    }
    let url = info.code_location.ok_or_else(|| {
        crate::error::Error::AwsSdk("GetFunction returned no code location".to_string())
    })?;
    let handler = info.handler;
    let mut done = unpack_blocking(url, fn_dir.clone(), name.clone(), kind, Some(handler)).await?;

    if kind == LambdaDownloadKind::ExtractWithLayers {
        let layers_dir = fn_dir.join(format!("{name}.layers"));
        for arn in &info.layers {
            let label = layer_label(arn);
            match fetch_layer_content_url(client.clone(), arn.clone()).await {
                Ok(url) => {
                    match unpack_blocking(url, layers_dir.clone(), label.clone(), LambdaDownloadKind::Extract, None)
                        .await
                    {
                        Ok(_) => done.layers += 1,
                        Err(e) => done.layer_errors.push(format!("{label}: {}", e.message())),
                    }
                }
                Err(e) => done.layer_errors.push(format!("{label}: {}", e.message())),
            }
        }
        // The layer folders have zips beside them (unpack keeps one) and a
        // `latest` link of their own: neither means anything there.
        if let Ok(entries) = std::fs::read_dir(&layers_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "zip") || p.file_name().is_some_and(|n| n == "latest") {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
    Ok(done)
}

/// `utils-v7` for `arn:…:layer:utils:7` — a layer version's folder name.
pub fn layer_label(version_arn: &str) -> String {
    match split_layer_version_arn(version_arn) {
        Some((layer_arn, _, v)) => {
            let name = layer_arn.rsplit(':').next().unwrap_or("layer");
            format!("{name}-v{v}")
        }
        None => version_arn.rsplit(':').next().unwrap_or("layer").to_string(),
    }
}

/// A layer version's presigned content URL (`GetLayerVersionByArn`, IAM
/// `lambda:GetLayerVersion`), fetched fresh so it can't have expired.
pub async fn fetch_layer_content_url(client: LambdaClient, version_arn: String) -> Result<String> {
    let resp = client.get_layer_version_by_arn().arn(&version_arn).send().await?;
    resp.content()
        .and_then(|c| c.location())
        .map(str::to_string)
        .ok_or_else(|| crate::error::Error::AwsSdk("GetLayerVersion returned no content location".to_string()))
}

/// Download one layer version into `dir` as `<name>.zip`, unzipped into
/// `<name>/` unless zip-only — the function download's shape, minus the
/// handler.
pub async fn download_lambda_layer(
    client: LambdaClient,
    version_arn: String,
    dir: std::path::PathBuf,
    name: String,
    kind: LambdaDownloadKind,
) -> Result<LambdaDownloaded> {
    let url = fetch_layer_content_url(client, version_arn).await?;
    unpack_blocking(url, dir, name, kind, None).await
}

/// Fetch `url` and write `<dir>/<name>.zip`; unless `kind` is zip-only, unzip
/// it into `<dir>/<name>/` (zip-slip-safe) and point `<dir>/latest` there.
/// `handler` picks the file `ExtractAndOpen` opens (else the folder).
async fn unpack_blocking(
    url: String,
    dir: std::path::PathBuf,
    name: String,
    kind: LambdaDownloadKind,
    handler: Option<String>,
) -> Result<LambdaDownloaded> {
    // Network download + unzip are blocking — keep them off the async runtime.
    tokio::task::spawn_blocking(move || -> std::io::Result<LambdaDownloaded> {
        use std::io::Read;
        let io_err = |e: String| std::io::Error::other(e);

        // Pull the whole package into memory (Lambda caps a package at 250 MB
        // unzipped, so the zip is smaller still — usually far smaller).
        let resp = ureq::get(&url).call().map_err(|e| io_err(e.to_string()))?;
        let mut bytes: Vec<u8> = Vec::new();
        resp.into_body().into_reader().read_to_end(&mut bytes)?;

        std::fs::create_dir_all(&dir)?;
        let zip_path = dir.join(format!("{name}.zip"));
        std::fs::write(&zip_path, &bytes)?;
        let size = bytes.len();
        let mut done = LambdaDownloaded {
            path: zip_path,
            files: 0,
            bytes: size,
            open: None,
            layers: 0,
            layer_errors: Vec::new(),
        };
        if kind == LambdaDownloadKind::ZipOnly {
            return Ok(done);
        }

        let dest = dir.join(&name);
        std::fs::create_dir_all(&dest)?;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| io_err(e.to_string()))?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| io_err(e.to_string()))?;
            // `enclosed_name` rejects absolute / `..` paths (zip-slip safe).
            let outpath = match entry.enclosed_name() {
                Some(p) => dest.join(p),
                None => continue,
            };
            if entry.is_dir() {
                std::fs::create_dir_all(&outpath)?;
            } else {
                if let Some(parent) = outpath.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut outfile = std::fs::File::create(&outpath)?;
                std::io::copy(&mut entry, &mut outfile)?;
                done.files += 1;
            }
        }
        point_latest_at(&dir, &name);
        if kind == LambdaDownloadKind::ExtractAndOpen {
            let file = handler.as_deref().and_then(|h| handler_file(&dest, h));
            done.open = Some(file.unwrap_or_else(|| dest.clone()));
        }
        done.path = dest;
        Ok(done)
    })
    .await
    .map_err(|e| crate::error::Error::AwsSdk(format!("download task failed: {e}")))?
    .map_err(crate::error::Error::from)
}

/// `fn_dir/latest` → the newest extracted download (a relative symlink, so
/// the folder can move). Best-effort: a failure leaves the download itself
/// fine, and platforms without symlinks just don't get the link.
fn point_latest_at(fn_dir: &std::path::Path, name: &str) {
    let link = fn_dir.join("latest");
    // Only ever replace our own link — never a real file or folder someone
    // put there.
    if std::fs::symlink_metadata(&link).is_ok_and(|m| !m.file_type().is_symlink()) {
        return;
    }
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(name, &link);
    #[cfg(not(unix))]
    let _ = name;
}

#[cfg(test)]
mod download_tests {
    use super::*;

    #[test]
    fn handler_file_finds_each_runtime_shape() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for f in ["index.mjs", "src/app.js", "pkg/mod.py", "lambda_function.rb"] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
        }
        let found = |h: &str| handler_file(d, h).map(|p| p.strip_prefix(d).unwrap().to_string_lossy().into_owned());
        assert_eq!(found("index.handler").as_deref(), Some("index.mjs"));
        assert_eq!(found("src/app.handler").as_deref(), Some("src/app.js"));
        assert_eq!(found("pkg.mod.handler").as_deref(), Some("pkg/mod.py"));
        assert_eq!(found("lambda_function.LambdaFunctions::Handler.process").as_deref(), Some("lambda_function.rb"));
        // Java, custom runtimes and anything reaching outside: no file.
        assert_eq!(found("com.example.Handler::handleRequest"), None);
        assert_eq!(found("bootstrap"), None);
        assert_eq!(found("../../etc/passwd.handler"), None);
    }

    #[test]
    fn layer_folders_are_named_by_layer_and_version() {
        assert_eq!(layer_label("arn:aws:lambda:us-east-1:464622532012:layer:Datadog-Extension:65"), "Datadog-Extension-v65");
    }

    #[test]
    fn download_names_sort_by_time_and_stay_path_safe() {
        assert_eq!(download_name("20261202-101500", None), "20261202-101500-LATEST");
        assert_eq!(download_name("20261202-101500", Some("live")), "20261202-101500-live");
        assert_eq!(download_name("20261202-101500", Some("../x")), "20261202-101500-___x");
    }

    #[cfg(unix)]
    #[test]
    fn latest_moves_to_the_newest_download_but_never_replaces_a_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        point_latest_at(d, "a");
        point_latest_at(d, "b");
        assert_eq!(std::fs::read_link(d.join("latest")).unwrap(), std::path::Path::new("b"));

        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join("latest")).unwrap();
        point_latest_at(other.path(), "a");
        assert!(other.path().join("latest").is_dir(), "a real folder is left alone");
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    fn func(name: &str, layers: &[&str]) -> LambdaFunction {
        let mut b = aws_sdk_lambda::types::FunctionConfiguration::builder()
            .function_name(name)
            .function_arn(format!("arn:aws:lambda:us-east-1:111111111111:function:{name}"));
        for l in layers {
            b = b.layers(aws_sdk_lambda::types::Layer::builder().arn(*l).build());
        }
        LambdaFunction::from_sdk(&b.build())
    }

    const UTILS: &str = "arn:aws:lambda:us-east-1:111111111111:layer:utils";

    #[test]
    fn split_layer_version_arn_takes_the_version_off() {
        let versioned = format!("{UTILS}:12");
        let (arn, acct, v) = split_layer_version_arn(&versioned).unwrap();
        assert_eq!((arn, acct, v), (UTILS, "111111111111", 12));
        assert!(split_layer_version_arn(UTILS).is_none(), "unversioned");
        assert!(split_layer_version_arn("arn:aws:lambda:us-east-1:1:function:f:3").is_none());
        assert!(split_layer_version_arn(&format!("{UTILS}:latest")).is_none());
    }

    #[test]
    fn layer_usage_groups_by_version_newest_first() {
        let a = func("a", &[format!("{UTILS}:3").as_str()]);
        let b = func("b", &[format!("{UTILS}:2").as_str(), "arn:aws:lambda:us-east-1:111111111111:layer:other:1"]);
        let c = func("c", &[format!("{UTILS}:3").as_str()]);
        let d = func("d", &[]);
        let used = layer_usage(UTILS, &[&a, &b, &c, &d]);
        let shape: Vec<(i64, Vec<&str>)> = used
            .iter()
            .map(|(v, fs)| (*v, fs.iter().map(|f| f.function_name.as_str()).collect()))
            .collect();
        assert_eq!(shape, [(3, vec!["a", "c"]), (2, vec!["b"])]);
        // A layer whose name is a prefix of another must not match it.
        assert!(layer_usage("arn:aws:lambda:us-east-1:111111111111:layer:util", &[&a]).is_empty());
    }

    #[test]
    fn only_own_account_layer_rows_jump() {
        let f = "arn:aws:lambda:us-east-1:111111111111:function:a";
        let t = function_layer_row_target(f, "  Layer 1", &format!("{UTILS}:3")).unwrap();
        assert_eq!(t.id, UTILS);
        assert!(matches!(t.view, crate::app::JumpView::Lambda(crate::app::LambdaView::Layers)));
        let ext = "arn:aws:lambda:us-east-1:464622532012:layer:Datadog-Extension:65";
        assert!(function_layer_row_target(f, "  Layer 2", ext).is_none(), "another account's layer");
        assert!(function_layer_row_target(f, "ARN", &format!("{UTILS}:3")).is_none(), "label-keyed");
    }
}

#[cfg(test)]
mod capacity_provider_tests {
    use super::*;
    use aws_sdk_lambda::types as t;

    const ARN: &str = "arn:aws:lambda:us-east-1:111111111111:capacity-provider:batch";

    #[test]
    fn unset_config_reads_as_lambdas_defaults() {
        let p = LambdaCapacityProvider::from_sdk(
            &t::CapacityProvider::builder()
                .capacity_provider_arn(ARN)
                .state(t::CapacityProviderState::Failed)
                .build()
                .unwrap(),
        );
        assert_eq!(p.name, "batch");
        assert_eq!(p.log_group, "/aws/lambda/capacity-provider/batch");
        assert_eq!(p.state_label(), "failed", "the API's word, not the bucket's");
        assert!(p.list_summary().is_none());
        assert!(p.references().iter().all(|(_, v)| !v.is_empty()), "an empty key would match everything");
    }

    #[test]
    fn scaling_metric_names_are_shortened_only_when_known() {
        assert_eq!(scaling_metric_label("LambdaCapacityProviderAverageCPUUtilization"), "Average CPU utilization");
        assert_eq!(scaling_metric_label("LambdaCapacityProviderAverageGPUUtilization"), "Average GPU utilization");
        assert_eq!(scaling_metric_label("SomethingNew"), "SomethingNew");
    }

    #[test]
    fn versions_sort_by_function_then_newest() {
        let f = "arn:aws:lambda:us-east-1:111111111111:function";
        let mut v: Vec<_> = ["b:1", "a:2", "a:10", "a:$LATEST.PUBLISHED"]
            .iter()
            .map(|q| CapacityProviderFunctionVersion::new(&format!("{f}:{q}"), "Active"))
            .collect();
        sort_capacity_provider_functions(&mut v);
        let got: Vec<_> = v.iter().map(|f| (f.function.as_str(), f.version.as_str())).collect();
        assert_eq!(got, [("a", "$LATEST.PUBLISHED"), ("a", "10"), ("a", "2"), ("b", "1")]);
    }
}

/// One function URL (`ListFunctionUrlConfigs` returns the unqualified URL and
/// one per alias that has one).
#[derive(Debug, Clone, Default)]
pub struct LambdaFunctionUrl {
    /// The alias, or `None` for the unqualified function.
    pub qualifier: Option<String>,
    pub url: String,
    /// `NONE` (public) or `AWS_IAM`.
    pub auth_type: String,
    pub invoke_mode: Option<String>,
    /// Flattened CORS rows, `(label, value)`; empty when CORS is unset.
    pub cors: Vec<(String, String)>,
}

impl LambdaFunctionUrl {
    /// `NONE`: Lambda doesn't authenticate callers. Whether that makes the
    /// URL public is up to the policy — see `LambdaAccess::url_exposure`.
    pub fn is_unauthenticated(&self) -> bool {
        self.auth_type.eq_ignore_ascii_case("NONE")
    }
}

/// Who can call a function URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlExposure {
    /// Auth `AWS_IAM`: callers sign their requests.
    Iam,
    /// Auth `NONE`, and the policy grants everyone.
    Public,
    /// Auth `NONE`, and the policy grants or denies under conditions.
    Conditional,
    /// Auth `NONE`, but nothing grants public access: callers get a 403.
    NotGranted,
    /// Auth `NONE`, and the policy that decides couldn't be read.
    Unknown,
}

/// Aliases whose policy `fetch_lambda_access` reads (one call each).
pub const MAX_ALIAS_POLICIES: usize = 50;

/// The Access section: function URLs, the resource-based policy, and the
/// three small per-function settings that answer "who can run this, and
/// what stops it going wrong". Every call is individually best-effort.
#[derive(Debug, Clone, Default)]
pub struct LambdaAccess {
    pub urls: Vec<LambdaFunctionUrl>,
    /// The unqualified function's policy document; `None` = it has none.
    pub policy: Option<String>,
    /// `(alias, policy document)` for each alias with a policy of its own.
    /// An alias doesn't inherit the function's, nor the other way round.
    pub alias_policies: Vec<(String, String)>,
    /// Aliases whose policy couldn't be read, or that were past the cap.
    pub aliases_unread: Vec<String>,
    /// `ListAliases` failed, so there may be aliases nothing here mentions.
    pub aliases_failed: bool,
    /// `Auto` / `FunctionUpdate` / `Manual`.
    pub runtime_update: Option<String>,
    /// The pinned runtime version ARN (set when `Manual`).
    pub runtime_version_arn: Option<String>,
    /// `Allow` / `Terminate`.
    pub recursive_loop: Option<String>,
    /// Code signing config ARN attached to the function, if any.
    pub code_signing_arn: Option<String>,
    pub code_signing_publishers: Vec<String>,
    /// `Warn` / `Enforce`.
    pub code_signing_policy: Option<String>,
    pub warnings: Vec<String>,
    /// Set when that call failed: the empty field then means "unknown", not
    /// "none", and must not read as a definite answer.
    pub url_failed: bool,
    pub policy_failed: bool,
    pub code_signing_failed: bool,
}

impl LambdaAccess {
    /// Nothing grants access from outside, as far as was read — and all of
    /// it was read.
    pub fn no_policy_anywhere(&self) -> bool {
        self.policy.is_none()
            && !self.policy_failed
            && self.alias_policies.is_empty()
            && self.aliases_unread.is_empty()
            && !self.aliases_failed
    }

    /// Auth `NONE` alone isn't public: Lambda still wants the policy of the
    /// function or alias the URL is on to grant `lambda:InvokeFunctionUrl`
    /// to everyone, and answers 403 without it.
    pub fn url_exposure(&self, u: &LambdaFunctionUrl) -> UrlExposure {
        if !u.is_unauthenticated() {
            return UrlExposure::Iam;
        }
        let doc = match &u.qualifier {
            None if self.policy_failed => return UrlExposure::Unknown,
            None => self.policy.as_deref(),
            Some(q) => match self.alias_policies.iter().find(|(a, _)| a == q) {
                Some((_, d)) => Some(d.as_str()),
                None if self.aliases_failed || self.aliases_unread.contains(q) => return UrlExposure::Unknown,
                None => None,
            },
        };
        doc.map_or(UrlExposure::NotGranted, public_url_grant)
    }
}

fn policy_statements(doc: &str) -> Vec<serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(doc) {
        Ok(mut v) => match v["Statement"].take() {
            serde_json::Value::Array(a) => a,
            o @ serde_json::Value::Object(_) => vec![o],
            _ => Vec::new(),
        },
        Err(_) => Vec::new(),
    }
}

/// A JSON string, or an array's items, as text.
fn json_strings(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(a) => a.iter().flat_map(json_strings).collect(),
        serde_json::Value::Null => Vec::new(),
        o => vec![o.to_string()],
    }
}

/// `"*"` or `{"AWS": "*"}`, alone or in a list.
fn any_principal(st: &serde_json::Value) -> bool {
    let p = &st["Principal"];
    let p = if p.is_object() { &p["AWS"] } else { p };
    json_strings(p).iter().any(|s| s == "*")
}

/// A statement's principals; an account's root ARN reads as its id.
fn principal_names(st: &serde_json::Value) -> Vec<String> {
    let one = |s: String| match s.strip_suffix(":root").and_then(|a| a.rsplit(':').next()) {
        Some(id) => format!("account {id}"),
        None if s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()) => format!("account {s}"),
        None => s,
    };
    match &st["Principal"] {
        serde_json::Value::Object(o) => o.values().flat_map(json_strings).map(one).collect(),
        serde_json::Value::Null => vec![format!("everyone except {}", st["NotPrincipal"])],
        v => json_strings(v).into_iter().map(one).collect(),
    }
}

/// Whether an IAM action pattern (`lambda:Invoke*`) covers `action`.
fn action_covers(pattern: &str, action: &str) -> bool {
    fn go(p: &[u8], a: &[u8]) -> bool {
        match (p.first(), a.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&p[1..], a) || (!a.is_empty() && go(p, &a[1..])),
            (Some(b'?'), Some(_)) => go(&p[1..], &a[1..]),
            (Some(x), Some(y)) => x == y && go(&p[1..], &a[1..]),
            _ => false,
        }
    }
    go(pattern.to_ascii_lowercase().as_bytes(), action.to_ascii_lowercase().as_bytes())
}

/// Whether a policy opens an auth-`NONE` URL to everyone. The two
/// conditions Lambda's own public grant carries are about the URL itself,
/// so they don't narrow it; any other does. (URLs created since October
/// 2025 need `lambda:InvokeFunction` as well. Which rule a URL is under
/// isn't in the API, so a grant without it still reads as public.)
fn public_url_grant(doc: &str) -> UrlExposure {
    const ACTION: &str = "lambda:InvokeFunctionUrl";
    let covers = |st: &serde_json::Value| {
        let hit = |k: &str| json_strings(&st[k]).iter().any(|p| action_covers(p, ACTION));
        hit("Action") || (!st["NotAction"].is_null() && !hit("NotAction"))
    };
    let (mut open, mut some_allow, mut some_deny) = (false, false, false);
    for st in policy_statements(doc).iter().filter(|st| covers(st)) {
        let mut conditions = 0;
        let mut applies = true;
        for (op, keys) in st["Condition"].as_object().into_iter().flatten() {
            for (key, v) in keys.as_object().into_iter().flatten() {
                let vals = json_strings(v);
                if op == "StringEquals" && key.eq_ignore_ascii_case("lambda:FunctionUrlAuthType") {
                    applies &= vals.iter().any(|v| v == "NONE");
                } else if op == "Bool" && key.eq_ignore_ascii_case("lambda:InvokedViaFunctionUrl") {
                    applies &= vals.iter().any(|v| v.eq_ignore_ascii_case("true"));
                } else {
                    conditions += 1;
                }
            }
        }
        if !applies {
            continue;
        }
        let everyone = any_principal(st);
        if st["Effect"] == "Deny" {
            if everyone && conditions == 0 {
                return UrlExposure::NotGranted;
            }
            // One naming other principals doesn't touch an anonymous caller.
            some_deny |= everyone || st["Principal"].is_null();
        } else if everyone && conditions == 0 {
            open = true;
        } else {
            some_allow |= everyone || st["Principal"].is_null();
        }
    }
    match (open, some_allow, some_deny) {
        (true, _, false) => UrlExposure::Public,
        (true, _, true) | (false, true, _) => UrlExposure::Conditional,
        (false, false, _) => UrlExposure::NotGranted,
    }
}

/// Does the policy let any principal in with no condition attached? (A
/// function URL's own `FunctionUrlAuthType` grant carries a condition, so it
/// is not flagged here — the URL row says that.)
pub fn policy_allows_anyone(doc: &str) -> bool {
    policy_statements(doc).iter().any(|st| {
        st["Effect"] == "Allow"
            && any_principal(st)
            && st.get("Condition").is_none_or(|c| c.as_object().is_some_and(|o| o.is_empty()))
    })
}

fn is_not_found(msg: &str) -> bool {
    msg.contains("ResourceNotFound")
}

/// Function URLs, resource policy, runtime update mode, recursion guard and
/// code signing. Each call is best-effort; "not configured" answers are
/// swallowed, anything else becomes a warning.
pub async fn fetch_lambda_access(
    client: LambdaClient,
    function_name: String,
) -> Result<LambdaAccess> {
    let mut out = LambdaAccess::default();

    let mut pages = client
        .list_function_url_configs()
        .function_name(&function_name)
        .into_paginator()
        .send();
    loop {
        match pages.try_next().await {
            Ok(Some(page)) => {
                for c in page.function_url_configs() {
                    let qualifier = c.function_arn().split(':').nth(7).map(|q| q.to_string());
                    let mut cors = Vec::new();
                    if let Some(k) = c.cors() {
                        let mut row = |l: &str, v: String| {
                            if !v.is_empty() {
                                cors.push((l.to_string(), v));
                            }
                        };
                        row("Origins", k.allow_origins().join(", "));
                        row("Methods", k.allow_methods().join(", "));
                        row("Headers", k.allow_headers().join(", "));
                        row("Expose Headers", k.expose_headers().join(", "));
                        if let Some(a) = k.allow_credentials() {
                            row("Credentials", a.to_string());
                        }
                        if let Some(m) = k.max_age() {
                            row("Max Age", format!("{m} s"));
                        }
                    }
                    out.urls.push(LambdaFunctionUrl {
                        qualifier,
                        url: c.function_url().to_string(),
                        auth_type: c.auth_type().as_str().to_string(),
                        invoke_mode: c.invoke_mode().map(|m| m.as_str().to_string()),
                        cors,
                    });
                }
            }
            Ok(None) => break,
            Err(e) => {
                out.warnings
                    .push(format!("function URL: {}", crate::error::sdk_error_message(&e)));
                out.url_failed = true;
                break;
            }
        }
    }

    match client.get_policy().function_name(&function_name).send().await {
        Ok(r) => out.policy = r.policy().map(|p| p.to_string()),
        Err(e) => {
            let msg = crate::error::sdk_error_message(&e);
            if !is_not_found(&msg) {
                out.warnings.push(format!("resource policy: {msg}"));
                out.policy_failed = true;
            }
        }
    }

    // Each alias has a policy of its own: an event source is often granted
    // the `live` alias and nothing on the function.
    let mut aliases = Vec::new();
    let mut pages = client.list_aliases().function_name(&function_name).into_paginator().send();
    loop {
        match pages.try_next().await {
            Ok(Some(page)) => aliases.extend(page.aliases().iter().filter_map(|a| a.name().map(str::to_string))),
            Ok(None) => break,
            Err(e) => {
                out.warnings.push(format!("aliases: {}", crate::error::sdk_error_message(&e)));
                out.aliases_failed = true;
                break;
            }
        }
    }
    aliases.sort();
    out.aliases_unread = aliases.split_off(aliases.len().min(MAX_ALIAS_POLICIES));
    let read: Vec<_> = futures::stream::iter(aliases)
        .map(|alias| {
            let call = client.get_policy().function_name(&function_name).qualifier(&alias).send();
            async move { (alias, call.await) }
        })
        .buffered(4)
        .collect()
        .await;
    // One warning per distinct error: a denial is the same for every alias.
    let mut failures: Vec<(String, Vec<String>)> = Vec::new();
    for (alias, r) in read {
        match r {
            Ok(r) => {
                if let Some(p) = r.policy() {
                    out.alias_policies.push((alias, p.to_string()));
                }
            }
            Err(e) => {
                let msg = crate::error::sdk_error_message(&e);
                if !is_not_found(&msg) {
                    match failures.iter_mut().find(|(m, _)| *m == msg) {
                        Some((_, aliases)) => aliases.push(alias.clone()),
                        None => failures.push((msg, vec![alias.clone()])),
                    }
                    out.aliases_unread.push(alias);
                }
            }
        }
    }
    for (msg, aliases) in failures {
        out.warnings.push(match aliases.as_slice() {
            [one] => format!("policy of alias {one}: {msg}"),
            many => format!("policies of {} aliases: {msg}", many.len()),
        });
    }

    match client
        .get_runtime_management_config()
        .function_name(&function_name)
        .send()
        .await
    {
        Ok(r) => {
            out.runtime_update = r.update_runtime_on().map(|u| u.as_str().to_string());
            out.runtime_version_arn = r.runtime_version_arn().map(|s| s.to_string());
        }
        Err(e) => out
            .warnings
            .push(format!("runtime management: {}", crate::error::sdk_error_message(&e))),
    }

    match client
        .get_function_recursion_config()
        .function_name(&function_name)
        .send()
        .await
    {
        Ok(r) => out.recursive_loop = r.recursive_loop().map(|l| l.as_str().to_string()),
        Err(e) => out
            .warnings
            .push(format!("recursion config: {}", crate::error::sdk_error_message(&e))),
    }

    match client
        .get_function_code_signing_config()
        .function_name(&function_name)
        .send()
        .await
    {
        Ok(r) => {
            let arn = r.code_signing_config_arn().to_string();
            if !arn.is_empty() {
                match client.get_code_signing_config().code_signing_config_arn(&arn).send().await {
                    Ok(c) => {
                        if let Some(cfg) = c.code_signing_config() {
                            if let Some(p) = cfg.allowed_publishers() {
                                out.code_signing_publishers =
                                    p.signing_profile_version_arns().to_vec();
                            }
                            out.code_signing_policy = cfg
                                .code_signing_policies()
                                .and_then(|p| p.untrusted_artifact_on_deployment())
                                .map(|u| u.as_str().to_string());
                        }
                    }
                    Err(e) => out.warnings.push(format!(
                        "code signing config: {}",
                        crate::error::sdk_error_message(&e)
                    )),
                }
                out.code_signing_arn = Some(arn);
            }
        }
        Err(e) => {
            let msg = crate::error::sdk_error_message(&e);
            if !is_not_found(&msg) {
                out.warnings.push(format!("code signing: {msg}"));
                out.code_signing_failed = true;
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
mod access_tests {
    use super::*;

    #[test]
    fn a_none_auth_url_is_public_only_when_its_own_policy_says_so() {
        let grant = r#"{"Statement":[
            {"Effect":"Allow","Principal":"*","Action":"lambda:InvokeFunctionUrl","Condition":{"StringEquals":{"lambda:FunctionUrlAuthType":"NONE"}}},
            {"Effect":"Allow","Principal":"*","Action":"lambda:InvokeFunction","Condition":{"Bool":{"lambda:InvokedViaFunctionUrl":"true"}}}]}"#;
        let url = |q: Option<&str>, auth: &str| LambdaFunctionUrl {
            qualifier: q.map(str::to_string),
            auth_type: auth.into(),
            ..Default::default()
        };
        let mut a = LambdaAccess { policy: Some(grant.into()), ..Default::default() };
        assert_eq!(a.url_exposure(&url(None, "NONE")), UrlExposure::Public);
        assert_eq!(a.url_exposure(&url(None, "AWS_IAM")), UrlExposure::Iam);
        // The function's grant doesn't cover a URL on an alias.
        assert_eq!(a.url_exposure(&url(Some("live"), "NONE")), UrlExposure::NotGranted);
        a.aliases_unread = vec!["live".into()];
        assert_eq!(a.url_exposure(&url(Some("live"), "NONE")), UrlExposure::Unknown);
        a.alias_policies = vec![("live".into(), grant.into())];
        assert_eq!(a.url_exposure(&url(Some("live"), "NONE")), UrlExposure::Public);
        a.policy = None;
        assert_eq!(a.url_exposure(&url(None, "NONE")), UrlExposure::NotGranted);
        a.policy_failed = true;
        assert_eq!(a.url_exposure(&url(None, "NONE")), UrlExposure::Unknown);
    }

    #[test]
    fn a_public_url_grant_is_read_from_action_condition_and_effect() {
        let st = |extra: &str| format!(r#"{{"Statement":[{{"Principal":"*",{extra}}}]}}"#);
        let e = |extra: &str| public_url_grant(&st(extra));
        assert_eq!(e(r#""Effect":"Allow","Action":"lambda:*""#), UrlExposure::Public);
        assert_eq!(e(r#""Effect":"Allow","Action":["lambda:GetFunction","lambda:invokefunctionur?"]"#), UrlExposure::Public);
        // Invoking through the API isn't invoking through the URL.
        assert_eq!(e(r#""Effect":"Allow","Action":"lambda:InvokeFunction""#), UrlExposure::NotGranted);
        assert_eq!(
            e(r#""Effect":"Allow","Action":"lambda:InvokeFunctionUrl","Condition":{"StringEquals":{"lambda:FunctionUrlAuthType":"AWS_IAM"}}"#),
            UrlExposure::NotGranted
        );
        assert_eq!(
            e(r#""Effect":"Allow","Action":"lambda:InvokeFunctionUrl","Condition":{"IpAddress":{"aws:SourceIp":"10.0.0.0/8"}}"#),
            UrlExposure::Conditional
        );
        let denied = r#"{"Statement":[{"Effect":"Allow","Principal":"*","Action":"lambda:*"},{"Effect":"Deny","Principal":"*","Action":"lambda:InvokeFunctionUrl"}]}"#;
        assert_eq!(public_url_grant(denied), UrlExposure::NotGranted);
        let office = r#"{"Statement":[{"Effect":"Allow","Principal":"*","Action":"lambda:*"},{"Effect":"Deny","Principal":"*","Action":"lambda:*","Condition":{"NotIpAddress":{"aws:SourceIp":"10.0.0.0/8"}}}]}"#;
        assert_eq!(public_url_grant(office), UrlExposure::Conditional);
        assert_eq!(public_url_grant("not json"), UrlExposure::NotGranted);
    }

    #[test]
    fn layer_grantees_read_as_accounts_organizations_or_everyone() {
        let g = |st: &str| layer_grantees(&format!(r#"{{"Statement":[{st}]}}"#));
        assert_eq!(
            g(r#"{"Effect":"Allow","Principal":{"AWS":["arn:aws:iam::111122223333:root","444455556666"]},"Action":"lambda:GetLayerVersion"}"#),
            ["account 111122223333", "account 444455556666"]
        );
        assert_eq!(
            g(r#"{"Effect":"Allow","Principal":"*","Condition":{"StringEquals":{"aws:PrincipalOrgID":"o-abc"}}}"#),
            ["organization o-abc"]
        );
        assert_eq!(g(r#"{"Effect":"Allow","Principal":"*"}"#), ["⚠ everyone — any AWS account"]);
        assert_eq!(
            g(r#"{"Effect":"Allow","Principal":"*","Condition":{"StringLike":{"aws:PrincipalArn":"x"}}}"#),
            ["any AWS account — only when StringLike aws:PrincipalArn x"]
        );
    }

    #[test]
    fn an_unconditioned_star_principal_policy_is_flagged() {
        let open = r#"{"Statement":[{"Effect":"Allow","Principal":"*","Action":"lambda:InvokeFunction"}]}"#;
        assert!(policy_allows_anyone(open));
        let aws = r#"{"Statement":[{"Effect":"Allow","Principal":{"AWS":"*"},"Action":"x"}]}"#;
        assert!(policy_allows_anyone(aws));
    }

    #[test]
    fn a_conditioned_or_scoped_policy_is_not_flagged() {
        let cond = r#"{"Statement":[{"Effect":"Allow","Principal":"*","Condition":{"StringEquals":{"lambda:FunctionUrlAuthType":"NONE"}}}]}"#;
        assert!(!policy_allows_anyone(cond));
        let svc = r#"{"Statement":[{"Effect":"Allow","Principal":{"Service":"s3.amazonaws.com"}}]}"#;
        assert!(!policy_allows_anyone(svc));
        assert!(!policy_allows_anyone("not json"));
    }
}
