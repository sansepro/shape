#!/usr/bin/env python3
"""Connection churn benchmark; run via load.sh in disposable containers only.
No payload throughput test. HTTP failures are counted, never retried silently.
"""
import argparse
import concurrent.futures as cf
import http.client
import json
import math
from pathlib import Path
import selectors
import socket
import struct
import threading
import time

TOKEN = 'synthetic-shape-load-test-token'
PORTS = 16
BASE = 21000
ERRORS = ('queue_dropped', 'http_busy', 'rejected', 'skipped', 'tc_errors',
          'repair_errors', 'snapshot_errors', 'stats_errors', 'reconciles', 'counter_missing')


# Optional diagnostics: previous Agents do not expose these counters. Preserve
# missing as null, not zero. Loss signals are not exact counts of dropped events.
BATCH_COUNTERS = ('netlink_batches', 'netlink_operations', 'bpf_batches', 'bpf_operations', 'bpf_batch_fallbacks', 'bpf_audit_batches', 'bpf_audit_fallbacks', 'network_audit_runs')

DESTROY_COUNTERS = ('destroy_received', 'destroy_overruns', 'destroy_errors',
                    'destroy_budget_hits', 'destroy_recovery_scans', 'closed_events')


def destroy_diagnostics(base, clean):
    delta = {key: clean[key] - base[key] if key in base and key in clean else None
             for key in DESTROY_COUNTERS}
    return {'rcvbuf_bytes': clean.get('destroy_rcvbuf_bytes'), 'counter_delta': delta}


def batch_diagnostics(base, clean):
    return {key: clean[key] - base[key] if key in base and key in clean else None for key in BATCH_COUNTERS}


def verification_matches(s, total, classifier):
    return (s.get('network_verified_flows') == total
            and (classifier != 'ebpf' or s.get('bpf_verified_entries') == total * 2))


def validate_audit_telemetry(r):
    """Keep the scheduler wait separate from actual Agent audit duration."""
    if 'network_audit_runs' not in r['active']:
        return  # Older versions do not expose actual timing.
    a, c = r['active_audit'], r['clean_audit']
    require(c['network_audit_runs'] > a['network_audit_runs'] > 0, 'Missing new audit cycles')
    for phase, s in (('active', a), ('clean', c)):
        ms = r.get(f'{phase}_audit_kernel_ms')
        require(isinstance(ms, int) and ms >= 0 and ms == s['network_audit_last_ms'], f'{phase}: missing actual audit duration')
        if s['classifier_backend'] == 'ebpf':
            require(s['bpf_audit_batches'] > 0, f'{phase}: BPF batch audit was never attempted')
        cores = s.get('host_cores', 0)
        if cores:
            require(0 <= s['process_cpu_pct'] <= 100 * cores + 5, f'{phase}: invalid CPU sample')
    cores = max(a.get('host_cores', 0), c.get('host_cores', 0))
    if cores:
        require(0 <= r['sampled_peaks']['process_cpu_pct'] <= 100 * cores + 5, 'Invalid peak process CPU sample')


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def write_json(path, value):
    tmp = path.with_suffix('.tmp')
    tmp.write_text(json.dumps(value, indent=2) + '\n')
    tmp.replace(path)


def wait_for(path, deadline):
    while not path.exists():
        require(time.monotonic() < deadline, f'Timeout waiting for {path.name}')
        time.sleep(.1)


def api(path):
    c = http.client.HTTPConnection('127.0.0.1', 9876, timeout=5)
    try:
        c.request('GET', path, headers={'X-API-Key': TOKEN})
        r = c.getresponse(); data = r.read()
        require(r.status == 200, f'{path}: HTTP {r.status}')
        return data.decode()
    finally:
        c.close()


def status():
    return json.loads(api('/api/status'))


def histogram(text):
    result = {}
    for line in text.splitlines():
        if line.startswith('shape_classification_seconds_'):
            name, value = line.split()
            result[name] = float(value)
    require('shape_classification_seconds_count' in result, 'Missing classification histogram')
    return result


