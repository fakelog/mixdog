# Mixdog Flatpak

This manifest packages the official Mixdog Desktop 1.5.5 release for `x86_64`
and `aarch64`. It checks the SHA-256 of the `.deb` for the build architecture
and copies the Electron app, bundled core, and icons. The Freedesktop SDK
provides development tools such as Git and Python. Zypak runs Electron through
the Flatpak sandbox.

## Build and install

Install `flatpak` and `flatpak-builder`, then run these commands from the
repository root on the target architecture.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
mkdir -p apps/desktop/dist
flatpak-builder --user --install-deps-from=flathub --force-clean \
  --state-dir=apps/desktop/dist/flatpak-state \
  --repo=apps/desktop/dist/flatpak-repo --default-branch=stable \
  apps/desktop/dist/flatpak-build apps/desktop/flatpak/io.mixdog.desktop.yml
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  apps/desktop/dist/flatpak-repo \
  "apps/desktop/dist/Mixdog-1.5.5-$(flatpak --default-arch).flatpak" io.mixdog.desktop stable
flatpak install --user "apps/desktop/dist/Mixdog-1.5.5-$(flatpak --default-arch).flatpak"
flatpak run io.mixdog.desktop
```

Add `--disable-rofiles-fuse` to `flatpak-builder` when FUSE mounts are unavailable.

## Project access

The Flatpak keeps its profile under `~/.var/app/io.mixdog.desktop`. To let Mixdog
use a local project at its original path, grant access to that directory when
launching the app.

```sh
flatpak run --filesystem=/absolute/path/to/project io.mixdog.desktop
```

Shell commands run inside the Flatpak and use the tools available in its
runtime. Features that need host integration, such as installing a GNOME Shell
extension or using `/dev/uinput`, require separate host setup. Update Mixdog by
installing a newer Flatpak bundle.
