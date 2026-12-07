# Amazon EC2 Auto Scaling

Auto Scaling keeps a group of EC2 instances at the size you ask for. It replaces unhealthy instances and adds or removes them as demand changes.

## Key ideas

- **Auto Scaling group**: the set of instances, with minimum, desired and maximum sizes, spread over subnets.
- **Launch template**: says what each new instance looks like (AMI, type, security groups). Older groups may use a launch configuration instead.
- **Scaling policy**: a rule that changes the desired size, for example to hold average CPU at a target.
- **Lifecycle hook**: pauses an instance as it launches or terminates so something can act on it.
- **Warm pool**: pre-initialised instances kept ready so scale-out is faster.

## In neboto

- One list of groups. The pane has Capacity, Instances, Activities, Tags, Optimizer, Lifecycle and Scaling.
- **Activities**: the recent scaling history, fetched when you open it. The place to look when a group will not grow or keeps replacing instances.
- **Lifecycle**: hooks and the warm pool. A group with no warm pool reads as "No warm pool", not as an error.
- **Scaling**: why capacity changes. Scaling policies (target value and metric, or steps) with the CloudWatch alarms that fire them, scheduled actions, the latest instance refreshes with percent complete, and SNS notifications. Alarm rows can be followed with Enter.
- Instance ids in the Instances table can be followed with Enter.

## Learn more

- What is Amazon EC2 Auto Scaling: https://docs.aws.amazon.com/autoscaling/ec2/userguide/what-is-amazon-ec2-auto-scaling.html
- Auto Scaling groups: https://docs.aws.amazon.com/autoscaling/ec2/userguide/auto-scaling-groups.html
- Lifecycle hooks: https://docs.aws.amazon.com/autoscaling/ec2/userguide/lifecycle-hooks.html
- Warm pools: https://docs.aws.amazon.com/autoscaling/ec2/userguide/ec2-auto-scaling-warm-pools.html
