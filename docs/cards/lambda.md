# AWS Lambda

Lambda runs your code in response to events, without servers for you to manage. You upload a function and AWS runs it when something triggers it, and bills for the time it runs.

## Key ideas

- **Function**: your code plus its runtime, memory, timeout and IAM execution role.
- **Trigger**: what invokes the function. Polling sources (SQS, Kinesis, DynamoDB streams) use event source mappings. Push sources (EventBridge, S3, API Gateway) invoke it directly.
- **Concurrency**: how many copies run at once. Reserved concurrency sets a cap, provisioned keeps copies warm.
- **Layer**: shared code or libraries packaged separately and attached to functions.
- **Capacity provider**: the VPC, instance types and scaling limits for EC2 instances that Lambda manages. Published versions of a function can run there instead of on Lambda's shared fleet (Lambda Managed Instances).
- **Destination and DLQ**: where a failed or finished asynchronous invocation is sent.

## In neboto

- **Functions**: the pane has Overview, Code, Triggers, Environment, Tags, Optimizer and Access. Overview shows concurrency, the account's limits, async settings and the dead-letter queue.
- **Triggers**: event source mappings with their state and last result, plus EventBridge rules that target the function. Other push sources (S3, SNS, API Gateway) have no reverse lookup, so they are not listed.
- **Environment**: variables are shown as set (long values are cut), so do not keep secrets there.
- **Code**: fetched on first view. Container-image functions have no zip.
- **Access**: function URLs and whether they are public, and who may invoke the function or one of its aliases.
- **d** (any section): download a version or alias. Extract it (with its layers, if it has any), open the handler in $EDITOR, or keep the .zip.
- **Layers**: each layer with its versions, which functions use it, and which accounts it is shared with. **d** downloads a version.
- **Capacity Providers**: each provider's network, instance types, scaling and logs, and which function versions run on it. A function's Overview shows the provider set on $LATEST.

## Learn more

- What is Lambda: https://docs.aws.amazon.com/lambda/latest/dg/welcome.html
- Event source mappings: https://docs.aws.amazon.com/lambda/latest/dg/invocation-eventsourcemapping.html
- Concurrency controls: https://docs.aws.amazon.com/lambda/latest/dg/configuration-concurrency.html
- Layers: https://docs.aws.amazon.com/lambda/latest/dg/chapter-layers.html
- Lambda Managed Instances: https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances.html
- Asynchronous invocation: https://docs.aws.amazon.com/lambda/latest/dg/invocation-async.html
