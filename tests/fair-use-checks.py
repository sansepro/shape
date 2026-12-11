"""Offline regression tests for the real-traffic assertions (no Docker)."""
import contextlib
import copy
import importlib.util
import io
from pathlib import Path
import unittest
import socket
import struct

spec = importlib.util.spec_from_file_location('fair_use', Path(__file__).with_name('fair-use.py'))
fair = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fair)

# First two samples are from the reported real netlink/flower run. Third
# sample is hypothetical, not a measured result.
GOOD = {'000123': [12.10528, 26.72925257142857, 0],
        'user-B': [14.744777142857144, 0, 0], 'IDLE': [0, 0, 0],
        'FIXED': [1.91136, 1.9163245714285713, 4.8]}

class TrafficAssertions(unittest.TestCase):
    def test_reported_reservation(self):
        with contextlib.redirect_stdout(io.StringIO()):
            fair.check_rates(GOOD)

    def reject(self, name, phase, speed):
        data = copy.deepcopy(GOOD)
        data[name][phase] = speed
        with self.assertRaises(AssertionError):
            fair.check_rates(data)

    def test_fixed_starvation(self): self.reject('FIXED', 0, 0.9)
    def test_fixed_exceeds_ceiling(self): self.reject('FIXED', 1, 7)
    def test_fixed_alone_too_slow(self): self.reject('FIXED', 2, 2)
    def test_fixed_alone_exceeds_ceiling(self): self.reject('FIXED', 2, 8)
    def test_unfair_share(self): self.reject('000123', 0, 8)
    def test_borrowing_failure(self): self.reject('000123', 1, 15)
    def test_phase_not_idle(self): self.reject('000123', 2, 4)
    def test_idle_traffic(self): self.reject('IDLE', 1, 1)
    def test_reported_upload_failure_still_rejected(self):
        result = {'000123': [10.134345142857143, 26.770624, 0],
                  'user-B': [16.634624, 0, 0], 'IDLE': [0, 0, 0],
                  'FIXED': [1.9279085714285713, 1.91136, 4.785846857142857]}
        with self.assertRaisesRegex(AssertionError, 'per-account fairness'):
            fair.check_rates(result)

    def test_handshake_does_not_consume_payload(self):
        a, b = socket.socketpair()
        with a, b:
            a.sendall(struct.pack('!d', 1234.5) + b'payload')
            self.assertEqual(fair.recv_start(b), 1234.5)
            self.assertEqual(b.recv(7), b'payload')

    def test_incomplete_handshake_rejected(self):
        a, b = socket.socketpair()
        with a, b:
            a.sendall(b'123'); a.shutdown(socket.SHUT_WR)
            with self.assertRaisesRegex(RuntimeError, 'closed before'):
                fair.recv_start(b)

    def test_windows_inside_traffic_phases(self):
        self.assertEqual(fair.WINDOWS[0][1]-fair.WINDOWS[0][0], 30)
        self.assertLess(fair.WINDOWS[0][1], fair.STOP_B)
        self.assertLess(fair.STOP_B, fair.WINDOWS[1][0])
        self.assertLess(fair.WINDOWS[1][1], fair.STOP_A)
        self.assertLess(fair.STOP_A, fair.WINDOWS[2][0])
        self.assertLess(fair.WINDOWS[2][1], fair.CLIENT_DURATION)
        self.assertLess(fair.CLIENT_DURATION, fair.SERVER_DURATION)

    def test_missing_phase(self):
        data = {k:v[:2] for k,v in GOOD.items()}
        with self.assertRaises(AssertionError): fair.check_rates(data)

if __name__ == '__main__': unittest.main()
