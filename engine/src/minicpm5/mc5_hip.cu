// mc5_hip.cu — Accelerated MiniCPM5 AMD HIP (gfx1200 RDNA4 Wave32) backend with:
//   * GPU-side SIGMOID top-k router (zero host syncs when all experts are in VRAM)
//   * Fused MoE gate+up+SwiGLU and down+combine kernels (80 -> 5 launches/layer)
//   * Vectorized Wave32 DPP GEMV kernels (Q4_K, Q6_K, Q8_0, F16, BF16, F32)
//   * Fused Q+K+V+Gate, fused dense/shared SwiGLU, fused residual+RMSNorm, fused RoPE+FP16 KV
//   * Persistent CPU worker pool + row-parallel AVX2 cold experts overlapped with GPU hot experts
// Compiles cleanly as CPU-only when MC5_ENABLE_HIP is not defined.
#include "mc5_hip.hpp"

#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <mutex>
#include <thread>

#ifdef MC5_ENABLE_HIP
#include <hip/hip_fp16.h>
#include <hip/hip_runtime.h>
#endif

namespace strata::mc5 {

namespace {

uint64_t detect_system_ram_mib() {
#if defined(__linux__)
    std::ifstream f("/proc/meminfo");
    std::string key;
    uint64_t kb = 0;
    while (f >> key >> kb) {
        if (key == "MemTotal:") return kb / 1024;
        std::string rest;
        std::getline(f, rest);
    }
#endif
    return 65536;  // safe fallback
}

// Persistent low-latency CPU worker pool for hybrid cold-expert execution.
class CpuWorkerPool {
public:
    explicit CpuWorkerPool(int max_workers = 16) {
        const int hw = std::max(1, (int)std::thread::hardware_concurrency());
        n_workers_ = std::clamp(hw, 1, max_workers);
        for (int tid = 1; tid < n_workers_; ++tid) {
            threads_.emplace_back([this, tid]() { worker_loop(tid); });
        }
    }

    ~CpuWorkerPool() {
        {
            std::lock_guard<std::mutex> lk(mu_);
            stop_ = true;
            ++gen_;
        }
        cv_.notify_all();
        for (auto& th : threads_) {
            if (th.joinable()) th.join();
        }
    }

    int num_workers() const noexcept { return n_workers_; }

    template <typename Fn>
    void parallel_for(Fn&& fn) {
        if (n_workers_ <= 1) {
            fn(0, 1);
            return;
        }
        auto* ctx = &fn;
        auto thunk = [](void* p, int tid, int nw) {
            (*static_cast<Fn*>(p))(tid, nw);
        };
        {
            std::lock_guard<std::mutex> lk(mu_);
            fn_ctx_ = ctx;
            fn_ptr_ = thunk;
            remaining_.store(n_workers_ - 1, std::memory_order_release);
            ++gen_;
        }
        cv_.notify_all();

        fn(0, n_workers_);

        int spins = 0;
        while (remaining_.load(std::memory_order_acquire) > 0) {
            if (++spins > 4000) std::this_thread::yield();
        }
    }

private:
    void worker_loop(int tid) {
        uint64_t seen_gen = 0;
        for (;;) {
            void (*fn)(void*, int, int) = nullptr;
            void* ctx = nullptr;
            {
                std::unique_lock<std::mutex> lk(mu_);
                cv_.wait(lk, [&]() { return gen_ != seen_gen; });
                seen_gen = gen_;
                if (stop_) return;
                fn = fn_ptr_;
                ctx = fn_ctx_;
            }
            fn(ctx, tid, n_workers_);
            remaining_.fetch_sub(1, std::memory_order_release);
        }
    }

    int n_workers_ = 1;
    std::vector<std::thread> threads_;
    std::mutex mu_;
    std::condition_variable cv_;
    uint64_t gen_ = 0;
    bool stop_ = false;
    void* fn_ctx_ = nullptr;
    void (*fn_ptr_)(void*, int, int) = nullptr;
    std::atomic<int> remaining_{0};
};

}  // namespace

#ifdef MC5_ENABLE_HIP

namespace {

#define HIP_CHECK(expr)                                                                 \
    do {                                                                                \
        hipError_t _e = (expr);                                                         \
        if (_e != hipSuccess) {                                                         \
            err = std::string("HIP error at ") + #expr + ": " + hipGetErrorString(_e); \
            return false;                                                               \
        }                                                                               \
    } while (0)

__device__ __forceinline__ float wsum32(float v) {
#if defined(__gfx1030__) || defined(__gfx1031__) || defined(__gfx1032__) || defined(__gfx1034__) || \
    defined(__gfx1100__) || defined(__gfx1101__) || defined(__gfx1102__) || defined(__gfx1103__) || \
    defined(__gfx1150__) || defined(__gfx1151__) || defined(__gfx1152__) || defined(__gfx1153__) || \
    defined(__gfx1200__) || defined(__gfx1201__)
    v += __int_as_float(__builtin_amdgcn_update_dpp(0, __float_as_int(v), 0x161, 0xf, 0xf, false));
    v += __int_as_float(__builtin_amdgcn_update_dpp(0, __float_as_int(v), 0x162, 0xf, 0xf, false));
    v += __int_as_float(__builtin_amdgcn_update_dpp(0, __float_as_int(v), 0x164, 0xf, 0xf, false));
    v += __int_as_float(__builtin_amdgcn_update_dpp(0, __float_as_int(v), 0x168, 0xf, 0xf, false));
    v += __int_as_float(__builtin_amdgcn_permlanex16(0, __float_as_int(v), 0x76543210, 0xfedcba98, false, false));
    return v;
#else
    for (int offset = 16; offset > 0; offset >>= 1) {
        v += __shfl_xor(v, offset, 32);
    }
    return v;
#endif
}

__device__ __forceinline__ uint16_t ld_u16(const uint8_t* p) {
    uint16_t v;
    __builtin_memcpy(&v, p, 2);
    return v;
}

__device__ __forceinline__ uint32_t ld_u32_a2(const uint8_t* p) {
#if defined(__gfx1200__) || defined(__gfx1201__)
    uint32_t v;
    __builtin_memcpy(&v, p, 4);
    return v;
#else
    const uint16_t* h = reinterpret_cast<const uint16_t*>(p);
    return static_cast<uint32_t>(__ldg(h)) | (static_cast<uint32_t>(__ldg(h + 1)) << 16);
#endif
}

__device__ __forceinline__ float ld_f16_f32(const uint8_t* p) {
    __half h;
    __builtin_memcpy(&h, p, 2);
    return __half2float(h);
}

__device__ __forceinline__ float2 ld_f16x2_f32(const uint8_t* p) {
    __half2 h;
    __builtin_memcpy(&h, p, 4);
    return __half22float2(h);
}

__device__ __forceinline__ float bf16_to_f32(uint16_t b) {
    return __uint_as_float((uint32_t)b << 16);
}

__device__ __forceinline__ int sub32_bytes(uint32_t x) {
    return static_cast<int>((x + 0x60606060u) ^ 0x80808080u);
}

__device__ __forceinline__ float dot_i8x4_f4(int qv, const float4& xv) {
    float s = static_cast<float>(static_cast<int8_t>(static_cast<uint8_t>(qv))) * xv.x;
    s = fmaf(static_cast<float>(static_cast<int8_t>(static_cast<uint8_t>(qv >> 8))), xv.y, s);
    s = fmaf(static_cast<float>(static_cast<int8_t>(static_cast<uint8_t>(qv >> 16))), xv.z, s);
    s = fmaf(static_cast<float>(static_cast<int8_t>(static_cast<uint8_t>(qv >> 24))), xv.w, s);
    return s;
}

__device__ __forceinline__ size_t dev_row_bytes(uint32_t type, size_t n_cols) {
    switch (type) {
        case GGML_F32: return n_cols * 4;
        case GGML_F16: return n_cols * 2;
        case GGML_BF16: return n_cols * 2;
        case GGML_Q8_0: return (n_cols / 32) * 34;
        case GGML_Q4_K: return (n_cols / 256) * 144;
        case GGML_Q6_K: return (n_cols / 256) * 210;
        default: return 0;
    }
}

// ============================================================================
// Vectorized Wave32 Warp Dot Primitives (R rows in parallel, K-split capable)
// ============================================================================

template <int R>
__device__ __forceinline__ void warp_dot_f32(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int n4 = n_cols >> 2;
    const float4* x4 = reinterpret_cast<const float4*>(x);
    for (int i4 = k_start * 32 + lane; i4 < n4; i4 += k_step * 32) {
        const float4 xv = __ldg(x4 + i4);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            const float4 wv = *reinterpret_cast<const float4*>(wr[r] + (size_t)i4 * 16);
            acc[r] = fmaf(wv.x, xv.x, fmaf(wv.y, xv.y, fmaf(wv.z, xv.z, fmaf(wv.w, xv.w, acc[r]))));
        }
    }
    const int tail_start = n4 << 2;
    for (int i = tail_start + k_start * 32 + lane; i < n_cols; i += k_step * 32) {
        const float xv = __ldg(x + i);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            acc[r] = fmaf(reinterpret_cast<const float*>(wr[r])[i], xv, acc[r]);
        }
    }
}

template <int R>
__device__ __forceinline__ void warp_dot_f16(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int n4 = n_cols >> 2;
    const float4* x4 = reinterpret_cast<const float4*>(x);
    for (int i4 = k_start * 32 + lane; i4 < n4; i4 += k_step * 32) {
        const float4 xv = __ldg(x4 + i4);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            const uint8_t* p = wr[r] + (size_t)i4 * 8;
            const float2 w0 = ld_f16x2_f32(p);
            const float2 w1 = ld_f16x2_f32(p + 4);
            acc[r] = fmaf(w0.x, xv.x, fmaf(w0.y, xv.y, fmaf(w1.x, xv.z, fmaf(w1.y, xv.w, acc[r]))));
        }
    }
    const int tail_start = n4 << 2;
    for (int i = tail_start + k_start * 32 + lane; i < n_cols; i += k_step * 32) {
        const float xv = __ldg(x + i);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            acc[r] = fmaf(ld_f16_f32(wr[r] + (size_t)i * 2), xv, acc[r]);
        }
    }
}

template <int R>
__device__ __forceinline__ void warp_dot_bf16(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int n4 = n_cols >> 2;
    const float4* x4 = reinterpret_cast<const float4*>(x);
    for (int i4 = k_start * 32 + lane; i4 < n4; i4 += k_step * 32) {
        const float4 xv = __ldg(x4 + i4);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            const uint8_t* p = wr[r] + (size_t)i4 * 8;
            const uint32_t u0 = ld_u32_a2(p);
            const uint32_t u1 = ld_u32_a2(p + 4);
            acc[r] = fmaf(bf16_to_f32((uint16_t)(u0 & 0xFFFFu)), xv.x, acc[r]);
            acc[r] = fmaf(bf16_to_f32((uint16_t)(u0 >> 16)), xv.y, acc[r]);
            acc[r] = fmaf(bf16_to_f32((uint16_t)(u1 & 0xFFFFu)), xv.z, acc[r]);
            acc[r] = fmaf(bf16_to_f32((uint16_t)(u1 >> 16)), xv.w, acc[r]);
        }
    }
    const int tail_start = n4 << 2;
    for (int i = tail_start + k_start * 32 + lane; i < n_cols; i += k_step * 32) {
        const float xv = __ldg(x + i);
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            acc[r] = fmaf(bf16_to_f32(ld_u16(wr[r] + (size_t)i * 2)), xv, acc[r]);
        }
    }
}

