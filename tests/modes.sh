#!/usr/bin/env bash
# Real traffic checks for the five individual policies, isolated test namespace.
# Fair Use is tested separately by fair-use.sh, both are invoked by final.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
backend=${1:-netlink}; classifier=${2:-flower}; chosen=${3:-all}; dir=${4:-both}
case "$backend" in netlink|tc) ;; *) exit 2;; esac
case "$classifier" in flower|ebpf) ;; *) exit 2;; esac
[[ "$backend $classifier" != 'tc ebpf' ]] || { echo 'eBPF requires netlink' >&2; exit 2; }
case "$chosen" in all|fixed|adaptive|congestion|hybrid|quota|quota_short|mixed) ;; *) echo 'invalid mode' >&2; exit 2;; esac
case "$dir" in both|upload|download) ;; *) echo 'invalid direction' >&2; exit 2;; esac
python3 -c 'from pathlib import Path; p=Path("tests/modes.py"); compile(p.read_bytes(),str(p),"exec")'
command -v docker >/dev/null
caps=(); [[ "$classifier" != ebpf ]] || caps+=(--cap-add BPF)
work=$(mktemp -d); suffix=$$; net="shape-modes-net-$suffix"; target="shape-modes-target-$suffix"; agent="shape-modes-agent-$suffix"; client="shape-modes-client-$suffix"
cleanup(){ local rc=$?; trap - EXIT; if ((rc)); then echo "FAIL: modes ($backend/$classifier)" >&2; docker logs "$agent" >&2 || true; docker logs "$client" >&2 || true; [[ ! -f "$work/server.log" ]] || cat "$work/server.log" >&2; docker exec "$agent" shape --status >&2 || true; docker exec "$agent" shape --users >&2 || true; fi; docker stop -t 15 "$agent" >/dev/null 2>&1 || true; docker rm -f "$client" "$agent" "$target" >/dev/null 2>&1 || true; docker network rm "$net" >/dev/null 2>&1 || true; rm -rf "$work"; exit "$rc"; }
trap cleanup EXIT
mkdir -p "$work/data"
cat > "$work/config.json" <<JSON
{"webhook_token":"synthetic-mode-test-token","inbound_tags":["FIXED","ADAPTIVE","CONGESTION","HYBRID","QUOTA","QUOTA_SHORT","BACKGROUND","FAIR"],"mode":"adaptive","max_limit":30,"speed_client":10,"speed_client_min":2,"shape":4,"ramp":4,"recovery":3,"recovery_ramp":2,"threshold":40,"idle_pct":20,"average_window":1,"congestion_threshold":80,"sample_interval":500,"batch_ms":10,"dry_run":false,"event_backend":"unix","unix_socket":"@shape","network_backend":"$backend","classifier_backend":"$classifier","persist_state":false,"reconcile_interval":5}
JSON
cat > "$work/profiles.json" <<'JSON'
{"inbounds":{"FIXED":{"mode":"fixed","speed_client":5},"ADAPTIVE":{"mode":"adaptive"},"CONGESTION":{"mode":"congestion"},"HYBRID":{"mode":"hybrid"},"QUOTA":{"mode":"quota","quota_mb":6,"quota_window":12,"quota_penalty":10},"QUOTA_SHORT":{"mode":"quota","quota_mb":1,"quota_window":30,"quota_penalty":15},"BACKGROUND":{"mode":"fixed","speed_client":30,"speed_client_min":16},"FAIR":{"mode":"fair_use"}}}
JSON
python3 tests/make-cache.py "$work/config.json" "$work/profiles.json" "$work/data/configuration.json"
docker build -f Dockerfile.agent -t shape:modes-test .
docker network create "$net" >/dev/null
docker run -d --name "$target" --network "$net" --network-alias target -v "$PWD/tests/modes.py:/test.py:ro" python:3.12-alpine sleep 3600 >/dev/null
docker run -d --name "$agent" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN "${caps[@]}" --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:modes-test >/dev/null
ok=false; for _ in $(seq 1 30); do if docker exec "$agent" shape health >/dev/null 2>&1; then ok=true; break; fi; sleep 1; done
[[ "$ok" == true ]]
modes=(fixed adaptive congestion hybrid quota quota_short mixed); [[ "$chosen" == all ]] || modes=("$chosen")
directions=(download upload); [[ "$dir" == both ]] || directions=("$dir")
for mode in "${modes[@]}"; do for direction in "${directions[@]}"; do
  echo "=== $backend/$classifier $mode $direction ==="
  docker exec "$target" python -u /test.py server "$mode" "$direction" > "$work/server.log" 2>&1 & server_pid=$!
  docker run -d --name "$client" --network "$net" -v "$PWD/tests/modes.py:/test.py:ro" python:3.12-alpine python -u /test.py client "$mode" "$direction" >/dev/null
  code=$(timeout 180s docker wait "$client"); docker logs "$client"; [[ "$code" == 0 ]]; wait "$server_pid"; cat "$work/server.log"; docker rm "$client" >/dev/null
  # Check that all classes have been cleaned up before the next case.
  ok=false; for _ in $(seq 1 30); do
    docker exec "$agent" shape --status > "$work/status.json"
    if python3 - "$work/status.json" "$backend" "$classifier" <<'PY'
import json,sys
x=json.load(open(sys.argv[1])); assert x['healthy'] and x['tc_errors']==0 and x['repair_errors']==0 and x['reconciles']==0 and x['queue_dropped']==0 and x['stats_errors']==0,x
assert x['network_backend']==('tc-batch' if sys.argv[2]=='tc' else 'netlink') and x['classifier_backend']==sys.argv[3],x
sys.exit(0 if x['users']==0 and x['flows']==0 else 1)
PY
    then ok=true; break; fi; sleep .5
  done
  [[ "$ok" == true ]]
  echo "PASS $mode/$direction cleanup"
done; done
docker logs "$agent"
echo "PASS modes $backend/$classifier"
