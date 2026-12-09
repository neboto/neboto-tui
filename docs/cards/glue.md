# AWS Glue

Glue prepares data for analytics. Its Data Catalog stores table definitions that Athena, Redshift and EMR read. Crawlers fill the catalog by scanning data, and jobs run ETL code on managed Spark.

## Key ideas

- **Data Catalog**: databases and tables that describe where data lives and its schema.
- **Crawler**: scans data stores and creates or updates catalog tables.
- **Job**: a script that transforms data, run on managed capacity measured in DPUs.
- **Trigger**: starts jobs or crawlers on a schedule, on a condition, or on demand.
- **Workflow**: a graph of triggers, jobs and crawlers run together.
- **Job run**: one execution of a job, with its own state and logs.
- **DPU**: the unit of Glue compute. DPU-hours are what a run is billed by.

## In neboto

- Nine tabs: **Databases**, **Tables**, **Crawlers**, **Jobs**, **Job Runs**, **Triggers**, **Workflows**, **Connections** and **Data Quality**.
- Triggers hold a job's schedule or the conditions that start it. Workflows show their graph and last run. Connection passwords are never fetched or shown, and a secret is shown as a reference only.
- A table pane shows Overview, Schema (columns and partition keys) and Storage (SerDe, location, formats). Tables are read per database up to a cap of 2000, and the log notes any databases left unscanned.
- A crawler pane shows its targets (S3, JDBC, DynamoDB, catalog and others), with S3 paths you can jump from.
- Job Runs keeps the 20 most recent runs per job and shows state, duration, DPU-hours and any error.
- **t** on a job run tails its log group. **m** on a job charts bytes and records read and task counts, which are empty unless job metrics are enabled.
- Nothing is started: no job, crawler or query is run.

## Learn more

- What is AWS Glue: https://docs.aws.amazon.com/glue/latest/dg/what-is-glue.html
- Data Catalog: https://docs.aws.amazon.com/glue/latest/dg/catalog-and-crawler.html
- Crawlers: https://docs.aws.amazon.com/glue/latest/dg/add-crawler.html
- Glue jobs: https://docs.aws.amazon.com/glue/latest/dg/author-glue-job.html
