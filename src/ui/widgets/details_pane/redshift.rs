use super::*;

// ── Redshift split panes ────────────────────────────────────────────────────

pub(super) fn render_redshift_cluster_split(app: &App, c: &RedshiftCluster, area: Rect, frame: &mut Frame) {
    let subtitle = format!("{} · {}", c.size_label(), c.status);
    render_simple_split(
        app,
        area,
        frame,
        "Redshift Cluster",
        &c.id,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::redshift::REDSHIFT_CLUSTER_SECTIONS),
    );
}

/// The lazy fetches behind a cluster pane's Logging / Parameters / Schedules /
/// Limits / Endpoints sections, each `None` until first triggered.
#[derive(Default, Clone, Copy)]
pub struct RedshiftLazy<'a> {
    pub logging: Option<&'a Lazy<RedshiftLoggingStatus>>,
    pub parameters: Option<&'a Lazy<Vec<RedshiftGroupParams>>>,
    pub schedules: Option<&'a Lazy<RedshiftSchedules>>,
    pub limits: Option<&'a Lazy<Vec<RedshiftUsageLimit>>>,
    pub endpoints: Option<&'a Lazy<RedshiftEndpoints>>,
}

/// Most rows a repeating block in these sections shows before `· N more`.
const REDSHIFT_LAZY_CAP: usize = 40;

fn redshift_more(rows: &mut Vec<(String, String)>, total: usize) {
    if total > REDSHIFT_LAZY_CAP {
        rows.push(("  ".to_string(), format!("· {} more not shown", total - REDSHIFT_LAZY_CAP)));
    }
}

/// A part of a lazy section whose call failed is *unknown*, never "none".
fn redshift_unknown(rows: &mut Vec<(String, String)>, what: &str, err: &str) {
    rows.push((format!("  ⚠ {} unknown: {}", what, err), String::new()));
}

