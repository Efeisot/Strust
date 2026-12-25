<p align="center">
  <img src="mobile/assets/strust_icon.png" width="128" height="128" alt="Strust Icon" />
</p>

<h1 align="center">Strust</h1>

<p align="center">
  <strong>100% Python-free, Rust-first fork of <a href="https://github.com/Niko1221/Strata">Niko1221/Strata</a></strong><br/>
  Native Rust 9-Menu TUI Launcher · 7-Tab Live Monitor · AMD RDNA4 HIP MiniCPM5 Engine · Android Material 3 Expressive Client
</p>

---

**Strust** is built on top of upstream [**Strata**](https://github.com/Niko1221/Strata) (synced through **v0.2.43** / engine **0.1.95**, including **Hy4.1-Flash GGUF**, **DeepSeek-V4.1-Flash (`1214` & `1017`)**, **NemoChonk-Nano-95B GSQ-RCO HIP**, **Muse-Glimmer 1.5 30B**, **Qwen4-35B-A3B**, **Qwen3.8-Flash-Next & 27B**, **Inkling-2-Mini**, and **Ling-3.2-Air**) via [`Efeisot/Strata`](https://github.com/Efeisot/Strata), with the Electron desktop app (`app/`) and Python CLI completely replaced by **native Rust** and **Flutter**.

See **[INDEX.md](INDEX.md)** for the full repository map, **[docs/MINICPM5.md](docs/MINICPM5.md)** for real RX 9060 XT benchmarks, **[docs/RUST_CLI.md](docs/RUST_CLI.md)** for CLI reference, and **[docs/README.md](docs/README.md)** for the complete indexed documentation.

## What Strust Adds on Top of Strata

- **100% Native Rust CLI & Full-Screen TUI (`cli/`, `strust` `0.2.40`):**
  - **9-Menu Preset Launcher (`strust` / `strust launch`):** Full `ratatui` port of Strata's launcher (`Model`, `Cards`, `Folder`, `Context`, `Extras`, `Parallel`, `Tuning`, `Advanced`, `Access`) with a collapsible **Model Tree Picker** (deferred download on launch), inline editable **Known Engine Flags & Env** table, **Pre-launch Test (`t`)**, **Speed Test (`B`)**, **Auto-Tune (`T`)**, and **9 TUI color themes (`p`)** including **AMOLED** and **Gruvbox**.
  - **Menu 5 (`Extras`) & Live Hugging Face LoRAs:** Checkable `mmproj` (vision), `DSpark` drafters, curated harness LoRAs, and live Hugging Face community LoRA search (`f`) & 1-click download (`d` / `D`).
  - **7-Tab Live Monitor (`strust monitor`):** `[1] Overview` (VRAM/Experts/RAM/Duty gauges + `tok/s` sparklines), `[2] Detail`, `[3] Slots`, `[4] Hardware`, `[5] Tuning`, `[6] Logs`, and `[7] Connect` (Mobile QR + **live post-launch Coding Harness Connect** for OpenCode, Pi, Claude Code, Codex, Continue, Cline, Roo Code, Aider, Cursor).
  - **Complete Native Subcommands:** `launch`, `serve`, `chat`, `downloads`, `models [list|explain]`, `status`, `monitor`, `logs`, `connect`, `bench [run|report|compare]`, `tune [plan|run|apply|rollback]`, `scan`, `drafting`, `split`, `doctor`, `components`, `families`, `estimate`, `qr`, `presets`, `hub`, `topo`, `update`.
- **Standalone Native `strata-minicpm5` Engine (`engine/src/minicpm5/`):**
  - AMD RDNA4 (`gfx1200`, RX 9060 XT) **Wave32 FP16 WMMA FlashAttention-2** prefill (`3,361–3,618 tok/s`), batched `hipBLASLt` + grouped WMMA MoE, **Split-K FlashDecoding**, **lazy 16K-chunk KV cache** (keeps `4320/4320` experts on GPU even at `256K` ctx), **DSpark block drafter** with on-the-fly BF16→Q8_0 GPU upload, **universal PEFT/GGUF LoRA loader**, and strict OpenAI/SSE/UTF-8 compatibility (Atomic Chat, OpenCode, Strust Mobile).
- **Android 16/17 Material 3 Expressive Client (`mobile/`):**
  - **7 Color Themes** (`Dynamic / Wallpaper`, `Obsidian Copper`, `Ocean Blue`, `Emerald Forest`, `Amethyst Purple`, `Crimson Rose`, `Monochrome Slate`), TR/EN localization, searchable **Chat History Drawer**, **Vision image upload**, **QR scanner** + **UDP LAN discovery**, and live GPU/telemetry monitor.

## Strust vs. Strata — Component Comparison

| Component | Upstream **Strata** (`v0.2.43`) | **Strust** (`v0.2.43`) | What We Changed / Added |
| :--- | :--- | :--- | :--- |
| **CLI & TUI Launcher** | Python (`terminal/strata_cli/`) + thin Rust wrapper | **100% Native Rust** (`cli/`, `ratatui`) | Zero Python dependency; full 9-menu preset editor, collapsible Model Tree Picker, inline editable Advanced flags, 9 TUI themes (incl. **AMOLED** & **Gruvbox**), `116` unit tests |
| **Live Monitor** | Python Rich/Textual monitor | **Native Rust 7-Tab TUI** (`strust monitor`) | `[1] Overview` gauges/sparklines, `[2] Detail`, `[3] Slots`, `[4] Hardware`, `[5] Tuning`, `[6] Logs`, `[7] Connect` (QR + live post-launch Harness Connect) |
| **Desktop / Mobile UI** | Electron desktop app (`app/`) | **Flutter Android/Linux Client** (`mobile/`) | Replaced Electron with Android 16/17 Material 3 Expressive app (7 color themes, TR/EN, Chat History, Vision upload, QR + UDP LAN discovery) |
| **MiniCPM5-15B-A2.5B Engine** | Not included *(PR [#11138](https://github.com/Niko1221/Strata/pull/11138) opened upstream)* | **Standalone `strata-minicpm5`** (`engine/src/minicpm5/`) | RDNA4 `gfx1200` Wave32 FP16 WMMA FlashAttention-2 (`3,618 tok/s` pp), Split-K FlashDecoding, lazy 16K-chunk `256K` KV, DSpark BF16→Q8_0 drafter (`147.9 tok/s`), universal PEFT/GGUF LoRA |
| **Core Strata Engines** | `qwen4`, `nemochonk`, `inkling2`, `glimmer`, `ling32`, `dsv41`, `hy4-flash` (`Hy4.1-Flash`) | **Synced 1:1 through `v0.2.43`** (`engine 0.1.95`) | All upstream CUDA/HIP/Metal/SYCL/CPU engines & tests synced cleanly while preserving `strata-minicpm5` |
| **Model Catalog (`downloads`)** | Official Strata catalog | **Strata + 44 `ISTA-DASLab` GSQ-RCO & `Kujirachan` CHiPS-Abliterated** | Added `ISTA-DASLab/*-GSQ-RCO-GGUF` (Muse-Glimmer, Qwen4, DeepSeek-V4.1-Flash 1214/1017/Coder, NemoChonk, Qwen3.8-27B/Flash, Inkling-2-Mini), `mmproj`, `DSpark`/`DFlash`/`MTP` drafters & live HF LoRA search |
| **Coding Harness Integration** | `strata connect` (Python) | **Native Rust `strust connect` + Monitor `[7] Connect`** | Direct 1-click config writer for OpenCode (fixed singular `provider` schema), Pi, Claude Code, Codex, Continue, Cline, Roo Code, Aider, Cursor |
| **Auto-Tune & Benchmarking** | `strata tune` / `bench` (Python) | **Native Rust `strust tune` & `bench`** | `--mode quick\|thorough`, `--apply`, `--vram-reserve-mib`, auto-runs before launch when enabled in Menu 7 (`Tuning`), durable JSON jobs & rollback |
| **Self-Updater** | Python updater pointing to `Niko1221/Strata` | **Native Rust `strust update`** | Checks `Efeisot/Strust` GitHub Releases & git `origin/main`; auto-updates via `--from-source` (`git pull` + `cargo build`) or `--from-release` without touching `~/.local/bin/strata` |

## Easy Installation (Quick Start)

> **Co-exists safely with Strata:** Installing `strust` only creates `~/.local/bin/strust` and **never overwrites** an existing `~/.local/bin/strata`.

### Option A — 1-Minute Quick Install (CLI + TUI)

Works with **all Strata engine backends** (NVIDIA CUDA, AMD ROCm/HIP, Apple Metal, Intel SYCL, and CPU). Make sure you have `git` and `rustup` (`cargo`) installed, then run:

```bash
git clone https://github.com/Efeisot/Strust.git && cd Strust \
  && cargo build --release --manifest-path cli/Cargo.toml \
  && mkdir -p ~/.local/bin \
  && ln -sf "$(pwd)/cli/target/release/strust" ~/.local/bin/strust \
  && strust --version
```

*(Ensure `~/.local/bin` is in your `PATH`: `export PATH="$HOME/.local/bin:$PATH"`.)*

Then launch the TUI and pick any model:

```bash
strust launch
```

<details>
<summary><strong>Optional: Building the standalone <code>strata-minicpm5</code> engine from source</strong></summary>

If you specifically want to run **MiniCPM5-15B-A2.5B** with our standalone `strata-minicpm5` engine (ROCm HIP or CPU), see [docs/MINICPM5.md](docs/MINICPM5.md) or build it with CMake + Ninja:

```bash
# AMD ROCm HIP (adjust -DCMAKE_HIP_ARCHITECTURES to your GPU, e.g. gfx1200 / gfx1100)
cmake -S engine/src/minicpm5 -B /tmp/mc5-build -G Ninja -DCMAKE_BUILD_TYPE=Release -DMC5_ENABLE_HIP=ON -DCMAKE_HIP_ARCHITECTURES=gfx1200 \
  && cmake --build /tmp/mc5-build -j \
  && mkdir -p engines && cp /tmp/mc5-build/strata-minicpm5 engines/strata-minicpm5

# Or CPU-only: replace -DMC5_ENABLE_HIP=ON with -DMC5_ENABLE_HIP=OFF
```
</details>

### Keeping Strust Up to Date (`strust update`)

```bash
# Check for updates (GitHub Releases + git origin/main)
strust update --check

# Preview what will be updated without changing anything
strust update --dry-run

# Update Strust automatically (git pull + release build + atomic symlink refresh)
strust update
```

## Detailed Setup & Usage

### Prerequisites

- **Rust** (`1.77+` via [rustup](https://rustup.rs)) — for `strust` CLI & TUI
- **CMake 3.22+**, **Ninja**, **C++17/20 compiler** (`g++`/`clang++`), and **ROCm 6.x/7.x (`hipcc`, `hipblaslt`)** for AMD GPU acceleration (or CPU-only fallback)
- **Optional:** `qrencode` for terminal QR codes; **Flutter 3.24+** only if building the Android/Linux app from source

### 1. Launch, Download Models & Connect Harnesses

```bash
# Open the full-screen 9-menu TUI launcher (pick models, Extras/LoRAs, test & launch)
strust launch

# Or download & quick-launch from the command line
strust downloads list
strust downloads get minicpm5-q4
strust downloads get minicpm5-dspark
strust launch --quick

# Connect OpenCode, Pi, Claude Code, Codex, etc. (or press `7` -> `a` in the live Monitor)
strust connect opencode --url http://127.0.0.1:8080 --model minicpm5-15b-a2.5b --apply
strust connect pi       --url http://127.0.0.1:8080 --model minicpm5-15b-a2.5b --apply

# Run health check, speed test, or auto-tuning
strust doctor
strust bench --prompt-tokens 2048 --gen 128
strust tune plan
```

### 4. Android Mobile App (APK or Build from Source)

- **Prebuilt Beta APK:** Download `strust-mobile-v0.2.38-beta.1.apk` from [**GitHub Releases**](https://github.com/Efeisot/Strust/releases/tag/v0.2.38-beta.1) and install on Android.
- **Build from Source:**
  ```bash
  cd mobile
  flutter analyze && flutter test
  flutter build apk --release   # -> build/app/outputs/flutter-apk/app-release.apk
  flutter build linux --debug   # -> build/linux/x64/debug/bundle/strust_mobile
  ```

## Real RX 9060 XT (`gfx1200`) Summary

| Quant | Mode | Prefill | Decode |
| --- | --- | ---: | ---: |
| `Q4_K_M` (9.12 GB) | Full VRAM (`4320/4320`, `256K` lazy KV) | **`3,361.7–3,618.1 tok/s`** | **`117.2–121.5 tok/s`** |
| `Q4_K_M` + **DSpark** | Full VRAM (`--draft-conf 0.5`, Q8_0 draft, exact) | **`3,361.7 tok/s`** (`2048`) | **`147.9 tok/s`** |
| `Q8_0` (15.97 GB) | Hybrid (`4153/4320` GPU, `512` pp) | **`1,134.4 tok/s`** | **`81.7 tok/s`** |
| `Q8_0` + **DSpark** | Hybrid (`3994/4320` GPU, `--draft-conf 0.5`, exact) | **`1,134.4 tok/s`** (`512`) | **`111.8 tok/s`** |

See [docs/MINICPM5.md](docs/MINICPM5.md) for the full benchmark table and parity results.

## Screenshots

| Native Rust 9-Menu Launcher (`strust launch`) | 7-Tab Live GPU & Throughput Monitor |
| :---: | :---: |
| ![9-Menu Launcher](docs/screenshots/tui-launcher-9menus.jpg) | ![Live Monitor Overview](docs/screenshots/tui-monitor-overview.jpg) |

| Live Engine Logs, Activity & QR Pairing | Android Material 3 Expressive Client |
| :---: | :---: |
| ![Monitor Logs & QR](docs/screenshots/tui-monitor-logs.jpg) | <img src="docs/screenshots/mobile-chat.jpg" width="260" alt="Strust Mobile Chat" /> |

## Upstream Reference & Credits

Strust is based on [**Niko1221/Strata**](https://github.com/Niko1221/Strata) (and [`Efeisot/Strata`](https://github.com/Efeisot/Strata)). All core engine architectures (`qwen4`, `nemochonk`, `inkling2`, `glimmer`, `ling32`, `dsv41`) and documentation originate from upstream Strata.

```bash
git remote add strata git@github.com:Efeisot/Strata.git
git fetch strata
```
