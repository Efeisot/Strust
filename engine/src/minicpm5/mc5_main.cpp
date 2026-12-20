// mc5_main.cpp — Standalone CLI & OpenAI HTTP+SSE server for MiniCPM5-15B-A2.5B (strata-minicpm5).
#include "mc5_hip.hpp"
#include "mc5_server.hpp"

#include <atomic>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <sstream>
#include <string>
#include <vector>

namespace {
std::atomic<bool> g_stop{false};
void on_signal(int) { g_stop.store(true); }

std::vector<int32_t> parse_tokens_csv(const std::string& s) {
    std::vector<int32_t> out;
    std::istringstream iss(s);
    std::string tok;
    while (std::getline(iss, tok, ',')) {
        if (!tok.empty()) out.push_back((int32_t)std::strtol(tok.c_str(), nullptr, 10));
    }
    return out;
}

void print_usage() {
    std::printf(
        "strata-minicpm5 --model PATH [options]\n"
        "  --model PATH              Path to MiniCPM5 GGUF (F32/F16/BF16/Q8_0/Q4_K/Q6_K)\n"
        "  --tokens \"1,2,3\"          Run raw token IDs\n"
        "  --chat TEXT               Run text prompt\n"
        "  --gen N                   Max tokens to generate (default: 32)\n"
        "  --bench                   Print prefill/decode tok/s benchmark\n"
        "  --port PORT               Start built-in OpenAI+Strata HTTP+SSE server\n"
        "  --host HOST               Bind address (default: 127.0.0.1)\n"
        "  --served-model-name NAME  Model name reported by /v1/models\n"
        "  --ctx N                   Max context length (default: 2048)\n"
        "  --temp F                  Sampling temperature (0 = greedy)\n"
        "  --top-p F                 Top-p nucleus sampling\n"
        "  --top-k N                 Top-k cutoff\n"
        "  --repeat-penalty F        Repetition penalty\n"
        "  --seed N                  RNG seed (-1 = random)\n"
        "  --vram-mib N              Hard VRAM budget cap (desktop safety)\n"
        "  --vram-reserve-mib N      VRAM reserve for desktop compositor\n"
        "  --gpu-usage-limit 1..100  GPU duty-cycle limiter percent\n"
        "  --device N                HIP device index (default: 0)\n"
        "  --cpu-only                Force CPU reference backend\n");
}
}  // namespace

