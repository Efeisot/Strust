// mc5_model.hpp — MiniCPM5-15B-A2.5B GGUF loader reusing Strata's gguf_reader, family_layout, and safety planner.
#pragma once

#include "mc5_quant.hpp"
#include "strata/artifact/gguf_reader.hpp"
#include "strata/core/family_layout.hpp"
#include "strata/core/gpu_duty_limiter.hpp"
#include "strata/core/minicpm5_config.hpp"

#include <cstdint>
#include <cstdio>
#include <fstream>
#include <memory>
#include <string>
#include <unordered_map>
#include <vector>

namespace strata::mc5 {

struct TensorView {
    const uint8_t* data = nullptr;
    uint32_t type = GGML_F32;
    size_t n_cols = 0;
    size_t n_rows = 0;
    size_t n_experts = 1;
    size_t expert_bytes = 0;

    const uint8_t* expert_ptr(size_t e) const noexcept {
        return data + e * expert_bytes;
    }
};

struct LayerWeights {
    bool is_dense = false;
    std::vector<float> attn_norm;
    std::vector<float> ffn_norm;
    TensorView attn_q;
    TensorView attn_k;
    TensorView attn_v;
    TensorView attn_output;
    TensorView attn_gate;

    // Dense layer (layer < n_dense_layers)
    TensorView ffn_gate;
    TensorView ffn_up;
    TensorView ffn_down;

    // MoE layer (layer >= n_dense_layers)
    std::vector<float> router_weight; // [n_expert * n_embd] row-major (e * n_embd + i)
    std::vector<float> router_bias;   // [n_expert]
    TensorView ffn_gate_exps;
    TensorView ffn_up_exps;
    TensorView ffn_down_exps;
    TensorView ffn_gate_shexp;
    TensorView ffn_up_shexp;
    TensorView ffn_down_shexp;
};

struct ModelConfig {
    int n_layers = 0;
    int n_embd = 0;
    int n_head = 0;
    int n_head_kv = 0;
    int head_dim = 0;
    int n_rot = 0;
    int n_vocab = 0;
    int n_dense_layers = 0;
    int n_ff_dense = 0;
    int n_expert = 0;
    int top_k = 0;
    int n_ff = 0;
    int n_ff_shexp = 0;
    bool expert_weights_norm = true;
    float expert_weights_scale = 3.66f;
    float rms_eps = 1e-6f;
    float rope_theta = 5000000.0f;
    int eos_token_id = 1;
    int bos_token_id = 0;
};

class Mc5Model {
public:
    ModelConfig cfg;
    TensorView token_embd;
    std::vector<float> output_norm;
    TensorView output_weight;
    std::vector<LayerWeights> layers;
    std::vector<std::string> vocab;
    std::unordered_map<std::string, int32_t> token_to_id;
    size_t total_tensor_bytes = 0;
    std::string path;

