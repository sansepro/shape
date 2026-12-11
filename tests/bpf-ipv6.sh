#!/usr/bin/env bash
# IPv6 must really work on this host: fail, not silently skip, if unavailable.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v docker >/dev/null
command -v timeout >/dev/null
suffix="$$-$RANDOM"; net="shape-bpf6-net-$suffix"; target="shape-bpf6-target-$suffix"; agent="shape-bpf6-agent-$suffix"; client="shape-bpf6-client-$suffix"
work=$(mktemp -d); server_pid=''; image=shape:maintenance
cleanup(){
  local rc=$?; trap - EXIT INT TERM
  if ((rc)); then echo 'FAIL: IPv6 BPF regression' >&2; cat "$work/server.log" >&2 || true; docker logs "$agent" >&2 || true; docker logs "$client" >&2 || true; fi
  docker stop -t 15 "$agent" >/dev/null 2>&1 || true
  docker rm -f "$agent" "$client" "$target" >/dev/null 2>&1 || true
  if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true; fi
  docker network rm "$net" >/dev/null 2>&1 || true; rm -rf "$work"; exit "$rc"
}
trap cleanup EXIT; trap 'exit 130' INT; trap 'exit 143' TERM
mkdir "$work/data"
cat > "$work/config.json" <<'JSON'
{"webhook_token":"synthetic-bpf-ipv6-token-not-production","webhook_port":19876,"inbound_tags":["IPV6"],"mode":"fixed","max_limit":100,"speed_client":5,"speed_client_min":1,"event_backend":"unix","unix_socket":"@shape","dry_run":false,"network_backend":"netlink","classifier_backend":"ebpf","sample_interval":500,"reconcile_interval":3,"persist_state":false}
JSON
printf '{}\n' > "$work/profiles.json"
python3 tests/make-cache.py "$work/config.json" "$work/profiles.json" "$work/data/configuration.json"
chmod 0777 "$work/data"; chmod 0644 "$work/data/configuration.json"
docker build -f Dockerfile.agent -t "$image" .
# Unique ULA prefix; no production namespace and no published ports.
subnet=$(printf 'fd42:7368:%x:%x::/64' "$(( $$ % 65536 ))" "$RANDOM")
docker network create --internal --ipv6 --subnet "$subnet" "$net" >/dev/null
docker run -d --name "$target" --network "$net" --network-alias target -v "$PWD/tests/bpf-ipv6.py:/test.py:ro" python:3.12-alpine sleep 2147483647 >/dev/null
docker run -d --name "$agent" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN --cap-add BPF --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 "$image" >/dev/null
ok=false; for _ in $(seq 1 30); do if docker exec "$agent" shape health >/dev/null 2>&1; then ok=true; break; fi; sleep 1; done
[[ "$ok" == true ]]
timeout 120 docker exec "$target" python -u /test.py server > "$work/server.log" 2>&1 & server_pid=$!
for _ in $(seq 1 100); do if grep -q '^READY$' "$work/server.log"; then break; fi; kill -0 "$server_pid"; sleep .1; done
grep -q '^READY$' "$work/server.log"
docker run -d --name "$client" --network "$net" --cap-drop ALL --security-opt no-new-privileges:true -v "$PWD/tests/bpf-ipv6.py:/test.py:ro" python:3.12-alpine python -u /test.py client >/dev/null
code=$(timeout 120 docker wait "$client"); docker logs "$client"; [[ "$code" == 0 ]]
wait "$server_pid"; server_pid=''; cat "$work/server.log"
docker stop -t 30 "$agent" >/dev/null
[[ $(docker inspect -f '{{.State.ExitCode}}' "$agent") == 0 ]]
[[ $(docker inspect -f '{{.State.Running}}' "$target") == true ]]
docker logs "$agent" > "$work/agent.log" 2>&1; cat "$work/agent.log"
if grep -E 'TC update failed|cleanup failed|reconciliation failed' "$work/agent.log"; then exit 1; fi
# Owned IFBs must be gone while the target network namespace still exists.
docker run --rm --network "container:$target" --cap-drop ALL --entrypoint ip "$image" -j link show > "$work/links.json"
python3 - "$work/links.json" <<'PYTEST'
import json,sys
names={x['ifname'] for x in json.load(open(sys.argv[1]))}
assert 'lo' in names and 'eth0' in names, names
assert not names.intersection({'shape-up','shape-down'}), names
PYTEST
echo 'PASS: IPv6 upload/download, verified BPF keys and clean shutdown'