template <int R>
__device__ __forceinline__ void warp_dot_q8_0(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int nb = n_cols >> 5;
    const int bl = lane >> 1;
    const int hf = lane & 1;
    const float4* x4 = reinterpret_cast<const float4*>(x);
    for (int b0 = 0; b0 < nb; b0 += k_step * 16) {
        const int b = b0 + k_start * 16 + bl;
        if (b < nb) {
            const int x4_base = (b << 3) + (hf << 2);
            const float4 xv0 = __ldg(x4 + x4_base + 0);
            const float4 xv1 = __ldg(x4 + x4_base + 1);
            const float4 xv2 = __ldg(x4 + x4_base + 2);
            const float4 xv3 = __ldg(x4 + x4_base + 3);
            #pragma unroll
            for (int r = 0; r < R; ++r) {
                const uint8_t* p = wr[r] + (size_t)34u * b;
                const float d = ld_f16_f32(p);
                const uint8_t* q = p + 2 + 16 * hf;
                const uint32_t w0 = ld_u32_a2(q + 0);
                const uint32_t w1 = ld_u32_a2(q + 4);
                const uint32_t w2 = ld_u32_a2(q + 8);
                const uint32_t w3 = ld_u32_a2(q + 12);
                float bsum = dot_i8x4_f4((int)w0, xv0);
                bsum += dot_i8x4_f4((int)w1, xv1);
                bsum += dot_i8x4_f4((int)w2, xv2);
                bsum += dot_i8x4_f4((int)w3, xv3);
                acc[r] = fmaf(d, bsum, acc[r]);
            }
        }
    }
}

template <int R>
__device__ __forceinline__ void warp_dot_q4_k(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int nsb = n_cols >> 8;
    const int sbl = lane >> 3;
    const int hf  = (lane >> 2) & 1;
    const int g   = lane & 3;
    const uint32_t sh = (uint32_t)(g & 1) * 16u;
    const bool hi = (g >= 2);
    const float4* x4 = reinterpret_cast<const float4*>(x);

    #pragma unroll 2
    for (int sb0 = 0; sb0 < nsb; sb0 += k_step * 4) {
        const int sb = sb0 + k_start * 4 + sbl;
        if (sb < nsb) {
            const int xb0 = (sb << 6) + (g << 4) + (hf << 2);
            const int xb1 = xb0 + 8;
            const float4 x00 = __ldg(x4 + xb0 + 0), x01 = __ldg(x4 + xb0 + 1);
            const float4 x02 = __ldg(x4 + xb0 + 2), x03 = __ldg(x4 + xb0 + 3);
            const float4 x10 = __ldg(x4 + xb1 + 0), x11 = __ldg(x4 + xb1 + 1);
            const float4 x12 = __ldg(x4 + xb1 + 2), x13 = __ldg(x4 + xb1 + 3);
            const float sx0 = ((x00.x + x00.y) + (x00.z + x00.w)) + ((x01.x + x01.y) + (x01.z + x01.w)) +
                              ((x02.x + x02.y) + (x02.z + x02.w)) + ((x03.x + x03.y) + (x03.z + x03.w));
            const float sx1 = ((x10.x + x10.y) + (x10.z + x10.w)) + ((x11.x + x11.y) + (x11.z + x11.w)) +
                              ((x12.x + x12.y) + (x12.z + x12.w)) + ((x13.x + x13.y) + (x13.z + x13.w));

            #pragma unroll
            for (int r = 0; r < R; ++r) {
                const uint8_t* p = wr[r] + (size_t)144u * sb;
                const uint4 hdr = *reinterpret_cast<const uint4*>(p);
                const uint4 qv  = *reinterpret_cast<const uint4*>(p + 16 + 32 * g + 16 * hf);
                const float2 dm = ld_f16x2_f32(p);
                const uint32_t a0 = hdr.y >> sh, a1 = hdr.z >> sh, a2 = hdr.w >> sh;
                const uint32_t scp = hi ? ((a2 & 0x0F0Fu) | (((a0 >> 6) & 0x0303u) << 4)) : (a0 & 0x3F3Fu);
                const uint32_t mnp = hi ? (((a2 >> 4) & 0x0F0Fu) | (((a1 >> 6) & 0x0303u) << 4)) : (a1 & 0x3F3Fu);
                const float dsc0 = dm.x * static_cast<float>(scp & 0xFFu);
                const float dsc1 = dm.x * static_cast<float>((scp >> 8) & 0xFFu);
                const float mm0  = dm.y * static_cast<float>(mnp & 0xFFu);
                const float mm1  = dm.y * static_cast<float>((mnp >> 8) & 0xFFu);

                float s0 = 0.0f, s1 = 0.0f;
                auto accum_word = [&](uint32_t w, const float4& xv0, const float4& xv1) {
                    s0 = fmaf(static_cast<float>(w & 0x0Fu), xv0.x, s0);
                    s0 = fmaf(static_cast<float>((w >> 8) & 0x0Fu), xv0.y, s0);
                    s0 = fmaf(static_cast<float>((w >> 16) & 0x0Fu), xv0.z, s0);
                    s0 = fmaf(static_cast<float>((w >> 24) & 0x0Fu), xv0.w, s0);
                    s1 = fmaf(static_cast<float>((w >> 4) & 0x0Fu), xv1.x, s1);
                    s1 = fmaf(static_cast<float>((w >> 12) & 0x0Fu), xv1.y, s1);
                    s1 = fmaf(static_cast<float>((w >> 20) & 0x0Fu), xv1.z, s1);
                    s1 = fmaf(static_cast<float>((w >> 28) & 0x0Fu), xv1.w, s1);
                };
                accum_word(qv.x, x00, x10);
                accum_word(qv.y, x01, x11);
                accum_word(qv.z, x02, x12);
                accum_word(qv.w, x03, x13);

                acc[r] = fmaf(dsc0, s0, fmaf(-mm0, sx0, acc[r]));
                acc[r] = fmaf(dsc1, s1, fmaf(-mm1, sx1, acc[r]));
            }
        }
    }
}

template <int R>
__device__ __forceinline__ void warp_dot_q6_k(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    const int nsb = n_cols >> 8;
    const int h   = lane >> 4;
    const int u   = lane & 15;
    const int n   = u >> 3;
    const int up  = u & 7;
    const int sub = up >> 2;
    const float4* x4 = reinterpret_cast<const float4*>(x);

    #pragma unroll 1
    for (int sb0 = 0; sb0 < nsb; sb0 += k_step * 2) {
        const int sb = sb0 + k_start * 2 + h;
        if (sb < nsb) {
            const int xb = (sb << 6) + (n << 5) + up;
            const float4 xv0 = __ldg(x4 + xb + 0);
            const float4 xv1 = __ldg(x4 + xb + 8);
            const float4 xv2 = __ldg(x4 + xb + 16);
            const float4 xv3 = __ldg(x4 + xb + 24);
            #pragma unroll
            for (int r = 0; r < R; ++r) {
                const uint8_t* p = wr[r] + (size_t)210u * sb;
                const uint32_t qla = ld_u32_a2(p + 64 * n + 4 * up);
                const uint32_t qlb = ld_u32_a2(p + 64 * n + 32 + 4 * up);
                const uint32_t qh  = ld_u32_a2(p + 128 + 32 * n + 4 * up);
                const float d = ld_f16_f32(p + 208);

                const int qv0 = sub32_bytes((qla & 0x0F0F0F0Fu) | ((qh & 0x03030303u) << 4));
                const int qv1 = sub32_bytes((qlb & 0x0F0F0F0Fu) | (((qh >> 2) & 0x03030303u) << 4));
                const int qv2 = sub32_bytes(((qla >> 4) & 0x0F0F0F0Fu) | (((qh >> 4) & 0x03030303u) << 4));
                const int qv3 = sub32_bytes(((qlb >> 4) & 0x0F0F0F0Fu) | (((qh >> 6) & 0x03030303u) << 4));

                const uint8_t* scp = p + 192 + 8 * n + sub;
                const float ds0 = d * static_cast<float>(static_cast<int8_t>(scp[0]));
                const float ds1 = d * static_cast<float>(static_cast<int8_t>(scp[2]));
                const float ds2 = d * static_cast<float>(static_cast<int8_t>(scp[4]));
                const float ds3 = d * static_cast<float>(static_cast<int8_t>(scp[6]));

                float bsum = ds0 * dot_i8x4_f4(qv0, xv0);
                bsum = fmaf(ds1, dot_i8x4_f4(qv1, xv1), bsum);
                bsum = fmaf(ds2, dot_i8x4_f4(qv2, xv2), bsum);
                bsum = fmaf(ds3, dot_i8x4_f4(qv3, xv3), bsum);
                acc[r] += bsum;
            }
        }
    }
}

template <uint32_t QT, int R>
__device__ __forceinline__ void warp_dot_qt(
    const uint8_t* const (&wr)[R], int n_cols, const float* __restrict__ x,
    int lane, int k_start, int k_step, float (&acc)[R]) {
    if constexpr (QT == GGML_Q4_K) {
        warp_dot_q4_k<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    } else if constexpr (QT == GGML_Q6_K) {
        warp_dot_q6_k<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    } else if constexpr (QT == GGML_Q8_0) {
        warp_dot_q8_0<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    } else if constexpr (QT == GGML_F16) {
        warp_dot_f16<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    } else if constexpr (QT == GGML_BF16) {
        warp_dot_bf16<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    } else {
        warp_dot_f32<R>(wr, n_cols, x, lane, k_start, k_step, acc);
    }
}

// ============================================================================
// Templated Multi-Row, K-Split, Pair, QKVg, and SwiGLU GEMV Kernels
// ============================================================================

template <uint32_t QT, int WPB, int R>
__global__ void __launch_bounds__(WPB * 32) matvec_multi_kernel(
    const uint8_t* __restrict__ w, int n_rows, int n_cols,
    const float* __restrict__ x, float* __restrict__ y) {
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const int row0    = (static_cast<int>(blockIdx.x) * WPB + warp_id) * R;
    if (row0 >= n_rows) return;

    const size_t rb = dev_row_bytes(QT, static_cast<size_t>(n_cols));
    const uint8_t* wr[R];
    #pragma unroll
    for (int r = 0; r < R; ++r) {
        const int rr = (row0 + r < n_rows) ? (row0 + r) : (n_rows - 1);
        wr[r] = w + static_cast<size_t>(rr) * rb;
    }

    float acc[R];
    #pragma unroll
    for (int r = 0; r < R; ++r) acc[r] = 0.0f;

    warp_dot_qt<QT, R>(wr, n_cols, x, lane, 0, 1, acc);

    #pragma unroll
    for (int r = 0; r < R; ++r) acc[r] = wsum32(acc[r]);

    if (lane == 0) {
        #pragma unroll
        for (int r = 0; r < R; ++r) {
            if (row0 + r < n_rows) y[row0 + r] = acc[r];
        }
    }
}

template <uint32_t QT, int NW_K>
__global__ void __launch_bounds__(NW_K * 32) matvec_ksplit_kernel(
    const uint8_t* __restrict__ w, int n_rows, int n_cols,
    const float* __restrict__ x, float* __restrict__ y) {
    const int row     = static_cast<int>(blockIdx.x);
    if (row >= n_rows) return;
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const uint8_t* wr[1] = { w + static_cast<size_t>(row) * dev_row_bytes(QT, static_cast<size_t>(n_cols)) };
    float acc[1] = { 0.0f };
    warp_dot_qt<QT, 1>(wr, n_cols, x, lane, warp_id, NW_K, acc);

    __shared__ float s_part[NW_K];
    const float s = wsum32(acc[0]);
    if (lane == 0) s_part[warp_id] = s;
    __syncthreads();
    if (warp_id == 0 && lane == 0) {
        float tot = 0.0f;
        #pragma unroll
        for (int k = 0; k < NW_K; ++k) tot += s_part[k];
        y[row] = tot;
    }
}

