# Amazon S3 Tables

S3 Tables is storage for tabular data. A table bucket holds tables in Apache Iceberg format, and S3 runs maintenance on them for you, such as compaction and cleanup of old snapshots.

## Key ideas

- **Table bucket**: a special bucket type that holds tables, not plain objects.
- **Namespace**: a grouping of tables inside a table bucket. Table names are unique only within a namespace.
- **Table**: an Iceberg table with a format, a metadata location and a warehouse location.
- **Maintenance**: managed jobs that compact files, expire snapshots and remove unreferenced files.

## In neboto

- Two tabs: Table Buckets and Tables. Tables are listed across all namespaces, up to 200 per bucket and 500 in total. Hitting the limit is reported, not hidden.
- Ids are full ARNs, and Enter on a table's bucket row jumps back to the bucket.
- The bucket pane has Overview, Namespaces, Maintenance, Policy and Tags. The table pane has Overview, Maintenance, Policy and Tags. All are fetched when you open them.
- A table bucket with no encryption setting reads as SSE-S3 (default), because AWS answers not found for the default. A missing policy reads as "none attached".
- Table maintenance shows the configuration, and the last run of each job when you may read it.
- Buckets and tables created by another AWS service are kept in the list and marked as managed by that service.

## Learn more

- S3 Tables: https://docs.aws.amazon.com/AmazonS3/latest/userguide/s3-tables.html
- Table buckets: https://docs.aws.amazon.com/AmazonS3/latest/userguide/s3-tables-buckets.html
- Table maintenance: https://docs.aws.amazon.com/AmazonS3/latest/userguide/s3-tables-maintenance-overview.html
