# Amazon EKS

Elastic Kubernetes Service runs the Kubernetes control plane for you. You add worker capacity (managed node groups, Fargate or self-managed nodes) and manage workloads with Kubernetes tools.

## Key ideas

- **Cluster**: the managed control plane, tied to a VPC, subnets and an IAM role.
- **Managed node group**: EC2 workers that EKS creates and updates for you.
- **Fargate profile**: rules that send matching pods to serverless capacity.
- **Add-on**: operational software EKS installs and updates, such as CoreDNS or the VPC CNI.
- **Access entry**: maps an IAM principal to Kubernetes permissions.
- **Insight**: a check EKS runs, for example whether a cluster is ready for a version upgrade.

## In neboto

- One list of clusters. The pane has Overview, Networking, Compute, Fargate, Add-ons, Access, Insights and Tags.
- **Add-ons**: **⚠** shows a newer version is available. **✗** marks a DEGRADED add-on.
- **Insights**: PASSING, **⚠** WARNING or **✗** ERROR. Upgrade readiness is the one to read before a version bump.
- neboto reads the AWS API only. Pods, nodes and other Kubernetes objects are deliberately not shown, because that would need the cluster API server.
- **t** tails the cluster control plane log group.

## Learn more

- What is Amazon EKS: https://docs.aws.amazon.com/eks/latest/userguide/what-is-eks.html
- Managed node groups: https://docs.aws.amazon.com/eks/latest/userguide/managed-node-groups.html
- Amazon EKS add-ons: https://docs.aws.amazon.com/eks/latest/userguide/eks-add-ons.html
- Access entries: https://docs.aws.amazon.com/eks/latest/userguide/access-entries.html
- Cluster insights: https://docs.aws.amazon.com/eks/latest/userguide/cluster-insights.html