// Fused Q + K + V + Gate when all 4 share the same quantization type (e.g. Q8_0).
template <uint32_t QT, int WPB = 4>
__global__ void __launch_bounds__(WPB * 32) matvec_qkvg_homo_kernel(
    const uint8_t* __restrict__ w_q,
    const uint8_t* __restrict__ w_k,
    const uint8_t* __restrict__ w_v,
    const uint8_t* __restrict__ w_g,
    int n_qg, int n_kv, int g_qg, int n_cols,
    const float* __restrict__ x,
    float* __restrict__ y_q, float* __restrict__ y_k, float* __restrict__ y_v, float* __restrict__ y_g) {
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const size_t rb   = dev_row_bytes(QT, static_cast<size_t>(n_cols));
    const int tile    = static_cast<int>(blockIdx.x);
    __shared__ float s_part[WPB];

    if (tile < g_qg) {
        const int row = tile * WPB + warp_id;
        if (row >= n_qg) return;
        const uint8_t* wr[2] = { w_q + (size_t)row * rb, w_g + (size_t)row * rb };
        float acc[2] = { 0.0f, 0.0f };
        warp_dot_qt<QT, 2>(wr, n_cols, x, lane, 0, 1, acc);
        const float vq = wsum32(acc[0]);
        const float vg = wsum32(acc[1]);
        if (lane == 0) {
            y_q[row] = vq;
            y_g[row] = vg;
        }
    } else if (tile < g_qg + n_kv) {
        const int row = tile - g_qg;
        const uint8_t* wr[1] = { w_k + (size_t)row * rb };
        float acc[1] = { 0.0f };
        warp_dot_qt<QT, 1>(wr, n_cols, x, lane, warp_id, WPB, acc);
        const float s = wsum32(acc[0]);
        if (lane == 0) s_part[warp_id] = s;
        __syncthreads();
        if (warp_id == 0 && lane == 0) {
            float tot = 0.0f;
            #pragma unroll
            for (int w = 0; w < WPB; ++w) tot += s_part[w];
            y_k[row] = tot;
        }
    } else {
        const int row = tile - g_qg - n_kv;
        if (row >= n_kv) return;
        const uint8_t* wr[1] = { w_v + (size_t)row * rb };
        float acc[1] = { 0.0f };
        warp_dot_qt<QT, 1>(wr, n_cols, x, lane, warp_id, WPB, acc);
        const float s = wsum32(acc[0]);
        if (lane == 0) s_part[warp_id] = s;
        __syncthreads();
        if (warp_id == 0 && lane == 0) {
            float tot = 0.0f;
            #pragma unroll
            for (int w = 0; w < WPB; ++w) tot += s_part[w];
            y_v[row] = tot;
        }
    }
}

// Fused Q + Gate + K when Q, Gate, K share the same quant type (e.g. Q4_K_M where V is Q6_K).
template <uint32_t QT, int WPB = 4>
__global__ void __launch_bounds__(WPB * 32) matvec_qgk_homo_kernel(
    const uint8_t* __restrict__ w_q,
    const uint8_t* __restrict__ w_k,
    const uint8_t* __restrict__ w_g,
    int n_qg, int n_kv, int g_qg, int n_cols,
    const float* __restrict__ x,
    float* __restrict__ y_q, float* __restrict__ y_k, float* __restrict__ y_g) {
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const size_t rb   = dev_row_bytes(QT, static_cast<size_t>(n_cols));
    const int tile    = static_cast<int>(blockIdx.x);
    __shared__ float s_part[WPB];

    if (tile < g_qg) {
        const int row = tile * WPB + warp_id;
        if (row >= n_qg) return;
        const uint8_t* wr[2] = { w_q + (size_t)row * rb, w_g + (size_t)row * rb };
        float acc[2] = { 0.0f, 0.0f };
        warp_dot_qt<QT, 2>(wr, n_cols, x, lane, 0, 1, acc);
        const float vq = wsum32(acc[0]);
        const float vg = wsum32(acc[1]);
        if (lane == 0) {
            y_q[row] = vq;
            y_g[row] = vg;
        }
    } else {
        const int row = tile - g_qg;
        if (row >= n_kv) return;
        const uint8_t* wr[1] = { w_k + (size_t)row * rb };
        float acc[1] = { 0.0f };
        warp_dot_qt<QT, 1>(wr, n_cols, x, lane, warp_id, WPB, acc);
        const float s = wsum32(acc[0]);
        if (lane == 0) s_part[warp_id] = s;
        __syncthreads();
        if (warp_id == 0 && lane == 0) {
            float tot = 0.0f;
            #pragma unroll
            for (int w = 0; w < WPB; ++w) tot += s_part[w];
            y_k[row] = tot;
        }
    }
}

// Fused gate + up + SwiGLU (same quant type) -> y[row] = silu(dot(w_gate[row], x)) * dot(w_up[row], x)
template <uint32_t QT, int WPB>
__global__ void __launch_bounds__(WPB * 32) matvec_swiglu_homo_kernel(
    const uint8_t* __restrict__ w_gate,
    const uint8_t* __restrict__ w_up,
    int n_rows, int n_cols,
    const float* __restrict__ x,
    float* __restrict__ y) {
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const int row     = static_cast<int>(blockIdx.x) * WPB + warp_id;
    if (row >= n_rows) return;
    const size_t rb = dev_row_bytes(QT, static_cast<size_t>(n_cols));
    const uint8_t* wr[2] = { w_gate + (size_t)row * rb, w_up + (size_t)row * rb };
    float acc[2] = { 0.0f, 0.0f };
    warp_dot_qt<QT, 2>(wr, n_cols, x, lane, 0, 1, acc);
    const float g = wsum32(acc[0]);
    const float u = wsum32(acc[1]);
    if (lane == 0) y[row] = (g / (1.0f + expf(-g))) * u;
}

template <uint32_t QT, int NW_K>
__global__ void __launch_bounds__(NW_K * 32) matvec_swiglu_ksplit_kernel(
    const uint8_t* __restrict__ w_gate,
    const uint8_t* __restrict__ w_up,
    int n_rows, int n_cols,
    const float* __restrict__ x,
    float* __restrict__ y) {
    const int row = static_cast<int>(blockIdx.x);
    if (row >= n_rows) return;
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const size_t rb   = dev_row_bytes(QT, static_cast<size_t>(n_cols));
    const uint8_t* wr[2] = { w_gate + (size_t)row * rb, w_up + (size_t)row * rb };
    float acc[2] = { 0.0f, 0.0f };
    warp_dot_qt<QT, 2>(wr, n_cols, x, lane, warp_id, NW_K, acc);
    __shared__ float s_g[NW_K], s_u[NW_K];
    const float sg = wsum32(acc[0]);
    const float su = wsum32(acc[1]);
    if (lane == 0) {
        s_g[warp_id] = sg;
        s_u[warp_id] = su;
    }
    __syncthreads();
    if (warp_id == 0 && lane == 0) {
        float tg = 0.0f, tu = 0.0f;
        #pragma unroll
        for (int k = 0; k < NW_K; ++k) {
            tg += s_g[k];
            tu += s_u[k];
        }
        y[row] = (tg / (1.0f + expf(-tg))) * tu;
    }
}

// ============================================================================
// GPU-Side MiniCPM5 MoE Router + Fused Expert Gate/Up/SwiGLU & Down & Combine
// ============================================================================

__global__ void __launch_bounds__(128) router_gemv_kernel(
    const float* __restrict__ rw,
    const float* __restrict__ x,
    int n_expert, int n_cols,
    float* __restrict__ out_logits) {
    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const int e       = static_cast<int>(blockIdx.x) * 4 + warp_id;
    if (e >= n_expert) return;
    const uint8_t* wr[1] = { reinterpret_cast<const uint8_t*>(rw + (size_t)e * n_cols) };
    float acc[1] = { 0.0f };
    warp_dot_f32<1>(wr, n_cols, x, lane, 0, 1, acc);
    const float sum = wsum32(acc[0]);
    if (lane == 0) out_logits[e] = sum;
}

// Exact match to strata::core::minicpm5_router:
//   p_e = sigmoid(logit_e)
//   selection = p_e + bias_e
//   top-k largest selection (lower expert index wins exact float ties)
//   weight_e = p_e (unbiased!)
//   optional normalize: weights / max(sum, 2^-14)
//   optional scale: weights * scale (scale 0 and 1 mean no scaling)
__global__ void __launch_bounds__(32) minicpm5_router_topk_kernel(
    const float* __restrict__ logits,
    const float* __restrict__ bias,
    int n_expert, int top_k,
    float scale, bool normalize,
    int32_t* __restrict__ out_ids,
    float* __restrict__ out_w) {
    const int lane = threadIdx.x & 31;
    __shared__ float s_p[1024];
    __shared__ float s_sel[1024];

    for (int e = lane; e < n_expert; e += 32) {
        const float p = 1.0f / (1.0f + expf(-logits[e]));
        s_p[e] = p;
        s_sel[e] = p + (bias ? bias[e] : 0.0f);
    }
    __syncthreads();

    for (int r = 0; r < top_k; ++r) {
        float best_s = -1e38f;
        int best_e = n_expert;
        for (int e = lane; e < n_expert; e += 32) {
            const float sc = s_sel[e];
            if (sc > best_s || (sc == best_s && e < best_e)) {
                best_s = sc;
                best_e = e;
            }
        }
        #pragma unroll
        for (int off = 16; off > 0; off >>= 1) {
            const float os = __shfl_xor(best_s, off, 32);
            const int oe   = __shfl_xor(best_e, off, 32);
            if (os > best_s || (os == best_s && oe < best_e)) {
                best_s = os;
                best_e = oe;
            }
        }
        if (lane == 0) {
            out_ids[r] = best_e;
            s_sel[best_e] = -1e38f;
        }
        __syncthreads();
    }

    if (lane == 0) {
        float sum = 0.0f;
        for (int r = 0; r < top_k; ++r) {
            const float v = s_p[out_ids[r]];
            out_w[r] = v;
            sum += v;
        }
        if (normalize) {
            const float denom = fmaxf(sum, 6.103515625e-5f);
            for (int r = 0; r < top_k; ++r) out_w[r] /= denom;
        }
        if (scale != 0.0f && scale != 1.0f) {
            for (int r = 0; r < top_k; ++r) out_w[r] *= scale;
        }
    }
}

// Fused top-k MoE gate+up+SwiGLU: grid=(ceil(FF/(WPB*R)), top_k), block=WPB*32.
// Skips cold experts (pointer == nullptr) cleanly in hybrid mode!
template <uint32_t QT, int WPB = 4, int R = 2>
__global__ void __launch_bounds__(WPB * 32) moe_gate_up_swiglu_homo_kernel(
    const uint8_t* const* __restrict__ exp_gate_ptrs,
    const uint8_t* const* __restrict__ exp_up_ptrs,
    const int32_t* __restrict__ top_ids,
    int n_ff, int n_embd,
    const float* __restrict__ x,
    float* __restrict__ moe_mid) {
    const int r = static_cast<int>(blockIdx.y);
    const int e = top_ids[r];
    const uint8_t* wg = exp_gate_ptrs[e];
    const uint8_t* wu = exp_up_ptrs[e];
    if (!wg || !wu) return;

    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const int row0    = (static_cast<int>(blockIdx.x) * WPB + warp_id) * R;
    if (row0 >= n_ff) return;

    const size_t rb = dev_row_bytes(QT, static_cast<size_t>(n_embd));
    const uint8_t* wr[2 * R];
    #pragma unroll
    for (int k = 0; k < R; ++k) {
        const int rr = (row0 + k < n_ff) ? (row0 + k) : (n_ff - 1);
        wr[2 * k + 0] = wg + static_cast<size_t>(rr) * rb;
        wr[2 * k + 1] = wu + static_cast<size_t>(rr) * rb;
    }
    float acc[2 * R];
    #pragma unroll
    for (int k = 0; k < 2 * R; ++k) acc[k] = 0.0f;
    warp_dot_qt<QT, 2 * R>(wr, n_embd, x, lane, 0, 1, acc);
    #pragma unroll
    for (int k = 0; k < 2 * R; ++k) acc[k] = wsum32(acc[k]);
    if (lane == 0) {
        #pragma unroll
        for (int k = 0; k < R; ++k) {
            const int row = row0 + k;
            if (row < n_ff) {
                const float g = acc[2 * k + 0];
                const float u = acc[2 * k + 1];
                moe_mid[static_cast<size_t>(r) * n_ff + row] = (g / (1.0f + expf(-g))) * u;
            }
        }
    }
}

