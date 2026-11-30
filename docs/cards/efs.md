# Amazon EFS

Elastic File System is a shared NFS file system that grows and shrinks on its own. Many instances, containers or Lambda functions can mount the same file system at once, across availability zones.

## Key ideas

- **Mount target**: a network endpoint in one subnet. Clients reach the file system through it, so a file system without one is unreachable.
- **Performance and throughput mode**: how the file system trades latency, IOPS and bandwidth, and whether throughput is elastic, provisioned or bursting.
- **Storage classes and lifecycle**: Standard, Infrequent Access and Archive, with lifecycle rules that move files between them after a period of no access.
- **Access point**: an entry point that forces a user identity and a root directory.
- **One Zone**: a file system kept in a single availability zone, at lower cost.

## In neboto

- One list of file systems. The pane has Overview, Mount Targets, Access Points and Tags.
- Overview shows size split by storage class, the lifecycle rules, and whether it is encrypted. A red cross marks a file system that is not encrypted.
- Mount Targets and Access Points are fetched when you open them. An empty mount target list says the file system is unreachable until one exists.
- Subnet and ENI rows jump to the matching resource.

## Learn more

- What is Amazon EFS: https://docs.aws.amazon.com/efs/latest/ug/whatisefs.html
- Storage lifecycle: https://docs.aws.amazon.com/efs/latest/ug/lifecycle-management-efs.html
- Performance and throughput: https://docs.aws.amazon.com/efs/latest/ug/performance.html
- Access points: https://docs.aws.amazon.com/efs/latest/ug/efs-access-points.html