def histogram_delta(before, after):
    require(before.keys() == after.keys(), 'Histogram fields changed')
    delta = {k: after[k] - before[k] for k in after}
    require(all(v >= 0 for v in delta.values()), 'Histogram counters reset')
    count = int(delta['shape_classification_seconds_count'])
    buckets = sorted((float(k.split('"')[1]), int(v)) for k, v in delta.items() if '_bucket{' in k)
    require(buckets and math.isinf(buckets[-1][0]) and buckets[-1][1] == count
            and all(a[1] <= b[1] for a, b in zip(buckets, buckets[1:])), 'Invalid histogram buckets')
    def percentile(p):
        if not count:
            return None
        bound = next(b for b, n in buckets if n >= math.ceil(p * count))
        return '>1000' if math.isinf(bound) else bound * 1000
    return {'count': count, 'mean_ms': delta['shape_classification_seconds_sum'] * 1000 / count if count else None,
            'p95_bucket_upper_ms': percentile(.95), 'p99_bucket_upper_ms': percentile(.99),
            'buckets': {str(b) if math.isfinite(b) else '+Inf': n for b, n in buckets}}


class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(b'\0shape')


def identity(index, accounts):
    return f'{index % accounts:06d}' if index % accounts % 2 == 0 else f'user-{index % accounts}'


def receive_exact(conn, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        require(chunk, 'Connection closed before identity received')
        buf.extend(chunk)
    return bytes(buf)


def webhook(conn, accounts, total):
    conn.settimeout(10)
    index = struct.unpack('!I', receive_exact(conn, 4))[0]
    require(index < total, 'Invalid synthetic connection index')
    peer, local = conn.getpeername(), conn.getsockname()
    body = json.dumps({'email': identity(index, accounts), 'inboundTag': 'FAIR',
                       'source': f'{peer[0]}:{peer[1]}', 'inboundLocal': f'{local[0]}:{local[1]}'})
    req = UnixHTTP('localhost', timeout=10)
    start = time.monotonic()
    try:
        req.request('POST', '/api/connection', body=body,
                    headers={'X-API-Key': TOKEN, 'Content-Type': 'application/json'})
        r = req.getresponse(); r.read()
        return index, str(r.status), (time.monotonic() - start) * 1000
    except (OSError, http.client.HTTPException) as exc:
        return index, type(exc).__name__, (time.monotonic() - start) * 1000
    finally:
        req.close()


def quantiles(values):
    if not values:
        return None
    a = sorted(values)
    return {f'p{p}_ms': round(a[math.ceil(p / 100 * len(a)) - 1], 3) for p in (50, 95, 99)}


class Sampler:
    def __init__(self):
        self.samples = []
        self.errors = 0
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)
    def run(self):
        while not self.stop.is_set():
            try:
                self.samples.append(status())
            except (OSError, RuntimeError, ValueError, http.client.HTTPException):
                self.errors += 1
            self.stop.wait(.5)
    def __enter__(self):
        self.thread.start(); return self
    def __exit__(self, *_):
        self.stop.set(); self.thread.join()
    def peaks(self):
        return {k: max((s.get(k, 0) for s in self.samples), default=0) for k in
                ('queue_depth', 'process_cpu_pct', 'process_rss_bytes', 'host_ram_used')}


def poll_state(predicate, deadline):
    last = {}
    while time.monotonic() < deadline:
        try:
            last = status()
            if predicate(last):
                return last, True
        except (OSError, RuntimeError, ValueError, http.client.HTTPException):
            pass
        time.sleep(.25)
    return last, False


def drain_pending(pending, results, wait=False):
    if not pending:
        return set()
    done, left = cf.wait(pending, timeout=None if wait else 0, return_when=cf.FIRST_COMPLETED)
    for f in done:
        results.append(f.result())
    return left


