# AWS developer tools

These services cover a code-to-production path. CodeCommit hosts git repositories, CodeBuild compiles and tests, CodePipeline wires stages together, CodeDeploy rolls builds out, and CodeArtifact stores packages.

## Key ideas

- **Repository**: a CodeCommit git repo, with branches, commits and pull requests.
- **Build project**: how CodeBuild runs a build, mostly a buildspec file plus an environment.
- **Pipeline**: a series of stages (source, build, deploy) whose actions run in order. Each run is an execution.
- **Deployment group**: the set of targets CodeDeploy updates, with the application it deploys.
- **Package repository**: a CodeArtifact repository, which can pull from upstream repositories.

## In neboto

- Seven tabs: **Repositories** (1), **Build Projects** (2), **Pipelines** (3), **Deployments** (4, CodeDeploy groups), **Artifacts** (5, CodeArtifact repositories), **Executions** (6, pipeline runs) and **Pull Requests** (7).
- CodeCommit has no git log call. Commits are walked from a branch tip one at a time, so the list is capped and says when it is cut. Pressing Enter on a branch walks that branch.
- Pull Requests lists open ones only, within caps that warn when they bite. Recently closed pull requests for a repo load when you open that repo's section. Its Changes section builds a diff on demand, and **e** opens it as a patch.
- A build project's buildspec is read from its source repo when you open that section. **t** tails a build's logs.
- A deployment group's **Lifecycle** section shows the newest deployment's targets, failed ones first, with each lifecycle event and the script output behind a failure. **Revisions** lists the application's registered bundles.
- Each service loads on its own. If one fails, a warning is shown and the rest still load.
- Nothing is started, retried, approved or merged.

## Learn more

- What is AWS CodeCommit: https://docs.aws.amazon.com/codecommit/latest/userguide/welcome.html
- What is AWS CodeBuild: https://docs.aws.amazon.com/codebuild/latest/userguide/welcome.html
- What is AWS CodePipeline: https://docs.aws.amazon.com/codepipeline/latest/userguide/welcome.html
- What is CodeDeploy: https://docs.aws.amazon.com/codedeploy/latest/userguide/welcome.html
- What is CodeArtifact: https://docs.aws.amazon.com/codeartifact/latest/ug/welcome.html
