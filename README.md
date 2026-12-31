<p align="center"><img src="assets/icons/dev.sc7labs.vitals.svg" width="76" alt=""></p>

<h1 align="center">SC7Vitals</h1>
<p align="center"><strong>Native Linux &amp; AI telemetry</strong> · by <a href="https://sc7labs.dev">SC7Labs</a></p>

<p align="center">
  <a href="https://github.com/SC7Labs/SC7Vitals/releases/latest"><strong>Download the latest release</strong></a> ·
  <a href="docs/DEPLOYMENT.md">Install</a> ·
  <a href="docs/COMPATIBILITY.md">Compatibility</a> ·
  <a href="docs/USER_GUIDE.md">User guide</a>
</p>

Track a busy process, check temperatures and see how a local model uses your GPU without leaving your files. SC7Vitals combines three native GTK monitoring panes with **stock COSMIC Files** in the upper right. Pause a graph to inspect the processes and counters at that moment, or open a saved recording to replay it later.

![SC7Vitals with live GPU and CPU graphs, per-core load, temperatures, fan speeds, storage and COSMIC Files](assets/screenshots/workspace.png)

*SC7Vitals 1.0.0 on a workstation with a GeForce RTX 5070 Ti and Ryzen 9 9950X3D. This live view spans 30 seconds at the 100 ms setting. Process names are hidden and COSMIC Files shows the public guides in an isolated profile.*

## Install on Pop!_OS

1. Download the [AMD64 Debian package](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.0/sc7vitals_1.0.0_amd64.deb) and [verify its checksum](docs/DEPLOYMENT.md#install-one-copy).
2. Double-click the package in Files. Select **Install** in COSMIC Store and review the authorization prompt.
3. Open **Applications** and search for **SC7Vitals**.

For a single account, extract the [Linux x86-64 archive](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.0/SC7Vitals-1.0.0-x86_64-unknown-linux-gnu.tar.gz) and run `./install.sh` in the extracted folder without sudo. Keep that folder for removal. Choose one installation method.

The primary target is **Pop!_OS 26.04 x86-64 with COSMIC on Wayland**. The packages include the workspace compositor, control client and clipboard bridge. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported. Check [platform and hardware coverage](docs/COMPATIBILITY.md) for the tested boundaries.

## What you can monitor

| View | What to look for |
| --- | --- |
| GPU and processes | Compare utilization, VRAM allocation, power and clocks with the processes using CPU and memory. Available counters depend on your driver. |
| Processor and cooling | Check utilization by core, temperature history and fan speeds. Uptime shows total hours since boot. |
| Memory and storage | Follow RAM, swap, compressed memory and drive activity on the same timeline. |
| Local inference | Connect an optional [aggregate metrics source](docs/USER_GUIDE.md#local-inference) to track token throughput, queues, latency and cache use when the server provides them. Inference monitoring starts off. |

## Make it yours

Press **Ctrl+,** to choose a refresh interval, set the Files starting folder or enable startup at desktop login. **Space** pauses and resumes. **Ctrl+I** shows sample details. **Ctrl+S** saves a recording. **F1** opens About.

The Files pane shares your desktop clipboard by default. **Ctrl+Shift+C** toggles sharing. Recordings can contain process and device information. Review [privacy and recording guidance](docs/USER_GUIDE.md#permissions-and-privacy) before sharing a file.

<details>
<summary>See Settings and About</summary>

![Refresh, panels, clipboard and login preferences](assets/screenshots/settings.png)
![SC7Vitals version, publisher and license](assets/screenshots/about.png)

</details>

[Build from source](docs/DEPLOYMENT.md#build-from-source) · [Upgrade or remove](docs/DEPLOYMENT.md#upgrade-migration-and-rollback) · [Contribute](CONTRIBUTING.md) · [Security](SECURITY.md)

SC7Vitals is released under the [MIT license](LICENSE). See [dependency notices](THIRD_PARTY_NOTICES.txt) and the [workspace attribution guide](docs/DEPLOYMENT.md#dependency-and-notice-inventory) for bundled components.
