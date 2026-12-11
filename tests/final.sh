#!/usr/bin/env bash
# Complete sequential release check. Use a dedicated test host; no production namespace.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v docker >/dev/null || { echo 'Docker is required' >&2; exit 1; }
command -v python3 >/dev/null
accounts=${FINAL_ACCOUNTS:-1000}; per=${FINAL_CONNECTIONS:-20}; limit=${LOAD_TIMEOUT:-900}
report=$(mktemp -d "$PWD/final-results-XXXXXX")
trap 'echo "Final test logs: $report"' EXIT
step(){ local label=$1; shift; printf '\n=== %s ===\n' "$label"; "$@" 2>&1 | tee "$report/$label.log"; }
# First run local test tool checks, then compile Rust and run its unit tests via Dockerfile.
step offline-fair python3 tests/fair-use-checks.py
step offline-load python3 tests/load-checks.py
step offline-modes python3 tests/modes-checks.py
step agent-build docker build -f Dockerfile.agent -t shape:final-agent .
# Controller tests and full Svelte/Vite build (not necessary to deploy a new Controller).
step controller-build docker build -f Dockerfile.controller -t shape:final-controller .
for combination in 'netlink flower' 'tc flower' 'netlink ebpf'; do
  read -r backend classifier <<< "$combination"
  for direction in download upload; do
    step "fair-$backend-$classifier-$direction" bash tests/fair-use.sh "$backend" "$classifier" "$direction"
  done
  step "smoke-$backend-$classifier" bash tests/smoke.sh "$backend" "$classifier"
  step "modes-$backend-$classifier" bash tests/modes.sh "$backend" "$classifier"
  rounds=2
  [[ "$combination" != 'netlink flower' ]] || rounds=${FINAL_FLOWER_ROUNDS:-5}
  step "load-$backend-$classifier" env LOAD_ROUNDS="$rounds" LOAD_TIMEOUT="$limit" bash tests/load.sh "$backend" "$classifier" "$accounts" "$per"
  if [[ ${FINAL_STRESS:-0} == 1 ]]; then
    step "stress-$backend-$classifier" env LOAD_ROUNDS=2 LOAD_TIMEOUT="$limit" bash tests/load.sh "$backend" "$classifier" 1500 20
  fi
done
step ownership-netlink env QOS_TEST_BACKEND=netlink bash tests/ownership.sh
step ownership-tc env QOS_TEST_BACKEND=tc bash tests/ownership.sh
step recovery bash tests/reconcile.sh
printf 'PASS: automated release suite. Production canary remains separate.\n'
