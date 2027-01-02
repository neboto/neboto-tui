//! The replay connector drives real SDK clients — these tests are the proof
//! that each wire format (EC2 query XML, awsJson, awsQuery XML, restJson,
//! RPC v2 CBOR) and the empty fallbacks deserialize, not just that a fixture
//! file exists.

use super::*;

async fn demo_config() -> aws_config::SdkConfig {
    aws_config::defaults(aws_config::BehaviorVersion::latest())
        .region(aws_config::Region::new(REGION))
        .credentials_provider(aws_sdk_ec2::config::Credentials::new("demo", "demo", None, None, "demo"))
        .http_client(http_client())
        .load()
        .await
}

#[test]
fn render_expands_placeholders_relative_to_now() {
    let now = 1_790_000_000;
    assert_eq!(render("{{account}}/{{region}}", "eu-west-1", now), "123456789012/eu-west-1");
    assert_eq!(render("{{epoch:now-15m}}", REGION, now), (now - 900).to_string());
    assert_eq!(render("{{iso:now}}", REGION, now), "2026-09-21T14:13:20.000Z");
    assert_eq!(render("{{epoch:now-1h+30s}}", REGION, now), (now - 3570).to_string());
    // Unknown tokens and unterminated braces pass through untouched.
    assert_eq!(render("{{nope}} {{", REGION, now), "{{nope}} {{");
}

