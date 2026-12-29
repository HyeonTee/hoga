#!/bin/bash
# Registers the server check with launchd on macOS: every weekday at 09:10 (ADR-0020).
#
#   tools/server-check/install.sh [--kiwoom-tokens DIR]   register (again: register anew)
#   tools/server-check/install.sh --remove                unregister
#
# Before registering: put the paper keys in .env at the repository root, log in with
# `gh auth login`, and run `cargo build --release -p hoga-server-check`.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
agents="$HOME/Library/LaunchAgents"
name="hoga-server-check"
plist="$agents/$name.plist"
domain="gui/$(id -u)"

launchctl bootout "$domain/$name" 2>/dev/null || true
rm -f "$plist"
if [ "${1:-}" = "--remove" ]; then
  echo "unregistered"
  exit 0
fi

kiwoom_tokens=""
if [ "${1:-}" = "--kiwoom-tokens" ]; then
  kiwoom_tokens="$(cd "${2:?give the directory}" && pwd)"
fi

[ "$(date +%z)" = "+0900" ] || { echo "this machine's time zone is not Korean time" >&2; exit 1; }
[ -x "$root/target/release/hoga-server-check" ] || { echo "first run: cargo build --release -p hoga-server-check" >&2; exit 1; }
[ -f "$root/.env" ] || { echo "first put the paper keys in $root/.env" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "first run: gh auth login" >&2; exit 1; }

days=""
for day in 1 2 3 4 5; do
  days+="<dict><key>Weekday</key><integer>$day</integer><key>Hour</key><integer>9</integer><key>Minute</key><integer>10</integer></dict>"
done
environment=""
if [ -n "$kiwoom_tokens" ]; then
  environment="<key>EnvironmentVariables</key><dict><key>HOGA_CHECK_KIWOOM_TOKENS</key><string>$kiwoom_tokens</string></dict>"
fi
mkdir -p "$agents"
cat >"$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>$name</string>
<key>ProgramArguments</key><array><string>$root/tools/server-check/run.sh</string></array>
<key>StartCalendarInterval</key><array>$days</array>
$environment
</dict></plist>
PLIST
plutil -lint -s "$plist"
launchctl bootstrap "$domain" "$plist"
echo "registered: weekdays at 09:10. Logs are in ~/Library/Logs/hoga-server-check"
