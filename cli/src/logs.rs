//! `strust logs`: recent server activity/events from `/v1/activity` (human & `--json`).

use std::ffi::OsString;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::client::{
    fetch_json, install_sigint_handler, is_interrupted, resolve_target, snapshot, use_color,
    SnapshotError,
};

struct Options {
    url: Option<String>,
    connection: Option<String>,
    credential_env: Option<String>,
    timeout: Option<f64>,
    source: String,
    follow: bool,
    interval: f64,
    output: String,
    json: bool,
    help: bool,
}

fn print_help() {
    println!(
        "strust logs — fetch recent server activity logs\n\n\
         USAGE:\n\
           strust logs [OPTIONS]\n\n\
         OPTIONS:\n\
           --url URL               Server base URL (default: $STRATA_URL or http://127.0.0.1:8080)\n\
           --connection NAME       Saved connection name (or $STRATA_CONNECTION)\n\
           --credential-env VAR    Environment variable holding the Bearer token\n\
           --timeout SECONDS       Request timeout in seconds (0 < t <= 30)\n\
           --source runtime|harness Activity source (default: runtime)\n\
           --follow                Poll continuously for new events (Ctrl-C to exit)\n\
           --interval SECONDS      Poll interval for --follow (0.5–30, default: 2.0)\n\
           --output human|json|jsonl Output format (default: human)\n\
           --json                  Shorthand for --output json (one-shot)\n\
           --quiet                 Accepted for compatibility\n\
           -h, --help              Show this help"
    );
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut url = None::<String>;
    let mut connection = None::<String>;
    let mut credential_env = None::<String>;
    let mut timeout = None::<f64>;
    let mut source = "runtime".to_string();
    let mut follow = false;
    let mut interval = 2.0;
    let mut output = "human".to_string();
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
            "--source" => {
                source = args
                    .get(i + 1)
                    .ok_or("--source requires a value")?
                    .to_string();
                if !matches!(source.as_str(), "runtime" | "harness") {
                    return Err(format!(
                        "invalid --source '{source}' (expected runtime or harness)"
                    ));
                }
                i += 2;
            }
            "--follow" => {
                follow = true;
                i += 1;
            }
            "--interval" => {
                let raw = args.get(i + 1).ok_or("--interval requires a value")?;
                interval = raw
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --interval: {raw}"))?;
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
            other => return Err(format!("unknown option for logs: {other}")),
        }
    }
    if !help && !matches!(output.as_str(), "human" | "json" | "jsonl") {
        return Err(format!(
            "invalid --output '{output}' (expected human, json, or jsonl)"
        ));
    }
    Ok(Options {
        url,
        connection,
        credential_env,
        timeout,
        source,
        follow,
        interval,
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

fn format_timestamp(at: Option<&Value>) -> String {
    match at {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            if let Some(secs) = n.as_f64() {
                format!("{secs:.1}")
            } else {
                n.to_string()
            }
        }
        _ => "-".to_string(),
    }
}

fn format_event_line(ev: &Value, color: bool) -> String {
    let seq = ev.get("seq").and_then(Value::as_i64).unwrap_or(0);
    let at = format_timestamp(ev.get("at"));
    let req_id = ev
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let event = ev.get("event").and_then(Value::as_str).unwrap_or("-");
    let outcome = ev
        .get("outcome")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("-");
    if color {
        let ev_color = match event {
            "finished" => "\x1b[1;32m",
            "error" | "timeout" | "cancelled" | "disconnected" => "\x1b[1;31m",
            "started" | "first_token" | "admitted" => "\x1b[1;36m",
            _ => "\x1b[0m",
        };
        format!("  \x1b[2m#{seq:<4}\x1b[0m {at:<20} {req_id:<12} {ev_color}{event:<13}\x1b[0m {outcome}")
    } else {
        format!("  #{seq:<4} {at:<20} {req_id:<12} {event:<13} {outcome}")
    }
}

fn render_activity_table(server: &str, events: &[Value], color: bool) -> String {
    let mut lines = Vec::new();
    let rule = "──────────────────────────────────────────────────────────────────";
    if color {
        lines.push(format!(
            "\x1b[1;36mRecent Activity\x1b[0m  \x1b[2m({server})\x1b[0m"
        ));
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
        lines.push(format!(
            "  \x1b[1;34m{:<5} {:<20} {:<12} {:<13} {}\x1b[0m",
            "SEQ", "TIME", "REQUEST", "EVENT", "OUTCOME"
        ));
    } else {
        lines.push(format!("Recent Activity  ({server})"));
        lines.push(rule.to_string());
        lines.push(format!(
            "  {:<5} {:<20} {:<12} {:<13} {}",
            "SEQ", "TIME", "REQUEST", "EVENT", "OUTCOME"
        ));
    }
    if events.is_empty() {
        lines.push("  (no recent activity events)".to_string());
    } else {
        for ev in events {
            lines.push(format_event_line(ev, color));
        }
    }
    if color {
        lines.push(format!("\x1b[2m{rule}\x1b[0m"));
    } else {
        lines.push(rule.to_string());
    }
    lines.join("\n")
}

fn fetch_activity_events(
    root: &str,
    prefix: &str,
    credential: Option<&str>,
    timeout: f64,
) -> Result<(Option<i64>, Vec<Value>), (String, u8)> {
    match fetch_json(root, prefix, "/v1/activity", credential, timeout) {
        Ok(data) => {
            let last_seq = data.get("last_seq").and_then(Value::as_i64);
            let events = data
                .get("events")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok((last_seq, events))
        }
        Err(SnapshotError::Fallback) => {
            // Fall back to embedded activity in /v1/telemetry if /v1/activity is 404.
            match fetch_json(root, prefix, "/v1/telemetry", credential, timeout) {
                Ok(data) => {
                    let act = data.get("activity").and_then(Value::as_object);
                    let last_seq = act.and_then(|a| a.get("last_seq")).and_then(Value::as_i64);
                    let events = act
                        .and_then(|a| a.get("events"))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    Ok((last_seq, events))
                }
                Err(SnapshotError::Fallback) => {
                    Err(("request activity is unavailable on this server".to_string(), 5))
                }
                Err(SnapshotError::Failure { message, code }) => Err((message, code)),
            }
        }
        Err(SnapshotError::Failure { message, code }) => Err((message, code)),
    }
}

fn sleep_interruptible(duration: Duration) {
    let deadline = Instant::now() + duration;
    while !is_interrupted() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining.min(Duration::from_millis(50)));
    }
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()?;
    let options = match parse(&words) {
        Ok(opts) => opts,
        Err(msg) => {
            eprintln!("strust logs: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    if options.help {
        print_help();
        return Some(ExitCode::SUCCESS);
    }
    let machine = options.json || options.output == "json" || options.output == "jsonl";
    if !(0.5..=30.0).contains(&options.interval) {
        return Some(print_failure(
            machine,
            "--interval must be 0.5–30 seconds".to_string(),
            2,
        ));
    }
    let mut output = options.output.as_str();
    if options.json {
        if options.follow || output == "jsonl" {
            return Some(print_failure(
                machine,
                "--json is one-shot only; use --follow --output jsonl".to_string(),
                2,
            ));
        }
        output = "json";
    }
    if options.follow && output == "json" {
        return Some(print_failure(
            machine,
            "--follow requires human or jsonl output".to_string(),
            2,
        ));
    }
    if !options.follow && output == "jsonl" {
        return Some(print_failure(
            machine,
            "jsonl output requires --follow".to_string(),
            2,
        ));
    }
    if options.source == "harness" {
        return Some(print_failure(
            machine,
            "shared local harness activity is unavailable; use --source runtime".to_string(),
            5,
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

    if output == "json" {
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
        let activity = snap.get("activity").and_then(Value::as_object);
        if !activity
            .and_then(|activity| activity.get("available"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Some(print_failure(
                true,
                "request activity is unavailable on this server".to_string(),
                5,
            ));
        }
        let events = activity
            .and_then(|activity| activity.get("events"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let retained = events.as_array().map(Vec::len).unwrap_or(0);
        let last_seq = activity
            .and_then(|activity| activity.get("last_seq"))
            .cloned()
            .unwrap_or(Value::Null);
        let instance_id = snap
            .get("instance")
            .and_then(Value::as_object)
            .and_then(|instance| instance.get("id"))
            .cloned()
            .unwrap_or(Value::Null);
        let record = json!({
            "schema_version": 1,
            "ok": true,
            "source": "runtime_activity",
            "instance_id": instance_id,
            "last_seq": last_seq,
            "retained": retained,
            "events": events,
        });
        println!("{record}");
        return Some(ExitCode::SUCCESS);
    }

    if !options.follow {
        let (_last_seq, events) =
            match fetch_activity_events(&root, &prefix, credential.as_deref(), timeout) {
                Ok(res) => res,
                Err((message, code)) => return Some(print_failure(false, message, code)),
            };
        let color = use_color("auto");
        println!("{}", render_activity_table(&server, &events, color));
        return Some(ExitCode::SUCCESS);
    }

    // --follow mode (human or jsonl)
    install_sigint_handler();
    let jsonl = output == "jsonl";
    let color = !jsonl && use_color("auto");
    let interval = Duration::from_secs_f64(options.interval);
    let mut seen_seq: i64 = -1;
    let mut first = true;

    while !is_interrupted() {
        match fetch_activity_events(&root, &prefix, credential.as_deref(), timeout) {
            Ok((_last_seq, events)) => {
                if first && !jsonl {
                    println!("{}", render_activity_table(&server, &events, color));
                    if let Some(max_s) = events
                        .iter()
                        .filter_map(|e| e.get("seq").and_then(Value::as_i64))
                        .max()
                    {
                        seen_seq = max_s;
                    }
                    first = false;
                } else {
                    for ev in &events {
                        let seq = ev.get("seq").and_then(Value::as_i64).unwrap_or(-1);
                        if seq > seen_seq {
                            seen_seq = seq;
                            if jsonl {
                                println!("{ev}");
                            } else {
                                println!("{}", format_event_line(ev, color));
                            }
                        }
                    }
                    first = false;
                }
            }
            Err((message, _)) if !jsonl => {
                eprintln!("strust: {message}");
            }
            Err(_) => {}
        }
        sleep_interruptible(interval);
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_activity_table_for_mc5_and_empty_events() {
        let events = vec![
            json!({"seq": 1, "at": "2026-12-22T21:40:00Z", "request_id": "req-1", "event": "started", "outcome": null}),
            json!({"seq": 2, "at": "2026-12-22T21:40:02Z", "request_id": "req-1", "event": "finished", "outcome": "stop"}),
        ];
        let table = render_activity_table("http://127.0.0.1:8080", &events, false);
        assert!(table.contains("req-1"));
        assert!(table.contains("started"));
        assert!(table.contains("finished"));
        assert!(table.contains("stop"));

        let empty = render_activity_table("http://127.0.0.1:8080", &[], false);
        assert!(empty.contains("no recent activity events"));
    }

    #[test]
    fn rejects_invalid_follow_and_json_combinations() {
        assert_eq!(
            run(&[OsString::from("--follow"), OsString::from("--json")]).unwrap(),
            ExitCode::from(2)
        );
        assert_eq!(
            run(&[OsString::from("--output"), OsString::from("jsonl")]).unwrap(),
            ExitCode::from(2)
        );
    }
}
