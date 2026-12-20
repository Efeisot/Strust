# Strust

Rust-first Strata companion repository: **no desktop app (`app/`) and no Python UI**.
Linked to [`Efeisot/Strata`](https://github.com/Efeisot/Strata) (synced with upstream `Niko1221/Strata` v0.2.35).

## Layout

- `cli/` — Standalone native Rust CLI (`strata` binary) with:
  - `strata qr` / `strata connect qr` — terminal QR pairing for the mobile app
  - `strata estimate` — multi-user decode throughput estimator (hardware BW or 1-req measured)
  - `--vram-mib`, `--vram-reserve-mib`, `--gpu-usage-limit` — GPU memory & duty-cycle safety flags
  - `hub`, `presets`, `connection`, `config show`, `status --json`, `monitor --once --json`, `logs --json`, `models list --served --json`, `topo`, `complete`, `install`
- `mobile/` — Flutter mobile client modeled after Strata's web UI: multi-conversation streaming chat with Markdown/code blocks & Thinking panel, Sampling sheet, QR pairing & saved servers, live `/v1/telemetry` & `/v1/activity` monitor, multi-user speed estimator, and grouped Settings with local JSON persistence
- `engine/` — MiniCPM5 host router + config & GFX1200 GPU duty-cycle limiter headers and tests (full engine sources live in `Efeisot/Strata`, including `strata-nemochonk` Mistral 5 NemoChonk support)
- `models/` — Local folder for GGUF / safetensors model weights (gitignored)
- `engines/` — Local folder for compiled engine binaries (gitignored)
- `docs/` — Reference documentation (`RUST_CLI.md`, `NEMOCHONK.md`)

## Quick Start

```bash
# Build & test the standalone Rust CLI
cargo test --release --manifest-path cli/Cargo.toml
cargo build --release --manifest-path cli/Cargo.toml

# Multi-user speed estimate (RX 9060 XT 16GB preset, 85% GPU limit, 14 GiB VRAM cap)
./cli/target/release/strata estimate --preset rx9060xt --gpu-usage-limit 85 --vram-mib 14336

# Print a QR code for mobile pairing
./cli/target/release/strata qr --port 8080

# Run engine GPU safety tests
g++ -std=c++17 -O2 -Iengine/include engine/tests/core/gpu_duty_limiter_test.cpp -o /tmp/gpu_duty_limiter_test && /tmp/gpu_duty_limiter_test
```

## Syncing with `Efeisot/Strata`

```bash
git remote add strata git@github.com:Efeisot/Strata.git
git fetch strata
```
