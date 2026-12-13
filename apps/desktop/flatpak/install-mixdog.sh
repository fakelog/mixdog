#!/usr/bin/env bash
set -euo pipefail

ar p mixdog.deb data.tar.xz | tar -xJf - ./opt/Mixdog ./usr/share/icons/hicolor

install -d /app/lib
mv ./opt/Mixdog /app/lib/mixdog
# The release updater targets native packages. Flatpak owns updates to /app.
rm /app/lib/mixdog/resources/app-update.yml /app/lib/mixdog/resources/package-type

for icon in ./usr/share/icons/hicolor/*/apps/mixdog-desktop.png; do
  size=${icon#./usr/share/icons/hicolor/}
  size=${size%%/*}
  install -Dm644 "$icon" "/app/share/icons/hicolor/$size/apps/io.mixdog.desktop.png"
done

install -Dm755 mixdog /app/bin/mixdog
install -Dm644 io.mixdog.desktop.desktop /app/share/applications/io.mixdog.desktop.desktop
install -Dm644 io.mixdog.desktop.metainfo.xml /app/share/metainfo/io.mixdog.desktop.metainfo.xml
