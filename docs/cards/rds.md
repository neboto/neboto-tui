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
- **Retained automated backup**: the automated backups of a database deleted with "retain backups" on. They're the only way to restore it, until their retention runs out.
- **Event subscription**: sends RDS events (failover, backup, maintenance and others) about chosen sources to an SNS topic.

## In neboto

- Nine tabs: Instances, Clusters, Snapshots, Param Groups, Option Groups, Subnet Groups, Proxies, Global and Subscriptions. This is the one service that lists every engine, so DocumentDB and Neptune rows are here too.
- The instance pane has Overview, Storage, Network, Perf Insights, Backups, Maintenance, Events, Logs, Recommendations and Tags. The cluster pane has Overview, Endpoints, Members (writer first), Backups, Maintenance, Events, Integrations, Recommendations and Tags.
- Recommendations lists RDS's active and pending recommendations for that database, most severe first, with the reason, the fix and its impact.
- A ⚠ count in the header means pending modifications that have not been applied yet. Maintenance also shows pending maintenance actions and certificate expiry.
- Events go back at most 14 days, newest first, 100 at most. Logs lists the database log files. **e** on a log file opens its tail in your editor.
- Snapshots are grouped from instances and clusters. Automated ones count as noise, so **a** hides them. The tab also lists retained automated backups (grey **retained**, with their restore window) and backups replicated here from another region. A live database's own backups are on its Backups section, which also says where they replicate to.
- Subscriptions shows each event subscription's SNS topic (⏎ opens it), sources and categories. Red means it can't deliver: the topic was deleted, or RDS isn't allowed to publish to it. Default parameter and option groups are noise too.
- The Overview shows a Blue/Green Deployment group when one involves this database. A finished switchover is labelled as history.
- Global lists Aurora global databases: the primary and secondary regions, sync status and any failover in progress. The cluster Endpoints section also lists custom endpoints, with their members and exclusions.
- Proxies shows endpoints, TLS and idle settings. Targets shows what the proxy fronts. Auth entries show the Secrets Manager ARN and never read the secret. Debug logging on is marked ⚠, because it logs SQL text.

## Learn more

- What is Amazon RDS: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/Welcome.html
- Aurora clusters: https://docs.aws.amazon.com/AmazonRDS/latest/AuroraUserGuide/Aurora.Overview.html
- Parameter groups: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/USER_WorkingWithParamGroups.html
- RDS Proxy: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/rds-proxy.html
- Blue/green deployments: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/blue-green-deployments.html
- Retaining automated backups: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/USER_WorkingWithAutomatedBackups.Retaining.html
- Event subscriptions: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/USER_Events.Subscribing.html
- Recommendations: https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/monitoring-recommendations.html
