#!/bin/bash
# Soak test of costosd (ARCHITECTURE 8.5): the simulator at full speed
# through simulated months, with a stop and restart in between, while
# monitor.py samples the daemon's memory, threads, open files and state
# files every 2 s and polls the web pages every second.
#
#   tools/soak/run.sh NAME METRICS_URL BUFFER_MB PORT ["FIRST_DAY DAYS" ...]
#
#   NAME        a label: files go to soak-out/NAME-*.{log,csv,web}
#   METRICS_URL where to push: a stand-in that accepts everything
#               (python3 tools/soak/fakevm.py 18428 → http://127.0.0.1:18428),
#               or an address nobody listens on (http://127.0.0.1:1) to fill
#               the buffer
#   BUFFER_MB   the metrics buffer's limit (Settings → Installation)
#   PORT        the web interface's port
#   halves      each "FIRST_DAY DAYS" is one run of costosd on the same state
#               directory (default: "1 182" "183 183", a year with a restart)
#
# Build first: cargo build --release -p costosd. The state directory is
# /tmp/soak-NAME (wiped at the start). A year takes about 10-15 minutes.
set -u
NAME=$1; URL=$2; BUF=$3; PORT=$4
shift 4
HALVES=("$@")
[ ${#HALVES[@]} -eq 0 ] && HALVES=("1 182" "183 183")
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
D=${COSTOSD:-$ROOT/target/release/costosd}
OUT=$ROOT/soak-out
S=/tmp/soak-$NAME
mkdir -p "$OUT"; rm -rf "$S"
# A first second makes the state directory with the reference settings;
# then the web port, the metrics address and the buffer are set in it.
"$D" --state-dir "$S" --sim --seconds 1 --no-watchdog-test >/dev/null 2>&1
python3 - "$S" "$URL" "$BUF" "$PORT" <<'PY'
import json, sys, glob
s, url, buf, port = sys.argv[1:]
p = sorted(glob.glob(s + '/settings/rev-*.json'))[-1]
d = json.load(open(p)); i = d.get('settings', d)['installation']
i['web'] = '127.0.0.1:' + port; i['metrics']['url'] = url; i['metrics']['buffer_mb'] = int(buf)
json.dump(d, open(p, 'w'), indent=2)
PY
for half in "${HALVES[@]}"; do
  set -- $half
  "$D" --state-dir "$S" --sim --day-of-year "$1" --days "$2" --speed 0 \
    --status-every 86400 --no-watchdog-test > "$OUT/$NAME-$1.log" 2>&1 &
  P=$!
  python3 "$HERE/monitor.py" $P "$S" "$PORT" "$OUT/$NAME-$1.csv" > "$OUT/$NAME-$1.web" 2>&1
  wait $P; echo "$NAME from day $1: exit $?"
done
ls -la "$S"
