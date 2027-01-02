//! The demo dataset: one made-up account, `acme-prod`, with problems planted
//! in it to find. Responses are real wire-format bodies (XML for EC2 / STS,
//! awsJson for ECS) with `{{…}}` placeholders — see `demo::render`.
//!
//! The story — each item is one thing a showcase clip can find:
//! - `web-sg` allows SSH from 0.0.0.0/0 ("temp debug access", never
//!   removed); `W` on it shows jsmith opened it five days ago
//! - an unattached 500 GiB gp2 volume, detached and forgotten
//! - ECS service `orders-worker`: deployment of revision 15 failed and the
//!   circuit breaker rolled it back. The stopped task and its log say why
//!   (missing `DATABASE_URL`), revision 15's env says `DB_URL`, and `W`
//!   shows the CI role deployed it
//! - ECS service `reports-nightly` is scaled to 0/0: the Services list
//!   shows it as `◌ scaled to 0` rather than a healthy green row
//! - ECS daemon `log-router` reads `missing on 1`: its revision-4 rollout
//!   failed and rolled back, and one Managed Instance runs without it
//! - ECS service `status-api` is an Express Mode service; its Overview
//!   shows the public endpoint
//! - `storefront-web` → its target group → `storefront-alb` → `alb-sg` →
//!   `web-sg` is the Enter-to-follow chain; everything on it is owned by
//!   the `storefront-prod` stack, which has drifted (the target group's
//!   health-check interval, changed in the console — `W` says by whom)
//! - `orders-pipeline` stack is in UPDATE_ROLLBACK_COMPLETE (a DLQ rename):
//!   its template builds the redrive ARN from the `DlqName` parameter while
//!   the DLQ itself keeps a hardcoded name
//! - `github-actions-deploy` got AdministratorAccess three days ago
//! - Lambda layers (#102): `shared-utils` is used at two versions
//!   (`orders-api` on 3, `nightly-report` on 2), `pandas-py39` by
//!   `nightly-report`, and `pdf-render` by nothing; `orders-api` also pins a
//!   Datadog layer from another account, which has no Layers-tab row.
//! - Lambda access (#397): `orders-api` has a policy only on its `live` alias
//!   (API Gateway), `thumbnail-resizer` has a public URL, and `shared-utils`
//!   version 3 is shared with the organization and one partner account
//! - Lambda capacity providers (#483): `order-enrichment` runs on
//!   `orders-steady` (two live versions, one deactivated); `gpu-trial`
//!   failed to create and has no functions
//! - List-time tags (#29): the `orders-api-errors` and `storefront-alb-5xx`
//!   alarms and the `orders-api` log group are `team=storefront`,
//!   `nightly-report`'s log group `team=data` (so `ls @cw -f tag:team=storefront`
//!   finds three rows across two tabs)
//! - `orders-api` (Lambda) tails live logs with occasional DynamoDB
//!   throttles, and its errors alarm is firing; `nightly-report` runs on a deprecated runtime and its log
//!   group never expires (45 GB)
//! - `legacy-admin-alb` has no targets; IAM has a stale `legacy-reporting-role`
//! - ECR: `storefront-web:v2.31.0` (running) has an unfixed HIGH openssl
//!   finding; `orders-worker:v1.19.0`'s Used By lists the stopped tasks of
//!   the failed deployment (matched by the digest they pinned); storefront's
//!   Used By also lists Inspector's view: 3 running tasks on `acme-prod`
//! - AWS Context (#475): `storefront-assistant` has two proposals waiting for
//!   review, one auto-rejecting in six hours and one whose changes are
//!   restricted; its Redshift connection failed because the Glue connection
//!   is gone, and its curation policy's working copy has unpublished edits
//! - Continuum (#386): `storefront`'s scan found a critical SQL injection
//!   (patch delivered, not merged) and an SSRF still being fixed; one HIGH
//!   finding was a false positive. A malicious npm package was denied, and an
//!   audit-mode rule let `minimist@1.2.0` through; its policy's exception
//!   expires in three days
//! - Beanstalk app `acme-portal` runs one Standard and one Cluster Mode
//!   environment: `portal-legacy` is Red (it sits behind the target-less
//!   `legacy-admin-alb`), `portal-next` is Green on a shared EKS cluster
//! - AppSync API `storefront-graphql`: one of its three API keys expired
//!   yesterday and another expires in three days (`@appsync`, API Keys —
//!   masked); `placeOrder` is a pipeline (validateCart → createOrder) over
//!   the `orders-api` Lambda, and field logging is off
//! - a Secrets Manager secret `prod/orders/db` and a SecureString parameter
//!   `/orders/db/password` — metadata only, for proving no value is fetched
//! - `@changes` over the last hour reads as the incident's lead-up: the
//!   image build, the task definition and service update (CloudTrail +
//!   Config), ECS's failed rollout and circuit-breaker rollback (the same
//!   `DescribeServices` fixture), the IAM widening, and an unrelated
//!   orders-db parameter change
//! - Cost Anomaly Detection (`@cost`, `7`) flagged CloudWatch six days ago
//!   — DataProcessing-Bytes, i.e. log ingestion, and `nightly-report`'s
//!   never-expiring group is the story behind it — plus Fargate vCPU from
//!   the `orders-worker` restart loop; a closed EC2 spike was marked planned
//! - DynamoDB (`ddb.rs`): `orders` — the table `orders-api` throttles on,
//!   provisioned 5/5 — is a single-table design (`USER#n` / `PROFILE`,
//!   `ORDER#…`) with a sparse `byStatus` GSI and a KEYS_ONLY `byEmail`; three
//!   legacy-imported orders store `total` as a string, so `total > 100`
//!   misses them. `catalog` is AppSync's `CatalogTable`. Query and Scan
//!   evaluate their expressions, so the item browser's queries really filter.
//!   `orders`' Exports: last week's full export to the data lake completed;
//!   yesterday's incremental one failed on a staging bucket that's gone.
//!   `catalog` auto scales; `orders` has fixed capacity, hence the throttling
//! - Cost's `5` / `6` pickers list the `team` tag (plus `env`, `CostCenter`)
//!   and a `Team` cost category over the same three teams
//!
//! Order matters: the first entry whose `when` substrings all appear in the
//! request body wins, so put narrow matches before the catch-all. (Batch
//! calls like `DescribeTasks` get one fixture per id set the app asks for; a
//! fixture that filters its items by the requested ids is the scalable
//! version, left for when the dataset grows.)

pub struct Fixture {
    pub service: &'static str,
    pub operation: &'static str,
    /// Substrings the request body must all contain (empty = any request).
    pub when: &'static [&'static str],
    pub body: &'static str,
}

