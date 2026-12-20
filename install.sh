#!/bin/sh
# User-local installation. Does not remove media, settings or the old Python venv.
set -eu
command -v cargo >/dev/null || { echo 'Не найден cargo. Установите пакет rust.' >&2; exit 1; }
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DATA_HOME=${XDG_DATA_HOME:-"$HOME/.local/share"}
BIN_HOME="$HOME/.local/bin"
APP_HOME="$DATA_HOME/nexoraplay-rust"
DESKTOP_ID=io.github.loukiz123_maker.NexoraPlay
LAUNCHER="$BIN_HOME/nexoraplay"
if [ -L "$LAUNCHER" ] || { [ -e "$LAUNCHER" ] && ! grep -q 'NEXORAPLAY MANAGED LAUNCHER' "$LAUNCHER"; }; then
    echo "Отказ от перезаписи чужого файла: $LAUNCHER" >&2; exit 1
fi
if [ -L "$APP_HOME" ] || [ -L "$APP_HOME/bin" ] || [ -L "$APP_HOME/bin/nexoraplay" ] || [ -L "$APP_HOME/.nexoraplay-managed" ]; then
    echo "Отказ от установки в символическую ссылку: $APP_HOME" >&2; exit 1
fi
if [ -e "$APP_HOME/bin/nexoraplay" ] && [ ! -f "$APP_HOME/.nexoraplay-managed" ]; then
    echo "Отказ от перезаписи чужого файла: $APP_HOME/bin/nexoraplay" >&2; exit 1
fi
(cd "$ROOT" && cargo build --release --locked)
mkdir -p "$APP_HOME/bin" "$BIN_HOME" "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps"
# Build and install first, before updating the launcher used by KDE.
binary_tmp=$(mktemp "$APP_HOME/bin/.nexoraplay.XXXXXXXX")
trap 'rm -f "$binary_tmp"' EXIT HUP INT TERM
install -m 755 "$ROOT/target/release/nexoraplay" "$binary_tmp"
mv -f "$binary_tmp" "$APP_HOME/bin/nexoraplay"
trap - EXIT HUP INT TERM
: > "$APP_HOME/.nexoraplay-managed"
tmp=$(mktemp "$BIN_HOME/.nexoraplay.XXXXXXXX")
trap 'rm -f "$tmp"' EXIT HUP INT TERM
shell_path=$(printf '%s' "$APP_HOME/bin/nexoraplay" | sed "s/'/'\\\\''/g")
printf '#!/bin/sh\n# NEXORAPLAY MANAGED LAUNCHER\nexec '\''%s'\'' "$@"\n' "$shell_path" > "$tmp"
chmod 755 "$tmp"
mv -f "$tmp" "$LAUNCHER"
trap - EXIT HUP INT TERM
# The desktop Exec field has its own escaping rules, not shell quoting.
if [ -L "$DATA_HOME/applications/$DESKTOP_ID.desktop" ] || [ -L "$DATA_HOME/icons/hicolor/scalable/apps/$DESKTOP_ID.svg" ]; then
    echo 'Отказ от перезаписи ярлыка или иконки через символическую ссылку.' >&2; exit 1
fi
desktop_path=$(printf '%s' "$LAUNCHER" | sed -e 's/\\/\\\\\\\\/g' -e 's/"/\\\\"/g' -e 's/`/\\\\`/g' -e 's/[$]/\\\\$/g' -e 's/%/%%/g')
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
        Exec=*) printf 'Exec="%s" %%f\n' "$desktop_path" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$ROOT/data/$DESKTOP_ID.desktop" > "$DATA_HOME/applications/$DESKTOP_ID.desktop"
install -m 644 "$ROOT/data/$DESKTOP_ID.svg" "$DATA_HOME/icons/hicolor/scalable/apps/$DESKTOP_ID.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_HOME/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
printf '\nNexoraPlay установлен: %s\nЗапустите его из меню KDE или через указанный путь.\n' "$LAUNCHER"
