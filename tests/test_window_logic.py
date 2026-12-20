"""Exercise the real window handlers with Qt and mpv replaced by small fakes.

These are logic tests, not evidence of Qt/OpenGL or real media playback.
"""
import concurrent.futures
from collections import deque
import importlib
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch


class Dummy:
    def __init__(self, *args, **kwargs):
        pass

    def __getattr__(self, name):
        return lambda *args, **kwargs: None


class Emitter:
    def __init__(self, *args):
        self.events = []

    def emit(self, *args):
        self.events.append(args)


class FakePlayer:
    def __init__(self):
        self.commands = []
        self.pause = False
        self.mute = False
        self.next_id = 1
        self.terminated = False

    def command(self, *args):
        self.commands.append(args)
        if args[:2] == ('set', 'pause'):
            self.pause = args[2]

    def command_async(self, *args):
        self.commands.append(args)
        if args[:2] == ('set', 'pause'):
            self.pause = args[2]
        future = concurrent.futures.Future()
        if args[0] == 'loadfile':
            future.set_result({'playlist_entry_id': self.next_id})
            self.next_id += 1
        else:
            future.set_result(None)
        return future

    def terminate(self):
        self.terminated = True


class FakeItem:
    def __init__(self, path):
        self.path = path
    def data(self, _role):
        return self.path


class FakeList:
    def __init__(self, items):
        self.items = items
        self.selected = 0
    def currentRow(self):
        return self.selected
    def item(self, row):
        return self.items[row]
    def row(self, item):
        return self.items.index(item)
    def count(self):
        return len(self.items)
    def takeItem(self, row):
        return self.items.pop(row)
    def setCurrentItem(self, item):
        self.selected = self.items.index(item)


class WindowLogicTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        qtcore = types.ModuleType('PySide6.QtCore')
        qtcore.Qt = types.SimpleNamespace(ItemDataRole=types.SimpleNamespace(UserRole=1))
        qtcore.Signal = Emitter
        qtgui = types.ModuleType('PySide6.QtGui')
        qtgui.QKeySequence = qtgui.QShortcut = Dummy
        qtwidgets = types.ModuleType('PySide6.QtWidgets')
        names = ('QAbstractItemView QComboBox QFileDialog QFrame QHBoxLayout QLabel QListWidget '
                 'QListWidgetItem QMainWindow QMenu QMessageBox QPushButton QSlider QStackedWidget '
                 'QStyleOptionSlider QToolButton QVBoxLayout QWidget').split()
        for name in names:
            setattr(qtwidgets, name, type(name, (Dummy,), {}))
        qtwidgets.QStyle = types.SimpleNamespace(StandardPixmap=types.SimpleNamespace(SP_MediaPlay='play'))
        qtwidgets.QMessageBox.warning = lambda *args: None
        video = types.ModuleType('nexoraplay.video')
        video.VideoWidget = Dummy
        cls.modules = patch.dict(sys.modules, {'PySide6': types.ModuleType('PySide6'),
            'PySide6.QtCore': qtcore, 'PySide6.QtGui': qtgui, 'PySide6.QtWidgets': qtwidgets,
            'nexoraplay.video': video})
        cls.modules.start()
        cls.window = importlib.import_module('nexoraplay.window')

    @classmethod
    def tearDownClass(cls):
        sys.modules.pop('nexoraplay.window', None)
        cls.modules.stop()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.paths = [str(Path(self.tmp.name) / f'{i}.mp4') for i in range(3)]
        for path in self.paths:
            Path(path).touch()
        w = self.window.MainWindow.__new__(self.window.MainWindow)
        self.w = w
        w.player = FakePlayer()
        w.mpv = types.SimpleNamespace(MpvEventEndFile=types.SimpleNamespace(EOF=0, ERROR=4))
        w.list = FakeList([FakeItem(p) for p in self.paths])
        w.current = None
        w.active_path = None
        w.paused = False
        w.muted = False
        w._pending_load = None
        w.detached_index = None
        w.ended = False
        w.closing = False
        w._playback_generation = 0
        w._expected_entry_id = None
        w._pending_ends = deque(maxlen=8)
        w.load_failed = Emitter()
        w.command_failed = Emitter()
        w.load_succeeded = Emitter()
        w.title = Dummy()
        w.stack = Dummy()
        w.video = Dummy()
        w.video.render_context = object()
        w.video.failed = False
        w.play_button = Dummy()
        w.style = lambda: types.SimpleNamespace(standardIcon=lambda icon: icon)
        w.statusBar = lambda: Dummy()

    def start(self, index):
        self.w.play_item(self.w.list.item(index))
        self.w.on_load_succeeded(*self.w.load_succeeded.events[-1])

    def test_runtime_properties_are_set_not_options(self):
        for name, value in [('pause', True), ('mute', True), ('volume', 37), ('speed', 1.5), ('sid', 'no')]:
            self.w.set_property(name, value)
            self.assertEqual(self.w.player.commands[-1], ('set', name, value))

    def test_remove_playing_item_preserves_controls_and_next(self):
        self.start(1)
        self.w.remove_item()
        self.assertTrue(Path(self.paths[1]).exists())
        self.assertIsNone(self.w.current)
        self.w.toggle_pause()
        self.assertTrue(self.w.player.pause)
        self.w.relative_seek(5)
        self.assertEqual(self.w.player.commands[-1], ('seek', 5, 'relative'))
        self.assertTrue(self.w.play_next())
        self.assertEqual(self.w.active_path, self.paths[2])

    def test_eof_replay_and_stale_end_events(self):
        self.start(0)
        old_generation = self.w._playback_generation
        old_id = self.w._expected_entry_id
        self.start(2)
        generation = self.w._playback_generation
        entry_id = self.w._expected_entry_id
        self.w.on_ended(old_generation, old_id, 0, 0)
        self.w.on_ended(generation, old_id, 0, 0)
        self.assertFalse(self.w.ended)
        self.w.on_ended(generation, entry_id, 0, 0)
        self.assertTrue(self.w.ended)
        self.w.toggle_pause()
        self.assertFalse(self.w.ended)
        self.assertEqual(self.w.player.commands[-1], ('loadfile', self.paths[2], 'replace'))

    def test_waits_for_video_context_before_loading(self):
        self.w.video.render_context = None
        self.w.play_item(self.w.list.item(0))
        self.assertFalse(any(command[0] == 'loadfile' for command in self.w.player.commands))
        self.w.video.render_context = object()
        self.w.on_video_ready()
        self.assertEqual(self.w.player.commands[-1], ('loadfile', self.paths[0], 'replace'))
        self.assertIsNone(self.w._pending_load)

    def test_only_latest_pending_file_is_loaded(self):
        self.w.video.render_context = None
        self.w.play_item(self.w.list.item(0))
        self.w.play_item(self.w.list.item(1))
        self.w.video.render_context = object()
        self.w.on_video_ready()
        loads = [command for command in self.w.player.commands if command[0] == 'loadfile']
        self.assertEqual(loads, [('loadfile', self.paths[1], 'replace')])

    def test_end_before_load_reply_is_processed_after_matching_id(self):
        self.w.play_item(self.w.list.item(2))
        generation = self.w._playback_generation
        self.w.on_ended(generation, 99, 0, 0)  # stale event from another entry
        self.w.on_ended(generation, 1, 0, 0)
        self.assertFalse(self.w.ended)
        self.w.on_load_succeeded(*self.w.load_succeeded.events[-1])
        self.assertTrue(self.w.ended)
        self.assertFalse(self.w._pending_ends)

    def test_pending_load_does_not_start_during_close(self):
        self.w.video.render_context = None
        self.w.play_item(self.w.list.item(0))
        self.w.closing = True
        self.w.video.render_context = object()
        self.w.on_video_ready()
        self.assertFalse(any(command[0] == 'loadfile' for command in self.w.player.commands))

    def test_initialization_failure_terminates_player(self):
        player = FakePlayer()
        module = types.SimpleNamespace(MPV=lambda **kwargs: player)
        with patch.object(self.window.MainWindow, '_initialize_ui', side_effect=RuntimeError('UI')):
            with self.assertRaisesRegex(RuntimeError, 'UI'):
                self.window.MainWindow(module)
        self.assertTrue(player.terminated)

    def test_termination_runs_even_when_video_cleanup_fails(self):
        self.w.video.cleanup = lambda: (_ for _ in ()).throw(RuntimeError('GL'))
        # The superclass is a fake; its closeEvent is deliberately a no-op.
        with patch.object(self.window.QMainWindow, 'closeEvent', lambda *_: None, create=True), \
             patch('sys.stderr'):
            self.w.closeEvent(None)
        self.assertTrue(self.w.closing)
        self.assertTrue(self.w.player.terminated)

if __name__ == '__main__':
    unittest.main()
