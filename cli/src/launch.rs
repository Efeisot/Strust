//! `strust launch` (and bare `strust`): native Rust interactive TUI & one-shot launcher.
//!
//! Replaces the old Python `strata launch` TUI with a zero-dependency native Rust terminal
//! interface that discovers local GGUF models, DSpark drafters, and PEFT/GGUF LoRA adapters,
//! shows hardware info, and launches `strata serve` / `strata-minicpm5` with QR pairing.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::{chat, downloads, monitor, serve};

#[derive(Debug, Clone)]
pub struct LocalItem {
    pub label: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub model: Option<PathBuf>,
    pub draft: Option<PathBuf>,
    pub no_draft: bool,
    pub draft_conf: String,
    pub lora: Option<String>,
    pub host: String,
    pub port: u16,
    pub ctx: u32,
    pub gpu_usage_limit: u32,
    pub vram_reserve_mib: u32,
    pub qr: bool,
    pub quick: bool,
    pub dry_run: bool,
}

impl Default for LaunchConfig {
    fn default() -> Self {
        Self {
            model: None,
            draft: None,
            no_draft: false,
            draft_conf: "0.5".to_string(),
            lora: None,
            host: "0.0.0.0".to_string(),
            port: 8080,
            ctx: 4096,
            gpu_usage_limit: 85,
            vram_reserve_mib: 1792,
            qr: true,
            quick: false,
            dry_run: false,
        }
    }
}

fn print_help() {
    println!(
        "strust launch — native Rust interactive TUI & quick launcher\n\n\
         USAGE:\n\
           strust launch [MODEL_PATH] [OPTIONS]\n\
           strust                        (opens the interactive TUI when attached to a terminal)\n\n\
         OPTIONS:\n\
           --model, -m PATH              Model GGUF path (skips TUI and launches immediately)\n\
           --quick, --auto               Auto-select the first local model + DSpark drafter and launch\n\
           --draft PATH                  DSpark drafter GGUF path\n\
           --no-draft                    Disable auto-attaching a local DSpark drafter\n\
           --draft-conf F                DSpark confidence threshold (default: 0.5)\n\
           --lora PATH[:SCALE]|auto      Attach a PEFT/GGUF LoRA adapter\n\
           --host HOST                   Bind host (default: 0.0.0.0)\n\
           --port PORT                   Bind port (default: 8080)\n\
           --ctx N                       Context window (default: 4096)\n\
           --gpu-usage-limit 1..100      GPU duty-cycle limit percent (default: 85)\n\
           --vram-reserve-mib N          VRAM reserve for desktop compositor (default: 1792)\n\
           --qr / --no-qr                Print terminal QR code for mobile pairing (default: --qr)\n\
           --dry-run                     Print resolved serve command without starting the engine\n\
           -h, --help                    Show this help"
    );
}

