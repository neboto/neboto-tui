# AWS AppSync

AppSync hosts GraphQL APIs. You define a schema, and resolvers connect each field to a data source such as DynamoDB, Lambda, OpenSearch or an HTTP endpoint. Clients ask for exactly the fields they need, and subscriptions push changes to them.

## Key ideas

- **Schema**: the GraphQL types and operations (query, mutation, subscription) the API offers.
- **Data source**: a backend the API can reach, with a role that grants access.
- **Resolver**: the code that runs for one field and talks to a data source. Pipeline resolvers run several functions in order.
- **Authorization mode**: how callers are authenticated, such as API key, Cognito user pool, IAM or OIDC.
- **Merged API**: one API assembled from several source APIs.

## In neboto

- One list of GraphQL APIs, standard and merged. Event APIs are not listed yet.
- The list carries the API's configuration. Schema, data sources, resolvers and functions load when you open their sections.
- There is no API-wide resolver list, so neboto walks the schema's object types, and caps it at 100. A cut or a failure shows as a warning row in the pane.
- API key ids are shown masked and the full id is never kept or copied, since the id is the credential a client sends. For RDS data sources only the credentials secret ARN is shown.
- User pool, DynamoDB table, OpenSearch domain and log group rows jump to those resources, switching region when the API names another one.
- **e** opens the schema, or every resolver's code, in your editor.

## Learn more

- What is AWS AppSync: https://docs.aws.amazon.com/appsync/latest/devguide/what-is-appsync.html
- Resolvers: https://docs.aws.amazon.com/appsync/latest/devguide/resolver-reference-overview-js.html
- Authorization and authentication: https://docs.aws.amazon.com/appsync/latest/devguide/security-authz.html
- Merged APIs: https://docs.aws.amazon.com/appsync/latest/devguide/merged-api.html
