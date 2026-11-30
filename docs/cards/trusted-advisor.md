# AWS Trusted Advisor

Trusted Advisor checks your account against AWS best practices and reports what it finds in categories such as cost optimization, security, fault tolerance, performance and service limits. Each check is ok, a warning or an error. Most checks need a Business, Enterprise On-Ramp or Enterprise Support plan.

## Key ideas

- **Check**: one best-practice test, with a status and a list of flagged resources.
- **Status**: ok, warning, error, or not available when AWS could not evaluate the check.
- **Category**: the area a check belongs to, such as security or cost.
- **Trusted Advisor Priority**: curated recommendations from your AWS account team, for organizations on Enterprise Support.

## In neboto

- **t** cycles the scope: this account, the whole organization, or Priority. The scope is the data, not a filter.
- **Account** (always us-east-1): checks with their status. Checks AWS could not evaluate are hidden by **a**. The pane has Summary and Resources (the flagged resources, fetched when you open it).
- **Organization**: neboto asks each active member account itself, up to four at a time, using the roles from the org_access_roles config setting. The worst status wins and the Accounts section lists the accounts, worst first. Accounts it could not reach are named in the status line and in the message history (**M**). Flagged resources stay per account: switch to the member account to see them.
- **Priority**: recommendations with an Overview, Accounts and Resources section, active first. **F** separates active from closed. Search matches the affected account names and IDs. It only answers on Enterprise Support with Priority turned on, from the management or a delegated admin account.

## Learn more

- What is Trusted Advisor: https://docs.aws.amazon.com/awssupport/latest/user/trusted-advisor.html
- Check reference: https://docs.aws.amazon.com/awssupport/latest/user/trusted-advisor-check-reference.html
- Organizational view: https://docs.aws.amazon.com/awssupport/latest/user/organizational-view.html
- Trusted Advisor Priority: https://docs.aws.amazon.com/awssupport/latest/user/trusted-advisor-priority.html
