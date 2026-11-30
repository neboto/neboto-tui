# AWS DataSync

DataSync copies data between storage systems: on-premises NFS and SMB shares, S3, EFS, FSx and other clouds. It handles scheduling, verification and retries, and runs the transfer through an agent or directly between AWS services.

## Key ideas

- **Location**: a source or destination, such as an S3 bucket, an EFS file system or an NFS share.
- **Task**: a copy job from one location to another, with options, filters and an optional schedule.
- **Task execution**: one run of a task.
- **Agent**: a VM or EC2 instance that connects DataSync to storage you run yourself.

## In neboto

- Three tabs: Tasks, Locations and Agents.
- A task pane has Overview, Executions, Options and Tags. The Overview shows source and destination, which Enter jumps to, and the last execution. Executions covers the latest 30 runs, newest first. Options lists transfer options and every include and exclude pattern.
- A schedule that DataSync itself turned off after repeated failures shows as a red cross on the task Overview, while the task stays available. A schedule you turned off shows a warning.
- A location pane has Overview, Configuration, Tasks and Tags. The type comes from the URI scheme. Credentials are shown as Secrets Manager references and never read.
- An agent pane shows status, last connection and its network endpoint.
- **m** charts bytes and files for a task and **t** tails its log group. If a task details call failed, the Overview says it is showing the list entry only.

## Learn more

- What is AWS DataSync: https://docs.aws.amazon.com/datasync/latest/userguide/what-is-datasync.html
- Tasks and executions: https://docs.aws.amazon.com/datasync/latest/userguide/working-with-tasks.html
- Locations: https://docs.aws.amazon.com/datasync/latest/userguide/working-with-locations.html
- Agents: https://docs.aws.amazon.com/datasync/latest/userguide/working-with-agents.html
