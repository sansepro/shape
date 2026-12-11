#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
command -v docker >/dev/null
suffix=$$; target="shape-repair-target-$suffix"; sidecar="shape-repair-sidecar-$suffix"; work=$(mktemp -d)
cleanup(){ docker stop -t 15 "$sidecar" >/dev/null 2>&1 || true; docker rm -f "$sidecar" "$target" >/dev/null 2>&1 || true; rm -rf "$work"; }; trap cleanup EXIT
mkdir -p "$work/data" "$work/config"; printf '{}\n' > "$work/config/profiles.json"
docker build -f Dockerfile.agent -t shape:smoke .
docker run -d --name "$target" python:3.12-alpine sleep 180 >/dev/null
cat > "$work/config/config.json" <<JSON
{
  "webhook_token": "synthetic-smoke-token-not-production",
  "webhook_port": 19876,
  "event_backend": "unix",
  "unix_socket": "@shape",
  "inbound_tags": [
    "WEBSOCKET"
  ],
  "dry_run": false,
  "network_backend": "netlink",
  "classifier_backend": "flower",
  "reconcile_interval": 3,
  "persist_state": false
}
JSON
python3 tests/make-cache.py "$work/config/config.json" "$work/config/profiles.json" "$work/data/configuration.json"
docker run --rm -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:smoke check
docker run -d --name "$sidecar" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:smoke >/dev/null
ok=false; for _ in $(seq 1 30);do if docker exec "$sidecar" shape --health >/dev/null 2>&1;then ok=true;break;fi;sleep 1;done
if [[ "$ok" != true ]]; then docker logs "$sidecar";exit 1;fi
# Only the disposable IFB is affected, never the production interface.
docker exec "$sidecar" ip link del shape-down
sleep 8
docker exec "$sidecar" shape --status > "$work/status.json"
python3 - "$work/status.json" <<'PY'
import json,sys
x=json.load(open(sys.argv[1]));assert x['network_backend']=='netlink' and x['healthy'] and x['reconciles']>=1 and x['repair_errors']==0,x
print('PASS: deleted IFB recovered')
PY
docker exec "$sidecar" tc -s class show dev shape-down
# Check authenticated management endpoints through same namespace.
docker exec "$target" python -c 'import json,urllib.request,urllib.error; base="http://127.0.0.1:19876"; headers={"X-API-Key":"synthetic-smoke-token-not-production"}; get=lambda p: urllib.request.urlopen(urllib.request.Request(base+p,headers=headers)).read(); assert isinstance(json.loads(get("/api/history")),list); assert json.loads(get("/api/profiles"))=={"inbounds":{"WEBSOCKET":{}}}; assert b"shape_users" in get("/metrics"); assert json.loads(get("/api/status"))["revision"]==1; print("PASS: management endpoints")'
docker logs "$sidecar"
