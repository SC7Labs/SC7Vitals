![SC7Vitals four-pane workspace with GPU and processes at top left, COSMIC Files at top right, CPU and thermals below left, and memory, storage, per-core load and cooling below right](assets/screenshots/workspace.png)

# SC7Vitals

**Native Linux system monitoring for COSMIC** · by [SC7Labs](https://sc7labs.dev)

[**Download the latest release**](https://github.com/SC7Labs/SC7Vitals/releases/latest) · [Install](#install-on-pop_os) · [User guide](docs/USER_GUIDE.md) · [Compatibility](docs/COMPATIBILITY.md)

**6.3% total CPU load. One core at 41%.** The blue line in **CPU utilization** tracks the busiest core. At the right edge of the graph, the reading is 40.9%. Look across to **Per-core load** and you’ll see **C09** highlighted in blue. Hover over an earlier spike on either the CPU or GPU graph to see which processes were busy and how temperatures and fan speeds changed.

*SC7Vitals with COSMIC Files in the default four-pane workspace, showing 30 seconds at the 100 ms setting. Private names in Files are masked.*

## Highlights

- **Follow a spike across panels.** Hover to compare readings at the same instant. **Shift+click** pauses every monitoring panel there, including Memory and Storage. [Try it step by step](#follow-one-moment-through-the-panels).
- **See the last 15 minutes.** Even with a 30-second graph on screen, you can expand the range and save an event after it happens. Economy mode keeps only the visible range.
- **Choose the view.** Use the four-pane workspace alongside COSMIC Files or open a standalone dashboard. Switch the main graph, choose a GPU or replace the CPU graph with a per-core heatmap.
- **Check how fresh a reading is.** The 100 ms and 50 ms presets request updates across all panels. **Ctrl+I** shows the rates the hardware actually delivers. Missing readings leave gaps in the graphs.
- **Run locally.** SC7Vitals reads system counters under your account and leaves hardware settings alone. You can monitor the machine offline without root access or a separate server.

## Install on Pop!_OS

1. Download the [AMD64 Debian package](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.1.0/sc7vitals_1.1.0_amd64.deb) and [verify its checksum](docs/DEPLOYMENT.md#install-one-copy).
2. Double-click the package in Files. Select **Install** in COSMIC Store and review the authorization prompt.
3. Open **Applications** and search for **SC7Vitals**.

For a single account, extract the [Linux x86-64 archive](https://github.com/SC7Labs/SC7Vitals/releases/download/v1.1.0/SC7Vitals-1.1.0-x86_64-unknown-linux-gnu.tar.gz) and run `./install.sh` in the extracted folder without sudo. Keep that folder for removal. Choose one installation method.

**Upgrading?** [Version 1.1.0](RELEASE_NOTES.md) keeps your refresh interval, startup preference and Files folder. You can still open recordings from earlier 1.0 releases. It needs newer system libraries than 1.0.2, listed in [platform coverage](docs/COMPATIBILITY.md#platform-support).

The primary target is **Pop!_OS 26.04 x86-64 with COSMIC on Wayland**. The packages include the workspace compositor, control client and clipboard bridge. Other COSMIC distributions are best effort. Other desktops and architectures are community-supported. Check [platform and hardware coverage](docs/COMPATIBILITY.md) for the tested boundaries.

## The workspace

The default workspace divides one window into four equal panes. The status bar shows uptime, the busiest component or an active alert, and the time of the selected sample.

| Pane | What you can see |
| --- | --- |
| Top left | **GPU utilization** shows load, memory activity, VRAM, power, clocks and fan speed. **Processes** ranks the eight busiest processes by CPU use and shows their resident memory. The graph below tracks GPU PCIe traffic. |
| Top right | **COSMIC Files** opens documents in your usual desktop applications. Clipboard sharing and drag and drop work across the workspace border. |
| Bottom left | **CPU utilization** compares total load with the busiest core and shows the average clock. **Thermals** plots readings from the CPU, CCDs, GPUs, drives, motherboard, memory and network chips. |
| Bottom right | **Memory** shows RAM, swap, ZRAM and memory pressure. **Storage** tracks drive activity and space. **Per-core load** plots up to 32 physical cores. **Cooling** pairs CPU and GPU temperatures with GPU and motherboard fan speeds. |

### Adjust the layout

- **Switch the main graph.** Choose **Auto focus** or **Graphics** to keep the GPU above the CPU. Choose **Overview**, **Processor**, **Memory** or **Storage** to put a different graph in the top left.
- **Choose the panels.** Press **Ctrl+,** to open Settings. Under **Dashboard panels**, toggle the CPU, GPU, memory and storage panels or switch to a per-core heatmap. Panels stack as the window narrows. **Ctrl+G** switches between automatic scaling and a fixed 0–100% scale.
- **Use a standalone monitor.** Run `sc7-vitals --dashboard` for a single window without Files, Processes or the Thermals panel. **Auto focus** follows the busiest resource in this view. SC7Vitals also uses this layout when Wayland or COSMIC Files is unavailable.

### Space on each drive

**Storage** shows total read and write rates, plus busy time, request latency and temperature for each drive. A second line shows used and total GiB and the percentage full. The bar turns red at 95%. Capacity updates every five seconds, even at the 100 ms setting.

SC7Vitals counts each mounted filesystem once, including encrypted (LUKS) and logical (LVM) volumes. It skips filesystems that span multiple drives. If a drive has no readable filesystem, as with a locked volume, you see a dash and the drive size.

## Follow one moment through the panels

1. **Point** at the CPU or GPU utilization graph. A vertical line snaps to the nearest recorded sample in both graphs. The figures beside them show that sample, and the line at the top shows its time to the millisecond.
2. **Processes, Thermals, Per-core load and Cooling** follow without a line of their own. Their values switch to the selected moment and their graphs end there.
3. **Shift+click** pauses all monitoring panels at that sample, including Memory and Storage. While paused, **←** and **→** step through single samples.

You can inspect a moment live, while paused or during replay. Both graphs have to be visible, so keep the main graph on **Auto focus** or **Graphics** and the per-core heatmap off. In the single window, the large main graph selects the moment for Per-core load and Cooling.

## Refresh and history

| Setting | CPU and GPU | Other panels |
| --- | --- | --- |
| Default | 300 ms | 500 ms |
| 50, 100 or 500 ms | Selected interval | Selected interval |
| 1, 2 or 5 s | Selected interval | Selected interval, with a new process ranking about every 3 to 5 s |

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

**Sharing a screenshot?** Start a new session with `sc7-vitals --hide-pids` to mask process names and IDs on screen and in images. Check the Files pane separately. Cover private names in the file list and sidebar before sharing, or use `sc7-vitals --dashboard --hide-pids` for a standalone view.

Recordings are JSON files that only your account can read. They contain process and device information. Review [privacy and recording guidance](docs/USER_GUIDE.md#permissions-and-privacy) before sharing one.

## COSMIC integration

- **Files** runs unmodified in its own pane. **Ctrl+F** moves to it or opens it again. Choose its starting folder in Settings.
- **Documents** open in your usual application on the desktop, and the four panes keep their places.
- **Clipboard** and marked text are shared with the desktop in both directions. **Ctrl+Shift+C** switches this off. The bridge keeps no history.
- **Light and dark** follow COSMIC within a few seconds, or stay as you set them.
- **App Library, file type and login.** SC7Vitals has an entry with a Settings action, its own icon for `.sc7vitals` files and an optional start at desktop login.
- **Private compositor.** The panes run in an included build of Sway and wlroots inside an ordinary window. Your COSMIC session is not changed, and no system Sway is needed.

## Settings and keys

**Ctrl+,** opens Settings. Choose the appearance, refresh interval, primary GPU (automatic or fixed), visible panels, heatmap, load scale, clipboard sharing, startup, Files folder, Economy and idle sampling.

| Key | Action |
| --- | --- |
| **Space** | Pause and resume, or leave a recording for the live view |
| **←** **→** **Home** **End** | Move through paused samples or a recording |
| **Ctrl+0** to **Ctrl+5** | Select Auto focus, Overview, Processor, Graphics, Memory or Storage |
| **Ctrl+G** | Automatic or fixed 0–100% load scale |
| **Ctrl+I** **Ctrl+T** **Ctrl+L** | Sample details, thermal history, alerts and events |
| **Ctrl+S** **Ctrl+E** **Ctrl+O** **Ctrl+V** | Save, save redacted, open, paste a recording |
| **Ctrl+F** **Ctrl+Shift+C** | COSMIC Files, clipboard sharing |
| **F6** **Shift+F6** **Enter** **Escape** | Select a panel, open its details, go back |
| **F1** | Version and license |

Screen readers announce the selected panel.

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

NVIDIA readings use the NVML library of the installed driver. AMD and Intel readings use kernel files. A dash means that the driver, the kernel or your permissions do not provide it. Intel graphics and neural accelerators have not been checked on a physical device. See [platform and hardware coverage](docs/COMPATIBILITY.md) for what was tested.

## More

[User guide](docs/USER_GUIDE.md) · [Build from source](docs/DEPLOYMENT.md#build-from-source) · [Upgrade or remove](docs/DEPLOYMENT.md#upgrade-migration-and-rollback) · [Contribute](CONTRIBUTING.md) · [Security](SECURITY.md)

SC7Vitals is released under the [MIT license](LICENSE). See [dependency notices](THIRD_PARTY_NOTICES.txt) and the [workspace attribution guide](docs/DEPLOYMENT.md#dependency-and-notice-inventory) for bundled components.
