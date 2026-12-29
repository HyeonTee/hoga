#!/bin/bash
# Runs the server check for both brokers and keeps one GitHub issue per broker in step with
# the result (ADR-0020). launchd calls this every weekday morning; see install.sh.
#
# A failed check is run once more two minutes later, and reported only if it fails again.
# A report holds check names and error messages only, never anything about the account.
#
#   HOGA_CHECK_KIS_TOKENS     directory of the KIS token (default: .hoga in the repository)
#   HOGA_CHECK_KIWOOM_TOKENS  directory of the Kiwoom token (default: the same). When another
#                             program uses the same Kiwoom key on this machine, give its
#                             directory: a key has one valid token at a time.
set -u
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root" || exit 1
check="$root/target/release/hoga-server-check"
logs="$HOME/Library/Logs/hoga-server-check"
mkdir -p "$logs"
log="$logs/$(date +%F).log"
label="server-check"

say() { echo "$(date '+%F %T') $*" >>"$log"; }
notify() {
  /usr/bin/osascript -e "display notification \"$1\" with title \"hoga server check\"" 2>/dev/null
}

# The check expects trades to arrive, so it runs only while the regular session is open.
# launchd starts a missed job when the machine wakes, which may be at night.
now="$(TZ=Asia/Seoul date +%H%M)"
day="$(TZ=Asia/Seoul date +%u)"
if [ "$day" -gt 5 ] || [ "$now" -lt 0905 ] || [ "$now" -gt 1520 ]; then
  say "skipped: outside the regular session"
  exit 0
fi
[ -x "$check" ] || { say "missing $check: run cargo build --release -p hoga-server-check"; notify "not built"; exit 1; }
[ -f .env ] || { say "missing .env"; notify "no .env"; exit 1; }
set -a
# shellcheck disable=SC1091
. ./.env
set +a

# Prints the number of the open issue with this exact title, if there is one.
open_issue() {
  gh issue list --label "$label" --state open --limit 100 --json number,title \
    --jq "map(select(.title == \"$1\")) | .[0].number // empty"
}

run() { # key name tokens
  local key="$1" name="$2" tokens="$3" report status title number body
  title="Server check: the paper server of $name failed a check"
  report="$(/usr/bin/caffeinate -i "$check" "$key" "$tokens" 2>&1)"
  status=$?
  if [ "$status" -ne 0 ]; then
    say "$key failed (exit $status); trying once more in two minutes"
    sleep 120
    report="$(/usr/bin/caffeinate -i "$check" "$key" "$tokens" 2>&1)"
    status=$?
  fi
  say "$key exit $status"
  echo "$report" >>"$log"

  if ! number="$(open_issue "$title")"; then
    say "$key: cannot reach GitHub; no issue was written"
    [ "$status" -eq 0 ] || notify "$name failed, and GitHub could not be reached"
    return
  fi
  if [ "$status" -eq 0 ]; then
    if [ -n "$number" ]; then
      gh issue close "$number" --comment "Every check passed on $(date +%F)." >>"$log" 2>&1
      say "$key: closed issue $number"
    fi
    return
  fi
  body="$(printf '%s\n\n%s\n\n%s\n' \
    "The server check of $name failed on $(date '+%F %H:%M') KST, twice in a row." \
    "$report" \
    "The check sends queries to the paper trading server through hoga and listens to realtime data (ADR-0020). A failure means the server changed, the server is down, or the key or the machine running the check has a problem. Run \`tools/server-check/run.sh\` again, find which, and fix hoga and \`docs/brokers/\` if the server changed. This issue is closed by the next run that passes.")"
  if [ -n "$number" ]; then
    gh issue comment "$number" --body "$body" >>"$log" 2>&1 && say "$key: commented on issue $number"
  else
    gh issue create --title "$title" --label "$label" --body "$body" >>"$log" 2>&1 && say "$key: opened an issue"
  fi
  notify "$name failed"
}

run kis "Korea Investment & Securities" "${HOGA_CHECK_KIS_TOKENS:-$root/.hoga}"
run kiwoom "Kiwoom Securities" "${HOGA_CHECK_KIWOOM_TOKENS:-$root/.hoga}"
