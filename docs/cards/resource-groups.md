# AWS Resource Groups

A resource group is a saved collection of resources that you treat as a unit. Membership comes from a query, usually a set of tags, or from a CloudFormation stack. Other tools, such as Systems Manager, can then act on a group.

## Key ideas

- **Tag-based group**: resources that match tag keys and values, in the resource types and regions you pick.
- **Stack-based group**: the resources of one CloudFormation stack.
- **Query**: the saved rule that decides who is in the group.
- **Group membership**: always computed from the query, so it changes as tags change.

## In neboto

- The list shows your groups by name. Each pane has Overview, Query, Resources and Tags. The query and the member resources are fetched when you open those sections.
- Descriptions come with the details, since the list call does not return them.
- neboto reads groups only. It never creates, edits or deletes one.

## Learn more

- What is Resource Groups: https://docs.aws.amazon.com/ARG/latest/userguide/resource-groups.html
- Query-based groups: https://docs.aws.amazon.com/ARG/latest/userguide/gettingstarted-query.html
