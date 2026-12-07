# Secrets Manager

Secrets Manager stores credentials such as database passwords and API keys, encrypts them with KMS, and can rotate them on a schedule with a Lambda function. Applications fetch the value at run time instead of keeping it in code.

## Key ideas

- **Secret**: a named, versioned value, usually a string or JSON.
- **Rotation**: a schedule on which a Lambda function creates a new value and updates the service that uses it.
- **Replica**: a copy of a secret in another region.
- **Resource policy**: who may read the secret, in addition to IAM.
- **Version stage**: labels such as AWSCURRENT and AWSPREVIOUS that mark which version is live.

## In neboto

- The list and pane show metadata only: rotation, replication and tags. A secret's value is never fetched while browsing.
- The value is read only when you press **x** (open it in your editor) or **Y** (copy it). It is not stored in the app, put in a row, or written to a message or log.
- The row state reads "rotation enabled" or "rotation disabled".
- Replication is fetched when you open that section.
- This card is Secrets Manager only. Parameter Store is a different service, @ssm.

## Learn more

- What is Secrets Manager: https://docs.aws.amazon.com/secretsmanager/latest/userguide/intro.html
- Rotating secrets: https://docs.aws.amazon.com/secretsmanager/latest/userguide/rotating-secrets.html
- Replicating secrets: https://docs.aws.amazon.com/secretsmanager/latest/userguide/replicate-secrets.html
- Authentication and access control: https://docs.aws.amazon.com/secretsmanager/latest/userguide/auth-and-access.html
