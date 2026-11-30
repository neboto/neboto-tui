# Amazon Neptune

Neptune is a managed graph database. You query it with Gremlin, openCypher or SPARQL. Like Aurora, a cluster has one writer and optional readers over a shared storage volume.

## Key ideas

- **Cluster**: the shared storage volume and its endpoints, one for writes and one for reads.
- **Instance**: a compute node in the cluster, either the primary or a replica.
- **Snapshot**: a stored copy of a whole cluster.
- **Parameter group and subnet group**: engine settings, and the subnets the cluster may use.

## In neboto

- Neptune is served by the RDS API, so neboto lists it by engine from the same calls as @rds. The same cluster also appears in @rds.
- Five tabs: Clusters, Instances, Snapshots, Param Groups and Subnet Groups. The panes are the RDS ones.
- Subnet groups are not filtered: one group can serve RDS, DocumentDB and Neptune, so the list shows all of them.
- **m** charts the Neptune metrics and **t** tails the cluster's exported logs.
- Neptune Analytics graphs use a different API and are not shown.

## Learn more

- What is Amazon Neptune: https://docs.aws.amazon.com/neptune/latest/userguide/intro.html
- Architecture: https://docs.aws.amazon.com/neptune/latest/userguide/feature-overview.html
- Endpoints: https://docs.aws.amazon.com/neptune/latest/userguide/feature-overview-endpoints.html
