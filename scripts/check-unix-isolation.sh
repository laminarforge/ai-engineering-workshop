#!/bin/sh
# Run as the operator. The alternate identity must already exist.
set -eu
umask 077
binary=${1:?supply the path to the compiled operations-assistant}
service_user=${2:?supply a different unprivileged service account}
service_uid=$(sudo -n -u "$service_user" -- id -u)
[ "$service_uid" != 0 ] && [ "$service_uid" != "$(id -u)" ] || {
    echo 'Two distinct identities and a non-root service are required.' >&2; exit 1;
}
# SQLite NOFOLLOW also rejects symlinks in the temp path on some platforms.
parent=$(cd -P "${TMPDIR:-/tmp}" && pwd -P)
base=$(mktemp -d "$parent/operations-identity.XXXXXXXX")
trap 'rm -rf "$base"' EXIT
trap 'exit 1' HUP INT TERM
chmod 0711 "$base"
cp "$binary" "$base/operations-assistant"
chmod 0755 "$base/operations-assistant"
mkdir "$base/operator"
cd /
"$base/operations-assistant" --db "$base/operator/state.sqlite" review >/dev/null
# Positive control: the second user can actually execute this same binary.
sudo -n -u "$service_user" -- "$base/operations-assistant" --db :memory: review >/dev/null
# The operator owns the diagnostic files and opens the redirections intentionally.
# shellcheck disable=SC2024
if sudo -n -u "$service_user" -- "$base/operations-assistant" \
    --db "$base/operator/state.sqlite" review >"$base/output" 2>"$base/error"; then
    echo 'FAIL: service identity opened operator state' >&2; exit 1
fi
grep -qi 'unable to open database' "$base/error" || {
    echo 'Unexpected error; the denial is inconclusive.' >&2; exit 1;
}
echo 'PASS: operator opened its store; service ran the same binary and was denied that store.'
