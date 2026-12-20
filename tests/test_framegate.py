import threading
import unittest
from nexoraplay.framegate import FrameGate


class FrameGateTests(unittest.TestCase):
    def test_coalesces_and_can_reopen(self):
        gate = FrameGate()
        self.assertFalse(gate.request())
        gate.open()
        self.assertTrue(gate.request())
        for _ in range(100000):
            self.assertFalse(gate.request())
        self.assertTrue(gate.consume())
        self.assertTrue(gate.request())
        gate.close()
        self.assertFalse(gate.consume())
        self.assertFalse(gate.request())
        gate.open()
        self.assertTrue(gate.request())

    def test_parallel_requests_produce_one_wakeup(self):
        gate = FrameGate()
        gate.open()
        barrier = threading.Barrier(12)
        results = []
        def worker():
            barrier.wait()
            results.append(gate.request())
        threads = [threading.Thread(target=worker) for _ in range(12)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join(timeout=2)
            self.assertFalse(thread.is_alive())
        self.assertEqual(results.count(True), 1)


if __name__ == '__main__':
    unittest.main()
