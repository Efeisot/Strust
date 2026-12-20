// mc5_unit_test.cpp — End-to-end tests for strata-minicpm5:
//   * F32 / F16 / BF16 / Q8_0 / Q4_K / Q6_K dequant & dot_row accuracy
//   * Synthetic minicpm5_moe GGUF fixture compliant with Strata's family_layout & check_architecture_minicpm5
//   * CPU forward pass, attention gate, dense-first-FFN, SIGMOID/top-k MoE + ungated shared expert
//   * HIP gfx1200 vs CPU numerical parity (full-VRAM AND hybrid VRAM/CPU expert offload!)
//   * `--write-fixture PATH`: emit a tiny valid minicpm5_moe GGUF for live HTTP+SSE/CLI/mobile tests
#include "mc5_hip.hpp"
#include "mc5_server.hpp"

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <random>
#include <string>
#include <vector>

namespace {

int g_fail = 0;
void check(bool ok, const std::string& what) {
    std::printf("  %-72s %s\n", what.c_str(), ok ? "ok" : "FAIL");
    if (!ok) ++g_fail;
}

// Minimal GGUF v3 writer for self-contained fixtures (matches Strata's gguf_reader).
struct GgufWriter {
    struct KvEntry { std::string key; uint32_t type; std::vector<uint8_t> bytes; };
    struct TenEntry { std::string name; std::vector<uint64_t> dims; uint32_t type; std::vector<uint8_t> data; };
    std::vector<KvEntry> kvs;
    std::vector<TenEntry> tensors;

    static void put_u32(std::vector<uint8_t>& b, uint32_t v) {
        size_t o = b.size(); b.resize(o + 4); std::memcpy(b.data() + o, &v, 4);
    }
    static void put_u64(std::vector<uint8_t>& b, uint64_t v) {
        size_t o = b.size(); b.resize(o + 8); std::memcpy(b.data() + o, &v, 8);
    }
    static void put_f32(std::vector<uint8_t>& b, float v) {
        size_t o = b.size(); b.resize(o + 4); std::memcpy(b.data() + o, &v, 4);
    }
    static void put_str(std::vector<uint8_t>& b, const std::string& s) {
        put_u64(b, s.size());
        size_t o = b.size(); b.resize(o + s.size());
        if (!s.empty()) std::memcpy(b.data() + o, s.data(), s.size());
    }

    void add_str(const std::string& k, const std::string& v) {
        std::vector<uint8_t> b; put_str(b, v); kvs.push_back({k, 8, std::move(b)});
    }
    void add_u32(const std::string& k, uint32_t v) {
        std::vector<uint8_t> b; put_u32(b, v); kvs.push_back({k, 4, std::move(b)});
    }
    void add_f32(const std::string& k, float v) {
        std::vector<uint8_t> b; put_f32(b, v); kvs.push_back({k, 6, std::move(b)});
    }
    void add_bool(const std::string& k, bool v) {
        kvs.push_back({k, 7, {(uint8_t)(v ? 1 : 0)}});
    }
    void add_str_array(const std::string& k, const std::vector<std::string>& arr) {
        std::vector<uint8_t> b;
        put_u32(b, 8);
        put_u64(b, arr.size());
        for (const auto& s : arr) put_str(b, s);
        kvs.push_back({k, 9, std::move(b)});
    }
    void add_tensor(const std::string& name, std::vector<uint64_t> dims, uint32_t type, std::vector<uint8_t> data) {
        tensors.push_back({name, std::move(dims), type, std::move(data)});
    }

