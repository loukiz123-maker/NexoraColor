import sys


def main():
    try:
        from PySide6.QtCore import QCoreApplication
        from PySide6.QtGui import QIcon
        from PySide6.QtWidgets import QApplication, QMessageBox
    except ImportError as exc:
        print('NexoraPlay: не удалось загрузить PySide6 / Qt. Установите пакет pyside6 и системные библиотеки OpenGL.', file=sys.stderr)
        print(str(exc), file=sys.stderr)
        return 1

    QCoreApplication.setOrganizationName('Nexora')
    QCoreApplication.setApplicationName('NexoraPlay')
    QCoreApplication.setApplicationVersion('0.1.0')
    app = QApplication(sys.argv)
    app.setDesktopFileName('io.github.loukiz123_maker.NexoraPlay')
    app.setWindowIcon(QIcon.fromTheme('io.github.loukiz123_maker.NexoraPlay'))
    try:
        import mpv
    except (ImportError, OSError) as exc:
        message = ('Не удалось загрузить libmpv или python-mpv. Установите mpv и python-mpv; '
                   'инструкция находится в README.md.\n\n' + str(exc))
        print('NexoraPlay: ' + message, file=sys.stderr)
        QMessageBox.critical(None, 'NexoraPlay — отсутствует зависимость', message)
        return 1
    import locale
    locale.setlocale(locale.LC_NUMERIC, 'C')
    from .window import MainWindow
    try:
        window = MainWindow(mpv)
    except Exception as exc:
        message = 'Не удалось запустить libmpv. Проверьте установку mpv и драйверов OpenGL.\n\n' + str(exc)
        print('NexoraPlay: ' + message, file=sys.stderr)
        QMessageBox.critical(None, 'NexoraPlay', message)
        return 1
    window.show()
    # KDE passes local files via %F. Never interpret these as URLs or mpv options.
    if len(sys.argv) > 1:
        window.add_paths(sys.argv[1:], play=True)
    return app.exec()


if __name__ == '__main__':
    sys.exit(main())
