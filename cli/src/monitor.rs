//! `strust monitor`: live-refreshing (or `--once`) telemetry monitor and `--once --json` snapshot.

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::client::{
    fetch_json, install_sigint_handler, is_interrupted, resolve_target, snapshot, use_color,
    SnapshotError,
};
use crate::status::render_status_table;
use crate::tui_monitor::{run_tui_monitor, MonitorLaunchConfig};

struct Options {
    url: Option<String>,
    connection: Option<String>,
    credential_env: Option<String>,
    timeout: Option<f64>,
    output: String,
    color: String,
    json: bool,
    once: bool,
    interval: f64,
    requests: i64,
    help: bool,
}

fn print_help() {
    println!(
        "strust monitor — monitor server GPU/VRAM/experts and throughput\n\n\
         USAGE:\n\
           strust monitor [OPTIONS]\n\n\
         OPTIONS:\n\
           --url URL               Server base URL (default: $STRATA_URL or http://127.0.0.1:8080)\n\
           --connection NAME       Saved connection name (or $STRATA_CONNECTION)\n\
           --credential-env VAR    Environment variable holding the Bearer token\n\
           --timeout SECONDS       Request timeout in seconds (0 < t <= 30)\n\
           --interval SECONDS      Refresh interval (0.5–30, default: 1.0)\n\
           --requests N            Recent requests limit (1–50, default: 12)\n\
           --once                  Print a single snapshot and exit\n\
           --output human|json     Output format (default: human)\n\
           --color auto|always|never  ANSI color output (default: auto)\n\
           --json                  Shorthand for --output json (requires --once)\n\
           --theme / --glyphs      Accepted for compatibility\n\
           --quiet                 Accepted for compatibility\n\
           -h, --help              Show this help"
    );
}

