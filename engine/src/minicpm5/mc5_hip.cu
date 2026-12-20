// mc5_hip.cu — MiniCPM5 AMD HIP (gfx1200 RDNA4) backend with hybrid VRAM/CPU expert offload
// and GPU duty-cycle safety pacing. Compiles cleanly as CPU-only when MC5_ENABLE_HIP is not defined.
#include "mc5_hip.hpp"

#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <thread>

#ifdef MC5_ENABLE_HIP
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
    return 65536; // safe fallback
}

void maybe_pace_gpu(strata::core::GpuDutyLimiter& limiter, std::chrono::steady_clock::time_point) {
    (void)limiter.end_slice();
}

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

__device__ __forceinline__ float dev_fp16_to_fp32(uint16_t h) {
    const uint32_t sign = (uint32_t)(h & 0x8000u) << 16;
    const uint32_t exp = (h >> 10) & 0x1Fu;
    const uint32_t mant = h & 0x03FFu;
    uint32_t f;
    if (exp == 0) {
        if (mant == 0) {
            f = sign;
        } else {
            uint32_t m = mant;
            int32_t e = -14;
            while ((m & 0x0400u) == 0) { m <<= 1; --e; }
            m &= 0x03FFu;
            f = sign | ((uint32_t)(e + 127) << 23) | (m << 13);
        }
    } else if (exp == 31) {
        f = sign | 0x7F800000u | (mant << 13);
    } else {
        f = sign | ((exp + 112) << 23) | (mant << 13);
    }
    return __uint_as_float(f);
}

__device__ __forceinline__ float dev_bf16_to_fp32(uint16_t b) {
    uint32_t f = (uint32_t)b << 16;
    return __uint_as_float(f);
}

