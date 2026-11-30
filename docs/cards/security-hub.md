# Security Hub

Security Hub CSPM checks your accounts against security standards and gathers findings from AWS services and partner products into one format. Each check is a control, and a failed control produces a finding.

## Key ideas

- **Standard**: a set of controls, such as AWS Foundational Security Best Practices or CIS.
- **Control**: one check on one kind of resource. It is passed, failed or not evaluated.
- **Finding**: a record in the AWS Security Finding Format with severity, resources and workflow status.
- **Automation rule**: changes findings as they arrive. A rule can suppress them.
- **Aggregation region**: one region that gathers findings from the others.

## In neboto

- Nine tabs: Overview, Findings, Controls, Standards, Insights, Automations, Integrations, Configuration and Accounts. **t** limits findings by severity.
- Suppressed and resolved findings load too, hidden with **a**, so an automation rule cannot silently hide a real finding. A load stops at 1000 findings and warns.
- A finding's pane has Details, Resources, Compliance (why the control failed), Vulns, Context, Remediation and History.
- Controls reads which controls fail from the findings. When that scan is cut short a control shows no data rather than a pass, and standard scores are marked as a floor.
- Automations shows rules in the order AWS applies them; a rule that suppresses findings is yellow. This works from the administrator account only.
- Configuration shows whether findings are aggregated across regions. Without that, the app shows one region.

## Learn more

- What is Security Hub CSPM: https://docs.aws.amazon.com/securityhub/latest/userguide/what-is-securityhub.html
- Security standards: https://docs.aws.amazon.com/securityhub/latest/userguide/standards-view-manage.html
- Foundational best practices: https://docs.aws.amazon.com/securityhub/latest/userguide/fsbp-standard.html
- Automation rules: https://docs.aws.amazon.com/securityhub/latest/userguide/automation-rules.html
- Finding aggregation: https://docs.aws.amazon.com/securityhub/latest/userguide/finding-aggregation.html
