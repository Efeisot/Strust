// mc5_server.hpp — Zero-dependency POSIX HTTP+SSE server for strata-minicpm5.
// Speaks OpenAI /v1/chat/completions (streaming & non-streaming), /v1/models, /health,
// plus Strata v1 /v1/telemetry and /v1/activity so Strust CLI & Flutter mobile connect directly.
#pragma once

#include "mc5_hip.hpp"

#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <deque>
#include <mutex>
#include <random>
#include <sstream>
#include <string>
#include <vector>

namespace strata::mc5 {

namespace json_mini {

inline std::string escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof buf, "\\u%04x", c);
                    out += buf;
                } else {
                    out.push_back((char)c);
                }
        }
    }
    return out;
}

inline std::string get_string(const std::string& body, const std::string& key, const std::string& def = "") {
    const std::string needle = "\"" + key + "\"";
    size_t pos = body.find(needle);
    if (pos == std::string::npos) return def;
    pos = body.find(':', pos + needle.size());
    if (pos == std::string::npos) return def;
    ++pos;
    while (pos < body.size() && (body[pos] == ' ' || body[pos] == '\t' || body[pos] == '\r' || body[pos] == '\n')) ++pos;
    if (pos >= body.size() || body[pos] != '"') return def;
    ++pos;
    std::string out;
    while (pos < body.size() && body[pos] != '"') {
        if (body[pos] == '\\' && pos + 1 < body.size()) {
            ++pos;
            switch (body[pos]) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                default: out.push_back(body[pos]); break;
            }
        } else {
            out.push_back(body[pos]);
        }
        ++pos;
    }
    return out;
}

inline double get_number(const std::string& body, const std::string& key, double def) {
    const std::string needle = "\"" + key + "\"";
    size_t pos = body.find(needle);
    if (pos == std::string::npos) return def;
    pos = body.find(':', pos + needle.size());
    if (pos == std::string::npos) return def;
    ++pos;
    while (pos < body.size() && (body[pos] == ' ' || body[pos] == '\t')) ++pos;
    char* end = nullptr;
    const double v = std::strtod(body.c_str() + pos, &end);
    return end != body.c_str() + pos ? v : def;
}

inline bool get_bool(const std::string& body, const std::string& key, bool def) {
    const std::string needle = "\"" + key + "\"";
    size_t pos = body.find(needle);
    if (pos == std::string::npos) return def;
    pos = body.find(':', pos + needle.size());
    if (pos == std::string::npos) return def;
    ++pos;
    while (pos < body.size() && (body[pos] == ' ' || body[pos] == '\t')) ++pos;
    if (body.compare(pos, 4, "true") == 0) return true;
    if (body.compare(pos, 5, "false") == 0) return false;
    return def;
}

// Concatenate message contents from OpenAI "messages":[{role,content},...]
inline std::string extract_prompt(const std::string& body) {
    std::string prompt;
    size_t pos = body.find("\"messages\"");
    if (pos == std::string::npos) {
        return get_string(body, "prompt", "Hello");
    }
    while ((pos = body.find("\"content\"", pos)) != std::string::npos) {
        pos = body.find(':', pos + 9);
        if (pos == std::string::npos) break;
        ++pos;
        while (pos < body.size() && (body[pos] == ' ' || body[pos] == '\t' || body[pos] == '\n' || body[pos] == '\r')) ++pos;
        if (pos >= body.size() || body[pos] != '"') continue;
        ++pos;
        std::string chunk;
        while (pos < body.size() && body[pos] != '"') {
            if (body[pos] == '\\' && pos + 1 < body.size()) {
                ++pos;
                switch (body[pos]) {
                    case 'n': chunk.push_back('\n'); break;
                    case 't': chunk.push_back('\t'); break;
                    case '"': chunk.push_back('"'); break;
                    case '\\': chunk.push_back('\\'); break;
                    default: chunk.push_back(body[pos]); break;
                }
            } else {
                chunk.push_back(body[pos]);
            }
            ++pos;
        }
        if (!prompt.empty()) prompt += "\n";
        prompt += chunk;
    }
    return prompt.empty() ? "Hello" : prompt;
}

}  // namespace json_mini

struct ServerConfig {
    std::string host = "127.0.0.1";
    int port = 8080;
    std::string served_model_name = "minicpm5-15b-a2.5b";
    int default_max_tokens = 128;
};

