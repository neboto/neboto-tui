# Service Quotas

Service Quotas shows the limits AWS puts on your account, such as how many VPCs you can have in a region or how many concurrent Lambda executions. Many can be raised on request. A quota is per service, and most are per region.

## Key ideas

- **Applied value**: the limit that is in force in this account and region now.
- **Default value**: what AWS gives every new account. An applied value above it means an increase was granted.
- **Adjustable**: whether you can ask for an increase. Some limits are fixed.
- **Service code**: the short name of the service a quota belongs to, such as ec2 or lambda.

## In neboto

- The list shows the quotas of one service at a time, because the API needs a service code. **t** steps through a short list of common services and **c** opens a picker for any of them. Each service is cached, so switching back is quick.
- A row shows the applied value, and the pane shows the default, whether it is adjustable and **raised above default** when it is.
- Quotas are shown in the region you are in. This view lists limits: it does not show how much of a limit you have used, and it never files an increase request.

## Learn more

- What is Service Quotas: https://docs.aws.amazon.com/servicequotas/latest/userguide/intro.html
- Requesting an increase: https://docs.aws.amazon.com/servicequotas/latest/userguide/request-quota-increase.html
- Quotas and CloudWatch alarms: https://docs.aws.amazon.com/servicequotas/latest/userguide/configure-cloudwatch.html
