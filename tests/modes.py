"""Real TCP mode tests, invoked only inside the isolated network by modes.sh."""
import concurrent.futures
import http.client
import json
import socket
import struct
import sys
import threading
import time

TOKEN = 'synthetic-mode-test-token'
PORT = 12200
# All rates below are TCP payload Mbit/s. A check must observe both the
# Agent's mode/ceiling and the actual receive-side throughput.
SCENARIOS = {
    'fixed': dict(duration=16, phases=[(2, 15)], windows=[(6, 13, 3.8, 5.6)],
                  checks=[(8, 'Normal', 5000)]),
    'adaptive': dict(duration=32, phases=[(2, 16), (27, 31)],
                     windows=[(12, 15, 1.4, 2.5), (28, 30, 7.0, 10.8)],
                     checks=[(13, 'Limited', 2000), (25, 'Normal', 10000)]),
    'congestion': dict(duration=42, phases=[(2, 41)], background=[(9, 26)],
                       windows=[(4, 7, 7.0, 10.8), (20, 24, 1.4, 2.5), (36, 40, 7.0, 10.8)],
                       checks=[(7, 'Normal', 10000), (21, 'Limited', 2000), (37, 'Normal', 10000)]),
    'hybrid': dict(duration=42, phases=[(2, 41)], background=[(9, 26)],
                   windows=[(4, 7, 7.0, 10.8), (20, 24, 1.4, 2.5), (36, 40, 7.0, 10.8)],
                   checks=[(7, 'Normal', 10000), (21, 'Limited', 2000), (37, 'Normal', 10000)]),
    'quota': dict(duration=37, phases=[(2, 4), (15, 35)],
                  windows=[(2.5, 3.8, 6.0, 11.5), (23, 25, 1.4, 2.5), (32.2, 34.2, 6.0, 11.5)],
                  checks=[(13, 'Normal', 10000), (23, 'Limited', 2000), (32, 'Normal', 10000)]),
}

class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(b'\0shape')


def api(path, body=None):
    req = UnixHTTP('localhost', timeout=5) if body is not None else http.client.HTTPConnection('127.0.0.1', 9876, timeout=10)
    try:
        req.request('POST' if body is not None else 'GET', path,
                    body=json.dumps(body) if body is not None else None,
                    headers={'X-API-Key': TOKEN, 'Content-Type': 'application/json'})
        response = req.getresponse()
        raw = response.read()
        assert response.status == (202 if body is not None else 200), (path, response.status, raw[:500])
        return json.loads(raw) if body is None else None
    finally:
        req.close()


def announce(conn, peer, tag, account):
    local = conn.getsockname()
    api('/api/connection', {'email': account, 'inboundTag': tag,
                            'source': f'{peer[0]}:{peer[1]}', 'inboundLocal': f'{local[0]}:{local[1]}'})


def listener(port):
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(('0.0.0.0', port)); s.listen(8); s.settimeout(30)
    return s


def connect(port):
    deadline = time.monotonic() + 20
    while True:
        try: return socket.create_connection(('target', port), timeout=3)
        except OSError:
            if time.monotonic() >= deadline: raise
            time.sleep(.1)


def read_exact(conn, n):
    data = bytearray()
    while len(data) < n:
        chunk = conn.recv(n - len(data))
        if not chunk: raise RuntimeError(f'early EOF: {len(data)}/{n}')
        data.extend(chunk)
    return bytes(data)


def to_mono(wall):
    start = time.monotonic() + wall - time.time()
    assert 0 < start - time.monotonic() < 5, 'missed common start'
    return start


def wait_until(start, offset):
    time.sleep(max(0, start + offset - time.monotonic()))


def transfer(conn, sender, phases, windows, start, duration):
    conn.settimeout(.2)
    if sender: conn.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 32768)
    counts = [0] * len(windows)
    payload = b'x' * 32768
    wait_until(start, 0)
    while time.monotonic() - start < duration:
        elapsed = time.monotonic() - start
        try:
            if sender:
                if any(a <= elapsed < b for a,b in phases): conn.send(payload)
                else: time.sleep(.02)
            else:
                data = conn.recv(65536)
                if not data:
                    assert elapsed >= duration - 1, ('unexpected EOF', elapsed, duration)
                    break
                elapsed = time.monotonic() - start
                for i,(a,b,_,_) in enumerate(windows):
                    if a <= elapsed < b: counts[i] += len(data)
        except socket.timeout: continue
        except (BrokenPipeError, ConnectionResetError):
            if elapsed < duration - 1: raise
            break
    return [count*8/(b-a)/1e6 for count,(a,b,_,_) in zip(counts, windows)]


