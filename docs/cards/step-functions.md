# AWS Step Functions

Step Functions coordinates work as a state machine: a workflow of steps that call AWS services or your code, with retries, branching and error handling built in.

## Key ideas

- **State machine**: the workflow, defined in Amazon States Language.
- **Standard and Express**: Standard runs up to a year and keeps its history. Express is for short, high-volume runs and keeps none.
- **Execution**: one run of a state machine, with an input, an output and a status.
- **History**: the ordered events of one execution, showing which state failed and why.

## In neboto

- **State Machines**: Overview, Definition, Executions and Tags.
- **Executions**: recent runs shown as their own list across all machines, newest first. They are loaded for Standard machines only, up to 25 per machine, for the first 100 machines, and a warning says when machines are skipped. **f** cycles All, Running and Failed.
- **Execution pane**: Overview (status, duration, error and cause), Input, Output and History. Input and Output are fetched on first view. History keeps the newest 1000 events so the failure is not cut off.
- **e** opens the raw input or output, since they can be large. A payload stored in S3 is flagged.

## Learn more

- What is Step Functions: https://docs.aws.amazon.com/step-functions/latest/dg/welcome.html
- State machine structure: https://docs.aws.amazon.com/step-functions/latest/dg/statemachine-structure.html
- Standard and Express workflows: https://docs.aws.amazon.com/step-functions/latest/dg/choosing-workflow-type.html
- Viewing execution history: https://docs.aws.amazon.com/step-functions/latest/dg/concepts-view-execution-details.html
