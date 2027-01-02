# Install SC7Vitals on COSMIC

The prebuilt packages target Pop!_OS 26.04 on x86-64 with glibc 2.39 or newer. Required library versions can vary across distributions. For four panes use a COSMIC Wayland login with stock `/usr/bin/cosmic-files`. Vitals includes a private compositor, matching IPC client and clipboard bridge. No system Sway installation is needed. GPU and fan readings depend on the available drivers and sensors.

## Compatibility and support

| Tier | Environment | Scope |
| --- | --- | --- |
| 1 | Pop!_OS with COSMIC, x86-64 | Primary target. The 26.04 packages use system GTK 3, Python 3.10+ and stock COSMIC Files. See the [compatibility matrix](COMPATIBILITY.md) for the test scope. |
| 2 | Other COSMIC distributions | Best effort. Use the per-user check and the local build path for different libraries. Package names and Files paths can vary. |
| Community | Other desktops, distributions and CPU architectures | Try the GTK dashboard or build locally. The four-pane workspace requires a compatible Wayland desktop and COSMIC Files. |

The prebuilt package needs no compiler or GPU management utilities at runtime. Virtual graphics can verify the interface and missing-counter handling. Physical fan readings, driver telemetry, NVML and GPU workloads need real hardware. Missing readings appear as unavailable.

## Install one copy

Choose **one** method. A per-user launcher takes precedence over a system launcher with the same name. Keep your previous package in case you need to roll back.

