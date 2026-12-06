#!/usr/bin/env bash
# An update over a running app keeps its terminals (#595). CI's Windows job runs it
# (.github/workflows/ci.yml) with the build before the change under test (A) and the build of
# the change (B), each an NSIS installer:
#
#   scripts/upgrade-keeps-terminals.sh <a-setup.exe> <b-setup.exe> <b's mnemo-desktop-ptyd.exe>
#
# 1. Installs A, starts it, and has its terminal daemon run a shell with a `ping` started from
#    it (scripts/ptyd-client.mjs).
# 2. Runs B's installer over the running app, silently, the way an update does: the installer
#    stops `mnemo-desktop.exe`, and only that.
# 3. Checks that the same daemon, the shell and the ping still run.
# 4. Starts B with `MNEMO_DESKTOP_SMOKE=reattach` (src-tauri/src/upgrade_smoke.rs): B lists the
#    same terminal by its id, writes to it, and reads its answer.
#
# The apps run on a home of their own (`USERPROFILE`, `HOME`): the app dir, the daemon's socket
# and the MCP pipe are this check's, never those of a mnemo running on the machine. Only CI runs
# the installers: they install over `%LOCALAPPDATA%\mnemo`, which is the app a person uses.
set -euo pipefail

a_setup=$1
b_setup=$2
b_daemon=$3
here="$(cd "$(dirname "$0")" && pwd)"

home="$(mktemp -d "${RUNNER_TEMP:-/tmp}/upgrade-home.XXXXXX")"
export HOME="$home"
USERPROFILE="$(cygpath -w "$home")"
export USERPROFILE
dir="$(cygpath "$LOCALAPPDATA")/mnemo"
socket="$USERPROFILE\\.mnemo-desktop\\ptyd.sock"
state="$(cygpath -w "$home/terminal.json")"

client() { node "$here/ptyd-client.mjs" "$@"; }
running() { tasklist //FI "IMAGENAME eq mnemo-desktop.exe" //NH | grep -qi 'mnemo-desktop.exe'; }

finish() {
  local code=$?
  if [ "$code" != 0 ]; then
    for log in "$home/.mnemo-desktop/ptyd.log" "$home/.mnemo-desktop/app.log"; do
      [ -f "$log" ] && { echo "--- $log"; tail -n 50 "$log"; }
    done
  fi
  client stop "$socket" || true
  taskkill //F //IM mnemo-desktop.exe > /dev/null 2>&1 || true
  exit "$code"
}
trap finish EXIT

echo "== A: installed and started, with a terminal running"
"$a_setup" //S
"$dir/mnemo-desktop.exe" &
a=$!
# A starts its daemon as its page restores the workspace; the client waits for it to answer.
client open "$socket" "$state"
pane="$(node -e 'console.log(require(process.argv[1]).pane)' "$state")"
kill -0 "$a" || { echo "app A is no longer running before the update"; exit 1; }

echo "== B: installed over the running app, as an update"
"$b_setup" //S
wait "$a" || true
if running; then echo "the installer left a mnemo-desktop.exe running"; exit 1; fi
# The daemon B ships, byte for byte: the app's own exe is not, the bundler writes its bundle type
# into the copy it packs.
cmp "$dir/mnemo-desktop-ptyd.exe" "$b_daemon" || { echo "what is installed is not B"; exit 1; }
client check "$socket" "$state"

echo "== B: reattaches terminal $pane, writes to it and reads it"
MNEMO_DESKTOP_SMOKE=reattach MNEMO_DESKTOP_SMOKE_PANE="$pane" "$dir/mnemo-desktop.exe"
# B quit without ending what it found.
client check "$socket" "$state"
