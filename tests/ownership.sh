#!/usr/bin/env bash
# Regression test: foreign same-priority flower filter survives both shutdown
# and crash recovery. Operates only inside a disposable Docker network.
set -euo pipefail
cd "$(dirname "$0")/.."
backend=${QOS_TEST_BACKEND:-netlink}
[[ "$backend" == netlink || "$backend" == tc ]]
suffix=$$; net="shape-own-net-$suffix"; target="shape-own-target-$suffix"; sidecar="shape-own-sidecar-$suffix"; client="shape-own-client-$suffix"; work=$(mktemp -d)
cleanup(){ docker stop -t 15 "$sidecar" >/dev/null 2>&1 || true; docker rm -f "$sidecar" "$client" "$target" >/dev/null 2>&1 || true; docker network rm "$net" >/dev/null 2>&1 || true; rm -rf "$work"; }; trap cleanup EXIT
mkdir -p "$work/data" "$work/config"
cat > "$work/config/config.json" <<JSON
{"webhook_token":"synthetic-ownership-token-not-production","event_backend":"unix","unix_socket":"@shape","inbound_tags":["DEFAULT"],"dry_run":false,"network_backend":"$backend","classifier_backend":"flower","reconcile_interval":0,"persist_state":false}
JSON
python3 tests/make-cache.py "$work/config/config.json" "$work/config/profiles.json" "$work/data/configuration.json"
# Two passes: clean shutdown and abrupt termination followed by journal recovery.
docker build -f Dockerfile.agent -t shape:ownership .
docker network create "$net" >/dev/null
start_shape(){ docker run -d --name "$sidecar" --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN --security-opt no-new-privileges:true --read-only -v "$work/data:/data" -e SHAPE_CONTROLLER_URL=https://127.0.0.1:1 shape:ownership >/dev/null; for _ in $(seq 1 30);do if docker exec "$sidecar" shape health >/dev/null 2>&1;then return;fi;sleep 1;done;docker logs "$sidecar";return 1; }
inspect(){ docker run --rm --network "container:$target" --cap-drop ALL --cap-add NET_ADMIN --entrypoint tc shape:ownership -j filter show dev eth0 ingress; }
verify_filters(){ python3 -c 'import json,sys; a=json.load(sys.stdin); handles={int(str(x.get("options",{}).get("handle",x.get("handle",0))),0) for x in a if x.get("pref")==49150}; assert 0x7fff0010 in handles, a; assert (len(handles-{0,0x7fff0010})>0)==(sys.argv[1]=="before"),a' "$1"; }
for mode in graceful crash;do
    docker run -d --name "$target" --network "$net" --network-alias target -v "$PWD/tests/ownership.py:/ownership.py:ro" python:3.12-alpine sleep 180 >/dev/null
    start_shape
    docker exec -d "$target" python /ownership.py
    sleep 1
    docker run -d --name "$client" --network "$net" python:3.12-alpine python -c 'import socket,time;s=socket.create_connection(("target",11112));time.sleep(90)' >/dev/null
    ok=false
    for _ in $(seq 1 15);do if docker exec "$sidecar" shape status 2>/dev/null | python3 -c '
import json,sys
try: sys.exit(0 if json.load(sys.stdin).get("flows")==1 else 1)
except (ValueError,TypeError,AttributeError): sys.exit(1)' ;then ok=true;break;fi;sleep 1;done
    if [[ "$ok" != true ]];then docker logs "$sidecar";exit 1;fi
    docker exec "$sidecar" tc filter add dev eth0 ingress protocol ip pref 49150 handle 0x7fff0010 flower skip_hw ip_proto tcp dst_port 65000 action pass
    inspect | verify_filters before
    if [[ "$mode" == graceful ]];then
        docker stop -t 30 "$sidecar" >/dev/null
    else
        docker kill "$sidecar" >/dev/null
        docker rm "$sidecar" >/dev/null
        start_shape
        docker stop -t 30 "$sidecar" >/dev/null
    fi
    [[ $(docker inspect -f '{{.State.ExitCode}}' "$sidecar") == 0 ]] || { docker logs "$sidecar"; exit 1; }
    inspect | verify_filters after
    echo "PASS: $backend / $mode: foreign filter preserved"
    docker rm -f "$sidecar" "$client" "$target" >/dev/null
done
