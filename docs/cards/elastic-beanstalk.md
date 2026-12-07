# AWS Elastic Beanstalk

Elastic Beanstalk deploys and runs web apps and workers for you. You upload your code and it creates and manages the load balancer, instances and scaling around it.

## Key ideas

- **Application**: a logical container for versions and environments.
- **Application version**: one uploaded build of your code, kept as a source bundle in S3 or an image.
- **Environment**: a running copy of an application version with its own resources and URL.
- **Environment tier**: Web server environments serve requests. Worker environments read from an SQS queue.
- **Cluster Mode**: containers run on an EKS cluster that Beanstalk creates. Environments on the same subnets share that cluster.

## In neboto

- **Environments**: Overview, Health, Events, Configuration, Resources and Tags. Health, Events, Configuration and Resources are fetched when you open them. Health also lists each instance's health, causes and load (enhanced health reporting only) and any pending managed platform updates with their window. Cluster Mode environments show their EKS cluster, which Enter jumps to.
- **Applications**: Overview, Environments, Versions and Tags.
- **Versions**: newest first, up to a cap, with a warning when cut. The Source section shows where the bundle or image comes from.
- Terminated environments are left out.

## Learn more

- What is Elastic Beanstalk: https://docs.aws.amazon.com/elasticbeanstalk/latest/dg/Welcome.html
- Environments: https://docs.aws.amazon.com/elasticbeanstalk/latest/dg/concepts.html
- Application versions: https://docs.aws.amazon.com/elasticbeanstalk/latest/dg/applications-versions.html
- Environment tiers: https://docs.aws.amazon.com/elasticbeanstalk/latest/dg/concepts-webserver.html
