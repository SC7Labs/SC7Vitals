# SC7Vitals 1.0.2

**SC7Vitals — Linux system monitoring for COSMIC** · by [SC7Labs](https://sc7labs.dev)

SC7Vitals puts live hardware graphs and a process list alongside COSMIC Files. Pause a graph to see the busiest processes and sensor readings at that moment. Save a recording and open it again from Files.

## Changes in 1.0.2

- Removed the retired background collector, its polling worker and its HTTP dependency. SC7Vitals reads system and hardware counters locally.
- Older recordings still open. Saving a new copy drops obsolete source metadata. The original file stays unchanged.
- Old source settings are ignored. Scripts that pass `--source VALUE` can remove it. The option has no effect and a nonempty value produces a warning on standard error.
- The per-core graphs, cooling panel and upper-right COSMIC Files tile keep their layout. Upgrading from 1.0.1 preserves your refresh interval, Files folder and startup preference.
- GitHub release attestations now let you [verify the downloaded files](docs/DEPLOYMENT.md#install-one-copy).

**Recording compatibility.** Keep the originals if you plan to roll back. Version 1.0.2 opens earlier recordings, but 1.0.0 and 1.0.1 require fields that new recordings omit.

## Install

Choose one package from [GitHub Releases](https://github.com/SC7Labs/SC7Vitals/releases/tag/v1.0.2) and [check its SHA-256](docs/DEPLOYMENT.md#install-one-copy).

- **Pop!_OS with COSMIC on x86-64** — Double-click `sc7vitals_1.0.2_amd64.deb` in Files. Choose **Install** in COSMIC Store and review the authorization prompt.
- **Your account only** — Extract `SC7Vitals-1.0.2-x86_64-unknown-linux-gnu.tar.gz`. Open a terminal in the extracted folder and run `./install.sh` without sudo. Keep the folder for removal.

Open **Applications** and search for **SC7Vitals**. The four-pane workspace needs a COSMIC Wayland session and stock COSMIC Files. The packages include the compositor and clipboard bridge. GPU readings depend on the installed driver.

## Highlights

- Follow individual CPU cores and compare temperature histories with fan speeds. Press **Ctrl+T** to see the full sensor list.
- Track GPU load and VRAM alongside processes, memory, storage and uptime. A dash marks a missing reading.
- Choose faster sampling down to 50 ms, or use Economy to reduce background work. Actual update rates depend on the hardware and drivers.
- Open documents from the upper-right Files tile in your usual desktop applications. **Ctrl+Shift+C** toggles clipboard sharing, which starts on.
- Press **Ctrl+,** in a monitoring pane to choose a starting folder, change sampling or enable startup at desktop login. Automatic startup is off by default.
- Press **Ctrl+S** to save a recording or **Ctrl+E** for a redacted copy. Review any recording before sharing it.

## Compatibility and upgrades

The [primary target](docs/COMPATIBILITY.md) is Pop!_OS 26.04 with COSMIC 1.12 on x86-64. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported.

**Previous desktop tests.** Both 1.0.0 installers passed clean virtual desktop checks on the primary target. Tests covered APT and per-user installation, launch, automatic startup after reboot, Files and clipboard transfers, rollback to RC5, upgrade and removal. The graphical COSMIC Store reinstall was tested on RC5. The VM had the required libraries and virtual graphics. See the compatibility guide for physical hardware coverage.

Before upgrading, save any history, finish file transfers and close Vitals. Use the same installation method and keep your previous package. The Debian package `sc7vitals` replaces the old `sc7-vitals` package. The command remains `sc7-vitals` and existing settings paths stay the same. See [upgrade, removal and rollback](docs/DEPLOYMENT.md#upgrade-migration-and-rollback) and the [user guide](docs/USER_GUIDE.md).
