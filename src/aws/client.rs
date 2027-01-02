use crate::aws::region::{Home, Partition, Region};
use crate::error::Result;
use aws_config::SdkConfig;

/// A cross-account role assumed from the Organizations accounts list (the
/// management-account → member-account `OrganizationAccountAccessRole` hop).
/// Sessions are always scoped down with the AWS-managed `ReadOnlyAccess`
/// policy, so the temporary credentials cannot mutate anything even though
/// the underlying role is typically AdministratorAccess.
#[derive(Debug, Clone)]
pub struct AssumedOrgRole {
    pub account_id: String,
    pub account_name: String,
    pub role_name: String,
}

/// Session policy pinned onto every assumed-role session — makes the
/// credentials cryptographically read-only regardless of what the member
/// role itself allows. Partition-qualified (#432): China's copy of the
/// managed policy is `arn:aws-cn:iam::aws:policy/ReadOnlyAccess`.
fn readonly_policy_arn(partition: Partition) -> String {
    format!("{}iam::aws:policy/ReadOnlyAccess", partition.arn_prefix())
}

/// The org access role's ARN in `account_id`, in `partition`.
fn org_role_arn(partition: Partition, account_id: &str, role_name: &str) -> String {
    format!("{}iam::{account_id}:role/{role_name}", partition.arn_prefix())
}

/// The partition an `SdkConfig`'s region belongs to (commercial when unset).
fn config_partition(config: &SdkConfig) -> Partition {
    Partition::of_region_name(config.region().map(|r| r.as_ref()).unwrap_or_default())
}

/// Inline session policy layered *alongside* `readonly_policy_arn` for read
/// APIs the AWS-managed `ReadOnlyAccess` policy simply doesn't cover — an
/// assumed session would otherwise fail them with "because no session policy
/// allows …" even though the underlying role is admin (Control Tower's
/// `List*`/`Get*` surfaced this; `support:Describe*` keeps the Trusted
/// Advisor org fan-out working through member-account sessions).
///
/// Multiple session policies are combined into one effective session policy
/// (an Allow in *any* of them counts) which is then intersected with the
/// role's identity policy — so this widens the session only by the read verbs
/// listed here and cannot make it writable.
const READONLY_SUPPLEMENT_POLICY: &str = r#"{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": [
        "controltower:List*",
        "controltower:Get*",
        "controlcatalog:List*",
        "controlcatalog:Get*",
        "support:Describe*"
      ],
      "Resource": "*"
    }
  ]
}"#;

pub struct AwsClients {
    config: SdkConfig,
    region: Region,
    /// Active named profile (None = default credential chain). Persisted so a
    /// region switch keeps the same profile.
    profile: Option<String>,
    /// Custom endpoint URL (e.g. a local floci/LocalStack emulator at
    /// `http://localhost:4566`). When set, every client targets it, S3 uses
    /// path-style addressing, and dummy credentials are injected unless the
    /// user configured some for it (`endpoint_uses_configured_credentials`). Persisted so
    /// region/profile switches keep pointing at the mock. See `resolve_endpoint`.
    endpoint_url: Option<String>,
    /// Cross-account role assumed on top of the base profile credentials
    /// (None = browsing the base account). Persisted so a region switch stays
    /// in the assumed account; a profile switch drops it (an explicit
    /// credential change supersedes the hop).
    assumed_role: Option<AssumedOrgRole>,
    /// Set when the credentials come from a `credential_process` that may
    /// prompt in the terminal (#151); `prime_prompting_credentials` resolves
    /// those before the TUI starts.
    prompting_credentials: bool,
    /// `AWS_PROFILE`, when the default chain (no `profile`) resolves through
    /// it — no static keys in the environment ahead of it. Display and
    /// navigation only: it names the session a saved place belongs to, so
    /// `AWS_PROFILE=prod neboto` and `-p prod` are the same session.
    env_profile: Option<String>,
    /// The region the profile / environment asked for when neboto doesn't
    /// know it (a new region, GovCloud), so the app can say so instead of
    /// silently showing `us-east-1` (#431). The SDK config keeps that region
    /// for its requests — only neboto's own `region` falls back.
    unsupported_region: Option<String>,
    /// Whether the profile / environment chain chose the region (rather
    /// than neboto's `us-east-1` fallback). An empty `AWS_REGION` or
    /// `region =` doesn't count.
    region_from_chain: bool,
}

/// The region the SDK chain asked for, if it named one: an empty
/// `AWS_REGION` / `AWS_DEFAULT_REGION` / `region =` arrives as `Some("")`
/// and means unset.
fn chain_region(config: &aws_config::SdkConfig) -> Option<String> {
    config
        .region()
        .map(|r| r.as_ref().trim().to_string())
        .filter(|r| !r.is_empty())
}

impl AwsClients {
    /// Core constructor: build an `SdkConfig` for the given profile/region and
    /// optional custom endpoint. A `Some(endpoint)` (a local emulator) signs
    /// with dummy `test`/`test` credentials so it works with no real creds —
    /// unless the user configured credentials for it, which an emulator that
    /// checks signatures (the AWS Emulator) needs (#426); see
    /// `endpoint_uses_configured_credentials`.
    async fn build(
        profile: Option<String>,
        region: Option<Region>,
        endpoint: Option<String>,
        assumed_role: Option<AssumedOrgRole>,
    ) -> Result<Self> {
        let mut loader = sdk_defaults();
        if let Some(r) = region {
            loader = loader.region(r.to_sdk_region());
        }
        if let Some(ref name) = profile {
            loader = loader.profile_name(name.clone());
        }
        // Demo mode (`--demo`): every request is answered from embedded
        // fixtures by the replay HTTP client — no network, no credentials.
        // A profile or role switch rebuilds through here and stays in demo.
        let demo = crate::demo::enabled();
        let mock_creds = demo
            || (endpoint.is_some()
                && !endpoint_uses_configured_credentials(profile.is_some(), |k| {
                    std::env::var(k).ok()
                }));
        if demo {
            loader = loader.http_client(crate::demo::http_client());
        } else if let Some(ref ep) = endpoint {
            loader = loader.endpoint_url(ep.clone());
        }
        if mock_creds {
            loader = loader.credentials_provider(mock_credentials());
        }
        let mut config = loader.load().await;
        config = with_throttle_retries(config);

        // An explicitly chosen profile must supply the credentials. The SDK's
        // default chain (what `loader.profile_name` feeds) tries the
        // `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` environment pair
        // *before* the named profile, so with keys exported in the shell a
        // `P` switch announced the new profile while every call kept signing
        // with the old account's keys — the top bar showed the new name over
        // the old account id. Pin the profile-file provider directly instead,
        // which is what `aws --profile` does: the explicit choice wins over
        // the environment. (An explicit profile always supplies an
        // emulator's credentials too, so mock creds never reach here with one.)
        if let (Some(name), false) = (profile.as_deref(), mock_creds) {
            config = with_profile_credentials(config, name);
        }

        // A `credential_process` can prompt on the tty (granted + pass → gpg
        // pinentry). Route it through the terminal handoff so the prompt gets
        // a clean screen instead of fighting the TUI for it (#151).
        let prompting_credentials =
            !mock_creds && credential_process_profile(profile.as_deref()).is_some();
        if prompting_credentials {
            let name = credential_process_profile(profile.as_deref()).unwrap_or_default();
            if let Some(inner) = config.credentials_provider() {
                config = config
                    .into_builder()
                    .credentials_provider(
                        aws_credential_types::provider::SharedCredentialsProvider::new(
                            TerminalCredentialProcess::new(inner, name),
                        ),
                    )
                    .build();
            }
        }

        // Layer the assumed role on top of the base credentials. The provider
        // re-runs AssumeRole when the session expires (the SDK's identity
        // cache holds the temporary credentials until then), so a long-lived
        // browse session keeps working past the 1h default.
        if let (Some(role), false) = (&assumed_role, demo) {
            let partition = config_partition(&config);
            let role_arn = org_role_arn(partition, &role.account_id, &role.role_name);
            let provider = aws_config::sts::AssumeRoleProvider::builder(role_arn)
                .session_name("neboto-readonly")
                .policy_arns(vec![readonly_policy_arn(partition)])
                .policy(READONLY_SUPPLEMENT_POLICY)
                .configure(&config)
                .build()
                .await;
            config = config
                .into_builder()
                .credentials_provider(
                    aws_credential_types::provider::SharedCredentialsProvider::new(provider),
                )
                .build();
        }

        let env_profile = match (&profile, &endpoint, demo) {
            (None, None, false) => env_chain_profile(),
            _ => None,
        };

        let asked = chain_region(&config);
        let region_from_chain = region.is_none() && asked.is_some();
        let unsupported_region = match region {
            Some(_) => None,
            None => asked.clone().filter(|r| Region::from_str(r).is_none()),
        };
        // An empty region would reach every client as-is and fail each
        // request ("`region` - must be a valid host label"): sign for the
        // fallback neboto shows instead.
        if region.is_none() && asked.is_none() && config.region().is_some() {
            config = config.into_builder().region(Region::UsEast1.to_sdk_region()).build();
        }
        let region = region
            .or_else(|| asked.as_deref().and_then(Region::from_str))
            .unwrap_or(Region::UsEast1);

        super::debug_log::session(
            profile.as_deref().or(env_profile.as_deref()),
            region.as_str(),
            endpoint.as_deref(),
            mock_creds,
            assumed_role.as_ref().map(|r| (r.account_id.as_str(), r.role_name.as_str())),
        );

        Ok(Self {
            config,
            region,
            profile,
            endpoint_url: endpoint,
            assumed_role,
            prompting_credentials,
            env_profile,
            unsupported_region,
            region_from_chain,
        })
    }

