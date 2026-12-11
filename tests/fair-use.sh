#!/usr/bin/env bash
# Real traffic test, only isolated disposable containers. No published ports.
set -euo pipefail
cd "$(dirname "$0")/.."
# Validate the actual local Python source before Docker build or container startup.
command -v python3 >/dev/null || { echo 'python3 is required' >&2; exit 1; }
python3 - tests/fair-use.py <<'PY_CHECK'
import hashlib
import sys
from pathlib import Path
path = Path(sys.argv[1])
try:
    source = path.read_bytes()
    compile(source, str(path), 'exec')
except (OSError, SyntaxError) as exc:
    sys.exit(f'FAIL: {path}: {exc}. Replace the complete file from the release archive.')
print(f'PASS: {path} syntax (SHA256: {hashlib.sha256(source).hexdigest()})')
PY_CHECK
command -v docker >/dev/null || { echo 'docker is required' >&2; exit 1; }
backend=${1:-netlink}; classifier=${2:-flower}; direction=${3:-download}
case "$direction" in download|upload) ;; *) echo "direction must be download or upload" >&2; exit 2;; esac
case "$backend" in netlink|tc) ;; *) exit 2;; esac
case "$classifier" in flower|ebpf) ;; *) exit 2;; esac
if [[ "$backend" == tc && "$classifier" == ebpf ]]; then echo 'eBPF requires netlink' >&2; exit 2; fi
caps=(); if [[ "$classifier" == ebpf ]]; then caps+=(--cap-add BPF); fi
suffix=$$; net="shape-fair-net-$suffix"; target="shape-fair-target-$suffix"; sidecar="shape-fair-agent-$suffix"; client="shape-fair-client-$suffix"; work=$(mktemp -d)
cleanup(){
  local rc=$?
  trap - EXIT
  if (( rc != 0 )); then
    echo "FAIL: Fair Use test (exit $rc)" >&2
    for name in "$sidecar" "$client" "$target"; do
      echo "--- $name ---" >&2
      docker logs "$name" >&2 || true
    done
    for file in "$work/server.log" "$work/status.json" "$work/shape-up.txt" "$work/shape-down.txt" "$work"/sample-*.txt; do
      if [[ -f "$file" ]]; then echo "--- $(basename "$file") ---" >&2; cat "$file" >&2; fi
    done
  fi
  docker stop -t 15 "$sidecar" >/dev/null 2>&1 || true; docker rm -f "$client" "$sidecar" "$target" >/dev/null 2>&1 || true
  docker network rm "$net" >/dev/null 2>&1 || true
  rm -rf "$work"
  exit "$rc"
}
trap cleanup EXIT
mkdir -p "$work/data"
cat > "$work/config.json" <<JSON
{"webhook_token":"synthetic-fair-use-test-token","inbound_tags":["FAIR","FIXED"],"mode":"fair_use","max_limit":30,"speed_client":10,"speed_client_min":2,"event_backend":"unix","unix_socket":"@shape","dry_run":false,"network_backend":"$backend","classifier_backend":"$classifier","sample_interval":500,"batch_ms":50,"reconcile_interval":5,"persist_state":false}
JSON
printf '%s\n' '{"inbounds":{"FIXED":{"mode":"fixed","speed_client":5,"speed_client_min":2}}}' > "$work/profiles.json"
python3 tests/make-cache.py "$work/config.json" "$work/profiles.json" "$work/data/configuration.json"
docker build -f Dockerfile.agent -t shape:fair-use-test .
docker network create "$net" >/dev/null
docker run -d --name "$target" --network "$net" --network-alias target -v "$PWD/tests/fair-use.py:/test.py:ro" python:3.12-alpine sleep 240 >/dev/null
docker run -d --name "$sidecar" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN "${caps[@]}" --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:fair-use-test >/dev/null
ok=false; for _ in $(seq 1 30);do if docker exec "$sidecar" shape health >/dev/null 2>&1;then ok=true;break;fi;sleep 1;done
if [[ "$ok" != true ]]; then docker logs "$sidecar";exit 1;fi
docker exec "$target" python -u /test.py server "$direction" > "$work/server.log" 2>&1 &
server_pid=$!
docker run -d --name "$client" --network "$net" -v "$PWD/tests/fair-use.py:/test.py:ro" python:3.12-alpine python /test.py client "$direction" >/dev/null
# Wait for the shared phase clock selected after all webhooks are submitted.
start=''
for _ in $(seq 1 60); do
  start=$(sed -n 's/^FAIR_PHASE_START_UNIX=//p' "$work/server.log" | head -n 1)
  [[ -z "$start" ]] || break
  if ! kill -0 "$server_pid" 2>/dev/null; then break; fi
  sleep .5
done
[[ -n "$start" ]] || { echo 'No common traffic start from test server' >&2; exit 1; }
wait_phase(){ python3 - "$start" "$1" <<'PY_WAIT'
import math,sys,time
start,offset=map(float,sys.argv[1:]); delay=start+offset-time.time()
if not math.isfinite(delay) or delay>120: raise SystemExit('invalid traffic phase clock')
if delay>0: time.sleep(delay)
PY_WAIT
}
wait_phase 8
echo "Checking Agent status and HTB classes..."
docker exec "$sidecar" shape --status > "$work/status.json"
for d in shape-up shape-down; do
  # Debian Bookworm iproute2 6.1 does not support JSON for class show.
  docker exec "$sidecar" tc class show dev "$d" > "$work/$d.txt"
  python3 tests/fair-use.py classes "$work/$d.txt" "$d"
done
python3 - "$work/status.json" "$backend" "$classifier" <<'PY'
import json,sys
from pathlib import Path
raw=Path(sys.argv[1]).read_text()
try:
    x=json.loads(raw)
except json.JSONDecodeError as e:
    raise SystemExit(f'Invalid JSON from shape --status: {e}; output={raw[:1000]!r}')
assert x['users']==4 and x['flows']==5,x
assert x['healthy'] and x['tc_errors']==0 and x['repair_errors']==0 and x['reconciles']==0,x
assert x['network_backend']==('tc-batch' if sys.argv[2]=='tc' else 'netlink') and x['classifier_backend']==sys.argv[3],x
print('PASS: Agent status, four accounts and five connections')
PY
# Record class counters twice inside the contested phase, with the actual
# collection timestamps, to distinguish TCP payload imbalance from HTB service.
for offset in 12 30; do
  wait_phase "$offset"
  for d in shape-up shape-down; do
    {
      printf 'device=%s direction=%s phase_offset=%s collected_unix=%s\n' "$d" "$direction" "$offset" "$(date +%s.%N)"
      docker exec "$sidecar" tc -s -d class show dev "$d" || echo 'DIAGNOSTIC: class dump failed'
      docker exec "$sidecar" tc -s -d qdisc show dev "$d" || echo 'DIAGNOSTIC: qdisc dump failed'
      docker exec "$sidecar" tc -s -d filter show dev "$d" parent 1: || echo 'DIAGNOSTIC: filter dump failed'
    } > "$work/sample-$offset-$d.txt" 2>&1
  done
done
echo "Waiting for all three $direction traffic phases (including Fixed alone)..."
code=$(docker wait "$client")
docker logs "$client"
[[ "$code" == 0 ]]
wait "$server_pid"
cat "$work/server.log"
# Preserve the same counter samples on success in the caller's final test log.
for file in "$work"/sample-*.txt; do
  echo "--- $(basename "$file") ---"
  cat "$file"
done
docker logs "$sidecar"
