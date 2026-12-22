# Strust

Rust-first Strata repository: **no desktop app (`app/`) and no Python UI**.
Synced with [`Efeisot/Strata`](https://github.com/Efeisot/Strata) (upstream `Niko1221/Strata` **v0.2.38** / engine **0.1.90** + `hip-gfx1200` RDNA4 RX 9060 XT support).

See **[INDEX.md](INDEX.md)** for the full repository map, **[docs/MINICPM5.md](docs/MINICPM5.md)** for real RX 9060 XT benchmarks, and **[docs/README.md](docs/README.md)** for the complete indexed documentation.

## Layout

- `cli/` — Standalone native Rust CLI (`strata` `0.2.38`, build `0.1.90`): `downloads` (`list`/`get`/`loras` curated catalog for models, DSpark drafter, and harness LoRAs like Qwen4-35B-A3B Pi LoRA & Inkling-2-Mini Hermes LoRA), `serve` (`--model` / `--model-path`, repeatable `--lora PATH[:SCALE]` & `--lora auto`, `--draft` / `--draft-window` / `--draft-conf`, `--qr`, `--api-key`, safety flags), `families`, `update --check`, `qr`, `estimate --family`, `hub`, `presets`, `connection`, `config show`, `status --json`, `monitor --once --json`, `logs --json`, `models list --served --json`, `topo`, `complete`, `install`
- `mobile/` — Flutter Android/Linux client designed in **Android 16/17 Material 3 Expressive (AOSP)**: `dynamic_color` (System / Dark / Light), segmented grouped list containers, chunky gapped sliders, floating capsule navigation bar, searchable/date-grouped **Chat History Drawer** (pin/rename/export/delete), **Vision / Image Upload** (`image_picker` + Linux file chooser, auto-detect + Settings override, OpenAI `image_url` base64 streaming), **TR / EN localization**, **camera QR scanner** (`mobile_scanner`), **LAN host discovery** (UDP + HTTP), live `/v1/telemetry` hero cards & GPU/VRAM monitor, and local persistence
- `engine/` — Full Strata C++/CUDA/HIP/SYCL/Metal engine source tree plus standalone **`strata-minicpm5`** (`mmap`, GPT-2 BPE + ChatML, `<think>`/`[THINK]` splitter, online-softmax GQA, free-VRAM contiguous per-layer slab allocator, parallel CPU cold-expert offload, `--api-key`, UDP LAN beacon) and Strust safety tests
- `tools/` — Strata packaging, benchmark, contract checks, quant tools, and `tools/hip/` with all AMD HIP tuning tables (`gfx1030`–`gfx1201`) + `gfx1200-run.sh`
- `docs/` — Indexed Strata & Strust documentation (0 broken links across top-level and `docs/lang/*.md`)
- `.github/workflows/ci.yml` — CI for Rust CLI, Engine Safety & MiniCPM5 CPU, Flutter Mobile, and Docs Link Check
- `models/` & `engines/` — Local folders for GGUF weights and compiled engine binaries (gitignored)

## Quick Start

```bash
# Rust CLI: test & build
cargo test --release --manifest-path cli/Cargo.toml
cargo build --release --manifest-path cli/Cargo.toml

# Download official MiniCPM5-15B-A2.5B GGUFs (Q4_K_M + Q8_0)
./cli/target/release/strata hub download openbmb/MiniCPM5-15B-A2.5B-GGUF \
  --file '*Q4_K_M.gguf' --file '*Q8_0.gguf' --dest models/openbmb-minicpm5

# Serve with desktop safety limits, UDP LAN discovery, and terminal QR pairing
./cli/target/release/strata serve \
  --model models/openbmb-minicpm5/MiniCPM5-15B-A2.5B-Q4_K_M.gguf \
  --port 8080 --vram-reserve-mib 1792 --gpu-usage-limit 85 --qr

# Flutter client: analyze, test, run on Linux (X11/Xlibre), or build Android APK
(cd mobile && flutter analyze && flutter test)
(cd mobile && flutter build linux --debug && ./build/linux/x64/debug/bundle/strust_mobile)
(cd mobile && flutter build apk --debug) # -> mobile/build/app/outputs/flutter-apk/app-debug.apk

# Strust engine safety tests
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/gpu_duty_limiter_test.cpp -o /tmp/gpu_duty_limiter_test && /tmp/gpu_duty_limiter_test
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/minicpm5_router_test.cpp -o /tmp/minicpm5_router_test && /tmp/minicpm5_router_test
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/minicpm5_config_test.cpp -o /tmp/minicpm5_config_test && /tmp/minicpm5_config_test
```

## Real RX 9060 XT (`gfx1200`) Summary

| Quant | Mode | Prefill | Decode |
| --- | --- | ---: | ---: |
| `Q4_K_M` (9.12 GB) | Full VRAM (`4320/4320`, `2048` ctx) | **`3,361.7 tok/s`** | **`117.2–121.5 tok/s`** |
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

## Syncing with `Efeisot/Strata`

```bash
git remote add strata git@github.com:Efeisot/Strata.git
git fetch strata
```