fn parse(args: &[OsString]) -> Result<Option<LaunchConfig>, String> {
    let mut cfg = LaunchConfig::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_string_lossy();
        match arg.as_ref() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "--model" | "-m" | "--model-path" => {
                i += 1;
                let v = args.get(i).ok_or("--model requires a path")?;
                cfg.model = Some(PathBuf::from(v));
                cfg.quick = true;
            }
            "--quick" | "--auto" => {
                cfg.quick = true;
            }
            "--draft" | "--draft-model" => {
                i += 1;
                let v = args.get(i).ok_or("--draft requires a path")?;
                cfg.draft = Some(PathBuf::from(v));
            }
            "--no-draft" => {
                cfg.no_draft = true;
                cfg.draft = None;
            }
            "--draft-conf" => {
                i += 1;
                cfg.draft_conf = args
                    .get(i)
                    .ok_or("--draft-conf requires a value")?
                    .to_string_lossy()
                    .to_string();
            }
            "--lora" => {
                i += 1;
                cfg.lora = Some(
                    args.get(i)
                        .ok_or("--lora requires a value")?
                        .to_string_lossy()
                        .to_string(),
                );
            }
            "--host" => {
                i += 1;
                cfg.host = args
                    .get(i)
                    .ok_or("--host requires a value")?
                    .to_string_lossy()
                    .to_string();
            }
            "--port" => {
                i += 1;
                let v = args.get(i).ok_or("--port requires a value")?.to_string_lossy();
                cfg.port = v.parse::<u16>().map_err(|_| format!("invalid --port: {v}"))?;
            }
            "--ctx" => {
                i += 1;
                let v = args.get(i).ok_or("--ctx requires a value")?.to_string_lossy();
                cfg.ctx = v.parse::<u32>().map_err(|_| format!("invalid --ctx: {v}"))?;
            }
            "--gpu-usage-limit" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or("--gpu-usage-limit requires a value")?
                    .to_string_lossy();
                cfg.gpu_usage_limit = v
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --gpu-usage-limit: {v}"))?;
            }
            "--vram-reserve-mib" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or("--vram-reserve-mib requires a value")?
                    .to_string_lossy();
                cfg.vram_reserve_mib = v
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --vram-reserve-mib: {v}"))?;
            }
            "--qr" => cfg.qr = true,
            "--no-qr" => cfg.qr = false,
            "--dry-run" => cfg.dry_run = true,
            other if !other.starts_with('-') && cfg.model.is_none() => {
                cfg.model = Some(PathBuf::from(other));
                cfg.quick = true;
            }
            other => return Err(format!("unknown option for launch: {other}")),
        }
        i += 1;
    }
    Ok(Some(cfg))
}

fn find_models_root() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("STRATA_MODELS_DIR") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(cwd) = env::current_dir() {
        for cand in [cwd.join("models"), cwd.join("Strust").join("models")] {
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    if let Ok(exe) = env::current_exe() {
        let canon = fs::canonicalize(&exe).unwrap_or(exe);
        for anc in canon.ancestors().skip(1).take(6) {
            let cand = anc.join("models");
            if cand.is_dir() {
                return Some(cand);
            }
        }
    }
    let manifest_models = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.join("models"));
    if let Some(p) = manifest_models {
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn collect_local_assets(root: &Path) -> (Vec<LocalItem>, Vec<LocalItem>, Vec<LocalItem>) {
    let mut models = Vec::new();
    let mut drafters = Vec::new();
    let mut loras = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if path.join("adapter_config.json").is_file() {
                    let size = fs::metadata(path.join("adapter_model.safetensors"))
                        .map(|m| m.len())
                        .unwrap_or(0);
                    loras.push(LocalItem {
                        label: format!("{name} (PEFT)"),
                        path,
                        size_bytes: size,
                    });
                } else {
                    stack.push(path);
                }
            } else if name.ends_with(".gguf") {
                let lower = name.to_ascii_lowercase();
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let item = LocalItem {
                    label: name,
                    path,
                    size_bytes: size,
                };
                if lower.contains("lora") {
                    loras.push(item);
                } else if lower.contains("dspark") || lower.contains("draft") {
                    drafters.push(item);
                } else {
                    models.push(item);
                }
            }
        }
    }
    models.sort_by(|a, b| a.label.cmp(&b.label));
    drafters.sort_by(|a, b| a.label.cmp(&b.label));
    loras.sort_by(|a, b| a.label.cmp(&b.label));
    (models, drafters, loras)
}

fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "—".to_string();
    }
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gib >= 1.0 {
        format!("{gib:.2} GiB")
    } else {
        let mib = bytes as f64 / (1024.0 * 1024.0);
        format!("{mib:.0} MiB")
    }
}

fn detect_gpu_summary() -> String {
    if let Ok(out) = Command::new("rocm-smi")
        .args(["--showproductname"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.contains("GPU[0]") && line.contains("Card Series:") {
                    if let Some((_, rhs)) = line.split_once("Card Series:") {
                        return format!("{} (ROCm/HIP)", rhs.trim());
                    }
                }
            }
        }
    }
    if let Ok(out) = Command::new("nvidia-smi")
        .args(["--query-gpu=name", "--format=csv,noheader"])
        .output()
    {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                if !first.trim().is_empty() {
                    return format!("{} (CUDA)", first.trim());
                }
            }
        }
    }
    "Auto-detect (HIP / CUDA / CPU)".to_string()
}

