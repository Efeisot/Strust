//! `strust models`: list local installed models/LoRAs or the currently served model.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::client::{fetch_json, resolve_target, snapshot, use_color, SnapshotError};
use crate::downloads;

struct Options {
    served: bool,
    install_dir: Option<String>,
    url: Option<String>,
    connection: Option<String>,
    credential_env: Option<String>,
    timeout: Option<f64>,
    output: String,
    json: bool,
    help: bool,
}

fn print_help() {
    println!(
        "strust models — list local installed models or the currently served model\n\n\
         USAGE:\n\
           strust models [list] [OPTIONS]\n\n\
         OPTIONS:\n\
           --served                Query the running server (/v1/telemetry or /v1/models)\n\
           --installed             List local models and LoRAs (default)\n\
           --install-dir DIR       Scan a specific local directory (with --installed)\n\
           --url URL               Server base URL (default: $STRATA_URL or http://127.0.0.1:8080)\n\
           --connection NAME       Saved connection name (or $STRATA_CONNECTION)\n\
           --credential-env VAR    Environment variable holding the Bearer token\n\
           --timeout SECONDS       Request timeout in seconds (0 < t <= 30)\n\
           --output human|json     Output format (default: human)\n\
           --json                  Shorthand for --output json\n\
           --quiet                 Accepted for compatibility\n\
           -h, --help              Show this help"
    );
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut served = false;
    let mut installed = false;
    let mut install_dir = None::<String>;
    let mut url = None::<String>;
    let mut connection = None::<String>;
    let mut credential_env = None::<String>;
    let mut timeout = None::<f64>;
    let mut output = "human".to_string();
    let mut json_flag = false;
    let mut help = false;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--served" => {
                served = true;
                i += 1;
            }
            "--installed" => {
                installed = true;
                i += 1;
            }
            "--install-dir" => {
                install_dir = Some(
                    args.get(i + 1)
                        .ok_or("--install-dir requires a path")?
                        .to_string(),
                );
                i += 2;
            }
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
            other => return Err(format!("unknown option for models: {other}")),
        }
    }
    if !help && !matches!(output.as_str(), "human" | "json") {
        return Err(format!(
            "invalid --output '{output}' (expected human or json)"
        ));
    }
    if served && installed {
        return Err("choose --served or --installed, not both".to_string());
    }
    Ok(Options {
        served,
        install_dir,
        url,
        connection,
        credential_env,
        timeout,
        output,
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

pub fn served_models_payload(root: &str, prefix: &str, snapshot: &Value) -> Value {
    let model = snapshot.get("model").and_then(Value::as_object);
    let model_id = model
        .and_then(|model| model.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let instance_id = snapshot
        .get("instance")
        .and_then(Value::as_object)
        .and_then(|instance| instance.get("id"))
        .cloned()
        .unwrap_or(Value::Null);
    let rows: Vec<Value> = if model_id.is_empty() {
        Vec::new()
    } else {
        let mut row = json!({
            "id": model_id,
            "loaded": model.and_then(|model| model.get("loaded")).cloned().unwrap_or(Value::Null),
            "instance_id": instance_id,
            "execution_compatibility": "unverified",
        });
        if let Some(vision) = model.and_then(|m| m.get("vision")).filter(|v| v.is_boolean()) {
            row.as_object_mut()
                .expect("row is a JSON object")
                .insert("vision".to_string(), vision.clone());
        }
        vec![row]
    };
    let model_count = rows.len();
    json!({
        "schema_version": 1,
        "ok": true,
        "scope": "served_current_instance",
        "server": format!("{root}{prefix}"),
        "models": rows,
        "model_count": model_count,
        "note": "current instance only; not an installed-model inventory",
    })
}

fn fmt_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn render_served_table(server: &str, rows: &[Value], color: bool) -> String {
    let mut lines = Vec::new();
    let rule = "──────────────────────────────────────────────────────────────────";
    if color {
        lines.push(format!(
            "\x1b[1;36mServed Models\x1b[0m  \x1b[2m({server})\x1b[0m"
        ));
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
        lines.push(format!(
            "  \x1b[1;34m{:<30} {:<8} {:<8} {:<8} {}\x1b[0m",
            "MODEL ID", "LOADED", "VISION", "CONTEXT", "INSTANCE / OWNER"
        ));
    } else {
        lines.push(format!("Served Models  ({server})"));
        lines.push(rule.to_string());
        lines.push(format!(
            "  {:<30} {:<8} {:<8} {:<8} {}",
            "MODEL ID", "LOADED", "VISION", "CONTEXT", "INSTANCE / OWNER"
        ));
    }
    if rows.is_empty() {
        lines.push("  (no model currently served)".to_string());
    } else {
        for row in rows {
            let id = row.get("id").and_then(Value::as_str).unwrap_or("-");
            let loaded = match row.get("loaded").and_then(Value::as_bool) {
                Some(true) => "yes",
                Some(false) => "no",
                None => "-",
            };
            let vision = match row.get("vision").and_then(Value::as_bool) {
                Some(true) => "yes",
                Some(false) => "no",
                None => "-",
            };
            let ctx = row
                .get("context")
                .and_then(Value::as_u64)
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".to_string());
            let owner = row
                .get("instance_id")
                .or_else(|| row.get("owned_by"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("-");
            lines.push(format!(
                "  {id:<30} {loaded:<8} {vision:<8} {ctx:<8} {owner}"
            ));
        }
    }
    if color {
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
    } else {
        lines.push(rule.to_string());
    }
    lines.join("\n")
}

fn rows_from_telemetry(data: &Value) -> Vec<Value> {
    let model = data.get("model").and_then(Value::as_object);
    let model_id = model
        .and_then(|m| m.get("id").or_else(|| m.get("name")))
        .and_then(Value::as_str)
        .unwrap_or("");
    if model_id.is_empty() {
        return Vec::new();
    }
    let vision = model
        .and_then(|m| m.get("vision").or_else(|| m.get("multimodal")))
        .and_then(Value::as_bool);
    let mut row = json!({
        "id": model_id,
        "loaded": model.and_then(|m| m.get("loaded")).cloned().unwrap_or(Value::Null),
        "context": model.and_then(|m| m.get("context")).cloned().unwrap_or(Value::Null),
        "instance_id": data
            .get("instance")
            .and_then(Value::as_object)
            .and_then(|i| i.get("id"))
            .cloned()
            .unwrap_or(Value::Null),
    });
    if let Some(v) = vision {
        row.as_object_mut()
            .expect("row is object")
            .insert("vision".to_string(), Value::Bool(v));
    }
    vec![row]
}

fn rows_from_v1_models(data: &Value) -> Vec<Value> {
    let Some(items) = data.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?;
            let mut row = json!({
                "id": id,
                "loaded": true,
                "owned_by": item.get("owned_by").cloned().unwrap_or(Value::Null),
            });
            if let Some(v) = item
                .get("vision")
                .or_else(|| item.get("multimodal"))
                .and_then(Value::as_bool)
            {
                row.as_object_mut()
                    .expect("row is object")
                    .insert("vision".to_string(), Value::Bool(v));
            }
            Some(row)
        })
        .collect()
}

fn run_local(install_dir: Option<&str>, machine: bool) -> ExitCode {
    if let Some(dir) = install_dir {
        let items = downloads::scan_local_roots(&[PathBuf::from(dir)]);
        if machine {
            println!(
                "{}",
                json!({
                    "schema_version": 1,
                    "ok": true,
                    "scope": "local_installed",
                    "install_dir": dir,
                    "models": items,
                    "model_count": items.len(),
                })
            );
            return ExitCode::SUCCESS;
        }
        let color = use_color("auto");
        let rule = "──────────────────────────────────────────────────────────────────";
        if color {
            println!("\x1b[1;36mLocal Models & LoRAs\x1b[0m  \x1b[2m({dir})\x1b[0m");
            println!("\x1b[2m{rule}\x1b[0m");
        } else {
            println!("Local Models & LoRAs  ({dir})");
            println!("{rule}");
        }
        if items.is_empty() {
            println!("  (no local models or adapters found)");
        } else {
            for item in &items {
                println!(
                    "  {:<10} {:<10} {:>10}  {}",
                    item.category.as_str(),
                    item.format,
                    fmt_size(item.bytes),
                    item.name
                );
            }
        }
        if color {
            println!("\x1b[2m{rule}\x1b[0m");
        } else {
            println!("{rule}");
        }
        return ExitCode::SUCCESS;
    }

    let mut args = vec![OsString::from("list"), OsString::from("--local")];
    if machine {
        args.push(OsString::from("--json"));
    }
    downloads::run(&args).unwrap_or(ExitCode::from(2))
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()?;

    let rest = match words.first().copied() {
        None => &[][..],
        Some("-h") | Some("--help") | Some("help") => {
            print_help();
            return Some(ExitCode::SUCCESS);
        }
        Some("list") => &words[1..],
        Some(first) if first.starts_with('-') => &words[..],
        Some(other) => {
            eprintln!("strust models: unknown subcommand '{other}' — run `strust models --help`");
            return Some(ExitCode::from(2));
        }
    };

    let options = match parse(rest) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("strust models: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    if options.help {
        print_help();
        return Some(ExitCode::SUCCESS);
    }

    let machine = options.json || options.output == "json";
    if !options.served {
        return Some(run_local(options.install_dir.as_deref(), machine));
    }

    if options.install_dir.is_some() {
        return Some(print_failure(
            machine,
            "--install-dir applies only to local installed models".to_string(),
            2,
        ));
    }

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
        let payload = served_models_payload(&root, &prefix, &snap);
        println!("{payload}");
        return Some(ExitCode::SUCCESS);
    }

    let rows = match fetch_json(&root, &prefix, "/v1/telemetry", credential.as_deref(), timeout) {
        Ok(data) => {
            let r = rows_from_telemetry(&data);
            if r.is_empty() {
                match fetch_json(&root, &prefix, "/v1/models", credential.as_deref(), timeout) {
                    Ok(models) => rows_from_v1_models(&models),
                    Err(_) => r,
                }
            } else {
                r
            }
        }
        Err(SnapshotError::Fallback) => {
            match fetch_json(&root, &prefix, "/v1/models", credential.as_deref(), timeout) {
                Ok(models) => rows_from_v1_models(&models),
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

    let color = use_color("auto");
    println!("{}", render_served_table(&server, &rows, color));
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::sanitize_telemetry;

    #[test]
    fn served_models_payload_propagates_vision_metadata_when_present() {
        let raw = serde_json::from_value::<serde_json::Map<String, Value>>(json!({
            "schema_version": 1,
            "instance": {"id": "inst-9060xt", "state": "ready"},
            "model": {"id": "Muse-Glimmer-1.5-30B", "loaded": true, "context": 131072, "vision": true}
        }))
        .unwrap();
        let snap = sanitize_telemetry(&raw);
        let payload = served_models_payload("http://127.0.0.1:8080", "", &snap);
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["model_count"], json!(1));
        assert_eq!(payload["models"][0]["id"], json!("Muse-Glimmer-1.5-30B"));
        assert_eq!(payload["models"][0]["vision"], json!(true));
        assert_eq!(payload["models"][0]["instance_id"], json!("inst-9060xt"));
    }

    #[test]
    fn served_models_payload_omits_vision_when_absent_and_handles_empty_model() {
        let snap = json!({
            "instance": {"id": "inst-1"},
            "model": {"id": "MiniCPM5-15B-A2.5B", "loaded": true}
        });
        let payload = served_models_payload("http://127.0.0.1:8080", "/v1", &snap);
        assert_eq!(payload["server"], json!("http://127.0.0.1:8080/v1"));
        assert!(payload["models"][0].get("vision").is_none());

        let empty_snap = json!({"instance": {"id": "inst-1"}, "model": {"id": "", "loaded": false}});
        let empty_payload = served_models_payload("http://127.0.0.1:8080", "", &empty_snap);
        assert_eq!(empty_payload["model_count"], json!(0));
        assert_eq!(empty_payload["models"], json!([]));
    }

    #[test]
    fn renders_served_models_table_from_telemetry_and_v1_models() {
        let tel = json!({
            "model": {"id": "MiniCPM5-15B-A2.5B", "loaded": true, "context": 4096, "vision": false},
            "instance": {"id": "inst-1"}
        });
        let table = render_served_table("http://127.0.0.1:8080", &rows_from_telemetry(&tel), false);
        assert!(table.contains("MiniCPM5-15B-A2.5B"));
        assert!(table.contains("4096"));
        assert!(table.contains("inst-1"));

        let fallback = json!({
            "object": "list",
            "data": [{"id": "MiniCPM5-Q4", "object": "model", "owned_by": "strust"}]
        });
        let fb_table = render_served_table(
            "http://127.0.0.1:8080",
            &rows_from_v1_models(&fallback),
            false,
        );
        assert!(fb_table.contains("MiniCPM5-Q4"));
        assert!(fb_table.contains("strust"));
    }
}
