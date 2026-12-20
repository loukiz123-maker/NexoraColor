#!/bin/sh
# Install for the current user; media and user configuration are never removed.
set -eu
command -v python3 >/dev/null || { echo 'Требуется python3.' >&2; exit 1; }
python3 -c 'import PySide6' 2>/dev/null || { echo 'Установите системный пакет pyside6 (Qt 6 для Python).' >&2; exit 1; }
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DATA_HOME=${XDG_DATA_HOME:-"$HOME/.local/share"}
BIN_HOME=${HOME}/.local/bin
APP_HOME="$DATA_HOME/nexoraplay"
DESKTOP_ID=io.github.loukiz123_maker.NexoraPlay
mkdir -p "$APP_HOME" "$BIN_HOME" "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps"
if [ -e "$BIN_HOME/nexoraplay" ] && ! grep -q 'NEXORAPLAY MANAGED LAUNCHER' "$BIN_HOME/nexoraplay"; then
    echo "Отказ от перезаписи чужого файла: $BIN_HOME/nexoraplay" >&2; exit 1
fi
python3 -m venv --system-site-packages "$APP_HOME/venv"
"$APP_HOME/venv/bin/python" -m pip install 'python-mpv>=1.0.8,<2' 'setuptools>=61' wheel
"$APP_HOME/venv/bin/python" -m pip install --no-deps --no-build-isolation "$ROOT"
# Generate quoted desktop Exec and launcher without shell interpolation of paths.
"$APP_HOME/venv/bin/python" - "$BIN_HOME/nexoraplay" "$APP_HOME/venv/bin/nexoraplay" "$ROOT/data/$DESKTOP_ID.desktop" "$DATA_HOME/applications/$DESKTOP_ID.desktop" <<'PY'
import os, shlex, sys
launcher, executable, source, target = sys.argv[1:]
with open(launcher, 'w', encoding='utf-8') as f:
    f.write('#!/bin/sh\n# NEXORAPLAY MANAGED LAUNCHER\nexec ' + shlex.quote(executable) + ' "$@"\n')
os.chmod(launcher, 0o755)
# Desktop Exec uses double quotes and backslash escaping, not shell quoting.
quoted = '"' + launcher.replace('\\', '\\\\').replace('"', '\\"').replace('`', '\\`').replace('$', '\\$').replace('%', '%%') + '"'
with open(source, encoding='utf-8') as f:
    data = f.read().replace('Exec=nexoraplay %F', 'Exec=' + quoted + ' %F')
with open(target, 'w', encoding='utf-8') as f:
    f.write(data)
PY
install -m 644 "$ROOT/data/$DESKTOP_ID.svg" "$DATA_HOME/icons/hicolor/scalable/apps/$DESKTOP_ID.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_HOME/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
printf '\nNexoraPlay установлен для текущего пользователя. Откройте его из меню KDE или запустите %s/nexoraplay\n' "$BIN_HOME"
