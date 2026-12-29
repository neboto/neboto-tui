---
name: neboto
description: Read-only AWS lookups with the neboto CLI — list resources in any of 70+ services and fetch a resource's full detail (config, permissions, events, templates, drift) as JSON or Markdown. Use when answering questions about what exists in an AWS account or how something is configured. It cannot change anything, so prefer it over the aws CLI for looking.
---

# neboto: read-only AWS lookups

`neboto` is a terminal AWS browser whose subcommands print instead of opening
the UI. Every AWS call it can make is read-only (checked in its CI), so
nothing you run through it can create, change or delete a resource.

## The loop

1. **Find the service prefix** (once): `neboto services`
2. **Find the resource**: `neboto ls @<svc>` with filters, to get its id
3. **Read its detail**: `neboto get @<svc> <id>`, ideally with `--section`

```sh
neboto services -o json
neboto ls @ec2 -t instance --state running -o json
neboto ls @iam -t role -f 'deploy' -o json
neboto ls @ecs -f 'tag:team=payments' -o json
neboto get @iam deploy-role --section permissions --section 'trust policy' -o json
neboto get @lambda orders-api -o md
neboto get @ec2 i-0abc123 sg-0def456 -o json
```

## `ls` — list and filter

| Flag | Meaning |
|---|---|
| `-t TYPE` | Resource type, or its last word(s), any case: `instance`, `"security group"`, `role\|policy` |
| `-f QUERY` | Fuzzy text plus exact `tag:key=value` terms: `-f 'web tag:env=prod'` |
| `--state STATE` | Only this state (`running`, `available`, `stopped`, …) |
| `--hide-noise` | Drop AWS-managed defaults and other noise |
| `--limit N` | At most N rows, across all regions with `--regions` |
| `--regions[=LIST]` | Several regions at once (see below) |

A service lists several types (EC2: instances, security groups, volumes, …;
ECR: repositories and their images); use `-t` to narrow, e.g.
`neboto ls @ecr -t repository`. An empty `-t` result prints the types present
to stderr.

## `get` — full detail

`get @<svc> <ID|NAME>...` returns every section the resource's detail pane
has, including sections that need extra API calls (IAM policies, CloudFormation
events / template / drift, ECS deployments, …). Up to 50 ids per call.

- Matches the exact id (or ARN, when that is the id), then the exact name.
  No partial matches: run `ls` first if unsure.
- `--section NAME` (repeatable, any case) returns only those sections **and
  skips the other sections' API calls**. Prefer it: smaller output, faster.
  An unknown name fails and lists the real section names, so a first
  `get` without `--section` (or a wrong guess) tells you what exists.
- For **what an IAM role / user / group can do**, ask for `--section policies`:
  every attached and inline policy document (up to 20), where
  `permissions` only lists their names.
- `-t TYPE` picks one when a name matches several resources (an ECS service
  and its task definition share a name).
- `--wait SECS` (default 60): sections still loading after that come back
  as `null`, with a note on stderr.
- **To compare two resources** (prod vs staging, two task definition
  revisions), diff two `get`s:
  `diff <(neboto get @lambda a -o md) <(neboto get @lambda b -o md)`.
  The sections come out in the same order, so the diff lines up. There's no
  compare subcommand.
  Across accounts, give each side its own `-p` (and `-r`), and replace the
  account id and region with placeholders (`sed`) before diffing, or every
  ARN row differs. Run the two `get`s one after the other into files when
  the profiles may prompt for credentials. Each side matches the id or name
  in its own account.

## `audit` — security findings

`neboto audit -o json` loads EC2, RDS, S3, EKS, IAM, KMS, API Portal and Kinesis, reads a few
account facts and capped per-resource settings, then runs neboto's built-in
checks. Examples: security groups open to `0.0.0.0/0` (high on admin and
database ports), public RDS, unencrypted EBS and RDS, IMDSv1, public AMIs,
the S3 public access block (bucket and account), root MFA and keys, the
password policy, CloudTrail / Config / GuardDuty / Access Analyzer being off,
KMS rotation, IAM users with a console password but no MFA, old access keys,
public or shared snapshots, public shadow APIs without WAF and zombie APIs
(API Portal), Firehose streams delivering to Snowflake (support ends
2027-12-15), and Access Analyzer's public findings.

