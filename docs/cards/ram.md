# Resource Access Manager

AWS RAM shares resources such as subnets, Transit Gateways, license configurations and Route 53 resolver rules with other accounts, OUs or a whole organization, so you can use one copy instead of many.

## Key ideas

- **Resource share**: a named set of resources, a set of principals and the permissions they get.
- **Principal**: the account, OU, organization or role that receives the share.
- **Owner**: the account that shares. Shared-in resources show up in the receiver's own services.
- **Managed permission**: the actions a share allows on its resources.

## In neboto

- One list of resource shares. **t** switches between shares you own and shares other accounts made with you.
- A share's pane has Overview, Resources, Principals and Tags. Resources and Principals are fetched when you open them.
- Resources that were shared into this account carry a "shared" marker in other tabs, with the owner in the pane header.
- Viewing a share changes nothing; accepting or creating shares is outside neboto.

## Learn more

- What is AWS RAM: https://docs.aws.amazon.com/ram/latest/userguide/what-is.html
- Shareable resources: https://docs.aws.amazon.com/ram/latest/userguide/shareable.html
- Working with shared resources: https://docs.aws.amazon.com/ram/latest/userguide/working-with.html
- Managed permissions: https://docs.aws.amazon.com/ram/latest/userguide/security-ram-permissions.html