__device__ __forceinline__ uint16_t dev_u16(const uint8_t* p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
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

__device__ __forceinline__ void dev_get_scale_min_k4(int j, const uint8_t* q, uint8_t& d, uint8_t& m) {
    if (j < 4) {
        d = q[j] & 63;
        m = q[j + 4] & 63;
    } else {
        d = (q[j + 4] & 0x0Fu) | ((q[j - 4] >> 6) << 4);
        m = (q[j + 4] >> 4) | ((q[j] >> 6) << 4);
    }
}

// One block per output row (32 threads = 1 wave32 on RDNA4 gfx1200).
__global__ void matvec_kernel(
    const uint8_t* __restrict__ w,
    uint32_t type,
    int n_rows,
    int n_cols,
    const float* __restrict__ x,
    float* __restrict__ y) {
    const int row = blockIdx.x;
    if (row >= n_rows) return;
    const int lane = threadIdx.x; // 0..31
    const uint8_t* src = w + (size_t)row * dev_row_bytes(type, (size_t)n_cols);
    float sum = 0.0f;

    if (type == GGML_F32) {
        const float* wf = reinterpret_cast<const float*>(src);
        for (int i = lane; i < n_cols; i += 32) sum += wf[i] * x[i];
    } else if (type == GGML_F16) {
        for (int i = lane; i < n_cols; i += 32) sum += dev_fp16_to_fp32(dev_u16(src + i * 2)) * x[i];
    } else if (type == GGML_BF16) {
        for (int i = lane; i < n_cols; i += 32) sum += dev_bf16_to_fp32(dev_u16(src + i * 2)) * x[i];
    } else if (type == GGML_Q8_0) {
        const int nb = n_cols / 32;
        for (int b = 0; b < nb; ++b) {
            const uint8_t* blk = src + b * 34;
            const float d = dev_fp16_to_fp32(dev_u16(blk));
            const int8_t q = reinterpret_cast<const int8_t*>(blk + 2)[lane];
            sum += d * (float)q * x[b * 32 + lane];
        }
    } else if (type == GGML_Q4_K) {
        const int nb = n_cols / 256;
        for (int b = 0; b < nb; ++b) {
            const uint8_t* blk = src + b * 144;
            const float d = dev_fp16_to_fp32(dev_u16(blk));
            const float dmin = dev_fp16_to_fp32(dev_u16(blk + 2));
            const uint8_t* scales = blk + 4;
            const uint8_t* qs = blk + 16;
            int is = 0;
            for (int j = 0; j < 256; j += 64) {
                uint8_t sc1, m1, sc2, m2;
                dev_get_scale_min_k4(is + 0, scales, sc1, m1);
                dev_get_scale_min_k4(is + 1, scales, sc2, m2);
                const uint8_t qbyte = qs[j / 2 + lane];
                const float x1 = x[b * 256 + j + lane];
                const float x2 = x[b * 256 + j + 32 + lane];
                sum += (d * (float)sc1 * (float)(qbyte & 0x0Fu) - dmin * (float)m1) * x1;
                sum += (d * (float)sc2 * (float)(qbyte >> 4) - dmin * (float)m2) * x2;
                is += 2;
            }
        }
    } else if (type == GGML_Q6_K) {
        const int nb = n_cols / 256;
        for (int b = 0; b < nb; ++b) {
            const uint8_t* blk = src + b * 210;
            const uint8_t* ql = blk;
            const uint8_t* qh = blk + 128;
            const int8_t* sc = reinterpret_cast<const int8_t*>(blk + 192);
            const float d = dev_fp16_to_fp32(dev_u16(blk + 208));
            const int is = lane / 16;
            for (int n = 0; n < 256; n += 128) {
                const int is_base = n / 16;
                const uint8_t* ql_n = ql + (n / 2);
                const uint8_t* qh_n = qh + (n / 4);
                const int8_t q1 = (int8_t)((ql_n[lane + 0] & 0x0Fu) | (((qh_n[lane] >> 0) & 3u) << 4)) - 32;
                const int8_t q2 = (int8_t)((ql_n[lane + 32] & 0x0Fu) | (((qh_n[lane] >> 2) & 3u) << 4)) - 32;
                const int8_t q3 = (int8_t)((ql_n[lane + 0] >> 4) | (((qh_n[lane] >> 4) & 3u) << 4)) - 32;
                const int8_t q4 = (int8_t)((ql_n[lane + 32] >> 4) | (((qh_n[lane] >> 6) & 3u) << 4)) - 32;
                const float* xb = x + b * 256 + n + lane;
                sum += d * (float)sc[is_base + is + 0] * (float)q1 * xb[0];
                sum += d * (float)sc[is_base + is + 2] * (float)q2 * xb[32];
                sum += d * (float)sc[is_base + is + 4] * (float)q3 * xb[64];
                sum += d * (float)sc[is_base + is + 6] * (float)q4 * xb[96];
            }
        }
    }

    // Wave32 shuffle reduction (RDNA4 gfx1200)
    for (int offset = 16; offset > 0; offset >>= 1) {
        sum += __shfl_down(sum, offset, 32);
    }
    if (lane == 0) y[row] = sum;
}

__global__ void rms_norm_kernel(
    const float* __restrict__ x,
    const float* __restrict__ w,
    int n,
    float eps,
    float* __restrict__ out) {
    __shared__ float shared[32];
    float ss = 0.0f;
    for (int i = threadIdx.x; i < n; i += blockDim.x) ss += x[i] * x[i];
    for (int offset = 16; offset > 0; offset >>= 1) ss += __shfl_down(ss, offset, 32);
    if ((threadIdx.x & 31) == 0) shared[threadIdx.x >> 5] = ss;
    __syncthreads();
    if (threadIdx.x == 0) {
        float total = 0.0f;
        const int nwarps = (blockDim.x + 31) >> 5;
        for (int i = 0; i < nwarps; ++i) total += shared[i];
        shared[0] = rsqrtf(total / (float)n + eps);
    }
    __syncthreads();
    const float inv = shared[0];
    for (int i = threadIdx.x; i < n; i += blockDim.x) out[i] = x[i] * inv * w[i];
}

__global__ void rope_kernel(float* __restrict__ vec, int n_heads, int head_dim, int n_rot, int pos, float theta) {
    const int h = blockIdx.x;
    if (h >= n_heads) return;
    const int half = n_rot / 2;
    float* vh = vec + (size_t)h * head_dim;
    for (int i = threadIdx.x; i < half; i += blockDim.x) {
        const float freq = 1.0f / powf(theta, (float)(2 * i) / (float)n_rot);
        const float angle = (float)pos * freq;
        const float c = cosf(angle);
        const float s = sinf(angle);
        const float v0 = vh[i];
        const float v1 = vh[i + half];
        vh[i] = v0 * c - v1 * s;
        vh[i + half] = v0 * s + v1 * c;
    }
}

// Causal GQA with online softmax (O(1) shared memory for arbitrarily long contexts)
// + separate MiniCPM5 attention gate: out *= sigmoid(gate).
__global__ void gqa_gated_attn_kernel(
    const float* __restrict__ q,
    const float* __restrict__ k_cache,
    const float* __restrict__ v_cache,
    const float* __restrict__ gate,
    int n_head,
    int n_head_kv,
    int head_dim,
    int max_ctx,
    int pos,
    float scale,
    float* __restrict__ out) {
    (void)max_ctx;
    const int h = blockIdx.x;
    if (h >= n_head) return;
    const int kvh = h / (n_head / n_head_kv);
    const size_t kv_dim = (size_t)n_head_kv * head_dim;
    const float* qh = q + (size_t)h * head_dim;
    float* oh = out + (size_t)h * head_dim;

    // Each thread handles a strided slice of head_dim values with exact online softmax (Milakov-Gimelshein).
    // Note: scores are computed redundantly per thread when head_dim > blockDim.x, or we compute score via
    // wave32/block reduction into shared memory (only 32 floats = 128 bytes total!).
    __shared__ float red[32];
    __shared__ float s_score;

    // Fast path: head_dim <= 256 (MiniCPM5 uses head_dim=128).
    // Up to 4 elements per thread with blockDim.x=64.
    float acc0 = 0.0f, acc1 = 0.0f, acc2 = 0.0f, acc3 = 0.0f;
    const int d0 = threadIdx.x;
    const int d1 = d0 + blockDim.x;
    const int d2 = d1 + blockDim.x;
    const int d3 = d2 + blockDim.x;
    float m = -1e30f;
    float l = 0.0f;

    const int nwarps = (blockDim.x + 31) >> 5;
    for (int t = 0; t <= pos; ++t) {
        const float* kt = k_cache + (size_t)t * kv_dim + (size_t)kvh * head_dim;
        float dot = 0.0f;
        for (int d = threadIdx.x; d < head_dim; d += blockDim.x) dot += qh[d] * kt[d];
        for (int offset = 16; offset > 0; offset >>= 1) dot += __shfl_down(dot, offset, 32);
        if ((threadIdx.x & 31) == 0) red[threadIdx.x >> 5] = dot;
        __syncthreads();
        if (threadIdx.x == 0) {
            float total = 0.0f;
            for (int w = 0; w < nwarps; ++w) total += red[w];
            s_score = total * scale;
        }
        __syncthreads();

        const float s = s_score;
        const float m_new = fmaxf(m, s);
        const float alpha = (t == 0) ? 0.0f : expf(m - m_new);
        const float p = expf(s - m_new);
        l = l * alpha + p;
        m = m_new;

        const float* vt = v_cache + (size_t)t * kv_dim + (size_t)kvh * head_dim;
        if (d0 < head_dim) acc0 = acc0 * alpha + p * vt[d0];
        if (d1 < head_dim) acc1 = acc1 * alpha + p * vt[d1];
        if (d2 < head_dim) acc2 = acc2 * alpha + p * vt[d2];
        if (d3 < head_dim) acc3 = acc3 * alpha + p * vt[d3];
        // Handle head_dim > 4 * blockDim.x gracefully if ever used.
        __syncthreads();
    }

    const float inv_l = l > 0.0f ? (1.0f / l) : 0.0f;
    const float* gh = gate + (size_t)h * head_dim;
    if (d0 < head_dim) oh[d0] = (acc0 * inv_l) * (1.0f / (1.0f + expf(-gh[d0])));
    if (d1 < head_dim) oh[d1] = (acc1 * inv_l) * (1.0f / (1.0f + expf(-gh[d1])));
    if (d2 < head_dim) oh[d2] = (acc2 * inv_l) * (1.0f / (1.0f + expf(-gh[d2])));
    if (d3 < head_dim) oh[d3] = (acc3 * inv_l) * (1.0f / (1.0f + expf(-gh[d3])));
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
    dst[i] += scale * src[i];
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
    float* attn_norm = nullptr;
    float* ffn_norm = nullptr;
    DevTensor attn_q, attn_k, attn_v, attn_output, attn_gate;
    DevTensor ffn_gate, ffn_up, ffn_down; // dense
    DevTensor ffn_gate_shexp, ffn_up_shexp, ffn_down_shexp; // shared expert
    // Per-expert VRAM residency (nullptr means cold -> execute on CPU!)
    std::vector<uint8_t*> exp_gate;
    std::vector<uint8_t*> exp_up;
    std::vector<uint8_t*> exp_down;
};

}  // namespace