- Each resource finding names its `service` and `resource_id`, so `neboto get`
  on that pair gives the full detail. Account-level findings (GuardDuty off,
  no multi-region trail…) have `service: null` and an empty `resource_id`.
- `not_checked` lists checks that couldn't run (usually a denied call — the
  reason names the IAM action),
  so an empty `findings` with a non-empty `not_checked` is **not** a clean
  account.
- `--fail-on high|medium|low|never` (default `low`) sets the exit code: 3
  means the audit ran and found something at or above that severity.

## Output

Always pass `-o json` (or `-o md` for text to reason over); the default
switches between a table and JSON depending on whether stdout is a
terminal.

- `ls`: `{"schema": "neboto/v1", "service", "region", "count", "resources": [{"type", "id", "name", "state", …, "tags"}]}`
  — each row also carries its type's list-level fields (`"Runtime"`,
  `"Memory"`, …); `get` has the rest.
- `get`, one id: `{"schema", "service", "region", "resource": {"type", "id", "name", "state"}, "sections": {…}, "tags": {…}}`
- `get`, several ids: `{"schema", "service", "region", "count", "resources": [ <the one-id shape without schema/service/region> ]}`

Section values mirror the UI: human-readable labels and formatted values
(`"Memory": "512 MB"`), not raw API fields. Sub-groups nest as objects
keyed without the count the pane shows (`"Inbound"`, not `"Inbound (2
rules)"`); a row heading indented rows becomes an object with the row's
value as `"summary"` (`"Roles": {"summary": "(2)", "content": [...]}`); a
key that repeats — a stack's events per logical id, task ids per status —
is an **array** of its values, so one occurrence is a plain value and
several are a list; and verbatim text (templates, policies, rule tables)
is a `"content"` array of lines. A section that is `null` didn't load.

**What's stable.** The envelopes above, the `type`/`id`/`name`/`state`/`tags`
keys, section names, type names, service prefixes, flags and exit codes only
change with a new schema version. What's *inside* a section follows the TUI
and can change in any release. Reading it to answer a question is exactly
what it's for; but if you're writing a script someone will keep, don't
hard-code paths into section bodies — select on the stable keys, or use the
`aws` CLI for the one field the script needs.

stdout carries only the result; warnings (e.g. a partial load) go to stderr.

## Exit codes

- `0` — success, including an empty list.
- `1` — AWS error (permissions, throttling, network). The message is AWS's.
- `2` — the request is wrong: unknown service / region / section, or a
  resource that isn't there or is ambiguous. **The message says what to
  pass instead** (the matching ids and types, or the real section names):
  read it and retry.
- `3` — `audit` only: it ran and found something at or above `--fail-on`.
  stdout still has the full result.

## Account, region, credentials

- `-p PROFILE` and `-r REGION` pick the account and region; pass them
  explicitly rather than relying on the environment. A wrong profile or
  region **fails** rather than falling back, so an answer is never from a
  different account than you asked for.
- Global services (IAM, Organizations, CloudFront, Route 53 hosted zones, …)
  report `"region": "global"`.
- `ls --regions=us-east-1,eu-west-1` lists a regional service in each named
  region; bare `--regions` uses the user's config `regions` plus the current
  one (a usage error if they have none). The `=` is required. The JSON swaps
  `"region"` for `"regions": [{"region", "status", "count", "message"}]`
  (`status` is `ok`, `denied` — usually an SCP region deny, expected — or
  `error`), and every row carries `"region"`. Exit 0 if any region listed;
  check `regions[].status` for the rest:

  ```sh
  neboto ls @lambda --regions=us-east-1,eu-west-1 -o json
  ```
- `--demo` uses a built-in fake account (`acme-prod`) with no credentials.
  Use it to try the commands out; its data is not real.

## Rules

- **Secret values are never available.** Secrets Manager and SSM Parameter
  Store return metadata only. Don't try to fetch values another way. If
  the user needs one, tell them to use the console or their own tooling.
- **Cost of a call:** `ls` and `get` list the whole service first, then pick
  the resource. On a large account, list a service once and batch ids into
  one `get`, rather than one `get` per resource.
- The output is a snapshot of the read calls; nothing is cached between
  runs.
