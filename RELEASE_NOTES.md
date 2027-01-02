# SC7Vitals 1.1.0

**SC7Vitals — Linux system monitoring for COSMIC** · by [SC7Labs](https://sc7labs.dev)

SC7Vitals puts live hardware graphs and a process list alongside COSMIC Files. Pause a graph to see the busiest processes and sensor readings at that moment. Save a recording and open it again from Files.

## Changes in 1.1.0

- **Space on each drive.** Storage shows used and total space, the percentage and a bar for every drive. Encrypted (LUKS) and logical (LVM) volumes are followed to their drive, and each filesystem counts once. A filesystem that spans several drives is not assigned to any of them.
- **Steady rows.** Rows in Thermals, Storage and Cooling stay when a single reading is missing. Drives keep the order of their names.
- **Newer compositor.** The included compositor is now wlroots 0.20.3 and Sway 1.12.
- **Interrupted installation.** If the per-user installer is ended partway through, run it again. It no longer refuses the files it had already written.
- **Documentation.** The README and user guide now describe every feature.

## Compatibility

The packages need newer libraries than 1.0.2 did: **libwayland 1.24 or newer**, Pixman 0.44, Cairo 1.10 and Pango 1.44.3, besides glibc 2.39, GTK 3 and Python 3.10. Pop!_OS 26.04 and Ubuntu 26.04 have them. Ubuntu 24.04 does not, so keep 1.0.2 there. APT refuses the Debian package where a library is too old, and `./install.sh --check` says it for the archive.

**Going back to 1.0.2.** With the per-user archive, run the 1.1.0 `./uninstall.sh` first, then the 1.0.2 `./install.sh`. Preferences and recordings stay. For the Debian package, see [upgrade, migration and rollback](docs/DEPLOYMENT.md#upgrade-migration-and-rollback).

**Recording compatibility.** Version 1.1.0 opens earlier recordings. It only adds optional drive space fields, which 1.0.2 ignores. 1.0.0 and 1.0.1 require fields that recordings since 1.0.2 omit.

## Known limits

On displays scaled above 100% (tested at 125%, 150% and 200%) the layout is correct, but the four panes are drawn at normal resolution and then enlarged, so text looks softer. Version 1.0.2 does the same. The single window (`sc7-vitals --dashboard`) does not pass through the included compositor, so this does not apply to it.

## Install

Choose one package from [GitHub Releases](https://github.com/SC7Labs/SC7Vitals/releases/tag/v1.1.0) and [check its SHA-256](docs/DEPLOYMENT.md#install-one-copy).

- **Pop!_OS with COSMIC on x86-64** — Double-click `sc7vitals_1.1.0_amd64.deb` in Files. Choose **Install** in COSMIC Store and review the authorization prompt.
- **Your account only** — Extract `SC7Vitals-1.1.0-x86_64-unknown-linux-gnu.tar.gz`. Open a terminal in the extracted folder and run `./install.sh` without sudo. Keep the folder for removal.

Open **Applications** and search for **SC7Vitals**. The four-pane workspace needs a COSMIC Wayland session and stock COSMIC Files. The packages include the compositor and clipboard bridge. GPU readings depend on the installed driver.

## Highlights

- Follow individual CPU cores and compare temperature histories with fan speeds. Press **Ctrl+T** to see the full sensor list.
- Track GPU load and VRAM alongside processes, memory, storage and uptime. A dash marks a missing reading.
- Choose faster sampling down to 50 ms, or use Economy to reduce background work. Actual update rates depend on the hardware and drivers.
- Open documents from the upper-right Files tile in your usual desktop applications. **Ctrl+Shift+C** toggles clipboard sharing, which starts on.
- Press **Ctrl+,** in a monitoring pane to choose a starting folder, change sampling or enable startup at desktop login. Automatic startup is off by default.
- Press **Ctrl+S** to save a recording or **Ctrl+E** for a redacted copy. Review any recording before sharing it.

## Tested scope

The [primary target](docs/COMPATIBILITY.md) is Pop!_OS 26.04 with COSMIC 1.12 on x86-64. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported. The clean virtual machine desktop checks were made with 1.0.0 and have not been repeated for 1.1.0.

Before upgrading, save any history, finish file transfers and close Vitals. Use the same installation method and keep your previous package. See the [user guide](docs/USER_GUIDE.md).
