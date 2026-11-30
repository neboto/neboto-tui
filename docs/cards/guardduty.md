# GuardDuty

GuardDuty watches CloudTrail, VPC flow logs, DNS logs and other sources for signs of compromise, and reports what it finds as findings. It is switched on per region by creating a detector.

## Key ideas

- **Finding**: a detection with a severity, a type, the affected resource and often an actor. The type string is structured: threat purpose, resource, family, mechanism.
- **Detector**: the GuardDuty switch for one account and region.
- **Suppression rule**: a filter that archives matching findings automatically. It is a common reason a finding you expect is missing.
- **Protection plans**: optional features such as Malware Protection, Runtime Monitoring and S3 protection.
- **Administrator account**: collects the findings of member accounts.

## In neboto

- Eight tabs: Findings, Summary, Coverage, Filters, Lists, Accounts, Malware and Detectors. **t** limits findings by severity.
- Findings include archived ones, which are hidden with **a**. This is deliberate, so a suppression rule cannot hide a real finding from you. A load stops at 1000 findings per detector and warns.
- A finding's pane breaks the type apart and shows resources, the actor, runtime detail, attack sequences and remediation advice.
- Summary counts findings by severity, type, resource and account without the limits of the loaded list.
- Coverage shows whether GuardDuty is actually watching each host or cluster; **a** leaves the gaps.
- Filters marks suppression rules yellow. Accounts reads red for members that are not enabled.
- Accounts and Malware stay quietly empty where they do not apply, such as a standalone account.

## Learn more

- What is GuardDuty: https://docs.aws.amazon.com/guardduty/latest/ug/what-is-guardduty.html
- Finding types: https://docs.aws.amazon.com/guardduty/latest/ug/guardduty_finding-types-active.html
- Suppression rules: https://docs.aws.amazon.com/guardduty/latest/ug/findings_suppression-rule.html
- Managing multiple accounts: https://docs.aws.amazon.com/guardduty/latest/ug/guardduty_organizations.html
- Runtime Monitoring: https://docs.aws.amazon.com/guardduty/latest/ug/runtime-monitoring.html
