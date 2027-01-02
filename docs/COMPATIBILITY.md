# SC7Vitals compatibility

**SC7Vitals — Linux system monitoring for COSMIC** · by [SC7Labs](https://sc7labs.dev)

## Platform support

| Platform | Support | Installation |
| --- | --- | --- |
| Pop!_OS 26.04 LTS, COSMIC 1.12 on Wayland, x86-64 | Tier 1, primary target | [Install the AMD64 package](DEPLOYMENT.md#install-one-copy) through COSMIC Store or APT. The [per-user archive](DEPLOYMENT.md#per-user-archive) is an alternative. |
| Other x86-64 Linux distributions with COSMIC | Tier 2, best effort | Check the platform archive with `./install.sh --check`. Library versions and the location of Files can vary. |
| Other desktops, distributions or CPU architectures | Community-supported | Try `sc7-vitals --dashboard` with GTK 3. For incompatible binaries, [build from source](DEPLOYMENT.md#build-from-source). |

The prebuilt packages need glibc 2.39 or newer, GTK 3, Python 3.10 or newer and compatible Wayland libraries. Packages from 1.1.0 need newer libraries than 1.0.2 did: libwayland 1.24 or newer, Pixman 0.44, Cairo 1.10 and Pango 1.44.3. Pop!_OS 26.04 and Ubuntu 26.04 have them. Ubuntu 24.04 does not. APT refuses the Debian package where a library is too old, and `./install.sh --check` says it for the archive. The workspace uses the distribution’s `/usr/bin/cosmic-files` and the included compositor, control client and clipboard bridge. GPU readings depend on the installed driver.

## Known limits

On displays scaled above 100% (tested at 125%, 150% and 200%) the layout is correct, but the four panes are drawn at normal resolution and then enlarged, so text looks softer. Version 1.0.2 does the same. The single window (`sc7-vitals --dashboard`) does not pass through the included compositor, so this does not apply to it.

## Hardware coverage

The [user guide](USER_GUIDE.md#read-the-lower-right-pane) explains how to read the per-core graphs and fan channels.

The evidence below comes from **earlier preview builds**. It describes the devices and counters checked on a physical Linux system. Support on another machine depends on its kernel, firmware, drivers and permissions. These observations do not certify version 1.1.0 or guarantee a particular sampling rate.

| Component | Earlier observations | Limits |
| --- | --- | --- |
| AMD Ryzen 9 9950X3D | The 16-core, 32-thread topology matched `lscpu`. CPU utilization was compared with Linux processor counters. | Frequency and boost data depend on the driver. Package energy and throttling counters may be hidden. |
| NVIDIA GeForce RTX 5070 Ti | NVML memory, clocks, temperature, power, utilization and fan readings were compared with `nvidia-smi`. | The NVIDIA driver must provide NVML. Driver sampling can be slower than the graph refresh rate. |
| Integrated AMD Radeon | Memory values matched DRM counters while the NVIDIA card was also present. | Available sensors and limits depend on the AMD driver. The test used both GPUs together. |
| Thermal sensors and fans | CPU, board and memory sensors were checked against Linux sensor readings. Ten fan channels matched the board driver. | Some channels can read zero when idle. Temperature sensors do not necessarily exist for each core. |
| RAM, storage and network | Memory was compared with Linux utilities, two NVMe devices with system counters and network rates with interface byte counts. | Storage health relies on cached data when available. Idle checks do not establish sustained throughput. |
| Intel graphics and neural accelerators | No physical device verification in these checks. | Available information depends on driver support. Device detection alone cannot establish activity. |

A dash indicates a missing or pending measurement. Zero is a measured value. Inspect **Details** with **Ctrl+I** before comparing counters with different update rates. Running SC7Vitals as root is unnecessary.

## Desktop test scope

SC7Vitals 1.0.0 was tested on two clean snapshots of a fresh Pop!_OS 26.04 COSMIC 1.12 virtual machine. One used the Debian package with APT and one used the per-user archive. Both passed launch from Applications, COSMIC Files in the upper-right tile, two-way clipboard transfers, settings persistence after reboot, optional desktop login startup, rollback to RC5, upgrade and removal. The graphical COSMIC Store reinstall was tested on RC5. See [upgrade instructions](DEPLOYMENT.md#upgrade-migration-and-rollback) for the transition to the new `sc7vitals` Debian package.

The guest already had the required runtime libraries. It had virtual graphics and no physical temperature or fan channels. The dashboard stayed usable with missing readings. Some shutdowns printed a Wayland broken pipe message. The workspace still closed and cleanup completed.