// Fused top-k MoE down projection: grid=(ceil(N/(WPB*R)), top_k), block=WPB*32.
// Writes d_moe_parts[r * N + row]. Skips cold experts (pointer == nullptr) in hybrid mode!
template <uint32_t QT, int WPB = 4, int R = 2>
__global__ void __launch_bounds__(WPB * 32) moe_down_kernel(
    const uint8_t* const* __restrict__ exp_down_ptrs,
    const int32_t* __restrict__ top_ids,
    int n_embd, int n_ff,
    const float* __restrict__ moe_mid,
    float* __restrict__ moe_parts) {
    const int r = static_cast<int>(blockIdx.y);
    const int e = top_ids[r];
    const uint8_t* wd = exp_down_ptrs[e];
    if (!wd) return;

    const int warp_id = threadIdx.x >> 5;
    const int lane    = threadIdx.x & 31;
    const int row0    = (static_cast<int>(blockIdx.x) * WPB + warp_id) * R;
    if (row0 >= n_embd) return;

    const size_t rb = dev_row_bytes(QT, static_cast<size_t>(n_ff));
    const uint8_t* wr[R];
    #pragma unroll
    for (int k = 0; k < R; ++k) {
        const int rr = (row0 + k < n_embd) ? (row0 + k) : (n_embd - 1);
        wr[k] = wd + (size_t)rr * rb;
    }
    float acc[R];
    #pragma unroll
    for (int k = 0; k < R; ++k) acc[k] = 0.0f;

    warp_dot_qt<QT, R>(wr, n_ff, moe_mid + (size_t)r * n_ff, lane, 0, 1, acc);

    #pragma unroll
    for (int k = 0; k < R; ++k) acc[k] = wsum32(acc[k]);

    if (lane == 0) {
        float* dst = moe_parts + (size_t)r * n_embd;
        #pragma unroll
        for (int k = 0; k < R; ++k) {
            if (row0 + k < n_embd) dst[row0 + k] = acc[k];
        }
    }
}

// Deterministic MoE weighted reduction + shared expert + optional CPU cold-expert accumulation -> d_x.
template <bool CHECK_HYBRID>
__global__ void __launch_bounds__(256) moe_combine_add_kernel(
    float* __restrict__ d_x,
    const float* __restrict__ moe_parts,
    const int32_t* __restrict__ top_ids,
    const float* __restrict__ top_w,
    const uint8_t* const* __restrict__ exp_down_ptrs,
    const float* __restrict__ shared_out,
    const float* __restrict__ cold_out,
    int n_embd, int top_k) {
    const int i = static_cast<int>(blockIdx.x) * blockDim.x + threadIdx.x;
    if (i >= n_embd) return;
    float sum = d_x[i];
    for (int r = 0; r < top_k; ++r) {
        if constexpr (CHECK_HYBRID) {
            if (exp_down_ptrs[top_ids[r]] == nullptr) continue;
        }
        sum = fmaf(top_w[r], moe_parts[(size_t)r * n_embd + i], sum);
    }
    if (cold_out) sum += cold_out[i];
    if (shared_out) sum += shared_out[i];
    d_x[i] = sum;
}

// ============================================================================
// Norm, Residual+Norm, Fused RoPE+KV Store, and Wave32 Online-Softmax GQA
// ============================================================================

__global__ void __launch_bounds__(256) rms_norm_kernel(
    const float* __restrict__ x,
    const float* __restrict__ w,
    int n, float eps,
    float* __restrict__ out) {
    __shared__ float shared[8];
    const int tid = threadIdx.x;
    const int lane = tid & 31;
    const int warp = tid >> 5;
    float ss = 0.0f;

    if ((n & 3) == 0 && ((reinterpret_cast<uintptr_t>(x) | reinterpret_cast<uintptr_t>(w) | reinterpret_cast<uintptr_t>(out)) & 15u) == 0) {
        const int n4 = n >> 2;
        const float4* x4 = reinterpret_cast<const float4*>(x);
        const float4* w4 = reinterpret_cast<const float4*>(w);
        float4* o4 = reinterpret_cast<float4*>(out);
        for (int i = tid; i < n4; i += 256) {
            const float4 v = x4[i];
            ss = fmaf(v.x, v.x, fmaf(v.y, v.y, fmaf(v.z, v.z, fmaf(v.w, v.w, ss))));
        }
        ss = wsum32(ss);
        if (lane == 0) shared[warp] = ss;
        __syncthreads();
        if (warp == 0) {
            float tot = (lane < 8) ? shared[lane] : 0.0f;
            tot = wsum32(tot);
            if (lane == 0) shared[0] = rsqrtf(tot / static_cast<float>(n) + eps);
        }
        __syncthreads();
        const float inv = shared[0];
        for (int i = tid; i < n4; i += 256) {
            const float4 v = x4[i];
            const float4 wt = __ldg(w4 + i);
            o4[i] = make_float4(v.x * inv * wt.x, v.y * inv * wt.y, v.z * inv * wt.z, v.w * inv * wt.w);
        }
        return;
    }

    for (int i = tid; i < n; i += 256) ss += x[i] * x[i];
    ss = wsum32(ss);
    if (lane == 0) shared[warp] = ss;
    __syncthreads();
    if (warp == 0) {
        float tot = (lane < 8) ? shared[lane] : 0.0f;
        tot = wsum32(tot);
        if (lane == 0) shared[0] = rsqrtf(tot / static_cast<float>(n) + eps);
    }
    __syncthreads();
    const float inv = shared[0];
    for (int i = tid; i < n; i += 256) out[i] = x[i] * inv * w[i];
}

__global__ void __launch_bounds__(256) residual_rmsnorm_kernel(
    float* __restrict__ x,
    const float* __restrict__ branch,
    const float* __restrict__ w,
    int n, float eps,
    float* __restrict__ out) {
    __shared__ float shared[8];
    const int tid = threadIdx.x;
    const int lane = tid & 31;
    const int warp = tid >> 5;
    float ss = 0.0f;

    if ((n & 3) == 0 && ((reinterpret_cast<uintptr_t>(x) | reinterpret_cast<uintptr_t>(branch) |
                          reinterpret_cast<uintptr_t>(w) | reinterpret_cast<uintptr_t>(out)) & 15u) == 0) {
        const int n4 = n >> 2;
        float4* x4 = reinterpret_cast<float4*>(x);
        const float4* b4 = reinterpret_cast<const float4*>(branch);
        const float4* w4 = reinterpret_cast<const float4*>(w);
        float4* o4 = reinterpret_cast<float4*>(out);
        for (int i = tid; i < n4; i += 256) {
            const float4 xv = x4[i];
            const float4 bv = b4[i];
            const float4 u = make_float4(xv.x + bv.x, xv.y + bv.y, xv.z + bv.z, xv.w + bv.w);
            x4[i] = u;
            ss = fmaf(u.x, u.x, fmaf(u.y, u.y, fmaf(u.z, u.z, fmaf(u.w, u.w, ss))));
        }
        ss = wsum32(ss);
        if (lane == 0) shared[warp] = ss;
        __syncthreads();
        if (warp == 0) {
            float tot = (lane < 8) ? shared[lane] : 0.0f;
            tot = wsum32(tot);
            if (lane == 0) shared[0] = rsqrtf(tot / static_cast<float>(n) + eps);
        }
        __syncthreads();
        const float inv = shared[0];
        for (int i = tid; i < n4; i += 256) {
            const float4 u = x4[i];
            const float4 wt = __ldg(w4 + i);
            o4[i] = make_float4(u.x * inv * wt.x, u.y * inv * wt.y, u.z * inv * wt.z, u.w * inv * wt.w);
        }
        return;
    }

    for (int i = tid; i < n; i += 256) {
        const float u = x[i] + branch[i];
        x[i] = u;
        ss += u * u;
    }
    ss = wsum32(ss);
    if (lane == 0) shared[warp] = ss;
    __syncthreads();
    if (warp == 0) {
        float tot = (lane < 8) ? shared[lane] : 0.0f;
        tot = wsum32(tot);
        if (lane == 0) shared[0] = rsqrtf(tot / static_cast<float>(n) + eps);
    }
    __syncthreads();
    const float inv = shared[0];
    for (int i = tid; i < n; i += 256) out[i] = x[i] * inv * w[i];
}

// Fused Q + K RoPE using precomputed inv_freq, storing K and V into FP16 KV cache.
__global__ void __launch_bounds__(256) rope_qk_fp16_kv_kernel(
    float* __restrict__ q,
    const float* __restrict__ k_tmp,
    const float* __restrict__ v_tmp,
    __half* __restrict__ k_cache_pos,
    __half* __restrict__ v_cache_pos,
    const float* __restrict__ inv_freq,
    int n_head, int n_head_kv, int head_dim, int n_rot, int pos) {
    const int h = static_cast<int>(blockIdx.x);
    const int half = n_rot >> 1;
    if (h < n_head) {
        float* qh = q + (size_t)h * head_dim;
        for (int i = threadIdx.x; i < half; i += blockDim.x) {
            float s, c;
            __sincosf(static_cast<float>(pos) * inv_freq[i], &s, &c);
            const float v0 = qh[i];
            const float v1 = qh[i + half];
            qh[i] = v0 * c - v1 * s;
            qh[i + half] = v0 * s + v1 * c;
        }
    } else {
        const int kvh = h - n_head;
        if (kvh >= n_head_kv) return;
        const float* kt = k_tmp + (size_t)kvh * head_dim;
        const float* vt = v_tmp + (size_t)kvh * head_dim;
        __half* kd = k_cache_pos + (size_t)kvh * head_dim;
        __half* vd = v_cache_pos + (size_t)kvh * head_dim;
        for (int i = threadIdx.x; i < half; i += blockDim.x) {
            float s, c;
            __sincosf(static_cast<float>(pos) * inv_freq[i], &s, &c);
            const float v0 = kt[i];
            const float v1 = kt[i + half];
            kd[i] = __float2half(v0 * c - v1 * s);
            kd[i + half] = __float2half(v0 * s + v1 * c);
        }
        for (int i = n_rot + threadIdx.x; i < head_dim; i += blockDim.x) {
            kd[i] = __float2half(kt[i]);
        }
        for (int i = threadIdx.x; i < head_dim; i += blockDim.x) {
            vd[i] = __float2half(vt[i]);
        }
    }
}

