# Amazon SQS and SNS

SQS is a message queue: producers put messages in, consumers pull them out and delete them when done. SNS is a pub/sub topic: one published message is pushed to every subscriber, which are often SQS queues, Lambda functions or email addresses.

## Key ideas

- **Visibility timeout**: how long a received message is hidden from other consumers. If it is not deleted in time, it reappears.
- **Dead-letter queue (DLQ)**: where a message goes after it has been received too many times. The redrive policy sets the limit.
- **FIFO**: queues and topics that keep order and drop duplicates, at lower throughput.
- **Subscription**: a topic delivering to an endpoint. It stays pending until the endpoint confirms it.
- **Access policy**: a resource policy that says who may send to a queue or publish to a topic.

## In neboto

- **Queues** (1) and **Topics** (2) are the two tabs.
- A queue pane has Attributes, Redrive, Permissions and Tags. A topic pane has Overview, Subscriptions, Permissions and Tags.
- Subscriptions are fetched when you open that section. Pending ones have no real subscription ARN, so they show as pending.
- Neither queues nor topics have a lifecycle state, so rows carry no state dot.
- **m** charts queue or topic metrics from CloudWatch. Messages are never received, sent or published: a message you receive can change what other consumers see.

## Learn more

- What is Amazon SQS: https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/welcome.html
- Visibility timeout: https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-visibility-timeout.html
- Dead-letter queues: https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-dead-letter-queues.html
- What is Amazon SNS: https://docs.aws.amazon.com/sns/latest/dg/welcome.html
