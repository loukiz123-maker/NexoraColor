from pathlib import Path
from collections import deque
import os
import sys

from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import (QAbstractItemView, QComboBox, QFileDialog, QFrame,
    QHBoxLayout, QLabel, QListWidget, QListWidgetItem, QMainWindow, QMenu,
    QMessageBox, QPushButton, QSlider, QStackedWidget, QStyle, QStyleOptionSlider,
    QToolButton, QVBoxLayout, QWidget)

from .model import folder_media, format_time
from .style import STYLE
from .video import VideoWidget


class SeekSlider(QSlider):
    """Seek to a clicked point as well as supporting handle dragging."""
    clicked_position = Signal()

    def mousePressEvent(self, event):
        if event.button() == Qt.MouseButton.LeftButton and self.isEnabled():
            option = QStyleOptionSlider()
            self.initStyleOption(option)
            groove = self.style().subControlRect(QStyle.ComplexControl.CC_Slider, option,
                                                  QStyle.SubControl.SC_SliderGroove, self)
            handle = self.style().subControlRect(QStyle.ComplexControl.CC_Slider, option,
                                                  QStyle.SubControl.SC_SliderHandle, self)
            if not handle.contains(event.position().toPoint()):
                span = max(1, groove.width() - handle.width())
                x = round(event.position().x()) - groove.x() - handle.width() // 2
                self.setValue(QStyle.sliderValueFromPosition(self.minimum(), self.maximum(),
                                                             x, span, option.upsideDown))
                self.clicked_position.emit()
                event.accept()
                return
        super().mousePressEvent(event)


_LOAD_PENDING = object()


