# SC7Vitals 1.0.0

**Native Linux & AI telemetry.** By [SC7Labs](https://sc7labs.dev).

SC7Vitals brings native Linux monitoring and COSMIC Files into one workspace. Pause a graph to see the busiest processes and sensor readings at that moment. Save a recording and open it again from Files.

## Install

Choose one package from [GitHub Releases](https://github.com/SC7Labs/SC7Vitals/releases/tag/v1.0.0) and [check its SHA-256](https://github.com/SC7Labs/SC7Vitals/blob/v1.0.0/docs/DEPLOYMENT.md#install-one-copy).

- **Pop!_OS with COSMIC on x86-64** — Double-click `sc7vitals_1.0.0_amd64.deb` in Files. Choose **Install** in COSMIC Store and review the authorization prompt.
- **Your account only** — Extract `SC7Vitals-1.0.0-x86_64-unknown-linux-gnu.tar.gz`. Open a terminal in the extracted folder and run `./install.sh` without sudo. Keep the folder for removal.

Open **Applications** and search for **SC7Vitals**. The four-pane workspace needs a COSMIC Wayland session and stock COSMIC Files. The packages include the compositor and clipboard bridge. An NVIDIA card and a local AI service are optional.

## Highlights

- Compare token rates, queue depth and cache use with GPU load using supported local server metrics or a JSON report. Available readings depend on your producer.
- Track GPU load and memory, CPU load by core, processes, temperatures, fan speeds, memory, storage and uptime. Missing readings appear as unavailable.
- Choose faster sampling down to 50 ms, or use Economy to reduce background work. Actual update rates depend on the hardware and drivers.
- Open documents from the upper-right Files tile in your usual desktop applications. **Ctrl+Shift+C** toggles clipboard sharing, which starts on.
- Press **Ctrl+,** in a monitoring pane to choose a starting folder, change sampling or enable startup at desktop login. Startup and local inference default to off.
- Press **Ctrl+S** to save a recording or **Ctrl+E** for a redacted copy. Review any recording before sharing it.

## Compatibility and upgrades

The [primary target](https://github.com/SC7Labs/SC7Vitals/blob/v1.0.0/docs/COMPATIBILITY.md) is Pop!_OS 26.04 with COSMIC 1.12 on x86-64. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported.

The preceding 0.2.0-rc.5 candidate was tested in a fresh Pop!_OS 26.04 COSMIC 1.12 VM. The checks covered local APT installation, graphical reinstallation through COSMIC Store, per-user installation, startup after reboot, Files, clipboard transfers, rollback to RC4, upgrade and removal. The VM had the required libraries and no physical GPU. These results apply to the candidate and do not establish hardware accuracy or performance for 1.0.0.

Before upgrading, save any history, finish file transfers and close Vitals. Use the same installation method and keep your previous package. The Debian package `sc7vitals` replaces the old `sc7-vitals` package. The command remains `sc7-vitals` and existing settings paths stay the same. See [upgrade, removal and rollback](https://github.com/SC7Labs/SC7Vitals/blob/v1.0.0/docs/DEPLOYMENT.md#upgrade-migration-and-rollback) and the [user guide](https://github.com/SC7Labs/SC7Vitals/blob/v1.0.0/docs/USER_GUIDE.md).
