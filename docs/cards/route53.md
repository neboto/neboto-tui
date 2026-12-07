# Amazon Route 53

Route 53 is AWS's DNS service. It holds your domains' records in hosted zones, answers queries, and can check the health of endpoints and steer traffic away from failing ones.

## Key ideas

- **Hosted zone**: the records for one domain. A public zone answers the internet. A private zone answers only from the VPCs it is associated with.
- **Record**: a name, a type (A, CNAME, TXT, and so on) and a value. An alias record points at an AWS resource instead of a value.
- **Routing policy**: how a name with several records is answered: weighted, latency, failover, geolocation, geoproximity, IP-based or multivalue.
- **Health check**: probes an endpoint from several regions (or watches an alarm or other checks) and feeds failover.

## In neboto

- **Zones**: the pane has Overview, Records, Sharing, Info and Tags. Info shows the record count against the limit (a warning from 90%), DNSSEC and query logging. Sharing is for private zones: the VPCs associated now and the cross-account authorizations, and a VPC that appears in both is flagged. **t** tails the zone's query log when logging is on.
- **Records**: records across zones. The second column is the value, and the state is the record type. A record in a routing-policy set shows its set, weight or region under the row. A zone with a very large record count, or beyond the first 100 zones, is skipped here, and the tab says so. Enter on a record opens it, and on an alias or CNAME target jumps to the load balancer, distribution or bucket when it can tell which one it is.
- **Test answer** on a record asks Route 53 for its answer only when you press **x**. Each press is a fresh sample.
- **Health Checks**: Overview, Status (per-region results and the last failure reason) and Tags. **m** charts them.

## Learn more

- What is Route 53: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/Welcome.html
- Working with hosted zones: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/hosted-zones-working-with.html
- Choosing a routing policy: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/routing-policy.html
- DNS failover and health checks: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/dns-failover.html