    /// Create new AWS clients with default region from AWS config and an optional
    /// explicit endpoint override (e.g. from the config file's `endpoint_url`).
    /// The `AWS_ENDPOINT_URL` env var still wins over the explicit value.
    pub async fn new_with_endpoint(endpoint: Option<String>) -> Result<Self> {
        Self::build(None, None, resolve_endpoint(endpoint), None).await
    }

    /// Test-only offline clients: pinned region + a dead localhost endpoint
    /// (which also injects the mock credentials), so construction never
    /// consults the environment and any stray fetch fails fast with
    /// connection-refused instead of dialing AWS.
    #[cfg(test)]
    pub(crate) async fn new_for_test() -> Self {
        Self::build(
            None,
            Some(Region::UsEast1),
            Some("http://127.0.0.1:1".to_string()),
            None,
        )
        .await
        .expect("offline client build")
    }

    /// Test-only demo clients: the replay HTTP client of `--demo`, without
    /// flipping the process-wide `demo::enable()` flag — that would move every
    /// other test's dead-endpoint clients onto fixture data too.
    #[cfg(test)]
    pub(crate) async fn new_demo_for_test() -> Self {
        Self::new_with_http_for_test(crate::demo::http_client()).await
    }

    /// Test-only clients on a caller-supplied HTTP client — for a test that
    /// needs AWS to answer something no demo fixture should (an error, say).
    #[cfg(test)]
    pub(crate) async fn new_with_http_for_test(
        http: aws_smithy_runtime_api::client::http::SharedHttpClient,
    ) -> Self {
        let config = sdk_defaults()
            .region(Region::UsEast1.to_sdk_region())
            .http_client(http)
            .credentials_provider(mock_credentials())
            .load()
            .await;
        Self {
            config,
            region: Region::UsEast1,
            profile: None,
            endpoint_url: None,
            assumed_role: None,
            prompting_credentials: false,
            env_profile: None,
            unsupported_region: None,
            region_from_chain: false,
        }
    }

    /// A partition-global service's home in the current partition (#432):
    /// `us-east-1` (or `us-west-2`) commercially, `cn-north*-1` in China.
    /// Where the partition doesn't offer the service, the current region —
    /// callers check `ServiceType::offered_in` before using such a client.
    fn home(&self, home: Home) -> aws_sdk_ec2::config::Region {
        self.region.partition().home(home).unwrap_or(self.region).to_sdk_region()
    }

    /// Get the current region
    pub fn current_region(&self) -> Region {
        self.region
    }

    /// The configured region neboto doesn't support, if that's what this
    /// build fell back from (see the field).
    pub fn unsupported_region(&self) -> Option<&str> {
        self.unsupported_region.as_deref()
    }

    /// Whether the profile / environment chain chose this region and
    /// neboto knows it (see the field).
    pub fn region_from_chain(&self) -> bool {
        self.region_from_chain && self.unsupported_region.is_none()
    }

    /// The underlying `SdkConfig`. Exposed so a service can build clients pinned
    /// to a region it discovers at runtime (e.g. Resource Explorer targeting its
    /// aggregator-index region) rather than the currently-selected one.
    pub fn sdk_config(&self) -> &aws_config::SdkConfig {
        &self.config
    }

    /// The active profile name, if any.
    pub fn current_profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// The profile the credentials come from: the chosen one, else the
    /// `AWS_PROFILE` the default chain resolves through. `None` for
    /// credentials with no profile name — static or session keys in the
    /// environment, an instance or container role.
    pub fn nav_profile(&self) -> Option<&str> {
        self.profile.as_deref().or(self.env_profile.as_deref())
    }

    /// The active custom endpoint, if pointing at a mock emulator.
    pub fn current_endpoint(&self) -> Option<&str> {
        self.endpoint_url.as_deref()
    }

    /// The cross-account role currently assumed, if any.
    pub fn current_assumed_role(&self) -> Option<&AssumedOrgRole> {
        self.assumed_role.as_ref()
    }

    /// Test-only: mark a member-account role as assumed without the STS call.
    #[cfg(test)]
    pub(crate) fn set_assumed_role_for_test(&mut self, role: AssumedOrgRole) {
        self.assumed_role = Some(role);
    }

    #[cfg(test)]
    pub(crate) fn set_profile_for_test(&mut self, profile: &str) {
        self.profile = Some(profile.to_string());
    }

    /// Switch to a different region, keeping the active profile + endpoint
    /// (and, when browsing a member account, the assumed role).
    pub async fn switch_region(&self, new_region: Region) -> Result<Self> {
        Self::build(
            self.profile.clone(),
            Some(new_region),
            self.endpoint_url.clone(),
            self.assumed_role.clone(),
        )
        .await
    }

    /// The same credentials pointed at another region, without rebuilding:
    /// the multi-region fan-out (`neboto ls --regions`, #92) lists one
    /// service in several regions side by side, and re-resolving the
    /// profile (or re-assuming an org role) once per region would be N
    /// credential chains for one identity. The `cloudwatch_us_west_2_client`
    /// precedent, for the whole client set.
    pub fn for_region(&self, region: Region) -> Self {
        Self {
            config: self.config.clone().into_builder().region(region.to_sdk_region()).build(),
            region,
            profile: self.profile.clone(),
            endpoint_url: self.endpoint_url.clone(),
            assumed_role: self.assumed_role.clone(),
            prompting_credentials: self.prompting_credentials,
            env_profile: self.env_profile.clone(),
            unsupported_region: None,
            region_from_chain: false,
        }
    }

    /// Switch to a different profile, keeping the current region + endpoint —
    /// unless the profile's own region is in another **partition** (#431):
    /// China (`aws-cn`) credentials only work on China endpoints, so a profile
    /// set to `cn-north-1` lands there rather than signing for the current
    /// commercial region (and back). Within a partition the current region
    /// stays, as it always has. A profile region neboto doesn't know keeps the
    /// current region and is reported through `unsupported_region`.
    /// Drops any assumed role — picking a profile is an explicit credential
    /// change that supersedes the cross-account hop.
    pub async fn switch_profile(&self, profile: String) -> Result<Self> {
        // Only the profile file's `region` (following `source_profile`) —
        // not the SDK's whole region chain, which would also try the EC2
        // metadata service and stall every `P` off EC2.
        use aws_config::meta::region::ProvideRegion;
        let own = aws_config::profile::ProfileFileRegionProvider::builder()
            .profile_name(&profile)
            .build()
            .region()
            .await
            .map(|r| r.as_ref().trim().to_string())
            .filter(|r| !r.is_empty());
        let (region, unsupported) = region_after_profile_switch(self.region, own.as_deref());
        let mut clients = Self::build(Some(profile), Some(region), self.endpoint_url.clone(), None).await?;
        clients.unsupported_region = unsupported;
        Ok(clients)
    }

