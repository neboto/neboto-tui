# AWS Global Accelerator

Global Accelerator gives your application two static anycast IP addresses and sends traffic to the nearest healthy endpoint over the AWS network. It fronts load balancers, EC2 instances and Elastic IPs in one or more regions.

## Key ideas

- **Accelerator**: the entry point, with its static IPs and a DNS name.
- **Listener**: the ports and protocol the accelerator accepts.
- **Endpoint group**: the endpoints in one region behind a listener, with a traffic dial and a health check.
- **Endpoint**: a load balancer, instance or Elastic IP that receives the traffic, with a weight.

## In neboto

- One list of accelerators, shown with their state. The pane has Overview (DNS name, static IPs), Listeners, Endpoint Groups and Tags.
- Listeners, Endpoint Groups and Tags are read when you open them. The Endpoint Groups tab shows each group's health check and each endpoint's health state and reason.
- Global Accelerator is a global service, so the list does not change with the region you pick.

## Learn more

- What is Global Accelerator: https://docs.aws.amazon.com/global-accelerator/latest/dg/what-is-global-accelerator.html
- Listeners: https://docs.aws.amazon.com/global-accelerator/latest/dg/about-listeners.html
- Endpoint groups: https://docs.aws.amazon.com/global-accelerator/latest/dg/about-endpoint-groups.html
- Health checks: https://docs.aws.amazon.com/global-accelerator/latest/dg/introduction-how-it-works.html
