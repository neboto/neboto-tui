# Amazon VPC

A Virtual Private Cloud is your own private network in AWS. You carve it into subnets, decide how traffic leaves and enters through route tables and gateways, and filter it with security groups and network ACLs.

## Key ideas

- **Subnet**: a slice of the VPC's address range in one Availability Zone. It is public or private depending on its route table, not on a setting of its own.
- **Route table**: decides where traffic for each destination goes (local, an internet gateway, a NAT gateway, a peering connection, and so on).
- **Internet gateway and NAT gateway**: the internet gateway gives public subnets a way in and out. A NAT gateway lets private subnets reach out without being reachable.
- **Network ACL**: a stateless filter on a subnet. Security groups are stateful and sit on resources.
- **VPC endpoint**: private access to an AWS service (or a service another account publishes) without going over the internet. This is PrivateLink.
- **Peering and VPN**: peering joins two VPCs. A VPN connection joins a VPC to an outside network through a virtual private gateway and a customer gateway. A Client VPN endpoint lets individual users connect in from their own devices.

## In neboto

- **VPCs**: each VPC's pane has Overview (including the DNS support and hostnames flags and the DHCP options), Subnets, Gateways, Flow Logs and Tags. Flow Logs lists the VPC-level logs with their status and destination, and says plainly when none exist, meaning traffic is not being captured.
- **Subnets**: with Network and Routes sections.
- **Routing**: route tables and managed prefix lists in one tab. AWS-managed prefix lists are hidden by **a**. A prefix list's entries are read when you open its Entries section.
- **Gateways**: internet gateways, NAT gateways and egress-only internet gateways.
- **Peering**: status and the requester and accepter sides. A side in another account or region shows only what this account can see.
- **Security Groups**: has its own card.
- **Network ACLs**: inbound and outbound rules and the subnets they cover.
- **Endpoints**: your endpoints, plus the endpoint services you publish. A published service shows its connections (a connection waiting for your acceptance is flagged), its allowed principals, and a wildcard principal is flagged.
- **VPN**: VPN connections with their tunnels and routes, virtual private gateways and customer gateways, and Client VPN endpoints. An endpoint's pane shows how users authenticate (references only), split tunnel, DNS and connection logging, and warns when logging is off or a rule lets every client reach 0.0.0.0/0. Its authorization rules, routes, associated subnets and live connections are read when you open them. Connections show usernames and client IPs, as the console does.
- **DHCP Options**: the option sets and the VPCs that use each.
- **N**: on a resource that has security groups, such as an endpoint, opens the network-access lens, which merges the security group rules with the subnet's network ACLs.

neboto only reads. It never accepts or rejects an endpoint connection, and the CLI commands it copies with **C** leave those out.

## Learn more

- What is Amazon VPC: https://docs.aws.amazon.com/vpc/latest/userguide/what-is-amazon-vpc.html
- Route tables: https://docs.aws.amazon.com/vpc/latest/userguide/VPC_Route_Tables.html
- Network ACLs: https://docs.aws.amazon.com/vpc/latest/userguide/vpc-network-acls.html
- VPC flow logs: https://docs.aws.amazon.com/vpc/latest/userguide/flow-logs.html
- What is AWS PrivateLink: https://docs.aws.amazon.com/vpc/latest/privatelink/what-is-privatelink.html
