# AWS CloudFormation

CloudFormation creates and updates AWS resources from a template. The resources made from one template form a stack, and the stack is updated or deleted as one unit.

## Key ideas

- **Stack**: the set of resources created from a template, with its parameters and outputs.
- **Stack events**: a log of every resource's progress. When an update rolls back, the failed event holds the reason.
- **Drift**: a resource was changed outside CloudFormation, so it no longer matches the template.
- **Change set**: a preview of what an update would do, before it runs.
- **StackSet**: one template rolled out to many accounts and regions.
- **Export**: an output another stack can import by name.

## In neboto

- **Stacks**: the current stacks. The pane has Overview, Resources, Outputs, Parameters, Tags, Events, Template, Drift, Changes and Policy. Events show the newest 500. **f** on Events rolls them up by progress.
- **Drift** only has results after someone ran drift detection in the console or CLI. neboto never starts it, and an empty section says "not checked", not "in sync".
- **Changes** shows existing change sets. neboto never creates or executes one.
- **StackSets**: instances and operations. **Exports**: each export with the stacks that import it.
- **Deleted**: stacks deleted in the last 90 days, newest first, with Resources, Events and Template. A resource marked retained was left behind and can be followed to the live resource.

## Learn more

- What is CloudFormation: https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/Welcome.html
- Working with stacks: https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/stacks.html
- Detecting drift: https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/using-cfn-stack-drift.html
- Change sets: https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/using-cfn-updating-stacks-changesets.html
- StackSets: https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/what-is-cfnstacksets.html
