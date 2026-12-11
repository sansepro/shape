"""Offline checks for the new IPv6 regression tool; no Agent or Docker."""
import contextlib
import importlib.util
import io
from pathlib import Path
import socket
import threading
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('bpf_ipv6', Path(__file__).with_name('bpf-ipv6.py'))
bpf = importlib.util.module_from_spec(spec); spec.loader.exec_module(bpf)


class MaintenanceChecks(unittest.TestCase):
    def test_ipv6_endpoint(self):
        self.assertEqual(bpf.endpoint(('2001:db8::1', 123, 0, 0)), '[2001:db8::1]:123')

    def test_audit_validation(self):
        status = dict(network_verified_flows=2, bpf_verified_entries=4, flows=2, healthy=True,
                      network_audit_runs=1, network_audit_last_ms=0, bpf_audit_batches=1,
                      network_backend='netlink', classifier_backend='ebpf', host_cores=2,
                      process_cpu_pct=150., tc_errors=0, repair_errors=0, reconciles=0,
                      queue_dropped=0, rejected=0)
        with patch.object(bpf, 'status', return_value=status), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(bpf.wait_for_audit(2), status)
        with patch.object(bpf, 'status', return_value=dict(status, process_cpu_pct=1000.)):
            with self.assertRaises(AssertionError): bpf.wait_for_audit(2)

    def test_real_ipv6_tcp_orchestration_with_mock_agent(self):
        probes = []
        try:
            for _ in range(2):
                s = socket.socket(socket.AF_INET6, socket.SOCK_STREAM)
                probes.append(s); s.bind(('::1', 0))
            ports = dict(zip(bpf.PORTS, [s.getsockname()[1] for s in probes]))
        except OSError as exc:
            self.skipTest(f'IPv6 loopback unavailable: {exc}')
        finally:
            for s in probes: s.close()
        registered=[]; received=[]; errors=[]; ready=threading.Event()
        def register(conn, direction):
            registered.append((direction, conn.family))
        def send(conn):
            conn.sendall(b'abc')
        def receive(conn, direction):
            conn.settimeout(3)
            buf=b''
            while len(buf)<3:
                part=conn.recv(3-len(buf))
                if not part: raise RuntimeError('unexpected EOF')
                buf+=part
            self.assertEqual(buf,b'abc'); received.append(direction)
        orig_print=print; orig_getaddrinfo=socket.getaddrinfo
        def test_print(*args, **kwargs):
            if args==('READY',): ready.set()
            else: orig_print(*args, **kwargs)
        def run(fn):
            try: fn()
            except BaseException as e: errors.append(e); ready.set()
        with patch.object(bpf,'PORTS',ports),patch.object(bpf,'register',register),patch.object(bpf,'wait_for_audit',return_value={}),patch.object(bpf,'send',send),patch.object(bpf,'measure',receive),patch.object(bpf,'print',test_print,create=True),patch.object(socket,'getaddrinfo',side_effect=lambda host,*args,**kwargs:orig_getaddrinfo('::1' if host=='target' else host,*args,**kwargs)):
            t=threading.Thread(target=run,args=(bpf.server,),daemon=True);t.start()
            self.assertTrue(ready.wait(5))
            if not errors:
                c=threading.Thread(target=run,args=(bpf.client,),daemon=True);c.start();c.join(8)
                self.assertFalse(c.is_alive())
            t.join(8);self.assertFalse(t.is_alive())
        self.assertEqual(errors,[])
        self.assertCountEqual(registered,[('download',socket.AF_INET6),('upload',socket.AF_INET6)])
        self.assertCountEqual(received,['download','upload'])

if __name__=='__main__': unittest.main()
