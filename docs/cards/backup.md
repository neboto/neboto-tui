# AWS Backup

AWS Backup is one place to schedule and keep backups for many services: EBS, RDS, DynamoDB, EFS, S3 and more. You describe the schedule and retention once, then say which resources it covers.

## Key ideas

- **Backup vault**: a container for recovery points, with its own encryption key and access policy.
- **Recovery point**: one stored backup of one resource. You restore from it.
- **Backup plan**: rules (schedule, retention, target vault, lifecycle) that decide when backups run.
- **Resource selection**: which resources a plan covers, by ARN or by tag.
- **Vault lock**: makes a vault write-once, so recovery points cannot be removed early.

## In neboto

- Four tabs: Vaults, Plans, Protected and Jobs. Jobs show only the last 7 days.
- A vault pane has Overview, Recovery Points (fetched when you open it) and Tags. The Locked row says whether vault lock is on.
- A plan pane has Rules and Selections, both fetched when you open them, and Tags.
- Protected lists resources that have a recovery point. Jobs shows backup jobs with their state.
- Vaults and plans have no lifecycle state of their own.

## Learn more

- What is AWS Backup: https://docs.aws.amazon.com/aws-backup/latest/devguide/whatisbackup.html
- Backup plans: https://docs.aws.amazon.com/aws-backup/latest/devguide/about-backup-plans.html
- Backup vaults: https://docs.aws.amazon.com/aws-backup/latest/devguide/vaults.html
- Vault Lock: https://docs.aws.amazon.com/aws-backup/latest/devguide/vault-lock.html