// 1 Wave32 warp per head, zero shared memory, zero __syncthreads() for head_dim <= 256!
// Supports FP16 KV cache with exact FP32 online softmax + attention gate.
__global__ void __launch_bounds__(32) gqa_gated_attn_fp16_kernel(
    const float* __restrict__ q,
    const __half* __restrict__ k_cache,
    const __half* __restrict__ v_cache,
    const float* __restrict__ gate,
    int n_head, int n_head_kv, int head_dim, int pos, float scale,
    float* __restrict__ out) {
    const int h = static_cast<int>(blockIdx.x);
    if (h >= n_head) return;
    const int lane = threadIdx.x;  // 0..31
    const int kvh = h / (n_head / n_head_kv);
    const size_t kv_dim = static_cast<size_t>(n_head_kv) * head_dim;
    const float* qh = q + (size_t)h * head_dim;
    const float* gh = gate + (size_t)h * head_dim;
    float* oh = out + (size_t)h * head_dim;

    // Cache qh in registers (up to 8 elements/lane for head_dim <= 256).
    float qreg[8];
    float acc[8];
    const int n_chunks = (head_dim + 31) >> 5;
    #pragma unroll
    for (int c = 0; c < 8; ++c) {
        const int d = lane + c * 32;
        qreg[c] = (c < n_chunks && d < head_dim) ? qh[d] : 0.0f;
        acc[c] = 0.0f;
    }

    float m = -1e30f;
    float l = 0.0f;
    const __half* k_base = k_cache + (size_t)kvh * head_dim;
    const __half* v_base = v_cache + (size_t)kvh * head_dim;

    for (int t = 0; t <= pos; ++t) {
        const __half* kt = k_base + (size_t)t * kv_dim;
        float dot = 0.0f;
        #pragma unroll
        for (int c = 0; c < 8; ++c) {
            if (c < n_chunks) {
                const int d = lane + c * 32;
                if (d < head_dim) dot = fmaf(qreg[c], __half2float(kt[d]), dot);
            }
        }
        const float s = wsum32(dot) * scale;
        const float m_new = fmaxf(m, s);
        const float alpha = (t == 0) ? 0.0f : expf(m - m_new);
        const float p = expf(s - m_new);
        l = l * alpha + p;
        m = m_new;

        const __half* vt = v_base + (size_t)t * kv_dim;
        #pragma unroll
        for (int c = 0; c < 8; ++c) {
            if (c < n_chunks) {
                const int d = lane + c * 32;
                if (d < head_dim) acc[c] = fmaf(p, __half2float(vt[d]), acc[c] * alpha);
            }
        }
    }

    const float inv_l = l > 0.0f ? (1.0f / l) : 0.0f;
    #pragma unroll
    for (int c = 0; c < 8; ++c) {
        if (c < n_chunks) {
            const int d = lane + c * 32;
            if (d < head_dim) {
                oh[d] = (acc[c] * inv_l) * (1.0f / (1.0f + expf(-gh[d])));
            }
        }
    }
}

__global__ void swiglu_mul_kernel(float* __restrict__ gate, const float* __restrict__ up, int n) {
    const int i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    const float g = gate[i];
    gate[i] = (g / (1.0f + expf(-g))) * up[i];
}

__global__ void add_scaled_kernel(float* __restrict__ dst, const float* __restrict__ src, float scale, int n) {
    const int i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    dst[i] = fmaf(scale, src[i], dst[i]);
}

// ============================================================================
// Launch Dispatchers
// ============================================================================

#define MC5_SWITCH_QT(type_val, MACRO_CALL)                     \
    do {                                                        \
        switch (type_val) {                                     \
            case GGML_Q4_K: MACRO_CALL(GGML_Q4_K); break;       \
            case GGML_Q6_K: MACRO_CALL(GGML_Q6_K); break;       \
            case GGML_Q8_0: MACRO_CALL(GGML_Q8_0); break;       \
            case GGML_F16:  MACRO_CALL(GGML_F16);  break;       \
            case GGML_BF16: MACRO_CALL(GGML_BF16); break;       \
            default:        MACRO_CALL(GGML_F32);  break;       \
        }                                                       \
    } while (0)

template <uint32_t QT>
void launch_matvec_typed(const uint8_t* w, int n_rows, int n_cols, const float* x, float* y, hipStream_t s) {
    if (n_rows <= 512 && n_cols >= 1024) {
        matvec_ksplit_kernel<QT, 4><<<(unsigned)n_rows, 128, 0, s>>>(w, n_rows, n_cols, x, y);
    } else if (n_rows >= 256) {
        matvec_multi_kernel<QT, 4, 2><<<(unsigned)((n_rows + 7) / 8), 128, 0, s>>>(w, n_rows, n_cols, x, y);
    } else {
        matvec_multi_kernel<QT, 4, 1><<<(unsigned)((n_rows + 3) / 4), 128, 0, s>>>(w, n_rows, n_cols, x, y);
    }
}

void launch_matvec(const uint8_t* w, uint32_t type, int n_rows, int n_cols, const float* x, float* y, hipStream_t s) {
#define MC5_MV(QT) launch_matvec_typed<QT>(w, n_rows, n_cols, x, y, s)
    MC5_SWITCH_QT(type, MC5_MV);
#undef MC5_MV
}

template <uint32_t QT>
void launch_matvec_swiglu_typed(const uint8_t* wg, const uint8_t* wu, int n_rows, int n_cols,
                                const float* x, float* y, hipStream_t s) {
    if (n_rows <= 1024 && n_cols >= 1024) {
        matvec_swiglu_ksplit_kernel<QT, 4><<<(unsigned)n_rows, 128, 0, s>>>(wg, wu, n_rows, n_cols, x, y);
    } else if (n_rows >= 4096) {
        matvec_swiglu_homo_kernel<QT, 8><<<(unsigned)((n_rows + 7) / 8), 256, 0, s>>>(wg, wu, n_rows, n_cols, x, y);
    } else {
        matvec_swiglu_homo_kernel<QT, 4><<<(unsigned)((n_rows + 3) / 4), 128, 0, s>>>(wg, wu, n_rows, n_cols, x, y);
    }
}

struct DevTensor {
    uint8_t* ptr = nullptr;
    uint32_t type = GGML_F32;
    int n_rows = 0;
    int n_cols = 0;
    size_t bytes = 0;
};

struct DevLayer {
    bool is_dense = false;
    bool all_experts_on_gpu = false;
    float* attn_norm = nullptr;
    float* ffn_norm = nullptr;
    DevTensor attn_q, attn_k, attn_v, attn_output, attn_gate;
    DevTensor ffn_gate, ffn_up, ffn_down;
    DevTensor ffn_gate_shexp, ffn_up_shexp, ffn_down_shexp;
    // GPU router weights (uploaded for all MoE layers)
    float* router_weight = nullptr;
    float* router_bias = nullptr;
    // Per-expert VRAM pointers (host + device mirror)
    std::vector<uint8_t*> exp_gate;
    std::vector<uint8_t*> exp_up;
    std::vector<uint8_t*> exp_down;
    const uint8_t** d_exp_gate_ptrs = nullptr;
    const uint8_t** d_exp_up_ptrs = nullptr;
    const uint8_t** d_exp_down_ptrs = nullptr;
};

}  // namespace

struct Mc5Runner::HipState {
    hipStream_t stream = nullptr;
    hipEvent_t ev_router_done = nullptr;
    DevTensor output_weight;
    float* output_norm = nullptr;
    float* d_rope_inv_freq = nullptr;
    std::vector<DevLayer> layers;
    std::vector<__half*> k_cache;
    std::vector<__half*> v_cache;
    // Scratch buffers on GPU
    float* d_x = nullptr;
    float* d_xn = nullptr;
    float* d_q = nullptr;
    float* d_k_tmp = nullptr;
    float* d_v_tmp = nullptr;
    float* d_gate = nullptr;
    float* d_attn_out = nullptr;
    float* d_proj = nullptr;
    float* d_ffn_g = nullptr;
    float* d_ffn_u = nullptr;
    float* d_ffn_tmp = nullptr;
    float* d_cold_tmp = nullptr;
    float* d_router_logits = nullptr;
    int32_t* d_top_ids = nullptr;
    float* d_top_w = nullptr;
    float* d_moe_mid = nullptr;
    float* d_moe_parts = nullptr;
    float* d_logits = nullptr;
    // Pinned host buffers
    float* h_xn_pinned = nullptr;
    int32_t* h_top_ids_pinned = nullptr;
    float* h_top_w_pinned = nullptr;
    float* h_cold_acc_pinned = nullptr;
    float* h_logits_pinned = nullptr;
    std::vector<float> h_x;
    std::vector<std::vector<float>> h_cold_mid;
    std::vector<std::vector<float>> h_cold_out;
    std::unique_ptr<CpuWorkerPool> pool;
    std::vector<void*> owned_allocs;
    size_t bytes_allocated = 0;

    void* alloc(size_t bytes, std::string& err) {
        if (bytes == 0) return nullptr;
        void* p = nullptr;
        if (hipMalloc(&p, bytes) != hipSuccess) {
            err = "hipMalloc failed";
            return nullptr;
        }
        owned_allocs.push_back(p);
        bytes_allocated += bytes;
        return p;
    }

    bool upload_tensor(const TensorView& tv, DevTensor& out, std::string& err) {
        out.type = tv.type;
        out.n_rows = static_cast<int>(tv.n_rows);
        out.n_cols = static_cast<int>(tv.n_cols);
        out.bytes = row_bytes(tv.type, tv.n_cols) * tv.n_rows;
        out.ptr = reinterpret_cast<uint8_t*>(alloc(out.bytes, err));
        if (!out.ptr) return false;
        HIP_CHECK(hipMemcpy(out.ptr, tv.data, out.bytes, hipMemcpyHostToDevice));
        return true;
    }

    ~HipState() {
        pool.reset();
        if (ev_router_done) (void)hipEventDestroy(ev_router_done);
        if (h_xn_pinned) (void)hipHostFree(h_xn_pinned);
        if (h_top_ids_pinned) (void)hipHostFree(h_top_ids_pinned);
        if (h_top_w_pinned) (void)hipHostFree(h_top_w_pinned);
        if (h_cold_acc_pinned) (void)hipHostFree(h_cold_acc_pinned);
        if (h_logits_pinned) (void)hipHostFree(h_logits_pinned);
        for (void* p : owned_allocs) (void)hipFree(p);
        if (stream) (void)hipStreamDestroy(stream);
    }
};

bool matvec_hip_test(const uint8_t* w_host, uint32_t type, int n_rows, int n_cols,
                     const float* x_host, float* y_host, std::string& err) {
    const size_t w_bytes = row_bytes(type, static_cast<size_t>(n_cols)) * static_cast<size_t>(n_rows);
    uint8_t* d_w = nullptr;
    float* d_x = nullptr;
    float* d_y = nullptr;
    if (hipMalloc(&d_w, w_bytes) != hipSuccess ||
        hipMalloc(&d_x, static_cast<size_t>(n_cols) * sizeof(float)) != hipSuccess ||
        hipMalloc(&d_y, static_cast<size_t>(n_rows) * sizeof(float)) != hipSuccess) {
        if (d_w) (void)hipFree(d_w);
        if (d_x) (void)hipFree(d_x);
        if (d_y) (void)hipFree(d_y);
        err = "hipMalloc failed in matvec_hip_test";
        return false;
    }
    bool ok = hipMemcpy(d_w, w_host, w_bytes, hipMemcpyHostToDevice) == hipSuccess &&
              hipMemcpy(d_x, x_host, static_cast<size_t>(n_cols) * sizeof(float), hipMemcpyHostToDevice) == hipSuccess;
    if (ok) {
        launch_matvec(d_w, type, n_rows, n_cols, d_x, d_y, nullptr);
        ok = hipGetLastError() == hipSuccess &&
             hipMemcpy(y_host, d_y, static_cast<size_t>(n_rows) * sizeof(float), hipMemcpyDeviceToHost) == hipSuccess;
    }
    (void)hipFree(d_w);
    (void)hipFree(d_x);
    (void)hipFree(d_y);
    if (!ok) err = "HIP execution failed in matvec_hip_test";
    return ok;
}

