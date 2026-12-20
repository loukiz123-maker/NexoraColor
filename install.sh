#!/bin/sh
# Installs only NexoraColor for the current user; never removes media or settings.
set -eu
command -v cargo >/dev/null || { echo 'Не найден cargo. Установите пакет rust.' >&2; exit 1; }
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DATA_HOME=${XDG_DATA_HOME:-"$HOME/.local/share"}
BIN_HOME="$HOME/.local/bin"
APP_HOME="$DATA_HOME/nexoracolor"
ID=io.github.loukiz123_maker.NexoraColor
LAUNCHER="$BIN_HOME/nexoracolor"
if [ -L "$LAUNCHER" ] || { [ -e "$LAUNCHER" ] && ! grep -q 'NEXORACOLOR MANAGED LAUNCHER' "$LAUNCHER"; }; then
    echo "Отказ от перезаписи чужого файла: $LAUNCHER" >&2; exit 1
fi
if [ -L "$APP_HOME" ] || [ -L "$APP_HOME/bin" ] || [ -L "$APP_HOME/bin/nexoracolor" ] || [ -L "$APP_HOME/.nexoracolor-managed" ]; then
    echo "Отказ от установки через символическую ссылку: $APP_HOME" >&2; exit 1
fi
if [ -e "$APP_HOME/bin/nexoracolor" ] && [ ! -f "$APP_HOME/.nexoracolor-managed" ]; then
    echo "Отказ от перезаписи чужого файла: $APP_HOME/bin/nexoracolor" >&2; exit 1
fi
if [ -L "$DATA_HOME/applications/$ID.desktop" ] || [ -L "$DATA_HOME/icons/hicolor/scalable/apps/$ID.svg" ]; then
    echo 'Отказ от перезаписи ярлыка или иконки через символическую ссылку.' >&2; exit 1
fi
if { [ -e "$DATA_HOME/applications/$ID.desktop" ] || [ -e "$DATA_HOME/icons/hicolor/scalable/apps/$ID.svg" ]; } && [ ! -f "$APP_HOME/.nexoracolor-managed" ]; then
    echo 'Отказ от перезаписи существующего ярлыка или иконки без отметки установленного NexoraColor.' >&2; exit 1
fi
(cd "$ROOT" && cargo build --release --locked)
mkdir -p "$APP_HOME/bin" "$BIN_HOME" "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps"
tmp=$(mktemp "$APP_HOME/bin/.nexoracolor.XXXXXXXX")
trap 'rm -f "$tmp"' EXIT HUP INT TERM
install -m 755 "$ROOT/target/release/nexoracolor" "$tmp"
mv -f "$tmp" "$APP_HOME/bin/nexoracolor"
: > "$APP_HOME/.nexoracolor-managed"
tmp=$(mktemp "$BIN_HOME/.nexoracolor.XXXXXXXX")
shell_path=$(printf '%s' "$APP_HOME/bin/nexoracolor" | sed "s/'/'\\\\''/g")
printf '#!/bin/sh\n# NEXORACOLOR MANAGED LAUNCHER\nexec '\''%s'\'' "$@"\n' "$shell_path" > "$tmp"
chmod 755 "$tmp"
mv -f "$tmp" "$LAUNCHER"
trap - EXIT HUP INT TERM
desktop_path=$(printf '%s' "$LAUNCHER" | sed -e 's/\\/\\\\\\\\/g' -e 's/"/\\\\"/g' -e 's/`/\\\\`/g' -e 's/[$]/\\\\$/g' -e 's/%/%%/g')
while IFS= read -r line || [ -n "$line" ]; do
 case "$line" in Exec=*) printf 'Exec="%s" %%f\n' "$desktop_path";; *) printf '%s\n' "$line";; esac
done < "$ROOT/data/$ID.desktop" > "$DATA_HOME/applications/$ID.desktop"
install -m 644 "$ROOT/data/$ID.svg" "$DATA_HOME/icons/hicolor/scalable/apps/$ID.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_HOME/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" >/dev/null 2>&1 || true
printf 'NexoraColor установлен: %s\n' "$LAUNCHER"