#[test]
fn fixture_lookup_prefers_the_narrow_match() {
    let stopped = fixtures::find("ecs", "ListTasks", r#"{"cluster":"x","desiredStatus":"STOPPED"}"#).unwrap();
    assert!(stopped.contains("5d1e0c7a"));
    let running = fixtures::find("ecs", "ListTasks", r#"{"cluster":"x"}"#).unwrap();
    assert!(!running.contains("5d1e0c7a"));
    assert!(fixtures::find("ecs", "ListContainerInstances", "{}").is_none());
}

#[tokio::test]
async fn ec2_query_xml_fixtures_deserialize() {
    let ec2 = aws_sdk_ec2::Client::new(&demo_config().await);
    let resp = ec2.describe_instances().send().await.expect("DescribeInstances");
    let instances: Vec<_> = resp.reservations().iter().flat_map(|r| r.instances()).collect();
    assert_eq!(instances.len(), 3);
    assert_eq!(instances[0].instance_id(), Some("i-0a1b2c3d4e5f60001"));
    assert!(instances[0].launch_time().is_some(), "templated timestamp parses");
    assert_eq!(
        instances[2].state().and_then(|s| s.name()).map(|n| n.as_str()),
        Some("stopped")
    );

    let sgs = ec2.describe_security_groups().send().await.expect("DescribeSecurityGroups");
    let web = &sgs.security_groups()[0];
    let ssh = web.ip_permissions().iter().find(|p| p.from_port() == Some(22)).unwrap();
    assert_eq!(ssh.ip_ranges()[0].cidr_ip(), Some("0.0.0.0/0"), "the planted open SSH rule");

    let one = ec2
        .describe_security_groups()
        .group_ids("sg-0alb000000000003")
        .send()
        .await
        .expect("DescribeSecurityGroups by id");
    let ids: Vec<_> = one.security_groups().iter().filter_map(|g| g.group_id()).collect();
    assert_eq!(ids, ["sg-0alb000000000003"], "only the group asked for");

    let vols = ec2.describe_volumes().send().await.expect("DescribeVolumes");
    assert!(vols.volumes().iter().any(|v| v.attachments().is_empty()), "the orphaned volume");

    // No fixture → an empty success, not an error.
    let images = ec2.describe_images().send().await.expect("empty DescribeImages");
    assert!(images.images().is_empty());
}

#[tokio::test]
async fn rds_integrations_fixture_is_filtered_to_the_cluster() {
    let rds = aws_sdk_rds::Client::new(&demo_config().await);
    let clusters = rds.describe_db_clusters().send().await.expect("DescribeDBClusters");
    let arn = clusters.db_clusters()[0].db_cluster_arn().unwrap().to_string();
    let ints = crate::aws::services::rds::fetch_rds_integrations(rds, arn)
        .await
        .expect("DescribeIntegrations");
    let status: Vec<(&str, &str)> =
        ints.iter().map(|i| (i.name.as_str(), i.status.as_str())).collect();
    assert_eq!(
        status,
        vec![("orders-to-legacy-cluster", "failed"), ("orders-to-warehouse", "active")]
    );
    assert_eq!(ints[0].errors.len(), 1);
    assert!(ints[1].data_filter.is_some());
}

#[tokio::test]
async fn ecs_json_fixtures_deserialize_and_match_per_request() {
    let ecs = aws_sdk_ecs::Client::new(&demo_config().await);
    let clusters = ecs.list_clusters().send().await.expect("ListClusters");
    assert_eq!(clusters.cluster_arns().len(), 1);

    let svcs = ecs
        .describe_services()
        .cluster("acme-prod")
        .services("orders-worker")
        .send()
        .await
        .expect("DescribeServices");
    let worker = svcs.services().iter().find(|s| s.service_name() == Some("orders-worker")).unwrap();
    assert!(worker
        .deployments()
        .iter()
        .any(|d| d.rollout_state().map(|r| r.as_str()) == Some("FAILED")));
    assert!(worker.events()[0].created_at().is_some(), "epoch timestamps parse");

    let td = ecs
        .describe_task_definition()
        .task_definition("orders-worker:15")
        .send()
        .await
        .expect("DescribeTaskDefinition");
    let env = td.task_definition().unwrap().container_definitions()[0].environment();
    assert!(env.iter().any(|e| e.name() == Some("DB_URL")), "the renamed variable");

    let stopped = ecs
        .describe_tasks()
        .cluster("acme-prod")
        .tasks("arn:aws:ecs:us-east-1:123456789012:task/acme-prod/5d1e0c7a9b8f4e2d8c6a4b2e0f1d3c5a")
        .send()
        .await
        .expect("DescribeTasks");
    assert_eq!(stopped.tasks()[0].containers()[0].exit_code(), Some(1));

    let history = crate::aws::services::ecs::fetch_service_deployments(
        ecs.clone(),
        "arn:aws:ecs:us-east-1:123456789012:cluster/acme-prod".to_string(),
        "arn:aws:ecs:us-east-1:123456789012:service/acme-prod/orders-worker".to_string(),
    )
    .await
    .expect("deployment history");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].status, "ROLLBACK_SUCCESSFUL");
    assert!(history[0].rollback.is_some());
    assert_eq!(
        history[0].target_task_definition.as_deref().map(|t| t.rsplit('/').next().unwrap()),
        Some("orders-worker:15")
    );

    let none = ecs.list_container_instances().send().await.expect("empty JSON");
    assert!(none.container_instance_arns().is_empty());
}

