# Troubleshooting

| Symptom | Check |
| --- | --- |
| Empty board on first run | Safe samples configure no sources. Add real accounts to ignored local YAML; there is no fake demo data. |
| Upstream Pull Requests missing a Jira issue | It must be assigned to you in a configured project and match sprint/title filters. Overview initially/reset selects only a unique matching active sprint's actual ID; zero/multiple matches leave Jira results empty until you choose. Explicitly select all, active/future or no sprint; check health. |
| Upstream issue missing from the list | Automatic discovery includes only open non-PR/MR issues assigned to the verified account and permitted by repository policy. Check independent forge/repository/title filters, issue-read permissions and shared source health; explicit URL lookup may read closed/unassigned issues. |
| Issue URL rejected or ambiguous | Use a configured instance's canonical issue URL without query, fragment, trailing slash or credentials. PR/MR routes, redirects and excluded repositories are rejected. Select Lookup instance when multiple sources match; see [URL rules](upstream-issues.md#canonical-urls-only). |
| Manual selection unavailable / `404 upstream_issue_not_found` | The process-local store is bounded to 128 entries/8 MiB; eviction, restart or source/account/service/policy changes can invalidate it. Keep/copy edits, explicitly resolve the URL again and review mode/options before a separate submit. No draft is saved or create replayed; see [recovery](upstream-issues.md#testlive-mode-and-recovery). |
| Upstream issue still shown after cloning | Expected: there is no clone tracking, cloned-status filter or Jira duplicate search. Its open/assigned state determines discovery; repeat live submissions can create duplicates. |
| Attention count exceeds visible cards | Badges are unfiltered. Inspect independent tab filters and the “X of Y” count. |
| Old cards after refresh | Each failed verified same-scope card source keeps only its own last-good cards (Jira includes board sprints); options have independent retention/health. Other successful sources publish immediately. Startup quarantines both domains until identity verification; incompatible account/service/config scope cannot expose them. Inspect ticket health/backoff/permissions/bounds. |
| Green source with coverage notes | Expected after a successful refresh. Notes are neutral API/history information, not partial/error source health. Per-item partial attention coverage is independent; green does not prove complete upstream history. |
| Evaluated count exceeds cards | Counts are unique fully fetched/evaluated candidates, including those excluded afterward, not retained cards, pages or attention threads. |
| Progress bars are hidden | Expand Source health. All bars stay inside this original box, during and after refresh. Each source's Diagnostics contains routine timestamps and coverage notes. |
| Unknown total / empty bar | `?` displays a `null` total: inventory is not yet known, not zero; active work is indeterminate. `0 / 0` means genuinely empty completed work, not a fabricated percentage. |
| Fetch complete but old cards visible | `publishing` waits for that source's own atomic transaction, not slower sources or options. Do not infer publication from a full item bar; check phase, `board_revision` and live sync health. A source publication failure preserves its old data without undoing another source's commit. |
| Source completed but refresh still running | Expected: source counters/duration freeze at its own commit; other sources or Jira options may still be active. Compare read-stage, source-commit and job-finished logs, not just total job time. |
| Fresh Jira tickets but creation unavailable | Tickets/current sprints/real first project publish without waiting for options; either domain may finish first. Creation waits for a verified complete options generation; inspect `jira_options.ready`, health and metadata/group/project progress, not ticket health. |
| Group progress stays indeterminate | Expected until every membership page and deduplication finish. Partial pages cannot advertise a complete pool; final group counts are unique members. Overlapping groups are deduplicated before project checks. |
| Project checks exceed eligible assignees | Eligibility counts finished project/account checks, including negative results. Totals become known only after complete candidate discovery; a finished project alone does not make options ready. |
| Project checks run while options are discovering / all projects completed but options unavailable | Expected after complete membership discovery: project checks need not wait for metadata or tickets. Preparing/discovering may overlap checks or wait for metadata after all projects finish. Fetching means metadata/groups complete with checks outstanding, not an all-card barrier. |
| Failed/backoff progress with previously green cards | Live `/api/sync` health can fail before the retained board changes. Inspect the error/retry deadline; old snapshot health must not mask the current failure. |
| Independent accounts back off together | Entries on the same origin deliberately share concurrency and conservative rate-limit state, even with different credentials. GitHub primary core/search/GraphQL buckets are separate; secondary backoff is origin-wide. |
| GitHub batches smaller than configured | Effective size is `min(github_batch_size, max_concurrent_items)`; only explicit resource/complexity errors split further. Auth, permission, read and rate-limit errors fail rather than falling back. |
| No timer for a known discussion | Upstream may lack a valid historical timestamp. Read coverage notes and follow the upstream URL; local discovery time is never invented. |
| API POST is 403 in Angular dev mode | Add the actual 4200 localhost/127 origin to the one YAML and restart; JSON plus `X-PullBoard-Request: 1` are mandatory. |
| API POST is 403 after changing port | Change exact browser `allowed_origins` along with host publishing. No trailing slash or wildcard. |
| Container cannot read config | Mode 600 is correct. Use mapped host UID/GID and Podman `--userns=keep-id`, not image UID 10001. Check SELinux file label. |
| `pullboard-update.service` fails or application startup has a dependency failure | Inspect the updater's user journal, registry access, managed-file changes and prerequisites. Cosign is optional, but if present it must work and signatures must verify; failures never retry a candidate unsigned. Only a complete pinned cached deployment permits fallback. First startup needs deployment assets and, when cosign is present, a valid signature. See [maintenance recovery](deployment-updates.md). |
| Internal forge resolves on the host but intermittently fails in the container | The managed Quadlet sends DNS only through pasta to host `systemd-resolved`, preserving VPN/split-DNS policy. Check the VPN, host stub at `127.0.0.53:53`, and that container `/etc/resolv.conf` has only `nameserver 169.254.1.1`. Upgrade/restart older units; do not add home/public resolver fallbacks. See [DNS checks](quickstart.md#host-dns-and-vpn-split-dns). |
| Setup reports missing pasta DNS support or resolved stub | Install/update pasta (`passt`) with `--dns-host`/`--dns-forward` support and configure active host `systemd-resolved` with its `127.0.0.53:53` listener, or use an administrator-reviewed manual container path. Setup does not change host DNS or enable services. A running resolver service with its stub disabled is insufficient. |
| Corporate HTTPS works on the host but not in the container | The supplied Quadlet refreshes `~/.config/pullboard/ca/ca-certificates.crt` from host trust at every start/restart. Check the host CA package/corporate anchors, restart, and check the dedicated read-only `:Z` mount. Never relabel the system CA bundle or disable TLS verification. TLS success alone does not establish credential validity or a successful source refresh. |
| Service fails before starting with a CA-bundle error | Check the [bundle search paths and manual helper installation](quickstart.md#graphical-session-service-podman). Missing/empty/unreadable bundles, unsafe destination links or copy/publication errors fail startup, even with an older copy on disk. Do not bypass the failed pre-start step. |
| SQLite cannot initialize | Parent directory must exist and be writable. Use `/data` with a correctly owned tmpfs in a read-only container. |
| Legacy YAML rejected | Replace `board_id` with `board_ids: [42]` and `sprint_name_pattern` with `sprint_name_patterns: ['EXAMPLE']`; remove both singular keys entirely. Lists require 1–100 unique entries, first is mine. Remove configured identities, field IDs, project inventories and team mappings too. Legacy implementation assignee: me remains accepted but unselected. See [migration](configuration.md#migrate-singular-sprint-settings). |
| Team unavailable | Default field name is AssignedTeam; optional team_field_name is semantic, not an ID. A unique permitted select option is needed. Separate Atlassian Team UUID discovery is unsupported. |
| Points or sprint rejected | Inspect selected-type capabilities and discovery diagnostics. Estimation uses the first board. A creation sprint must be in the committed options generation's multi-board active/future snapshot and match any of its patterns; team does not restrict it. Live YAML/newer board sprints cannot extend retained choices. Unknown/unsupported values cannot be submitted. |
| Sprint visible in board filter but absent from creation | Expected when its name matches none of the committed patterns. Board filters/existing assignments keep all collected sprints; implementation, review and upstream-clone choices match any pattern. Add a pattern and successfully refresh options; the new policy is not applied to an old generation. |
| Missing Sprint on create screen | It is omitted from create body. Supported scrum/Sprint/permission discovery can enable explicit post-create follow_up; otherwise null/unsupported. Never force an absent create field. |
| No default sprint in ticket editor | Expected for every PR/review/upstream ticket, even with one current match. No sprint is a normal optional blank; select explicitly if desired or required from active/future choices matching any committed pattern. |
| No current sprint / multiple current sprints in Overview | Only active sprints returned by the first board and matching the first pattern count. Additional boards/patterns never supply a fallback. Zero/multiple matches initially leave Jira results empty until explicit filter choice. Reset reapplies this rule; deliberate selections survive refreshes. |
| Wrong/unavailable Current project | It is the first configured Jira project's discovered key/name, not a forge draft override, hardcoded IDM or later-project fallback. Check YAML order and Jira discovery health. |
| Foreign sprint / duplicate across boards / unknown ownership | All configured boards are queried; duplicate sprint IDs prefer the earliest configured board returning them, not the fastest response. `board_id`/links show queried-board provenance, not ownership. No `originBoardId` traversal occurs, and configured team does not prove ownership. |
| Identity/project list empty after startup | Check pending/error health. Identity comes from /myself or /user, independently of issue discovery. The first YAML project's real key/name can arrive early with empty issue types until options commit; a later project is never substituted. Project visibility is not creation readiness; no configured account ID is needed. |
| Jira discovery takes many assignee requests | After verified identity, tickets/metadata/groups may overlap. Exact accountId checks wait only for the complete deduplicated group union (or full human inventory via plural /users/search without groups), not metadata/tickets. One bounded project/account queue permits one in-flight request/item while any card source is unfinished, expanding to existing item concurrency after all card attempts terminate, including failure/backoff. Shared HTTP caps remain authoritative; no partial/optimistic fallback, raised cap or hybrid/bulk API. Editor requests do not repeat discovery. |
| Choices stale / group or pattern policy change not visible | An options failure retains the complete same-scope last-good generation, including its own full sprint snapshot and effective policy, as usable but stale. No partial multi-board union is published. Use Refresh Jira choices or normal refresh; new policy applies only on successful atomic options publication. Inspect independent `jira_options.health`/`ready` and options last-success, not ticket health. |
| Options/draft/create not ready or discovery failed | No verified complete scoped initial options generation exists. Check `jira_options` health/readiness and refresh permissions/pagination; no partial pool or optimistic assignment. A stale complete generation remains usable; an options-only failure never fails fresh tickets. |
| Reviewer missing / all tickets unassigned | Self is excluded for review; eligible self remains available but unselected for implementation. All editors start Unassigned. People must be active humans, in the configured group union (if any), and project-assignable in the committed cache. Null requires unassigned capability. |
| Assignee email missing / search finds nobody | Only upstream-exposed email is shown/searched; it is never inferred. Search name/username too. Filtering is local to the full cached eligible pool, and typing does not change the selected person. Unassigned remains keyboard-accessible. |
| Status missing or ambiguous | Choices are discovered for the selected project/type, not free text or Jira-wide statuses. Duplicate-name choices cannot be selected; choose a unique name or Jira default/no transition. A listed status does not guarantee a direct transition. |
| Keyring lookup fails | Host service unlocked? Exact `service` + `username` + `target default` attributes? Container restricted bridge and UID mapping available? No automatic plaintext fallback. |
| AI returns template | Expected for disabled/unavailable model, rate limit or invalid output. Edit the template; exact model ID is never substituted. |
| Ollama unavailable in container | Container loopback is not host loopback. Configure a reachable approved service URL in YAML without publishing PullBoard remotely. |
| Simulated success but no Jira issue | Correct: zero create/sprint/link/transition writes, no fake IDs/cache entries or write-triggered refresh. Reads may occur; simulation does not verify live writes. Use the confirmed Switch to Live flow only when ready. |
| Mode changed in another tab / reset on restart | Mode is backend-global, polled about every two seconds. It is never persisted; restart restores YAML `read_only_test_mode` and issues a fresh revision. |
| Stale dialog / `409 mode_conflict` | No upstream calls were admitted for that request and nothing is retried. Edits/selections stay intact: Review current mode → Use reviewed mode → separately submit again. A stale mode-switch confirmation must be cancelled/reopened. A toggle back or restart invalidates tokens too. |
| Mode cannot be verified | Use Check mode; actions stay blocked while verification fails. Do not bypass the guard or silently replace a dialog token. |
| Jira write finishes after switching Test | Already admitted live actions keep their captured mode for all submitted follow-ups. Switching Test gates new admissions, not cancellation of in-flight work. |
| Accepted creation notice without a key/link | Jira accepted the write but returned no safely usable key: `created` with `issue: null` and a warning. Inspect Jira; do not resubmit. No fake ID/cache entry or key-dependent follow-up is made; normal live-write refresh still applies. |
| Ticket created but sprint/link/status missing | Read the persistent dismissible warning and use its real issue link. Only explicit status selection requests at most one direct transition; already at target is a no-op. Unavailable/rejected transitions keep created success; no rollback, automatic retry, multi-hop or duplicate creation. Inspect the failed follow-up in Jira. Unknown creation outcome also requires checking Jira first. |
| Ticket editor could not load | The editor is lazy-loaded. Check the local server/assets connection and explicitly open it again; loading failure creates nothing and must not replay a submission. |
| Static page missing | Build Angular; native path is `frontend/dist/frontend/browser`. Container uses `/app/frontend`. Paths are relative to process cwd. |

Use `--check-config` to separate invalid YAML/missing keyring entries from upstream
access problems; it does not contact providers to validate access. `/api/health`
only checks the local process. `/api/sync` and source-health details carry upstream
status. API errors are sanitized deliberately; never enable verbose authenticated
HTTP logging to work around that protection.

## Refresh timing and safe logs

The server enables application-owned INFO and above, with dependencies at WARN
and above. This is a fixed safe filter, not an environment-controlled HTTP tracing
switch. Diagnostics omit raw upstream URLs, query/payload contents and credentials.

- `source refresh reads finished` records the configured `source_id`,
  `completed_items`, `elapsed_ms` and `succeeded`. Its duration covers preparation,
  discovery and fetching before publication waiting, so it isolates the read stage
  from the progress row's longer completion duration. It is not pure network
  time: request-budget waits and item evaluation are included. A failed read's
  count is only fully evaluated items, not a successful partial snapshot.
- `source snapshot committed` reports that source's transaction/revision and frozen
  attempt duration. `first source card snapshot committed` reports job-relative time
  to the first complete successful source publication, even if the source is empty.
- `Jira eligibility batch finished` reports successful queue duration, including
  constrained/expanded scheduling and request waits. `Jira creation discovery finished`
  covers the overlapping metadata and candidate/check branches together; these are
  not additive sequential stage durations. `Jira options domain committed` includes
  independent options-attempt `elapsed_ms`, `job_elapsed_ms`, `ready`, `succeeded`
  and revision. A retained stale generation can be ready when the attempt failed;
  the log is not proof of fresh successful options unless `succeeded` is true.
- `refresh job finished` reports total job duration after source/options work ends,
  not a promise of all-domain success. Check health and job `last_success_at`.
- `upstream request budget idle` means that an origin budget has no active reads
  at that instant, not that the refresh job finished. `bucket` is a static label
  (`general`, `github_core`, `github_search` or `github_graphql`) identifying the
  final request's category. `requests` is cumulative for that shared origin budget
  across **all buckets and configured instances**, not a per-job or per-bucket
  total. `suppressed` is also cumulative. Idle can occur between reads; these
  counters do not reset at each idle message or refresh. Raw origin URLs are not
  logged, so the label alone does not identify a particular host.

Up to four sources can read concurrently and publish complete snapshots independently;
Jira options publish separately. Compare time to first cards, options-ready time and
total job duration, rather than treating them as the same event. Ticket timing freezes
at its own commit, not when overlapping eligibility finishes; options attempt timing
includes prerequisite/queue waits. Job success requires every configured ticket source
and enabled options to succeed, not merely one fresh source. Observed performance depends on the workload
and provider; this scheduling change has no measured speedup claim. Metadata/groups
may compete, transport fairness/backoff apply, and HTTP cap 1 serializes reads: there
is no preemption or fixed-latency guarantee. Bounded concurrency does not guarantee
no upstream throttling. Honor health/backoff and adjust only the
[single-YAML limits](configuration.md#controls), not credentials or hidden
environment overrides to bypass quotas.

## Cache recovery and reports

For cache corruption, stop the process and remove only its configured disposable
SQLite file (and its associated SQLite sidecars if present), then restart. Do not
delete your config, keyring or unrelated databases. In the default container,
starting a fresh tmpfs run already gives a fresh cache.

For a report include tool versions, sanitized source kind/version, coverage notes,
safe error code and steps. **Do not** attach tokens, your local YAML, full private
board/cache data or raw authenticated traces. State whether the issue was tested
with live providers or only mocks.

For phase/count/timing details see [per-source progress](security-cache.md#per-source-progress);
for concurrency and deliberate reconfirmation see [runtime mode](tickets-ai.md#runtime-testlive-mode).
