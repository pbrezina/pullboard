# Attention and the dashboard

## What remains unanswered

Needs Attention combines Jira mentions, direct PR review requests/mentions,
feedback on your own PRs and replies to your GitHub comments. It sorts by the
**oldest still-unanswered upstream timestamp**, not the last fetch or last push.

- Each upstream review conversation is an independent stream. Your own reply or
  upstream resolution clears that stream's earlier events; later events reopen it.
- General flat PR discussion is one separate stream. Replying there does not clear
  unrelated review threads.
- On GitHub, a human reply after your comment in the same inline thread or flat
  conversation opens **Reply to your comment** attention, even without an `@mention`.
  Your later reply clears it; subsequent replies can reopen it. Comments before your
  participation, unrelated threads, bots and pushes do not trigger this reason.
  Submitting a review alone does not join the flat conversation. Clicking
  **Resolve conversation** clears that thread without creating a notification.
  Discovery includes open PRs you commented on or reviewed, even when a review is
  no longer requested.
- A qualifying submitted review or a regular comment in the PR/MR conversation
  from your account clears the review-request notification on the next successful
  refresh, if it was posted after the latest request. A new request can bring the
  notification back. This does not clear unrelated review threads or change the
  review status on the forge.
- Pushing a commit never clears attention. Merely opening PullBoard does not either.
- Bots and your own events do not open attention.
- Jira explicit account mentions in descriptions/comments open issue attention;
  your later comment clears earlier mentions. Only status **Closed** excludes an
  issue: a resolution value or Done status category does not clear attention.
  Mention discovery searches recently updated issues in all accessible projects,
  regardless of assignee. Search hits need explicit ADF mention/history verification;
  handled mentions, bots and false positives do not enter Needs Attention.

The attention detail lists the unresolved streams and their source links. Upstream
APIs may lack events, resolver identities or usable timestamps. Per-item partial
attention coverage remains visible independently of green source refresh health;
the application does not invent a timer from local discovery time.

## Tabs and filters

**Attention window** applies to all Needs Attention queues. It defaults to the last
14 days when `attention_default_days` is omitted from YAML. The days field shows
the active preset or custom window. Change the number and press Enter or leave
the field to apply it. Clear the field and commit, or press Delete, to restore
the YAML default. PullBoard remembers deliberate selections in your browser;
Reset filters restores the configured default.

The window uses the latest qualifying unanswered upstream event, so a new mention
or follow-up in an unanswered review discussion can reveal an old card. The original
**Waiting since** timestamp still determines its position. **All retained** bypasses
the display window. Its field and inline note show the configured retention limit;
the number is informational until edited. Filtering never dismisses attention or
changes upstream discovery.

The server retains attention for `attention_retention_days` (optional YAML, defaults
to 180 days). A successful source refresh drops threads whose newest qualifying
unanswered event is older than that limit. An old ticket or PR can still appear
after a fresh mention or reply. A stale snapshot is unchanged until that source
refreshes successfully. Owned open PRs, qualifying assigned Jira issues and open
PRs still discoverable and linked to a visible Jira issue are not removed just
because their attention expires. Nothing is changed upstream.

Upstream Pull Requests shows only Jira issues assigned to you **in configured
projects** and your own open PRs, sorted by title case-insensitively (stable ID
tiebreaker). Needs Attention can include verified unanswered Jira mentions from any
accessible project, including issues assigned to others or unassigned. This does not expand ticket
creation/link permissions or the configured project inventory. PR reviewers/assignees
exclude you and sort by username; the author/reporter can still be you.

Jira board filters offer every active/future sprint collected from all configured boards, grouped **Active**
and **Future**, **No sprint**, and **All sprints & no sprint**. There is no synthetic
eligible-active-sprints option. Needs Attention initially includes all sprint and
no-sprint work, so backlog mentions remain visible. Upstream Pull Requests (Overview)
initially selects an actual sprint ID only when **exactly one** active sprint returned
by the **first board** matches the **first Rust regex**. Zero matches show **No current sprint**; multiple
matches show **Multiple current sprints — choose a sprint**. Both leave Jira results
empty until you choose a filter—no first-sprint, union or all-sprints fallback.
Nonmatching, foreign-origin and future sprints remain available for explicit choice.
Additional boards/patterns never supply a fallback current sprint. Pattern/default
policy never filters upstream discovery or attention. Creation selectors are different:
they offer only names matching any committed pattern, and start No sprint.
PR selectors offer all forges or an individual source instance, not merely a
provider type. Each tab remembers its own case-insensitive title filters and
selections. Attention badges retain the **unfiltered total**; filtered results show
“X of Y”, so a filter cannot silently erase the queue count.

