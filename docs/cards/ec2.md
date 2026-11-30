# Amazon EC2

Elastic Compute Cloud gives you virtual servers (instances) and the storage and network pieces around them. Most of what you see on these tabs is the plumbing that an instance is built from or attached to.

## Key ideas

- **Instance**: a running virtual server, started from an AMI at an instance type. It is billed while it runs.
- **AMI**: an image an instance starts from. A snapshot of the root disk plus launch settings.
- **EBS volume and snapshot**: a volume is a network disk attached to one instance. A snapshot is a point-in-time copy kept in S3-backed storage.
- **Network interface (ENI)**: a virtual network card with private IPs, security groups and a subnet. Many AWS services create ENIs in your VPC.
- **Elastic IP**: a fixed public IPv4 address you own until you release it. An unattached one still costs money.
- **Launch template**: a saved set of launch settings that Auto Scaling and the console reuse.

## In neboto

- **Instances**: one row per instance. The pane covers Overview, Security (IMDS settings; **⚠** when IMDSv1 is still allowed), Networking, Load Balancing, Storage, User Data, Console and Tags. Load Balancing has no reverse API, so it checks the target groups in the same VPC, up to a cap. User Data is decoded (and gunzipped when needed). Console is the system log from GetConsoleOutput; it can be empty for minutes after a boot.
- **Security Groups**: pressing i on that tab opens its own card.
- **EBS Volumes, AMIs, Snapshots, Launch Templates**: your own only, not public or shared ones. Snapshots flag fast snapshot restore, which bills per AZ-hour.
- **Network Interfaces**: search covers every private IP, so you can find whose address it is. Requester id tells you what made a managed ENI.
- **Elastic IPs**: an unassociated address shows a yellow dot, since it bills while idle.

## Learn more

- What is Amazon EC2: https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/concepts.html
- Amazon Machine Images: https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/AMIs.html
- Amazon EBS volumes: https://docs.aws.amazon.com/ebs/latest/userguide/ebs-volumes.html
- Elastic network interfaces: https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/using-eni.html
- Instance metadata and IMDSv2: https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/configuring-instance-metadata-service.html