#[tokio::test]
async fn awsquery_fixtures_and_empty_results_deserialize() {
    let config = demo_config().await;
    let sts = aws_sdk_sts::Client::new(&config);
    let me = sts.get_caller_identity().send().await.expect("GetCallerIdentity");
    assert_eq!(me.account(), Some(ACCOUNT));

    let iam = aws_sdk_iam::Client::new(&config);
    let roles = iam.list_roles().send().await.expect("ListRoles");
    assert!(roles.roles().iter().any(|r| r.role_name() == "github-actions-deploy"));
    let role = iam.get_role().role_name("orders-api-lambda").send().await.expect("GetRole");
    let role = role.role().unwrap();
    assert_eq!(role.role_name(), "orders-api-lambda", "the per-role fixture, not the first");
    assert!(role.role_last_used().is_some());
    let none = iam.list_saml_providers().send().await.expect("empty ListSAMLProviders");
    assert!(none.saml_provider_list().is_empty());

    let elb = aws_sdk_elasticloadbalancingv2::Client::new(&config);
    let lbs = elb.describe_load_balancers().send().await.expect("DescribeLoadBalancers");
    assert_eq!(lbs.load_balancers().len(), 2);
    let tgs = elb.describe_target_groups().send().await.expect("DescribeTargetGroups");
    let arn = tgs.target_groups()[0].target_group_arn().unwrap().to_string();
    assert!(arn.ends_with("targetgroup/storefront-web/0a1b2c3d4e5f6a7b"), "ECS points at this ARN");
    let health = elb
        .describe_target_health()
        .target_group_arn(arn)
        .send()
        .await
        .expect("DescribeTargetHealth");
    assert_eq!(health.target_health_descriptions().len(), 3);

    let cfn = aws_sdk_cloudformation::Client::new(&config);
    let stacks = cfn.describe_stacks().send().await.expect("DescribeStacks");
    assert!(stacks
        .stacks()
        .iter()
        .any(|s| s.stack_status().map(|s| s.as_str()) == Some("UPDATE_ROLLBACK_COMPLETE")));
    let drift = cfn
        .describe_stack_resource_drifts()
        .stack_name(stacks.stacks()[0].stack_id().unwrap())
        .send()
        .await
        .expect("DescribeStackResourceDrifts");
    assert_eq!(drift.stack_resource_drifts()[0].property_differences().len(), 1);
    let tpl = cfn.get_template().stack_name("storefront-prod").send().await.expect("GetTemplate");
    assert!(tpl.template_body().unwrap().contains("HealthCheckIntervalSeconds: 30"), "XML-escaped YAML");
}

#[tokio::test]
async fn beanstalk_fixtures_deserialize_with_a_cluster_mode_environment() {
    let eb = aws_sdk_elasticbeanstalk::Client::new(&demo_config().await);
    let envs = eb.describe_environments().send().await.expect("DescribeEnvironments");
    let tiers: Vec<_> = envs
        .environments()
        .iter()
        .map(|e| e.tier().and_then(|t| t.name()).unwrap_or_default())
        .collect();
    assert_eq!(tiers, ["WebServer", "Cluster"], "one Standard + one Cluster environment");
    let res = eb
        .describe_environment_resources()
        .environment_id("e-p0rtalcls1")
        .send()
        .await
        .expect("DescribeEnvironmentResources");
    let cluster = res.environment_resources().and_then(|r| r.cluster()).and_then(|c| c.cluster_arn());
    assert!(cluster.is_some_and(|a| a.ends_with(":cluster/eb-cluster-subnet-0a11prv")));
    let std_res = eb
        .describe_environment_resources()
        .environment_id("e-p0rtalstd1")
        .send()
        .await
        .expect("DescribeEnvironmentResources (Standard)");
    let std_res = std_res.environment_resources().unwrap();
    assert!(std_res.cluster().is_none());
    assert_eq!(std_res.auto_scaling_groups().len(), 1);
    let cfg = eb
        .describe_configuration_settings()
        .application_name("acme-portal")
        .environment_name("portal-next")
        .send()
        .await
        .expect("DescribeConfigurationSettings");
    assert!(cfg.configuration_settings()[0]
        .option_settings()
        .iter()
        .any(|o| o.namespace() == Some("aws:elasticbeanstalk:eks") && o.option_name() == Some("node-role")));
    let health = eb
        .describe_environment_health()
        .environment_id("e-p0rtalstd1")
        .send()
        .await
        .expect("DescribeEnvironmentHealth");
    assert_eq!(health.color(), Some("Red"));
    let inst = eb
        .describe_instances_health()
        .environment_id("e-p0rtalstd1")
        .send()
        .await
        .expect("DescribeInstancesHealth");
    assert_eq!(inst.instance_health_list().len(), 2);
    let acts = eb
        .describe_environment_managed_actions()
        .environment_id("e-p0rtalstd1")
        .send()
        .await
        .expect("DescribeEnvironmentManagedActions");
    assert_eq!(acts.managed_actions().len(), 1);
    let versions = eb.describe_application_versions().send().await.expect("DescribeApplicationVersions");
    assert_eq!(versions.application_versions().len(), 3);
}

