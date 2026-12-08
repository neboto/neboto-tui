# AWS Systems Manager

Systems Manager is a set of tools for operating your instances and applications: a parameter store, patching, remote commands, runbooks, inventory and a place to track operational issues. Instances take part through the SSM Agent.

## Key ideas

- **Parameter Store**: configuration values and secrets, stored as String, StringList or SecureString.
- **Managed node**: an instance or server running the SSM Agent that can talk to Systems Manager. Fleet Manager lists them.
- **Document**: the definition of a command, a runbook (Automation) or a policy.
- **State Manager association**: keeps a document applied to targets on a schedule.
- **Patch baseline**: the rules for which patches count as approved.
- **OpsItem**: a tracked operational issue.

## In neboto

- **Parameters**: values are hidden. **x** reveals one and **Y** copies it. They are never cached, and a parameter's history leaves out SecureString values.
- **Fleet**: managed nodes. The pane has Overview, Associations, Inventory (applications, capped at 100), Patches (missing, failed or pending reboot first) and Compliance, which names the patch or association items that make a node non-compliant. Empty inventory means it is not being gathered.
- **Patch**: compliance rollups and patch baselines. **Associations**: state, targets, recent runs and a Config section with parameters, output location and compliance severity. Documents add a Versions section (status, review, sharing, history) and maintenance windows an Upcoming one.
- **Run Command**, **Automation**, **Maint Windows**: history and definitions. Instance IDs are searchable, and every target is its own row you can jump from.
- **OpsItems**: the newest 200, with resolved and closed ones hidden by **a**. **Sessions**: Session Manager sessions, active and the latest 100 past ones.
- neboto never runs a command or an automation. **s** on an instance opens a Session Manager session to connect. **C** only copies the CLI command.

## Learn more

- What is Systems Manager: https://docs.aws.amazon.com/systems-manager/latest/userguide/what-is-systems-manager.html
- Parameter Store: https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-parameter-store.html
- Patch Manager: https://docs.aws.amazon.com/systems-manager/latest/userguide/patch-manager.html
- State Manager: https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-state.html
- Session Manager: https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager.html
