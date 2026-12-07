# What changed

This is neboto's own view, not an AWS service. It answers "what changed just before this started?" for the whole account, by merging several sources of change into one list, newest first.

## Key ideas

- **Control plane change**: someone or something called an API that modified a resource. CloudTrail records these.
- **Configuration change**: a recorded resource ended up configured differently. AWS Config records these, with no author.
- **Deploy**: a CloudFormation stack event, a CodePipeline run, a CodeBuild build or an ECS rollout.
- **Automatic change**: what AWS did itself, such as an Auto Scaling activity or an RDS event.

## In neboto

- **[** and **]** set the window: 15 minutes, 1 hour, 6 hours, 24 hours or 7 days. The tabs filter by source: All, IAM & Orgs, CloudTrail, Config, Deploys, and Scaling & RDS.
- **IAM & Orgs** is looked up in us-east-1, where AWS records those global services. Policy documents in the call are shown.
- **CloudTrail** reads write events only, newest 500. When that cap is hit the status line says how far back it got. Noise such as AWS service activity and role sessions is hidden by **a**.
- **Config** needs recording turned on. A source that fails shows as a warning and the others still load.
- Rows are read-only. Enter follows a resource ARN to its service.
- Scanning back past the CloudTrail cap is not built yet.

## Learn more

- CloudTrail event history: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/view-cloudtrail-events.html
- AWS Config resource history: https://docs.aws.amazon.com/config/latest/developerguide/view-manage-resource.html
- What is AWS Config: https://docs.aws.amazon.com/config/latest/developerguide/WhatIsConfig.html