#[tokio::test]
async fn rest_json_fixtures_route_by_path_and_can_fail() {
    let lambda = aws_sdk_lambda::Client::new(&demo_config().await);
    let fns = lambda.list_functions().send().await.expect("ListFunctions");
    assert_eq!(fns.functions().len(), 4);
    let f = lambda.get_function().function_name("nightly-report").send().await.expect("GetFunction");
    assert_eq!(
        f.configuration().and_then(|c| c.runtime()).map(|r| r.as_str()),
        Some("python3.9"),
        "the per-function fixture"
    );
    let providers = lambda.list_capacity_providers().send().await.expect("ListCapacityProviders");
    assert_eq!(providers.capacity_providers().len(), 2);
    let on_it = crate::aws::services::lambda::fetch_capacity_provider_functions(lambda.clone(), "orders-steady".into())
        .await
        .expect("ListFunctionVersionsByCapacityProvider");
    assert_eq!(on_it.len(), 3);
    let err = lambda
        .get_function_event_invoke_config()
        .function_name("orders-api")
        .send()
        .await
        .expect_err("a !status 404 fixture is an error");
    assert!(err.into_service_error().is_resource_not_found_exception());
}

#[tokio::test]
async fn cost_group_key_fixtures_deserialize() {
    let ce = aws_sdk_costexplorer::Client::new(&demo_config().await);
    let keys = crate::aws::services::cost::fetch_cost_tag_keys(ce.clone()).await.expect("GetTags");
    assert_eq!(keys, ["CostCenter", "env", "team"]);
    let cats = crate::aws::services::cost::fetch_cost_category_names(ce)
        .await
        .expect("ListCostCategoryDefinitions");
    assert_eq!(cats, ["Team"]);
}

#[tokio::test]
async fn cost_anomalies_fixture_deserializes() {
    let ce = aws_sdk_costexplorer::Client::new(&demo_config().await);
    let interval = aws_sdk_costexplorer::types::AnomalyDateInterval::builder()
        .start_date("2026-01-01")
        .build()
        .unwrap();
    let resp = ce.get_anomalies().date_interval(interval).send().await.expect("GetAnomalies");
    assert_eq!(resp.anomalies().len(), 3);
    let first = &resp.anomalies()[0];
    assert_eq!(first.dimension_value(), Some("AmazonCloudWatch"));
    assert_eq!(first.root_causes().len(), 2);
    assert!(first.impact().unwrap().total_impact() > 100.0);
    assert!(first.anomaly_end_date().is_none(), "the CloudWatch anomaly is ongoing");
}

#[tokio::test]
async fn cloudtrail_and_logs_fixtures_deserialize() {
    let config = demo_config().await;
    let ct = aws_sdk_cloudtrail::Client::new(&config);
    let attr = aws_sdk_cloudtrail::types::LookupAttribute::builder()
        .attribute_key(aws_sdk_cloudtrail::types::LookupAttributeKey::ResourceName)
        .attribute_value("sg-0web0000000000001")
        .build()
        .unwrap();
    let evs = ct.lookup_events().lookup_attributes(attr).send().await.expect("LookupEvents");
    let e = &evs.events()[0];
    assert_eq!(e.event_name(), Some("AuthorizeSecurityGroupIngress"));
    assert!(e.event_time().is_some());
    assert!(e.cloud_trail_event().unwrap().contains("temp debug access"));

    let logs = aws_sdk_cloudwatchlogs::Client::new(&config);
    let groups = logs.describe_log_groups().send().await.expect("DescribeLogGroups");
    assert!(groups.log_groups().iter().all(|g| g.creation_time().unwrap_or(0) > 1_000_000_000_000), "ms");
    let tail = logs
        .filter_log_events()
        .log_group_name("/aws/lambda/orders-api")
        .start_time(chrono::Utc::now().timestamp_millis() - 60_000)
        .send()
        .await
        .expect("generated FilterLogEvents");
    assert!(tail.events().len() >= 39);
}

