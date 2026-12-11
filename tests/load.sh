#!/usr/bin/env bash
# Real TCP connection churn benchmark. Never run against production namespaces.
set -euo pipefail
cd "$(dirname "$0")/.."
backend=${1:-netlink}; classifier=${2:-flower}; accounts=${3:-100}; per=${4:-10}
workers=${LOAD_WORKERS:-32}; limit=${LOAD_TIMEOUT:-300}; rounds=${LOAD_ROUNDS:-2}
case "$backend:$classifier" in netlink:flower|tc:flower|netlink:ebpf) ;; *) echo 'Supported: netlink flower, tc flower, netlink ebpf' >&2; exit 2;; esac
command -v python3 >/dev/null
python3 - "$accounts" "$per" "$workers" "$limit" "$rounds" <<'PY'
import sys
from pathlib import Path
try:
    assert all(v.isascii() and v.isdecimal() for v in sys.argv[1:]); a,p,w,t,r=map(int,sys.argv[1:]); assert 1<=a<=3000 and 1<=p and a*p<=60000 and 1<=w<=128 and 30<=t<=3600 and 1<=r<=5
    for name in ('load.py','make-cache.py'):
        f=Path('tests')/name; compile(f.read_bytes(),str(f),'exec')
except (ValueError, AssertionError, OSError, SyntaxError) as e:
    sys.exit(f'Invalid arguments or Python source: {e}. Usage: tests/load.sh netlink flower 100 10; LOAD_WORKERS=1..128 LOAD_TIMEOUT=30..3600 LOAD_ROUNDS=1..5')