Deliberate selections, including all/no sprint, survive refreshes; an unavailable
selected ID is shown rather than silently replaced. An untouched Overview can
initialize once first discovery completes. **Reset filters** clears only the active
tab's text, forge and repository filters, then selects the sole matching current
sprint for Overview (or its explicit no-current/choose state), or all/no sprint for
Attention. Older saved `active` selections migrate to these defaults.

The separate **[Upstream issues](upstream-issues.md)** tab lists open non-PR/MR
issues assigned to you on all configured forge kinds. It has its own instance,
repository and title filters, title ordering and filtered/total count. These items
do not create attention. Compact full-width rows show title, labels, description
snippet, reporter and repository; **Clone to Jira** or Enter in its issue-URL form
opens an editable deterministic editor, never an immediate create.

Equal fixed-size Jira/PR cards, **300px high** with matching grid widths, keep the
desktop-first board dense and aligned. This is the single compact layout, not a
density preference. PR cards in Upstream Pull Requests show repository, author,
reviewers, assignees, Jira link count and a short plain-text description; Jira cards
show assignee, PR link count and a description preview. Attention cards use concise summaries before the
prominent discussion excerpts. Full content remains available in details.

Expand **Source health** for compact progress rows with names, bars, evaluated counts
and elapsed time; completed rows remain there after refresh. Errors/backoff are inside
the same box, and routine timestamps/coverage notes are under **Diagnostics**.
Each complete source publishes its own
cards independently as soon as ready, freezing its progress while other work continues.
Jira creation options have separate readiness/health, a compact choices phase and group/per-project
eligibility rows; an options failure does not make fresh Jira cards stale. Initial
creation waits for a verified complete options generation; stale complete choices remain
usable. Polling loads commits mid-job without resetting filters or dialog edits. See
[atomic publication and options progress](security-cache.md#ticket-favoring-concurrency-and-options-progress).
Who-am-I shows verified identities and **Current project**: the real key/name of
the first Jira project in YAML order, or **Not available yet** before discovery/with
Jira disabled. This real project and current sprints are discovered with ticket/display
work, without waiting for creation metadata. A forge's draft project override does not
change this header. Only active first-pattern matches returned by the first board
appear here, with their end date when available;
links set `selectedSprint` on the trusted **first-board** URL, preserving its other
parameters. No matching sprint and multiple-match ambiguity are explicit, not an
automatic choice. Nonmatches remain selectable in filters, not in this header.
The Test/Live strip and source health show mode and refresh state. An empty board
with no sources is valid, not demo data waiting to load; identities may be empty
while source health is pending/error.

## Preferences and keyboard operation

Choose light, dark or system theme. Display preferences live in browser
localStorage, separately from all application settings; no credentials or durable
board cache are stored there. Focusable native controls and dialogs provide
keyboard access. Tab to **Ticket details** or **PR details**, then press Enter or
Space to open full content beyond the visible summaries: full title/description,
long names, repository/people links, linked items, labels (PRs) and timestamps.
The card's reading area scrolls without enlarging the card or shifting
the grid; Tab reaches links inside expanded details. Use **Link PR** as the alternative
to dragging a PR onto a Jira issue. Confirm the explicit action before a link is submitted.

The persistent Test/Live strip shows the application-wide action mode, shared across
tabs through polling, not a saved display preference. Review
[stale dialogs and action mode](tickets-ai.md#runtime-testlive-mode) before submitting.

See [ticket flow](tickets-ai.md) for creation and simulated success behavior, and
[source health](security-cache.md) before assuming stale cards are current.
