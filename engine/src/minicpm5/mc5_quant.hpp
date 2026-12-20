// mc5_quant.hpp — Minimal GGML-compatible dequantizers & dot products for MiniCPM5.
// Supports the v1 minimum set: F32, F16, BF16, Q8_0, Q4_K, Q6_K (covering Q4_K_M GGUFs).
#pragma once

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>

namespace strata::mc5 {

// GGML tensor type IDs
enum GgmlType : uint32_t {
    GGML_F32 = 0,
    GGML_F16 = 1,
    GGML_Q8_0 = 8,
    GGML_Q4_K = 12,
    GGML_Q6_K = 14,
    GGML_BF16 = 30,
};

inline bool is_supported_type(uint32_t t) noexcept {
    return t == GGML_F32 || t == GGML_F16 || t == GGML_BF16 ||
           t == GGML_Q8_0 || t == GGML_Q4_K || t == GGML_Q6_K;
}

inline const char* type_name(uint32_t t) noexcept {
    switch (t) {
        case GGML_F32: return "F32";
        case GGML_F16: return "F16";
        case GGML_BF16: return "BF16";
        case GGML_Q8_0: return "Q8_0";
        case GGML_Q4_K: return "Q4_K";
        case GGML_Q6_K: return "Q6_K";
        default: return "UNKNOWN";
    }
}

inline size_t row_bytes(uint32_t t, size_t n_cols) noexcept {
    switch (t) {
        case GGML_F32: return n_cols * 4;
        case GGML_F16: return n_cols * 2;
        case GGML_BF16: return n_cols * 2;
        case GGML_Q8_0: return (n_cols / 32) * 34;   // 2B f16 d + 32B int8
        case GGML_Q4_K: return (n_cols / 256) * 144; // 4B (d,dmin) + 12B scales + 128B qs
        case GGML_Q6_K: return (n_cols / 256) * 210; // 128B ql + 64B qh + 16B scales + 2B f16 d
        default: return 0;
    }
}

// IEEE-754 half <-> float (portable, zero deps)
inline float fp16_to_fp32(uint16_t h) noexcept {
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
    float out;
    std::memcpy(&out, &f, 4);
    return out;
}

inline uint16_t fp32_to_fp16(float x) noexcept {
    uint32_t f;
    std::memcpy(&f, &x, 4);
    const uint32_t sign = (f >> 16) & 0x8000u;
    int32_t exp = (int32_t)((f >> 23) & 0xFFu) - 127 + 15;
    uint32_t mant = f & 0x007FFFFFu;
    if (exp <= 0) {
        if (exp < -10) return (uint16_t)sign;
        mant = (mant | 0x00800000u) >> (1 - exp);
        return (uint16_t)(sign | ((mant + 0x1000u) >> 13));
    }
    if (exp >= 31) return (uint16_t)(sign | 0x7C00u);
    return (uint16_t)(sign | ((uint32_t)exp << 10) | ((mant + 0x1000u) >> 13));
}

inline float bf16_to_fp32(uint16_t b) noexcept {
    const uint32_t f = (uint32_t)b << 16;
    float out;
    std::memcpy(&out, &f, 4);
    return out;
}

inline uint16_t fp32_to_bf16(float x) noexcept {
    uint32_t f;
    std::memcpy(&f, &x, 4);
    const uint32_t rounding = 0x7FFFu + ((f >> 16) & 1u);
    return (uint16_t)((f + rounding) >> 16);
}

inline uint16_t read_u16(const uint8_t* p) noexcept {
    uint16_t v;
    std::memcpy(&v, p, 2);
    return v;
}

inline void get_scale_min_k4(int j, const uint8_t* q, uint8_t& d, uint8_t& m) noexcept {
    if (j < 4) {
        d = q[j] & 63;
        m = q[j + 4] & 63;
    } else {
        d = (q[j + 4] & 0x0Fu) | ((q[j - 4] >> 6) << 4);
        m = (q[j + 4] >> 4) | ((q[j] >> 6) << 4);
    }
}

/// Dequantize a single row of `n_cols` elements into `dst` (float[n_cols]).
inline bool dequant_row(const uint8_t* src, uint32_t type, size_t n_cols, float* dst) noexcept {
    switch (type) {
        case GGML_F32:
            std::memcpy(dst, src, n_cols * 4);
            return true;
        case GGML_F16:
            for (size_t i = 0; i < n_cols; ++i)
                dst[i] = fp16_to_fp32(read_u16(src + i * 2));
            return true;
        case GGML_BF16:
            for (size_t i = 0; i < n_cols; ++i)
                dst[i] = bf16_to_fp32(read_u16(src + i * 2));
            return true;
        case GGML_Q8_0: {
            if (n_cols % 32 != 0) return false;
            const size_t nb = n_cols / 32;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 34;
                const float d = fp16_to_fp32(read_u16(blk));
                const int8_t* qs = reinterpret_cast<const int8_t*>(blk + 2);
                for (int i = 0; i < 32; ++i)
                    dst[b * 32 + i] = d * (float)qs[i];
            }
            return true;
        }
        case GGML_Q4_K: {
            if (n_cols % 256 != 0) return false;
            const size_t nb = n_cols / 256;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 144;
                const float d = fp16_to_fp32(read_u16(blk));
                const float dmin = fp16_to_fp32(read_u16(blk + 2));
                const uint8_t* scales = blk + 4;
                const uint8_t* qs = blk + 16;
                float* y = dst + b * 256;
                int is = 0;
                for (int j = 0; j < 256; j += 64) {
                    uint8_t sc, m;
                    get_scale_min_k4(is + 0, scales, sc, m);
                    const float d1 = d * (float)sc;
                    const float m1 = dmin * (float)m;
                    get_scale_min_k4(is + 1, scales, sc, m);
                    const float d2 = d * (float)sc;
                    const float m2 = dmin * (float)m;
                    const uint8_t* q = qs + (j / 2);
                    for (int l = 0; l < 32; ++l) y[j + l] = d1 * (float)(q[l] & 0x0Fu) - m1;
                    for (int l = 0; l < 32; ++l) y[j + 32 + l] = d2 * (float)(q[l] >> 4) - m2;
                    is += 2;
                }
            }
            return true;
        }
        case GGML_Q6_K: {
            if (n_cols % 256 != 0) return false;
            const size_t nb = n_cols / 256;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 210;
                const uint8_t* ql = blk;
                const uint8_t* qh = blk + 128;
                const int8_t* sc = reinterpret_cast<const int8_t*>(blk + 192);
                const float d = fp16_to_fp32(read_u16(blk + 208));
                float* y = dst + b * 256;
                for (int n = 0; n < 256; n += 128) {
                    const int is_base = n / 16;
                    const uint8_t* ql_n = ql + (n / 2);
                    const uint8_t* qh_n = qh + (n / 4);
                    for (int l = 0; l < 32; ++l) {
                        const int is = l / 16;
                        const int8_t q1 = (int8_t)((ql_n[l + 0] & 0x0Fu) | (((qh_n[l] >> 0) & 3u) << 4)) - 32;
                        const int8_t q2 = (int8_t)((ql_n[l + 32] & 0x0Fu) | (((qh_n[l] >> 2) & 3u) << 4)) - 32;
                        const int8_t q3 = (int8_t)((ql_n[l + 0] >> 4) | (((qh_n[l] >> 4) & 3u) << 4)) - 32;
                        const int8_t q4 = (int8_t)((ql_n[l + 32] >> 4) | (((qh_n[l] >> 6) & 3u) << 4)) - 32;
                        y[n + l + 0] = d * (float)sc[is_base + is + 0] * (float)q1;
                        y[n + l + 32] = d * (float)sc[is_base + is + 2] * (float)q2;
                        y[n + l + 64] = d * (float)sc[is_base + is + 4] * (float)q3;
                        y[n + l + 96] = d * (float)sc[is_base + is + 6] * (float)q4;
                    }
                }
            }
            return true;
        }
        default:
            return false;
    }
}

