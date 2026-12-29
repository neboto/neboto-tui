//! Headless subcommands against the `--demo` account, through the real
//! service code (demo replay clients — no network).

use super::*;
use clap::Parser;

fn args(service: &str) -> LsArgs {
    LsArgs {
        service: service.to_string(),
        resource_type: None,
        filter: None,
        state: None,
        hide_noise: false,
        limit: None,
        regions: None,
    }
}

pub(super) async fn demo_list(svc: ServiceType) -> Result<(Vec<Box<dyn Resource>>, Vec<String>), Failure> {
    let clients = AwsClients::new_demo_for_test().await;
    let roles = vec!["OrganizationAccountAccessRole".to_string()];
    let services = App::build_services(&clients, None, &roles);
    list_all(services[&svc].clone(), svc).await
}

fn names(rows: &[Box<dyn Resource>]) -> Vec<&str> {
    rows.iter().map(|r| r.name()).collect()
}

#[tokio::test]
async fn ls_collects_every_streamed_batch() {
    let (rows, warnings) = demo_list(ServiceType::EC2).await.unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let types = distinct_types(&rows);
    assert_eq!(types, ["EC2 Instance", "Network Interface", "Security Group", "EBS Volume"]);
    assert!(names(&rows).contains(&"legacy-reporting-data"));
}

#[tokio::test]
async fn a_group_on_no_network_interface_lists_as_unused() {
    let (rows, _) = demo_list(ServiceType::EC2).await.unwrap();
    let unused: Vec<&str> = rows
        .iter()
        .filter(|r| r.resource_type() == "Security Group" && r.state_label() == "unused")
        .map(|r| r.name())
        .collect();
    // web-sg / reporting-db-sg sit on instances, storefront-alb-sg on the ALB's
    // ENIs; only the retired batch group is on nothing.
    assert_eq!(unused, ["legacy-batch-sg"]);

    // The VPC view runs its own scan and agrees.
    let (rows, _) = demo_list(ServiceType::VPC).await.unwrap();
    let unused: Vec<&str> = rows
        .iter()
        .filter(|r| r.resource_type() == "SecurityGroup" && r.state_label() == "unused")
        .map(|r| r.name())
        .collect();
    assert_eq!(unused, ["legacy-batch-sg"]);
}

#[tokio::test]
async fn filters_compose_like_the_tui_search() {
    let (rows, _) = demo_list(ServiceType::EC2).await.unwrap();

    let a = LsArgs { resource_type: Some("volume".into()), state: Some("AVAILABLE".into()), ..args("ec2") };
    assert_eq!(names(&filter(rows.clone(), &a)), ["legacy-reporting-data"]);

    // Fuzzy text ranks; exact tag terms gate.
    let a = LsArgs { filter: Some("web tag:team=storefront".into()), ..args("ec2") };
    let got = filter(rows.clone(), &a);
    assert!(!got.is_empty());
    assert!(got.iter().all(|r| r.tags().get("team").map(String::as_str) == Some("storefront")));
    assert!(got[0].name().starts_with("web"));

    let a = LsArgs { limit: Some(2), ..args("ec2") };
    assert_eq!(filter(rows, &a).len(), 2);
}

#[test]
fn type_filter_takes_the_full_type_or_its_last_words() {
    assert!(type_matches("role", "IAM Role"));
    assert!(type_matches("IAM ROLE", "IAM Role"));
    assert!(type_matches("user|role", "IAM Role"));
    assert!(type_matches("security group", "Security Group"));
    assert!(!type_matches("rol", "IAM Role"), "whole words only");
    assert!(!type_matches("iam", "IAM Role"), "the last word(s), not the first");
    assert!(!type_matches("", "IAM Role"));
}

#[tokio::test]
async fn json_output_is_a_versioned_document() {
    let (rows, _) = demo_list(ServiceType::EC2).await.unwrap();
    let out = render_list(ServiceType::EC2, "us-east-1", &rows, OutputFormat::Json);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["schema"], SCHEMA);
    assert_eq!(v["service"], "ec2");
    assert_eq!(v["count"].as_u64().unwrap() as usize, rows.len());
    let first = &v["resources"][0];
    for key in ["type", "id", "name", "state", "tags"] {
        assert!(first.get(key).is_some(), "missing {key}: {first}");
    }

    let md = render_list(ServiceType::EC2, "us-east-1", &rows, OutputFormat::Md);
    let csv = render_list(ServiceType::EC2, "us-east-1", &rows, OutputFormat::Csv);
    assert!(csv.starts_with("Type,ID,Name,State,"));
    // The Markdown table carries the same columns as the CSV, not a subset.
    let csv_header = csv.lines().next().unwrap().replace(',', " | ");
    assert!(md.contains(&format!("| {csv_header} |")), "{md}");
    let table = render_list(ServiceType::EC2, "us-east-1", &rows, OutputFormat::Table);
    assert!(table.lines().next().unwrap().starts_with("TYPE"));
    assert_eq!(table.lines().count(), rows.len() + 1);
}

/// Services the demo account has list fixtures with rows for. Each must load
/// non-empty; Route 53 and S3 have fixtures too, but they're empty lists.
const DEMO_POPULATED: &[ServiceType] = &[
    ServiceType::EC2,
    ServiceType::ECS,
    ServiceType::IAM,
    ServiceType::Lambda,
    ServiceType::CloudFormation,
    ServiceType::Elb,
    ServiceType::CloudTrail,
    ServiceType::CloudWatch,
    ServiceType::Secrets,
    ServiceType::Ssm,
    ServiceType::Ecr,
    ServiceType::AppSync,
];

