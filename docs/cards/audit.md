# Audit

Audit is neboto's own check of common security problems: open security groups, unencrypted storage, root users without MFA, and so on. It is not an AWS service and it is not a full compliance tool. Each finding says why it matters.

## Key ideas

- **Check**: one rule over data neboto has already loaded, such as security groups from EC2 or users from IAM.
- **Severity**: high, medium or low. It is the row state, so the usual filter and sort keys work.
- **Not checked**: a check whose data is not loaded or not readable. It gets a dim row, so no findings never means it did not look.
- **Account fact**: a setting no list carries, such as the S3 account-level public access block or whether GuardDuty is on, read with its own call. A few per-resource reads, such as KMS key rotation, are capped at 100 of each kind.

## In neboto

- The rows come from the warm caches of the services the checks read (EC2, RDS, S3, EKS, IAM, KMS, API Portal, Kinesis and others). Visiting them fills the cache; **r** in Audit loads what is missing and then reads the account facts.
- The checks themselves never call AWS. They are plain functions over already fetched data, which keeps the read-only guarantee and makes each one testable.
- A missing permission or an unloaded service becomes a "not checked" note, never a clean result. An unknown setting is never reported as a finding.
- **⏎** jumps to the resource and the section that shows the problem; **l** reads the finding.
- A role that trusts an OIDC provider (GitHub Actions, GitLab and the like) without limiting which identity can assume it is a high finding: checking only the audience is not enough, and IfExists conditions don't count. The role's Trust Policy section summarises the provider, audience and subject conditions.
- The headless command neboto audit runs the same checks and can fail a script at a chosen severity.

## Learn more

- Foundational best practices: https://docs.aws.amazon.com/securityhub/latest/userguide/fsbp-standard.html
- IAM security best practices: https://docs.aws.amazon.com/IAM/latest/UserGuide/best-practices.html
- Security groups: https://docs.aws.amazon.com/vpc/latest/userguide/vpc-security-groups.html
- Blocking public access to S3: https://docs.aws.amazon.com/AmazonS3/latest/userguide/access-control-block-public-access.html
- Encryption of EBS volumes: https://docs.aws.amazon.com/ebs/latest/userguide/ebs-encryption.html
