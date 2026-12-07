# AWS Budgets

Budgets tracks cost, usage, reservation or savings plan figures against a limit you set, and notifies people when actual or forecast spend crosses a threshold. It watches and warns. Only a budget action, if you set one, can respond automatically.

## Key ideas

- **Budget**: a limit over a period, optionally narrowed by filters such as service, tag or account.
- **Actual and forecasted**: spend so far, and where the trend says it will end up.
- **Notification**: a threshold on actual or forecast spend, with subscribers (email or SNS).
- **Budget action**: an optional automated response when a threshold is crossed.

## In neboto

- One list of budgets, from the account's global Budgets API (us-east-1).
- The row dot is worked out locally. Red means actual spend has reached the limit, yellow means the forecast will, and green is otherwise.
- A pane has Overview, Filters, Notifications and Tags. Filters flatten the AND, OR and NOT tree into rows. Notifications and tags load when you open them, and notifications show the threshold, whether it is on actual or forecast, its state and its subscribers.
- Budget actions are not read, and nothing here changes a budget.
- No metrics are charted for budgets.

## Learn more

- AWS Budgets: https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-managing-costs.html
- Creating a budget: https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-create.html
- Budget notifications: https://docs.aws.amazon.com/cost-management/latest/userguide/budgets-controls.html
