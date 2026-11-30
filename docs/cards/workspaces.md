# Amazon WorkSpaces

WorkSpaces gives people a managed virtual desktop in the cloud. Each user gets a Windows or Linux desktop they connect to from a client app or a browser.

## Key ideas

- **WorkSpace**: one user's desktop, with a root and a user volume.
- **Bundle**: the template for a WorkSpace (OS, CPU, memory, storage).
- **Directory**: the user directory a WorkSpace is registered with.
- **Running mode**: AlwaysOn bills monthly. AutoStop bills hourly and stops when idle.
- **Volume encryption**: root and user volumes can each be encrypted with a KMS key.

## In neboto

- One list of WorkSpaces, shown by bundle and directory name rather than id. The pane has Overview, Connection and Tags.
- **Overview**: state, running mode and volume sizes. Each volume shows **✓ Yes** or **✗ No** for encryption. The KMS key row can be followed with Enter.
- **Connection**: live connection state and last known user connection, fetched when you open it.
- **Tags**: fetched when you open the section.

## Learn more

- What is Amazon WorkSpaces: https://docs.aws.amazon.com/workspaces/latest/adminguide/amazon-workspaces.html
- Bundles and images: https://docs.aws.amazon.com/workspaces/latest/adminguide/amazon-workspaces-bundles.html
- Manage running mode: https://docs.aws.amazon.com/workspaces/latest/adminguide/running-mode.html
- Encrypted WorkSpaces: https://docs.aws.amazon.com/workspaces/latest/adminguide/encrypt-workspaces.html
