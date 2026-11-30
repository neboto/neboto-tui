# Route 53 Resolver

Resolver is the DNS service every VPC already uses to look up names. Endpoints and rules extend it so your VPCs and your own network can resolve each other's names.

## Key ideas

- **Inbound endpoint**: lets DNS queries from your own network reach the VPC.
- **Outbound endpoint**: lets queries leave the VPC for your own DNS servers.
- **Rule**: says which domain goes where. A forward rule sends it to target IP addresses through an outbound endpoint. A delegate rule hands a subdomain over, and carries no target IPs.
- **Association**: a rule applies only to the VPCs it is associated with.

## In neboto

- **Endpoints**: inbound and outbound endpoints with their direction and status. Outbound endpoints list the rules that use them, taken from rows already loaded.
- **Rules**: each rule's domain, type and targets, with its VPC associations. Enter on an endpoint or VPC id jumps to it.
- Resolver is regional, so a region switch reloads it.

## Learn more

- What is Route 53 Resolver: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/resolver.html
- Forwarding outbound queries: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/resolver-forwarding-outbound-queries.html
- Forwarding inbound queries: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/resolver-forwarding-inbound-queries.html