/// CloudWatch speaks Smithy RPC v2 CBOR (#170): the JSON fixtures go out as
/// CBOR, timestamps tagged and thresholds as floats, and the request body is
/// decoded so `when` picks each alarm's own history.
#[tokio::test]
async fn cloudwatch_cbor_fixtures_deserialize_and_match_per_request() {
    let cw = aws_sdk_cloudwatch::Client::new(&demo_config().await);
    let alarms = cw.describe_alarms().send().await.expect("DescribeAlarms");
    let names: Vec<_> = alarms.metric_alarms().iter().filter_map(|a| a.alarm_name()).collect();
    assert_eq!(names, ["orders-api-errors", "storefront-alb-5xx", "orders-worker-running-tasks"]);
    let first = &alarms.metric_alarms()[0];
    assert_eq!(first.threshold(), Some(5.0));
    assert_eq!(first.period(), Some(60));
    assert_eq!(first.dimensions()[0].value(), Some("orders-api"));
    let updated = first.state_updated_timestamp().expect("tagged timestamp").secs();
    assert!((chrono::Utc::now().timestamp() - updated - 22 * 60).abs() < 120, "now-22m");

    for (alarm, items, newest) in [
        ("orders-api-errors", 3, "Alarm updated from OK to ALARM"),
        ("orders-worker-running-tasks", 2, "Alarm updated from ALARM to OK"),
    ] {
        let history = cw
            .describe_alarm_history()
            .alarm_name(alarm)
            .history_item_type(aws_sdk_cloudwatch::types::HistoryItemType::StateUpdate)
            .send()
            .await
            .expect("DescribeAlarmHistory");
        let rows = history.alarm_history_items();
        assert_eq!(rows.len(), items, "{alarm}");
        assert!(rows.iter().all(|r| r.alarm_name() == Some(alarm)), "{alarm}: its own history");
        assert_eq!(rows[0].history_summary(), Some(newest));
    }

    // No fixture: the empty map is still a valid response.
    let none = cw.describe_alarm_history().alarm_name("no-such-alarm").send().await.expect("empty");
    assert!(none.alarm_history_items().is_empty());
}

/// Every stored response, rendered, is well-formed: JSON parses and XML tags
/// balance. The SDK tests above exercise a sample per protocol; this catches
/// a hand edit that breaks a fixture no test happens to request.
#[test]
fn every_fixture_renders_to_well_formed_output() {
    assert!(xml_balanced("<a><b/><c x=\"1\">t</c></a>").is_ok());
    assert!(xml_balanced("<a><b></a>").is_err(), "the checker catches a dropped close");
    for f in fixtures::FIXTURES {
        let rendered = render(f.body, REGION, 1_790_000_000);
        let (_, body) = split_status(rendered);
        let what = format!("{} {} (when {:?})", f.service, f.operation, f.when);
        assert!(!body.contains("{{"), "{what}: unexpanded placeholder");
        // A blob-payload operation answers with raw bytes, not a document.
        if RAW_PAYLOAD_OPS.contains(&(f.service, f.operation)) {
            assert!(!body.trim().is_empty(), "{what}: empty raw payload");
            continue;
        }
        if body.trim_start().starts_with('<') {
            if let Err(e) = xml_balanced(&body) {
                panic!("{what}: {e}");
            }
        } else if let Err(e) = serde_json::from_str::<serde_json::Value>(&body) {
            panic!("{what}: {e}");
        }
    }
}

