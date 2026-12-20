# Strust

Rust-first Strata repository: **no desktop app (`app/`) and no Python UI**.
Synced with [`Efeisot/Strata`](https://github.com/Efeisot/Strata) (upstream `Niko1221/Strata` v0.2.35 + `hip-gfx1200` RDNA4 RX 9060 XT support).

See **[INDEX.md](INDEX.md)** for the full repository map, **[docs/MINICPM5.md](docs/MINICPM5.md)** for real RX 9060 XT benchmarks, and **[docs/README.md](docs/README.md)** for the complete indexed documentation.

## Layout

- `cli/` — Standalone native Rust CLI (`strata` binary): `serve` (launches `strata-minicpm5` with `--qr`, `--api-key`, and safety flags), `qr`, `estimate`, `--vram-mib` / `--vram-reserve-mib` / `--gpu-usage-limit`, `hub`, `presets`, `connection`, `config show`, `status --json`, `monitor --once --json`, `logs --json`, `models list --served --json`, `topo`, `complete`, `install`
- `mobile/` — Flutter mobile/Linux client modeled after Strata's web UI: **TR / EN localization**, **camera QR scanner** (`mobile_scanner`, safe paste fallback on Linux), **same-network LAN host discovery** (UDP beacon + HTTP subnet scan), multi-conversation streaming chat (Markdown/code blocks, collapsible `Thinking` block, context usage ring, Markdown export, cancel/regenerate, TTFT & `tok/s`), `Sampling` sheet, live `/v1/telemetry` & `/v1/activity` monitor with GPU/VRAM/expert card, multi-user speed estimator, grouped Settings, and local persistence (`path_provider` on Android/iOS, `~/.strust/mobile_state.json` on Linux)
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

| Quant | Mode | VRAM | Limit | Prefill | Decode |
| --- | --- | --- | --- | --- | --- |
| `Q4_K_M` (9.12 GB) | Full VRAM (`4320/4320`) | `8625 / 14512 MiB` | `100%` | `38.3 tok/s` | `37.3 tok/s` |
| `Q4_K_M` (9.12 GB) | Full VRAM (`4320/4320`) | `8625 / 14512 MiB` | `85%` | `29.4 tok/s` | `26.4–28.8 tok/s` |
| `Q4_K_M` (`--vram-mib 5120`) | Hybrid (`2414/4320` GPU, parallel cold) | `5119 / 5120 MiB` | `100%` | `14.7 tok/s` | `14.6 tok/s` |
| `Q8_0` (15.97 GB) | Hybrid (`2468/4320` GPU, free-VRAM slab)* | `9132 / 9134 MiB` | `100%` | `8.6 tok/s` | `9.4 tok/s` |

See [docs/MINICPM5.md](docs/MINICPM5.md) for the full benchmark table and parity results.

## Syncing with `Efeisot/Strata`

```bash
git remote add strata git@github.com:Efeisot/Strata.git
git fetch strata
```