    bool write(const std::string& path) const {
        std::ofstream f(path, std::ios::binary);
        if (!f) return false;
        std::vector<uint8_t> hdr;
        put_u32(hdr, 0x46554747u); // "GGUF"
        put_u32(hdr, 3);           // version
        put_u64(hdr, tensors.size());
        put_u64(hdr, kvs.size());
        for (const auto& kv : kvs) {
            put_str(hdr, kv.key);
            put_u32(hdr, kv.type);
            hdr.insert(hdr.end(), kv.bytes.begin(), kv.bytes.end());
        }
        uint64_t offset = 0;
        const uint64_t align = 32;
        std::vector<uint64_t> offsets;
        for (const auto& t : tensors) {
            offsets.push_back(offset);
            put_str(hdr, t.name);
            put_u32(hdr, (uint32_t)t.dims.size());
            for (uint64_t d : t.dims) put_u64(hdr, d);
            put_u32(hdr, t.type);
            put_u64(hdr, offset);
            offset += ((t.data.size() + align - 1) / align) * align;
        }
        while (hdr.size() % align != 0) hdr.push_back(0);
        f.write(reinterpret_cast<const char*>(hdr.data()), (std::streamsize)hdr.size());
        for (const auto& t : tensors) {
            f.write(reinterpret_cast<const char*>(t.data.data()), (std::streamsize)t.data.size());
            size_t pad = ((t.data.size() + align - 1) / align) * align - t.data.size();
            for (size_t i = 0; i < pad; ++i) f.put(0);
        }
        return (bool)f;
    }
};

std::vector<uint8_t> to_bytes_f32(const std::vector<float>& v) {
    std::vector<uint8_t> b(v.size() * 4);
    std::memcpy(b.data(), v.data(), b.size());
    return b;
}

std::vector<uint8_t> to_bytes_f16(const std::vector<float>& v) {
    std::vector<uint8_t> b(v.size() * 2);
    for (size_t i = 0; i < v.size(); ++i) {
        uint16_t h = strata::mc5::fp32_to_fp16(v[i]);
        std::memcpy(b.data() + i * 2, &h, 2);
    }
    return b;
}

std::vector<uint8_t> to_bytes_bf16(const std::vector<float>& v) {
    std::vector<uint8_t> b(v.size() * 2);
    for (size_t i = 0; i < v.size(); ++i) {
        uint16_t h = strata::mc5::fp32_to_bf16(v[i]);
        std::memcpy(b.data() + i * 2, &h, 2);
    }
    return b;
}

std::vector<uint8_t> to_bytes_q8_0(const std::vector<float>& v, size_t n_cols, size_t n_rows) {
    const size_t rb = strata::mc5::row_bytes(strata::mc5::GGML_Q8_0, n_cols);
    std::vector<uint8_t> b(rb * n_rows);
    for (size_t r = 0; r < n_rows; ++r) {
        strata::mc5::quantize_q8_0(v.data() + r * n_cols, n_cols, b.data() + r * rb);
    }
    return b;
}

bool write_tiny_minicpm5_gguf(const std::string& path, bool use_mixed_quants) {
    using namespace strata::mc5;
    const uint32_t N = 64, H = 4, HKV = 2, HD = 16, QDIM = H * HD, KVDIM = HKV * HD;
    const uint32_t V = 64, LAYERS = 2, DENSE = 1, FF_DENSE = 64, NE = 4, USED = 2, FF = 32, FS = 32;

    GgufWriter w;
    w.add_str("general.architecture", "minicpm5_moe");
    w.add_u32("minicpm5_moe.block_count", LAYERS);
    w.add_u32("minicpm5_moe.embedding_length", N);
    w.add_u32("minicpm5_moe.attention.head_count", H);
    w.add_u32("minicpm5_moe.attention.head_count_kv", HKV);
    w.add_u32("minicpm5_moe.attention.key_length", HD);
    w.add_u32("minicpm5_moe.attention.value_length", HD);
    w.add_u32("minicpm5_moe.rope.dimension_count", HD);
    w.add_f32("minicpm5_moe.rope.freq_base", 5000000.0f);
    w.add_f32("minicpm5_moe.attention.layer_norm_rms_epsilon", 1e-6f);
    w.add_u32("minicpm5_moe.expert_count", NE);
    w.add_u32("minicpm5_moe.expert_used_count", USED);
    w.add_u32("minicpm5_moe.expert_feed_forward_length", FF);
    w.add_u32("minicpm5_moe.feed_forward_length", FF_DENSE);
    w.add_u32("minicpm5_moe.leading_dense_block_count", DENSE);
    w.add_u32("minicpm5_moe.expert_shared_count", 1);
    w.add_u32("minicpm5_moe.expert_gating_func", 2); // sigmoid
    w.add_bool("minicpm5_moe.expert_weights_norm", true);
    w.add_f32("minicpm5_moe.expert_weights_scale", 3.66f);
    w.add_u32("tokenizer.ggml.bos_token_id", 0);
    w.add_u32("tokenizer.ggml.eos_token_id", 1);

    std::vector<std::string> vocab;
    vocab.push_back("<bos>");
    vocab.push_back("<eos>");
    const char* sample_words[] = {"Strust", " ", "OK", "hello", "world", "Mini", "CPM5", "RX", "9060", "XT"};
    for (const char* sw : sample_words) vocab.push_back(sw);
    while (vocab.size() < V) vocab.push_back("tok" + std::to_string(vocab.size()));
    w.add_str_array("tokenizer.ggml.tokens", vocab);

    std::mt19937 rng(42);
    std::uniform_real_distribution<float> dist(-0.12f, 0.12f);
    auto rand_vec = [&](size_t n) {
        std::vector<float> v(n);
        for (float& x : v) x = dist(rng);
        return v;
    };
    auto ones_vec = [&](size_t n) { return std::vector<float>(n, 1.0f); };

    // Global tensors (F16 / BF16 / Q8_0 mixed when requested!)
    auto add_mat = [&](const std::string& name, uint64_t cols, uint64_t rows, uint32_t t, const std::vector<float>& vals) {
        if (t == GGML_F16) w.add_tensor(name, {cols, rows}, GGML_F16, to_bytes_f16(vals));
        else if (t == GGML_BF16) w.add_tensor(name, {cols, rows}, GGML_BF16, to_bytes_bf16(vals));
        else if (t == GGML_Q8_0) w.add_tensor(name, {cols, rows}, GGML_Q8_0, to_bytes_q8_0(vals, cols, rows));
        else w.add_tensor(name, {cols, rows}, GGML_F32, to_bytes_f32(vals));
    };

    add_mat("token_embd.weight", N, V, use_mixed_quants ? GGML_F16 : GGML_F32, rand_vec(N * V));
    w.add_tensor("output_norm.weight", {N}, GGML_F32, to_bytes_f32(ones_vec(N)));
    add_mat("output.weight", N, V, use_mixed_quants ? GGML_BF16 : GGML_F32, rand_vec(N * V));

    for (uint32_t l = 0; l < LAYERS; ++l) {
        const std::string p = "blk." + std::to_string(l) + ".";
        w.add_tensor(p + "attn_norm.weight", {N}, GGML_F32, to_bytes_f32(ones_vec(N)));
        w.add_tensor(p + "ffn_norm.weight", {N}, GGML_F32, to_bytes_f32(ones_vec(N)));
        add_mat(p + "attn_q.weight", N, QDIM, use_mixed_quants ? GGML_Q8_0 : GGML_F32, rand_vec(N * QDIM));
        add_mat(p + "attn_k.weight", N, KVDIM, use_mixed_quants ? GGML_F16 : GGML_F32, rand_vec(N * KVDIM));
        add_mat(p + "attn_v.weight", N, KVDIM, use_mixed_quants ? GGML_BF16 : GGML_F32, rand_vec(N * KVDIM));
        add_mat(p + "attn_output.weight", QDIM, N, use_mixed_quants ? GGML_Q8_0 : GGML_F32, rand_vec(QDIM * N));
        add_mat(p + "attn_gate.weight", N, QDIM, use_mixed_quants ? GGML_F16 : GGML_F32, rand_vec(N * QDIM));

        if (l < DENSE) {
            add_mat(p + "ffn_gate.weight", N, FF_DENSE, use_mixed_quants ? GGML_Q8_0 : GGML_F32, rand_vec(N * FF_DENSE));
            add_mat(p + "ffn_up.weight", N, FF_DENSE, use_mixed_quants ? GGML_Q8_0 : GGML_F32, rand_vec(N * FF_DENSE));
            add_mat(p + "ffn_down.weight", FF_DENSE, N, use_mixed_quants ? GGML_Q8_0 : GGML_F32, rand_vec(FF_DENSE * N));
        } else {
            w.add_tensor(p + "ffn_gate_inp.weight", {N, NE}, GGML_F32, to_bytes_f32(rand_vec(N * NE)));
            w.add_tensor(p + "exp_probs_b.bias", {NE}, GGML_F32, to_bytes_f32(rand_vec(NE)));
            auto g_vals = rand_vec((size_t)N * FF * NE);
            auto u_vals = rand_vec((size_t)N * FF * NE);
            auto d_vals = rand_vec((size_t)FF * N * NE);
            const uint32_t et = use_mixed_quants ? GGML_Q8_0 : GGML_F32;
            if (et == GGML_Q8_0) {
                w.add_tensor(p + "ffn_gate_exps.weight", {N, FF, NE}, GGML_Q8_0, to_bytes_q8_0(g_vals, N, (size_t)FF * NE));
                w.add_tensor(p + "ffn_up_exps.weight", {N, FF, NE}, GGML_Q8_0, to_bytes_q8_0(u_vals, N, (size_t)FF * NE));
                w.add_tensor(p + "ffn_down_exps.weight", {FF, N, NE}, GGML_Q8_0, to_bytes_q8_0(d_vals, FF, (size_t)N * NE));
            } else {
                w.add_tensor(p + "ffn_gate_exps.weight", {N, FF, NE}, GGML_F32, to_bytes_f32(g_vals));
                w.add_tensor(p + "ffn_up_exps.weight", {N, FF, NE}, GGML_F32, to_bytes_f32(u_vals));
                w.add_tensor(p + "ffn_down_exps.weight", {FF, N, NE}, GGML_F32, to_bytes_f32(d_vals));
            }
            add_mat(p + "ffn_gate_shexp.weight", N, FS, use_mixed_quants ? GGML_F16 : GGML_F32, rand_vec(N * FS));
            add_mat(p + "ffn_up_shexp.weight", N, FS, use_mixed_quants ? GGML_F16 : GGML_F32, rand_vec(N * FS));
            add_mat(p + "ffn_down_shexp.weight", FS, N, use_mixed_quants ? GGML_BF16 : GGML_F32, rand_vec(FS * N));
        }
    }
    return w.write(path);
}

void test_quantizers() {
    using namespace strata::mc5;
    std::mt19937 rng(7);
    std::uniform_real_distribution<float> dist(-1.5f, 1.5f);
    std::vector<float> a(256), x(256);
    for (size_t i = 0; i < 256; ++i) { a[i] = dist(rng); x[i] = dist(rng); }

    float ref = 0.0f;
    for (size_t i = 0; i < 256; ++i) ref += a[i] * x[i];

    // F16
    auto f16b = to_bytes_f16(a);
    check(std::fabs(dot_row(f16b.data(), GGML_F16, 256, x.data()) - ref) < 0.05f, "quant: F16 dot_row matches reference");
    // BF16
    auto bf16b = to_bytes_bf16(a);
    check(std::fabs(dot_row(bf16b.data(), GGML_BF16, 256, x.data()) - ref) < 0.25f, "quant: BF16 dot_row matches reference");
    // Q8_0
    auto q8b = to_bytes_q8_0(a, 256, 1);
    std::vector<float> q8_deq(256);
    check(dequant_row(q8b.data(), GGML_Q8_0, 256, q8_deq.data()), "quant: Q8_0 dequant_row succeeds");
    check(cosine_similarity(a, q8_deq) > 0.9999, "quant: Q8_0 round-trip cos > 0.9999");
    check(std::fabs(dot_row(q8b.data(), GGML_Q8_0, 256, x.data()) - ref) < 0.2f, "quant: Q8_0 dot_row matches reference");

    // Q4_K / Q6_K dequant == dot_row consistency on a deterministic block
    std::vector<uint8_t> q4blk(144, 0x35);
    uint16_t d1 = fp32_to_fp16(0.125f), dm = fp32_to_fp16(0.0625f);
    std::memcpy(q4blk.data(), &d1, 2);
    std::memcpy(q4blk.data() + 2, &dm, 2);
    std::vector<float> q4_deq(256);
    check(dequant_row(q4blk.data(), GGML_Q4_K, 256, q4_deq.data()), "quant: Q4_K dequant_row succeeds");
    float q4_ref = 0.0f;
    for (size_t i = 0; i < 256; ++i) q4_ref += q4_deq[i] * x[i];
    check(std::fabs(dot_row(q4blk.data(), GGML_Q4_K, 256, x.data()) - q4_ref) < 1e-4f, "quant: Q4_K dot_row == dequant dot");

    std::vector<uint8_t> q6blk(210, 0x24);
    uint16_t d6 = fp32_to_fp16(0.05f);
    std::memcpy(q6blk.data() + 208, &d6, 2);
    std::vector<float> q6_deq(256);
    check(dequant_row(q6blk.data(), GGML_Q6_K, 256, q6_deq.data()), "quant: Q6_K dequant_row succeeds");
    float q6_ref = 0.0f;
    for (size_t i = 0; i < 256; ++i) q6_ref += q6_deq[i] * x[i];
    check(std::fabs(dot_row(q6blk.data(), GGML_Q6_K, 256, x.data()) - q6_ref) < 1e-4f, "quant: Q6_K dot_row == dequant dot");

#ifdef MC5_ENABLE_HIP
    // Verify HIP gfx1200 matvec_kernel parity for Q4_K and Q6_K (multiple rows)
    std::string err;
    std::vector<uint8_t> q4mat(144 * 4);
    for (int r = 0; r < 4; ++r) {
        std::memcpy(q4mat.data() + r * 144, q4blk.data(), 144);
        uint16_t dr = fp32_to_fp16(0.05f * (r + 1));
        std::memcpy(q4mat.data() + r * 144, &dr, 2);
    }
    std::vector<float> y_cpu4(4), y_hip4(4);
    matvec(q4mat.data(), GGML_Q4_K, 4, 256, x.data(), y_cpu4.data());
    check(matvec_hip_test(q4mat.data(), GGML_Q4_K, 4, 256, x.data(), y_hip4.data(), err),
          "hip(quant): Q4_K matvec executes (" + err + ")");
    check(cosine_similarity(y_cpu4, y_hip4) > 0.99999, "hip(quant): Q4_K matvec matches CPU (cos > 0.99999)");

    std::vector<uint8_t> q6mat(210 * 4);
    for (int r = 0; r < 4; ++r) {
        std::memcpy(q6mat.data() + r * 210, q6blk.data(), 210);
        uint16_t dr = fp32_to_fp16(0.03f * (r + 1));
        std::memcpy(q6mat.data() + r * 210 + 208, &dr, 2);
    }
    std::vector<float> y_cpu6(4), y_hip6(4);
    matvec(q6mat.data(), GGML_Q6_K, 4, 256, x.data(), y_cpu6.data());
    check(matvec_hip_test(q6mat.data(), GGML_Q6_K, 4, 256, x.data(), y_hip6.data(), err),
          "hip(quant): Q6_K matvec executes (" + err + ")");
    check(cosine_similarity(y_cpu6, y_hip6) > 0.99999, "hip(quant): Q6_K matvec matches CPU (cos > 0.99999)");
#endif
}

void test_chat_and_think_splitter() {
    using namespace strata::mc5;
    const std::string body =
        R"({"messages":[{"role":"system","content":"Be concise."},{"role":"user","content":"Merhaba"}]})";
    auto msgs = json_mini::extract_messages(body);
    check(msgs.size() == 2 && msgs[0].role == "system" && msgs[1].role == "user",
          "server: extract_messages preserves roles");
    const std::string prompt = format_chatml(msgs, true);
    check(prompt.find("<|im_start|>system\nBe concise.<|im_end|>\n") != std::string::npos &&
              prompt.find("<|im_start|>user\nMerhaba<|im_end|>\n<|im_start|>assistant\n") != std::string::npos,
          "server: format_chatml emits ChatML framing");

    // Split tags across token boundaries
    ThinkStreamSplitter sp;
    std::string c, r;
    auto push = [&](const char* s) {
        auto d = sp.push(s);
        c += d.content;
        r += d.reasoning;
    };
    push("Pre ");
    push("<thi");
    push("nk>step 1");
    push("</th");
    push("ink>Answer ");
    push("[TH");
    push("INK]deep[/TH");
    push("INK]done");
    auto tail = sp.flush();
    c += tail.content;
    r += tail.reasoning;
    check(c == "Pre Answer done" && r == "step 1deep",
          "server: ThinkStreamSplitter splits <think> and [THINK] across chunks");
}

}  // namespace