/// Dot product of one quantized row against float vector `x[n_cols]`.
inline float dot_row(const uint8_t* src, uint32_t type, size_t n_cols, const float* x) noexcept {
    switch (type) {
        case GGML_F32: {
            const float* w = reinterpret_cast<const float*>(src);
            float sum = 0.0f;
            for (size_t i = 0; i < n_cols; ++i) sum += w[i] * x[i];
            return sum;
        }
        case GGML_F16: {
            float sum = 0.0f;
            for (size_t i = 0; i < n_cols; ++i) sum += fp16_to_fp32(read_u16(src + i * 2)) * x[i];
            return sum;
        }
        case GGML_BF16: {
            float sum = 0.0f;
            for (size_t i = 0; i < n_cols; ++i) sum += bf16_to_fp32(read_u16(src + i * 2)) * x[i];
            return sum;
        }
        case GGML_Q8_0: {
            const size_t nb = n_cols / 32;
            float sum = 0.0f;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 34;
                const float d = fp16_to_fp32(read_u16(blk));
                const int8_t* qs = reinterpret_cast<const int8_t*>(blk + 2);
                const float* xb = x + b * 32;
                float acc = 0.0f;
                for (int i = 0; i < 32; ++i) acc += (float)qs[i] * xb[i];
                sum += d * acc;
            }
            return sum;
        }
        case GGML_Q4_K: {
            const size_t nb = n_cols / 256;
            float sum = 0.0f;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 144;
                const float d = fp16_to_fp32(read_u16(blk));
                const float dmin = fp16_to_fp32(read_u16(blk + 2));
                const uint8_t* scales = blk + 4;
                const uint8_t* qs = blk + 16;
                const float* xb = x + b * 256;
                int is = 0;
                for (int j = 0; j < 256; j += 64) {
                    uint8_t sc, m;
                    get_scale_min_k4(is + 0, scales, sc, m);
                    const float d1 = d * (float)sc;
                    const float m1 = dmin * (float)m;
                    get_scale_min_k4(is + 1, scales, sc, m);
                    const float d2 = d * (float)sc;
                    const float m2 = dmin * (float)m;
                    const uint8_t* q = qs + (j / 2);
                    float s1 = 0.0f, sx1 = 0.0f, s2 = 0.0f, sx2 = 0.0f;
                    for (int l = 0; l < 32; ++l) {
                        const float xl = xb[j + l];
                        s1 += (float)(q[l] & 0x0Fu) * xl;
                        sx1 += xl;
                    }
                    for (int l = 0; l < 32; ++l) {
                        const float xl = xb[j + 32 + l];
                        s2 += (float)(q[l] >> 4) * xl;
                        sx2 += xl;
                    }
                    sum += d1 * s1 - m1 * sx1 + d2 * s2 - m2 * sx2;
                    is += 2;
                }
            }
            return sum;
        }
        case GGML_Q6_K: {
            const size_t nb = n_cols / 256;
            float sum = 0.0f;
            for (size_t b = 0; b < nb; ++b) {
                const uint8_t* blk = src + b * 210;
                const uint8_t* ql = blk;
                const uint8_t* qh = blk + 128;
                const int8_t* sc = reinterpret_cast<const int8_t*>(blk + 192);
                const float d = fp16_to_fp32(read_u16(blk + 208));
                const float* xb = x + b * 256;
                float bsum = 0.0f;
                for (int n = 0; n < 256; n += 128) {
                    const int is_base = n / 16;
                    const uint8_t* ql_n = ql + (n / 2);
                    const uint8_t* qh_n = qh + (n / 4);
                    for (int l = 0; l < 32; ++l) {
                        const int is = l / 16;
                        const int8_t q1 = (int8_t)((ql_n[l + 0] & 0x0Fu) | (((qh_n[l] >> 0) & 3u) << 4)) - 32;
                        const int8_t q2 = (int8_t)((ql_n[l + 32] & 0x0Fu) | (((qh_n[l] >> 2) & 3u) << 4)) - 32;
                        const int8_t q3 = (int8_t)((ql_n[l + 0] >> 4) | (((qh_n[l] >> 4) & 3u) << 4)) - 32;
                        const int8_t q4 = (int8_t)((ql_n[l + 32] >> 4) | (((qh_n[l] >> 6) & 3u) << 4)) - 32;
                        bsum += (float)sc[is_base + is + 0] * (float)q1 * xb[n + l + 0];
                        bsum += (float)sc[is_base + is + 2] * (float)q2 * xb[n + l + 32];
                        bsum += (float)sc[is_base + is + 4] * (float)q3 * xb[n + l + 64];
                        bsum += (float)sc[is_base + is + 6] * (float)q4 * xb[n + l + 96];
                    }
                }
                sum += d * bsum;
            }
            return sum;
        }
        default:
            return 0.0f;
    }
}