#else

struct Mc5Runner::HipState {};

#endif  // MC5_ENABLE_HIP

Mc5Runner::~Mc5Runner() {
    delete hip_;
    hip_ = nullptr;
}

bool Mc5Runner::init(const Mc5Model& model, const RunnerOptions& opts, std::string& err) {
    delete hip_;
    hip_ = nullptr;
    model_ = &model;
    opts_ = opts;
    stats_ = RuntimeStats{};
    stats_.ram_total_mib = detect_system_ram_mib();
    stats_.gpu_usage_limit = opts.gpu_usage_limit > 0 ? std::clamp(opts.gpu_usage_limit, 1, 100) : 100;
    stats_.mmapped = model.is_mmapped;
    stats_.load_ms = model.load_ms;

    const auto& cfg = model.cfg;
    const int moe_layers = std::max(0, cfg.n_layers - cfg.n_dense_layers);
    stats_.experts_total = moe_layers * cfg.n_expert;

    cpu_kv_.init(cfg, opts.max_ctx);
    limiter_.set_limit_percent(stats_.gpu_usage_limit);

    const uint64_t footprint_mib = (model.total_tensor_bytes + (1024 * 1024 - 1)) / (1024 * 1024);

#ifdef MC5_ENABLE_HIP
    int device_count = 0;
    if (!opts.cpu_only && hipGetDeviceCount(&device_count) == hipSuccess && device_count > 0) {
        const int dev = std::clamp(opts.device_id, 0, device_count - 1);
        if (hipSetDevice(dev) == hipSuccess) {
            hipDeviceProp_t prop{};
            HIP_CHECK(hipGetDeviceProperties(&prop, dev));
            size_t free_b = 0, total_b = 0;
            HIP_CHECK(hipMemGetInfo(&free_b, &total_b));
            const uint64_t total_vram_mib = total_b / (1024 * 1024);
            const uint64_t free_vram_mib = free_b / (1024 * 1024);

            plan_ = strata::core::plan_minicpm5_runtime(
                free_vram_mib, stats_.ram_total_mib, footprint_mib,
                opts.vram_cap_mib, opts.vram_reserve_mib, opts.gpu_usage_limit);

            stats_.using_hip = true;
            stats_.device_name = prop.name;
            stats_.hip_arch = prop.gcnArchName;
            stats_.vram_total_mib = total_vram_mib;
            stats_.vram_reserve_mib = plan_.reserve_vram_mib;
            stats_.vram_budget_mib = plan_.engine_vram_budget_mib;
            stats_.gpu_usage_limit = plan_.gpu_usage_limit_percent;
            stats_.plan_note = plan_.note;
            limiter_.set_limit_percent(stats_.gpu_usage_limit);

            hip_ = new HipState();
            HIP_CHECK(hipStreamCreate(&hip_->stream));
            HIP_CHECK(hipEventCreateWithFlags(&hip_->ev_router_done, hipEventDisableTiming));

            // Upload global LM head + final norm + precomputed RoPE inverse frequencies
            hip_->output_norm = reinterpret_cast<float*>(hip_->alloc(cfg.n_embd * sizeof(float), err));
            if (!hip_->output_norm) return false;
            HIP_CHECK(hipMemcpy(hip_->output_norm, model.output_norm.data(), cfg.n_embd * sizeof(float), hipMemcpyHostToDevice));
            if (!hip_->upload_tensor(model.output_weight, hip_->output_weight, err)) return false;

            const int half_rot = std::max(1, cfg.n_rot / 2);
            std::vector<float> h_inv_freq(half_rot);
            for (int i = 0; i < half_rot; ++i) {
                h_inv_freq[i] = 1.0f / std::pow(cfg.rope_theta, static_cast<float>(2 * i) / static_cast<float>(cfg.n_rot));
            }
            hip_->d_rope_inv_freq = reinterpret_cast<float*>(hip_->alloc(half_rot * sizeof(float), err));
            if (!hip_->d_rope_inv_freq) return false;
            HIP_CHECK(hipMemcpy(hip_->d_rope_inv_freq, h_inv_freq.data(), half_rot * sizeof(float), hipMemcpyHostToDevice));

            // Allocate FP16 KV caches
            const size_t kv_bytes = static_cast<size_t>(opts.max_ctx) * cfg.n_head_kv * cfg.head_dim * sizeof(__half);
            hip_->k_cache.resize(cfg.n_layers, nullptr);
            hip_->v_cache.resize(cfg.n_layers, nullptr);
            for (int l = 0; l < cfg.n_layers; ++l) {
                hip_->k_cache[l] = reinterpret_cast<__half*>(hip_->alloc(kv_bytes, err));
                hip_->v_cache[l] = reinterpret_cast<__half*>(hip_->alloc(kv_bytes, err));
                if (!hip_->k_cache[l] || !hip_->v_cache[l]) return false;
                HIP_CHECK(hipMemset(hip_->k_cache[l], 0, kv_bytes));
                HIP_CHECK(hipMemset(hip_->v_cache[l], 0, kv_bytes));
            }

            // Allocate GPU scratch buffers
            const int N = cfg.n_embd;
            const int QDIM = cfg.n_head * cfg.head_dim;
            const int KVDIM = cfg.n_head_kv * cfg.head_dim;
            const int max_ff = std::max({cfg.n_ff_dense, cfg.n_ff, cfg.n_ff_shexp, 1});
            const int tk = std::max(cfg.top_k, 1);
            const int ne = std::max(cfg.n_expert, 1);

            hip_->d_x = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_xn = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_q = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_k_tmp = reinterpret_cast<float*>(hip_->alloc(KVDIM * sizeof(float), err));
            hip_->d_v_tmp = reinterpret_cast<float*>(hip_->alloc(KVDIM * sizeof(float), err));
            hip_->d_gate = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_attn_out = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_proj = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_ffn_g = reinterpret_cast<float*>(hip_->alloc(max_ff * sizeof(float), err));
            hip_->d_ffn_u = reinterpret_cast<float*>(hip_->alloc(max_ff * sizeof(float), err));
            hip_->d_ffn_tmp = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_cold_tmp = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_router_logits = reinterpret_cast<float*>(hip_->alloc(ne * sizeof(float), err));
            hip_->d_top_ids = reinterpret_cast<int32_t*>(hip_->alloc(tk * sizeof(int32_t), err));
            hip_->d_top_w = reinterpret_cast<float*>(hip_->alloc(tk * sizeof(float), err));
            hip_->d_moe_mid = reinterpret_cast<float*>(hip_->alloc(static_cast<size_t>(tk) * std::max(cfg.n_ff, 1) * sizeof(float), err));
            hip_->d_moe_parts = reinterpret_cast<float*>(hip_->alloc(static_cast<size_t>(tk) * N * sizeof(float), err));
            hip_->d_logits = reinterpret_cast<float*>(hip_->alloc(cfg.n_vocab * sizeof(float), err));
            if (!hip_->d_logits) return false;

            // Pinned host DMA & scratch buffers
            HIP_CHECK(hipHostMalloc(&hip_->h_xn_pinned, N * sizeof(float), hipHostMallocDefault));
            HIP_CHECK(hipHostMalloc(&hip_->h_top_ids_pinned, tk * sizeof(int32_t), hipHostMallocDefault));
            HIP_CHECK(hipHostMalloc(&hip_->h_top_w_pinned, tk * sizeof(float), hipHostMallocDefault));
            HIP_CHECK(hipHostMalloc(&hip_->h_cold_acc_pinned, N * sizeof(float), hipHostMallocDefault));
            HIP_CHECK(hipHostMalloc(&hip_->h_logits_pinned, cfg.n_vocab * sizeof(float), hipHostMallocDefault));
            hip_->h_x.assign(N, 0.0f);
            hip_->h_cold_mid.assign(tk, std::vector<float>(std::max(cfg.n_ff, 1), 0.0f));
            hip_->h_cold_out.assign(tk, std::vector<float>(N, 0.0f));

            // Upload dense trunk + shared experts + router weights + pointer tables per layer
            hip_->layers.resize(cfg.n_layers);
            for (int l = 0; l < cfg.n_layers; ++l) {
                const auto& lw = model.layers[l];
                auto& dl = hip_->layers[l];
                dl.is_dense = lw.is_dense;
                dl.attn_norm = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
                dl.ffn_norm = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
                if (!dl.attn_norm || !dl.ffn_norm) return false;
                HIP_CHECK(hipMemcpy(dl.attn_norm, lw.attn_norm.data(), N * sizeof(float), hipMemcpyHostToDevice));
                HIP_CHECK(hipMemcpy(dl.ffn_norm, lw.ffn_norm.data(), N * sizeof(float), hipMemcpyHostToDevice));
                if (!hip_->upload_tensor(lw.attn_q, dl.attn_q, err)) return false;
                if (!hip_->upload_tensor(lw.attn_k, dl.attn_k, err)) return false;
                if (!hip_->upload_tensor(lw.attn_v, dl.attn_v, err)) return false;
                if (!hip_->upload_tensor(lw.attn_output, dl.attn_output, err)) return false;
                if (!hip_->upload_tensor(lw.attn_gate, dl.attn_gate, err)) return false;
                if (lw.is_dense) {
                    if (!hip_->upload_tensor(lw.ffn_gate, dl.ffn_gate, err)) return false;
                    if (!hip_->upload_tensor(lw.ffn_up, dl.ffn_up, err)) return false;
                    if (!hip_->upload_tensor(lw.ffn_down, dl.ffn_down, err)) return false;
                } else {
                    if (!hip_->upload_tensor(lw.ffn_gate_shexp, dl.ffn_gate_shexp, err)) return false;
                    if (!hip_->upload_tensor(lw.ffn_up_shexp, dl.ffn_up_shexp, err)) return false;
                    if (!hip_->upload_tensor(lw.ffn_down_shexp, dl.ffn_down_shexp, err)) return false;

                    const size_t rw_bytes = static_cast<size_t>(cfg.n_expert) * N * sizeof(float);
                    dl.router_weight = reinterpret_cast<float*>(hip_->alloc(rw_bytes, err));
                    if (!dl.router_weight) return false;
                    HIP_CHECK(hipMemcpy(dl.router_weight, lw.router_weight.data(), rw_bytes, hipMemcpyHostToDevice));
                    if (!lw.router_bias.empty()) {
                        const size_t rb_bytes = static_cast<size_t>(cfg.n_expert) * sizeof(float);
                        dl.router_bias = reinterpret_cast<float*>(hip_->alloc(rb_bytes, err));
                        if (!dl.router_bias) return false;
                        HIP_CHECK(hipMemcpy(dl.router_bias, lw.router_bias.data(), rb_bytes, hipMemcpyHostToDevice));
                    }

                    dl.exp_gate.assign(cfg.n_expert, nullptr);
                    dl.exp_up.assign(cfg.n_expert, nullptr);
                    dl.exp_down.assign(cfg.n_expert, nullptr);
                    const size_t ptr_bytes = static_cast<size_t>(cfg.n_expert) * sizeof(uint8_t*);
                    dl.d_exp_gate_ptrs = reinterpret_cast<const uint8_t**>(hip_->alloc(ptr_bytes, err));
                    dl.d_exp_up_ptrs = reinterpret_cast<const uint8_t**>(hip_->alloc(ptr_bytes, err));
                    dl.d_exp_down_ptrs = reinterpret_cast<const uint8_t**>(hip_->alloc(ptr_bytes, err));
                    if (!dl.d_exp_gate_ptrs || !dl.d_exp_up_ptrs || !dl.d_exp_down_ptrs) return false;
                }
            }

            // Place MoE experts in VRAM using ONE contiguous 16B-aligned slab per layer.
            auto align16 = [](size_t v) -> size_t { return (v + 15u) & ~size_t(15u); };
            const uint64_t budget_bytes = plan_.engine_vram_budget_mib * 1024ull * 1024ull;
            int on_gpu = 0;
            for (int l = 0; l < cfg.n_layers; ++l) {
                const auto& lw = model.layers[l];
                auto& dl = hip_->layers[l];
                if (lw.is_dense) continue;

                const size_t eg = lw.ffn_gate_exps.expert_bytes;
                const size_t eu = lw.ffn_up_exps.expert_bytes;
                const size_t ed = lw.ffn_down_exps.expert_bytes;
                const size_t eg_a = align16(eg);
                const size_t eu_a = align16(eu);
                const size_t ed_a = align16(ed);
                const size_t per_exp = eg_a + eu_a + ed_a;

                int max_fit = cfg.n_expert;
                if (opts.force_vram_experts_per_layer >= 0) {
                    max_fit = std::min(max_fit, opts.force_vram_experts_per_layer);
                }
                if (per_exp == 0 || hip_->bytes_allocated >= budget_bytes) {
                    max_fit = 0;
                } else {
                    const uint64_t rem = budget_bytes - hip_->bytes_allocated;
                    const int fit_by_budget = static_cast<int>(rem / per_exp);
                    max_fit = std::min(max_fit, fit_by_budget);
                }

                if (max_fit > 0) {
                    const size_t slab_bytes = static_cast<size_t>(max_fit) * per_exp;
                    uint8_t* slab = reinterpret_cast<uint8_t*>(hip_->alloc(slab_bytes, err));
                    if (!slab) {
                        err.clear();
                        max_fit /= 2;
                        if (max_fit > 0) {
                            slab = reinterpret_cast<uint8_t*>(hip_->alloc(static_cast<size_t>(max_fit) * per_exp, err));
                            if (!slab) { err.clear(); max_fit = 0; }
                        }
                    }
                    if (slab && max_fit > 0) {
                        uint8_t* cur = slab;
                        for (int e = 0; e < max_fit; ++e) {
                            uint8_t* pg = cur; cur += eg_a;
                            uint8_t* pu = cur; cur += eu_a;
                            uint8_t* pd = cur; cur += ed_a;
                            HIP_CHECK(hipMemcpy(pg, lw.ffn_gate_exps.expert_ptr(e), eg, hipMemcpyHostToDevice));
                            HIP_CHECK(hipMemcpy(pu, lw.ffn_up_exps.expert_ptr(e), eu, hipMemcpyHostToDevice));
                            HIP_CHECK(hipMemcpy(pd, lw.ffn_down_exps.expert_ptr(e), ed, hipMemcpyHostToDevice));
                            dl.exp_gate[e] = pg;
                            dl.exp_up[e] = pu;
                            dl.exp_down[e] = pd;
                            ++on_gpu;
                        }
                    }
                }

                dl.all_experts_on_gpu = (max_fit == cfg.n_expert);
                const size_t ptr_bytes = static_cast<size_t>(cfg.n_expert) * sizeof(uint8_t*);
                HIP_CHECK(hipMemcpy(dl.d_exp_gate_ptrs, dl.exp_gate.data(), ptr_bytes, hipMemcpyHostToDevice));
                HIP_CHECK(hipMemcpy(dl.d_exp_up_ptrs, dl.exp_up.data(), ptr_bytes, hipMemcpyHostToDevice));
                HIP_CHECK(hipMemcpy(dl.d_exp_down_ptrs, dl.exp_down.data(), ptr_bytes, hipMemcpyHostToDevice));
            }

            stats_.experts_on_gpu = on_gpu;
            stats_.experts_on_cpu = stats_.experts_total - on_gpu;
            stats_.cpu_expert_offload = stats_.experts_on_cpu > 0;
            stats_.vram_used_mib = (hip_->bytes_allocated + (1024 * 1024 - 1)) / (1024 * 1024);
            if (stats_.cpu_expert_offload) {
                hip_->pool = std::make_unique<CpuWorkerPool>(16);
            }
            return true;
        }
    }
#endif

    // CPU fallback
    plan_ = strata::core::plan_minicpm5_runtime(
        0, stats_.ram_total_mib, footprint_mib,
        opts.vram_cap_mib, opts.vram_reserve_mib, opts.gpu_usage_limit);
    stats_.using_hip = false;
    stats_.device_name = "CPU";
    stats_.experts_on_gpu = 0;
    stats_.experts_on_cpu = stats_.experts_total;
    stats_.cpu_expert_offload = stats_.experts_total > 0;
    stats_.plan_note = "running on CPU reference path";
    return true;
}