Download a package and the matching `SHA256SUMS` from [SC7Vitals 1.1.0](https://github.com/SC7Labs/SC7Vitals/releases/tag/v1.1.0). Save both in a new folder. Open a terminal there and run the following check.

```sh
sha256sum --check --ignore-missing SHA256SUMS
```

Look for the exact package name followed by `OK`. Stop if the file is missing from the output or verification fails. A checksum verifies that the contents match the manifest. Starting with 1.0.2, GitHub also signs a release attestation. If your GitHub CLI supports release verification, use the following commands to verify the tag and the exact file you downloaded. Substitute the archive name for the Debian filename when using the per-user package.

```sh
gh release verify v1.1.0 --repo SC7Labs/SC7Vitals
gh release verify-asset v1.1.0 sc7vitals_1.1.0_amd64.deb --repo SC7Labs/SC7Vitals
```

The attestation binds the asset to the GitHub release. It does not establish how the binary was compiled.

### Pop!_OS package

Double-click `sc7vitals_1.1.0_amd64.deb` in COSMIC Files. Choose **Install** in COSMIC Store and review the authorization prompt. The system may describe a local package as untrusted. Authenticate only if you trust the download and have verified the file.

If Store cannot open the file, use APT from the download folder. Review any dependency changes before confirming.

```sh
sudo apt install ./sc7vitals_1.1.0_amd64.deb
```

The Debian package is named `sc7vitals`. The command remains `sc7-vitals`. The package manager installs for all accounts and handles dependencies. The application runs as your regular user. The package provides `/usr/bin/sc7-vitals`, a private runtime under `/usr/lib/sc7-vitals/`, desktop integration and guides under `/usr/share/doc/sc7vitals/`. It has no maintainer scripts. Settings and login preferences belong to each account.

### Per-user archive

Use `SC7Vitals-1.1.0-x86_64-unknown-linux-gnu.tar.gz` from the release assets. The source archive requires build tools. Extract it into a new folder using Files. Open a terminal in the extracted folder. These commands require no administrator privileges.

```sh
./install.sh --check
./install.sh
```

The first command is an optional read-only check. Installation repeats it automatically, checks the files against the included inventory and refreshes your App Library and document associations. Keep the folder for its uninstaller. The installer uses Bash, Python 3.10+, `desktop-file-utils` and `shared-mime-info`. The program uses GTK 3 and the Wayland runtime libraries. The prebuilt package does not fetch or compile code.

### Check your desktop

Open **SC7Vitals** in the App Library. Look for stock Files at the top right. Check [storage, per-core load and cooling](USER_GUIDE.md#read-the-lower-right-pane) at the bottom right. Open a test document and confirm that your usual viewer opens on the desktop. Press **Ctrl+,** in a monitoring panel to adjust refresh, startup at login, clipboard sharing and the starting folder. Use **Ctrl+S** to save the visible history and open it again from Files. Check the [user guide](USER_GUIDE.md) before sharing a recording.

## Adjustments

| What you see | What to do |
| --- | --- |
| Only one dashboard | Sign into COSMIC on Wayland and check that your distribution provides `/usr/bin/cosmic-files`. Run `sc7-vitals --workspace` in a terminal to see startup errors. Use `--dashboard` for telemetry alone. |
| Missing installer command | Install `desktop-file-utils` for `update-desktop-database`, `shared-mime-info` for `update-mime-database` or your distribution’s Python 3 package. Run the check again. |
| Missing library, older glibc or different CPU | Use the matching distribution package or [build locally](#build-from-source). Avoid replacing system libraries by hand. The check inspects direct dependencies. The desktop and drivers still need a launch test. |
| Terminal cannot find Vitals | Use `~/.local/bin/sc7-vitals` for the per-user install or `/usr/bin/sc7-vitals` for the Debian package. The App Library entry uses an absolute path. |
| Files opens at Home | Choose a readable starting folder in Settings and reopen Vitals. Paths that no longer exist fall back to Home. |
| Missing GPU, temperatures or fan speeds | Check driver support and readable counters under the normal desktop account. Some boards expose no RPM. **Ctrl+I** shows actual refresh rates. Do not run Vitals as root. |
| High load on a smaller system | Start with the default 300 / 500 ms settings. Try Economy or slower refresh. Fast presets cannot make a sensor deliver fresh data sooner. |
| Edited file or receipt warning | Keep the original files and inspect the reported location. Use dedicated Vitals settings and bookmark folders. Links to another app’s folders are refused. Use the same XDG directories and matching uninstaller. Back up any manual edits before restoring an owned file. |
| Clipboard sharing unavailable | Check that the desktop supports the Wayland clipboard protocol. Press **Ctrl+Shift+C** to toggle sharing. Try opening the document directly in Files. |

## Per-user files

| Type | Default location |
| --- | --- |
| Executable | `~/.local/bin/sc7-vitals` |
| App entry and icon | `~/.local/share/applications/dev.sc7labs.vitals.desktop` and `~/.local/share/icons/hicolor/scalable/apps/dev.sc7labs.vitals.svg` |
| MIME definition | `~/.local/share/mime/packages/dev.sc7labs.vitals.xml` |
| Workspace and receipt | `~/.local/share/sc7-vitals/workspace/` and `~/.local/share/sc7-vitals/install.json` |
| Preferences and bookmark offsets | `~/.config/sc7-vitals/` |
| Optional desktop login entry | `~/.config/autostart/dev.sc7labs.vitals.desktop` |
| Documents | `SC7Vitals` under the XDG Documents directory |

The installation honors `XDG_BIN_HOME`, `XDG_DATA_HOME` and `XDG_CONFIG_HOME`. Changing their values between operations can leave a previous copy in place. Keep the receipt with the installed files. The installer checks existing files against its recorded hashes and refuses to replace edited or unrelated content.

## Upgrade, migration and rollback

Save history and let any Files transfers finish before closing Vitals. Back up your settings first. When changing install methods, disable **Start at boot**, remove the old installation and then re-enable your preference in the replacement. The two methods share your profile.

Upgrading from 1.0.0, 1.0.1 or 1.0.2 to 1.1.0 with the same installation method keeps your startup preference and refresh interval, including 100 ms. To check both after the upgrade, press **Ctrl+,** in a monitoring pane.

**Recording compatibility.** Keep the originals if you plan to roll back. Version 1.1.0 opens earlier recordings. Its drive space readings are new optional fields, which 1.0.2 ignores. 1.0.0 and 1.0.1 require fields that newer recordings omit.

### System package

**Upgrading from a preview?** The Debian package `sc7vitals` replaces and conflicts with the legacy package `sc7-vitals`. APT may propose removing the old package as part of installation. Review that change before confirming. The executable, settings paths and desktop ID stay the same. If you used a per-user installer, follow the per-user instructions below instead.

- **Upgrade** by opening the newer verified package in COSMIC Store or installing it with APT.
- **Roll back** by turning off startup and installing a saved, compatible package with APT. Replace the example filename in `sudo apt install --allow-downgrades ./previous-version.deb` with your verified file. To return to a legacy package with the old name, remove `sc7vitals` first and then install the verified older file. Review the proposed changes before confirming. Open Vitals and restore your login choice.
- **Remove** by turning off startup in each account that enabled it, then using the package manager or `sudo apt remove sc7vitals`. System removal leaves user profiles, recordings and any remaining per-user startup entries in place.

### Per-user archive

- **Upgrade** by extracting the new package into its own folder and running `./install.sh` under the same account and XDG paths. Keep the new folder for removal. Existing preferences, bookmarks, recordings and login choices stay in place.
- **Roll back** by running the compatible older archive's `./install.sh` in its extracted folder. If it cannot read the current receipt, use the current version's `./uninstall.sh` first. Restore your login choice after reinstalling. Releases through 1.0.2 use wlroots 0.17 and need the uninstall step. Previews through 0.2.0-rc.3 require the uninstall step and a system `swaymsg`. Older versions may have smaller recording limits.
- **Remove** by running `./uninstall.sh` from the matching package. It removes owned files and a recognized Vitals login entry while preserving recordings and preferences. If ownership checks fail, back up any edits and inspect the affected paths.

### Checking the running workspace

Run `sc7-vitals --status` to check the primary workspace. Save your history and finish file transfers before requesting shutdown with `sc7-vitals --stop`. Confirm that the session has exited. Check separate dashboards, replays and `--new-window` sessions individually.

## Build from source

Build on Linux using Rust 1.92 or newer, Cargo, GTK 3 development headers, Python, Bash and a native compiler. Example package names on Debian-family systems follow.

```text
build-essential binutils git tar python3 pkg-config meson ninja-build libgtk-3-dev
libwayland-dev libwayland-bin wayland-protocols libxkbcommon-dev libdrm-dev
libpixman-1-dev libegl-dev libgbm-dev libgles-dev libjson-c-dev libevdev-dev
libpcre2-dev libcairo2-dev libpango1.0-dev libinput-dev desktop-file-utils
shared-mime-info libglib2.0-bin
```

Run the following commands in the extracted source tree.

```sh
./install.sh --check
./install.sh
```

The check reads the local toolchain, development packages and license inputs without fetching or building. The setup expects Meson 1.3+, Wayland server 1.24+, wayland-protocols 1.47+, libdrm 2.4.129+, Pixman 0.46+, xkbcommon 1.8+ and GBM 21.1+. Set `MESON` to an executable path if necessary. Set `LGPL21_PATH` to a complete copy of LGPL 2.1 when your distribution lacks the common-licenses file. To limit parallel work, use `JOBS=2 CARGO_BUILD_JOBS=2 ./install.sh`.

The build downloads locked Rust dependencies and exports two pinned upstream Git revisions for Sway and wlroots. It applies the included patches without changing an installed system compositor. On an offline workstation with a prepared Cargo cache, set `CARGO_NET_OFFLINE=true` and `VITALS_VENDOR_DIR` to a folder containing local Git repositories named `sway` and `wlroots` with the pinned objects.

For release maintainers, `./scripts/release.sh` runs checks and stages local review archives. Add `--deb` on a matching Debian-family build system. Packaging also needs the matching Rust documentation component, AppStream tools and, for Debian, `dpkg-dev` and `xz-utils`. The script never publishes.

## Dependency and notice inventory

[SC7Labs](https://sc7labs.dev) provides SC7Vitals under the included MIT license. The compositor uses pinned Sway and wlroots revisions with SC7Labs patches. Their licenses, applicable cursor notices, Wayland protocol notices and the two KDE protocol source definitions with the LGPL 2.1 text are collected in the platform archive's `target/workspace/NOTICES.txt`. Keep this file with the compositor. `THIRD_PARTY_NOTICES.txt` includes notices for the locked Rust target graph. The platform package also records target, crate names, versions, declared licenses, native revisions, patch digests and runtime file hashes in `DEPENDENCIES.json`. The corresponding source carries `Cargo.lock` and the patches.

The prebuilt packages also include the Rust library notices in `COPYRIGHT-library.html`. The OS supplies GTK, system libraries, Python, optional GPU drivers and COSMIC Files. Check library compatibility and reconcile notices against each target toolchain before distribution. The inventory describes build inputs. It does not establish legal clearance, advisory status or deployment approval.