    /// Assume `role_name` in a member account (the Organizations `s` action),
    /// keeping the current profile/region/endpoint. The AssumeRole is
    /// validated eagerly with a direct STS call using the *base* credentials —
    /// a missing role (invited accounts don't get `OrganizationAccountAccessRole`)
    /// or a denied `sts:AssumeRole` surfaces here as a clean error and leaves
    /// the current clients untouched.
    pub async fn assume_org_role(
        &self,
        account_id: &str,
        account_name: &str,
        role_name: &str,
    ) -> Result<Self> {
        let role = AssumedOrgRole {
            account_id: account_id.to_string(),
            account_name: account_name.to_string(),
            role_name: role_name.to_string(),
        };

        // Validate from *base* (non-assumed) credentials. Role chaining is not
        // wanted: the member role trusts the management account, so a hop from
        // member account A to member account B must re-assume from base creds.
        let base = Self::build(
            self.profile.clone(),
            Some(self.region),
            self.endpoint_url.clone(),
            None,
        )
        .await?;

        // Probe with the same scoped-down policy the real session uses, so a
        // missing role / denied sts:AssumeRole errors here (via the
        // From<SdkError> conversion → the real AWS message) instead of as an
        // opaque credentials failure on the first resource load.
        let partition = self.region.partition();
        let role_arn = org_role_arn(partition, account_id, role_name);
        base.sts_client()
            .assume_role()
            .role_arn(&role_arn)
            .role_session_name("neboto-readonly")
            .policy_arns(
                aws_sdk_sts::types::PolicyDescriptorType::builder()
                    .arn(readonly_policy_arn(partition))
                    .build(),
            )
            .policy(READONLY_SUPPLEMENT_POLICY)
            .duration_seconds(900)
            .send()
            .await?;

        Self::build(
            self.profile.clone(),
            Some(self.region),
            self.endpoint_url.clone(),
            Some(role),
        )
        .await
    }

    /// Re-point an `SdkConfig` at **another account** in the same region, via
    /// the same read-only assumed session the member-account switch uses.
    ///
    /// This exists for one specific shape: data that can only be read from an
    /// account other than the one being browsed, where hopping the whole app
    /// would lose the view you're in. Control Tower is the case — its APIs
    /// answer only in the management account while its Config aggregator
    /// lives only in the audit account, so one screen needs both.
    ///
    /// Unlike `assume_org_role` this does not validate eagerly: the caller is
    /// a best-effort load phase whose failure is already a warning, so a
    /// missing role surfaces there rather than tearing down the view.
    pub async fn assume_config_for_account(
        base: &SdkConfig,
        account_id: &str,
        role_name: &str,
    ) -> SdkConfig {
        let partition = config_partition(base);
        let role_arn = org_role_arn(partition, account_id, role_name);
        let provider = aws_config::sts::AssumeRoleProvider::builder(role_arn)
            .session_name("neboto-readonly")
            .policy_arns(vec![readonly_policy_arn(partition)])
            .policy(READONLY_SUPPLEMENT_POLICY)
            .configure(base)
            .build()
            .await;
        base.clone()
            .into_builder()
            .credentials_provider(
                aws_credential_types::provider::SharedCredentialsProvider::new(provider),
            )
            .build()
    }

    /// Resolve a prompting `credential_process` now, while the terminal is
    /// still in normal mode, so its passphrase prompt shows before the TUI
    /// rather than under it. The result is cached by the provider, so the
    /// first request doesn't run the process again. A failure is left for the
    /// first load to report, as it would be without this.
    pub async fn prime_prompting_credentials(&self) {
        use aws_credential_types::provider::ProvideCredentials;
        if !self.prompting_credentials {
            return;
        }
        if let Some(provider) = self.config.credentials_provider() {
            let _ = provider.provide_credentials().await;
        }
    }

    /// Drop the assumed role and return to the base profile credentials,
    /// keeping the current region + endpoint.
    /// Back to the credentials neboto started with — the default chain, no
    /// named profile (env keys, `AWS_PROFILE`, an instance role). The
    /// environment is the process's own, so it still says what it said at
    /// startup; short-term keys may have expired since, which the first call
    /// reports.
    pub async fn switch_to_startup_credentials(&self) -> Result<Self> {
        Self::build(None, Some(self.region), self.endpoint_url.clone(), None).await
    }

    pub async fn drop_assumed_role(&self) -> Result<Self> {
        Self::build(self.profile.clone(), Some(self.region), self.endpoint_url.clone(), None).await
    }

    pub fn ec2_client(&self) -> aws_sdk_ec2::Client {
        aws_sdk_ec2::Client::new(&self.config)
    }

    #[allow(dead_code)]
    pub fn rds_client(&self) -> aws_sdk_rds::Client {
        aws_sdk_rds::Client::new(&self.config)
    }

    pub fn pi_client(&self) -> aws_sdk_pi::Client {
        aws_sdk_pi::Client::new(&self.config)
    }

    pub fn ecs_client(&self) -> aws_sdk_ecs::Client {
        aws_sdk_ecs::Client::new(&self.config)
    }

    pub fn ecr_client(&self) -> aws_sdk_ecr::Client {
        aws_sdk_ecr::Client::new(&self.config)
    }

    pub fn ec2_vpc_client(&self) -> aws_sdk_ec2::Client {
        // VPC uses EC2 client
        aws_sdk_ec2::Client::new(&self.config)
    }

    pub fn cloudtrail_client(&self) -> aws_sdk_cloudtrail::Client {
        aws_sdk_cloudtrail::Client::new(&self.config)
    }

    pub fn s3_client(&self) -> aws_sdk_s3::Client {
        // Against a local emulator, virtual-host bucket addressing
        // (`bucket.localhost`) doesn't resolve — force path-style.
        if self.endpoint_url.is_some() {
            let cfg = aws_sdk_s3::config::Builder::from(&self.config)
                .force_path_style(true)
                .build();
            aws_sdk_s3::Client::from_conf(cfg)
        } else {
            aws_sdk_s3::Client::new(&self.config)
        }
    }

    pub fn ssoadmin_client(&self) -> aws_sdk_ssoadmin::Client {
        aws_sdk_ssoadmin::Client::new(&self.config)
    }

    pub fn identitystore_client(&self) -> aws_sdk_identitystore::Client {
        aws_sdk_identitystore::Client::new(&self.config)
    }

    pub fn cloudformation_client(&self) -> aws_sdk_cloudformation::Client {
        aws_sdk_cloudformation::Client::new(&self.config)
    }

    pub fn lambda_client(&self) -> aws_sdk_lambda::Client {
        aws_sdk_lambda::Client::new(&self.config)
    }

    pub fn route53_client(&self) -> aws_sdk_route53::Client {
        aws_sdk_route53::Client::new(&self.config)
    }

    pub fn route53resolver_client(&self) -> aws_sdk_route53resolver::Client {
        aws_sdk_route53resolver::Client::new(&self.config)
    }

    pub fn route53profiles_client(&self) -> aws_sdk_route53profiles::Client {
        aws_sdk_route53profiles::Client::new(&self.config)
    }

    pub fn acm_client(&self) -> aws_sdk_acm::Client {
        aws_sdk_acm::Client::new(&self.config)
    }

    pub fn sfn_client(&self) -> aws_sdk_sfn::Client {
        aws_sdk_sfn::Client::new(&self.config)
    }

    /// Resource Groups Tagging API — list-time tags for services whose own
    /// tag APIs are per-resource (`crate::aws::tags::ListTimeTags`, #29).
    pub fn tagging_client(&self) -> aws_sdk_resourcegroupstagging::Client {
        aws_sdk_resourcegroupstagging::Client::new(&self.config)
    }

    pub fn cloudwatch_client(&self) -> aws_sdk_cloudwatch::Client {
        aws_sdk_cloudwatch::Client::new(&self.config)
    }

    pub fn logs_client(&self) -> aws_sdk_cloudwatchlogs::Client {
        aws_sdk_cloudwatchlogs::Client::new(&self.config)
    }

    pub fn oam_client(&self) -> aws_sdk_oam::Client {
        aws_sdk_oam::Client::new(&self.config)
    }

    pub fn sts_client(&self) -> aws_sdk_sts::Client {
        aws_sdk_sts::Client::new(&self.config)
    }

    pub fn iam_client(&self) -> aws_sdk_iam::Client {
        aws_sdk_iam::Client::new(&self.config)
    }

    pub fn organizations_client(&self) -> aws_sdk_organizations::Client {
        aws_sdk_organizations::Client::new(&self.config)
    }

    pub fn controltower_client(&self) -> aws_sdk_controltower::Client {
        aws_sdk_controltower::Client::new(&self.config)
    }

    pub fn controlcatalog_client(&self) -> aws_sdk_controlcatalog::Client {
        aws_sdk_controlcatalog::Client::new(&self.config)
    }