class MainWindow(QMainWindow):
    property_changed = Signal(str, object)
    playback_ended = Signal(int, object, int, int)
    load_succeeded = Signal(int, object)
    load_failed = Signal(int, str, str)
    command_failed = Signal(str)

    def __init__(self, mpv):
        super().__init__()
        self.mpv = mpv
        self.setWindowTitle('NexoraPlay')
        self.resize(1180, 740)
        self.setMinimumSize(720, 480)
        self.setAcceptDrops(True)
        self.setStyleSheet(STYLE)
        self.current = None
        self.active_path = None
        self.paused = False
        self.muted = False
        self.tracks = []
        self._pending_load = None
        self.detached_index = None
        self.ended = False
        self._playback_generation = 0
        self._expected_entry_id = None
        self._pending_ends = deque(maxlen=8)
        self.duration = 0
        self.position = 0
        self.closing = False
        self.player = mpv.MPV(vo='libmpv', hwdec='no', config=False, osc=False,
                              input_default_bindings=False, ytdl=False,
                              demuxer_max_bytes='64MiB', demuxer_max_back_bytes='16MiB')
        try:
            self._initialize_ui()
        except Exception:
            self.player.terminate()
            raise

    def _initialize_ui(self):
        self.build_ui()
        self.property_changed.connect(self.on_property, Qt.ConnectionType.QueuedConnection)
        self.playback_ended.connect(self.on_ended, Qt.ConnectionType.QueuedConnection)
        self.load_failed.connect(self.on_load_failed, Qt.ConnectionType.QueuedConnection)
        self.load_succeeded.connect(self.on_load_succeeded, Qt.ConnectionType.QueuedConnection)
        self.command_failed.connect(self.show_command_error, Qt.ConnectionType.QueuedConnection)
        for name in ('time-pos', 'duration', 'pause', 'volume', 'mute', 'track-list'):
            self.player.observe_property(name, self.property_changed.emit)
        self.player.register_event_callback(self.mpv_event)
        self.shortcuts()

    def button(self, text, callback, tooltip='', name=None):
        button = QPushButton(text)
        if name:
            button.setObjectName(name)
        button.setToolTip(tooltip)
        button.clicked.connect(callback)
        return button

    def build_ui(self):
        root = QWidget()
        self.setCentralWidget(root)
        layout = QVBoxLayout(root)
        layout.setContentsMargins(20, 16, 20, 18)
        layout.setSpacing(14)
        top = QHBoxLayout()
        brand = QLabel('NEXORA  /  PLAY')
        brand.setObjectName('eyebrow')
        top.addWidget(brand)
        top.addStretch()
        top.addWidget(self.button('Открыть файл', self.open_dialog, 'Открыть медиафайл (Ctrl+O)'))
        top.addWidget(self.button('Папка', self.open_folder, 'Добавить файлы из папки'))
        top.addWidget(self.button('Справка', self.help_dialog, 'Горячие клавиши и сведения'))
        layout.addLayout(top)

        middle = QHBoxLayout()
        middle.setSpacing(14)
        layout.addLayout(middle, 1)
        self.stack = QStackedWidget()
        middle.addWidget(self.stack, 1)
        welcome = QFrame()
        welcome.setObjectName('panel')
        wel = QVBoxLayout(welcome)
        wel.setAlignment(Qt.AlignmentFlag.AlignCenter)
        wel.setSpacing(14)
        eyebrow = QLabel('ВАШЕ ПРОСТРАНСТВО ДЛЯ МЕДИА')
        eyebrow.setObjectName('eyebrow')
        eyebrow.setAlignment(Qt.AlignmentFlag.AlignCenter)
        heading = QLabel('Хорошая история начинается здесь')
        heading.setObjectName('heading')
        heading.setWordWrap(True)
        heading.setAlignment(Qt.AlignmentFlag.AlignCenter)
        subtitle = QLabel('Откройте видео или музыку — или просто перетащите файл в окно.')
        subtitle.setObjectName('muted')
        subtitle.setWordWrap(True)
        subtitle.setAlignment(Qt.AlignmentFlag.AlignCenter)
        wel.addWidget(eyebrow)
        wel.addWidget(heading)
        wel.addWidget(subtitle)
        actions = QHBoxLayout()
        actions.setAlignment(Qt.AlignmentFlag.AlignCenter)
        actions.addWidget(self.button('Открыть файл', self.open_dialog, name='primary'))
        actions.addWidget(self.button('Открыть папку', self.open_folder))
        wel.addSpacing(12)
        wel.addLayout(actions)
        self.stack.addWidget(welcome)
        self.video = VideoWidget(self.mpv, self.player)
        self.video.render_error.connect(self.show_render_error, Qt.ConnectionType.QueuedConnection)
        self.video.ready.connect(self.on_video_ready, Qt.ConnectionType.QueuedConnection)
        self.stack.addWidget(self.video)

        self.sidebar = QFrame()
        self.sidebar.setObjectName('panel')
        self.sidebar.setMinimumWidth(210)
        self.sidebar.setMaximumWidth(290)
        side = QVBoxLayout(self.sidebar)
        label = QLabel('ПЛЕЙЛИСТ')
        label.setObjectName('eyebrow')
        side.addWidget(label)
        hint = QLabel('Файлы только в этом сеансе')
        hint.setObjectName('muted')
        side.addWidget(hint)
        self.list = QListWidget()
        self.list.setAccessibleName('Плейлист')
        self.list.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.list.itemDoubleClicked.connect(lambda item: self.play_item(item))
        side.addWidget(self.list, 1)
        sidebuttons = QHBoxLayout()
        sidebuttons.addWidget(self.button('Добавить', self.add_dialog))
        sidebuttons.addWidget(self.button('Убрать', self.remove_item, 'Убрать из списка, не удаляя файл'))
        side.addLayout(sidebuttons)
        middle.addWidget(self.sidebar)

        controls = QFrame()
        controls.setObjectName('controls')
        box = QVBoxLayout(controls)
        box.setContentsMargins(8, 12, 8, 2)
        self.title = QLabel('Ничего не воспроизводится')
        self.title.setObjectName('muted')
        self.title.setTextFormat(Qt.TextFormat.PlainText)
        self.title.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        box.addWidget(self.title)
        timeline = QHBoxLayout()
        self.elapsed = QLabel('0:00')
        self.elapsed.setMinimumWidth(45)
        timeline.addWidget(self.elapsed)
        self.seek = SeekSlider(Qt.Orientation.Horizontal)
        self.seek.setAccessibleName('Позиция воспроизведения')
        self.seek.setToolTip('Перемотка по времени')
        self.seek.setRange(0, 1000)
        self.seek.setEnabled(False)
        self.seek.sliderReleased.connect(self.seek_released)
        self.seek.clicked_position.connect(self.seek_released)
        timeline.addWidget(self.seek, 1)
        self.total = QLabel('0:00')
        self.total.setMinimumWidth(45)
        self.total.setAlignment(Qt.AlignmentFlag.AlignRight)
        timeline.addWidget(self.total)
        box.addLayout(timeline)
        row = QHBoxLayout()
        style = self.style()
        self.previous = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaSkipBackward), self.play_previous, 'Предыдущий файл')
        self.back = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaSeekBackward), lambda: self.relative_seek(-5), 'Назад на 5 секунд (←)')
        self.play_button = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaPlay), self.toggle_pause, 'Воспроизведение / пауза (Пробел)')
        self.forward = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaSeekForward), lambda: self.relative_seek(5), 'Вперёд на 5 секунд (→)')
        self.next = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaSkipForward), self.play_next, 'Следующий файл')
        for button in (self.previous, self.back, self.play_button, self.forward, self.next):
            row.addWidget(button)
        row.addSpacing(8)
        self.mute_button = self.icon_button(style.standardIcon(QStyle.StandardPixmap.SP_MediaVolume), self.toggle_mute, 'Выключить звук (M)')
        row.addWidget(self.mute_button)
        self.volume = QSlider(Qt.Orientation.Horizontal)
        self.volume.setAccessibleName('Громкость')
        self.volume.setRange(0, 100)
        self.volume.setValue(100)
        self.volume.setFixedWidth(90)
        self.volume.setToolTip('Громкость (↑ / ↓)')
        self.volume.valueChanged.connect(lambda value: self.set_property('volume', value))
        row.addWidget(self.volume)
        row.addStretch()
        self.speed = QComboBox()
        for rate in (0.5, 0.75, 1.0, 1.25, 1.5, 2.0):
            self.speed.addItem(f'{rate:g}×', rate)
        self.speed.setCurrentIndex(2)
        self.speed.setAccessibleName('Скорость воспроизведения')
        self.speed.setToolTip('Скорость воспроизведения')
        self.speed.currentIndexChanged.connect(lambda _: self.set_property('speed', self.speed.currentData()))
        row.addWidget(self.speed)
        self.track_button = QToolButton()
        self.track_button.setText('Дорожки')
        self.track_button.setToolTip('Звуковые дорожки и субтитры')
        self.track_button.setPopupMode(QToolButton.ToolButtonPopupMode.InstantPopup)
        self.track_menu = QMenu(self)
        self.track_menu.aboutToShow.connect(self.build_track_menu)
        self.track_button.setMenu(self.track_menu)
        row.addWidget(self.track_button)
        row.addWidget(self.button('Полный экран', self.toggle_fullscreen, 'Полный экран (F), выход (Esc)'))
        box.addLayout(row)
        layout.addWidget(controls)

    def icon_button(self, icon, callback, tooltip):
        button = self.button('', callback, tooltip, 'transport')
        button.setIcon(icon)
        button.setAccessibleName(tooltip)
        return button

    def shortcuts(self):
        bindings = {'Space': self.toggle_pause, 'Left': lambda: self.relative_seek(-5),
                    'Right': lambda: self.relative_seek(5), 'Up': lambda: self.change_volume(5),
                    'Down': lambda: self.change_volume(-5), 'F': self.toggle_fullscreen,
                    'Escape': self.leave_fullscreen, 'M': self.toggle_mute,
                    'Ctrl+O': self.open_dialog, '.': lambda: self.command('frame-step'),
                    ',': lambda: self.command('frame-back-step')}
        self._shortcuts = []
        for key, action in bindings.items():
            shortcut = QShortcut(QKeySequence(key), self)
            shortcut.setContext(Qt.ShortcutContext.WindowShortcut)
            shortcut.activated.connect(action)
            self._shortcuts.append(shortcut)

    def command(self, *args):
        # The GUI thread also owns the GL context: synchronous mpv commands on
        # that thread can stall rendering. mpv_command_node_async is safe here.
        try:
            future = self.player.command_async(*args)
            def completed(result):
                try:
                    result.result()
                except Exception as exc:
                    if not self.closing:
                        self.command_failed.emit(str(exc))
            future.add_done_callback(completed)
        except Exception as exc:
            self.show_command_error(str(exc))

    def show_command_error(self, message):
        if not self.closing:
            self.statusBar().showMessage(f'Ошибка libmpv: {message}', 6000)

    def set_property(self, name, value):
        # python-mpv's [] accesses options/, not runtime properties.
        self.command('set', name, value)

    def open_dialog(self):
        paths, _ = QFileDialog.getOpenFileNames(self, 'Открыть медиафайлы', '', 'Медиафайлы (*.mp4 *.m4v *.mkv *.mov *.webm *.avi *.mpeg *.mpg *.m2ts *.ogv *.mp3 *.flac *.ogg *.opus *.wav *.m4a *.aac);;Все файлы (*)')
        self.add_paths(paths, play=True)

    def add_dialog(self):
        paths, _ = QFileDialog.getOpenFileNames(self, 'Добавить файлы в плейлист')
        self.add_paths(paths, play=False)

    def open_folder(self):
        folder = QFileDialog.getExistingDirectory(self, 'Открыть папку')
        if not folder:
            return
        try:
            paths = folder_media(folder)
        except OSError as exc:
            QMessageBox.warning(self, 'Не удалось открыть папку', str(exc))
            return
        if not paths:
            QMessageBox.information(self, 'Папка пуста', 'В этой папке не найдено поддерживаемых медиафайлов.')
        self.add_paths(paths, play=True)

    def add_paths(self, paths, play=False):
        first = None
        for path in paths:
            path = os.path.abspath(os.path.expanduser(str(path)))
            if not os.path.isfile(path):
                QMessageBox.warning(self, 'Файл недоступен', f'Файл не найден или недоступен:\n{path}')
                continue
            item = QListWidgetItem(Path(path).name)
            item.setData(Qt.ItemDataRole.UserRole, path)
            item.setToolTip(path)
            self.list.addItem(item)
            first = first or item
        if play and first:
            self.play_item(first)

    def play_item(self, item):
        return self.play_path(item.data(Qt.ItemDataRole.UserRole), item)

    def play_path(self, path, item=None):
        if not os.path.isfile(path):
            QMessageBox.warning(self, 'Файл недоступен', f'Файл перемещён или удалён:\n{path}\n\nЕго можно убрать из плейлиста.')
            return False
        self._playback_generation += 1
        generation = self._playback_generation
        self._expected_entry_id = _LOAD_PENDING
        self._pending_ends.clear()
        self.current = item
        self.active_path = path
        self.ended = False
        if item is not None:
            self.detached_index = None
            self.list.setCurrentItem(item)
        self.title.setText(Path(path).name)
        self.title.setToolTip(path)
        self.stack.setCurrentWidget(self.video)
        self.paused = False
        self.set_property('pause', False)
        self._pending_load = (generation, path)
        if self.video.render_context:
            self.on_video_ready()
        elif self.video.failed:
            self._pending_load = None
            self.on_load_failed(generation, path, 'Видеоповерхность недоступна. Перезапустите программу после проверки OpenGL.')
            return False
        return True

    def on_video_ready(self):
        # mpv requires the render context to exist before loading video. Qt may
        # initialize QOpenGLWidget only after the window is shown/painted.
        if self.closing or not self._pending_load or not self.video.render_context:
            return
        generation, path = self._pending_load
        self._pending_load = None
        if generation != self._playback_generation:
            return
        try:
            future = self.player.command_async('loadfile', path, 'replace')
            def completed(result):
                try:
                    data = result.result()
                    entry_id = data.get('playlist_entry_id') if isinstance(data, dict) else None
                    if not self.closing:
                        self.load_succeeded.emit(generation, entry_id)
                except Exception as exc:
                    if not self.closing:
                        self.load_failed.emit(generation, path, str(exc))
            future.add_done_callback(completed)
        except Exception as exc:
            self.on_load_failed(generation, path, str(exc))

    def remove_item(self):
        row = self.list.currentRow()
        if row < 0:
            return
        item = self.list.item(row)
        if item is self.current:
            # Keep playing and retain control of a file removed from the list.
            self.current = None
            self.detached_index = row
        elif self.current is None and self.detached_index is not None and row < self.detached_index:
            self.detached_index -= 1
        self.list.takeItem(row)

    def play_previous(self):
        if self.current is not None:
            row = self.list.row(self.current) - 1
        elif self.detached_index is not None:
            row = self.detached_index - 1
        else:
            return False
        if 0 <= row < self.list.count():
            return self.play_item(self.list.item(row))
        return False

    def play_next(self):
        if self.current is not None:
            row = self.list.row(self.current) + 1
        elif self.detached_index is not None:
            row = self.detached_index
        else:
            return False
        if 0 <= row < self.list.count():
            return self.play_item(self.list.item(row))
        return False

    def toggle_pause(self):
        if self.active_path is not None:
            if self.ended:
                self.play_path(self.active_path, self.current)
            else:
                self.paused = not self.paused
                self.set_property('pause', self.paused)
        elif self.list.count():
            self.play_item(self.list.item(0))
        else:
            self.open_dialog()

    def relative_seek(self, seconds):
        if self.active_path is not None:
            self.command('seek', seconds, 'relative')

    def seek_released(self):
        if self.duration > 0:
            self.command('seek', self.seek.value() / 1000 * self.duration, 'absolute+exact')

    def change_volume(self, amount):
        self.volume.setValue(max(0, min(100, self.volume.value() + amount)))

    def toggle_mute(self):
        self.muted = not self.muted
        self.set_property('mute', self.muted)

    def toggle_fullscreen(self):
        self.showNormal() if self.isFullScreen() else self.showFullScreen()

    def leave_fullscreen(self):
        if self.isFullScreen():
            self.showNormal()

    def build_track_menu(self):
        self.track_menu.clear()
        try:
            tracks = self.tracks
            for kind, title, prop in (('audio', 'Звук', 'aid'), ('sub', 'Субтитры', 'sid')):
                menu = self.track_menu.addMenu(title)
                if kind == 'sub':
                    action = menu.addAction('Отключить')
                    action.triggered.connect(lambda _=False, p=prop: self.set_property(p, 'no'))
                found = False
                for track in tracks:
                    if track.get('type') != kind:
                        continue
                    found = True
                    track_id = track['id']
                    label = f"{track_id} · {track.get('lang') or 'без языка'}"
                    if track.get('title'):
                        label += ' · ' + str(track['title'])
                    action = menu.addAction(label)
                    action.setCheckable(True)
                    action.setChecked(bool(track.get('selected')))
                    action.triggered.connect(lambda _=False, p=prop, i=track_id: self.set_property(p, i))
                if not found:
                    menu.addAction('Нет дорожек').setEnabled(False)
            self.track_menu.addSeparator()
            self.track_menu.addAction('Открыть файл субтитров…', self.open_subtitles)
        except Exception as exc:
            self.track_menu.addAction(f'Не удалось получить дорожки: {exc}').setEnabled(False)

    def open_subtitles(self):
        path, _ = QFileDialog.getOpenFileName(self, 'Открыть субтитры', '', 'Субтитры (*.srt *.ass *.ssa *.vtt *.sub);;Все файлы (*)')
        if path:
            self.command('sub-add', path, 'select')

    def mpv_event(self, event):
        if event.event_id.value == self.mpv.MpvEventID.END_FILE:
            data = event.data
            self.playback_ended.emit(self._playback_generation, data.playlist_entry_id, data.reason, data.error)

    def on_load_succeeded(self, generation, entry_id):
        if not self.closing and generation == self._playback_generation:
            self._expected_entry_id = entry_id or None
            pending = tuple(self._pending_ends)
            self._pending_ends.clear()
            for pending_event in pending:
                self.on_ended(*pending_event)

    def on_load_failed(self, generation, path, message):
        if not self.closing and generation == self._playback_generation:
            self._expected_entry_id = None
            self._pending_ends.clear()
            self.ended = True
            self.play_button.setIcon(self.style().standardIcon(QStyle.StandardPixmap.SP_MediaPlay))
            QMessageBox.warning(self, 'Ошибка открытия', f'Не удалось открыть файл:\n{path}\n\n{message}')

    def on_ended(self, generation, entry_id, reason, error):
        if self.closing or generation != self._playback_generation:
            return
        if self._expected_entry_id is _LOAD_PENDING:
            self._pending_ends.append((generation, entry_id, reason, error))
            return
        if self._expected_entry_id is not None and entry_id and entry_id != self._expected_entry_id:
            return
        if reason == self.mpv.MpvEventEndFile.ERROR:
            self.ended = True
            self.play_button.setIcon(self.style().standardIcon(QStyle.StandardPixmap.SP_MediaPlay))
            QMessageBox.warning(self, 'Ошибка воспроизведения', 'Не удалось воспроизвести файл. Проверьте доступ к файлу и наличие нужных кодеков в установленном mpv.\n\nКод ошибки libmpv: ' + str(error))
        elif reason == self.mpv.MpvEventEndFile.EOF:
            self.ended = True
            if not self.play_next():
                self.play_button.setIcon(self.style().standardIcon(QStyle.StandardPixmap.SP_MediaPlay))

    def on_property(self, name, value):
        if self.closing:
            return
        if name == 'track-list':
            self.tracks = value or []
        elif name == 'duration':
            self.duration = value or 0
            self.total.setText(format_time(value))
            self.seek.setEnabled(self.duration > 0)
        elif name == 'time-pos':
            self.position = value or 0
            self.elapsed.setText(format_time(value))
            if not self.seek.isSliderDown():
                self.seek.setValue(round(min(1, self.position / self.duration) * 1000) if self.duration else 0)
        elif name == 'pause':
            self.paused = bool(value)
            icon = QStyle.StandardPixmap.SP_MediaPlay if value or self.ended else QStyle.StandardPixmap.SP_MediaPause
            self.play_button.setIcon(self.style().standardIcon(icon))
        elif name == 'volume' and value is not None:
            self.volume.blockSignals(True)
            self.volume.setValue(round(value))
            self.volume.blockSignals(False)
        elif name == 'mute':
            self.muted = bool(value)
            icon = QStyle.StandardPixmap.SP_MediaVolumeMuted if value else QStyle.StandardPixmap.SP_MediaVolume
            self.mute_button.setIcon(self.style().standardIcon(icon))

    def show_render_error(self, message):
        if self.closing:
            return
        self._pending_load = None
        self.ended = True
        self.play_button.setIcon(self.style().standardIcon(QStyle.StandardPixmap.SP_MediaPlay))
        QMessageBox.critical(self, 'Ошибка видеоповерхности', 'Не удалось создать OpenGL-поверхность для libmpv. Проверьте драйверы OpenGL и сеанс Wayland/X11.\n\n' + message)

    def dragEnterEvent(self, event):
        if event.mimeData().hasUrls() and all(url.isLocalFile() for url in event.mimeData().urls()):
            event.acceptProposedAction()

    def dropEvent(self, event):
        paths = [url.toLocalFile() for url in event.mimeData().urls() if url.isLocalFile()]
        self.add_paths(paths, play=True)
        event.acceptProposedAction()

    def help_dialog(self):
        QMessageBox.information(self, 'NexoraPlay · Справка',
            'Пробел — воспроизведение / пауза\n← / → — на 5 секунд назад / вперёд\n'
            '↑ / ↓ — громкость\nM — выключить звук\nF / Esc — полный экран / выход\n'
            'Ctrl+O — открыть файл\n, / . — кадр назад / вперёд (зависит от файла)\n\n'
            'Дважды нажмите на файл в плейлисте для воспроизведения. '
            'Удаление из плейлиста не удаляет файл с диска.\n\n'
            'Текущая версия хранит плейлист только до закрытия программы.')

    def closeEvent(self, event):
        if self.closing:
            super().closeEvent(event)
            return
        self.closing = True
        try:
            self.video.cleanup()
        except Exception as exc:
            print(f'NexoraPlay: ошибка освобождения видеоповерхности: {exc}', file=sys.stderr)
        finally:
            try:
                self.player.terminate()
            except Exception as exc:
                print(f'NexoraPlay: ошибка завершения libmpv: {exc}', file=sys.stderr)
        super().closeEvent(event)
