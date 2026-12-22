//! `strust status`: native server & GPU telemetry snapshot (human ANSI table and `--json`).

use std::ffi::OsString;
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::client::{fetch_json, resolve_target, snapshot, use_color, SnapshotError};

struct Options {
    url: Option<String>,
    connection: Option<String>,
    credential_env: Option<String>,
    timeout: Option<f64>,
    output: String,
    color: String,
    json: bool,
    help: bool,
}

fn print_help() {
    println!(
        "strust status — show server & GPU telemetry snapshot\n\n\
         USAGE:\n\
           strust status [OPTIONS]\n\n\
         OPTIONS:\n\
           --url URL               Server base URL (default: $STRATA_URL or http://127.0.0.1:8080)\n\
           --connection NAME       Saved connection name (or $STRATA_CONNECTION)\n\
           --credential-env VAR    Environment variable holding the Bearer token\n\
           --timeout SECONDS       Request timeout in seconds (0 < t <= 30)\n\
           --output human|json     Output format (default: human)\n\
           --color auto|always|never  ANSI color output (default: auto)\n\
           --json                  Shorthand for --output json\n\
           --quiet                 Accepted for compatibility\n\
           -h, --help              Show this help"
    );
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut url = None::<String>;
    let mut connection = None::<String>;
    let mut credential_env = None::<String>;
    let mut timeout = None::<f64>;
    let mut output = "human".to_string();
    let mut color = "auto".to_string();
    let mut json_flag = false;
    let mut help = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--url" => {
                url = Some(args.get(i + 1).ok_or("--url requires a value")?.to_string());
                i += 2;
            }
            "--connection" => {
                connection = Some(
                    args.get(i + 1)
                        .ok_or("--connection requires a value")?
                        .to_string(),
                );
                i += 2;
            }
            "--credential-env" => {
                credential_env = Some(
                    args.get(i + 1)
                        .ok_or("--credential-env requires a value")?
                        .to_string(),
                );
                i += 2;
            }
            "--timeout" => {
                let raw = args.get(i + 1).ok_or("--timeout requires a value")?;
                timeout = Some(
                    raw.parse::<f64>()
                        .map_err(|_| format!("invalid --timeout: {raw}"))?,
                );
                i += 2;
            }
            "--output" => {
                output = args
                    .get(i + 1)
                    .ok_or("--output requires a value")?
                    .to_string();
                i += 2;
            }
            "--color" => {
                color = args
                    .get(i + 1)
                    .ok_or("--color requires a value")?
                    .to_string();
                if !matches!(color.as_str(), "auto" | "always" | "never") {
                    return Err(format!(
                        "invalid --color '{color}' (expected auto, always, or never)"
                    ));
                }
                i += 2;
            }
            "--json" => {
                json_flag = true;
                i += 1;
            }
            "--quiet" => {
                i += 1;
            }
            "-h" | "--help" => {
                help = true;
                i += 1;
            }
            other => return Err(format!("unknown option for status: {other}")),
        }
    }
    if !help && !matches!(output.as_str(), "human" | "json") {
        return Err(format!(
            "invalid --output '{output}' (expected human or json)"
        ));
    }
    Ok(Options {
        url,
        connection,
        credential_env,
        timeout,
        output,
        color,
        json: json_flag,
        help,
    })
}

fn print_failure(machine: bool, message: String, code: u8) -> ExitCode {
    if machine {
        println!(
            "{}",
            json!({"schema_version": 1, "ok": false, "error": {"code": code, "message": message}})
        );
    } else {
        eprintln!("strust: {message}");
    }
    ExitCode::from(code)
}

