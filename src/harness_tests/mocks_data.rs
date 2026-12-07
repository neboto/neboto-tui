//! Mock resources for the layer-2 harness — see mod.rs.
use super::Mock;
use crate::aws::service::ServiceType;
use crate::aws::services as svc;
use std::collections::HashMap;

pub(super) fn mocks() -> Vec<Mock> {
    vec![
        (
            ServiceType::Synthetics,
            "SynCanary",
            Box::new(svc::synthetics::SynCanary::from_sdk(
                &aws_sdk_synthetics::types::Canary::builder()
                    .id("0mock-canary-id")
                    .name("mock-canary")
                    .status(
                        aws_sdk_synthetics::types::CanaryStatus::builder()
                            .state(aws_sdk_synthetics::types::CanaryState::Running)
                            .build(),
                    )
                    .runtime_version("syn-nodejs-puppeteer-9.1")
                    .engine_arn("arn:aws:lambda:us-east-1:123456789012:function:cwsyn-mock-canary-0mock:1")
                    .build(),
            )),
        ),
        (
            ServiceType::Budgets,
            "BudgetItem",
            Box::new(svc::budgets::BudgetItem::from_sdk(
                "123456789012",
                &aws_sdk_budgets::types::Budget::builder()
                    .budget_name("mock-budget")
                    .budget_type(aws_sdk_budgets::types::BudgetType::Cost)
                    .time_unit(aws_sdk_budgets::types::TimeUnit::Monthly)
                    .build()
                    .expect("mock budget builds"),
            )),
        ),
        (
            ServiceType::Invoices,
            "Invoice",
            Box::new(svc::invoicing::Invoice::from_sdk(
                &aws_sdk_invoicing::types::InvoiceSummary::builder()
                    .invoice_id("mock-invoice")
                    .build(),
            )),
        ),
        (
            ServiceType::Batch,
            "BatchJobQueue",
            Box::new(svc::batch::BatchJobQueue::from_sdk(
                &aws_sdk_batch::types::JobQueueDetail::builder()
                    .job_queue_name("mock-queue")
                    .build(),
            )),
        ),
        (
            ServiceType::Batch,
            "BatchComputeEnv",
            Box::new(svc::batch::BatchComputeEnv::from_sdk(
                &aws_sdk_batch::types::ComputeEnvironmentDetail::builder()
                    .compute_environment_name("mock-ce")
                    .build(),
            )),
        ),
        (
            ServiceType::Batch,
            "BatchJob",
            Box::new(svc::batch::BatchJob::from_sdk(
                &aws_sdk_batch::types::JobDetail::builder()
                    .job_id("mock-job-id")
                    .job_name("mock-job")
                    .build(),
            )),
        ),
        (
            ServiceType::Batch,
            "BatchJobDefinition",
            Box::new(svc::batch::BatchJobDefinition::from_sdk(
                &aws_sdk_batch::types::JobDefinition::builder()
                    .job_definition_name("mock-def")
                    .revision(1)
                    .build(),
            )),
        ),
        (
            ServiceType::Redshift,
            "RedshiftCluster",
            Box::new(svc::redshift::RedshiftCluster::from_sdk(
                &aws_sdk_redshift::types::Cluster::builder()
                    .cluster_identifier("mock-cluster")
                    .build(),
            )),
        ),
        (
            ServiceType::Redshift,
            "RedshiftWorkgroup",
            Box::new(svc::redshift::RedshiftWorkgroup::from_sdk(
                &aws_sdk_redshiftserverless::types::Workgroup::builder()
                    .workgroup_name("mock-wg")
                    .build(),
                None,
            )),
        ),
        (
            ServiceType::XRay,
            "XRayNode",
            Box::new(
                svc::xray::XRayNode::from_graph(
                    &[aws_sdk_xray::types::Service::builder()
                        .reference_id(0)
                        .name("mock-api")
                        .r#type("AWS::Lambda::Function")
                        .build()],
                    svc::xray::XRayWindow::OneHour,
                )
                .remove(0),
            ),
        ),
        (
            ServiceType::XRay,
            "XRayTrace",
            Box::new(svc::xray::XRayTrace::from_sdk(
                &aws_sdk_xray::types::TraceSummary::builder()
                    .id("1-5f000000-abcdef0123456789abcdef01")
                    .build(),
            )),
        ),
        (
            ServiceType::Mq,
            "MqBroker",
            Box::new(svc::mq::MqBroker::from_describe(
                &aws_sdk_mq::operation::describe_broker::DescribeBrokerOutput::builder()
                    .broker_arn("arn:aws:mq:us-east-1:123456789012:broker:mock-broker:b-0mock")
                    .broker_id("b-0mock")
                    .broker_name("mock-broker")
                    .broker_state(aws_sdk_mq::types::BrokerState::Running)
                    .engine_type(aws_sdk_mq::types::EngineType::Activemq)
                    .engine_version("5.18")
                    .deployment_mode(aws_sdk_mq::types::DeploymentMode::SingleInstance)
                    .host_instance_type("mq.m5.large")
                    .build(),
            )),
        ),
        (
            ServiceType::Mq,
            "MqConfiguration",
            Box::new(svc::mq::MqConfiguration::from_sdk(
                &aws_sdk_mq::types::Configuration::builder()
                    .arn("arn:aws:mq:us-east-1:123456789012:configuration:c-0mock")
                    .id("c-0mock")
                    .name("mock-config")
                    .engine_type(aws_sdk_mq::types::EngineType::Activemq)
                    .engine_version("5.18")
                    .build(),
            )),
        ),
        (
            ServiceType::ApiPortal,
            "ApiInventoryItem",
            Box::new(svc::apiportal::ApiInventoryItem::from_sdk(
                &aws_sdk_apiportal::types::ApiInventoryItem::builder()
                    .method(aws_sdk_apiportal::types::HttpMethod::Get)
                    .host("api.example.com")
                    .port(443)
                    .path("/v1/mock")
                    .account_id("123456789012")
                    .resource_arn("arn:aws:apigateway:us-east-1::/restapis/abc123/stages/prod")
                    .region("us-east-1")
                    .discovery_source(aws_sdk_apiportal::types::DiscoverySource::ApiGateway)
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::ApiPortal,
            "ManagedApi",
            Box::new(svc::apiportal::ManagedApi::from_get(
                &aws_sdk_apiportal::operation::get_managed_api::GetManagedApiOutput::builder()
                    .managed_api_id("ma-mock")
                    .managed_api_arn("arn:aws:apiportal:us-east-1:123456789012:managed-api/ma-mock")
                    .created_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                    .updated_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::ApiPortal,
            "ApiPortal",
            Box::new(svc::apiportal::ApiPortal::from_sdk(
                &aws_sdk_apiportal::types::PortalSummary::builder()
                    .portal_id("p-mock")
                    .portal_arn("arn:aws:apiportal:us-east-1:123456789012:portal/p-mock")
                    .set_included_product_arns(Some(vec![]))
                    .updated_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::ApiPortal,
            "ApiProduct",
            Box::new(svc::apiportal::ApiProduct::from_sdk(
                &aws_sdk_apiportal::types::ProductSummary::builder()
                    .product_id("pr-mock")
                    .product_arn("arn:aws:apiportal:us-east-1:123456789012:product/pr-mock")
                    .display_name("mock-product")
                    .description("")
                    .updated_at(aws_smithy_types::DateTime::from_secs(1_700_000_000))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::ApiPortal,
            "ApiDiscovery",
            Box::new(svc::apiportal::ApiDiscovery::account()),
        ),
        (
            ServiceType::DataSync,
            "DataSyncTask",
            Box::new(svc::datasync::DataSyncTask::from_describe(
                &aws_sdk_datasync::operation::describe_task::DescribeTaskOutput::builder()
                    .task_arn("arn:aws:datasync:us-east-1:123456789012:task/task-0mock")
                    .name("mock-task")
                    .status(aws_sdk_datasync::types::TaskStatus::Available)
                    .build(),
                "arn:aws:datasync:us-east-1:123456789012:task/task-0mock",
                &HashMap::new(),
            )),
        ),
        (
            ServiceType::DataSync,
            "DataSyncLocation",
            Box::new(
                svc::datasync::DataSyncLocation::from_sdk(
                    &aws_sdk_datasync::types::LocationListEntry::builder()
                        .location_arn("arn:aws:datasync:us-east-1:123456789012:location/loc-0mock")
                        .location_uri("s3://mock-bucket/prefix/")
                        .build(),
                )
                .unwrap(),
            ),
        ),
        (
            ServiceType::DataSync,
            "DataSyncAgent",
            Box::new(svc::datasync::DataSyncAgent::from_list_entry(
                &aws_sdk_datasync::types::AgentListEntry::builder()
                    .agent_arn("arn:aws:datasync:us-east-1:123456789012:agent/agent-0mock")
                    .name("mock-agent")
                    .status(aws_sdk_datasync::types::AgentStatus::Online)
                    .build(),
            )),
        ),
        (
            ServiceType::Dms,
            "DmsTask",
            Box::new(svc::dms::DmsTask::from_sdk(
                &aws_sdk_databasemigration::types::ReplicationTask::builder()
                    .replication_task_identifier("mock-task")
                    .replication_task_arn("arn:aws:dms:us-east-1:123456789012:task:MOCKTASK")
                    .status("running")
                    .build(),
                &HashMap::new(),
                &HashMap::new(),
            )),
        ),
        (
            ServiceType::Dms,
            "DmsInstance",
            Box::new(svc::dms::DmsInstance::from_sdk(
                &aws_sdk_databasemigration::types::ReplicationInstance::builder()
                    .replication_instance_identifier("mock-rep")
                    .replication_instance_arn("arn:aws:dms:us-east-1:123456789012:rep:MOCKREP")
                    .build(),
            )),
        ),
        (
            ServiceType::Dms,
            "DmsEndpoint",
            Box::new(svc::dms::DmsEndpoint::from_sdk(
                &aws_sdk_databasemigration::types::Endpoint::builder()
                    .endpoint_identifier("mock-endpoint")
                    .endpoint_arn("arn:aws:dms:us-east-1:123456789012:endpoint:MOCKEP")
                    .build(),
            )),
        ),
        (
            ServiceType::Dms,
            "DmsServerless",
            Box::new(svc::dms::DmsServerless::from_sdk(
                &aws_sdk_databasemigration::types::ReplicationConfig::builder()
                    .replication_config_identifier("mock-sl")
                    .replication_config_arn(
                        "arn:aws:dms:us-east-1:123456789012:replication-config:MOCKSL",
                    )
                    .build(),
                None,
                &HashMap::new(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsInstance",
            Box::new(svc::rds::RdsInstance::from_sdk(
                &aws_sdk_rds::types::DbInstance::builder()
                    .db_instance_identifier("mock-db")
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsCluster",
            Box::new(svc::rds::RdsCluster::from_sdk(
                &aws_sdk_rds::types::DbCluster::builder()
                    .db_cluster_identifier("mock-cluster")
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsSnapshot",
            Box::new(svc::rds::RdsSnapshot::from_db(
                &aws_sdk_rds::types::DbSnapshot::builder()
                    .db_snapshot_identifier("mock-snap")
                    .db_instance_identifier("mock-db")
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsParamGroup",
            Box::new(svc::rds::RdsParamGroup::from_sdk(
                &aws_sdk_rds::types::DbParameterGroup::builder()
                    .db_parameter_group_name("mock-pg")
                    .db_parameter_group_family("postgres16")
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsProxy",
            Box::new(svc::rds::RdsProxy::from_sdk(
                &aws_sdk_rds::types::DbProxy::builder()
                    .db_proxy_name("mock-proxy")
                    .engine_family("POSTGRESQL")
                    .status(aws_sdk_rds::types::DbProxyStatus::Available)
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsOptionGroup",
            Box::new(svc::rds::RdsOptionGroup::from_sdk(
                &aws_sdk_rds::types::OptionGroup::builder()
                    .option_group_name("mock-og")
                    .engine_name("mysql")
                    .build(),
            )),
        ),
        (
            ServiceType::RDS,
            "RdsSubnetGroup",
            Box::new(svc::rds::RdsSubnetGroup::from_sdk(
                &aws_sdk_rds::types::DbSubnetGroup::builder()
                    .db_subnet_group_name("mock-sng")
                    .vpc_id("vpc-123")
                    .build(),
            )),
        ),
        (
            ServiceType::DocumentDB,
            "DocDbCluster",
            Box::new(
                svc::rds::RdsCluster::from_sdk(
                    &aws_sdk_rds::types::DbCluster::builder()
                        .db_cluster_identifier("mock-docdb")
                        .engine("docdb")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::DocDb),
            ),
        ),
        (
            ServiceType::DocumentDB,
            "DocDbInstance",
            Box::new(
                svc::rds::RdsInstance::from_sdk(
                    &aws_sdk_rds::types::DbInstance::builder()
                        .db_instance_identifier("mock-docdb-1")
                        .db_cluster_identifier("mock-docdb")
                        .engine("docdb")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::DocDb),
            ),
        ),
        (
            ServiceType::DocumentDB,
            "DocDbSnapshot",
            Box::new(
                svc::rds::RdsSnapshot::from_cluster(
                    &aws_sdk_rds::types::DbClusterSnapshot::builder()
                        .db_cluster_snapshot_identifier("mock-docdb-snap")
                        .db_cluster_identifier("mock-docdb")
                        .engine("docdb")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::DocDb),
            ),
        ),
        (
            ServiceType::DocumentDB,
            "DocDbParamGroup",
            Box::new(
                svc::rds::RdsParamGroup::from_cluster_sdk(
                    &aws_sdk_rds::types::DbClusterParameterGroup::builder()
                        .db_cluster_parameter_group_name("mock-docdb-pg")
                        .db_parameter_group_family("docdb5.0")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::DocDb),
            ),
        ),
        (
            ServiceType::DocumentDB,
            "DocDbSubnetGroup",
            Box::new(
                svc::rds::RdsSubnetGroup::from_sdk(
                    &aws_sdk_rds::types::DbSubnetGroup::builder()
                        .db_subnet_group_name("mock-docdb-sng")
                        .vpc_id("vpc-123")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::DocDb),
            ),
        ),
        (
            ServiceType::Neptune,
            "NeptuneCluster",
            Box::new(
                svc::rds::RdsCluster::from_sdk(
                    &aws_sdk_rds::types::DbCluster::builder()
                        .db_cluster_identifier("mock-neptune")
                        .engine("neptune")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::Neptune),
            ),
        ),
        (
            ServiceType::Neptune,
            "NeptuneInstance",
            Box::new(
                svc::rds::RdsInstance::from_sdk(
                    &aws_sdk_rds::types::DbInstance::builder()
                        .db_instance_identifier("mock-neptune-1")
                        .db_cluster_identifier("mock-neptune")
                        .engine("neptune")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::Neptune),
            ),
        ),
        (
            ServiceType::Neptune,
            "NeptuneSnapshot",
            Box::new(
                svc::rds::RdsSnapshot::from_cluster(
                    &aws_sdk_rds::types::DbClusterSnapshot::builder()
                        .db_cluster_snapshot_identifier("mock-neptune-snap")
                        .db_cluster_identifier("mock-neptune")
                        .engine("neptune")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::Neptune),
            ),
        ),
        (
            ServiceType::Neptune,
            "NeptuneParamGroup",
            Box::new(
                svc::rds::RdsParamGroup::from_cluster_sdk(
                    &aws_sdk_rds::types::DbClusterParameterGroup::builder()
                        .db_cluster_parameter_group_name("mock-neptune-pg")
                        .db_parameter_group_family("neptune1.3")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::Neptune),
            ),
        ),
        (
            ServiceType::Neptune,
            "NeptuneSubnetGroup",
            Box::new(
                svc::rds::RdsSubnetGroup::from_sdk(
                    &aws_sdk_rds::types::DbSubnetGroup::builder()
                        .db_subnet_group_name("mock-neptune-sng")
                        .vpc_id("vpc-123")
                        .build(),
                )
                .listed(svc::rds::RdsFamily::Neptune),
            ),
        ),
        (
            ServiceType::DynamoDb,
            "DdbTable",
            Box::new(svc::dynamodb::DdbTable::from_sdk(
                &aws_sdk_dynamodb::types::TableDescription::builder()
                    .table_name("mock-table")
                    .table_arn("arn:aws:dynamodb:us-east-1:123456789012:table/mock-table")
                    .build(),
            )),
        ),
        (
            ServiceType::Athena,
            "AthenaWorkgroup",
            Box::new(svc::athena::AthenaWorkgroup::from_sdk(
                &aws_sdk_athena::types::WorkGroup::builder()
                    .name("mock-wg")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Athena,
            "AthenaDatabase",
            Box::new(svc::athena::AthenaDatabase::from_sdk(
                "mock-catalog",
                &aws_sdk_athena::types::Database::builder()
                    .name("mock-db")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Athena,
            "AthenaQueryExecution",
            Box::new(svc::athena::AthenaQueryExecution::from_sdk(
                &aws_sdk_athena::types::QueryExecution::builder()
                    .query_execution_id("mock-query-id")
                    .query("SELECT 1")
                    .build(),
            )),
        ),
        (
            ServiceType::Athena,
            "AthenaNamedQuery",
            Box::new(svc::athena::AthenaNamedQuery::from_sdk(
                &aws_sdk_athena::types::NamedQuery::builder()
                    .name("mock-named-query")
                    .database("mock-db")
                    .query_string("SELECT 1")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Glue,
            "GlueTable",
            Box::new(svc::glue::GlueTable::from_sdk(
                "mock-db",
                &aws_sdk_glue::types::Table::builder()
                    .name("mock-table")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Glue,
            "GlueCrawler",
            Box::new(svc::glue::GlueCrawler::from_sdk(
                &aws_sdk_glue::types::Crawler::builder()
                    .name("mock-crawler")
                    .build(),
            )),
        ),
        (
            ServiceType::Glue,
            "GlueJob",
            Box::new(svc::glue::GlueJob::from_sdk(
                &aws_sdk_glue::types::Job::builder().name("mock-job").build(),
            )),
        ),
        (
            ServiceType::Glue,
            "GlueJobRun",
            Box::new(svc::glue::GlueJobRun::from_sdk(
                &aws_sdk_glue::types::JobRun::builder()
                    .id("mock-run-id")
                    .job_name("mock-job")
                    .build(),
            )),
        ),
        (
            ServiceType::Kinesis,
            "KinesisStream",
            Box::new(svc::kinesis::KinesisStream::from_sdk(
                &aws_sdk_kinesis::types::StreamDescriptionSummary::builder()
                    .stream_name("mock-stream")
                    .stream_arn("arn:aws:kinesis:us-east-1:123456789012:stream/mock-stream")
                    .stream_status(aws_sdk_kinesis::types::StreamStatus::Active)
                    .retention_period_hours(24)
                    .stream_creation_timestamp(aws_smithy_types::DateTime::from_secs(0))
                    .set_enhanced_monitoring(Some(Vec::new()))
                    .open_shard_count(1)
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Kinesis,
            "FirehoseStream",
            Box::new(svc::kinesis::FirehoseStream::from_sdk(
                &aws_sdk_firehose::types::DeliveryStreamDescription::builder()
                    .delivery_stream_name("mock-firehose")
                    .delivery_stream_arn(
                        "arn:aws:firehose:us-east-1:123456789012:deliverystream/mock-firehose",
                    )
                    .delivery_stream_status(aws_sdk_firehose::types::DeliveryStreamStatus::Active)
                    .delivery_stream_type(aws_sdk_firehose::types::DeliveryStreamType::DirectPut)
                    .version_id("1")
                    .set_destinations(Some(Vec::new()))
                    .has_more_destinations(false)
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Msk,
            "MskCluster",
            Box::new(svc::msk::MskCluster::from_sdk(
                &aws_sdk_kafka::types::Cluster::builder()
                    .cluster_name("mock-msk")
                    .cluster_arn("arn:aws:kafka:us-east-1:123456789012:cluster/mock-msk/abc")
                    .build(),
            )),
        ),
        (
            ServiceType::OpenSearch,
            "OpenSearchDomain",
            Box::new(svc::opensearch::OpenSearchDomain::from_sdk(
                &aws_sdk_opensearch::types::DomainStatus::builder()
                    .domain_id("123456789012/mock-domain")
                    .domain_name("mock-domain")
                    .arn("arn:aws:es:us-east-1:123456789012:domain/mock-domain")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::ElastiCache,
            "ElastiCacheCluster",
            Box::new(svc::elasticache::ElastiCacheCluster::from_cache_cluster(
                &aws_sdk_elasticache::types::CacheCluster::builder()
                    .cache_cluster_id("mock-cache-cluster")
                    .build(),
            )),
        ),
        (
            ServiceType::ElastiCache,
            "ElastiCacheServerless",
            Box::new(svc::elasticache::ElastiCacheServerless::from_sdk(
                &aws_sdk_elasticache::types::ServerlessCache::builder()
                    .serverless_cache_name("mock-serverless")
                    .arn("arn:aws:elasticache:us-east-1:123456789012:serverlesscache:mock-serverless")
                    .engine("valkey")
                    .status("available")
                    .build(),
            )),
        ),
        (
            ServiceType::Efs,
            "EfsFileSystem",
            Box::new(svc::efs::EfsFileSystem::from_sdk(
                &aws_sdk_efs::types::FileSystemDescription::builder()
                    .owner_id("123456789012")
                    .creation_token("mock-token")
                    .file_system_id("fs-0123456789abcdef0")
                    .creation_time(aws_smithy_types::DateTime::from_secs(0))
                    .life_cycle_state(aws_sdk_efs::types::LifeCycleState::Available)
                    .performance_mode(aws_sdk_efs::types::PerformanceMode::GeneralPurpose)
                    .set_tags(Some(Vec::new()))
                    .build()
                    .unwrap(),
                svc::efs::EfsLifecycle::default(),
            )),
        ),
        (
            ServiceType::Fsx,
            "FsxFileSystem",
            Box::new(svc::fsx::FsxFileSystem {
                file_system_id: "fs-0123456789abcdef0".to_string(),
                arn: "arn:aws:fsx:us-east-1:123456789012:file-system/fs-0123456789abcdef0"
                    .to_string(),
                fs_name: "mock-fsx".to_string(),
                file_system_type: "WINDOWS".to_string(),
                type_version: String::new(),
                lifecycle: "AVAILABLE".to_string(),
                storage_capacity_gib: 32,
                storage_type: "SSD".to_string(),
                dns_name: "mock-fsx.example.com".to_string(),
                vpc_id: "vpc-0123456789abcdef0".to_string(),
                subnet_ids: Vec::new(),
                network_interface_ids: Vec::new(),
                kms_key_id: String::new(),
                creation_time: String::new(),
                failure_details: String::new(),
                deployment_type: "MULTI_AZ_1".to_string(),
                throughput_mbps: 32,
                endpoint_rows: Vec::new(),
                network_rows: Vec::new(),
                config_rows: Vec::new(),
                admin_actions: Vec::new(),
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Fsx,
            "FsxVolume",
            Box::new(svc::fsx::FsxVolume {
                volume_id: "fsvol-0123456789abcdef0".to_string(),
                name: "mock-volume".to_string(),
                file_system_id: "fs-0123456789abcdef0".to_string(),
                volume_type: "ONTAP".to_string(),
                lifecycle: "AVAILABLE".to_string(),
                size_bytes: 1024,
                path: "/mock".to_string(),
                svm_id: "svm-0123456789abcdef0".to_string(),
                notes: Vec::new(),
                config_rows: Vec::new(),
                used_bytes: None,
                utilization_pct: None,
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Fsx,
            "FsxSvm",
            Box::new(svc::fsx::FsxSvm {
                svm_id: "svm-0123456789abcdef0".to_string(),
                name: "mock-svm".to_string(),
                arn: String::new(),
                file_system_id: "fs-0123456789abcdef0".to_string(),
                lifecycle: "CREATED".to_string(),
                subtype: "DEFAULT".to_string(),
                root_volume_security_style: "UNIX".to_string(),
                uuid: String::new(),
                creation_time: String::new(),
                transition_reason: String::new(),
                endpoint_rows: vec![("NFS IPs".to_string(), "10.0.1.20".to_string())],
                ad_rows: Vec::new(),
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Fsx,
            "FsxSnapshot",
            Box::new(svc::fsx::FsxSnapshot {
                snapshot_id: "fsvolsnap-0123456789abcdef0".to_string(),
                name: "nightly".to_string(),
                arn: String::new(),
                volume_id: "fsvol-0123456789abcdef0".to_string(),
                lifecycle: "AVAILABLE".to_string(),
                creation_time: String::new(),
                created_secs: 0,
                transition_reason: String::new(),
                admin_actions: Vec::new(),
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Fsx,
            "FsxDataRepo",
            Box::new(svc::fsx::FsxDataRepo {
                association_id: "dra-0123456789abcdef0".to_string(),
                arn: String::new(),
                file_system_id: "fs-0123456789abcdef0".to_string(),
                file_cache_id: String::new(),
                lifecycle: "AVAILABLE".to_string(),
                failure: String::new(),
                local_path: "/ns1".to_string(),
                repository_path: "s3://mock-bucket/data".to_string(),
                creation_time: String::new(),
                config_rows: Vec::new(),
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::StepFunctions,
            "SfnStateMachine",
            Box::new(svc::step_functions::SfnStateMachine::from_summary(
                &aws_sdk_sfn::types::StateMachineListItem::builder()
                    .state_machine_arn(
                        "arn:aws:states:us-east-1:123456789012:stateMachine:mock-sm",
                    )
                    .name("mock-sm")
                    .r#type(aws_sdk_sfn::types::StateMachineType::Standard)
                    .creation_date(aws_smithy_types::DateTime::from_secs(0))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::StepFunctions,
            "SfnExecution",
            Box::new(svc::step_functions::SfnExecution::from_list_item(
                &aws_sdk_sfn::types::ExecutionListItem::builder()
                    .execution_arn(
                        "arn:aws:states:us-east-1:123456789012:execution:mock-sm:mock-exec",
                    )
                    .state_machine_arn(
                        "arn:aws:states:us-east-1:123456789012:stateMachine:mock-sm",
                    )
                    .name("mock-exec")
                    .status(aws_sdk_sfn::types::ExecutionStatus::Running)
                    .start_date(aws_smithy_types::DateTime::from_secs(0))
                    .build()
                    .unwrap(),
                "mock-sm",
            )),
        ),
        (
            ServiceType::Transfer,
            "TransferServer",
            Box::new(svc::transfer::TransferServer::from_sdk(
                &aws_sdk_transfer::types::DescribedServer::builder()
                    .server_id("s-0123456789abcdef0")
                    .arn("arn:aws:transfer:us-east-1:123456789012:server/s-0123456789abcdef0")
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Cost,
            "CostLineItem",
            Box::new(svc::cost::CostLineItem::mock()),
        ),
        (
            ServiceType::Cost,
            "CostAnomaly",
            Box::new(svc::cost::CostAnomaly::mock()),
        ),
    ]
}
