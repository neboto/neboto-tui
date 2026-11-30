# Amazon MSK

Managed Streaming for Apache Kafka runs Kafka clusters for you. You pick provisioned brokers or a serverless cluster, and AWS handles the servers, patching and replacement of failed brokers. Your producers and consumers use ordinary Kafka clients.

## Key ideas

- **Broker**: a Kafka server. A provisioned cluster has a set number of them, spread across subnets.
- **Serverless cluster**: capacity scales for you. It always uses IAM authentication.
- **Authentication**: IAM, SASL/SCRAM, TLS client certificates or unauthenticated, set per cluster.
- **Cluster configuration**: the server properties applied to the brokers, kept as numbered revisions.
- **Open monitoring**: Prometheus metrics exposed from the brokers.

## In neboto

- One list of clusters, provisioned and serverless together, with Overview, Networking, Brokers, Monitoring, Config and Tags sections.
- **Config** prints the applied server properties. A cluster using the defaults says so and nothing is fetched.
- **Brokers** shows each broker's IP, network interface, subnet, instance type, Kafka version and endpoints. Serverless clusters have no brokers.
- Subnet and security group ids in Networking are jumpable.
- **m** charts cluster and broker metrics, such as bytes in and out and disk used.
- Topics and messages are never read.

## Learn more

- What is Amazon MSK: https://docs.aws.amazon.com/msk/latest/developerguide/what-is-msk.html
- MSK Serverless: https://docs.aws.amazon.com/msk/latest/developerguide/serverless.html
- Authentication and authorization: https://docs.aws.amazon.com/msk/latest/developerguide/kafka_apis_iam.html
- Monitoring a cluster: https://docs.aws.amazon.com/msk/latest/developerguide/monitoring.html
