# SC7Vitals compatibility

**Native Linux & AI telemetry.** By [SC7Labs](https://sc7labs.dev).

## Platform support

| Platform | Support | Installation |
| --- | --- | --- |
| Pop!_OS 26.04 LTS, COSMIC 1.12 on Wayland, x86-64 | Tier 1, primary target | [Install the AMD64 package](DEPLOYMENT.md#install-one-copy) through COSMIC Store or APT. The [per-user archive](DEPLOYMENT.md#per-user-archive) is an alternative. |
| Other x86-64 Linux distributions with COSMIC | Tier 2, best effort | Check the platform archive with `./install.sh --check`. Library versions and the location of Files can vary. |
| Other desktops, distributions or CPU architectures | Community-supported | Try `sc7-vitals --dashboard` with GTK 3. For incompatible binaries, [build from source](DEPLOYMENT.md#build-from-source). |

The prebuilt packages need glibc 2.39 or newer, GTK 3, Python 3.10 or newer and compatible Wayland libraries. The workspace uses the distribution’s `/usr/bin/cosmic-files` and the included compositor, control client and clipboard bridge. GPU drivers and local AI services are optional.

## Hardware coverage

The evidence below comes from **earlier preview builds**. It describes the devices and counters checked on a physical Linux system. Support on another machine depends on its kernel, firmware, drivers and permissions. These observations do not certify version 1.0.0 or guarantee a particular sampling rate.

| Component | Earlier observations | Limits |
| --- | --- | --- |
| AMD Ryzen 9 9950X3D | The 16-core, 32-thread topology matched `lscpu`. CPU utilization was compared with Linux processor counters. | Frequency and boost data depend on the driver. Package energy and throttling counters may be hidden. |
| NVIDIA GeForce RTX 5070 Ti | NVML memory, clocks, temperature, power, utilization and fan readings were compared with `nvidia-smi`. | The NVIDIA driver must provide NVML. Driver sampling can be slower than the graph refresh rate. |
| Integrated AMD Radeon | Memory values matched DRM counters while the NVIDIA card was also present. | Available sensors and limits depend on the AMD driver. The test used both GPUs together. |
| Thermal sensors and fans | CPU, board and memory sensors were checked against Linux sensor readings. Ten fan channels matched the board driver. | Some channels can read zero when idle. Temperature sensors do not necessarily exist for each core. |
| RAM, storage and network | Memory was compared with Linux utilities, two NVMe devices with system counters and network rates with interface byte counts. | Storage health relies on cached data when available. Idle checks do not establish sustained throughput. |
| Intel graphics and neural accelerators | No physical device verification in these checks. | Available information depends on driver support. Device detection alone cannot establish activity. |

A dash indicates a missing or pending measurement. Zero is a measured value. Inspect **Details** with **Ctrl+I** before comparing counters with different update rates. Running SC7Vitals as root is unnecessary.

## Local AI monitoring

Inference monitoring is opt-in. Configure [one supported source](USER_GUIDE.md#local-inference) to display measurements in **Inference** focus.

| Source | Scope |
| --- | --- |
| Supported aggregate Prometheus metrics on IPv4 loopback | Token throughput, request counts, cache occupancy and latency when supplied. A server can expose only a subset. |
| Single-model metadata on IPv4 loopback | The advertised model and available metadata. Weights alone cannot establish RAM or VRAM residency. |
| Local aggregate JSON file | Only the fields explicitly published by the producer. The file must be current, owned by your account and at most 64 KiB. |

A running GPU process cannot provide token rates by itself. HTTP collection accepts only the documented local routes and does not forward credentials. Use a local file when an existing service requires authentication.

## Desktop test scope

SC7Vitals 1.0.0 was tested on two clean snapshots of a fresh Pop!_OS 26.04 COSMIC 1.12 virtual machine. One used the Debian package with APT and one used the per-user archive. Both passed launch from Applications, COSMIC Files in the upper-right tile, two-way clipboard transfers, settings persistence after reboot, optional desktop login startup, rollback to RC5, upgrade and removal. The graphical COSMIC Store reinstall was tested on RC5. See [upgrade instructions](DEPLOYMENT.md#upgrade-migration-and-rollback) for the transition to the new `sc7vitals` Debian package.

The guest already had the required runtime libraries. It had virtual graphics and no physical temperature or fan channels. The dashboard stayed usable with missing readings. Some shutdowns printed a Wayland broken pipe message. The workspace still closed and cleanup completed.
