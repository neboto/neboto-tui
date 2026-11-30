# Amazon DocumentDB

DocumentDB is a managed document database that speaks the MongoDB API. Like Aurora, it separates compute from a shared storage volume, and a cluster has one writer and up to several readers.

## Key ideas

- **Cluster**: the shared storage volume and its endpoints. Applications connect to the cluster endpoint for writes and the reader endpoint for reads.
- **Instance**: a compute node in the cluster, either the primary or a replica.
- **Snapshot**: a stored copy of a whole cluster.
- **Parameter group and subnet group**: engine settings, and the subnets the cluster may use.

## In neboto

- DocumentDB is served by the RDS API, so neboto lists it by engine from the same calls as @rds. The same cluster also appears in @rds.
- Five tabs: Clusters, Instances, Snapshots, Param Groups and Subnet Groups. The panes are the RDS ones.
- Subnet groups are not filtered: one group can serve RDS, DocumentDB and Neptune, so the list shows all of them.
- **m** charts the DocumentDB metrics and **t** tails the cluster's exported logs.
- DocumentDB elastic clusters use a different API and are not shown.

## Learn more

- What is Amazon DocumentDB: https://docs.aws.amazon.com/documentdb/latest/developerguide/what-is.html
- How it works: https://docs.aws.amazon.com/documentdb/latest/developerguide/how-it-works.html
- Cluster endpoints: https://docs.aws.amazon.com/documentdb/latest/developerguide/endpoints.html