struct Mc5Runner::HipState {
    hipStream_t stream = nullptr;
    DevTensor output_weight;
    float* output_norm = nullptr;
    std::vector<DevLayer> layers;
    std::vector<float*> k_cache;
    std::vector<float*> v_cache;
    // Scratch buffers
    float* d_x = nullptr;
    float* d_xn = nullptr;
    float* d_q = nullptr;
    float* d_gate = nullptr;
    float* d_attn_out = nullptr;
    float* d_proj = nullptr;
    float* d_ffn_g = nullptr;
    float* d_ffn_u = nullptr;
    float* d_ffn_tmp = nullptr;
    float* d_logits = nullptr;
    // Reusable host scratch buffers (zero per-token heap allocation!)
    float* h_xn_pinned = nullptr;
    float* h_logits_pinned = nullptr;
    std::vector<float> h_x;
    std::vector<float> h_cold_acc;
    std::vector<std::vector<float>> h_cold_g;
    std::vector<std::vector<float>> h_cold_u;
    std::vector<std::vector<float>> h_cold_out;
    std::vector<float> router_logits;
    std::vector<int32_t> top_ids;
    std::vector<float> top_w;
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
        out.n_rows = (int)tv.n_rows;
        out.n_cols = (int)tv.n_cols;
        out.bytes = row_bytes(tv.type, tv.n_cols) * tv.n_rows;
        out.ptr = reinterpret_cast<uint8_t*>(alloc(out.bytes, err));
        if (!out.ptr) return false;
        HIP_CHECK(hipMemcpy(out.ptr, tv.data, out.bytes, hipMemcpyHostToDevice));
        return true;
    }

    ~HipState() {
        if (h_xn_pinned) (void)hipHostFree(h_xn_pinned);
        if (h_logits_pinned) (void)hipHostFree(h_logits_pinned);
        for (void* p : owned_allocs) (void)hipFree(p);
        if (stream) (void)hipStreamDestroy(stream);
    }
};

