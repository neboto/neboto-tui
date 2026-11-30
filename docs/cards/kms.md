# KMS keys

AWS Key Management Service creates and controls the encryption keys other services use to protect data. Key material never leaves KMS; services ask KMS to encrypt, decrypt or sign, and every use is logged in CloudTrail.

## Key ideas

- **Key policy**: the main access document of a key. Without it allowing IAM, IAM policies alone cannot grant access.
- **Grant**: a narrow, temporary permission, often made by an AWS service acting for you.
- **Alias**: a friendly name that points to a key and can be moved to another.
- **Rotation**: automatic yearly replacement of a customer managed key's material. Old versions stay so old data still decrypts.
- **Pending deletion**: a deleted key waits 7 to 30 days before it is really gone.

## In neboto

- The list is names (aliases) and states: Enabled, Disabled, Pending deletion, Pending import, Unavailable.
- The pane has Overview, Policy, Grants and Tags. Rotation status, the key policy, grants and tags are fetched when you open each section.
- neboto only describes keys. It never calls encrypt, decrypt or any operation that uses key material.
- The Audit service flags customer managed keys with rotation off.

## Learn more

- What is AWS KMS: https://docs.aws.amazon.com/kms/latest/developerguide/overview.html
- Key policies: https://docs.aws.amazon.com/kms/latest/developerguide/key-policies.html
- Grants: https://docs.aws.amazon.com/kms/latest/developerguide/grants.html
- Rotating keys: https://docs.aws.amazon.com/kms/latest/developerguide/rotate-keys.html
- Deleting keys: https://docs.aws.amazon.com/kms/latest/developerguide/deleting-keys.html
