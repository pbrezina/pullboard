# Managed startup updates

The managed Linux Podman installation checks for updates before normal service
starts, not on a periodic timer:

```text
pullboard.service requested
  → pullboard-update.service (host oneshot)
  → pull the candidate image and verify its signature if cosign is available
  → install its matching deployment and reload the user manager
  → pullboard.service starts the pinned image
```

The updater never starts or restarts PullBoard itself. Running it separately does
not interrupt an existing session. A normal service restart resets temporary
Test/Live overrides and discards unsaved dialogs, as before. Automatic crash
recovery must not be treated as a periodic update schedule.

## Bootstrap and trust

Existing users must run current setup once. An old container has no authority to
retrofit host deployment files. The launcher verifies and decompresses two
separate executables from the same release: the disposable wizard and
`pullboard-update`. Only the latter is installed permanently at
`~/.config/pullboard/pullboard-update`; the wizard is removed on exit.

The final installation review explicitly authorizes host maintenance. Initial
setup downloads retain their GitHub/HTTPS trust boundary: `SHA256SUMS` detects
corruption, not independent publisher authenticity.

**Cosign is optional on the host.** Setup has no cosign prerequisite or separate
probe, and does not install it. On each update, the updater looks for `cosign` on
its own `PATH`:

- If absent, updates rely on the fixed publisher registry over HTTPS with TLS
  verification and exact digest matching. The skipped signature check is logged.
- If present, verification of the exact digest must succeed using the GitHub
  Actions OIDC issuer and fixed publisher's `publish.yml` identity: version tags
  for Stable, `master` for Nightly.
- A broken/inaccessible verifier, execution error, invalid or missing signature,
  wrong identity/channel, or verification failure rejects the candidate before
  extracting deployment code. It never retries the candidate without verification.

CI still installs cosign automatically and signs published images; users do not
need to install it manually. This is opportunistic protection, not a mandatory
signature policy: removing cosign or changing the updater's `PATH` can disable
verification on subsequent checks. Digests ensure matching/content integrity,
not publisher authentication.

This trusts publisher code as your host user, not just inside a container. No
root privileges, daemon socket, session bus mount or application credentials are
passed into the extraction container. It runs only `/bin/cat` without networking
to read fixed asset paths. The installed updater validates and publishes files; it
does not execute the newly extracted executable during the update.
The host service does not set `NoNewPrivileges`: cold-start rootless Podman can
need its narrowly scoped setuid UID/GID mapping helpers. Application and
extraction containers still use `no-new-privileges` and drop capabilities.

The first managed startup needs a reachable release containing deployment
assets, and a valid signature when cosign is present. Images without deployment
assets cannot bootstrap this mechanism regardless of their signature.

## Matching generations

Stable/nightly select an update feed, not an independently moving runtime tag.
After validation the installed Quadlet contains an exact image reference:

```ini
Image=ghcr.io/pbrezina/pullboard@sha256:EXACT_VERIFIED_DIGEST
Pull=never
```

The updater pulls the image before publication. Template, protocol manifest,
startup helper and next updater all come from that captured image identity,
even if a channel tag moves during the operation.

Host port/channel are preserved. The updater never reads or rewrites application
YAML or credentials. Private `~/.config/pullboard/deployment.json` is deployment
bookkeeping, not another application configuration file.

The latest successful acceptance records `signature_verification` in deployment metadata:
`"verified"` or `"cosign_unavailable"`. `null` means pending or unknown older
metadata, never verified. Setup preserves this result when retaining a pinned
generation. Failed attempts and cached fallback retain the prior accepted
generation's result; the user service journal logs failed/skipped checks separately.
Cached fallback preserves the original acceptance policy: a previously accepted
cache may itself be unverified. Installing cosign does not retroactively certify it.

Helpers live in immutable content-addressed directories under
`~/.config/pullboard/deployments/`. Each Quadlet refers to its generation's helper.
Previous generations and images are not automatically pruned.
The accepted image's configuration creation time is recorded to reject
automatic timestamp regressions (or different images with an equal timestamp)
within a channel. This is an ordering check, not publisher authentication or
proof that a registry's moving channel pointer is the newest possible release.

## Validation and recovery

Updates require safe file ownership/paths/permissions, unchanged managed
baselines, an approved installed updater hash, a supported deployment protocol,
an unchanged startup dependency graph, loopback/container hardening, working
pasta/resolved prerequisites, and successful isolated Quadlet generation.

Custom base units/helpers and conflicting overrides are preserved rather than
merged. Unsupported capabilities or new dependencies require explicit setup;
the updater never provisions host packages. Setup and maintenance share the same
installation lock.

A private `deployment-pending.json` journal records old/new unit and metadata.
The Quadlet is replaced atomically, the user manager reloaded, and the generated
service's source and image checked. Failure restores the previous unit/state;
interrupted publication is recovered on the next attempt. Unrecognized concurrent
changes stop recovery and preserve the journal for inspection.

Unavailable, rejected or incompatible candidates may fall back only to a complete,
unchanged pinned deployment whose image remains cached. Without one, the updater
fails and prevents a mismatched application startup. Deleting old images/helpers
can remove this fallback. It does not undo Jira writes or prove source refresh
health. No upstream Jira/forge writes are performed by maintenance.

## Operation

```sh
systemctl --user status pullboard-update.service
journalctl --user -u pullboard-update.service -n 50
systemctl --user restart pullboard.service
```

To prepare an update without interrupting an existing session:

```sh
systemctl --user start pullboard-update.service
```

The running container can remain older than the installed deployment until its
next start. Updater success does not claim activation or HTTP/source readiness.
Disabling the oneshot alone does not remove the application's `Requires=`
dependency. Use a deliberate manual deployment if managed host updates are not
wanted. An installed verifier's failure never silently disables signature checks.

**Install only** registers the deployment without pulling images or starting
either service.

To refresh setup-managed Quadlet/bootstrap/updater files while preserving the
application YAML and its backup, rerun setup with `--update-deployment` or select
**Update deployment only**. Its **Update only** confirmation defaults to no
start/restart, keeps the installed port/channel and preserves matching pinned
generations. See the [setup instructions](setup.md#update-deployment-tooling-without-changing-configuration).