/// Fixtures whose operation returns its output as a raw payload (an
/// `@httpPayload` blob) — the body is the bytes themselves, so neither the
/// JSON nor the XML check applies.
const RAW_PAYLOAD_OPS: &[(&str, &str)] = &[("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/schema")];

/// Open/close tags pair up, in order. Not a parser — enough to catch a
/// dropped or mistyped closing tag.
fn xml_balanced(xml: &str) -> Result<(), String> {
    let mut stack: Vec<&str> = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        let end = rest[start..].find('>').ok_or("unterminated tag")? + start;
        let tag = &rest[start + 1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            match stack.pop() {
                Some(open) if open == name => {}
                other => return Err(format!("</{name}> closes {other:?}")),
            }
        } else {
            stack.push(tag.split_whitespace().next().unwrap_or(tag));
        }
    }
    match stack.as_slice() {
        [] => Ok(()),
        open => Err(format!("unclosed {open:?}")),
    }
}

#[tokio::test]
async fn appsync_fixtures_deserialize_and_keys_are_masked() {
    let c = aws_sdk_appsync::Client::new(&demo_config().await);
    let apis = c.list_graphql_apis().send().await.expect("ListGraphqlApis");
    assert_eq!(apis.graphql_apis().len(), 1);
    let id = apis.graphql_apis()[0].api_id().unwrap().to_string();
    let ds = crate::aws::services::appsync::fetch_data_sources(c.clone(), id.clone()).await.expect("ListDataSources");
    assert!(ds.iter().any(|d| d.dynamodb_table.as_deref() == Some("catalog")));
    let r = crate::aws::services::appsync::fetch_resolvers(c.clone(), id.clone()).await.expect("resolvers");
    assert_eq!(r.resolvers.len(), 3, "Query.order, Query.product, Mutation.placeOrder");
    assert_eq!(r.types_total, 4, "enum + input skipped");
    assert!(r.failed_types.is_empty());
    assert_eq!(r.resolvers[0].type_name, "Query");
    let keys = crate::aws::services::appsync::fetch_api_keys(c.clone(), id.clone()).await.expect("ListApiKeys");
    assert_eq!(keys.len(), 3);
    assert!(keys.iter().all(|k| k.masked_id.starts_with("da2-…") && k.masked_id.chars().count() == 9));
    let schema = crate::aws::services::appsync::fetch_schema(c, id).await.expect("GetIntrospectionSchema");
    assert!(schema.contains("type Mutation"));
}

#[tokio::test]
async fn s3control_routes_past_the_account_id_host_label() {
    // `<account>.s3-control.<region>.amazonaws.com` — the account id label
    // must not be taken for the service, or this falls through to an empty
    // reply that the restXml root-element check rejects.
    let client = aws_sdk_s3control::Client::new(&demo_config().await);
    let aps = crate::aws::services::s3::fetch_bucket_access_points(
        client,
        "123456789012".to_string(),
        "any-bucket".to_string(),
    )
    .await
    .expect("ListAccessPoints");
    assert!(aps.is_empty());
}

