# AWS Lambda

Lambda runs your code in response to events, without servers for you to manage. You upload a function and AWS runs it when something triggers it, and bills for the time it runs.

## Key ideas

- **Function**: your code plus its runtime, memory, timeout and IAM execution role.
- **Trigger**: what invokes the function. Polling sources (SQS, Kinesis, DynamoDB streams) use event source mappings. Push sources (EventBridge, S3, API Gateway) invoke it directly.
- **Concurrency**: how many copies run at once. Reserved concurrency sets a cap, provisioned keeps copies warm.
- **Layer**: shared code or libraries packaged separately and attached to functions.
- **Destination and DLQ**: where a failed or finished asynchronous invocation is sent.

## In neboto

- **Functions**: the pane has Overview, Code, Triggers, Environment, Tags and Optimizer. Overview shows concurrency, async settings and the dead-letter queue.
- **Triggers**: event source mappings with their state and last result, plus EventBridge rules that target the function. Other push sources (S3, SNS, API Gateway) have no reverse lookup, so they are not listed.
- **Environment**: variables are shown as set (long values are cut), so do not keep secrets there.
- **Code**: fetched on first view. Container-image functions have no zip.
- **d** (any section): download a version or alias. Extract it (with its layers, if it has any), open the handler in $EDITOR, or keep the .zip.
- **Layers**: each layer with its versions and which functions use it. **d** downloads a version.

## Learn more

- What is Lambda: https://docs.aws.amazon.com/lambda/latest/dg/welcome.html
- Event source mappings: https://docs.aws.amazon.com/lambda/latest/dg/invocation-eventsourcemapping.html
- Concurrency controls: https://docs.aws.amazon.com/lambda/latest/dg/configuration-concurrency.html
- Layers: https://docs.aws.amazon.com/lambda/latest/dg/chapter-layers.html
- Asynchronous invocation: https://docs.aws.amazon.com/lambda/latest/dg/invocation-async.html
