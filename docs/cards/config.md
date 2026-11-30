# AWS Config

Config records how your resources are configured over time and checks them against rules. A rule marks each resource compliant or non-compliant. Conformance packs bundle many rules, and the remediation that goes with them, as one deployable unit.

## Key ideas

- **Configuration recorder**: the part that records resource changes. Without it Config has nothing to evaluate.
- **Rule**: a managed or custom check, run on a schedule or when a resource changes.
- **Compliance**: per resource and per rule: COMPLIANT, NON_COMPLIANT, or not applicable.
- **Conformance pack**: a set of rules deployed together, often from a template that implements a standard.

## In neboto

- **Rules**: each rule with its compliance. **a** hides the compliant ones, so what is left needs attention. The pane has Overview, Non-Compliant (the failing resources, fetched when you open it) and Parameters.
- **Conformance Packs**: each pack with its compliance.
- Config is scoped to one account and one region. For an organization-wide view see the Compliance tab under @controltower.
- Remediation is not shown or run, and neboto never starts an evaluation.

## Learn more

- What is AWS Config: https://docs.aws.amazon.com/config/latest/developerguide/WhatIsConfig.html
- Config rules: https://docs.aws.amazon.com/config/latest/developerguide/evaluate-config.html
- Conformance packs: https://docs.aws.amazon.com/config/latest/developerguide/conformance-packs.html
- Managed rules list: https://docs.aws.amazon.com/config/latest/developerguide/managed-rules-by-aws-config.html