/// Matrix-vector multiply: y[n_rows] = W[n_rows, n_cols] * x[n_cols].
inline void matvec(const uint8_t* w, uint32_t type, size_t n_rows, size_t n_cols, const float* x, float* y) noexcept {
    const size_t rb = row_bytes(type, n_cols);
    for (size_t r = 0; r < n_rows; ++r) {
        y[r] = dot_row(w + r * rb, type, n_cols, x);
    }
}

/// Helper: quantize float[n_cols] to Q8_0 (used by unit tests & fixtures).
inline void quantize_q8_0(const float* src, size_t n_cols, uint8_t* dst) noexcept {
    const size_t nb = n_cols / 32;
    for (size_t b = 0; b < nb; ++b) {
        const float* xb = src + b * 32;
        float amax = 0.0f;
        for (int i = 0; i < 32; ++i) {
            const float a = std::fabs(xb[i]);
            if (a > amax) amax = a;
        }
        const float d = amax / 127.0f;
        const float id = d != 0.0f ? 1.0f / d : 0.0f;
        const uint16_t dh = fp32_to_fp16(d);
        uint8_t* blk = dst + b * 34;
        std::memcpy(blk, &dh, 2);
        int8_t* qs = reinterpret_cast<int8_t*>(blk + 2);
        for (int i = 0; i < 32; ++i) {
            int q = (int)std::lrint(xb[i] * id);
            if (q > 127) q = 127;
            if (q < -128) q = -128;
            qs[i] = (int8_t)q;
        }
    }
}

}  // namespace strata::mc5
