//! `strust launch` (and bare `strust`): native Rust interactive TUI & one-shot launcher.
//!
//! Replaces the old Python `strata launch` TUI with a zero-dependency native Rust terminal
//! interface that discovers local GGUF models, DSpark drafters, and PEFT/GGUF LoRA adapters,
//! shows hardware info, and launches `strata serve` / `strata-minicpm5` with QR pairing.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::tui_store::{Preset, PresetStore};
use crate::{serve, tui_app};

#[derive(Debug, Clone)]
pub struct LocalItem {
    pub label: String,
    pub path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub preset: Option<String>,
    pub tune: Option<String>,
    pub tune_allow_small: bool,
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
            preset: None,
            tune: None,
            tune_allow_small: false,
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
           strust launch --preset NAME [--tune skip|quick|thorough] [--tune-allow-small] [--dry-run]\n\
           strust                        (opens the interactive TUI when attached to a terminal)\n\n\
         OPTIONS:\n\
           --preset NAME                 Load and launch a saved preset from presets.json\n\
           --tune skip|quick|thorough    Override preset auto-tune mode before launching\n\
           --tune-allow-small            Allow auto-tuning on smaller models\n\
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
            "--preset" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or("--preset requires a name")?
                    .to_string_lossy()
                    .to_string();
                if v.trim().is_empty() {
                    return Err("--preset name cannot be empty".to_string());
                }
                cfg.preset = Some(v);
            }
            "--tune" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or("--tune requires skip, quick, or thorough")?
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if !matches!(v.as_str(), "skip" | "quick" | "thorough") {
                    return Err(format!(
                        "invalid --tune '{v}' (expected skip, quick, or thorough)"
                    ));
                }
                cfg.tune = Some(v);
            }
            "--tune-allow-small" => {
                cfg.tune_allow_small = true;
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

fn format_shell_cmd(program: &str, args: &[OsString]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string());
    for a in args {
        let s = a.to_string_lossy();
        if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
            parts.push(format!("'{}'", s.replace('\'', "'\\''")));
        } else {
            parts.push(s.to_string());
        }
    }
    parts.join(" ")
}

fn apply_launch_overrides(preset: &mut Preset, cfg: &LaunchConfig) {
    if let Some(ref mode) = cfg.tune {
        preset.config.tune = mode.clone();
    }
    if cfg.tune_allow_small {
        preset.config.tune_allow_small = true;
    }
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

    if let Some(ref preset_name) = cfg.preset {
        let store = match PresetStore::load() {
            Ok(s) => s,
            Err(err) => {
                eprintln!("strust launch: failed to load presets: {err}");
                return Some(ExitCode::from(1));
            }
        };
        let Some(mut preset) = store.get(preset_name).cloned() else {
            eprintln!("strust launch: preset '{preset_name}' not found");
            return Some(ExitCode::from(1));
        };
        apply_launch_overrides(&mut preset, &cfg);
        if cfg.dry_run {
            let serve_args = preset.config.build_serve_args();
            println!("{}", format_shell_cmd("strust serve", &serve_args));
            return Some(ExitCode::SUCCESS);
        }
        return Some(tui_app::launch_preset_with_monitor(&preset));
    }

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

    Some(tui_app::run_tui_app())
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

    #[test]
    fn parses_preset_and_tune_flags() {
        let args: Vec<OsString> = [
            "--preset",
            "Preset 23",
            "--tune",
            "thorough",
            "--tune-allow-small",
            "--dry-run",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let cfg = parse(&args).unwrap().unwrap();
        assert_eq!(cfg.preset.as_deref(), Some("Preset 23"));
        assert_eq!(cfg.tune.as_deref(), Some("thorough"));
        assert!(cfg.tune_allow_small);
        assert!(cfg.dry_run);

        let bad_tune: Vec<OsString> = ["--preset", "P", "--tune", "turbo"]
            .iter()
            .map(OsString::from)
            .collect();
        assert!(parse(&bad_tune).is_err());

        let mut preset = Preset::new("Preset 23", crate::tui_settings::PresetConfig::default());
        assert_eq!(preset.config.tune, "skip");
        assert!(!preset.config.tune_allow_small);
        apply_launch_overrides(&mut preset, &cfg);
        assert_eq!(preset.config.tune, "thorough");
        assert!(preset.config.tune_allow_small);

        let cmd = format_shell_cmd("strust serve", &preset.config.build_serve_args());
        assert!(cmd.starts_with("strust serve "));
    }
}