struct ActivityRecord {
    int seq = 0;
    std::string at;
    std::string request_id;
    std::string event;
    std::string outcome;
};

class Mc5Server {
public:
    Mc5Server(const Mc5Model& model, Mc5Runner& runner, ServerConfig cfg)
        : model_(model), runner_(runner), cfg_(std::move(cfg)) {}

    bool serve(std::atomic<bool>& stop_flag, std::string& err) {
        int srv = socket(AF_INET, SOCK_STREAM, 0);
        if (srv < 0) {
            err = "socket() failed";
            return false;
        }
        int opt = 1;
        setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));

        sockaddr_in addr{};
        addr.sin_family = AF_INET;
        addr.sin_port = htons((uint16_t)cfg_.port);
        if (inet_pton(AF_INET, cfg_.host.c_str(), &addr.sin_addr) <= 0) {
            addr.sin_addr.s_addr = INADDR_ANY;
        }
        if (bind(srv, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) < 0) {
            close(srv);
            err = "bind() failed on " + cfg_.host + ":" + std::to_string(cfg_.port);
            return false;
        }
        if (listen(srv, 16) < 0) {
            close(srv);
            err = "listen() failed";
            return false;
        }

        // Set short accept timeout so stop_flag terminates promptly.
        timeval tv{};
        tv.tv_sec = 0;
        tv.tv_usec = 250000;
        setsockopt(srv, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));

        std::printf("strata-minicpm5 listening on http://%s:%d (model=%s, backend=%s)\n",
                    cfg_.host.c_str(), cfg_.port, cfg_.served_model_name.c_str(),
                    runner_.stats().using_hip ? runner_.stats().hip_arch.c_str() : "cpu");
        std::fflush(stdout);

        while (!stop_flag.load()) {
            sockaddr_in cli{};
            socklen_t clen = sizeof(cli);
            int fd = accept(srv, reinterpret_cast<sockaddr*>(&cli), &clen);
            if (fd < 0) continue;
            handle_client(fd);
            close(fd);
        }
        close(srv);
        return true;
    }

