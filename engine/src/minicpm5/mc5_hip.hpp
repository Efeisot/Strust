// mc5_hip.hpp — Unified MiniCPM5 execution engine (HIP gfx1200 with hybrid VRAM/CPU expert offload, or CPU reference).
#pragma once

#include "mc5_cpu.hpp"
#include "strata/core/gpu_duty_limiter.hpp"
#include "strata/core/minicpm5_config.hpp"

#include <cstdint>
#include <string>
#include <vector>

namespace strata::mc5 {

struct RunnerOptions {
    int max_ctx = 2048;
    int device_id = 0;
    bool cpu_only = false;
    uint64_t vram_cap_mib = 0;
    uint64_t vram_reserve_mib = 0;
    int gpu_usage_limit = 100;
    // Optional test override: cap number of VRAM-resident experts per layer (-1 = auto from VRAM budget)
    int force_vram_experts_per_layer = -1;
};

struct RuntimeStats {
    bool using_hip = false;
    std::string device_name = "CPU";
    std::string hip_arch;
    uint64_t vram_total_mib = 0;
    uint64_t vram_budget_mib = 0;
    uint64_t vram_reserve_mib = 0;
    uint64_t vram_used_mib = 0;
    int gpu_usage_limit = 100;
    int experts_total = 0;
    int experts_on_gpu = 0;
    int experts_on_cpu = 0;
    uint64_t ram_total_mib = 0;
    bool cpu_expert_offload = false;
    bool mmapped = false;
    double load_ms = 0.0;
    std::string plan_note;
};

#ifdef MC5_ENABLE_HIP
/// Unit-test helper: run a single matvec on HIP gfx1200 to verify quantized kernel parity (Q4_K/Q6_K/etc.).
bool matvec_hip_test(const uint8_t* w_host, uint32_t type, int n_rows, int n_cols,
                     const float* x_host, float* y_host, std::string& err);
#endif

class Mc5Runner {
public:
    Mc5Runner() = default;
    ~Mc5Runner();

    Mc5Runner(const Mc5Runner&) = delete;
    Mc5Runner& operator=(const Mc5Runner&) = delete;

    bool init(const Mc5Model& model, const RunnerOptions& opts, std::string& err);
    void reset_kv();
    bool forward_token(int32_t token_id, int pos, std::vector<float>& logits, std::string& err);

    const RuntimeStats& stats() const noexcept { return stats_; }
    const strata::core::MiniCPM5RuntimePlan& plan() const noexcept { return plan_; }
    int max_ctx() const noexcept { return opts_.max_ctx; }

private:
    const Mc5Model* model_ = nullptr;
    RunnerOptions opts_;
    RuntimeStats stats_;
    strata::core::MiniCPM5RuntimePlan plan_;
    strata::core::GpuDutyLimiter limiter_;
    KvCache cpu_kv_;

    struct HipState;
    HipState* hip_ = nullptr;
};

}  // namespace strata::mc5
