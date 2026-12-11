#!/usr/bin/env bash
# Targeted regression suite for maintenance changes, independent of final.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
case ${1:-} in ''|--offline) ;; *) echo 'Usage: tests/maintenance.sh [--offline]' >&2; exit 2;; esac
report=$(mktemp -d "$PWD/maintenance-results-XXXXXX"); trap 'echo "Maintenance logs: $report"' EXIT
step(){ local label=$1; shift; printf '\n=== %s ===\n' "$label"; "$@" 2>&1 | tee "$report/$label.log"; }
# Host parser tests compile the exact C source against test-only mocks.
# Full suite uses the Docker builder toolchain, so the host need not have GCC.
step offline-load python3 tests/load-checks.py
step offline-maintenance python3 tests/maintenance-checks.py
if [[ ${1:-} == --offline ]]; then
  cc_bin=${CC:-cc}; command -v "$cc_bin" >/dev/null || { echo 'C compiler and Linux UAPI headers required for offline mode' >&2; exit 1; }
  step bpf-parser-build "$cc_bin" -O2 -Wall -Wextra -Werror -Itests/bpf-mock tests/bpf-parser.c -o "$report/bpf-parser-test"
  step bpf-parser "$report/bpf-parser-test"
  rm -f "$report/bpf-parser-test"
  echo 'PASS: offline maintenance checks (not kernel or Docker tests)'; exit 0
fi
command -v docker >/dev/null || { echo 'Docker is required for kernel and Rust regression tests' >&2; exit 1; }
step agent-builder docker build --target build -f Dockerfile.agent -t shape:maintenance-builder .
step bpf-parser docker run --rm --network none --cap-drop ALL --security-opt no-new-privileges:true --entrypoint sh -v "$PWD:/project:ro" shape:maintenance-builder -ec 'cd /project; gcc -O2 -Wall -Wextra -Werror -Itests/bpf-mock tests/bpf-parser.c -o /tmp/bpf-parser-test; /tmp/bpf-parser-test'
step agent-build docker build -f Dockerfile.agent -t shape:maintenance .
step smoke-shutdown-tc bash tests/smoke.sh tc flower
step smoke-bpf-ipv4 bash tests/smoke.sh netlink ebpf
step ownership-netlink env QOS_TEST_BACKEND=netlink bash tests/ownership.sh
step ownership-tc env QOS_TEST_BACKEND=tc bash tests/ownership.sh
step recovery bash tests/reconcile.sh
step bpf-ipv6 bash tests/bpf-ipv6.sh
# Exercise actual audit and CPU under churn on all supported backends.
accounts=${MAINTENANCE_ACCOUNTS:-100}; per=${MAINTENANCE_CONNECTIONS:-10}
for combination in 'netlink flower' 'tc flower' 'netlink ebpf'; do
  read -r backend classifier <<< "$combination"
  step "audit-$backend-$classifier" env LOAD_ROUNDS=1 LOAD_TIMEOUT="${LOAD_TIMEOUT:-300}" bash tests/load.sh "$backend" "$classifier" "$accounts" "$per"
done
echo 'PASS: maintenance regression suite'
