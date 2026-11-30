# AWS Control Tower

Control Tower sets up and governs a multi-account environment (a landing zone) on top of AWS Organizations. It applies controls, which are guardrails that either prevent or detect actions, and baselines that enroll accounts and organizational units.

## Key ideas

- **Landing zone**: the governed setup, with its version and manifest. There is at most one per organization.
- **Control**: a guardrail. Preventive controls block actions with service control policies. Detective controls report non-compliance through AWS Config.
- **Baseline**: what gets applied to an account or OU when it is enrolled.
- **Drift**: an account or OU was changed so it no longer matches what Control Tower set up.

## In neboto

- Control Tower answers only in the landing zone's home region and from the management account. Anywhere else the tab shows a hint, not data, so neboto does not treat it as a global service.
- **Landing Zone**: version (a warning when behind), drift, the manifest, operations and tags. **Controls**: enabled controls across the organization, with severity and a description from the control catalog. **Baselines**: enabled baselines. **Operations**: recent control and landing zone operations, successful ones hidden by **a**. **Catalog**: the whole control library, with **a** narrowing it to what is enabled.
- **Compliance**: Config results across all enrolled accounts, one row per rule, account and region, non-compliant first, up to 1000 rows. They come from the Control Tower Config aggregator, which usually lives in the audit account, so set controltower_audit_account in the config file (quoted).
- **Accounts**: each organization account with its OU, enrollment, drift and compliance counts, worst first. Only the DRIFTED state counts as drift.
- Targets such as an OU or account can be followed with Enter into Organizations.

## Learn more

- What is Control Tower: https://docs.aws.amazon.com/controltower/latest/userguide/what-is-control-tower.html
- About controls: https://docs.aws.amazon.com/controltower/latest/controlreference/controls.html
- Landing zone: https://docs.aws.amazon.com/controltower/latest/userguide/how-control-tower-works.html
- Drift: https://docs.aws.amazon.com/controltower/latest/userguide/drift.html