pub fn build_serve_args(cfg: &LaunchConfig) -> Result<Vec<OsString>, String> {
    let model = cfg
        .model
        .as_ref()
        .ok_or("no model selected — download one with `strust downloads get minicpm5-q4`")?;
    let mut out: Vec<OsString> = vec![
        OsString::from("--model"),
        model.as_os_str().to_os_string(),
        OsString::from("--host"),
        OsString::from(&cfg.host),
        OsString::from("--port"),
        OsString::from(cfg.port.to_string()),
        OsString::from("--ctx"),
        OsString::from(cfg.ctx.to_string()),
        OsString::from("--gpu-usage-limit"),
        OsString::from(cfg.gpu_usage_limit.to_string()),
        OsString::from("--vram-reserve-mib"),
        OsString::from(cfg.vram_reserve_mib.to_string()),
    ];
    if !cfg.no_draft {
        if let Some(ref draft) = cfg.draft {
            out.push(OsString::from("--draft"));
            out.push(draft.as_os_str().to_os_string());
            out.push(OsString::from("--draft-conf"));
            out.push(OsString::from(&cfg.draft_conf));
        }
    }
    if let Some(ref lora) = cfg.lora {
        out.push(OsString::from("--lora"));
        out.push(OsString::from(lora));
    }
    if cfg.qr {
        out.push(OsString::from("--qr"));
    }
    if cfg.dry_run {
        out.push(OsString::from("--dry-run"));
    }
    Ok(out)
}

#[cfg(unix)]
struct RawTermGuard {
    orig: libc::termios,
    active: bool,
}

#[cfg(unix)]
impl RawTermGuard {
    fn enter() -> Option<Self> {
        unsafe {
            if libc::isatty(libc::STDIN_FILENO) == 0 || libc::isatty(libc::STDOUT_FILENO) == 0 {
                return None;
            }
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut orig) != 0 {
                return None;
            }
            let mut raw = orig;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) != 0 {
                return None;
            }
            Some(Self { orig, active: true })
        }
    }
}

#[cfg(unix)]
impl Drop for RawTermGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                let _ = libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.orig);
            }
            print!("\x1b[?25h");
            let _ = io::stdout().flush();
        }
    }
}

enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Char(char),
    Quit,
}

#[cfg(unix)]
fn read_key() -> Option<Key> {
    let mut buf = [0u8; 1];
    let mut stdin = io::stdin();
    stdin.read_exact(&mut buf).ok()?;
    match buf[0] {
        b'\r' | b'\n' => Some(Key::Enter),
        3 | b'q' | b'Q' => Some(Key::Quit),
        27 => {
            let mut seq = [0u8; 2];
            if stdin.read_exact(&mut seq).is_ok() && seq[0] == b'[' {
                match seq[1] {
                    b'A' => Some(Key::Up),
                    b'B' => Some(Key::Down),
                    b'C' => Some(Key::Right),
                    b'D' => Some(Key::Left),
                    _ => Some(Key::Quit),
                }
            } else {
                Some(Key::Quit)
            }
        }
        c => Some(Key::Char(c as char)),
    }
}

