<p align="center"><img src="assets/icons/dev.sc7labs.vitals.svg" width="76" alt=""></p>

<h1 align="center">SC7Vitals</h1>
<p align="center"><strong>Linux system monitoring for COSMIC</strong> · by <a href="https://sc7labs.dev">SC7Labs</a></p>

<p align="center">
  <a href="https://github.com/SC7Labs/SC7Vitals/releases/latest"><strong>Download the latest release</strong></a> ·
  <a href="docs/DEPLOYMENT.md">Install</a> ·
  <a href="docs/COMPATIBILITY.md">Compatibility</a> ·
  <a href="docs/USER_GUIDE.md">User guide</a>
</p>

SC7Vitals shows what your computer is doing, right next to your files. One window holds live graphs of the processor, graphics card, temperatures, fans, memory and drives, the busiest processes and **COSMIC Files**. Point at a spike to see which processes, cores, temperatures and fans belong to that moment, and save it even after it has happened.

![SC7Vitals with live GPU and CPU graphs, per-core load, temperatures, fan speeds, storage and COSMIC Files](assets/screenshots/workspace.png)

*SC7Vitals 1.0.0 on a workstation with a GeForce RTX 5070 Ti and Ryzen 9 9950X3D. This live view spans 30 seconds at the 100 ms setting. Process names are hidden and COSMIC Files shows the public guides in an isolated profile.*

## Highlights

