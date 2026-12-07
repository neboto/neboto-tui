# Amazon Redshift

Redshift is a managed data warehouse for analytical SQL on large datasets. You can run a provisioned cluster of nodes, or Redshift Serverless, which scales compute for you.

## Key ideas

- **Cluster**: a leader node plus compute nodes, sized by node type and count.
- **Serverless**: a namespace holds the data (database, users, keys) and a workgroup holds the compute (capacity in RPUs, network).
- **Snapshot**: a backup. Automated ones follow the retention period, manual ones stay until deleted.
- **IAM roles on the cluster**: let queries reach S3 and other services, for example for COPY and Spectrum.
- **Pause and resume**: a provisioned cluster can be paused to stop compute charges.

## In neboto

- Three tabs: Clusters, Serverless and Snapshots. The three lists load separately, so one failing does not hide the others.
- Cluster panes have Overview, Network, Config, Logging, Parameters, Schedules, Limits, Endpoints and Tags. The middle five load when you open them: audit logging (off is marked with a red cross), non-default parameters, scheduled pause, resume and resize plus the snapshot schedule, usage limits, and managed VPC endpoints with cross-account grants. Serverless panes have Overview, Namespace and Network. A serverless row joins the workgroup with its namespace.
- The state shows the full cluster status: paused counts as Stopped, resizing and modifying as Pending, and hardware failure or an incompatible setting as Unavailable.
- Red crosses and warnings mark things like missing encryption, public access and absent log exports.
- Snapshots covers both kinds. Automated ones count as noise, so **a** hides them. VPC, subnet, security group, KMS and IAM role rows jump to those resources.
- **m** charts CPU, disk, connections and health for a cluster, and RPU capacity and queries for a workgroup.

## Learn more

- What is Amazon Redshift: https://docs.aws.amazon.com/redshift/latest/mgmt/welcome.html
- Clusters and nodes: https://docs.aws.amazon.com/redshift/latest/mgmt/working-with-clusters.html
- Redshift Serverless: https://docs.aws.amazon.com/redshift/latest/mgmt/serverless-whatis.html
- Snapshots: https://docs.aws.amazon.com/redshift/latest/mgmt/working-with-snapshots.html
