# Amazon DynamoDB

DynamoDB is a managed key-value and document database. You choose a key for each table, and reads and writes by key stay fast at any size. There are no servers to run.

## Key ideas

- **Partition key and sort key**: the primary key. A query reads one partition key, optionally narrowed by a sort key condition. Anything else is a scan.
- **Secondary indexes**: a global index (GSI) or local index (LSI) gives a second way to query a table. Each projects some attributes.
- **Capacity mode**: on-demand, or provisioned with read and write capacity units.
- **TTL**: a time-to-live attribute that lets DynamoDB delete expired items.
- **Streams**: an ordered log of item changes.

## In neboto

- One list of tables. The pane has Overview, Indexes, Capacity, Backups, Streams, Insights, Policy, Exports and Tags. Each section past Indexes is fetched when you open it. Global table replicas and their consistency mode show on the Overview.
- Overview shows status, billing mode, approximate item count and size (which DynamoDB refreshes only about every six hours), the keys and whether a stream is on.
- Indexes lists each index with its keys, projection and status. Capacity shows the table and per-index capacity, and a provisioned table's auto scaling range and target (per replica for a global table).
- Exports lists the table's exports to S3 (full or incremental, with the destination, item count and why one failed) and any S3 import that created the table.
- **o** opens the item browser. You type one query line, and neboto compiles it to a Query when the keys allow it and to a Scan otherwise. The plan line says which, and why, with an estimate of the read cost. The browser only reads.
- **m** charts the table's CloudWatch metrics.

## Learn more

- What is Amazon DynamoDB: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Introduction.html
- Core components: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/HowItWorks.CoreComponents.html
- Secondary indexes: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/SecondaryIndexes.html
- Query and Scan: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Query.html
- Read and write capacity modes: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/capacity-mode.html
- Export to and import from S3: https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/S3DataExport.HowItWorks.html
