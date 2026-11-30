# AWS X-Ray

X-Ray traces requests as they pass through your application's services, so you can see where time goes and where errors start. It samples requests, records each hop as a segment, and joins them into traces and a service map.

## Key ideas

- **Trace**: one request followed end to end, made of segments.
- **Segment**: the work one service did, with its subsegments for downstream calls.
- **Service map**: the services as nodes and their calls as edges, with fault, error and latency numbers.
- **Sampling rule**: decides how many requests are traced, by a fixed rate and a per-second reservoir.
- **Group**: a saved trace filter.

## In neboto

- Every tab covers a time window of 5 minutes, 15 minutes, 1 hour or 6 hours. **[** and **]** change it. 6 hours is the most the service map accepts.
- **Service Map**: one row per node, worst first, with the fault or error percentage as its state and p50, p90 and p99 latency. Upstream and downstream nodes are listed. A node that is a Lambda function, table, bucket, state machine, topic or cluster has a row you can jump from.
- **Traces**: the first 500 summaries in the window, newest first. The state is fault, error, throttled or ok, so **F** is the faults filter. The pane has Overview, Root Cause and Segments (fetched when you open it). **e** opens the raw trace.
- **Groups & Sampling**: groups, then sampling rules in priority order. A rule with rate 0 and no reservoir says "samples nothing".
- An empty map or trace list usually means nothing was traced in the window. Spans sent to CloudWatch Application Signals or Transaction Search do not show up here.

## Learn more

- What is X-Ray: https://docs.aws.amazon.com/xray/latest/devguide/aws-xray.html
- Concepts: https://docs.aws.amazon.com/xray/latest/devguide/xray-concepts.html
- Service map: https://docs.aws.amazon.com/xray/latest/devguide/xray-console-servicemap.html
- Sampling rules: https://docs.aws.amazon.com/xray/latest/devguide/xray-console-sampling.html
