# SC7Vitals

**SC7Vitals — Linux system monitoring for COSMIC** · by [SC7Labs](https://sc7labs.dev)

Watch CPU and GPU load, temperatures and fan speeds alongside your files. When a graph spikes, pause it to check which cores and processes were busy. Save the recording to revisit it later. The upper-right tile runs **COSMIC Files**. Double-click a document there to open it on your desktop.

## Install

[Download SC7Vitals from GitHub Releases](https://github.com/SC7Labs/SC7Vitals/releases/tag/v1.1.0). Choose one package and [verify its checksum](DEPLOYMENT.md#install-one-copy).

**Pop!_OS with COSMIC on x86-64**

1. Download `sc7vitals_1.1.0_amd64.deb` from the 1.1.0 release.
2. Double-click it in Files. In COSMIC Store, select **Install**, review the prompt and authenticate.
3. Open **Applications** and search for **SC7Vitals**.

**Install for your account only**

Extract `SC7Vitals-1.1.0-x86_64-unknown-linux-gnu.tar.gz`. Open a terminal in the extracted folder and run `./install.sh` without sudo. Keep that folder for `./uninstall.sh`. Run `./install.sh --check` first if you want to check prerequisites.

The prebuilt packages target Pop!_OS 26.04 on x86-64 with glibc 2.39 or newer, GTK 3 and Wayland. From 1.1.0 they also need libwayland 1.24 or newer, Pixman 0.44, Cairo 1.10 and Pango 1.44.3. The four-pane workspace requires a COSMIC Wayland session with stock COSMIC Files. SC7Vitals includes its own compositor, control client and clipboard bridge. A separate Sway installation is unnecessary.

See [installation and recovery](DEPLOYMENT.md) for APT instructions, troubleshooting, upgrades and removal. For other architectures or incompatible libraries, try [building from source](DEPLOYMENT.md#build-from-source).

## First launch

Click the SC7Vitals logo or press **F1** for the version, publisher and license.

Open **SC7Vitals** in the App Library. The top left shows graphics and busy processes. Open a document from Files in the top right. Your usual viewer should open on the desktop. The lower panels show CPU, temperatures, memory, storage, cores and cooling.

- **Ctrl+,** opens Settings. Use the defaults first. Choose 100 ms for faster graphs or Economy to reduce secondary work. Turn on **Start at boot** to open Vitals at desktop login. This choice starts off.
- **Ctrl+Shift+C** toggles clipboard sharing with the workspace. Sharing starts on.
- For the single-window monitor, run `sc7-vitals --dashboard`. If your per-user bin folder is outside PATH, use `~/.local/bin/sc7-vitals` in place of `sc7-vitals` throughout this guide.
- Optional hardware and driver counters differ between systems. Check [troubleshooting](#troubleshooting) if a panel has no readings.

In the workspace, **Auto focus** and **Graphics** show the GPU graph at the top left. **Overview**, **Processor**, **Memory** and **Storage** replace it with a graph of that subject. In the single window, **Auto focus** follows the part of the system under most load.

In Settings, expand **Files folder and resource use** to choose the starting folder or slow sampling while idle. Leave the folder blank for Home. You can also open Settings with `sc7-vitals --settings`.

The primary live workspace uses an owner-only control pipe in `XDG_RUNTIME_DIR`. Use `sc7-vitals --status` to check it. Save any history before requesting shutdown with `sc7-vitals --stop`. These commands apply only to the primary embedded workspace. Standalone dashboards, document replays and separate windows started with `--new-window` remain independent. A dedicated Wayland connection keeps Files in its tile while documents open on the desktop.

The status command returns 0 for a running primary workspace and 1 when stopped. The stop command requests an orderly exit. Allow cleanup to finish before relaunching.

## Uptime

The status bar shows how long Linux has been running since the last boot, including time asleep. Hours keep counting past 24. For example, `48h 01m 05s` means two days, one minute and five seconds. Restarting Vitals does not reset this counter. Paused views and recordings show the selected sample’s uptime. Older recordings and redacted exports omit it.

## Refresh and history

The initial refresh targets are 300 ms for CPU and GPU and 500 ms for secondary graphs. The 100 ms and 50 ms presets request faster updates for every panel, including processes, temperatures, fans and drives. Hardware refresh and paint timing vary. In the live desktop interface, use these options in Settings or at launch.

| Option | Effect |
| --- | --- |
| `--economy` | Keep CPU and GPU graphs at the chosen refresh interval. Secondary panels and fast PCIe sampling use a 500 ms minimum. Allow at least one second between process inventories, fan readings and power cap checks. Retain only the selected live range. Increasing the range later cannot recover older discarded samples. |
| `--idle-sampling` | Reduce fast sampling to one update per second after 60 seconds without dashboard input. Dashboard interaction restores the selected cadence. Input inside Files can leave the dashboard idle. |

Sampling also drops to once per second when no monitoring pane has been drawn for three seconds. With Economy off and update intervals above 500 ms, NVIDIA process and fan inventories are reused for up to about three seconds at 1 Hz. Check reading ages in Details. Disable Economy and idle sampling when inspecting short changes in process memory or fans. Save history before changing the sampling schedule.

## Read the lower-right pane

**Memory** and **Storage** are on the left, **Per-core load** and **Cooling** on the right.

- **Storage** lists the busy time, request latency and temperature of each drive. The line below shows used and total space in GiB, the percentage and a bar. Space comes from the mounted filesystems and is read every five seconds. Each filesystem counts once for the drive that holds it, also on encrypted (LUKS) and logical (LVM) volumes or when it is mounted several times. A filesystem that spans several drives is not assigned to any of them. A drive without a readable filesystem, such as a locked volume, shows a dash and its size. The bar turns red at 95%.
- **Per-core load** plots up to 32 physical cores on a shared 0–100% scale. Blue highlights the busiest active core or cores. Select the graph for socket, core and thread readings.
- **Cooling** shows CPU and GPU temperatures alongside the GPU fan reading and motherboard fan speeds. Depending on the driver, the GPU fan reports a percentage or RPM. While a board fan is running, only running fans are listed. Select **Cooling** to inspect every reported channel, including stopped fans and unavailable readings.
- **Thermals** in the neighboring pane shows temperature histories. Press **Ctrl+T** for the full sensor list. A sensor that misses a reading shows a dash and keeps its row for 30 seconds. A CPU reading such as **Tctl** is a temperature in °C. Compare it with the load graph to see how heat changes as the processor gets busier.

## Inspect an event

Use these shortcuts with a telemetry pane focused. COSMIC Files keeps its normal shortcuts.

| Shortcut | Action |
| --- | --- |
| **Ctrl+F** | Focus or reopen the Files tile |
| **Ctrl+T** | Inspect available temperature channels |
| **Ctrl+G** | Switch between automatic and fixed load scales |
| **Ctrl+I** or **Ctrl+L** | Inspect readings or select an event |
| **F6**, **Shift+F6**, **Enter**, **Escape** | Move through panels, open details and return |
| **Space** | Pause, resume, or leave replay for a new live history |
| **←**, **→**, **Home**, **End** | Move through a paused history or recording |
| **B**, **[**, **]** | Set or remove a bookmark and jump between marks |
| **Ctrl+S**, **Ctrl+E** | Save a recording or a redacted copy |
| **Ctrl+O**, **Ctrl+V** | Open a recording or paste a copied file from Files |
| **Ctrl+Shift+C** | Toggle clipboard sharing between the workspace and desktop |

In the workspace, point at the CPU or GPU graph to mark the same recorded sample in both. Processes, temperatures, per-core load and cooling show their readings at that moment. Shift+click pauses there and takes every pane to that sample, including memory and storage. Select a timeline position to set the end of the visible history before saving. Double-click a recording in Files to open it in its own window. Paste it or drop it on a monitoring pane to open it there. The application registers `*.sc7vitals` as `application/x-sc7vitals`.

## Reading the counters

Linux procfs and sysfs provide CPU, memory, swap, storage and available sensors. CPU details include physical cores, logical threads and supported frequency, boost, package energy and throttling data. A process using one logical processor continuously reads 100%. Total CPU load uses the capacity of all online logical processors. Utilization percentages and temperature in °C measure different things.

Check Details for per-interface receive and transmit rates, motherboard fan speeds, accelerator information and storage health. Board, memory, chipset, drive and network temperatures depend on available sensor channels. Accelerator discovery alone does not prove NPU activity. A frequency or busy-time reading needs a driver that exports the corresponding counter.

NVIDIA telemetry uses optional NVML. AMD and Intel telemetry use the available DRM and hwmon interfaces. Per-process GPU memory, current negotiated PCIe generation and lane count, PCIe traffic, power limits and thermal restrictions require driver support. A process can appear in both graphics and compute lists. A reported allocation can persist during idle time.

A dash means a reading is missing or warming up. Zero is a measurement. An approximation mark identifies calculated values. Check sample ages before comparing counters. A source that answers too late leaves its data out of that sample. Temperature and activity alerts are observation aids. Consult the hardware vendor for device limits.

## Troubleshooting

If the workspace cannot start, try `--dashboard` to check the telemetry client, then check for a private XDG runtime, a working Wayland display, the bundled compositor and stock Files. For missing sensor values check what the running driver exports to your account. Use Ctrl+I for timeouts and actual delivery rates. An absolute Files location that no longer exists falls back to Home. Save captures before closing or changing timings. Consult [recovery procedures](DEPLOYMENT.md#upgrade-migration-and-rollback) for a failed upgrade.

## Permissions and privacy

Run under your normal Linux desktop account. The monitor and the per-user installer run with your normal permissions. System package installation uses the distribution’s usual authorization. The app reads operating-system counters and available driver interfaces. Stock COSMIC Files retains the permissions of your account. Opening or moving a document works like using a regular file manager.

The default workspace shares selections with the host. To prevent sharing at launch, use `SC7_VITALS_NO_CLIPBOARD=1`. Disabling sharing cannot retract data copied earlier. Drag and drop remains available. The nested compositor is intended for trusted local use.

Recordings and command-line output may reveal process IDs, names, timestamps and devices. Older recordings can also contain model and backend names. SC7Vitals ignores those fields during replay and omits them when you save a new copy. Screen masking via `--hide-pids` applies to the interface and rendered images. Redacted copies replace identifiers and use relative clocks, but numeric activity and capacities can still identify a machine or workload. Review data before sharing. Protect any redirected output and retain captures in trusted directories.

### Reporting a security issue

Use [GitHub private vulnerability reporting](https://github.com/SC7Labs/SC7Vitals/security/advisories/new) where available. If the form is unavailable, ask the maintainers for a private contact through the [issue tracker](https://github.com/SC7Labs/SC7Vitals/issues) without disclosing the problem. Send the affected version, platform, impact and a minimal example using synthetic data privately. Keep credentials, personal paths, real recordings and screenshots out of reports.
