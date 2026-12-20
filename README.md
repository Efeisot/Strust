# Strust

Rust-first Strata repository: **no desktop app (`app/`) and no Python UI**.
Synced with [`Efeisot/Strata`](https://github.com/Efeisot/Strata) (upstream `Niko1221/Strata` v0.2.35 + `hip-gfx1200` RDNA4 RX 9060 XT support).

See **[INDEX.md](INDEX.md)** for the full repository map and **[docs/README.md](docs/README.md)** for the complete indexed documentation.

## Layout

- `cli/` — Standalone native Rust CLI (`strata` binary): `qr`, `estimate`, `--vram-mib` / `--vram-reserve-mib` / `--gpu-usage-limit`, `hub`, `presets`, `connection`, `config show`, `status --json`, `monitor --once --json`, `logs --json`, `models list --served --json`, `topo`, `complete`, `install`
- `mobile/` — Flutter client modeled after Strata's web UI: multi-conversation streaming chat (Markdown/code blocks, collapsible `Thinking` block, cancel/regenerate, TTFT & `tok/s`), `Sampling` sheet, QR pairing & saved servers, live `/v1/telemetry` & `/v1/activity` monitor, multi-user speed estimator, grouped Settings, and atomic local JSON persistence
- `engine/` — Full Strata C++/CUDA/HIP/SYCL/Metal engine source tree (including `nemochonk`, `qwen35`, `inkling2`, `hy4flash`, `ling32`, `q4lite`, `kernels`, `prefill`, `program`, `third_party`), plus Strust's MiniCPM5 host router, runtime config planner, GFX1200 chunk/default headers, GPU duty-cycle limiter, and RX 9060 XT tuning table
- `tools/` — Strata packaging, benchmark, contract checks, quant tools, and `tools/hip/` with all AMD HIP tuning tables (`gfx1030`, `gfx1100`, `gfx1103`, `gfx1150`, `gfx1151`, `gfx1200`, `gfx1201`) + `gfx1200-run.sh`
- `docs/` — Complete indexed Strata & Strust documentation (including `AMD_HIP_GFX1200.md`, `RUST_CLI.md`, `NEMOCHONK.md`, hardware guides, and benchmark reports)
- `models/` & `engines/` — Local folders for GGUF weights and compiled engine binaries (gitignored)

## Quick Start

```bash
# Rust CLI: test & build
cargo test --release --manifest-path cli/Cargo.toml
cargo build --release --manifest-path cli/Cargo.toml

# Multi-user speed estimate (RX 9060 XT 16GB preset, 85% GPU limit, 14 GiB VRAM cap)
./cli/target/release/strata estimate --preset rx9060xt --gpu-usage-limit 85 --vram-mib 14336

# Print a QR code for mobile pairing
./cli/target/release/strata qr --port 8080

# Flutter mobile app: analyze & test
(cd mobile && flutter analyze && flutter test)

# Strust engine safety tests (MiniCPM5 router + config planner + GPU duty limiter)
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/gpu_duty_limiter_test.cpp -o /tmp/gpu_duty_limiter_test && /tmp/gpu_duty_limiter_test
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/minicpm5_router_test.cpp -o /tmp/minicpm5_router_test && /tmp/minicpm5_router_test
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/minicpm5_config_test.cpp -o /tmp/minicpm5_config_test && /tmp/minicpm5_config_test
```

## Syncing with `Efeisot/Strata`

```bash
git remote add strata git@github.com:Efeisot/Strata.git
git fetch strata
```