    bool load(const std::string& gguf_path, std::string& err) {
        path = gguf_path;
        std::unique_ptr<strata::GgufModel> model_ptr;
        try {
            model_ptr = std::make_unique<strata::GgufModel>(strata::GgufModel::open(gguf_path));
        } catch (const std::exception& e) {
            err = e.what();
            return false;
        }
        const strata::GgufModel& model = *model_ptr;

        const auto& meta = model.shard(0);
        const strata::ModelFamily fam = strata::model_family(meta);
        if (fam != strata::ModelFamily::MiniCPM5Moe) {
            const auto* av = meta.get("general.architecture");
            err = "expected architecture minicpm5_moe, got " + (av ? av->s : std::string("unknown"));
            return false;
        }
        const std::string arch_err = strata::check_architecture_minicpm5(meta);
        if (!arch_err.empty()) {
            err = arch_err;
            return false;
        }

        strata::core::ModelGeometry geom;
        int64_t top_k = 0;
        if (!strata::core::geometry_from_gguf(meta, geom, top_k, err)) return false;
        size_t checked = 0;
        if (!strata::core::check_gguf_layout(model, geom, err, &checked)) return false;

        cfg.n_layers = (int)geom.n_layers;
        cfg.n_embd = (int)geom.n_embd;
        cfg.n_head = (int)geom.n_head;
        cfg.n_head_kv = (int)geom.n_head_kv;
        cfg.head_dim = (int)geom.head_dim;
        cfg.n_rot = (int)geom.n_rot;
        cfg.n_vocab = (int)geom.n_vocab;
        cfg.n_dense_layers = (int)geom.n_dense_layers;
        cfg.n_ff_dense = (int)geom.n_ff_dense;
        cfg.n_expert = (int)geom.n_expert;
        cfg.top_k = (int)top_k;
        cfg.n_ff = (int)geom.n_ff;
        cfg.n_ff_shexp = (int)geom.n_ff_shexp;
        cfg.expert_weights_norm = geom.expert_weights_norm;
        cfg.expert_weights_scale = (float)geom.expert_weights_scale;

        if (const auto* v = meta.get("minicpm5_moe.attention.layer_norm_rms_epsilon"); v && v->is_num())
            cfg.rms_eps = (float)v->num();
        if (const auto* v = meta.get("minicpm5_moe.rope.freq_base"); v && v->is_num())
            cfg.rope_theta = (float)v->num();
        if (const auto* v = meta.get("tokenizer.ggml.bos_token_id"); v && v->is_num())
            cfg.bos_token_id = (int)v->u;
        if (const auto* v = meta.get("tokenizer.ggml.eos_token_id"); v && v->is_num())
            cfg.eos_token_id = (int)v->u;

        // Read whole file data region into host buffer (for portable CPU + HIP staging).
        std::ifstream f(gguf_path, std::ios::binary | std::ios::ate);
        if (!f) {
            err = "failed to open " + gguf_path;
            return false;
        }
        const size_t file_size = (size_t)f.tellg();
        const size_t data_start = (size_t)meta.data_start();
        if (data_start > file_size) {
            err = "invalid GGUF data_start";
            return false;
        }
        data_buf_.resize(file_size - data_start);
        f.seekg((std::streamoff)data_start, std::ios::beg);
        if (!data_buf_.empty() && !f.read(reinterpret_cast<char*>(data_buf_.data()), (std::streamsize)data_buf_.size())) {
            err = "failed reading GGUF tensor data";
            return false;
        }
        total_tensor_bytes = data_buf_.size();

        // Check supported types for all tensors.
        for (const auto& t : meta.tensors()) {
            if (!is_supported_type(t.type)) {
                err = std::string("unsupported quantization type ") + t.type_name() + " for tensor " + t.name +
                      " (v1 supports F32, F16, BF16, Q8_0, Q4_K, Q6_K)";
                return false;
            }
        }

        auto view_of = [&](const std::string& name, size_t n_cols, size_t n_rows, size_t n_exps = 1) -> TensorView {
            size_t shard_idx = 0;
            const auto* ti = model.find(name, &shard_idx);
            TensorView tv;
            if (!ti) return tv;
            tv.data = data_buf_.data() + ti->offset;
            tv.type = ti->type;
            tv.n_cols = n_cols;
            tv.n_rows = n_rows;
            tv.n_experts = n_exps;
            tv.expert_bytes = row_bytes(ti->type, n_cols) * n_rows;
            return tv;
        };

        auto f32_vec_of = [&](const std::string& name, size_t count) -> std::vector<float> {
            size_t shard_idx = 0;
            const auto* ti = model.find(name, &shard_idx);
            std::vector<float> out(count, 0.0f);
            if (!ti) return out;
            dequant_row(data_buf_.data() + ti->offset, ti->type, count, out.data());
            return out;
        };

        token_embd = view_of("token_embd.weight", cfg.n_embd, cfg.n_vocab);
        output_norm = f32_vec_of("output_norm.weight", cfg.n_embd);
        output_weight = view_of("output.weight", cfg.n_embd, cfg.n_vocab);

        const size_t q_dim = (size_t)cfg.n_head * cfg.head_dim;
        const size_t kv_dim = (size_t)cfg.n_head_kv * cfg.head_dim;
        layers.resize(cfg.n_layers);
        for (int l = 0; l < cfg.n_layers; ++l) {
            const std::string p = "blk." + std::to_string(l) + ".";
            LayerWeights& lw = layers[l];
            lw.is_dense = l < cfg.n_dense_layers;
            lw.attn_norm = f32_vec_of(p + "attn_norm.weight", cfg.n_embd);
            lw.ffn_norm = f32_vec_of(p + "ffn_norm.weight", cfg.n_embd);
            lw.attn_q = view_of(p + "attn_q.weight", cfg.n_embd, q_dim);
            lw.attn_k = view_of(p + "attn_k.weight", cfg.n_embd, kv_dim);
            lw.attn_v = view_of(p + "attn_v.weight", cfg.n_embd, kv_dim);
            lw.attn_output = view_of(p + "attn_output.weight", q_dim, cfg.n_embd);
            lw.attn_gate = view_of(p + "attn_gate.weight", cfg.n_embd, q_dim);

            if (lw.is_dense) {
                lw.ffn_gate = view_of(p + "ffn_gate.weight", cfg.n_embd, cfg.n_ff_dense);
                lw.ffn_up = view_of(p + "ffn_up.weight", cfg.n_embd, cfg.n_ff_dense);
                lw.ffn_down = view_of(p + "ffn_down.weight", cfg.n_ff_dense, cfg.n_embd);
            } else {
                lw.router_weight = f32_vec_of(p + "ffn_gate_inp.weight", (size_t)cfg.n_embd * cfg.n_expert);
                lw.router_bias = f32_vec_of(p + "exp_probs_b.bias", cfg.n_expert);
                lw.ffn_gate_exps = view_of(p + "ffn_gate_exps.weight", cfg.n_embd, cfg.n_ff, cfg.n_expert);
                lw.ffn_up_exps = view_of(p + "ffn_up_exps.weight", cfg.n_embd, cfg.n_ff, cfg.n_expert);
                lw.ffn_down_exps = view_of(p + "ffn_down_exps.weight", cfg.n_ff, cfg.n_embd, cfg.n_expert);
                lw.ffn_gate_shexp = view_of(p + "ffn_gate_shexp.weight", cfg.n_embd, cfg.n_ff_shexp);
                lw.ffn_up_shexp = view_of(p + "ffn_up_shexp.weight", cfg.n_embd, cfg.n_ff_shexp);
                lw.ffn_down_shexp = view_of(p + "ffn_down_shexp.weight", cfg.n_ff_shexp, cfg.n_embd);
            }
        }

        // Load tokenizer strings for simple encode/decode (when present in GGUF metadata).
        load_vocab(gguf_path);
        return true;
    }

