"""Synthetic TCP traffic for tests/fair-use.sh (disposable Docker network only)."""
import concurrent.futures
import http.client
import json
import socket
import struct
import math
import sys
import threading
import time

TOKEN = 'synthetic-fair-use-test-token'
# Two saturated phases, then Fixed alone. Keep several seconds between
# measurement windows so queued TCP data from the previous phase drains.
# Keep the original acceptance limits but measure the contested phase for
# 30 seconds instead of 7. Both directions use the same phase clock.
WINDOWS = [(8, 38), (46, 63), (71, 88)]
STOP_B = 40
STOP_A = 65
SERVER_DURATION = 92
CLIENT_DURATION = 90
START_LEAD = 3.0


def wait_start(wall_start):
    # The disposable containers share the host clock. Convert once to monotonic
    # time so wall-clock corrections during the test cannot shift phase windows.
    start = time.monotonic() + (wall_start - time.time())
    delay = start - time.monotonic()
    if not math.isfinite(delay) or delay <= 0 or delay > START_LEAD + 1:
        raise RuntimeError(f'invalid or missed common traffic start: {delay:.3f}s')
    time.sleep(delay)
    return start


def recv_start(conn):
    data = bytearray()
    while len(data) < 8:
        chunk = conn.recv(8 - len(data))
        if not chunk:
            raise RuntimeError('connection closed before traffic start handshake')
        data.extend(chunk)
    return struct.unpack('!d', data)[0]
# Xray email values are opaque IDs: two connections for 000123, one for user-B,
# one idle Fair Use account, one Fixed. No mail address format is required.
FLOWS = [(12101, '000123', 'FAIR'), (12102, '000123', 'FAIR'), (12103, 'user-B', 'FAIR'),
         (12104, 'IDLE', 'FAIR'), (12105, 'FIXED', 'FIXED')]

class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(b'\0shape')

def webhook(conn, peer, account, tag):
    local = conn.getsockname()
    body = json.dumps({'email': account, 'inboundTag': tag,
                       'source': f'{peer[0]}:{peer[1]}',
                       'inboundLocal': f'{local[0]}:{local[1]}'})
    req = UnixHTTP('localhost', timeout=5)
    try:
        req.request('POST', '/api/connection', body=body,
                    headers={'X-API-Key': TOKEN, 'Content-Type': 'application/json'})
        r = req.getresponse()
        assert r.status == 202, (account, r.status, r.read())
        r.read()
    finally:
        req.close()

def send_traffic(conn, account, start):
    conn.settimeout(.2)
    payload = b'x' * 32768
    while time.monotonic() - start < SERVER_DURATION:
        elapsed = time.monotonic() - start
        if (elapsed < 2 or account == 'IDLE' or (account == 'user-B' and elapsed >= STOP_B)
                or (account == '000123' and elapsed >= STOP_A)):
            time.sleep(.05); continue
        try: conn.sendall(payload)
        except socket.timeout: continue
        except (BrokenPipeError, ConnectionResetError): break


def receive_traffic(conn, start):
    conn.settimeout(.2); counts = [0] * len(WINDOWS)
    while time.monotonic() - start < CLIENT_DURATION:
        try: data = conn.recv(65536)
        except socket.timeout: continue
        if not data: break
        elapsed = time.monotonic() - start
        for i, (begin, end) in enumerate(WINDOWS):
            if begin <= elapsed < end: counts[i] += len(data)
    return [x * 8 / (end - begin) / 1e6 for x, (begin, end) in zip(counts, WINDOWS)]


def report_rates(results):
    result = {}
    for name, rates in results:
        old = result.get(name, [0] * len(WINDOWS))
        result[name] = [a+b for a,b in zip(old, rates)]
    print(json.dumps(result, indent=2), flush=True)
    check_rates(result)


def run_server(direction='download'):
    listeners = []
    for port, _, _ in FLOWS:
        s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(('0.0.0.0', port)); s.listen(1); s.settimeout(20); listeners.append(s)
    timing = {}
    def choose_start():
        timing['start'] = time.time() + START_LEAD
        print(f"FAIR_PHASE_START_UNIX={timing['start']:.6f}", flush=True)
    barrier = threading.Barrier(len(FLOWS), action=choose_start, timeout=20)
    def serve(i):
        _, account, tag = FLOWS[i]
        with listeners[i] as listener:
            conn, peer = listener.accept()
            with conn:
                conn.settimeout(2); webhook(conn, peer, account, tag); barrier.wait()
                conn.sendall(struct.pack('!d', timing['start']))
                start = wait_start(timing['start'])
                if direction == 'upload': return account, receive_traffic(conn, start)
                send_traffic(conn, account, start)
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(FLOWS)) as pool:
        results = [f.result() for f in [pool.submit(serve, i) for i in range(len(FLOWS))]]
    if direction == 'upload': report_rates(results)


