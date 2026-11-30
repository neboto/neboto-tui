# IAM Identity Center

IAM Identity Center is the recommended way to give people access to many AWS accounts and applications from one place. People sign in once, then pick an account and a role. Their identities come from Identity Center's own directory or an external identity provider.

## Key ideas

- **Instance**: the Identity Center setup for an organization, living in one region.
- **Permission set**: a template of policies. Assigning it to a user or group in an account creates a role there.
- **Assignment**: links a user or group to a permission set in an account.
- **Users and groups**: the people directory. An external ID usually means they are synced from an outside identity provider by SCIM.
- **Application**: a SAML or OAuth application that users sign in to through Identity Center.

## In neboto

- Five tabs: Instance, Permission Sets, Users, Groups and Applications. Each has a detail pane.
- A user or group has an Access section listing assignments. For a user it is the effective access, direct and through groups, with "Via group" noted. Account ids are shown with their names when Organizations can be read.
- A disabled user reads as unavailable.
- The Instance pane shows ABAC settings and trusted token issuers. MFA, session length and identity source have no public read API, so the pane says so.
- An application's Auth section lists authentication methods, scopes and grants. Each is fetched separately, so one denied call shows a warning for its group only. Most applications have none, which reads "None configured".
- **⏎** on a member, assignment, account or permission set opens it.

## Learn more

- What is IAM Identity Center: https://docs.aws.amazon.com/singlesignon/latest/userguide/what-is.html
- Permission sets: https://docs.aws.amazon.com/singlesignon/latest/userguide/permissionsetsconcept.html
- Manage identities: https://docs.aws.amazon.com/singlesignon/latest/userguide/manage-your-identity-source.html
- Assign user access to accounts: https://docs.aws.amazon.com/singlesignon/latest/userguide/useraccess.html
