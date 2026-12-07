# Amazon OpenSearch Service

OpenSearch Service runs managed OpenSearch (and legacy Elasticsearch) domains for search and log analytics. A domain is a cluster of data nodes, and optionally dedicated master nodes.

## Key ideas

- **Domain**: one managed cluster, with its endpoint, nodes and storage.
- **Data nodes and dedicated masters**: data nodes hold the shards. Dedicated masters only manage cluster state, which keeps large domains stable.
- **Zone awareness**: spreads nodes and replicas over two or three availability zones.
- **Access policy and VPC**: who may call the domain, and whether it sits in your VPC or on a public endpoint.
- **Auto-Tune**: AWS adjusts some settings based on load.

## In neboto

- One list of domains. The pane has Overview, Cluster, Network, Security and Tags. Tags are fetched when you open them.
- Overview shows the engine version, status, endpoint, Auto-Tune, the snapshot hour and whether a change is in progress.
- Cluster shows data node type and count, zone awareness, Multi-AZ with Standby, dedicated master settings and tiered storage.
- Features that are off show a red cross.
- **m** charts the domain's CloudWatch metrics.
- OpenSearch Serverless collections are not listed here.

## Learn more

- What is Amazon OpenSearch Service: https://docs.aws.amazon.com/opensearch-service/latest/developerguide/what-is.html
- Domains and nodes: https://docs.aws.amazon.com/opensearch-service/latest/developerguide/createupdatedomains.html
- Dedicated master nodes: https://docs.aws.amazon.com/opensearch-service/latest/developerguide/managedomains-dedicatedmasternodes.html
- Fine-grained access control: https://docs.aws.amazon.com/opensearch-service/latest/developerguide/fgac.html
