#!/bin/sh
# Host startup tooling only. Candidate paths are fixed by the supplied Quadlet.
# Copy public trust certificates, never private keys or application credentials.
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

[ "$#" -ge 2 ] || fail 'Usage: prepare-ca-bundle.sh DESTINATION_DIRECTORY BUNDLE...'
destination=$1
shift

bundle=
for candidate do
    if [ -f "$candidate" ] && [ -r "$candidate" ] && [ -s "$candidate" ]; then
        bundle=$candidate
        break
    fi
done
[ -n "$bundle" ] || fail 'No readable, nonempty system CA bundle found; install/update the host ca-certificates package.'

# Do not follow a user-provided CA directory or output-file symlink. The system
# bundle itself may be a normal distribution-managed symlink.
[ ! -L "$destination" ] || fail 'The PullBoard CA directory must not be a symbolic link.'
(umask 077; mkdir -p -- "$destination") || fail 'Could not create the PullBoard CA directory.'
chmod 0700 "$destination" || fail 'Could not secure the PullBoard CA directory.'
target=$destination/ca-certificates.crt
[ ! -L "$target" ] || fail 'The PullBoard CA bundle must not be a symbolic link.'
if [ -e "$target" ] && [ ! -f "$target" ]; then
    fail 'The PullBoard CA bundle must be a regular file.'
fi

# Replace atomically: a failed copy must stop startup, not expose partial trust
# data or silently start the container with an older copy.
staging=$(mktemp "$destination/.ca-certificates.XXXXXX") || fail 'Could not stage the PullBoard CA bundle.'
trap 'rm -f -- "$staging"' 0
trap 'exit 1' 1 2 15
cat -- "$bundle" > "$staging" || fail 'Could not copy the system CA bundle; container startup stopped.'
[ -s "$staging" ] || fail 'The copied system CA bundle is empty; container startup stopped.'
chmod 0644 "$staging" || fail 'Could not set the PullBoard CA bundle permissions.'
mv -fT -- "$staging" "$target" || fail 'Could not publish the PullBoard CA bundle; container startup stopped.'