fn value_is(args: &[&str], index: usize, allowed: &[&str]) -> bool {
    args.get(index + 1)
        .is_some_and(|value| allowed.contains(value))
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut url = None::<String>;
    let mut connection = None::<String>;
    let mut credential_env = None::<String>;
    let mut timeout = None::<f64>;
    let mut output = "human".to_string();
    let mut color = "auto".to_string();
    let mut json_flag = false;
    let mut once = false;
    let mut interval = 1.0;
    let mut requests = 12i64;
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
            "--json" => {
                json_flag = true;
                i += 1;
            }
            "--once" => {
                once = true;
                i += 1;
            }
            "--quiet" => {
                i += 1;
            }
            "--theme" => {
                if !value_is(args, i, &["auto", "dark", "light", "terminal"]) {
                    return Err("--theme must be auto, dark, light, or terminal".to_string());
                }
                i += 2;
            }
            "--color" => {
                if !value_is(args, i, &["auto", "always", "never"]) {
                    return Err("--color must be auto, always, or never".to_string());
                }
                color = args[i + 1].to_string();
                i += 2;
            }
            "--glyphs" => {
                if !value_is(args, i, &["auto", "unicode", "braille", "ascii"]) {
                    return Err("--glyphs must be auto, unicode, braille, or ascii".to_string());
                }
                i += 2;
            }
            "--interval" => {
                let raw = args.get(i + 1).ok_or("--interval requires a value")?;
                interval = raw
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --interval: {raw}"))?;
                i += 2;
            }
            "--requests" => {
                let raw = args.get(i + 1).ok_or("--requests requires a value")?;
                requests = raw
                    .parse::<i64>()
                    .map_err(|_| format!("invalid --requests: {raw}"))?;
                i += 2;
            }
            "-h" | "--help" => {
                help = true;
                i += 1;
            }
            other => return Err(format!("unknown option for monitor: {other}")),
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
        once,
        interval,
        requests,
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

fn fetch_monitor_payload(
    root: &str,
    prefix: &str,
    credential: Option<&str>,
    timeout: f64,
) -> Result<Value, (String, u8)> {
    match fetch_json(root, prefix, "/v1/telemetry", credential, timeout) {
        Ok(data) => Ok(data),
        Err(SnapshotError::Fallback) => {
            Err(("server does not expose /v1/telemetry".to_string(), 5))
        }
        Err(SnapshotError::Failure { message, code }) => Err((message, code)),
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
            eprintln!("strust monitor: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    if options.help {
        print_help();
        return Some(ExitCode::SUCCESS);
    }
    let machine = options.json || options.output == "json";
    if !(0.5..=30.0).contains(&options.interval) || !(1..=50).contains(&options.requests) {
        return Some(print_failure(
            machine,
            "--interval must be 0.5–30 seconds and --requests must be 1–50".to_string(),
            2,
        ));
    }
    if machine && !options.once {
        return Some(print_failure(
            machine,
            "JSON monitor output requires --once; interactive monitor uses a terminal".to_string(),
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
        println!(
            "{}",
            json!({"schema_version": 1, "ok": true, "snapshot": snap})
        );
        return Some(ExitCode::SUCCESS);
    }

    let color = use_color(&options.color);
    if options.once {
        let data = match fetch_monitor_payload(&root, &prefix, credential.as_deref(), timeout) {
            Ok(val) => val,
            Err((message, code)) => return Some(print_failure(false, message, code)),
        };
        println!(
            "{}",
            render_status_table("Strust Monitor", &server, &data, color)
        );
        return Some(ExitCode::SUCCESS);
    }

    #[cfg(unix)]
    let interactive_tty = unsafe {
        libc::isatty(libc::STDIN_FILENO) != 0 && libc::isatty(libc::STDOUT_FILENO) != 0
    };
    #[cfg(not(unix))]
    let interactive_tty = false;

    if interactive_tty {
        return Some(run_tui_monitor(MonitorLaunchConfig {
            url: server.clone(),
            api_key: credential,
            title: format!("Strust Monitor — {server}"),
            preset_name: None,
            child: None,
            log_rx: None,
        }));
    }

    install_sigint_handler();
    let is_tty = use_color("auto") || options.color == "always";
    if is_tty {
        print!("\x1b[?25l");
        let _ = io::stdout().flush();
    }
    let interval = Duration::from_secs_f64(options.interval);
    while !is_interrupted() {
        if is_tty {
            print!("\x1b[2J\x1b[H");
        }
        match fetch_monitor_payload(&root, &prefix, credential.as_deref(), timeout) {
            Ok(data) => {
                println!(
                    "{}",
                    render_status_table("Strust Live Monitor", &server, &data, color)
                );
            }
            Err((message, _)) => {
                if color {
                    println!(
                        "\x1b[1;36mStrust Live Monitor\x1b[0m  \x1b[2m({server})\x1b[0m\n  \x1b[1;33m{message}\x1b[0m"
                    );
                } else {
                    println!("Strust Live Monitor  ({server})\n  {message}");
                }
            }
        }
        if color {
            println!(
                "\x1b[2m  Refreshing every {:.1}s · Press Ctrl-C to exit\x1b[0m",
                options.interval
            );
        } else {
            println!(
                "  Refreshing every {:.1}s · Press Ctrl-C to exit",
                options.interval
            );
        }
        let _ = io::stdout().flush();
        sleep_interruptible(interval);
    }
    if is_tty {
        println!("\x1b[?25h");
        let _ = io::stdout().flush();
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_monitor_flags_and_rejects_json_without_once() {
        let opts = parse(&["--once", "--interval", "2.0", "--color", "never"]).unwrap();
        assert!(opts.once);
        assert_eq!(opts.interval, 2.0);
        assert_eq!(opts.color, "never");
        assert!(parse(&["--help"]).unwrap().help);

        let err_code = run(&[OsString::from("--json")]).unwrap();
        assert_eq!(err_code, ExitCode::from(2));
    }
}