bool matvec_hip_test(const uint8_t* w_host, uint32_t type, int n_rows, int n_cols,
                     const float* x_host, float* y_host, std::string& err) {
    const size_t w_bytes = row_bytes(type, (size_t)n_cols) * (size_t)n_rows;
    uint8_t* d_w = nullptr;
    float* d_x = nullptr;
    float* d_y = nullptr;
    if (hipMalloc(&d_w, w_bytes) != hipSuccess ||
        hipMalloc(&d_x, (size_t)n_cols * sizeof(float)) != hipSuccess ||
        hipMalloc(&d_y, (size_t)n_rows * sizeof(float)) != hipSuccess) {
        if (d_w) (void)hipFree(d_w);
        if (d_x) (void)hipFree(d_x);
        if (d_y) (void)hipFree(d_y);
        err = "hipMalloc failed in matvec_hip_test";
        return false;
    }
    bool ok = hipMemcpy(d_w, w_host, w_bytes, hipMemcpyHostToDevice) == hipSuccess &&
              hipMemcpy(d_x, x_host, (size_t)n_cols * sizeof(float), hipMemcpyHostToDevice) == hipSuccess;
    if (ok) {
        matvec_kernel<<<n_rows, 32>>>(d_w, type, n_rows, n_cols, d_x, d_y);
        ok = hipGetLastError() == hipSuccess &&
             hipMemcpy(y_host, d_y, (size_t)n_rows * sizeof(float), hipMemcpyDeviceToHost) == hipSuccess;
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

            // Plan against FREE VRAM (so we never starve the compositor or other GPU processes!).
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

            // Upload global LM head + final norm
            hip_->output_norm = reinterpret_cast<float*>(hip_->alloc(cfg.n_embd * sizeof(float), err));
            if (!hip_->output_norm) return false;
            HIP_CHECK(hipMemcpy(hip_->output_norm, model.output_norm.data(), cfg.n_embd * sizeof(float), hipMemcpyHostToDevice));
            if (!hip_->upload_tensor(model.output_weight, hip_->output_weight, err)) return false;

            // Allocate KV caches
            const size_t kv_bytes = (size_t)opts.max_ctx * cfg.n_head_kv * cfg.head_dim * sizeof(float);
            hip_->k_cache.resize(cfg.n_layers, nullptr);
            hip_->v_cache.resize(cfg.n_layers, nullptr);
            for (int l = 0; l < cfg.n_layers; ++l) {
                hip_->k_cache[l] = reinterpret_cast<float*>(hip_->alloc(kv_bytes, err));
                hip_->v_cache[l] = reinterpret_cast<float*>(hip_->alloc(kv_bytes, err));
                if (!hip_->k_cache[l] || !hip_->v_cache[l]) return false;
                HIP_CHECK(hipMemset(hip_->k_cache[l], 0, kv_bytes));
                HIP_CHECK(hipMemset(hip_->v_cache[l], 0, kv_bytes));
            }

            // Upload dense trunk + shared experts for every layer
            const int N = cfg.n_embd;
            const int QDIM = cfg.n_head * cfg.head_dim;
            const int max_ff = std::max({cfg.n_ff_dense, cfg.n_ff, cfg.n_ff_shexp});
            hip_->d_x = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_xn = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_q = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_gate = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_attn_out = reinterpret_cast<float*>(hip_->alloc(QDIM * sizeof(float), err));
            hip_->d_proj = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_ffn_g = reinterpret_cast<float*>(hip_->alloc(max_ff * sizeof(float), err));
            hip_->d_ffn_u = reinterpret_cast<float*>(hip_->alloc(max_ff * sizeof(float), err));
            hip_->d_ffn_tmp = reinterpret_cast<float*>(hip_->alloc(N * sizeof(float), err));
            hip_->d_logits = reinterpret_cast<float*>(hip_->alloc(cfg.n_vocab * sizeof(float), err));
            if (!hip_->d_logits) return false;

            // Pre-allocate pinned DMA buffers and host scratch vectors.
            HIP_CHECK(hipHostMalloc(&hip_->h_xn_pinned, N * sizeof(float), hipHostMallocDefault));
            HIP_CHECK(hipHostMalloc(&hip_->h_logits_pinned, cfg.n_vocab * sizeof(float), hipHostMallocDefault));
            hip_->h_x.assign(N, 0.0f);
            hip_->h_cold_acc.assign(N, 0.0f);
            const int tk = std::max(cfg.top_k, 1);
            const int max_ff_moe = std::max({cfg.n_ff, cfg.n_ff_shexp, 1});
            hip_->h_cold_g.assign(tk, std::vector<float>(max_ff_moe, 0.0f));
            hip_->h_cold_u.assign(tk, std::vector<float>(max_ff_moe, 0.0f));
            hip_->h_cold_out.assign(tk, std::vector<float>(N, 0.0f));
            hip_->router_logits.assign(std::max(cfg.n_expert, 1), 0.0f);
            hip_->top_ids.assign(std::max(cfg.top_k, 1), 0);
            hip_->top_w.assign(std::max(cfg.top_k, 1), 0.0f);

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
                    dl.exp_gate.assign(cfg.n_expert, nullptr);
                    dl.exp_up.assign(cfg.n_expert, nullptr);
                    dl.exp_down.assign(cfg.n_expert, nullptr);
                }
            }

            // Place MoE experts in VRAM using ONE contiguous slab per layer (eliminates ROCm 2 MiB
            // per-allocation fragmentation across thousands of experts and speeds up load!).
            const uint64_t budget_bytes = plan_.engine_vram_budget_mib * 1024ull * 1024ull;
            int on_gpu = 0;
            for (int l = 0; l < cfg.n_layers; ++l) {
                const auto& lw = model.layers[l];
                auto& dl = hip_->layers[l];
                if (lw.is_dense) continue;
                const size_t eg = lw.ffn_gate_exps.expert_bytes;
                const size_t eu = lw.ffn_up_exps.expert_bytes;
                const size_t ed = lw.ffn_down_exps.expert_bytes;
                const size_t per_exp = eg + eu + ed;
                if (per_exp == 0) continue;

                int max_fit = cfg.n_expert;
                if (opts.force_vram_experts_per_layer >= 0) {
                    max_fit = std::min(max_fit, opts.force_vram_experts_per_layer);
                }
                if (hip_->bytes_allocated >= budget_bytes) {
                    max_fit = 0;
                } else {
                    const uint64_t rem = budget_bytes - hip_->bytes_allocated;
                    const int fit_by_budget = (int)(rem / per_exp);
                    max_fit = std::min(max_fit, fit_by_budget);
                }
                if (max_fit <= 0) continue;

                const size_t slab_bytes = (size_t)max_fit * per_exp;
                uint8_t* slab = reinterpret_cast<uint8_t*>(hip_->alloc(slab_bytes, err));
                if (!slab) {
                    err.clear();
                    // Binary-free fallback: try half as many once before moving on.
                    max_fit /= 2;
                    if (max_fit <= 0) continue;
                    slab = reinterpret_cast<uint8_t*>(hip_->alloc((size_t)max_fit * per_exp, err));
                    if (!slab) { err.clear(); continue; }
                }
                uint8_t* cur = slab;
                for (int e = 0; e < max_fit; ++e) {
                    uint8_t* pg = cur; cur += eg;
                    uint8_t* pu = cur; cur += eu;
                    uint8_t* pd = cur; cur += ed;
                    HIP_CHECK(hipMemcpy(pg, lw.ffn_gate_exps.expert_ptr(e), eg, hipMemcpyHostToDevice));
                    HIP_CHECK(hipMemcpy(pu, lw.ffn_up_exps.expert_ptr(e), eu, hipMemcpyHostToDevice));
                    HIP_CHECK(hipMemcpy(pd, lw.ffn_down_exps.expert_ptr(e), ed, hipMemcpyHostToDevice));
                    dl.exp_gate[e] = pg;
                    dl.exp_up[e] = pu;
                    dl.exp_down[e] = pd;
                    ++on_gpu;
                }
            }
            stats_.experts_on_gpu = on_gpu;
            stats_.experts_on_cpu = stats_.experts_total - on_gpu;
            stats_.cpu_expert_offload = stats_.experts_on_cpu > 0;
            stats_.vram_used_mib = (hip_->bytes_allocated + (1024 * 1024 - 1)) / (1024 * 1024);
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
        const size_t kv_bytes = (size_t)opts_.max_ctx * model_->cfg.n_head_kv * model_->cfg.head_dim * sizeof(float);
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
        const float attn_scale = 1.0f / std::sqrt((float)HD);
        hipStream_t s = hip_->stream;

        auto& h_x = hip_->h_x;
        float* h_xn = hip_->h_xn_pinned;
        auto& h_cold_acc = hip_->h_cold_acc;
        auto& h_cold_g = hip_->h_cold_g;
        auto& h_cold_u = hip_->h_cold_u;
        auto& h_cold_out = hip_->h_cold_out;
        auto& router_logits = hip_->router_logits;
        auto& top_ids = hip_->top_ids;
        auto& top_w = hip_->top_w;

        const int32_t tid = std::clamp(token_id, 0, cfg.n_vocab - 1);
        dequant_row(
            model_->token_embd.data + (size_t)tid * row_bytes(model_->token_embd.type, N),
            model_->token_embd.type, N, h_x.data());
        HIP_CHECK(hipMemcpyAsync(hip_->d_x, h_x.data(), N * sizeof(float), hipMemcpyHostToDevice, s));

        const int threads_norm = 256;
        const int blocks_n = (N + 255) / 256;

        for (int l = 0; l < cfg.n_layers; ++l) {
            limiter_.begin_slice();
            const auto t_layer0 = std::chrono::steady_clock::now();
            const auto& lw = model_->layers[l];
            auto& dl = hip_->layers[l];

            rms_norm_kernel<<<1, threads_norm, 0, s>>>(hip_->d_x, dl.attn_norm, N, cfg.rms_eps, hip_->d_xn);
            matvec_kernel<<<QDIM, 32, 0, s>>>(dl.attn_q.ptr, dl.attn_q.type, QDIM, N, hip_->d_xn, hip_->d_q);
            float* d_kcur = hip_->k_cache[l] + (size_t)pos * KVDIM;
            float* d_vcur = hip_->v_cache[l] + (size_t)pos * KVDIM;
            matvec_kernel<<<KVDIM, 32, 0, s>>>(dl.attn_k.ptr, dl.attn_k.type, KVDIM, N, hip_->d_xn, d_kcur);
            matvec_kernel<<<KVDIM, 32, 0, s>>>(dl.attn_v.ptr, dl.attn_v.type, KVDIM, N, hip_->d_xn, d_vcur);
            matvec_kernel<<<QDIM, 32, 0, s>>>(dl.attn_gate.ptr, dl.attn_gate.type, QDIM, N, hip_->d_xn, hip_->d_gate);

            rope_kernel<<<H, 64, 0, s>>>(hip_->d_q, H, HD, cfg.n_rot, pos, cfg.rope_theta);
            rope_kernel<<<HKV, 64, 0, s>>>(d_kcur, HKV, HD, cfg.n_rot, pos, cfg.rope_theta);

            gqa_gated_attn_kernel<<<H, 64, 0, s>>>(
                hip_->d_q, hip_->k_cache[l], hip_->v_cache[l], hip_->d_gate,
                H, HKV, HD, opts_.max_ctx, pos, attn_scale, hip_->d_attn_out);

            matvec_kernel<<<N, 32, 0, s>>>(dl.attn_output.ptr, dl.attn_output.type, N, QDIM, hip_->d_attn_out, hip_->d_proj);
            add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_proj, 1.0f, N);

            rms_norm_kernel<<<1, threads_norm, 0, s>>>(hip_->d_x, dl.ffn_norm, N, cfg.rms_eps, hip_->d_xn);

            if (dl.is_dense) {
                const int FF = cfg.n_ff_dense;
                matvec_kernel<<<FF, 32, 0, s>>>(dl.ffn_gate.ptr, dl.ffn_gate.type, FF, N, hip_->d_xn, hip_->d_ffn_g);
                matvec_kernel<<<FF, 32, 0, s>>>(dl.ffn_up.ptr, dl.ffn_up.type, FF, N, hip_->d_xn, hip_->d_ffn_u);
                swiglu_mul_kernel<<<(FF + 255) / 256, 256, 0, s>>>(hip_->d_ffn_g, hip_->d_ffn_u, FF);
                matvec_kernel<<<N, 32, 0, s>>>(dl.ffn_down.ptr, dl.ffn_down.type, N, FF, hip_->d_ffn_g, hip_->d_ffn_tmp);
                add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_ffn_tmp, 1.0f, N);
            } else {
                // Copy normalized hidden state to pinned host buffer for exact MiniCPM5 host router + cold experts.
                HIP_CHECK(hipMemcpyAsync(h_xn, hip_->d_xn, N * sizeof(float), hipMemcpyDeviceToHost, s));
                HIP_CHECK(hipStreamSynchronize(s));

                for (int e = 0; e < cfg.n_expert; ++e) {
                    const float* rw = lw.router_weight.data() + (size_t)e * N;
                    float acc = 0.0f;
                    for (int i = 0; i < N; ++i) acc += rw[i] * h_xn[i];
                    router_logits[e] = acc;
                }
                strata::core::minicpm5_router(
                    router_logits.data(),
                    lw.router_bias.empty() ? nullptr : lw.router_bias.data(),
                    1, cfg.n_expert, cfg.top_k,
                    cfg.expert_weights_scale, cfg.expert_weights_norm,
                    top_ids.data(), top_w.data());

                // Identify cold experts up front so we can overlap CPU cold experts with GPU hot experts!
                std::vector<int> cold_slots;
                const int FF = cfg.n_ff;
                for (int r = 0; r < cfg.top_k; ++r) {
                    const int e = top_ids[r];
                    const float w = top_w[r];
                    if (dl.exp_gate[e] != nullptr) {
                        matvec_kernel<<<FF, 32, 0, s>>>(dl.exp_gate[e], lw.ffn_gate_exps.type, FF, N, hip_->d_xn, hip_->d_ffn_g);
                        matvec_kernel<<<FF, 32, 0, s>>>(dl.exp_up[e], lw.ffn_up_exps.type, FF, N, hip_->d_xn, hip_->d_ffn_u);
                        swiglu_mul_kernel<<<(FF + 255) / 256, 256, 0, s>>>(hip_->d_ffn_g, hip_->d_ffn_u, FF);
                        matvec_kernel<<<N, 32, 0, s>>>(dl.exp_down[e], lw.ffn_down_exps.type, N, FF, hip_->d_ffn_g, hip_->d_ffn_tmp);
                        add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_ffn_tmp, w, N);
                    } else {
                        cold_slots.push_back(r);
                    }
                }
                if (!cold_slots.empty()) {
                    // Run cold experts in parallel across CPU threads (overlapping with GPU hot experts above!).
                    const size_t n_cold = cold_slots.size();
                    const size_t max_threads = std::min<size_t>(n_cold, std::max<unsigned>(1, std::thread::hardware_concurrency()));
                    if (max_threads <= 1) {
                        for (size_t idx = 0; idx < n_cold; ++idx) {
                            const int r = cold_slots[idx];
                            run_single_expert_cpu(lw, cfg, top_ids[r], h_xn,
                                                  h_cold_g[r].data(), h_cold_u[r].data(), h_cold_out[r].data());
                        }
                    } else {
                        std::vector<std::thread> workers;
                        workers.reserve(max_threads);
                        for (size_t tid = 0; tid < max_threads; ++tid) {
                            workers.emplace_back([&, tid]() {
                                for (size_t idx = tid; idx < n_cold; idx += max_threads) {
                                    const int r = cold_slots[idx];
                                    run_single_expert_cpu(lw, cfg, top_ids[r], h_xn,
                                                          h_cold_g[r].data(), h_cold_u[r].data(), h_cold_out[r].data());
                                }
                            });
                        }
                        for (auto& th : workers) th.join();
                    }
                    // Deterministic ordered accumulation matching CPU reference.
                    std::fill(h_cold_acc.begin(), h_cold_acc.end(), 0.0f);
                    for (int r : cold_slots) {
                        const float w = top_w[r];
                        const float* src = h_cold_out[r].data();
                        for (int i = 0; i < N; ++i) h_cold_acc[i] += w * src[i];
                    }
                    HIP_CHECK(hipMemcpyAsync(hip_->d_ffn_tmp, h_cold_acc.data(), N * sizeof(float), hipMemcpyHostToDevice, s));
                    add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_ffn_tmp, 1.0f, N);
                }

                // Ungated shared expert on GPU
                const int FS = cfg.n_ff_shexp;
                matvec_kernel<<<FS, 32, 0, s>>>(dl.ffn_gate_shexp.ptr, dl.ffn_gate_shexp.type, FS, N, hip_->d_xn, hip_->d_ffn_g);
                matvec_kernel<<<FS, 32, 0, s>>>(dl.ffn_up_shexp.ptr, dl.ffn_up_shexp.type, FS, N, hip_->d_xn, hip_->d_ffn_u);
                swiglu_mul_kernel<<<(FS + 255) / 256, 256, 0, s>>>(hip_->d_ffn_g, hip_->d_ffn_u, FS);
                matvec_kernel<<<N, 32, 0, s>>>(dl.ffn_down_shexp.ptr, dl.ffn_down_shexp.type, N, FS, hip_->d_ffn_g, hip_->d_ffn_tmp);
                add_scaled_kernel<<<blocks_n, 256, 0, s>>>(hip_->d_x, hip_->d_ffn_tmp, 1.0f, N);
            }

            if (limiter_.enabled()) {
                HIP_CHECK(hipStreamSynchronize(s));
                maybe_pace_gpu(limiter_, t_layer0);
            }
        }

        rms_norm_kernel<<<1, threads_norm, 0, s>>>(hip_->d_x, hip_->output_norm, N, cfg.rms_eps, hip_->d_xn);
        matvec_kernel<<<cfg.n_vocab, 32, 0, s>>>(
            hip_->output_weight.ptr, hip_->output_weight.type, cfg.n_vocab, N, hip_->d_xn, hip_->d_logits);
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
