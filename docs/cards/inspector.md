# Inspector

Amazon Inspector scans EC2 instances, container images in ECR and Lambda functions for known software vulnerabilities and unintended network exposure. It rescans when something changes, such as a new package or a newly published CVE.

## Key ideas

- **Finding**: one vulnerability or exposure on one resource, with a severity and a status.
- **Inspector score**: CVSS adjusted to your environment. It can be missing for a brand new CVE; the vendor severity still applies.
- **Fix available**: a patched version of the package exists.
- **Exploit available**: a known exploit exists, so such findings often come first.
- **Coverage**: whether a resource is actually being scanned.

## In neboto

- Six tabs: Findings, By Resource, Coverage, Filters, Accounts and CIS. **t** limits findings by severity, starting at High and above.
- By Resource groups the loaded findings into one row per resource. **⏎** on a finding header jumps to it in Findings.
- Filters lists suppression rules, the usual reason a finding seems to be missing, with every criterion spelled out. Accounts starts with this account and which scan types (EC2, ECR, Lambda, Lambda code, code repositories) are on; the administrator also sees every member account.
- A finding's Threat Intel section says whether the CVE is on CISA's Known Exploited Vulnerabilities list and when it's due, when exploitation was seen, and the attack techniques and tools seen with it. The Overview shows the CISA KEV answer too.
- CIS lists benchmark scan configurations and the newest 50 scans. A scan's Checks section lists the failing checks first.
- Loads stop at 1000 findings or coverage rows and say so. A resource's counts cover only what was loaded.
- A finding without a score reads for example "CRITICAL (no score)", never a zero score.
- Search matches packages, file paths, CVEs and tags, and words such as fixable and exploitable.

## Learn more

- What is Amazon Inspector: https://docs.aws.amazon.com/inspector/latest/user/what-is-inspector.html
- Understanding findings: https://docs.aws.amazon.com/inspector/latest/user/findings-understanding.html
- Severity levels: https://docs.aws.amazon.com/inspector/latest/user/findings-understanding-severity.html
- Scanning EC2 instances: https://docs.aws.amazon.com/inspector/latest/user/scanning-ec2.html
- CIS scans: https://docs.aws.amazon.com/inspector/latest/user/scanning-cis.html