def run_client(direction='download'):
    barrier = threading.Barrier(len(FLOWS), timeout=20)
    def transfer(flow):
        port, account, _ = flow
        deadline = time.monotonic() + 15
        while True:
            try: conn = socket.create_connection(('target', port), timeout=2); break
            except OSError:
                if time.monotonic() >= deadline: raise
                time.sleep(.1)
        with conn:
            conn.settimeout(20)
            wall_start = recv_start(conn)
            barrier.wait(); start = wait_start(wall_start)
            if direction == 'upload': send_traffic(conn, account, start); return None
            return account, receive_traffic(conn, start)
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(FLOWS)) as pool:
        results = [f.result() for f in [pool.submit(transfer, x) for x in FLOWS]]
    if direction == 'download': report_rates(results)


def check_rates(result):
    # All measurements are TCP payload, not the on-wire HTB rate. Fixed has
    # rate=2 Mbit/s and ceil=5 Mbit/s; borrowing up to ceil is not guaranteed
    # under contention. Verify both the reservation and the independent ceiling.
    a,b,idle,fixed = (result[x] for x in ('000123','user-B','IDLE','FIXED'))
    assert all(len(r) == len(WINDOWS) for r in (a,b,idle,fixed)), result
    assert 8 <= a[0] <= 20 and 8 <= b[0] <= 20, ('active Fair Use rates', result)
    ratio = a[0] / b[0]
    jain = (a[0] + b[0]) ** 2 / (2 * (a[0] ** 2 + b[0] ** 2))
    print(f'Fair Use contested phase: ratio A/B={ratio:.4f}, '
          f'Jain={jain:.4f}, window={WINDOWS[0][1] - WINDOWS[0][0]}s', flush=True)
    assert .65 <= ratio <= 1.55, ('per-account fairness', result)
    assert 20 <= a[1] <= 31 and b[1] < .5, ('borrow unused bandwidth', result)
    assert all(1.7 <= r <= 5.5 for r in fixed[:2]), ('Fixed reservation under contention (rate=2, ceil=5)', result)
    assert idle == [0] * len(WINDOWS), ('idle account', result)
    assert all(22 <= sum(r[i] for r in result.values()) <= 33 for i in (0,1)), ('saturated channel', result)
    assert a[2] < .5 and b[2] < .5, ('Fair Use must be idle in phase 3', result)
    assert 4.0 <= fixed[2] <= 5.5, ('Fixed alone must approach its 5 Mbit/s ceiling', result)
    print('PASS: account fairness, unused bandwidth borrowing, Fixed reservation and Fixed ceiling')

def check_classes(text, device):
    # Use the stable text format, including on iproute2 6.1 (Bookworm).
    # Only HTB class headers are relevant; statistics/other qdiscs are ignored.
    classes = {}
    def fail(message):
        raise ValueError(f'{device}: {message}\nRaw tc output:\n{text or "<empty>"}')
    for line in text.splitlines():
        fields = line.split()
        if fields[:2] != ['class', 'htb']:
            continue
        if len(fields) < 4:
            fail('incomplete HTB class header')
        handle = fields[2].lower()
        if handle in classes:
            fail(f'duplicate HTB class {handle}')
        if 'parent' in fields:
            pos = fields.index('parent') + 1
            if pos >= len(fields):
                fail(f'missing parent for {handle}')
            parent = fields[pos].lower()
        elif 'root' in fields:
            parent = None
        else:
            fail(f'missing parent for {handle}')
        classes[handle] = parent
    if classes.get('1:2') != '1:1':
        fail('expected Fair Use group 1:2 under 1:1')
    if len([h for h, parent in classes.items() if parent == '1:2']) != 3:
        fail('expected exactly three Fair Use account classes')
    # Fixed remains outside the Fair Use group; exclude the default class.
    if len([h for h, parent in classes.items()
            if parent == '1:1' and h not in ('1:2', '1:fffe')]) != 1:
        fail('expected exactly one Fixed account class directly under 1:1')
    print(f'PASS: {device}: Fair Use group, three Fair Use classes and one Fixed class')

if __name__ == '__main__':
    if sys.argv[1] in ('server', 'client'):
        direction = sys.argv[2] if len(sys.argv)>2 else 'download'
        if direction not in ('download', 'upload'): raise SystemExit('direction must be download or upload')
        (run_server if sys.argv[1]=='server' else run_client)(direction)
    elif sys.argv[1] == 'classes':
        from pathlib import Path
        try:
            check_classes(Path(sys.argv[2]).read_text(), sys.argv[3])
        except ValueError as exc:
            raise SystemExit(str(exc)) from None
    else: raise SystemExit('server, client or classes required')
