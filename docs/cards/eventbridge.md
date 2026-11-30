# Amazon EventBridge

EventBridge routes events between AWS services, your own apps and SaaS partners. Events arrive on a bus, rules match them by pattern, and matching events go to targets. It also runs scheduled invocations and point-to-point pipes.

## Key ideas

- **Event bus**: the channel events are sent to. Every account has a default bus; you can add custom ones.
- **Rule**: an event pattern or a schedule, plus up to a handful of targets to invoke when it matches.
- **Archive and replay**: an archive stores events from a bus, and a replay sends them through again.
- **Scheduler**: one-time or recurring invocations, separate from rules.
- **Pipe**: connects one source to one target, with optional filtering and enrichment in between.

## In neboto

- Six tabs: **Rules**, **Event Buses**, **Archives**, **Replays**, **Schedules** and **Pipes**.
- An event bus pane shows Overview, Permissions (its resource policy, pretty-printed) and Tags.
- A schedule's expression is not in the list call, so its pane reads it when you open it. A pipe's source, enrichment and target are in the list; filters, role, logging and tags load when you open its sections.
- Archives and replays show source ARNs you can jump through.
- Schedules and Pipes load separately from rules. If you lack permission for one, the rest still loads and a warning is shown.

## Learn more

- What is Amazon EventBridge: https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-what-is.html
- Event buses: https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-event-bus.html
- EventBridge rules: https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-rules.html
- EventBridge Scheduler: https://docs.aws.amazon.com/scheduler/latest/UserGuide/what-is-scheduler.html
- EventBridge Pipes: https://docs.aws.amazon.com/eventbridge/latest/userguide/eb-pipes.html