macro_rules! fx {
    ($svc:literal, $op:literal, $file:literal) => {
        Fixture {
            service: $svc,
            operation: $op,
            when: &[],
            body: include_str!(concat!("fixtures/", $svc, "/", $file)),
        }
    };
    ($svc:literal, $op:literal, when [$($w:literal),+], $file:literal) => {
        Fixture {
            service: $svc,
            operation: $op,
            when: &[$($w),+],
            body: include_str!(concat!("fixtures/", $svc, "/", $file)),
        }
    };
}

pub static FIXTURES: &[Fixture] = &[
    // ── STS ──────────────────────────────────────────────────────────────────
    fx!("sts", "GetCallerIdentity", "GetCallerIdentity.xml"),
    // ── IAM ──────────────────────────────────────────────────────────────────
    fx!("iam", "ListAccountAliases", "ListAccountAliases.xml"),
    // ── EC2 ──────────────────────────────────────────────────────────────────
    fx!("ec2", "DescribeInstances", "DescribeInstances.xml"),
    // web-1 carries a scheduled reboot; its root volume is mid gp2 -> gp3 resize.
    fx!("ec2", "DescribeInstanceStatus", when ["i-0a1b2c3d4e5f60001"], "DescribeInstanceStatus-0001.xml"),
    fx!("ec2", "DescribeVolumesModifications", when ["vol-0web1root0000001"], "DescribeVolumesModifications-web1root.xml"),
    // The two t3 web hosts: one unlimited (bills surplus credits), one standard.
    fx!("ec2", "DescribeInstanceCreditSpecifications", when ["i-0a1b2c3d4e5f60001"], "DescribeInstanceCreditSpecifications-0001.xml"),
    fx!("ec2", "DescribeInstanceCreditSpecifications", when ["i-0a1b2c3d4e5f60002"], "DescribeInstanceCreditSpecifications-0002.xml"),
    // web-1's bootstrap script, for the User Data section (and its shell colours).
    fx!("ec2", "DescribeInstanceAttribute", when ["i-0a1b2c3d4e5f60001", "userData"], "DescribeInstanceAttribute-userData-0001.xml"),
    fx!("ec2", "DescribeSecurityGroups", "DescribeSecurityGroups.xml"),
    // Instance + ALB network interfaces. `legacy-batch-sg` is on none of them,
    // so it lists as `unused`; the Used By section narrows by `group-id`.
    fx!("ec2", "DescribeNetworkInterfaces", "DescribeNetworkInterfaces.xml"),
    // reporting-db-sg allows Postgres from a prefix list; its rule expands to these.
    fx!("ec2", "GetManagedPrefixListEntries", when ["pl-0corpvpn00000001"], "GetManagedPrefixListEntries-corp-vpn.xml"),
    fx!("ec2", "DescribeManagedPrefixLists", "DescribeManagedPrefixLists.xml"),
    fx!("ec2", "DescribeVolumes", "DescribeVolumes.xml"),
    // The public subnets keep the default allow-all ACL; the private one has
    // its own, denying SSH ahead of the allows — the `N` lens's NACL rows.
    fx!("ec2", "DescribeNetworkAcls", "DescribeNetworkAcls.xml"),
    // ── ECS ──────────────────────────────────────────────────────────────────
    fx!("ecs", "ListClusters", "ListClusters.json"),
    fx!("ecs", "DescribeClusters", "DescribeClusters.json"),
    // acme-prod runs on Fargate (+ Spot, 1:3) and keeps a GPU ASG provider
    // scaled to zero for batch work — the Capacity Providers section.
    fx!("ecs", "DescribeCapacityProviders", "DescribeCapacityProviders.json"),
    fx!("ecs", "ListServices", "ListServices.json"),
    fx!("ecs", "DescribeServices", "DescribeServices.json"),
    // orders-worker's Deploy History: the failed rollout that rolled back.
    fx!("ecs", "ListServiceDeployments", when ["orders-worker"], "ListServiceDeployments-worker.json"),
    fx!("ecs", "DescribeServiceDeployments", when ["orders-worker"], "DescribeServiceDeployments-worker.json"),
    fx!("ecs", "DescribeServiceRevisions", when ["orders-worker"], "DescribeServiceRevisions-worker.json"),
    fx!("ecs", "ListTaskDefinitions", "ListTaskDefinitions.json"),
    fx!("ecs", "DescribeTaskDefinition", when ["orders-worker:15"], "DescribeTaskDefinition-worker-15.json"),
    fx!("ecs", "DescribeTaskDefinition", when ["orders-worker"], "DescribeTaskDefinition-worker-14.json"),
    fx!("ecs", "DescribeTaskDefinition", "DescribeTaskDefinition-web.json"),
    // A service's own tasks (its Tasks section) vs the cluster-wide load.
    // Stopped tasks exist only for orders-worker (the failed rollout).
    fx!("ecs", "ListTasks", when ["reports-nightly"], "ListTasks-none.json"),
    fx!("ecs", "ListTasks", when ["status-api"], "ListTasks-none.json"),
    fx!("ecs", "ListTasks", when ["STOPPED", "storefront-web"], "ListTasks-none.json"),
    fx!("ecs", "ListTasks", when ["STOPPED"], "ListTasks-stopped.json"),
    fx!("ecs", "ListTasks", when ["orders-worker"], "ListTasks-worker.json"),
    fx!("ecs", "ListTasks", when ["storefront-web"], "ListTasks-web.json"),
    fx!("ecs", "ListTasks", "ListTasks-running.json"),
    // DescribeTasks answers for exactly the ids asked: all running (the
    // cluster-wide load), the stopped pair, or one service's tasks.
    fx!("ecs", "DescribeTasks", when ["0f1e2d3c", "3c4d5e6f"], "DescribeTasks-running.json"),
    fx!("ecs", "DescribeTasks", when ["5d1e0c7a"], "DescribeTasks-stopped.json"),
    fx!("ecs", "DescribeTasks", when ["3c4d5e6f"], "DescribeTasks-worker.json"),
    fx!("ecs", "DescribeTasks", "DescribeTasks-web.json"),
    // `status-api` is an Express Mode service (ECS owns its ALB, scaling and
    // network): its Overview shows the endpoint, the Express section the rest.
    fx!("ecs", "DescribeExpressGatewayService", when ["status-api"], "DescribeExpressGatewayService-status-api.json"),
    // The `log-router` daemon (Daemons tab) is missing on one Managed
    // Instance: revision 4 failed to start, the circuit breaker rolled the
    // deployment back, and the instance it never reached runs without it.
    fx!("ecs", "ListDaemons", "ListDaemons.json"),
    fx!("ecs", "DescribeDaemon", when ["log-router"], "DescribeDaemon-log-router.json"),
    fx!("ecs", "ListTagsForResource", when ["daemon/acme-prod/log-router"], "ListTagsForResource-log-router.json"),
    fx!("ecs", "DescribeDaemonRevisions", when ["log-router"], "DescribeDaemonRevisions-log-router.json"),
    fx!("ecs", "DescribeDaemonTaskDefinition", when ["log-router"], "DescribeDaemonTaskDefinition-log-router.json"),
    fx!("ecs", "ListDaemonDeployments", when ["log-router"], "ListDaemonDeployments-log-router.json"),
    fx!("ecs", "DescribeDaemonDeployments", when ["log-router"], "DescribeDaemonDeployments-log-router.json"),
    // ── IAM ──────────────────────────────────────────────────────────────────
    // Per-principal calls match on `RoleName=` / `UserName=` / the policy
    // ARN's tail in the form body.
    fx!("iam", "ListRoles", "ListRoles.xml"),
    fx!("iam", "GetRole", when ["RoleName=storefront-web-task"], "GetRole-storefront-web-task.xml"),
    fx!("iam", "GetRole", when ["RoleName=orders-worker-task"], "GetRole-orders-worker-task.xml"),
    fx!("iam", "GetRole", when ["RoleName=ecs-task-execution"], "GetRole-ecs-task-execution.xml"),
    fx!("iam", "GetRole", when ["RoleName=orders-api-lambda"], "GetRole-orders-api-lambda.xml"),
    fx!("iam", "GetRole", when ["RoleName=github-actions-deploy"], "GetRole-github-actions-deploy.xml"),
    fx!("iam", "GetRole", when ["RoleName=OrganizationAccountAccessRole"], "GetRole-OrganizationAccountAccessRole.xml"),
    fx!("iam", "GetRole", when ["RoleName=legacy-reporting-role"], "GetRole-legacy-reporting-role.xml"),
    // acme-web-ec2 is what the web instances' `acme-web` profile wraps;
    // `batch-runner-old` is a profile whose role was deleted (no role).
    fx!("iam", "GetRole", when ["RoleName=acme-web-ec2"], "GetRole-acme-web-ec2.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=acme-web-ec2"], "ListAttachedRolePolicies-acme-web-ec2.xml"),
    fx!("iam", "GetInstanceProfile", when ["InstanceProfileName=acme-web"], "GetInstanceProfile-acme-web.xml"),
    fx!("iam", "ListInstanceProfiles", "ListInstanceProfiles.xml"),
    // Access Advisor (Last Accessed section): the stale legacy role has used
    // none of what it grants; every other subject shares one mixed report.
    fx!("iam", "GenerateServiceLastAccessedDetails", when ["legacy-reporting-role"], "GenerateServiceLastAccessedDetails-legacy-reporting-role.xml"),
    fx!("iam", "GenerateServiceLastAccessedDetails", "GenerateServiceLastAccessedDetails.xml"),
    fx!("iam", "GetServiceLastAccessedDetails", when ["JobId=demo-access-advisor-legacy"], "GetServiceLastAccessedDetails-legacy-reporting-role.xml"),
    fx!("iam", "GetServiceLastAccessedDetails", "GetServiceLastAccessedDetails.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=storefront-web-task"], "ListAttachedRolePolicies-storefront-web-task.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=orders-worker-task"], "ListAttachedRolePolicies-orders-worker-task.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=ecs-task-execution"], "ListAttachedRolePolicies-ecs-task-execution.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=orders-api-lambda"], "ListAttachedRolePolicies-orders-api-lambda.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=github-actions-deploy"], "ListAttachedRolePolicies-github-actions-deploy.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=OrganizationAccountAccessRole"], "ListAttachedRolePolicies-OrganizationAccountAccessRole.xml"),
    fx!("iam", "ListAttachedRolePolicies", when ["RoleName=legacy-reporting-role"], "ListAttachedRolePolicies-legacy-reporting-role.xml"),
    fx!("iam", "ListRolePolicies", when ["RoleName=orders-worker-task"], "ListRolePolicies-orders-worker-task.xml"),
    fx!("iam", "ListPolicies", when ["Scope=AWS"], "ListPolicies-aws-attached.xml"),
    fx!("iam", "ListPolicies", "ListPolicies.xml"),
    fx!("iam", "GetPolicy", when ["storefront-web-s3"], "GetPolicy-storefront-web-s3.xml"),
    fx!("iam", "GetPolicy", when ["orders-dynamodb"], "GetPolicy-orders-dynamodb.xml"),
    fx!("iam", "GetPolicyVersion", when ["storefront-web-s3"], "GetPolicyVersion-storefront-web-s3.xml"),
    fx!("iam", "GetPolicyVersion", when ["orders-dynamodb"], "GetPolicyVersion-orders-dynamodb.xml"),
    fx!("iam", "GetPolicy", when ["%2FAdministratorAccess"], "GetPolicy-AdministratorAccess.xml"),
    fx!("iam", "GetPolicy", when ["%2FAmazonS3FullAccess"], "GetPolicy-AmazonS3FullAccess.xml"),
    fx!("iam", "GetPolicy", when ["%2FAmazonRDSReadOnlyAccess"], "GetPolicy-AmazonRDSReadOnlyAccess.xml"),
    fx!("iam", "GetPolicy", when ["%2FAmazonECS_FullAccess"], "GetPolicy-AmazonECS_FullAccess.xml"),
    fx!("iam", "GetPolicy", when ["%2FAmazonECSTaskExecutionRolePolicy"], "GetPolicy-AmazonECSTaskExecutionRolePolicy.xml"),
    fx!("iam", "GetPolicy", when ["%2FAWSLambdaBasicExecutionRole"], "GetPolicy-AWSLambdaBasicExecutionRole.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAdministratorAccess"], "GetPolicyVersion-AdministratorAccess.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAmazonS3FullAccess"], "GetPolicyVersion-AmazonS3FullAccess.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAmazonRDSReadOnlyAccess"], "GetPolicyVersion-AmazonRDSReadOnlyAccess.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAmazonECS_FullAccess"], "GetPolicyVersion-AmazonECS_FullAccess.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAmazonECSTaskExecutionRolePolicy"], "GetPolicyVersion-AmazonECSTaskExecutionRolePolicy.xml"),
    fx!("iam", "GetPolicyVersion", when ["%2FAWSLambdaBasicExecutionRole"], "GetPolicyVersion-AWSLambdaBasicExecutionRole.xml"),
    fx!("iam", "GetRolePolicy", when ["RoleName=orders-worker-task", "PolicyName=sqs-consume-orders"], "GetRolePolicy-orders-worker-task.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["storefront-web-s3"], "ListEntitiesForPolicy-storefront-web-s3.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["orders-dynamodb"], "ListEntitiesForPolicy-orders-dynamodb.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAdministratorAccess"], "ListEntitiesForPolicy-AdministratorAccess.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAmazonS3FullAccess"], "ListEntitiesForPolicy-AmazonS3FullAccess.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAmazonRDSReadOnlyAccess"], "ListEntitiesForPolicy-AmazonRDSReadOnlyAccess.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAmazonECS_FullAccess"], "ListEntitiesForPolicy-AmazonECS_FullAccess.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAmazonECSTaskExecutionRolePolicy"], "ListEntitiesForPolicy-AmazonECSTaskExecutionRolePolicy.xml"),
    fx!("iam", "ListEntitiesForPolicy", when ["%2FAWSLambdaBasicExecutionRole"], "ListEntitiesForPolicy-AWSLambdaBasicExecutionRole.xml"),
    fx!("iam", "ListUsers", "ListUsers.xml"),
    fx!("iam", "GetUser", when ["UserName=jsmith"], "GetUser-jsmith.xml"),
    fx!("iam", "GetUser", when ["UserName=deploy-bot"], "GetUser-deploy-bot.xml"),
    fx!("iam", "ListAccessKeys", when ["UserName=jsmith"], "ListAccessKeys-jsmith.xml"),
    fx!("iam", "ListAccessKeys", when ["UserName=deploy-bot"], "ListAccessKeys-deploy-bot.xml"),
    fx!("iam", "GetAccessKeyLastUsed", when ["JSMITH"], "GetAccessKeyLastUsed-jsmith.xml"),
    fx!("iam", "GetAccessKeyLastUsed", when ["DEPLOYB"], "GetAccessKeyLastUsed-deploy-bot.xml"),
    fx!("iam", "ListMFADevices", when ["UserName=jsmith"], "ListMFADevices-jsmith.xml"),
    fx!("iam", "GetLoginProfile", when ["UserName=jsmith"], "GetLoginProfile-jsmith.xml"),
    // Everyone else (deploy-bot) has no console password — the real API's
    // NoSuchEntity, not an empty success that reads as "has one".
    fx!("iam", "GetLoginProfile", "GetLoginProfile-none.xml"),
    fx!("iam", "ListGroupsForUser", when ["UserName=jsmith"], "ListGroupsForUser-jsmith.xml"),
    fx!("iam", "ListAttachedUserPolicies", when ["UserName=deploy-bot"], "ListAttachedUserPolicies-deploy-bot.xml"),
    fx!("iam", "ListGroups", "ListGroups.xml"),
    fx!("iam", "GetGroup", "GetGroup.xml"),
    fx!("iam", "ListAttachedGroupPolicies", "ListAttachedGroupPolicies.xml"),
    fx!("iam", "ListOpenIDConnectProviders", "ListOpenIDConnectProviders.xml"),
    fx!("iam", "GetOpenIDConnectProvider", "GetOpenIDConnectProvider.xml"),
    fx!("iam", "GetAccountSummary", "GetAccountSummary.xml"),
    fx!("iam", "GetAccountPasswordPolicy", "GetAccountPasswordPolicy.xml"),
    // Credential report: expired, the state most accounts are in (neboto never
    // generates one), so the section shows its "run generate-credential-report" hint.
    fx!("iam", "GetCredentialReport", "GetCredentialReport-expired.xml"),
    // ── Elastic Load Balancing v2 ────────────────────────────────────────────
    fx!("elasticloadbalancing", "DescribeLoadBalancers", "DescribeLoadBalancers.xml"),
    fx!("elasticloadbalancing", "DescribeTargetGroups", "DescribeTargetGroups.xml"),
    fx!("elasticloadbalancing", "DescribeTags", "DescribeTags.xml"),
    fx!("elasticloadbalancing", "DescribeTargetHealth", when ["storefront-web"], "DescribeTargetHealth-storefront.xml"),
    fx!("elasticloadbalancing", "DescribeTargetHealth", "DescribeTargetHealth-empty.xml"),
    fx!("elasticloadbalancing", "DescribeListeners", when ["storefront-alb"], "DescribeListeners-storefront.xml"),
    fx!("elasticloadbalancing", "DescribeListeners", when ["legacy-admin-alb"], "DescribeListeners-legacy.xml"),
    fx!("elasticloadbalancing", "DescribeRules", when ["1a2b3c4d5e6f7a8b"], "DescribeRules.xml"),
    fx!("elasticloadbalancing", "DescribeLoadBalancerAttributes", "DescribeLoadBalancerAttributes.xml"),
    fx!("elasticloadbalancing", "DescribeTargetGroupAttributes", "DescribeTargetGroupAttributes.xml"),
    // ── ECR (awsJson; host `api.ecr.…`) ──────────────────────────────────────
    // storefront-web's v2.31.0 (what the web tasks run) carries Inspector
    // findings; orders-worker's v1.19.0 is the failed rev-15 image (the
    // stopped tasks pin its digest). CI re-pushed `latest` onto it, so the
    // digest the rolled-back tasks still run is now **untagged** — and the
    // repo's lifecycle policy expires untagged images after 7 days (the
    // #156 drift: ⚠ on the image, repo, service and task panes). Plus one
    // older untagged image whose scan FAILED.
    fx!("ecr", "DescribeRepositories", "DescribeRepositories.json"),
    fx!("ecr", "DescribeImages", when ["storefront-web"], "DescribeImages-storefront-web.json"),
    fx!("ecr", "DescribeImages", when ["orders-worker"], "DescribeImages-orders-worker.json"),
    fx!("ecr", "DescribeImageScanFindings", when ["storefront-web", "a3f1c9e2b7d4058c6e91f2a7b3d8c4e5f60718293a4b5c6d7e8f9012a3b4c5d6"], "DescribeImageScanFindings-storefront-web.json"),
    fx!("ecr", "DescribeImageScanFindings", "ScanNotFound.json"),
    fx!("ecr", "GetLifecyclePolicy", when ["orders-worker"], "GetLifecyclePolicy-orders-worker.json"),
    // Inspector (restJson): only the clusters behind ECR's Used By so far.
    fx!("inspector2", "POST /cluster/get", when ["storefront-web/sha256:a3f1c9e2"], "GetClustersForImage-storefront-web.json"),
    // ── AWS Context (RPC v2 CBOR) ─────────────────────────────────────────────
    fx!("context", "ListAgentContexts", "ListAgentContexts.json"),
    fx!("context", "GetAgentContext", "GetAgentContext.json"),
    fx!("context", "ListConnections", "ListConnections.json"),
    fx!("context", "GetConnection", when ["conn-4d81aa"], "GetConnection-orders-lake.json"),
    fx!("context", "GetConnection", when ["conn-9b02ce"], "GetConnection-analytics-warehouse.json"),
    fx!("context", "GetConnection", when ["conn-c7710f"], "GetConnection-returns-policy-docs.json"),
    fx!("context", "ListOntologies", "ListOntologies.json"),
    fx!("context", "GetOntology", when ["ont-2e6c10"], "GetOntology-retail-returns.json"),
    fx!("context", "GetOntology", when ["ont-73d9b4"], "GetOntology-shipping-exceptions.json"),
    fx!("context", "ListOntologyInductions", "ListOntologyInductions.json"),
    fx!("context", "GetOntologyInduction", "GetOntologyInduction.json"),
    fx!("context", "ListCurationPolicies", "ListCurationPolicies.json"),
    fx!("context", "GetCurationPolicy", when ["\"version\""], "GetCurationPolicy-published.json"),
    fx!("context", "GetCurationPolicy", "GetCurationPolicy.json"),
    fx!("context", "ListCurationProposals", when ["PENDING_REVIEW"], "ListCurationProposals.json"),
    fx!("context", "ListCurationProposals", when ["REJECTED"], "ListCurationProposals-rejected.json"),
    fx!("context", "ListCurationProposals", "empty-list.json"),
    fx!("context", "GetCurationProposal", when ["prop-b07"], "GetCurationProposal-restricted.json"),
    fx!("context", "GetCurationProposal", "GetCurationProposal.json"),
    fx!("context", "ListChangeSets", when ["PENDING"], "ListChangeSets-pending.json"),
    fx!("context", "ListChangeSets", when ["PUBLISHED"], "ListChangeSets-published.json"),
    fx!("context", "ListChangeSets", when ["SUPPRESSED"], "ListChangeSets-suppressed.json"),
    fx!("context", "ListChangeSets", "empty-list.json"),
    fx!("context", "ListChangeSetOperations", when ["cs-2d4f"], "ListChangeSetOperations-restricted.json"),
    fx!("context", "ListChangeSetOperations", "ListChangeSetOperations.json"),
    fx!("context", "ListTasks", "ListTasks.json"),
    fx!("context", "GetTask", when ["task-7c8"], "GetTask-failed.json"),
    fx!("context", "GetTask", "GetTask.json"),
    fx!("context", "GetResourcePolicy", "GetResourcePolicy.json"),
    fx!("context", "ListTagsForResource", "ListTagsForResource.json"),
    // ── Continuum (restJson; decisions answer on `data-continuum.…`) ─────────
    fx!("continuum", "GET /environments", "ListEnvironments.json"),
    fx!("continuum", "GET /environments/env-7f3a91c2", "GetEnvironment.json"),
    fx!("continuum", "GET /environments/env-7f3a91c2/code-scans", "ListCodeScans.json"),
    fx!("continuum", "GET /environments/env-7f3a91c2/code-issues", "ListCodeIssues.json"),
    fx!("continuum", "GET /environments/env-7f3a91c2/code-findings", "ListCodeFindings.json"),
    fx!("continuum", "GET /environments/*/code-issues/iss-41d0/artifacts", "ListCodeIssueArtifacts-iss-41d0.json"),
    fx!("continuum", "GET /environments/*/code-issues/iss-41d0", "GetCodeIssue-iss-41d0.json"),
    fx!("continuum", "GET /environments/*/code-issues/iss-41d7", "GetCodeIssue-iss-41d7.json"),
    fx!("continuum", "GET /environments/*/code-findings/fnd-9001", "GetCodeFinding-fnd-9001.json"),
    fx!("continuum", "GET /environments/*/code-findings/fnd-9002", "GetCodeFinding-fnd-9002.json"),
    fx!("continuum", "GET /environments/*/code-findings/fnd-9003", "GetCodeFinding-fnd-9003.json"),
    fx!("continuum", "GET /supplychain/policies", "ListSupplyChainPolicies.json"),
    fx!("continuum", "GET /supplychain/policies/scp-2b7e", "GetSupplyChainPolicy.json"),
    fx!("continuum", "GET /supplychain/managed-policies/*", "GetSupplyChainManagedPolicy.json"),
    fx!("continuum", "GET /supplychain/policy-exceptions", "ListSupplyChainPolicyExceptions.json"),
    fx!("continuum", "GET /integrations", "ListIntegrations.json"),
    fx!("continuum", "GET /collectors", "ListCollectors.json"),
    fx!("continuum", "GET /collectors/col-1/environments", "ListAssociatedEnvironments.json"),
    fx!("continuum", "GET /pentests", "ListPentests.json"),
    fx!("continuum", "POST /pentests:batch-get", "BatchGetPentests.json"),
    fx!("continuum", "GET /pentest-jobs", "ListPentestJobs.json"),
    fx!("continuum", "GET /pentest-findings", "ListPentestFindings.json"),
    fx!("data-continuum", "GET /supplychain/package-decisions", "ListPackageDecisions.json"),
    fx!("data-continuum", "GET /supplychain/package-decisions/dec-287/evidence", "ListDecisionEvidence-dec-287.json"),
    fx!("data-continuum", "GET /supplychain/package-decisions/dec-300/evidence", "ListDecisionEvidence-dec-300.json"),
    // ── Lambda (restJson: the operation is `METHOD /path`) ───────────────────
    fx!("lambda", "GET /2015-03-31/functions", "ListFunctions.json"),
    fx!("lambda", "GET /2015-03-31/functions/orders-api", "GetFunction-orders-api.json"),
    fx!("lambda", "GET /2015-03-31/functions/thumbnail-resizer", "GetFunction-thumbnail-resizer.json"),
    fx!("lambda", "GET /2015-03-31/functions/nightly-report", "GetFunction-nightly-report.json"),
    fx!("lambda", "GET /2015-03-31/functions/order-enrichment", "GetFunction-order-enrichment.json"),
    fx!("lambda", "GET /2019-09-30/functions/orders-api/concurrency", "GetFunctionConcurrency-orders-api.json"),
    fx!("lambda", "GET /2019-09-25/functions/*/event-invoke-config", "NotFound.json"),
    fx!("lambda", "GET /2016-08-19/account-settings", "GetAccountSettings.json"),
    fx!("lambda", "GET /2015-03-31/functions/orders-api/aliases", "ListAliases-orders-api.json"),
    fx!("lambda", "GET /2015-03-31/functions/orders-api/policy", when ["Qualifier=live"], "GetPolicy-orders-api-live.json"),
    fx!("lambda", "GET /2015-03-31/functions/thumbnail-resizer/policy", "GetPolicy-thumbnail-resizer.json"),
    fx!("lambda", "GET /2015-03-31/functions/*/policy", "NoPolicy.json"),
    fx!("lambda", "GET /2021-10-31/functions/thumbnail-resizer/urls", "ListFunctionUrlConfigs-thumbnail-resizer.json"),
    fx!("lambda", "GET /2018-10-31/layers/shared-utils/versions/3/policy", "GetLayerVersionPolicy-shared-utils-3.json"),
    fx!("lambda", "GET /2018-10-31/layers/*/versions/*/policy", "NoPolicy.json"),
    fx!("lambda", "GET /2018-10-31/layers", "ListLayers.json"),
    fx!("lambda", "GET /2018-10-31/layers/shared-utils/versions", "ListLayerVersions-shared-utils.json"),
    fx!("lambda", "GET /2018-10-31/layers/pandas-py39/versions", "ListLayerVersions-pandas-py39.json"),
    fx!("lambda", "GET /2018-10-31/layers/pdf-render/versions", "ListLayerVersions-pdf-render.json"),
    fx!("lambda", "GET /2025-11-30/capacity-providers", "ListCapacityProviders.json"),
    fx!("lambda", "GET /2025-11-30/capacity-providers/orders-steady/function-versions", "ListFunctionVersionsByCapacityProvider-orders-steady.json"),
    fx!("lambda", "GET /2025-11-30/capacity-providers/gpu-trial/function-versions", "ListFunctionVersionsByCapacityProvider-gpu-trial.json"),
    // ── CloudFormation ───────────────────────────────────────────────────────
    // Per-stack calls pass the stack ARN, which carries the name.
    fx!("cloudformation", "DescribeStacks", "DescribeStacks.xml"),
    fx!("cloudformation", "ListStacks", "ListStacks.xml"),
    fx!("cloudformation", "DescribeStackResources", when ["storefront-prod"], "DescribeStackResources-storefront-prod.xml"),
    fx!("cloudformation", "DescribeStackResources", when ["orders-pipeline"], "DescribeStackResources-orders-pipeline.xml"),
    fx!("cloudformation", "DescribeStackResources", when ["acme-network"], "DescribeStackResources-acme-network.xml"),
    fx!("cloudformation", "DescribeStackEvents", when ["storefront-prod"], "DescribeStackEvents-storefront-prod.xml"),
    fx!("cloudformation", "DescribeStackEvents", when ["orders-pipeline"], "DescribeStackEvents-orders-pipeline.xml"),
    fx!("cloudformation", "DescribeStackEvents", when ["acme-network"], "DescribeStackEvents-acme-network.xml"),
    fx!("cloudformation", "GetTemplate", when ["storefront-prod"], "GetTemplate-storefront-prod.xml"),
    fx!("cloudformation", "GetTemplate", when ["orders-pipeline"], "GetTemplate-orders-pipeline.xml"),
    fx!("cloudformation", "GetTemplate", when ["acme-network"], "GetTemplate-acme-network.xml"),
    fx!("cloudformation", "DescribeStackResourceDrifts", when ["storefront-prod"], "DescribeStackResourceDrifts-storefront-prod.xml"),
    fx!("cloudformation", "GetStackPolicy", when ["storefront-prod"], "GetStackPolicy-storefront-prod.xml"),
    fx!("cloudformation", "ListExports", "ListExports.xml"),
    // Stack sets: acme-prod is the org's delegated StackSets admin, so the
    // service-managed `org-guardrails` only answers to CallAs=DELEGATED_ADMIN
    // (#106) — every follow-up call has to carry it too, which the `when`s pin.
    fx!("cloudformation", "ListStackSets", when ["CallAs=SELF"], "ListStackSets-self.xml"),
    fx!("cloudformation", "ListStackSets", when ["CallAs=DELEGATED_ADMIN"], "ListStackSets-delegated.xml"),
    fx!("cloudformation", "DescribeStackSet", when ["CallAs=DELEGATED_ADMIN", "9d8e7f6a"], "DescribeStackSet-org-guardrails.xml"),
    fx!("cloudformation", "DescribeStackSet", when ["CallAs=SELF", "6f1a2b3c"], "DescribeStackSet-acme-config-baseline.xml"),
    fx!("cloudformation", "ListStackInstances", when ["CallAs=DELEGATED_ADMIN", "9d8e7f6a"], "ListStackInstances-org-guardrails.xml"),
    fx!("cloudformation", "ListImports", when ["acme-network"], "ListImports-network.xml"),
    // ── CloudTrail ───────────────────────────────────────────────────────────
    // `W` looks events up by ResourceName; the Event history tab asks for
    // everything. Insights are off in the demo trail.
    fx!("cloudtrail", "DescribeTrails", "DescribeTrails.json"),
    fx!("cloudtrail", "GetTrailStatus", "GetTrailStatus.json"),
    fx!("cloudtrail", "GetEventSelectors", "GetEventSelectors.json"),
    fx!("cloudtrail", "LookupEvents", when ["Insight"], "LookupEvents-none.json"),
    fx!("cloudtrail", "LookupEvents", when ["sg-0web0000000000001"], "LookupEvents-web-sg.json"),
    fx!("cloudtrail", "LookupEvents", when ["targetgroup/storefront-web"], "LookupEvents-storefront-tg.json"),
    fx!("cloudtrail", "LookupEvents", when ["orders-worker"], "LookupEvents-orders-worker.json"),
    fx!("cloudtrail", "LookupEvents", when ["github-actions-deploy"], "LookupEvents-github-actions-deploy.json"),
    fx!("cloudtrail", "LookupEvents", when ["vol-0orphan00000004"], "LookupEvents-orphan-volume.json"),
    fx!("cloudtrail", "LookupEvents", when ["ResourceName"], "LookupEvents-none.json"),
    // @changes' us-east-1 lookups by event source: alice widens the deploy
    // role's access ~45m ago (a read is mixed in — it must not list), and no
    // Organizations activity (this isn't the management account).
    fx!("cloudtrail", "LookupEvents", when ["iam.amazonaws.com"], "LookupEvents-iam.json"),
    fx!("cloudtrail", "LookupEvents", when ["organizations.amazonaws.com"], "LookupEvents-none.json"),
    fx!("cloudtrail", "LookupEvents", "LookupEvents.json"),
    // ── @changes' other sources ──────────────────────────────────────────────
    // The last hour around the failed orders-worker deploy: CI builds the
    // image (CodeBuild #88, started by the deploy role), Config records the
    // new task definition and the service update (plus a compliance item,
    // which must not list), and a `max_connections` change on orders-db is
    // the red herring. Two hours back, portal-legacy's ASG replaced the
    // instance that failed its ELB health check. Build #87 is a month old,
    // so the 1h scan stops at it.
    fx!("config", "SelectResourceConfig", "SelectResourceConfig.json"),
    // CodeBuild speaks RPC v2 CBOR (SDK 1.150+): timestamps `{"$timestamp": …}`.
    fx!("codebuild", "ListBuilds", "ListBuilds.json"),
    fx!("codebuild", "BatchGetBuilds", when ["orders-worker-image"], "BatchGetBuilds.json"),
    fx!("autoscaling", "DescribeScalingActivities", "DescribeScalingActivities.xml"),
    fx!("autoscaling", "DescribePolicies", "DescribePolicies.xml"),
    fx!("autoscaling", "DescribeScheduledActions", "DescribeScheduledActions.xml"),
    fx!("autoscaling", "DescribeInstanceRefreshes", "DescribeInstanceRefreshes.xml"),
    fx!("autoscaling", "DescribeNotificationConfigurations", "DescribeNotificationConfigurations.xml"),
    fx!("rds", "DescribeEvents", "DescribeEvents.xml"),
    // #469: one Firehose stream still delivering to Snowflake, whose support
    // ends 2027-12-15 (`@audit` firehose-snowflake-eos).
    fx!("firehose", "ListDeliveryStreams", "ListDeliveryStreams.json"),
    fx!("firehose", "DescribeDeliveryStream", when ["orders-to-snowflake"], "DescribeDeliveryStream-orders-to-snowflake.json"),
    // #438: orders-db is on paid Extended Support (MySQL 8.0), analytics-pg's
    // standard support ends in ~45 days (the `@audit` low-severity case).
    fx!("rds", "DescribeDBInstances", "DescribeDBInstances.xml"),
    fx!("rds", "DescribeDBMajorEngineVersions", "DescribeDBMajorEngineVersions.xml"),
    // #393: one Aurora cluster with two zero-ETL integrations (one active into
    // a Serverless namespace, one failed into a provisioned cluster), plus a
    // third on another source that the client-side source filter must drop.
    fx!("rds", "DescribeDBClusters", "DescribeDBClusters.xml"),
    fx!("rds", "DescribeIntegrations", "DescribeIntegrations.xml"),
    // #401: `billing-legacy` was deleted with its backups kept (Snapshots
    // tab, grey `retained`) and so was the `reports-aurora` cluster;
    // `payments-db` replicates its backups here from eu-west-1; orders-db's
    // own `active` backup is dropped (its pane already covers it).
    fx!("rds", "DescribeDBInstanceAutomatedBackups", "DescribeDBInstanceAutomatedBackups.xml"),
    fx!("rds", "DescribeDBClusterAutomatedBackups", "DescribeDBClusterAutomatedBackups.xml"),
    // `aurora-maintenance` points at a deleted topic (red); `prod-db-failover`
    // sends failovers for both instances to ops-alerts.
    fx!("rds", "DescribeEventSubscriptions", "DescribeEventSubscriptions.xml"),
    // analytics-pg's Recommendations: support ending (high) and single-AZ.
    fx!("rds", "DescribeDBRecommendations", when ["db-ANALYTICSPG"], "DescribeDBRecommendations-analytics-pg.xml"),
    // ── Elastic Beanstalk (awsQuery) ─────────────────────────────────────────
    // One app, two environments: `portal-legacy` (Standard, Red — its ALB is
    // the target-less `legacy-admin-alb`) and `portal-next` (Cluster Mode, on
    // a shared EKS cluster). Per-environment calls are keyed on the form
    // field the app sends: EnvironmentId for health/events/resources,
    // EnvironmentName for configuration.
    fx!("elasticbeanstalk", "DescribeEnvironments", "DescribeEnvironments.xml"),
    fx!("elasticbeanstalk", "DescribeApplications", "DescribeApplications.xml"),
    fx!("elasticbeanstalk", "DescribeApplicationVersions", "DescribeApplicationVersions.xml"),
    fx!("elasticbeanstalk", "ListTagsForResource", "ListTagsForResource-portal.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentResources", when ["EnvironmentId=e-p0rtalstd1"], "DescribeEnvironmentResources-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentResources", when ["EnvironmentId=e-p0rtalcls1"], "DescribeEnvironmentResources-portal-next.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentHealth", when ["EnvironmentId=e-p0rtalstd1"], "DescribeEnvironmentHealth-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentHealth", when ["EnvironmentId=e-p0rtalcls1"], "DescribeEnvironmentHealth-portal-next.xml"),
    fx!("elasticbeanstalk", "DescribeInstancesHealth", when ["EnvironmentId=e-p0rtalstd1"], "DescribeInstancesHealth-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentManagedActions", when ["EnvironmentId=e-p0rtalstd1"], "DescribeEnvironmentManagedActions-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeEnvironmentManagedActions", when ["EnvironmentId=e-p0rtalcls1"], "DescribeEnvironmentManagedActions-portal-next.xml"),
    fx!("elasticbeanstalk", "DescribeEvents", when ["EnvironmentId=e-p0rtalstd1"], "DescribeEvents-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeEvents", when ["EnvironmentId=e-p0rtalcls1"], "DescribeEvents-portal-next.xml"),
    fx!("elasticbeanstalk", "DescribeConfigurationSettings", when ["EnvironmentName=portal-legacy"], "DescribeConfigurationSettings-portal-legacy.xml"),
    fx!("elasticbeanstalk", "DescribeConfigurationSettings", when ["EnvironmentName=portal-next"], "DescribeConfigurationSettings-portal-next.xml"),

    // ── AppSync (restJson under /v1/apis) ────────────────────────────────────
    // Resolvers are listed per type: Query and Mutation have some, every
    // other object type answers empty. The schema is a raw SDL payload.
    fx!("appsync", "GET /v1/apis", "ListGraphqlApis.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/datasources", "ListDataSources.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/functions", "ListFunctions.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/apikeys", "ListApiKeys.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/types", "ListTypes.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/types/Query/resolvers", "ListResolvers-Query.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/types/Mutation/resolvers", "ListResolvers-Mutation.json"),
    fx!("appsync", "GET /v1/apis/*/types/*/resolvers", "ListResolvers-empty.json"),
    fx!("appsync", "GET /v1/apis/k3st0refr0ntgq1x7m2q9a4b5c/schema", "GetIntrospectionSchema.graphql"),

    // ── CloudWatch alarms (the `monitoring` endpoint, RPC v2 CBOR) ──────────
    // JSON here, encoded to CBOR on the way out (`cbor.rs`): timestamps are
    // `{"$timestamp": …}`, doubles need a decimal point. The timeline lens
    // finds alarms by dimension in the warm cache, then asks for each one's
    // history by name.
    fx!("monitoring", "DescribeAlarms", "DescribeAlarms.json"),
    fx!("monitoring", "DescribeAlarmHistory", when ["\"AlarmName\":\"orders-api-errors\""], "DescribeAlarmHistory-orders-api.json"),
    fx!("monitoring", "DescribeAlarmHistory", when ["\"AlarmName\":\"orders-worker-running-tasks\""], "DescribeAlarmHistory-orders-worker.json"),
    // ── Tagging API (list-time tags, #29) ────────────────────────────────────
    // One `GetResources` per wrapped service load, told apart by its
    // `ResourceTypeFilters`; the others fall through to an empty success.
    fx!("tagging", "GetResources", when ["\"cloudwatch\""], "GetResources-cloudwatch.json"),
    // ── DynamoDB (awsJson 1.0) — DescribeTable, Query and Scan are generated
    //    (`ddb.rs`); these are the calls whose answer doesn't depend on the items.
    fx!("dynamodb", "ListTables", "ListTables.json"),
    fx!("dynamodb", "DescribeTimeToLive", when ["\"orders\""], "DescribeTimeToLive-orders.json"),
    fx!("dynamodb", "DescribeTimeToLive", "DescribeTimeToLive.json"),
    fx!("dynamodb", "DescribeContinuousBackups", when ["\"orders\""], "DescribeContinuousBackups-orders.json"),
    fx!("dynamodb", "DescribeContinuousBackups", "DescribeContinuousBackups.json"),
    fx!("dynamodb", "ListBackups", when ["\"orders\""], "ListBackups-orders.json"),
    fx!("dynamodb", "ListBackups", "ListBackups.json"),
    fx!("dynamodb", "ListExports", when ["table/orders\""], "ListExports-orders.json"),
    fx!("dynamodb", "DescribeExport", when ["01734000000000"], "DescribeExport-full.json"),
    fx!("dynamodb", "DescribeExport", when ["01734900000000"], "DescribeExport-incremental.json"),
    fx!("dynamodb", "ListTagsOfResource", when ["table/orders"], "ListTagsOfResource-orders.json"),
    fx!("dynamodb", "ListTagsOfResource", "ListTagsOfResource.json"),
    // `orders` has no auto scaling: it falls through to an empty success.
    fx!("application-autoscaling", "DescribeScalableTargets", when ["\"table/catalog\""], "DescribeScalableTargets-catalog.json"),
    fx!("application-autoscaling", "DescribeScalingPolicies", when ["\"table/catalog\""], "DescribeScalingPolicies-catalog.json"),

    // ── CloudWatch Logs ──────────────────────────────────────────────────────
    // FilterLogEvents for the scripted groups is generated (see generate.rs).
    fx!("logs", "DescribeLogGroups", "DescribeLogGroups.json"),
    fx!("logs", "DescribeLogStreams", when ["/aws/lambda/orders-api"], "DescribeLogStreams-orders-api.json"),
    fx!("logs", "DescribeLogStreams", when ["/ecs/storefront-web"], "DescribeLogStreams-storefront-web.json"),
    fx!("logs", "DescribeLogStreams", when ["/ecs/orders-worker"], "DescribeLogStreams-orders-worker.json"),
    fx!("logs", "DescribeMetricFilters", when ["/aws/lambda/orders-api"], "DescribeMetricFilters-orders-api.json"),
    fx!("logs", "GetLogEvents", when ["5d1e0c7a"], "GetLogEvents-orders-worker-crash.json"),
    fx!("logs", "GetLogEvents", when ["6e2f1d8b"], "GetLogEvents-orders-worker-crash.json"),
    // ── Secrets Manager / SSM Parameter Store ───────────────────────────────
    // Metadata only: there is deliberately no GetSecretValue / GetParameter
    // fixture — `neboto get`'s guard test asserts neither is ever called.
    // storefront-alb sits behind a web ACL; legacy-admin-alb (the
    // forgotten one) has none, so its Details row warns.
    fx!("wafv2", "GetWebACLForResource", when ["storefront-alb"], "GetWebACLForResource-storefront.json"),
    fx!("secretsmanager", "ListSecrets", "ListSecrets.json"),
    // Replication section: one healthy replica, one stuck on a KMS grant.
    fx!("secretsmanager", "DescribeSecret", when ["prod/orders/db"], "DescribeSecret-orders-db.json"),
    fx!("ssm", "DescribeParameters", "DescribeParameters.json"),
    // ── Cost Explorer (Cost Anomaly Detection) ──────────────────────────────
    // Only the Anomalies view (`7`): the spend view's daily CE series isn't
    // in the dataset yet.
    fx!("ce", "GetAnomalies", "GetAnomalies.json"),
    // The `5` / `6` group-key pickers: the `team` tag the CloudWatch fixtures
    // carry, and a `Team` cost category over the same three teams.
    fx!("ce", "GetTags", "GetTags.json"),
    fx!("ce", "ListCostCategoryDefinitions", "ListCostCategoryDefinitions.json"),
    // ── S3 / Route 53 (restXml) ──────────────────────────────────────────────
    // Not in the dataset yet, but their list calls need a root element the
    // empty-success reply can't supply (it varies per operation).
    fx!("s3", "GET /", "ListBuckets.xml"),
    // Account-level Block Public Access fully on (`@audit`'s account fact).
    fx!("s3-control", "GET /v20180820/configuration/publicAccessBlock", "GetPublicAccessBlock-account.xml"),
    // The bucket pane's Access Points section (S3 Control; the account id
    // label in front of the host is skipped by `DemoRequest::parse`).
    fx!("s3-control", "GET /v20180820/accesspoint", "ListAccessPoints.xml"),
    fx!("route53", "GET /2013-04-01/hostedzone", "ListHostedZones.xml"),
    fx!("route53", "GET /2013-04-01/healthcheck", "ListHealthChecks.xml"),
];

/// The body of the first fixture matching `service` / `operation` whose
/// `when` substrings all appear in `haystack` (the request URI + body).
pub fn find(service: &str, operation: &str, haystack: &str) -> Option<&'static str> {
    FIXTURES
        .iter()
        .find(|f| {
            f.service == service
                && op_matches(f.operation, operation)
                && f.when.iter().all(|w| haystack.contains(w))
        })
        .map(|f| f.body)
}

/// Exact match, except that a REST fixture's `*` path segment matches any
/// one segment: `GET /2015-03-31/functions/*` answers `GetFunction` for
/// every function name. URL-encoded names stay one segment.
fn op_matches(pattern: &str, operation: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == operation;
    }
    let (p, o): (Vec<_>, Vec<_>) = (pattern.split('/').collect(), operation.split('/').collect());
    p.len() == o.len() && p.iter().zip(&o).all(|(p, o)| *p == "*" || p == o)
}