void Mc5Runner::reset_kv() {
    cpu_kv_.init(model_->cfg, opts_.max_ctx);
#ifdef MC5_ENABLE_HIP
    if (hip_) {
        const size_t kv_bytes = static_cast<size_t>(opts_.max_ctx) * model_->cfg.n_head_kv * model_->cfg.head_dim * sizeof(__half);
        for (int l = 0; l < model_->cfg.n_layers; ++l) {
            (void)hipMemset(hip_->k_cache[l], 0, kv_bytes);
            (void)hipMemset(hip_->v_cache[l], 0, kv_bytes);
        }
    }
#endif
}

bool Mc5Runner::forward_token(int32_t token_id, int pos, std::vector<float>& logits, std::string& err) {
    if (!model_) {
        err = "runner not initialized";
        return false;
    }
    if (pos < 0 || pos >= opts_.max_ctx) {
        err = "position exceeds max_ctx";
        return false;
    }

#ifdef MC5_ENABLE_HIP
    if (hip_) {
        const auto& cfg = model_->cfg;
        const int N = cfg.n_embd;
        const int H = cfg.n_head;
        const int HKV = cfg.n_head_kv;
        const int HD = cfg.head_dim;
        const int QDIM = H * HD;
        const int KVDIM = HKV * HD;
        const float attn_scale = 1.0f / std::sqrt(static_cast<float>(HD));
        hipStream_t s = hip_->stream;

        auto& h_x = hip_->h_x;
        float* h_xn = hip_->h_xn_pinned;
        int32_t* h_top_ids = hip_->h_top_ids_pinned;
        float* h_top_w = hip_->h_top_w_pinned;
        float* h_cold_acc = hip_->h_cold_acc_pinned;

        const int32_t tid = std::clamp(token_id, 0, cfg.n_vocab - 1);
        dequant_row(
            model_->token_embd.data + static_cast<size_t>(tid) * row_bytes(model_->token_embd.type, N),
            model_->token_embd.type, N, h_x.data());
        HIP_CHECK(hipMemcpyAsync(hip_->d_x, h_x.data(), N * sizeof(float), hipMemcpyHostToDevice, s));

        const int blocks_n = (N + 255) / 256;
        const int rope_threads = std::max(64, std::min(256, HD));

        for (int l = 0; l < cfg.n_layers; ++l) {
            if (limiter_.enabled() && (l % 7 == 0)) {
                limiter_.begin_slice();
            }
            const auto& lw = model_->layers[l];
            auto& dl = hip_->layers[l];

            // 1. Pre-attention RMSNorm (layer 0 or after hybrid MoE; layers > 0 after dense/GPU-MoE already ran norm if fused,
            //    or run rms_norm_kernel cleanly here — 1 tiny 2048-elem vec4 kernel).
            rms_norm_kernel<<<1, 256, 0, s>>>(hip_->d_x, dl.attn_norm, N, cfg.rms_eps, hip_->d_xn);

            // 2. Q, K, V, Gate projections (fused 1-launch or 2-launch path)
            if (dl.attn_q.type == dl.attn_gate.type && dl.attn_q.type == dl.attn_k.type && dl.attn_q.type == dl.attn_v.type) {
                const int g_qg = (QDIM + 3) / 4;
                const unsigned grid = static_cast<unsigned>(g_qg + 2 * KVDIM);
#define MC5_QKVG(QT) matvec_qkvg_homo_kernel<QT, 4><<<grid, 128, 0, s>>>( \
    dl.attn_q.ptr, dl.attn_k.ptr, dl.attn_v.ptr, dl.attn_gate.ptr, \
    QDIM, KVDIM, g_qg, N, hip_->d_xn, hip_->d_q, hip_->d_k_tmp, hip_->d_v_tmp, hip_->d_gate)
                MC5_SWITCH_QT(dl.attn_q.type, MC5_QKVG);
#undef MC5_QKVG
            } else if (dl.attn_q.type == dl.attn_gate.type && dl.attn_q.type == dl.attn_k.type) {
                const int g_qg = (QDIM + 3) / 4;
                const unsigned grid = static_cast<unsigned>(g_qg + KVDIM);
#define MC5_QGK(QT) matvec_qgk_homo_kernel<QT, 4><<<grid, 128, 0, s>>>( \
    dl.attn_q.ptr, dl.attn_k.ptr, dl.attn_gate.ptr, \
    QDIM, KVDIM, g_qg, N, hip_->d_xn, hip_->d_q, hip_->d_k_tmp, hip_->d_gate)
                MC5_SWITCH_QT(dl.attn_q.type, MC5_QGK);
#undef MC5_QGK
                launch_matvec(dl.attn_v.ptr, dl.attn_v.type, KVDIM, N, hip_->d_xn, hip_->d_v_tmp, s);
            } else {
                launch_matvec(dl.attn_q.ptr, dl.attn_q.type, QDIM, N, hip_->d_xn, hip_->d_q, s);
                launch_matvec(dl.attn_k.ptr, dl.attn_k.type, KVDIM, N, hip_->d_xn, hip_->d_k_tmp, s);
                launch_matvec(dl.attn_v.ptr, dl.attn_v.type, KVDIM, N, hip_->d_xn, hip_->d_v_tmp, s);
                launch_matvec(dl.attn_gate.ptr, dl.attn_gate.type, QDIM, N, hip_->d_xn, hip_->d_gate, s);
            }

            // 3. Fused RoPE (Q + K) & FP16 KV cache store
            __half* d_kpos = hip_->k_cache[l] + static_cast<size_t>(pos) * KVDIM;
            __half* d_vpos = hip_->v_cache[l] + static_cast<size_t>(pos) * KVDIM;
            rope_qk_fp16_kv_kernel<<<H + HKV, rope_threads, 0, s>>>(
                hip_->d_q, hip_->d_k_tmp, hip_->d_v_tmp, d_kpos, d_vpos,
                hip_->d_rope_inv_freq, H, HKV, HD, cfg.n_rot, pos);

            // 4. Online-softmax GQA + attention gate
            gqa_gated_attn_fp16_kernel<<<H, 32, 0, s>>>(
                hip_->d_q, hip_->k_cache[l], hip_->v_cache[l], hip_->d_gate,
                H, HKV, HD, pos, attn_scale, hip_->d_attn_out);

            // 5. Attention output projection + fused residual add & pre-FFN RMSNorm
            launch_matvec(dl.attn_output.ptr, dl.attn_output.type, N, QDIM, hip_->d_attn_out, hip_->d_proj, s);
            residual_rmsnorm_kernel<<<1, 256, 0, s>>>(hip_->d_x, hip_->d_proj, dl.ffn_norm, N, cfg.rms_eps, hip_->d_xn);

            if (dl.is_dense) {
                const int FF = cfg.n_ff_dense;
                if (dl.ffn_gate.type == dl.ffn_up.type) {
#define MC5_SWIGLU_D(QT) launch_matvec_swiglu_typed<QT>(dl.ffn_gate.ptr, dl.ffn_up.ptr, FF, N, hip_->d_xn, hip_->d_ffn_g, s)
                    MC5_SWITCH_QT(dl.ffn_gate.type, MC5_SWIGLU_D);
#undef MC5_SWIGLU_D
                } else {
                    launch_matvec(dl.ffn_gate.ptr, dl.ffn_gate.type, FF, N, hip_->d_xn, hip_->d_ffn_g, s);
                    launch_matvec(dl.ffn_up.ptr, dl.ffn_up.type, FF, N, hip_->d_xn, hip_->d_ffn_u, s);
                    swiglu_mul_kernel<<<(FF + 255) / 256, 256, 0, s>>>(hip_->d_ffn_g, hip_->d_ffn_u, FF);
                }
                launch_matvec(dl.ffn_down.ptr, dl.ffn_down.type, N, FF, hip_->d_ffn_g, hip_->d_ffn_tmp, s);
                add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_ffn_tmp, 1.0f, N);
            } else {
                // 6. GPU-side router (0 host syncs for full-VRAM layers!)
                router_gemv_kernel<<<(cfg.n_expert + 3) / 4, 128, 0, s>>>(
                    dl.router_weight, hip_->d_xn, cfg.n_expert, N, hip_->d_router_logits);
                minicpm5_router_topk_kernel<<<1, 32, 0, s>>>(
                    hip_->d_router_logits, dl.router_bias, cfg.n_expert, cfg.top_k,
                    cfg.expert_weights_scale, cfg.expert_weights_norm,
                    hip_->d_top_ids, hip_->d_top_w);

                if (!dl.all_experts_on_gpu) {
                    // Kick off async D2H of xn + router decisions, then record event BEFORE launching GPU experts
                    // so CPU cold experts run in parallel with GPU hot experts + shared expert!
                    HIP_CHECK(hipMemcpyAsync(h_xn, hip_->d_xn, N * sizeof(float), hipMemcpyDeviceToHost, s));
                    HIP_CHECK(hipMemcpyAsync(h_top_ids, hip_->d_top_ids, cfg.top_k * sizeof(int32_t), hipMemcpyDeviceToHost, s));
                    HIP_CHECK(hipMemcpyAsync(h_top_w, hip_->d_top_w, cfg.top_k * sizeof(float), hipMemcpyDeviceToHost, s));
                    HIP_CHECK(hipEventRecord(hip_->ev_router_done, s));
                }

                // 7. Batched/fused GPU MoE experts (1 launch for all gate+up+SwiGLU, 1 launch for all down)
                const int FF = cfg.n_ff;
                const int FS = cfg.n_ff_shexp;
                if (lw.ffn_gate_exps.type == lw.ffn_up_exps.type) {
                    const dim3 grid_gu(static_cast<unsigned>((FF + 7) / 8), static_cast<unsigned>(cfg.top_k));
#define MC5_MOE_GU(QT) moe_gate_up_swiglu_homo_kernel<QT, 4, 2><<<grid_gu, 128, 0, s>>>( \
    dl.d_exp_gate_ptrs, dl.d_exp_up_ptrs, hip_->d_top_ids, FF, N, hip_->d_xn, hip_->d_moe_mid)
                    MC5_SWITCH_QT(lw.ffn_gate_exps.type, MC5_MOE_GU);
#undef MC5_MOE_GU
                } else {
                    // Mixed gate/up expert quant fallback (rare)
                    const int tk = cfg.top_k;
                    HIP_CHECK(hipMemcpyAsync(h_top_ids, hip_->d_top_ids, tk * sizeof(int32_t), hipMemcpyDeviceToHost, s));
                    HIP_CHECK(hipStreamSynchronize(s));
                    for (int r = 0; r < tk; ++r) {
                        const int e = h_top_ids[r];
                        if (!dl.exp_gate[e] || !dl.exp_up[e]) continue;
                        launch_matvec(dl.exp_gate[e], lw.ffn_gate_exps.type, FF, N, hip_->d_xn, hip_->d_moe_mid + static_cast<size_t>(r) * FF, s);
                        launch_matvec(dl.exp_up[e], lw.ffn_up_exps.type, FF, N, hip_->d_xn, hip_->d_ffn_u, s);
                        swiglu_mul_kernel<<<(FF + 255) / 256, 256, 0, s>>>(hip_->d_moe_mid + static_cast<size_t>(r) * FF, hip_->d_ffn_u, FF);
                    }
                }

                {
                    const dim3 grid_dn(static_cast<unsigned>((N + 7) / 8), static_cast<unsigned>(cfg.top_k));
#define MC5_MOE_DN(QT) moe_down_kernel<QT, 4, 2><<<grid_dn, 128, 0, s>>>( \
    dl.d_exp_down_ptrs, hip_->d_top_ids, N, FF, hip_->d_moe_mid, hip_->d_moe_parts)
                    MC5_SWITCH_QT(lw.ffn_down_exps.type, MC5_MOE_DN);
