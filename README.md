<div align="center">

# Ferrum

**A native system monitor and kernel tuning tool for Linux, written in Rust.**

Fast, offline, transparent. Every change is shown before it happens, recorded after, and can be undone.

[![CI](https://github.com/arcbaseproject/Ferrum/actions/workflows/ci.yml/badge.svg)](https://github.com/arcbaseproject/Ferrum/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/rust-stable-orange.svg)
![Status](https://img.shields.io/badge/status-early%20development-yellow.svg)

</div>

---

## Why Ferrum

Most "optimizer" tools lean on placebo tweaks, made-up performance scores and opaque registry hacks. Ferrum takes the opposite approach:

- **Real state only.** Every value comes straight from `/sys` and `/proc`. Ferrum never assumes a change worked: it reads the value back to confirm.
- **Nothing happens on its own.** Ferrum never optimizes on launch. Dry run is on by default.
- **Least privilege.** The interface runs as your user. Root is requested through `pkexec` for one validated write at a time.
- **No telemetry, no network, no background service.**
- **Lightweight.** GPU-rendered with [GPUI](https://gpui.rs), the framework behind the Zed editor. At idle it uses about 0.1% CPU.

## Features

### Overview
Live CPU usage (overall and per core), clock speed, temperature, RAM and swap, network throughput, disk space and uptime. It also detects your OS, kernel, init system (systemd, runit or OpenRC), package managers and display server (Wayland or X11).

### Processes
A live process list with type-to-search and sortable columns. Ending a process sends a graceful `SIGTERM`, always after a confirmation. Ferrum refuses to end PID 1 or itself.

### Tweaks
A catalog of documented kernel settings. Each one shows its current value, the possible values, the risk level, the expected benefit, side effects, whether it needs root or a reboot, and whether it survives a reboot.

| Tweak | Kernel interface |
|---|---|
| CPU frequency governor | `cpufreq/scaling_governor` |
| Energy performance preference | `cpufreq/energy_performance_preference` |
| Swappiness | `/proc/sys/vm/swappiness` |
| Transparent huge pages | `/sys/kernel/mm/transparent_hugepage/enabled` |
| I/O scheduler (per disk) | `/sys/block/<dev>/queue/scheduler` |

Only the tweaks your hardware and kernel support are shown.

### History and restore
Every apply, dry run and failure is logged with its before, requested and after values. Any successful change can be restored in one click.

## Platform support

| | Linux | Windows | macOS |
|---|:---:|:---:|:---:|
| Monitoring | ✅ Tested | ⚠️ Untested | ⚠️ Untested |
| Processes | ✅ Tested | ⚠️ List only | ⚠️ Untested |
| Tweaks | ✅ Read and dry run tested | ❌ | ❌ |
| History | ✅ Tested | — | — |

Ferrum has been tested on CachyOS (Arch) with Wayland. It is designed to work across distributions and init systems, but other setups haven't been tested yet. Reports are welcome.

## Getting started

### Requirements

- Rust stable ([rustup](https://rustup.rs))
- Development packages for xkbcommon, Wayland, Vulkan, fontconfig and freetype

<details>
<summary>Install commands by distribution</summary>

```sh
# Arch / CachyOS / Manjaro
sudo pacman -S --needed base-devel libxkbcommon wayland vulkan-icd-loader fontconfig freetype2

# Debian / Ubuntu
sudo apt install build-essential libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libvulkan-dev libfontconfig-dev libfreetype-dev libx11-xcb-dev libxcb1-dev

# Fedora
sudo dnf install gcc libxkbcommon-devel libxkbcommon-x11-devel wayland-devel \
  vulkan-loader-devel fontconfig-devel freetype-devel libxcb-devel
```

</details>

### Build and run

```sh
git clone https://github.com/arcbaseproject/Ferrum.git
cd Ferrum
./run.sh
```

`run.sh` builds an optimized release binary and starts it. To build without running it:

```sh
cargo build --release   # binary at target/release/ferrum
```

To see which tweaks your system supports without opening the app (this only reads):

```sh
cargo run -p ferrum-core --example probe
```

### Keyboard shortcuts

| Keys | Action |
|---|---|
| `Ctrl+1` to `Ctrl+4` | Switch page |
| `Ctrl+T` | Toggle dark or light theme |
| Type on Processes or Tweaks | Filter the list |
| `Esc` | Clear the filter or cancel a confirmation |

## How applying a tweak works

1. Pick a proposed value and press **Apply**.
2. With **dry run on** (the default), Ferrum validates the value and records it in history. Nothing is written.
3. With **dry run off**, Ferrum asks for confirmation, then runs:
   ```
   pkexec ferrum --ferrum-helper write <tweak-id> <value>
   ```
   The helper rebuilds the tweak list from the live system, rejects unknown tweak IDs and values that aren't allowed, and writes only that tweak's own kernel files. It never runs a shell.
4. Ferrum reads the value back and marks the change **applied** only if it matches.

These tweaks are runtime settings: the kernel resets them at reboot. History is stored in `$XDG_DATA_HOME/ferrum/history.jsonl`, usually `~/.local/share/ferrum/history.jsonl`.

## Project layout

```
crates/
  core/   detection, monitoring, tweak registry, history, privileged helper (no UI code)
  app/    GPUI interface and the ferrum binary
```

To add a tweak, append a `Tweak` entry in [`crates/core/src/tweaks.rs`](crates/core/src/tweaks.rs). The interface picks it up automatically.

## Roadmap

- [ ] Tweaks that survive a reboot (`sysctl.d`, udev rules)
- [ ] Disk cleanup with a full preview before anything is deleted
- [ ] Service manager for systemd, runit, OpenRC and launchd
- [ ] Process tree and priority control
- [ ] GPU monitoring
- [ ] Hardware details page
- [ ] Optimization profiles with a preview of every change
- [ ] Command palette
- [ ] Packaging: AppImage and distribution packages
- [ ] Windows and macOS backends

## Contributing

Issues and pull requests are welcome. Before you submit, please run:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests must never change the real system. Use the fake-root helpers in `crates/core` instead.

## Dependency note

`libc` is held at 0.2.177 and `sysinfo` is pinned to 0.39.0. The reason: gpui 0.2.2 depends on `xattr 0.2.3`, which doesn't build with newer libc. These pins will be lifted once gpui updates.

## License

Ferrum is free software: you can redistribute it and/or modify it under the terms of the **GNU General Public License, version 3 or (at your option) any later version**. See [LICENSE](LICENSE).
