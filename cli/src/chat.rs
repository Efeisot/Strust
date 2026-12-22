//! `strust chat`: native streaming terminal chat client for any OpenAI / Strust server.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct ChatOptions {
    pub url: String,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub system: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub prompt: Option<String>,
}

impl Default for ChatOptions {
    fn default() -> Self {
        Self {
            url: std::env::var("STRATA_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string()),
            model: None,
            api_key: std::env::var("STRATA_API_KEY").ok(),
            system: None,
            temperature: None,
            max_tokens: None,
            prompt: None,
        }
    }
}

fn print_help() {
    println!(
        "strust chat — native streaming terminal chat client\n\n\
         USAGE:\n\
           strust chat [OPTIONS]\n\n\
         OPTIONS:\n\
           --url URL            Server base URL (default: $STRATA_URL or http://127.0.0.1:8080)\n\
           --model ID           Model ID (auto-detected from /v1/models if omitted)\n\
           --api-key KEY        Optional Bearer token (or $STRATA_API_KEY)\n\
           --system TEXT        Optional system prompt\n\
           --temp FLOAT         Sampling temperature\n\
           --max-tokens N       Max tokens per reply\n\
           --prompt TEXT        Send one prompt non-interactively and exit\n\
           -h, --help           Show this help\n\n\
         INTERACTIVE COMMANDS:\n\
           /clear               Clear conversation history\n\
           /quit, /exit         Exit chat"
    );
}

fn parse(args: &[OsString]) -> Result<Option<ChatOptions>, String> {
    let mut opts = ChatOptions::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_string_lossy();
        match arg.as_ref() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "--url" => {
                i += 1;
                opts.url = args
                    .get(i)
                    .ok_or("--url requires a value")?
                    .to_string_lossy()
                    .trim_end_matches('/')
                    .to_string();
            }
            "--model" => {
                i += 1;
                opts.model = Some(
                    args.get(i)
                        .ok_or("--model requires a value")?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            "--api-key" => {
                i += 1;
                opts.api_key = Some(
                    args.get(i)
                        .ok_or("--api-key requires a value")?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            "--system" => {
                i += 1;
                opts.system = Some(
                    args.get(i)
                        .ok_or("--system requires a value")?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            "--temp" | "--temperature" => {
                i += 1;
                let v = args.get(i).ok_or("--temp requires a value")?.to_string_lossy();
                opts.temperature = Some(v.parse::<f64>().map_err(|_| format!("invalid --temp: {v}"))?);
            }
            "--max-tokens" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or("--max-tokens requires a value")?
                    .to_string_lossy();
                opts.max_tokens = Some(
                    v.parse::<u32>()
                        .map_err(|_| format!("invalid --max-tokens: {v}"))?,
                );
            }
            "--prompt" | "-p" => {
                i += 1;
                opts.prompt = Some(
                    args.get(i)
                        .ok_or("--prompt requires a value")?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            other => return Err(format!("unknown option for chat: {other}")),
        }
        i += 1;
    }
    Ok(Some(opts))
}

fn detect_model(agent: &ureq::Agent, opts: &ChatOptions) -> String {
    if let Some(ref m) = opts.model {
        return m.clone();
    }
    let endpoint = format!("{}/v1/models", opts.url.trim_end_matches('/'));
    let mut req = agent.get(&endpoint).timeout(Duration::from_secs(3));
    if let Some(ref key) = opts.api_key {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }
    if let Ok(resp) = req.call() {
        if let Ok(text) = resp.into_string() {
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if let Some(id) = val
                    .get("data")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|item| item.get("id"))
                    .and_then(Value::as_str)
                {
                    return id.to_string();
                }
            }
        }
    }
    "default".to_string()
}

fn stream_completion(
    agent: &ureq::Agent,
    opts: &ChatOptions,
    model: &str,
    messages: &[Value],
) -> Result<String, String> {
    let endpoint = format!("{}/v1/chat/completions", opts.url.trim_end_matches('/'));
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
    });
    if let Some(t) = opts.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(mt) = opts.max_tokens {
        body["max_tokens"] = json!(mt);
    }
    let mut req = agent
        .post(&endpoint)
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(300));
    if let Some(ref key) = opts.api_key {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }
    let resp = req
        .send_string(&body.to_string())
        .map_err(|e| format!("request to {endpoint} failed: {e}"))?;

    let mut reader = BufReader::new(resp.into_reader());
    let mut line = String::new();
    let mut full_content = String::new();
    let mut in_reasoning = false;
    let mut stdout = io::stdout();

    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("stream read error: {e}"))?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if !trimmed.starts_with("data:") {
            continue;
        }
        let payload = trimmed.trim_start_matches("data:").trim();
        if payload == "[DONE]" {
            break;
        }
        let Ok(val) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        let delta = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
            .and_then(|c| c.get("delta"));
        let Some(delta) = delta else { continue };

