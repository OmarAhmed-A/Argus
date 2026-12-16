<div align="center">

<img src="resources/logo.svg" width="96" height="96" alt="Argus logo">

# Argus for Linux

**A fast, native task manager for Linux: processes, performance and hardware at a glance.**

An unofficial Linux port of [Argus](https://github.com/Ray-lea/Argus) by Ray-lea and the Argus contributors.

</div>

> [!NOTE]
> This is an **unofficial fork**. Argus is a Windows task manager written by [Ray-lea](https://github.com/Ray-lea/Argus); this fork adds a native Linux backend and makes the app build and run on Linux. It is not affiliated with or endorsed by the upstream project. For the Windows version, releases and support, go to [Ray-lea/Argus](https://github.com/Ray-lea/Argus). The original README is kept as [README.upstream.md](README.upstream.md) (Chinese), with translations in [readme/](readme/README.en.md).

## Features on Linux

- **Processes:** CPU, memory, disk I/O, threads, priority and state for every process, grouped by app. End, suspend, resume or reprioritise them.
- **Performance:** live CPU (total and per core), memory, disk, network and GPU graphs.
- **Hardware:** CPU model, cores (including P/E hybrid), caches, clock, temperature and package power; disks with volumes and NVMe temperature; network adapters; GPUs (utilisation and VRAM on AMD); batteries.
- **Native and light:** a Rust binary drawn on the GPU with [GPUI](https://github.com/zed-industries/zed), reading `/proc` and `/sys` directly. One update of about 670 processes costs 11–17 ms of CPU.
- **Private:** no telemetry, and on Linux the app makes no network requests (the auto-updater is turned off, since upstream ships Windows installers only).

### Not available on Linux

These are Windows features or need a source Linux doesn't offer cheaply yet: Windows services, startup items and packages, per-process network and GPU usage, app icons and versions, NVIDIA proprietary GPU stats, the tray icon, global hotkey and auto-update. A second start exits instead of raising the window that is already open.

## Install

Needs [Rust](https://rustup.rs) (1.100 or newer; the script installs it through rustup if needed), a C toolchain, and a Wayland or X11 desktop. No root needed.

```sh
git clone https://github.com/OmarAhmed-A/Argus.git
cd Argus
sh scripts/install-linux.sh
```

This builds an optimised release (the final link runs on one core and takes several minutes) and installs:

- `~/.local/bin/argus`
- an **Argus** entry in your app launcher

To remove it: `sh scripts/install-linux.sh --uninstall`. Settings live in `~/.config/dev.argus.taskmanager`.

## Build for development

```sh
cargo +stable build -p argus --bin argus   # debug build, about a minute per change
./target/debug/argus
cargo +stable test -p argus-core --lib linux   # Linux backend tests
```

Linux code lives in `crates/argus-core/src/linux/` and `crates/argus-core/src/hardware/linux/` (data collection) and `src-gpui/src/unsupported/` (stand-ins for Windows-only host features). Tested on Fedora (x86_64, GNOME).

## License

[AGPL-3.0-or-later](LICENSE), same as upstream. Argus is © Ray-lea and the Argus contributors; the Linux changes in this fork are under the same license.
