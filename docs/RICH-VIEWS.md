# Rich detail-pane views (`m` / `o` / `t` / `W` / `U` / `N`)

Moved out of the root `CLAUDE.md` so it loads only when needed.

Interactive sub-views render **in the detail pane** (not full-screen modals),
with `Z` toggling full-width (DetailsOnly ↔ Split). Each owns the keymap while
open via a handler that runs early in `handle_key` and returns, and is listed
in `any_pane_overlay_active` (which gates the mouse). `|` (split out) is the one key
checked before them; a view with a text input must report it in
`in_pane_view_typing`, or `|` typed there splits instead.

- **Metrics** (`m`): one `App.metrics_in_pane: Option<MetricsKind>` +
  `open_metrics_in_pane` + `render_metrics_in_pane` (`metrics_overlay.rs`).
  Unlike the other views they don't hold you in: history keys, `h`/`←` and
  a click outside them all work (see NAVIGATION.md, Mouse).
  **Change markers** (#245, `c` toggles, on by default): the `W` timeline's
  events drawn as vertical lines on every time-series chart. The legend
  (one entry per event name, `×N`) goes on the chart's own bottom border
  when the renderer asks for it (`marker_caption`, the spec view), else on
  the pane's border with the `c`/`W` keys (the hand-built kinds). While any
  in-pane view is open the status bar shows no keys — each view draws its
  own and owns the keymap (`:` is off inside them). `W` from the charts hands their timeline to the lens and parks the
  view (`metrics_behind_lens`); closing the lens restores it as left. `m` runs the same fan-out as `W` once per open, into
  `App.chart_timeline` (`TimelineTarget::Markers` — never alive beside
  `trail_in_pane`, they share `trail_generation`), and the chart builders
  read a render-scoped context (`marker_lines`): **a chart drawn outside
  those builders gets no markers**, so a new time-series chart should use
  one or call `marker_lines` itself. Marker x = event time − (`App.
  metrics_window_end` − `x_max`); the end is recorded as each fetch starts,
  not at render. Not on the dashboard or Cost (their x axis isn't the fetch
  window).
  **Watch mode** refreshes the open charts (`watch_tick_charts`, at most
  once a minute): a new chart kind that fetches should be added to
  `chart_watch_interval` / `chart_fetch_in_flight`, and keep its drawn
  data while refetching rather than blanking to `Loading`.
  Opening from the **list** pane sets `details_focused`, so it must also fire
  the default section's on-enter hook — **every** in-pane view (`t`, `f`,
  `m`, `W`, `U`, `N`) focuses through `App::focus_details_for_view`, which
  does both; a new view must too —
  focus without the hook leaves the pane behind the overlay focused but
  untriggered, and closing the overlay then shows a spinner for a fetch that
  never started, forever (the contains-guard blocks any retry).
  Covers EC2/EBS/Lambda/ECS (service + per-task + daemon)/RDS/ASG/CW-alarm/Cost/WAF/
  API-GW (**flavor-aware**, one spec table per protocol: REST = `ApiName` dim,
  `4XXError`/`5XXError` + cache hit/miss; HTTP = `ApiId` dim, lowercase
  `4xx`/`5xx` + `DataProcessed`; WebSocket = `ApiId`,
  Connect/Message/Client/Execution/Integration counts — the three protocols
  share `AWS/ApiGateway` but use different metric names)/
  DynamoDB/EFS/ELB/CloudFront/SQS/SNS/StepFunctions/Network Firewall/
  FSx/EKS/Kinesis/ElastiCache/OpenSearch/Cw-metric/Bedrock (foundation model +
  inference profile, `AWS/Bedrock` dim `ModelId`)/S3 (bucket size + object
  count)/Transfer (`AWS/Transfer` dim `ServerId`)/Route53 health checks
  (`AWS/Route53` dim `HealthCheckId`, global → us-east-1)/SES (`AWS/SES`,
  **account-wide, no dimensions** — the same set for any SES row)/MSK
  (`AWS/Kafka` dim `Cluster Name`; per-broker bytes/disk folded across
  brokers, SUM and MAX)/NAT gateways
  (`AWS/NATGateway` dim `NatGatewayId`)/VPN connections (`AWS/VPN` dim `VpnId`,
  both tunnels aggregated)/DX connections (`AWS/DX` dim `ConnectionId` —
  state, bps+pps both ways, errors, light levels)/DX virtual interfaces
  (`AWS/DX` dims `ConnectionId`+`VirtualInterfaceId` — per-VIF bps/pps, the
  per-workload traffic signal; a LAG VIF's `connection_id` is the LAG id,
  which is what the dimension expects)/ECR
  repos (`AWS/ECR` dim `RepositoryName` — `RepositoryPullCount` is the
  namespace's only metric, one full-body chart)/Global Accelerator
  (`AWS/GlobalAccelerator` dim `Accelerator` = the **ARN**, published only in
  us-west-2 → `cloudwatch_us_west_2_client()`)/WorkSpaces (`AWS/WorkSpaces` dim
  `WorkspaceId`)/Cognito user pools (`AWS/Cognito` publishes per
  `(UserPool, UserPoolClient)` pair — aggregated across app clients with the
  MSK-style fold across a SEARCH)/Athena workgroups
  (`AWS/Athena` dim `WorkGroup` — data scanned + per-phase timing)/Glue jobs
  (`Glue` namespace, **no `AWS/` prefix**, dims `JobName`/`JobRunId=ALL`/
  `Type=count`, Maximum stat; needs job metrics enabled)/Redshift clusters
  (`AWS/Redshift` dim `ClusterIdentifier`)/Redshift Serverless workgroups
  (`AWS/Redshift-Serverless` dim `Workgroup`)/VPC endpoints
  (`AWS/PrivateLinkEndpoints` — publishes under the full 4-dim schema, so it
  needs its rows folded across that schema, keyed `VPC Endpoint Id`;
  **gateway** endpoints (S3/DDB) publish nothing → the pane explains instead
  of fetching)/endpoint services, the provider side (`AWS/PrivateLinkServices`
  dim `Service Id`; traffic publishes per load balancer, so it is summed
  across `Load Balancer Arn,Service Id`; `EndpointsCount` is the service's
  own — dimension sets from AWS's docs, not yet checked against a live
  account)/Transit Gateways + attachments (`AWS/TransitGateway` dim
  `TransitGateway`, attachments add `TransitGatewayAttachment`; one
  one spec table for both)/CW log groups (`AWS/Logs` dim
  `LogGroupName` — incoming events+bytes, the "is this group receiving
  anything" signal)/EventBridge rules (`AWS/Events` dim `RuleName` — matched/
  invoked/failed/DLQ/throttled)/Route 53 **public** hosted zones
  (`AWS/Route53` dim `HostedZoneId` = the **bare** id (path prefix stripped),
  us-east-1 like health checks; private zones publish nothing → not
  offered)/Route 53 Resolver endpoints (`AWS/Route53Resolver` dim
  `EndpointId`, regional — both direction volumes fetched, the wrong one is
  just empty)/CodeBuild projects (`AWS/CodeBuild` dim `ProjectName`)/DMS tasks +
  replication instances (`AWS/DMS` — a task needs **two** dims, the
  instance's *name* and the task's ARN *resource id*; a spec table each)/DataSync
  tasks (`AWS/DataSync` dim `TaskId`, published only while an execution runs)/Synthetics
  canaries (`CloudWatchSynthetics` dim `CanaryName`, one point per run)/Amazon MQ
  brokers (`AWS/AmazonMQ` dim `Broker` — the broker name for RabbitMQ, the *instance*
  `<name>-1` for ActiveMQ; a spec table per engine)/DocumentDB
  and Neptune instances + clusters (`AWS/DocDB`, `AWS/Neptune`, the RDS dims; picked
  by the row's engine, `rds_metric_specs`, so it holds under `@rds` too). Each is
  namespace +
  dimension-set specific — see its spec table in `src/aws/metrics.rs`, or a
  hand-built kind's `fetch_*_metrics` fn and `MetricsKind` arm. **New kinds go through the spec table**
  (`src/aws/metrics.rs`, `MetricsKind::Spec`, rendered by
  `spec_metrics.rs`; `selected_metric_target`'s arms are the kinds on it): a `&[MetricSpec]`
  (metric, label, stat, unit, `rate`, `group` for metrics that share a
  chart) and an arm in `selected_metric_target` give the row list, the
  chart, change markers, per-metric errors, the `a` picker (`ListMetrics`
  on the resource's dimensions) and `s` stat cycling, from one
  `GetMetricData` call over `Event::Lazy`. A target's optional
  `Breakdown` adds range-total tables beside the chart (under it on a
  narrow pane), fetched in the same task — WAF SEARCHes per-rule and
  per-label totals (`BreakdownTable`, which the web ACL's Traffic section
  draws too). A target's optional `Resolve` is a lookup run once before
  the first fetch (`prepare`): WAF finds the ACL's `WebACL` value that
  way, and CloudFront uses one with no tables (its web ACL's blocked
  series and whether additional metrics are on). A `TargetFix` can set
  dimensions by name, re-key a row by label, add rows (curated set only)
  and give a row a note in place of "no data" (why it can't exist); it
  lands on the target too, so `d` rebuilds the fixed set. `Tab` — or a click on a row — moves into those tables and `⏎` (a double-click) on a row charts that
  row's own series (`Drill`: specs against the row's dimensions) in
  place of the set, `d` going back; the tables are refetched only for a
  new range or `r`, never for a new charted set. A spec row can be
  **metric math** over the set's other rows (`e(label, expr, unit)`,
  `{MetricName}` placeholders resolved to the request's ids by
  `fetch_series`; an expression naming a metric that isn't charted is a
  row error, not a failed call) and can carry a `Tone` so its colour
  means something (blocked is red whatever the palette order). A bare
  SEARCH is still not a spec row (it returns many series, math returns
  one), but a metric **folded across** one is: `.across(Agg::Sum,
  "UserPool,UserPoolClient")` pins a schema, `.across_any` matches any set
  carrying the resource's dimensions (Network Firewall's per-AZ and
  per-engine sets), `.across_token` matches the dimension values as bare
  tokens (AgentCore's undocumented dimension names). The row is built into
  `AGG(SEARCH('… MetricName="X" <its dimensions>', '<stat>', <period>))`
  when it's fetched (`MetricQuery::search_expression`), so `s` still
  cycles the statistic read per series, a drill re-keys it, and math can
  name it by its metric. This is how Cognito, Network Firewall, MSK, VPC
  endpoints, AgentCore and Lustre's per-target FSx rows chart; the demo
  generates a folded SEARCH like a plain metric (a bare one still needs a
  fixture). A math row's `{Name}` placeholder can hold dots and spaces
  (SES's `Reputation.BounceRate`); braces around a SEARCH schema (commas,
  slashes, quotes) are left alone and `$PERIOD` becomes the request's
  period. `.limits(&[(5.0, "review"), …])` draws lines across a row's
  chart, the first kept in the y range (SES's reputation thresholds). A
  target with no queries (a gateway endpoint) makes no call and shows its
  `hint`; one with no dimensions (SES, account-wide) lists only its own
  namespace under `a`. A spec row marked `.hidden()` is fetched
  (`ReturnData=false`) for math to read and never shown — FSx's latency
  reads its operation time that way; hidden rows go **last**, since a
  row's place in the view is its place in the queries. A `Resolve` whose
  `TargetFix::curated` is set replaces the curated set outright: FSx keeps
  only what `ListMetrics` says the file system publishes. A target
  built at runtime puts its rows in `extra`, and those can carry what a
  static spec can't: a CloudWatch alarm (`cloudwatch::alarm_metric_target`)
  charts its own metric and statistic, its threshold as an owned limit,
  and a `min_period` — the whole request is fetched at the longest of the
  rows' `min_period` and the range's period, so a 1h alarm is never read
  per minute. A Sum or SampleCount alarm is then scaled back to its own
  period (`{X}*<period>/$PERIOD`) so line and threshold stay comparable.
  An alarm with a long period opens on a range that holds one
  (`default_alarm_metrics_range`) without changing the range other kinds
  open on: the shared range is saved only when you pick one. A
  hand-built kind (an enum
  variant + an open arm + a render arm) is for what a spec can't say yet —
  only two are left: dashboards and Cost. A daily set (S3's storage) is a
  spec too: rows marked `.daily()` carry a one-day `min_period`, and the
  target's `fixed_range` opens it on 30d and turns `[`/`]`/digits into a
  message (it also skips watch, and doesn't touch the shared range). The
  status-bar `m` hint (`supports_metrics_overlay()`, not the key itself)
  accepts any selection with a spec target; a hand-built kind still needs
  its own arm there, and it lagging is exactly how DX VIFs shipped with a
  working `m` but no hint.
  Notable dimension gotchas: RDS instances vs clusters use different dims;
  S3 storage metrics are **daily** and per `StorageType` (summed with
  `SUM(SEARCH(…))`; only offered for current-region buckets, not
  other-region stubs);
  CloudFront/global namespaces query us-east-1 (but Global Accelerator's
  home is us-west-2); Network Firewall aggregates
  per-AZ/per-Engine series via `GetMetricData SUM(SEARCH(...))`; ECS per-task +
  per-container needs Container Insights **enhanced observability** (empty
  otherwise → hint overlay). Simple U14-batch fetchers share
  `ec2::parse_metric_datapoints` (reads Sum/Maximum/Average, whichever the
  query asked for).
- **Charted CloudWatch dashboard** (`m` on a `CwDashboard`) — the one
  `MetricsKind` that is *not* a fixed chart set: it re-fetches the dashboard
  body, lays the widgets out on the console's own 24-column grid scaled to the
  pane (`dashboard_widget_rect`, `DASH_ROWS_PER_UNIT`), and scrolls (`j`/`k`,
  `Ctrl-d`/`Ctrl-u`, `gg`/`G` — clamped against `dashboard_grid_rows`).
  `Tab`/`Shift-Tab` walk a widget cursor (`▸` + accent border, skipping text
  panels) and `⏎` zooms one widget to the whole pane — the only way to read a
  chart in a split pane, where a grid unit is ~3 columns. `Esc` unwinds zoom →
  cursor → pane, so it never closes out from under a zoom. **Mouse**: click
  selects a widget, double-click zooms, wheel scrolls the grid —
  `handle_cw_dashboard_mouse` runs *before* `handle_mouse`'s blanket
  `any_pane_overlay_active` gate (and before the generic in-pane handler). Hit
  targets come from `App.cw_dashboard_regions` (a `RefCell` the renderer fills
  as it draws, like `click_regions`), so they match what's on screen after
  scrolling and clipping; text panels are excluded, since `Tab` can't reach
  them and a click would strand the cursor. The opening range
  comes from the **body's own** `start` (`parse_dashboard_settings`, resolved
  to the smallest covering preset) and is adopted inside the fetch — the range
  isn't known until the body is read, so doing it there keeps it to one round
  trip; `[`/`]` clears `cw_dashboard_range_from_body` so a refresh can't snap
  back. Series come back in one `GetMetricData` call **per region**, keyed by
  `dashboard_query_id`. Per widget view: `timeSeries` → braille chart (with
  `annotations.horizontal` as reference lines, labelled in the **title** — the
  legend box costs 2 rows + 1 per entry and a widget-sized plot has ~4 to
  give, so an extra entry there hides the legend entirely); `singleValue` →
  big-number tiles (+ sparkline when the author asked); `gauge` → a bar against
  `yAxis.left`; `bar`/`pie` → horizontal bars. `stacked` series accumulate (top
  line = the total; unaligned lengths fall back to unstacked rather than
  inventing an alignment) and `yAxis: right` series are **rescaled onto the
  left range** with a `›` in the legend and their real scale in the title —
  ratatui charts have one y-axis, so a latency-beside-requests widget would
  otherwise draw the latency flat along the bottom (`dashboard_plot_points`).
  `text` widgets draw **unframed**
  like the console does (a border would eat two of their three rows), and their
  markdown links / `[button:…]` extensions flatten to `Label ↗`;
  `alarm` widgets resolve to state chips via a best-effort `DescribeAlarms`
  grouped by the ARN's region. A cell too small for axes degrades to a
  sparkline. Whether a tile shows the *latest* datapoint or the *sum* over the
  window follows the widget's stat (`DrawnSeries::value`) — reading the latest
  point of a `Sum` series reports one bucket as the whole day.
  Three deliberate limits: `MAX_DASHBOARD_QUERIES` (— `GetMetricData` bills per
  metric requested, so an uncapped keystroke on a hundred-series dashboard is a
  surprise charge; same reason it never fires from a section hook); a
  cross-account `accountId` on a metric line is ignored; and one bad metric-math
  expression fails the whole request, so a failure retries once **without** the
  expression queries and flags `math_error` rather than blanking the region.
`o` browses what's inside the selection: S3 objects, DynamoDB items, an
AgentCore memory store's sessions (the selections never co-occur). Until
v0.15 the last two were on `i`, which moved so `i` can be the info card, as
in nebaz; `i` on those types now says where the browser went.

- **S3 object browser** (`o`): `s3_object_browser.rs` / `S3ObjectBrowserState`.
- **DynamoDB item browser** (`o`): `ddb_item_browser.rs` / `DdbBrowserState`.
  Columns are the key attributes (pinned left of a `│`) then every other
  attribute, most common first, alphabetical among equals — never
  `HashMap` order, which reshuffled them per open — with widths measured
  from the data. `←`/`→` moves a column cursor and scrolls; `z` sorts the
  *loaded* rows by it (no refetch). The item view (`⏎`) cycles typed rows /
  JSON / DynamoDB JSON with `v`; `y`/`e` copy or edit the current flavour.
  Results carry the browser's `generation` (bumped per read and on
  open/close) and a stale one is dropped, so a slow page from a replaced
  query can't overwrite the new one.
  The query line is the one-line language in `dynamodb/query.rs`; one
  read loops pages (`ddb_task`, aborted by `Esc`, a new read or closing).
  `n` continues the plan that **ran** (`DdbBrowserState::ran`), not the
  text in the line. `/` searches what's on screen, as everywhere else: in
  the results it filters the loaded rows (no API call; `f` is an alias, and
  a miss says it only looked at what's loaded), in the item view it finds
  lines (`n`/`N`). Only `Tab` reaches the query line. The item view
  has its own line cursor (`detail_cursor`, half-page `Ctrl-D`/`Ctrl-U`,
  `V`/`J`/`K` selection; `y` copies the cursor line's *value* or the
  selection, `Y` the whole item) and its own mouse path
  (`handle_ddb_item_mouse`, via `PopupHits::record_body` — a second hit
  region under the results, so the wheel over the table still steps
  items while the item is open). Quirks and limits:
  `docs/SERVICES.md` (**DynamoDB item browser**).
- **AgentCore memory session browser** (`o`, on a memory store):
  `memory_browser.rs` / `MemoryBrowserState`. Actors → Sessions → Events
  (`t` toggles a Records mode over long-term memory). A new `o` source
  needs an arm in `open_contents_browser` **and** `supports_contents_browser()`,
  which gates the status-bar hint.
- **Live log tail** (`t`, on a log group, Lambda, RDS, ECS task, Network
  Firewall, WAF web ACL, CloudTrail trail, Route 53 hosted zone (query
  logs), Step Functions state machine or execution, CodeBuild, a
  CodePipeline run, or a Batch job): `log_tail.rs` /
  `LogTailState`. **Adding a tail source takes two changes**: the downcast
  branch in `open_log_tail` AND its `is_selected_*` in `supports_log_tail()` —
  the latter gates the `t` key itself (and the status-bar hint), so a branch
  without the gate is dead code (this silently broke WAF + trail tails once);
  a background loop
  polls `cloudwatch::poll_log_tail` and streams `LogTailBatch` events,
  generation-guarded. Non-log-group sources resolve a group first (Lambda
  synchronously to `/aws/lambda/<name>`; ECS/NFW/CodeBuild async, handing the
  resolved group+streams back via `Event::LogTailResolved`). Tails **seed from a
  lookback window** (default last 15m); `[`/`]` narrow/widen it and restart the
  poll. The cursor is on one **event** (a record and its continuation rows,
  `LogTailState::event_view`), stored as a buffer index so new batches and
  the 10k trim don't move it; following, it is the newest event. `k`, a
  click, `f`, `n`/`N` or `V` pause, and only `f` or `G` resume (#387):
  `j`/paging down to the newest event stays paused, so reading the last
  line doesn't set the view moving (down while following is a no-op).
  `⏎` on a find with matches pauses on one (`settle_on_match`): the newest
  match from a live tail, else the first match at or after the cursor.
  Paging counts **wrapped rows** of the
  body's real height (`view_rows`, recorded by the renderer). `⏎` opens the
  event in full (JSON laid out), `y` copies the event or `V` range, `Y` the
  buffer, `e` opens the buffer in `$EDITOR`. Message colour comes from
  `event_level` (structured `level`/`severity`, else upper-case `ERROR` /
  `WARN`). `/` filters in place (reopening keeps the text) and marks each
  match inside the message — `bar` leaves the match style alone so it shows
  under the cursor. `⇥` in the `/` prompt flips **filter** (hide non-matches)
  to **find** (`LogTailState::find`): every event stays, matches are
  highlighted, `n`/`N` step the cursor between them (wrapping, pausing a
  tail like `k`) and the header reads `match 3/17` / `0 matches`.
  **A paused live tail is frozen** (`frozen_len`): lines that arrive after
  the pause aren't drawn, walked, counted or copied (`Y`/`e`) until `f`/`G`
  resume; the header's `▼ +N new` and find's `· +N new` say what's waiting.
  The 10k trim never touches the frozen lines (a busy group, like VPC flow
  logs, once emptied a paused find under the reader): what waits is capped
  at 10k on its own, and resuming trims back to the newest 10k.
  Search panes never freeze (their results aren't a stream).
  The mode sticks until the pane closes. `Esc` peels a find first, else a
  `V` range, then the filter, then closes.
  A buffer spanning two UTC days prefixes every time with `MM-DD`
  (`LogTailState::dated`). Header and footer go through `fit`: facts and
  hints in priority order, whole ones dropped when the pane is narrow.
  `w` wraps long
  lines onto hanging-indent continuation rows instead of clipping (both
  modes; session-sticky, startup default via config `log_wrap`) — the follow
  window is computed **bottom-up by wrapped row count**, so the newest record
  stays fully visible; don't swap it for `Paragraph::wrap`, which anchors to
  the top and clips the tail.
- **Quick log search** (`f`, on a log group): the **same** `log_tail.rs` pane in
  `LogPaneMode::Search`. One-shot server-side `cloudwatch::search_log_events`
  (filter pattern over `[now − range, now]`, capped ~5k lines). `/`/`i` edit the
  server pattern (`⇥` in that prompt switches to find over the results), `⇥`/`T` cycle the range preset, `r` re-runs (`⏎` opens an event, as in the tail). `s` flips a live tail into
  search on the same group; `f` on a metric-filter row pre-seeds that filter's
  pattern.
- **Change timeline** (`W`, on **any** resource — list or detail pane):
  `App.trail_in_pane: Option<TrailLensState>` (`trail_lens.rs`; row model in
  `src/timeline.rs`) — "what changed around this resource?", six sources
  merged newest-first, each row wearing a colored badge. **CT**: one-shot
  `cloudtrail::fetch_trail_events` (`LookupEvents` filtered by
  `ResourceName`, throttled 2 TPS so no polling, cap ~50 — a capped lookup reports
  where it stopped (`TrailLookup::cut` → `trail_cut`), so the lens reads `N+`
  and the chart legend `N+ changes` instead of passing it off as quiet; identifiers from
  `Resource::trail_lookup_keys()`, default `[id]`; IAM types add the
  friendly name). **ALM**: alarms matched by walking the **warm CloudWatch
  cache** (any dimension value == resource id *or* name — namespaces
  disagree on which), then `DescribeAlarmHistory` per match (cap
  `MAX_TIMELINE_ALARMS=5`, StateUpdate items only); a cold cache degrades to
  a dim "alarm history unavailable" note, never an error. **CFN**: when the
  ownership resolver names a stack, `fetch_stack_events` filtered to this
  resource's logical id + stack-level rows (logical id == stack name).
  **DEP**: ECS deployments + service events straight off `EcsServiceInfo` —
  zero fetch. **ASG** / **RDS** (`trigger_timeline_ops_sources`): what AWS
  itself did, which CloudTrail never records — Auto Scaling activities
  (group, or an instance via its `aws:autoscaling:groupName` tag, filtered
  to activities naming it) and RDS events (instance/cluster; 14-day
  retention, noted on longer ranges). The fan-out is `App::seed_trail_lens` (inputs computed by
  `timeline_inputs`); sources land independently (`TrailLensLoaded` /
  `TrailLensAux`, one shared generation guard) and the lens stays **off**
  the LazyStore deliberately — like the metrics maps it refetches per open.
  CT failures take the headline error slot; aux-source failures degrade to
  dim notes. Header row 2: per-source counts + the ownership line. Keys:
  `f` cycles a source filter, `[`/`]` widen the window (`TrailRange`
  7d/30d/90d — 90d is CloudTrail's ceiling; aux sources filter client-side
  to the same cutoff), `a` toggles read events in (CT only, mutations-only
  default, filtered client-side since `ReadOnly` can't combine with
  `ResourceName`), `r` refreshes all sources, `⏎`/`v` open the row in
  `$EDITOR` (raw JSON for CT, text summary otherwise), `y` copies it.
- **Referenced by** (`U`, on any resource, either pane):
  `App.refs_in_pane: Option<RefsLensState>` (`refs_lens.rs`; matcher + row
  model in `src/references.rs`) — the reverse of ownership: which loaded
  resources mention this one. **Zero API, warm caches only** (the `@all`
  precedent): `scan_refs_lens` walks `cache.get_ref` for every
  `ServiceType` (plus the on-screen list when its cache has lapsed) and
  matches `lookup_keys` (id + distinct name) against each candidate, in
  order: **`Resource::references()`** (`(label, id-or-ARN)` pairs — the
  label becomes the `via` column; default = `security_group_ids()` as
  `Security Group`, overridden on the core compute/network/data types —
  grep `fn references`; Route 53 records add the *derived* load-balancer
  name / bucket next to the raw hostname, since whole-token matching can't
  see `my-alb` inside `my-alb-1234567890.…`), then tag values (`via Tag
  aws:cloudformation:stack-name` is how `U` on a stack lists its
  resources), then flat `details()` rows, then `search_text()`. **Rich
  split-pane types must override `references()`** — their flat `details()`
  omits most links (an instance's groups/subnet/role live only in section
  renderers), which is exactly why `U` on a security group once found
  nothing.
  Matching is **whole-token** (`value_mentions`) so a name like `web` can't
  hit `webserver`; ARN/path-shaped keys match as substrings, which is what
  lets a role name hit inside its ARN. A candidate's own name/id row is
  skipped so a same-named resource elsewhere isn't a "reference". Header
  row 2 states coverage (searched N loaded · M not loaded). Keys: `f`
  cycles a per-service filter, `r` rescans (after loading more services),
  `⏎` jumps to the row via `jump_to_cached_resource` (the helper factored
  out of the `@all` result jump — also used by the access lens), `y` copies
  the id.
- **Network access** (`N`, on anything with security groups):
  `App.access_in_pane: Option<AccessLensState>` (`access_lens.rs`) — the
  **effective** rule table across every attached group, so an instance with
  three groups is one view, not three jumps. Which groups a resource
  carries is `Resource::security_group_ids()` (default empty; overridden on
  instances, ENIs, both SG types, RDS instance/cluster, Lambda, ECS
  service, ELB, EKS (+ the managed cluster SG), ElastiCache, OpenSearch,
  MSK, Redshift cluster/workgroup, CodeBuild, resolver endpoints, VPC
  endpoints, API GW VPC links — grep `fn security_group_ids` for the
  current set; **a new SG-bearing type needs an override or `N` says "no
  security groups"**). Groups resolve from the warm EC2 / VPC caches
  (`cached_security_groups`, converting `VpcSecurityGroup`) and the rest
  from one `DescribeSecurityGroups` (`Event::AccessLensLoaded`,
  `access_generation`-guarded; off the LazyStore like the other lenses, `r`
  refetches all). The **subnet NACLs** (#246) come from the `Subnet` rows
  of `references()` (so a type that lists its subnets there gets NACLs for
  free), the ACLs from the warm VPC cache (`cached_network_acls`) or
  `DescribeNetworkAcls` by `association.subnet-id` in the same task. The
  body is **layered in the order AWS checks** (`build_lines`, nebaz's
  network-lens model): inbound is ① NACL then ② security groups, outbound
  the reverse, both must allow. NACL entries keep **rule order** (first
  match wins — never the SG port sort), the `32767` catch-all reads `*`,
  an entry an earlier one fully covers is marked `⊘ shadowed by #N`, and
  an ACL whose first rule each way allows everything is **one line**
  (`allow-all: this layer allows everything`). Each merged SG rule is run
  through the ACLs (`nacl_verdict`): `⊘ NACL #90 denies` when all of it is
  stopped, `◐ NACL #* blocks some` for part; NACLs are stateless, so its
  **replies** (ephemeral 1024-65535 back to the peer) are checked the
  other way (`◐ replies: …`). A rule that gets through says nothing. An
  `sg-`/`pl-` peer has no address here, so only a `/0` entry decides it.
  Route tables and firewall rules aren't evaluated, but an **internet
  gateway firewall** on the resource's VPC (#362, from the warm Network
  Firewall cache) is drawn as the outermost layer — first inbound, last
  outbound — and `⏎` on it goes to the firewall. The cursor is an
  index into `lines`, always on a selectable one (rules, entries, ACL
  headings), and follows its row across rebuilds.
  `merge_rules` collapses identical `(direction, protocol,
  ports, source)` rules and lists the contributing groups; sorted inbound
  first then by port. `t` cycles inbound → outbound → both (sticky across
  opens), open-to-world sources render in the warning colour, a source that
  is a load balancer's own SG is labelled `⇠ ALB name` (warm ELB cache only,
  `cached_lb_security_groups`; a cold cache says so in the header), `⏎` jumps to
  the row's group (a referenced `sg-` source wins over the contributor),
  `e` opens the whole table, `y` copies a row.
  **`⏎` from a lens records the place with the lens still open**
  (`NavLocation::lens` — `N`'s direction and row key, `U`'s row id), so
  `Ctrl-O` reopens the lens on that row (`reopen_nav_lens`, after the
  pending jump resolves) instead of leaving you in the pane under it; the
  lens entry replaces a plain entry for the same row on the history top.
  Both lenses share the `W` plumbing: a `handle_*_key` early in
  `handle_key`, an arm in `any_pane_overlay_active`, the `details_pane`
  dispatch + ribbon guard, and a `supports_*` gate for the status-bar hint.
