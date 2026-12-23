//! Mock resources for the layer-2 harness — see mod.rs.
use super::Mock;
use crate::aws::service::ServiceType;
use crate::aws::services as svc;
use std::collections::HashMap;

pub(super) fn mocks() -> Vec<Mock> {
    vec![
        (
            ServiceType::IAM,
            "IamRole",
            Box::new(svc::iam::IamRole::from_sdk(
                &aws_sdk_iam::types::Role::builder()
                    .path("/")
                    .role_name("mock-role")
                    .role_id("AROAMOCKROLEID123")
                    .arn("arn:aws:iam::123456789012:role/mock-role")
                    .create_date(aws_smithy_types::DateTime::from_secs(0))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::IAM,
            "IamPolicy",
            Box::new(svc::iam::IamPolicy::from_sdk(
                &aws_sdk_iam::types::Policy::builder()
                    .arn("arn:aws:iam::123456789012:policy/mock-policy")
                    .policy_name("mock-policy")
                    .build(),
            )),
        ),
        (
            ServiceType::IAM,
            "IamUser",
            Box::new(svc::iam::IamUser::from_sdk(
                &aws_sdk_iam::types::User::builder()
                    .path("/")
                    .user_name("mock-user")
                    .user_id("AIDAMOCKUSERID123")
                    .arn("arn:aws:iam::123456789012:user/mock-user")
                    .create_date(aws_smithy_types::DateTime::from_secs(0))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::IAM,
            "IamGroup",
            Box::new(svc::iam::IamGroup::from_sdk(
                &aws_sdk_iam::types::Group::builder()
                    .path("/")
                    .group_name("mock-group")
                    .group_id("AGPAMOCKGROUPID123")
                    .arn("arn:aws:iam::123456789012:group/mock-group")
                    .create_date(aws_smithy_types::DateTime::from_secs(0))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::IAM,
            "AccessAnalyzerFinding",
            Box::new(svc::iam::AccessAnalyzerFinding::from_sdk(
                &aws_sdk_accessanalyzer::types::FindingSummary::builder()
                    .id("mock-finding-id")
                    .resource_type(aws_sdk_accessanalyzer::types::ResourceType::AwsS3Bucket)
                    .set_condition(Some(HashMap::new()))
                    .created_at(aws_smithy_types::DateTime::from_secs(0))
                    .analyzed_at(aws_smithy_types::DateTime::from_secs(0))
                    .updated_at(aws_smithy_types::DateTime::from_secs(0))
                    .status(aws_sdk_accessanalyzer::types::FindingStatus::Active)
                    .resource_owner_account("123456789012")
                    .build()
                    .unwrap(),
                "arn:aws:access-analyzer:us-east-1:123456789012:analyzer/mock-analyzer",
            )),
        ),
        (
            ServiceType::IAM,
            "AccessAnalyzerUnusedFinding",
            Box::new(svc::iam::AccessAnalyzerUnusedFinding::from_sdk(
                &aws_sdk_accessanalyzer::types::FindingSummaryV2::builder()
                    .id("mock-unused-finding-id")
                    .resource("arn:aws:iam::123456789012:role/mock-role")
                    .resource_type(aws_sdk_accessanalyzer::types::ResourceType::AwsIamRole)
                    .resource_owner_account("123456789012")
                    .finding_type(aws_sdk_accessanalyzer::types::FindingType::UnusedIamRole)
                    .created_at(aws_smithy_types::DateTime::from_secs(0))
                    .analyzed_at(aws_smithy_types::DateTime::from_secs(0))
                    .updated_at(aws_smithy_types::DateTime::from_secs(0))
                    .status(aws_sdk_accessanalyzer::types::FindingStatus::Active)
                    .build()
                    .unwrap(),
                "arn:aws:access-analyzer:us-east-1:123456789012:analyzer/mock-unused",
            )),
        ),
        (
            ServiceType::IAM,
            "IamIdentityProvider",
            Box::new(svc::iam::IamIdentityProvider::from_saml(
                &aws_sdk_iam::types::SamlProviderListEntry::builder()
                    .arn("arn:aws:iam::123456789012:saml-provider/mock-idp")
                    .build(),
            )),
        ),
        (
            ServiceType::IAM,
            "IamAccountSettings",
            Box::new(svc::iam::IamAccountSettings {
                display_name: "mock-alias".to_string(),
                aliases: vec!["mock-alias".to_string()],
                summary: vec![
                    ("AccountMFAEnabled".to_string(), 1),
                    ("Users".to_string(), 1),
                    ("UsersQuota".to_string(), 5000),
                ],
                summary_error: None,
                password_policy: None,
                pw_policy_error: None,
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::IAM,
            "IamInstanceProfile",
            Box::new(svc::iam::IamInstanceProfile::from_sdk(
                &aws_sdk_iam::types::InstanceProfile::builder()
                    .path("/")
                    .instance_profile_name("mock-profile")
                    .instance_profile_id("AIPAMOCK")
                    .arn("arn:aws:iam::123456789012:instance-profile/mock-profile")
                    .create_date(aws_smithy_types::DateTime::from_secs(0))
                    .set_roles(Some(vec![]))
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Organizations,
            "OrgAccount",
            Box::new(svc::organizations::OrgAccount::from_sdk(
                &aws_sdk_organizations::types::Account::builder()
                    .id("123456789012")
                    .arn("arn:aws:organizations::123456789012:account/o-mock/123456789012")
                    .name("mock-account")
                    .email("mock@example.com")
                    .build(),
            )),
        ),
        (
            ServiceType::Organizations,
            "OrgInfo",
            Box::new(svc::organizations::OrgInfo {
                org_id: "o-mock01234".to_string(),
                arn: "arn:aws:organizations::123456789012:organization/o-mock01234".to_string(),
                feature_set: "ALL".to_string(),
                master_account_id: "123456789012".to_string(),
                master_account_email: "mock@example.com".to_string(),
                enabled_policy_types: vec!["SERVICE_CONTROL_POLICY".to_string()],
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Organizations,
            "OrgUnit",
            Box::new(svc::organizations::OrgUnit::new(
                "ou-mock-0123abcd".to_string(),
                "arn:aws:organizations::123456789012:ou/o-mock/ou-mock-0123abcd".to_string(),
                "mock-ou".to_string(),
                "Root".to_string(),
                "r-mock".to_string(),
            )),
        ),
        (
            ServiceType::Organizations,
            "OrgScp",
            Box::new(svc::organizations::OrgScp::from_sdk(
                &aws_sdk_organizations::types::PolicySummary::builder()
                    .id("p-mockscp")
                    .arn("arn:aws:organizations::123456789012:policy/o-mock/service_control_policy/p-mockscp")
                    .name("mock-scp")
                    .build(),
            )),
        ),
        (
            ServiceType::IdentityCenter,
            "IcInstance",
            Box::new(svc::identity_center::IcInstance::from_sdk(
                &aws_sdk_ssoadmin::types::InstanceMetadata::builder()
                    .instance_arn("arn:aws:sso:::instance/ssoins-mock0123456789")
                    .identity_store_id("d-mockstore")
                    .name("mock-instance")
                    .build(),
            )),
        ),
        (
            ServiceType::IdentityCenter,
            "PermissionSet",
            Box::new(svc::identity_center::PermissionSet::from_sdk(
                &aws_sdk_ssoadmin::types::PermissionSet::builder()
                    .permission_set_arn(
                        "arn:aws:sso:::permissionSet/ssoins-mock0123456789/ps-mock0123456789",
                    )
                    .name("mock-permission-set")
                    .build(),
                "arn:aws:sso:::instance/ssoins-mock0123456789",
                "d-mockstore",
            )),
        ),
        (
            ServiceType::IdentityCenter,
            "IcUser",
            Box::new(svc::identity_center::IcUser::from_sdk(
                &aws_sdk_identitystore::types::User::builder()
                    .identity_store_id("d-mockstore")
                    .user_id("mock-user-id")
                    .user_arn("arn:aws:identitystore::123456789012:identitystore/d-mockstore/user/mock-user-id")
                    .revision("1")
                    .user_name("mock-user")
                    .display_name("Mock User")
                    .build()
                    .unwrap(),
                "arn:aws:sso:::instance/ssoins-mock0123456789",
            )),
        ),
        (
            ServiceType::IdentityCenter,
            "IcGroup",
            Box::new(svc::identity_center::IcGroup::from_sdk(
                &aws_sdk_identitystore::types::Group::builder()
                    .group_id("mock-group-id")
                    .identity_store_id("d-mockstore")
                    .group_arn("arn:aws:identitystore::123456789012:identitystore/d-mockstore/group/mock-group-id")
                    .revision("1")
                    .display_name("mock-group")
                    .build()
                    .unwrap(),
                "arn:aws:sso:::instance/ssoins-mock0123456789",
            )),
        ),
        (
            ServiceType::IdentityCenter,
            "IcApplication",
            Box::new(svc::identity_center::IcApplication::from_sdk(
                &aws_sdk_ssoadmin::types::Application::builder()
                    .application_arn(
                        "arn:aws:sso::123456789012:application/ssoins-mock0123456789/apl-mock",
                    )
                    .name("mock-app")
                    .build(),
                "d-mockstore",
            )),
        ),
        (
            ServiceType::Cognito,
            "CognitoUserPool",
            Box::new(svc::cognito::CognitoUserPool {
                id: "us-east-1_mockpool".to_string(),
                name: "mock-pool".to_string(),
                arn: "arn:aws:cognito-idp:us-east-1:123456789012:userpool/us-east-1_mockpool"
                    .to_string(),
                mfa_config: "OFF".to_string(),
                estimated_users: 0,
                username_attributes: Vec::new(),
                domain: None,
                created: None,
                policies_summary: "—".to_string(),
                lambda_triggers: Vec::new(),
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Cognito,
            "CognitoIdentityPool",
            Box::new(svc::cognito::CognitoIdentityPool {
                id: "us-east-1:00000000-0000-0000-0000-000000000000".to_string(),
                name: "mock-identity-pool".to_string(),
                allow_unauthenticated: false,
                providers: vec!["cognito: cognito-idp.us-east-1.amazonaws.com/us-east-1_mockpool".to_string()],
                tags: HashMap::new(),
            }),
        ),
        (
            ServiceType::Ram,
            "RamResourceShare",
            Box::new(svc::ram::RamResourceShare::from_sdk(
                &aws_sdk_ram::types::ResourceShare::builder()
                    .resource_share_arn(
                        "arn:aws:ram:us-east-1:123456789012:resource-share/mock-share",
                    )
                    .name("mock-share")
                    .build(),
                "SELF",
            )),
        ),
        (
            ServiceType::Workspaces,
            "Workspace",
            Box::new(svc::workspaces::Workspace::from_sdk(
                &aws_sdk_workspaces::types::Workspace::builder()
                    .workspace_id("ws-mock01234")
                    .build(),
                &HashMap::new(),
                &HashMap::new(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces Directory",
            Box::new(svc::workspaces::WorkspaceDirectory::from_sdk(
                &aws_sdk_workspaces::types::WorkspaceDirectory::builder().directory_id("d-mock012345").build(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces Pool",
            Box::new(svc::workspaces::WorkspacesPool::from_sdk(
                &aws_sdk_workspaces::types::WorkspacesPool::builder()
                    .pool_id("wspool-mock0123")
                    .pool_arn("arn:aws:workspaces:us-east-1:123456789012:workspacespool/wspool-mock0123")
                    .pool_name("mock-pool")
                    .state(aws_sdk_workspaces::types::WorkspacesPoolState::Running)
                    .created_at(aws_smithy_types::DateTime::from_secs(0))
                    .bundle_id("wsb-mock0123")
                    .directory_id("d-mock012345")
                    .running_mode(aws_sdk_workspaces::types::PoolsRunningMode::AutoStop)
                    .build()
                    .unwrap(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces Image",
            Box::new(svc::workspaces::WorkspaceImage::from_sdk(
                &aws_sdk_workspaces::types::WorkspaceImage::builder().image_id("wsi-mock0123").build(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces Bundle",
            Box::new(svc::workspaces::WorkspaceBundle::from_sdk(
                &aws_sdk_workspaces::types::WorkspaceBundle::builder().bundle_id("wsb-mock0123").build(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces IP Group",
            Box::new(svc::workspaces::WorkspacesIpGroup::from_sdk(
                &aws_sdk_workspaces::types::WorkspacesIpGroup::builder().group_id("wsipg-mock0123").build(),
            )),
        ),
        (
            ServiceType::Workspaces,
            "WorkSpaces Connection Alias",
            Box::new(svc::workspaces::ConnectionAlias::from_sdk(
                &aws_sdk_workspaces::types::ConnectionAlias::builder().alias_id("wsca-mock0123").build(),
            )),
        ),
    ]
}
