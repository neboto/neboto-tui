use super::*;
use crate::aws::services::synthetics::{
    pass_count, schedule_label, SynCanary, SynCanaryDetailSection, SynRun, SYN_CANARY_SECTIONS,
};

// ── CloudWatch Synthetics split pane ────────────────────────────────────────

pub(super) fn render_syn_canary_split(app: &App, c: &SynCanary, area: Rect, frame: &mut Frame) {
    let mut subtitle = c.state_label();
    if let Some(r) = &c.runtime_version {
        subtitle = format!("{subtitle} · {r}");
    }
    subtitle = format!("{subtitle} · {}", schedule_label(&c.schedule));
    render_simple_split(
        app,
        area,
        frame,
        "Synthetics Canary",
        &c.name,
        &subtitle,
        &descriptor_tabs(app, &SYN_CANARY_SECTIONS),
    );
}

/// Most runs the Overview previews before pointing at the Runs tab.
const SYN_PREVIEW_CAP: usize = 8;

fn opt(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| "—".to_string())
}

/// One run as a row: started time → result.
fn run_row(r: &SynRun) -> (String, String) {
    kv(r.started.as_deref().unwrap_or("—"), r.summary())
}

/// `95% passed (19 of 20)`, over the finished runs in `runs`.
fn pass_rate(runs: &[SynRun]) -> Option<String> {
    let (passed, finished) = pass_count(runs);
    (finished > 0).then(|| format!("{}% passed ({passed} of {finished})", passed * 100 / finished))
}

fn status_text(c: &SynCanary) -> String {
    let word = c.state_label();
    let word = match c.state.as_str() {
        _ if c.is_failing() => format!("✗ {word}"),
        "RUNNING" => format!("✓ {word}"),
        "ERROR" => format!("✗ {word}"),
        _ => word,
    };
    match &c.state_reason {
        Some(r) => format!("{word} · {r}"),
        None => word,
    }
}