fn run_tui(mut cfg: LaunchConfig) -> ExitCode {
    let models_root = find_models_root();
    let (models, drafters, loras) = models_root
        .as_deref()
        .map(collect_local_assets)
        .unwrap_or_default();
    let gpu = detect_gpu_summary();

    let mut model_idx: usize = 0;
    let mut draft_idx: usize = if !cfg.no_draft && !drafters.is_empty() { 1 } else { 0 }; // 0 = Off
    let mut lora_idx: usize = 0; // 0 = Off, 1 = auto, 2.. = local loras
    let ctx_choices: &[u32] = &[2048, 4096, 8192, 16384];
    let mut ctx_idx: usize = ctx_choices.iter().position(|&c| c == cfg.ctx).unwrap_or(1);
    let gpu_choices: &[u32] = &[100, 85, 70, 50];
    let mut gpu_idx: usize = gpu_choices
        .iter()
        .position(|&g| g == cfg.gpu_usage_limit)
        .unwrap_or(1);

    let mut selected_row: usize = 0;
    const NUM_ROWS: usize = 10;

    #[cfg(unix)]
    let guard = RawTermGuard::enter();
    #[cfg(unix)]
    if guard.is_none() {
        eprintln!("strust launch: stdin/stdout is not a TTY; pass --model PATH or --quick to launch non-interactively.");
        return ExitCode::from(2);
    }

    print!("\x1b[?25l");
    let _ = io::stdout().flush();

    let version = env!("STRATA_PRODUCT_VERSION");

    loop {
        let model_display = if let Some(m) = models.get(model_idx) {
            format!("{}  ({})", m.label, format_size(m.size_bytes))
        } else {
            "(no local GGUF found — press 'd' to download)".to_string()
        };
        let draft_display = if draft_idx == 0 {
            "Off".to_string()
        } else if let Some(d) = drafters.get(draft_idx - 1) {
            format!("{}  (conf {})", d.label, cfg.draft_conf)
        } else {
            "Off".to_string()
        };
        let lora_display = match lora_idx {
            0 => "Off".to_string(),
            1 => "auto (discover beside model)".to_string(),
            k => loras
                .get(k - 2)
                .map(|l| l.label.clone())
                .unwrap_or_else(|| "Off".to_string()),
        };

        let rows: [(&str, String); NUM_ROWS] = [
            ("Model", model_display),
            ("DSpark Drafter", draft_display),
            ("LoRA Adapter", lora_display),
            ("Context Window", format!("{} tokens", ctx_choices[ctx_idx])),
            ("GPU Usage Limit", format!("{}%", gpu_choices[gpu_idx])),
            ("Server Address", format!("{}:{}", cfg.host, cfg.port)),
            ("QR Mobile Pairing", if cfg.qr { "On".to_string() } else { "Off".to_string() }),
            ("▶ Launch Server", "Start engine + OpenAI/Strata API + QR".to_string()),
            ("⬇ Downloads Catalog", "Browse models, drafters & harness LoRAs".to_string()),
            ("💬 Terminal Chat / Monitor", "Open streaming chat (c) or live monitor (m)".to_string()),
        ];

        print!("\x1b[2J\x1b[H");
        println!("\x1b[1;36m╭──────────────────────────────────────────────────────────────────────╮\x1b[0m");
        println!(
            "\x1b[1;36m│\x1b[0m  \x1b[1mStrust v{version}\x1b[0m  —  Native Rust Launcher & Control Panel             \x1b[1;36m│\x1b[0m"
        );
        println!("\x1b[1;36m╰──────────────────────────────────────────────────────────────────────╯\x1b[0m");
        println!("  \x1b[2mGPU:\x1b[0m    {gpu}");
        if let Some(ref mr) = models_root {
            println!("  \x1b[2mModels:\x1b[0m {} ({} models, {} drafters, {} LoRAs)", mr.display(), models.len(), drafters.len(), loras.len());
        }
        println!();

        for (idx, (label, value)) in rows.iter().enumerate() {
            let active = idx == selected_row;
            if active {
                println!("  \x1b[1;30;46m ▸ {:<24} {:<42} \x1b[0m", label, value);
            } else if idx >= 7 {
                println!("    \x1b[1;32m{:<24}\x1b[0m \x1b[2m{}\x1b[0m", label, value);
            } else {
                println!("    \x1b[1m{:<24}\x1b[0m {}", label, value);
            }
        }
        println!();
        println!("  \x1b[2m↑/↓ Navigate  •  ←/→ or Enter Change/Select  •  s Launch  •  d Downloads  •  c Chat  •  m Monitor  •  q Quit\x1b[0m");
        let _ = io::stdout().flush();

        #[cfg(unix)]
        let key = match read_key() {
            Some(k) => k,
            None => break,
        };
        #[cfg(not(unix))]
        let key = Key::Quit;

        match key {
            Key::Quit => break,
            Key::Up | Key::Char('k') => {
                selected_row = if selected_row == 0 { NUM_ROWS - 1 } else { selected_row - 1 };
            }
            Key::Down | Key::Char('j') => {
                selected_row = (selected_row + 1) % NUM_ROWS;
            }
            Key::Left | Key::Char('h') => match selected_row {
                0 if !models.is_empty() => {
                    model_idx = if model_idx == 0 { models.len() - 1 } else { model_idx - 1 };
                }
                1 => {
                    let n = drafters.len() + 1;
                    draft_idx = if draft_idx == 0 { n - 1 } else { draft_idx - 1 };
                }
                2 => {
                    let n = loras.len() + 2;
                    lora_idx = if lora_idx == 0 { n - 1 } else { lora_idx - 1 };
                }
                3 => ctx_idx = if ctx_idx == 0 { ctx_choices.len() - 1 } else { ctx_idx - 1 },
                4 => gpu_idx = if gpu_idx == 0 { gpu_choices.len() - 1 } else { gpu_idx - 1 },
                5 => cfg.port = cfg.port.saturating_sub(1).max(1024),
                6 => cfg.qr = !cfg.qr,
                _ => {}
            },
            Key::Right | Key::Char('l') => match selected_row {
                0 if !models.is_empty() => model_idx = (model_idx + 1) % models.len(),
                1 => draft_idx = (draft_idx + 1) % (drafters.len() + 1),
                2 => lora_idx = (lora_idx + 1) % (loras.len() + 2),
                3 => ctx_idx = (ctx_idx + 1) % ctx_choices.len(),
                4 => gpu_idx = (gpu_idx + 1) % gpu_choices.len(),
                5 => cfg.port = cfg.port.saturating_add(1),
                6 => cfg.qr = !cfg.qr,
                _ => {}
            },
            Key::Char('s') => {
                // fall through to launch
                #[cfg(unix)]
                drop(guard);
                print!("\x1b[2J\x1b[H\x1b[?25h");
                let _ = io::stdout().flush();
                cfg.model = models.get(model_idx).map(|m| m.path.clone());
                cfg.draft = if draft_idx > 0 {
                    drafters.get(draft_idx - 1).map(|d| d.path.clone())
                } else {
                    None
                };
                cfg.no_draft = draft_idx == 0;
                cfg.lora = match lora_idx {
                    0 => None,
                    1 => Some("auto".to_string()),
                    k => loras.get(k - 2).map(|l| l.path.display().to_string()),
                };
                cfg.ctx = ctx_choices[ctx_idx];
                cfg.gpu_usage_limit = gpu_choices[gpu_idx];
                return match build_serve_args(&cfg) {
                    Ok(sargs) => serve::run(&sargs).unwrap_or(ExitCode::from(1)),
                    Err(e) => {
                        eprintln!("strust launch: {e}");
                        ExitCode::from(1)
                    }
                };
            }
            Key::Char('d') => {
                #[cfg(unix)]
                drop(guard);
                print!("\x1b[2J\x1b[H\x1b[?25h");
                let _ = io::stdout().flush();
                return downloads::run(&[OsString::from("list")]).unwrap_or(ExitCode::SUCCESS);
            }
            Key::Char('c') => {
                #[cfg(unix)]
                drop(guard);
                print!("\x1b[2J\x1b[H\x1b[?25h");
                let _ = io::stdout().flush();
                let url = format!("http://127.0.0.1:{}", cfg.port);
                return chat::run(&[OsString::from("--url"), OsString::from(url)])
                    .unwrap_or(ExitCode::SUCCESS);
            }
            Key::Char('m') => {
                #[cfg(unix)]
                drop(guard);
                print!("\x1b[2J\x1b[H\x1b[?25h");
                let _ = io::stdout().flush();
                let url = format!("http://127.0.0.1:{}", cfg.port);
                return monitor::run(&[OsString::from("--url"), OsString::from(url)])
                    .unwrap_or(ExitCode::SUCCESS);
            }
            Key::Enter => match selected_row {
                0 if !models.is_empty() => model_idx = (model_idx + 1) % models.len(),
                1 => draft_idx = (draft_idx + 1) % (drafters.len() + 1),
                2 => lora_idx = (lora_idx + 1) % (loras.len() + 2),
                3 => ctx_idx = (ctx_idx + 1) % ctx_choices.len(),
                4 => gpu_idx = (gpu_idx + 1) % gpu_choices.len(),
                5 => cfg.port = if cfg.port == 8080 { 8081 } else { 8080 },
                6 => cfg.qr = !cfg.qr,
                7 => {
                    #[cfg(unix)]
                    drop(guard);
                    print!("\x1b[2J\x1b[H\x1b[?25h");
                    let _ = io::stdout().flush();
                    cfg.model = models.get(model_idx).map(|m| m.path.clone());
                    cfg.draft = if draft_idx > 0 {
                        drafters.get(draft_idx - 1).map(|d| d.path.clone())
                    } else {
                        None
                    };
                    cfg.no_draft = draft_idx == 0;
                    cfg.lora = match lora_idx {
                        0 => None,
                        1 => Some("auto".to_string()),
                        k => loras.get(k - 2).map(|l| l.path.display().to_string()),
                    };
                    cfg.ctx = ctx_choices[ctx_idx];
                    cfg.gpu_usage_limit = gpu_choices[gpu_idx];
                    return match build_serve_args(&cfg) {
                        Ok(sargs) => serve::run(&sargs).unwrap_or(ExitCode::from(1)),
                        Err(e) => {
                            eprintln!("strust launch: {e}");
                            ExitCode::from(1)
                        }
                    };
                }
                8 => {
                    #[cfg(unix)]
                    drop(guard);
                    print!("\x1b[2J\x1b[H\x1b[?25h");
                    let _ = io::stdout().flush();
                    return downloads::run(&[OsString::from("list")]).unwrap_or(ExitCode::SUCCESS);
                }
                9 => {
                    #[cfg(unix)]
                    drop(guard);
                    print!("\x1b[2J\x1b[H\x1b[?25h");
                    let _ = io::stdout().flush();
                    let url = format!("http://127.0.0.1:{}", cfg.port);
                    return chat::run(&[OsString::from("--url"), OsString::from(url)])
                        .unwrap_or(ExitCode::SUCCESS);
                }
                _ => {}
            },
            _ => {}
        }
    }

    print!("\x1b[2J\x1b[H\x1b[?25h");
    let _ = io::stdout().flush();
    ExitCode::SUCCESS
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let mut cfg = match parse(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust launch: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    if cfg.quick || cfg.model.is_some() {
        if cfg.model.is_none() || (!cfg.no_draft && cfg.draft.is_none()) {
            if let Some(root) = find_models_root() {
                let (models, drafters, _) = collect_local_assets(&root);
                if cfg.model.is_none() {
                    cfg.model = models.first().map(|m| m.path.clone());
                }
                if !cfg.no_draft && cfg.draft.is_none() {
                    cfg.draft = drafters.first().map(|d| d.path.clone());
                }
            }
        }
        return match build_serve_args(&cfg) {
            Ok(sargs) => serve::run(&sargs).or(Some(ExitCode::from(1))),
            Err(e) => {
                eprintln!("strust launch: {e}");
                Some(ExitCode::from(1))
            }
        };
    }

    Some(run_tui(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_launch_and_builds_serve_args() {
        let args: Vec<OsString> = [
            "--model",
            "/tmp/model.gguf",
            "--draft",
            "/tmp/dspark.gguf",
            "--lora",
            "auto",
            "--port",
            "9090",
            "--ctx",
            "8192",
            "--gpu-usage-limit",
            "100",
            "--dry-run",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let cfg = parse(&args).unwrap().unwrap();
        assert!(cfg.quick);
        assert_eq!(cfg.port, 9090);
        assert_eq!(cfg.ctx, 8192);
        let serve_args = build_serve_args(&cfg).unwrap();
        let joined: Vec<String> = serve_args
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        assert!(joined.contains(&"--model".to_string()));
        assert!(joined.contains(&"/tmp/model.gguf".to_string()));
        assert!(joined.contains(&"--draft".to_string()));
        assert!(joined.contains(&"/tmp/dspark.gguf".to_string()));
        assert!(joined.contains(&"--lora".to_string()));
        assert!(joined.contains(&"auto".to_string()));
        assert!(joined.contains(&"--qr".to_string()));
        assert!(joined.contains(&"--dry-run".to_string()));
    }
}
