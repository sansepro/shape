#!/usr/bin/env bash
# Real traffic test; creates isolated disposable network/containers; no published ports.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v docker >/dev/null
backend=${1:-netlink}
classifier=${2:-flower}
case "$backend" in netlink|tc) ;; *) echo 'test backend must be netlink or tc' >&2; exit 2;; esac
case "$classifier" in flower|ebpf) ;; *) echo 'test classifier must be flower or ebpf' >&2; exit 2;; esac
caps=(); if [[ "$classifier" == ebpf ]]; then caps+=(--cap-add BPF); fi

suffix="$$"
net="shape-smoke-$suffix"; target="shape-smoke-target-$suffix"; sidecar="shape-smoke-sidecar-$suffix"; client="shape-smoke-client-$suffix"
work=$(mktemp -d)
cleanup(){ docker stop -t 15 "$sidecar" >/dev/null 2>&1 || true; docker rm -f "$client" "$sidecar" "$target" >/dev/null 2>&1 || true; docker network rm "$net" >/dev/null 2>&1 || true; rm -rf "$work"; }
trap cleanup EXIT
mkdir -p "$work/data" "$work/config"
printf '%s\n' '{"inbounds":{"WS_ADAPT":{"mode":"adaptive","shape":4,"ramp":4,"average_window":2},"WS_FIXED":{"mode":"fixed","speed_client":5}}}' > "$work/config/profiles.json"
docker build -f Dockerfile.agent -t shape:smoke .
docker network create "$net" >/dev/null
docker run -d --name "$target" --network "$net" --network-alias shape-smoke-target -v "$PWD/tests/smoke.py:/smoke.py:ro" python:3.12-alpine sleep 2147483647 >/dev/null
# Keep the owner of the network namespace alive until Agent has stopped.
docker exec -d "$target" python /smoke.py server
cat > "$work/config/config.json" <<JSON
{
  "webhook_token": "synthetic-smoke-token-not-production",
  "event_backend": "unix",
  "unix_socket": "@shape",
  "inbound_tags": [
    "WS_ADAPT",
    "WS_FIXED"
  ],
  "dry_run": false,
  "network_backend": "$backend",
  "classifier_backend": "$classifier",
  "reconcile_interval": 5,
  "max_limit": 30,
  "speed_client": 10,
  "speed_client_min": 2,
  "threshold": 60,
  "sample_interval": 500,
  "batch_ms": 10,
  "persist_state": false
}
JSON
python3 tests/make-cache.py "$work/config/config.json" "$work/config/profiles.json" "$work/data/configuration.json"
docker run -d --name "$sidecar" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN "${caps[@]}" --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:smoke >/dev/null
ok=false
for _ in $(seq 1 30);do if docker exec "$sidecar" shape --health >/dev/null 2>&1;then ok=true;break;fi;sleep 1;done
if [[ "$ok" != true ]]; then docker logs "$sidecar";exit 1;fi
docker run -d --name "$client" --network "$net" -v "$PWD/tests/smoke.py:/smoke.py:ro" python:3.12-alpine python /smoke.py client >/dev/null
sleep 14
docker exec "$sidecar" shape --status > "$work/status.json"
python3 - "$work/status.json" "$backend" "$classifier" <<'PYTEST'
import json,sys
x=json.load(open(sys.argv[1])); assert x['network_backend']==('tc-batch' if sys.argv[2]=='tc' else 'netlink'),x
assert x['classifier_backend']==sys.argv[3] and x['healthy'],x
assert x['event_backend']=='unix' and x['unix_socket']=='@shape',x
assert x['repair_errors']==0 and x['tc_errors']==0 and x['reconciles']==0,x
print('PASS: selected backend, no errors or unsolicited repairs')
PYTEST
docker exec "$sidecar" shape --users > "$work/users.json"
python3 - "$work/users.json" <<'PY'
import json,sys
x=json.load(open(sys.argv[1]));u={a['inbound']:a for a in x['accounts']}
assert x['total']==2, x
assert u['WS_ADAPT']['down']['mode']=='Limited', u
assert u['WS_ADAPT']['down']['ceil']==2000, u
assert u['WS_FIXED']['down']['ceil']==5000, u
assert u['WS_ADAPT']['class']!=u['WS_FIXED']['class'], u
print('PASS: one account, two independent inbound profiles; adaptive/fixed ceilings verified')
PY
code=$(docker wait "$client"); docker logs "$client"; [[ "$code" == 0 ]]
docker stop -t 30 "$sidecar" >/dev/null
docker logs "$sidecar" > "$work/agent.log" 2>&1; cat "$work/agent.log"
[[ $(docker inspect -f '{{.State.ExitCode}}' "$sidecar") == 0 ]]
[[ $(docker inspect -f '{{.State.Running}}' "$target") == true ]]
if grep -E 'TC update failed|cleanup failed|reconciliation failed' "$work/agent.log"; then exit 1; fi
echo 'PASS: graceful Agent shutdown while target namespace is alive' 