pub fn syn_canary_section_lines(
    c: &SynCanary,
    section: SynCanaryDetailSection,
    runs: Option<&Lazy<Vec<SynRun>>>,
) -> Vec<(String, String)> {
    use SynCanaryDetailSection as S;
    let blank = || (String::new(), String::new());
    match section {
        S::Overview => {
            let mut rows = vec![
                kv("Canary", c.name.clone()),
                kv("Canary ID", if c.id.is_empty() { "—".to_string() } else { c.id.clone() }),
                kv("Status", status_text(c)),
                kv("Schedule", schedule_label(&c.schedule)),
                kv("Runtime", opt(&c.runtime_version)),
            ];
            if let Some(f) = &c.engine_arn {
                rows.push(kv("Lambda Function", f.clone()));
            }
            if let Some(t) = &c.created {
                rows.push(kv("Created", t.clone()));
            }

            rows.push(blank());
            rows.push(("Last Run".to_string(), String::new()));
            match &c.last_run {
                None => rows.push(kv("", "No runs yet")),
                Some(r) => {
                    rows.push(kv("  Result", r.summary()));
                    rows.push(kv("  Started", opt(&r.started)));
                }
            }

            rows.push(blank());
            rows.push(("Recent Runs".to_string(), String::new()));
            match runs {
                None | Some(Lazy::Loading) => rows.push(kv("", "Loading…")),
                Some(Lazy::Error(e)) => rows.extend(error_rows(e)),
                Some(Lazy::Loaded(runs)) if runs.is_empty() => rows.push(kv("", "No runs yet")),
                Some(Lazy::Loaded(runs)) => {
                    if let Some(rate) = pass_rate(runs) {
                        rows.push(kv("  Pass Rate", rate));
                    }
                    rows.extend(runs.iter().take(SYN_PREVIEW_CAP).map(run_row));
                    if runs.len() > SYN_PREVIEW_CAP {
                        rows.push(kv("", format!("· {} more — 2 Runs", runs.len() - SYN_PREVIEW_CAP)));
                    }
                }
            }
            rows
        }
        S::Runs => match runs {
            None | Some(Lazy::Loading) => vec![kv("", "Loading…")],
            Some(Lazy::Error(e)) => error_rows(e),
            Some(Lazy::Loaded(runs)) if runs.is_empty() => vec![kv("", "No runs yet")],
            Some(Lazy::Loaded(runs)) => {
                let mut rows = Vec::new();
                if let Some(rate) = pass_rate(runs) {
                    rows.push(kv("Pass Rate", rate));
                    rows.push(blank());
                }
                rows.extend(runs.iter().map(run_row));
                if runs.len() >= crate::aws::services::synthetics::MAX_RUNS {
                    rows.push(kv("", format!("· newest {} runs — older ones: the console (O)", runs.len())));
                }
                rows
            }
        },
        S::Configuration => {
            let mut rows = vec![("Schedule".to_string(), String::new())];
            rows.push(kv("  Expression", if c.schedule.is_empty() { "—".to_string() } else { c.schedule.clone() }));
            rows.push(kv(
                "  Runs For",
                match c.schedule_duration_secs {
                    Some(s) if s > 0 => format!("{s}s after each start"),
                    _ => "until stopped".to_string(),
                },
            ));
            if let Some(n) = c.max_retries {
                rows.push(kv("  Retries", format!("{n} on a failed run")));
            }

            rows.push(blank());
            rows.push(("Run".to_string(), String::new()));
            rows.push(kv("  Runtime", opt(&c.runtime_version)));
            if !c.browsers.is_empty() {
                rows.push(kv("  Browsers", c.browsers.join(", ").to_lowercase()));
            }
            if let Some(t) = c.timeout_secs {
                rows.push(kv("  Timeout", format!("{t}s")));
            }
            if let Some(m) = c.memory_mb {
                rows.push(kv("  Memory", format!("{m} MB")));
            }
            if let Some(e) = c.ephemeral_storage_mb {
                rows.push(kv("  Ephemeral Storage", format!("{e} MB")));
            }
            if let Some(t) = c.active_tracing {
                rows.push(kv("  X-Ray Tracing", if t { "on" } else { "off" }));
            }

            rows.push(blank());
            rows.push(("Code".to_string(), String::new()));
            rows.push(kv("  Handler", opt(&c.handler)));
            if !c.blueprints.is_empty() {
                rows.push(kv("  Blueprint", c.blueprints.join(", ")));
            }
            if let Some(s) = &c.source_location_arn {
                rows.push(kv("  Source Layer", s.clone()));
            }
            for d in &c.dependencies {
                rows.push(kv("  Dependency", d.clone()));
            }
            if let Some(f) = &c.engine_arn {
                rows.push(kv("  Lambda Function", f.clone()));
            }
            if let Some(r) = &c.execution_role_arn {
                rows.push(kv("  Execution Role", r.clone()));
            }

            rows.push(blank());
            rows.push(("Artifacts".to_string(), String::new()));
            rows.push(kv("  S3 Location", opt(&c.artifact_s3_location)));
            if let Some((mode, key)) = &c.artifact_encryption {
                let text = match key {
                    Some(k) => format!("{mode} · {k}"),
                    None => mode.clone(),
                };
                rows.push(kv("  Encryption", text));
            }
            let days = |d: Option<i32>| d.map(|d| format!("{d} days")).unwrap_or_else(|| "—".to_string());
            rows.push(kv("  Keep Passed Runs", days(c.success_retention_days)));
            rows.push(kv("  Keep Failed Runs", days(c.failure_retention_days)));
            if let Some(b) = &c.visual_base_run {
                rows.push(kv("  Visual Baseline", format!("run {b}")));
            }

            rows.push(blank());
            rows.push(("Network".to_string(), String::new()));
            match &c.vpc_id {
                None => rows.push(kv("", "Not in a VPC — runs reach the internet directly")),
                Some(v) => {
                    rows.push(kv("  VPC", v.clone()));
                    rows.extend(c.subnets.iter().map(|s| kv("  Subnet", s.clone())));
                    rows.extend(c.security_groups.iter().map(|g| kv("  Security Group", g.clone())));
                }
            }

            rows.push(blank());
            rows.push(("Timeline".to_string(), String::new()));
            rows.push(kv("  Created", opt(&c.created)));
            rows.push(kv("  Last Modified", opt(&c.last_modified)));
            rows.push(kv("  Last Started", opt(&c.last_started)));
            rows.push(kv("  Last Stopped", opt(&c.last_stopped)));
            rows
        }
        S::Tags => tag_rows(&c.tags),
    }
}
