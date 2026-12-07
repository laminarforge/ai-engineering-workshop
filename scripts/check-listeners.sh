#!/bin/sh
# Exercise the two listeners of an installed binary using a disposable calendar.
set -eu
umask 077
binary=${1:-operations-assistant}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/operations-listeners.XXXXXXXX")
pid=''
cleanup() {
    if [ -n "$pid" ]; then
        kill "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    fi
    rm -rf "$scratch"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
unset CALENDAR_URL CALENDAR_TOKEN TWILIO_AUTH_TOKEN
export CALENDAR_TOKEN_FILE="$scratch/calendar.key" TWILIO_AUTH_TOKEN_FILE="$scratch/voice.key"
openssl rand -hex 32 > "$CALENDAR_TOKEN_FILE"
openssl rand -hex 32 > "$TWILIO_AUTH_TOKEN_FILE"
{ printf 'Authorization: Bearer '; cat "$CALENDAR_TOKEN_FILE"; } > "$scratch/header"
"$binary" --db "$scratch/operator.sqlite" review >/dev/null
"$binary" --db "$scratch/operator.sqlite" export-calendar "$scratch/calendar.sqlite"
export LISTEN=127.0.0.1:0 CALENDAR_LISTEN=127.0.0.1:0 PUBLIC_URL=https://localhost
"$binary" --db "$scratch/calendar.sqlite" serve --isolated-store 2>"$scratch/service.log" &
pid=$!
tries=0
until jq -e 'select(.event == "listeners_bound")' "$scratch/service.log" | grep -q listeners_bound; do
    kill -0 "$pid" 2>/dev/null || { cat "$scratch/service.log" >&2; exit 1; }
    tries=$((tries+1))
    [ "$tries" -lt 50 ] || { echo 'Timed out waiting for listeners' >&2; exit 1; }
    sleep 0.1
done
voice=$(jq -er 'select(.event=="listeners_bound").voice' "$scratch/service.log")
calendar=$(jq -er 'select(.event=="listeners_bound").calendar' "$scratch/service.log")
status() {
    curl --disable --noproxy '*' --silent --show-error --max-time 5 --output "$scratch/body" --write-out '%{http_code}' "$@"
}
check_status() {
    expected=$1
    shift
    actual=$(status "$@")
    [ "$actual" = "$expected" ] || { echo "Expected HTTP $expected, received $actual" >&2; exit 1; }
}
check_status 403 --data '' "http://$voice/voice"
echo 'Voice listener: unsigned webhook rejected (403)'
check_status 404 "http://$voice/calendar/slots"
echo 'Voice listener: calendar route absent (404)'
check_status 401 "http://$calendar/calendar/slots"
echo 'Calendar listener: bearer required (401)'
check_status 200 --header "@$scratch/header" "http://$calendar/calendar/slots"
jq -e '. == []' "$scratch/body" >/dev/null
echo 'Authenticated calendar: empty slot list (200)'