int main(int argc, char** argv) {
    using namespace strata::mc5;

    if (argc >= 3 && std::string(argv[1]) == "--write-fixture") {
        if (!write_tiny_minicpm5_gguf(argv[2], true)) {
            std::fprintf(stderr, "failed to write fixture to %s\n", argv[2]);
            return 1;
        }
        std::printf("wrote %s\n", argv[2]);
        return 0;
    }

    std::printf("strata-minicpm5 unit & parity suite\n");
    test_quantizers();
    test_chat_and_think_splitter();

    const std::string path = (std::filesystem::temp_directory_path() / "strust_mc5_test_mixed.gguf").string();
    check(write_tiny_minicpm5_gguf(path, true), "fixture: wrote mixed F32/F16/BF16/Q8_0 minicpm5_moe GGUF");

    Mc5Model model;
    std::string err;
    check(model.load(path, err, true), "loader: mmap loads and passes Strata layout check (" + err + ")");
#if MC5_HAS_MMAP
    check(model.is_mmapped, "loader: mmap flag is active");
#endif
    Mc5Model heap_model;
    check(heap_model.load(path, err, false) && !heap_model.is_mmapped,
          "loader: --no-mmap heap fallback works");
    check(model.cfg.n_layers == 2 && model.cfg.n_dense_layers == 1 && model.cfg.n_expert == 4,
          "loader: geometry parsed (2 layers, 1 dense, 4 experts)");
    check(model.vocab.size() == 64, "loader: full vocab table loaded from GGUF");

    // CPU reference forward pass repeatability
    Mc5Runner cpu_runner;
    RunnerOptions cpu_opts;
    cpu_opts.max_ctx = 32;
    cpu_opts.cpu_only = true;
    check(cpu_runner.init(model, cpu_opts, err), "cpu: runner init");

    std::vector<float> l_cpu_0, l_cpu_1, l_cpu_rep;
    check(cpu_runner.forward_token(2, 0, l_cpu_0, err) && cpu_runner.forward_token(4, 1, l_cpu_1, err),
          "cpu: 2-token prefill forward passes");
    bool all_finite = true;
    for (float v : l_cpu_1) if (!std::isfinite(v)) all_finite = false;
    check(all_finite && l_cpu_1.size() == 64, "cpu: logits are finite with shape [vocab]");

    cpu_runner.reset_kv();
    cpu_runner.forward_token(2, 0, l_cpu_rep, err);
    cpu_runner.forward_token(4, 1, l_cpu_rep, err);
    check(cosine_similarity(l_cpu_1, l_cpu_rep) > 0.9999999, "cpu: KV reset + replay is deterministic");

    const int cpu_top1 = (int)(std::max_element(l_cpu_1.begin(), l_cpu_1.end()) - l_cpu_1.begin());

#ifdef MC5_ENABLE_HIP
    // HIP full-VRAM parity vs CPU
    {
        Mc5Runner hip_full;
        RunnerOptions opts;
        opts.max_ctx = 32;
        opts.vram_reserve_mib = 1792;
        opts.gpu_usage_limit = 85;
        check(hip_full.init(model, opts, err), "hip(full): init (" + err + ")");
        if (hip_full.stats().using_hip) {
            std::printf("    device: %s (%s), experts GPU=%d/%d, reserve=%llu MiB, limit=%d%%\n",
                        hip_full.stats().device_name.c_str(), hip_full.stats().hip_arch.c_str(),
                        hip_full.stats().experts_on_gpu, hip_full.stats().experts_total,
                        (unsigned long long)hip_full.stats().vram_reserve_mib,
                        hip_full.stats().gpu_usage_limit);
            check(hip_full.stats().experts_on_gpu == hip_full.stats().experts_total,
                  "hip(full): all experts resident in VRAM");
            check(hip_full.stats().vram_reserve_mib == 1792, "hip(full): honors --vram-reserve-mib");
            check(hip_full.stats().gpu_usage_limit == 85, "hip(full): honors --gpu-usage-limit");

            std::vector<float> l_hip;
            check(hip_full.forward_token(2, 0, l_hip, err) && hip_full.forward_token(4, 1, l_hip, err),
                  "hip(full): 2-token forward passes");
            const double cos = cosine_similarity(l_cpu_1, l_hip);
            const int hip_top1 = (int)(std::max_element(l_hip.begin(), l_hip.end()) - l_hip.begin());
            std::printf("    hip(full) vs cpu cos=%.8f top1=%d/%d\n", cos, hip_top1, cpu_top1);
            check(cos > 0.99999, "hip(full): cos > 0.99999 vs CPU reference");
            check(hip_top1 == cpu_top1, "hip(full): identical top-1 greedy token vs CPU");
        }
    }

    // HIP hybrid VRAM + CPU expert offload parity vs CPU
    {
        Mc5Runner hip_hyb;
        RunnerOptions opts;
        opts.max_ctx = 32;
        opts.force_vram_experts_per_layer = 2; // 2 on GPU, 2 offloaded to CPU!
        check(hip_hyb.init(model, opts, err), "hip(hybrid): init (" + err + ")");
        if (hip_hyb.stats().using_hip) {
            check(hip_hyb.stats().experts_on_gpu == 2 && hip_hyb.stats().experts_on_cpu == 2,
                  "hip(hybrid): splits experts 2 GPU / 2 CPU");
            check(hip_hyb.stats().cpu_expert_offload, "hip(hybrid): reports cpu_expert_offload=true");
            std::vector<float> l_hyb;
            check(hip_hyb.forward_token(2, 0, l_hyb, err) && hip_hyb.forward_token(4, 1, l_hyb, err),
                  "hip(hybrid): 2-token forward passes");
            const double cos = cosine_similarity(l_cpu_1, l_hyb);
            const int hyb_top1 = (int)(std::max_element(l_hyb.begin(), l_hyb.end()) - l_hyb.begin());
            std::printf("    hip(hybrid) vs cpu cos=%.8f top1=%d/%d\n", cos, hyb_top1, cpu_top1);
            check(cos > 0.99999, "hip(hybrid): cos > 0.99999 vs CPU reference");
            check(hyb_top1 == cpu_top1, "hip(hybrid): identical top-1 greedy token vs CPU");
        }
    }
    // HIP online-softmax long-context attention parity (pos = 64)
    {
        Mc5Runner cpu_long, hip_long;
        RunnerOptions c_opts; c_opts.max_ctx = 96; c_opts.cpu_only = true;
        RunnerOptions h_opts; h_opts.max_ctx = 96; h_opts.vram_reserve_mib = 1792;
        check(cpu_long.init(model, c_opts, err) && hip_long.init(model, h_opts, err),
              "hip(long-ctx): init");
        std::vector<float> lc, lh;
        bool ok_c = true, ok_h = true;
        for (int p = 0; p < 65; ++p) {
            const int32_t tok = (int32_t)((p * 7 + 3) % 64);
            ok_c = ok_c && cpu_long.forward_token(tok, p, lc, err);
            ok_h = ok_h && hip_long.forward_token(tok, p, lh, err);
        }
        check(ok_c && ok_h, "hip(long-ctx): 65-token online-softmax forward passes");
        const double cos64 = cosine_similarity(lc, lh);
        std::printf("    hip(long-ctx pos=64) vs cpu cos=%.8f\n", cos64);
        check(cos64 > 0.99999, "hip(long-ctx): pos=64 cos > 0.99999 vs CPU reference");
    }
#endif

    std::error_code ec;
    std::filesystem::remove(path, ec);

    std::printf(g_fail == 0 ? "ALL PASSED\n" : "%d FAILED\n", g_fail);
    return g_fail == 0 ? 0 : 1;
}
