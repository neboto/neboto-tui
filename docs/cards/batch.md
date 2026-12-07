# AWS Batch

Batch runs jobs for you, from a few to many thousands. You submit a job to a queue, and Batch starts the compute it needs and runs the container.

## Key ideas

- **Job definition**: the blueprint for a job (image, command, vCPU, memory, roles), versioned by revision.
- **Job queue**: where jobs wait, with a priority. It maps to one or more compute environments.
- **Compute environment**: the capacity jobs run on (EC2, Spot or Fargate), managed by Batch or by you.
- **Job**: one submitted run. It moves through SUBMITTED, RUNNABLE, STARTING, RUNNING and ends SUCCEEDED or FAILED.
- **RUNNABLE**: the job is ready but has no capacity yet. A job stuck here is the usual complaint.

## In neboto

- **Job Queues, Compute Environments, Jobs, Job Definitions**: four tabs. Jobs from every queue are loaded into one list, newest first. Each queue and status keeps up to 200 jobs, and a warning says when it is cut.
- **f** on Jobs cycles all, active, failed and succeeded. **F** narrows to one exact status.
- **Stuck queues**: worked out from what is already loaded. A compute environment that is disabled, invalid or scaled to zero vCPUs is flagged. Zero vCPUs with RUNNABLE jobs is normal for a few minutes, so that case is a **⚠** that asks you to check if it stays.
- Queue, compute environment and job ARNs can be followed with Enter.

## Learn more

- What is AWS Batch: https://docs.aws.amazon.com/batch/latest/userguide/what-is-batch.html
- Job queues: https://docs.aws.amazon.com/batch/latest/userguide/job_queues.html
- Compute environments: https://docs.aws.amazon.com/batch/latest/userguide/compute_environments.html
- Job states: https://docs.aws.amazon.com/batch/latest/userguide/job_states.html
- Job definitions: https://docs.aws.amazon.com/batch/latest/userguide/job_definitions.html