/// DynamoDB end to end: a real SDK client through the demo connector, with
/// the item browser's own compiler and page reader — so a query typed in
/// `--demo` really filters (`ddb.rs`), and every response deserializes.
#[tokio::test]
async fn dynamodb_tables_and_queries_through_the_sdk() {
    use crate::aws::services::dynamodb::{query, read_page, DdbTable};
    use aws_sdk_dynamodb::types::AttributeValue;
    let ddb = aws_sdk_dynamodb::Client::new(&demo_config().await);

    let names = ddb.list_tables().send().await.expect("ListTables");
    assert_eq!(names.table_names(), ["catalog", "orders"]);
    let desc = ddb.describe_table().table_name("orders").send().await.expect("DescribeTable");
    let table = DdbTable::from_sdk(desc.table().expect("table"));
    assert_eq!(table.gsis.len(), 2);
    assert_eq!(table.read_capacity, Some(5));
    let ttl = ddb.describe_time_to_live().table_name("orders").send().await.expect("TTL");
    assert_eq!(ttl.time_to_live_description().and_then(|t| t.attribute_name()), Some("expiresAt"));
    let missing = ddb.describe_table().table_name("nope").send().await;
    assert!(missing.is_err(), "an unknown table is ResourceNotFound, not an empty table");

    let indexes = table.queryable_indexes();
    let plan = query::plan(r#"pk = "USER#42" and sk begins_with "ORDER#" and total > 100"#, &indexes, None).unwrap();
    assert!(plan.query);
    let page = read_page(&ddb, "orders", &plan, None, 1_000).await.expect("Query");
    assert_eq!(page.scanned, 6, "USER#42's six orders, filtered after");
    assert!(page.consumed > 0.0);
    for item in &page.items {
        let Some(AttributeValue::N(total)) = item.get("total") else { panic!("numeric total") };
        assert!(total.parse::<f64>().unwrap() > 100.0);
    }

    // The planner sends `status = …` to the byStatus GSI.
    let plan = query::plan("status = pending", &indexes, None).unwrap();
    assert_eq!(plan.index_name.as_deref(), Some("byStatus"));
    let page = read_page(&ddb, "orders", &plan, None, 50).await.expect("Query byStatus");
    assert!(!page.items.is_empty());
    assert!(page.items.iter().all(|i| i.get("status") == Some(&AttributeValue::S("pending".into()))));

    // A Scan pages with a cursor.
    let plan = query::plan("", &indexes, None).unwrap();
    let first = read_page(&ddb, "orders", &plan, None, 50).await.expect("Scan");
    assert_eq!(first.items.len(), 50);
    let next = read_page(&ddb, "orders", &plan, first.last_key.clone(), 50).await.expect("Scan page 2");
    assert!(next.items.iter().all(|i| !first.items.contains(i)));
}

#[tokio::test]
async fn dynamodb_arn_calls_route_past_the_account_based_endpoint() {
    // An ARN-addressed call goes to `<account>.ddb.<region>.amazonaws.com`;
    // the `ddb` label must still find the `dynamodb` fixtures.
    let ddb = aws_sdk_dynamodb::Client::new(&demo_config().await);
    let arn = format!("arn:aws:dynamodb:us-east-1:{}:table/orders", super::ACCOUNT);
    let jobs = crate::aws::services::dynamodb::fetch_ddb_jobs(ddb, arn).await.expect("jobs");
    let exports = jobs.exports.expect("ListExports");
    assert_eq!(exports.len(), 2);
    assert!(exports.iter().any(|e| e.status == "COMPLETED" && e.item_count == Some(48211)));
}

#[tokio::test]
async fn dynamodb_auto_scaling_through_the_sdk() {
    use crate::aws::services::dynamodb::fetch_ddb_app_autoscaling;
    let client = aws_sdk_applicationautoscaling::Client::new(&demo_config().await);
    let s = fetch_ddb_app_autoscaling(client.clone(), "catalog".into(), vec![]).await.expect("catalog");
    let (read, write) = (s.read.expect("read"), s.write.expect("write"));
    assert_eq!((read.min, read.max, read.target), (Some(10), Some(200), Some(70.0)));
    assert_eq!((write.min, write.max, write.target), (Some(2), Some(20), Some(70.0)));
    assert!(read.notes.is_empty() && s.policy_error.is_none());

    // No target: a row per index all the same, reading as fixed capacity.
    let s = fetch_ddb_app_autoscaling(client, "orders".into(), vec!["byStatus".into()]).await.expect("orders");
    assert_eq!((s.read, s.write), (None, None));
    assert_eq!(s.indexes, vec![("byStatus".to_string(), None, None)]);
}
