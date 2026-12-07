# Amazon CloudWatch

CloudWatch collects metrics and logs from your resources and lets you alarm on them. Dashboards draw them side by side. This view groups the parts you browse: alarms, log groups, dashboards, metrics and the cross-account sharing setup.

## Key ideas

- **Metric**: a time series, named by namespace, metric name and dimensions, for example AWS/EC2 CPUUtilization for one instance.
- **Alarm**: watches one metric (or a math expression) and moves between OK, ALARM and INSUFFICIENT_DATA. A composite alarm combines other alarms with a rule.
- **Log group**: a named collection of log streams, with a retention period.
- **Cross-account observability**: a monitoring account (the sink) can see telemetry that source accounts share through links.

## In neboto

- **Alarms**: metric alarms and composite alarms. **a** hides the ones in OK so the firing ones stand out. Composite children and dashboard alarm ARNs can be followed with Enter.
- **Log Groups**: streams and filters load when you open them. **t** tails the group live and **f** searches it.
- **Dashboards**: the pane shows the dashboard JSON. **m** draws the real widgets as charts in the terminal.
- **Metrics**: a metric explorer over the account's metrics (the first 3000), loaded on demand and not cached.
- **Cross-Account**: sinks (on the monitoring account) and links (on each source account). An empty tab is normal for most accounts. Their ARNs point at other accounts, so they are not jumpable.
- **Streams**: metric streams, which export metrics continuously, with their namespace filters.
- **Insights**: metric anomaly detectors and Contributor Insights rules. **Account Policies**: account-wide CloudWatch Logs policies, such as data protection.

## Learn more

- What is CloudWatch: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/WhatIsCloudWatch.html
- Alarms: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/AlarmThatSendsEmail.html
- Log groups and streams: https://docs.aws.amazon.com/AmazonCloudWatch/latest/logs/Working-with-log-groups-and-streams.html
- Cross-account observability: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch-Unified-Cross-Account.html
