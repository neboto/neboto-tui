# AWS Organizations

Organizations groups many AWS accounts under one management account. Accounts sit in a tree of organizational units (OUs) below a root, and policies attached to the tree apply to everything beneath. Policies have their own card; this one covers the other tabs.

## Key ideas

- **Management account**: the account that created the organization. It pays the bills and is not limited by SCPs.
- **OU**: a folder of accounts and other OUs. Policies attached to an OU reach every account below it.
- **Delegated administrator**: a member account that may manage one service (Security Hub, GuardDuty, Firewall Manager) for the whole organization, so the management account does not have to.
- **Trusted access**: lets an AWS service work across the organization's accounts, for example CloudTrail or Config.

## In neboto

- Policies are on their own card. Overview, Accounts, OUs, Delegated and Trusted are covered here.
- Overview is the organization itself, with an Account Creation section (requests still in progress or failed) and a Handshakes section (invitations). Both work only from the management account or a delegated administrator; elsewhere neboto shows a dim hint, not an error.
- An OU is listed by its full path, such as Root/Workloads/NonProd, so sorting by name lays the list out as the tree. Its pane shows child OUs, accounts directly in it, effective policies and tags.
- An account's pane shows its OU path and the policies that apply to it, with the inherited ones marked.
- **s** on an account assumes a configured role there and re-points neboto at that account. The session is limited to read-only permissions, so it cannot change anything.
- **⏎** on an account, OU or parent row opens it.

## Learn more

- What is AWS Organizations: https://docs.aws.amazon.com/organizations/latest/userguide/orgs_introduction.html
- Organization structure and OUs: https://docs.aws.amazon.com/organizations/latest/userguide/orgs_manage_ous.html
- Delegated administrator: https://docs.aws.amazon.com/organizations/latest/userguide/orgs_delegate_policies.html
- Services that use Organizations: https://docs.aws.amazon.com/organizations/latest/userguide/orgs_integrate_services.html