def check_rates(mode, rates):
    windows = SCENARIOS[mode]['windows']
    assert len(rates) == len(windows), rates
    for rate,(a,b,lo,hi) in zip(rates, windows):
        assert lo <= rate <= hi, (mode, (a,b), rate, (lo,hi), rates)
    print(f'PASS {mode}: TCP payload rates {rates}', flush=True)


def direction_state(tag, direction):
    rows = api('/api/users')['accounts']
    row = next((r for r in rows if r['inbound'] == tag), None)
    return None if row is None else row['up' if direction == 'upload' else 'down']


def check_state(tag, direction, expected, ceiling):
    value = direction_state(tag, direction)
    assert value is not None and value['mode'] == expected and value['ceil'] == ceiling, (tag, direction, expected, ceiling, value)
    print(f'PASS {tag}/{direction}: {expected}, ceil={ceiling}', flush=True)


def run_server(mode, direction):
    spec = SCENARIOS[mode]; tag = mode.upper()
    ports = [PORT] + ([PORT+1] if 'background' in spec else [])
    listeners = [listener(p) for p in ports]
    timing = {}; ready = threading.Event()
    def choose():
        timing['wall'] = time.time() + 3
        timing['mono'] = time.monotonic() + 3
        ready.set()
    barrier = threading.Barrier(len(ports), action=choose, timeout=30)
    def serve(i):
        with listeners[i] as ls:
            conn, peer = ls.accept()
            with conn:
                conn.settimeout(8); announce(conn, peer, tag if i == 0 else 'BACKGROUND', f'{mode}-{direction}-{i}')
                barrier.wait(); conn.sendall(struct.pack('!d', timing['wall']))
                return transfer(conn, direction == 'download', spec['phases'] if i == 0 else spec['background'],
                                spec['windows'] if i == 0 else [], timing['mono'], spec['duration'])
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(ports)) as pool:
        fs = [pool.submit(serve, i) for i in range(len(ports))]
        assert ready.wait(30), 'server did not start traffic'
        start = timing['mono']
        for at,expected,ceiling in spec['checks']:
            wait_until(start, at); check_state(tag, direction, expected, ceiling)
        results = [f.result() for f in fs]
    if direction == 'upload': check_rates(mode, results[0])


def run_client(mode, direction):
    spec = SCENARIOS[mode]
    ports = [PORT] + ([PORT+1] if 'background' in spec else [])
    def run(i):
        with connect(ports[i]) as conn:
            conn.settimeout(30); start = to_mono(struct.unpack('!d', read_exact(conn,8))[0])
            return transfer(conn, direction == 'upload', spec['phases'] if i == 0 else spec['background'],
                            spec['windows'] if i == 0 else [], start, spec['duration'])
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(ports)) as pool:
        results = [f.result() for f in [pool.submit(run, i) for i in range(len(ports))]]
    if direction == 'download': check_rates(mode, results[0])


def wait_account(tag, direction, present):
    end = time.monotonic() + 6
    while time.monotonic() < end:
        state = direction_state(tag, direction)
        if (state is not None) == present: return state
        time.sleep(.05)
    raise AssertionError(('account lifecycle timeout', tag, direction, present))


# Four short transfers of 300 kB in one 30 s window. At 10 Mbit/s each
# lasts ~0.25 s (less than the 500 ms regular sample); the fifth connection
# must retain the penalty. Some transfers may still cross a periodic sample.
SHORT_BYTES = 300_000
SHORT_TAG = 'QUOTA_SHORT'


def short_server(direction):
    with listener(PORT) as ls:
        for i in range(5):
            conn, peer = ls.accept()
            with conn:
                conn.settimeout(5); announce(conn, peer, SHORT_TAG, f'short-{direction}')
                state = wait_account(SHORT_TAG, direction, True)
                if i < 4: assert state['mode'] == 'Normal', (i,state)
                else: assert state['mode'] == 'Limited' and state['ceil'] == 2000, state
                conn.sendall(b'R')
                if i < 4:
                    if direction == 'download': conn.sendall(b'x'*SHORT_BYTES); assert read_exact(conn,1)==b'A'
                    else: read_exact(conn, SHORT_BYTES); conn.sendall(b'A')
                else: assert read_exact(conn,1)==b'A'
                # Wait until peer closes, then close ours. No artificial hold.
                assert conn.recv(1)==b''
            wait_account(SHORT_TAG, direction, False)
        print(f'PASS quota short connections/{direction}: cumulative bytes and reconnect penalty', flush=True)


