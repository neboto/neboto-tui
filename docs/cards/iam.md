# IAM users, groups and account

IAM is the account's own identity system. Besides roles and policies it holds long-lived users and groups, trust links to outside identity providers, and a few account-wide settings such as the password policy. Roles and Policies have their own card; this one covers the other tabs.

## Key ideas

- **User**: a long-lived identity with an optional console password, MFA devices and access keys. Roles or IAM Identity Center are usually safer than users.
- **Group**: a set of users that share policies. A group is not a principal, so it cannot be named in a trust policy.
- **Instance profile**: the wrapper that hands a role to an EC2 instance.
- **Identity provider**: a SAML or OIDC provider that lets outside identities assume roles. EKS clusters appear here as OIDC providers.
- **Access Analyzer**: finds resources shared outside your account or organization.

## In neboto

- Roles and Policies are on their own card. Users, Groups, Analyzer, Providers, Account and Profiles are covered here.
- A user's pane shows console login, MFA devices, access keys, attached and inline policies, groups, tags and last accessed. A group's pane shows members and permissions. Tags and some user fields are fetched when you open the pane, because the list calls leave them out.
- Account is one row. Its colour is a root-credential report: red when root access keys exist, yellow when root MFA is off. No password policy of its own reads "default applies", which is normal.
- The Credential Report section only reads an existing report. neboto never generates one: generating is a write call, and neboto makes only read calls. When there is none, it says how to make one with the CLI.
- Profiles marks an instance profile with no role as "no role": an instance using it gets no credentials.
- Providers lists SAML and OIDC providers together. For a SAML provider only the size of the metadata document is kept.
- Analyzer shows external-access findings from IAM Access Analyzer. A missing analyzer or a permission gap leaves the tab empty and never breaks the rest of IAM.
- Analyzer also shows unused-access findings (an idle role, access key, password or permission) from an unused-access analyzer. Open one for when it was last used, the unused actions, a recommended policy if one was generated in the console, and the analyzer's archive rules.

## Learn more

- IAM users: https://docs.aws.amazon.com/IAM/latest/UserGuide/id_users.html
- IAM user groups: https://docs.aws.amazon.com/IAM/latest/UserGuide/id_groups.html
- IAM security best practices: https://docs.aws.amazon.com/IAM/latest/UserGuide/best-practices.html
- Identity providers and federation: https://docs.aws.amazon.com/IAM/latest/UserGuide/id_roles_providers.html
- Credential reports: https://docs.aws.amazon.com/IAM/latest/UserGuide/id_credentials_getting-report.html
- Access Analyzer: https://docs.aws.amazon.com/IAM/latest/UserGuide/what-is-access-analyzer.html
