# Amazon Bedrock

Bedrock gives API access to foundation models from several providers, plus tools around them: guardrails that filter model input and output, knowledge bases for retrieval over your own documents, and managed agents that plan and call your functions.

## Key ideas

- **Foundation model**: a model you can invoke by id, if your account has been granted access.
- **Inference profile**: a way to route requests across regions, or to track usage for a model.
- **Guardrail**: content filters, denied topics, word lists and sensitive-data rules applied to prompts and replies.
- **Knowledge base**: documents indexed in a vector store, which a model can search to ground its answers.
- **Agent**: a managed orchestration setup of a model, instructions, action groups and knowledge bases.

## In neboto

- Nine tabs: **Foundation Models**, **Inference Profiles**, **Guardrails**, **Knowledge Bases**, **Agents**, **Prompts**, **Flows**, **Custom Models** and **Imported Models**.
- Guardrails, knowledge bases and agents come from thin lists, so each section fetches its detail when you first open it. A knowledge base has Config, Vector Store, Data Sources and Ingestion sections. An agent has Action Groups, Aliases and Knowledge Bases.
- Custom Models has a pane with hyperparameters and training metrics. Prompts, Flows and Imported Models are flat details.
- **m** charts model metrics for foundation models and inference profiles.
- Each resource type loads on its own, so one denied call does not blank the rest.
- Not to be confused with AgentCore (@agentcore), which hosts your own agent code. A Bedrock Agent here is a managed configuration. Models are never invoked.

## Learn more

- What is Amazon Bedrock: https://docs.aws.amazon.com/bedrock/latest/userguide/what-is-bedrock.html
- Guardrails: https://docs.aws.amazon.com/bedrock/latest/userguide/guardrails.html
- Knowledge bases: https://docs.aws.amazon.com/bedrock/latest/userguide/kb-how-it-works.html
- Agents: https://docs.aws.amazon.com/bedrock/latest/userguide/agents.html
- Inference profiles: https://docs.aws.amazon.com/bedrock/latest/userguide/inference-profiles.html
