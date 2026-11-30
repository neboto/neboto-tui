# AWS Service Catalog

Service Catalog lets an administrator publish approved products, built from CloudFormation templates, that other people can launch themselves. Products are grouped into portfolios, and a portfolio decides who can launch what and under which constraints.

## Key ideas

- **Portfolio**: a collection of products, with the principals who may launch them, constraints and shares.
- **Product**: a launchable item. Each version is a provisioning artifact, a template.
- **Provisioned product**: one launched instance of a product, with a history of records.
- **Constraint**: a rule on launching, such as a launch role or template limits.
- **TagOption**: a managed key and value that can be offered or applied as tags.

## In neboto

- Everything is read through the administrator APIs, so you see the account's full inventory and not only what is shared with you.
- **Portfolios**: Overview, Products, Principals, Constraints, Shares (to accounts, organizations and OUs) and Tags. **Products**: Overview, Versions, Portfolios and Tags. **Provisioned**: launched products, with Overview, Outputs, History (recent records, 50 at most, newest first so a failure is not cut off) and Tags.
- **TagOptions**: an empty tab is normal. Accounts that never turned on the TagOptions library get an error from AWS, and neboto treats it as empty.
- Lists are capped (200 portfolios, 300 products, provisioned products and TagOptions each).
- neboto never launches, updates or terminates a product.

## Learn more

- What is Service Catalog: https://docs.aws.amazon.com/servicecatalog/latest/adminguide/introduction.html
- Portfolios: https://docs.aws.amazon.com/servicecatalog/latest/adminguide/catalogs_portfolios.html
- Products: https://docs.aws.amazon.com/servicecatalog/latest/adminguide/catalogs_products.html
- Constraints: https://docs.aws.amazon.com/servicecatalog/latest/adminguide/constraints.html