private:
    const Mc5Model& model_;
    Mc5Runner& runner_;
    ServerConfig cfg_;
    std::mutex mu_;
    int next_seq_ = 1;
    int req_count_ = 0;
    uint64_t total_generated_ = 0;
    uint64_t total_prompt_tokens_ = 0;
    double last_decode_tok_s_ = 0.0;
    double last_prefill_tok_s_ = 0.0;
    std::string slot_state_ = "idle";
    std::deque<ActivityRecord> activity_;

    static std::string now_iso() {
        std::time_t t = std::time(nullptr);
        char buf[32];
        std::strftime(buf, sizeof buf, "%H:%M:%S", std::gmtime(&t));
        return buf;
    }

    void record_event(const std::string& rid, const std::string& ev, const std::string& outcome = "") {
        std::lock_guard<std::mutex> lk(mu_);
        ActivityRecord r;
        r.seq = next_seq_++;
        r.at = now_iso();
        r.request_id = rid;
        r.event = ev;
        r.outcome = outcome;
        activity_.push_back(std::move(r));
        while (activity_.size() > 64) activity_.pop_front();
    }

    static bool send_all(int fd, const std::string& data) {
        size_t sent = 0;
        while (sent < data.size()) {
            ssize_t n = send(fd, data.data() + sent, data.size() - sent, MSG_NOSIGNAL);
            if (n <= 0) return false;
            sent += (size_t)n;
        }
        return true;
    }

    static void send_json(int fd, int status, const std::string& status_text, const std::string& body) {
        std::ostringstream oss;
        oss << "HTTP/1.1 " << status << " " << status_text << "\r\n"
            << "Content-Type: application/json\r\n"
            << "Access-Control-Allow-Origin: *\r\n"
            << "Content-Length: " << body.size() << "\r\n"
            << "Connection: close\r\n\r\n"
            << body;
        send_all(fd, oss.str());
    }

    static bool read_request(int fd, std::string& method, std::string& path, std::string& body) {
        std::string buf;
        buf.reserve(4096);
        char tmp[4096];
        size_t header_end = std::string::npos;
        while (header_end == std::string::npos && buf.size() < 1024 * 1024) {
            ssize_t n = recv(fd, tmp, sizeof(tmp), 0);
            if (n <= 0) return false;
            buf.append(tmp, (size_t)n);
            header_end = buf.find("\r\n\r\n");
        }
        if (header_end == std::string::npos) return false;
        const std::string headers = buf.substr(0, header_end);
        body = buf.substr(header_end + 4);

        std::istringstream first(headers);
        first >> method >> path;
        const size_t q = path.find('?');
        if (q != std::string::npos) path.resize(q);

        const bool is_chunked = headers.find("Transfer-Encoding: chunked") != std::string::npos ||
                                headers.find("transfer-encoding: chunked") != std::string::npos;
        if (is_chunked) {
            while (body.find("0\r\n\r\n") == std::string::npos && body.size() < 4 * 1024 * 1024) {
                ssize_t n = recv(fd, tmp, sizeof(tmp), 0);
                if (n <= 0) break;
                body.append(tmp, (size_t)n);
            }
            std::string decoded;
            size_t p = 0;
            while (p < body.size()) {
                size_t crlf = body.find("\r\n", p);
                if (crlf == std::string::npos) break;
                const unsigned long len = std::strtoul(body.substr(p, crlf - p).c_str(), nullptr, 16);
                if (len == 0) break;
                p = crlf + 2;
                if (p + len > body.size()) break;
                decoded.append(body, p, len);
                p += len + 2;
            }
            body = std::move(decoded);
        } else {
            size_t content_length = 0;
            size_t cl_pos = headers.find("Content-Length:");
            if (cl_pos == std::string::npos) cl_pos = headers.find("content-length:");
            if (cl_pos != std::string::npos) {
                content_length = (size_t)std::strtoull(headers.c_str() + cl_pos + 15, nullptr, 10);
            }
            while (body.size() < content_length && body.size() < 4 * 1024 * 1024) {
                ssize_t n = recv(fd, tmp, sizeof(tmp), 0);
                if (n <= 0) break;
                body.append(tmp, (size_t)n);
            }
        }
        return true;
    }

    void handle_client(int fd) {
        std::string method, path, body;
        if (!read_request(fd, method, path, body)) return;

        if (method == "OPTIONS") {
            send_all(fd,
                     "HTTP/1.1 204 No Content\r\n"
                     "Access-Control-Allow-Origin: *\r\n"
                     "Access-Control-Allow-Headers: *\r\n"
                     "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n"
                     "Connection: close\r\n\r\n");
            return;
        }
        if (path == "/health") {
            send_json(fd, 200, "OK", "{\"status\":\"ok\"}");
            return;
        }
        if (path == "/v1/models") {
            std::ostringstream oss;
            oss << "{\"object\":\"list\",\"data\":[{\"id\":\"" << json_mini::escape(cfg_.served_model_name)
                << "\",\"object\":\"model\",\"owned_by\":\"strust\"}]}";
            send_json(fd, 200, "OK", oss.str());
            return;
        }
        if (path == "/v1/telemetry") {
            const auto& st = runner_.stats();
            std::lock_guard<std::mutex> lk(mu_);
            const uint64_t ram_total = st.ram_total_mib * 1024ull * 1024ull;
            const uint64_t ram_used = (model_.total_tensor_bytes > (st.vram_used_mib * 1024ull * 1024ull))
                                          ? (model_.total_tensor_bytes - st.vram_used_mib * 1024ull * 1024ull)
                                          : 0;
            std::ostringstream act;
            act << "{\"last_seq\":" << (next_seq_ - 1) << ",\"events\":[";
            for (size_t i = 0; i < activity_.size(); ++i) {
                if (i > 0) act << ",";
                const auto& e = activity_[i];
                act << "{\"seq\":" << e.seq
                    << ",\"at\":\"" << json_mini::escape(e.at) << "\""
                    << ",\"request_id\":\"" << json_mini::escape(e.request_id) << "\""
                    << ",\"event\":\"" << json_mini::escape(e.event) << "\""
                    << ",\"outcome\":" << (e.outcome.empty() ? "null" : ("\"" + json_mini::escape(e.outcome) + "\""))
                    << "}";
            }
            act << "]}";

            std::ostringstream oss;
            oss << "{\"schema_version\":1,"
                << "\"model\":{\"id\":\"" << json_mini::escape(cfg_.served_model_name)
                << "\",\"name\":\"" << json_mini::escape(cfg_.served_model_name)
                << "\",\"loaded\":true,\"context\":" << runner_.max_ctx() << "},"
                << "\"work\":{\"slots_effective\":1,\"slots\":[{\"slot\":0,\"state\":\"" << slot_state_
                << "\",\"generated\":" << total_generated_ << ",\"tok_s\":" << last_decode_tok_s_
                << "}],\"requests\":[]},"
                << "\"rates\":{\"answer_tok_s\":" << last_decode_tok_s_
                << ",\"decode_tok_s\":" << last_decode_tok_s_
                << ",\"prefill_tok_s\":" << last_prefill_tok_s_ << "},"
                << "\"ram\":{\"used\":" << ram_used << ",\"total\":" << ram_total
                << ",\"used_bytes\":" << ram_used << ",\"total_bytes\":" << ram_total << "},"
                << "\"topology\":{\"mode\":\"" << (st.using_hip ? "single" : "cpu")
                << "\",\"gpu_count\":" << (st.using_hip ? 1 : 0) << "},"
                << "\"activity\":" << act.str() << ","
                << "\"totals\":{\"requests\":" << req_count_
                << ",\"tokens\":" << total_generated_
                << ",\"output_tokens\":" << total_generated_
                << ",\"prompt_tokens\":" << total_prompt_tokens_ << "}}";
            send_json(fd, 200, "OK", oss.str());
            return;
        }
        if (path == "/v1/activity") {
            std::lock_guard<std::mutex> lk(mu_);
            std::ostringstream oss;
            oss << "{\"last_seq\":" << (next_seq_ - 1) << ",\"events\":[";
            for (size_t i = 0; i < activity_.size(); ++i) {
                if (i > 0) oss << ",";
                const auto& e = activity_[i];
                oss << "{\"seq\":" << e.seq
                    << ",\"at\":\"" << json_mini::escape(e.at) << "\""
                    << ",\"request_id\":\"" << json_mini::escape(e.request_id) << "\""
                    << ",\"event\":\"" << json_mini::escape(e.event) << "\""
                    << ",\"outcome\":" << (e.outcome.empty() ? "null" : ("\"" + json_mini::escape(e.outcome) + "\""))
                    << "}";
            }
            oss << "]}";
            send_json(fd, 200, "OK", oss.str());
            return;
        }
        if (method == "POST" && path == "/v1/chat/completions") {
            handle_chat(fd, body);
            return;
        }
        send_json(fd, 404, "Not Found", "{\"error\":\"not found\"}");
    }

    void handle_chat(int fd, const std::string& body) {
        const std::string prompt = json_mini::extract_prompt(body);
        const bool stream = json_mini::get_bool(body, "stream", false);
        int max_tokens = (int)json_mini::get_number(body, "max_tokens", cfg_.default_max_tokens);
        max_tokens = std::clamp(max_tokens, 1, std::max(1, runner_.max_ctx() - 2));

        SamplingParams sp;
        sp.temperature = (float)json_mini::get_number(body, "temperature", 0.0);
        sp.top_p = (float)json_mini::get_number(body, "top_p", 1.0);
        sp.top_k = (int)json_mini::get_number(body, "top_k", 0);
        sp.repeat_penalty = (float)json_mini::get_number(body, "repeat_penalty", 1.0);
        sp.seed = (int)json_mini::get_number(body, "seed", -1);

        int req_id_num = 0;
        {
            std::lock_guard<std::mutex> lk(mu_);
            req_id_num = ++req_count_;
            slot_state_ = "decode";
        }
        const std::string rid = "req-" + std::to_string(req_id_num);
        record_event(rid, "started");

        std::vector<int32_t> tokens = model_.encode_text(prompt);
        if ((int)tokens.size() >= runner_.max_ctx() - 1) {
            tokens.resize((size_t)runner_.max_ctx() - 2);
        }
        if (tokens.empty()) tokens.push_back(0);

        runner_.reset_kv();
        std::vector<float> logits;
        std::string err;

        const auto t_pp0 = std::chrono::steady_clock::now();
        for (size_t i = 0; i < tokens.size(); ++i) {
            if (!runner_.forward_token(tokens[i], (int)i, logits, err)) {
                record_event(rid, "failed", "error");
                std::lock_guard<std::mutex> lk(mu_);
                slot_state_ = "idle";
                send_json(fd, 500, "Internal Server Error",
                          "{\"error\":\"" + json_mini::escape(err) + "\"}");
                return;
            }
        }
        const auto t_pp1 = std::chrono::steady_clock::now();
        const double pp_ms = std::max(0.001, std::chrono::duration<double, std::milli>(t_pp1 - t_pp0).count());
        const double pp_tok_s = (double)tokens.size() * 1000.0 / pp_ms;

        if (stream) {
            send_all(fd,
                     "HTTP/1.1 200 OK\r\n"
                     "Content-Type: text/event-stream\r\n"
                     "Cache-Control: no-cache\r\n"
                     "Access-Control-Allow-Origin: *\r\n"
                     "Connection: close\r\n\r\n");
        }

        std::mt19937 rng(sp.seed >= 0 ? (uint32_t)sp.seed : (uint32_t)std::random_device{}());
        std::vector<int32_t> history = tokens;
        std::string full_text;
        int generated = 0;
        int pos = (int)tokens.size();
        const auto t_tg0 = std::chrono::steady_clock::now();

        for (int step = 0; step < max_tokens && pos < runner_.max_ctx(); ++step) {
            const int32_t next_id = sample_token(logits, history, sp, rng);
            if (next_id == model_.cfg.eos_token_id && step > 0) break;
            const std::string piece = model_.decode_token(next_id);
            full_text += piece;
            history.push_back(next_id);
            ++generated;

            if (stream) {
                std::ostringstream ev;
                ev << "data: {\"id\":\"" << rid << "\",\"object\":\"chat.completion.chunk\",\"model\":\""
                   << json_mini::escape(cfg_.served_model_name) << "\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\""
                   << json_mini::escape(piece) << "\"},\"finish_reason\":null}]}\n\n";
                if (!send_all(fd, ev.str())) break;
            }
            if (step + 1 < max_tokens && pos + 1 < runner_.max_ctx()) {
                if (!runner_.forward_token(next_id, pos, logits, err)) break;
                ++pos;
            }
        }
        const auto t_tg1 = std::chrono::steady_clock::now();
        const double tg_ms = std::max(0.001, std::chrono::duration<double, std::milli>(t_tg1 - t_tg0).count());
        const double tg_tok_s = generated > 0 ? ((double)generated * 1000.0 / tg_ms) : 0.0;

        {
            std::lock_guard<std::mutex> lk(mu_);
            slot_state_ = "idle";
            total_generated_ += (uint64_t)generated;
            total_prompt_tokens_ += (uint64_t)tokens.size();
            last_prefill_tok_s_ = pp_tok_s;
            last_decode_tok_s_ = tg_tok_s;
        }
        record_event(rid, "completed", "ok");

        if (stream) {
            std::ostringstream tail;
            tail << "data: {\"id\":\"" << rid << "\",\"object\":\"chat.completion.chunk\",\"model\":\""
                 << json_mini::escape(cfg_.served_model_name) << "\",\"choices\":[{\"index\":0,\"delta\":{},"
                 << "\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":" << tokens.size()
                 << ",\"completion_tokens\":" << generated
                 << ",\"total_tokens\":" << (tokens.size() + generated) << "}}\n\n"
                 << "data: [DONE]\n\n";
            send_all(fd, tail.str());
        } else {
            std::ostringstream resp;
            resp << "{\"id\":\"" << rid << "\",\"object\":\"chat.completion\",\"model\":\""
                 << json_mini::escape(cfg_.served_model_name)
                 << "\",\"choices\":[{\"index\":0,\"message\":{\"role\":\"assistant\",\"content\":\""
                 << json_mini::escape(full_text) << "\"},\"finish_reason\":\"stop\"}],"
                 << "\"usage\":{\"prompt_tokens\":" << tokens.size()
                 << ",\"completion_tokens\":" << generated
                 << ",\"total_tokens\":" << (tokens.size() + generated) << "},"
                 << "\"timings\":{\"prompt_n\":" << tokens.size()
                 << ",\"prompt_per_second\":" << pp_tok_s
                 << ",\"predicted_n\":" << generated
                 << ",\"predicted_per_second\":" << tg_tok_s << "}}";
            send_json(fd, 200, "OK", resp.str());
        }
    }
};

}  // namespace strata::mc5