    pub fn servicecatalog_client(&self) -> aws_sdk_servicecatalog::Client {
        aws_sdk_servicecatalog::Client::new(&self.config)
    }

    pub fn s3files_client(&self) -> aws_sdk_s3files::Client {
        aws_sdk_s3files::Client::new(&self.config)
    }

    /// S3 Control — the account-level Block Public Access setting (`@audit`).
    pub fn s3control_client(&self) -> aws_sdk_s3control::Client {
        aws_sdk_s3control::Client::new(&self.config)
    }

    pub fn s3tables_client(&self) -> aws_sdk_s3tables::Client {
        aws_sdk_s3tables::Client::new(&self.config)
    }

    /// S3 Control pinned to a bucket's region — access points are regional
    /// and listed from the region their bucket lives in. Every call also takes
    /// the account id, which the SDK puts in the host
    /// (`{account}.s3-control.{region}.amazonaws.com`).
    pub fn s3control_client_for_region(&self, region: &str) -> aws_sdk_s3control::Client {
        let cfg = aws_sdk_s3control::config::Builder::from(&self.config)
            .region(aws_sdk_s3control::config::Region::new(region.to_string()))
            .build();
        aws_sdk_s3control::Client::from_conf(cfg)
    }

    pub fn accessanalyzer_client(&self) -> aws_sdk_accessanalyzer::Client {
        aws_sdk_accessanalyzer::Client::new(&self.config)
    }

    pub fn elb_client(&self) -> aws_sdk_elasticloadbalancingv2::Client {
        aws_sdk_elasticloadbalancingv2::Client::new(&self.config)
    }

    pub fn app_autoscaling_client(&self) -> aws_sdk_applicationautoscaling::Client {
        aws_sdk_applicationautoscaling::Client::new(&self.config)
    }

    pub fn asg_client(&self) -> aws_sdk_autoscaling::Client {
        aws_sdk_autoscaling::Client::new(&self.config)
    }

    pub fn compute_optimizer_client(&self) -> aws_sdk_computeoptimizer::Client {
        aws_sdk_computeoptimizer::Client::new(&self.config)
    }

    pub fn sqs_client(&self) -> aws_sdk_sqs::Client {
        aws_sdk_sqs::Client::new(&self.config)
    }

    pub fn sns_client(&self) -> aws_sdk_sns::Client {
        aws_sdk_sns::Client::new(&self.config)
    }

    pub fn secretsmanager_client(&self) -> aws_sdk_secretsmanager::Client {
        aws_sdk_secretsmanager::Client::new(&self.config)
    }

    pub fn ssm_client(&self) -> aws_sdk_ssm::Client {
        aws_sdk_ssm::Client::new(&self.config)
    }

    /// Cost Explorer is a global service served from one endpoint per
    /// partition (`us-east-1`; China `cn-northwest-1`), so the client is pinned
    /// to its home regardless of the selected region (`ServiceType::is_global()`
    /// keys the cache on `us-east-1` — a key only).
    pub fn costexplorer_client(&self) -> aws_sdk_costexplorer::Client {
        let cfg = aws_sdk_costexplorer::config::Builder::from(&self.config)
            .region(self.home(Home::CostExplorer))
            .build();
        aws_sdk_costexplorer::Client::from_conf(cfg)
    }

    /// AWS Budgets is a global service with one home per partition, like
    /// Cost Explorer.
    pub fn budgets_client(&self) -> aws_sdk_budgets::Client {
        let cfg = aws_sdk_budgets::config::Builder::from(&self.config)
            .region(self.home(Home::Budgets))
            .build();
        aws_sdk_budgets::Client::from_conf(cfg)
    }

    /// The Invoicing API is a global service in `us-east-1`, like Cost
    /// Explorer / Budgets. Not offered in China.
    pub fn invoicing_client(&self) -> aws_sdk_invoicing::Client {
        let cfg = aws_sdk_invoicing::config::Builder::from(&self.config)
            .region(self.home(Home::Invoicing))
            .build();
        aws_sdk_invoicing::Client::from_conf(cfg)
    }

    /// CloudFront is a global service with one home per partition (`us-east-1`;
    /// China `cn-northwest-1`); pin the client there regardless of the
    /// selected region.
    pub fn cloudfront_client(&self) -> aws_sdk_cloudfront::Client {
        let cfg = aws_sdk_cloudfront::config::Builder::from(&self.config)
            .region(self.home(Home::CloudFront))
            .build();
        aws_sdk_cloudfront::Client::from_conf(cfg)
    }

    /// CloudWatch Logs in CloudFront's home region, where a distribution's
    /// standard logging (v2) delivery sources live.
    pub fn logs_client_cloudfront_home(&self) -> aws_sdk_cloudwatchlogs::Client {
        let cfg = aws_sdk_cloudwatchlogs::config::Builder::from(&self.config)
            .region(self.home(Home::CloudFront))
            .build();
        aws_sdk_cloudwatchlogs::Client::from_conf(cfg)
    }

    pub fn kms_client(&self) -> aws_sdk_kms::Client {
        aws_sdk_kms::Client::new(&self.config)
    }

    pub fn ram_client(&self) -> aws_sdk_ram::Client {
        aws_sdk_ram::Client::new(&self.config)
    }

    pub fn workspaces_client(&self) -> aws_sdk_workspaces::Client {
        aws_sdk_workspaces::Client::new(&self.config)
    }

    pub fn awsconfig_client(&self) -> aws_sdk_config::Client {
        aws_sdk_config::Client::new(&self.config)
    }

    /// The account this session is currently browsing, when it's an assumed
    /// one. `None` means the base profile's own account.
    pub fn assumed_account_id(&self) -> Option<&str> {
        self.assumed_role.as_ref().map(|r| r.account_id.as_str())
    }


    pub fn wafv2_client(&self) -> aws_sdk_wafv2::Client {
        aws_sdk_wafv2::Client::new(&self.config)
    }

    pub fn directconnect_client(&self) -> aws_sdk_directconnect::Client {
        aws_sdk_directconnect::Client::new(&self.config)
    }

    pub fn apigateway_client(&self) -> aws_sdk_apigateway::Client {
        aws_sdk_apigateway::Client::new(&self.config)
    }

    pub fn apigatewayv2_client(&self) -> aws_sdk_apigatewayv2::Client {
        aws_sdk_apigatewayv2::Client::new(&self.config)
    }

    pub fn service_quotas_client(&self) -> aws_sdk_servicequotas::Client {
        aws_sdk_servicequotas::Client::new(&self.config)
    }

    pub fn dynamodb_client(&self) -> aws_sdk_dynamodb::Client {
        aws_sdk_dynamodb::Client::new(&self.config)
    }

    pub fn eks_client(&self) -> aws_sdk_eks::Client {
        aws_sdk_eks::Client::new(&self.config)
    }

    pub fn efs_client(&self) -> aws_sdk_efs::Client {
        aws_sdk_efs::Client::new(&self.config)
    }

    pub fn elasticache_client(&self) -> aws_sdk_elasticache::Client {
        aws_sdk_elasticache::Client::new(&self.config)
    }

    pub fn opensearch_client(&self) -> aws_sdk_opensearch::Client {
        aws_sdk_opensearch::Client::new(&self.config)
    }

    pub fn kinesis_client(&self) -> aws_sdk_kinesis::Client {
        aws_sdk_kinesis::Client::new(&self.config)
    }

    pub fn firehose_client(&self) -> aws_sdk_firehose::Client {
        aws_sdk_firehose::Client::new(&self.config)
    }

    pub fn athena_client(&self) -> aws_sdk_athena::Client {
        aws_sdk_athena::Client::new(&self.config)
    }

    pub fn glue_client(&self) -> aws_sdk_glue::Client {
        aws_sdk_glue::Client::new(&self.config)
    }

    pub fn sesv2_client(&self) -> aws_sdk_sesv2::Client {
        aws_sdk_sesv2::Client::new(&self.config)
    }

    pub fn kafka_client(&self) -> aws_sdk_kafka::Client {
        aws_sdk_kafka::Client::new(&self.config)
    }

    pub fn batch_client(&self) -> aws_sdk_batch::Client {
        aws_sdk_batch::Client::new(&self.config)
    }

    pub fn xray_client(&self) -> aws_sdk_xray::Client {
        aws_sdk_xray::Client::new(&self.config)
    }

    pub fn dms_client(&self) -> aws_sdk_databasemigration::Client {
        aws_sdk_databasemigration::Client::new(&self.config)
    }

