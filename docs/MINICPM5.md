# MiniCPM5-15B-A2.5B (`strata-minicpm5`)

Standalone native **Strust** engine for OpenBMB `MiniCPM5-15B-A2.5B` (`minicpm5_moe`) supporting **AMD HIP `gfx1200` (Radeon RX 9060 XT, RDNA 4)** and a portable **CPU reference** backend.

## Features

- **GGUF Loader & Layout Validation** — Reuses `strata/artifact/gguf_reader.hpp` (`check_architecture_minicpm5`) and `strata/core/family_layout.hpp` (`check_gguf_layout`).
- **v1 Quantization Formats** — `F32`, `F16`, `BF16`, `Q8_0`, `Q4_K`, `Q6_K` (covering `Q4_K_M` GGUFs).
- **Architecture Fidelity** — GQA attention (no Q/K norm), **separate attention gate** (`attn_out *= sigmoid(attn_gate)`), leading dense SwiGLU FFN (`layer < n_dense_layers`), **SIGMOID/top-k MoE router** (unbiased weights, normalized, scale `3.66`, `exp_probs_b.bias`), and ungated shared expert.
- **RX 9060 XT (`gfx1200`) Safety & Hybrid Offload** — Integrates `minicpm5_config.hpp` (`plan_minicpm5_runtime`) and `gpu_duty_limiter.hpp`: honors `--vram-mib`, `--vram-reserve-mib`, and `--gpu-usage-limit`. Experts that exceed the VRAM budget seamlessly execute on CPU and accumulate back into the GPU hidden state.
- **Built-in HTTP+SSE Server** — Zero-dependency POSIX server exposing:
  - `GET /health`
  - `GET /v1/models`
  - `GET /v1/telemetry` (exact Strata `schema_version: 1` contract for `strata status --json`, `strata logs --json`, and `Strust/mobile`)
  - `GET /v1/activity`
  - `POST /v1/chat/completions` (streaming SSE & non-streaming, `usage`, `timings`, `temperature`/`top_p`/`top_k`/`repeat_penalty`/`max_tokens`/`seed`)

## Build & Test

### AMD HIP `gfx1200` (RX 9060 XT)

```bash
cmake -S engine/src/minicpm5 -B /tmp/mc5-hip-build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DMC5_ENABLE_HIP=ON \
  -DCMAKE_HIP_ARCHITECTURES=gfx1200
cmake --build /tmp/mc5-hip-build -j
/tmp/mc5-hip-build/minicpm5_unit_test
```

### CPU-only Reference

```bash
cmake -S engine/src/minicpm5 -B /tmp/mc5-cpu-build -DCMAKE_BUILD_TYPE=Release -DMC5_ENABLE_HIP=OFF
cmake --build /tmp/mc5-cpu-build -j
ctest --test-dir /tmp/mc5-cpu-build --output-on-failure
```

## Run

```bash
# Download official GGUF (via Rust CLI)
./cli/target/release/strata hub list --search MiniCPM5 --gguf
./cli/target/release/strata hub download openbmb/MiniCPM5-15B-A2.5B-GGUF --file '*Q4_K_M.gguf'

# Start HTTP+SSE server on RX 9060 XT with desktop safety limits
./engines/strata-minicpm5 \
  --model /path/to/MiniCPM5-15B-A2.5B-Q4_K_M.gguf \
  --host 0.0.0.0 --port 8080 \
  --vram-reserve-mib 1792 --gpu-usage-limit 85

# Check status from Rust CLI or pair mobile app
./cli/target/release/strata status --json --url http://127.0.0.1:8080
./cli/target/release/strata qr --port 8080 --model minicpm5-15b-a2.5b
```

## Verified Results

- **Silicon verified on AMD Radeon RX 9060 XT (`gfx1200`, wave32, ROCm 7.2):**
  - `minicpm5_unit_test` (synthetic mixed `F32`/`F16`/`BF16`/`Q8_0` `minicpm5_moe` GGUF + `Q4_K`/`Q6_K` quantizer checks): **ALL PASSED**
  - Full-VRAM HIP vs CPU parity: **`cos = 1.00000000`**, identical top-1 greedy token (`36/36`)
  - Hybrid VRAM/CPU expert offload (2 GPU / 2 CPU) vs CPU parity: **`cos = 1.00000000`**, identical top-1 greedy token (`36/36`)
  - End-to-end live server verified with `strata status --json`, `strata models list --served --json`, `strata logs --json`, `curl` SSE, and Flutter `StrustClient`.
