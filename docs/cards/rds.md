# Amazon RDS

Relational Database Service runs managed databases (PostgreSQL, MySQL, MariaDB, Oracle, SQL Server and Aurora). AWS handles patching, backups and failover, and you choose the engine, size and network.

## Key ideas

- **Instance and cluster**: an instance is one database server. A cluster (Aurora, and Multi-AZ clusters) groups a writer and readers over shared storage.
- **Snapshot**: a stored copy of a database. Automated ones follow the retention window, manual ones stay until deleted.
- **Parameter group**: engine settings. Static ones need a reboot to apply.
- **Subnet group**: the subnets a database may be placed in.
- **RDS Proxy**: a connection pool in front of a database. It reads credentials from Secrets Manager.
- **Global database**: Aurora clusters in several regions kept in sync, with one primary region that takes writes.
- **Blue/green deployment**: a staging copy of a database kept in sync, which you can switch to.

## In neboto

- Eight tabs: Instances, Clusters, Snapshots, Param Groups, Option Groups, Subnet Groups, Proxies and Global. This is the one service that lists every engine, so DocumentDB and Neptune rows are here too.
- The instance pane has Overview, Storage, Network, Perf Insights, Backups, Maintenance, Events, Logs and Tags. The cluster pane has Overview, Endpoints, Members (writer first), Backups, Maintenance, Events and Tags.
- A ⚠ count in the header means pending modifications that have not been applied yet. Maintenance also shows pending maintenance actions and certificate expiry.
- Events go back at most 14 days, newest first, 100 at most. Logs lists the database log files. **e** on a log file opens its tail in your editor.
- Snapshots are grouped from instances and clusters. Automated ones count as noise, so **a** hides them. Default parameter and option groups are noise too.
- The Overview shows a Blue/Green Deployment group when one involves this database. A finished switchover is labelled as history.
- Global lists Aurora global databases: the primary and secondary regions, sync status and any failover in progress. The cluster Endpoints section also lists custom endpoints, with their members and exclusions.
- Proxies shows endpoints, TLS and idle settings. Targets shows what the proxy fronts. Auth entries show the Secrets Manager ARN and never read the secret. Debug logging on is marked ⚠, because it logs SQL text.

## Learn more

- What is Amazon RDS: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/Welcome.html
- Aurora clusters: https://docs.aws.amazon.com/AmazonRDS/latest/AuroraUserGuide/Aurora.Overview.html
- Parameter groups: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/USER_WorkingWithParamGroups.html
- RDS Proxy: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/rds-proxy.html
- Blue/green deployments: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/blue-green-deployments.html