        if let Some(rc) = delta.get("reasoning_content").and_then(Value::as_str) {
            if !rc.is_empty() {
                if !in_reasoning {
                    let _ = write!(stdout, "\x1b[2m<think>\n");
                    in_reasoning = true;
                }
                let _ = write!(stdout, "{rc}");
                let _ = stdout.flush();
            }
        }
        if let Some(content) = delta.get("content").and_then(Value::as_str) {
            if !content.is_empty() {
                if in_reasoning {
                    let _ = write!(stdout, "\n</think>\x1b[0m\n");
                    in_reasoning = false;
                }
                let _ = write!(stdout, "{content}");
                let _ = stdout.flush();
                full_content.push_str(content);
            }
        }
    }
    if in_reasoning {
        let _ = write!(stdout, "\n</think>\x1b[0m");
    }
    let _ = writeln!(stdout);
    let _ = stdout.flush();
    Ok(full_content)
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let opts = match parse(args) {
        Ok(Some(o)) => o,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust chat: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let agent = ureq::AgentBuilder::new().build();
    let model = detect_model(&agent, &opts);

    let mut messages: Vec<Value> = Vec::new();
    if let Some(ref sys) = opts.system {
        messages.push(json!({"role": "system", "content": sys}));
    }

    if let Some(ref prompt) = opts.prompt {
        messages.push(json!({"role": "user", "content": prompt}));
        return match stream_completion(&agent, &opts, &model, &messages) {
            Ok(_) => Some(ExitCode::SUCCESS),
            Err(e) => {
                eprintln!("strust chat: {e}");
                Some(ExitCode::from(1))
            }
        };
    }

    println!("\x1b[1;36mStrust Chat\x1b[0m  server={}  model={}", opts.url, model);
    println!("\x1b[2mType your message and press Enter. Commands: /clear, /quit\x1b[0m\n");

    let stdin = io::stdin();
    let mut input = String::new();
    loop {
        print!("\x1b[1;32mYou>\x1b[0m ");
        let _ = io::stdout().flush();
        input.clear();
        match stdin.read_line(&mut input) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("strust chat: stdin error: {e}");
                return Some(ExitCode::from(1));
            }
        }
        let text = input.trim();
        if text.is_empty() {
            continue;
        }
        if matches!(text, "/quit" | "/exit" | "exit" | "quit") {
            break;
        }
        if text == "/clear" {
            messages.clear();
            if let Some(ref sys) = opts.system {
                messages.push(json!({"role": "system", "content": sys}));
            }
            println!("\x1b[2m(conversation cleared)\x1b[0m");
            continue;
        }
        messages.push(json!({"role": "user", "content": text}));
        print!("\x1b[1;34mStrust>\x1b[0m ");
        let _ = io::stdout().flush();
        match stream_completion(&agent, &opts, &model, &messages) {
            Ok(reply) => {
                messages.push(json!({"role": "assistant", "content": reply}));
            }
            Err(e) => {
                eprintln!("\n\x1b[31merror: {e}\x1b[0m");
                messages.pop();
            }
        }
        println!();
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chat_flags() {
        let args: Vec<OsString> = [
            "--url",
            "http://127.0.0.1:9090/",
            "--model",
            "minicpm5",
            "--temp",
            "0.2",
            "--max-tokens",
            "256",
            "--prompt",
            "hello",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let opts = parse(&args).unwrap().unwrap();
        assert_eq!(opts.url, "http://127.0.0.1:9090");
        assert_eq!(opts.model.as_deref(), Some("minicpm5"));
        assert_eq!(opts.temperature, Some(0.2));
        assert_eq!(opts.max_tokens, Some(256));
        assert_eq!(opts.prompt.as_deref(), Some("hello"));
    }
}
