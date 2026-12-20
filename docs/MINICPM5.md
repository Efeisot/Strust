# MiniCPM5-15B-A2.5B (`strata-minicpm5`)

Standalone native **Strust** engine for OpenBMB `MiniCPM5-15B-A2.5B` (`minicpm5_moe`) supporting **AMD HIP `gfx1200` (Radeon RX 9060 XT, RDNA 4)** and a portable **CPU reference** backend.

## Features

- **GGUF Loader & Layout Validation** — POSIX `mmap` (`PROT_READ`, `MAP_PRIVATE`, instant ~43 ms load on 9–16 GB weights; `--no-mmap` fallback), reusing `strata/artifact/gguf_reader.hpp` and `strata/core/family_layout.hpp`.
- **Tokenizer & Chat Template** — Full GGUF GPT-2 BPE (130,560 vocab / 129,794 merges) & SentencePiece fallback, special-token handling, and ChatML framing (`<|im_start|>role\ncontent<|im_end|>\n`).
- **v1 Quantization Formats** — `F32`, `F16`, `BF16`, `Q8_0`, `Q4_K`, `Q6_K` (covering `Q4_K_M` and `Q8_0` GGUFs).
- **Architecture Fidelity** — GQA attention with **O(1)-shared-memory online softmax** (no Q/K norm), **separate attention gate** (`attn_out *= sigmoid(attn_gate)`), leading dense SwiGLU FFN (`layer < n_dense_layers`), **SIGMOID/top-k MoE router** (unbiased weights, normalized, scale `3.66`, `exp_probs_b.bias`), and ungated shared expert.
- **RX 9060 XT (`gfx1200`) Safety & Hybrid Offload** — Plans against **free VRAM** (coexists safely with desktop compositors and other GPU processes), packs resident experts into **one contiguous slab per layer** (eliminating ROCm 2 MiB fragmentation), honors `--vram-mib`, `--vram-reserve-mib`, and `--gpu-usage-limit`, and executes cold experts in **parallel CPU threads overlapped with hot GPU experts** (deterministic ordered accumulation, `cos = 1.00000000`).
- **Built-in HTTP+SSE Server & LAN Discovery** — Zero-dependency POSIX server exposing:
  - `GET /health`
  - `GET /v1/info` (host metadata for LAN discovery)
  - `GET /v1/models`
  - `GET /v1/telemetry` (Strata `schema_version: 1` contract + `gpu` VRAM/expert object)
  - `GET /v1/activity`
  - `POST /v1/chat/completions` (streaming SSE & non-streaming, streaming `<think>...</think>` / `[THINK]...[/THINK]` splitter into `reasoning_content` + `content`, `usage`, `timings`, full sampling parameters, client disconnect abort)
  - Optional `--api-key` Bearer token verification on `/v1/*`
  - **UDP LAN Discovery Beacon** (probe-response on port `45678` + periodic broadcast on `45679`; disable with `--no-discovery`)

## Build & Test

### AMD HIP `gfx1200` (RX 9060 XT)

```bash
cmake -S engine/src/minicpm5 -B /tmp/mc5-hip-build -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DMC5_ENABLE_HIP=ON \
  -DCMAKE_HIP_ARCHITECTURES=gfx1200
cmake --build /tmp/mc5-hip-build -j
/tmp/mc5-hip-build/minicpm5_unit_test
cp /tmp/mc5-hip-build/strata-minicpm5 engines/strata-minicpm5
```

### CPU-only Reference

```bash
cmake -S engine/src/minicpm5 -B /tmp/mc5-cpu-build -DCMAKE_BUILD_TYPE=Release -DMC5_ENABLE_HIP=OFF
cmake --build /tmp/mc5-cpu-build -j
ctest --test-dir /tmp/mc5-cpu-build --output-on-failure
```

## Run

```bash
# Download official GGUFs (via Rust CLI, SHA-256 verified)
./cli/target/release/strata hub download openbmb/MiniCPM5-15B-A2.5B-GGUF \
  --file '*Q4_K_M.gguf' --file '*Q8_0.gguf' --dest models/openbmb-minicpm5

# Inspect VRAM/offload plan without allocating GPU memory
./engines/strata-minicpm5 --model models/openbmb-minicpm5/MiniCPM5-15B-A2.5B-Q4_K_M.gguf --show-plan

# Start HTTP+SSE server with terminal QR pairing + UDP LAN discovery
./cli/target/release/strata serve \
  --model models/openbmb-minicpm5/MiniCPM5-15B-A2.5B-Q4_K_M.gguf \
  --port 8080 --vram-reserve-mib 1792 --gpu-usage-limit 85 --qr
```

## Verified Silicon Results (AMD Radeon RX 9060 XT `gfx1200`, ROCm 7.2, Ryzen 9 7950X, 64 GB DDR5)

### Numerical & Unit Parity (`minicpm5_unit_test`)
- `Q4_K` & `Q6_K` HIP `gfx1200` vs CPU matvec: **`cos > 0.99999`**
- Full-VRAM HIP vs CPU forward pass: **`cos = 1.00000000`**, top-1 `36/36`
- Hybrid VRAM/CPU expert offload (2 GPU / 2 CPU) vs CPU: **`cos = 1.00000000`**, top-1 `36/36`
- Online-softmax long-context attention (`pos = 64`) vs CPU: **`cos = 1.00000000`**
- `mmap` + `--no-mmap`, ChatML framing, and `<think>`/`[THINK]` chunk-boundary splitter: **ALL PASSED**

### Real `openbmb/MiniCPM5-15B-A2.5B-GGUF` Benchmarks

| Quant | Mode | Experts GPU / Total | VRAM Used / Budget | Limit | Load (`mmap`) | Prefill | Decode |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `Q4_K_M` (9.12 GB) | Full VRAM | `4320 / 4320` | `8625 / 14512 MiB` | `100%` | `42.6 ms` | `38.3 tok/s` | `37.3 tok/s` |
| `Q4_K_M` (9.12 GB) | Full VRAM | `4320 / 4320` | `8625 / 14512 MiB` | `85%` | `43.2 ms` | `29.4 tok/s` | `26.4–28.8 tok/s` |
| `Q4_K_M` (9.12 GB) | SSE + `<think>` split | `4320 / 4320` | `8625 / 14512 MiB` | `100%` | `42.6 ms` | `38.0 tok/s` | `34.5 tok/s` |
| `Q4_K_M` (`--vram-mib 5120`) | Hybrid (single-thread cold) | `2414 / 4320` | `5119 / 5120 MiB` | `100%` | `42.0 ms` | `2.6 tok/s` | `2.7 tok/s` |
| `Q4_K_M` (`--vram-mib 5120`) | Hybrid (parallel cold) | `2414 / 4320` | `5119 / 5120 MiB` | `100%` | `42.4 ms` | `14.7 tok/s` | `14.6 tok/s` |
| `Q8_0` (15.97 GB)* | Hybrid (free-VRAM slab) | `2468 / 4320` | `9132 / 9134 MiB` | `100%` | `45.8 ms` | `8.6 tok/s` | `9.4 tok/s` |
| `Q8_0` (15.97 GB)* | Hybrid (free-VRAM slab) | `2466 / 4320` | `9126 / 9128 MiB` | `85%` | `44.5 ms` | `7.3 tok/s` | `7.5 tok/s` |

_\*Measured while an independent `llama-server` process held `5.51 GB` of VRAM; the free-VRAM-aware contiguous slab allocator preserved the full `1,792 MiB` desktop reserve without OOM._