pub fn redshift_cluster_section_lines(
    c: &RedshiftCluster,
    section: RedshiftClusterDetailSection,
    lazy: RedshiftLazy,
) -> Vec<(String, String)> {
    match section {
        RedshiftClusterDetailSection::Logging => match lazy.logging {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) => {
                let mut rows = vec![(
                    "Audit Logging".to_string(),
                    if l.enabled {
                        "✓ Enabled".to_string()
                    } else {
                        "✗ Disabled — connections and queries are not recorded".to_string()
                    },
                )];
                if !l.enabled {
                    return rows;
                }
                if let Some(d) = &l.destination {
                    rows.push(("Destination".to_string(), d.clone()));
                }
                if let Some(b) = &l.bucket {
                    rows.push(("Bucket".to_string(), b.clone()));
                }
                if let Some(p) = &l.key_prefix {
                    rows.push(("Key Prefix".to_string(), p.clone()));
                }
                if !l.exports.is_empty() {
                    rows.push(("Log Exports".to_string(), l.exports.join(", ")));
                }
                if let Some(t) = &l.last_delivery {
                    rows.push(("Last Delivery".to_string(), t.clone()));
                }
                if let Some(t) = &l.last_failure {
                    rows.push(("Last Failure".to_string(), format!("⚠ {}", t)));
                    if let Some(m) = &l.last_failure_message {
                        rows.push(("  Message".to_string(), m.clone()));
                    }
                }
                rows
            }
        },
        RedshiftClusterDetailSection::Parameters => match lazy.parameters {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(groups)) => {
                if groups.is_empty() {
                    return vec![("".to_string(), "No parameter group attached".to_string())];
                }
                let mut rows = Vec::new();
                for g in groups {
                    if !rows.is_empty() {
                        rows.push((String::new(), String::new()));
                    }
                    rows.push((g.group.clone(), String::new())); // group header
                    if let Some((_, status)) = c.parameter_groups.iter().find(|(n, _)| *n == g.group) {
                        if !status.is_empty() && status != "in-sync" {
                            rows.push(("  Apply Status".to_string(), format!("⚠ {}", status)));
                        }
                    }
                    match &g.params {
                        Err(e) => redshift_unknown(&mut rows, "parameters", e),
                        Ok(p) if p.is_empty() => {
                            rows.push(("  ".to_string(), "All parameters at their defaults".to_string()))
                        }
                        Ok(p) => {
                            for x in p.iter().take(REDSHIFT_LAZY_CAP) {
                                let value = if x.value.chars().count() > 120 {
                                    format!("{}…", x.value.chars().take(120).collect::<String>())
                                } else {
                                    x.value.clone()
                                };
                                let value = if x.apply_type == "static" {
                                    format!("{} · static (reboot to apply)", value)
                                } else {
                                    value
                                };
                                rows.push((format!("  {}", x.name), value));
                            }
                            redshift_more(&mut rows, p.len());
                        }
                    }
                }
                rows
            }
        },
        RedshiftClusterDetailSection::Schedules => match lazy.schedules {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(s)) => {
                let mut rows = vec![("Scheduled Actions".to_string(), String::new())];
                match &s.actions {
                    Err(e) => redshift_unknown(&mut rows, "scheduled actions", e),
                    Ok(a) if a.is_empty() => {
                        rows.push(("  ".to_string(), "No scheduled pause, resume or resize".to_string()))
                    }
                    Ok(a) => {
                        for x in a.iter().take(REDSHIFT_LAZY_CAP) {
                            let state = if x.state.is_empty() || x.state == "ACTIVE" {
                                String::new()
                            } else {
                                format!(" · ⚠ {}", x.state)
                            };
                            rows.push((format!("  {}", x.name), format!("{} · {}{}", x.action, x.schedule, state)));
                            if let Some(d) = &x.description {
                                rows.push(("    Description".to_string(), d.clone()));
                            }
                            if let Some(r) = &x.role {
                                rows.push(("    Role".to_string(), r.clone())); // jumpable
                            }
                            if let Some(n) = x.next.first() {
                                rows.push(("    Next Run".to_string(), n.clone()));
                            }
                        }
                        redshift_more(&mut rows, a.len());
                    }
                }
                rows.push((String::new(), String::new()));
                rows.push(("Snapshot Schedule".to_string(), String::new()));
                match &s.snapshot_schedule {
                    None => rows.push(("  ".to_string(), "None assigned to this cluster".to_string())),
                    Some(Err(e)) => redshift_unknown(&mut rows, "snapshot schedule", e),
                    Some(Ok(None)) => rows.push((
                        "  ".to_string(),
                        format!("{} (not found)", c.snapshot_schedule.as_deref().unwrap_or("—")),
                    )),
                    Some(Ok(Some(sch))) => {
                        rows.push(("  Schedule".to_string(), sch.id.clone()));
                        if let Some(d) = &sch.description {
                            rows.push(("  Description".to_string(), d.clone()));
                        }
                        for d in &sch.definitions {
                            rows.push(("  Rate".to_string(), d.clone()));
                        }
                        if let Some(n) = sch.next.first() {
                            rows.push(("  Next Run".to_string(), n.clone()));
                        }
                    }
                }
                rows
            }
        },
        RedshiftClusterDetailSection::Limits => match lazy.limits {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(l)) if l.is_empty() => vec![(
                "".to_string(),
                "No usage limits (concurrency scaling and Spectrum are uncapped)".to_string(),
            )],
            Some(Lazy::Loaded(l)) => {
                let mut rows: Vec<(String, String)> = l
                    .iter()
                    .take(REDSHIFT_LAZY_CAP)
                    .map(|u| (u.feature.clone(), u.describe()))
                    .collect();
                redshift_more(&mut rows, l.len());
                rows
            }
        },
        RedshiftClusterDetailSection::Endpoints => match lazy.endpoints {
            None | Some(Lazy::Loading) => vec![("".to_string(), "Loading…".to_string())],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(e)) => {
                let mut rows = vec![("Managed VPC Endpoints".to_string(), String::new())];
                match &e.endpoints {
                    Err(m) => redshift_unknown(&mut rows, "endpoints", m),
                    Ok(v) if v.is_empty() => rows.push(("  ".to_string(), "None".to_string())),
                    Ok(v) => {
                        for x in v.iter().take(REDSHIFT_LAZY_CAP) {
                            rows.push((format!("  {}", x.name), x.status.clone()));
                            if let Some(a) = &x.address {
                                let addr = match x.port {
                                    Some(p) => format!("{}:{}", a, p),
                                    None => a.clone(),
                                };
                                rows.push(("    Address".to_string(), addr));
                            }
                            if let Some(v) = &x.vpc_id {
                                rows.push(("    VPC".to_string(), v.clone())); // jumpable
                            }
                            if let Some(v) = &x.vpc_endpoint_id {
                                rows.push(("    VPC Endpoint".to_string(), v.clone()));
                            }
                            if let Some(g) = &x.subnet_group {
                                rows.push(("    Subnet Group".to_string(), g.clone()));
                            }
                            for sg in &x.security_groups {
                                rows.push(("    Security Group".to_string(), sg.clone())); // jumpable
                            }
                        }
                        redshift_more(&mut rows, v.len());
                    }
                }
                rows.push((String::new(), String::new()));
                rows.push(("Cross-account Grants".to_string(), String::new()));
                match &e.authorizations {
                    Err(m) => redshift_unknown(&mut rows, "grants", m),
                    Ok(v) if v.is_empty() => {
                        rows.push(("  ".to_string(), "No other account may create endpoints".to_string()))
                    }
                    Ok(v) => {
                        for a in v.iter().take(REDSHIFT_LAZY_CAP) {
                            let scope = if a.all_vpcs {
                                "all VPCs".to_string()
                            } else {
                                format!("{} VPC(s)", a.vpcs.len())
                            };
                            rows.push((
                                format!("  {}", a.grantee),
                                format!("{} · {} · {} endpoint(s)", a.status, scope, a.endpoint_count),
                            ));
                            if !a.all_vpcs {
                                for v in &a.vpcs {
                                    rows.push(("    VPC".to_string(), v.clone()));
                                }
                            }
                        }
                        redshift_more(&mut rows, v.len());
                    }
                }
                rows
            }
        },
        RedshiftClusterDetailSection::Overview => {
            let mut rows = vec![
                ("Cluster".to_string(), c.id.clone()),
                ("Status".to_string(), c.status.clone()),
            ];
            if let Some(a) = &c.availability_status {
                rows.push(("Availability".to_string(), a.clone()));
            }
            if let Some(m) = &c.modify_status {
                rows.push(("Modify Status".to_string(), m.clone()));
            }
            rows.push(("Node Type".to_string(), c.node_type.clone()));
            rows.push(("Nodes".to_string(), c.number_of_nodes.to_string()));
            if let Some(mb) = c.total_storage_mb {
                rows.push((
                    "Total Storage".to_string(),
                    crate::aws::services::redshift::fmt_mb(mb as f64),
                ));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Database".to_string(), String::new())); // group header
            if let Some(db) = &c.db_name {
                rows.push(("  Name".to_string(), db.clone()));
            }
            if let Some(u) = &c.master_username {
                rows.push(("  Master User".to_string(), u.clone()));
            }
            if let Some((addr, port)) = &c.endpoint {
                rows.push(("  Endpoint".to_string(), format!("{}:{}", addr, port)));
            }
            if let Some(v) = &c.version {
                rows.push(("  Engine Version".to_string(), v.clone()));
            }

            if !c.pending_actions.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Pending Actions".to_string(), String::new())); // group header
                for a in &c.pending_actions {
                    rows.push(("  ".to_string(), format!("⚠ {}", a)));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Other".to_string(), String::new())); // group header
            if let Some(created) = &c.created {
                rows.push(("  Created".to_string(), created.clone()));
            }
            if let Some(mz) = &c.multi_az {
                rows.push(("  Multi-AZ".to_string(), mz.clone()));
            }
            if !c.arn.is_empty() {
                rows.push(("  Namespace ARN".to_string(), c.arn.clone()));
            }
            rows
        }
        RedshiftClusterDetailSection::Network => {
            let mut rows = Vec::new();
            if let Some(vpc) = &c.vpc_id {
                rows.push(("VPC".to_string(), vpc.clone())); // jumpable
            }
            if let Some(sg) = &c.subnet_group {
                rows.push(("Subnet Group".to_string(), sg.clone()));
            }
            if let Some(az) = &c.availability_zone {
                rows.push(("Availability Zone".to_string(), az.clone()));
            }
            if let Some(rel) = &c.az_relocation {
                rows.push(("AZ Relocation".to_string(), rel.clone()));
            }
            rows.push((
                "Publicly Accessible".to_string(),
                if c.publicly_accessible {
                    "⚠ Yes".to_string()
                } else {
                    "✓ No".to_string()
                },
            ));
            rows.push((
                "Enhanced VPC Routing".to_string(),
                if c.enhanced_vpc_routing {
                    "✓ Enabled".to_string()
                } else {
                    "Disabled".to_string()
                },
            ));
            if let Some((addr, port)) = &c.endpoint {
                rows.push(("Endpoint".to_string(), addr.clone()));
                rows.push(("Port".to_string(), port.to_string()));
            }
            if let Some(eip) = &c.elastic_ip {
                rows.push(("Elastic IP".to_string(), eip.clone()));
            }
            if let Some(d) = &c.custom_domain {
                rows.push(("Custom Domain".to_string(), d.clone()));
            }

            if !c.vpc_security_groups.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Security Groups".to_string(), String::new())); // group header
                for (id, status) in &c.vpc_security_groups {
                    rows.push((format!("  {}", id), status.clone())); // jumpable sg-
                }
            }
            rows
        }
        RedshiftClusterDetailSection::Config => {
            let mut rows = vec![("Encryption".to_string(), String::new())]; // group header
            rows.push((
                "  At Rest".to_string(),
                if c.encrypted {
                    "✓ KMS".to_string()
                } else {
                    "✗ None".to_string()
                },
            ));
            if let Some(kms) = &c.kms_key_id {
                rows.push(("  KMS Key".to_string(), kms.clone())); // jumpable
            }

            if !c.parameter_groups.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Parameter Groups".to_string(), String::new())); // group header
                for (name, status) in &c.parameter_groups {
                    rows.push((format!("  {}", name), status.clone()));
                }
            }

            if !c.iam_roles.is_empty() || c.default_iam_role.is_some() {
                rows.push((String::new(), String::new()));
                rows.push(("IAM Roles".to_string(), String::new())); // group header
                for (arn, status) in &c.iam_roles {
                    let label = if Some(arn) == c.default_iam_role.as_ref() {
                        format!("{} (default)", status)
                    } else {
                        status.clone()
                    };
                    rows.push(("  Role".to_string(), arn.clone())); // jumpable
                    if !label.is_empty() {
                        rows.push(("    Status".to_string(), label));
                    }
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Maintenance".to_string(), String::new())); // group header
            if let Some(w) = &c.maintenance_window {
                rows.push(("  Window".to_string(), w.clone()));
            }
            if let Some(n) = &c.next_maintenance {
                rows.push(("  Next Window".to_string(), n.clone()));
            }
            if let Some(t) = &c.maintenance_track {
                rows.push(("  Track".to_string(), t.clone()));
            }
            rows.push((
                "  Version Upgrade".to_string(),
                if c.allow_version_upgrade {
                    "✓ Allowed".to_string()
                } else {
                    "✗ Not allowed".to_string()
                },
            ));

            rows.push((String::new(), String::new()));
            rows.push(("Snapshots".to_string(), String::new())); // group header
            rows.push((
                "  Automated Retention".to_string(),
                if c.automated_retention_days > 0 {
                    format!("{} day(s)", c.automated_retention_days)
                } else {
                    "✗ Disabled".to_string()
                },
            ));
            if let Some(d) = c.manual_retention_days {
                rows.push((
                    "  Manual Retention".to_string(),
                    if d > 0 {
                        format!("{} day(s)", d)
                    } else {
                        "indefinite".to_string()
                    },
                ));
            }
            if let Some(s) = &c.snapshot_schedule {
                rows.push(("  Schedule".to_string(), s.clone()));
            }
            rows
        }
        RedshiftClusterDetailSection::Tags => {
            if c.tags.is_empty() {
                return vec![("".to_string(), "No tags".to_string())];
            }
            let mut rows: Vec<(String, String)> =
                c.tags.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            rows
        }
    }
}

