# Cognito

Amazon Cognito handles sign-up and sign-in for your applications and can give signed-in users temporary AWS credentials. It is two separate services under one name.

## Key ideas

- **User pool**: a user directory with sign-in, tokens and optional sign-in through Google, SAML and others.
- **App client**: an application registered with a user pool.
- **Identity pool**: exchanges a sign-in (from a user pool or another provider) for temporary AWS credentials with an IAM role.
- **Group**: a set of users in a pool. A group can carry an IAM role.

## In neboto

- Three tabs: User Pools, Identity Pools and Users.
- A user pool's pane has Overview, App Clients, Policies, Tags, Groups, Security and Federation. All but Overview, Policies and Tags are fetched when you open them. Security shows MFA methods and threat protection. Federation shows identity providers and OAuth resource servers with their scopes.
- An identity pool's pane has Overview, Roles and Tags. Roles shows the IAM roles for signed-in and anonymous users, and any per-provider role mappings.
- Groups are sorted by precedence, where the lower number wins when a user's groups carry roles. Up to 50 groups and 60 members each are read, and the section says when a cap is hit.
- Users lists up to 500 users across all pools. A pool that cannot be listed is reported rather than shown as empty.
- neboto lists users only. It does not read a single user's groups through the admin call, and it never reads tokens or passwords.
- A role ARN opens the IAM role with **⏎**.

## Learn more

- What is Amazon Cognito: https://docs.aws.amazon.com/cognito/latest/developerguide/what-is-amazon-cognito.html
- User pools: https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-identity-pools.html
- App clients: https://docs.aws.amazon.com/cognito/latest/developerguide/user-pool-settings-client-apps.html
- Identity pools: https://docs.aws.amazon.com/cognito/latest/developerguide/identity-pools.html
- User pool groups: https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-user-groups.html
