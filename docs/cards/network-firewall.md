# AWS Network Firewall

Network Firewall is a managed firewall for your VPCs. It inspects traffic with stateless rules and stateful rules (including Suricata-style rules), and sits in dedicated firewall subnets that your route tables send traffic through.

## Key ideas

- **Firewall**: the deployed firewall, with its subnets, policy and logging.
- **Firewall policy**: the set of rule groups a firewall applies, plus default actions.
- **Rule group**: a reusable set of rules. Stateless groups match packets one by one. Stateful groups track connections.
- **Mode**: a standard firewall sits in your subnets. An internet gateway firewall is created and managed by Network Security Manager and inspects traffic between a VPC and its internet gateway, with no firewall subnets. Proxy and transit gateway firewalls also exist.

## In neboto

- **Firewalls**: the mode is the list's second column. The pane has Overview, Subnets, Policy, Logging and Tags.
- **Policies**: Stateful, Stateless and Tags sections, with the rule groups the policy uses.
- **Rule groups**: Rules and Tags sections. Rules are read when you open the Rules section.
- On a resource in a VPC that has an internet gateway firewall, the **N** network-access lens shows it as the outermost layer, but only when the Network Firewall list is already loaded. Its rules are in a policy that Network Security Manager attaches and are not evaluated there.

## Learn more

- What is Network Firewall: https://docs.aws.amazon.com/network-firewall/latest/developerguide/what-is-aws-network-firewall.html
- Firewalls: https://docs.aws.amazon.com/network-firewall/latest/developerguide/firewalls.html
- Firewall policies: https://docs.aws.amazon.com/network-firewall/latest/developerguide/firewall-policies.html
- Rule groups: https://docs.aws.amazon.com/network-firewall/latest/developerguide/rule-groups.html