- **One moment across the panels.** Point at the CPU or GPU graph. A line marks the same recorded sample in both, and the processes, temperatures, per-core load and cooling switch to their readings at that moment. Shift+click takes memory and storage there too. [How it works](#follow-one-moment-through-the-panels)
- **100 ms for every panel.** The fast settings also cover the process ranking, temperatures, fans and drives, not only the CPU and GPU graphs. 50 ms is available too.
- **Save a spike after it happened.** The last 15 minutes stay in memory at every refresh rate, unless you turn on Economy. You do not have to start a recording first.
- **Missing readings stay missing.** You see a dash and a gap in the graph, never a zero or a guess. Details shows how often each source really delivered.
- **Your files in the same window.** The fourth pane is the COSMIC Files of your distribution. Documents open on your desktop. Clipboard and drag and drop work across the window border.
- **Local and read-only.** SC7Vitals runs under your account without root. It contains no network client and does not control any hardware.

## Install on Pop!_OS

[Version 1.0.2](RELEASE_NOTES.md) keeps your existing refresh interval, startup preference and Files folder. You can still open recordings from earlier 1.0 releases.

1. Download the [AMD64 Debian package](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.2/sc7vitals_1.0.2_amd64.deb) and [verify its checksum](docs/DEPLOYMENT.md#install-one-copy).
2. Double-click the package in Files. Select **Install** in COSMIC Store and review the authorization prompt.
3. Open **Applications** and search for **SC7Vitals**.

For a single account, extract the [Linux x86-64 archive](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.0.2/SC7Vitals-1.0.2-x86_64-unknown-linux-gnu.tar.gz) and run `./install.sh` in the extracted folder without sudo. Keep that folder for removal. Choose one installation method.

The primary target is **Pop!_OS 26.04 x86-64 with COSMIC on Wayland**. The packages include the workspace compositor, control client and clipboard bridge. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported. Check [platform and hardware coverage](docs/COMPATIBILITY.md) for the tested boundaries.

## The workspace

The default view divides one window into four equal panes.

| Pane | What it shows |
| --- | --- |
| Top left | **GPU utilization** with load, memory activity, VRAM, power, clocks and fan. **Processes** lists the eight busiest with CPU share and resident memory, and below them the PCIe traffic of the card. |
| Top right | **COSMIC Files** |
| Bottom left | **CPU utilization** with total load, busiest core and average clock. **Thermals** gives each readable temperature its own history: CPU, CCDs, GPUs, drives, mainboard, memory modules and network chips. |
| Bottom right | **Memory** with RAM, swap, compressed memory (ZRAM) and memory pressure. **Storage** with read and write rates and, for each drive, used and total space with a bar¹, busy time, latency and temperature. **Per-core load** with a history for each of up to 32 physical cores. **Cooling** with CPU and GPU temperature, GPU fan and the speed of each running board fan. |

The line at the top shows the state, the busiest part or an active alert, and how long Linux has been running since boot. Click a panel for more detail.

Without a Wayland session or COSMIC Files, SC7Vitals opens a single window with a large main graph instead. `sc7-vitals --dashboard` selects it directly. This view has no process list, Thermals panel or Files pane.

¹ On `main` after version 1.0.2. The packages of 1.0.2 do not have it yet.

### Space on each drive

Used and total space come from the mounted filesystems. Each one counts once for the drive that holds it, also on encrypted (LUKS) and logical (LVM) volumes and when it is mounted several times. A filesystem that spans several drives is not assigned to any of them. If nothing on a drive can be read, for example because its volume is locked, the panel shows a dash and the size of the drive. The bar turns red at 95%.

## Follow one moment through the panels

1. **Point** at the CPU or GPU utilization graph. A vertical line snaps to the nearest recorded sample in both graphs. The figures beside them show that sample, and the line at the top shows its time to the millisecond.
2. **Processes, Thermals, Per-core load and Cooling** follow without a line of their own. Their values switch to the selected moment and their graphs end there.
3. **Shift+click** pauses at that sample and takes every pane to it, including Memory and Storage. While paused, **←** and **→** step through single samples.

Pointing works live, paused and in a recording. Both graphs have to be visible, so keep the main graph on **Auto focus** or **Graphics** and the per-core heat map off. In the single window, the large main graph selects the moment for Per-core load and Cooling.

## Refresh and history

| Setting | CPU and GPU | Other panels |
| --- | --- | --- |
| Default | 300 ms | 500 ms |
| 50, 100 or 500 ms | the same | the same |
| 1, 2 or 5 s | the same | the same, with a new process ranking about every 3 to 5 s |

These are request rates. A driver can answer more slowly or repeat a value. GPU, system counters and temperatures are read separately, so a slow driver does not hold up the others. A source that answers too late leaves a gap in that sample and is named at the top. **Ctrl+I** lists the measured rates.

The graphs show the last 30 seconds, 1, 5 or 15 minutes. Sleep and pauses appear as gaps. **Economy** slows the secondary readings and keeps only the selected range in memory. Sampling drops to once per second when nothing has been drawn for three seconds and, if you choose so, after a minute without input.

## Look closer

| Window | Open it with | What it adds |
| --- | --- | --- |
| Sample details | **Ctrl+I** or a click on a panel | Load and clock of each thread, boost, package power and limits. Power limit, PCIe link and processes of each GPU. Cached and available memory. Space, disk traffic by process and the NVMe health data (SMART) that UDisks has cached. Network rates, all fans and temperatures, neural accelerators. The text can be copied. |
| Thermal history | **Ctrl+T** or a click on Thermals | A large graph for each sensor with its current, lowest and highest value |
| Alerts and events | **Ctrl+L** or a click on the top line | Active alerts and up to 200 events. Choose one to jump to its sample. |

These windows show the newest sample, or the one you paused at. They do not update while open.

An alert appears when the CPU reaches 90 °C or a GPU 85 °C, when either is limited by heat or power, when RAM or VRAM is 95% full, when programs wait for memory 5% of the time, when a drive reports a critical SMART warning or a temperature alarm or answers slowly under load, and when a source times out. The limits are fixed. There are no desktop notifications.

## Recordings

- **Ctrl+S** saves the visible range that ends at the shown sample to `Documents/SC7Vitals`. Choose 15 minutes first to keep everything.
- Open a recording with **Ctrl+O** or a double-click, or paste or drop it on a monitoring pane. All graphs, details and pointer functions work as in the live view.
- **B** sets a bookmark, **[** and **]** jump between them.
- **Ctrl+E** saves a redacted copy. Process names and IDs and device names are replaced by numbered aliases, and times start at zero. Measured numbers stay, so the copy is not anonymous.
- `--hide-pids` hides process names and IDs on screen and in images.

Recordings are JSON files that only your account can read. They contain process and device information. Review [privacy and recording guidance](docs/USER_GUIDE.md#permissions-and-privacy) before sharing one.

## COSMIC integration

- **Files** runs unmodified in its own pane. **Ctrl+F** moves to it or opens it again. Choose its starting folder in Settings.
- **Documents** open in your usual application on the desktop, and the four panes keep their places.
- **Clipboard** and marked text are shared with the desktop in both directions. **Ctrl+Shift+C** switches this off. The bridge keeps no history.
- **Light and dark** follow COSMIC within a few seconds, or stay as you set them.
- **App Library, file type and login.** SC7Vitals has an entry with a Settings action, its own icon for `.sc7vitals` files and an optional start at desktop login.
- **Private compositor.** The panes run in an included build of Sway and wlroots inside an ordinary window. Your COSMIC session is not changed, and no system Sway is needed.

## Settings and keys

**Ctrl+,** opens Settings: appearance, refresh, primary GPU (automatic or fixed), visible panels, a per-core heat map in place of the CPU graph, load scale, clipboard sharing, startup, the Files folder, Economy and idle sampling.

| Key | Action |
| --- | --- |
| **Space** | Pause and resume, or leave a recording for the live view |
| **←** **→** **Home** **End** | Move through paused samples or a recording |
| **Ctrl+0** to **Ctrl+5** | Main graph: Auto focus, Overview, Processor, Graphics, Memory, Storage |
| **Ctrl+G** | Automatic or fixed 0–100% load scale |
| **Ctrl+I** **Ctrl+T** **Ctrl+L** | Sample details, thermal history, alerts and events |
| **Ctrl+S** **Ctrl+E** **Ctrl+O** **Ctrl+V** | Save, save redacted, open, paste a recording |
| **Ctrl+F** **Ctrl+Shift+C** | COSMIC Files, clipboard sharing |
| **F6** **Shift+F6** **Enter** **Escape** | Select a panel, open its details, go back |
| **F1** | Version and license |

The selected panel is described to screen readers.

## Command line

| Command | Effect |
| --- | --- |
| `sc7-vitals FILE.sc7vitals` | Open a recording in its own window |
| `--workspace`, `--dashboard` | Four panes or the single window |
| `--status`, `--stop`, `--new-window` | Check or close the main workspace, or open a separate one |
| `--interval MS`, `--range SECONDS` | Refresh and visible range for this start |
| `--economy`, `--idle-sampling` | Reduce background work for this start |
| `--sample N`, `--record DIR` | Print samples as JSON Lines without a desktop, and save them as a recording |
| `--render PNG`, `--window-png PNG` | Draw the single-window view from a recording or new samples, or save a picture of the window |
| `--autostart on`, `off` or `status` | Startup at desktop login |

`sc7-vitals --help` lists all options.

## What depends on your hardware

| Graphics reading | NVIDIA | AMD | Intel |
| --- | --- | --- | --- |
| Load, memory activity, VRAM | Yes | If the driver provides them | No |
| Clock, temperature, power | Yes | If the driver provides them | If the driver provides them |
| Fan | Percent and RPM | RPM | RPM |
| PCIe link in use | Yes | If the driver provides it | If the driver provides it |
| PCIe traffic, limiting by power or heat | Yes | No | No |
| Processes on the GPU | Compute and graphics | Compute | No |

NVIDIA readings use the NVML library of the installed driver. AMD and Intel readings use kernel files. Every value is optional: a dash means that the driver, the kernel or your permissions do not provide it. Intel graphics and neural accelerators have not been checked on a physical device. See [platform and hardware coverage](docs/COMPATIBILITY.md) for what was tested.

## More

[User guide](docs/USER_GUIDE.md) · [Build from source](docs/DEPLOYMENT.md#build-from-source) · [Upgrade or remove](docs/DEPLOYMENT.md#upgrade-migration-and-rollback) · [Contribute](CONTRIBUTING.md) · [Security](SECURITY.md)

SC7Vitals is released under the [MIT license](LICENSE). See [dependency notices](THIRD_PARTY_NOTICES.txt) and the [workspace attribution guide](docs/DEPLOYMENT.md#dependency-and-notice-inventory) for bundled components.