fn extract_vision(data: &Value) -> Option<bool> {
    if let Some(b) = data
        .get("vision")
        .or_else(|| data.get("multimodal"))
        .and_then(Value::as_bool)
    {
        return Some(b);
    }
    if let Some(caps) = data.get("capabilities").and_then(Value::as_object) {
        if let Some(b) = caps
            .get("vision")
            .or_else(|| caps.get("multimodal"))
            .and_then(Value::as_bool)
        {
            return Some(b);
        }
    }
    if let Some(model) = data.get("model").and_then(Value::as_object) {
        if let Some(b) = model
            .get("vision")
            .or_else(|| model.get("multimodal"))
            .and_then(Value::as_bool)
        {
            return Some(b);
        }
        if let Some(caps) = model.get("capabilities").and_then(Value::as_object) {
            if let Some(b) = caps
                .get("vision")
                .or_else(|| caps.get("multimodal"))
                .and_then(Value::as_bool)
            {
                return Some(b);
            }
        }
    }
    None
}

fn fmt_gib(bytes: f64) -> String {
    format!("{:.2} GiB", bytes / (1024.0 * 1024.0 * 1024.0))
}

fn fmt_vram(used: f64, total: f64) -> String {
    // Values > 1_000_000 are bytes; smaller values are already MiB.
    let (u_mib, t_mib) = if total > 1_000_000.0 || used > 1_000_000.0 {
        (used / (1024.0 * 1024.0), total / (1024.0 * 1024.0))
    } else {
        (used, total)
    };
    if t_mib > 0.0 {
        let pct = (u_mib / t_mib) * 100.0;
        format!("{u_mib:.0} / {t_mib:.0} MiB ({pct:.1}%)")
    } else {
        format!("{u_mib:.0} MiB")
    }
}

fn table_row(key: &str, value: &str, color: bool) -> String {
    if color {
        format!("  \x1b[1;34m{key:<13}\x1b[0m {value}")
    } else {
        format!("  {key:<13} {value}")
    }
}

