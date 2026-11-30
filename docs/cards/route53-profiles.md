# Route 53 Profiles

A Profile bundles DNS settings so you can apply them to many VPCs at once and share them with other accounts. It can hold private hosted zones, Resolver rules and DNS Firewall rule groups.

## Key ideas

- **Profile**: the bundle itself.
- **VPC association**: a VPC the profile's settings apply to.
- **Resource association**: something bundled in the profile: a private hosted zone, a Resolver rule or a DNS Firewall rule group.
- **Sharing**: a profile can be shared with other accounts through Resource Access Manager.

## In neboto

- One list of profiles, with a shared-in marker for ones owned by another account.
- The pane has Overview (status, owner, times), VPCs, Resources and Tags. All four read from one fetch, made when you open the pane.
- Hosted zones and Resolver rules in Resources can be jumped to with Enter. DNS Firewall rule groups are only shown.
- There is no view of which profiles include a given VPC or zone, because the API can only list by profile.

## Learn more

- Route 53 Profiles: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/profiles.html
- Working with profiles: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/profile-high-level-steps.html
- What is Route 53 Resolver: https://docs.aws.amazon.com/Route53/latest/DeveloperGuide/resolver.html