print('PASS: Python source and benchmark arguments')
PY
command -v docker >/dev/null || { echo 'docker is required' >&2; exit 1; }
command -v timeout >/dev/null || { echo 'GNU timeout is required' >&2; exit 1; }
# Normalize validated integers (no shell octal interpretation).
accounts=$((10#$accounts)); per=$((10#$per)); workers=$((10#$workers)); limit=$((10#$limit)); rounds=$((10#$rounds))
suffix="$$-$RANDOM"; net="shape-load-net-$suffix"; target="shape-load-target-$suffix"; agent="shape-load-agent-$suffix"; client="shape-load-client-$suffix"
image=shape:load-test; python_image=python:3.12-alpine
work=$(mktemp -d); out=$(mktemp -d "$PWD/load-results-XXXXXX"); server_pid=''
cleanup(){
  local rc=$?; trap - EXIT INT TERM
  docker logs "$agent" > "$out/agent.log" 2>&1 || true
  docker logs "$client" > "$out/client-last.log" 2>&1 || true
  if ((rc != 0)); then echo "FAIL: load test (exit $rc); reports: $out" >&2; tail -n 12 "$out/agent.log" >&2 || true; fi
  docker stop -t 15 "$agent" >/dev/null 2>&1 || true; docker rm -f "$client" "$agent" "$target" >/dev/null 2>&1 || true
  if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true; fi
  docker network rm "$net" >/dev/null 2>&1 || true
  rm -rf "$work"
  echo "Reports: $out"
  exit "$rc"
}
trap cleanup EXIT; trap 'exit 130' INT; trap 'exit 143' TERM
mkdir "$work/data"
cat > "$work/config.json" <<JSON
{"webhook_token":"synthetic-shape-load-test-token","inbound_tags":["FAIR"],"mode":"fair_use","max_limit":1000,"event_backend":"unix","unix_socket":"@shape","dry_run":false,"network_backend":"$backend","classifier_backend":"$classifier","persist_state":false,"metrics":true}
JSON
printf '{}\n' > "$work/profiles.json"
python3 tests/make-cache.py "$work/config.json" "$work/profiles.json" "$work/data/configuration.json"
# Only synthetic credentials in this private temporary parent. A root Agent
# with dropped capabilities must still read/write the bind mount for non-root Docker users.
chmod 0777 "$work/data"; chmod 0644 "$work/data/configuration.json"
# Defaults intentionally unchanged: queue=8192, max_flows=65536, batch_ms=100,
# sample=2000ms, reconcile=30s. Changing these would invalidate the baseline.
docker build -f Dockerfile.agent -t "$image" .
docker network create --internal "$net" >/dev/null
caps=(); [[ "$classifier" != ebpf ]] || caps+=(--cap-add BPF)
docker run -d --name "$target" --network "$net" --network-alias target --user "$(id -u):$(id -g)" --cap-drop ALL --security-opt no-new-privileges:true --ulimit nofile=131072:131072 -v "$PWD/tests/load.py:/test.py:ro" -v "$out:/reports" "$python_image" sleep 2147483647 >/dev/null
docker run -d --name "$agent" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN "${caps[@]}" --security-opt no-new-privileges:true --read-only --ulimit nofile=131072:131072 -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 "$image" >/dev/null
ok=false; for _ in $(seq 1 30); do if docker exec "$agent" shape health >/dev/null 2>&1; then ok=true; break; fi; sleep 1; done
[[ "$ok" == true ]] || { echo 'Agent not healthy' >&2; exit 1; }
# Save raw kernel statistics. cgroup memory.stat may not be available on cgroup v1;
# host-wide slab figures are diagnostic only, never attributed entirely to Agent.
snapshot(){
  local dir=$1 phase=$2 expected=$3 rc=0
  for d in shape-up shape-down; do
    timeout 60 docker exec "$agent" tc class show dev "$d" > "$dir/$phase-$d.classes.txt" || rc=1
    python3 tests/load.py classes "$dir/$phase-$d.classes.txt" "$expected" || rc=1
    timeout 60 docker exec "$agent" tc -s qdisc show dev "$d" > "$dir/$phase-$d.qdisc.txt" || rc=1
    if [[ "$classifier" == flower ]]; then
      timeout 60 docker exec "$agent" tc -j filter show dev "$d" parent 1: > "$dir/$phase-$d.filters.json" || rc=1
    fi
  done
  if [[ "$classifier" == flower ]]; then
    if [[ "$phase" != before ]]; then
      for hook in ingress egress; do
        timeout 60 docker exec "$agent" tc -j filter show dev eth0 "$hook" > "$dir/$phase-eth0-$hook.filters.json" || rc=1
      done
    fi
    python3 - "$dir" "$phase" "$expected" "$((accounts*per))" <<'PY' || rc=1
import json,sys
from pathlib import Path
root,phase,expected,total=sys.argv[1:]; want=int(total) if int(expected) else 0
for p in Path(root).glob(f'{phase}-*.filters.json'):
    rows=json.loads(p.read_text()); handles=set()
    for r in rows:
        if r.get('kind')!='flower': continue
        h=r.get('options',{}).get('handle',r.get('handle'))
        if h is None: continue # tc also prints header-only entries
        h=int(str(h),16) if isinstance(h,str) else int(h)
        if h: handles.add((r.get('protocol'),r.get('pref'),h))
    if len(handles)!=want: sys.exit(f'{p.name}: {len(handles)} flower rules, expected {want}')
    print(f'PASS: {p.name}: {len(handles)} flower rules')
PY
  fi
  timeout 10 docker exec "$agent" cat /sys/fs/cgroup/memory.stat > "$dir/$phase-cgroup-memory.txt" 2>&1 || true
  timeout 10 docker exec "$agent" cat /proc/meminfo > "$dir/$phase-host-memory.txt" 2>&1 || true
  return "$rc"
}
failed=0
for ((round=1;round<=rounds;round++)); do
  dir="$out/round-$round"; mkdir "$dir"; rel="/reports/round-$round"
  echo "Round $round/$rounds: $accounts accounts x $per connections; concurrency $workers; $backend/$classifier"
  snapshot "$dir" before 0
  timeout "$((limit*3+600))" docker exec "$target" python -u /test.py server "$accounts" "$per" "$workers" "$limit" "$rel" "$backend" "$classifier" > "$dir/server.log" 2>&1 & server_pid=$!
  docker run -d --name "$client" --network "$net" --user "$(id -u):$(id -g)" --cap-drop ALL --security-opt no-new-privileges:true --ulimit nofile=131072:131072 -v "$PWD/tests/load.py:/test.py:ro" -v "$out:/reports" "$python_image" python -u /test.py client "$accounts" "$per" "$workers" "$limit" "$rel" "$backend" "$classifier" >/dev/null
  deadline=$((SECONDS+limit+150))
  while [[ ! -f "$dir/active.json" ]]; do
    if ! kill -0 "$server_pid" 2>/dev/null || [[ $(docker inspect -f '{{.State.Running}}' "$client") != true ]] || ((SECONDS>=deadline)); then
      cat "$dir/server.log" >&2; docker logs "$client" >&2; echo 'No active benchmark snapshot' >&2; exit 1
    fi
    sleep 1
  done
  snapshot "$dir" active "$accounts" || failed=1
  touch "$dir/release"
  if ! wait "$server_pid"; then failed=1; fi; server_pid=''
  code=$(timeout 30 docker wait "$client") || code=1
  docker logs "$client" > "$dir/client.log" 2>&1
  docker rm "$client" >/dev/null
  [[ "$code" == 0 ]] || failed=1
  snapshot "$dir" after 0 || failed=1
  cat "$dir/server.log"
  if [[ -f "$dir/result.json" ]]; then
    python3 - "$dir/result.json" <<'PY'
import json,sys
r=json.load(open(sys.argv[1])); print(json.dumps({k:r.get(k) for k in ('webhook_responses','webhook_latency','classification_observed_seconds','mapped_per_second','classification_histogram','cleanup_seconds','sampled_peaks','counter_delta','status_poll_errors','batch_operations','queue_high_water','active_verified','clean_verified','active_audit_seconds','clean_audit_seconds','active_audit_kernel_ms','clean_audit_kernel_ms','destroy_notifications')},indent=2))
PY
  else failed=1; fi
  ((failed==0)) || exit 1
done
echo 'PASS: connection classification, class cleanup and reconnect rounds'
