# Amazon Bedrock AgentCore

AgentCore is a platform for hosting AI agents that you build yourself. It runs your agent container, gives it tools through a gateway, keeps its memory and handles identity, with policy and evaluation around it. It is separate from Bedrock's own Agents feature.

## Key ideas

- **Runtime**: your agent packaged as a container, with versions and endpoints.
- **Gateway**: exposes tools (Lambda functions, APIs) to agents, with its own auth and targets.
- **Memory**: stored events and extracted records about what an agent has seen, kept by strategies.
- **Workload identity**: the identity an agent runs as. Credential providers hold OAuth2 or API key access to outside services.
- **Harness**: a loop AWS runs for you, from a model, a prompt, tools and memory, instead of your own container.

## In neboto

- Ten tabs: **Runtimes**, **Gateways**, **Memory**, **Identity**, **Tools**, **Policy**, **Evaluation**, **Registry**, **Harness** and **Payments**. Several group more than one kind of resource.
- Lists are thin, so each pane fetches its detail when you open a section. A runtime has Artifact, Network, Auth, Env, Endpoints and Versions. A gateway has Targets, Rules, Security and Interceptors.
- A runtime's container image jumps to its ECR repository. **t** tails runtime, gateway and memory logs, which are empty if observability was never enabled.
- **o** on a memory store browses actors, sessions and events. **m** charts usage metrics.
- Policy, Evaluation, Registry, Harness and Payments are newer. A denied call there is normal and raises no warning.
- Credentials are references only. A provider's secret shows as a Secrets Manager ARN and is never resolved. A dataset's presigned download link is never shown.
- The runtime Agent Card is fetched only when you press **x**, because it reaches the running container and can cold-start it, which is billed.
- Payments never calls the APIs that return spendable material, such as instrument balances and payment tokens.

## Learn more

- What is Amazon Bedrock AgentCore: https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/what-is-bedrock-agentcore.html
- AgentCore Runtime: https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/agents-tools-runtime.html
- AgentCore Gateway: https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/gateway.html
- AgentCore Memory: https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/memory.html
- AgentCore Identity: https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/identity.html
