# AWS Transit Gateway

A transit gateway is a regional hub that connects VPCs, VPNs, Direct Connect gateways and other transit gateways. Instead of peering every network to every other one, each attaches once to the hub and route tables decide who can reach whom.

## Key ideas

- **Attachment**: a connection from the hub to a VPC, VPN, Direct Connect gateway, Connect, or another transit gateway (a peering).
- **Route table**: each attachment is associated with one table, which decides where its traffic goes. Several attachments can share a table.
- **Propagation**: an attachment can add its own routes to a table automatically, so you don't list them by hand.
- **Blackhole route**: a route that drops traffic on purpose.

## In neboto

- **Transit Gateways**: the hubs, with their options. Auto-accept of shared attachments shows as a warning.
- **Attachments**: every attachment with its kind, state and resource. The pane shows which route table it is associated with, which tables it propagates to, and details of its own kind (VPC subnets, the far side of a peering, Connect peers).
- **Route Tables**: the routes of each table, active and blackhole ones. One search returns at most 1000 routes, so a longer table shows 1000+ with a warning. The Default Route row is checked separately so that "none" is never a guess.
- **A gateway shared with you** (through RAM): AWS gives you only your own attachments and none of the owner's route tables, and the tabs say so.
- **A peering to another account** shows a note but cannot be jumped to.

## Learn more

- What is a transit gateway: https://docs.aws.amazon.com/vpc/latest/tgw/what-is-transit-gateway.html
- Transit gateway route tables: https://docs.aws.amazon.com/vpc/latest/tgw/tgw-route-tables.html
- Attachments: https://docs.aws.amazon.com/vpc/latest/tgw/tgw-vpc-attachments.html
- Transit gateway peering: https://docs.aws.amazon.com/vpc/latest/tgw/tgw-peering.html
