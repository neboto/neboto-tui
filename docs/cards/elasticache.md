# Amazon ElastiCache

ElastiCache runs managed in-memory caches: Valkey, Redis OSS and Memcached. Applications use it to keep hot data close and cut load on a database.

## Key ideas

- **Replication group**: a Valkey or Redis OSS cache with a primary and replicas, possibly split into shards (cluster mode).
- **Cache cluster**: a standalone Memcached cache or a single Redis node.
- **Serverless cache**: no nodes to size. AWS scales it within the usage limits you set (data storage and ECPU per second).
- **Node type**: the instance size, which sets memory and network.
- **Multi-AZ and automatic failover**: replicas in other zones that take over if the primary fails.
- **Encryption**: at rest, and in transit with TLS. An AUTH token adds a password.

## In neboto

- Six tabs: Caches, Backups, Users, Subnet Groups, Parameter Groups and Global Datastores (keys 1 to 6).
- Caches is the list, where each row is one logical cache: a replication group, a standalone cache cluster or a serverless cache. Serverless rows say serverless beside the engine.
- The pane has Overview, Nodes, Network, Updates, Events and Tags. Updates (pending service updates), Events (the last 14 days) and Tags are fetched when you open them.
- Overview shows status, engine, node type, the primary and reader endpoints, whether cluster mode is on, and Multi-AZ and failover.
- It also shows the security basics: encryption at rest, encryption in transit and whether an AUTH token is set, with a red cross where off. The AUTH token value is never read. Snapshot retention and the maintenance window are shown as well.
- **m** charts engine, memory and connection metrics for the primary node.
- A serverless cache has Overview, Network, Snapshots and Tags. Overview shows its endpoints, usage limits, encryption and user group, and warns when it is public. Snapshots and Events are fetched when you open them.
- Backups lists node-based and serverless snapshots together, and each row jumps back to its cache.
- Users lists RBAC users and user groups. A user shows its access string split into keys, commands and channels, how many passwords it has (never the passwords), and warns on no password or full access. A group shows its users and the caches it is attached to.
- Subnet Groups show the VPC and subnets with zones, and which caches use the group. Parameter Groups list only the parameters changed from the default, fetched when you open them.
- Global Datastores show each member region, which is primary, and its status.

## Learn more

- What is Amazon ElastiCache: https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/WhatIs.html
- Replication groups: https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/Replication.html
- Encryption in transit: https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/in-transit-encryption.html
- Choosing a node size: https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/CacheNodes.SelectSize.html
