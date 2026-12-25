# Strust & Strata Documentation Index

Master guide index for **Strust** (`cli/`, `mobile/`, `engine/`, `tools/`, `docs/`), synced with `Efeisot/Strata` (based on upstream `Niko1221/Strata` v0.2.43 + `fork/hip-gfx1200`).

> Start with the repository map in [INDEX.md](../INDEX.md) or the quick start in [README.md](../README.md).

## 1. Strust Core Components

| Area | Guide |
| --- | --- |
| Repository map | [INDEX.md](../INDEX.md) |
| Standalone Rust CLI (`strata`) | [RUST_CLI.md](RUST_CLI.md), [cli/README.md](../cli/README.md) |
| Flutter mobile client | [mobile/README.md](../mobile/README.md) |
| Engine safety & MiniCPM5 | [engine/CMakeLists.strust.txt](../engine/CMakeLists.strust.txt), [AMD_HIP_GFX1200.md](AMD_HIP_GFX1200.md) |
| Models & engines folders | [models/README.md](../models/README.md), [engines/README.md](../engines/README.md) |

## 2. Quick Start & Usage

| I want to… | Guide |
| --- | --- |
| Install or update | [INSTALL.md](INSTALL.md), [SOURCE_INSTALL.md](SOURCE_INSTALL.md) |
| Choose a model and check memory | [MODELS.md](MODELS.md), [CAPABILITIES.md](CAPABILITIES.md), [QUANTS.md](QUANTS.md) |
| Use the command line / launch | [TERMINAL_LAUNCH.md](TERMINAL_LAUNCH.md), [TERMINAL_QUICKSTART.md](TERMINAL_QUICKSTART.md), [TERMINAL.md](TERMINAL.md) |
| Browse Hugging Face models (`strata hub`) | [RUST_CLI.md](RUST_CLI.md) |
| Fix install or startup problems | [TROUBLESHOOTING.md](TROUBLESHOOTING.md) |
| Review privacy and network access | [SAFETY.md](SAFETY.md) |
| Use Docker | [DOCKER.md](DOCKER.md) |

## 3. Hardware Guides

| Hardware | Guide |
| --- | --- |
| AMD RDNA4 RX 9060 XT (`gfx1200`) | [AMD_HIP_GFX1200.md](AMD_HIP_GFX1200.md) |
| AMD Radeon (RX & AI PRO R9700) | [AMD_HIP.md](AMD_HIP.md), [AMD_HIP_PERFORMANCE.md](AMD_HIP_PERFORMANCE.md) |
| AMD Ryzen AI Max / Strix Halo | [STRIX_HALO.md](STRIX_HALO.md), [STRIX_HALO_WINDOWS.md](STRIX_HALO_WINDOWS.md) |
| AMD Radeon 780M | [RADEON_780M.md](RADEON_780M.md) |
| NVIDIA RTX 20 / 30 / 40 / 50 | [INSTALL.md](INSTALL.md), [DGX_SPARK_LINUX.md](DGX_SPARK_LINUX.md), [NVIDIA_V100.md](NVIDIA_V100.md) |
| Intel Arc (Linux) | [INTEL_ARC.md](INTEL_ARC.md), [INTEL.md](INTEL.md), [INTEL_INT8_EXPERTS.md](INTEL_INT8_EXPERTS.md), [A770_SPEED_SPEC.md](A770_SPEED_SPEC.md) |
| Apple Silicon (Metal) | [MAC.md](MAC.md) |
| Multi-GPU & Split Serving | [MULTI_GPU.md](MULTI_GPU.md), [SECOND_GPU.md](SECOND_GPU.md), [SPLIT_ENGINE.md](SPLIT_ENGINE.md), [SPLIT_SERVE.md](SPLIT_SERVE.md) |
| Older / experimental GPUs | [OLDER_GPUS.md](OLDER_GPUS.md) |

## 4. Models & Architecture Features