pub(super) fn render_redshift_workgroup_split(
    app: &App,
    w: &RedshiftWorkgroup,
    area: Rect,
    frame: &mut Frame,
) {
    let subtitle = format!("{} · {}", w.capacity_label(), w.status);
    render_simple_split(
        app,
        area,
        frame,
        "Redshift Serverless Workgroup",
        &w.name,
        &subtitle,
        &descriptor_tabs(app, &crate::aws::services::redshift::REDSHIFT_WORKGROUP_SECTIONS),
    );
}

pub fn redshift_workgroup_section_lines(
    w: &RedshiftWorkgroup,
    section: RedshiftWorkgroupDetailSection,
) -> Vec<(String, String)> {
    match section {
        RedshiftWorkgroupDetailSection::Overview => {
            let mut rows = vec![
                ("Workgroup".to_string(), w.name.clone()),
                ("Status".to_string(), w.status.clone()),
                ("Namespace".to_string(), w.namespace_name.clone()),
            ];

            rows.push((String::new(), String::new()));
            rows.push(("Compute".to_string(), String::new())); // group header
            if let Some(b) = w.base_capacity {
                rows.push(("  Base Capacity".to_string(), format!("{} RPU", b)));
            }
            if let Some(m) = w.max_capacity {
                rows.push(("  Max Capacity".to_string(), format!("{} RPU", m)));
            }
            if let Some((status, level)) = &w.price_performance {
                rows.push((
                    "  Price-Performance".to_string(),
                    format!("{} (level {})", status, level),
                ));
            }

            if !w.config_parameters.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Config Parameters".to_string(), String::new())); // group header
                for (k, v) in &w.config_parameters {
                    rows.push((format!("  {}", k), v.clone()));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Other".to_string(), String::new())); // group header
            if let Some(c) = &w.created {
                rows.push(("  Created".to_string(), c.clone()));
            }
            if let Some(v) = &w.workgroup_version {
                rows.push(("  Version".to_string(), v.clone()));
            }
            if let Some(p) = &w.patch_version {
                rows.push(("  Patch".to_string(), p.clone()));
            }
            if let Some(t) = &w.track_name {
                rows.push(("  Track".to_string(), t.clone()));
            }
            if !w.workgroup_id.is_empty() {
                rows.push(("  Workgroup ID".to_string(), w.workgroup_id.clone()));
            }
            if !w.arn.is_empty() {
                rows.push(("  ARN".to_string(), w.arn.clone()));
            }
            rows
        }
        RedshiftWorkgroupDetailSection::Namespace => {
            if w.ns_status.is_none() && w.ns_db_name.is_none() && w.ns_arn.is_none() {
                return vec![(
                    "".to_string(),
                    "Namespace detail unavailable (redshift-serverless:ListNamespaces failed or the namespace was not found)"
                        .to_string(),
                )];
            }
            let mut rows = vec![("Namespace".to_string(), w.namespace_name.clone())];
            if let Some(s) = &w.ns_status {
                rows.push(("Status".to_string(), s.clone()));
            }
            if let Some(db) = &w.ns_db_name {
                rows.push(("Database".to_string(), db.clone()));
            }
            if let Some(u) = &w.ns_admin_username {
                rows.push(("Admin User".to_string(), u.clone()));
            }

            rows.push((String::new(), String::new()));
            rows.push(("Encryption".to_string(), String::new())); // group header
            match &w.ns_kms_key_id {
                Some(k) if k != "AWS_OWNED_KMS_KEY" => {
                    rows.push(("  KMS Key".to_string(), k.clone())) // jumpable
                }
                _ => rows.push(("  KMS Key".to_string(), "AWS-owned key".to_string())),
            }

            if !w.ns_iam_roles.is_empty() || w.ns_default_iam_role.is_some() {
                rows.push((String::new(), String::new()));
                rows.push(("IAM Roles".to_string(), String::new())); // group header
                if let Some(d) = &w.ns_default_iam_role {
                    rows.push(("  Default Role".to_string(), d.clone())); // jumpable
                }
                for r in &w.ns_iam_roles {
                    // The API wraps roles in "IamRole(applyStatus=…, iamRoleArn=…)"
                    // sometimes; show verbatim — plain ARNs still jump.
                    rows.push(("  Role".to_string(), r.clone()));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Audit Logging".to_string(), String::new())); // group header
            if w.ns_log_exports.is_empty() {
                rows.push(("  Log Exports".to_string(), "✗ None".to_string()));
            } else {
                for l in &w.ns_log_exports {
                    rows.push(("  Export".to_string(), l.clone()));
                }
            }

            rows.push((String::new(), String::new()));
            rows.push(("Other".to_string(), String::new())); // group header
            if let Some(c) = &w.ns_created {
                rows.push(("  Created".to_string(), c.clone()));
            }
            if let Some(id) = &w.ns_id {
                rows.push(("  Namespace ID".to_string(), id.clone()));
            }
            if let Some(arn) = &w.ns_arn {
                rows.push(("  ARN".to_string(), arn.clone()));
            }
            rows
        }
        RedshiftWorkgroupDetailSection::Network => {
            let mut rows = vec![(
                "Publicly Accessible".to_string(),
                if w.publicly_accessible {
                    "⚠ Yes".to_string()
                } else {
                    "✓ No".to_string()
                },
            )];
            rows.push((
                "Enhanced VPC Routing".to_string(),
                if w.enhanced_vpc_routing {
                    "✓ Enabled".to_string()
                } else {
                    "Disabled".to_string()
                },
            ));
            if let Some((addr, port)) = &w.endpoint {
                rows.push(("Endpoint".to_string(), addr.clone()));
                rows.push(("Port".to_string(), port.to_string()));
            }

            if !w.subnet_ids.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Subnets".to_string(), String::new())); // group header
                for s in &w.subnet_ids {
                    rows.push(("  Subnet".to_string(), s.clone())); // jumpable
                }
            }

            if !w.security_group_ids.is_empty() {
                rows.push((String::new(), String::new()));
                rows.push(("Security Groups".to_string(), String::new())); // group header
                for s in &w.security_group_ids {
                    rows.push(("  Security Group".to_string(), s.clone())); // jumpable
                }
            }
            rows
        }
    }
}

#[cfg(test)]
mod lazy_section_tests {
    use super::*;
    use crate::aws::services::redshift::{
        RedshiftEndpoint, RedshiftEndpointAuth, RedshiftParam, RedshiftScheduledAction, RedshiftSnapshotSchedule,
    };

    fn cluster() -> RedshiftCluster {
        RedshiftCluster::from_sdk(
            &aws_sdk_redshift::types::Cluster::builder()
                .cluster_identifier("analytics")
                .snapshot_schedule_identifier("nightly")
                .build(),
        )
    }

    fn flat(rows: &[(String, String)]) -> String {
        rows.iter().map(|(k, v)| format!("{k}|{v}")).collect::<Vec<_>>().join("\n")
    }

    fn lines(section: RedshiftClusterDetailSection, lazy: RedshiftLazy) -> String {
        flat(&redshift_cluster_section_lines(&cluster(), section, lazy))
    }

    fn logging(enabled: bool) -> RedshiftLoggingStatus {
        RedshiftLoggingStatus {
            enabled,
            destination: Some("s3".into()),
            bucket: Some("audit-bucket".into()),
            key_prefix: None,
            exports: vec![],
            last_delivery: None,
            last_failure: Some("2026-01-01 00:00 UTC".into()),
            last_failure_message: Some("Access denied".into()),
        }
    }

    #[test]
    fn logging_section_covers_loading_error_and_loaded() {
        use RedshiftClusterDetailSection::Logging;
        assert!(lines(Logging, RedshiftLazy::default()).contains("Loading…"));
        let err = Lazy::Error("Audit logging unavailable: denied".to_string());
        let out = lines(Logging, RedshiftLazy { logging: Some(&err), ..Default::default() });
        assert!(out.contains("⚠ Audit logging unavailable: denied"));
        assert!(!out.contains("Disabled"));
        let on = Lazy::Loaded(logging(true));
        let out = lines(Logging, RedshiftLazy { logging: Some(&on), ..Default::default() });
        assert!(out.contains("✓ Enabled") && out.contains("audit-bucket") && out.contains("⚠ 2026"));
    }

    #[test]
    fn logging_disabled_is_marked_as_a_failed_control() {
        let off = Lazy::Loaded(logging(false));
        let out = lines(
            RedshiftClusterDetailSection::Logging,
            RedshiftLazy { logging: Some(&off), ..Default::default() },
        );
        assert!(out.contains("✗ Disabled"));
        assert!(!out.contains("audit-bucket"));
    }

    #[test]
    fn parameters_show_user_set_values_and_flag_static_ones() {
        let mut c = cluster();
        c.parameter_groups = vec![("custom".into(), "pending-reboot".into())];
        let l = Lazy::Loaded(vec![RedshiftGroupParams {
            group: "custom".into(),
            params: Ok(vec![
                RedshiftParam {
                    name: "enable_user_activity_logging".into(),
                    value: "true".into(),
                    apply_type: "static".into(),
                },
                RedshiftParam { name: "statement_timeout".into(), value: "60000".into(), apply_type: "dynamic".into() },
            ]),
        }]);
        let out = flat(&redshift_cluster_section_lines(
            &c,
            RedshiftClusterDetailSection::Parameters,
            RedshiftLazy { parameters: Some(&l), ..Default::default() },
        ));
        assert!(out.contains("custom|"));
        assert!(out.contains("⚠ pending-reboot"));
        assert!(out.contains("enable_user_activity_logging|true · static"));
        assert!(out.contains("statement_timeout|60000"));
        assert!(!out.contains("60000 · static"));
    }

    #[test]
    fn parameters_failure_reads_unknown_not_defaults() {
        let l = Lazy::Loaded(vec![RedshiftGroupParams { group: "g".into(), params: Err("denied".into()) }]);
        let out = lines(
            RedshiftClusterDetailSection::Parameters,
            RedshiftLazy { parameters: Some(&l), ..Default::default() },
        );
        assert!(out.contains("⚠ parameters unknown: denied"));
        assert!(!out.contains("defaults"));
        let empty = Lazy::Loaded(vec![RedshiftGroupParams { group: "g".into(), params: Ok(vec![]) }]);
        let out = lines(
            RedshiftClusterDetailSection::Parameters,
            RedshiftLazy { parameters: Some(&empty), ..Default::default() },
        );
        assert!(out.contains("All parameters at their defaults"));
    }

    #[test]
    fn schedules_split_actions_from_the_snapshot_schedule_and_keep_failures_apart() {
        let l = Lazy::Loaded(RedshiftSchedules {
            actions: Ok(vec![RedshiftScheduledAction {
                name: "pause-nights".into(),
                state: "DISABLED".into(),
                action: "Pause".into(),
                schedule: "cron(0 22 * * ? *)".into(),
                role: Some("arn:aws:iam::1:role/sched".into()),
                description: None,
                next: vec!["2026-01-02 22:00 UTC".into()],
            }]),
            snapshot_schedule: Some(Err("denied".into())),
        });
        let out = lines(
            RedshiftClusterDetailSection::Schedules,
            RedshiftLazy { schedules: Some(&l), ..Default::default() },
        );
        assert!(out.contains("pause-nights|Pause · cron(0 22 * * ? *) · ⚠ DISABLED"));
        assert!(out.contains("Role|arn:aws:iam::1:role/sched"));
        assert!(out.contains("Next Run|2026-01-02 22:00 UTC"));
        assert!(out.contains("⚠ snapshot schedule unknown: denied"));
        let l = Lazy::Loaded(RedshiftSchedules {
            actions: Ok(vec![]),
            snapshot_schedule: Some(Ok(Some(RedshiftSnapshotSchedule {
                id: "nightly".into(),
                description: None,
                definitions: vec!["rate(12 hours)".into()],
                next: vec![],
            }))),
        });
        let out = lines(
            RedshiftClusterDetailSection::Schedules,
            RedshiftLazy { schedules: Some(&l), ..Default::default() },
        );
        assert!(out.contains("No scheduled pause, resume or resize"));
        assert!(out.contains("Rate|rate(12 hours)"));
    }

    #[test]
    fn limits_describe_unit_period_and_breach_action() {
        let l = Lazy::Loaded(vec![
            RedshiftUsageLimit {
                feature: "concurrency-scaling".into(),
                limit_type: "time".into(),
                amount: 60,
                period: Some("daily".into()),
                breach_action: "log".into(),
            },
            RedshiftUsageLimit {
                feature: "spectrum".into(),
                limit_type: "data-scanned".into(),
                amount: 2,
                period: None,
                breach_action: String::new(),
            },
        ]);
        let out = lines(
            RedshiftClusterDetailSection::Limits,
            RedshiftLazy { limits: Some(&l), ..Default::default() },
        );
        assert!(out.contains("concurrency-scaling|60 min / daily → log"));
        assert!(out.contains("spectrum|2 TB"));
        let none = Lazy::Loaded(vec![]);
        let out = lines(
            RedshiftClusterDetailSection::Limits,
            RedshiftLazy { limits: Some(&none), ..Default::default() },
        );
        assert!(out.contains("No usage limits"));
    }

    #[test]
    fn endpoints_list_vpc_endpoints_and_grants_with_independent_failures() {
        let l = Lazy::Loaded(RedshiftEndpoints {
            endpoints: Ok(vec![RedshiftEndpoint {
                name: "ep-1".into(),
                status: "ACTIVE".into(),
                address: Some("ep-1.abc.us-east-1.redshift.amazonaws.com".into()),
                port: Some(5439),
                vpc_id: Some("vpc-0abc".into()),
                vpc_endpoint_id: None,
                subnet_group: Some("sg-default".into()),
                security_groups: vec!["sg-123".into()],
                owner: None,
            }]),
            authorizations: Err("denied".into()),
        });
        let out = lines(
            RedshiftClusterDetailSection::Endpoints,
            RedshiftLazy { endpoints: Some(&l), ..Default::default() },
        );
        assert!(out.contains("ep-1|ACTIVE"));
        assert!(out.contains("VPC|vpc-0abc") && out.contains("Security Group|sg-123"));
        assert!(out.contains("Address|ep-1.abc.us-east-1.redshift.amazonaws.com:5439"));
        assert!(out.contains("⚠ grants unknown: denied"));
        assert!(!out.contains("No other account"));
        let l = Lazy::Loaded(RedshiftEndpoints {
            endpoints: Ok(vec![]),
            authorizations: Ok(vec![RedshiftEndpointAuth {
                grantee: "222222222222".into(),
                status: "Authorized".into(),
                all_vpcs: true,
                vpcs: vec![],
                endpoint_count: 1,
            }]),
        });
        let out = lines(
            RedshiftClusterDetailSection::Endpoints,
            RedshiftLazy { endpoints: Some(&l), ..Default::default() },
        );
        assert!(out.contains("222222222222|Authorized · all VPCs · 1 endpoint(s)"));
    }
}
