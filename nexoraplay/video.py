"""libmpv renders into Qt's OpenGL framebuffer, not a native child window.

The render API is independent of X11 window IDs, so the same path works under
Qt's Wayland and XCB backends. All render/free calls happen on the GUI thread
with the QOpenGLWidget context current.
"""
from PySide6.QtCore import Signal, Qt
from PySide6.QtOpenGLWidgets import QOpenGLWidget

from .framegate import FrameGate


class VideoWidget(QOpenGLWidget):
    frame_ready = Signal()
    render_error = Signal(str)
    ready = Signal()

    def __init__(self, mpv_module, player, parent=None):
        super().__init__(parent)
        self.mpv_module = mpv_module
        self.player = player
        self.render_context = None
        self.get_proc = None
        self.failed = False
        self.frame_gate = FrameGate()
        self.frame_ready.connect(self.schedule_update, Qt.ConnectionType.QueuedConnection)
        self.setMinimumSize(320, 180)

    def initializeGL(self):
        try:
            context = self.context()
            context.aboutToBeDestroyed.connect(self.cleanup)
            # Keep the ctypes callback alive until the render context is freed.
            self.get_proc = self.mpv_module.MpvGlGetProcAddressFn(
                lambda _ctx, name: int(context.getProcAddress(name) or 0))
            self.render_context = self.mpv_module.MpvRenderContext(
                self.player, 'opengl', opengl_init_params={'get_proc_address': self.get_proc})
            self.failed = False
            self.frame_gate.open()
            self.render_context.update_cb = self.request_update
            self.ready.emit()
        except Exception as exc:
            self.failed = True
            self.render_error.emit(str(exc))

    def request_update(self):
        # This can run on an mpv thread. Queue at most one GUI notification.
        if self.frame_gate.request():
            try:
                self.frame_ready.emit()
            except RuntimeError:
                self.frame_gate.close()

    def schedule_update(self):
        if self.frame_gate.consume():
            self.update()

    def paintGL(self):
        if not self.render_context:
            return
        try:
            ratio = self.devicePixelRatioF()
            self.render_context.render(opengl_fbo={'fbo': self.defaultFramebufferObject(),
                                                   'w': round(self.width() * ratio),
                                                   'h': round(self.height() * ratio)},
                                       flip_y=True)
        except Exception as exc:
            if not self.failed:
                self.failed = True
                self.render_error.emit(str(exc))

    def cleanup(self):
        self.frame_gate.close()
        if self.render_context:
            self.makeCurrent()
            try:
                # python-mpv replaces its ctypes wrapper when setting update_cb.
                # Keep the previous wrapper alive until it is unregistered.
                context = self.render_context
                self.render_context = None
                old_callback = getattr(context, '_update_fn_wrapper', None)
                try:
                    context.update_cb = None
                finally:
                    context.free()
                    self.get_proc = None
                    del old_callback
            finally:
                self.doneCurrent()
