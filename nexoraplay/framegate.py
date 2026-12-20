"""Coalesce libmpv render callbacks without keeping a queue of stale frames."""
from threading import Lock


class FrameGate:
    def __init__(self):
        self._lock = Lock()
        self._open = False
        self._pending = False

    def open(self):
        with self._lock:
            self._open = True
            self._pending = False

    def request(self):
        with self._lock:
            if not self._open or self._pending:
                return False
            self._pending = True
            return True

    def consume(self):
        with self._lock:
            self._pending = False
            return self._open

    def close(self):
        with self._lock:
            self._open = False
            self._pending = False
