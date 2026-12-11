import contextlib
import importlib.util
import io
import socket
import threading
import time
import unittest
from pathlib import Path

spec=importlib.util.spec_from_file_location('mode_tool',Path(__file__).with_name('modes.py'))
m=importlib.util.module_from_spec(spec); spec.loader.exec_module(m)

class Checks(unittest.TestCase):
    def test_scenarios_are_ordered_and_windows_inside_traffic(self):
        for name,s in m.SCENARIOS.items():
            for start,end,lo,hi in s['windows']:
                self.assertLess(start,end,name); self.assertLess(lo,hi,name)
                self.assertTrue(any(a<=start<end<=b for a,b in s['phases']),name)
            self.assertTrue(all(0<at<s['duration'] for at,_,_ in s['checks']),name)
    def test_valid_rates(self):
        with contextlib.redirect_stdout(io.StringIO()):
            for name,s in m.SCENARIOS.items():m.check_rates(name,[(lo+hi)/2 for _,_,lo,hi in s['windows']])
    def test_rejects_bad_rates_and_no_samples(self):
        for name,s in m.SCENARIOS.items():
            with self.assertRaises(AssertionError):m.check_rates(name,[0]*len(s['windows']))
            with self.assertRaises(AssertionError):m.check_rates(name,[])
            with self.assertRaises(AssertionError):m.check_rates(name,[hi+1 for _,_,_,hi in s['windows']])
    def test_mixed_acceptance(self):
        with contextlib.redirect_stdout(io.StringIO()):m.mixed_rates([[2],[2],[2],[2],[2],[19]])
        for bad in ([[0],[2],[2],[2],[2],[21]],[[6],[2],[2],[2],[2],[16]],[[2],[2],[2],[2],[2],[1]]):
            with self.assertRaises(AssertionError):m.mixed_rates(bad)
    def test_exact_read_and_eof(self):
        a,b=socket.socketpair()
        with a,b:
            a.sendall(b'abcd');self.assertEqual(m.read_exact(b,4),b'abcd');a.shutdown(socket.SHUT_WR)
            with self.assertRaises(RuntimeError):m.read_exact(b,1)
    def test_transfer_real_socket(self):
        a,b=socket.socketpair()
        with a,b:
            start=time.monotonic()+.05; result=[]
            t=threading.Thread(target=lambda:result.extend(m.transfer(b,False,[],[(.05,.2,0,1e9)],start,.3)))
            t.start();m.transfer(a,True,[(0,.25)],[],start,.3);t.join(2)
            self.assertFalse(t.is_alive()); self.assertGreater(result[0],0)

if __name__=='__main__':unittest.main()
