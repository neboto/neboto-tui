# AWS API Portal

API Portal finds the APIs running in your account (behind API Gateway, load balancers and CloudFront) and lets you register them as managed APIs, group them into products and publish them in portals. Its inventory answers a plain question: which APIs do we actually expose?

## Key ideas

- **Discovery**: the crawl that builds the inventory. It can be off, still starting, or failing for one source.
- **Inventory classification**: shadow means found but not registered by anyone. Managed means registered. A managed zombie is registered but has had no traffic for the no-traffic window while still reachable. A managed orphaned one is a last-known snapshot of an API you are not authorized to see.
- **Managed API**: an API someone registered, with posture findings and an event history.
- **Product and portal**: a product groups managed APIs. A portal publishes products to developers.
- **Workload**: the kind of traffic an API carries, such as LLM, MCP or A2A.

## In neboto

- **Inventory**: each row is a request signature (method, host, path) with its visibility, whether a WAF is attached, and its classification. Workloads are shown, and the resource behind the API is jumpable. The state column is the classification. The list is capped at 5000 items.
- **Managed APIs**: Overview, Findings (satisfied or failing, with a reason) and Events (the last 30 days, newest 100, read when you open it).
- **Portals** and **Products**: what is published and the APIs in each product.
- **Discovery**: the configuration and each source's status. An empty inventory says why, for example discovery not configured, disabled, or a source failing.
- **@audit** flags a public shadow API with no WAF (high when it carries LLM or MCP traffic, medium otherwise) and a managed zombie API (low). Orphaned ones are skipped.
- neboto never starts or stops discovery or changes anything here.

## Learn more

- API Portal in API Gateway: https://docs.aws.amazon.com/apigateway/latest/developerguide/apiportal.html
- API Gateway Portals: https://docs.aws.amazon.com/apigateway/latest/developerguide/apigateway-portals.html
- Security best practices: https://docs.aws.amazon.com/apigateway/latest/developerguide/security-best-practices.html
