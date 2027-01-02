# Amazon Kinesis

Kinesis moves streaming data. Data Streams hold records for consumers to read, in order, within each shard. Data Firehose takes records from a source and delivers them to a destination such as S3, Redshift or OpenSearch, with no consumer code to run.

## Key ideas

- **Shard**: a unit of stream capacity. Records with the same partition key go to the same shard.
- **Consumer**: an app that reads a stream. Enhanced fan-out gives each consumer its own throughput.
- **Delivery stream**: a Firehose pipeline from a source to a destination.
- **Buffering**: Firehose batches records by size or time before delivering them.
- **Data freshness**: the age of the oldest record not yet delivered. A rising value means delivery is falling behind.

## In neboto

- Two tabs: **Data Streams** and **Firehose**.
- A data stream pane shows Overview, Consumers and Tags.
- A Firehose pane has Overview, Destination, Processing and Tags. It shows the source, the destination, any data format conversion, dynamic partitioning, the S3 backup and the Lambda transforms. The failure reason shows when the stream is in a failed state.
- ARNs for the source, destination bucket and transform Lambda are jumpable.
- A stream that delivers to Snowflake shows when support ends: AWS retires that destination on December 15, 2027. **@audit** lists every such stream in the region.
- **t** tails the Firehose error log group. **m** charts delivery metrics, including data freshness.
- Records are never read from a stream.

## Learn more

- Kinesis Data Streams: https://docs.aws.amazon.com/streams/latest/dev/introduction.html
- Kinesis Data Streams terminology: https://docs.aws.amazon.com/streams/latest/dev/key-concepts.html
- What is Amazon Data Firehose: https://docs.aws.amazon.com/firehose/latest/dev/what-is-this-service.html
- Firehose CloudWatch metrics: https://docs.aws.amazon.com/firehose/latest/dev/monitoring-with-cloudwatch-metrics.html