    std::vector<int32_t> encode_text(const std::string& text) const {
        std::vector<int32_t> ids;
        if (cfg.bos_token_id >= 0 && cfg.bos_token_id < cfg.n_vocab) {
            ids.push_back(cfg.bos_token_id);
        }
        size_t i = 0;
        while (i < text.size()) {
            // Greedy longest match against vocab (clean & deterministic for small/char/word vocabs).
            int32_t best_id = -1;
            size_t best_len = 0;
            const size_t max_len = std::min<size_t>(16, text.size() - i);
            for (size_t len = max_len; len >= 1; --len) {
                auto it = token_to_id.find(text.substr(i, len));
                if (it != token_to_id.end()) {
                    best_id = it->second;
                    best_len = len;
                    break;
                }
            }
            if (best_id >= 0) {
                ids.push_back(best_id);
                i += best_len;
            } else {
                ids.push_back((int32_t)((uint8_t)text[i] % std::max(1, cfg.n_vocab)));
                ++i;
            }
        }
        return ids;
    }

    std::string decode_token(int32_t id) const {
        if (id >= 0 && (size_t)id < vocab.size()) {
            std::string s = vocab[id];
            // Replace SentencePiece/BPE space markers if present.
            size_t pos = 0;
            while ((pos = s.find("\xe2\x96\x81", pos)) != std::string::npos) {
                s.replace(pos, 3, " ");
                pos += 1;
            }
            return s;
        }
        return "<tok:" + std::to_string(id) + ">";
    }

private:
    std::vector<uint8_t> data_buf_;

    // Lightweight vocab string reader straight from GGUF header (avoids gguf_reader preview truncation).
    void load_vocab(const std::string& gguf_path) {
        vocab.clear();
        token_to_id.clear();
        std::ifstream f(gguf_path, std::ios::binary);
        if (!f) return;
        auto rd = [&](void* dst, size_t n) { return (bool)f.read(reinterpret_cast<char*>(dst), (std::streamsize)n); };
        auto r_u32 = [&]() { uint32_t v = 0; rd(&v, 4); return v; };
        auto r_u64 = [&]() { uint64_t v = 0; rd(&v, 8); return v; };
        auto r_str = [&]() {
            const uint64_t n = r_u64();
            std::string s;
            if (n <= (1ull << 24)) {
                s.resize((size_t)n);
                if (n > 0) rd(s.data(), (size_t)n);
            }
            return s;
        };
        auto skip_val = [&](auto& self, uint32_t t) -> void {
            switch (t) {
                case 0: case 1: case 7: f.seekg(1, std::ios::cur); break;
                case 2: case 3: f.seekg(2, std::ios::cur); break;
                case 4: case 5: case 6: f.seekg(4, std::ios::cur); break;
                case 10: case 11: case 12: f.seekg(8, std::ios::cur); break;
                case 8: { uint64_t n = r_u64(); f.seekg((std::streamoff)n, std::ios::cur); break; }
                case 9: {
                    uint32_t et = r_u32();
                    uint64_t cnt = r_u64();
                    for (uint64_t k = 0; k < cnt; ++k) self(self, et);
                    break;
                }
                default: break;
            }
        };
        uint32_t magic = r_u32();
        if (magic != 0x46554747u) return; // "GGUF"
        (void)r_u32(); // version
        (void)r_u64(); // n_tensors
        uint64_t n_kv = r_u64();
        for (uint64_t i = 0; i < n_kv && f; ++i) {
            std::string key = r_str();
            uint32_t type = r_u32();
            if (key == "tokenizer.ggml.tokens" && type == 9) {
                uint32_t et = r_u32();
                uint64_t cnt = r_u64();
                if (et == 8 && cnt <= 2000000) {
                    vocab.reserve((size_t)cnt);
                    for (uint64_t k = 0; k < cnt; ++k) {
                        std::string tok = r_str();
                        if (token_to_id.find(tok) == token_to_id.end())
                            token_to_id.emplace(tok, (int32_t)k);
                        vocab.push_back(std::move(tok));
                    }
                    return;
                }
            }
            skip_val(skip_val, type);
        }
    }
};

}  // namespace strata::mc5