    pub fn datasync_client(&self) -> aws_sdk_datasync::Client {
        aws_sdk_datasync::Client::new(&self.config)
    }

    pub fn synthetics_client(&self) -> aws_sdk_synthetics::Client {
        aws_sdk_synthetics::Client::new(&self.config)
    }

    pub fn mq_client(&self) -> aws_sdk_mq::Client {
        aws_sdk_mq::Client::new(&self.config)
    }

    pub fn apiportal_client(&self) -> aws_sdk_apiportal::Client {
        aws_sdk_apiportal::Client::new(&self.config)
    }

    pub fn beanstalk_client(&self) -> aws_sdk_elasticbeanstalk::Client {
        aws_sdk_elasticbeanstalk::Client::new(&self.config)
    }

    pub fn fms_client(&self) -> aws_sdk_fms::Client {
        aws_sdk_fms::Client::new(&self.config)
    }

    pub fn redshift_client(&self) -> aws_sdk_redshift::Client {
        aws_sdk_redshift::Client::new(&self.config)
    }

    pub fn redshift_serverless_client(&self) -> aws_sdk_redshiftserverless::Client {
        aws_sdk_redshiftserverless::Client::new(&self.config)
    }

    pub fn appsync_client(&self) -> aws_sdk_appsync::Client {
        aws_sdk_appsync::Client::new(&self.config)
    }

    pub fn transfer_client(&self) -> aws_sdk_transfer::Client {
        aws_sdk_transfer::Client::new(&self.config)
    }

    pub fn eventbridge_client(&self) -> aws_sdk_eventbridge::Client {
        aws_sdk_eventbridge::Client::new(&self.config)
    }

    pub fn scheduler_client(&self) -> aws_sdk_scheduler::Client {
        aws_sdk_scheduler::Client::new(&self.config)
    }

    pub fn pipes_client(&self) -> aws_sdk_pipes::Client {
        aws_sdk_pipes::Client::new(&self.config)
    }

    pub fn guardduty_client(&self) -> aws_sdk_guardduty::Client {
        aws_sdk_guardduty::Client::new(&self.config)
    }

    pub fn securityhub_client(&self) -> aws_sdk_securityhub::Client {
        aws_sdk_securityhub::Client::new(&self.config)
    }

    pub fn cognito_idp_client(&self) -> aws_sdk_cognitoidentityprovider::Client {
        aws_sdk_cognitoidentityprovider::Client::new(&self.config)
    }

    pub fn cognito_identity_client(&self) -> aws_sdk_cognitoidentity::Client {
        aws_sdk_cognitoidentity::Client::new(&self.config)
    }

    pub fn continuum_client(&self) -> aws_sdk_continuum::Client {
        aws_sdk_continuum::Client::new(&self.config)
    }

    pub fn inspector2_client(&self) -> aws_sdk_inspector2::Client {
        aws_sdk_inspector2::Client::new(&self.config)
    }

    pub fn backup_client(&self) -> aws_sdk_backup::Client {
        aws_sdk_backup::Client::new(&self.config)
    }

    pub fn network_firewall_client(&self) -> aws_sdk_networkfirewall::Client {
        aws_sdk_networkfirewall::Client::new(&self.config)
    }

    pub fn codecommit_client(&self) -> aws_sdk_codecommit::Client {
        aws_sdk_codecommit::Client::new(&self.config)
    }

    pub fn codebuild_client(&self) -> aws_sdk_codebuild::Client {
        aws_sdk_codebuild::Client::new(&self.config)
    }

    pub fn codepipeline_client(&self) -> aws_sdk_codepipeline::Client {
        aws_sdk_codepipeline::Client::new(&self.config)
    }

    pub fn codedeploy_client(&self) -> aws_sdk_codedeploy::Client {
        aws_sdk_codedeploy::Client::new(&self.config)
    }

    pub fn codeartifact_client(&self) -> aws_sdk_codeartifact::Client {
        aws_sdk_codeartifact::Client::new(&self.config)
    }

    pub fn fsx_client(&self) -> aws_sdk_fsx::Client {
        aws_sdk_fsx::Client::new(&self.config)
    }

    pub fn bedrock_client(&self) -> aws_sdk_bedrock::Client {
        aws_sdk_bedrock::Client::new(&self.config)
    }

    pub fn bedrockagent_client(&self) -> aws_sdk_bedrockagent::Client {
        aws_sdk_bedrockagent::Client::new(&self.config)
    }

    pub fn context_client(&self) -> aws_sdk_context::Client {
        aws_sdk_context::Client::new(&self.config)
    }

    /// Bedrock AgentCore **control** plane (`bedrock-agentcore-control`) — the
    /// runtime/gateway/memory/identity/tool resource definitions. Distinct from
    /// `bedrockagent_client` (Bedrock Agents, a different service).
    pub fn agentcore_control_client(&self) -> aws_sdk_bedrockagentcorecontrol::Client {
        aws_sdk_bedrockagentcorecontrol::Client::new(&self.config)
    }

    /// Bedrock AgentCore **data** plane (`bedrock-agentcore`) — memory
    /// actors/sessions/events and tool sessions. Read paths only.
    pub fn agentcore_client(&self) -> aws_sdk_bedrockagentcore::Client {
        aws_sdk_bedrockagentcore::Client::new(&self.config)
    }

    pub fn health_client(&self) -> aws_sdk_health::Client {
        let cfg = aws_sdk_health::config::Builder::from(&self.config)
            .region(self.home(Home::Health))
            .build();
        aws_sdk_health::Client::from_conf(cfg)
    }

    pub fn resourcegroups_client(&self) -> aws_sdk_resourcegroups::Client {
        aws_sdk_resourcegroups::Client::new(&self.config)
    }

    /// Global Accelerator's control plane lives only in `us-west-2` (not
    /// offered in China); pin the client there regardless of the selected region. (`is_global()` keys the
    /// *cache* on us-east-1 — independent of this client region, both correct.)
    pub fn globalaccelerator_client(&self) -> aws_sdk_globalaccelerator::Client {
        let cfg = aws_sdk_globalaccelerator::config::Builder::from(&self.config)
            .region(self.home(Home::GlobalAccelerator))
            .build();
        aws_sdk_globalaccelerator::Client::from_conf(cfg)
    }

    /// The AWS Support API (Trusted Advisor) is served from one home per
    /// partition (`us-east-1`; China `cn-north-1`); pin the client there. `is_global()`
    /// keys the cache on us-east-1 to match.
    pub fn support_client(&self) -> aws_sdk_support::Client {
        let cfg = aws_sdk_support::config::Builder::from(&self.config)
            .region(self.home(Home::Support))
            .build();
        aws_sdk_support::Client::from_conf(cfg)
    }

    /// The newer Trusted Advisor API (Priority recommendations), `us-east-1`
    /// — org recommendations are global. Not offered in China.
    pub fn trustedadvisor_client(&self) -> aws_sdk_trustedadvisor::Client {
        let cfg = aws_sdk_trustedadvisor::config::Builder::from(&self.config)
            .region(self.home(Home::TrustedAdvisor))
            .build();
        aws_sdk_trustedadvisor::Client::from_conf(cfg)
    }

    /// WAFv2 CLOUDFRONT scope lives in CloudFront's home (`us-east-1`; China
    /// assumed `cn-northwest-1`, see `Home::WafCloudFront`).
    pub fn wafv2_cloudfront_client(&self) -> aws_sdk_wafv2::Client {
        let cfg = aws_sdk_wafv2::config::Builder::from(&self.config)
            .region(self.home(Home::WafCloudFront))
            .build();
        aws_sdk_wafv2::Client::from_conf(cfg)
    }

    /// S3 client pinned to a specific region — for fetching objects whose URL
    /// names a bucket outside the current region (Service Catalog template
    /// buckets).
    pub fn s3_client_for_region(&self, region: &str) -> aws_sdk_s3::Client {
        let mut builder = aws_sdk_s3::config::Builder::from(&self.config)
            .region(aws_sdk_s3::config::Region::new(region.to_string()));
        if self.endpoint_url.is_some() {
            builder = builder.force_path_style(true);
        }
        aws_sdk_s3::Client::from_conf(builder.build())
    }

    /// CloudWatch Logs client pinned to a specific region — for tailing log
    /// groups that live outside the current region (a CLOUDFRONT-scope WAF
    /// web ACL logs to us-east-1).
    pub fn logs_client_for_region(&self, region: &str) -> aws_sdk_cloudwatchlogs::Client {
        let cfg = aws_sdk_cloudwatchlogs::config::Builder::from(&self.config)
            .region(aws_sdk_cloudwatchlogs::config::Region::new(region.to_string()))
            .build();
        aws_sdk_cloudwatchlogs::Client::from_conf(cfg)
    }