def server(a):
    work = Path(a.work); total = a.accounts * a.per_account
    deadline = time.monotonic() + a.timeout
    base = status(); before = histogram(api('/metrics'))
    require(base['flows'] == base['users'] == base['queue_depth'] == 0, 'Nonempty baseline')
    require(base['network_backend'] == ('tc-batch' if a.backend == 'tc' else 'netlink')
            and base['classifier_backend'] == a.classifier, 'Unexpected backend fallback')
    sockets = []; listeners = []; results = []; pending = set()
    try:
        with selectors.DefaultSelector() as sel, Sampler() as sampler, cf.ThreadPoolExecutor(max_workers=a.workers) as pool:
            for i in range(PORTS):
                s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                s.bind(('0.0.0.0', BASE + i)); s.listen(1024); s.setblocking(False)
                listeners.append(s); sel.register(s, selectors.EVENT_READ)
            (work / 'listening').touch()
            listening_at = time.monotonic(); start = None
            while len(sockets) < total:
                require(time.monotonic() < deadline, f'Accepted {len(sockets)}/{total} sockets before timeout')
                if len(pending) >= a.workers * 4:
                    pending = drain_pending(pending, results, True)
                    continue
                for key, _ in sel.select(.2):
                    try:
                        conn, _ = key.fileobj.accept()
                    except BlockingIOError:
                        continue
                    if start is None: start = time.monotonic()
                    conn.setblocking(True); sockets.append(conn)
                    pending.add(pool.submit(webhook, conn, a.accounts, total))
                    if len(sockets) == total or len(pending) >= a.workers * 4:
                        break
                pending = drain_pending(pending, results)
            while pending:
                pending = drain_pending(pending, results, True)
            submitted = time.monotonic()
            require(len({i for i, _, _ in results}) == total, 'Duplicate or missing synthetic flow index')
            codes = {}
            for _, code, _ in results:
                codes[code] = codes.get(code, 0) + 1
            accepted = codes.get('202', 0)
            # Even on overload retain the snapshot; strict acceptance happens after cleanup.
            active, drained = poll_state(lambda s: s['queue_depth'] == 0 and s['mapped'] - base['mapped'] >= accepted, deadline)
            if not active:
                raise RuntimeError('No Agent status at end of classification')
            hist = histogram_delta(before, histogram(api('/metrics')))
            elapsed = time.monotonic() - start
            report = {'accounts': a.accounts, 'connections_per_account': a.per_account, 'expected_flows': total,
                      'webhook_responses': codes, 'webhook_latency': quantiles([t for _, _, t in results]),
                      'client_startup_seconds': start - listening_at, 'submission_seconds': submitted - start,
                      'classification_observed_seconds': elapsed,
                      'mapped_per_second': (active['mapped'] - base['mapped']) / max(elapsed, .001),
                      'classification_histogram': hist, 'baseline': base, 'active': active,
                      'drained': drained}
            # Keep the baseline classification timing independent of the full kernel audit.
            # Older versions may lack the metric; use null rather than falsely reporting success.
            audit_start = time.monotonic()
            audit_supported = 'network_verified_flows' in active
            if audit_supported and drained:
                checked, verified = poll_state(lambda s: verification_matches(s, total, a.classifier), time.monotonic() + min(a.timeout, 120))
                report.update(active_audit=checked, active_verified=verified, active_audit_seconds=time.monotonic()-audit_start)
                report['active_audit_kernel_ms'] = checked.get('network_audit_last_ms') if verified and checked else None
            else:
                report.update(active_verified=None)
            write_json(work / 'active.json', report)
            wait_for(work / 'release', time.monotonic() + max(a.timeout, 600))
            # Client closes at the same marker; close server side explicitly too.
            close_start = time.monotonic()
            for s in sockets: s.close()
            sockets.clear()
            clean, cleaned = poll_state(lambda s: s['flows'] == s['users'] == s['queue_depth'] == 0,
                                        time.monotonic() + a.timeout)
            report.update(clean=clean, cleaned=cleaned, cleanup_seconds=time.monotonic() - close_start,
                          sampled_peaks=sampler.peaks(), status_poll_errors=sampler.errors,
                          status_samples=len(sampler.samples))
            report['counter_delta'] = {k: clean.get(k, 0) - base.get(k, 0) for k in ERRORS}
            report['destroy_notifications'] = destroy_diagnostics(base, clean)
            report['batch_operations'] = batch_diagnostics(base, clean)
            report['queue_high_water'] = clean.get('queue_high_water')
            if audit_supported and cleaned:
                audit_start = time.monotonic()
                checked, verified = poll_state(lambda s: verification_matches(s, 0, a.classifier), time.monotonic() + min(a.timeout, 120))
                report.update(clean_audit=checked, clean_verified=verified, clean_audit_seconds=time.monotonic()-audit_start)
                report['clean_audit_kernel_ms'] = checked.get('network_audit_last_ms') if verified and checked else None
                # Include audit-time errors rather than concealing a repair.
                if checked:
                    report['counter_delta'] = {k: checked.get(k, 0) - base.get(k, 0) for k in ERRORS}
            else:
                report.update(clean_verified=None)
            write_json(work / 'result.json', report)
            validate_report(report)
    finally:
        for s in sockets + listeners: s.close()