int main(int argc, char** argv) {
    using namespace strata::mc5;

    std::string model_path;
    std::string tokens_csv;
    std::string chat_prompt;
    int gen_n = 32;
    bool bench = false;
    int port = 0;
    std::string host = "127.0.0.1";
    std::string served_name = "minicpm5-15b-a2.5b";
    RunnerOptions opts;
    SamplingParams sp;

    for (int i = 1; i < argc; ++i) {
        std::string a = argv[i];
        auto next = [&]() -> const char* { return (i + 1 < argc) ? argv[++i] : ""; };
        if (a == "--help" || a == "-h") { print_usage(); return 0; }
        else if (a == "--model") model_path = next();
        else if (a == "--tokens") tokens_csv = next();
        else if (a == "--chat") chat_prompt = next();
        else if (a == "--gen") gen_n = std::atoi(next());
        else if (a == "--bench") bench = true;
        else if (a == "--port") port = std::atoi(next());
        else if (a == "--host") host = next();
        else if (a == "--served-model-name") served_name = next();
        else if (a == "--ctx") opts.max_ctx = std::atoi(next());
        else if (a == "--temp") sp.temperature = (float)std::atof(next());
        else if (a == "--top-p") sp.top_p = (float)std::atof(next());
        else if (a == "--top-k") sp.top_k = std::atoi(next());
        else if (a == "--repeat-penalty") sp.repeat_penalty = (float)std::atof(next());
        else if (a == "--seed") sp.seed = std::atoi(next());
        else if (a == "--vram-mib") opts.vram_cap_mib = (uint64_t)std::strtoull(next(), nullptr, 10);
        else if (a == "--vram-reserve-mib") opts.vram_reserve_mib = (uint64_t)std::strtoull(next(), nullptr, 10);
        else if (a == "--gpu-usage-limit") opts.gpu_usage_limit = std::atoi(next());
        else if (a == "--device") opts.device_id = std::atoi(next());
        else if (a == "--cpu-only") opts.cpu_only = true;
        else {
            std::fprintf(stderr, "strata-minicpm5: unknown option %s\n", a.c_str());
            return 2;
        }
    }

    if (model_path.empty()) {
        print_usage();
        return 2;
    }

    Mc5Model model;
    std::string err;
    if (!model.load(model_path, err)) {
        std::fprintf(stderr, "strata-minicpm5: load failed: %s\n", err.c_str());
        return 1;
    }

    Mc5Runner runner;
    if (!runner.init(model, opts, err)) {
        std::fprintf(stderr, "strata-minicpm5: init failed: %s\n", err.c_str());
        return 1;
    }

    const auto& st = runner.stats();
    std::fprintf(stderr,
                 "strata-minicpm5: backend=%s (%s) experts=%d/%d GPU (%d CPU offload) vram=%llu/%llu MiB limit=%d%% — %s\n",
                 st.using_hip ? st.hip_arch.c_str() : "cpu",
                 st.device_name.c_str(),
                 st.experts_on_gpu, st.experts_total, st.experts_on_cpu,
                 (unsigned long long)st.vram_used_mib,
                 (unsigned long long)st.vram_budget_mib,
                 st.gpu_usage_limit,
                 st.plan_note.c_str());

    if (port > 0) {
        std::signal(SIGINT, on_signal);
        std::signal(SIGTERM, on_signal);
        ServerConfig scfg;
        scfg.host = host;
        scfg.port = port;
        scfg.served_model_name = served_name;
        scfg.default_max_tokens = gen_n;
        Mc5Server server(model, runner, scfg);
        if (!server.serve(g_stop, err)) {
            std::fprintf(stderr, "strata-minicpm5: server error: %s\n", err.c_str());
            return 1;
        }
        return 0;
    }

    std::vector<int32_t> prompt_ids;
    if (!tokens_csv.empty()) prompt_ids = parse_tokens_csv(tokens_csv);
    else if (!chat_prompt.empty()) prompt_ids = model.encode_text(chat_prompt);
    else prompt_ids = {model.cfg.bos_token_id};
    if (prompt_ids.empty()) prompt_ids.push_back(0);

    std::vector<float> logits;
    const auto t0 = std::chrono::steady_clock::now();
    for (size_t i = 0; i < prompt_ids.size(); ++i) {
        if (!runner.forward_token(prompt_ids[i], (int)i, logits, err)) {
            std::fprintf(stderr, "strata-minicpm5: forward failed: %s\n", err.c_str());
            return 1;
        }
    }
    const auto t1 = std::chrono::steady_clock::now();

    std::mt19937 rng(sp.seed >= 0 ? (uint32_t)sp.seed : (uint32_t)std::random_device{}());
    std::vector<int32_t> history = prompt_ids;
    int pos = (int)prompt_ids.size();
    int generated = 0;

    const auto tg0 = std::chrono::steady_clock::now();
    for (int step = 0; step < gen_n && pos < opts.max_ctx; ++step) {
        const int32_t next_id = sample_token(logits, history, sp, rng);
        if (!bench) {
            std::printf("%s", model.decode_token(next_id).c_str());
            std::fflush(stdout);
        }
        history.push_back(next_id);
        ++generated;
        if (next_id == model.cfg.eos_token_id && step > 0) break;
        if (step + 1 < gen_n && pos + 1 < opts.max_ctx) {
            if (!runner.forward_token(next_id, pos, logits, err)) {
                std::fprintf(stderr, "\nstrata-minicpm5: forward failed: %s\n", err.c_str());
                return 1;
            }
            ++pos;
        }
    }
    const auto tg1 = std::chrono::steady_clock::now();
    if (!bench) std::printf("\n");

    const double pp_ms = std::max(0.001, std::chrono::duration<double, std::milli>(t1 - t0).count());
    const double tg_ms = std::max(0.001, std::chrono::duration<double, std::milli>(tg1 - tg0).count());
    std::fprintf(stderr, "pp: %zu tok (%.1f tok/s) | tg: %d tok (%.1f tok/s)\n",
                 prompt_ids.size(), (double)prompt_ids.size() * 1000.0 / pp_ms,
                 generated, generated > 0 ? (double)generated * 1000.0 / tg_ms : 0.0);
    return 0;
}
