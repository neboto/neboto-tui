# Amazon FSx

FSx runs fully managed file systems for four engines: Windows File Server, Lustre, NetApp ONTAP and OpenZFS. You pick the engine that matches the protocol and features your workload needs.

## Key ideas

- **File system**: the managed server, with its capacity, throughput and network placement.
- **Volume**: a logical share inside an ONTAP or OpenZFS file system. FSx for Windows and Lustre have none.
- **Backup**: a point-in-time copy of a file system or volume, taken by schedule or by hand.
- **Engines differ**: capacity, metrics and settings are named differently for each engine.

## In neboto

- Two tabs: File Systems and Volumes. Volumes have their own list, search and pane.
- The file system pane has Overview, Volumes, Backups, Network, Configuration and Tags. Volumes and Backups are fetched when you open them.
- The volume pane has Overview, Live (a current snapshot) and Tags.
- **m** charts the CloudWatch metrics for that engine. neboto asks CloudWatch which metrics the file system really publishes and shows only those. On ONTAP and OpenZFS, the Volumes section charts a single volume.
- Utilisation gets a warning or red prefix when it runs high.

## Learn more

- What is Amazon FSx: https://docs.aws.amazon.com/fsx/latest/WindowsGuide/what-is.html
- FSx for Lustre: https://docs.aws.amazon.com/fsx/latest/LustreGuide/what-is.html
- FSx for NetApp ONTAP: https://docs.aws.amazon.com/fsx/latest/ONTAPGuide/what-is-fsx-ontap.html
- FSx for OpenZFS: https://docs.aws.amazon.com/fsx/latest/OpenZFSGuide/what-is-fsx.html
