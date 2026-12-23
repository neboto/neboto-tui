# Amazon WorkSpaces

WorkSpaces gives people a managed virtual desktop in the cloud. Each user gets a Windows or Linux desktop they connect to from a client app or a browser.

## Key ideas

- **WorkSpace**: one user's desktop, with a root and a user volume.
- **Bundle**: the template for a WorkSpace (OS, CPU, memory, storage).
- **Directory**: the user directory a WorkSpace is registered with. Its settings decide who can connect, from which devices and IP ranges.
- **Pool**: non-persistent desktops handed out per session.
- **IP access group**: an allow-list of source ranges for a directory.
- **Running mode**: AlwaysOn bills monthly. AutoStop bills hourly and stops when idle.
- **Volume encryption**: root and user volumes can each be encrypted with a KMS key.

## In neboto

- Six tabs: WorkSpaces, Directories, Pools, Images (custom images and your own bundles), IP Groups and Aliases. Rows that name another of them jump to it with Enter.
- **WorkSpace**: Overview shows why it's unhealthy, its protocols and OS, the volumes and their encryption, and any standby WorkSpace in another Region. Connection, Snapshots and Tags are fetched when you open them.
- **Directory**: which devices may connect, the IP access groups and their rules (**none** means any address can connect), SAML and certificate auth, self-service permissions and client settings.
- **Pool**: capacity and timeouts, and live sessions when you open Sessions.
- **Image**: the bundles built on it and the accounts it's shared with.

## Learn more

- What is Amazon WorkSpaces: https://docs.aws.amazon.com/workspaces/latest/adminguide/amazon-workspaces.html
- Bundles and images: https://docs.aws.amazon.com/workspaces/latest/adminguide/amazon-workspaces-bundles.html
- Manage running mode: https://docs.aws.amazon.com/workspaces/latest/adminguide/running-mode.html
- Encrypted WorkSpaces: https://docs.aws.amazon.com/workspaces/latest/adminguide/encrypt-workspaces.html