    /// CloudWatch client pinned to the WAF CLOUDFRONT home (`us-east-1`;
    /// China `cn-northwest-1`) for its global-scope metrics.
    pub fn cloudwatch_us_east_1_client(&self) -> aws_sdk_cloudwatch::Client {
        let cfg = aws_sdk_cloudwatch::config::Builder::from(&self.config)
            .region(self.home(Home::WafCloudFront))
            .build();
        aws_sdk_cloudwatch::Client::from_conf(cfg)
    }

    /// CloudWatch client pinned to Global Accelerator's home (`us-west-2`),
    /// the only place it publishes `AWS/GlobalAccelerator` metrics.
    pub fn cloudwatch_us_west_2_client(&self) -> aws_sdk_cloudwatch::Client {
        let cfg = aws_sdk_cloudwatch::config::Builder::from(&self.config)
            .region(self.home(Home::GlobalAccelerator))
            .build();
        aws_sdk_cloudwatch::Client::from_conf(cfg)
    }

    /// CloudWatch client for an arbitrary region — unlike the two pinned
    /// factories above, the region isn't known until something is read at
    /// runtime (a dashboard widget declares its own `region`).
    pub fn cloudwatch_client_in(&self, region: &str) -> aws_sdk_cloudwatch::Client {
        cloudwatch_client_for(&self.config, region)
    }

}

/// Build a CloudWatch client for `region` off an already-resolved base config.
/// The SDK loader every client starts from. The app name puts `app/neboto`
/// in each request's User-Agent, so CloudTrail's `userAgent` field shows
/// which calls neboto made — anyone can audit the read-only claim from their
/// own trail. Configs derived with `into_builder` (profile pinning, assumed
/// roles) keep it.
/// Attempts per call under [`with_throttle_retries`].
const THROTTLE_MAX_ATTEMPTS: u32 = 5;

/// Retry posture for large accounts (#115). The SDK default is `standard`
/// with 3 attempts: backoff with jitter on throttling errors, but an 8-way
/// fan-out against a 5 TPS API (Organizations, IAM, Route 53) can spend all
/// three and surface as a partial load when slower pacing would have
/// succeeded. `adaptive` adds the SDK's client-side rate limiter: after the
/// first throttle it paces every client of that service (the limiter is a
/// process-wide map keyed by service, so our per-call clients share it),
/// and with no throttling it costs nothing. Five attempts was API
/// Gateway's own override; it now applies everywhere.
///
/// Only replaces the SDK default — a user who set `AWS_RETRY_MODE`,
/// `AWS_MAX_ATTEMPTS` or the profile's `retry_mode` / `max_attempts`
/// keeps theirs. (An explicit `standard` with 3 attempts is
/// indistinguishable from the default and gets ours.)
fn with_throttle_retries(config: SdkConfig) -> SdkConfig {
    use aws_config::retry::{RetryConfig, RetryMode};
    let is_default = config
        .retry_config()
        .is_none_or(|r| r.mode() == RetryMode::Standard && r.max_attempts() == 3);
    if !is_default {
        return config;
    }
    config
        .into_builder()
        .retry_config(RetryConfig::adaptive().with_max_attempts(THROTTLE_MAX_ATTEMPTS))
        .build()
}

fn sdk_defaults() -> aws_config::ConfigLoader {
    let loader = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .app_name(aws_config::AppName::new("neboto").expect("valid app name"));
    // `--debug` (#433): the request log wraps the HTTP client every client
    // and credential provider built from this config inherits. Demo mode
    // replaces it with the replay client afterwards (it has its own trace).
    if super::debug_log::enabled() {
        loader.http_client(super::debug_log::http_client())
    } else {
        loader
    }
}

/// Free-standing so a spawned fetch can call it with a cloned `SdkConfig`.
pub fn cloudwatch_client_for(config: &SdkConfig, region: &str) -> aws_sdk_cloudwatch::Client {
    let cfg = aws_sdk_cloudwatch::config::Builder::from(config)
        .region(aws_sdk_cloudwatch::config::Region::new(region.to_string()))
        .build();
    aws_sdk_cloudwatch::Client::from_conf(cfg)
}

/// Replace `config`'s credentials provider with the profile-file provider for
/// `name` (static keys, `source_profile` + `role_arn` chains, SSO,
/// `credential_process` — everything the shared config supports), bypassing
/// the default chain's environment-first lookup. The region is carried over
/// so an in-profile role chain has an STS endpoint to talk to.
fn with_profile_credentials(config: SdkConfig, name: &str) -> SdkConfig {
    let provider_config = aws_config::provider_config::ProviderConfig::without_region()
        .with_region(config.region().cloned());
    let provider = aws_config::profile::ProfileFileCredentialsProvider::builder()
        .profile_name(name)
        .configure(&provider_config)
        .build();
    config
        .into_builder()
        .credentials_provider(
            aws_credential_types::provider::SharedCredentialsProvider::new(provider),
        )
        .build()
}

/// A credentials provider whose `credential_process` may need the terminal.
/// Every time it really runs the process it hands the terminal over
/// (`tui::with_terminal`), and it keeps the result so the run before the TUI
/// starts serves the first request, and a burst of parallel fetches runs the
/// process once.
#[derive(Debug)]
struct TerminalCredentialProcess {
    inner: aws_credential_types::provider::SharedCredentialsProvider,
    profile: String,
    cached: tokio::sync::Mutex<Option<aws_credential_types::Credentials>>,
}

impl TerminalCredentialProcess {
    /// A cached result this close to expiry is refreshed instead of served.
    const REFRESH_BEFORE: std::time::Duration = std::time::Duration::from_secs(60);

    fn new(
        inner: aws_credential_types::provider::SharedCredentialsProvider,
        profile: String,
    ) -> Self {
        Self {
            inner,
            profile,
            cached: tokio::sync::Mutex::new(None),
        }
    }
}

impl aws_credential_types::provider::ProvideCredentials for TerminalCredentialProcess {
    fn provide_credentials<'a>(
        &'a self,
    ) -> aws_credential_types::provider::future::ProvideCredentials<'a>
    where
        Self: 'a,
    {
        aws_credential_types::provider::future::ProvideCredentials::new(async move {
            let mut cached = self.cached.lock().await;
            if let Some(creds) = cached.as_ref() {
                let fresh = creds.expiry().is_none_or(|exp| {
                    exp > std::time::SystemTime::now() + Self::REFRESH_BEFORE
                });
                if fresh {
                    return Ok(creds.clone());
                }
            }
            let note = format!(
                "Getting credentials for profile {} (credential_process)…",
                self.profile
            );
            let result = crate::tui::with_terminal(&note, self.inner.provide_credentials()).await;
            if let Ok(creds) = &result {
                *cached = Some(creds.clone());
            }
            result
        })
    }
}

/// `AWS_PROFILE`, when the default chain will resolve through it: set,
/// non-empty, and no `AWS_ACCESS_KEY_ID` ahead of it in the chain.
fn env_chain_profile() -> Option<String> {
    if std::env::var("AWS_ACCESS_KEY_ID").is_ok_and(|v| !v.is_empty()) {
        return None;
    }
    std::env::var("AWS_PROFILE").ok().filter(|p| !p.is_empty())
}

/// The profile whose credentials come from a `credential_process` — `profile`
/// or, with none chosen, `AWS_PROFILE` / `default` — or None. Follows
/// `source_profile` chains, since a role profile sourcing a
/// `credential_process` one runs the process too. With no profile chosen and
/// static keys in the environment the default chain never reaches a profile,
/// so that is None too.
fn credential_process_profile(profile: Option<&str>) -> Option<String> {
    let name = match profile {
        Some(p) => p.to_string(),
        None => {
            let env_keys = std::env::var("AWS_ACCESS_KEY_ID").is_ok_and(|v| !v.is_empty());
            if env_keys {
                return None;
            }
            std::env::var("AWS_PROFILE")
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "default".to_string())
        }
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let config = std::env::var("AWS_CONFIG_FILE")
        .unwrap_or_else(|_| format!("{}/.aws/config", home));
    let creds = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
        .unwrap_or_else(|_| format!("{}/.aws/credentials", home));
    let config = std::fs::read_to_string(config).unwrap_or_default();
    let creds = std::fs::read_to_string(creds).unwrap_or_default();
    chain_uses_credential_process(&config, &creds, &name).then_some(name)
}