def short_client(direction):
    for i in range(5):
        with connect(PORT) as conn:
            conn.settimeout(10); assert read_exact(conn,1)==b'R'
            if i < 4:
                if direction == 'download': read_exact(conn,SHORT_BYTES); conn.sendall(b'A')
                else: conn.sendall(b'x'*SHORT_BYTES); assert read_exact(conn,1)==b'A'
            else: conn.sendall(b'A')
            conn.shutdown(socket.SHUT_WR)
            assert conn.recv(1)==b''


# All six modes concurrently share the same root. Individual transition tests
# above establish semantics; this test detects lost classes, cross-policy
# ceilings, starvation and root oversubscription when profiles coexist.
MIXED_TAGS = ('FIXED','ADAPTIVE','CONGESTION','HYBRID','QUOTA','FAIR')
MIXED_CEILINGS = (5,10,10,10,10,30)
MIXED_WINDOWS = [(6,18,0,33)]
MIXED_DURATION = 22


def mixed_rates(results):
    rates = [r[0] for r in results]
    for tag,rate,ceil in zip(MIXED_TAGS,rates,MIXED_CEILINGS):
        assert 0.5 <= rate <= ceil*1.1 + .1, (tag,rate,ceil,rates)
    assert 24 <= sum(rates) <= 33, ('mixed root throughput',rates)
    print('PASS mixed TCP rates',json.dumps(dict(zip(MIXED_TAGS,rates))),flush=True)


def mixed_server(direction):
    listeners=[listener(PORT+i) for i in range(len(MIXED_TAGS))]
    timing={}; ready=threading.Event()
    def choose():
        timing['wall']=time.time()+3; timing['mono']=time.monotonic()+3; ready.set()
    barrier=threading.Barrier(len(MIXED_TAGS),action=choose,timeout=30)
    def serve(i):
        with listeners[i] as ls:
            conn,peer=ls.accept()
            with conn:
                conn.settimeout(8); announce(conn,peer,MIXED_TAGS[i],f'mixed-{direction}-{i}')
                barrier.wait(); conn.sendall(struct.pack('!d',timing['wall']))
                return transfer(conn,direction=='download',[(2,21)],MIXED_WINDOWS,timing['mono'],MIXED_DURATION)
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(MIXED_TAGS)) as pool:
        futures=[pool.submit(serve,i) for i in range(len(MIXED_TAGS))]
        assert ready.wait(30),'mixed server did not start'
        wait_until(timing['mono'],10)
        rows=api('/api/users')['accounts']; by_tag={r['inbound']:r for r in rows}
        assert set(by_tag)==set(MIXED_TAGS),rows
        assert len({r['class'] for r in rows})==len(MIXED_TAGS),rows
        for tag,ceil in zip(MIXED_TAGS,MIXED_CEILINGS):
            v=by_tag[tag]['up' if direction=='upload' else 'down']; assert 1000<=v['ceil']<=ceil*1000,(tag,v)
            if tag in ('FIXED','FAIR'):assert v['ceil']==ceil*1000 and v['mode']=='Normal',(tag,v)
        print('PASS mixed distinct classes and policy ceilings',flush=True)
        results=[f.result() for f in futures]
    if direction=='upload':mixed_rates(results)


def mixed_client(direction):
    def run(i):
        with connect(PORT+i) as conn:
            conn.settimeout(30);start=to_mono(struct.unpack('!d',read_exact(conn,8))[0])
            return transfer(conn,direction=='upload',[(2,21)],MIXED_WINDOWS,start,MIXED_DURATION)
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(MIXED_TAGS)) as pool:
        results=[f.result() for f in [pool.submit(run,i) for i in range(len(MIXED_TAGS))]]
    if direction=='download':mixed_rates(results)


if __name__ == '__main__':
    role, mode, direction = sys.argv[1:]
    assert role in ('server','client') and direction in ('download','upload')
    if mode == 'quota_short': (short_server if role=='server' else short_client)(direction)
    elif mode == 'mixed': (mixed_server if role=='server' else mixed_client)(direction)
    else: (run_server if role=='server' else run_client)(mode, direction)
