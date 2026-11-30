# Amazon Athena

Athena runs SQL on data in S3 without servers to manage. Table definitions live in a catalog (usually the Glue Data Catalog), and you pay by the amount of data each query scans, so partitioning and compact file formats cut the cost.

## Key ideas

- **Workgroup**: a space that separates users and teams, with its own result location, settings and optional scan limits.
- **Data catalog**: where databases and tables are defined. Federated catalogs reach other data stores.
- **Data scanned**: the bytes a query read. It is what the query costs.
- **Named query**: a saved SQL statement.
- **Query result reuse**: returns a recent identical result instead of scanning again.

## In neboto

- Five tabs: **Workgroups**, **Data Catalogs**, **Databases**, **Recent Queries** and **Saved Queries**.
- A workgroup pane shows Overview, Configuration and Tags. A database pane lists its tables, with columns, partition keys and location, when you open that section.
- Recent Queries shows status, the SQL, data scanned and timing for each phase, taken from a capped set per workgroup.
- Saved queries show their SQL inline. **e** and copy give the full text.
- **m** on a workgroup charts data scanned and query times. It is empty if the workgroup does not publish metrics.
- No query is ever run and no results are read.

## Learn more

- What is Amazon Athena: https://docs.aws.amazon.com/athena/latest/ug/what-is.html
- Workgroups: https://docs.aws.amazon.com/athena/latest/ug/workgroups-manage-queries-control-costs.html
- Data catalogs: https://docs.aws.amazon.com/athena/latest/ug/understanding-tables-databases-and-the-data-catalog.html
- Performance tuning tips: https://docs.aws.amazon.com/athena/latest/ug/performance-tuning.html