| Topic | Guides |
| --- | --- |
| MiniCPM5-15B-A2.5B (`strata-minicpm5`) | [MINICPM5.md](MINICPM5.md) |
| Mistral 5 NemoChonk | [NEMOCHONK.md](NEMOCHONK.md), [nemochonk/](nemochonk/) |
| Qwen family | [QWEN36.md](QWEN36.md), [QWEN4_35B.md](QWEN4_35B.md) |
| Quantization & Unsloth | [QUANTS.md](QUANTS.md), [UNSLOTH_Q4.md](UNSLOTH_Q4.md), [UNSLOTH_Q6.md](UNSLOTH_Q6.md), [GYRO.md](GYRO.md), [NVFP4.md](NVFP4.md), [QSAROWS.md](QSAROWS.md) |
| Inkling / DFlash / Adapters | [INKLING_TURBO.md](INKLING_TURBO.md), [INKLING_KV.md](INKLING_KV.md), [INKLING_SM120.md](INKLING_SM120.md), [LOOPED_ADAPTER.md](LOOPED_ADAPTER.md) |
| Other architectures | [ORCA.md](ORCA.md), [ORCA_Q4_K_S.md](ORCA_Q4_K_S.md), [DEEPSEEK41.md](DEEPSEEK41.md), [DEEPSEEK_MAC.md](DEEPSEEK_MAC.md), [LOGIT_BIAS.md](LOGIT_BIAS.md) |
| Images, MCP & Tools | [IMAGES.md](IMAGES.md), [MCP_SERVER.md](MCP_SERVER.md), [MCP_IMAGES.md](MCP_IMAGES.md) |

## 5. Engine & Server Internals

- Architecture & tuning: [HOW_IT_WORKS.md](HOW_IT_WORKS.md), [DETAILS.md](DETAILS.md), [SETTINGS.md](SETTINGS.md), [DETERMINISTIC.md](DETERMINISTIC.md)
- Memory, cache & batching: [BATCHING.md](BATCHING.md), [BATCHED_DMA.md](BATCHED_DMA.md), [KV_PREFETCH.md](KV_PREFETCH.md), [KVA.md](KVA.md), [VRAM_ELASTIC.md](VRAM_ELASTIC.md), [MESSAGE_BOUNDARY_CACHE.md](MESSAGE_BOUNDARY_CACHE.md), [PROMPT_CACHE_TAIL.md](PROMPT_CACHE_TAIL.md)
- Kernel & MoE internals: [DISJOINT_EXPERT_CACHE.md](DISJOINT_EXPERT_CACHE.md), [EXCHANGE_ROTATION.md](EXCHANGE_ROTATION.md), [EXPERTDEC.md](EXPERTDEC.md), [GDN_CONTRACT.md](GDN_CONTRACT.md), [MMVQ_IL_TABLE.md](MMVQ_IL_TABLE.md), [PREFILL_HEAD_ALIAS.md](PREFILL_HEAD_ALIAS.md)
- API & telemetry: [TERMINAL_TELEMETRY_FIELDS.md](TERMINAL_TELEMETRY_FIELDS.md), [MANAGEMENT_PROTOCOL.md](MANAGEMENT_PROTOCOL.md), [DEVELOPER_INTEGRATION_HANDOFF.md](DEVELOPER_INTEGRATION_HANDOFF.md), [AI_REFERENCE.md](AI_REFERENCE.md), [AI_SETUP.md](AI_SETUP.md)

## 6. Benchmarks, Status & Archive

- Benchmarks & protocol: [BENCHMARK_PROTOCOL.md](BENCHMARK_PROTOCOL.md), [COMMUNITY_BENCHMARKS.md](COMMUNITY_BENCHMARKS.md), [benchmarks/](benchmarks/), [bench-results/](bench-results/), [RELEASE_GRID.md](RELEASE_GRID.md)
- Status & testing: [TERMINAL_IMPLEMENTATION_STATUS.md](TERMINAL_IMPLEMENTATION_STATUS.md), [TERMINAL_QUALIFICATION.md](TERMINAL_QUALIFICATION.md), [TEST_REQUESTS.md](TEST_REQUESTS.md), [RESEARCH_RUNS.md](RESEARCH_RUNS.md)
- Media & papers: [MEDIA_KIT.md](MEDIA_KIT.md), [paper/](paper/), [lang/](lang/), [terminal-previews/](terminal-previews/)
- Release notes & history: [history/](history/), [hy4-flash/](hy4-flash/), [release-notes-0.2.7.md](release-notes-0.2.7.md), [release-notes-0.2.4.2.md](release-notes-0.2.4.2.md), [release-notes-0.2.4.1.md](release-notes-0.2.4.1.md), [release-notes-0.2.4.md](release-notes-0.2.4.md), [release-notes-0.2.3.1.md](release-notes-0.2.3.1.md), [release-notes-0.2.3.md](release-notes-0.2.3.md), [release-notes-0.2.2.md](release-notes-0.2.2.md), [release-notes-0.2.1.md](release-notes-0.2.1.md), [release-notes-0.2.0.md](release-notes-0.2.0.md)
- Agent rules: [AGENTS.md](../AGENTS.md)
