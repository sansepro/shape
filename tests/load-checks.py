"""Offline checks for the benchmark itself (no Agent/Docker/network privileges)."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import socket
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('load_test', Path(__file__).with_name('load.py'))
load = importlib.util.module_from_spec(spec); spec.loader.exec_module(load)


def prom(count=0, slow=0):
    return '\n'.join([f'shape_classification_seconds_bucket{{le="0.1"}} {count-slow}',
                      f'shape_classification_seconds_bucket{{le="1"}} {count-slow}',
                      f'shape_classification_seconds_bucket{{le="+Inf"}} {count}',
                      f'shape_classification_seconds_count {count}',
                      f'shape_classification_seconds_sum {count*.05+slow*2}'])


class LoadChecks(unittest.TestCase):
    def test_destroy_diagnostics(self):
        base = {'destroy_overruns': 3, 'closed_events': 10}
        clean = {'destroy_overruns': 4, 'closed_events': 20, 'destroy_rcvbuf_bytes': 8388608}
        d = load.destroy_diagnostics(base, clean)
        self.assertEqual(d['rcvbuf_bytes'], 8388608)
        self.assertEqual(d['counter_delta']['destroy_overruns'], 1)
        self.assertEqual(d['counter_delta']['closed_events'], 10)
        self.assertIsNone(d['counter_delta']['destroy_errors'])
        self.assertIsNone(load.destroy_diagnostics({}, {})['rcvbuf_bytes'])

    def test_batch_diagnostics_and_verification(self):
        self.assertEqual(load.batch_diagnostics({'netlink_batches':3},{'netlink_batches':8})['netlink_batches'],5)
        self.assertIsNone(load.batch_diagnostics({}, {})['bpf_batches'])
        self.assertTrue(load.verification_matches({'network_verified_flows':20,'bpf_verified_entries':40},20,'ebpf'))
        self.assertFalse(load.verification_matches({'network_verified_flows':0,'bpf_verified_entries':1},0,'ebpf'))
        self.assertTrue(load.verification_matches({'network_verified_flows':0},0,'flower'))
        self.assertFalse(load.verification_matches({},0,'flower'))
    def test_audit_timing_and_cpu(self):
        a={'network_audit_runs':1,'network_audit_last_ms':50,'classifier_backend':'ebpf','bpf_audit_batches':2,'host_cores':2,'process_cpu_pct':75.}
        c=dict(a,network_audit_runs=2,network_audit_last_ms=0)
        r={'active':a,'active_audit':a,'clean_audit':c,'active_audit_kernel_ms':50,'clean_audit_kernel_ms':0,'sampled_peaks':{'process_cpu_pct':150.}}
        load.validate_audit_telemetry(r)
        r['sampled_peaks']['process_cpu_pct']=1000.
        with self.assertRaises(RuntimeError): load.validate_audit_telemetry(r)
        r['sampled_peaks']['process_cpu_pct']=50.
        r['clean_audit_kernel_ms']=None
        with self.assertRaises(RuntimeError): load.validate_audit_telemetry(r)
        load.validate_audit_telemetry({'active':{}})
    def test_histogram_delta(self):
        r = load.histogram_delta(load.histogram(prom(10)), load.histogram(prom(110, 2)))
        self.assertEqual(r['count'], 100); self.assertEqual(r['p95_bucket_upper_ms'], 100)
        self.assertEqual(r['p99_bucket_upper_ms'], '>1000')
    def test_histogram_reset(self):
        with self.assertRaises(RuntimeError): load.histogram_delta(load.histogram(prom(10)), load.histogram(prom(2)))
    def test_histogram_no_events(self):
        r = load.histogram_delta(load.histogram(prom()), load.histogram(prom()))
        self.assertIsNone(r['mean_ms']); self.assertIsNone(r['p99_bucket_upper_ms'])
    def test_quantiles(self):
        self.assertEqual(load.quantiles(list(range(1,101))), {'p50_ms':50,'p95_ms':95,'p99_ms':99})
    def test_identity(self):
        self.assertEqual([load.identity(i,3) for i in range(6)], ['000000','user-1','000002']*2)
    def test_class_tree(self):
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()):
            p=Path(d)/'classes'; base='class htb 1:1 root\nclass htb 1:fffe parent 1:1\n'
            p.write_text(base); load.check_classes(p,0)
            p.write_text(base+'class htb 1:2 parent 1:1\nclass htb 1:10 parent 1:2\n')
            load.check_classes(p,1)
            with self.assertRaises(RuntimeError): load.check_classes(p,0)
    def test_partial_read(self):
        a,b=socket.socketpair()
        with a,b:
            a.sendall(b'ab'); a.sendall(b'cd'); self.assertEqual(load.receive_exact(b,4),b'abcd')
            a.close()
            with self.assertRaises(RuntimeError): load.receive_exact(b,1)
    def test_real_tcp_orchestration_with_mock_agent(self):
        # Exercise the actual server/client loops, with only Agent HTTP and status mocked.
        with tempfile.TemporaryDirectory() as d:
            work=Path(d); n=12; seen=set(); failures=[]; lock=threading.Lock()
            with socket.socket() as probe:
                probe.bind(('127.0.0.1',0)); port=probe.getsockname()[1]
            a=SimpleNamespace(work=d,accounts=3,per_account=4,workers=3,timeout=10,backend='netlink',classifier='flower')
            def webhook(conn,accounts,total):
                index=int.from_bytes(load.receive_exact(conn,4),'big')
                with lock: seen.add(index)
                return index,'202',.5
            def status():
                with lock: count=len(seen); accounts=len({i%3 for i in seen})
                closed=(work/'release').exists()
                return dict.fromkeys(load.ERRORS,0)|{'flows':0 if closed else count,'users':0 if closed else accounts,
                    'queue_depth':0,'mapped':count,'healthy':True,'network_backend':'netlink','classifier_backend':'flower'}
            def metrics(_):
                with lock: return prom(len(seen))
            def run(fn):
                try: fn(a)
                except BaseException as e: failures.append(e)
            orig=socket.gethostbyname
            with patch.object(load,'BASE',port),patch.object(load,'PORTS',1),patch.object(load,'webhook',webhook),patch.object(load,'status',status),patch.object(load,'api',metrics),patch.object(socket,'gethostbyname',side_effect=lambda name: '127.0.0.1' if name=='target' else orig(name)):
                threads=[threading.Thread(target=run,args=(fn,),daemon=True) for fn in (load.server,load.client)]
                for t in threads:t.start()
                try:
                    load.wait_for(work/'active.json',time.monotonic()+10)
                finally: (work/'release').touch()
                for t in threads:t.join(12)
                self.assertFalse(any(t.is_alive() for t in threads)); self.assertEqual(failures,[])
            r=json.loads((work/'result.json').read_text()); self.assertEqual(r['expected_flows'],n); load.validate_report(r)
            r['webhook_responses']={'202':n-1,'503':1}
            with self.assertRaises(RuntimeError): load.validate_report(r)

if __name__=='__main__':unittest.main()