/// Services whose load correctly reports "not set up" on an account that
/// answers every call empty, as the demo does for unfixtured services. The
/// load must fail (or warn) with exactly this message — anything else is a
/// broken fetch. Giving one of these demo fixtures moves it out of here.
const DEMO_NOT_SET_UP: &[(ServiceType, &str)] = &[
    (ServiceType::Config, "isn't recording in this region"),
    (ServiceType::GuardDuty, "GuardDuty isn't enabled in this region"),
    (ServiceType::ResourceExplorer, "Resource Explorer isn't set up"),
    (ServiceType::ControlTower, "no aws-controltower Config aggregator visible"),
];

#[tokio::test]
async fn every_service_load_path_succeeds_against_the_demo() {
    // A smoke test of every service's real load path (#121): request
    // building, the wire format, deserialization and the streaming events.
    // The demo answers anything it has no fixture for with a protocol-correct
    // empty success, so every load must finish `Ok` with no partial-load
    // warning — a failure here is a broken fetch (or a restXml call that
    // needs an empty-list fixture), not missing data. Failures are collected
    // so one run names all of them.
    let mut failures = Vec::new();
    for svc in ServiceType::all().into_iter().filter(|s| !s.is_virtual()) {
        let res = tokio::time::timeout(std::time::Duration::from_secs(30), demo_list(svc)).await;
        if let Some((_, expected)) = DEMO_NOT_SET_UP.iter().find(|(s, _)| *s == svc) {
            let said = match &res {
                Ok(Err(e)) => e.message().to_string(),
                Ok(Ok((_, warnings))) => warnings.join("; "),
                Err(_) => "never finished listing".to_string(),
            };
            if !said.contains(expected) {
                failures.push(format!("{}: expected \"{expected}\", got: {said:?}", svc.name()));
            }
            continue;
        }
        match res {
            Err(_) => failures.push(format!("{}: never finished listing", svc.name())),
            Ok(Err(e)) => failures.push(format!("{}: load error: {}", svc.name(), e.message())),
            Ok(Ok((rows, warnings))) => {
                if !warnings.is_empty() {
                    failures.push(format!("{}: partial load: {warnings:?}", svc.name()));
                }
                if rows.is_empty() && DEMO_POPULATED.contains(&svc) {
                    failures.push(format!("{}: listed empty, but the demo has fixtures for it", svc.name()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} service load(s) failed:\n  {}", failures.len(), failures.join("\n  "));
}

#[test]
fn service_names_resolve_with_or_without_the_at() {
    assert_eq!(resolve_service("@ec2").unwrap(), ServiceType::EC2);
    assert_eq!(resolve_service("lambda").unwrap(), ServiceType::Lambda);
    assert_eq!(resolve_service("functions").unwrap(), ServiceType::Lambda);
    let err = resolve_service("@nope").unwrap_err();
    assert_eq!(err.code(), 2);
}

#[test]
fn global_flags_work_after_the_subcommand() {
    let cli = Cli::try_parse_from(["neboto", "ls", "@ec2", "-r", "eu-west-1", "-o", "json", "--demo"]).unwrap();
    assert!(matches!(cli.command, Some(Command::Ls(ref a)) if a.service == "@ec2"));
    assert_eq!(cli.region.as_deref(), Some("eu-west-1"));
    assert_eq!(cli.output, Some(OutputFormat::Json));
    assert!(cli.demo);
    // No subcommand is the TUI.
    assert!(Cli::try_parse_from(["neboto", "-s", "ec2"]).unwrap().command.is_none());
}

#[test]
fn services_lists_every_service_once() {
    let out = services(OutputFormat::Json).unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["count"].as_u64().unwrap() as usize, ServiceType::all().len());
    assert!(v["services"].as_array().unwrap().iter().any(|s| s["prefix"] == "@ec2"));
}

// ── get ─────────────────────────────────────────────────────────────────────

pub(super) fn get_args(service: &str, ids: &[&str]) -> GetArgs {
    GetArgs {
        service: service.to_string(),
        ids: ids.iter().map(|s| s.to_string()).collect(),
        resource_type: None,
        sections: Vec::new(),
        wait: 30,
    }
}

pub(super) async fn demo_get(args: GetArgs, format: OutputFormat) -> Result<String, Failure> {
    let clients = AwsClients::new_demo_for_test().await;
    get(Config::default(), clients, &args, format).await
}

pub(super) async fn demo_get_json(args: GetArgs) -> serde_json::Value {
    let out = demo_get(args, OutputFormat::Json).await.unwrap();
    serde_json::from_str(&out).unwrap()
}

/// The demo account's planted exposures, from one `neboto audit` run.
pub(super) async fn demo_audit() -> Vec<crate::audit::AuditFinding> {
    let clients = AwsClients::new_demo_for_test().await;
    let roles = vec!["OrganizationAccountAccessRole".to_string()];
    let services = App::build_services(&clients, None, &roles);
    audit_findings(&services, &clients, "us-east-1").await
}

#[tokio::test]
async fn audit_loads_its_sources_and_reports_worst_first() {
    let rows = demo_audit().await;
    let found: Vec<(&str, &str, &str)> = rows
        .iter()
        .filter(|f| f.is_finding())
        .map(|f| (f.severity.label(), f.check_id, f.resource_name.as_str()))
        .collect();
    assert_eq!(found[0].0, "high", "{found:?}");
    assert!(found.contains(&("high", "sg-open-world", "web-sg")), "{found:?}");
    assert!(found.contains(&("low", "sg-open-world", "storefront-alb-sg")), "{found:?}");
    assert!(found.contains(&("medium", "ec2-imdsv1", "web-2")), "{found:?}");
    assert!(found.contains(&("high", "iam-oidc-trust-open", "ci-preview-deploy")), "{found:?}");
    // No severity: it rises with the real date (#469).
    assert!(
        found.iter().any(|f| (f.1, f.2) == ("firehose-snowflake-eos", "orders-to-snowflake")),
        "{found:?}"
    );
    // Account facts and per-resource reads (#206) ran too.
    assert!(found.contains(&("medium", "iam-access-key-old", "deploy-bot")), "{found:?}");
    assert!(found.contains(&("medium", "guardduty-off", "GuardDuty (us-east-1)")), "{found:?}");
    assert!(
        !found.iter().any(|f| f.1 == "iam-user-console-no-mfa"),
        "deploy-bot has no console password: {found:?}"
    );
    assert!(
        rows.iter().all(|f| f.kind != crate::audit::RowKind::NotChecked),
        "the demo answers every fact: {:?}",
        rows.iter().filter(|f| !f.is_finding()).map(|f| (&f.check_id, &f.list_note)).collect::<Vec<_>>()
    );
    // Every source loaded, so nothing is "not checked" for want of a load.
    assert!(
        rows.iter().all(|f| !f.list_note.contains("load @")),
        "{:?}",
        rows.iter().map(|f| &f.list_note).collect::<Vec<_>>()
    );

    let json: serde_json::Value =
        serde_json::from_str(&render_audit("us-east-1", &rows, OutputFormat::Json)).unwrap();
    assert_eq!(json["schema"], SCHEMA);
    assert_eq!(json["count"], found.len());
    assert_eq!(json["findings"][0]["check"], "iam-oidc-trust-open");
}

#[test]
fn audit_is_a_command_not_a_listable_service() {
    let err = resolve_service("@audit").unwrap_err();
    assert_eq!(err.code(), 2);
    assert!(err.message().contains("neboto audit"));
}

#[tokio::test]
async fn get_returns_every_section_loaded() {
    let v = demo_get_json(get_args("@cfn", &["storefront-prod"])).await;
    assert_eq!(v["schema"], SCHEMA);
    assert_eq!(v["service"], "cfn");
    assert_eq!(v["resource"]["name"], "storefront-prod");
    let sections = v["sections"].as_object().unwrap();
    // Lazy sections (their own API calls) arrived, not placeholders.
    for name in ["Resources", "Events", "Template", "Drift"] {
        assert!(sections[name].is_object(), "{name} not loaded: {}", sections[name]);
    }
    assert_eq!(v["sections"]["Resources"]["WebService"]["Type"], "AWS::ECS::Service");
    assert!(sections.values().all(|s| !s.is_null()));

    // Every demo stack has a template, not just the one the clips use.
    for stack in ["acme-network", "orders-pipeline"] {
        let v = demo_get_json(GetArgs { sections: vec!["template".into()], ..get_args("cfn", &[stack]) }).await;
        assert_eq!(
            v["sections"]["Template"]["content"][0], "AWSTemplateFormatVersion: '2010-09-09'",
            "{stack}: {}", v["sections"]["Template"]
        );
    }
}

#[tokio::test]
async fn get_several_ids_across_sub_tabs() {
    // An instance and a security group live on different EC2 sub-tabs.
    let v = demo_get_json(get_args("ec2", &["web-1", "sg-0web0000000000001", "web-1"])).await;
    assert_eq!(v["count"], 2, "duplicates collapse");
    let types: Vec<&str> = v["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["resource"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["EC2 Instance", "Security Group"]);
}

#[tokio::test]
async fn get_by_name_is_exact_and_ambiguity_is_a_usage_error() {
    let err = demo_get(get_args("ecs", &["storefront-web"]), OutputFormat::Json)
        .await
        .unwrap_err();
    assert_eq!(err.code(), 2);
    assert!(err.message().contains("ECS Service") && err.message().contains("Task Definition"));

    let v = demo_get_json(GetArgs { resource_type: Some("service".into()), ..get_args("ecs", &["storefront-web"]) }).await;
    assert_eq!(v["resource"]["type"], "ECS Service");

    let err = demo_get(get_args("lambda", &["orders"]), OutputFormat::Json).await.unwrap_err();
    assert_eq!(err.code(), 2, "a partial name isn't a match");
}

#[tokio::test]
async fn get_section_filter_prints_only_those() {
    let v = demo_get_json(GetArgs {
        sections: vec!["TEMPLATE".into(), "resources".into()],
        ..get_args("cfn", &["storefront-prod"])
    })
    .await;
    let names: Vec<&String> = v["sections"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["Resources", "Template"], "pane order, any case");
    assert_eq!(v["sections"]["Template"]["content"][0], "AWSTemplateFormatVersion: '2010-09-09'");

    let err = demo_get(
        GetArgs { sections: vec!["nope".into()], ..get_args("cfn", &["storefront-prod"]) },
        OutputFormat::Json,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), 2);
    assert!(err.message().contains("Resources"), "lists the real sections: {}", err.message());
}

#[tokio::test]
async fn get_output_has_no_key_hints() {
    let text = demo_get(get_args("lambda", &["orders-api"]), OutputFormat::Table).await.unwrap();
    let md = demo_get(get_args("lambda", &["orders-api"]), OutputFormat::Md).await.unwrap();
    for out in [&text, &md] {
        assert!(!out.to_lowercase().contains("press "), "{out}");
    }
    assert!(text.starts_with("Lambda Function: orders-api\n"));
    assert!(text.contains("── Code ──"));
}

#[tokio::test]
async fn get_every_demo_resource_settles() {
    // Every resource the demo account has, through its real pane: each must
    // resolve by id and every section must finish loading — a trigger that
    // never answers (or a pane get can't reach) fails here.
    for svc in [
        ServiceType::EC2,
        ServiceType::ECS,
        ServiceType::IAM,
        ServiceType::Lambda,
        ServiceType::CloudFormation,
        ServiceType::Elb,
        ServiceType::CloudTrail,
        ServiceType::Secrets,
        ServiceType::Ssm,
        ServiceType::Ecr,
        ServiceType::CloudWatch,
    ] {
        let (rows, _) = demo_list(svc).await.unwrap();
        // Per type, with --type: ids aren't unique across types (a CloudTrail
        // Insight and its event share one).
        for rtype in distinct_types(&rows) {
            let ids: Vec<&str> =
                rows.iter().filter(|r| r.resource_type() == rtype).map(|r| r.id()).collect();
            for chunk in ids.chunks(MAX_GET) {
                let args = GetArgs { resource_type: Some(rtype.clone()), ..get_args(svc.prefix(), chunk) };
                let v = demo_get_json(args).await;
                let docs = match v.get("resources") {
                    Some(all) => all.as_array().unwrap().clone(),
                    None => vec![v],
                };
                assert_eq!(docs.len(), chunk.len(), "{rtype}");
                for d in docs {
                    let unloaded: Vec<&String> = d["sections"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .filter(|(_, s)| s.is_null())
                        .map(|(k, _)| k)
                        .collect();
                    assert!(unloaded.is_empty(), "{rtype} {}: {unloaded:?}", d["resource"]["id"]);
                }
            }
        }
    }
}

#[tokio::test]
async fn get_never_fetches_a_secret_value() {
    // The CLI must not reach anything behind the TUI's `x` / `Y`. Every pane
    // over the demo's secret and SecureString parameter, all sections — then
    // no request in this process may have asked for a value.
    for (svc, ids) in [("secrets", vec!["prod/orders/db"]), ("ssm", vec!["/orders/db/password", "/orders/log-level"])] {
        let out = demo_get(get_args(svc, &ids), OutputFormat::Json).await.unwrap();
        assert!(out.contains("SecureString") || out.contains("prod/orders/db"));
    }
    let log = crate::demo::TEST_LOG.lock().unwrap();
    assert!(log.iter().any(|(s, op, _)| s == "ssm" && op == "GetParameterHistory"), "the panes ran");
    for (service, op, body) in log.iter() {
        assert!(
            !matches!(op.as_str(), "GetSecretValue" | "BatchGetSecretValue" | "GetParameter" | "GetParameters" | "GetParametersByPath"),
            "{service} {op} fetched a value"
        );
        assert!(!body.contains("\"WithDecryption\":true"), "{service} {op} decrypted: {body}");
    }
}

#[test]
fn headless_code_cannot_reach_the_reveal_keys() {
    // `get` drives the App through its event handler and section hooks,
    // never `handle_key` — which is where `x` / `Y` (secret reveal / copy)
    // live. Keep it that way.
    let src = include_str!("../headless.rs");
    for forbidden in ["handle_key", "fetch_secret_value", "fetch_parameter_value", "trigger_secret"] {
        assert!(!src.contains(forbidden), "headless.rs mentions {forbidden}");
    }
}

#[test]
fn get_parses_ids_and_repeatable_sections() {
    let cli = Cli::try_parse_from([
        "neboto", "get", "@ec2", "i-1", "i-2", "--section", "overview", "--section", "tags", "-t", "instance", "--wait", "5",
    ])
    .unwrap();
    let Some(Command::Get(a)) = cli.command else { panic!("not get") };
    assert_eq!(a.ids, ["i-1", "i-2"]);
    assert_eq!(a.sections, ["overview", "tags"]);
    assert_eq!(a.resource_type.as_deref(), Some("instance"));
    assert_eq!(a.wait, 5);
    assert!(Cli::try_parse_from(["neboto", "get", "@ec2"]).is_err(), "an id is required");
}

#[test]
fn skill_examples_parse() {
    // skills/neboto/SKILL.md teaches agents the CLI; every `neboto …` line in
    // its code blocks must still parse, so a renamed flag fails here rather
    // than leaving agents a broken recipe.
    let skill = include_str!("../../skills/neboto/SKILL.md");
    assert!(skill.starts_with("---\nname: neboto\ndescription: "), "frontmatter");
    let mut in_code = false;
    let mut checked = 0;
    for line in skill.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if !in_code || !line.starts_with("neboto ") {
            continue;
        }
        let command = line.split(" | ").next().unwrap();
        let argv = shell_words(command);
        if let Err(e) = Cli::try_parse_from(&argv) {
            panic!("SKILL.md example doesn't parse: {line}\n{e}");
        }
        assert!(Cli::try_parse_from(&argv).unwrap().command.is_some(), "{line}");
        checked += 1;
    }
    assert!(checked >= 5, "found only {checked} examples");
}

/// Split a command line the way a POSIX shell does for these examples:
/// whitespace-separated, single or double quotes group.
fn shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (None, c) => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

#[tokio::test]
async fn get_iam_policies_carries_the_documents() {
    // Permissions only names the policies; Policies is what they allow.
    let v = demo_get_json(GetArgs {
        sections: vec!["permissions".into(), "policies".into()],
        ..get_args("iam", &["github-actions-deploy"])
    })
    .await;
    let perms = &v["sections"]["Permissions"];
    assert!(perms["Managed Policies"]["AdministratorAccess"].as_str().unwrap().ends_with("/AdministratorAccess"));
    let admin = &v["sections"]["Policies"]["AdministratorAccess"];
    assert_eq!(admin["Type"], "AWS managed");
    let doc: serde_json::Value = serde_json::from_str(
        &admin["content"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join("\n"),
    )
    .unwrap();
    assert_eq!(doc["Statement"][0]["Action"], "*");

    let v = demo_get_json(GetArgs { sections: vec!["policies".into()], ..get_args("iam", &["orders-worker-task"]) }).await;
    assert_eq!(v["sections"]["Policies"]["sqs-consume-orders"]["Type"], "Inline");
    let text = v["sections"]["Policies"]["orders-dynamodb"]["content"].to_string();
    assert!(text.contains("123456789012"), "placeholders filled: {text}");
}

/// #106: instance profiles list with their roles (an empty one reads "no
/// role"), a role names the profiles wrapping it, and an instance's profile
/// resolves to that role.
#[tokio::test]
async fn instance_profiles_connect_roles_and_instances() {
    use crate::aws::services::iam::IamInstanceProfile;
    let (rows, _) = demo_list(ServiceType::IAM).await.unwrap();
    let profiles: Vec<&IamInstanceProfile> =
        rows.iter().filter_map(|r| r.as_any().downcast_ref::<IamInstanceProfile>()).collect();
    let web = profiles.iter().find(|p| p.name == "acme-web").expect("acme-web listed");
    assert_eq!(web.roles[0].0, "acme-web-ec2");
    let old = profiles.iter().find(|p| p.name == "batch-runner-old").expect("orphan listed");
    assert_eq!(old.state_label(), "no role");

    let v = demo_get_json(GetArgs {
        sections: vec!["overview".into()],
        resource_type: Some("IAM Role".into()),
        ..get_args("iam", &["acme-web-ec2"])
    })
    .await;
    let profiles = &v["sections"]["Overview"]["Instance Profiles"];
    assert!(profiles.to_string().contains("instance-profile/acme-web"), "{profiles}");

    let v = demo_get_json(GetArgs { sections: vec!["security".into()], ..get_args("ec2", &["web-1"]) }).await;
    assert!(v["sections"]["Security"].to_string().contains("acme-web-ec2"), "{}", v["sections"]["Security"]);
}

/// #71: the exporter's shape rules, against real panes — a repeated key is
/// an array (not `"X (2)"`), a group's count stays out of its key, and a row
/// heading indented rows nests them.
#[tokio::test]
async fn get_bodies_have_stable_keys() {
    // Stack events repeat the logical id: one array per resource.
    let v = demo_get_json(GetArgs { sections: vec!["events".into()], ..get_args("cfn", &["storefront-prod"]) }).await;
    let events = &v["sections"]["Events"];
    assert!(events["storefront-prod"].as_array().unwrap().len() > 1, "{events}");
    assert!(events.as_object().unwrap().keys().all(|k| !k.ends_with(" (2)")), "{events}");

    // Tasks: the group drops its count, each task id nests its detail.
    let v = demo_get_json(GetArgs { sections: vec!["tasks".into()], resource_type: Some("ECS Service".into()), ..get_args("ecs", &["storefront-web"]) }).await;
    let running = v["sections"]["Tasks"]["Running / Active"]["RUNNING"].as_array().unwrap();
    assert!(running.len() > 1);
    assert_eq!(running[0]["content"][0], "health: HEALTHY");

    // A policy's attachments: count as the summary, names inside.
    let v = demo_get_json(GetArgs { sections: vec!["attached to".into()], ..get_args("iam", &["storefront-web-s3"]) }).await;
    assert_eq!(v["sections"]["Attached To"]["Roles"]["content"], serde_json::json!(["storefront-web-task"]));
    assert_eq!(v["sections"]["Attached To"]["Users"], "None");

    // An empty inline group is its own key, not a row of the managed one.
    let v = demo_get_json(GetArgs { sections: vec!["permissions".into()], ..get_args("iam", &["storefront-web-task"]) }).await;
    let perms = &v["sections"]["Permissions"];
    assert!(perms["Managed Policies"].get("Inline Policies").is_none(), "{perms}");
    assert_eq!(perms["Inline Policies"]["content"], serde_json::json!(["(none)"]));

    // Lifecycle rules: each priority is an object with its evaluation.
    let v = demo_get_json(GetArgs { sections: vec!["lifecycle".into()], ..get_args("ecr", &["orders-worker"]) }).await;
    let rule = &v["sections"]["Lifecycle"]["Rules"]["Priority 1"];
    assert_eq!(rule["summary"], "expire untagged images 7 days after push");
    assert_eq!(rule["Matches"], "2 loaded images");

    // Log streams: no count in the key, no key hint in the content.
    let v = demo_get_json(GetArgs { sections: vec!["streams".into()], ..get_args("cw", &["/aws/lambda/orders-api"]) }).await;
    let streams = &v["sections"]["Streams"]["Streams"];
    assert!(streams.get("content").is_none(), "hint row dropped: {streams}");
    assert!(streams.as_object().unwrap().len() >= 3, "{streams}");
}

/// #193: fields already in a response we fetch, surfaced in the panes.
#[tokio::test]
async fn get_surfaces_fields_the_responses_already_carry() {
    // EC2: CPU options, lifecycle and tenancy in Details; IMDS in Security.
    let v = demo_get_json(GetArgs {
        sections: vec!["overview".into(), "security".into()],
        ..get_args("ec2", &["i-0a1b2c3d4e5f60001", "i-0a1b2c3d4e5f60002"])
    })
    .await;
    let web1 = &v["resources"][0]["sections"];
    let launch = &web1["Overview"]["Launch Config"];
    assert_eq!(launch["CPU"], "1 cores × 2 threads = 2 vCPUs", "{launch}");
    assert_eq!(launch["Lifecycle"], "On-Demand");
    assert_eq!(launch["Tenancy"], "default");
    assert_eq!(web1["Security"]["Instance Metadata (IMDS)"]["Tokens"], "IMDSv2 required");
    let web2 = &v["resources"][1]["sections"];
    assert_eq!(web2["Security"]["Instance Metadata (IMDS)"]["Tokens"], "⚠ IMDSv1 allowed (tokens optional)");

    // Security groups carry their owning account.
    let (rows, _) = demo_list(ServiceType::EC2).await.unwrap();
    let sg = rows.iter().find(|r| r.id().starts_with("sg-")).expect("a demo security group");
    assert!(sg.details().iter().any(|(k, v)| k == "Owner" && v == "123456789012"), "{:?}", sg.details());

    // ELB: the settings people look for, by name, above the raw list.
    let v = demo_get_json(GetArgs { sections: vec!["attributes".into()], ..get_args("elb", &["storefront-alb"]) }).await;
    let key = &v["sections"]["Attributes"]["Key Settings"];
    assert_eq!(key["Deletion Protection"], "enabled", "{key}");
    assert_eq!(key["Idle Timeout"], "60s (1m)");
    assert_eq!(v["sections"]["Attributes"]["All Attributes"]["deletion_protection.enabled"], "true");

    let v = demo_get_json(GetArgs {
        sections: vec!["attributes".into()],
        resource_type: Some("Target Group".into()),
        ..get_args("elb", &["storefront-web"])
    })
    .await;
    let key = &v["sections"]["Attributes"]["Key Settings"];
    assert_eq!(key["Stickiness"], "off", "{key}");
    assert_eq!(key["Deregistration Delay"], "300s (5m)");
    assert_eq!(key["Algorithm"], "round_robin");
    assert_eq!(key["Slow Start"], "off");
}

/// #106: an ALB's Details name the WAF web ACL protecting it, and warn when
/// an internet-facing one has none.
#[tokio::test]
async fn get_alb_names_its_web_acl() {
    let get = |name: &'static str| async move {
        let v = demo_get_json(GetArgs {
            sections: vec!["overview".into()],
            resource_type: Some("Load Balancer".into()),
            ..get_args("elb", &[name])
        })
        .await;
        v["sections"]["Overview"].clone()
    };
    let d = get("storefront-alb").await;
    assert_eq!(d["WAF Web ACL"]["summary"], "storefront-waf", "{d}");
    assert!(d["WAF Web ACL"]["ARN"].as_str().unwrap().contains(":regional/webacl/storefront-waf/"), "{d}");
    let d = get("legacy-admin-alb").await;
    assert!(d["WAF Web ACL"].as_str().unwrap().starts_with("⚠ none"), "{d}");
}

#[tokio::test]
async fn list_time_tags_reach_rows_without_a_pane() {
    // #29: CloudWatch has no tag call of its own; the Tagging API fills
    // alarms and log groups (by their `:*`-less ARN) during the list load.
    let (rows, warnings) = demo_list(ServiceType::CloudWatch).await.unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let a = LsArgs { filter: Some("tag:team=storefront".into()), ..args("cw") };
    let mut got: Vec<(String, String)> = filter(rows, &a)
        .iter()
        .map(|r| (r.resource_type().to_string(), r.name().to_string()))
        .collect();
    got.sort();
    assert_eq!(
        got,
        [
            ("CW Alarm".to_string(), "orders-api-errors".to_string()),
            ("CW Alarm".to_string(), "storefront-alb-5xx".to_string()),
            ("CW Log Group".to_string(), "/aws/lambda/orders-api".to_string()),
        ]
    );
}

#[tokio::test]
async fn get_carries_list_time_tags_through_the_app() {
    // `get` runs the TUI's own load path, so this covers the
    // `ListTagsLoaded` handler, not just `ls`'s drain loop.
    let v = demo_get_json(get_args("cw", &["orders-api-errors"])).await;
    assert_eq!(v["tags"]["team"], "storefront", "{}", v["tags"]);
}

#[tokio::test]
async fn list_time_tags_land_after_the_last_batch_and_before_completion() {
    // The TUI patches whichever list the stream filled when the tags arrive,
    // and the completion handler caches it — so the order is the contract.
    let clients = AwsClients::new_demo_for_test().await;
    let roles = vec!["OrganizationAccountAccessRole".to_string()];
    let services = App::build_services(&clients, None, &roles);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    services[&ServiceType::CloudWatch]
        .list_resources_streaming(tx, ServiceType::CloudWatch)
        .await
        .unwrap();
    let mut order = Vec::new();
    while let Ok(event) = rx.try_recv() {
        order.push(match event {
            Event::ResourcesPartiallyLoaded { .. } => "batch",
            Event::ListTagsLoaded { .. } => "tags",
            Event::ResourcesFullyLoaded { .. } => "done",
            _ => "other",
        });
    }
    let tags = order.iter().position(|e| *e == "tags").expect("tags sent");
    let last_batch = order.iter().rposition(|e| *e == "batch").expect("batches");
    assert!(last_batch < tags, "{order:?}");
    assert_eq!(order.last(), Some(&"done"), "{order:?}");
}

/// #106: a primary secret's Replication section lists each replica region
/// with its sync status, from `DescribeSecret` (metadata only).
#[tokio::test]
async fn get_secret_shows_replica_regions() {
    let v = demo_get_json(GetArgs { sections: vec!["replication".into()], ..get_args("secrets", &["prod/orders/db"]) }).await;
    let rep = &v["sections"]["Replication"];
    assert_eq!(rep["us-west-2"]["summary"], "InSync", "{rep}");
    assert_eq!(rep["eu-west-1"]["summary"], "Failed", "{rep}");
    assert!(rep["eu-west-1"]["Message"].as_str().unwrap().contains("KMS"), "{rep}");
}

/// #106: a prefix-list rule shows the CIDRs the `pl-` id stands for.
#[tokio::test]
async fn get_security_group_expands_prefix_list_rules() {
    let v = demo_get_json(GetArgs {
        sections: vec!["inbound".into()],
        resource_type: Some("Security Group".into()),
        ..get_args("ec2", &["reporting-db-sg"])
    })
    .await;
    let inbound = v["sections"]["Inbound"].to_string();
    assert!(inbound.contains("pl-0corpvpn00000001"), "{inbound}");
    assert!(inbound.contains("10.200.0.0/16"), "{inbound}");
    assert!(inbound.contains("172.31.240.0/20"), "{inbound}");
    assert!(!inbound.contains("Loading"), "{inbound}");
}

/// …and the list itself is in @vpc's Routing tab, where ⏎ on the rule lands.
#[tokio::test]
async fn get_prefix_list_lists_its_entries() {
    let v = demo_get_json(GetArgs {
        sections: vec!["entries".into()],
        resource_type: Some("Prefix List".into()),
        ..get_args("vpc", &["pl-0corpvpn00000001"])
    })
    .await;
    let entries = v["sections"]["Entries"].to_string();
    assert!(entries.contains("10.201.0.0/16"), "{entries}");
}

/// #193 part 2: Secrets Manager version stages ride `ListSecrets` — ids and
/// labels only, never a value.
#[tokio::test]
async fn get_secret_lists_its_version_stages() {
    let v = demo_get_json(GetArgs { sections: vec!["rotation".into()], ..get_args("secrets", &["prod/orders/db"]) }).await;
    let versions = &v["sections"]["Rotation"]["Versions"];
    assert_eq!(versions["AWSCURRENT"], "a1b2c3d4-0000-4000-8000-00000000c0de", "{versions}");
    assert_eq!(versions["AWSPREVIOUS"], "a1b2c3d4-0000-4000-8000-0000000000aa");
    let keys: Vec<&String> = versions.as_object().unwrap().keys().collect();
    assert_eq!(keys[0], "AWSCURRENT", "current first");
}

/// #106: a delegated StackSets admin sees service-managed stack sets only
/// through `CallAs=DELEGATED_ADMIN`, and every follow-up call has to repeat
/// it — the demo fixtures answer `DescribeStackSet` / `ListStackInstances`
/// for `org-guardrails` only when it's sent, so empty sections here mean the
/// `CallAs` was dropped somewhere.
#[tokio::test]
async fn get_delegated_admin_stack_set_carries_call_as() {
    let v = demo_get_json(get_args("cfn", &["org-guardrails"])).await;
    let config = v["sections"]["Overview"].to_string();
    assert!(config.contains("DELEGATED_ADMIN"), "{config}");
    assert!(config.contains("Enabled"), "auto-deployment from DescribeStackSet: {config}");
    let instances = v["sections"]["Instances"].to_string();
    assert!(instances.contains("555566667777"), "{instances}");
    assert!(!instances.contains('⚠'), "{instances}");

    // The self-managed set is unchanged: no Access row, its own detail.
    let v = demo_get_json(get_args("cfn", &["acme-config-baseline"])).await;
    let config = v["sections"]["Overview"].to_string();
    assert!(!config.contains("DELEGATED_ADMIN"), "{config}");
    assert!(config.contains("AWSCloudFormationStackSetExecutionRole"), "{config}");
}

// ── ls --regions (#92) ──────────────────────────────────────────────────────

#[test]
fn regions_flag_bare_listed_or_before_the_service() {
    let regions = |argv: &[&str]| match Cli::try_parse_from(argv).unwrap().command {
        Some(Command::Ls(a)) => (a.service, a.regions),
        _ => unreachable!(),
    };
    assert_eq!(regions(&["neboto", "ls", "@ec2"]), ("@ec2".into(), None));
    assert_eq!(regions(&["neboto", "ls", "@ec2", "--regions"]), ("@ec2".into(), Some(vec![String::new()])));
    assert_eq!(
        regions(&["neboto", "ls", "@ec2", "--regions=us-east-1,eu-west-1"]),
        ("@ec2".into(), Some(vec!["us-east-1".into(), "eu-west-1".into()]))
    );
    // `=` is required, so a bare flag never swallows the service.
    assert_eq!(regions(&["neboto", "ls", "--regions", "@ec2"]), ("@ec2".into(), Some(vec![String::new()])));
}

#[test]
fn fan_out_regions_explicit_configured_and_refused() {
    let none = Config::default();
    let bare = vec![String::new()];
    let current = Region::ApSoutheast2;
    // Explicit: exactly that list, deduped; a bad code is usage.
    let given = vec!["us-east-1".into(), "eu-west-1".into(), "us-east-1".into()];
    assert_eq!(
        fan_out_regions(&none, ServiceType::EC2, current, &given).unwrap(),
        vec![Region::UsEast1, Region::EuWest1]
    );
    let bad = vec!["mars-1".into()];
    assert_eq!(fan_out_regions(&none, ServiceType::EC2, current, &bad).unwrap_err().code(), 2);
    // Bare: config regions, the current one first when it isn't listed.
    let config: Config = toml::from_str(r#"regions = ["us-east-1", "eu-west-1"]"#).unwrap();
    assert_eq!(
        fan_out_regions(&config, ServiceType::EC2, current, &bare).unwrap(),
        vec![Region::ApSoutheast2, Region::UsEast1, Region::EuWest1]
    );
    assert_eq!(
        fan_out_regions(&config, ServiceType::EC2, Region::EuWest1, &bare).unwrap(),
        vec![Region::UsEast1, Region::EuWest1]
    );
    // Bare with no config, or a global service: usage, saying what to do.
    let err = fan_out_regions(&none, ServiceType::EC2, current, &bare).unwrap_err();
    assert_eq!(err.code(), 2);
    assert!(err.message().contains("regions = ["), "{}", err.message());
    assert_eq!(fan_out_regions(&config, ServiceType::IAM, current, &bare).unwrap_err().code(), 2);
}

#[test]
fn region_denies_are_told_apart_from_errors() {
    assert!(is_denied_message(
        "UnauthorizedOperation: You are not authorized to perform this operation. with an explicit deny in a service control policy"
    ));
    assert!(is_denied_message("AccessDeniedException: User is not authorized to perform: lambda:ListFunctions"));
    assert!(!is_denied_message("dispatch failure: io error: connection refused"));
}

async fn demo_ls_regions(regions: &[Region], args: &LsArgs, format: OutputFormat) -> String {
    let clients = AwsClients::new_demo_for_test().await;
    ls_regions(&Config::default(), &clients, ServiceType::EC2, regions, args, format)
        .await
        .unwrap()
}

#[tokio::test]
async fn ls_regions_lists_each_region_and_tags_every_row() {
    let (single, _) = demo_list(ServiceType::EC2).await.unwrap();
    let regions = [Region::UsEast1, Region::EuWest1];
    let doc: serde_json::Value =
        serde_json::from_str(&demo_ls_regions(&regions, &args("ec2"), OutputFormat::Json).await).unwrap();
    assert_eq!(doc["count"], single.len() * 2);
    assert!(doc.get("region").is_none(), "the single-region key would be a lie here");
    let per: Vec<_> = doc["regions"].as_array().unwrap().iter().collect();
    assert_eq!(per.len(), 2);
    for (o, want) in per.iter().zip(["us-east-1", "eu-west-1"]) {
        assert_eq!(o["region"], want);
        assert_eq!(o["status"], "ok");
        assert_eq!(o["count"], single.len());
        assert!(o["message"].is_null());
    }
    let resources = doc["resources"].as_array().unwrap();
    assert_eq!(resources[0]["region"], "us-east-1");
    assert_eq!(resources.last().unwrap()["region"], "eu-west-1");

    // --limit is across regions, not per region.
    let limited = LsArgs { limit: Some(3), ..args("ec2") };
    let doc: serde_json::Value =
        serde_json::from_str(&demo_ls_regions(&regions, &limited, OutputFormat::Json).await).unwrap();
    assert_eq!(doc["count"], 3);

    let table = demo_ls_regions(&regions, &args("ec2"), OutputFormat::Table).await;
    assert!(table.starts_with("REGION"), "{table}");
    let csv = demo_ls_regions(&regions, &args("ec2"), OutputFormat::Csv).await;
    assert!(csv.starts_with("Region,Type,ID,Name,State"), "{csv}");
    assert_eq!(csv.matches("\neu-west-1,").count(), single.len());
    let md = demo_ls_regions(&regions, &args("ec2"), OutputFormat::Md).await;
    assert!(md.contains("| Region | Type |"), "{md}");
}
