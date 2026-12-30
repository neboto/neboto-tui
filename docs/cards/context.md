# AWS Context

AWS Context gives AI agents a shared picture of your business. It reads your data catalogs and documents, builds a graph of what the terms mean and how they relate, and lets agents search it.

## Key ideas

- **Agent context**: one graph, and what agents query. It draws on one or more connections.
- **Connection**: a data source. It is a Glue Data Catalog, a Bedrock knowledge base, Snowflake or Databricks. RDS, Redshift and DynamoDB data arrives through Glue.
- **Ontology**: the kinds of things and relationships the graph can hold. Yours sit beside AWS's built-in ones. An induction drafts one from documents.
- **Change set**: one batch of edits to the graph, from ingestion, an import or an agent's feedback.
- **Curation policy and proposal**: the policy decides whether a change applies by itself. One held for a person becomes a proposal.

## In neboto

- Six tabs: Agent Contexts, Connections, Ontologies (with inductions), Curation (proposals and policies), Change Sets and Tasks. **⏎** on a row that names another of them, or the Glue, Bedrock, Redshift or RDS resource behind a connection, jumps to it.
- Curation lists the proposals waiting for review, the ones AWS will reject soonest first. Decided ones are in the agent context's Curation section.
- A curation policy shows the published rules, which are the ones enforced, and says when the working copy differs.
- A change lists what it adds, updates or deletes and the property names, never the values, because they are your data.
- The graph is never searched or queried: those calls return your data and are billed.
- At most 200 proposals, 200 tasks and 50 change sets of each status are read per agent context, and a load warning says when there are more.
- It is only in us-east-1, us-west-2 and eu-west-1.

## Learn more

- What is AWS Context: https://docs.aws.amazon.com/context/latest/userguide/what-is-service.html
- Connecting data sources: https://docs.aws.amazon.com/context/latest/userguide/connecting-data-sources.html
- Defining ontologies: https://docs.aws.amazon.com/context/latest/userguide/defining-ontologies.html
- Building and curating context: https://docs.aws.amazon.com/context/latest/userguide/building-and-curating-context.html