/// Whether `name`'s credentials, following `source_profile` hops, come from a
/// `credential_process`. Pure over the two files' text, for tests.
fn chain_uses_credential_process(config: &str, creds: &str, name: &str) -> bool {
    use std::collections::HashMap;

    // profile -> key -> value; the credentials file's keys win, as in the SDK.
    let mut profiles: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut parse = |text: &str, is_config: bool| {
        let mut current: Option<String> = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let section = section.trim();
                current = if !is_config || section == "default" {
                    Some(section.to_string())
                } else {
                    section
                        .strip_prefix("profile ")
                        .map(|p| p.trim().to_string())
                };
                continue;
            }
            if let (Some(profile), Some((key, value))) = (&current, line.split_once('=')) {
                profiles
                    .entry(profile.clone())
                    .or_default()
                    .insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
    };
    parse(config, true);
    parse(creds, false);

    // The SDK's own order: a role profile hops to its `source_profile`
    // (staying put on a self-reference); the base profile then uses web
    // identity, SSO or a login session ahead of `credential_process`.
    let mut name = name.to_string();
    for _ in 0..10 {
        let Some(keys) = profiles.get(&name) else {
            return false;
        };
        if keys.contains_key("role_arn") {
            match keys.get("source_profile") {
                _ if keys.contains_key("credential_source") => return false,
                Some(next) if *next != name => {
                    name = next.clone();
                    continue;
                }
                Some(_) => {}
                None => return false,
            }
        }
        let earlier = [
            "web_identity_token_file",
            "sso_session",
            "sso_start_url",
            "sso_account_id",
            "login_session",
        ];
        if earlier.iter().any(|k| keys.contains_key(*k)) {
            return false;
        }
        return keys.get("credential_process").is_some_and(|v| !v.is_empty());
    }
    false
}

#[cfg(test)]
mod credential_process_tests {
    use super::chain_uses_credential_process as uses;

    const CONFIG: &str = "\
[default]
region = eu-west-1

[profile granted]
credential_process = granted credential-process --profile granted

[profile admin]
role_arn = arn:aws:iam::111111111111:role/Admin
source_profile = granted

[profile sso]
sso_session = corp
sso_account_id = 222222222222

[sso-session corp]
credential_process = not-a-profile

[profile loop]
role_arn = arn:aws:iam::111111111111:role/Loop
source_profile = loop

[profile ec2]
role_arn = arn:aws:iam::111111111111:role/Admin
credential_source = Ec2InstanceMetadata
credential_process = ignored-with-a-credential-source
";

    #[test]
    fn a_direct_credential_process_is_found() {
        assert!(uses(CONFIG, "", "granted"));
    }

    #[test]
    fn a_source_profile_chain_reaches_it() {
        assert!(uses(CONFIG, "", "admin"));
    }

    #[test]
    fn other_providers_are_not_flagged() {
        assert!(!uses(CONFIG, "", "default"));
        assert!(!uses(CONFIG, "", "sso"));
        assert!(!uses(CONFIG, "", "corp"));
        assert!(!uses(CONFIG, "", "missing"));
        assert!(!uses(CONFIG, "", "loop"));
        assert!(!uses(CONFIG, "", "ec2"));
    }

    #[test]
    fn the_credentials_file_counts_and_source_profile_needs_a_role() {
        // Without role_arn the SDK never reads source_profile.
        let creds = "[default]\ncredential_process = /usr/bin/fetch-creds\n\n[keys]\naws_access_key_id = AKIDEXAMPLE\nsource_profile = granted\n";
        assert!(uses(CONFIG, creds, "default"));
        assert!(!uses(CONFIG, creds, "keys"));
    }
}

/// Enumerate the named profiles configured locally, reading `~/.aws/config`
/// (`[default]` / `[profile NAME]`) and `~/.aws/credentials` (`[NAME]`), honoring
/// the `AWS_CONFIG_FILE` / `AWS_SHARED_CREDENTIALS_FILE` overrides. `default` is
/// listed first when present; the rest are sorted alphabetically.
pub fn list_profiles() -> Vec<String> {
    use std::collections::BTreeSet;

    let home = std::env::var("HOME").unwrap_or_default();
    let config_path = std::env::var("AWS_CONFIG_FILE")
        .unwrap_or_else(|_| format!("{}/.aws/config", home));
    let creds_path = std::env::var("AWS_SHARED_CREDENTIALS_FILE")
        .unwrap_or_else(|_| format!("{}/.aws/credentials", home));

    let mut set: BTreeSet<String> = BTreeSet::new();

    // config file: [default] and [profile NAME]
    if let Ok(content) = std::fs::read_to_string(&config_path) {
        for line in content.lines() {
            if let Some(name) = line
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
            {
                let name = name.trim();
                if name == "default" {
                    set.insert("default".to_string());
                } else if let Some(p) = name.strip_prefix("profile ") {
                    let p = p.trim();
                    if !p.is_empty() {
                        set.insert(p.to_string());
                    }
                }
            }
        }
    }

    // credentials file: [NAME]
    if let Ok(content) = std::fs::read_to_string(&creds_path) {
        for line in content.lines() {
            if let Some(name) = line
                .trim()
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
            {
                let name = name.trim();
                if !name.is_empty() {
                    set.insert(name.to_string());
                }
            }
        }
    }

    let mut profiles: Vec<String> = set.into_iter().collect();
    if let Some(pos) = profiles.iter().position(|p| p == "default") {
        let d = profiles.remove(pos);
        profiles.insert(0, d);
    }
    profiles
}

