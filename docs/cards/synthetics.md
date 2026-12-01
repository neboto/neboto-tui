# CloudWatch Synthetics

CloudWatch Synthetics runs canaries: small scripts that call your endpoints or click through your site on a schedule, the way a customer would. A failing canary tells you something is broken before your users do.

## Key ideas

- **Canary**: a Node.js or Python script that runs on a schedule in a Lambda function Synthetics manages for you.
- **Run**: one execution of the canary. It passes or fails, and keeps screenshots, logs and HAR files in S3.
- **Runtime**: the Synthetics library and browser version the script runs on. Old runtimes are deprecated and stop getting updates.
- **Blueprint**: a ready-made script type, such as a heartbeat monitor, API canary or broken-link checker.

## In neboto

- One list of canaries. A scheduled canary whose last run failed shows as **failing**, so a broken one stands out without opening it.
- The Overview shows the last run and a preview of recent runs with their pass rate. **Runs** lists the newest 100.
- **Configuration** shows the schedule, runtime, code location, Lambda function, execution role, artifact bucket and network. The function, role, VPC, subnets and security groups jump with ⏎.
- **m** charts success, duration, HTTP response counts, and runs where the canary itself failed to execute. **t** tails the canary's Lambda log group.
- The script, its environment variables and the run artifacts in S3 are never read.
- **C** copies read commands, plus start or stop for the schedule.

## Learn more

- Synthetic monitoring (canaries): https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Synthetics_Canaries.html
- Canary runtime versions: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Synthetics_Canaries_Library.html
- Canary blueprints: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Synthetics_Canaries_Blueprints.html
- Canary metrics: https://docs.aws.amazon.com/AmazonCloudWatch/latest/monitoring/CloudWatch_Synthetics_Canaries_metrics.html
