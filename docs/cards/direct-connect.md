# AWS Direct Connect

Direct Connect gives you a dedicated network link between your data center and AWS, instead of going over the internet. You order a physical connection, then run virtual interfaces over it to reach VPCs and public AWS services.

## Key ideas

- **Connection**: the physical port at a Direct Connect location.
- **LAG**: several connections bundled into one logical link.
- **Virtual interface (VIF)**: a VLAN on a connection that carries BGP. Private VIFs reach VPCs, public VIFs reach AWS public endpoints, and transit VIFs reach a transit gateway.
- **Direct Connect gateway**: a global object that joins VIFs to virtual private gateways or transit gateways in any region.

## In neboto

- **Connections**: state, location and bandwidth. The pane has Overview, Virtual Interfaces and Tags.
- **Virtual Interfaces**: Overview, BGP (peer addresses and session state) and Tags. **m** charts the VIF's traffic.
- **LAGs**: Overview, member Connections and Tags.
- **Gateways**: Overview, Associations (virtual private gateways or transit gateways, with their allowed prefixes) and Attachments (the VIFs attached). Associations and Attachments are read when you open them. Gateways have no tags and no CloudWatch metrics, since traffic is on the VIFs and connections.
- Transit gateway and connection ids are jumpable with Enter.

## Learn more

- What is Direct Connect: https://docs.aws.amazon.com/directconnect/latest/UserGuide/Welcome.html
- Virtual interfaces: https://docs.aws.amazon.com/directconnect/latest/UserGuide/WorkingWithVirtualInterfaces.html
- Link aggregation groups: https://docs.aws.amazon.com/directconnect/latest/UserGuide/lags.html
- Direct Connect gateways: https://docs.aws.amazon.com/directconnect/latest/UserGuide/direct-connect-gateways.html
