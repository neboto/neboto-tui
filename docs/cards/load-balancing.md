# Elastic Load Balancing

A load balancer spreads incoming traffic across targets such as instances, IP addresses or Lambda functions. It only sends traffic to targets that pass their health checks.

## Key ideas

- **Application, Network and Gateway Load Balancer**: ALB works at HTTP level, NLB at TCP/UDP level, GWLB passes traffic through appliances.
- **Listener**: a port and protocol the load balancer accepts, with rules for where to send traffic.
- **Target group**: the set of targets a rule forwards to, with its own health check.
- **Target health**: healthy, unhealthy, draining or unused, with a reason code.
- **Scheme**: internet-facing or internal.

## In neboto

- **Load Balancers**: Overview, Listeners, Attributes and Tags. On an application load balancer, Overview shows the attached WAF web ACL, and **⚠ none** on an internet-facing one with no ACL. Network and Gateway balancers cannot have one. Attributes lead with the key settings, such as deletion protection, cross-zone balancing and idle timeout.
- **Target Groups**: Overview, Health, Config, Attributes and Tags. Health lists each target with its state and reason. Attributes lead with routing settings such as stickiness.
- Load balancer, VPC and subnet rows can be followed with Enter.

## Learn more

- What is Elastic Load Balancing: https://docs.aws.amazon.com/elasticloadbalancing/latest/userguide/what-is-load-balancing.html
- Application Load Balancers: https://docs.aws.amazon.com/elasticloadbalancing/latest/application/introduction.html
- Target groups: https://docs.aws.amazon.com/elasticloadbalancing/latest/application/load-balancer-target-groups.html
- Target group health checks: https://docs.aws.amazon.com/elasticloadbalancing/latest/application/target-group-health-checks.html