/// Resolve the custom endpoint: an explicit value (from the config file) unless
/// `AWS_ENDPOINT_URL` is set in the environment, which always wins. Empty values
/// are treated as unset.
fn resolve_endpoint(explicit: Option<String>) -> Option<String> {
    std::env::var("AWS_ENDPOINT_URL")
        .ok()
        .or(explicit)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The profile-switch region rule (#431): keep `current` unless the
/// profile's own region is a known one in another partition. Also returns
/// the profile's region when neboto doesn't know it, to report.
fn region_after_profile_switch(current: Region, profile_region: Option<&str>) -> (Region, Option<String>) {
    match profile_region {
        None => (current, None),
        Some(name) => match Region::from_str(name) {
            Some(r) if r.partition() != current.partition() => (r, None),
            Some(_) => (current, None),
            None => (current, Some(name.to_string())),
        },
    }
}

/// Whether a custom endpoint signs with the user's configured credentials
/// (the SDK's normal lookup) instead of `mock_credentials` (#426). Any one
/// deliberate signal is enough: static keys in the environment, a profile
/// picked with `-p` / `P`, or `AWS_SHARED_CREDENTIALS_FILE` (how the AWS
/// Emulator hands out its per-run keys). A plain `AWS_PROFILE` is
/// deliberately not one — it is usually the shell's everyday (often SSO)
/// profile, and following it would send real credentials (the access key id
/// and session token travel in the request) to whatever endpoint is set.
fn endpoint_uses_configured_credentials(
    explicit_profile: bool,
    env: impl Fn(&str) -> Option<String>,
) -> bool {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    explicit_profile || set("AWS_ACCESS_KEY_ID") || set("AWS_SHARED_CREDENTIALS_FILE")
}

/// Throwaway credentials for a local emulator (floci/LocalStack accept any
/// non-empty values). Never used against real AWS — only injected when a custom
/// endpoint is configured and the user configured no credentials for it.
fn mock_credentials() -> aws_sdk_ec2::config::Credentials {
    aws_sdk_ec2::config::Credentials::new("test", "test", None, None, "floci")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::service::ServiceType;
    use aws_credential_types::provider::ProvideCredentials;
    use std::io::Write;

    /// The SDK's default retry posture becomes adaptive with more attempts;
    /// one the user configured is left alone.
    #[test]
    fn throttle_retries_replace_only_the_sdk_default() {
        use aws_config::retry::{RetryConfig, RetryMode};
        let with = |r: RetryConfig| {
            with_throttle_retries(SdkConfig::builder().retry_config(r).build())
                .retry_config()
                .cloned()
                .unwrap()
        };
        let defaulted = with(RetryConfig::standard());
        assert_eq!(defaulted.mode(), RetryMode::Adaptive);
        assert_eq!(defaulted.max_attempts(), THROTTLE_MAX_ATTEMPTS);
        let unset = with_throttle_retries(SdkConfig::builder().build());
        assert_eq!(unset.retry_config().unwrap().mode(), RetryMode::Adaptive);

        let users = with(RetryConfig::standard().with_max_attempts(10));
        assert_eq!((users.mode(), users.max_attempts()), (RetryMode::Standard, 10));
        let disabled = with(RetryConfig::disabled());
        assert_eq!(disabled.max_attempts(), 1);
    }

    /// Every built config gets the throttle posture, test clients included.
    #[tokio::test]
    async fn built_clients_retry_adaptively() {
        let clients = AwsClients::new_for_test().await;
        let retry = clients.sdk_config().retry_config().unwrap();
        assert_eq!(retry.mode(), aws_config::retry::RetryMode::Adaptive);
    }

    /// Every config carries the app name (CloudTrail's `userAgent` shows
    /// `app/neboto`), including one re-pointed at another account.
    #[tokio::test]
    async fn every_config_names_the_app() {
        let clients = AwsClients::new_for_test().await;
        assert_eq!(clients.sdk_config().app_name().map(|a| a.as_ref()), Some("neboto"));
        let other = AwsClients::assume_config_for_account(clients.sdk_config(), "111122223333", "Audit").await;
        assert_eq!(other.app_name().map(|a| a.as_ref()), Some("neboto"));
        let demo = AwsClients::new_demo_for_test().await;
        assert_eq!(demo.sdk_config().app_name().map(|a| a.as_ref()), Some("neboto"));
    }

    /// An explicit profile must beat `AWS_ACCESS_KEY_ID` in the environment.
    /// The SDK's default chain tries the environment first, which made a `P`
    /// profile switch a no-op whenever keys were exported in the shell: the
    /// bar showed the new profile name over the old account id. Mutates the
    /// process environment — the other tests build via `new_for_test`, which
    /// pins region + mock credentials and so never reads these variables.
    #[tokio::test]
    async fn explicit_profile_wins_over_environment_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let creds_path = dir.path().join("credentials");
        let config_path = dir.path().join("config");
        let mut creds = std::fs::File::create(&creds_path).expect("credentials file");
        writeln!(
            creds,
            "[keyprofile]\naws_access_key_id = AKIAFROMPROFILE\naws_secret_access_key = profilesecret"
        )
        .expect("write credentials");
        std::fs::File::create(&config_path).expect("config file");

        std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", &creds_path);
        std::env::set_var("AWS_CONFIG_FILE", &config_path);
        std::env::set_var("AWS_ACCESS_KEY_ID", "AKIAFROMENV");
        std::env::set_var("AWS_SECRET_ACCESS_KEY", "envsecret");

        let built = AwsClients::build(
            Some("keyprofile".to_string()),
            Some(Region::UsEast1),
            None,
            None,
        )
        .await;
        let creds = match &built {
            Ok(clients) => {
                clients
                    .config
                    .credentials_provider()
                    .expect("credentials provider")
                    .provide_credentials()
                    .await
            }
            Err(_) => unreachable!("offline build never fails"),
        };

        std::env::remove_var("AWS_SHARED_CREDENTIALS_FILE");
        std::env::remove_var("AWS_CONFIG_FILE");
        std::env::remove_var("AWS_ACCESS_KEY_ID");
        std::env::remove_var("AWS_SECRET_ACCESS_KEY");

        let creds = creds.expect("profile credentials resolve");
        assert_eq!(creds.access_key_id(), "AKIAFROMPROFILE");
    }

    /// #432: the ARNs an assume-role builds carry the session's partition —
    /// China's role and its copy of the managed policy are `arn:aws-cn:`.
    #[test]
    fn assume_role_arns_follow_the_partition() {
        assert_eq!(org_role_arn(Partition::Aws, "111122223333", "Audit"), "arn:aws:iam::111122223333:role/Audit");
        assert_eq!(
            org_role_arn(Partition::AwsCn, "444399054043", "OrganizationAccountAccessRole"),
            "arn:aws-cn:iam::444399054043:role/OrganizationAccountAccessRole"
        );
        assert_eq!(readonly_policy_arn(Partition::Aws), "arn:aws:iam::aws:policy/ReadOnlyAccess");
        assert_eq!(readonly_policy_arn(Partition::AwsCn), "arn:aws-cn:iam::aws:policy/ReadOnlyAccess");
        let cn = SdkConfig::builder().region(Region::CnNorthwest1.to_sdk_region()).build();
        assert_eq!(config_partition(&cn), Partition::AwsCn);
        assert_eq!(config_partition(&SdkConfig::builder().build()), Partition::Aws);
    }

    /// #432: the services China doesn't offer at all (AWS China's regional
    /// services page + botocore's `aws-cn` endpoints). CodeArtifact is a
    /// phase of `@code`, not a whole service, so it isn't in this list.
    #[test]
    fn china_offers_every_service_but_these() {
        let missing: Vec<_> = ServiceType::all()
            .into_iter()
            .filter(|s| !s.offered_in(Partition::AwsCn))
            .collect();
        let mut expected = vec![
            ServiceType::GlobalAccelerator,
            ServiceType::Invoices,
            ServiceType::Bedrock,
            ServiceType::AgentCore,
            ServiceType::Context,
            ServiceType::ControlTower,
        ];
        let mut missing = missing;
        let key = |s: &ServiceType| s.name().to_string();
        missing.sort_by_key(key);
        expected.sort_by_key(key);
        assert_eq!(missing, expected);
        assert!(ServiceType::all().iter().all(|s| s.offered_in(Partition::Aws)));
    }

    /// #431: a profile switch keeps the current region, except across a
    /// partition — China credentials only work on China endpoints.
    #[test]
    fn an_empty_chain_region_means_unset() {
        let cfg = |r: &str| {
            aws_config::SdkConfig::builder()
                .region(aws_config::Region::new(r.to_string()))
                .build()
        };
        // `AWS_REGION=` / `region =`: no region, not an unsupported "" one.
        assert_eq!(chain_region(&cfg("")), None);
        assert_eq!(chain_region(&cfg("  ")), None);
        assert_eq!(chain_region(&cfg("ap-southeast-2")).as_deref(), Some("ap-southeast-2"));
        assert_eq!(chain_region(&aws_config::SdkConfig::builder().build()), None);
    }

    #[test]
    fn a_profile_switch_crosses_partitions_only_when_it_must() {
        use Region::*;
        // No region on the profile, or one in the same partition: stay put.
        assert_eq!(region_after_profile_switch(ApSoutheast2, None), (ApSoutheast2, None));
        assert_eq!(region_after_profile_switch(ApSoutheast2, Some("us-east-1")), (ApSoutheast2, None));
        assert_eq!(region_after_profile_switch(CnNorth1, Some("cn-northwest-1")), (CnNorth1, None));
        // Another partition: land in the profile's region, both directions.
        assert_eq!(region_after_profile_switch(ApSoutheast2, Some("cn-north-1")), (CnNorth1, None));
        assert_eq!(region_after_profile_switch(CnNorthwest1, Some("eu-west-1")), (EuWest1, None));
        // A region neboto doesn't know: stay, and report it.
        assert_eq!(
            region_after_profile_switch(UsEast1, Some("us-gov-west-1")),
            (UsEast1, Some("us-gov-west-1".to_string()))
        );
    }

    /// #426: a custom endpoint signs with configured credentials only on a
    /// deliberate signal; otherwise floci/LocalStack keep their zero-setup
    /// `test`/`test`, and an everyday `AWS_PROFILE` never reaches the endpoint.
    #[test]
    fn endpoint_credentials_follow_a_deliberate_signal() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        // Nothing configured → mock creds.
        assert!(!endpoint_uses_configured_credentials(false, env(&[])));
        // An everyday SSO profile alone is not a signal.
        assert!(!endpoint_uses_configured_credentials(false, env(&[("AWS_PROFILE", "prod-sso")])));
        // Blank values don't count.
        assert!(!endpoint_uses_configured_credentials(
            false,
            env(&[("AWS_ACCESS_KEY_ID", " "), ("AWS_SHARED_CREDENTIALS_FILE", "")])
        ));
        // Each signal on its own is enough.
        assert!(endpoint_uses_configured_credentials(true, env(&[])));
        assert!(endpoint_uses_configured_credentials(false, env(&[("AWS_ACCESS_KEY_ID", "AKIAEMU")])));
        assert!(endpoint_uses_configured_credentials(
            false,
            env(&[("AWS_SHARED_CREDENTIALS_FILE", "/home/u/.aws/emulator/9297/emulator_credentials")])
        ));
    }
}
