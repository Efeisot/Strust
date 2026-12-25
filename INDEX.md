# Strust — Repository Index

Clean, navigable map of **Strust** (`v0.2.43` / engine `0.1.95`) — 100% Python-free, Rust-first fork of [Niko1221/Strata](https://github.com/Niko1221/Strata) with native `strata-minicpm5` RDNA4 HIP engine and Flutter Android/Linux client.

---

## 1. Repository Structure

| Folder | Role | Key Entry Points |
| :--- | :--- | :--- |
| **[`cli/`](cli/)** | Native Rust CLI & full-screen `ratatui` TUI (`strust`) | [Cargo.toml](cli/Cargo.toml), [build.rs](cli/build.rs), [src/main.rs](cli/src/main.rs) |
| **[`engine/`](engine/)** | C++/CUDA/HIP/SYCL/Metal engines (`v0.2.43` / `0.1.95`, incl. `Hy4.1-Flash`) + standalone **`strata-minicpm5`** | [CMakeLists.txt](engine/CMakeLists.txt), [src/minicpm5/](engine/src/minicpm5/), [include/strata/core/](engine/include/strata/core/) |
| **[`mobile/`](mobile/)** | Flutter Android 16/17 Material 3 Expressive & Linux client | [lib/main.dart](mobile/lib/main.dart), [lib/screens/](mobile/lib/screens/), [lib/services/](mobile/lib/services/) |
| **[`docs/`](docs/)** | Benchmarks, architecture notes, CLI reference & troubleshooting | [docs/README.md](docs/README.md), [docs/MINICPM5.md](docs/MINICPM5.md), [docs/RUST_CLI.md](docs/RUST_CLI.md), [docs/AMD_HIP_GFX1200.md](docs/AMD_HIP_GFX1200.md) |
| **[`tools/`](tools/)** | AMD HIP tuning tables, benchmark scripts & cleanroom checks | [tools/hip/](tools/hip/), [tools/bench/](tools/bench/), [tools/check_no_ggml.py](tools/check_no_ggml.py) |
| **[`models/`](models/)** | Local GGUF / safetensors weights *(gitignored)* | [models/README.md](models/README.md) |
| **[`engines/`](engines/)** | Compiled local engine binaries *(gitignored)* | [engines/README.md](engines/README.md) |
| **[`notices/`](notices/)** | Upstream model & component license notices | `DFLASH2-TJM8874-MIT.txt`, `INKLING-2-MINI-DFLASH2-APACHE-2.0.txt`, `QWEN4-35B-A3B-APACHE-2.0.txt` |

---

## 2. Rust CLI & TUI Modules (`cli/src/`)

| Area | Files | What It Owns |
| :--- | :--- | :--- |
| **TUI Launcher & Editor** | `tui_app.rs`, `tui_settings.rs`, `tui_store.rs`, `tui_catalog.rs` | 9-menu preset editor, Model Tree Picker, interactive File Manager, model deletion (`x`/`Del`), 9 color themes (`AMOLED`, `Gruvbox`, etc.), deferred downloads, default Extras auto-tick |
| **Live Monitor** | `tui_monitor.rs`, `monitor.rs`, `logs.rs`, `status.rs` | 7-tab live GPU/VRAM/throughput TUI (`Overview`..`Connect`), sparklines, post-launch Coding Harness Connect, QR pairing |
| **Engine Dispatch & Serving** | `launch.rs`, `serve.rs`, `gpu_flags.rs`, `estimate.rs` | `minicpm5_moe` -> native `strata-minicpm5`; all other families -> Strata backend; VRAM fit & GPU duty limits |
| **Downloads & Hub** | `downloads.rs`, `hub.rs`, `families.rs`, `models.rs` | Curated Strata + 44 `ISTA-DASLab` GSQ-RCO & `Kujirachan` CHiPS catalog, single-line progress bar + ETA, `downloads remove`, live HF LoRA search |
| **Tuning, Bench & Maintenance** | `tune.rs`, `extra_cmds.rs`, `update.rs`, `connect.rs`, `chat.rs`, `qr.rs` | `tune` (`quick`/`thorough`/`--apply`/`rollback`), `bench`, `doctor`, `components prune --keep 3`, native Rust `strust update`, OpenCode/Pi/Claude/Codex harness writer |

---

## 3. Common Commands

| Task | Command |
| :--- | :--- |
| **Build & Test Rust CLI** | `cargo test --manifest-path cli/Cargo.toml && cargo build --release --manifest-path cli/Cargo.toml` |
| **Self-Update Strust** | `strust update --check` / `strust update --dry-run` / `strust update` |
| **Prune Old Engine Backups (max 3)** | `strust components prune --keep 3 --dry-run` |
| **Build `strata-minicpm5` (ROCm `gfx1200`)** | `cmake -S engine/src/minicpm5 -B /tmp/mc5-hip -G Ninja -DCMAKE_BUILD_TYPE=Release -DMC5_ENABLE_HIP=ON -DCMAKE_HIP_ARCHITECTURES=gfx1200 && cmake --build /tmp/mc5-hip -j` |
| **Build & Test Flutter App** | `cd mobile && flutter analyze && flutter test && flutter build apk --release` |

---

## 4. Key Documentation

- **[README.md](README.md)** — Overview, Strust vs. Strata comparison table, 1-minute Easy Install & screenshots
- **[docs/MINICPM5.md](docs/MINICPM5.md)** — `strata-minicpm5` architecture, RX 9060 XT (`gfx1200`) benchmarks & DSpark parity
- **[docs/RUST_CLI.md](docs/RUST_CLI.md)** — Complete `strust` CLI & TUI reference
- **[docs/AMD_HIP_GFX1200.md](docs/AMD_HIP_GFX1200.md)** — RDNA4 HIP tuning & safety limits
- **[mobile/README.md](mobile/README.md)** — Android / Linux Flutter client guide
