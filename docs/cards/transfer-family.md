# AWS Transfer Family

Transfer Family runs managed SFTP, FTPS, FTP and AS2 servers that read and write S3 or EFS. Partners keep using their usual file transfer clients, and the files land in AWS storage.

## Key ideas

- **Server**: an endpoint that speaks one or more protocols. It can be public or inside a VPC.
- **User**: a login on a server, with a home directory and an IAM role that decides what it may reach.
- **Identity provider**: where logins are checked: service-managed users, Active Directory or a custom provider.
- **Workflow**: steps that run on each uploaded file, such as copy, tag or call a Lambda function.

## In neboto

- One list of servers. State is Online, Offline, Starting or Stopping, and a failed start or stop reads as unavailable.
- The pane has Overview, Users and Tags. Users are fetched when you open them.
- Overview shows protocols, the identity provider, endpoint type and VPC details, the security policy, the logging role and where logs go.
- **m** charts bytes and files in and out, and on-upload workflow successes and failures.

## Learn more

- What is AWS Transfer Family: https://docs.aws.amazon.com/transfer/latest/userguide/what-is-aws-transfer-family.html
- Create an SFTP server: https://docs.aws.amazon.com/transfer/latest/userguide/create-server-sftp.html
- Managing users: https://docs.aws.amazon.com/transfer/latest/userguide/create-user.html
- Security policies: https://docs.aws.amazon.com/transfer/latest/userguide/security-policies.html
