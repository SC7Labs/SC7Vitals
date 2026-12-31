<p align="center"><img src="assets/icons/dev.sc7labs.vitals.svg" width="76" alt=""></p>

<h1 align="center">SC7Vitals</h1>
<p align="center"><strong>Linux system monitoring for COSMIC</strong> · by <a href="https://sc7labs.dev">SC7Labs</a></p>

<p align="center">
  <a href="https://github.com/SC7Labs/SC7Vitals/releases/latest"><strong>Download the latest release</strong></a> ·
  <a href="docs/DEPLOYMENT.md">Install</a> ·
  <a href="docs/COMPATIBILITY.md">Compatibility</a> ·
  <a href="docs/USER_GUIDE.md">User guide</a>
</p>

See which CPU cores are busy, how hard the GPU is working and how your fans respond as temperatures rise. SC7Vitals puts live graphs and a process list next to **COSMIC Files**. Pause on a spike to inspect the readings, or save a recording to replay later.

![SC7Vitals with live GPU and CPU graphs, per-core load, temperatures, fan speeds, storage and COSMIC Files](assets/screenshots/workspace.png)

*SC7Vitals 1.0.0 on a workstation with a GeForce RTX 5070 Ti and Ryzen 9 9950X3D. This live view spans 30 seconds at the 100 ms setting. Process names are hidden and COSMIC Files shows the public guides in an isolated profile.*

## Install on Pop!_OS

[Version 1.0.2](RELEASE_NOTES.md) keeps your existing refresh interval, startup preference and Files folder. You can still open recordings from earlier 1.0 releases.

1. Download the [AMD64 Debian package](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.2/sc7vitals_1.0.2_amd64.deb) and [verify its checksum](docs/DEPLOYMENT.md#install-one-copy).
2. Double-click the package in Files. Select **Install** in COSMIC Store and review the authorization prompt.
3. Open **Applications** and search for **SC7Vitals**.

For a single account, extract the [Linux x86-64 archive](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.2/SC7Vitals-1.0.2-x86_64-unknown-linux-gnu.tar.gz) and run `./install.sh` in the extracted folder without sudo. Keep that folder for removal. Choose one installation method.

The primary target is **Pop!_OS 26.04 x86-64 with COSMIC on Wayland**. The packages include the workspace compositor, control client and clipboard bridge. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported. Check [platform and hardware coverage](docs/COMPATIBILITY.md) for the tested boundaries.

## What you can monitor

| View | What to look for |
| --- | --- |
| CPU and cores | Compare total load with the busiest core, then check individual core graphs and clock speeds. |
| GPU | Follow utilization, VRAM, power, clocks and PCIe traffic where the driver provides them. |
| Thermals and cooling | Compare sensor histories with fan speeds. Press **Ctrl+T** for the full temperature list. |
| Processes and uptime | Identify busy processes, check their memory use and see how long Linux has been running since boot. |
| Memory and storage | Watch RAM, swap, compressed memory and drive activity on the same timeline. |

Available sensors depend on your hardware and drivers. A dash means a reading is unavailable. [Learn how to read the per-core and cooling graphs](docs/USER_GUIDE.md#read-the-lower-right-pane).

## Make it yours

Press **Ctrl+,** to choose a refresh interval, set the Files starting folder or enable startup at desktop login. **Space** pauses and resumes. **Ctrl+I** shows sample details. **Ctrl+S** saves a recording. **F1** opens About.

The Files pane shares your desktop clipboard by default. **Ctrl+Shift+C** toggles sharing. Recordings can contain process and device information. Review [privacy and recording guidance](docs/USER_GUIDE.md#permissions-and-privacy) before sharing a file.

[Build from source](docs/DEPLOYMENT.md#build-from-source) · [Upgrade or remove](docs/DEPLOYMENT.md#upgrade-migration-and-rollback) · [Contribute](CONTRIBUTING.md) · [Security](SECURITY.md)

SC7Vitals is released under the [MIT license](LICENSE). See [dependency notices](THIRD_PARTY_NOTICES.txt) and the [workspace attribution guide](docs/DEPLOYMENT.md#dependency-and-notice-inventory) for bundled components.
