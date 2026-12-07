# Amazon API Gateway

API Gateway puts a managed front door on your backends. It takes requests, checks who is calling, applies limits, and forwards them to Lambda functions, HTTP services or other AWS services.

## Key ideas

- **REST API (v1)**: the full-featured kind, with stages, deployments, usage plans and API keys.
- **HTTP and WebSocket API (v2)**: the newer, cheaper kind, with routes, stages and authorizers.
- **Stage**: a named deployment of an API (prod, dev). A canary setting sends part of a stage's traffic to a new deployment.
- **Authorizer**: how callers are checked, such as Lambda, Cognito or JWT.
- **Custom domain**: your own name mapped to API stages.
- **Usage plan**: throttles and quotas tied to API keys, for REST APIs.
- **VPC link**: private access from an API to resources inside a VPC.

## In neboto

- **REST APIs**: Overview, Resources (each method's backend), Stages, Authorizers, Deployments (latest 25) and Tags. An active canary on a stage is flagged. **t** tails a stage's access logs.
- **HTTP APIs**: Overview, Routes, Stages, Authorizers and Tags.
- **Custom Domains**: Overview and Mappings, including a mutual-TLS truststore.
- **Usage Plans**: Overview, API Stages and Keys. API key values are never read, only ids and names.
- **VPC Links**: both generations in one list. A failed link is red.
- Looking up each method's backend is capped at 120 per REST API.

## Learn more

- What is API Gateway: https://docs.aws.amazon.com/apigateway/latest/developerguide/welcome.html
- REST or HTTP API: https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-vs-rest.html
- Usage plans and API keys: https://docs.aws.amazon.com/apigateway/latest/developerguide/api-gateway-api-usage-plans.html
- Canary release deployments: https://docs.aws.amazon.com/apigateway/latest/developerguide/canary-release.html
