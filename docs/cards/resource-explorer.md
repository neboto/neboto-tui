# AWS Resource Explorer

Resource Explorer searches for resources across your regions and services from one place. It keeps an index in each region you turn it on for. One of those becomes the aggregator index, and a search there covers every region that sends its index to it.

## Key ideas

- **Index**: the searchable copy of a region's resources. Local indexes cover one region, the aggregator covers all.
- **View**: a saved search scope. Searches run through a view, usually the default one.
- **Resource type**: Resource Explorer's own token such as ec2:instance or s3:bucket.

## In neboto

- This is the one tab that lists resources from regions other than the one you selected. Each row shows its service, region and owning account.
- neboto finds the aggregator index (or any local one), then searches for everything through it. It reads at most 20 pages and does not show tags.
- If Resource Explorer is not turned on, or the default view is missing, the tab says so instead of showing raw errors. An access denied message names the two permissions needed.
- neboto only searches. It never creates an index or a view.

## Learn more

- What is Resource Explorer: https://docs.aws.amazon.com/resource-explorer/latest/userguide/welcome.html
- Turning on Resource Explorer: https://docs.aws.amazon.com/resource-explorer/latest/userguide/getting-started-setting-up.html
- Search query syntax: https://docs.aws.amazon.com/resource-explorer/latest/userguide/using-search-query-syntax.html
