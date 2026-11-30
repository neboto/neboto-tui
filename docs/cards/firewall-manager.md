# Firewall Manager

AWS Firewall Manager applies security policies (WAF, Shield Advanced, security groups, Network Firewall and others) across the accounts of an organization from one administrator account. New accounts and resources pick the policy up automatically.

## Key ideas

- **Policy**: one rule for a kind of protection, with a scope of accounts, OUs, resource types and tags.
- **Administrator account**: the only account that can read most Firewall Manager APIs.
- **Compliance**: per account, whether its resources meet the policy. A violator is a resource that does not.
- **Apps list and protocols list**: reusable sets of applications or protocols that policies refer to.
- **Resource set**: a group of resources a policy can target.

## In neboto

- Four tabs: Policies, Apps Lists, Protocols Lists and Resource Sets.
- A policy's pane has Overview, Scope, Config (the policy's own settings), Compliance and Tags. Compliance lists each account and drills into the violating resources of the worst accounts, up to ten.
- A policy with any non-compliant account reads red.
- Almost everything answers only from the Firewall Manager administrator or a delegated administrator. From any other account the list says so and names the administrator when it can.
- Reference ids such as WAF rule groups and security groups open with **⏎**.

## Learn more

- What is Firewall Manager: https://docs.aws.amazon.com/waf/latest/developerguide/fms-chapter.html
- Getting started: https://docs.aws.amazon.com/waf/latest/developerguide/getting-started-fms.html
- Policy types: https://docs.aws.amazon.com/waf/latest/developerguide/waf-policies.html
- Compliance information: https://docs.aws.amazon.com/waf/latest/developerguide/fms-compliance.html
