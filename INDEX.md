# Strust Repository Map

Complete index of **Strust** — Rust-first Strata companion repository (no desktop `app/` and no Python UI).

## Top-Level Layout

| Directory | Purpose | Key Files |
| --- | --- | --- |
| [`cli/`](cli/) | Standalone native Rust CLI (`strata`) | `Cargo.toml`, `grammar.json`, `src/qr.rs`, `src/estimate.rs`, `src/gpu_flags.rs`, `src/hub.rs`, `src/status.rs`, `src/monitor.rs`, `src/logs.rs`, `src/models.rs`, `src/topo.rs`, `src/presets.rs`, `src/connection.rs` |
| [`mobile/`](mobile/) | Flutter mobile/Linux client modeled after Strata's web UI | `lib/main.dart`, `lib/screens/` (`chat_screen.dart`, `connect_screen.dart`, `monitor_screen.dart`, `settings_screen.dart`), `lib/widgets/` (`markdown_text.dart`, `sampling_sheet.dart`), `lib/services/` (`strust_client.dart`, `local_store.dart`), `test/` |
| [`engine/`](engine/) | Full Strata C++/CUDA/HIP/SYCL/Metal engine source + Strust MiniCPM5 & GFX1200 safety | `CMakeLists.txt`, `CMakeLists.strust.txt`, `include/strata/core/{gpu_duty_limiter,minicpm5_config,minicpm5_router,gfx12_chunk,gfx12_extra,gfx12_platform_defaults}.hpp`, `src/{nemochonk,qwen35,inkling2,hy4flash,hy4flash_gguf,ling32,q4lite,kernels,prefill,program,...}/`, `tests/core/{gpu_duty_limiter_test,minicpm5_config_test,minicpm5_router_test,model_family_test}.cpp`, `tuning/gfx1200-hipblaslt-100202.txt` |
| [`tools/`](tools/) | Packaging, checks, benchmarks, quant tools & AMD HIP tuning tables | `tools/hip/` (`gfx1200-hipblaslt-100202.txt`, `gfx1200-run.sh`, `gfx1201-*`, `gfx1100-*`, `gfx1030-*`, `tune_hipblaslt.cpp`, `tune_rocblas.cpp`), `tools/bench/`, `tools/packaging/`, `tools/check_no_ggml.py`, `tools/check_links.py` |
| [`docs/`](docs/) | Full indexed Strata & Strust documentation | [docs/README.md](docs/README.md), [docs/AMD_HIP_GFX1200.md](docs/AMD_HIP_GFX1200.md), [docs/RUST_CLI.md](docs/RUST_CLI.md), [docs/NEMOCHONK.md](docs/NEMOCHONK.md) |
| [`models/`](models/) | Local GGUF / safetensors weights (gitignored) | [models/README.md](models/README.md) |
| [`engines/`](engines/) | Local compiled engine binaries (gitignored) | [engines/README.md](engines/README.md) |
| [`notices/`](notices/) | Upstream model/component license notices | `DFLASH2-TJM8874-MIT.txt`, `INKLING-2-MINI-DFLASH2-APACHE-2.0.txt`, `QWEN4-35B-A3B-APACHE-2.0.txt` |

## Build & Test Matrix

| Component | Command |
| --- | --- |
| Rust CLI | `cargo test --release --manifest-path cli/Cargo.toml && cargo build --release --manifest-path cli/Cargo.toml` |
| Flutter Mobile | `cd mobile && flutter analyze && flutter test` |
| Strust Engine Safety Tests (standalone) | `g++ -std=c++17 -O2 -Iengine/include engine/tests/core/{gpu_duty_limiter_test,minicpm5_router_test,minicpm5_config_test}.cpp` (or copy `engine/CMakeLists.strust.txt` into a scratch dir) |
| AMD RX 9060 XT (`gfx1200`) HIP Build | `cmake -S engine -B build-hip-gfx1200 -G Ninja -DCMAKE_BUILD_TYPE=Release -DSTRATA_ENABLE_HIP=ON -DSTRATA_ENABLE_CUDA=OFF -DCMAKE_HIP_ARCHITECTURES=gfx1200` |

## Quick Links

- [README.md](README.md)
- [docs/README.md](docs/README.md)
- [docs/AMD_HIP_GFX1200.md](docs/AMD_HIP_GFX1200.md)
- [docs/RUST_CLI.md](docs/RUST_CLI.md)
- [mobile/README.md](mobile/README.md)
- [AGENTS.md](AGENTS.md)