def validate_report(r):
    total = r['expected_flows']; active = r['active']; clean = r['clean']; base = r['baseline']
    require(r['webhook_responses'] == {'202': total}, 'Webhook failures: ' + str(r['webhook_responses']))
    require(r['drained'] and active['flows'] == total and active['mapped'] - base['mapped'] == total
            and active['users'] == r['accounts'], 'Incomplete account/flow classification')
    require(r['classification_histogram']['count'] == total, 'Incomplete classification histogram')
    require(r['cleaned'] and clean['flows'] == clean['users'] == clean['queue_depth'] == 0, 'Incomplete cleanup')
    require(active['healthy'] and clean['healthy'], 'Unhealthy Agent')
    if 'network_verified_flows' in active:
        require(r.get('active_verified') is True and r.get('clean_verified') is True, 'Kernel audit failed or timed out')
        require(r['active_audit']['healthy'] and r['clean_audit']['healthy'], 'Unhealthy Agent during kernel audit')
        require(verification_matches(r['active_audit'], total, active['classifier_backend']) and verification_matches(r['clean_audit'], 0, active['classifier_backend']), 'Unexpected audited kernel state')
    validate_audit_telemetry(r)
    require(all(v == 0 for v in r['counter_delta'].values()), 'Agent counter errors: ' + str(r['counter_delta']))
    for k in ('network_backend', 'classifier_backend'):
        require(base[k] == active[k] == clean[k], f'Unexpected {k} fallback')


def client(a):
    work = Path(a.work); total = a.accounts * a.per_account
    deadline = time.monotonic() + a.timeout
    wait_for(work / 'listening', deadline)
    # Resolve once; distribute connections over distinct destination ports to avoid
    # exhausting one 4-tuple's ephemeral port space, even with 60k sockets.
    address = socket.gethostbyname('target')
    sockets = []
    def connect(i):
        require(time.monotonic() < deadline, 'Client deadline exceeded')
        s = socket.create_connection((address, BASE + i % PORTS), timeout=10)
        try:
            s.sendall(struct.pack('!I', i)); return s
        except BaseException:
            s.close(); raise
    try:
        with cf.ThreadPoolExecutor(max_workers=a.workers) as pool:
            # Bounded batches; no 60k Future objects or one thread per socket.
            for start in range(0, total, a.workers * 4):
                futures = [pool.submit(connect, i) for i in range(start, min(total, start + a.workers * 4))]
                failure = None
                for f in futures:
                    try: sockets.append(f.result())
                    except Exception as exc: failure = exc
                if failure: raise failure
        print(f'Client connected {len(sockets)} sockets', flush=True)
        wait_for(work / 'release', time.monotonic() + 2 * a.timeout + 600)
    finally:
        for s in sockets: s.close()


def check_classes(path, expected):
    classes = {}
    for line in Path(path).read_text().splitlines():
        fields = line.split()
        if fields[:2] != ['class', 'htb']: continue
        handle = fields[2].lower()
        require(handle not in classes, f'Duplicate HTB class {handle}')
        classes[handle] = fields[fields.index('parent') + 1].lower() if 'parent' in fields else None
    require(classes.get('1:1', 'missing') is None and classes.get('1:fffe') == '1:1', 'Missing root/default class')
    if expected:
        require(classes.get('1:2') == '1:1', 'Missing Fair Use parent')
        require(len(classes) == expected + 3 and sum(p == '1:2' for p in classes.values()) == expected,
                f'Expected {expected} Fair Use leaves, got {len(classes)} total HTB classes')
    else:
        require(set(classes) == {'1:1', '1:fffe'}, f'Leaked HTB classes: {len(classes)} total')
    print(f'PASS: {path}: {expected} Fair Use classes')


def main():
    p = argparse.ArgumentParser(); sub = p.add_subparsers(dest='role', required=True)
    for role in ('server', 'client'):
        q = sub.add_parser(role)
        for key in ('accounts', 'per_account', 'workers', 'timeout'):
            q.add_argument(key, type=int)
        q.add_argument('work'); q.add_argument('backend'); q.add_argument('classifier')
    q = sub.add_parser('classes'); q.add_argument('path'); q.add_argument('expected', type=int)
    a = p.parse_args()
    if a.role == 'classes': check_classes(a.path, a.expected); return
    require(1 <= a.accounts <= 3000 and 1 <= a.per_account and a.accounts * a.per_account <= 60000
            and 1 <= a.workers <= 128 and 30 <= a.timeout <= 3600, 'Invalid benchmark size')
    (server if a.role == 'server' else client)(a)


if __name__ == '__main__': main()