#undef MC5_MOE_DN
                }

                // 8. Ungated shared expert on GPU (also overlapped with CPU cold experts when hybrid!)
                if (dl.ffn_gate_shexp.type == dl.ffn_up_shexp.type) {
#define MC5_SWIGLU_S(QT) launch_matvec_swiglu_typed<QT>(dl.ffn_gate_shexp.ptr, dl.ffn_up_shexp.ptr, FS, N, hip_->d_xn, hip_->d_ffn_g, s)
                    MC5_SWITCH_QT(dl.ffn_gate_shexp.type, MC5_SWIGLU_S);
#undef MC5_SWIGLU_S
                } else {
                    launch_matvec(dl.ffn_gate_shexp.ptr, dl.ffn_gate_shexp.type, FS, N, hip_->d_xn, hip_->d_ffn_g, s);
                    launch_matvec(dl.ffn_up_shexp.ptr, dl.ffn_up_shexp.type, FS, N, hip_->d_xn, hip_->d_ffn_u, s);
                    swiglu_mul_kernel<<<(FS + 255) / 256, 256, 0, s>>>(hip_->d_ffn_g, hip_->d_ffn_u, FS);
                }
                launch_matvec(dl.ffn_down_shexp.ptr, dl.ffn_down_shexp.type, N, FS, hip_->d_ffn_g, hip_->d_ffn_tmp, s);

                if (dl.all_experts_on_gpu) {
                    moe_combine_add_kernel<false><<<blocks_n, 256, 0, s>>>(
                        hip_->d_x, hip_->d_moe_parts, hip_->d_top_ids, hip_->d_top_w,
                        dl.d_exp_down_ptrs, hip_->d_ffn_tmp, nullptr, N, cfg.top_k);
                } else {
                    // Wait only for router + 8KB D2H while GPU stream continues hot experts + shared expert!
                    HIP_CHECK(hipEventSynchronize(hip_->ev_router_done));
                    int cold_slots[64];
                    int n_cold = 0;
                    for (int r = 0; r < cfg.top_k; ++r) {
                        if (dl.exp_gate[h_top_ids[r]] == nullptr) {
                            cold_slots[n_cold++] = r;
                        }
                    }

                    const float* d_cold_ptr = nullptr;
                    if (n_cold > 0) {
                        const int total_mid = n_cold * FF;
                        const int total_out = n_cold * N;
                        const uint8_t* g_base = lw.ffn_gate_exps.data;
                        const uint8_t* u_base = lw.ffn_up_exps.data;
                        const uint8_t* d_base = lw.ffn_down_exps.data;
                        const size_t g_eb = lw.ffn_gate_exps.expert_bytes;
                        const size_t u_eb = lw.ffn_up_exps.expert_bytes;
                        const size_t d_eb = lw.ffn_down_exps.expert_bytes;
                        const uint32_t g_t = lw.ffn_gate_exps.type;
                        const uint32_t u_t = lw.ffn_up_exps.type;
                        const uint32_t d_t = lw.ffn_down_exps.type;

                        // Row-parallel Phase 1: all cold experts' gate + up + SwiGLU across persistent CPU pool
                        hip_->pool->parallel_for([&](int tid, int nw) {
                            const int chunk = (total_mid + nw - 1) / nw;
                            const int lo = tid * chunk;
                            const int hi = std::min(total_mid, lo + chunk);
                            int cur = lo;
                            while (cur < hi) {
                                const int c = cur / FF;
                                const int r0 = cur - c * FF;
                                const int r1 = std::min(FF, r0 + (hi - cur));
                                const int slot = cold_slots[c];
                                const int e = h_top_ids[slot];
                                matvec_swiglu_range(
                                    g_base + static_cast<size_t>(e) * g_eb, g_t,
                                    u_base + static_cast<size_t>(e) * u_eb, u_t,
                                    r0, r1, N, h_xn, hip_->h_cold_mid[slot].data());
                                cur += (r1 - r0);
                            }
                        });

                        // Row-parallel Phase 2: all cold experts' down projection across persistent CPU pool
                        hip_->pool->parallel_for([&](int tid, int nw) {
                            const int chunk = (total_out + nw - 1) / nw;
                            const int lo = tid * chunk;
                            const int hi = std::min(total_out, lo + chunk);
                            int cur = lo;
                            while (cur < hi) {
                                const int c = cur / N;
                                const int r0 = cur - c * N;
                                const int r1 = std::min(N, r0 + (hi - cur));
                                const int slot = cold_slots[c];
                                const int e = h_top_ids[slot];
                                matvec_range(
                                    d_base + static_cast<size_t>(e) * d_eb, d_t,
                                    r0, r1, FF, hip_->h_cold_mid[slot].data(), hip_->h_cold_out[slot].data());
                                cur += (r1 - r0);
                            }
                        });

                        std::memset(h_cold_acc, 0, static_cast<size_t>(N) * sizeof(float));
                        for (int c = 0; c < n_cold; ++c) {
                            const int slot = cold_slots[c];
                            const float w = h_top_w[slot];
                            const float* src = hip_->h_cold_out[slot].data();
                            for (int i = 0; i < N; ++i) h_cold_acc[i] += w * src[i];
                        }
                        HIP_CHECK(hipMemcpyAsync(hip_->d_cold_tmp, h_cold_acc, N * sizeof(float), hipMemcpyHostToDevice, s));
                        d_cold_ptr = hip_->d_cold_tmp;
                    }

                    moe_combine_add_kernel<true><<<blocks_n, 256, 0, s>>>(
                        hip_->d_x, hip_->d_moe_parts, hip_->d_top_ids, hip_->d_top_w,
                        dl.d_exp_down_ptrs, hip_->d_ffn_tmp, d_cold_ptr, N, cfg.top_k);
                }
            }

            if (limiter_.enabled() && ((l % 7 == 6) || (l == cfg.n_layers - 1))) {
                HIP_CHECK(hipStreamSynchronize(s));
                (void)limiter_.end_slice();
            }
        }

        rms_norm_kernel<<<1, 256, 0, s>>>(hip_->d_x, hip_->output_norm, N, cfg.rms_eps, hip_->d_xn);
        launch_matvec(hip_->output_weight.ptr, hip_->output_weight.type, cfg.n_vocab, N, hip_->d_xn, hip_->d_logits, s);
        logits.resize(cfg.n_vocab);
        HIP_CHECK(hipMemcpyAsync(hip_->h_logits_pinned, hip_->d_logits, cfg.n_vocab * sizeof(float), hipMemcpyDeviceToHost, s));
        HIP_CHECK(hipStreamSynchronize(s));
        std::memcpy(logits.data(), hip_->h_logits_pinned, cfg.n_vocab * sizeof(float));
        return true;
    }
#endif

    forward_token_cpu(*model_, token_id, pos, cpu_kv_, logits);
    return true;
}

}  // namespace strata::mc5
