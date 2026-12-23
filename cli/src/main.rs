//! The Strata command line, native Rust front end.
//!
//! The Python CLI (`terminal/strata.py`) is the reference implementation and keeps every command working while it is migrated
//! command by command. This program parses the arguments that are native already and otherwise runs the same Python entry
//! point with the same arguments, exactly as `bin/strata` does: no behaviour is lost and no feature changes silently. Set
//! `STRATA_CLI_PYTHON=off` to refuse the fallback (useful to prove a command is native); `STRATA_CLI_TRACE=1` prints which
//! path a command took to stderr.
//!
//! Native today: `--version`, `--native-status`, `complete`, `install`, `hub` (the Hugging Face model and harness-adapter
//! browser and downloader), `downloads` (`list`, `get`, `loras` curated catalog & local inventory), the connect harness list, the connection/config family on POSIX, the one-shot machine snapshot commands `status --json`,
//! `monitor --once --json`, `logs --json` and `models list --served --json` for a version 1 telemetry server, `topo` (with
//! an explicit, environment or source-checkout `strata-topo`), and
//! `presets list|show|apply|rename|delete|undo|export`. Every other argument is
//! handed to the Python CLI until its command is ported; the migration list is in `docs/RUST_CLI.md`.

use std::env;

use std::ffi::OsString;
use std::process::ExitCode;
use strata_cli::{
    app, chat, completion, connect, connection, downloads, estimate, extra_cmds, families,
    gpu_flags, hub, install, launch, logs, models, monitor, presets, qr, serve, status, topo,
    tune, update,
};

const PRODUCT_VERSION: &str = env!("STRATA_PRODUCT_VERSION");
const BUILD_VERSION: &str = env!("STRATA_BUILD_VERSION");

fn version_line() -> String {
    format!("strust / strata {PRODUCT_VERSION} (build {BUILD_VERSION}; native rust)")
}

fn print_main_help() {
    println!(
        "Strust v{PRODUCT_VERSION} (build {BUILD_VERSION}) — Native Rust CLI & Launcher\n\n\
         USAGE:\n\
           strust [COMMAND] [OPTIONS]\n\
           strust                         Open the interactive TUI launcher\n\n\
         CORE COMMANDS:\n\
           launch [MODEL] [OPTIONS]       Interactive TUI launcher (or quick-launch with --model/--quick)\n\
           serve --model PATH [OPTIONS]   Start the inference engine + OpenAI/Strata API + QR pairing\n\
           chat [OPTIONS]                 Native streaming terminal chat client\n\
           downloads [list|get|loras]     Curated models, DSpark drafters & harness LoRAs + local scan\n\
           models list [--served] [--json] List local or served models\n\
           status [--url URL] [--json]    Show server & GPU telemetry snapshot\n\
           monitor [--url URL] [--once]   Monitor server GPU/VRAM/throughput\n\
           logs [--url URL] [--json]      Fetch recent server activity logs\n\n\
         TOOLS & CONFIGURATION:\n\
           scan [--dir PATH] [--json]     Scan local GGUF models, drafters & PEFT LoRAs\n\
           bench [run|report|compare]     Run speed test, inspect or compare saved bench runs\n\
           tune [plan|run|apply|rollback] Bounded runtime auto-tuning with preset apply/rollback\n\
           doctor / components [--json]   Check engines, GPU/ROCm, models, and PATH health\n\
           drafting [status|list]         Show DSpark / speculative drafting status & presets\n\
           split [plan|info] [--model P]  Show multi-GPU / hybrid VRAM+RAM split plan\n\
           families [NAME] [--json]       List supported model families (minicpm5, qwen4, glimmer, nemochonk, deepseek41)\n\
           estimate [OPTIONS]             Estimate VRAM, concurrency & throughput on target GPU\n\
           qr [OPTIONS]                   Print terminal QR code for mobile pairing\n\
           connect [qr|list]              Mobile & harness connection helpers\n\
           connection / config            Manage saved server connections\n\
           hub [list|files|download|use]  Browse & download Hugging Face repositories\n\
           presets [list|show|apply|...]  Manage saved launch presets\n\
           topo / update / install / complete\n\n\
         GLOBAL FLAGS:\n\
           --version                      Print version\n\
           --native-status                Show native Rust CLI status\n\
           -h, --help                     Show this help\n\n\
         Run `strust <command> --help` for command-specific options."
    );
}

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = env::args_os().skip(1).collect();
    let first_raw = raw_args.first().and_then(|a| a.to_str());
    // `estimate`, `serve`, and `launch` consume --vram-mib / --vram-reserve-mib / --gpu-usage-limit themselves;
    // for all other commands we validate, export STRATA_* env vars, and strip them before dispatch.
    let args = if matches!(first_raw, Some("estimate") | Some("serve") | Some("launch")) {
        raw_args
    } else {
        match gpu_flags::extract(&raw_args) {
            Ok((limits, rest)) => {
                gpu_flags::apply_env(&limits);
                rest
            }
            Err(msg) => {
                eprintln!("strust: {msg}");
                return ExitCode::from(2);
            }
        }
    };
    let first = args.first().and_then(|a| a.to_str());
    match first {
        None => launch::run(&[]).unwrap_or(ExitCode::SUCCESS),
        Some("-h") | Some("--help") | Some("help") => {
            print_main_help();
            ExitCode::SUCCESS
        }
        Some("--version") | Some("-V") if args.len() == 1 => {
            println!("{}", version_line());
            ExitCode::SUCCESS
        }
        Some("--native-status") => {
            println!("strust {PRODUCT_VERSION} (build {BUILD_VERSION})");
            println!("{}", app::native_status());
            ExitCode::SUCCESS
        }
        Some("launch") => launch::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("chat") => chat::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("qr") => qr::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("estimate") => estimate::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("families") => families::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("serve") => serve::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("update") => update::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("hub") => hub::run(&args[1..]),
        Some("downloads") => downloads::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("complete") => completion::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("install") => install::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("connection") => connection::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("config") => connection::run(&args[..]).unwrap_or_else(|| app::fallback(&args)),
        Some("connect") => {
            if args.get(1).and_then(|a| a.to_str()) == Some("qr") {
                qr::run(&args[2..]).unwrap_or_else(|| app::fallback(&args))
            } else {
                connect::run(&args[1..]).unwrap_or_else(|| app::fallback(&args))
            }
        }
        Some("presets") => presets::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("topo") => topo::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("status") => status::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("monitor") => monitor::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("logs") => logs::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("models") => {
            if args.get(1).and_then(|a| a.to_str()) == Some("explain") {
                extra_cmds::run_models_explain(&args[2..]).unwrap_or_else(|| app::fallback(&args))
            } else {
                models::run(&args[1..]).unwrap_or_else(|| app::fallback(&args))
            }
        }
        Some("tune") => tune::run(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("doctor") => extra_cmds::run_doctor(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("components") => {
            extra_cmds::run_components(&args[1..]).unwrap_or_else(|| app::fallback(&args))
        }
        Some("scan") => extra_cmds::run_scan(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("bench") => extra_cmds::run_bench(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some("drafting") => {
            extra_cmds::run_drafting(&args[1..]).unwrap_or_else(|| app::fallback(&args))
        }
        Some("split") => extra_cmds::run_split(&args[1..]).unwrap_or_else(|| app::fallback(&args)),
        Some(other) => {
            eprintln!("strust: unknown command '{other}' — run `strust --help` for usage");
            ExitCode::from(2)
        }
    }
}
