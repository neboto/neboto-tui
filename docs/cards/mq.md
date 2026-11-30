# Amazon MQ

Amazon MQ runs ActiveMQ and RabbitMQ message brokers for you. It suits apps that already speak standard protocols such as AMQP, MQTT, STOMP or JMS, so you can move them without rewriting how they send messages.

## Key ideas

- **Broker**: a running ActiveMQ or RabbitMQ server, either single instance or a multi-node deployment.
- **Deployment mode**: a single instance, an active/standby pair (ActiveMQ), or a cluster (RabbitMQ).
- **Configuration**: the broker settings document, kept as numbered revisions and attached to brokers.
- **Pending configuration**: a revision applied to a broker that takes effect at the next maintenance window or reboot.

## In neboto

- Two tabs: **Brokers** (both engines in one list) and **Configurations**.
- A broker's state comes from its status. Running and replica are healthy, and a failed creation or a critical action is flagged.
- A configuration pane shows which brokers use it, and flags a broker running an older revision than the latest. Its document (latest revision, decoded) and revision list load when you open them.
- The Users section lists names only, for ActiveMQ with simple authentication. Users are never looked up and no password is ever read.
- **m** charts broker metrics. For an active/standby ActiveMQ broker the chart follows the first node, so it can go flat after a failover. **t** tails the general log group, or the audit one.
- **C** copies read commands only. Reboot is not offered, because it drops every client connection.

## Learn more

- What is Amazon MQ: https://docs.aws.amazon.com/amazon-mq/latest/developer-guide/welcome.html
- Broker architecture: https://docs.aws.amazon.com/amazon-mq/latest/developer-guide/amazon-mq-broker-architecture.html
- Broker configurations: https://docs.aws.amazon.com/amazon-mq/latest/developer-guide/amazon-mq-broker-configuration-parameters.html
- Monitoring with CloudWatch: https://docs.aws.amazon.com/amazon-mq/latest/developer-guide/security-logging-monitoring-cloudwatch.html
