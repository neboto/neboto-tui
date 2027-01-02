# SERVICES.md — per-service notes

**Read the section for a service before editing `src/aws/services/<svc>.rs`.**
This file holds the non-obvious bits: API quirks, things that were tried and
broke, caps and their reasons, and which rows other code keys on. The code is
the reference for *what* each service renders — sub-tab lists, section names and
field sets are all in the service file and shift more often than this document
does. What's here is the part you cannot recover by reading the code.

Split out of `CLAUDE.md` (which was 2,077 lines, 55% of it this material) so it
loads when you're working on a service rather than in every session. The
architecture, the split-pane and lazy-section mechanics, the row conventions and
the cross-cutting gotchas stayed there — start with `CLAUDE.md`, come here for
the service you're touching.

> Descriptive counts in this file are the least reliable thing in it. Three in
> the `CLAUDE.md` original had drifted 25–170% before anyone noticed. Verify
> against the tree rather than quoting a number from here.

---

- **Audit** (`@audit`, `src/audit.rs` — **not** a service file; #124, ADR
  0006) — virtual: no client, no cache, nothing in `build_services`
  (`ServiceType::is_virtual`). `load_service_resources` short-circuits it and
  runs every check over the warm caches (`App::run_audit`, the `@all` walk).
  **`r` loads the missing sources**: `load_audit_sources` spawns
  `headless::list_all` for each uncached `audit::SOURCES` service, and the
  results come back as `Event::AuditSourceLoaded`, written **to the cache only**
  (never `resources`, and `loading` stays false). The audit re-runs as each one
  lands; checks in flight say `loading…`. Already-cached sources are left
  alone, since `r` in that service reloads it. `audit_generation` (bumped
  beside the LazyStore replacement on profile, region and role switches)
  drops late results, so the old account's rows can't be cached under the new
  one. Checks are pure fns over list-time
  data, plus **`AuditFacts`** (#206, `src/audit/facts.rs` — the only audit
  code that calls AWS). Once the last source list lands, `r` fetches them
  (`start_audit_facts`, `Event::AuditFactsLoaded`, same generation guard,
  dropped with the loads on a switch): account facts once each, and capped
  per-resource reads (`MAX_PER_KIND`, `CONCURRENCY` in flight) whose targets
  `FactTargets::from_input` picks **from the cached lists** — so the facts
  wait for the lists and never the other way round. With every source warm,
  `r` re-reads only the facts. A check with `facts: true` is a "press r"
  coverage row until they're in. A failed call is a `Gap` and becomes a
  `not checked — no permission for <action>` note (per-resource gaps grouped
  by note), never a status-bar warning; a target with no result (past the
  cap, or cached after the facts) is its own note. KMS rotation results also
  seed `lazy.kms_rotation`, so the key's Details pane doesn't re-ask. The
  account-level S3 block is OR'd per setting with each bucket's: fully
  covered drops the bucket finding to low. **Before adding a check**, confirm
  its field is filled at *list* time, or add a fact: S3
  `policy_status_public` is still lazy (the field exists but is `None` in
  the cache). **`GetLoginProfile` answers "no console password" with
  NoSuchEntity**, so a fixture-less demo user reads as having one — the demo
  has a catch-all NoSuchEntity fixture for that. Account checks read the IAM Account sub-tab's
  synthetic `IamAccountSettings` row (summary keys `AccountMFAEnabled` /
  `AccountAccessKeysPresent`), so **renaming those summary keys silently kills
  them**. Security groups are deduped across `@ec2` and `@vpc` by group id.
  RDS cluster members are skipped for encryption (reported once on the
  cluster). S3 other-region stubs and unreadable public-access blocks become
  "not checked" notes, never findings: an unknown posture isn't an open one.
  **Access Analyzer in an organization** (#227): the external-access
  analyzer is usually an *organization* analyzer in the management or
  delegated-admin account, and `ListAnalyzers` in a member account doesn't
  list it. So "no analyzer" is a finding only in a standalone account
  (`DescribeOrganization` → `AWSOrganizationsNotInUseException`); in an org
  it's a "not checked" note — it used to be a Low finding that failed
  `neboto audit`'s default `--fail-on low` in every member account. An
  inactive *local* analyzer is still a finding anywhere. RDS snapshot sharing
  facts are keyed `instance:<id>` / `cluster:<id>` (`rds_snapshot_key`): the
  two kinds can share an identifier.
  **`iam-oidc-trust-open`** (#436, `src/audit/oidc_trust.rs`, also feeds the
  IAM role pane's Trust Policy summary): parses `IamRole.trust_policy_raw`
  (list-time, no calls). Per Allow + `sts:AssumeRoleWithWebIdentity` +
  non-SAML Federated principal, a statement is restricted only by a
  `StringEquals`/`StringEqualsIgnoreCase`/`StringLike` (optionally
  `ForAnyValue:`) condition on an accepted claim with no wildcard-only value
  (`*`, `repo:*`). `...IfExists`, `ForAllValues:` and negated operators never
  count. Accepted claims come from IAM's identity-provider-controls page
  (`id_roles_providers_oidc_secure-by-default.html`): `aud` for Cognito,
  Pulumi, Vercel, sandboxes.cloud; GitHub `sub` or `job_workflow_ref`;
  `sts:RoleSessionName` for Azure Sentinel; `sub` for the rest listed there;
  for any provider not on the page, any claim except `aud`/`oaud`/`azp`/`iss`.
  Update the `PROVIDERS` table when AWS adds one. `sts:RoleAuthorizedByIdp`
  is shown in the pane but deliberately **not** counted as a restriction.
  Row ids are `check:resource-id` (unique per finding, stable across `r`); the
  list's second column is `list_note` via `resource_list::id_cell`. `⏎` jumps
  through `jump_to_cached_resource` (list row, or the pane's `Resource ID`
  row); `l` reads the finding. `neboto audit` loads `audit::SOURCES` (EC2,
  RDS, S3, EKS, IAM, KMS, API Portal, Kinesis; `@vpc` is skipped as a duplicate), then the facts, and exits 3 on a finding
  at or above `--fail-on`. A failed load prints a stderr warning and turns into
  "not checked" rows. **API Portal** (#369) reads the warm inventory only:
  `MANAGED_ORPHANED` items are skipped (a last-known snapshot of an API the
  caller isn't authorized for), and an empty inventory is not a finding
  (discovery is off; the Discovery tab says so). Inventory ids contain spaces
  (`<signature> <ARN>`), which `⏎`'s jump handles.
  **Aborts**: `r`'s source loads and facts fetch keep their `AbortHandle`s in
  `App.audit_tasks`, and `drop_audit_loads` aborts them on a switch. The
  generation alone only drops their results, while the tasks kept calling AWS
  with the old account's credentials (#226).

- **SSM** (`@ssm`, `ssm.rs`) — sub-tabs Parameters/Documents/Fleet/Patch/
  **Associations** (5)/**Run Command** (6)/**Automation** (7)/**Maint
  Windows** (8)/**OpsItems** (9)/**Sessions** (0 — the tenth-tab key, like
  VPC's DHCP), error-tolerant per type. **Patch is a grouped tab**
  (pipe filter: compliance rollups + **patch baselines**). The eleven load
  phases stream **concurrently** (`futures::join!` on one task, atomic
  counters — no spawns), so the current sub-tab never waits behind another
  type's pagination; batch order interleaves, which is invisible because
  every SSM view type-filters. **OpsItems** (`DescribeOpsItems`, capped
  `MAX_OPS_ITEMS=200`; resolved/closed are `is_noise()`, open reads
  yellow): Overview / **Detail** (lazy `GetOpsItem` — description,
  operational data with the `/aws/resources` blob parsed into jumpable
  "Resource" ARN rows via `extract_resource_arns`, related OpsItems, SNS
  notifications; `/aws/dedup` skipped). **Sessions** (`DescribeSessions` —
  the API demands a state filter, so Active + History are two legs of one
  phase, history capped `MAX_SESSION_HISTORY=100`): flat `details()`
  (complete as flat); the "Target" row jumps to the **Fleet** tab (covers
  both `i-` and `mi-` targets, unlike the generic `i-`→EC2 arm). Commands/associations/automations put their
  **instance ids + target values in `search_text()`** ("which commands ran
  on i-…" is a plain fuzzy search), and every multi-value target renders
  **one row per value** (`push_ssm_target_rows`) so each id is individually
  Enter-jumpable — a comma-joined value only ever resolves to its first
  token. Parameter values are
  opt-in reveal `x`/copy `Y`, **never cached**; history omits `SecureString`
  values. **Associations** (State Manager, `ListAssociations`): split pane
  Overview / Targets / Executions / Tags — Executions + Tags share one lazy
  `fetch_ssm_assoc_detail` (`lazy.ssm_assoc_details` keyed by association id,
  capped `MAX_ASSOC_EXECUTIONS=20`); a Failed run status reads red. The
  **Fleet** pane is a 4-section split, one lazy fetch per section dispatched
  by `trigger_ssm_fleet_section_load`: Overview (eager) / **Associations**
  (`DescribeInstanceAssociationsStatus` — per-association status, error code,
  last run) / **Inventory** (`ListInventoryEntries` — **no fluent paginator**,
  hand-rolled token loop; `AWS:Application` sorted by name, capped
  `MAX_INVENTORY_APPS=100` with the true total, plus best-effort
  `AWS:InstanceDetailedInformation` CPU/OS rows; empty ⇒ "inventory not
  gathering" hint) / **Patches** (`DescribeInstancePatchStates` rollup +
  `DescribeInstancePatches` filtered **client-side** to actionable states
  (missing/failed/pending-reboot — the server-side State filter's value
  format is unreliable), failed-first, capped `MAX_INSTANCE_PATCH_ROWS=100`;
  no patch state ⇒ "never patched" hint). **Compliance** (5th Fleet section, lazy `fetch_instance_compliance`):
  `ListResourceComplianceSummaries` filtered by `ResourceId` (per-type rollup;
  a failure there is recorded as "unavailable", never as "no data") +
  `ListComplianceItems` (`ResourceTypes=ManagedInstance`, **no server-side
  status filter** — its key set is undocumented, so items are filtered to
  `NON_COMPLIANT` client-side, up to 20 pages read, listed capped at
  `MAX_COMPLIANCE_ITEMS=100`, worst severity first). An `Association`-type
  item renders an `  Association ID` row so the existing jump works.
  New sections are appended so earlier digit keys stay put: association
  **Config** (5th; lazy `DescribeAssociation` — parameters verbatim, a
  `{{ssm:…}}` / `{{resolve:…}}` reference stays text and is never resolved),
  document **Versions** (4th; `DescribeDocument` + `ListDocumentVersions` +
  `DescribeDocumentPermission` with `Share`, which only answers for documents
  you own — `InvalidDocument` and siblings mean "no sharing info", any other
  failure renders "Sharing unknown"), maintenance window **Upcoming** (5th;
  `DescribeMaintenanceWindowSchedule`, ISO-string times, capped 10).
  Association
  **Run Command** (`ListCommands`, newest first, capped `MAX_COMMANDS=100`):
  Overview (targets, progress counts, output S3 (jumpable) + CW log group,
  parameters) / **Invocations** (lazy `ListCommandInvocations` with
  `details=true` — per-instance status + per-plugin exit code and inline
  output snippet, char-boundary-truncated to 400). **Automation**
  (`DescribeAutomationExecutions`, capped `MAX_AUTOMATION_EXECUTIONS=100`):
  Overview (status, current step, failure message, executed-by, targets,
  outputs) / **Steps** (lazy `DescribeAutomationStepExecutions` — per-step
  action, status, duration, failure). **Maintenance Windows**
  (`DescribeMaintenanceWindows`; disabled reads gray/Stopped): Overview /
  Targets / Tasks (priority order) / History — the three lazy sections share
  one `fetch_maint_window_detail` (`lazy.ssm_mw_details` keyed by
  window id; history capped `MAX_MW_EXECUTIONS=10`). **Patch Baselines**
  (`DescribePatchBaselines`, on the grouped Patch tab): AWS-provided
  (`AWS-*`) are `is_noise()`; **`id()` is the bare `pb-…` `short_id`** while
  `baseline_id` keeps the full ARN AWS-provided baselines need for the lazy
  `GetPatchBaseline` Rules fetch (approval rules, global filters,
  approved/rejected lists, patch groups, sources) — bare-vs-ARN is why the
  Fleet pane's "Baseline" row jump resolves. Association
  ids are UUIDs (no prefix), so cross-tab jumps are label-keyed via
  `ssm_row_jump_target` ("Association ID" → Associations tab, "Document" →
  Documents tab from any SSM pane incl. commands/automations, "Parent
  Execution" → Automation tab, and a Patch-compliance row's "Instance ID" →
  Fleet — the
  drill from red compliance row to the actual missing-patch list). The same
  fn also routes what the generic classifier can't: a Fleet node's own `i-`
  "Instance ID" → EC2 (the generic arm's self-jump filter drops it, since the
  node's `id()` *is* the instance id), and bare names — the node's "IAM
  Role", a command's "Log Group", a maintenance-window "Task" document
  (ARN tasks fall through), a related "OpsItem", a parameter's bare-UUID
  "KMS Key". **`mi-` hybrid node** ids (`hybrid_node_id`: `mi-` + 17 hex;
  no EC2 instance behind them) → Fleet from **any** service via the generic
  `resource_jump_target` arm, beside `i-`→EC2. `s` opens the SSM
  session modal on an EC2/Fleet instance (shell/port-forward/remote-host); ECS
  Exec is `s` on an ECS task — all share the tiered `spawn_aws_session` launcher
  (tmux window → new OS window → suspend-TUI inline; clipboard fallback when
  `aws` isn't on PATH). A new window gets neboto's `AWS_*` env as an
  `export …;` prefix on its command, **minus every credential**
  (`is_secret_aws_var`: the key id, `*SECRET*`, `AWS_*_TOKEN`), because that
  command reaches shell history, `ps -E` and scrollback (#120). So a session
  running on static env keys (and no named profile) skips the window tiers
  and runs inline, where the child inherits them unwritten. Config
  `session_launch` (#146, `src/session_launch.rs`) overrides the tiers:
  `inline` always suspends the TUI; `window` always opens a window, and on
  static keys hands them over through a `tempfile` (0600, re-asserted before
  the write) holding `export` lines — the command is
  `. <file> && rm -f <file> && { … }`, so only the path is in it. The
  `TempPath` sits in `App.session_handover_files` and is dropped (deleting the
  file) after `HANDOVER_TTL` by the tick, the backstop for a window that never
  ran its command. In `window` mode a failed tmux spawn falls through to the
  terminal-window tier, then inline with a status note; `auto` keeps the old
  "report tmux failure, stop" behaviour. Rejected: any mode that writes keys
  into the command (#143's rule is not switchable). Not ours to fix:
  `session-manager-plugin` gets the session `TokenValue` as an argv entry, so
  it is in `ps` while the session runs.
- **Lambda** — Config/Code/**Triggers**/Environment/Tags(+Optimizer). Two lazy
  sections: **Code** (`GetFunction`; container-image functions report "no
  zip to download") and **Triggers**, which covers both trigger shapes. Poll-based sources
  (SQS/Kinesis/DynamoDB/Kafka/MQ) come from `ListEventSourceMappings`
  (`lazy.lambda_esms` keyed by function ARN) — per mapping: jumpable source
  ARN, ✓/✗/⚠ status + non-routine transition reason, last processing result
  (errors read red), batch/window/position/retries/bisect, on-failure
  destination, filter patterns. EventBridge rules (a push invoker) are a
  second group in the same section, fed by `fetch_lambda_eventbridge_rules`
  (`lazy.lambda_eb_rules`, also keyed by function ARN): rather than an
  account-wide `ListRules` + `ListTargetsByRule` scan, it calls
  `ListRuleNamesByTarget(target_arn=<function arn>)` per event bus (server-side
  filtered, cheap) then `DescribeRule` per match (capped
  `MAX_LAMBDA_EB_RULES=25`) — each rule's ARN row is the jump anchor back to
  the EventBridge Rules sub-tab. The two lazy fetches share one on-enter hook,
  `App::trigger_lambda_triggers_load`. Other push invokers (API Gateway, S3,
  SNS) still have no reverse lookup — API Gateway has no "find routes by
  backend ARN" API, so that direction would need the same account-wide scan
  this rejects for EventBridge; the empty-state hint says so.
  **Overview section — Concurrency + Async Invocation.** The dead-letter queue
  arrives on `ListFunctions` (`FunctionConfiguration::dead_letter_config`), so
  it is an eager field and renders even while the rest is loading. Everything
  else is one lazy fetch (`fetch_lambda_concurrency`,
  `lazy.lambda_concurrency` keyed by function ARN) bundling three calls that
  answer one question between them — "why is this throttling and where do
  failed events go": `GetFunctionConcurrency` (reserved),
  `ListProvisionedConcurrencyConfigs` (per alias/version), and
  `GetFunctionEventInvokeConfig` (on-success/on-failure destinations, retry
  attempts, max event age). Each call is **individually** best-effort and
  pushes to `LambdaConcurrency::warnings` on failure rather than failing the
  whole section — the three are independent and a denial on one shouldn't
  blank the other two. Three renderings are deliberate: reserved `Some(0)` is
  a `⚠ every invocation is throttled` row, not "unset" (it is a kill switch,
  and `None` — sharing the account pool — is the actual unset state); a
  `ResourceNotFound` from `GetFunctionEventInvokeConfig` is the *default*
  state for a function that never had one, so it is swallowed silently rather
  than warned, and the retry/age rows then show Lambda's own defaults (2,
  6 hours) explicitly suffixed `(default)`; and when there is neither a DLQ
  nor an on-failure destination the section says so in a dim annotation row,
  because "events are dropped after the last retry" is the answer to the
  ticket and is otherwise invisible. The provisioned-concurrency qualifier is
  recovered from the tail of the returned `function_arn` — the list item
  carries no separate field for it.
  **Tags only exist on `GetFunction`** — `ListFunctions` returns none, so
  `LambdaFunction.tags` is empty at list time and the real tags live on
  `LambdaCodeInfo.tags` (the lazy Code fetch). Three consumers ride that one
  fetch: the Tags section (its own on-enter hook is the code load), the
  ownership ribbon (a Lambda-specific fallback in `render_ownership_ribbon`
  reads the loaded code info), and drill-in (the Config hook is
  `trigger_lambda_overview_enter` = concurrency + code load, so the ribbon
  appears without visiting Code/Tags first). Don't "simplify" the Config
  hook back to concurrency-only — that reintroduces the invisible-ownership
  bug this fixed.
  **Layers tab (`2`, #102).** `ListLayers` runs as a second phase of the
  list load, so `LambdaLayer` rows are one per *layer* (the response carries
  its latest version) — one row per version would bury the list for a layer
  published 40 times. A function-phase failure is held back and becomes fatal
  only if the layer phase fails too (else it's a `ResourceLoadWarning`, so
  the Layers tab still streams). **Versions** is the one lazy section
  (`ListLayerVersions`, `lazy.lambda_layer_versions` keyed by the
  unversioned layer ARN), walked to the last page — a cut would hide exactly
  the old versions functions are still pinned to. **Used By** is eager and
  costs nothing: no AWS API lists a layer's consumers, so it filters the
  loaded functions' `layers` (version ARNs, split by
  `split_layer_version_arn`) — the VPC-subnets sibling pattern — and says it
  is limited to this region + account. `ListLayers` only returns the
  caller's own layers, so on the function pane a `  Layer N` row jumps to
  the Layers tab **only when the layer ARN's account is the function's**
  (`function_layer_row_target`); AWS-managed / vendor layers get a dim
  "external layer" note instead, and `arn_jump_target` declines `layer:`
  ARNs so they can't fall through to a "function named layer" jump.
  **Sharing** (`GetLayerVersionPolicy`, `lazy.lambda_layer_sharing`) is a
  section of its own, not rows in Versions, because permissions are per
  version: one call each, newest `MAX_LAYER_SHARING_VERSIONS` only, and the
  rest are said to be unchecked.
  **Capacity Providers tab (`3`, #483).** Lambda Managed Instances:
  functions on EC2 instances Lambda runs in your VPC. `ListCapacityProviders`
  is a third phase of the list load. A refusal is **silent**, unlike the
  Layers phase, because most accounts have no providers and an older read
  policy denies the call; the tab's empty state names the permission instead.
  A call that got no answer (throttled, 5xx, timeout: `is_unanswered`) and a
  list cut short after some rows do warn, or the tab would read as "none". No `GetCapacityProvider`: it returns
  the same `CapacityProvider` type.
  - **Functions** (`ListFunctionVersionsByCapacityProvider`,
    `lazy.lambda_capacity_provider_functions`, provider-ARN-keyed, shared with
    the Overview's `Runs` count) answers with function *versions*, up to 100
    per provider, so the section groups them under one jumpable `Function`
    row each (`LAMBDA_CAPACITY_PROVIDER_ROW_FUNCTION`, label-keyed).
    `$LATEST.PUBLISHED` is a real version here, special to managed instances.
  - The function pane's rows are headed `Managed Instances ($LATEST)`:
    `ListFunctions` describes `$LATEST`, and only published versions run on
    the instances, so an older version can be on another provider.
  - `arn_jump_target` handles `capacity-provider:` before the function arm,
    which would look for a function named "capacity-provider".
  - The SDK doc comment on `PerExecutionEnvironmentMaxConcurrency` says
    environments per instance. The developer guide (and the field's name) say
    invocations per execution environment; the pane follows the guide.
  - `Log Group` falls back to the documented default,
    `/aws/lambda/capacity-provider/<name>`. The console link is the list page:
    AWS documents no per-provider URL.
  - Not read: tags (`ListTags` per provider) and the min/max execution
    environments per version (`GetFunctionScalingConfig`).
  **Access section (#397)** — one lazy bundle (`fetch_lambda_access`,
  `lazy.lambda_access`, ARN-keyed), each call best-effort: function URLs
  (`ListFunctionUrlConfigs` — the unqualified URL plus one per alias; auth
  `NONE` is public **only if** the policy of the function or alias the URL is
  on grants `lambda:InvokeFunctionUrl` to everyone; Lambda answers 403
  without it, so `LambdaAccess::url_exposure` joins the two, here and on
  the Overview, which shares the hook for that reason), the resource
  policies (`GetPolicy` for the function, then `ListAliases` and one
  `GetPolicy` per alias, up to `MAX_ALIAS_POLICIES` — an alias's policy is
  its own, and an event source is often granted only `live`, so reading just
  the function's used to say "only the function's own account can invoke
  it" about functions S3 and EventBridge could. A published version can have
  one too; those aren't read. `ResourceNotFound` = none, shown
  pretty-printed, with a `⚠` when a statement allows `*` with no Condition —
  the URL's own `FunctionUrlAuthType` grant has a Condition so it isn't
  double-flagged), runtime update mode, recursive-loop guard and
  code signing (`GetFunctionCodeSigningConfig` + `GetCodeSigningConfig`).
  Appended last so existing section digits don't move.
  **Account limits** (`GetAccountSettings`, `lazy.lambda_account`) are the
  Region's, not a function's, so they sit under one constant key and load
  once however many functions you open.
  - **`d` download menu** (`lambda_download_menu.rs`, either pane, any
    section): a version line (`$LATEST`, then aliases by name, then
    published versions newest first — `ListAliases` +
    `ListVersionsByFunction`, `lazy.lambda_qualifiers`; either list failing
    alone keeps the other, and `$LATEST` works before or without them) over
    Extract / Extract and open / Save .zip. Each download re-runs
    `GetFunction` with the `Qualifier` so the presigned URL is fresh, writes
    `<timestamp>-<qualifier>.zip` under
    `<download_dir>/lambda/<account>/<region>/<fn>/` and (unless zip-only)
    unzips it beside it (zip-slip-safe) and repoints a relative `latest`
    symlink — only ever our own symlink, never a real file someone put
    there. Account + region are in the path because the same function name
    in dev and prod used to share one history. "Extract and open" resolves
    the handler string to its source file (`handler_file`: `index.handler`,
    `src/app.handler`, Python's dotted `pkg.mod.handler`, Ruby's
    `file.Module::Class.method`); Java / .NET / custom runtimes name no file
    and open the folder. The URL is never shown.
    **Layers** (`GetLayerVersionByArn`, IAM `lambda:GetLayerVersion`): `d`
    on a layer offers its versions (the Versions section's own
    `lazy.lambda_layer_versions` fetch, so the two share one call; the row's
    latest version works before it lands) and saves under
    `<download_dir>/lambda-layers/<account>/<region>/<layer>/` — a separate
    tree so a layer can't share a folder with a same-named function. A
    function with layers also gets **Extract with layers**: the layer ARNs
    come from that qualifier's `GetFunction`, not the list row (versions
    pin their own layers), and each unzips into
    `<entry>.layers/<layer>-v<n>/` beside the function — not inside it,
    where it would muddy a diff against the repo. Per-layer failures (a
    third-party layer whose policy doesn't grant `GetLayerVersion`) are
    named in the status line; the rest still extract.
- **Bedrock AgentCore** (`@agentcore`) — the agent *hosting* platform, a
  wholly separate service from `@bedrock` (different clients, different IAM
  prefix `bedrock-agentcore:`, different resources). Bedrock's "Agents" and
  AgentCore's "Runtimes" are unrelated things; see the naming gotcha in
  `CLAUDE.md`. Two clients: `bedrock-agentcore-control` (every resource
  definition) and `bedrock-agentcore` (data plane, used only for the read-only
  actor/session listings). 10 sub-tabs; **Runtimes**, **Identity**, **Tools**,
  **Policy**, **Evaluation** and **Payments** are grouped tabs
  (pipe-separated `resource_type_filter`s) because the service has more
  families than there are digit keys — and it has run out: `1`–`9` plus `0`
  are all taken, so the next family groups into an existing tab or replaces
  one.
  - **Load**: one phase per family, each warning independently via
    `ResourceLoadWarning` — never the trailing `ResourceLoadError` that
    `bedrock.rs` uses, which would clear `loading` and drop later batches.
    AgentCore ships in a subset of regions; in an unsupported one *every*
    phase warns, which is the intended signal.
  - **Everything is lazy.** Every `List*` in this service returns a thin
    summary — `ListAgentRuntimes` gives 7 fields, `ListMemories` gives 6 (not
    even a name) — so the eager rows are short and each section pulls its own
    `Get*` on first focus. Don't try to enrich the list load: it's breadth
    across every family and would turn one call into N.
  - **Runtime** — 7-section pane (Overview / Artifact / Network / Auth / Env /
    Endpoints / Versions) over three lazy maps: `GetAgentRuntime`
    (`agentcore_runtime_detail`, feeds the first five sections),
    `ListAgentRuntimeEndpoints`, `ListAgentRuntimeVersions`. The artifact's
    container URI is an ECR image reference, so it jumps to the repo through
    the existing `ecr_repo_from_image_uri` classifier with no extra code.
    Environment variables are shown with values: `GetAgentRuntime` is already
    the read boundary and the CLI prints them the same way — this is plain
    config, not the Secrets Manager case.
  - **Gateway** — 6-section pane (Overview / Auth / Targets / Rules / Security
    / Interceptors). `ListGatewayTargets` gives shape but no backend config,
    so each target is deepened with `GetGatewayTarget`, capped at
    `MAX_GATEWAY_TARGETS = 25` and the header says "capped" when it bites; a
    single target that won't describe is skipped rather than failing the
    section. `TargetConfiguration` is a union nested two deep
    (`TargetConfiguration::Mcp(McpTargetConfiguration::Lambda(..))`) — flatten
    to (backend kind, backend ref) so the Lambda ARN lands in a jumpable row.
    Rules render every condition (`When` / `And` — all must match; a
    condition matches when any of its entries does; none at all means every
    request) and every action (`Then …`, one row per leg of a weighted
    split). `ListGatewayRules` already returns the full `GatewayRuleDetail`,
    so there is no `GetGatewayRule` pass — see "look like gaps" below.
    `ListGateways` carries **no ARN**. `m` prefers the one on the lazy
    `GetGateway` bundle and otherwise synthesizes
    `arn:aws:bedrock-agentcore:<region>:<account>:gateway/<id>` from
    `App.account_id` (the CodePipeline pattern), so the overlay works straight
    from the list — with no account id yet, there is still nothing to query.
  - **Memory** — 5-section pane (Overview / Strategies / Indexing / Actors /
    Sessions). `ListSessions` is scoped to one actor, so the Sessions section
    walks `ListActors` first and aggregates — same shape as the knowledge-base
    Ingestion section. Both fan-outs are capped (`MAX_MEMORY_ACTORS = 25`,
    `MAX_MEMORY_SESSIONS = 100`) and a per-actor failure is skipped, not
    fatal. `MemoryStrategy::namespaces` is deprecated in favour of
    `namespace_templates`; strategies created through the older API only
    populate the retired field, so the pane reads the current one and falls
    back. `StrategyConfiguration` has four independent arms (extraction /
    consolidation / reflection / self-managed) — flatten **all** populated
    ones; first-match-win under-reports a strategy that sets several.
  - **Tools** — Browser and Code Interpreter get identical 3-section panes
    (Overview / Config / Sessions) sharing one lazy bundle
    (`agentcore_tool_detail`) and one sessions map, because the two `Get*`
    responses differ only in the browser's extras (recording → an `s3://` row
    that jumps to the bucket, enterprise policies, signing). The AWS-managed
    defaults (`aws.browser.v1` / `aws.codeinterpreter.v1`) come back in the
    lists alongside custom ones; both are real, neither is `is_noise()`.
    Browser Profiles stay flat `details()`: `GetBrowserProfile` adds only
    `lastUpdatedAt` over the list summary, which isn't worth a pane.
  - **Identity** — the three thinnest list ops in the service:
    `WorkloadIdentityType` is **two fields** (name + ARN) and the two provider
    items add only a vendor and timestamps, so all three panes are lazy over
    one shared `agentcore_identity_detail` bundle. It is keyed by **ARN**
    while all three `Get*` calls key off **name** — the three name spaces are
    independent and could collide.
    - **Workload Identity** (Overview / Return URLs) — `GetWorkloadIdentity`
      adds timestamps and `allowedResourceOauth2ReturnUrls`, the allow-list
      that decides whether three-legged OAuth callbacks work at all.
    - **OAuth2 Provider** (Overview / Provider / Secret) — the deep one.
      `Oauth2ProviderConfigOutput` has nine arms, but **eight are the same
      shape** (`oauthDiscovery` + `clientId`); only `CustomOauth2ProviderConfig`
      adds client-auth method, on-behalf-of token exchange, and private
      endpoints. Bind the common pair once and special-case Custom — nine
      near-identical branches is the version of this that rots. `Oauth2Discovery`
      is a two-arm union (a discovery URL *or* the server metadata inline);
      exactly one is populated, so the pane branches rather than showing an
      empty block.
    - **API Key Provider** (Overview / Secret).
    - **The Secret section is shared** by both provider kinds and shows a
      Secrets Manager **ARN** — a pointer. There is no API that returns an
      OAuth2 client secret or an API key, and the token-vault issue operations
      are not called. `secretSource` is the load-bearing field: MANAGED means
      AgentCore created and owns the secret, EXTERNAL means you did, and that
      decides who may rotate it. The section also pulls `GetTokenVault`
      (one per region, id literally `default`) for the KMS key protecting
      every provider's secret — customer-managed vs service-managed is exactly
      the sort of thing you open this pane to check.
    - **Why the tab is longer than the console's Identity page**: the console
      lists credential providers only. We also list **workload identities**,
      and that is deliberate — AgentCore mints one per runtime, gateway and
      payment manager, and each of those panes links to it by ARN
      (`GetAgentRuntime` / `GetPaymentManager` both report a
      `workloadIdentityArn`, and the classifier routes
      `workload-identity-directory/` here). Drop them for console parity and
      that jump dead-ends in an empty filtered list — `resolve_pending_jump`
      searches `filtered_resources` — and the Return URLs pane loses its only
      home. Not worth matching a console we aren't trying to clone.
    - What the load order does instead: the two credential-provider phases are
      emitted **before** `ListWorkloadIdentities`, so the tab opens on the few
      things you configured with the auto-provisioned identities below. That
      ordering is load-bearing — it's the only place in this service where
      phase order matters.
    - `is_noise()` was considered for workload identities and **rejected**.
      Two reasons, either sufficient: no field distinguishes an auto-created
      identity from one you made (not in the list, not in
      `GetWorkloadIdentity`), so `a` would hide yours too; and CLAUDE.md's
      rule bites — an account with runtimes but no credential providers is
      entirely ordinary, and `a` would blank the tab for it. If AWS ever adds
      a provenance field, that's the hook to revisit.
  - **Metrics** (`m`) — namespace `AWS/Bedrock-AgentCore`, the spec view
    with one table per `AgentCoreMetricsFlavor` (`AGENTCORE_RUNTIME` /
    `_GATEWAY`, and `_RESOURCE` for memory / browser / code interpreter),
    target dimension `Resource` = the ARN, mirroring API Gateway's
    per-protocol spec tables. **Why `SEARCH` and not `GetMetricStatistics`**: AWS
    documents a different dimension set per family (gateway:
    `Operation`/`Protocol`/`Method`/`Resource`/`Name`; runtime usage:
    `Service`, `Service,Resource`, `Service,Resource,Name`) and the runtime
    *invocation* metrics' dimensions aren't documented at all — a
    fixed-dimension query against a guess matches nothing, silently. The
    schema-free `SEARCH('Namespace="…" MetricName="…" "<arn>"', …)` form
    matches the ARN as a token against dimension values whatever the schema
    is, and the outer aggregate collapses the per-operation series. The two
    usage metrics are the exception — they publish at three nesting levels, so
    a token match would sum a resource's hours together with its own
    per-endpoint breakdown; those are pinned to
    `{AWS/Bedrock-AgentCore,Resource,Service}`. Verify against a real account
    with `aws cloudwatch list-metrics --namespace AWS/Bedrock-AgentCore`
    before assuming a dimension.
  - **Log tail** (`t`, on a runtime / gateway / memory) — all three group
    names are deterministic, so there's no `Event::LogTailResolved`
    round-trip (Lambda-style sync resolution): runtime →
    `/aws/bedrock-agentcore/runtimes/<runtime_id>-<endpoint>`, gateway and
    memory → `/aws/vendedlogs/bedrock-agentcore/{gateway,memory}/APPLICATION_LOGS/<id>`.
    The runtime's endpoint comes from `agentcore_tail_endpoint()`: `DEFAULT`
    if the Endpoints section has listed it, else the first endpoint, else the
    literal `DEFAULT`. These groups exist only where observability has been
    enabled, so a tail on a runtime that never had it turns up empty — that's
    the account's state, not a bug.
  - **Preview families** (tabs 6-8 Policy / Evaluation / Registry, plus
    Harness, Payments and configuration bundles) — grouped tabs over
    `ListPolicyEngines`+`ListPolicies`,
    `ListEvaluators`+`ListOnlineEvaluationConfigs`+`ListDatasets`,
    `ListRegistries`, `ListHarnesses`, `ListConfigurationBundles` and
    `ListPaymentManagers`+`ListPaymentCredentialProviders`.
    Their load phases **stay silent on failure** — no
    `ResourceLoadWarning`, unlike the five core families. Most accounts have
    never enabled these, so a denial is the norm rather than something
    unusual, and a warning on every load everywhere would be noise; the
    per-tab empty state in `resource_list.rs` carries the whole explanation.
    That is the two sides of CLAUDE.md's warn-vs-silent rule inside one
    service — pick per family, don't copy whichever phase you read first.
    - Two panes: **Policy** (Overview / Definition — `PolicyDefinition` is a
      three-arm union, and the Cedar/statement text becomes an
      `editor_override_content` with a **`.txt`** suffix, not `.json`: Cedar
      isn't JSON and `$EDITOR` would flag every line) and **Registry**
      (Overview / Records, lazy `ListRegistryRecords`, each record deepened
      with `GetRegistryRecord` for its descriptors, capped at
      `MAX_REGISTRY_RECORDS = 25`). `Descriptors` is four optional parts
      (MCP server + tools, A2A card, custom, skill `SKILL.md` + definition)
      and a record commonly carries two of them — render all, not the first.
      Inline JSON is pretty-printed; `SKILL.md` is Markdown and kept as
      written. A record past the cap (or one that won't describe) says
      "descriptor not fetched" rather than showing no content.
    - **Evaluation panes** — the shapes were checked unchanged from 1.80 to
      1.97 before building these (the "wait until they settle" note).
      - **Evaluator** (Overview / Config): `GetEvaluator`'s `EvaluatorConfig`
        is three arms — LLM-as-a-judge (instructions, rating scale,
        `EvaluatorModelConfig`), code-based Lambda, or **derived** (a base
        evaluator re-run on another model). Built-in evaluators return no
        config at all, and the pane says so rather than looking empty.
      - **Online evaluation** (Overview / Rule / Evaluators / Output):
        `GetOnlineEvaluationConfig`. Evaluator references are bare ids, named
        from the sibling evaluator rows already in the Evaluation tab (the
        Policy Engine precedent — no fetch per id).
      - **Dataset** (Overview / Versions / Examples): `GetDataset` +
        `ListDatasetVersions` + `ListDatasetExamples`, examples capped at
        `MAX_DATASET_EXAMPLES = 50` and labelled "first N of M" when cut.
        **`downloadUrl` is never shown**: it is a presigned bearer link to
        the whole dataset, one `y` from a chat window — the Secrets Manager
        line. The Examples section previews the content instead.
    - `EnforcementMode::LOG_ONLY` drives `AgentCorePolicy::state()` — a
      log-only policy is healthy *and* blocking nothing, which the lifecycle
      status alone would hide. Likewise `OnlineEvaluationExecutionStatus` is
      **ENABLED/DISABLED**, an on/off switch and *not* a lifecycle status;
      treating it as one gives you a dead `FAILED` branch.
  - **Memory session browser** (`o` on a memory store; `i` until v0.15) —
    `src/ui/widgets/memory_browser.rs`, modelled on `s3_object_browser.rs`:
    same in-pane placement, `Z` full-width, `/` filter, `n` paging. Three
    levels (**Actors → Sessions → Events**) plus a `t`-toggled **Records**
    mode. This exists because the event log *is* AgentCore Memory — the
    control plane describes a store's config, only `ListEvents` (with
    `include_payloads`) says what the agent actually remembered.
    - An event's payload is a **list** of parts, each a conversational turn or
      an opaque blob; render every part (a tool-call turn commonly pairs a
      message with a blob), don't take the first.
    - Records is scoped by **`memory_strategy_id`**, not namespace: namespaces
      are templates (`/strategies/{id}/actors/{actorId}`) that would need
      placeholder substitution against a specific actor. `[`/`]` cycle
      strategies; the pick list comes from the memory's already-loaded lazy
      detail, so Records on a store you never drilled into has nothing to
      scope by and says so instead of calling (a guaranteed
      `ValidationException`).
    - Row text is model output, so `trunc()` strips control characters — a
      newline in a remembered turn would otherwise corrupt the frame.
    - `supports_contents_browser()` gates the `o` hint and covers S3, DynamoDB
      and Memory; `open_contents_browser` opens them. It is the same shape as
      the `t`/`supports_log_tail` pair that shipped broken twice; a new `o`
      source needs both.
  - **A2A agent card** (`x` on a runtime's Agent Card section) — the **only
    section in the app with no on-enter hook**, and deliberately so.
    `GetAgentCard` is a *data-plane* call on the same client as
    `InvokeAgentRuntime`; an A2A card is served by the agent itself, so asking
    for one reaches the container and can cold-start an idle runtime —
    billable compute. An on-enter hook would fire that from a `Tab` press, and
    the flat view's trigger sweep (`\`) would fire it for every runtime you
    looked at. So it follows the Secrets Manager precedent instead: metadata
    free, the thing behind it opt-in. The section explains the cost, and says
    when the runtime isn't A2A (those serve no card). The `x` arm lives in the
    **detail-pane** chain — it's section-gated, so the list-pane chain could
    never reach it.
  - **Harness** (tab 9) — the *other* kind of agent: a declarative loop AWS
    runs for you (model + system prompt + tools + memory binding), where a
    **runtime** is your own container and the loop is your code. Both say
    "agent"; three things in this service now do. 9-section pane (Overview /
    Model / Prompt / Tools / Skills / Memory / Environment / Endpoints /
    Versions) shaped deliberately like the runtime's, because
    `ListHarnessEndpoints` / `ListHarnessVersions` mirror the runtime ops
    exactly. One `GetHarness` bundle feeds the first seven sections.
    - Five unions to flatten, all of them multi-arm:
      `HarnessModelConfiguration` (Bedrock / OpenAI / Gemini / LiteLLM),
      `HarnessToolConfiguration` (gateway / browser / code-interpreter /
      remote MCP / inline function), `HarnessSkill` (AWS skills / Git / S3 /
      path), `HarnessMemoryConfiguration` (an existing AgentCore store /
      a managed one / disabled) and `HarnessTruncationStrategyConfiguration`.
      The tool and skill arms carry ARNs and `s3://` URIs, so they land in
      jumpable rows through the existing classifiers with no extra code.
    - **Third-party model keys are ARNs, not keys.** `apiKeyArn` on the
      OpenAI/Gemini/LiteLLM arms points at Secrets Manager; the API returns
      the pointer and the pane shows the pointer. Nothing resolves it.
    - A remote-MCP tool's `headers` map is rendered **names only** — the
      values are bearer tokens as often as not.
    - The system prompt is free text and routinely multi-line, so it renders
      one content row per line: `/`, the visual selection and copy all work
      over it normally. `e` on the Prompt section opens it as `.txt`.
  - **Configuration bundles** (in the **Runtimes** tab, no key of their own) —
    a versioned blob of component configuration that a runtime endpoint's
    traffic split points at (`TrafficSplitEntry.configurationBundle`). That
    reference is the whole reason they're grouped with runtimes rather than
    given the last digit: a bundle means nothing except next to the endpoint
    routing it. 3-section pane (Overview / Components / Versions) over
    `GetConfigurationBundle` + `ListConfigurationBundleVersions`. Components
    are untyped `Document`s keyed by component name, so the pane pretty-prints
    them (`aws::document::document_pretty`) instead of inventing a schema.
    `e` on Components opens them as one JSON object (name → `configuration`),
    the shape `UpdateConfigurationBundle` takes. The Versions section deepens
    the newest `MAX_BUNDLE_VERSIONS = 10` with `GetConfigurationBundleVersion`
    and diffs each component against live (`≠ live` / `same as live` /
    `not in live` / `only in live`), printing JSON only for what differs —
    the question that section answers is "what changed?". Its hook also
    fires the live-bundle fetch, since the diff needs both.
    No status field — `state()` is deliberately empty rather than faked.
  - **Payments** (tab 0) — **metadata only, and that is a rule, not a
    limitation.** The data plane carries `GetPaymentInstrument`,
    `GetPaymentInstrumentBalance` and `GetResourcePaymentToken`; none is
    called and none may be. They return spendable material, which is the same
    line neboto draws around Secrets Manager values — except there isn't even
    an `x` reveal here, because no read of an instrument belongs in a browser.
    - Two listed types: **payment managers** (3-section pane: Overview / Auth
      / Connectors) and the account's **payment credential providers**
      (Overview / Vendor). `ListPaymentConnectors` is scoped by
      `paymentManagerId` — there is no account-wide connector listing — so
      connectors are a lazy section on the manager's pane, not a third type.
      If AWS ever adds an account-wide listing, connectors could become
      their own type. The instrument APIs never could.
      Each connector is deepened with `GetPaymentConnector` for its credential
      wiring, capped at `MAX_PAYMENT_CONNECTORS = 25` like gateway targets.
    - `PaymentProviderConfigurationOutput` (Coinbase CDP / Stripe-Privy)
      returns every credential as a `Secret { secretArn }` — pointers only.
      The Vendor section separates them into a "Secret References" group with
      a note saying so, because rows labelled "App Secret" read like the
      secret otherwise.
    - The credential provider has no id of its own: its **ARN is its
      identity** (and the `agentcore_payment_detail` map key), while
      `GetPaymentCredentialProvider` looks up by *name*. Both are carried.
  - **Resource policies** (`Resource Policy` section on the Runtime and
    Gateway panes) — who *outside this account* can invoke the thing.
    `GetResourcePolicy` is documented as supported "only for AgentCore Runtime
    and Gateway", so the section exists on exactly those two and nothing has to
    probe-and-fail elsewhere.
    - **No policy attached is the normal, good case** and comes back as
      `ResourceNotFoundException` — mapped to an empty `Loaded`, not an
      `Error`, so the pane says "access is governed by IAM identity policies
      alone" instead of showing a scary red row. Matched on the wire code
      (`e.code()`), not `into_service_error()`, which would consume the
      `SdkError` that `sdk_error_message` needs for the real-failure path.
    - The document is parsed rather than dumped: `Statement` is a bare object
      as often as a list, and `Principal` / `Action` / condition values are
      each `"x"` or `["x","y"]` interchangeably — handle both forms or half of
      real policies render empty. `NotPrincipal` / `NotAction` are labelled
      `NOT …` because they mean the inverse and would otherwise read as an
      ordinary allow-list.
    - Overview leads with an **External Access** verdict computed against
      `App.account_id`. With no caller identity resolved it says *unknown*
      rather than "none" — claiming no external access when you can't tell is
      the one wrong answer here. `Service:` principals are AWS, not third
      parties, so they don't count as external; `*` always does.
    - `e` opens the raw document (`.json`). Parsing failures fall back to
      showing it inline rather than erroring.
  - **Policy generations** (Generations section on the Policy Engine pane) —
    AgentCore's policy *generator*: you describe what an agent should be
    allowed to do and it emits Cedar **assets**, one per fragment of the
    description. This is where a `PolicyDefinition::PolicyGeneration` policy
    finally leads; before it existed, the Policy pane printed
    "generation `<id>` · asset `<id>`" and there was nowhere to go.
    - Scoped by `policyEngineId`, hence a section rather than a tab. Assets
      need a second call per generation (`ListPolicyGenerationAssets`), so
      that pass is capped at `MAX_POLICY_GENERATIONS = 15`, newest first — a
      generation history is append-only and the recent end is the live one.
      A generation past the cap says "assets not listed" rather than showing
      as empty, because an un-listed generation must not read as a clean one.
    - **`Finding` is the point of the section.** Four of the seven
      `FindingType` values mean the generated policy does not do what the
      fragment asked *and fails open*: `AllowAll`, `DenyNone`,
      `NotTranslatable` (the fragment silently produced nothing) and
      `Invalid`. Those are counted in a "Flagged Assets" line at the top and
      marked `⚠` per asset. `AllowNone` / `DenyAll` are equally a mismatch but
      fail **closed** — an over-restrictive policy announces itself the first
      time something is denied, while the other four leave you believing a
      control exists when it doesn't. Flagging all six would warn on most
      generations and train people to ignore the marker.
    - Each asset shows the **source fragment** next to the generated policy —
      the two together are what makes a bad generation legible; the Cedar
      alone doesn't tell you what it was meant to say. `e` exports every
      generated policy in the section with its fragment and findings as
      comment headers (`.txt`, since Cedar isn't JSON).
    - `PolicyGeneration.resource` is a one-arm union carrying an ARN, so the
      Target row jumps through the generic classifier.
  - **Policy Engine** — Overview / Policies, and the Policies section takes
    **no fetch**: the engine's policies are already in `App.resources` from
    the same load, so it filters siblings on `engine_id` (the Vpc/DxLag
    precedent). Overview counts *enforcing* policies separately from total,
    because a `LOG_ONLY` policy is healthy and blocking nothing — an engine
    whose policies are all log-only reads as configured but enforces zero.
  - **`W` (CloudTrail lens)** — every type overrides `trail_lookup_keys()` to
    `[id, arn]` (gateway: `[id, name]`, it has no eager ARN;
    payment-credential provider: `[arn, name]`, its id *is* the ARN).
    CloudTrail's `ResourceName` for AgentCore may be either form depending on
    the event, and keys are tried in order until one returns something, so
    carrying both costs a second lookup only on a miss. The default `[id]`
    alone would have missed silently — `W` would just look empty.
  - **Tags** — every one of the fifteen panes has a Tags section, all fed by
    a single `agentcore_tags` `LazyMap` keyed by ARN (`ListTagsForResource`
    takes any AgentCore ARN, so one fetcher serves the service). The ARN comes
    from `App::selected_agentcore_arn`, which every family answers eagerly
    except the gateway — that reuses the account+region synthesis the metrics
    overlay and the resource-policy section already use.
    - **`tag:` search deliberately does NOT cover AgentCore**, and this is the
      ceiling the design accepts rather than an oversight. `split_tag_filters`
      matches `Resource::tags()`, a *synchronous* field populated when the list
      loads; no AgentCore `List*` returns tags (only `GetDataset`,
      `GetPaymentManager` and `GetPaymentCredentialProvider` do), so filling it
      would mean one `ListTagsForResource` per resource across every family on
      every load — a ~15-call list load becomes N. That is the same trade the
      other fourteen lazy tag maps in `LazyStore` already declined. The empty
      Tags section says so out loud, because "`tag:` doesn't match" otherwise
      reads as a broken query rather than a documented limit.
    - The section is threaded as one extra `Option<&Lazy<Vec<(String,String)>>>`
      parameter per `*_section_lines`, bound **once** in `get_detail_lines`
      ahead of the AgentCore arms. Two renderers cross clippy's argument limit
      as a result and carry an explicit `allow` — each parameter is one lazy
      map the pane reads, and a struct no other pane uses would hide that.
  - **Not built**: console deep links and harness metrics / log tail —
    both need a live account to confirm (a real console URL fragment; one
    `list-metrics` / `describe-log-groups` call) and must not be guessed.
    This is a preview SDK whose shape still moves between minor versions, so
    check `aws-sdk-bedrockagentcorecontrol` before starting any of it.
  - **Four policy ops look like gaps and are NOT.** This was checked field by
    field. `PolicySummary` / `PolicyEngineSummary` (from
    `ListPolicySummaries` / `ListPolicyEngineSummaries`) are strict subsets of
    what `ListPolicies` / `ListPolicyEngines` already return.
    `GetPolicyGeneration` returns exactly the `PolicyGeneration` that
    `ListPolicyGenerations` already hands us, and
    `GetPolicyGenerationSummary` returns the same minus `statusReasons`. So
    the Generations section needs no per-row deepening. Don't re-add any of
    them. Same for **`GetGatewayRule`** (`ListGatewayRules` returns the
    identical `GatewayRuleDetail`) and **`GetBrowserProfile`** (adds only
    `lastUpdatedAt`).
  - **`console_url()` is the service home, not a deep link.** AWS documents
    exactly one console URL for AgentCore
    (`https://console.aws.amazon.com/bedrock-agentcore/home#`) and every
    console walkthrough then says "select Gateways from the left navigation
    pane" — no per-section or per-resource fragment is published anywhere.
    All nineteen types therefore return the same regionalized home URL. That
    still beats the "No console URL for this resource type" error `o` used to
    give, and a guessed `#/runtimes` that lands on the wrong family or on
    nothing would be worse than either. Confirming a real fragment against a
    live console makes this a one-line upgrade per family — that is the whole
    remaining work, and it needs a browser, not a doc.
- **AWS Context** (`@context`, #475) — sub-tabs Agent Contexts / Connections /
  Ontologies (+ inductions) / Curation (proposals + policies) / Change Sets /
  Tasks. Only in `REGIONS` (us-east-1, us-west-2, eu-west-1).
  - **Load**: agent contexts, then settings + pending proposals + change sets +
    tasks + associated policies per context (3 at a time; 20 contexts per
    account), beside the account-wide lists. Those per-context lists have no
    account-wide form. A context is sent *after* its lists, because its row
    carries whether they were read (`Listed`): a denied
    `ListCurationProposals` must not read as "none waiting". Caps are per
    context and the load warns.
  - **No endpoint** is silent only outside `REGIONS` with no custom endpoint;
    inside them it is a load error. A denied call always shows. If AWS adds a
    region it works without a change here; the list only words the empty state.
  - **Change sets take one status per request** (`status` is required), so
    the load makes six calls per context, capped per status. One failing keeps
    the others' rows and still marks the list unread.
  - **So do proposals**: the list loads
    `PENDING_REVIEW` and the context's Curation section fetches the other six
    on opening. Those rows have no `⏎`: they aren't in the Curation tab.
  - **`GetCurationPolicy` returns the working copy by default**, which nothing
    enforces. The pane asks for the published version by number, and `C`
    copies the command with it (`--curation-policy-version`; the CLI's own
    `--version` is taken). `autoRejectAfterSeconds` is versioned too, and the
    list's value isn't tied to a version, so Auto-reject After comes from the
    published one.
  - **Proposals come newest first**, so the cap drops the oldest: the ones AWS
    auto-rejects first. Past it, "next auto-rejects in …" ends "or sooner".
  - **An answer that doesn't parse** is a `ServiceError` with no code whose
    text quotes the whole body; `fail()` never passes that on.
  - **A connection never points at RDS, Redshift or DynamoDB directly.** Its
    source is a Glue catalog, a knowledge base, Snowflake or Databricks. A
    Redshift namespace or RDS instance appears as a scope / Glue-mapping path
    segment, whose id is the ARN `⏎` follows. The bare catalog ARN is no row,
    so it doesn't jump. A cluster's search text carries its namespace ARN for
    this.
  - **Connection `ACTIVE`** means the source answers, not that a crawl ran.
    **Induction `DRAFT`** is its success ("draft created").
  - **Never called**: `SearchAgentContext`, `TraverseAgentContext`,
    `AgenticRetrieve*`, `ExecuteSql` — customer data, billed per call. The
    first starts with a read verb, so it needs its `DENY_OPS` entry in
    `check-readonly.py`.
  - **Operation values are never shown** (AWS calls them customer content):
    verb, node/edge type, node name and property *names* only.
    `ListChangeSetOperations` on an `ACL_RESTRICTED` change set answers only an
    allowed end user, so an IAM caller's denial there is normal and explained.
  - `GetResourcePolicy` uses one error for "no policy" and "no such context";
    `resourceType: resource-policy` is the first.
  - **A task has no tags**, and no Tags section: `ListTagsForResource` refuses
    its ARN (contexts, connections, ontologies, inductions and policies only).
  - AWS's built-in ontologies have no account in their ARN and are never
    listed, so they show as "AWS managed" and don't jump.
  - No `console_url()`: no deep link is documented (the agentcore rule).
- **Bedrock** (`@bedrock`) — 9 sub-tabs, two clients (`bedrock` +
  `bedrock-agent`); load is error-tolerant per resource type. Foundation
  Models / Inference Profiles, plus **Prompts / Flows / Custom Models / Imported
  Models** (sub-tabs 6–9, plain streaming lists off `List*` summaries), are flat
  `details()`, deliberately: a Custom Models split pane (`GetCustomModel`'s
  hyperparameters and training metrics) was closed not-planned in #99,
  since custom models are rare and the summary covers them. Foundation Models + Inference Profiles support `m` metrics
  (`AWS/Bedrock`, dim `ModelId` = the model/profile id;
  the `BEDROCK_MODEL` spec table in `src/aws/metrics.rs`). The three list APIs that return only thin
  summaries — **Guardrails**, **Knowledge Bases**, **Agents** — deepen via lazy
  `Get*` fetches on first focus.
  - **Guardrails** — 7-section split pane (Overview / Content / Topics / Words /
    Sensitive / Grounding / Advanced) backed by a lazy `GetGuardrail`
    (`lazy.guardrail_detail` keyed by guardrail id): content filters, denied
    topics, custom + managed word lists, PII + regex, contextual grounding,
    cross-region, KMS, blocked messaging.
  - **Knowledge Bases** — 5-section split pane (Overview / Config / Vector Store
    / Data Sources / Ingestion) with **three** independent lazy fetches:
    `GetKnowledgeBase` (`lazy.kb_detail` — feeds the first three sections: KB
    type, embedding model, and the 8-way vector-store union flattened to rows in
    `storage_rows`), `ListDataSources`+`GetDataSource` per source
    (`lazy.kb_data_sources` — connector config + chunking strategy), and
    `ListIngestionJobs` aggregated across data sources (`lazy.kb_ingestion`,
    capped 10/source). `trigger_kb_section_load` dispatches the right fetch for
    the current section.
  - **Agents** — 4-section split pane (Overview / Action Groups / Aliases /
    Knowledge Bases). Overview is a lazy `GetAgent` (`lazy.agent_detail` —
    foundation model, instruction, role, guardrail, memory, orchestration, idle
    TTL); the other three are lazy `ListAgentActionGroups` /
    `ListAgentAliases` / `ListAgentKnowledgeBases` (sub-lists needing a version
    use `DRAFT`). `trigger_agent_section_load` dispatches per section.
- **FSx** (`@fsx`) — sub-tabs File Systems/Volumes/SVMs/Snapshots/Data Repositories; volumes are first-class
  (fuzzy-searchable, own detail pane, own `m`). ONTAP SVMs are a third list
  phase (`DescribeStorageVirtualMachines`; a failure is a load warning, since
  an account without ONTAP just gets none); an SVM's Volumes section filters
  the Volumes tab's rows by `svm_id` (no fetch). Snapshots
  (`DescribeSnapshots`) are **OpenZFS only**: ONTAP keeps its snapshots
  inside ONTAP, so an ONTAP volume's Snapshots section says so rather than
  "none". Data repository associations (`DescribeDataRepositoryAssociations`)
  are Lustre's and File Cache's S3 / NFS links; a Lustre file system's
  Overview previews its own. Both are list phases with a load warning on
  failure, and the volume / file system sections filter those rows
  (`App::fsx_siblings`). `svm-`, `fsvol-`, `fsvolsnap-` and `dra-` ids jump
  from anywhere; `fs-` only from inside FSx, because EFS ids look the same. Storage metric **names +
  dimensions differ per FS type**. `m` is the spec view with **one table
  per type** (`aws::metrics::FSX_*`, written from each user guide's metric
  page) plus ONTAP / OpenZFS volume tables; `Resolve::Fsx`
  (`fsx::resolve_metrics`) runs `ListMetrics` once and keeps only what this
  file system publishes (Windows under 32 MBps has no file-server metrics),
  re-keyed to its real dimensions: ONTAP's utilisation is the
  `StorageTier=SSD, DataType=All` cell, never a sum with the capacity pool.
  Lustre publishes capacity **per storage target** and utilisation **per
  server**, so those rows become `SUM`/`MAX(SEARCH(…))` over them — the old
  view's "fewest dimensions" pick charted one arbitrary OST. If
  `ListMetrics` fails or finds nothing the whole table is asked for, so the
  fetch says what's wrong per row. Latency is metric math over **hidden**
  `*OperationTime` rows: that metric is **seconds** spent (ONTAP guide), so
  ms = 1000 × time ÷ ops — the old view and the volume pane divided by 1000
  as if it were microseconds. Windows' utilisation, when unpublished, is
  worked out from `FreeStorageCapacity` and the configured size. ONTAP /
  OpenZFS file systems get a Volumes breakdown (read/write per volume over
  the range; `⏎` charts one, its set unresolved — `m` on the volume itself
  resolves it) and ONTAP adds used storage by tier and by data type (the
  `StorageTier=All` / `DataType=All` roll-ups, so nothing counts twice). `m`
  with the cursor on a volume in the Volumes section charts that volume.
  The four configurations share almost nothing, so the pane's
  Configuration, Network and Endpoints rows (and a volume's) are built at
  ingestion (`endpoint_rows` / `network_rows` / `config_rows`, the
  GuardDuty precedent), all from `DescribeFileSystems` / `DescribeVolumes`
  with no extra call. Endpoint values feed `search_text`, so a management or
  file-server IP finds its file system. ONTAP's `fsx_admin_password` is
  never read (AWS doesn't return it); a self-managed AD's
  `DomainJoinServiceAccountSecret` is a Secrets Manager ARN, shown and never
  resolved. `AdministrativeActions` lists finished updates too: the Overview
  shows only the ones still in flight.
- **ECR** (`@ecr`, `ecr.rs`) — sub-tabs Repositories (1) / **Images** (2).
  Images are first-class rows: phase 2 of the list load walks
  `DescribeImages` for every repo (`buffer_unordered(6)`); a repo that fails
  is a `ResourceLoadWarning`, never a load error. **`DescribeImages` has no
  order** — `fetch_ecr_repo_images` reads every page (up to 10k images)
  *then* sorts by push time and keeps the newest `MAX_IMAGES_PER_REPO`
  (100). Stopping after the first page kept an arbitrary 100 (review of
  #154). A cut repo is named in a `Partial load —` warning and its Images
  section heading says `newest 100 of N`. That walk is one call per repo per
  load (5-min cache, and every watch refresh), the price of image rows; the
  repo pane's Images section therefore **filters those loaded rows**
  (`App::ecr_repo_sibling_images`, the VPC-subnets pattern) rather than
  calling `DescribeImages` a second time. A digest-pinned URI whose image is
  older than the cut can't resolve; `resolve_pending_jump` then falls back
  to the repository (`ecr_image_jump_fallback`) instead of an empty list. The Images tab spans every repo,
  so its default order is **newest push first** (`execution_start_ms`, same
  as the Executions tabs) and the row label is `repo:tag` (or
  `repo@<12 hex>` untagged). **Image id is `repo@sha256:…`, not the bare
  digest** — the same image pushed to two repos shares a digest; the repo
  pane's `  Digest` rows and digest-pinned image URIs jump by that id.
  Image pane sections: **Overview** (eager, from `ImageDetail`),
  **Findings** (lazy `DescribeImageScanFindings`; `ScanNotFoundException` =
  "NOT SCANNED", not an error; basic `findings` and enhanced/Inspector
  `enhancedFindings` are normalized into one `EcrFinding` — an image has one
  or the other; sorted worst-first and capped at 300), **Used By** (zero
  API: ECS tasks from the warm ECS cache, matched by the **resolved digest**
  each container carries so a task started from a since-moved `:latest` still
  matches — the registry **host** must be the image repo's own, so a
  same-named repo in another region or account never matches; task
  definitions only once their details have been opened —
  their image refs are tags, so they match current tags only. The section
  states its coverage so an empty list never reads as "unused"). Below
  that, Used By's hook asks Inspector (`GetClustersForImage`, #408) for every
  ECS / EKS cluster it has seen running the image — account-wide, EKS
  included, with running/stopped counts. Its filter is the image's
  Inspector resource id, `<arn prefix>ecr:<region>:<registry>:repository/<repo>/<digest>`,
  built with the partition's prefix. Without Inspector's ECR scanning it
  errors inline with a note; the ECS rows above still stand.
  **Digest drift (#156)**: a running task's pulled digest that is
  **untagged** (a re-pushed mutable tag moved on — an untagged-expiry rule
  can now delete it) or **missing** from its repo (the next placement fails
  `CannotPullContainerError`) leads the image / repo / ECS service / ECS
  task panes with a `⚠` line (`App::ecr_digest_drift` →
  `ecr::digest_status`). Zero API, and it **never guesses**: it says
  nothing unless both the ECS and ECR data are in memory, only counts an
  ECR list that finished loading (a half-streamed one would read as
  "missing"), skips a repo with no image rows (also what a failed
  `DescribeImages` looks like), and against a list cut to the newest 100
  it says "not among the newest N", never "deleted". Stopped tasks don't
  count. `Tag Mutability: MUTABLE` turns into a warning only when running
  containers pull from the repo. Replicas collapse into one line with a
  task count. Not a row state (`F`/`--state`): `state()` can't see the
  other service's cache, and a filter that depends on which services you
  happened to open would be a lie.
  **Lifecycle section (#157)** evaluates the policy against the loaded
  images (`ecr::evaluate_lifecycle`) above the raw JSON — one plain line
  per rule, what's eligible now / due within 7 days / pushed out by the
  next push, `⚠` for any of those a running task uses, and a callout for
  the incident pattern (MUTABLE tags + an untagged `sinceImagePushed`
  rule + running digests). **No `GetLifecyclePolicyPreview`**, on purpose:
  it's a start/poll job, and the rules are simple enough to follow
  exactly — ECR's "Lifecycle policy evaluation rules" page is the spec,
  and the semantics people get wrong are pinned by tests: rules apply
  lowest priority number first; a rule **claims** every image matching
  its tagging requirements, *including the ones it keeps*, so a later
  catch-all can't expire them; prefix/pattern lists **AND** their
  entries (each against any tag); ages count from **push** (or the last
  restore from the archive), not from when the image lost its tag — which
  is why a re-pushed tag can strand a digest that's already past the
  limit. Archive-class rules (`storageClass: archive`,
  `sinceImageTransitioned`, `transition` actions) are evaluated against
  `imageStatus: ARCHIVED` rows; an unknown `countType` is shown, not
  evaluated. Against a list cut to the newest 100 it says so, and a count
  rule there won't claim "nothing expires". The pane says it's a preview
  (manifest lists and referrers can change ECR's result).
  **No Layers section, on purpose**: layers need `BatchGetImage` (the
  manifest), and ECR bumps an image's `lastRecordedPullTime` on that call —
  merely *looking* at an image would move the "Last Pulled" date people use
  to decide what is safe to delete. `GetDownloadUrlForLayer` has the same
  problem. Don't add either without an explicit opt-in.
- **ECS cluster Capacity Providers** (#106) — a lazy section from
  `DescribeCapacityProviders`, called with the cluster's provider names
  **minus `FARGATE` / `FARGATE_SPOT`**: those are AWS-managed with no ASG,
  so the pane explains them without a call, and a Fargate-only cluster makes
  none. The default strategy comes from `DescribeClusters` (already loaded).
  The ASG ARN row jumps through an `autoscaling` arm in `arn_jump_target`
  that takes the group name after `:autoScalingGroupName/` and **only** for
  `autoScalingGroup:` resources — a scaling-policy or lifecycle-hook ARN
  embeds the same segment followed by `:policyName/…` and is not the group.
  A provider the cluster lists but the call doesn't return (deleted while
  still attached) gets a ⚠ row rather than vanishing.
- **ECS container instances and deploy history** (#400) — two lazy sections, no new list or sub-tab. **Container Instances** is on the *cluster* pane (the Capacity Providers precedent: EC2 capacity is a property of the cluster and most clusters have none, so a cluster-wide sub-tab would be empty for Fargate shops). `ListContainerInstances` + `DescribeContainerInstances` (100 per call, with the health include), capped at 200 with a note. Skipped entirely, with an explanatory row, when `registeredContainerInstancesCount` is 0. Sorted agent-down first, then draining. `EC2 Instance` rows hold a bare `i-…` id so Enter jumps through the generic EC2 arm. CPU and memory are the INTEGER `Resource`s named `CPU` / `MEMORY`; a missing one renders `—`, never 0. **Deploy History** is on the *service* pane, last section so existing digit keys keep their meaning: `ListServiceDeployments` (already newest-first, 20) then `DescribeServiceDeployments`; the target is only a service-revision ARN, so one best-effort `DescribeServiceRevisions` names its task definition (a failure leaves the revision ARN). History exists only for deployments made since AWS launched the feature. Left out: ECS daemons and Express Mode (new features, own lists).
- **ElastiCache** (`@elasticache`) — one list of three row shapes: replication groups and standalone cache clusters (`ElastiCacheCluster`, enriched from `DescribeCacheClusters`), and **serverless caches** (`ElastiCacheServerless`, `DescribeServerlessCaches`, its own type and pane since it has no nodes). The console lists them together too. The API docs list serverless `status` in uppercase while the node-based APIs return lowercase, so `state()` matches either. Serverless has no `m` metrics yet: they aren't keyed by `CacheClusterId`, so they need their own spec. It is a **six-tab** service (`ElastiCacheView`): Caches (the three row shapes above, a pipe-separated filter), Backups (`ElastiCacheSnapshot`, node-based `DescribeSnapshots` plus `DescribeServerlessCacheSnapshots` with no cache filter, one type with a `serverless` flag; the node-based snapshot has no create time of its own, so it takes the newest of its node snapshots'), Users (`ElastiCacheUser` + `ElastiCacheUserGroup`, one tab; passwords are never returned, only `password_count`, and an access string's `>`/`#` password rules are hidden defensively), Subnet Groups, Parameter Groups (lazy `DescribeCacheParameters` with `Source=user`: only what differs from the default; empty is a real answer), Global Datastores (`DescribeGlobalReplicationGroups` with `ShowMemberInfo`). The Global Datastore call is region-agnostic but answers from the current region, so a member in another region is shown as `Remote Replication Group` and doesn't jump; the phase is **silent** on failure (a region without the feature would otherwise warn on every load), so the tab's empty state names the possible reasons. Every extra list is a later phase that warns on failure. The cache panes also gain lazy **Events** (`DescribeEvents`, 14-day maximum, keyed `rg:`/`cc:`/`sl:` + id because a group and a cluster can share an id) and, for node-based caches, **Updates** (`DescribeUpdateActions` by replication group or cluster id; settled actions are only counted). Row labels `Cache`, `Subnet Group`, `Parameter Group`, `User Group`, `User` and `Replication Group` are keyed by `elasticache_row_jump_target`. No tags yet on the new types.
- **EKS** (`@eks`) — the showcase: eight-section split pane. **Tier 1
  (AWS-API depth) only** — live Kubernetes workloads (pods/nodes via the cluster
  API server) are deliberately out of scope. Add-on "update-available" costs one
  `DescribeAddonVersions` per add-on; Insights (`UPGRADE_READINESS`) is the
  headline. `t` tails `/aws/eks/<name>/cluster`. Pod Identity:
  `ListPodIdentityAssociations` has **no role** — its `owner_arn` is the
  add-on that owns the association, and it was once shown as the Role. The
  role (and a cross-account `target_role_arn`) needs one
  `DescribePodIdentityAssociation` per association (`buffered(8)`).
- **DynamoDB PITR, replicas, backups** (#403) — global-table replicas come
  from `DescribeTable`'s `Replicas` (no extra call, Overview group). PITR is
  `DescribeContinuousBackups` on the Overview's hook (shared with TTL); the
  Backups section adds `ListBackups` (newest 50, `LastEvaluatedBackupArn`
  paging). `ListGlobalTables` is skipped: it is the legacy 2017 API and
  v2 tables show up in `Replicas` anyway.
  The replicas group opens with **Consistency** from `MultiRegionConsistency`
  (no call): unset reads EVENTUAL, which is the API's documented default,
  and an MRSC table's `GlobalTableWitnesses` list as `witness` rows. Three
  lazy sections, one call each: **Streams** (the table's own stream, then
  `DescribeKinesisStreamingDestination`; a stream ARN jumps to `@kinesis`),
  **Insights** (`ListContributorInsights` with the table name: the table and
  every GSI get a row, and one with no entry reads DISABLED, since an index
  that never had it gets no entry) and **Policy** (`GetResourcePolicy`;
  `PolicyNotFoundException` is the normal case and reads "No resource-based
  policy", not an error).
  **Exports** is one lazy fetch of two halves that fail separately
  (`DdbJobs`): `ListExports(TableArn)` then `DescribeExport` on the first 20
  (`buffered(5)`; the summary has no time, so the list's own order picks
  them, and a failed describe keeps the summary's status and type), and
  `ListImports(TableArn)`, which lists imports *into* the table, i.e. the
  one `ImportTable` that created it, so it's usually empty. The hook also
  loads PITR so an empty list can say an export needs it. ARN-addressed
  calls go to the **account-based endpoint** (`<account>.ddb.<region>…`):
  the demo connector maps the `ddb` host label back to `dynamodb`.
  **Replica auto scaling** (Capacity's hook) calls
  `DescribeTableReplicaAutoScaling` only for a *provisioned global* table;
  the API is documented for 2019.11.21 global tables only, and what it does
  for a single-Region table is unverified. A provisioned **single-Region**
  table's comes from Application Auto Scaling: one `DescribeScalableTargets`
  for the table and its GSIs (50 ids a call), then `DescribeScalingPolicies`
  only for those with a target. That call takes a single `ResourceId`, and
  leaving it out lists every DynamoDB policy in the Region. No target reads
  "fixed capacity"; a policy call that fails reads "policy unknown" beside
  the range, with the error below. Only DynamoDB's two predefined metrics
  make a target a percentage, so a custom metric's shows as a bare number.
- **DynamoDB item browser** (`o`, `i` until v0.15; `ddb_item_browser.rs`; the language is
  `dynamodb/query.rs`) — one query line, compiled per keystroke into a Query
  or a Scan; the plan line under it shows which and why. Things the API
  makes you learn the hard way, all handled in the compiler:
  - A Query's `FilterExpression` **can't read the queried index's key
    attributes**, and a key condition takes **one** sort-key clause. So
    `sk >= a and sk <= b` is merged into `BETWEEN`; any other second
    sort-key clause (`sk > a and sk < b`, or a key inside an `or`) is a
    compile error that says to use `between`, not a fallback to Scan.
  - A GSI with `KEYS_ONLY`/`INCLUDE` projection only returns projected
    attributes, so a filter on anything else matches nothing. Auto index
    choice skips such an index when the query reads an unprojected attribute
    (the Scan's reason names it); pinning it with `Ctrl-N` still works.
  - `Limit` caps items **evaluated**, before the filter. One page of a
    selective filter is usually empty with more to read, which is why one read
    loops pages until `READ_TARGET` (50) matches or `READ_BUDGET` (5,000)
    evaluated. The budget is what bounds the cost of one `⏎`/`n`; the plan
    line's `≤ N RCU` estimate is based on it (0.5 RCU per 4 KB at the table's
    average item size).
  - A key attribute's declared type decides a value's type (`year = 2024` on
    an `S` key sends a string); sending the wrong type is a
    `ValidationException` about the key condition, not an empty result.
  - `ItemCount` / `TableSizeBytes` are refreshed by AWS about every six hours,
    so the plan line shows them with `≈`.
  - History is per table **ARN** (`ddb_history.rs`), so a same-named table in
    another account keeps its own.
  - `C` copies the read as `aws dynamodb query|scan` (and `get-item` for
    the selected item). The CLI paginates by itself, so the command carries
    `--max-items 50` (the browser's target) and `--page-size` (its `Limit`:
    50 unfiltered, 1,000 filtered); without them a pasted Scan reads the
    whole table. The 5,000-item budget has no CLI flag — the picker's note
    says so for filtered reads.
  - Rejected: **PartiQL** (`ExecuteStatement`) as the search language. It is
    a new IAM action, and `SELECT * FROM t WHERE x = 1` on a non-key
    attribute is a full Scan with nothing on screen saying so; the compiler
    exists to show that.
- **RAM** (`@ram`) — owner-scope toggle (`t`, SELF/OTHER-ACCOUNTS), variant-cached.
- **Trusted Advisor** (`@ta`, `trusted_advisor.rs`) — single-list of
  checks (legacy Support API, us-east-1, Business/Enterprise plan required),
  scope toggle (`t`, Account/Organization, variant-cached). **Organization
  scope is a client-side fan-out**, because the console's organizational view
  has no readable API (it's a console-only report generator) and the newer
  `trustedadvisor` org APIs return only the Enterprise-Priority subset — so
  it runs `organizations:ListAccounts` and fetches every active account's
  `DescribeTrustedAdvisorCheckSummaries` via `assume_config_for_account`
  (`org_access_roles` tried in order per account; the management account —
  identified by `DescribeOrganization` — uses base creds, since it can't
  assume the member role into itself). Concurrency is capped at 4 (Support
  API TPS is small); progress streams as empty-batch `LoadProgress` ticks
  ("n/N accounts"). Rollup: worst status wins (`worst_status`, ranked
  error < warning < ok < not_available), counts sum, and the per-account
  breakdown rides `TaCheck.org_accounts` (sorted worst-first) — no lazy
  fetches in org scope. Per-account failures degrade to *aggregated*
  warnings bucketed by cause (no support plan / role hop failed / other,
  split by `is_assume_error`) — each names **every** skipped account, not a
  sample: the status line truncates visually but `M` holds the full text,
  and "which accounts and why" is what the user needs to fix
  `org_access_roles` coverage. Fatal only when **no** account answers, or
  `ListAccounts` itself fails (not the management account). Org rows set
  `TaCheck.org_scope` and swap to the reduced `TA_ORG_CHECK_SECTIONS`
  descriptor (Summary/Accounts — the per-instance-descriptor pattern CFN
  deleted stacks established): flagged-*resource* detail stays per-account
  (`DescribeTrustedAdvisorCheckResult` needs that account's creds), so the
  Accounts section points at the member-account switch instead of fetching.
  `support:Describe*` had to be added to the read-only session supplement
  policy — the AWS-managed `ReadOnlyAccess` doesn't cover the Support API,
  so every member-account call would otherwise die on the session policy.
  Search in org scope also matches affected (error/warning) account
  names/ids — deliberately not all accounts, or every check would match
  every account name. **Priority scope** (third `t` position) is different
  data, not a filter: Trusted Advisor Priority's curated org recommendations
  via the newer `trustedadvisor` API (`aws-sdk-trustedadvisor`, pinned
  us-east-1) — the only readable slice of that API's org surface, and it
  answers only on Enterprise Support with Priority enabled, from the
  management account or a delegated admin (denial → friendly hint). Rows are
  `TaRecommendation` (its own resource type + Overview/Accounts/Resources
  descriptor, lazy per section keyed by recommendation **ARN** — the
  identifier every `trustedadvisor` org call takes). Active + closed are
  both fetched; closed map to `ResourceState::Stopped` so `F` separates the
  console's Active/Closed tabs; default sort is active-first, then worst
  status, then last-updated. Affected resources are capped at
  `TA_REC_RESOURCES_CAP` (200) with a truncation note, and rows are grouped
  by `account_id · region`. **Per-account filtering is search**: the list
  API has no account filter, so the load does the console selector's
  client-side join itself — one `ListOrganizationRecommendationAccounts`
  per recommendation (buffer_unordered 4; fine because Priority lists are
  curated-small — do NOT copy this enrichment onto an unbounded list),
  names best-effort from `ListAccounts`, results into
  `TaRecommendation.affected_accounts` ("name (id)") feeding
  `search_text` — so `/prod` or `/123456789012` filters recommendations to
  the ones hitting that account. Enrichment failures stay silent (the row
  just isn't matchable by account; the lazy Accounts section still errors
  inline when viewed). The lifecycle `Update*` operations are mutations and
  are never called.
- **EventBridge** (`@events`) — six sub-tabs: Rules / Event Buses / **Archives**
  / **Replays** / **Schedules** / **Pipes**, three clients (events + scheduler +
  pipes). `EbEventBus` has a 3-section split pane (Overview / **Permissions** /
  Tags) — the resource policy is loaded eagerly by `ListEventBuses`, so
  Permissions pretty-prints it inline (no lazy fetch). Archives / Replays /
  Schedules / Pipes stream as error-tolerant batches after the rules (a
  scheduler/pipes permission gap records a warning, never breaks the core
  load). Archives + Replays are flat `details()` (source bus/archive ARN rows
  jump). **Schedules** (EventBridge Scheduler): `ListSchedules` summaries carry
  **no expression**, so the 2-section split pane (Overview / Target) is fed by
  one lazy `GetSchedule` (`lazy.eb_schedule_detail` keyed by ARN, triggered on
  drill-in — Overview itself needs it). **Pipes**: `ListPipes` already returns
  source/enrichment/target, so Overview is eager; Configuration + Tags read a
  lazy `DescribePipe` (`lazy.eb_pipe_detail` — filter patterns, role, logging,
  KMS, tags). `arn_jump_target` routes `events`/`scheduler`/`pipes` ARNs to the
  right sub-tab (`JumpView::Eb`).
- **RDS** (`@rds`) — eight sub-tabs: Instances / Clusters / **Snapshots** (3) /
  **Param Groups** (4) / **Option Groups** (5) / **Subnet Groups** (6) /
  **Proxies** (7) / **Global** (8), all streamed as best-effort batches after the
  instances+clusters core.
  Snapshots unify `DescribeDBSnapshots` + `DescribeDBClusterSnapshots`
  (self-owned) into one `RdsSnapshot` (**automated/awsbackup snapshots are
  `is_noise()`** so `a` hides the daily churn). The instance pane is Overview /
  Storage / Network / **Perf Insights** (key 4, lazy, only when PI is
  enabled; uses `dbi_resource_id`, not the DB id; PI has its own regional
  client `AwsClients::pi_client`. One `GetResourceMetrics` call for the last
  hour's `db.load.avg`, ungrouped (average, peak, sparkline) and by
  `db.wait_event`, is the one whose failure fails the section;
  `os.general.numVCPUs` is a **separate** silent call because the OS
  counters aren't on every engine and an unknown metric would fail the load
  query. Top SQL / users / hosts are `DescribeDimensionKeys`, each failing
  on its own; SQL is grouped by **`db.sql_tokenized`** (DocumentDB:
  `db.query_tokenized`) and partitioned by wait for the "mostly X" line.
  **Digests only in rows**: a concrete statement carries literal values, so
  `e` on a `#n` row resolves the digest's top `db.sql.id` in the window and
  `GetDimensionKeyDetails` returns its text into `$EDITOR` — PI details
  concrete statements, not digests. `ListPerformanceAnalysisReports` lists
  existing reports and is silent unless denied, since engines without
  on-demand analysis reject it. The PI console is retired in favour of
  CloudWatch Database Insights (mid-2026); the `pi` API stays, billed via
  CloudWatch, so this is one fetch per section open) / **Backups** (eager — retention/window/latest
  restorable + the DB's snapshots **filtered from sibling `RdsSnapshot` rows**,
  no fetch) / **Maintenance** (eager `PendingModifiedValues` pre-flattened in
  `from_sdk`, CA cert expiry, + lazy `DescribePendingMaintenanceActions`
  keyed by ARN — `lazy.rds_pending_maintenance`, shared with clusters) /
  **Events** (lazy `DescribeEvents`, the API's 14-day ceiling, newest-first
  capped `MAX_RDS_EVENTS=100`, `lazy.rds_events` keyed `kind:id`) / **Logs**
  (lazy `DescribeDBLogFiles` — the native error/postgresql.log.* files,
  newest-first capped `MAX_RDS_LOG_FILES=100`; **`e` on a "Log File" row**
  downloads its tail via `DownloadDBLogFilePortion` into `$EDITOR` — distinct
  from `t`, which tails the *CloudWatch export* when enabled) / Tags. The
  cluster pane mirrors it (Overview / Endpoints / Members / Backups /
  Maintenance / Events / Tags): Overview adds serverless-v2 ACU range, storage
  and replication; Members shows writer/reader roles (writer first). A
  non-empty pending-modifications list puts a ⚠ count in both headers.
  **Param Groups** unify instance + cluster groups (like snapshots;
  `default.*` are `is_noise()`): Overview / **Parameters** (lazy
  `DescribeDB(Cluster)Parameters`, `lazy.rds_parameters` keyed
  `RdsParamGroup::params_key` — user-overridden first under a "Modified"
  header, capped `MAX_RDS_PARAMETERS=500`, `·static` marks reboot-to-apply).
  **Option Groups** (`default:*` noise) and **Subnet Groups** are flat
  `details()` (complete as flat; subnet/VPC/SG rows jump via the generic
  classifier). Cross-tab jumps are label-keyed via `rds_row_jump_target`
  ("Writer"/"Reader"/"Source DB"/"Read Replica"/"Replica Source" → Instances,
  "Cluster"/"Source Cluster"/"Replication Source" → Clusters, "Snapshot" →
  Snapshots, "Parameter Group"/"Option Group"/"Subnet Group" → their
  sub-tabs, status suffixes stripped).
- **RDS zero-ETL integrations** (#393) — cluster pane **Integrations** section
  (after Events; RDS/Aurora only, DocDB/Neptune say so). Lazy
  `DescribeIntegrations` → `lazy.rds_integrations` keyed by cluster **ARN**.
  **No server-side filter**: the operation documents no filter names (the SDK
  lists none, unlike `DescribeExportTasks`' `source-arn`), and an unknown name is
  `InvalidParameterValue`, so it lists the region's integrations (paginated) and
  keeps `source_arn == cluster ARN` client-side. Not verified against a live
  account (the emulator lacks the op, neboto/emu#149): if AWS turns out to
  accept `integration-source`, move the filter into `fetch_rds_integrations`.
  The `    Target` row is label-keyed (`rds_row_jump_target` → `integration_target_jump`,
  one `match` on the ARN's service): provisioned Redshift `cluster:<id>` →
  Clusters; Serverless `namespace/<uuid>` → Workgroups by ARN, which resolves
  because `RedshiftWorkgroup::search_text` carries the namespace ARN (rows are
  workgroups, not namespaces). Other targets (S3 Tables later) stay plain —
  add an arm. Overview shows `Integrations  N (M active)` only once loaded.
- **RDS Extended Support** (#438) — the Overview `Support` row on instances and
  clusters, and the `@audit` check `rds-extended-support`. One paginated
  `DescribeDBMajorEngineVersions` per RDS-only load (before the instances; a
  failure warns, never fatal) → `EngineLifecycles`, joined onto each row as
  `support: Option<EngineSupportDates>` by `lookup(engine, version)` (longest
  dotted-prefix major: `8.0.35`→`8.0`, `5.7.mysql_aurora.2.11.2`→`5.7`,
  `14.10`→`14`). Dates live on the resource, so `@audit` stays a pure function
  over warm caches. Only mysql/postgres/aurora-* are looked up; commercial
  engines and MariaDB show nothing. `EngineLifecycleSupport` alone is NOT the
  answer (it defaults to `…-extended-support` even in standard support): the
  dates decide, and only `open-source-rds-extended-support-disabled` changes the
  outcome (past standard end → "ended", not charged). "Today" is injected
  (`EngineSupportDates::status`), never read inside. Aurora *instances* don't
  carry the setting: the pane reads the sibling cluster's `lifecycle_setting`;
  `@audit` skips cluster members and reports the cluster once. Charged row is
  `⚠`-prefixed (warning colour). Audit: Medium when charged, Low when standard
  support ends within 90 days.
- **RDS Global** (Global sub-tab, key 8, #401) — `DescribeGlobalClusters` is the
  last best-effort phase of the RDS-only load (one call; a denial warns). Flat
  `details()`, no split pane: members are `primary · <region>` /
  `secondary · <region>` rows (writer first) valued with the cluster name,
  parsed from the member ARN. Member keys are deliberately not the `Cluster` /
  `Writer` jump labels, since a secondary lives in another region and a
  same-region jump would resolve the wrong row. A recorded `FailoverState` adds a
  ⚠ Failover block. **Custom cluster endpoints** are a lazy `DescribeDBClusterEndpoints`
  on the cluster Endpoints section (`lazy.rds_cluster_endpoints`, keyed by
  cluster id), scoped by `DBClusterIdentifier` and filtered server-side to
  `db-cluster-endpoint-type=custom` so the built-in reader/writer don't repeat
  and "none" is an empty list, not an error. There is no `db-cluster-id` filter
  for this operation: AWS answers `InvalidParameterValue` (the first version
  used one; the emulator caught it). RDS clusters only: DocumentDB rows skip the hook and the block.
  An empty `static_members` means "every instance not excluded", rendered as
  `all instances`.
- **RDS Proxy** (Proxies sub-tab, key 7, #106) — `DescribeDBProxies` is the
  last best-effort phase of the load. Pane: Overview (eager — network, TLS,
  role, idle timeout, debug logging, auth entries) / **Targets** (lazy
  `DescribeDBProxyTargetGroups` → `DescribeDBProxyTargets` per group, keyed
  by proxy name in `lazy.rds_proxy_targets`). Auth entries carry a Secrets
  Manager **ARN** — shown, never resolved (the Secrets line in CLAUDE.md).
  Target rows are label-keyed for `rds_row_jump_target`: `Target DB` →
  Instances, `Cluster` → Clusters (a `TRACKED_CLUSTER` target has no health
  of its own; its instances do, so it reads `—`). `Debug Logging` on is a ⚠:
  AWS logs SQL statement text, sensitive values included. Targets are lazy,
  so `U` on an instance can't name the proxy in front of it — that would
  need the targets fetched per proxy at list time.
  **Endpoints** (#228): one region-wide `DescribeDBProxyEndpoints` (no proxy
  name) runs after the proxies, which are held back and sent as one batch so
  each carries its additional endpoints (the default endpoint is skipped: it's
  the proxy's own). That's list time rather than a lazy section on purpose:
  `security_group_ids()` merges the endpoints' groups, so `N` covers a
  cross-VPC read-only endpoint, and a lazy fetch can't feed a trait method.
  A failure warns, and the Endpoints section shows the error instead of "none".
  **Tags**: proxies and the three group kinds have no tags in their lists, so
  `@rds`, `@docdb` and `@neptune` are wrapped in `ListTimeTags` with
  `rds:db-proxy`, `rds:pg`, `rds:cluster-pg`, `rds:og`, `rds:subgrp`.
  Instances, clusters and snapshots keep their own list-time `TagList`.
  **ARN jump**: a proxy ARN is `db-proxy:prx-…`, the resource id, while
  `id()` is the name. `arn_jump_target` sends the whole ARN, and
  `resolve_pending_jump`'s last fallback matches an `arn:` target against
  a row's `search_text()` words, which carry the proxy's ARN. Any type whose
  search text carries its ARN gets the same jump. Metrics (`m`,
  `RDS_PROXY`): every EC2 instance serving the proxy publishes its own
  per-minute gauge, and AWS says to aggregate with Sum — so a 5-minute
  Sum is five minutes of readings. The connection rows are math
  (`{X}*60/$PERIOD`) over hidden Sum rows; Average would undercount a
  proxy served by several instances. Both latencies are **microseconds**
  (`/1000` to ms).
- **RDS blue/green** (#106) — not a sub-tab: one `DescribeBlueGreenDeployments`
  runs **before** the instance pages (so each streamed batch already carries
  it), keyed by both the source and the target ARN, and lands as a
  "Blue/Green Deployment" group on the instance or cluster Overview section:
  which side this is, status, and the other side's ARN (jumpable via the
  `rds` ARN classifier). A failure warns and the rows carry nothing. A
  deployment whose green side has been deleted after switchover keeps only
  the source key, which is the right answer. **Source/target are the
  pre-switchover sides** (the SDK's wording) and a switchover renames both,
  so a `SWITCHOVER_COMPLETED` deployment is labelled as history ("was blue —
  switched over"), never "blue — production". Completed and failed
  deployments stay listed until deleted, so when two name the same ARN the
  active one wins (`insert_blue_green`), not whichever page came last.
- **Route 53** (`@r53`) — sub-tabs Zones / **Records** / Health Checks.
  Zones stream first, then health checks stream as a second batch
  (`ListHealthChecks`, tags batched 10-at-a-time via `ListTagsForResources`).
  **Zone tags are batched the same way at list time** — `ListHostedZones`
  returns none, and without the eager fill `Resource::tags()` is empty for
  the ribbon / `tag:` filters / `U` / exports. **The tag APIs take the bare
  `Z…` id**, not the `/hostedzone/Z…` path `ListHostedZones` hands out:
  `GetHostedZone` and friends tolerate the path, `ListTagsForResource(s)`
  reject it, and the lazy bundle used to swallow that rejection into "No
  tags" (#26). `resolve_zone_tags` / `fetch_zone_tags` strip it; the bundle
  now carries `tags_error` and the Tags section renders it via `error_rows`.
  **Records is a real cross-zone list**, not a second view of the zones (it
  used to be: same type filter, the only difference was firing the selected
  zone's records fetch, which `Enter` on the zone already did). Each
  `R53Record` is a `Resource` — name column = FQDN (trailing dot stripped),
  the dim second column is the **value** (`resource_list::id_cell` special-
  cases records; the compound id `<TYPE> <name> [<set>] @<zone>` is a key,
  not a label), and `state()` is the record **type** so `F` cycles A / CNAME
  / TXT and `z`'s state sort groups by type. Rows are mirrored in from
  `lazy.r53_zone_records` — the same map the zone pane's Records section
  fills — by `App::sync_r53_record_rows` (keyed by zone id, idempotent),
  called on tab entry, after each zone's fetch lands, and from
  `handle_resources_fully_loaded` (a reload / watch swap rebuilds the list
  from zones + health checks alone, and after `r` the store is empty so the
  tab re-triggers). The sync re-stamps the cache when no load is streaming,
  so `@all` and the `U` lens see records. **Fetch shape**:
  `trigger_r53_all_records_load` inserts every zone key as Loading and walks
  them in ONE task **sequentially** — Route 53 throttles at 5 req/s
  account-wide; a hundred concurrent `ListResourceRecordSets` would mostly be
  SDK retries — sending a hand-built `Event::Lazy` per zone whose closure
  applies to the map *and* syncs. Budgets: zones over
  `MAX_R53_TAB_ZONE_RECORDS` (3 000; the count is free from
  `ListHostedZones`) and zones past `MAX_R53_TAB_ZONES` (100) per trigger
  are skipped, counted in `App.r53_records_skipped`, and named in the tab
  strip + the empty state; the zone pane still loads any of them on demand.
  `⏎` on a record opens its split pane: **Details** (the old flat
  `details()` rows — the section keeps that name because `neboto get`
  scripts key on it) / **Test answer** (`TestDNSAnswer`, **`x`-gated**, no
  on-enter hook: each press invalidates and re-asks, so a weighted set
  resamples, and the flat view's trigger sweep never fires it). It asks from
  Route 53's default resolver; a resolver-IP / EDNS-client-subnet input is a
  follow-up. The answer is compared with the record's own values (`✓
  matches`, or "another answer" for a routing-policy record — a different
  set member or a failover); alias records have nothing to compare. The op
  is on the read-only guard's `ALLOW_OPS` (its verb is `test`). `Zone ID` jumps to the zone
  (`r53_row_jump_target`, record-selected only — the zone's own Info row has
  the same label), `Health Check` to the check, and `Alias Target` /
  `Target` (a CNAME's single value) to where the hostname leads:
  `R53Record::dns_target` recognises ELB DNS names (name recovered by
  stripping `dualstack.`/`internal-` and the generated `-<suffix>`; ALB
  suffixes are decimal, NLB hex, so ≥8 hex-digit tail), `*.cloudfront.net`,
  S3 website endpoints (bucket = record name for an alias, embedded for a
  CNAME), and `*.awsglobalaccelerator.com`. Load balancers resolve by exact
  name → detail pane; the others land on the filtered list (a
  distribution's `name()` is its first alias, not the `d….cloudfront.net`
  domain). `references()` emits the derived LB name / bucket alongside the
  raw hostname because whole-token matching can't see `my-alb` inside
  `my-alb-1234567890.…` — that pair is what makes `U` on a load balancer list
  the DNS names pointing at it — plus the record's own `Name`, so `U` on a
  CloudFront distribution whose alias *is* the name finds it. Timeline (`W`)
  keys on the **zone** (`ChangeResourceRecordSets` is logged against the
  hosted zone). No per-record console deep link exists; `console_url` opens
  the zone's record list.
  `R53HealthCheck` split pane: Overview / Status (lazy `GetHealthCheckStatus` —
  per-region observations — plus `GetHealthCheckLastFailureReason` in the
  same bundle, best-effort, as a newest-first "Last failure per checker"
  group: the healthy-now-but-flapped case) / Tags. `m` metrics use the **global** `AWS/Route53`
  namespace (dim `HealthCheckId`) queried in us-east-1 like CloudFront.
  Disabled checks show a dimmed state; calculated/alarm checks report no
  per-region status. `R53HostedZone` split pane:
  **Overview** / Records / **Sharing** / **Info** / Tags. Overview is the
  zone's id/name/type/comment, a summary off the detail bundle (records vs.
  the limit, DNSSEC, query logging, name servers or VPC associations, `⚠`
  rows only for DNSSEC needing action or ≥90% of the record limit), then
  the first 8 records in the Records tab's row format. Its hook fetches the
  bundle and the records — except for a zone over
  `MAX_R53_TAB_ZONE_RECORDS`, whose paging (5 req/s) waits for the Records
  tab. The query-log group row is `⏎`-jumpable only when the group's region
  (us-east-1 in practice) is the current one: a jump can't switch region.
  Overview, Sharing, Info and Tags share one
  lazy bundle (`fetch_zone_detail`, `lazy.r53_zone_detail` keyed by zone id
  — the same bundling Resolver endpoints/rules use): `GetHostedZone` for
  **every** zone now (name servers off the delegation set; VPC associations
  for private zones), `ListVPCAssociationAuthorizations` (private), `GetDNSSEC`
  (public only — it errors on private zones), `ListQueryLoggingConfigs`,
  `GetHostedZoneLimit` (`MAX_RRSETS_BY_ZONE`, so Info shows `n / 10000 (x%)`
  with a `⚠` from 90%), and `ListTagsForResource`. Only the sharing calls
  are fatal; the Info extras are best-effort and degrade to `· status
  unavailable` / `✗ not enabled` rows. **Sharing** (private zones only —
  public zones short-circuit to "not shared") answers "who is this
  zone shared to": `GetHostedZone`'s `VPCs` list (live associations) plus
  `ListVPCAssociationAuthorizations` (cross-account VPCs authorized but not
  necessarily associated — AWS never auto-deletes the authorization once
  used, so a VPC can appear in **both** groups; that overlap is flagged inline
  as a dangling-authorization warning, not treated as an error). Neither API
  reports the owning account, only VPC id + region, so rows are labeled by id
  only; same-region VPC ids are `Enter`-jumpable via the generic `vpc-`
  classifier, cross-region ones are shown as plain text (no bespoke
  cross-region jump — that's a deliberate simplification, not an oversight).
  **Query-log tail**: `t` on a zone tails its query-log group, which lives in
  **us-east-1** regardless of the current region — the region is parsed from
  the config's log-group ARN (`parse_log_group_arn`) and passed as the tail's
  region override, the CloudTrail-trail precedent. The group is only known
  after the Info bundle loads, so `supports_log_tail` (and the `t` hint) turn
  on then; pressing `t` earlier explains which of the two it is (not loaded
  vs. logging off).
  **Record routing policy.** `R53Record` used to carry only name/type/TTL/
  values/alias, which meant every record in a weighted, latency, failover or
  geolocation set rendered as an *identical* row — the set identifier is the
  only thing distinguishing them, and it was dropped. All the discriminators
  now come off the same `ListResourceRecordSets` response (zero extra calls):
  `set_identifier`, `weight`, `region`, `failover`, `geo_location`,
  `geo_proximity`, `cidr_routing`, `multi_value_answer`, `health_check_id`,
  `traffic_policy_instance_id`, plus the alias `evaluate_target_health`.
  `routing_policy()` names the policy by which discriminator is populated
  (exactly one ever is); `routing_summary()` renders the `↳ weighted · set
  "blue" · weight 10` annotation line under the table row, and returns `None`
  for a simple record so the common case stays a single line. Two details
  worth keeping: weight **0** is spelled out as "never served" (it is a
  deliberate drain, not a missing value), and a geolocation `country_code` of
  `"*"` is Route 53's catch-all marker, rendered "default (everywhere else)"
  rather than a literal asterisk. The health-check id is emitted as a
  **labelled** `("      Health Check", id)` row rather than a `↳` annotation
  precisely so `App::r53_row_jump_target` can key on the label and send `⏎` to
  the Health Checks sub-tab — bare check ids are UUIDs with no prefix for the
  generic classifier to recognize. Renaming that row kills the jump silently.
  **Pagination** (`fetch_zone_records`, shared by the pane and the tab): the
  manual `ListResourceRecordSets` loop once advanced only `start_record_name`
  + `start_record_type`. When a page boundary falls *inside* a set of
  weighted/latency records — which all share one name and type — those two
  markers restart at the top of the set and the loop never advances. It also
  carries `start_record_identifier` (the response's `next_record_identifier`),
  with a non-advancing-marker guard breaking the loop if all three repeat.
- **Route 53 zone pane, Records section** — rows are `TYPE relname : value ·
  ttl` with the name **zone-relative** (`R53Record::relative_name`: `@` apex,
  `www`, `*.dev`). The FQDN repeated the zone on every row and one long name
  dragged the adaptive key column to `KEY_COL_MAX`, leaving values ~18
  columns in a split pane (#17 follow-up). `⏎` on any record row opens the
  record's own pane on the Records tab (`r53_zone_record_row_target`,
  resolved against the zone's loaded records — members of a weighted/latency
  set share the key, so the row value picks between them); the same-service
  jump path calls `enter_r53_records_tab` because the tab's rows come from
  the lazy map, not the list load, and `R53Record::search_text` leads with
  the compound id so the pending jump survives the fuzzy filter. Values
  longer than the pane still clip — wrapping is #23.
- **Route 53 Resolver** (`@resolver`) — rule detail fetch **must** pass the
  `ResolverRuleId` filter to `ListResolverRuleAssociations`. `rslvr-` id jump
  routing is checked longest-prefix-first: `rslvr-rr-` (rule ids) → the Rules
  sub-tab, else the bare `rslvr-` (`in-`/`out-` endpoint ids) fallback → the
  Endpoints sub-tab — checking the bare prefix first would misroute rule ids.
  **Delegation (2025-06)**: a DELEGATE rule has an outbound
  `resolver_endpoint_id` but **no** `target_ips` (the API rejects them) — its
  payload is `delegation_record`, so don't key "has an endpoint" on
  `rule_type == FORWARD` (that hid every DELEGATE rule's endpoint once); use
  `ResolverRule::uses_endpoint`. `INBOUND_DELEGATION` is a third endpoint
  direction, Do53-only, sharing the console's inbound-endpoints route.
  `TargetAddress` carries *either* `ip` or `ipv6` — an IPv6 target has an
  empty `ip`, which is why targets are kept as `ResolverTarget` structs and
  formatted by `Display` (pre-formatting `ip:port` rendered them as `:53`).
  The endpoint pane's Rules section is zero-API: it filters the sibling rule
  rows by `resolver_endpoint_id` (only outbound endpoints carry rules).
- **Route53 Profiles** (`@profiles`, `route53profiles.rs`) — standalone
  regional single-list service (same regional rationale as Resolver: a
  Profile bundles DNS config for VPCs in one region). `ListProfiles` returns
  only thin summaries (id/arn/name/share_status); the split pane's four
  sections (Overview / **VPCs** / **Resources** / Tags) share **one** lazy
  fetch (`fetch_profile_detail`, `lazy.r53_profile_details` keyed by profile
  id — `GetProfile` for status/owner/times, `ListProfileAssociations` for VPC
  associations, `ListProfileResourceAssociations` for the DNS resources
  bundled into the profile: private hosted zones, Resolver rules, or DNS
  Firewall rule groups). A VPC association's `resource_id` is actually the
  VPC's **ARN**, not a bare id — rendered as-is, since the generic classifier
  tokenizes on non-alphanumeric characters and finds the embedded `vpc-…`
  token regardless. A bundled resource's `resource_type` is a free-text
  string, shown verbatim; only hosted-zone and Resolver-rule ARNs are
  Enter-jumpable (DNS Firewall rule groups aren't modeled as their own
  resource in this app, so those rows just display). There is **no** reverse
  lookup ("which profiles include this VPC/zone") — `ListProfileResourceAssociations`
  only filters by `profile_id`/`resource_type`, never by a resource ARN, so
  that query would require enumerating every profile; not worth the cost.
  Hosted-zone ARN jumping (`arn:aws:route53:::hostedzone/Z…` → the Zones
  sub-tab, reconstructing the `/hostedzone/ID` form `R53HostedZone::id()`
  actually stores) was added to `arn_jump_target` as part of this work — it
  didn't exist before and nothing else in the app referenced a hosted-zone
  ARN.
- **Transfer Family** (`@transfer`) — N+1 streaming load (`DescribeServer` per
  server); Users lazy. `m` metrics (`AWS/Transfer`, dim `ServerId`):
  bytes/files in+out and on-upload workflow success/failure.
- **Cognito Security / Federation / identity-pool Roles** (#419) — three lazy
  sections. Security = `GetUserPoolMfaConfig` + `DescribeRiskConfiguration`
  (pool level: no client id, so per-client overrides are not shown); each half
  fails alone as a `⚠` row, and an unconfigured pool reads "Not configured".
  SMS/email message templates and the SMS external id are left out; the SMS
  SNS role ARN is shown (it jumps). Federation = `ListIdentityProviders`
  (name + type only) + `ListResourceServers` with scopes, capped at
  `MAX_COGNITO_FEDERATION`. **`DescribeIdentityProvider` is never called**:
  its `ProviderDetails` can include the provider's client secret. The identity
  pool became a split pane (Overview / Roles / Tags): Roles =
  `GetIdentityPoolRoles`, the authenticated and unauthenticated role ARNs
  (jump to IAM) plus per-provider role mappings (Token or Rules). Log delivery
  and multi-region replicas were left out.
- **Cognito user-pool Groups** (#106) — a lazy section on the **pool**
  pane, inverted from the group side: `ListGroups` (capped
  `MAX_COGNITO_GROUPS=50`) + one `ListUsersInGroup` page per group
  (`MAX_COGNITO_GROUP_MEMBERS=60`, the API's page max; `buffered(4)`).
  Both caps say so in the section when hit. It lives on the pool rather than
  the user because the per-user route, `AdminListGroupsForUser`, is one call
  per user and an `Admin*` action — **never** call it. A single group's
  member call failing renders `⚠` on that group's Members row only. Member
  rows show the email (or phone) when the username is the user's `sub` — an
  email/phone sign-in pool's usernames are UUIDs (`member_label`). Groups
  sort by precedence (lower wins when a user's groups carry IAM roles); the
  role ARN row jumps via the IAM classifier. A **member row** (`"    {label}"`)
  jumps to the user on the Users tab (`cognito_row_jump_target`, #230): it's
  matched against the pool's loaded members and jumps by the stored
  `username`, never the row text, which may be the email. The Users list is
  capped at `MAX_COGNITO_USERS=500` across all pools, so a member past the cap
  isn't there: the jump says so in the status bar instead of landing on
  row 0. Don't rename the member row's shape without the classifier.
- **AppSync** (`@appsync`, `appsync.rs`, **aws-sdk-appsync**) — single list of
  **GraphQL APIs** (standard + merged); Event APIs (`ListApis`, channel
  namespaces) are not listed yet. `ListGraphqlApis` returns the full config, so
  there is no per-API describe; everything below the API is lazy.
  **Resolvers have no API-wide list**: `ListResolvers` takes a `typeName`, so
  the section runs `ListTypes` (SDL, to tell object types from enums/inputs —
  only `type`/`extend type` definitions can carry resolvers) then one
  `ListResolvers` per type, 4 in flight, capped at `MAX_RESOLVER_TYPES=100`
  with the root types walked first so the cap never drops one. Roots are
  Query/Mutation/Subscription unless the schema renames them: only when the
  cap would cut (more than 100 object types) does the section also read the
  SDL (`GetIntrospectionSchema`) for its `schema { query: … }` block
  (`schema_roots`, best-effort; a failure keeps the defaults). Under the cap
  every type is walked anyway, so renamed roots then just sort by name (#211).
  The cut and any per-type failure render as `⚠` rows in the pane. The
  Resolvers hook also fires Functions so pipeline steps read by name rather
  than function id. **API keys are redacted at ingestion**
  (`mask_api_key_id`, `da2-…wxyz`): the key *id* is the credential a client
  sends as `x-api-key`, so it never reaches `App` — no reveal, no copy, no
  export (deliberately unlike the Secrets Manager `x` reveal). RDS data
  sources show the credentials *secret ARN* only, never resolved. Jumps:
  `User Pool` / `DynamoDB Table` / `OpenSearch Domain` / `Log Group` rows
  are label-keyed (`APPSYNC_ROW_*`, `appsync_row_jump_target`); the OpenSearch
  domain is parsed off the endpoint hostname (`search-<domain>-<hash>.…`,
  hash = last hyphen segment). Those three rows switch region with the jump
  when the API names another one (pool `awsRegion`, data source region —
  `appsync_row_jump_region`). Lambda / role / WAF / RDS-cluster / event-bus
  rows are ARNs and use the generic classifier. `e` on Schema opens the SDL;
  on Resolvers / Functions it opens every resolver's code (JS, or the VTL
  request/response templates) in one file. Not yet: `m` (AWS/AppSync,
  dim `GraphQLAPIId`) and `t` on `/aws/appsync/apis/<id>`.
- **Step Functions** (`@sfn`, `step_functions.rs`) — sub-tabs **State
  Machines** / **Executions**. `ListStateMachines` streams first, then a
  best-effort execution phase: `ListExecutions` per **STANDARD** machine
  (EXPRESS retains none), `buffer_unordered(8)`, capped
  `MAX_EXECUTION_MACHINES=100` × `MAX_EXECUTIONS_PER_MACHINE=25`, each batch
  sorted newest-first; both caps and any per-machine
  failure warn rather than erroring. **Executions are first-class
  resources**, not rows inside the machine's pane — that's what makes "which
  workflow is running / what broke" a list operation. `SfnExecution::name()`
  is `<machine> / <execution>` (the sub-tab spans every machine, so a bare
  UUID doesn't identify a row — hence the `misnamed_getters` allow),
  `is_noise()` = SUCCEEDED, and **`f`** cycles an
  All/Running/Failed status filter (the ECS Tasks precedent) on top of the
  generic `a`/`F`/`z`. Execution split pane: **Overview** (status, duration —
  elapsed for a running one — state-machine ARN jump, map run, failure
  error+cause, redrive) / **Input** / **Output** (both lazy
  `DescribeExecution`, `lazy.sfn_exec_details`; `e` is section-gated to open
  the raw JSON payload, since these blobs outgrow the pane; an oversized
  payload written to S3 is flagged, and a missing output distinguishes
  "still running" from "failed") / **History** (lazy `GetExecutionHistory`,
  `lazy.sfn_history`). History fetches with **`reverse_order(true)`** and
  keeps the newest `MAX_HISTORY_EVENTS=1000` — a cap that dropped the *tail*
  would drop the failure. It renders two views of one fetch: a derived
  **States** timeline (`build_spans` pairs StateEntered/StateExited, closing
  the newest open span of that name so Map/Parallel branches don't
  cross-match, and attaches the invoked resource + error of whatever
  happened while the state was open) — the span with no exit is what the
  execution is doing *right now* — over the raw **Events** stream. The state
  machine's own **Executions** section filters **sibling** `SfnExecution`
  rows (zero fetch, the Vpc-Subnets pattern) and its ARN rows jump into the
  execution's pane; Details gained the logging block (level, log group,
  execution-data flag, X-Ray) — the same group **`t`** tails.
  `t` resolves it from `DescribeStateMachine` asynchronously
  (`Src::SfnStateMachine` → `resolve_sfn_log_group`, WAF-shaped) unless a
  Details/Definition visit already cached it, and an execution's `t` tails
  its **state machine's** group (executions have none of their own — `s`
  flips to search to narrow by ARN). Logging is OFF by default on Step
  Functions, so both the section and the `t` failure say so explicitly. The
  `"states"` arm in `arn_jump_target` routes `stateMachine:` ARNs (by name,
  version/alias suffix stripped) and `execution:` ARNs (by full ARN — the
  execution's `id()`) to the right sub-tab via `JumpView::Sfn`. `m` stays
  state-machine-only (`AWS/States`, dim `StateMachineArn`).
- **Kinesis** (`@kinesis`, `kinesis.rs`) — sub-tabs **Data Streams** / **Firehose**
  (both in one file, one `ServiceType`, error-tolerant per type). Data Streams
  stream first (N+1 `DescribeStreamSummary`, Details/Consumers/Tags split pane);
  Firehose streams as a second batch (`ListDeliveryStreams` has no fluent
  paginator — hand-rolled `has_more_delivery_streams` loop — then N+1
  `DescribeDeliveryStream`). `FirehoseStream` 4-section split pane Overview /
  Destination / Processing / Tags(lazy). `parse_destination` flattens the SDK's
  per-destination-type union (Extended S3 / S3 / Redshift / OpenSearch / HTTP /
  Splunk / Snowflake / Iceberg / Elasticsearch / OpenSearch Serverless) into
  rows. Every arm must read logging, buffering and processors: a skipped field
  renders as "Not enabled" (#481), so a type neboto doesn't know goes through
  `unread_reason()` and says "not read". Buffering is the destination's own;
  the backup bucket's goes in the `S3 Backup` group. Only Redshift has no
  hints of its own and uses its intermediate bucket's. Rows — source (Kinesis/MSK ARN),
  destination ARN (bucket / domain), and each processor's transform-Lambda ARN
  are jumpable via the generic ARN classifier. Overview shows failure reason
  (when `*_FAILED`), encryption, and the CloudWatch error-logging group;
  Destination adds data-format conversion (Parquet/ORC), dynamic partitioning,
  and source-record S3 backup; Processing lists the record processors (Lambda
  transform + params, metadata extraction, etc.). **`t`** live-tails the error
  log group (`error_log_group()` from the destination's
  `cloud_watch_logging_options`, resolved synchronously like Lambda/RDS). `m`
  metrics (`AWS/Firehose`, dim `DeliveryStreamName`): incoming records/bytes,
  delivered records, DeliveryToS3.Success, **DataFreshness** (delivery-lag
  health signal), throttled records. **Snowflake end of support** (#469): AWS
  retires the destination on 2027-12-15 (new customers from 2027-01-14). The
  date is a constant (`snowflake_support_ends`), since no API returns it; it
  feeds the `Support` / `Migration` rows and the `@audit` check
  `firehose-snowflake-eos` (low, medium in the last 90 days, high once ended).
  AWS doesn't say what happens to a stream after the date, so the text doesn't
  either. That check put Kinesis in `audit::SOURCES`, and is why a failed
  `DescribeDeliveryStream` warns instead of dropping the stream silently.
  Remove all of it once the destination type is gone.
- **Athena** (`@athena`, `athena.rs`) — browse-only, one `ServiceType`, five
  sub-tabs streamed as sequential error-tolerant batches (a permission gap or a
  federated-catalog failure records a status message and moves on):
  **Workgroups** (`ListWorkGroups` → N+1 `GetWorkGroup`; split pane Overview /
  Configuration / Tags(lazy `ListTagsForResource` — the tag ARN is built in
  `trigger_athena_workgroup_tags_load` from `account_id` + region since the SDK
  returns none)), **Data Catalogs** (`ListDataCatalogs`, flat `details()`),
  **Databases** (`ListDatabases` per discovered catalog, keyed `catalog/db`;
  split pane Overview / Tables(lazy `ListTableMetadata` — columns, partition
  keys, table type, `location`)), **Recent Queries** (`ListQueryExecutions` per
  workgroup capped → `BatchGetQueryExecution` chunks of 50; split pane Overview /
  Query / Statistics — status, **data scanned** cost proxy, per-phase timing,
  result-reuse), **Saved Queries** (`ListNamedQueries` → `BatchGetNamedQuery`;
  split pane Overview / Query). No query execution; SQL renders inline as
  plain content lines (`push_sql_lines`) — `e`/copy get the full text. `m` on a
  **workgroup** charts `AWS/Athena` (dim `WorkGroup`): data scanned, total/
  engine/queue/planning time (empty when the workgroup has metric publishing
  disabled). No `DPUConsumed`: AWS publishes it only under
  `CapacityReservation`, never `WorkGroup`, so per workgroup it was always
  empty (#341). `fmt_bytes`/`fmt_millis` helpers
  live in `athena.rs` (details_pane has its own `fmt_bytes`).
- **Glue** (`@glue`, `glue.rs`) — browse-only, one `ServiceType`, nine sub-tabs (keys 1-9; the first five are Databases/Tables/Crawlers/Jobs/Job Runs, then **Triggers**, **Workflows**, **Connections**, **Data Quality**, flat `details()` lists, except Data Quality rulesets). Triggers: `GetTriggers`; the schedule/conditional predicate/actions live there, not on the job (a job pane doesn't link to its triggers yet). Workflows: `ListWorkflows` then `BatchGetWorkflows` (25 names max, `IncludeGraph`) — the last run, its action counts and the graph come in the one call, so no `GetWorkflowRuns`; state is the last run's status. **Connections: `GetConnections` is always called with `HidePassword(true)`, and `is_credential_property` additionally drops any property whose key looks like a credential (PASSWORD, SECRET, TOKEN, ENCRYPTED_*, KEYTAB, CERT_STRING…) — the pane says how many were hidden. `SECRET_ID` and `*_ARN` keys and the auth config's secret ARN are references and are shown, never resolved.** Data Quality: `ListDataQualityRulesets` + a split pane (Overview / Rules / Tags) whose Rules section is a lazy `GetDataQualityRuleset` (`lazy.glue_dq_rules`, keyed by name) — never fetched at list time. `ListDataQualityResults` deliberately not built: it filters by data source or job, not by ruleset, and returns only ids and start times (no score), so a per-ruleset Results view would be wrong or an N+1 `GetDataQualityResult`. The original five sub-tabs are
  streamed as sequential error-tolerant batches (a permission gap on any one API
  records a status and moves on). **All sub-tabs load eagerly — no lazy sections,
  so no `*State` HashMaps or `*Loaded` events.** Tags arrive at list time
  (`ListTimeTags`, `tag:GetResources`, #179) and render in the crawler and job
  panes' Tags sections (databases are flat, so `details()` carries them). **Databases** (`GetDatabases`,
  flat `details()`); **Tables** (first-class + fuzzy-searchable, an N+1
  `GetTables` per database **capped at `MAX_TABLES=2000`** total — when hit it
  logs how many databases went unscanned; split pane Overview / Schema (columns +
  partition keys) / Storage (SerDe, location, formats)); **Crawlers**
  (`GetCrawlers`; split pane Overview / Targets / Configuration — `target_rows`
  is pre-flattened in `from_sdk` across S3/JDBC/DynamoDB/Catalog/Delta/Iceberg/
  Mongo targets so `s3://` paths render jumpable); **Jobs** (`GetJobs`; split pane
  Overview / Command / Arguments); **Job Runs** (an N+1 `GetJobRuns` per job
  capped at `MAX_JOB_RUNS_PER_JOB=20`, most-recent-first like the ECS
  stopped-task window; split pane Overview / Arguments — state, duration,
  **DPU-hours** cost proxy, error). **`t`** on a job run tails its CloudWatch log
  group (`log_group()` → the run's own group or `/aws-glue/jobs/output`, stream =
  run id) via the synchronous `Src::Group` log-tail path. `m` on a **job**
  charts the `Glue` namespace (no `AWS/` prefix; dims `JobName`/`JobRunId=ALL`/
  `Type=count`, Maximum stat — the aggregates are cumulative counters): bytes/
  records read, elapsed time, completed/failed tasks, stages. Empty unless the
  job has **job metrics enabled**. Duration renders via the details_pane-local
  `fmt_secs`.
- **SES** (`@ses`, `ses.rs`, **sesv2**) — browse-only, one `ServiceType`, three
  sub-tabs streamed as sequential error-tolerant batches. **Identities**
  (`ListEmailIdentities` summaries enriched by an N+1 `GetEmailIdentity`;
  split pane Overview / DKIM / MAIL FROM / Tags — verification, DKIM
  status+tokens, custom MAIL FROM, feedback forwarding, tags all come from the
  one `GetEmailIdentity`, so no lazy sections); **Configuration Sets**
  (`ListConfigurationSets` + N+1 `GetConfigurationSet` — split pane Overview
  (sending/reputation/TLS/tracking/suppression/VDM posture; `state()` flags a
  sending-paused set) / **Event Destinations** (lazy
  `GetConfigurationSetEventDestinations`, `lazy.ses_event_dests` keyed by set
  name) / Tags); **Suppression List**
  (`ListSuppressedDestinations` — address/reason/last-update, flat; state is
  `Unavailable` so bounced/complained addresses read as a warning). **Account
  posture** (send quota, sending enabled, production access) is a one-shot
  `GetAccount` in phase 0 delivered on `Event::SesAccountLoaded` into
  `App.ses_account` and folded into every identity's Overview (the single lazy-ish
  bit; **a zero-identity account won't surface it** — documented limitation). `m`
  charts **account-wide** `AWS/SES` metrics (Send/Delivery/Bounce/Complaint/
  Reject/RenderingFailure, and the bounce / complaint rates against SES's
  review and pause thresholds) — **no dimensions**, so the same set serves any
  SES row (`metrics::SES_ACCOUNT`; its `a` lists only `AWS/SES`).
- **MSK** (`@msk`, `msk.rs`, **aws-sdk-kafka**) — browse-only, single-list of
  Kafka clusters (provisioned **and** serverless) with an Overview / Networking /
  Monitoring / Config / Tags split pane. The load is a **single** paginated
  `ListClustersV2` — it already returns the full nested `provisioned`/`serverless`
  config (broker type/count, storage, auth modes, encryption, subnets/SGs, open
  monitoring), so **no N+1 describe**. `from_sdk` flattens both cluster-type
  unions into one `MskCluster` (serverless populates only subnets/SGs + SASL/IAM
  auth). **Config** is the one lazy section: `DescribeConfigurationRevision`
  (`lazy.msk_config` keyed by cluster ARN) prints the applied `server.properties`;
  clusters with no custom configuration (serverless / defaults) short-circuit to
  "using MSK defaults" with no fetch. Networking rows render subnet-/sg- ids as
  key-value rows so the generic classifier makes them jumpable. `m` metrics
  (`AWS/Kafka`, dim `Cluster Name`): GlobalTopicCount / GlobalPartitionCount
  (cluster-level), plus **per-broker** BytesInPerSec / BytesOutPerSec / KafkaData
  LogsDiskUsed aggregated across brokers with the **SEARCH/SUM** (and MAX for
  disk) `GetMetricData` pattern Network Firewall uses — the schema form
  (`{AWS/Kafka,"Cluster Name","Broker ID"}`) restricts the search to broker-level
  series so per-topic series don't double-count. **Brokers** section (lazy
  `ListNodes`, `lazy.msk_brokers` keyed by cluster ARN): per broker the client
  IP, ENI and subnet (key-value rows, so the ENI/subnet jump), instance type,
  Kafka version and endpoints — the "which broker is 10.0.3.17?" answer.
  Controller/ZooKeeper nodes are skipped; serverless clusters have no brokers
  and never call (`MskCluster::is_serverless`).
- **DMS** (`@dms`, `dms.rs`, **aws-sdk-databasemigration**) — browse-only,
  four sub-tabs **Tasks / Replication Instances / Endpoints / Serverless**.
  **SDK pin**: added at `1.120.0`, the newest release whose `aws-smithy-types`
  requirement (^1.6.2) fits the locked set — 1.123+ want 1.6.3+/1.8 and drag
  the lock into the unbuildable smithy refresh (see RELEASING.md). Bump it
  with the rest of the SDK, not on its own.
  **Load**: instances + endpoints + `DescribeConnections` first (their names
  label task rows, joined by ARN at load time), then tasks, then serverless
  `DescribeReplicationConfigs` joined to `DescribeReplications` by config ARN
  (a config never started has no replication → state "not started"), then
  **one batched `ListTagsForResource`** over every ARN (`ResourceArnList`,
  chunks of 50 — tags are not on the Describe responses). Everything is sent
  in one batch once tags land; DMS accounts are small. A total failure of
  tasks + instances + endpoints is a `ResourceLoadError`; any one failing is a
  warning. **ids are ARNs** (`id()` = ARN, `name()` = identifier): the
  user-facing identifier isn't unique across types and the metrics/log keys
  need the ARN's resource id anyway. `arn_jump_target` routes `dms` ARNs
  (`task:` / `rep:` / `endpoint:` / `replication-config:`) to
  `JumpView::Dms(view)` — the view must travel with the target, because a
  same-service jump keeps the current sub-tab and its type filter hides the
  row (`align!` only runs for `@all` / refs-lens jumps). The jump searches
  by ARN, so every DMS `search_text()` includes the ARN.
  **Status**: DMS leaves a task that died at `stopped` and says why only in
  `StopReason` (`… FATAL_ERROR …`), so `stopped_on_error()` reads the reason
  and paints the row red as **"stopped (error)"**; an endpoint with a failed
  connection test reads **"connection failed"**. Rows needing attention sort
  first. **Sections**: task Overview (stop reason, last failure, progress,
  source/target/instance with jumpable ARN rows, CDC positions, logging) /
  **Tables** (lazy `DescribeTableStatistics`, capped 1000, errored tables
  first and `✗`-marked) / **Assessments** (lazy premigration runs, newest
  first, result counts + the S3 report location) / Settings (table mappings +
  task settings pretty-printed) / Tags. Instance: Overview / Network / Tasks
  (**sibling-filtered**, no fetch) / Tags. Endpoint: Overview / Connections /
  Used by (sibling tasks + serverless) / Tags. Serverless: Overview / Capacity
  (DCU range, provisioned now) / Tables (lazy
  `DescribeReplicationTableStatistics`) / Settings / Tags.
  **Credentials**: some engine settings blocks carry `password` — never read;
  only `secrets_manager_secret_id` is kept, shown as a reference.
  **`m`**: `AWS/DMS`. A task is dimensioned by `ReplicationInstanceIdentifier`
  (the instance **name**) **+** `ReplicationTaskIdentifier` — the task's
  opaque **resource id** (ARN suffix), not its identifier; CDC latency
  source/target, incoming changes, full-load rows/s. An instance takes the
  first dim only: CPU, freeable memory, free storage, swap. A task whose
  instance wasn't listed has no metrics (the dim is unknown).
  **`t`**: a task with `Logging.EnableLogging` writes to log group
  `dms-tasks-<instance id>` stream `dms-task-<task resource id>`; derived, no
  lookup. Serverless replications have no tail yet.
  **`C`**: tasks/serverless offer `start … resume-processing` and `stop`
  (Change); endpoints offer `test-connection` per instance they've been
  tested from. Never `reload-target`, never a delete.
- **DataSync** (`@datasync` / `@sync`, `datasync.rs`, **aws-sdk-datasync**) —
  browse-only, three sub-tabs **Tasks / Locations / Agents** (#96).
  **SDK pin**: an unpinned add resolved to `1.124.0` against the current
  lock without moving any smithy/runtime crate. Bump it with the rest of the
  SDK, not on its own.
  **Load**: `ListLocations` first (the entry already carries the URI, and
  URIs label the task rows — joined by ARN at load time), `ListAgents` +
  `DescribeAgent` each, then `ListTasks` + `DescribeTask` each, both at
  `buffered(5)` (DataSync's control plane throttles early); locations and
  agents go out in one batch, tasks stream in chunks of 25. A failed
  describe keeps the row from its **list entry** (`described = false`, the
  Overview says so) and the failures fold into one warning — never one per
  task. All three lists failing is a `ResourceLoadError`; any one is a
  warning. **Tags** come from `ListTimeTags` (`tag:GetResources`, type
  `datasync`) — DataSync's own `ListTagsForResource` is per ARN, which would
  be a second N+1; `list_tags_slot` is the full ARN.
  **ids are ARNs** (`id()` = ARN), as in DMS: `arn_jump_target` routes
  `datasync` ARNs (`task/` / `location/` / `agent/`) to
  `JumpView::DataSync(view)`, and an **execution** ARN
  (`task/<id>/execution/<id>`) lands on its task — executions have no rows
  of their own. Every `search_text()` includes the ARN (the jump searches by
  it). EC2 ARNs the API hands back (task ENIs, agent / location subnets and
  security groups) are shown as their **id** (`arn_tail`) so the id-prefix
  jump follows them; `arn_jump_target`'s `ec2` arm only knows instances.
  **Locations have no type field**: `LocationKind::from_uri` reads the URI
  scheme (`s3` `efs` `nfs` `smb` `hdfs` `object-storage` `azure-blob` `fsxl`
  `fsxw` `fsxz` `fsxn-*`), and that also picks the `DescribeLocation<Type>`
  call. An unknown scheme is `Other`: listed, no Configuration fetch, no `C`
  read command. Locations are **stateless** (no lifecycle in AWS).
  **Executions are not a sub-tab** — `ListTaskExecutions` returns only ARN +
  status, so a cross-task tab would be an N+1 over all history. They are one
  lazy fetch per task (`lazy.datasync_executions`, keyed by task ARN): every
  listed ARN, then `DescribeTaskExecution` for the **last 30 listed**
  (`MAX_EXECUTIONS`), sorted newest-first by start time. That **assumes
  the list is oldest-first** — the API doesn't document an order and this
  wasn't checked against a live account. It only matters past 30
  executions; if a long-history task shows stale runs, that's where to
  look. The task **Overview shares the fetch** (hook on both sections;
  the trigger accepts Overview or Executions) for its Last Execution block,
  and both render through `datasync_execution_rows`. Some describes failing
  still shows the rest; all failing is the section's error.
  **Schedule**: a schedule DataSync itself switched off after repeated
  failures (`ScheduleDetails.DisabledBy = SERVICE`) leaves the task
  AVAILABLE — the Overview marks it `✗ disabled by DataSync` with the
  reason; a user-disabled one is `⚠`.
  **Sections**: task Overview (status, error, schedule, source / destination
  with jumpable location ARN rows — an `s3://` URI also jumps to its bucket
  — last execution, log group) / Executions / Options (transfer options,
  include + exclude patterns — every rule kept, split on `|` — manifest,
  task report, ENIs) / Tags. Location: Overview (+ Used By, capped preview)
  / Configuration (lazy per-type describe, flattened to rows in the fetch
  because the eleven outputs share no type) / Tasks (**sibling-filtered**,
  no fetch) / Tags. Agent: Overview (status, last connection, PrivateLink
  endpoint, subnets, security groups) / Tags.
  **Credentials**: location describes return Secrets Manager references
  (`ManagedSecretConfig` / `CmkSecretConfig` / `CustomSecretConfig`) — the
  ARNs are shown, never resolved. SMB / FSx Windows `User` and object
  storage's `AccessKey` id are deliberately **not** rendered.
  **`m`** (tasks): `AWS/DataSync`, dim `TaskId` (`task-…`, the ARN tail):
  bytes transferred / written, files transferred / verified, `Sum`. Only
  published while an execution runs, hence the overlay hint. **Not checked
  against a live account** — the statistic is the open question.
  **`t`** (tasks): the task's `CloudWatchLogGroupArn` → group name, whole
  group (each execution writes its own stream). No log group, no `t`.
  **`C`**: tasks offer `list-task-executions` (Inspect),
  `start-task-execution` (Change, noted: runs with the saved overwrite /
  delete settings) and `cancel-task-execution` while one is running.
  Locations read via the matching `describe-location-<type>`.
  **Demo**: no fixtures — `@datasync` lists empty under `--demo`.
- **Amazon MQ** (`@mq` / `@amazonmq` / `@activemq` / `@rabbitmq`, `mq.rs`,
  **aws-sdk-mq**) — browse-only, two sub-tabs: **Brokers** (ActiveMQ and
  RabbitMQ in one list) and **Configurations** (#96). Regional.
  **Load**: `ListConfigurations` first (hand-rolled token loop — it has no
  fluent paginator; the row is complete, tags included), then `ListBrokers`
  + `DescribeBroker` per broker at `buffered(5)`, streamed in chunks. The
  broker summary has no version, endpoints, network, logs or tags, so the
  describe isn't optional; a broker whose describe fails keeps its summary
  row (`described: false`) and its sections say so. Both lists failing is
  the only fatal case.
  **Ids**: rows are keyed by the bare id (`b-…`, `c-…`), not the ARN — a
  broker only names its configuration by id. `arn_jump_target` reduces
  `arn:aws:mq:…:broker:<name>:<id>` and `…:configuration:<id>` to those
  ids (so a Lambda event-source mapping's broker ARN lands on the broker),
  and `mq_row_jump_target` follows a row whose *value* is the id of a
  loaded broker or configuration, under `@mq` only — keyed on the value,
  not the row label, and never the selected row's own id. The `b-` / `c-`
  prefixes are too generic to recognise by shape (a tag value matches).
  **Users**: the Users section is the user names `DescribeBroker` returns
  (ActiveMQ with simple auth only). `DescribeUser` / `ListUsers` are never
  called and no API returns a password. RabbitMQ users live in the broker
  and LDAP users in the directory; the section says which.
  **Configuration panes**: Overview's **Used By** filters sibling broker
  rows on current *or* pending configuration id (no fetch) and flags a
  broker running an older revision than the latest. **Document**
  (`DescribeConfigurationRevision`, latest revision only, base64-decoded;
  shown as sent if it doesn't decode) and **Revisions**
  (`ListConfigurationRevisions`, newest 100) are lazy, keyed by
  configuration id. Rejected: fetching the revision a broker *runs* per
  broker — the configuration row is the document's home, and Revisions
  says which brokers run which.
  **`m`** (brokers): `AWS/AmazonMQ`, dim `Broker`, a spec table per
  engine. RabbitMQ publishes under the broker name. ActiveMQ publishes per
  *instance* — `<name>-1`, and `<name>-2` for the second node of an
  active/standby pair — so the target is `<name>-1` and an active/standby
  broker gets a hint: after a failover the message counts move to `-2`
  and this chart goes flat. Folding the two with a SEARCH was rejected:
  the token match on `<name>` also matches other brokers sharing the
  prefix. Per-queue / per-topic metrics (extra dims) are not charted;
  `a` reaches whatever carries `Broker=<name>-1`. **Not checked against a
  live account** — metric names are from the CloudWatch docs.
  **`t`** (brokers): the general log group from `DescribeBroker`'s
  `Logs` when general logging is on, else the audit group; neither on, no
  `t`.
  **`C`**: the read command only (`describe-broker`,
  `describe-configuration`). `reboot-broker` is deliberately not offered —
  it drops every client connection.
  **Console links** (`#/brokers/details?id=`, `#/configurations/details?id=`)
  are unverified. **Demo**: no fixtures — `@mq` lists empty under `--demo`.
- **CloudWatch Synthetics** (`@synthetics` / `@syn` / `@canary`,
  `synthetics.rs`, **aws-sdk-synthetics**) — browse-only, one list of
  canaries (#96). Regional.
  **Load**: `DescribeCanariesLastRun` first (paginated, the whole region in
  one call), then `DescribeCanaries` streamed a page at a time (20 is the
  API's page ceiling) with each canary's last run attached, so the list can
  show a failing canary without a per-canary call. A last-run failure is a
  warning; the canaries still list without their last result.
  **Ids**: rows are keyed by the canary **name** — every Synthetics API
  takes the name, and the canary's own id appears in no other API. There
  is no ARN on the `Canary` shape.
  **State**: a `RUNNING` canary whose last run `FAILED` is **failing**
  (`Unavailable`, red) — that's what people open the list for. A stopped
  canary's old failure is not failing. `READY` (created, never started)
  reads as stopped.
  **Runs** (lazy, `GetCanaryRuns`, one page of the newest 100, keyed by
  name) also feeds the Overview's recent-runs preview and pass rate, so the
  Overview shares the hook.
  **`m`**: `CloudWatchSynthetics`, dim `CanaryName`. `Failed` is the canary
  *failing to execute*, not a failed check (that's `SuccessPercent`), and
  is labelled so. Not `sparse`: a canary publishes once per run, and a
  missing period is "didn't run", not zero. Names and units checked
  against the CloudWatch docs, not a live account.
  **`t`**: the Lambda function each run invokes logs to
  `/aws/lambda/<function>`; the function comes from `EngineArn`, else the
  first `EngineConfigs` entry (multi-browser runtimes).
  **Never read**: the script (only its layer ARN and handler come back;
  fetching the zip would be an S3 read), environment variables (the API
  never returns them — they can hold secrets) and run artifacts in S3.
  The Source Layer row doesn't jump: layer ARNs resolve only from a Lambda
  function's own Layer rows (`lambda_row_jump_target`).
  **`C`**: `get-canary`, `get-canary-runs`, and `stop-canary` /
  `start-canary` by state (both reversible; start is noted as billed per
  run). Delete is never offered. **Console link**
  (`#synthetics:canary/detail/<name>`) is unverified. **Demo**: no
  fixtures — `@synthetics` lists empty under `--demo`.
- **API Portal** (`@apiportal` / `@apiinventory` / `@shadowapis` /
  `@devportal`, `apiportal.rs`, **aws-sdk-apiportal**) — browse-only, five
  sub-tabs: **Inventory** (the APIs discovery found behind API Gateway,
  load balancers and CloudFront), **Managed APIs**, **Portals**,
  **Products**, **Discovery** (#361). Regional. The SDK is 1.0.0 and needed
  the same smithy-runtime + `aws-config` bump as Network Firewall 1.143.
  **Load**: discovery first (`GetDiscoveryConfiguration` +
  `ListDiscoveryStatuses`, and `GetOrganizationDiscoveryConfiguration`,
  which only the management / delegated-admin account can read — its
  failure is silent), then the inventory (capped at 5000 items, warned),
  then `ListManagedApis` + `GetManagedApi` each at `buffered(5)` (the
  summary has no findings or tags; a failed get keeps the summary row,
  `described: false`), then `ListPortals` and `ListProducts`. Every list
  failing is the only fatal case. `GetDiscoveryConfiguration`'s
  `ResourceNotFoundException` means never configured: no warning, the
  Discovery row says "not configured".
  **Empty inventory**: `resource_list.rs` asks
  `App::apiportal_empty_inventory_reason` (the account discovery row's
  `empty_inventory_reason`): not configured, disabled, a source's crawler
  `FAILED` (with its reason), or still `PROVISIONING`. A healthy
  configuration falls through to the ordinary empty state.
  **Ids**: an inventory item's signature (`GET host:port /path`) repeats
  across resources that answer the same host and path, so its id is the
  signature + a space + the resource ARN; `name()` is the signature.
  `GetApiInventoryItem` is not called — it adds only the managed API id,
  which the load gets by matching signature + resource ARN against the
  managed API list (an API managed by *another* account has no local row,
  and the item says "another account in the organization"). Managed APIs,
  portals and products are keyed by their ids.
  **Jumps**: `apiportal_row_jump_target` follows a row whose value is the
  id **or ARN** of a loaded API Portal row, under `@apiportal` only (a
  portal names its products by ARN). The resource behind an API is a
  generic ARN jump: ELB and CloudFront already had arms; API Gateway's
  `arn:aws:apigateway:<region>::/restapis/<id>/stages/<stage>` (and
  `/apis/<id>/…` for HTTP) got one here, landing on the API.
  **Enums**: every model enum (`DiscoverySource`, `Workload`,
  `FindingReason`, `Classification`, …) is kept as its wire string and
  rendered lower-cased; a value added later reads as sent instead of
  failing. **Findings**: `postureStatus` `TRUE` means the posture is
  *satisfied*; `FALSE` is the failing one (with a `reason`).
  **Lazy**: a managed API's **Events** (`ListManagedApiEvents`, the API's
  default last 30 days, newest 100) and a product's **APIs**
  (`ListManagedApis` filtered by `productId`; the product Overview
  previews it, so it shares the hook).
  **Read-only**: `StartDiscovery`, `StopDiscovery`, every `Put*`,
  `Create*`, `Update*`, `Delete*`, `Associate*` and tagging call are never
  made. **`C`**: the matching `get-*` command. **Not done**: tags for
  portals and products (`ListTagsForResource` per row), console links
  (unknown URL shape — `console_url` is `None`) and demo fixtures. The
  `@audit` checks shipped in #373 (see the Audit entry). Checked against a
  live account.
- **DocumentDB** (`@docdb` / `@documentdb`) and **Neptune** (`@neptune`) —
  not service files: both are `rds::RdsService::for_family`, the RDS client
  and the RDS resource types listed under one engine (#96). DocumentDB and
  Neptune are served by the RDS API — same operations, `rds:` IAM actions,
  `arn:aws:rds:` ARNs — and differ from RDS only by `Engine` (`docdb`,
  `neptune`), so there is no `aws-sdk-docdb` / `aws-sdk-neptune` dependency
  and no second set of panes to keep in step. Five sub-tabs each, cluster
  first (`DocDbView` / `NeptuneView`, generated by `cluster_db_view!`; one
  shared strip, `docdb_tabs.rs`): Clusters / Instances / Snapshots / Param
  Groups / Subnet Groups.
  - **`RdsFamily`** (`rds.rs`) carries everything that varies. Two different
    questions, deliberately two fields: **`listed_as`** (stamped by the
    service that listed the row) decides `resource_type()` and so the
    sub-tab; the row's **engine** (`engine_family()`) decides the metric
    namespace, the CLI service in `C`, the console URL and the log group.
    That split exists because **`@rds` still lists every engine** — the RDS
    console does, and the audit's RDS facts read that cache — so the same
    DocumentDB cluster is an `RDS Cluster` under `@rds` and a `DocumentDB
    Cluster` under `@docdb`. Deriving the type from the engine instead would
    have dropped those rows out of every `@rds` tab. The cost: `@all` finds
    such a resource twice, once per service badge.
  - **Filtering is server-side and client-side.** Instances, clusters and
    cluster snapshots pass `Filters: engine=<engine>`; every batch is also
    checked with `RdsFamily::lists`, which is the part that holds when a
    filter is ignored (an emulator, a fixture). Parameter groups have no
    engine filter and are matched on the family prefix (`docdb5.0`,
    `neptune1.3`). **Subnet groups are not filtered at all** — a DB subnet
    group has no engine and one group serves RDS, DocumentDB and Neptune, so
    each list shows the account's whole set.
  - Skipped for these two: instance snapshots (neither engine has them),
    option groups, proxies and blue/green deployments — the phases are
    wrapped in `if rds_only`.
  - `m` charts `AWS/DocDB` / `AWS/Neptune` (`DOCDB_DATABASE`,
    `NEPTUNE_DATABASE`), by engine — which also fixes these rows under
    `@rds`, where the `AWS/RDS` table charted nothing for them. `t` tails a
    cluster's export at `/aws/docdb/<cluster>/<type>` /
    `/aws/neptune/<cluster>/<type>`; these engines export per cluster,
    so an instance row that reports exports tails its cluster's group.
  - Jumps stay in the service: `rds_row_jump_target` maps the same row
    labels onto the family's sub-tabs (no `Option Group` arm outside
    `@rds`), and `stay_in_rds_family` re-homes an instance / cluster
    `arn:aws:rds:` ARN followed from inside `@docdb` / `@neptune`.
  - **Not verified against a real account.** The instance pane keeps RDS's
    nine sections, so Perf Insights and Logs are there for both engines; what
    `DescribeDBLogFiles` returns for a DocumentDB or Neptune instance is
    untested (an error would render inline in that section). The DocumentDB
    console deep links (`#cluster-details/<id>`, `#instance-details/<id>`)
    and the Neptune ones (the RDS `#database:id=…` shape under `/neptune/`)
    are from memory of the console, not checked. Metric names and statistics
    are from the CloudWatch docs for each namespace.
  - Out of scope, different APIs: **DocumentDB elastic clusters**
    (`docdb-elastic`) and **Neptune Analytics graphs** (`neptune-graph`).
    No demo fixtures (the demo has no RDS instances either).
- **Elastic Beanstalk** (`@eb`, `beanstalk.rs`, **aws-sdk-elasticbeanstalk**)
  — browse-only, three sub-tabs **Environments / Applications / Versions**.
  **`@eb` was EventBridge's alias** until this landed; EventBridge keeps
  `@events` / `@eventbridge`.
  **SDK pin**: `1.114` is the first release with Cluster Mode
  (`EnvironmentResourceDescription.Cluster`); 1.111 (what an unpinned add
  resolves to against the current lock) predates it. Adding it moves
  `aws-runtime` 1.9→1.10 and `aws-smithy-runtime` 1.14→1.15 (+ patch
  bumps of sigv4/json/query/xml/schema/http-client); 1.115+ would want
  smithy-runtime 1.15+/1.16 for no extra API.
  **Two environment types**, told apart by `EnvironmentDescription.Tier` —
  never by config namespace sniffing: `Cluster` / `EKS` is **Cluster Mode**
  (GA Sep 2026: containers on an EKS Auto Mode cluster Beanstalk creates and
  operates, **shared by every Cluster environment on the same subnet set**);
  `WebServer` / `Standard` and `Worker` / `SQS/HTTP` are the EC2 **Standard**
  type. `EbDeploymentType::from_tier` is the one place that decides it.
  **Load**: `DescribeEnvironments` (`IncludeDeleted=false` — a terminated env
  otherwise sits beside its same-named replacement and steals name jumps),
  `DescribeApplications`, then `DescribeApplicationVersions` over **every
  page** (no ordering guarantee) sorted newest-first and capped at
  `MAX_VERSIONS` (warning when cut), then `ListTagsForResource` per
  environment/application ARN (there's no batch form; `buffer_unordered(8)`),
  then **`DescribeEnvironmentResources` for Cluster environments only** so
  their EKS cluster ARN is on the row at list time — `U` on the EKS cluster
  runs off warm caches and can't fire a lazy fetch, so the eager call is what
  makes "which environments share this cluster" work. Both core lists failing
  is a `ResourceLoadError`; anything else is a warning.
  **ids**: environment `id()` = `e-…` id, `name()` = name; application = name;
  version = **`app@label`** (labels repeat across apps — the tab spans all).
  Environment ARNs (`environment/<app>/<env>`) carry the name, not the id, so
  `arn_jump_target` resolves them by name; version ARNs rebuild `app@label`.
  **State**: `state_label()` is the health **colour** (green/yellow/red/grey)
  while `Ready`, the lifecycle status (`updating`, `launching`, …) otherwise;
  red/yellow/mid-operation environments sort first.
  **Sections** (environment): Overview (type, tier, health + enhanced status,
  version, platform — Cluster has no solution stack, the runtime is the
  image — endpoint/CNAME, inlined load balancer, the EKS cluster for Cluster
  envs, links) / **Health** (lazy `DescribeEnvironmentHealth` with
  `AttributeNames=All`; it **needs enhanced health reporting** and errors
  otherwise — the trigger rewrites that error to say so; Cluster envs report
  no per-instance health by design; the same section also lists
  `DescribeInstancesHealth` (paged, capped at `MAX_INSTANCES_HEALTH`, worst
  first, `Instance` rows jump to EC2 via the generic `i-` classifier) and
  `DescribeEnvironmentManagedActions` (pending platform updates + window) in
  one lazy `eb_health_detail`. Each half fails on its own into an inline row;
  basic-health "enhanced" errors and Cluster envs (call skipped) render an
  explanatory `·` row, not an error. Managed actions are still queried for
  Cluster envs — unverified against a live Cluster Mode env) / **Events** (lazy `DescribeEvents`, one
  page of `MAX_EVENTS`, newest first as returned) / **Configuration** (lazy
  `DescribeConfigurationSettings`, grouped by namespace (+ resource name);
  Cluster envs show `aws:elasticbeanstalk:eks*` — the **cluster / node /
  observability roles** live only here (`cluster-role`, `node-role`,
  `observability-role`), not on any describe shape, and jump via the generic
  IAM-ARN classifier) / **Resources** (lazy `DescribeEnvironmentResources`:
  ASG, instances, LBs, launch templates/configs, triggers, queues — or the
  EKS cluster) / Tags. Application: Overview (lifecycle policy, saved
  configs) / Environments + Versions (**sibling-filtered**, no fetch) / Tags.
  Version: Overview (status, which envs run it) / Source (S3 bundle, image
  URI, CodeBuild build + role).
  **Environment properties are shown as returned.** Configuration includes
  `aws:elasticbeanstalk:application:environment` values verbatim, same as
  the console's Configuration page and the same IAM action; it is not a
  secrets API, so no reveal gate. Revisit if that proves too loud.
  **Jumps**: `eb_row_jump_target` keys on the `EB_ROW_*` label constants in
  `details_pane/beanstalk.rs` — Application / Environment / Version Label stay in
  `@eb`; EKS Cluster → `@eks` by name; Auto Scaling Group → `@asg`; a bare
  (classic) Load Balancer name → `@elb` (ALB rows are ARNs → generic);
  Launch Template → EC2; Queue (URL) → SQS. **`references()`** carries the
  EKS cluster ARN (so `U` on the cluster lists the environments sharing it),
  the LB, the platform ARN, the operations role, linked environments and
  `app@label` for the deployed version.
  **`C`**: describe-* reads + `restart-app-server` (Change). Never
  `rebuild-environment` / `terminate-environment` / `swap-environment-cnames`.
  **Follow-ups**: `m` (`AWS/ElasticBeanstalk`, enhanced health only), `t`
  (the env's `/aws/elasticbeanstalk/<env>/…` log groups), and the AI
  environment analysis if it gets a read API.
- **Redshift** (`@redshift`, `redshift.rs`, two clients: `redshift` +
  `redshiftserverless`) — sub-tabs **Clusters / Serverless / Snapshots**,
  streamed as three error-tolerant batches. **Clusters**: one paginated
  `DescribeClusters` — the response carries the full config (nodes, endpoint,
  VPC/SGs, encryption, IAM roles, maintenance, snapshot retention, **tags**),
  so no N+1 and an all-eager Overview / Network / Config / Tags split pane;
  `state()` maps the rich status set (paused→Stopped, resizing/modifying→
  Pending, hardware-failure/incompatible-*→Unavailable). **Serverless**:
  `ListNamespaces` first (a failure degrades to a per-pane hint), then
  `ListWorkgroups` **joined by namespace name** — one `RedshiftWorkgroup`
  carries both the compute/network side and its namespace's data plane
  (db, admin, KMS, IAM roles, log exports), so the pane is Overview /
  Namespace / Network (all eager, no lazy `*State`). **Snapshots**:
  `DescribeClusterSnapshots` + serverless `ListSnapshots` unified into one
  `RedshiftSnapshot` (newest first), flat `details()` (complete as flat);
  **automated snapshots are `is_noise()`** so `a` hides the daily churn.
  VPC / subnet / SG / KMS / IAM-role rows are key-value so the generic
  classifier makes them Enter-jumpable. `m` on a cluster charts
  `AWS/Redshift` (dim `ClusterIdentifier`: CPU, disk-used %, connections,
  health, IOPS); on a workgroup `AWS/Redshift-Serverless` (dim `Workgroup`:
  RPU capacity, compute-seconds billing proxy, connections, queries
  running/queued) — both share one `redshift_metrics_time_range`.
  **Cluster lazy sections** (Logging / Parameters / Schedules / Limits /
  Endpoints, all keyed by cluster id on `LazyStore`): `DescribeLoggingStatus`
  (logging off renders `✗ Disabled`, the audit-trail finding);
  `DescribeClusterParameters` is called **per attached group with
  `Source=user`** so only non-default values come back (the full list is
  ~100 rows of defaults); `DescribeScheduledActions` is filtered by
  `ClusterIdentifier` (a filter returns an empty list where an id list would
  error) and the snapshot schedule is read by the id already on the cluster.
  Sections that make two calls (schedules, endpoints + grants) keep a
  `Result` per call, so one failing reads `⚠ … unknown`, never "none".
  `DescribeEndpointAuthorization` is asked with `Grantee=false` (grants this
  account made). Usage-limit amounts are minutes for `time` limits and TB for
  `data-scanned`. **Left for later** (#404): subnet groups, datashares, event
  subscriptions, zero-ETL integrations, snapshot copy grants, resource policy
  and Advisor recommendations. Never call `GetClusterCredentials*`.
- **Firewall Manager** (`@fms`, `fms.rs`) — browse-only, four sub-tabs
  streamed as sequential error-tolerant batches: **Policies** (`ListPolicies`
  → per-policy `GetPolicy` **and** `ListComplianceStatus`, both best-effort in
  one enrichment pass; split pane Overview / Scope (include/exclude account+OU
  maps, resource-tag scoping, resource-set ids) / **Config** (the
  `managed_service_data` per-type policy JSON pre-flattened by the generic
  `msd_rows` walker — works for all security-service types, capped 300 rows;
  nested values the classifier can route (`arn:`/`sg-`/`subnet-`/`vpc-`/
  `s3://`) keep key-value form so WAF rule groups, NFW references, and SGs
  are Enter-jumpable — the wafv2 `rulegroup` ARN arm in `arn_jump_target`
  exists for this; `e` on Config opens the raw JSON via an editor override)
  / **Compliance**
  (the payoff section: per-account compliant/violator matrix from the eager
  rollup, then a lazy `GetComplianceDetail` **violator drill** per
  non-compliant account — worst accounts first, capped `MAX_DRILL_ACCOUNTS=10`
  with the overflow reported; violator rows are key-value so resource ids
  jump-classify, though cross-account ids only resolve when they live in the
  browsed account) / Tags (lazy `ListTagsForResource` on the policy ARN)).
  A policy with any non-compliant account reads **red** (`state()` →
  Unavailable, the AWS Config rule mapping) and fuzzy-matches "noncompliant";
  the Overview carries a one-line verdict. **Apps Lists** / **Protocols
  Lists** (the `List*` summaries carry the full entries — flat `details()`),
  **Resource Sets** (`ListResourceSets` — **no fluent paginator**, hand-rolled
  `next_page_token` loop; split pane Overview / Members, one lazy fetch =
  `GetResourceSet` + `ListResourceSetResources`). **Admin gotcha**: nearly
  every FMS API only answers from the FMS administrator / delegated-admin
  account — phase 0 probes `GetAdminAccount` into `App.fms_admin` (folded into
  each policy's Overview; cleared on profile switch), and on success adds two
  best-effort context calls: `GetNotificationChannel` (SNS topic, jumpable)
  and `ListMemberAccounts` (count — also shown by an all-org Scope). Resource-
  set member URIs render as key-value rows (account → ARN) so same-account
  members jump. Every phase warns
  instead of erroring, and only an all-phases-empty failure goes fatal;
  `resource_list.rs` renders a "not the Firewall Manager administrator" empty
  state (with the admin account id when visible). `OUT_OF_ADMIN_SCOPE`
  policies/sets read as unavailable. No CloudWatch namespace → no `m`.
- **Network Firewall** (`@anfw`, `network_firewall.rs`) — Firewalls /
  Policies / Rule groups. A firewall's **mode** (#362, `NfwModes`, the list's
  second column and the Overview's `Mode` row) comes from `DescribeFirewall`
  fields that need `aws-sdk-networkfirewall` ≥ 1.143 (and with it the newer
  shared smithy runtime): an **internet gateway firewall**
  (`IgwFirewallConfiguration`, enforcement `POLICY_CONTROLLED`) is created and
  managed by Network Security Manager and inspects everything between the VPC
  and its internet gateway, with no firewall subnets and no route-table hop;
  **proxy** mode carries listeners, its own certificate/domain, an endpoint
  VPC, NAT gateways it creates and a `TransparentFilteringNatScope`; a
  **transit gateway** firewall carries its TGW id. Because an internet gateway
  firewall never shows up in a route table, the `N` lens draws it as the
  outermost layer for any resource in that VPC — first inbound, last
  outbound, `⏎` goes to it — read from the **warm** Network Firewall cache
  only (`cached_igw_firewalls`). A cold cache adds nothing and says nothing:
  most VPCs have none, so a "not loaded" note on every lens would be noise.
  Its rules live in the policy Network Security Manager attaches and aren't
  evaluated there. An `@audit` check for "internet gateway with no firewall"
  was rejected for the same reason — most accounts would fail it.
- **CodeSuite** (`@code`) — Repos/Build Projects/Pipelines/**Deployments**(4)/
  **Artifacts**(5)/**Executions**(6)/**Pull Requests**(7), five clients. A
  file-path buildspec is
  pulled lazily from the
  source repo; a `CODEPIPELINE`-source project has no repo, so it's found via the
  pipeline's CodeCommit Source stage. `t` tails a build's logs. A sub-service
  failure emits `ResourceLoadWarning` per phase; only an all-phases-empty load
  goes fatal.
  - **Pull Requests** (tab 7) — first-class rows on the Executions precedent:
    `name()` is `<repo> #<id> <title>` (the tab spans repos), `id()` the PR
    id (unique per account+region), newest-first default sort via the same
    `execution_start_ms` hook. **The eager phase is OPEN-only** — one
    `ListPullRequests` per repo (most return an empty id list and cost
    nothing further), then **`GetPullRequest` per id — there is no batch
    variant** — behind a 50-repo cap and a global 300-lookup atomic budget;
    each cap warns when hit, and a failure warning carries a sample error
    message (a bare count can't distinguish throttling from a permission
    gap). The phase runs at `buffer_unordered(4)`, not the other phases' 8:
    the first cut listed CLOSED eagerly too at 8-wide and throttled into
    "failed for 24 repos" partial loads on a real account — don't re-widen
    it or re-add an eager closed pass. **Closed PRs are a per-repo lazy
    fetch** (`cc_repo_closed_prs`, cap 10, the repo pane's Pull Requests
    section hook) rendered as summary rows with a `(MERGED)`/`(CLOSED)`
    suffix in the key — the suffix is what keeps the digits-only
    `cc_repo_pr_row_jump_target` from offering a jump to a row that doesn't
    exist on the sub-tab. The tab's empty state explains the open-only
    scope (`resource_list.rs`). Split pane **Overview** (targets, merge metadata, description,
    and a lazy Approvals group — `EvaluatePullRequestApprovalRules` +
    `GetPullRequestApprovalStates`, each independently best-effort; PRs
    without approval rules say so instead of erroring) / **Activity**
    (`DescribePullRequestEvents`, cap 200 — exactly one metadata struct is
    populated per event type, all flattened into the detail cell) /
    **Comments** (`GetCommentsForPullRequest`, cap 100 threads, inline
    threads keyed `path:line`) / **Changes** (`GetDifferences` merge-base →
    source-tip, cap 500 files; an empty merge base falls back to the
    destination commit). **`e` on Changes builds a real unified patch**:
    `GetBlob` both sides per file (cap 50 files / 1 MB per blob, binary
    detected via non-UTF-8) diffed locally with the `similar` crate —
    CodeCommit has no patch API — assembled in a spawned task that sends
    `Event::CcPrPatchLoaded` (the async-editor-stash pattern; content must
    land before `editor_requested`). The repo pane's own Pull Requests
    section shows Open (sibling rows, zero fetch) + Recently Closed (the
    per-repo lazy fetch above); `Enter` on an open `#<id>` row jumps to the
    PR via `cc_repo_pr_row_jump_target` (the digits-only `("  #<id>", …)`
    row shape is load-bearing).
  - **Repos** (CodeCommit) — split pane Details / **Branches** / **Commits** /
    **Pull Requests** / **Triggers** / README. **There is no git-log API**: history is a
    first-parent walk from a branch tip, one `GetCommit` per commit — that's
    why the Commits walk is sequential and capped (`MAX_CC_COMMITS`, with a
    `+`-suffixed count and an annotation when truncated) rather than
    paginated. Branches resolves tips via `GetBranch` per branch
    (`buffer_unordered(8)`, capped `MAX_CC_BRANCHES`) then one
    `BatchGetCommits` pass (≤100 ids/call) for tip metadata. **`Enter` on a
    branch row re-keys the Commits walk to that branch** and switches
    sections (`try_cc_branch_commits` in the detail-pane Enter chain): the
    walk map is keyed `repo\u{1}branch`, and `App.cc_commits_branch` holds
    the picked `(repo, branch)` — filtered by repo name at read time, so a
    stale entry for another repo is ignored and **no reset wiring exists**;
    the branch-row shape `("  {name}", tip-info)` is load-bearing for that
    handler (the default marker lives in the *value* for this reason). Tags +
    triggers come from **one** `fetch_repo_extras` feeding both the Details
    Tags group and the Triggers section (both sections' on-enter hook — the
    contains-guard makes the second free); each half is independently
    best-effort so a denied `ListTagsForResource` doesn't blank triggers.
    Repo-level `Resource::tags()` stays empty (tags are lazy, so the `tag:`
    search filter can't match repos — a per-repo N+1 in the list load wasn't
    worth it). `e` on Commits opens a git-log-style text of the walk (bodies
    included); on README it opens the markdown (both via
    `pending_editor_content`).
  - **Pipelines** — `ListPipelines` summaries (six fields, **no ARN**); the
    Stages section is a lazy `GetPipeline` + `GetPipelineState` that also
    carries **Tags** (`ListTagsForResource` on an ARN built from
    `account_id` + region, the Athena-workgroup pattern — the SDK returns
    none, which is why that tab used to be permanently empty). An action's
    **whole** configuration map is kept: `action_target` picks the
    provider's primary key and the row **label it renders under** (`Project`
    / `Repository` / `Application` / `Stack` / `Service` / `Function` /
    `State Machine` / `Bucket` / `ECR Repository` / `Source`), which is what
    `App::code_row_jump_target` keys on — so those labels and that table
    must stay in step. Everything else renders verbatim via `other_config`,
    minus `token`/`secret`/`password`-ish keys (`GetPipeline` masks
    `OAuthToken`, nothing masks a third-party equivalent).
  - **Executions** (tab 6) — pipeline runs are **first-class resources**
    (`CodePipelineExecution`, `resource_type()` `"Pipeline Execution"`), not
    text inside the pipeline pane: that's what makes "which run is going /
    what broke" a list operation with `a` (noise = Succeeded **and**
    Superseded), `z`/`F`, fuzzy search, and an `f` All/Running/Failed filter
    (`ExecStatusFilter`, shared with Step Functions). `name()` is
    `<pipeline> / <execution id>` (the tab spans every pipeline, so a bare
    UUID doesn't identify a row — hence the `misnamed_getters` allow) and
    `id()` is the execution id. Loaded as a best-effort phase after the five
    lists: `ListPipelineExecutions` per pipeline, `buffer_unordered(8)`,
    capped `MAX_EXECUTION_PIPELINES=100` × `MAX_EXECUTIONS_PER_PIPELINE=20`,
    sorted newest-first; caps and per-pipeline failures warn. Split pane **Overview** (status + `status_summary`, trigger,
    mode/type, rollback target, stop reason, source revisions, and a
    per-stage ✓/⚠/✗ verdict) / **Actions** / **Artifacts** — all three fed
    by one lazy `ListActionExecutions` filtered to the run
    (`lazy.code_action_executions`, keyed by execution id). **Actions** is
    the payoff: per action the provider-labeled target, the **Build ID**
    (`external_execution_id`, `<project>:<uuid>` for CodeBuild), error code
    + wrapped message, the console URL, and the CloudWatch **log stream
    ARN**. Artifacts shows per-action input/output artifacts plus the
    namespaced `output_variables`. The pipeline's own Executions section
    filters **sibling** rows (zero fetch, the Vpc-Subnets pattern), which is
    why it has no on-enter hook.
  - **`t` on a run** tails the failing action's build logs with **no resolve
    call** — `log_stream_arn` is a full stream ARN, so
    `log_group_and_stream()` splits it and reuses `Src::CodeBuildDirect`.
    `selected_code_action_execution` maps the Actions cursor onto an action
    (via `code_exec_actions_lines_indexed`, the
    `code_build_builds_lines_indexed` shape), falling back to the first
    action that logged anything so `t` also works from Overview.
  - **Jumps**: `code_row_jump_target` (renamed from
    `code_pipeline_action_jump_target`) serves both the pipeline's Stages
    section and a run's Actions section; `Build ID` splits at `:` and jumps
    to the **project**, landing on its **Builds** section via
    `jump_landing_section` → `pending_jump_section` (builds are not
    first-class, so the project's build list is as deep as a jump goes).
    `arn_jump_target` gained `codebuild` / `codecommit` / `codeartifact`
    (jump by ARN — those `id()`s *are* the ARN), `codepipeline` (by name,
    first path segment) and `codedeploy` (`deploymentgroup:<app>/<group>` →
    the `"<app> / <group>"` **name**, since `CodeDeployGroup::id()` is an
    opaque UUID). Before this there were **no** CodeSuite ARN arms at all.
  - **Deployments** (CodeDeploy) — one row per `application / group`
    (`ListApplications`→`ListDeploymentGroups`→`BatchGetDeploymentGroups`), list
    state = last-attempted deployment status. 3-section split pane Overview /
    Targets (EC2 tag filters, ASGs, ECS services) / **Deployments** (lazy
    `ListDeployments`+`BatchGetDeployments`, keyed by group id — status, instance
    summary counts, error, rollback). An app with **zero** groups is one flat
    `CodeDeploy Application` row (state `no deployment groups`, the tab's
    filter is `CodeDeploy Group|CodeDeploy Application`) — it used to vanish.
    Two more lazy sections: **Lifecycle** (newest deployment only, via
    `ListDeployments`→`ListDeploymentTargets` capped at 100→`BatchGetDeploymentTargets`
    in 25s; instance / Lambda / ECS / CloudFormation shapes flattened; failed
    targets sorted first; diagnostics + log tail shown only for a Failed event
    or non-`Success` error code, since `Success` events carry noise;
    `DeploymentNotStartedException` = no targets, not an error) and **Revisions**
    (keyed by application, `ListApplicationRevisions` sorted by last-used, one
    page, newest 25, then `BatchGetApplicationRevisions`). Custom deployment
    configs were not built (a separate list; not worth a tab yet).
  - **Artifacts** (CodeArtifact) — one row per repo (`ListRepositories`, all
    domains). 2-section split pane Overview / **Packages** (lazy `ListPackages`,
    each enriched with its default display version via `ListPackageVersions`,
    capped at 40 lookups / 300 packages). Repo id is the ARN (repo names repeat
    across domains). **Upstreams** section (lazy `DescribeRepository`): upstream
    repositories numbered in AWS's order — it is the search order, so never
    sort it — then external connections with their status.
- **WAF** — split panes for Web ACL / IP set / rule group, one lazy fetch each,
  run with the scope's wafv2 client (**CLOUDFRONT → us-east-1**). Every
  per-scope consumer (metrics, insights, sampled requests, log tail) keys off
  `App.waf_scope`, so the listed rows must always match it —
  `recreate_services` re-applies the scope like its sibling toggles (it once
  didn't: after a region/profile switch in CLOUDFRONT scope the rebuilt
  service listed regional ACLs under the CloudFront tab *and* cached them
  under the CloudFront variant key, and metrics queried `Region="Global"` in
  us-east-1 for ACLs that publish regionally). `m` is the spec view
  (`aws::metrics::WAF_WEB_ACL`, the five actions on one chart). **The
  `WebACL` dimension value is looked up, never assumed.** AWS's dimension
  table says it is the ACL's `VisibilityConfig` metric name, but real
  accounts have shown data under the ACL's *name* instead: the first spec
  port used only the metric name and charted nothing where v0.10.0 (which
  tried the name, then the metric name) charted traffic. So the target
  opens with the name, and its `Breakdown::Waf` resolves the value once
  before the first fetch (`resolve_metric_name`): `GetWebACL` for the
  metric name, and when that differs from the name, one `ListMetrics`
  (`Rule=ALL`, plus `Region` for REGIONAL) to see which of the two
  CloudWatch has series for — the metric name wins a tie or a miss. The
  view's range line shows the dimensions it used, so an empty chart says
  what it asked for. With `CloudWatchMetricsEnabled` off it says so
  instead of charting nothing. **The `Region` dimension exists only for REGIONAL scope** — the
  docs' dimension table says Region is "required for all protected resource
  types *except* CloudFront distributions", so CLOUDFRONT-scope series (in
  us-east-1) have no Region dimension at all and every query (the series
  and both SEARCH schemas) must omit it; `Region="Global"` matches nothing and
  shipped once as permanently-empty CloudFront charts while Insights (a WAF
  API, not CloudWatch) happily showed traffic. The rule and label tables
  (`waf::fetch_traffic`) are one paginated `GetMetricData`: a SEARCH per
  action over `{AWS/WAFV2,Region,Rule,WebACL}` (minus `Region` for
  CLOUDFRONT, dynamic label `${PROP('Dim.Rule')}`; managed rule-group
  rollups and `Default_Action` included, the `Rule=ALL` series kept apart
  as the totals) and one over `{AWS/WAFV2,LabelName,LabelNamespace,Region,WebACL}`
  (bot categories / attack signals; that table is hidden when no labels
  fired). The view draws them beside the chart; the Traffic section
  (`lazy.waf_traffic`, keyed by ACL id) draws the same tables over a fixed
  24 hours, since a LazyMap can't follow a range knob. **Reading the
  numbers:** WAF publishes a minute only when it had requests, so the
  action specs are `sparse` and `fetch_series` fills quiet periods with
  zeros (min/avg/last were averaging only the busy minutes); the last
  three minutes are left unfilled since they may still be publishing.
  **Count is non-terminating** — a counted request is also allowed or
  blocked later — so percentages are of allowed + blocked + CAPTCHA +
  challenge (`WafTraffic::requests`), never of a sum including Counted
  (the first Traffic section did that and under-stated every share).
  Rule rows are keyed by each rule's *metric name*, and AWS doesn't
  publish Count matches inside managed rule groups to the web ACL, so a
  group in Count mode shows nothing in the tables. The label table's
  dimension is `LabelName` here; AWS's metrics page lists it as `Label`,
  which is unverified either way. Label rows are the whole label
  (`${PROP('Dim.LabelNamespace')}:${PROP('Dim.LabelName')}`): by name alone,
  two namespaces' `http_library` merged into one row. `⏎` on a row
  charts it (`WAF_RULE`, the five actions: `Rule=<metric name>`, or
  `LabelNamespace` + `LabelName` split back at the last colon, with the
  ACL's `WebACL` and `Region`). The ACL's own set ends with a **Block
  rate** row, metric math with every term `FILL`ed (sparse series) and
  an `IF` for no traffic: blocked ÷ (allowed + blocked + CAPTCHA +
  challenge), Count left out for the same reason as above. **`x`** in
  the view samples requests into the editor (`fetch_sampled_requests`
  with a rule and a window): the cursor's rule row, else the drilled one,
  else the default action (`Default_Action` maps there too). The window
  is the chart's, clipped to the **three hours AWS keeps samples for**
  (`SAMPLE_WINDOW_SECS`), so a 24h chart samples only its last 3h. A
  label row can't be sampled (`GetSampledRequests` is per rule): labels
  are the rows with a `:`, which rule metric names can't contain. The web ACL pane's
  **Insights** section (key 6) is a lazy
  `fetch_waf_insights` (`lazy.waf_insights` keyed by ACL name): one
  `GetSampledRequests` per sampler — default action + rules by priority,
  capped `MAX_INSIGHT_SAMPLERS=10` with the overflow reported — aggregated
  (weight-scaled) into action percentages and top-10 rules / client IPs /
  countries / URIs / user agents / labels over the API's fixed 3-hour window.
  Samplers with `sampled_requests_enabled=false` are counted, not errored;
  the raw sample dump stays on the existing editor path. **`t`** (detail pane —
  the list-pane `t` is the scope toggle; a tail source must be in
  `supports_log_tail()` or the key never reaches `open_log_tail`) tails the
  ACL's `aws-waf-logs-…` CloudWatch group (async `resolve_waf_log_group` via
  `GetLoggingConfiguration`; S3/Firehose-only destinations explain instead) —
  a CLOUDFRONT-scope group lives in **us-east-1**, honoured by the
  `log_tail_region` override that `tail_logs_client()` applies to the tail,
  reseed, and search paths. The **Bots** section (key 7, #352,
  `lazy.waf_bot_traffic` keyed by ACL id) is one
  `GetTopPathStatisticsByTraffic` over the last 7 days (the console's AI
  traffic dashboard reaches back 14): top 25 paths with their top 3 bots,
  and `TopCategories` grouped by `Source.BotCategory`, each category's top
  paths as a share of *all* bot requests — the API gives no per-category
  total, so don't sum them into one. One page: it's a top-N, and a
  `NextMarker` only adds a "the console has the rest" note. It's free
  outside CloudFront flat-rate plans; a plan without it answers
  `WAFFeatureNotIncludedInPricingPlanException`, which renders as an
  explanation (`WafBotTraffic::NotInPlan`), not an error. Whether it needs
  Bot Control on the ACL is unverified: AWS's docs don't say.
- **CloudFront** (`@cloudfront`) — four sub-tabs: **Distributions / Functions /
  Policies / OACs** (`CloudFrontView`, `JumpView::Cf`). Phase 0 fetches all
  cache / origin-request / response-headers policies (managed + custom) — they
  feed both the behaviors' **policy id→name resolution** and the Policies
  sub-tab rows (`fetch_policies`; best-effort — a permission gap warns and
  behaviors fall back to raw ids); distributions stream next, then the policy
  rows, then Functions + OACs as error-tolerant batches.
  - **Distributions** — parsed eagerly from the `DistributionSummary` (no extra
    describe), 9-section split pane Overview / Origins / Behaviors / **Errors**
    (custom error responses) / Restrictions / **Logging** / **Invalidations** /
    **Tenants** / Tags(lazy).
    **Logging** (#451, `lazy.cf_logging` keyed by ARN): legacy standard
    logging needs `GetDistributionConfig`, because the list summary doesn't
    carry `Logging`. Its bucket domain is reduced to `s3://name/prefix` so the
    row jumps. Standard logging v2 isn't on the distribution at all: it's
    CloudWatch Logs vended-log delivery in CloudFront's home region
    (`logs_client_cloudfront_home`). None of `DescribeDeliverySources` /
    `DescribeDeliveries` / `DescribeDeliveryDestinations` filters by
    resource, so all three are listed and joined client-side
    (`cf_deliveries_for`), stopping after the sources when none names the
    distribution. The two halves fail separately, and `· no access logging`
    only shows when both succeeded and found nothing. Real-time log configs
    come from the behaviors already loaded.
    **Tenants** (#363) is a lazy `ListDistributionTenants` filtered to the
    distribution (`lazy.cf_tenants`, capped `MAX_TENANTS=100` with a "first N"
    header): each tenant's domains (inactive ⚠), connection group and the
    customizations that override the distribution's WAF / certificate / geo
    settings, their ARNs jumpable. It only fetches when the summary's
    `ConnectionMode` is `tenant-only` (the Overview then says "Multi-tenant");
    a direct distribution has no tenants, so the section says so instead of
    spending a call. Origins show an **Origin mTLS Cert** row (the ACM ARN in
    `CustomOriginConfig.OriginMtlsConfig`, jumps to ACM) when the origin asks
    for a client certificate.
    Invalidations is a lazy `ListInvalidations` (newest-first, capped
    `MAX_INVALIDATIONS=20` with a "latest N of M" header; each row's paths come
    from a per-id `GetInvalidation`, capped 8 shown with "+N more"; in-progress
    rows read ⚠; `lazy.cf_invalidations` keyed by distribution id). Behaviors render as
    per-behavior blocks: policies by name (rows jump to the Policies sub-tab
    via `cf_row_jump_target`), **Lambda@Edge + CloudFront Function
    associations** (both ARNs jump — `arn_jump_target` routes
    `cloudfront:function/…` to the Functions sub-tab), legacy
    TTLs/forwarded-values, trusted key groups/signers (⚠ signed-URL gate).
    Origins add OAC (row jumps to the OACs sub-tab), Origin Shield, timeouts,
    custom-header count, and origin groups (failover); S3 origin domains (all
    endpoint generations incl. legacy dash-region + website) jump to the bucket
    via `s3_origin_domain_bucket`. Details adds TLS min protocol / SSL method +
    a ⚠ staging flag. WAF row jumps to WAF in **CLOUDFRONT scope**. Metrics
    (`m`, the spec view, us-east-1): `CLOUDFRONT_DISTRIBUTION` plus, when
    `WebACLId` is a WAFv2 ARN (a WAF Classic id isn't, and adds nothing), a
    **Blocked by WAF** row on the Requests chart. `Resolve::CfDistribution`
    runs once before the first fetch. (1) It asks `ListMetrics` for a
    `BlockedRequests` series with `Resource=<distribution ARN>` and uses the
    smallest one (the total, not a per-country slice). If there is none, the
    row stays on the ACL's `WebACL` + `Rule=ALL` total, with the metric name
    looked up as for a web ACL. An ACL shared by several distributions
    overstates any one of them, so the label says `(ACL, N dists)` when
    other loaded distributions share it. (2) `GetMonitoringSubscription`
    says whether additional metrics are on: off (or no subscription) makes
    Cache hit rate / Origin latency say why instead of "no data in the
    window"; on adds the six per-status rates (`CLOUDFRONT_ADDITIONAL`);
    a denial says nothing either way. **`OriginLatency` is percentile-only**
    (AWS's valid statistic is `Percentile`), so it's asked for as p99; an
    `Average` comes back empty even with additional metrics on.
  - **Functions** — `ListFunctions` over both stages (DEVELOPMENT lists all,
    LIVE marks published; unpublished renders as a ⚠ pending state). 2-section
    split pane Overview / **Code** — Code is a lazy `GetFunction`
    (`lazy.cf_function_code` keyed by name, LIVE preferred) rendering the actual
    source inline; `e` on the Code section opens it as `.js`. `m` charts
    `CLOUDFRONT_FUNCTION` (invocations, execution + validation errors on one
    chart, throttles, compute utilization) keyed `FunctionName` +
    `Region=Global` in us-east-1; nothing publishes until a distribution
    runs the function.
  - **Policies** — one flat-detail row per policy (kind Cache / Origin Request /
    Response Headers) with the full flattened config: TTLs + cache-key params,
    forwarded headers/cookies/query strings, CORS (⚠ wildcard origin),
    security headers (HSTS/CSP/frame/referrer), custom + removed headers.
    AWS-managed policies are `is_noise()` (hide with `a`).
  - **OACs** — `ListOriginAccessControls`, flat details (signing
    behavior/protocol, origin type).
- **API Gateway** (`@apigw`) — five sub-tabs: REST v1 / HTTP+WS v2 / custom
  domains / **Usage Plans** (4) / **VPC Links** (5). REST + HTTP panes lead
  with an eager **Overview** section (endpoint type, default-endpoint
  disabled flag, policy presence, binary media/compression; HTTP adds CORS +
  WebSocket route-selection) — all inline on the list responses, no extra
  fetch. Routes/methods resolve their backend (Lambda/HTTP); REST integration
  lookups are capped at `MAX_INTEGRATION_LOOKUPS=120`. The REST pane's
  **Deployments** section (key 5) rides the same combined details fetch
  (newest-first, capped `MAX_DEPLOYMENTS=25` with a "latest N of M" header).
  Stage rows surface an active **canary** split (⚠) and the access-log
  format; `t` tails a stage's access logs. Usage plans (REST-only) are
  Overview / API Stages / Keys — Keys is a lazy `GetUsagePlanKeys` whose
  **key values are never captured** (id/name only). VPC links merge both
  control planes (v1 NLB-target links + v2 subnet/SG links, distinct id
  spaces) into one flat-detail list; a FAILED link reads red, and NLB ARNs /
  subnet / SG rows are Enter-jumpable. API ids are opaque (no prefix), so
  domain-mapping rows (`API (REST|HTTP)` keys) and usage-plan stage rows jump
  to their API via the specialized `apigw_row_jump_target` +
  `JumpView::ApiGw`; custom domains show their mutual-TLS truststore
  (`s3://` value → jumps to the bucket).
- **CloudWatch** — Alarms (metric `CwAlarm` + rule-based `CwCompositeAlarm`,
  `is_noise()` hides OK), Dashboards (lazy `GetDashboard`; `m` **charts** the
  dashboard — see below; the detail pane is a single **JSON** section, since
  the widget-summary list it used to lead with was a text stand-in for a
  dashboard nobody could see and `m` now draws the real thing — the alarm ARNs
  stay there because that jump is the one cross-reference the grid can't
  follow, `⏎` being zoom), Metrics (key 4 —
  **lazy + grafted** onto `self.resources`, not cached), Log groups
  (Streams/Filters lazy; `t` tails, `f` searches). The Overview's `Last
  Event` row (#450) reads the Streams fetch (`lazy.cw_log_streams`, keyed by
  group name), so the Overview's on-enter hook triggers it. Lambda's
  Overview shares the same entry for its own group (`trigger_log_streams_for`).
  `lastEventTimestamp` updates eventually (usually within an hour), so
  `last_event_summary` takes the newest of it and `lastIngestionTime` across
  the 50 newest streams and says `within the last hour` rather than minutes.
  A missing group (a Lambda that never ran) is no streams, not an error.
  Composite-alarm children and
  dashboard alarm-widget ARNs are `Enter`-jumpable.
  - **Cross-Account (key 5, OAM)** — Observability Access Manager sinks +
    links in one grouped tab (`OAM Sink|OAM Link`), because an account is
    normally one side or the other: the **sink** lives on the monitoring
    account, the **link** on each source account. Not a standalone
    `ServiceType` — `src/aws/services/oam.rs` holds the resources/fetches and
    the CloudWatch streaming load runs both `ListSinks` and `ListLinks` as a
    best-effort phase (each warns independently; empty results are normal and
    silent — the tab's empty state explains rather than a load warning). Sink
    pane: Details / Policy (lazy `GetSinkPolicy` — the raw JSON plus a parsed
    "who may link" summary: org ids/paths + accounts from the principal and
    condition blocks, `oam:ResourceTypes` as friendly telemetry names, and a
    `⚠` when the principal is `*` with no org condition; parse failures keep
    the raw text, summary rows just stay empty) / Attached Links (lazy
    `ListAttachedLinks`, sorted by label — the per-source-account rows show
    the account id parsed from the link ARN). Link pane: Details (sink ARN +
    monitoring-account id + shared telemetry types, all from `ListLinks` —
    zero extra fetches) / Configuration (lazy `GetLink` — label template,
    metric-namespace / log-group sharing filters, tags). Attached-link and
    sink ARNs point at *other accounts*, so nothing here is `Enter`-jumpable
    on purpose. No CloudWatch namespace of its own → no `m`.
  - **Streams (key 6)** — CloudWatch Metric Streams, the continuous-export
    centralisation path (`ListMetricStreams`; Filters section lazy via
    `GetMetricStream` — namespace include/exclude filters, delivery role,
    linked-accounts flag, extra-statistics configs). Include and exclude
    filters are mutually exclusive on the API, so the section renders
    whichever side is populated and says "everything else" for the rest.
  - **Insights (key 7)** — grouped tab (`CW Anomaly Detector|CW Insight
    Rule`). Anomaly detectors are **flat** panes (everything the API returns
    fits; the typed `SingleMetric`/`MetricMath` structs are read first, the
    deprecated top-level fields behind `#[allow(deprecated)]` as fallback —
    old-API detectors come back on those with both structs empty; the id is
    synthesised from metric/expression + dims since the API has none).
    Contributor Insights rules are a small split (Details / Definition —
    definition JSON arrives with the list, no lazy fetch; `e` opens it via
    `raw_content`).
  - **Account Policies (key 8)** — account-level **Logs** policies
    (`DescribeAccountPolicies`, one call per policy type: data protection,
    subscription filter, field index, transformer, metric extraction). The
    row id is synthesised `type:name` since names are only unique per type.
    Per-type failures are deliberately **silent** (newer types don't exist in
    every region/partition — a warning would fire everywhere); only all five
    failing warns, with a sample error. `e` opens the policy document.
  - **Charted dashboards** (`m`, `fetch_dashboard_metrics`) — the widget grid
    drawn for real, not summarised. Three things the dashboard body does that
    cost time to rediscover:
    ① `properties.metrics` abbreviates every token it can as `"."`, meaning
    "same as the line above at this position" — `parse_widget_metrics` expands
    those against the previous **metric** line (an `{"expression":…}` line has
    no tokens and must not reset the baseline). Not expanding them charts a
    namespace-less metric that returns no data, which looks exactly like a
    quiet resource.
    ② `x`/`y` are optional; a body without them is auto-flowed by the console
    left-to-right wrapping at column 24, so the parser flows them too —
    defaulting to (0,0) stacks every widget on top of itself.
    ③ A widget's own `period` can be finer than the selected range supports (a
    1-minute widget over 7d), which CloudWatch rejects outright — the period is
    raised to the range's floor.
    ④ Metric-math ids (`{"id":"m1"}`, referenced by `{"expression":"m1+m2"}`)
    are only unique **within** a widget — every widget starts over at `m1` —
    while `GetMetricData` needs them unique per request. `dashboard_query_id`
    namespaces them by widget index and `rewrite_expression` rewrites the
    expression text to match, skipping identifiers inside single-quoted strings
    (a `SEARCH('… MetricName="Errors"', 'Sum')` argument is data, not a
    reference). One bad expression fails the *whole* call, so a region that
    errors is retried once with the expression queries dropped and sets
    `math_error` — better a dashboard missing its math than a blank one.
    ⑤ A `SEARCH()` returns **many** series under one query id, separated only by
    label, which is why `series` maps id → `Vec<CwSeries>`. It also **requires
    an explicit `Period` on the query** — without one the call fails
    `Period is required when using SEARCH`, and because validation is
    request-wide that one widget blanks every other widget in its region.
    `build_dashboard_queries` therefore sets a period on *every* expression
    query (plain math ignores it). AWS's own Network Firewall dashboard is
    built entirely from SEARCH expressions, which is how this surfaced — and
    why it isn't caught by the all-expressions-dropped fallback: with nothing
    but expressions there is no plain query left to retry with.
    Note the query cap counts *queries*, not returned metrics: one SEARCH can
    match hundreds, and `GetMetricData` bills for each.
    ⑥ Series labels can carry **dynamic-label** syntax
    (`${PROP('Dim.AvailabilityZone')}`, `${MAX}`, …). `GetMetricData` normally
    substitutes these and returns finished text, so the renderer prefers the
    **API's** label over the widget's — preferring the widget's is what showed
    raw `${PROP(…)}` on single-series widgets — with
    `resolve_dynamic_label` as a local fallback (a token it can't answer is
    dropped, never shown raw).
    ⑦ Body-level `start` (`"-PT3H"`) is the window the author views their own
    dashboard through and becomes the opening range, resolved to the *smallest
    covering* preset (rounding down would show less than they needed).
    Absolute timestamps and month/year designators yield nothing — the presets
    are all relative to now. It's adopted **inside** the fetch, because the
    range isn't known until the body has been read and doing it in the caller
    would cost a second round trip; `[`/`]` clears the flag so a refresh can't
    snap back. `periodOverride: "inherit"` discards widget periods entirely.
    ⑧ `stacked` widgets accumulate their series (the top line is the total);
    series of differing length fall back to unstacked, since there's no honest
    way to pair points that don't share a timestamp. `yAxis: "right"` metrics
    are rescaled onto the left axis's range (ratatui charts have one y-axis) —
    marked `›` in the legend with their true scale in the title, which is how
    you'd read a dual-axis chart anyway.
    ⑨ Text widgets are written in CloudWatch's markdown, which adds a **button**
    extension (`[button:primary:Label](url)`) on top of ordinary links.
    `flatten_md` renders both as text (`[ Label ↗ ]` / `Label ↗`) and drops the
    URL: nothing in the pane can follow a link and a console URL is far wider
    than the widget. The Raw section (and `e`) still has the untouched body.
    Widgets can pin their own `region`, so queries are grouped and each group
    runs against `cloudwatch_client_for(region)`; a region that fails is named
    in the header and the rest still render. Cross-**account** (`accountId` on a
    metric line) is not supported. The series cap is `MAX_DASHBOARD_QUERIES`,
    because `GetMetricData` bills per metric requested.
    `Tab`/click move a widget cursor, `⏎`/double-click zoom one widget to the
    whole pane; click targets are recorded by the renderer into
    `App.cw_dashboard_regions`, and the handler runs before `handle_mouse`'s
    overlay gate.
    Rendering is `metrics_overlay::render_cw_dashboard_metrics_overlay`:
    `timeSeries` → chart, `singleValue` → big-number tiles, `gauge` → a bar
    against `yAxis.left`, `bar`/`pie` → horizontal bars (a pie has no honest
    terminal form and the share it conveys reads fine as bars), `text` →
    unframed markdown, `alarm` → state chips from a best-effort
    `DescribeAlarms` grouped by the ARN's region (unresolved alarms still list
    by name). Logs Insights and `explorer`/`custom` widgets keep their box and
    say what they are.
- **CloudFormation stack aliases** (#462) — `Stack.AliasName` comes free on
  `DescribeStacks`: shown in the header and Overview, and searchable. It's
  a second name that can change, so `C` and every lazy fetch keep the
  stack ID / name; `SetAlias` / `RemoveAlias` are writes and never called.
  Jumps and `neboto get` still match the real name only.
- **CloudFormation Exports** (key 3) — Imports lazy; AWS *errors* (not empty)
  when nothing imports, mapped to a clean "not imported".
- **CloudFormation Deleted stacks** (Deleted sub-tab, key 4) —
  `DescribeStacks` **never returns deleted stacks**; the tab comes from a
  separate `ListStacks` phase filtered to `DELETE_COMPLETE` (retained ~90
  days, sorted newest-deletion-first in the service file since the API order
  is 90 days of CI churn). Rows are thin `StackSummary` stubs (`deleted:
  true` on `CfnStack` — no tags/outputs/parameters), with a reduced
  4-section pane (`CFN_DELETED_STACK_SECTIONS`): Drift/Changes only error on
  a deleted stack, and Outputs/Parameters/Tags are gone from the API.
  **Every CFN stack lazy fetch is keyed and addressed by the stack ID
  (ARN), never the name** — deleted stacks can only be fetched by ID, and
  delete → recreate → delete yields several stacks sharing one name (a
  name-keyed LazyMap collides). Resources/Events/Template still work by ID
  post-delete; a `DELETE_SKIPPED` resource status is the "left behind"
  signal (`decorate_cfn_status` renders it `⚠ … (retained)`), and its
  Physical ID row jumps to the orphaned live resource via
  `cfn_resource_jump_target` — which checks the section against the
  **deleted** enum when `stack.deleted` (the two descriptors differ).
  The console URL needs `&filteringStatus=deleted` to resolve a deleted
  stack ID.
- **CloudFormation Events cap** — the Events section fetches at most
  `CFN_EVENTS_CAP` (500) events; the API retains the full 90-day history and
  returns newest-first, so truncation drops the oldest and the renderer
  appends a `· showing the most recent N` note when the cap is hit. Drift
  results only exist after a console-side `DetectStackDrift` run (a mutation
  neboto never calls) — the empty Drift section distinguishes NOT_CHECKED
  from a genuinely clean IN_SYNC.
- **CloudFormation change sets (Changes section)** — `DescribeChangeSet` runs
  with **`IncludePropertyValues=true`**: each change renders an action line
  (`+`/`−`/`~`/`↷`, replacement + `PolicyAction` markers), a "Physical ID"
  row for the live resource being touched (that exact label is load-bearing —
  `cfn_resource_jump_target` keys on it, Changes-section arm, so the row
  Enter-jumps to the resource; routing = `cfn_type_jump_target`'s explicit
  table, shared with the Resources section, then
  `cfn_service_fallback_jump_target` maps any other `AWS::<svc>::<kind>` by
  its service token to a query-style landing — only Custom:: and unbrowsed
  services stay non-jumpable), plus per-property diff rows (`before → after`, values `clip_inline`d to 40 chars — property
  values can be whole policies), a `Dynamic` evaluation reads "resolved at
  execution", `RequiresRecreation != Never` gets a `⚠ recreation:` prefix,
  and `ChangeSource`/`CausingEntity` append "via …". The full before/after
  resource JSON (`BeforeContext`/`AfterContext` — the console's "JSON
  changes") is **not rendered inline**: `e` on the Changes section opens
  `change_sets_json` (contexts embedded as parsed JSON, unit-tested; falls
  back to the raw string per-context). Validations = `DescribeChangeSetHooks`
  (planned hook invocations) + `ListHookResults(CHANGE_SET, id)` (statuses
  once run) — **both best-effort**; accounts without hooks or the IAM actions
  silently render without those rows, so don't "fix" their absence with a
  load warning.
- **CloudFormation stack policy (Policy section)** — `GetStackPolicy` by
  stack ID; an absent/empty body is `None` and renders "No stack policy"
  (every resource updatable), never an empty pane. The parsed view lists
  every statement (`Action`/`NotAction`, `Resource`/`NotResource`, every
  `Condition` operator — flatten all, not first-match); an unparseable body
  falls back to raw lines. `e` opens the pretty-printed document. Live
  stacks only — the deleted-stack descriptor doesn't get it (the API needs
  a live stack).
- **CloudFormation StackSet operation results** — `⏎` on an operation in
  the Operations section (its action header, `Operation ID` or `Results`
  row — `cfn_op_results_row_target`, keyed on those labels) toggles
  `ListStackSetOperationResults` inline under it: per account/region
  status, reason, a non-SUCCEEDED account gate, OU. Row-keyed LazyMap
  (`cfn_op_results_key(stack_set, op_id)`, the IAM-permissions toggle
  shape); collapsing invalidates the entry, so re-expanding refetches.
  Deliberately **no on-enter hook** — one call per operation, and a stack
  set can have a long history. Capped at `CFN_OP_RESULTS_CAP` (500),
  sorted failures-first so the cap never hides the answer.
- **CloudFormation StackSets and `CallAs`** (#106) — `ListStackSets` runs
  twice: `CallAs=SELF` (owned sets; in the management account that already
  includes the service-managed ones) and `CallAs=DELEGATED_ADMIN`, the only
  way a **delegated StackSets administrator** sees service-managed sets.
  The second call is a `ValidationError` in every other account, which is
  expected, so it stays silent (`not_delegated_admin`); other failures warn.
  Results merge by stack-set id. A set found the second way carries
  `delegated_admin` and every follow-up call (`DescribeStackSet`,
  `ListStackInstances`, `ListStackSetOperations`,
  `ListStackSetOperationResults`) **must repeat the same `CallAs`**, or AWS
  reports the set as missing — go through `CfnStackSet::call_as()`. Calls
  and lazy keys use the stack-set **id** (`api_key()`), which the APIs
  accept for `StackSetName` and which stays unique when a self-managed and
  a service-managed set share a name. Rejected: a sticky `CallAs` toggle
  (the WAF-scope shape) — nobody would know to press it, and the probe is
  one cheap call.
- **CloudFormation progress rollup** (`f` on the Events section, both
  descriptors) — flips the body from the chronological stream to a
  per-resource "what's left" rollup (`cfn_progress_rollup`, unit-tested):
  latest status per logical ID, grouped In progress (longest-running first,
  with elapsed) / Not started / Failed (reason inline) / Complete, plus an
  Operation + counts header. The **operation window** is bounded walking
  newest-first to the stack-level `*_IN_PROGRESS` event whose reason contains
  `"User Initiated"` (rollback phases don't carry it, so a failed create and
  its rollback stay one window) or to the previous op's terminal stack event;
  no marker found ⇒ a `window truncated` note, never silently mixing
  operations. **Not started** = template resource set minus event-seen IDs
  (`parse_template_resource_ids` → `CfnTemplateResource`: serde_json for
  JSON, an indent scan of the top-level `Resources:` block for YAML — no
  YAML dependency; `Type:`/`Condition:` are only read at an entry's
  first-child indent so `Type: forward` inside Properties can't shadow
  them; unparseable ⇒ rollup renders without the group + a note), and
  **only while a CREATE/DELETE op is `*_IN_PROGRESS` over a complete
  window** — an update touches only changed resources ("no events" ≠
  "pending", noted in the header instead), a settled op has nothing left
  (`Condition:`-false resources never emit events and read as eternally
  "not started" otherwise — shipped once against a finished stack's
  condition-gated IAM policies), and a truncated window makes the seen-set
  unreliable. `Condition:`-carrying entries that do appear mid-create are
  annotated "conditional — skipped if its condition is false" (conditions
  can't be evaluated client-side). While the
  op is `*_IN_PROGRESS` and the section is active, `cfn_progress_tick`
  (250ms Tick, 10s gate) refetches events via **`retrigger_lazy`** — the
  contains-guard-skipping, no-Loading-flash variant of `trigger_lazy` added
  for exactly this (the pane keeps the stale rollup until the fresh result
  overwrites it; epoch stamping still drops cross-credential strays). The
  toggle (`App.cfn_events_progress`) is sticky like the flat view; the
  footer advertises `f progress` / `f events` on the Events section.
- **IAM** — the `List*` APIs **omit attributes** even though they exist on the
  returned type (documented AWS behavior, not an SDK gap): `ListRoles` drops
  Tags + PermissionsBoundary + RoleLastUsed, `ListUsers` drops Tags +
  PermissionsBoundary, `ListPolicies` drops Tags. So every Tags section (and
  the role's Last Activity / both boundary rows) renders from the **lazy**
  detail bundle (`GetRole` / `GetUser` / `ListPolicyTags`), never from
  `resource.tags()` — and the `tag:` search filter can't match IAM
  roles/users/policies, since eager per-entity Gets would be N extra calls per
  load. Don't "fix" a blank Tags section by reading the list output; it's
  empty by API design. Groups genuinely have no tags at all.
  **AWS-managed policies**: the Policies tab lists customer-managed
  policies (`Scope=Local`) plus the AWS-managed ones **attached to
  something** here (`Scope=AWS, OnlyAttached=true`, phase 2b — not a core
  phase). All ~1,400 AWS-managed policies were noise; the attached few are
  what Permissions rows and pasted ARNs point at, and their panes work on any
  policy ARN (`GetPolicyVersion`, `ListEntitiesForPolicy`, Access Advisor).
  They list as `AWS managed` and search as `aws-managed`; a jump to one keeps
  the **whole ARN** (its `id()`), so a customer policy named
  `AdministratorAccess` can't take it. They can't be tagged, so the Tags
  section says that and skips `ListPolicyTags`. An unattached one still
  isn't listed — a jump to it lands on an empty filter (`e` on a
  Permissions row still opens it via `GetPolicy`).
  **Credential report**: `iam:GenerateCredentialReport` is a **mutation**
  (it creates the report), so the read-only guard rejects it. A credential
  report view may only call `GetCredentialReport`, and must degrade to "no
  report generated" when none exists.
  **Permissions vs Policies**: Permissions *names* what's attached (managed
  rows `("  name", arn)`, inline rows `("  name", "inline")` — the shape
  `iam_permissions_row_target` keys `⏎` and `e` on, so change them
  together); the **Policies** section shows every document (own list calls,
  so it doesn't wait on Permissions; `MAX_POLICY_DOCS` = 20, `buffered(5)`
  because IAM throttles a burst). `⏎` on a managed row follows its `→` to
  the policy's pane, landing on Document (`jump_landing_section`); an inline
  row has no pane, so `⏎` moves to Policies onto that document
  (`try_iam_inline_policy_open`, held in `iam_pending_policy_doc` until the
  documents load). There used to be an Enter-to-expand of the document under
  the row instead — it shadowed the row's `→`, duplicated Policies, and was
  cursor state the flat view, `X` and `neboto get` couldn't reach. Headers
  carry no count (`Managed Policies`, not `… (3)`) so export keys stay
  stable.
- **IAM Instance Profiles** (Profiles sub-tab, key 8, #106) — one
  paginated `ListInstanceProfiles` in the IAM load (phase 4b, not a core
  phase: a failure warns, never counts toward the all-failed error). Each
  profile **embeds its roles**, so there's no per-profile call, and the role
  pane's Overview "Instance Profiles" rows are derived from the loaded rows
  (`App::instance_profiles_for_role`, on-screen list then warm IAM cache) —
  zero API. A profile with no role is `ResourceState::Idle`, label "no
  role" (its role was deleted; an instance using it gets no credentials).
  `id()` is the ARN; `:instance-profile/` ARNs jump here by name, so the
  EC2 instance's profile ARN and the role pane's rows both land on it. Flat
  pane — `details()` already says everything `ListInstanceProfiles` returns.
- **IAM Access Advisor** (Last Accessed section on role / user / group /
  managed-policy panes, #106) — the **only non-Get/List IAM call**:
  `GenerateServiceLastAccessedDetails` starts a report job, then
  `GetServiceLastAccessedDetails` is polled once a second until it finishes
  (60s timeout, then an inline "press r to retry"). It's on `ALLOW_OPS` in
  `scripts/check-readonly.py` on purpose: AWS rates it a Read action, puts
  it in `IAMReadOnlyAccess`, and it creates no resource. That reasoning does
  **not** extend to `GenerateCredentialReport`, which writes a report the
  whole account then sees — keep that one out. `SERVICE_LEVEL` granularity
  only: `ACTION_LEVEL` covers a handful of services and would read as
  "everything else unused". One `LazyMap` keyed by ARN feeds all four panes
  (`trigger_iam_last_accessed_load` downcasts whichever is selected). A
  report on a group or policy names the principal that last used each
  service (`LastAuthenticatedEntity`); on a role or user that's the subject
  itself, so the renderer hides it.
- **IAM Identity Providers** (Providers sub-tab, key 6) — SAML + OIDC in one
  list; both list calls are unpaginated, and the OIDC one returns **only
  ARNs**, so everything else rides the lazy `Get*Provider` bundle. A
  provider's `name` is everything after `…provider/` in the ARN — for OIDC
  that's the full issuer host **+ path** (EKS issuers are
  `…/id/HEX`), which is why the `:saml-provider/`/`:oidc-provider/` jump
  classifiers don't path-strip like `:role/` does. The SAML metadata document
  is fetched but only its **size** is kept.
- **IAM Account Settings** (Account sub-tab, key 7) — one synthetic row
  (`iam-account-settings`) built eagerly from `GetAccountSummary` +
  `GetAccountPasswordPolicy` + `ListAccountAliases`; call failures render
  inline in the pane sections, never as load warnings. Two things people
  trip on: `GetAccountPasswordPolicy` returns **NoSuchEntity when the account
  uses the AWS default policy** — that's the normal case, rendered as
  "default applies", not an error; and the row's list **state colour is a
  root-credential report** (red = root access keys exist, yellow = root MFA
  off), driven off the summary map's `AccountAccessKeysPresent` /
  `AccountMFAEnabled`.
- **IAM credential report** (Account pane's Credential Report section, #106)
  — `GetCredentialReport` **only**. `GenerateCredentialReport` writes a
  report the whole account then sees, so it stays a mutation to the
  read-only guard (unlike Access Advisor's job, #215). The consequence is
  the design: a report lives ~4h after someone generates it, so most of the
  time the call fails `ReportExpired` / `ReportNotPresent` /
  `ReportInProgress`. Those three are mapped to `Ok` states
  (`IamCredentialReport::{Expired, NotPresent, InProgress}`) and render a
  dim "run `aws iam generate-credential-report`, then press r" hint — never
  an error. The CSV is parsed **by header name** (AWS has added columns
  before); no field contains a comma. "Old"/"unused" is one 90-day line for
  keys and passwords. Root is listed first and any active root key is a ⚠.
  User rows aren't jumpable — the row value is the summary, not the ARN.
  The demo account answers `ReportExpired`, the realistic state: a present
  report's CSV is base64 inside the response, so fixture placeholders
  can't keep its dates relative to now.
- **IAM Access Analyzer** (Analyzer sub-tab, key 5) — an **extension** of the
  IAM service (second client + a late streaming step), **not** a new
  `ServiceType`; fully error-tolerant so no-analyzer / permission gaps never
  break the core IAM load. **Two finding paths, split by analyzer type**:
  external-access analyzers (`ACCOUNT` / `ORGANIZATION`) stay on v1
  `ListFindings` (`AccessAnalyzerFinding`: principal, actions, conditions —
  richer than v2's summary, and `@audit`'s public-access relay downcasts it);
  unused-access analyzers (`*_UNUSED_ACCESS`, which reject v1) go through
  `ListFindingsV2` filtered to `status = ACTIVE` (`AccessAnalyzerUnusedFinding`,
  type string `Access Analyzer Unused Finding`; the tab's filter is the pipe
  pair). Its list failure **warns** (a missing `ListFindingsV2` grant must not
  read as "no unused access") and is capped at 2000 per analyzer. The v2
  summary carries no usage data, so last-accessed comes from a lazy
  `GetFindingV2` (every `finding_details` variant flattened); the
  recommendation is a lazy `GetFindingRecommendation`, UnusedPermission
  findings only, and `ResourceNotFoundException` means "none generated" —
  `GenerateFindingRecommendation` starts a job and is never called. Archive
  rules come from `ListArchiveRules` (keyed by analyzer ARN, takes the *name*);
  its summary already holds the filter, so `GetArchiveRule` adds nothing.
  Internal-access analyzers (`*_INTERNAL_ACCESS`) are still skipped. `@audit`
  is untouched: it reads only `AccessAnalyzerFinding`, and its
  "no analyzer" check already ignores unused-access analyzers.
- **Security groups** — EC2 `SecurityGroup` and VPC `VpcSecurityGroup` share one
  Inbound/Outbound/Used-By/Tags split pane. "Used By" (ENIs) is lazy.
  A group with any **inbound** `0.0.0.0/0` / `::/0` rule is the one SG with a
  state (`sg_exposure_state`): red `●`, label `open to world` — so `F` filters
  the list to exposed groups, `z`'s state sort floats them first, and the
  label is in `search_text`. Every other group stays `stateless()`; world
  *egress* is the AWS default and not flagged. Zero API — this is the
  list-level slice of the shelved `@audit` sweep (#124), not a revival of it.
  **`unused`** (#106) is the second state: a group no network interface
  carries is `ResourceState::Idle` (muted `◌`, label `unused`), so `F` picks
  it like an available EBS volume. Open-to-world wins when both apply — the
  rule is the risk the moment anything attaches the group. The attached set
  is one paginated `DescribeNetworkInterfaces` (`fetch_attached_group_ids`):
  `@ec2` reuses its ENI phase, which is why that phase now runs **before**
  security groups; `@vpc` makes its own scan ahead of its SG phase. The set
  is all-or-nothing — a failed page leaves every group unmarked, since a
  partial set would call attached groups unused. The VPC `default` group is
  never flagged (it can't be deleted). **Unused ≠ safe to delete**, and the
  Used By section's empty state says why: a group referenced only by another
  group's rules, a launch template / launch configuration, or ENIs in a
  shared-VPC participant account has no ENI this account can see. That's
  also why there's no "delete candidates" view.
- **VPC extras** (beyond the core subnet/SG/NACL/endpoint tabs) — tab 3
  **Routing** and tab 4 **Gateways** are *grouped* tabs (pipe filters:
  route tables + prefix lists; IGWs + NAT GWs + **egress-only IGWs**); tab 5
  **Peering**; tab 9 **VPN** groups connections + **VGWs** + **customer
  gateways** (CGW rows stream from the same describe that feeds the VPN
  ip/asn enrichment map); tab `0` **DHCP options sets**. All stream as late
  best-effort phases, and **every phase with a paginated API paginates** (the
  local `stream_phase!` macro streams each page as its own batch — a bare
  `.send()` silently truncated >1000-item accounts). EO-IGW / VGW / CGW are
  flat `details()` (complete as
  flat); `eigw-`/`vgw-`/`cgw-` ids are Enter-jumpable. The VPC pane has a
  lazy **Flow Logs** section (key 4, before Tags — `DescribeFlowLogs`
  filtered `resource-id`=vpc, `lazy.vpc_flow_logs` keyed by VPC id): status /
  traffic type / destination per log, ⚠ delivery errors, and an explicit
  "traffic is not being captured" empty state (VPC-level logs only). The
  Overview's "DNS / DHCP" group leads with the enableDnsSupport /
  enableDnsHostnames flags — a lazy per-VPC `DescribeVpcAttribute` pair
  (`lazy.vpc_dns_attrs`; triggered on drill-in too, since Overview is the
  default section).
  - **Client VPN endpoints** (`ClientVpnEndpoint`, #420) — no 11th key: they
    join tab 9 (VPN) by the pipe filter, since it is already where remote
    access lives. Six sections: Overview (lazy, shares the rules hook so it
    can say `⚠ N rule(s) let every client reach 0.0.0.0/0`; a failed rules
    fetch reads `unknown — see ⚠ below`, never "no rules"), Authorization,
    Routes, Networks, Connections (each one lazy per-endpoint `Describe…`,
    keyed by endpoint id, capped: rules/routes 500, subnets 100, connections
    200) and Tags. Auth is **references only** (directory id, SAML provider
    ARN, ACM root-cert ARN; the ARNs jump through the generic classifier).
    `Log Group` is a bare name, so `cvpn_row_jump_target` routes it to
    CloudWatch. Status codes are lowercase-dashed (`pending-associate` is
    "created, no subnet yet": can't connect). All timestamps are ISO strings,
    formatted by `cvpn_ts`, not `DateTime`. The connections API returns
    ended sessions too; live ones sort first. `cvpn-endpoint-` ids jump to
    tab 9. No `m` metrics (`AWS/ClientVPN` would need its own spec).
  - **DHCP options sets** — eager Overview / VPCs / Tags split pane; the VPCs
    section filters sibling `Vpc` rows by `dhcp_options_id` (no fetch), and the
    VPC pane's Overview folds the resolved options in as a "DNS / DHCP" group
    (`pretty_dhcp_key` labels). `dopt-` ids are Enter-jumpable.
  - **Peering connections** — eager Overview / Tags pane: status (+message,
    expiry for pending), per-side Requester/Accepter blocks (VPC id jumpable,
    all CIDRs deduped across `cidr_block`+`cidr_block_set`, owner, region, DNS
    resolution flags). Cross-account/region sides only resolve locally.
    `pcx-` ids (e.g. route-table targets) are Enter-jumpable.
  - **Managed prefix lists** — AWS-managed lists (`owner == "AWS"`) are
    `is_noise()`. Overview / **Entries** (the one lazy VPC section:
    `GetManagedPrefixListEntries` paginated, `lazy.pl_entries` keyed by pl id) /
    Tags. `pl-` ids (route destinations, SG rules) jump to the Routing tab.
    **Security group rules expand them** (#106): the SG panes' Inbound /
    Outbound hooks (`trigger_sg_prefix_lists_load`) fetch every distinct
    `pl-` id the rules reference (cap `MAX_SG_PREFIX_LISTS`) into the same
    `pl_entries` map, and `sg_rule_rows_expanded` lists the CIDRs under each
    prefix-list rule — `PL_PREVIEW_ENTRIES`, then a count, because the
    AWS-managed lists (CloudFront origin-facing, S3) run to hundreds. The
    flat `details()` view keeps the bare id.
  - **Endpoint services** (PrivateLink provider side, #96) — the services
    this account **publishes** (`vpce-svc-…`,
    `DescribeVpcEndpointServiceConfigurations`, phase 8b) share the
    Endpoints tab with the consumer's endpoints as a grouped tab
    (`VPC Endpoint|Endpoint Service`): VPC's ten keys are taken, and both
    sides are PrivateLink. Overview / **Connections** / **Permissions** /
    Tags. The Overview's connection summary (`⚠ N waiting for you` for
    `pendingAcceptance`, counts by state, an 8-row preview) shares the
    Connections hook (`lazy.eps_connections`, keyed by service id:
    `DescribeVpcEndpointConnections` filtered `service-id`, capped at
    `MAX_EPS_CONNECTIONS`, pending first then newest, plus the SNS
    connection notifications — those fail on their own, inline). Private DNS
    shows the verification state and, until verified, the TXT record to
    publish. **A connection's endpoint id lives in the consumer's account**:
    the classifier sees a `vpce-` token in the row, so
    `App::generic_jump_allowed` (the one filter both the `⏎` and `→` chains
    put on the generic classifier) drops `vpce-` targets on this pane unless
    the endpoint is a loaded row — your own endpoint to your own service
    still jumps. Allowed principals render as plain lines (other accounts'
    ARNs); `*` is flagged, and again when acceptance isn't required. The
    other direction: a consumer endpoint whose `service_name` matches a
    loaded endpoint service gets an `Endpoint Service` row (a `vpce-svc-`
    id, which the generic `vpce-` arm routes to the same tab). `C` offers
    the read commands only — accept / reject a connection and the
    permission edits are left out (they grant or cut another account's
    network access). `m` charts `AWS/PrivateLinkServices` (see
    `docs/RICH-VIEWS.md`). Not run against a real account: the metric
    dimension sets and the console deep link
    (`#EndpointServiceDetails:endpointServiceId=`) are unverified.
- **Compute Optimizer lens** (B7) — a lazy **Optimizer** section on five panes:
  EC2 instance (key 9), EBS volume (5), Lambda (6), ASG (5), ECS service (7).
  Not a `ServiceType`: `aws/services/computeoptimizer.rs` flattens the per-ARN
  `Get*Recommendations` into one `OptimizerRec`; `details_pane::optimizer_lines`
  is the shared row-builder. `App.optimizer_recs` is keyed by ARN (region+account
  are inside the ARN, so no staleness across switches); enrollment is a one-shot
  `GetEnrollmentStatus` (`App.co_enrollment`, reset on region/profile switch) —
  unenrolled accounts get a hint row and no per-resource calls. EC2/EBS ARNs are
  built from region + `account_id`; `AsgGroup.arn` is captured from the SDK
  (contains a UUID). "No recommendation" (`Loaded(None)`) is a normal state, not
  an error.
- **EC2 instance OS** — from `PlatformDetails`, which `DescribeInstances`
  returns for every instance (`Platform` is set only for Windows, so a
  Linux instance used to carry nothing and the pane guessed `Linux/UNIX`).
  `Ec2Instance::os_family` (Windows / Linux — every non-Windows label is a
  Linux distribution) and `os_label` (`Linux`, `RHEL`, `SUSE`, `Ubuntu
  Pro`, `Windows + SQL`, …) feed the list's second column (`t3.large ·
  RHEL`), `search_text` (the family in lowercase as well, because the
  fuzzy matcher scores an exact-case hit higher and a tag that happens to
  spell `l…i…n…u…x` outranked real Linux boxes) and the Overview's
  Platform row (AWS's label as-is; an Architecture row only when AWS sent
  no platform, never a guess). **It is the AMI's billing label, not the
  running OS**: a custom or BYOL image can say `Linux/UNIX` over anything,
  and distro / version (Amazon Linux 2023, Ubuntu 22.04) aren't in it — the
  SSM agent's `PlatformName` / `PlatformVersion` (`@ssm` Fleet) are, for
  managed instances only. An exact `os:` filter (like `tag:`) was
  considered and left until someone asks.
- **EC2 instance Console section** (key 7, `GetConsoleOutput`) — the system
  log the console shows under *Get system log*; lazy `lazy.ec2_instance_console`
  keyed by instance id, same shape as User Data. The buffer comes back
  **base64** and is decoded + sanitised (`sanitize_console_line`: ANSI
  escapes, C0 bytes and `\r` stripped, tabs expanded) so a raw kernel line
  can't break the pane. The call asks for `latest=true` (most recent 64 KiB,
  documented as Nitro-only) and **retries without it** on
  `UnsupportedOperation` / `InvalidParameter*` rather than failing the
  section; without `latest` AWS returns the buffer posted after the last
  state transition, which is what the console shows. `Loaded(None)` (no
  `output` field) is normal for minutes after a launch/reboot — the section
  says so instead of erroring. Free, control-plane, never touches the guest,
  hence a default on-enter hook. `e` on the Console section opens the raw
  log (`.log`, one `#` header line) and on User Data the raw script (`.sh` /
  `.yaml` / `.txt` sniffed from line 1, no header — `#!` and `#cloud-config`
  must stay first) via `editor_override_content`, not the snapshot JSON.
  `GetConsoleScreenshot` (a JPEG) is deliberately not offered.
- **EC2 user data** (instance User Data section + launch-template `UserData`)
  goes through `ec2::decode_user_data`: base64, then **gunzip** when the
  bytes start `1f 8b`. Terraform's `cloudinit_config` gzips by default
  (`H4sI…` encoded) and cloud-init accepts it, so this is common, not exotic
  (#133). The gunzip is capped at 1 MiB (16 KB encoded can expand a
  thousandfold), and anything still not UTF-8 falls back to the raw base64,
  never an empty row. A gzipped MIME multipart is shown as the MIME text;
  its parts aren't split out.
- **EC2 instance IMDS block** (Security section) — straight off
  `DescribeInstances`' `MetadataOptions`; `http_tokens = optional` is
  flagged `⚠` because it still answers IMDSv1, the SSRF-to-credentials path.
  An `http_endpoint = disabled` instance shows only that row (the token
  setting is moot). CPU options / lifecycle / tenancy / placement group /
  capacity reservation ride the same response into Launch Config (#193).
- **ALB → WAF** (#106) — the LB Overview section's on-enter hook
  (`trigger_lb_web_acl_load`) runs `wafv2:GetWebACLForResource` for
  **application** LBs only (NLB/GWLB can't carry an ACL), always on the
  regional wafv2 client: an ALB's ACL is REGIONAL whatever `App.waf_scope`
  says. No association is an empty success, rendered `⚠ none` on an
  internet-facing ALB (an unfiltered public entry point) and plain `none`
  on an internal one. The ACL's ARN row jumps to the WAF tab. Rejected: the
  zero-call reverse map from a warm `@waf` cache's `ListResourcesForWebACL`
  — it only works after visiting `@waf`, and a cold cache would read as
  "no WAF". WAF Classic (`waf-regional`) associations aren't checked.
- **ELB Attributes "Key Settings"** — the LB and target-group Attributes
  sections lead with named rows looked up by AWS's dotted key
  (`deletion_protection.enabled`, `stickiness.*`,
  `deregistration_delay.timeout_seconds`, …) above the unchanged raw list.
  A key the LB type doesn't have (ALBs carry no
  `load_balancing.cross_zone.enabled`; it's always on) just omits its row —
  don't synthesize a default, the value would be a guess.
- **Auto Scaling Lifecycle section** (#106) — lazy, keyed by group name:
  `DescribeLifecycleHooks` (unpaginated — 50 hooks per group max) and
  `DescribeWarmPool` run concurrently and are kept as **separate `Result`s**
  in `AsgLifecycle`, so a denied warm-pool call doesn't hide the hooks. A
  group without a warm pool is a *successful* `DescribeWarmPool` with no
  `WarmPoolConfiguration` — that's `Ok(None)`, "No warm pool", not an error.
  An unset `MaxGroupPreparedCapacity` means "the group's max size", which is
  how it's rendered. Warm instances use the Instances section's table shape.
- **Auto Scaling Scaling section** (#399) — lazy, keyed by group name: four
  independent calls (`DescribePolicies`, `DescribeScheduledActions`,
  `DescribeInstanceRefreshes` capped at the newest 10, and
  `DescribeNotificationConfigurations`, grouped per topic) kept as separate
  `Result`s in `AsgScaling`. Policy alarm rows carry the alarm ARN as the
  value, so the generic ARN classifier jumps to the Alarms tab. A policy
  with no `Enabled` is on. Rejected: the predictive scaling forecast
  (`GetPredictiveScalingForecast`), low value for a read-only browser.
- **EC2 instance Load Balancing section** (key 4,
  `elb::fetch_instance_lb_membership`) — "is this instance behind a load
  balancer?". **There is no reverse API** (nothing answers "which target
  groups hold target X"), so the lazy fetch lists every target group, keeps
  the ones that could hold the instance (same VPC; `instance`-type matched on
  the instance id, `ip`-type on its private IPs — `lambda`/`alb`-type groups
  can't hold it), and probes each with `DescribeTargetHealth`, 8 at a time.
  Capped at `MAX_INSTANCE_LB_CANDIDATES` (a large account would otherwise
  make hundreds of calls from a `Tab` press); when the instance carries an
  `aws:autoscaling:groupName` tag, one `DescribeAutoScalingGroups` supplies
  the ASG's attached groups (`TargetGroupARNs` + `elbv2` traffic sources) and
  they **sort first**, so they're always inside the cap. The ASG lookup and
  individual health calls fail soft (a `⚠` row); only `DescribeTargetGroups`
  failing errors the section. Load-balancer names come from the ARN
  (`lb_kind_and_name`), no `DescribeLoadBalancers`. The `Target Group` /
  `Load Balancer` rows carry ARNs so the generic ARN classifier jumps them.
  Rejected: loading every group's targets at ELB list time (N+1 calls on
  every ELB load and watch tick, for a question asked from the instance).
  Only the primary private IP of each ENI is known (`EmbeddedNic`), so an
  `ip`-type registration on a secondary IP isn't matched.
- **EBS fast snapshot restore** (#106) — one account-wide
  `DescribeFastSnapshotRestores` ahead of the Snapshots phase, joined by
  snapshot id onto `EbsSnapshot.fast_restore` (`disabled` entries are
  dropped — AWS keeps them for a while after, but they no longer bill). It's
  a ⚠ on the Overview section because FSR bills per AZ-hour whether or not
  anything restores from the snapshot, which is the forgotten-cost case.
  `fast_restore` is an `Option`: a failed call is `None` and renders
  **unknown**, never "off" — a cost flag must not read "fine" exactly when
  it couldn't check. `disabling` AZs are listed but not counted as "on".
- **EC2 CPU credits** (#106) — the instance Overview section's on-enter hook
  fetches `DescribeInstanceCreditSpecifications` for **T-family only**
  (`ec2::shows_cpu_credits`: `is_burstable` — t2+, not `t1`, which predates
  credits, nor `trn` — and not terminated; a no-op for everything else, so
  no row and no call).
  The credit *balance* is CloudWatch `CPUCreditBalance` and belongs on `m`.
- **EC2 instance Health + EBS volume Modification** (#398) — the instance
  Overview's on-enter hook (`trigger_ec2_overview_load`, which also fires CPU
  credits) lazily runs `DescribeInstanceStatus` for **running** instances
  only: without `IncludeAllInstances` AWS returns no row for anything else,
  so other states make no call. Rows: system / instance / attached-EBS status
  (`impaired` is `✗`, `insufficient-data` / `initializing` `⚠`) and each
  scheduled event (retirement, reboot…) with its window. `Loaded(None)` is
  "not reported yet" (first minutes after launch). Rejected: batching at list
  time (a call per 100 ids on every load and watch tick, for data that's
  stale in a minute and only read from one pane). The EBS volume Overview
  likewise lazily runs `DescribeVolumesModifications` and shows rows only
  when a modification is on record (AWS keeps it ~24h after it completes);
  none is the normal case and renders nothing. Not verified against a real
  account. Left for later: instance type specs (`DescribeInstanceTypes`),
  event windows, snapshot lock / tier, Recycle Bin, AMI references, EIP PTR.
- **EBS / AMIs / Snapshots / Launch Templates** — EC2 sub-tabs (keys 3, 5–7),
  **self-owned only**. Cross-jumps: `snap-`→Snapshots, `vol-`→EBS, `i-`→instance.
- **ENIs** — EC2 sub-tab (`Ec2View::NetworkInterfaces`, key 4): paginated
  `DescribeNetworkInterfaces` (ENIs are the type most likely to exceed one
  1000-item page). The reverse index for "whose IP is this?" — every private
  IPv4 (secondaries included; EKS/Lambda/ELB ENIs carry many), IPv6, private
  DNS, SG ids/names, and the requester id are in `search_text()`. Split pane
  Overview (requester id = the what-made-this signal for managed ENIs) /
  Addresses / Attachment / Tags; VPC / subnet / SG / instance rows jump.
- **Elastic IPs** — EC2 sub-tab (key 8), `DescribeAddresses` (no paginator).
  Flat `details()`; **unassociated** EIPs render with a yellow state dot
  (`state()` → `Pending`) so billable idle spend pops. `i-`/`eni-` rows jump.
  (EC2's tab bar uses the responsive `subtab_bar::render_subtab_bar` helper.)
- **Identity Center** — five sub-tabs: Instance / Permission Sets / Users /
  Groups / **Applications**. Every type has a split pane. The instance pane is
  Overview (eager `DescribeInstance` enrichment — created date, KMS encryption;
  MFA/session/identity-source have **no public read API**, noted inline) /
  ABAC (lazy, `Ok(None)` = not configured) / Trusted Issuers (lazy, N+1
  describe) / Summary (sibling counts, zero-fetch). Users & groups carry an
  **Access** section — `ListAccountAssignmentsForPrincipal`, and for users
  *effective* access (direct + per-group, annotated "Via group X"); PS names
  resolve from the loaded sibling list, account ids enrich to `id (name)` via a
  one-shot best-effort `organizations:ListAccounts` (`ic_account_names`,
  profile-scoped). Users/groups ingest full identity-store fields (status →
  disabled reads unavailable, title, external IDs = the SCIM/identity-source
  signal, created/updated). Applications load eagerly from `ListApplications`
  (no N+1); Assignments is lazy (+ `GetApplicationAssignmentConfiguration`
  assignment-required flag). **Auth** (#106) is lazy too: one `LazyMap`
  entry (`IcAppAuth`) holding three independent `Result`s —
  `ListApplicationAuthenticationMethods` / `ListApplicationAccessScopes` /
  `ListApplicationGrants`, run with `tokio::join!` — so one denied call
  leaves a ⚠ in its own group and the other two still render; the lazy
  slot itself never errors. Most applications have no OAuth config, so an
  empty part reads "None configured", and a `ResourceNotFoundException` on
  these calls is treated as empty rather than a failure. The IAM method's
  actor policy is a smithy `Document`, pretty-printed via
  `aws::document::document_pretty`. Trusted-token-issuer ARNs on a
  JWT-bearer grant don't jump — issuers live on the Instance pane's Trusted
  Issuers section, not a list a jump can land on.
  `ic_jump_target` (a specialized classifier) wires
  `Enter` across the IC graph (members↔users↔groups, assignments→principal/
  account, access→permission set/account, app assignments→principal).
- **Organizations** (`@org`, `organizations.rs`) — sub-tabs Overview / Accounts
  / **OUs** / Policies / Delegated / Trusted, streamed as sequential phases.
  The **OU pane** (`OrgUnit`) is Overview / **Children** / **Policies** /
  **Tags**, all four fed by **one** lazy bundle (`fetch_org_ou_details`,
  `lazy.org_ou_details` keyed by OU id — the Route53-Profiles pattern): child
  OUs (`ListOrganizationalUnitsForParent`) + accounts parked directly in the
  OU (`ListAccountsForParent`), the effective policy set (below), and tags
  (`ListTagsForResource` — OUs carry no eager tags, so `Resource::tags()`
  stays empty and the section reads the bundle). Each part records its own
  error string so one missing permission doesn't blank the other sections.
  `OrgUnit.parent_id` (the `ou-…`/`r-…` above it) feeds a jumpable Overview
  "Parent" row. `OrgUnit::name()` is the **full path**
  (`Root/Workloads/NonProd`, precomputed in `new()` since `name()` returns
  `&str`), not the bare OU name: sibling names are unique but names repeat
  across branches, and name-ascending `z` sort then lays the list out as the
  tree. The pane header still shows the short `ou_name`.
  **Effective policies** — `ListPoliciesForTarget` returns only what's
  attached **directly** to the one target you name, but SCPs/RCPs are
  inherited down the tree and most orgs attach them at an OU, so a bare
  per-target call showed an account no SCPs at all. The account and OU panes
  therefore share one walk (`org_roots_info` → `ancestor_chain` →
  `effective_policies`, all in organizations.rs): `ListParents` +
  `DescribeOrganizationalUnit` climb to the root, then every enabled policy
  type is listed against the target **and each ancestor**, each result
  tagged with its attachment point (`OrgAttachedPolicy.source`, `None` =
  direct). Both panes render it through `details_pane::org_policy_rows` —
  grouped by type, direct first then outward, each row annotated
  `· inherited from <OU> (ou-…)`. The one `ListRoots` call does double duty:
  the enabled policy types (the API demands a type filter and rejects
  disabled ones — probing beats eating an error per type; falls back to
  trying all seven) **and** the root id→name map, since `ListParents`
  reports a root's id but no name and `DescribeOrganizationalUnit` won't
  accept a root id. A type that simply isn't listable is skipped silently;
  only a denial is reported. **Do NOT collapse the policy rows' shape**:
  `("  {name}", "{policy_id}")` is what `org_account_scps_row_target` (the
  `e`/`v` document fetch) and `org_row_jump_target` (⏎) both key on — and
  that fetch is **section-gated to Policies**, because the OU Path section's
  ancestor rows have the identical shape while an OU id is not a policy id.
  **Jumps**: Organizations ids carry no ARN
  and a bare account id is just a number, so `org_row_jump_target` classifies
  by the *value's* shape (`ou-`/`r-` → OUs, `p-` → Policies, 12 digits →
  Accounts), gated on the service being current **and** on the row being a
  list item (`"  name"` → id) or an explicit "Parent" row — otherwise an OU's
  own "OU ID" row would link to itself. It also makes the account pane's SCP
  rows and the policy pane's attached-target rows Enter-jumpable for free.
- **Organizations Overview pane** (`OrgInfo`, sections Overview / Account
  Creation / Handshakes) — one lazy bundle (`fetch_org_activity`,
  `lazy.org_activity` keyed by org id), each part with its own error.
  `ListCreateAccountStatus` is filtered to IN_PROGRESS + FAILED (a succeeded
  creation is just an account in the Accounts tab). Handshakes try
  `ListHandshakesForOrganization` and fall back to
  `ListHandshakesForAccount` on a denial, saying the list is this account's
  only. Both calls work only from the management account or a delegated
  admin, so a denial (`AccessDeniedException` /
  `AWSOrganizationsNotInUseException`) is a dim `·` hint, not a ⚠ error.
- **Organizations member-account switch** — `s` on an `OrgAccount` row
  assumes a configured role (`org_access_roles` list, else the single
  `org_access_role`, default `OrganizationAccountAccessRole`; Control Tower
  wants `AWSControlTowerExecution`) in that account and re-points the whole
  app at it, exactly like a profile switch (`AwsClients::assume_org_role` →
  `App::switch_org_role` → the shared `reset_account_scoped_state` +
  `install_new_clients` helpers — new account-scoped lazy state MUST be
  cleared in the former, which `switch_profile` also uses). With **several**
  configured roles `s` opens the role picker (`org_role_selector.rs`,
  last-used preselected); with one it fires directly. **Discoverability**
  (#86): `supports_org_assume()` puts `s assume role` in both panes' status
  bars, and the account's Overview section ends in a dim `· press s to
  assume <role> …` row (names the picker + last-used role when several are
  configured) so the unfocused preview says it too. Both gate on
  `org_assume_eligible`, which mirrors `trigger_org_role_switch`'s two
  refusals (not ACTIVE / already browsing it) — keep them in step, or the
  hint advertises a key that only errors. A denied/missing-role failure
  appends a pointer to `org_access_role(s)` (`org_assume_error`). Every session is
  scoped down with the AWS-managed `ReadOnlyAccess` **session policy**
  (`policy_arns` on AssumeRole), so assumed credentials can never mutate.
  `ReadOnlyAccess` has gaps, though — it grants no `controltower:List*`, so
  an assumed session failed every Control Tower phase with "because no
  session policy allows …" while the underlying role was admin. The fix is
  `READONLY_SUPPLEMENT_POLICY`, an **inline** session policy passed
  alongside the managed ARN (session policies union with each other, then
  intersect with the role's identity policy — so a read-verb supplement
  widens coverage without ever making the session writable). Both call sites
  must stay in step: the `AssumeRoleProvider` in `build` and the eager STS
  probe in `assume_org_role` — a probe that passes different policies than
  the real session validates the wrong thing. The
  AssumeRole is validated with a direct STS probe *before* any state is torn
  down (invited accounts lack the role — that error must leave the current
  view intact); credentials auto-refresh via `AssumeRoleProvider`. Region
  switches keep the assumed role; profile switches drop it. **Landing**: a
  successful assume lands on the config `default_service` (Organizations is
  management-account-only inside a member account); exiting lands back on
  the Organizations account list (the assume → inspect → exit → next-account
  loop) — both via `prepare_service_view` (switch_service minus the load,
  which must run on the *new* clients via `install_new_clients`). While
  assumed: `⇄ name (id)` badge in the tab bar, and the `P` selector leads
  with a synthetic `EXIT_ASSUMED_ROLE_ENTRY` row that fires
  `Event::OrgRoleExitRequested`. The `P` selector also always carries an
  `ASSUME_BY_ID_ENTRY` row → the same modal in **Manual** mode
  (`OrgRoleModalMode` — type a 12-digit account id + pick a role), which
  needs no `organizations:ListAccounts` (CI-account → deploy-target hops);
  a manual target has an empty `account_name` (badge/toast fall back to the
  id). The service-tab bar never drops the right-side badges: they degrade
  field-by-field (hint → account → long assumed form → profile) and the
  service chips window around the active one with `‹`/`›` markers
  (`service_tabs::visible_window`, same algorithm as `subtab_bar`). A config
  file that fails to parse no longer silently defaults everything —
  `Config.load_warning` surfaces it in the status bar at startup.
- **Batch** (`@batch`, `batch.rs`, **aws-sdk-batch**) — browse-only,
  sub-tabs **Job Queues / Compute Environments / Jobs / Job Definitions**.
  **SDK pin**: added at `1.125.0`, the newest release whose smithy
  requirements (`aws-smithy-types` ^1.6.2, `aws-smithy-runtime-api` ^1.15)
  fit the locked set; 1.126+ needs `aws-smithy-types` 1.6.3. **Rows are
  keyed by name** (queue, compute environment), `name:revision` (job
  definition) and job id — the tail of each ARN — so the `"batch"` arm in
  `arn_jump_target` maps `job-queue/`, `compute-environment/`, `job/` and
  `job-definition/` ARNs to `JumpView::Batch(view)`. It carries the view
  because a same-service jump to another sub-tab needs it: `JumpView::None`
  leaves you on the current tab, whose type filter hides the target.
  **Jobs**: `ListJobs` returns **RUNNING only** without a status, so the
  load queries every (queue, status) pair (7 statuses, 6 in flight), caps
  each at `MAX_JOBS_PER_STATUS` (200, warns when hit — SUCCEEDED can be
  huge), then `DescribeJobs` in chunks of 100 and sorts newest-first. All
  jobs load eagerly into one Jobs tab rather than the per-queue drill the
  issue sketched: the queue pane's **Jobs** section lists that queue's jobs
  (status counts + job ARNs that `⏎` into the Jobs tab), which covers the
  drill without a second list mode. `f` on the Jobs tab cycles status
  *groups* (all / active / failed / succeeded — `BatchJobStatusFilter`, the
  ECS-task precedent); `F` still narrows to one exact status. **The
  stuck-queue verdict** is computed at render time from the loaded rows (no
  extra calls): a compute environment's `blocker()` is disabled / INVALID /
  managed-with-desired-vCPU-0, and the CE pane counts RUNNABLE jobs on the
  queues that list it. Desired 0 with RUNNABLE jobs is normal for a few
  minutes while Batch scales, so it's a ⚠ that says "if it stays at 0" plus
  the usual causes, not a ✗. The queue pane flags RUNNABLE jobs when none of
  its CEs can take work, and a job RUNNABLE for >10m points at the queue.
  **Containers**: a classic job's `container` and a multi-container job's
  `ecsProperties.taskProperties[].containers` fold into one
  `BatchContainer` list; vCPU/memory come from `resourceRequirements`,
  falling back to the deprecated top-level fields older jobs still set.
  **Log tail**: `t` on a job tails the first container's awslogs group
  (`awslogs-group` option, else `/aws/batch/job`) filtered to its stream.
  No stream (not started yet), a non-awslogs driver, and EKS jobs (logs
  live in the cluster) each get their own status message rather than
  tailing the whole group. **Empty states**: finished jobs age out after a
  while, so an empty Jobs tab says so. Deliberately v2: `m` metrics
  (Batch publishes almost nothing without Container Insights), fair-share
  scheduling policy detail (`DescribeSchedulingPolicies` — the queue shows
  the policy ARN), array-child listing (`ListJobs --array-job-id`, offered
  as a `C` command), multi-node per-node detail, and EKS pod detail.
- **X-Ray** (`@xray`, `xray.rs`, **aws-sdk-xray**) — browse-only, sub-tabs
  **Service Map / Traces / Groups & Sampling** (the third is a pipe-grouped
  filter of `X-Ray Group|X-Ray Sampling Rule`, both flat `details()`).
  **SDK pin**: added at `1.109.0` — the newest release whose
  `aws-smithy-types` (^1.6.2) / `aws-smithy-runtime` (^1.14) requirements fit
  the locked set; newer ones drag the lock into the unbuildable smithy
  refresh (RELEASING.md). **Time window**: every list is scoped to
  `App.xray_window` (5m / 15m / 1h / 6h; `[`/`]` in the list pane, chips on
  the tab bar are clickable halves). The service struct carries the window
  and the cache is variant-keyed by its label — the WAF-scope rebuild
  pattern (`apply_xray_window`, re-seeded in `recreate_services`). **6h is
  the ceiling**: `GetServiceGraph` rejects longer spans. **Service map**:
  one `XRayNode` per graph node, keyed `type::name` (the graph's
  `ReferenceId` is not stable across queries); edges are resolved against
  the same response (Downstream) and **inverted** at load time (Upstream);
  p50/p90/p99 come from `ResponseTimeHistogram`. Nodes sort worst-first
  (faults, errors, volume); `state_label()` is the fault/error % so the list
  column reads the health. A node whose X-Ray name *is* a neboto resource
  name (Lambda function, DynamoDB table, S3 bucket, state machine, SNS topic,
  EKS cluster) gets a **"Jump To"** row valued `@prefix name` — a generic
  classifier arm (0a in `resource_jump_target`) switches service and
  resolves by id/name; other node types (API GW stages, ECS, clients,
  remote) don't map 1:1 and have no row. **Traces**: `GetTraceSummaries`,
  capped at 500 per load (the first pages returned, re-sorted newest-first;
  hitting the cap warns and says to narrow the window). No custom filter
  key: `state_label()` returns `fault` / `error` / `throttled` / `ok`, so the
  generic **`F`** state filter *is* the faults filter. Trace pane: Overview
  (outcome, HTTP method/URL/status, client, entry point, services, resource
  ARNs) / Root Cause (fault + error root causes with the entity path and the
  first exception; response-time root causes with their coverage %) /
  **Segments** (lazy `BatchGetTraces`; segment documents parsed and flattened
  depth-first with the subsegments indented, offsets relative to the first
  segment, `✗`/`⚠` on fault/error; `e` opens the raw trace JSON, an
  `editor_override_content` arm gated on the section). **Empty states**: an
  empty map/traces tab is almost always "tracing off / too little sampled in
  this window", so `resource_list.rs` says that (with `]` and the sampling
  tab as the next steps) rather than blaming permissions. Sampling rules
  sort by priority (evaluation order); a rule with rate 0 and reservoir 0
  reads **"samples nothing"**. Deliberately v2: a timing-bar segment tree,
  insights (`GetInsightSummaries`), per-group service maps, and CloudWatch
  Application Signals / Transaction Search (spans sent there instead of
  X-Ray don't appear here).
- **Changes** (`@changes`, `changes.rs`, #241, ADR 0007) — "what changed
  just before this started?", account-wide (the `W` timeline is per
  resource). A regular fetching service, **not** virtual like `@audit`. One
  regional list, newest first (the Executions default-sort exception), over
  a `[`/`]` window (15m / 1h / 6h / 24h / 7d, variant-cached like X-Ray).
  Sub-tabs filter by source via resource types: **All / IAM & Orgs /
  CloudTrail / Config / Deploys** (CFN + CodePipeline + CodeBuild) **/
  Scaling & RDS**.
  **IAM & Organizations are their own lookups against us-east-1** — global
  services are recorded only there, so from any other region the regional
  scan never sees a policy change, and even in us-east-1 a busy hour pushes
  them past its cap. `LookupEvents EventSource=iam.amazonaws.com` (then
  `organizations.…`, sequentially — both spend us-east-1's 2 TPS), reads
  dropped client-side (`ReadOnly` can't combine with `EventSource`, so the
  `GLOBAL_PAGES` cap counts them, and its warning says "reads included");
  the regional scan skips those sources so us-east-1 has no duplicates.
  IAM rows are **never noise** (a permission-set push via
  `sso.amazonaws.com` still changes access), show the request's scalar
  parameters (`roleName`, `policyArn`…) and the **policy document** the call
  wrote (`policyDocument` / `assumeRolePolicyDocument` / SCP `content`,
  URL-decoded when CloudTrail recorded it encoded), and their console link
  opens us-east-1's event history. All six sources run
  concurrently and each streams its batch when done; a failing source is a
  `ResourceLoadWarning`, never the load. Rows are flat `details()`; the
  `Resource` row carries an ARN where the source has one, so `⏎` follows
  the generic ARN jump. **CloudTrail is the expensive source**:
  `LookupEvents` is 2 TPS × 50 events and shared with every other caller,
  so it takes `ReadOnly=false` (the one server-side filter it can spend),
  reads at most `CT_PAGES` (10) pages newest first, and a cap hit warns
  "newest 500 write events only (back to HH:MM)" instead of looking
  complete. AWS-service and session-churn events (`AWSService` identity,
  `invokedBy`, service-linked roles, `AssumeRole*` / `ConsoleLogin` /
  `CreateLogStream`…) are `is_noise()` — `a` hides them. **Config** is one
  `SelectResourceConfig` on `configurationItemCaptureTime >= start` (what,
  not who; needs recording on — `NoSuchConfigurationRecorder` is silent;
  `AWS::Config::ResourceCompliance` items are Config's bookkeeping and
  dropped). **CFN**: `ListStacks` (deleted ones too) → the 15 most
  recently touched → their newest events page, keeping stack-level and
  failed rows only (an update writes one row per resource). **CodePipeline**:
  5 runs per pipeline (capped 200 pipelines, `buffered(4)`). **CodeBuild**:
  `ListBuilds` is account-wide and newest first, so no per-project fan-out:
  each page of 100 ids is one `BatchGetBuilds`, paged until a build started
  before the window, capped at `BUILD_PAGES` (3) with a warning like
  CloudTrail's. A build's `Resource` is its **project** ARN (rebuilt from
  the build ARN), since the Build Projects tab keys on that; `initiator` is
  the actor (`role/session` or `codepipeline/<name>`), STOPPED isn't a
  failure. **ASG**:
  `DescribeScalingActivities` with no group is account-wide, newest first.
  **RDS**: `DescribeEvents` by duration (14-day retention). **ECS** (#257):
  no account-wide event feed, so `ListClusters` → `ListServices` → one
  `DescribeServices` per 10 (`buffered(4)`, capped at `MAX_ECS_SERVICES`
  200 with a warning), then each service's deployments (by `updatedAt`, the
  `W` lens's DEP row) and service events (prefix `(service NAME) ` dropped,
  since the row names the service) inside the window. They sit beside the
  trail's `UpdateService`: the call is CloudTrail's, what the rollout did
  next (failed to start, circuit-breaker rollback) is ECS's. The periodic
  "has reached a steady state" event is noise: it repeats every few hours
  with nothing changing. Still v2: scanning past the CloudTrail cap (#254),
  a people-only default (#255).
- **CloudTrail** (`@cloudtrail`) — sub-tabs **Events / Trails / Insights**.
  Events: JSON parsed **eagerly** (no extra API calls); `is_noise()` returns
  `read_only` so `a` hides reads (noise is **shown by default** app-wide). `f`
  (Events view; also from an event's detail pane) opens the **server-side
  event filter** (`CtEventQuery` — one `LookupEvents` attribute Event name /
  User name / Resource name / Resource type / Event source / Access key /
  Event ID + a 1h–90d range preset; the API accepts at most **one** attribute
  per call, hence the single-pick modal). On an event's detail pane `f` is a
  **pivot**: `ct_pivot_seed` classifies the row under the cursor (user / event
  name / source / access key / resource — ARNs reduced to the trailing
  segment) and opens the modal pre-filled in the value phase, so ⏎ applies
  "everything this user did" style queries; applying returns focus to the
  Events list. Applied via `apply_ct_query` (rebuild + variant-cache per
  `ct_query.variant()`); `ct_tabs.rs` shows the active query chip. List stays
  capped at `CT_MAX_EVENTS` (500) per query, newest first — `LookupEvents` is
  2 TPS × 50/page, so raising it costs seconds per load. The cap is why a
  local `/` search can miss an event that exists (neboto's own browsing fills
  500 read events fast): a capped list shows `newest 500 only` in the tab
  strip, a no-match search says it only searched those, and `f` then opens
  pre-filled from the search text (`ct_search_seed`: CamelCase → Event name,
  a known service prefix / `*.amazonaws.com` → Event source, else Resource
  name). CloudTrail's Event name lookup is **exact** (Lambda's carry an API
  version suffix: `ListFunctions20150331`), so the hint says so. **Trails** stream as a best-effort phase-1
  batch (`DescribeTrails` + N+1 `GetTrailStatus`/`GetEventSelectors`, failures
  land per-row or as a load warning — never break the events view): 3-section
  eager split pane Overview (flags, destinations — `s3://` row jumps) /
  **Status** (logging on/off + per-leg delivery errors; a stopped trail reads
  red, a failing delivery leg yellow) / Selectors (basic + advanced,
  pre-flattened in `from_sdk`). `t` on a trail tails its CW Logs group — the
  group lives in the trail's **home region**, honoured via `log_tail_region`.
  **Insights** (`CtInsightEvent`, phase-2 batch, capped 200): `LookupEvents`
  with `EventCategory=insight` over the query's time range — anomaly type,
  Start/End state (Start reads yellow), baseline vs anomalous call rate,
  deviation multiple. Flat `details()`, raw JSON on `e`.
  `InsightNotEnabledException` is a normal empty state (skipped silently —
  the empty Insights tab hints the feature is off); other failures warn.
  **`state()` is overloaded on both event types** (error→red, write/read on
  events; ongoing/closed on insights), so they override
  `Resource::state_label()` — the trait hook that supplies the *word* shown
  in the wide list column, the `F` filter chips, and exports (the dot color
  still comes from `state()`). Events read `error`/`write`/`read` (matching
  the split-pane header), insights `ongoing`/`closed` — never the lifecycle
  words `running`/`available`, which mean nothing on an API event. This is
  now the rule everywhere, not a CloudTrail special case: every type whose
  `state()` mapping changes the native word overrides `state_label()` (see
  the `F` entry in CLAUDE.md's navigation keymap; Cost's compact-layout
  exemption in `resource_list.rs` predates the hook).
- **GuardDuty** (`@guardduty`, `guardduty.rs`) — sub-tabs **Findings /
  Summary / Coverage / Filters / Lists / Accounts / Malware / Detectors**,
  `t` cycles a variant-cached severity scope
  (`GdSeverityScope`, a server-side `severity >= N` criterion). The whole
  `Finding` is in memory, so **every finding section is eager** — no lazy
  store, no `*State` maps. **Archived findings are deliberately loaded** (the
  `service.archived=false` criterion was removed): a suppression rule quietly
  hiding a real finding is exactly what you need to see, so they're
  `is_noise()` instead and `a` folds them away. That makes the per-detector
  `MAX_FINDINGS=1000` cap load-bearing — a suppression rule can leave tens of
  thousands behind `ListFindings` — and hitting it warns.
  `GdFinding` sections: **Overview** (+ the finding type decomposed by
  `decompose_finding_type` into ThreatPurpose / ResourceAffected /
  ThreatFamily / DetectionMechanism / Artifact — the type string is a
  structured identifier, not a name; plus `resourceRole` TARGET-vs-ACTOR,
  feature, analyst feedback, `additionalInfo`, and the threat-intel list
  matches from `evidence`) / Resource / Actor / **Sequence** / **Runtime** /
  Remediation. `extract_resource` flattens **every** shape the finding
  carries, not the first — an EKS runtime finding populates cluster *and*
  Kubernetes workload *and* container, a malware finding instance *and*
  scanned volumes; early-returning on the first match threw the rest away.
  **Sequence** renders `service.detection.sequence` (Extended Threat
  Detection): the signals timeline is the payload — a sequence stitches
  individually-unremarkable signals into one narrative — over actors,
  endpoints and indicators, each capped `MAX_SEQUENCE_ITEMS=25`. **Runtime**
  renders `service.runtimeDetails`: process, ancestry (root-first, capped
  `MAX_LINEAGE=20`) and the activity-specific context block, whose ~27 fields
  are pushed only when present because GuardDuty fills only the ones relevant
  to the finding type. Both sections render an explanatory empty state rather
  than being conditional (the descriptor is static per type). `search_text()`
  is a **precomputed** `search_blob` — every id, IP and domain from every
  extracted row — so "who touched 1.2.3.4" is a plain fuzzy search;
  precomputed because `search_text` runs per resource per keystroke.
  `trail_lookup_keys()` returns the affected resource before the finding id
  (CloudTrail indexes by resource, and knows nothing about a GuardDuty id).
  **Summary** (tab 2, `GdOverview`) is one synthetic row per detector —
  the `ShOverview` precedent — with a five-section split pane (Overview /
  Finding Types / Resources / Accounts / Coverage). Built from
  `GetFindingsStatistics` grouped four ways (SEVERITY unfiltered, plus
  FINDING_TYPE / RESOURCE / ACCOUNT ordered DESC and capped
  `MAX_TOP_STATS=10`) **rather than from the loaded finding list**, which is
  bounded by the active severity scope and by `MAX_FINDINGS` — showing the
  picture those bounds hide is the entire point of the tab, so it passes no
  `finding_criteria`. `count_by_severity` is only populated by the
  deprecated `findingStatisticTypes` form, so severity counts are summed
  from `grouped_by_severity` and bucketed with the same `severity_label`
  thresholds the rows use. Each dimension is independent and best-effort:
  a denied call records a prefixed message in `errors` and only the section
  that owns that prefix renders it. Also folds in the coverage rollup and
  `GetRemainingFreeTrialDays` (expired features dropped, not listed as
  zeroes). Phase-ordered **before** the findings pagination — five small
  non-paginated calls, so the default tab is delayed by a fraction of a
  second and the Summary is ready the moment you press 2.
  **Coverage** (tab 3, `GdCoverage`, `ListCoverage` per detector capped
  `MAX_COVERAGE=2000`) answers "is GuardDuty actually watching this host":
  one row per EC2 instance / ECS cluster / EKS cluster with status, the
  `issue` text, agent/add-on version and covered-vs-compatible node counts;
  **`is_noise()` = HEALTHY** so `a` leaves exactly the gaps. Flat `details()`
  (complete as flat). `GetCoverageStatistics` also feeds a "Runtime Coverage"
  rollup on the detector's Overview.
  **Filters** (tab 4, `GdFilter`, `ListFilters` → N+1 `GetFilter`; AWS's
  100-per-detector quota bounds it, so no cap): Overview / Criteria / Tags,
  all eager. The tab exists mostly for the `ARCHIVE` half — a **suppression
  rule** is the usual reason a finding you expect isn't in the list, and
  nothing else in the app can tell you one exists — so a suppression rule
  reads yellow (`state()` → Pending) while a `NOOP` saved filter gets no dot.
  `condition_summary` flattens each `Condition`, **joining** every populated
  operator (a range is `greaterThan` + `lessThan` on one condition, so
  first-match-wins would drop half of it) and falling back to the deprecated
  `eq`/`gte`/… aliases only when the current fields are empty — filters
  created through older API versions still come back on those.
  **Lists** (tab 5, `GdList`) unifies **four** APIs into one row type (the
  RDS-snapshot pattern): trusted IP sets, threat IP sets, and their newer
  trusted/threat **entity** set equivalents. Flat `details()` (complete as
  flat). The classic two warn on failure; the two entity-set APIs are
  **skipped silently**, because they aren't available in every region and a
  permanent "not supported here" warning on every load would be noise (the
  CloudTrail `InsightNotEnabledException` precedent). A trusted list
  suppresses findings outright, which is why it sits beside Filters rather
  than under the detector.
  **Accounts** (tab 6, `GdMember`, `ListMembers` with
  `only_associated("false")` so disabled/removed accounts still appear,
  capped `MAX_MEMBERS=1000`, then `GetMemberDetectors` in batches of
  `MEMBER_DETECTOR_CHUNK=50` — the API takes 50 ids per call, so feature
  enrichment costs one call per 50 members, not one each): split pane
  Overview / Features, sorted worst-first, `is_noise()` = Enabled with every
  feature on. A member that isn't `Enabled` isn't monitored at all, so it
  reads **red**; partially-featured reads yellow. **Every failure in this
  phase is silent** — from a standalone account these calls are *expected*
  to fail, and a permanent "you're not the GuardDuty administrator" warning
  on every load everywhere else would be noise — so the explanation lives in
  `resource_list.rs`'s per-tab empty state instead (the CloudTrail-Insights
  precedent). The account's own org posture (administrator, delegated admin,
  member auto-enable, feature auto-enable, member-limit-reached) is three
  more best-effort calls folded into the **detector's** Overview as an
  "Organization" group — the FMS `fms_admin` pattern — rather than becoming
  another resource type, since it's scalars and not a list.
  **Malware** (tab 7) is a **grouped tab** (pipe filter, the VPC-Routing
  precedent): `GdMalwareScan` (`DescribeMalwareScans` sorted
  `scanStartTime` DESC, capped `MAX_MALWARE_SCANS=200`; split pane Overview /
  Volumes, `is_noise()` = COMPLETED and not INFECTED, INFECTED reads red) and
  `GdMalwarePlan` (`ListMalwareProtectionPlans` — **no fluent paginator**,
  hand-rolled `next_page_token` loop — → `GetMalwareProtectionPlan`; flat
  `details()`) are the EC2-volume and S3-object halves of one feature and
  neither fills a tab alone. A scan's `name()` is the scanned **instance id**
  (the ARN tail), not the scan UUID, and its Overview surfaces the finding
  that triggered it as an Enter-jumpable row. Both are **silent on failure**:
  Malware Protection is off in most accounts and neither API distinguishes
  "not enabled" from a permission gap.
  Both coverage calls and the findings
  phases warn rather than erroring — a mid-stream `ResourceLoadError` clears
  `loading` and drops every batch queued behind it. No CloudWatch namespace →
  no `m`.
- **Security Hub CSPM** (`@sh`, `security_hub.rs`) — sub-tabs **Overview /
  Findings / Controls / Standards / Insights / Automations /
  Integrations / Configuration / Accounts** (nine — digits `1`–`9`, no
  tenth-tab `0`), `t` cycles a variant-cached
  severity scope (`ShSeverityScope`, a server-side `SeverityLabel` filter).
  Phases are FMS-shaped: each warns and keeps going, and only a load where
  **nothing** streamed goes fatal (with the first real error, so
  "Security Hub isn't enabled in this region" still reaches the status bar) —
  before this a `GetFindings` denial sent `ResourceLoadError` and took
  standards and insights down with it.
  **Findings** — the whole ASFF blob is in memory (`GetFindings` carries full
  detail; there is no per-finding Get), so **every section is eager** except
  History: Details / Resources / Compliance / Vulns / Context / Remediation /
  **History**. The severity-ranked query no longer filters `WorkflowStatus`
  to NEW/NOTIFIED — an automation rule quietly **suppressing** a real finding
  is exactly what you need to see, so suppressed/resolved (and passing
  control findings) load and are `is_noise()` instead, which makes the
  `MAX_FINDINGS=1000` cap load-bearing (hitting it warns). **Compliance** is
  the payoff section: `statusReasons` (reason code + description — *why* the
  control failed, the most useful field the old flat view dropped),
  `associatedStandards`, and the `securityControlParameters` the evaluation
  actually ran with. **Resources** renders the ASFF envelope per resource —
  id (key-value, so the generic classifier makes it Enter-jumpable), region,
  partition, role, application, tags, and the `Details.Other` bag; the **74
  typed `ResourceDetails` members are deliberately not flattened** (that's a
  per-type renderer each — `e` opens the JSON when you need the raw block).
  **Vulns** flattens `vulnerabilities` (CVE, EPSS, CVSS vectors, fix/exploit
  availability, vulnerable packages) — how Inspector arrives here.
  **Context** covers the shapes a *non*-control finding carries: network,
  process, threats, threat-intel indicators, action, malware, patch summary.
  `search_text()` is a **precomputed** `search_blob` (every resource id, ARN
  and CVE) — precomputed because `search_text` runs per resource per
  keystroke; `trail_lookup_keys()` returns the affected resources before the
  finding id (CloudTrail indexes by resource). **History** is the one lazy
  section (`GetFindingHistory`, `lazy.sh_finding_history` keyed by finding
  id, capped `MAX_HISTORY_RECORDS=100`): who changed the workflow status or
  note and when — i.e. "was this triaged, or did a rule silence it". It needs
  the finding's `product_arn` to build an `AwsSecurityFindingIdentifier`, so
  a finding without one renders an explanation instead of fetching.
  **Controls** (tab 3, `ShControl`) — the console's headline tab and the
  level at which "are we compliant" is actually answered. Built from
  `ListSecurityControlDefinitions` (all controls in the region, capped
  `MAX_CONTROL_DEFS=2000`) + one `ListSecurityControlDefinitions(standards_arn=…)`
  **per enabled standard** for membership + `BatchGetSecurityControls` in
  chunks of `CONTROL_BATCH=100` for enablement and customized parameters
  (~20 calls total). Membership comes from the scoped definition list
  because it speaks the canonical `SecurityControlId`;
  `DescribeStandardsControls` also lists a standard's controls but keys them
  by the *standard's* own id (`CIS.1.1`), which joins to nothing else here.
  Pass/fail comes from **one** scan of ACTIVE+FAILED, non-SUPPRESSED control
  findings (`scan_failed_controls`, capped `MAX_CONTROL_SCAN_PAGES=40`)
  counted by `securityControlId` — that scan also drives every standard's
  score, replacing the old `generator_id`-substring guess. **A truncated
  scan never claims a pass**: with the cap hit, every no-failure control
  drops from PASSED to NO DATA and each standard sets `score_estimated`
  (rendered as "score is a floor"), because a scan can prove a failure but
  never its absence. A control in **no** enabled standard is likewise
  NO DATA, not a free pass — it is never evaluated. Rows sort failures
  first, then by severity; `is_noise()` = anything but FAILED, so `a` leaves
  exactly what's broken. Split pane Overview / Standards / Parameters /
  **Failing** — Failing filters **sibling** `ShFinding` rows by control id
  (zero fetch, the Vpc-Subnets pattern) and says `· N of M loaded at this
  severity scope` when the sibling list is narrower than the scan's count,
  rather than implying it's the full set.
  **Automations** (tab 6) is a **grouped tab** (pipe filter, the VPC-Routing
  precedent): `ShAutomationRule` and `ShActionTarget` are the two ways
  something other than triage acts on a finding, and neither fills a tab
  alone. Rules come from `ListAutomationRules` (metadata only — no criteria,
  no actions) → `BatchGetAutomationRules` in chunks of
  `AUTOMATION_BATCH=100`; AWS's quota is 100 rules per account, so that's one
  extra call in practice. Sorted by **rule order**, which is the order AWS
  applies them and therefore the order that explains an outcome. Split pane
  Overview / **Criteria** / **Actions**: `flatten_criteria` walks all 40
  fields of `AutomationRulesFindingFilters` (string / number / date / map
  filters, each pushing only when populated), and a **number filter joins
  every bound** — a range is `gte` + `lte` on one filter, so first-match-wins
  would make the rule look broader than it is (the GuardDuty
  `condition_summary` lesson). The tab exists mostly for the suppression
  half: a live rule setting `WorkflowStatus=SUPPRESSED` reads **yellow**
  (`suppresses()`, the GdFilter precedent) and is the usual reason a finding
  you expect isn't in the list — nothing else in the app can tell you one
  exists. `is_noise()` = DISABLED. Custom actions (`DescribeActionTargets`)
  are flat. `ListAutomationRules` is **administrator-account only**, so a
  member account always fails it — that warns (a plain permission gap looks
  identical) *and* `resource_list.rs` carries a per-tab empty state.
  **Integrations** (tab 7, `ShProduct`, flat `details()`) joins
  `DescribeProducts` (the catalogue) with `ListEnabledProductsForImport`
  (what's actually subscribed) — the two speak **different ARN shapes**
  (`…::product/aws/guardduty` vs `…:123:product-subscription/aws/guardduty`),
  so `product_key` reduces both to the shared `aws/guardduty` tail. Enabled
  first; `is_noise()` = not subscribed, so `a` narrows the catalogue to what
  is genuinely feeding findings (the Control Tower Catalog precedent). A
  denial on the subscription list costs the enabled flag, not the catalogue.
  **Configuration** (tab 8) is a **grouped tab**: one synthetic `ShSettings`
  row (scalars, not a list — the `GdOverview` precedent) beside the
  `ShConfigPolicy` rows those settings hand control to. Settings is five
  independent best-effort calls — `DescribeHub`, `ListFindingAggregators` →
  `GetFindingAggregator`, `DescribeOrganizationConfiguration`,
  `ListOrganizationAdminAccounts`, `GetAdministratorAccount` — each failure
  recorded with a **section prefix** and rendered by `section_errors()` only
  in the section that owns it, so a member account (which cannot call
  `DescribeOrganizationConfiguration`) still reads the hub settings it can.
  Sections Overview / **Regions** / **Organization**. Regions is the one
  people need: no aggregator means the whole app is showing one region's
  findings, and the pane says so. Overview spells out what
  `controlFindingGenerator` means (`SECURITY_CONTROL` = consolidated, one
  finding per control) and Organization what `CENTRAL` vs `LOCAL`
  configuration implies. **`ShConfigPolicy`** (`ListConfigurationPolicies` →
  `GetConfigurationPolicy` per policy) is the CSPM-era answer to "why is this
  control disabled in this account": sections Overview / **Controls** /
  **Targets**. Associations are listed **once org-wide** and grouped by
  policy id rather than queried per policy — same data, one call instead of
  N. A `GetConfigurationPolicy` failure keeps a **stub row** (knowing the
  policy exists beats dropping it) with the error in `detail_error`. The
  Controls section must keep saying which list is populated and what that
  *inverts*: naming enabled controls turns every other control off including
  future ones, and naming disabled controls does the reverse — the two lists
  are mutually exclusive and read identically otherwise. `state()`: any
  FAILED target → red, service disabled → gray/Stopped, no targets →
  UNASSOCIATED; `is_noise()` = no targets. Target rows are key-value so
  `ou-`/`r-`/account ids classify as jumps into Organizations.
  **Accounts** (tab 9, `ShMember`, `ListMembers` with
  `only_associated(false)` so disabled and removed members still appear,
  capped `MAX_MEMBERS=1000`) is flat, sorted worst-first by `member_rank`;
  `is_noise()` = Enabled/Associated, so `a` leaves exactly the accounts not
  reporting. `administrator_id` falls back to the deprecated `MasterId`
  alias — members onboarded through older API versions still come back on
  it with `AdministratorId` empty. This phase is **silent on failure**,
  unlike Automations: a standalone account is *expected* to fail
  `ListMembers`, so the explanation lives in `resource_list.rs`'s per-tab
  empty state (the GuardDuty-Accounts precedent). Automation rules warn
  instead because they work fine in a standalone account, so a failure there
  really is unusual — that's the line between the two conventions.
  **Overview** (tab 1, `ShOverview`) is a real descriptor pane — score bar in
  the header, sections **Score / Findings / Controls / Coverage** — not the
  bespoke full-body renderer it used to be (which ignored the section system,
  so export, flat view and bookmark restore all skipped it). Every section is
  **zero-fetch**: Score reads the standards folded in at build time, and
  Controls / Coverage **filter sibling rows** (`ShControl`, `ShProduct`,
  `ShMember`, `ShSettings`, `ShConfigPolicy` — the Vpc-Subnets pattern), so
  the summary is assembled from phases that already ran rather than from new
  calls. CSPM has **no aggregate-count API** (GuardDuty's
  `GetFindingsStatistics` has no equivalent here), so the severity breakdown
  necessarily counts *what was loaded*: it therefore always prints the active
  severity scope and flags the fetch cap when hit, and the Score section
  flags a truncated control scan. Do not quietly drop those annotations —
  without them the numbers read as account-wide totals they are not.
  **Insights** (tab 5). **`GetInsights` with no ARNs returns custom insights
  only** — it does *not* return the ~40 AWS-managed ones the console leads
  with ("1. Resources with the most findings" …), and most accounts have zero
  custom insights, which is why this tab read as empty for so long. There is
  no list-managed-insights API, so `fetch_managed_insights` probes the stable
  contiguously-numbered ARNs `arn:{partition}:securityhub:::insight/securityhub/default/N`
  for N in `1..=MAX_MANAGED_INSIGHTS` (50), **one ARN per call**
  concurrently (`buffer_unordered(8)`): `GetInsights` rejects the *whole*
  request when any ARN in it is unknown, so batching would let one retired
  number blank the rest, and a miss here is a normal outcome rather than an
  error. `partition_for` derives the ARN partition from the region (there is
  no partition accessor on the SDK config) so GovCloud and China aren't
  silently empty. Rows sort managed-first by `managed_index` (the console's
  numbering), custom after. Split pane **Results** / **Filters** —
  **Results is section 0 deliberately**, against the Overview-first
  convention: an insight *is* its grouped results, and as section 0 the hook
  fires on drill-in so they load with the pane. The metadata an Overview
  would have held (group-by, origin, ARN) leads the Results body, and each
  group renders as a count/bar/share line plus a key-value row labelled by
  `group_label` so an ARN or resource-id group is an Enter-jump to the
  resource itself.
  Results is the lazy `GetInsightResults` (`lazy.sh_insight_results` keyed by
  ARN, largest groups first, capped `MAX_INSIGHT_RESULTS=100`) — *running*
  the insight is the entire point of one, and the tab previously showed only
  its name and group-by attribute. Rows are `(count, group value)` in that
  order deliberately: the classifier reads the **value**, so an ARN or
  resource id group lands as an Enter-jump. Filters flattens the insight's
  `AwsSecurityFindingFilters` — that type has ~90 members, so
  `flatten_insight_filters` renders the ones insights are actually built on
  rather than ninety near-empty rows, and keeps the two **deprecated**
  filters (`severity_normalized`, `keyword`) behind `#[allow(deprecated)]`
  because insights built before AWS replaced them still carry them.
  An insight is **never `is_noise()`** — deliberately unlike CloudFront's
  managed policies: most accounts have zero *custom* insights, so folding
  the ~40 AWS-managed ones away empties the tab, and since `a` is a global
  session toggle, pressing it on Controls (where it's the right move)
  would silently blank Insights. Origin (`managed` / `custom`, from the
  empty account field in a `:::insight/` ARN) is in `search_text()`
  instead — a search term can't hide everything. **The general lesson:
  `is_noise()` is only safe when the non-noise subset is normally
  non-empty**; `resource_list.rs` now checks `hide_noise &&
  hidden_noise_count > 0` **first** in the filtered-empty chain, so a
  tab emptied by `a` says so rather than falling through to a per-tab arm
  that blames a permission gap.
  **Jumps**: Security Hub rows carry no ARN and a control id (`S3.1`) looks
  like nothing the generic classifier recognizes, so `sh_row_jump_target`
  routes by **label** — "Control ID" → the Controls tab (the drill from a
  failing finding to its rule and everything else failing it), "Standard" →
  the Standards tab (trimming `standards/…/v/<version>` down to the name
  `ShStandard::name()` actually stores, so both the finding's raw
  `associatedStandards` value and the control's already-trimmed one
  resolve). Those two labels are load-bearing — keep the rows' key text in
  step with the table. No CloudWatch namespace → no `m`.
- **Inspector** (`@inspector`) — sub-tabs Findings / By Resource / Coverage / Filters / Accounts / CIS.
  "By Resource" aggregates all findings into one row per scanned resource;
  `Enter` on a finding's header jumps to that finding in the Findings sub-tab
  (`arn_for_header`; headers get a ` #N` suffix on repeats so two findings
  sharing a title don't both jump to the first).
  - **`inspectorScore` is optional** — absent when Inspector has no CVSS yet
    (a brand-new CVE NVD hasn't scored). The severity still arrives (from the
    vendor advisory, `packageVulnerabilityDetails.vendorSeverity`). It's an
    `Option<f64>`: render `CRITICAL (no score)` + the vendor severity, never
    `unwrap_or(0.0)` — that once shipped as `CRITICAL (0.0)`.
  - Loads are capped (`MAX_FINDINGS` / `MAX_COVERAGE`, 1000 each) and the
    severity scope (`t`, default High+) is server-side; By Resource tallies
    only count what was loaded, so each group says its scope and whether the
    cap was hit, and the load warns. Don't let either go silent.
  - Search is a precomputed `search_blob` (every package + file path, related
    vulns, account, resource tags `k=v`, resource details, description, and
    `fixable` / `exploitable` / `unscored` words when they hold); a group's
    blob is its findings' blobs. Findings carry the affected resource's tags,
    so `tag:` filters and the ownership ribbon work.
  - **Filters** (key 4, `ListFilters`) are the suppression rules: action
    `SUPPRESS` reads as a warning state, `NONE` is a saved view.
    `flatten_criteria` walks **every** populated `FilterCriteria` field (one
    macro list per value shape; a new SDK field is one word there). **Members**
    (key 5, `ListMembers` with `only_associated(false)`) is administrator-only;
    a not-the-administrator answer is recognised by its wording
    (`is_not_admin_error`) and stays silent, the tab's empty state explains it.
    The tab's label is **Accounts** (the view is still `InspectorView::Members`,
    the type still `Inspector Member`): `BatchGetAccountStatus` with no ids
    answers for the caller, which is the first row (`(this account)`), then
    members are asked 10 ids per call; each row lists every `ResourceState`
    scan type. A not-the-administrator `ListMembers` puts a note on the
    caller's row instead of a warning.
  - **Threat Intel** (#408) is `BatchGetFindingDetails` for one finding, on
    the Overview's and its own section's hook, CVE findings only. EPSS and
    the last exploit time were already on `ListFindings`, which is why it
    was skipped at first — but only this call returns **CISA KEV** (added,
    due, required action), exploit first/last seen, TTPs, tools and
    evidence. `FINDING_DETAILS_NOT_FOUND` is `None`: "Inspector has no
    threat intel", never "not on KEV" (it answers that for Log4Shell too).
  - **CIS** (key 6, `Inspector CIS Scan|Inspector CIS Configuration`):
    configurations (`ListCisScanConfigurations`) then the newest 50 scans
    (`ListCisScans`, `SCAN_START_DATE` desc); each phase warns on failure. A
    COMPLETED scan with failed checks reads as a warning. A scan's Checks is
    `ListCisScanResultsAggregatedByChecks` (failed first, cap 300), and the
    Overview previews the failing ones. `GetCisScanReport` isn't called: it
    returns a download URL.
  - `e` (raw) is the whole finding as API-shaped camelCase JSON (`raw_json`),
    hand-built because the SDK type isn't `Serialize` — add new SDK fields
    there too.
- **Continuum** (`@continuum`, #386) — sub-tabs Environments / Issues / Findings
  / Supply Chain (policies + exceptions) / Decisions / Pentests / Integrations
  (integrations + the AWS Config collector). A **finding** is one report; a
  confirmed one becomes (or joins) an **issue**, which carries the patches.
  - **Load**: environments, then settings + issues + findings + pentests per
    environment (3 at a time: every call shares one 10-per-second quota), beside
    the account-wide lists. An environment is sent *after* its lists, because
    its row carries whether they were read (`Listed`): a denied
    `ListCodeIssues` must not read as "no issues". Caps are **per environment**
    (`MAX_ISSUES`, `MAX_FINDINGS`) so its counts can say they're partial;
    the load warns too, since the Issues tab can't show it.
    Fatal only when every phase fails; one failure in N environments is one
    warning.
  - **`COMPLETED` on an issue means Continuum finished processing**, not that
    the fix merged (AWS's own docs say so), and a *delivered* patch is an
    opened pull request. No API field says "fixed", so nothing here does.
  - **AWS never returns the scan findings** a focus mode or issue budget
    skips; a listed `NOT_PURSUED` one was submitted by the customer. An
    environment with either setting says so.
  - **Severity is the state** on issues and findings, so `F` filters by it.
    There's no `t` scope chip like Inspector's: that one is a server-side
    filter, and these list calls have none. A discarded / not-pursued finding
    reads as that instead of its producer's severity, and sorts last.
  - **Decisions are on a second host** (`data-continuum.…`, an SDK endpoint
    prefix) in fewer regions. No answer from it (`NO_ENDPOINT`) is silent and
    the tab's empty state explains; a denied call still warns. A custom
    endpoint gets the prefix too, so an emulator must answer on
    `data-<host>`. Every package install makes a decision and there is no
    outcome filter: 7 days, `MAX_DECISIONS`, denied first.
  - `evaluatedAction` DENY with `enforcementAction` ALLOW is an audit-mode
    match (`audit only`): the package **was** let through.
  - **Never shown**: `vulnerableCode`, evidence snippets and
    `vulnerabilities[].code` (for a hard-coded credential they are the
    credential; the pane gives file and lines, and `C` copies the list call
    rather than `get-code-finding`), artifact contents, and pentest
    custom header values.
  - A pentest's findings are per run. The pane shows the newest run that isn't
    a `REVALIDATION`, which only rechecks old findings.
  - AWS Security Agent (`securityagent:`) is the same pentest engine with
    separate data; its pentests don't list here. Agent discovery ("shadow
    agents") has no read API.
  - A policy rule's id is a flush row with its conditions indented under it:
    JSON output nests them per rule only in that shape.
  - To test decisions on the AWS Emulator, use `http://emu.localhost:4566` as
    the endpoint: `data-emu.localhost` resolves, `data-localhost` doesn't.
  - Row values that are a listed Continuum id jump
    (`continuum_row_jump_target`); ARNs go through `arn_jump_target`.
- **WorkSpaces** (`@workspaces`, #467) — sub-tabs WorkSpaces / Directories /
  Pools / Images (custom images + the account's own bundles, grouped) / IP
  Groups / Aliases. One load: bundles (own + `AMAZON`, for names), directories,
  then the WorkSpaces page by page, then Pools, images, IP groups and aliases.
  Only the WorkSpaces failing *with* the directories is fatal; every other
  phase warns.
  - `DescribeTags` takes the **resource id, not an ARN**, and every type
    here is one, so all seven panes share `fetch_workspace_tags` and the
    `workspace_tags` map.
  - `DescribeWorkspaceImages` returns one `ImageType` per call: we ask for
    `OWNED` and `SHARED` and dedupe. A shared-in image is marked through
    `owner_account`; its Sharing section says who shared it and never calls
    `DescribeWorkspaceImagePermissions` (the shares are the owner's).
  - The AWS-provided bundles (`Owner=AMAZON`) only name things; listing them
    would bury the account's own under ~30 public rows.
  - No IP access group on a directory means **no IP restriction**; the
    directory Overview and Access say so with a ⚠, and a group no directory
    uses says it restricts nothing.
  - Entra ID / Active Directory config hands back Secrets Manager ARNs: shown
    as references, never resolved.
  - Directory / pool / image / bundle / IP group / alias console links go to
    the service home: the v2 console's deep-link routes for them are
    unverified.
  - Row jumps (`ws_row_jump_target`) key on a row's **value being a listed
    resource's id** — Directory ID, Bundle ID, IP group, an alias's
    directory, a directory's WorkSpaces. A standby WorkSpace lives in
    another Region, so its row (id · Region · state) doesn't jump.
  - KMS-key row is jumpable.
- **Direct Connect** (`@dx`) — sub-tabs Connections / Virtual Interfaces /
  LAGs / **Gateways** (key 4). Gateways paginate via `next_token` (the other
  three describes don't) and return **no tags**. The gateway split pane is
  Overview / Associations (lazy `DescribeDirectConnectGatewayAssociations` —
  VGW/TGW ids + allowed prefixes) / Attachments (lazy
  `Describe…GatewayAttachments` — attached VIFs); both lazy maps are keyed by
  gateway id and cleared on profile switch. `dxcon-`/`dxvif-`/`dxlag-` and
  `tgw-`/`tgw-attach-`/`tgw-rtb-` id prefixes are Enter-jumpable
  (`JumpView::Dx`/`JumpView::Tgw`). Gateways have **no CloudWatch metrics** —
  traffic lives on the VIFs (`m` on a VIF) and the physical connection.
- **Transit Gateway** (`@tgw`, `transit_gateway.rs`) — reuses the EC2 client;
  gateways, attachments, route tables and policy tables are one list across
  four sub-tabs,
  tags inline. Route-table **routes** are lazy `SearchTransitGatewayRoutes`,
  which can't list without a filter (we filter `state=active,blackhole`) and
  **can't page**: one call returns at most `TGW_ROUTES_MAX` (1000) and only
  sets `AdditionalRoutesAvailable`. A cut-short table renders `1000+` and a
  ⚠ row on both tabs rather than reading as the whole table, and when that
  page holds no `0.0.0.0/0` a second, `route-search.exact-match` search
  settles the Overview's Default Route — otherwise "none" could be a lie.
  Prefix-list routes carry `PrefixListId`, not a CIDR (the id stands in);
  ECMP routes list several attachments (`TgwRoute.extra_targets`, `+N ECMP`).
  Gateway Options come from `DescribeTransitGateways` alone; auto-accept of
  shared attachments is the one that renders as a warning.
  **Propagations** are lazy both ways: a route table's
  (`GetTransitGatewayRouteTablePropagations`, its own section and an Overview
  row — the Overview hook fires both it and the routes) and an attachment's
  (`GetTransitGatewayAttachmentPropagations`). The attachment's half rides
  one bundle (`TgwAttachmentDetail`) with its **kind's own describe** — VPC
  (subnets, appliance mode), peering (the far side; requester vs accepter is
  decided by which side's gateway is ours), Connect (+ its peers) — and each
  half is a `Result` of its own, so a denied kind describe still shows the
  propagations. Kinds with nothing extra (VPN, DX gateway) make no describe
  call and render no kind block. A peering's `Peer Gateway` / `Resource ID`
  row jumps cross-region (`tgw_peer_jump_region`) once the bundle has the
  peer's region; a peer in another account only gets a "P / s" note — the
  jump can't reach it. Connect peers are uncapped: AWS allows four per
  attachment.
  **A gateway shared in through RAM** is listed by `DescribeTransitGateways`
  in the account it's shared with, but AWS gives that account only its
  **own** attachments and **none** of the owner's route tables (route-table
  APIs are owner-only). Without saying so, the pane read as a gateway made
  here with no route tables. Besides the generic shared-in marker (CLAUDE.md,
  **Shared-in resources**), the Attachments / Route Tables tabs each say in
  one line what's missing (no note on the Overview — the tabs carry it), and
  auto-accept reads as the owner's setting, not a ⚠. Naming the RAM share
  would cost a `ram:ListResources` call and isn't done.
  **Policy tables** (tab 4, #461) are policy-based routing: an associated
  attachment's traffic is matched against the table's rules (source /
  destination CIDR and port, protocol, or metadata), and the first match
  picks the route table it's looked up in. The SDK has had these calls
  since the Cloud WAN peering launch; PBR's GA added none (checked through
  `aws-sdk-ec2` 1.291.0). Associations are fetched **with the list**, one
  `GetTransitGatewayPolicyTableAssociations` per table (a handful per
  gateway), so an attachment's pane can say a policy table steers it
  without a fetch of its own; a failed one stays on the table and renders
  inline. Rules are lazy and sorted by rule number numerically (they're
  strings, and the API promises no order). A rule line keeps the target
  route table its **first** id token, so ⏎ jumps there, not elsewhere.
  `tgw-ptb-` ids need their classifier arm before the bare `tgw-` one.

- **Cost drill-down & periods** (`@cost`, `cost.rs`; moved from CLAUDE.md) — the
  drill-down (Breakdown/Regions/Forecast) is fetched over the **active period's
  window** and the `cost_drilldown` map is keyed by `App::cost_drilldown_key`
  (period + row key) — never the bare row key. The Forecast section is always
  the *current-month* forecast (labeled so); its MTD baseline comes from
  `CostDrilldown.mtd_spent` (breakdown sum for MTD, a fourth best-effort CE call
  otherwise). The 3-month period has no comparable prior window, so
  `CostLineItem.mom_delta_pct` (last two complete months, derived from the daily
  series — no extra CE calls) drives the trend arrows/dots and a "By month"
  table in Trend; the tab row shows a right-aligned `Σ` grand total with the
  aggregate trend.
- **Cost anomalies** (`@cost`, key `7`, `cost.rs` `CostAnomaly`) — a third
  *view* on Cost's toggle row, not a second service (the Budgets precedent
  below split out because it needed a whole tab strip, which anomalies
  don't). It was `8` until #101 renumbered the row (see below).
  `App.cost_anomalies` is a flag beside `cost_group_by`/`cost_period`, which
  stay untouched so `1`–`6` (or `t` / `[` / `]`) drop back to the exact
  spend view the user left; the cache variant is plain `"Anomalies"` (group/period don't
  apply). `Tab`/`Shift-Tab` treat Anomalies as the last stop, after Category
  (`App::cost_tab_step`) so `H`/`L` reach it. One paginated
  `GetAnomalies` walk over the last `ANOMALY_LOOKBACK_DAYS` (90) — every
  page is walked, since the API has no sort and a cut list would hide the
  old-but-large anomaly a cost review is looking for; each page is a billed
  ~$0.01 CE request, which is why it fires only when the view is opened and
  rides Cost's 6h TTL. Everything the pane shows is on the list response, so
  both sections (Overview / Root causes) are eager — no LazyStore entry.
  `DimensionValue` is empty for some monitor types; the row then names the
  top root cause's service. The `F`/wide-list word is ongoing/closed (an
  anomaly with no `AnomalyEndDate`), and unlike the spend view the list goes
  wide, since those words mean something; the dot is impact (≥ $100 red,
  ≥ $10 yellow). `GetAnomalies` can't filter by id, so `C` copies a
  monitor + start-date scoped command. Rejected: `GetAnomalyMonitors` for a
  monitor *name* — a second billed call per open for one row.
- **Cost by tag / cost category** (`@cost`, keys `5` / `6`, #101) — two
  more `CostGroupBy` variants (`Tag`, `CostCategory`) on the same toggle row,
  each carrying a key (tag key / category name) in `CostQuery.group_key`
  and remembered on `App.cost_tag_key` / `App.cost_category`. The first
  press, or a press while that view is already showing, opens a picker
  (`cost_key_picker.rs`); otherwise the key returns to the remembered key.
  The picker list is `GetTags` (no `TagKey`, over the 3-month window — it
  lists only **activated** cost-allocation tags with spend) or
  `ListCostCategoryDefinitions`, held on `LazyStore.cost_group_keys` and
  fetched on first open only, because each page is a billed CE request.
  `⏎` with no match groups by the typed text, so a denied `GetTags` or a
  freshly activated tag isn't a dead end. CE returns keyed groups as
  `key$value` and **`key$`** for spend with no value; the row shows
  `(untagged)` / `(uncategorized)` and keeps the bare value in
  `CostLineItem.filter_value`, and the drill-down filters that row with
  `MatchOption::Absent` (the only way CE filters "no value" — `values([""])`
  doesn't). The cache variant and the `cost_drilldown` key both include the
  key: `Tag:team-Mtd`, or `team` and `env` would share a result set. Tag and
  Category rows break down by **Services** (not Regions), the console's
  default for those groupings. `Tab` walks Tag / Category like any other tab, key or
  no key — skipping them until a key was chosen felt like a broken cycle. A
  keyless stop fetches nothing (`fetch_cost` answers empty, no billed call)
  and the list's empty state asks for a key; `⏎` there opens the picker,
  since `Tab` itself never pops a modal. Rejected: grouping by two things
  at once (tag × service — CE allows two `GroupBy`s, but the list model is
  one dimension per row; that's its own issue), and prefetching the key
  lists on Cost load (a billed call per open for a view most loads never use).
  **Layout and keys**: six groupings + three periods + Anomalies on one tab
  row needs ~125 columns, so the period chips moved to the Cost detail pane's
  top border (`cost_tabs::cost_period_title`, also drawn on the empty
  "Details" placeholder so an empty tag view can still change period). The
  row's digits are then renumbered in screen order like every other strip
  (VPC's): `1`–`4` dimensions, `5` Tag, `6` Category, `7` Anomalies — it used
  to read `1 2 3 4 9 0 8` with `5`–`7` on the periods. The period has no
  digit: `[`/`]` step it (X-Ray's window keys), `t` cycles, and a chip click
  sets it directly (`ClickAction::CostPeriod`, since there's no key to
  replay). Breaking change for muscle memory and recorded macros that press
  `5`–`8` on Cost.
  Rejected: one collapsed `t MTD` chip (hides the other periods), the list pane's
  border (only ~38% wide in Split, so the chips vanished below ~140
  columns), and a second tab row (breaks the one-row strip).
- **Budgets** (`@budgets`, `budgets.rs`) — a separate `ServiceType` from Cost,
  not a sub-tab of it: Cost's digit keys 1–7 are already claimed by its own
  group-by/Anomalies toggles, so a second resource shape can't share the tab
  strip. Global (`us-east-1`) like Cost Explorer. `DescribeBudgets` requires
  the caller's account id explicitly (budgets are designed for a payer
  account managing budgets on linked accounts), so the list load resolves it
  itself via one `sts:GetCallerIdentity` call rather than depending on
  `App.account_id` — that field resolves asynchronously elsewhere and may
  not be ready yet when this service's first load fires. Split pane Overview
  / **Filters** (`filter_expression`'s recursive AND/OR/NOT tree flattened to
  rows, falling back to the deprecated flat `cost_filters` map for older
  budgets) / **Notifications** (lazy `DescribeNotificationsForBudget` +
  per-notification `DescribeSubscribersForNotification`, `lazy.budget_notifications`
  keyed by budget name — threshold, ACTUAL/FORECASTED, ALARM state,
  email/SNS subscribers) / **Tags** (lazy `ListTagsForResource`,
  `lazy.budget_tags` — the ARN is built from the budget's own `account_id` +
  name, `arn:aws:budgets::{account}:budget/{name}`, a region-less ARN like
  IAM's; no cross-account guessing needed since budgets always live in the
  caller's own account, unlike Athena's workgroup-tags ARN construction).
  `state()` is derived locally (no extra API call): actual spend ≥ limit is
  red (over budget), forecasted spend ≥ limit is yellow (on track to
  exceed), else green — mirroring Cost's own row-dot convention. No
  CloudWatch namespace → no `m`.
- **Invoices** (`@invoices`, `invoicing.rs`) — the "payment details" half of
  this pair: AWS has no read API for stored payment methods (card on file —
  console-only, for good reason), so this is the closest thing, a browse-only
  list of `ListInvoiceSummaries` (amounts, dates, entity, PO number). Global
  (`us-east-1`). Despite the SDK typing it `Option`, the API rejects a
  request with no `selector` (`ValidationException: Value at 'selector' …
  Member must not be null`), so — like Budgets needing its own required
  `AccountId` param — the list load resolves the caller's account id via
  `sts:GetCallerIdentity` and selects `ACCOUNT_ID = <that account>`. Without
  an explicit time interval the API only covers the current billing period,
  and without `receiver_role` the interval itself is capped at one month, so
  the list load also sets `receiver_role = Buyer` (the account paying for
  AWS usage — the overwhelmingly common case) to unlock a trailing-12-month
  `DateInterval`. Deliberately flat `details()` (no split pane, like
  ElasticIp) since every field is scalar. `state()` is deliberately neutral
  (`Unknown`, no colored dot) — invoice summaries carry no paid/unpaid flag
  (most accounts auto-pay on the card on file), so an "overdue" state derived
  from `due_date` alone would be a fabrication. **`d`** (detail pane)
  downloads the invoice PDF via a fresh presigned `GetInvoicePdf` URL to
  `<download_dir>/invoices/<id>.pdf` (default `~/.cache/neboto`; path copied
  to clipboard) — the same
  download-a-presigned-URL-with-`ureq` pattern Lambda's `d` uses for
  its deployment package, right down to the `Event::InvoicePdfDownloaded` /
  `invoice_pdf_downloading` in-flight-gate shape. No CloudWatch namespace →
  no `m`.
- **Control Tower** (`@controltower`, `controltower.rs`) — sub-tabs **Landing
  Zone / Controls / Baselines / Operations / Catalog / Compliance /
  Accounts**, streamed
  as error-tolerant phases (FMS-shaped `first_error` handling: only an
  all-phases-empty failure goes fatal). "You're not in the management
  account's home region" arrives in **three** disguises —
  `AccessDeniedException`, `ResourceNotFoundException` ("you must create a
  landing zone first"), and a `ValidationException` about assuming
  `AWSControlTowerAdmin` (management-account-only, so an audit account gets
  this instead of a denial) — all classified by `wrong_env_hint` and
  collapsed by `warn_phase` into **one** hint no matter how many phases hit
  it; other failures keep their real per-phase message. **Regional, deliberately NOT
  `is_global()`** — the API only answers in the landing zone's home region
  (the Route53Resolver rationale), and only from the
  management/delegated-admin account; there is no admin-probe API like FMS's
  `GetAdminAccount`, so `resource_list.rs` renders a **static**
  wrong-region/wrong-account empty-state hint instead of a probe-driven one.
  Lazy fields use the **`tower_` prefix** (`ct_*` is CloudTrail throughout
  the codebase). Phase 0 builds three best-effort maps: an Organizations
  id→name map (`ListRoots` + local OU BFS + `ListAccounts` — `walk_ous` is
  private to organizations.rs; silent on failure) rendering targets as
  `ou-… (Security)`, the `ListBaselines` catalog (**map only**), and the
  **Control Catalog** (`controlcatalog:ListControls`, one paginated call — no
  N+1; warns on failure since it feeds a visible tab). The catalog is
  indexed by ARN + ARN tail + **every alias** so both legacy
  (`…control/AWS-GR_X`) and Control Catalog UUID enabled-control identifiers
  resolve to friendly name / description / severity / behavior /
  implementation; unresolved ones fall back to the identifier's last
  segment. `LandingZone` (≤1/account, eager `GetLandingZone`; a Get failure
  lands per-row in `detail_error`): Overview (⚠ version-behind, ✗ drift) /
  Manifest (pretty JSON as content lines; `e` opens the raw JSON via a
  section-gated editor override) / Operations (filters sibling `CtOp` rows,
  zero fetch) / Tags(lazy). `EnabledControl` (`ListEnabledControls` with
  **no target filter** = org-wide, emitted per page): Overview eager
  (catalog-enriched — severity ⚠ on HIGH/CRITICAL, wrapped description);
  Parameters lazy `GetEnabledControl` (`lazy.tower_control_details`); Tags
  lazy. The target renders as a key-value organizations-ARN row — the
  `"organizations"` arm in `arn_jump_target` (added with this service; also
  benefits FMS scope rows) makes OU/account/root targets Enter-jumpable into
  Organizations. `EnabledBaseline` mirrors it
  (`lazy.tower_baseline_details`). All three panes' Tags sections share one
  `lazy.tower_tags` map (keyed by ARN) and one `trigger_tower_tags_load`
  (tries all three downcasts). `CtOp` unifies `ListControlOperations` +
  `ListLandingZoneOperations` (the RDS-snapshot unify pattern), newest-first
  capped `MAX_CT_OPERATIONS=200`, flat `details()`; **LZ operation summaries
  carry no timestamps**, so the newest `MAX_LZ_OP_DETAILS=20` get a
  best-effort `GetLandingZoneOperation` to sort into the merged timeline.
  **Catalog** (tab 5): one `CatalogControl` row per catalog control (~500,
  zero extra calls — reuses the phase-0 fetch), flat `details()` with
  wrapped description, governed resources, and the "Enabled On" targets
  collected while the enabled-controls phase streamed; **`is_noise()` = not
  enabled**, so `a` narrows the library to what's active. **Compliance**
  (tab 6): discovers the `aws-controltower-*` Config **aggregator**
  (`DescribeConfigurationAggregators`; the real name is
  `aws-controltower-ConfigAggregatorForOrganization`, a service-linked
  org-wide aggregator) and pages
  `DescribeAggregateComplianceByConfigRules` over **every rule it carries**,
  capped `MAX_COMPLIANCE_ROWS=1000` (a hit warns), NON_COMPLIANT sorted
  first: one `CtCompliance` row per rule×account×region (id/lazy-key =
  `rule|account|region`), NON_COMPLIANT red, **`is_noise()` = COMPLIANT**;
  split pane Overview / Resources (lazy
  `GetAggregateComplianceDetailsByConfigRule`,
  `lazy.tower_compliance_resources`, non-compliant only, capped 100 —
  resource ids render key-value so `i-`/`sg-`/… classify as jumps).
  **Do NOT re-add an `AWSControlTower_*` filter** — that only matches
  *detective* guardrails, and a landing zone running the mandatory
  (preventive, SCP-backed) set enables none, so the filter emptied the tab
  in exactly the orgs it was written for; what the aggregator actually holds
  is Security Hub standards, conformance packs and custom rules across every
  enrolled account (`classify_rule` names the deployer and strips its prefix
  + generated 8-hex suffix for the row label). That makes this the app's only
  org-wide compliance view — `@config` is account-and-region-local.
  **Two accounts, one screen**: Control Tower's own APIs answer only in the
  management account while the aggregator lives only in the audit account
  (v4.0 manifests delegate Config), so the compliance phase tries locally
  first, then assumes config `controltower_audit_account` for its Config
  calls alone (`AwsClients::assume_config_for_account`); rows carry
  `source_account` so the lazy Resources drill follows the same account.
  **Accounts** (tab 7): one `CtAccount` per org account — OU path,
  enrollment (a baseline targeting it), drift, and compliant/non-compliant
  counts — built **purely from the earlier phases' by-target rollups**, zero
  extra calls beyond the phase-0 `ListAccountsForParent` parentage sweep;
  sorted worst-first, `is_noise()` = healthy+enrolled+compliant, split pane
  Overview / Controls / Compliance all sibling-filtered.
  Operations `is_noise()` = SUCCEEDED (`a` hides the enable/disable churn).
  Drift reads red and fuzzy-matches "drifted", but **only `DRIFTED` counts**
  (the `DRIFTED` const): `NOT_CHECKING` is what most preventive controls
  report and treating it as drift flagged every account in the org. No
  CloudWatch namespace → no `m`.
- **Service Catalog** (`@sc`, `servicecatalog.rs`) — sub-tabs **Portfolios /
  Products / Provisioned Products / TagOptions**, all via the **admin-view**
  APIs (`SearchProductsAsAdmin`, `SearchProvisionedProducts` with
  `AccessLevelFilter{Account, "self"}` — "self" is the only accepted value;
  with key `Account` it means the whole account) so the browser sees the
  account's full inventory, not just what's shared with the caller. Four
  independent warn-per-phase loads (the agentcore shape). **One deliberate
  silence**: `ListTagOptions` fails with `TagOptionNotMigratedException` in
  any account that never enabled the TagOptions library (most accounts), so
  that specific error is swallowed (matched via
  `is_tag_option_not_migrated_exception()` on the service error, not message
  text) and the TagOptions tab's empty state explains instead. Caps:
  `MAX_PORTFOLIOS=200`, `MAX_PRODUCTS=300`, `MAX_PROVISIONED=300`,
  `MAX_TAG_OPTIONS=300`, `MAX_PORTFOLIO_PRODUCTS=100`, `MAX_PP_RECORDS=50`
  (newest-first — a cap that dropped the tail would drop the failure),
  `MAX_ACCESS_ITEMS=100`. Page sizes are small (~20), so 300 products is
  ~15 sequential pages — fine, keep the cap.
  - **Portfolio pane** (Details / Products / Principals / Constraints /
    Shares / Tags): Products is a **forward lazy
    `SearchProductsAsAdmin(portfolio_id)`** — the sibling-filter
    (zero-fetch) pattern can't work because the global product list carries
    no portfolio membership. Principals + Constraints share one
    `lazy.sc_portfolio_access` fetch (`ListPrincipalsForPortfolio` +
    `ListConstraintsForPortfolio`, the CodeSuite one-fetch-N-sections
    precedent). Shares loops `DescribePortfolioShares` over all four share
    types (`ACCOUNT`/`ORGANIZATION`/`ORGANIZATIONAL_UNIT`/
    `ORGANIZATION_MEMBER_ACCOUNT` — the API takes one type per call);
    per-type failures are collected and the fetch errors only when **all
    four** fail, so a member account's blanket AccessDenied renders once via
    `error_rows`, not four times. Tags is lazy `DescribePortfolio` because
    `ListPortfolios` returns no tags.
  - **Product pane** (Details / Versions / Portfolios / Tags): one
    `DescribeProductAsAdmin` returns provisioning-artifact summaries + tags
    + tag options in a single call, so all three lazy sections share
    `lazy.sc_product_details` (plus a best-effort `ListPortfoliosForProduct`
    ride-along for the Portfolios section — its failure is silent, the rest
    of the payload still renders). Each version is then **enriched with a
    per-artifact `DescribeProvisioningArtifact`** (`verbose=true` +
    `include_provisioning_artifact_parameters=true`, best-effort per
    version, capped `MAX_ARTIFACT_DETAILS=25` with an annotation row past
    the cap): type, active, guidance (DEPRECATED reads `⚠`), source
    revision, the CFN parameter table (key/type/default/no-echo), an
    `Imported From` stack ARN (jumpable via the `cloudformation` arm), and
    the **template's S3 URL** from the verbose `info` map — read
    `TemplateUrl` first, then the create-time `LoadTemplateFromURL` alias
    (the deprecated-alias rule). **The URL is NOT presigned** — it's the raw
    object URL of the admin's template bucket, and an anonymous GET 403s
    (found live; the first cut assumed presigned). So `e` in the Versions
    section (`trigger_sc_template_fetch`, in the detail-pane `e` chain — the
    RDS log-file gotcha applies) resolves the version from the nearest `ID`
    row above the cursor — **falling forward to the first version below**
    when the cursor sits on the section header, so `e` works from the top of
    the section (the footer shows an `e template` hint while Versions is up
    and a template exists) — then `classify_template_url` picks the fetch
    path:
    an S3-shaped URL (virtual-hosted or path-style, legacy dashed-region
    forms included — `parse_s3_https_url`, unit-tested) goes through an
    **authenticated `GetObject`** with `s3_client_for_region` pinned to the
    URL's region (needs `s3:GetObject` on the template bucket); only a URL
    carrying its own signature query, or a non-S3 URL, takes the plain-HTTP
    `ureq` path (the Lambda code-download shape). The body's first byte
    sniffs JSON-vs-YAML and `$EDITOR` opens via `Event::ScTemplateLoaded`.
    The URL itself is never rendered; a dim `· template available — e opens
    it` annotation row advertises it. No URL (failed enrichment /
    non-template product) falls through to the default snapshot editor, per
    "`e` always opens something".
  - **Provisioned Product pane** (Details / Outputs / History / Tags): tags
    are **eager** — `SearchProvisionedProducts` returns them in the list
    output. `physical_id` is the backing CloudFormation stack ARN for
    CFN-type products; Details renders it as a `("Stack ARN", arn)` row and
    the **`"cloudformation"` arm added to `arn_jump_target`** (with this
    service) makes it Enter-jumpable to the CFN Stacks tab by name — any
    other service that surfaces a stack ARN in a key-value row gets the jump
    for free. Outputs = `GetProvisionedProductOutputs` (needs no access
    filter — it takes the pp id directly). History = `ListRecordHistory`
    (no fluent paginator — hand-rolled `next_page_token` loop) with the
    `provisionedproduct` search filter **plus** the Account access filter,
    else records for other users' provisioned products don't show; sorted
    newest-first client-side, record errors render as `⚠` content lines.
  - **TagOption is flat `details()`** (the ElasticIp rule: the list API
    already returns everything). `name()` is a precomputed `key=value`
    label. INACTIVE renders as `Unknown("INACTIVE")`, not noise — inactive
    options can be the whole library.
  - **No `console_url()`** on any type: the console splits admin
    (`/servicecatalog/home#admin-…`) vs end-user views and the deep-link
    shapes are uncertain — a wrong link is worse than none (the agentcore
    rule). No CloudWatch namespace → no `m`. No `JumpView::Sc` yet — nothing
    needs to jump *into* Service Catalog.
- **S3** (`@s3`, `s3.rs`) — architecture (Bucket|Objects toggle, Tier-1/Tier-2
  fetch split, cross-region stubs, daily storage metrics) is in CLAUDE.md;
  what's here is the *trust* fixes — places where the pane once confidently
  showed the wrong thing:
  - **Versioning is a tri-state** (`VersioningStatus`), not a bool: Suspended
    still retains (and bills for) every old version, and the earlier bool
    collapse made it read as "Disabled". `mfa_delete` rides the same call;
    the MFA Delete row only renders when versioning isn't Disabled.
  - **`public_access_block` is an `Option`**: only a
    `NoSuchPublicAccessBlockConfiguration` error means "nothing blocked" —
    any other failure (AccessDenied) is `None` and renders **⚠ Unknown**.
    The old all-false-on-error default made a locked-down bucket render as
    "✗ Public Access Allowed" to a caller who merely lacked the permission.
  - **`GetBucketPolicyStatus`** (Tier-2) is AWS's own is-public verdict —
    the Security pane's "Policy Status" row (⚠ PUBLIC / ✓ Not public). The
    call errors when there's no bucket policy; that and a denial both fold
    to `None` = no row (the Bucket Policy row above already covers it).
  - **ACL grants are listed individually** (`AclGrant`: grantee, permission,
    `public` flag for AllUsers/AuthenticatedUsers group URIs; the owner's
    canonical id renders as "Bucket owner"). The previous bare grant *count*
    hid public-read ACLs — the classic S3 exposure — entirely.
  - **Storage metrics sum every StorageType** via `GetMetricData`
    `SUM(SEARCH(…))` (`s3_storage_series`, shared by the Metadata section
    and the `m` overlay). A fixed `StorageType=StandardStorage` dimension
    charted Glacier/IA/Intelligent-Tiering-heavy buckets as near-empty.
    IAM: this is `cloudwatch:GetMetricData` now, not `GetMetricStatistics`.
  - **Notification target ARNs are rendered** (SNS/SQS/Lambda rows — each an
    Enter-jump — plus an EventBridge ✓ row); previously counts only, with
    the collected ARNs dead in the struct.
  - **Object browser versions mode** (`V`): swaps the listing to
    `ListObjectVersions` — every version **and the delete markers
    `ListObjectsV2` hides** (a "deleted" key is otherwise just gone).
    `S3Entry::Version` rows; per-key newest-first (the two response arrays
    are merged and re-sorted); `v`/`e`/`d`/`p`/`i` all target the selected
    version id. Three traps encoded in the shape: pagination needs **two**
    markers (`NextKeyMarker`+`NextVersionIdMarker`), packed into the single
    `next_token` with a `\0` separator (`VERSION_TOKEN_SEP` — a char no key
    or version id can contain); **delete markers have no content** (GET/HEAD
    on their version id fails), so `S3Entry::content_ref()` returns `None`
    for them and every content verb routes through it rather than
    pattern-matching `Object` (which silently dead-ends new variants); and
    pre-versioning objects report the literal version id `"null"` — display
    it, don't special-case it. Object-meta cache keys gain an `@version`
    suffix so a version's HEAD never shadows the current object's.
  - **Terraform state viewer** (`t` in the object browser on a `.tfstate` /
    `.tfstate.backup` key; `src/terraform.rs`): one `GetObject`, parsed with
    serde into `TfState` (version, serial, terraform_version, resource
    blocks → instances, outputs), then `App.terraform_state` is set, the
    browser closes and the detail pane renders `render_tf_state_pane`.
    `tf_state_detail_lines` feeds `get_detail_lines` directly (it takes
    priority over the selected resource while set), so `Enter` reaches the
    generic `resource_jump_target` on the `(address, ARN-or-id)` rows for
    free — no tfstate-specific jump code, and any new id prefix the
    classifier learns works here too. The identifier prefers the `arn`
    attribute over `id` for exactly that reason (an `id` like `app` is
    ambiguous; the ARN classifies). Instances with no identifier render as
    plain lines. Off the LazyStore deliberately: it isn't keyed to a
    resource selection and `Esc` drops it; the flat view, snapshot walk and
    export never see it. Providers are summarised as counts rather than
    repeated per row — the per-row `provider:` noise was the first draft.
  - **Access Points section** (#106) — a **separate crate**,
    `aws-sdk-s3control`: access points are an S3 Control resource, not an
    S3 one. `ListAccessPoints` takes the **account id on every call** (the
    SDK puts it in the host, `<account>.s3-control.<region>…`), so the
    section reads a dim hint until `App.account_id` resolves, and never
    issues a call without it. The client is pinned to the **bucket's**
    region (`s3control_client_for_region`) — access points are regional and
    listed where their bucket is. Only this account's access points come
    back: a cross-account access point lives in the account that created it,
    and the empty state says so. `DemoRequest::parse` skips an all-digit
    leading host label so the demo routes the call to `s3-control`; a
    restXml call with no fixture fails the root-element check, so the empty
    `ListAccessPoints.xml` fixture is load-bearing.
- **S3 Files** (`@s3files`, `s3files.rs`) — the 2026 S3 shared-file-system
  feature (EFS-based NFS file systems linked to a bucket or prefix, two-way
  sync). Single-list (file systems, `ListFileSystems`, cap 200, single-phase
  → a list failure is a plain `ResourceLoadError`); split pane **Overview /
  Mount Targets / Access Points / Sync / Policy / Tags**, all lazy.
  - **The list output is thin**: no prefix, no KMS key, no tags — those come
    from a lazy `GetFileSystem` (`lazy.s3files_details`) shared by the
    Overview and Tags sections. Consequence: the app-wide `tag:` search
    filter can't see S3 Files tags (the list rows carry an empty tag map).
  - **Overview** renders the linked bucket as its `arn:aws:s3:::name` ARN row
    — jumpable via the **`"s3"` arm added to `arn_jump_target`** (with this
    service; guarded to the bare-bucket ARN form — access-point ARNs carry
    region+account and are left alone). Mount-target rows surface
    subnet-/vpc-/eni- ids, which ride the existing prefix classifiers.
  - **`"s3files"` arn arm**: `file-system/fs-…` ARNs jump into `@s3files` by
    id. This is also how the **S3 bucket pane's File Systems section**
    (added with this service: one lazy `ListFileSystems` sweep filtered
    client-side by bucket ARN, keyed by bucket name —
    `lazy.s3_bucket_filesystems`) links back: each file system renders its
    s3files ARN row. **A bare `fs-` id can NOT be a jump classifier** — EFS
    file system ids use the same prefix, so only the full ARN
    disambiguates.
  - **Policy**: a missing file system policy comes back as
    `ResourceNotFoundException` (`is_resource_not_found_exception()`) —
    mapped to `Ok(None)` → "No file system policy attached", never an
    error. The policy body is pretty-printed inline, under a **Network
    Path** summary (`network_path_summary`, #394): Bool conditions on
    `s3files:AccessedViaMountTarget` / `AccessedViaRegionalEndpoint` in
    statements covering `ClientMount` / `ClientWrite` / `ClientRootAccess`
    / `CreateMountSession` decide mount targets / endpoints / both /
    neither. A policy that never names either key says `not restricted by
    policy`, never "both": identity policies can still deny. Only a Deny
    on `*` with no other condition counts as denied; a narrower one reads
    `allowed, with a conditional Deny`. A path nothing allows is `not
    granted by this policy`, not denied, because same-account identity
    policies can grant it. No `@audit` check on endpoint scope: the real
    grant can live in identity policies `@audit` can't read.
  - **Access points cap 100** (hard — the service allows 25k per file
    system) with an annotation row when truncated. Mount targets cap 50
    (max one per AZ, so the cap is theoretical).
  - **LifeCycleState** maps: available→Available, creating/updating→Pending,
    deleting→Deleting, deleted→Terminated, error→Unavailable.
  - No `console_url()` (deep-link shape unverified — the agentcore rule),
    no `m` (no published CloudWatch namespace found yet; revisit).
- **S3 Tables** (`@s3tables`, `s3tables.rs`) — table buckets holding Apache
  Iceberg tables with managed maintenance. Sub-tabs **Table Buckets /
  Tables** (`S3TablesView`). Two-phase streaming load: `ListTableBuckets`
  (cap 100; failure = total → `ResourceLoadError`), then per-bucket
  `ListTables` across all namespaces (cap 200/bucket, 500 total — a
  per-bucket failure is a `ResourceLoadWarning`, and hitting the total cap
  warns rather than truncating silently).
  - **Ids are the full ARN** for both types — table-bucket APIs are
    ARN-keyed, and table names are only unique per namespace. The
    `"s3tables"` `arn_jump_target` arm therefore jumps with the whole ARN
    (`bucket/<name>` and `bucket/<name>/table/<uuid>` both resolve) with
    `JumpView::S3Tables(view)` — Buckets, or Tables when the ARN has
    `/table/`. The view must travel with the target: a same-service jump
    keeps the current sub-tab, and `align!` only runs for `@all` /
    refs-lens jumps. A table's pane renders its Bucket ARN row as the jump
    back to its table bucket; the bucket's `search_text()` includes its ARN
    because the jump searches by it.
  - **Bucket pane** (Overview / Namespaces / Maintenance / Policy / Tags):
    Overview folds in a lazy `GetTableBucketEncryption` — a **404 means the
    SSE-S3 default**, not an error (`is_not_found_exception()` → "SSE-S3
    (default)"); tags ride the same fetch via `ListTagsForResource`
    (`lazy.s3tables_bucket_extras`, the s3files extras shape — and like
    s3files, the list rows carry no tags so the app-wide `tag:` filter
    can't see them). Maintenance = `GetTableBucketMaintenanceConfiguration`
    (unreferenced-file removal settings). Policy 404 → `Ok(None)` → "No
    table bucket policy attached".
  - **Table pane** (Overview / Maintenance / Policy / Tags): Overview folds in
    a lazy `GetTable` (format, metadata/warehouse locations, version token,
    created/modified-by) — `GetTable` accepts `table_arn` directly, no
    namespace plumbing. Maintenance = config
    (`GetTableMaintenanceConfiguration`: compaction + snapshot management)
    plus per-job last-run status (`GetTableMaintenanceJobStatus`,
    **best-effort** — a denial shows the config alone rather than erroring
    the section). Those two, plus `GetTablePolicy`, are keyed
    `bucket_arn+namespace+name` — the S3Table struct carries all three.
  - `type=aws` buckets/tables are owned by another AWS service
    (`managed_by_service` — rendered "managed by <principal>" in the table
    header). Don't filter them out; seeing them is the point.
  - No `console_url()` (deep-link shape unverified), no `m` (metrics
    configurations exist server-side but the CloudWatch namespace is
    unverified; revisit). `warehouse_location` is an S3-style URI whose
    bucket is internal to the service — its jump indicator may render but
    won't resolve to anything in `@s3`; harmless, left alone.


## RDS

**Retained automated backups** (Snapshots tab, grouped `RDS Snapshot|RDS
Automated Backup`): `DescribeDBInstanceAutomatedBackups` and
`DescribeDBClusterAutomatedBackups` list *every* automated backup,
including each live database's own `active` one. Only `retained` (the
database was deleted with backups kept) and `replicating` (copied into
this Region from another) become rows — the live ones duplicate the
database's own Backups section. Retained reads grey (`Stopped`), not red:
it's a restore source, not a failure. They're not `is_noise()`, unlike
automated snapshots, because a retained backup is often the only copy.
A live instance's cross-Region replication comes free on
`DescribeDBInstances` (`DBInstanceAutomatedBackupsReplications`; the
region is the ARN's fourth field) and shows as `Replicated To`.
Two rows on a backup's pane name things a jump can't reach, so
`jump_can_land` refuses them: a retained backup's `Source ARN` (deleted; a
database of that name now is a different one) and a replicating one's `VPC`
(it's in the source's Region, and a VPC id carries no Region to follow).

**Event subscriptions** (key 9): account-level, so a tab rather than a
section on any database. Red when `status` is `no-permission` (the topic's
policy doesn't let RDS publish) or `topic-not-exist`; `Idle` / `disabled`
when `enabled = false`. Source rows are keyed `Source DB` / `Source
Cluster` / `Snapshot` / `Parameter Group` by `source_type` so the existing
`rds_row_jump_target` follows them; empty `SourceIdsList` /
`EventCategoriesList` mean *all*, and say so.

**Recommendations** (lazy, last-but-one on both panes): one
`DescribeDBRecommendations` per database, filtered server-side on
`dbi-resource-id` / `cluster-resource-id` (so `RdsCluster` now keeps
`DbClusterResourceId`) and `status` `active` + `pending`. Text fields are
Markdown — `strip_markdown` drops `**`, backticks and newlines. RDS and
Aurora only: on DocumentDB / Neptune the section says so and makes no
call, the same trade-off as the cluster's Integrations section. A lazy
section keeps the cost off every `@rds` load; the price is that the list
can't flag which databases have recommendations.

## ECS

**ECS task visibility**: the streaming load fetches running tasks **plus a
capped, most-recent-first window of recently-stopped tasks** (ECS retains them
~1h) so a failed/cycled-out task doesn't vanish before you read its stop reason
/ exit codes. The ECS **service** pane has a lazy Tasks section; the cluster-wide
Tasks sub-tab has an `f` status filter (All/Running/Stopped).
`EcsServiceInfo::state()` reflects rollout health (FAILED→red, IN_PROGRESS→yellow);
past that, an ACTIVE service at 0/0 is `ResourceState::Idle` (muted `◌`,
label `scaled to 0`, sorted next to stopped) — not a healthy green row.

**Express Mode services** are ordinary rows in `ListServices` /
`DescribeServices`; `resourceManagementType = ECS` is the only marker
(`CUSTOMER` or absent means a standard service). There is no list call
for them. Such a service gets `ECS_EXPRESS_SERVICE_SECTIONS` — the
standard table plus `Express` at index 8, on the CloudFormation
deleted-stack precedent of choosing the table per instance. The renderer
reads indices 0–7 through `EcsServiceDetailSection` and only 8 as
Express, so **the first eight entries must stay identical to
`ECS_SERVICE_SECTIONS`** (`express_sections_extend_the_standard_table`).
The Overview carries the same `DescribeExpressGatewayService` hook so it
can show the endpoint. `C` copies `describe-express-gateway-service` for
these. Two `activeConfigurations` while a deployment runs: the newest is
"current". Container secrets are shown as their `valueFrom` reference.

**Daemons** (key 5, Managed Daemons — Managed Instances capacity
providers only): `ListDaemons` needs a cluster (it otherwise means the
`default` cluster), so phase 5 loops the clusters already listed, then
`DescribeDaemon` + `ListTagsForResource` per daemon (`buffered(5)`, 100 per
cluster). `DaemonDetail` carries no tags, hence the tag call; failed tag
calls are summed into one load warning. A list that is short (past the cap,
or a daemon that couldn't be described) also warns: the hidden daemon can be
the one missing from instances. The same error from several clusters (a
denied `ecs:ListDaemons`) is one warning, not one per cluster.
Mid-deployment both current revisions name the same capacity provider, so
the Overview sums them. A daemon is yellow **missing on
N** when `totalWithoutDaemonCount > 0` — instances of its capacity
providers running without the daemon task (a non-critical daemon that
failed leaves the instance in service), which is the number that matters.
The daemon's name is the ARN's last segment; `DescribeDaemon` returns no
name field. Revisions (`DescribeDaemonRevisions`, ≤ 20 ARNs) is one lazy
fetch that also calls `DescribeDaemonTaskDefinition` per revision; a
failure there keeps the revision and says only its definition's name is
shown. Daemon task definitions are their own resource, not in the Task
Definitions tab.

**Daemon metrics** (`m`): AWS publishes them under the *service*
metrics' dimensions — `AWS/ECS`, `ClusterName` + `ServiceName` =
`daemon:<name>` — not a daemon dimension of their own. Only
`CPUUtilization` and `MemoryUtilization`, each a percentage of the daemon
task definition's size. Both are charted twice: Average (across the
daemon's tasks) and Maximum (the hottest single task, which an average
over many instances hides).

## AWS Backup

- **Restore/Copy tab (key 5)** is one grouped tab (`Restore Job|Copy Job`), windowed to the same 7 days and 200-job cap as Backup Jobs (`by_created_after`). Both are later list phases that warn on failure. `Tab`/`Shift-Tab` cycle includes it; keys 1-4 did not move.
- **Selections** now call `GetBackupSelection` per selection (concurrent, first 25; the rest keep their name with a "not fetched" row). A failed per-selection call shows a `⚠` row under that selection, a failed `ListBackupSelections` shows an error instead of "No resource selections" (it used to read as none).
- **Vault Access section**: `GetBackupVaultAccessPolicy` and `GetBackupVaultNotifications`, each half independent. `ResourceNotFoundException` (matched by wire code) is the answer "none attached/configured"; any other failure renders "unknown — see ⚠ below", never "none".
- **Protected resources are a split pane** (Overview / Recovery Points): `ListRecoveryPointsByResource`, capped at 300, showing the holding vault.
- Not built yet: Backup Audit Manager frameworks (`ListFrameworks`), report plans, restore testing plans, legal holds. Each is a separate list that errors in accounts that never used it, so each needs a silent phase plus an empty-state explanation.
