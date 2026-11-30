# AWS DMS

Database Migration Service copies data from a source database to a target, with a one-time full load, ongoing change capture (CDC), or both. A replication instance does the work, or serverless replication scales it for you.

## Key ideas

- **Replication instance**: the server that runs migration tasks.
- **Endpoint**: the connection settings for a source or a target.
- **Task**: a migration from one source endpoint to one target, with table mappings and settings.
- **CDC**: change data capture, which keeps the target in step with the source after the full load.
- **Premigration assessment**: a check run before a task, to find problems early.

## In neboto

- Four tabs: **Tasks**, **Replication Instances**, **Endpoints** and **Serverless**.
- A task that died at stopped says why only in its stop reason. neboto reads it and shows **stopped (error)** in red. An endpoint whose connection test failed shows **connection failed**. Rows needing attention sort first.
- A task pane shows Overview (stop reason, last failure, progress, CDC positions), Tables (per-table statistics, errored ones first), Assessments, Settings and Tags.
- An instance lists its tasks and an endpoint lists what uses it, with no extra fetch.
- Engine passwords are never read. Only a Secrets Manager reference is kept, and it is shown, not resolved.
- **m** charts task latency and instance CPU and storage. **t** tails a task's log.
- **C** copies start and stop commands and endpoint connection tests, never a reload or a delete.

## Learn more

- What is AWS DMS: https://docs.aws.amazon.com/dms/latest/userguide/Welcome.html
- Working with replication instances: https://docs.aws.amazon.com/dms/latest/userguide/CHAP_ReplicationInstance.html
- Working with tasks: https://docs.aws.amazon.com/dms/latest/userguide/CHAP_Tasks.html
- Premigration assessments: https://docs.aws.amazon.com/dms/latest/userguide/CHAP_Tasks.AssessmentReport.html
