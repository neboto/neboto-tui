# AWS Continuum

AWS Continuum finds security problems in your code, checks which ones are really exploitable, and prepares patches. It also decides which open source packages your builds may install, and runs penetration tests.

## Key ideas

- **Environment**: the repositories or buckets Continuum scans together, with how often and how strictly.
- **Finding**: one reported weakness. Continuum validates it, then confirms it or sets it aside.
- **Issue**: the work item a confirmed finding becomes. It carries the severity, the reasoning and any patches.
- **Package decision**: whether one package was allowed or denied. An audit rule records a match but still lets the package through.
- **Pentest**: a saved test. Each run of it produces its own findings.

## In neboto

- Seven tabs: Environments, Issues, Findings, Supply Chain (policies and exceptions), Decisions, Pentests and Integrations. **⏎** on a row that names another of them jumps to it.
- Issues and findings show their severity as the state, so **F** filters by it. Findings Continuum set aside read "discarded" or "not pursued" and come last.
- A "completed" issue means Continuum finished with it. It does not mean the fix was merged.
- Decisions covers the last 7 days, denied packages first. "Audit only" means a rule said no but the package was let through.
- Vulnerable code, proofs and patch contents are never shown, because they can hold a secret. The finding gives the file and lines.
- At most 200 issues and 300 findings are read per environment, and the environment and a load warning say when there are more.

## Learn more

- What is AWS Continuum: https://docs.aws.amazon.com/continuum/latest/userguide/what-is-continuum.html
- Code vulnerabilities: https://docs.aws.amazon.com/continuum/latest/userguide/code-vulnerabilities.html
- Reviewing package decisions: https://docs.aws.amazon.com/continuum/latest/userguide/sc-decisions.html
- Penetration testing concepts: https://docs.aws.amazon.com/continuum/latest/userguide/pt-concepts.html
