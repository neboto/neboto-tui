# AWS Health

AWS Health tells you about events that can affect your account: an outage in a service or region, scheduled maintenance, a retiring instance type, or a notice about your own resources. It is the same feed as the Health Dashboard in the console.

## Key ideas

- **Event**: one notice, with a service, a region, a type code and a time range.
- **Category**: issue (something is wrong), scheduled change (planned work) or account notification (something to act on).
- **Status**: open, upcoming or closed.
- **Affected entities**: the specific resources in your account that an event concerns.

## In neboto

- The list shows open and upcoming events, newest update first. Closed events are not listed.
- The pane has Overview, Description (the full text, fetched when you open it) and Affected (the entities, also fetched when you open it).
- The Health API needs a Business, Enterprise On-Ramp or Enterprise Support plan. Without one, neboto shows a message that says so instead of an empty list.
- Health is a global view, answered from us-east-1.

## Learn more

- What is AWS Health: https://docs.aws.amazon.com/health/latest/ug/what-is-aws-health.html
- The Health Dashboard: https://docs.aws.amazon.com/health/latest/ug/getting-started-phd.html
- Event types and categories: https://docs.aws.amazon.com/health/latest/ug/aws-health-concepts-and-terms.html
