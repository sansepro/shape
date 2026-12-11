"""Real IPv6 TCP with two accounts, fixed ceilings, and bidirectional map audit.
Only run inside tests/bpf-ipv6.sh's disposable dual-stack network.
"""
import concurrent.futures
import http.client
import json
import socket
import sys
import time
import urllib.request

TOKEN = 'synthetic-bpf-ipv6-token-not-production'
PORTS = {'download': 12601, 'upload': 12602}

class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(b'\0shape')


def endpoint(addr):
    return f'[{addr[0]}]:{addr[1]}'


def register(conn, direction):
    body = json.dumps({'email': f'ipv6-{direction}', 'inboundTag': 'IPV6',
                       'source': endpoint(conn.getpeername()),
                       'inboundLocal': endpoint(conn.getsockname())})
    req = UnixHTTP('localhost', timeout=5)
    try:
        req.request('POST', '/api/connection', body=body,
                    headers={'X-API-Key': TOKEN, 'Content-Type': 'application/json'})
        r = req.getresponse()
        assert r.status == 202, (r.status, r.read())
        r.read()
    finally:
        req.close()


def status():
    req = urllib.request.Request('http://127.0.0.1:19876/api/status', headers={'X-API-Key': TOKEN})
    with urllib.request.urlopen(req, timeout=5) as r:
        return json.load(r)


def wait_for_audit(expected):
    deadline = time.monotonic() + 30
    last = None
    while time.monotonic() < deadline:
        last = status()
        if (last.get('network_verified_flows') == expected
                and last.get('bpf_verified_entries') == 2 * expected
                and last.get('network_audit_runs', 0) > 0):
            assert last['flows'] == expected and last['healthy'], last
            assert last['network_backend'] == 'netlink' and last['classifier_backend'] == 'ebpf', last
            assert all(last[k] == 0 for k in ('tc_errors', 'repair_errors', 'reconciles', 'queue_dropped', 'rejected')), last
            # Either batched read is active, or an older kernel used the full fallback.
            assert last.get('bpf_audit_batches', 0) > 0, last
            assert 0 <= last['process_cpu_pct'] <= last['host_cores'] * 100 + 5, last
            assert last['network_audit_last_ms'] >= 0, last
            print(f'PASS: IPv6 BPF audit {expected} flows: {json.dumps(last)}', flush=True)
            return last
        time.sleep(.2)
    raise RuntimeError(f'IPv6 BPF audit did not converge: {last}')


def send(conn):
    payload = b'x' * 32768
    conn.settimeout(.5)
    deadline = time.monotonic() + 14
    while time.monotonic() < deadline:
        try:
            conn.send(payload)
        except socket.timeout:
            continue
        except (BrokenPipeError, ConnectionResetError):
            break


def measure(conn, direction):
    start = time.monotonic()
    begin, end = start + 2, start + 12
    conn.settimeout(2)
    count = 0
    while time.monotonic() < end:
        data = conn.recv(65536)
        if not data:
            raise RuntimeError(f'{direction}: stream ended before measurement window')
        now = time.monotonic()
        if begin <= now < end:
            count += len(data)
    rate = count * 8 / (end - begin) / 1e6
    assert 3.5 <= rate <= 6.5, (direction, rate)
    print(f'PASS: IPv6 {direction} fixed ceiling 5 Mbit/s, measured {rate:.3f} Mbit/s', flush=True)


def server_flow(listener, direction):
    with listener:
        listener.settimeout(30)
        conn, _ = listener.accept()
        with conn:
            register(conn, direction)
            wait_for_audit(2)
            conn.sendall(b'S')
            if direction == 'download':
                send(conn)
            else:
                measure(conn, direction)


def server():
    listeners = {}
    try:
        for direction, port in PORTS.items():
            s = socket.socket(socket.AF_INET6, socket.SOCK_STREAM)
            s.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
            s.bind(('::', port))
            s.listen(1)
            listeners[direction] = s
        print('READY', flush=True)
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            jobs = [pool.submit(server_flow, s, d) for d, s in listeners.items()]
            for f in jobs:
                f.result()
        wait_for_audit(0)
    finally:
        for s in listeners.values():
            s.close()


def client_flow(direction, port):
    addr = socket.getaddrinfo('target', port, socket.AF_INET6, socket.SOCK_STREAM)[0][4]
    with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as conn:
        conn.settimeout(35)
        conn.connect(addr)
        assert conn.recv(1) == b'S', 'missing synchronized start'
        if direction == 'download':
            measure(conn, direction)
        else:
            send(conn)


def client():
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        jobs = [pool.submit(client_flow, d, p) for d, p in PORTS.items()]
        for f in jobs:
            f.result()


if __name__ == '__main__':
    {'server': server, 'client': client}[sys.argv[1]]()