/// Render a human-readable ANSI table from a `/v1/telemetry` (or synthesized `/v1/models`) JSON object.
pub(crate) fn render_status_table(title: &str, server: &str, data: &Value, color: bool) -> String {
    let mut lines = Vec::new();
    let rule = "──────────────────────────────────────────────────────────────────";
    if color {
        lines.push(format!("\x1b[1;36m{title}\x1b[0m  \x1b[2m({server})\x1b[0m"));
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
    } else {
        lines.push(format!("{title}  ({server})"));
        lines.push(rule.to_string());
    }

    // Server status
    let instance = data.get("instance").and_then(Value::as_object);
    let raw_state = instance
        .and_then(|i| i.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("ready");
    let state_text = if color {
        match raw_state {
            "ready" | "online" => format!("\x1b[1;32m{raw_state}\x1b[0m"),
            "draining" => format!("\x1b[1;33m{raw_state}\x1b[0m"),
            other => format!("\x1b[1;33m{other}\x1b[0m"),
        }
    } else {
        raw_state.to_string()
    };
    let inst_id = instance
        .and_then(|i| i.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let status_val = match inst_id {
        Some(id) => format!("{state_text}  (instance: {id})"),
        None => state_text,
    };
    lines.push(table_row("Status", &status_val, color));

    // Model ID + context + loaded
    let model = data.get("model").and_then(Value::as_object);
    let model_id = model
        .and_then(|m| m.get("id").or_else(|| m.get("name")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("(none)");
    let mut model_parts = vec![model_id.to_string()];
    if let Some(ctx) = model.and_then(|m| m.get("context")).and_then(Value::as_u64) {
        model_parts.push(format!("ctx {ctx}"));
    }
    if let Some(loaded) = model.and_then(|m| m.get("loaded")).and_then(Value::as_bool) {
        model_parts.push(if loaded { "loaded" } else { "unloaded" }.to_string());
    }
    lines.push(table_row("Model", &model_parts.join("  ·  "), color));

    // Vision support
    let vision_val = match extract_vision(data) {
        Some(true) if color => "\x1b[1;36myes\x1b[0m".to_string(),
        Some(true) => "yes".to_string(),
        Some(false) if color => "\x1b[2mno\x1b[0m".to_string(),
        Some(false) => "no".to_string(),
        None if color => "\x1b[2munknown\x1b[0m".to_string(),
        None => "unknown".to_string(),
    };
    lines.push(table_row("Vision", &vision_val, color));

    // GPU / VRAM / Experts (Strust native `gpu` object)
    if let Some(gpu) = data.get("gpu").and_then(Value::as_object) {
        let name = gpu
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("GPU");
        let mut gpu_parts = vec![name.to_string()];
        if let Some(arch) = gpu
            .get("arch")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            gpu_parts.push(arch.to_string());
        }
        if let Some(limit) = gpu.get("gpu_usage_limit").and_then(Value::as_u64) {
            gpu_parts.push(format!("limit {limit}%"));
        }
        lines.push(table_row("GPU", &gpu_parts.join("  ·  "), color));

        if let (Some(used), Some(budget)) = (
            gpu.get("vram_used_mib").and_then(Value::as_f64),
            gpu.get("vram_budget_mib").and_then(Value::as_f64),
        ) {
            lines.push(table_row("VRAM", &fmt_vram(used, budget), color));
        }

        if let (Some(on_gpu), Some(total)) = (
            gpu.get("experts_on_gpu").and_then(Value::as_u64),
            gpu.get("experts_total").and_then(Value::as_u64),
        ) {
            let exp_text = if total > 0 {
                let pct = (on_gpu as f64 / total as f64) * 100.0;
                let on_cpu = total.saturating_sub(on_gpu);
                if on_cpu > 0 {
                    format!("{on_gpu} / {total} on GPU ({pct:.1}% · {on_cpu} CPU)")
                } else {
                    format!("{on_gpu} / {total} on GPU ({pct:.1}%)")
                }
            } else {
                format!("{on_gpu} / {total}")
            };
            lines.push(table_row("Experts", &exp_text, color));
        }
    } else if let Some(devices) = data.get("devices").and_then(Value::as_array) {
        for dev in devices {
            let Some(dev) = dev.as_object() else { continue };
            let idx = dev.get("index").and_then(Value::as_u64).unwrap_or(0);
            let name = dev
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("GPU");
            let mut parts = vec![format!("#{idx} {name}")];
            if let Some(util) = dev.get("util").and_then(Value::as_f64) {
                parts.push(format!("{util:.0}% util"));
            }
            if let Some(temp) = dev.get("temp").and_then(Value::as_f64) {
                parts.push(format!("{temp:.0}°C"));
            }
            if let Some(power) = dev.get("power").and_then(Value::as_f64) {
                if let Some(limit) = dev.get("power_limit").and_then(Value::as_f64) {
                    parts.push(format!("{power:.0}/{limit:.0}W"));
                } else {
                    parts.push(format!("{power:.0}W"));
                }
            }
            lines.push(table_row("GPU", &parts.join("  ·  "), color));
            if let (Some(used), Some(total)) = (
                dev.get("mem_used").and_then(Value::as_f64),
                dev.get("mem_total").and_then(Value::as_f64),
            ) {
                lines.push(table_row("VRAM", &fmt_vram(used, total), color));
            }
        }
    }

    // Throughput
    if let Some(rates) = data.get("rates").and_then(Value::as_object) {
        let decode = rates
            .get("decode_tok_s")
            .or_else(|| rates.get("answer_tok_s"))
            .or_else(|| rates.get("tok_s"))
            .or_else(|| rates.get("gen_tok_s"))
            .and_then(Value::as_f64);
        let prefill = rates
            .get("prefill_tok_s")
            .or_else(|| rates.get("prompt_tok_s"))
            .and_then(Value::as_f64);
        let mut rparts = Vec::new();
        if let Some(d) = decode {
            rparts.push(format!("decode {d:.1} tok/s"));
        }
        if let Some(p) = prefill {
            rparts.push(format!("prefill {p:.1} tok/s"));
        }
        if !rparts.is_empty() {
            lines.push(table_row("Throughput", &rparts.join("  ·  "), color));
        }
    }

    // Slots & queue
    if let Some(work) = data.get("work").and_then(Value::as_object) {
        let slots_arr = work.get("slots").and_then(Value::as_array);
        let effective = work
            .get("slots_effective")
            .and_then(Value::as_u64)
            .or_else(|| slots_arr.map(|s| s.len() as u64));
        let occupied = work.get("occupied_slots").and_then(Value::as_u64).or_else(|| {
            slots_arr.map(|arr| {
                arr.iter()
                    .filter(|s| {
                        s.get("state")
                            .and_then(Value::as_str)
                            .is_some_and(|st| st != "idle")
                    })
                    .count() as u64
            })
        });
        let queued = work
            .get("queued")
            .or_else(|| work.get("queued_requests"))
            .and_then(Value::as_u64);
        let mut sparts = Vec::new();
        if let (Some(occ), Some(eff)) = (occupied, effective) {
            sparts.push(format!("{occ} / {eff} active"));
        }
        if let Some(q) = queued {
            sparts.push(format!("{q} queued"));
        }
        if let Some(arr) = slots_arr {
            let states: Vec<String> = arr
                .iter()
                .take(8)
                .filter_map(|s| {
                    let idx = s.get("slot").and_then(Value::as_u64)?;
                    let st = s.get("state").and_then(Value::as_str)?;
                    Some(format!("#{idx}:{st}"))
                })
                .collect();
            if !states.is_empty() {
                sparts.push(states.join(" "));
            }
        }
        if !sparts.is_empty() {
            lines.push(table_row("Slots", &sparts.join("  ·  "), color));
        }
    }

    // RAM
    if let Some(ram) = data.get("ram").and_then(Value::as_object) {
        let used_gib = ram.get("used_gib").and_then(Value::as_f64);
        let total_gib = ram.get("total_gib").and_then(Value::as_f64);
        if let (Some(u), Some(t)) = (used_gib, total_gib) {
            lines.push(table_row("RAM", &format!("{u:.2} / {t:.2} GiB"), color));
        } else if let (Some(u), Some(t)) = (
            ram.get("used_bytes")
                .or_else(|| ram.get("used"))
                .and_then(Value::as_f64),
            ram.get("total_bytes")
                .or_else(|| ram.get("total"))
                .and_then(Value::as_f64),
        ) {
            if t > 0.0 {
                lines.push(table_row(
                    "RAM",
                    &format!("{} / {}", fmt_gib(u), fmt_gib(t)),
                    color,
                ));
            }
        }
    }

    // Totals
    if let Some(totals) = data.get("totals").and_then(Value::as_object) {
        let mut tparts = Vec::new();
        if let Some(reqs) = totals.get("requests").and_then(Value::as_u64) {
            tparts.push(format!("{reqs} reqs"));
        }
        if let Some(pt) = totals.get("prompt_tokens").and_then(Value::as_u64) {
            tparts.push(format!("{pt} prompt tok"));
        }
        if let Some(ot) = totals
            .get("output_tokens")
            .or_else(|| totals.get("tokens"))
            .and_then(Value::as_u64)
        {
            tparts.push(format!("{ot} out tok"));
        }
        if !tparts.is_empty() {
            lines.push(table_row("Totals", &tparts.join("  ·  "), color));
        }
    }

    if color {
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
    } else {
        lines.push(rule.to_string());
    }
    lines.join("\n")
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()?;
    let options = match parse(&words) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("strust status: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    if options.help {
        print_help();
        return Some(ExitCode::SUCCESS);
    }
    let machine = options.json || options.output == "json";
    let (root, prefix, credential, timeout) = match resolve_target(
        options.url.as_deref(),
        options.connection.as_deref(),
        options.credential_env.as_deref(),
        options.timeout,
    ) {
        Ok(target) => target,
        Err((message, code)) => return Some(print_failure(machine, message, code)),
    };
    let server = format!("{root}{prefix}");

    if machine {
        let snap = match snapshot(&root, &prefix, credential.as_deref(), timeout) {
            Ok(value) => value,
            Err(SnapshotError::Fallback) => {
                return Some(print_failure(
                    true,
                    "telemetry endpoint (/v1/telemetry) is not available on this server"
                        .to_string(),
                    5,
                ))
            }
            Err(SnapshotError::Failure { message, code }) => {
                return Some(print_failure(true, message, code))
            }
        };
        println!(
            "{}",
            json!({"schema_version": 1, "ok": true, "snapshot": snap})
        );
        return Some(ExitCode::SUCCESS);
    }

    let color = use_color(&options.color);
    let data = match fetch_json(&root, &prefix, "/v1/telemetry", credential.as_deref(), timeout) {
        Ok(value) => value,
        Err(SnapshotError::Fallback) => {
            // Lightweight fallback to /v1/models when /v1/telemetry returns 404.
            match fetch_json(&root, &prefix, "/v1/models", credential.as_deref(), timeout) {
                Ok(models) => {
                    let model_id = models
                        .get("data")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|item| item.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    json!({
                        "instance": {"state": "online"},
                        "model": {"id": model_id, "loaded": !model_id.is_empty()},
                    })
                }
                Err(SnapshotError::Fallback) => {
                    return Some(print_failure(
                        false,
                        "server does not expose /v1/telemetry or /v1/models".to_string(),
                        5,
                    ))
                }
                Err(SnapshotError::Failure { message, code }) => {
                    return Some(print_failure(false, message, code))
                }
            }
        }
        Err(SnapshotError::Failure { message, code }) => {
            return Some(print_failure(false, message, code))
        }
    };

    println!(
        "{}",
        render_status_table("Strust Server Status", &server, &data, color)
    );
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::sanitize_telemetry;

    #[test]
    fn parses_status_json_flags_and_wraps_v0238_vision_snapshot() {
        let opts = parse(&["--url", "http://127.0.0.1:8080", "--json"]).unwrap();
        assert_eq!(opts.url.as_deref(), Some("http://127.0.0.1:8080"));
        assert!(opts.json);
        assert!(parse(&["--help"]).unwrap().help);

        let raw = serde_json::from_value::<serde_json::Map<String, Value>>(json!({
            "schema_version": 1,
            "instance": {"id": "inst-1", "state": "ready"},
            "model": {"id": "NemoChonk-Nano-95B-A7B", "loaded": true, "vision": false}
        }))
        .unwrap();
        let snap = sanitize_telemetry(&raw);
        let envelope = json!({"schema_version": 1, "ok": true, "snapshot": snap});
        assert_eq!(envelope["schema_version"], json!(1));
        assert_eq!(envelope["snapshot"]["model"]["vision"], json!(false));
    }

    #[test]
    fn renders_human_table_with_gpu_vram_experts_and_throughput() {
        let telemetry = json!({
            "schema_version": 1,
            "model": {"id": "MiniCPM5-15B-A2.5B", "loaded": true, "context": 4096, "vision": true},
            "gpu": {
                "name": "AMD Radeon RX 9060 XT",
                "arch": "gfx1200",
                "vram_used_mib": 9800,
                "vram_budget_mib": 14592,
                "experts_on_gpu": 160,
                "experts_total": 160,
                "gpu_usage_limit": 85
            },
            "rates": {"decode_tok_s": 147.9, "prefill_tok_s": 3361.2},
            "work": {"slots_effective": 1, "slots": [{"slot": 0, "state": "idle"}]},
            "ram": {"used_bytes": 1073741824_u64, "total_bytes": 34359738368_u64},
            "totals": {"requests": 4, "prompt_tokens": 512, "output_tokens": 256}
        });
        let plain = render_status_table(
            "Strust Server Status",
            "http://127.0.0.1:8080",
            &telemetry,
            false,
        );
        assert!(plain.contains("MiniCPM5-15B-A2.5B"));
        assert!(plain.contains("yes"));
        assert!(plain.contains("AMD Radeon RX 9060 XT"));
        assert!(plain.contains("9800 / 14592 MiB"));
        assert!(plain.contains("160 / 160 on GPU"));
        assert!(plain.contains("147.9 tok/s"));
        assert!(plain.contains("3361.2 tok/s"));

        let ansi = render_status_table(
            "Strust Server Status",
            "http://127.0.0.1:8080",
            &telemetry,
            true,
        );
        assert!(ansi.contains("\x1b["));
    }
}
