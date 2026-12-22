//! `strata serve`: launch `strata-minicpm5` natively with desktop safety flags,
//! optional `--api-key`, UDP LAN discovery beacon, and optional terminal `--qr` pairing.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::qr;

#[derive(Debug, Clone, PartialEq)]
pub struct LoraSpec {
    pub path: PathBuf,
    pub scale: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServeConfig {
    pub model: PathBuf,
    pub engine: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub ctx: Option<u32>,
    pub gen: Option<u32>,
    pub served_model_name: Option<String>,
    pub api_key: Option<String>,
    pub vram_mib: Option<u64>,
    pub vram_reserve_mib: Option<u64>,
    pub gpu_usage_limit: Option<u8>,
    pub loras: Vec<LoraSpec>,
    pub draft: Option<PathBuf>,
    pub draft_window: Option<u8>,
    pub draft_conf: Option<f64>,
    pub cpu_only: bool,
    pub no_mmap: bool,
    pub no_discovery: bool,
    pub discovery_port: Option<u16>,
    pub show_plan: bool,
    pub print_qr: bool,
    pub dry_run: bool,
}

pub fn resolve_engine(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(env_p) = env::var_os("STRATA_MINICPM5_BIN") {
        let p = PathBuf::from(env_p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = env::current_exe() {
        for anc in exe.ancestors().skip(1).take(6) {
            let cand = anc.join("engines").join("strata-minicpm5");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let cwd_cand = PathBuf::from("engines").join("strata-minicpm5");
    if cwd_cand.is_file() {
        return Some(cwd_cand);
    }
    for name in ["strata-minicpm5"] {
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn is_valid_peft_dir(dir: &Path) -> bool {
    dir.is_dir()
        && dir.join("adapter_config.json").is_file()
        && dir.join("adapter_model.safetensors").is_file()
}

fn has_lora_file_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("safetensors") || e.eq_ignore_ascii_case("gguf"))
        .unwrap_or(false)
}

fn validate_lora_path(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        if is_valid_peft_dir(path) {
            return Ok(());
        }
        return Err(format!(
            "invalid --lora directory '{}': expected adapter_config.json and adapter_model.safetensors",
            path.display()
        ));
    }
    if path.is_file() {
        if has_lora_file_ext(path) {
            return Ok(());
        }
        return Err(format!(
            "invalid --lora file '{}': expected a .safetensors or .gguf LoRA file (or a PEFT directory)",
            path.display()
        ));
    }
    Err(format!(
        "invalid --lora path '{}': path does not exist",
        path.display()
    ))
}

fn parse_lora_scale(raw: &str) -> Result<f64, String> {
    let scale: f64 = raw
        .parse()
        .map_err(|_| format!("invalid --lora scale '{raw}' (expected a float > 0)"))?;
    if !scale.is_finite() || scale <= 0.0 {
        return Err(format!(
            "invalid --lora scale '{raw}' (must be a finite float > 0)"
        ));
    }
    Ok(scale)
}

fn parse_lora_raw(raw: &str) -> Result<(String, Option<f64>), String> {
    if raw.is_empty() {
        return Err("--lora requires a path or 'auto'".to_string());
    }
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(("auto".to_string(), None));
    }
    if let Some(rest) = raw.strip_prefix("auto:").or_else(|| raw.strip_prefix("AUTO:")) {
        return Ok(("auto".to_string(), Some(parse_lora_scale(rest)?)));
    }
    if Path::new(raw).exists() {
        return Ok((raw.to_string(), None));
    }
    if let Some((left, right)) = raw.rsplit_once(':') {
        let is_windows_drive = left.len() == 1
            && left.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && (right.starts_with('\\') || right.starts_with('/'));
        if !is_windows_drive && !right.contains('/') && !right.contains('\\') {
            if left.is_empty() {
                return Err(format!("invalid --lora spec '{raw}': missing path"));
            }
            return Ok((left.to_string(), Some(parse_lora_scale(right)?)));
        }
    }
    Ok((raw.to_string(), None))
}

fn discover_lora_beside_model(model: &Path) -> Result<PathBuf, String> {
    let model_dir = model
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let adapter_sub = model_dir.join("adapter");
    if is_valid_peft_dir(&adapter_sub) {
        return Ok(adapter_sub);
    }
    if adapter_sub.is_dir() {
        let adapter_gguf = adapter_sub.join("adapter.gguf");
        if adapter_gguf.is_file() {
            return Ok(adapter_gguf);
        }
        if let Ok(entries) = std::fs::read_dir(&adapter_sub) {
            let mut candidates: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && has_lora_file_ext(p))
                .collect();
            candidates.sort();
            if let Some(first) = candidates.into_iter().next() {
                return Ok(first);
            }
        }
    }

    if is_valid_peft_dir(model_dir) {
        return Ok(model_dir.to_path_buf());
    }

    Err(format!(
        "--lora auto could not find adapter/ or adapter_config.json + adapter_model.safetensors beside --model '{}'",
        model.display()
    ))
}

pub fn parse_args(args: &[OsString]) -> Result<Option<ServeConfig>, String> {
    let words: Vec<&str> = args
        .iter()
        .map(|a| a.to_str().ok_or_else(|| "non-UTF-8 argument".to_string()))
        .collect::<Result<Vec<_>, _>>()?;

    let mut model: Option<PathBuf> = None;
    let mut engine: Option<PathBuf> = None;
    let mut host: Option<String> = None;
    let mut port: u16 = 8080;
    let mut ctx: Option<u32> = None;
    let mut gen: Option<u32> = None;
    let mut served_model_name: Option<String> = None;
    let mut api_key: Option<String> = env::var("STRATA_API_KEY").ok().filter(|s| !s.is_empty());
    let mut vram_mib: Option<u64> = None;
    let mut vram_reserve_mib: Option<u64> = None;
    let mut gpu_usage_limit: Option<u8> = None;
    let mut raw_loras: Vec<(String, Option<f64>)> = Vec::new();
    let mut draft: Option<PathBuf> = None;
    let mut draft_window: Option<u8> = None;
    let mut draft_conf: Option<f64> = None;
    let mut cpu_only = false;
    let mut no_mmap = false;
    let mut no_discovery = false;
    let mut discovery_port: Option<u16> = None;
    let mut show_plan = false;
    let mut print_qr = false;
    let mut dry_run = false;

    let mut i = 0;
    while i < words.len() {
        let arg = words[i];
        let next = |idx: &mut usize, flag: &str| -> Result<&str, String> {
            *idx += 1;
            words
                .get(*idx)
                .copied()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match arg {
            "-h" | "--help" => {
                println!(
                    "usage: strata serve --model PATH [--model-path PATH] [--host HOST] [--port PORT] [--ctx N] [--gen N]\n\
                     \x20      [--served-model-name NAME] [--api-key KEY] [--engine PATH]\n\
                     \x20      [--lora PATH[:SCALE]|auto]... [--draft PATH|--draft-model PATH] [--draft-window 1..16] [--draft-conf 0.0..1.0]\n\
                     \x20      [--vram-mib N] [--vram-reserve-mib N] [--gpu-usage-limit 1..100]\n\
                     \x20      [--cpu-only] [--no-mmap] [--no-discovery] [--discovery-port PORT]\n\
                     \x20      [--show-plan] [--qr] [--dry-run]"
                );
                return Ok(None);
            }
            "--model" | "--model-path" => model = Some(PathBuf::from(next(&mut i, arg)?)),
            "--engine" => engine = Some(PathBuf::from(next(&mut i, "--engine")?)),
            "--host" => host = Some(next(&mut i, "--host")?.to_string()),
            "--port" => {
                let v = next(&mut i, "--port")?;
                port = v.parse().map_err(|_| format!("invalid --port '{v}'"))?;
            }
            "--ctx" => {
                let v = next(&mut i, "--ctx")?;
                ctx = Some(v.parse().map_err(|_| format!("invalid --ctx '{v}'"))?);
            }
            "--gen" => {
                let v = next(&mut i, "--gen")?;
                gen = Some(v.parse().map_err(|_| format!("invalid --gen '{v}'"))?);
            }
            "--served-model-name" => {
                served_model_name = Some(next(&mut i, "--served-model-name")?.to_string())
            }
            "--api-key" => api_key = Some(next(&mut i, "--api-key")?.to_string()),
            "--lora" => {
                let v = next(&mut i, "--lora")?;
                raw_loras.push(parse_lora_raw(v)?);
            }
            "--draft" | "--draft-model" => {
                let v = next(&mut i, arg)?;
                if v.is_empty() {
                    return Err(format!("{arg} requires a non-empty path"));
                }
                draft = Some(PathBuf::from(v));
            }
            "--draft-window" => {
                let v = next(&mut i, "--draft-window")?;
                let n: u8 = v
                    .parse()
                    .map_err(|_| format!("invalid --draft-window '{v}'"))?;
                if !(1..=16).contains(&n) {
                    return Err("--draft-window must be between 1 and 16".to_string());
                }
                draft_window = Some(n);
            }
            "--draft-conf" => {
                let v = next(&mut i, "--draft-conf")?;
                let f: f64 = v
                    .parse()
                    .map_err(|_| format!("invalid --draft-conf '{v}'"))?;
                if !f.is_finite() || !(0.0..=1.0).contains(&f) {
                    return Err("--draft-conf must be between 0.0 and 1.0".to_string());
                }
                draft_conf = Some(f);
            }
            "--vram-mib" => {
                let v = next(&mut i, "--vram-mib")?;
                let n: u64 = v.parse().map_err(|_| format!("invalid --vram-mib '{v}'"))?;
                if n == 0 {
                    return Err("--vram-mib must be > 0".to_string());
                }
                vram_mib = Some(n);
            }
            "--vram-reserve-mib" => {
                let v = next(&mut i, "--vram-reserve-mib")?;
                let n: u64 = v
                    .parse()
                    .map_err(|_| format!("invalid --vram-reserve-mib '{v}'"))?;
                vram_reserve_mib = Some(n);
            }
            "--gpu-usage-limit" => {
                let v = next(&mut i, "--gpu-usage-limit")?;
                let n: u8 = v
                    .parse()
                    .map_err(|_| format!("invalid --gpu-usage-limit '{v}'"))?;
                if !(1..=100).contains(&n) {
                    return Err("--gpu-usage-limit must be between 1 and 100".to_string());
                }
                gpu_usage_limit = Some(n);
            }
            "--discovery-port" => {
                let v = next(&mut i, "--discovery-port")?;
                discovery_port = Some(
                    v.parse()
                        .map_err(|_| format!("invalid --discovery-port '{v}'"))?,
                );
            }
            "--cpu-only" => cpu_only = true,
            "--no-mmap" => no_mmap = true,
            "--no-discovery" => no_discovery = true,
            "--show-plan" => show_plan = true,
            "--qr" => print_qr = true,
            "--dry-run" => dry_run = true,
            other => return Err(format!("unknown argument '{other}'")),
        }
        i += 1;
    }

    let model = model.ok_or_else(|| "missing required --model PATH (or --model-path PATH)".to_string())?;

    let mut loras = Vec::with_capacity(raw_loras.len());
    for (raw_path, scale) in raw_loras {
        let resolved = if raw_path == "auto" {
            discover_lora_beside_model(&model)?
        } else {
            let p = PathBuf::from(&raw_path);
            validate_lora_path(&p)?;
            p
        };
        loras.push(LoraSpec {
            path: resolved,
            scale,
        });
    }

    let host = host.unwrap_or_else(|| {
        if print_qr {
            "0.0.0.0".to_string()
        } else {
            "127.0.0.1".to_string()
        }
    });

    Ok(Some(ServeConfig {
        model,
        engine,
        host,
        port,
        ctx,
        gen,
        served_model_name,
        api_key,
        vram_mib,
        vram_reserve_mib,
        gpu_usage_limit,
        loras,
        draft,
        draft_window,
        draft_conf,
        cpu_only,
        no_mmap,
        no_discovery,
        discovery_port,
        show_plan,
        print_qr,
        dry_run,
    }))
}

pub fn build_engine_args(cfg: &ServeConfig) -> Vec<OsString> {
    let mut out = Vec::new();
    out.push(OsString::from("--model"));
    out.push(cfg.model.as_os_str().to_os_string());
    if cfg.show_plan {
        out.push(OsString::from("--show-plan"));
    } else {
        out.push(OsString::from("--host"));
        out.push(OsString::from(&cfg.host));
        out.push(OsString::from("--port"));
        out.push(OsString::from(cfg.port.to_string()));
    }
    if let Some(ctx) = cfg.ctx {
        out.push(OsString::from("--ctx"));
        out.push(OsString::from(ctx.to_string()));
    }
    if let Some(gen) = cfg.gen {
        out.push(OsString::from("--gen"));
        out.push(OsString::from(gen.to_string()));
    }
    if let Some(ref name) = cfg.served_model_name {
        out.push(OsString::from("--served-model-name"));
        out.push(OsString::from(name));
    }
    if let Some(ref key) = cfg.api_key {
        out.push(OsString::from("--api-key"));
        out.push(OsString::from(key));
    }
    if let Some(v) = cfg.vram_mib {
        out.push(OsString::from("--vram-mib"));
        out.push(OsString::from(v.to_string()));
    }
    if let Some(v) = cfg.vram_reserve_mib {
        out.push(OsString::from("--vram-reserve-mib"));
        out.push(OsString::from(v.to_string()));
    }
    if let Some(v) = cfg.gpu_usage_limit {
        out.push(OsString::from("--gpu-usage-limit"));
        out.push(OsString::from(v.to_string()));
    }
    for lora in &cfg.loras {
        out.push(OsString::from("--lora"));
        match lora.scale {
            Some(scale) => out.push(OsString::from(format!("{}:{scale}", lora.path.display()))),
            None => out.push(lora.path.as_os_str().to_os_string()),
        }
    }
    if let Some(ref draft) = cfg.draft {
        out.push(OsString::from("--draft"));
        out.push(draft.as_os_str().to_os_string());
    }
    if let Some(w) = cfg.draft_window {
        out.push(OsString::from("--draft-window"));
        out.push(OsString::from(w.to_string()));
    }
    if let Some(c) = cfg.draft_conf {
        out.push(OsString::from("--draft-conf"));
        out.push(OsString::from(c.to_string()));
    }
    if cfg.cpu_only {
        out.push(OsString::from("--cpu-only"));
    }
    if cfg.no_mmap {
        out.push(OsString::from("--no-mmap"));
    }
    if cfg.no_discovery {
        out.push(OsString::from("--no-discovery"));
    }
    if let Some(dp) = cfg.discovery_port {
        out.push(OsString::from("--discovery-port"));
        out.push(OsString::from(dp.to_string()));
    }
    out
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let cfg = match parse_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strata serve: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let engine_args = build_engine_args(&cfg);
    if cfg.print_qr && !cfg.show_plan {
        let mut qr_args = vec![
            OsString::from("--host"),
            OsString::from(&cfg.host),
            OsString::from("--port"),
            OsString::from(cfg.port.to_string()),
        ];
        if let Some(ref name) = cfg.served_model_name {
            qr_args.push(OsString::from("--model"));
            qr_args.push(OsString::from(name));
        }
        if let Some(ref key) = cfg.api_key {
            qr_args.push(OsString::from("--api-key"));
            qr_args.push(OsString::from(key));
        }
        let _ = qr::run(&qr_args);
        println!();
    }

    if cfg.dry_run {
        let exe = resolve_engine(cfg.engine.as_deref())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "strata-minicpm5".to_string());
        let joined = engine_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        println!("{exe} {joined}");
        return Some(ExitCode::SUCCESS);
    }

    let Some(engine_path) = resolve_engine(cfg.engine.as_deref()) else {
        eprintln!(
            "strata serve: could not locate `strata-minicpm5` (set --engine PATH or $STRATA_MINICPM5_BIN)"
        );
        return Some(ExitCode::from(5));
    };

    let mut cmd = Command::new(engine_path);
    cmd.args(&engine_args);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("strata serve: failed to exec engine: {err}");
        Some(ExitCode::from(5))
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(st) => Some(ExitCode::from(st.code().unwrap_or(1) as u8)),
            Err(err) => {
                eprintln!("strata serve: failed to launch engine: {err}");
                Some(ExitCode::from(5))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_serve_flags_and_defaults_host_with_qr() {
        let cfg = parse_args(&os(&[
            "--model",
            "models/mc5.gguf",
            "--port",
            "9000",
            "--vram-reserve-mib",
            "1792",
            "--gpu-usage-limit",
            "85",
            "--api-key",
            "sk-abc",
            "--qr",
        ]))
        .unwrap()
        .unwrap();

        assert_eq!(cfg.model, PathBuf::from("models/mc5.gguf"));
        assert_eq!(cfg.host, "0.0.0.0");
        assert_eq!(cfg.port, 9000);
        assert_eq!(cfg.vram_reserve_mib, Some(1792));
        assert_eq!(cfg.gpu_usage_limit, Some(85));
        assert_eq!(cfg.api_key.as_deref(), Some("sk-abc"));
        assert!(cfg.print_qr);

        let args = build_engine_args(&cfg);
        let strs: Vec<String> = args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(strs.contains(&"--vram-reserve-mib".to_string()));
        assert!(strs.contains(&"1792".to_string()));
        assert!(strs.contains(&"--gpu-usage-limit".to_string()));
        assert!(strs.contains(&"85".to_string()));
        assert!(strs.contains(&"--api-key".to_string()));
    }

    #[test]
    fn rejects_invalid_gpu_limit_and_missing_model() {
        assert!(parse_args(&os(&["--port", "8080"])).is_err());
        assert!(parse_args(&os(&[
            "--model",
            "a.gguf",
            "--gpu-usage-limit",
            "150",
        ]))
        .is_err());
    }

    #[test]
    fn accepts_model_path_alias_matching_upstream_v0236() {
        let cfg = parse_args(&os(&[
            "--model-path",
            "models/glimmer.gguf",
            "--dry-run",
            "--qr",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(cfg.model, PathBuf::from("models/glimmer.gguf"));
        assert_eq!(cfg.host, "0.0.0.0");
        assert!(cfg.dry_run);
        assert!(cfg.print_qr);

        let args = build_engine_args(&cfg);
        assert_eq!(args[0], OsString::from("--model"));
        assert_eq!(args[1], OsString::from("models/glimmer.gguf"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "strata_serve_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_repeatable_lora_with_scale_and_validates_paths() {
        let dir = temp_dir("lora");
        let peft = dir.join("qwen4-pi-lora");
        std::fs::create_dir_all(&peft).unwrap();
        std::fs::write(peft.join("adapter_config.json"), "{}").unwrap();
        std::fs::write(peft.join("adapter_model.safetensors"), "weights").unwrap();

        let gguf_lora = dir.join("adapter.gguf");
        std::fs::write(&gguf_lora, "gguf").unwrap();

        let st_lora = dir.join("extra.safetensors");
        std::fs::write(&st_lora, "st").unwrap();

        let gguf_with_scale = format!("{}:0.8", gguf_lora.display());
        let st_with_scale = format!("{}:1.25", st_lora.display());
        let cfg = parse_args(&os(&[
            "--model",
            "models/mc5.gguf",
            "--lora",
            peft.to_str().unwrap(),
            "--lora",
            &gguf_with_scale,
            "--lora",
            &st_with_scale,
        ]))
        .unwrap()
        .unwrap();

        assert_eq!(cfg.loras.len(), 3);
        assert_eq!(cfg.loras[0], LoraSpec { path: peft.clone(), scale: None });
        assert_eq!(
            cfg.loras[1],
            LoraSpec { path: gguf_lora.clone(), scale: Some(0.8) }
        );
        assert_eq!(
            cfg.loras[2],
            LoraSpec { path: st_lora.clone(), scale: Some(1.25) }
        );

        let args: Vec<String> = build_engine_args(&cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let lora_pairs: Vec<_> = args
            .windows(2)
            .filter(|w| w[0] == "--lora")
            .map(|w| w[1].clone())
            .collect();
        assert_eq!(
            lora_pairs,
            vec![
                peft.display().to_string(),
                format!("{}:0.8", gguf_lora.display()),
                format!("{}:1.25", st_lora.display()),
            ]
        );

        // Invalid scale <= 0, non-float scale, missing path, invalid file ext, incomplete PEFT dir
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            &format!("{}:0", gguf_lora.display())
        ]))
        .is_err());
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            &format!("{}:-0.5", gguf_lora.display())
        ]))
        .is_err());
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            &format!("{}:abc", gguf_lora.display())
        ]))
        .is_err());
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            dir.join("missing.gguf").to_str().unwrap()
        ]))
        .is_err());

        let bad_file = dir.join("not_a_lora.txt");
        std::fs::write(&bad_file, "txt").unwrap();
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            bad_file.to_str().unwrap()
        ]))
        .is_err());

        let incomplete_peft = dir.join("incomplete_peft");
        std::fs::create_dir_all(&incomplete_peft).unwrap();
        std::fs::write(incomplete_peft.join("adapter_config.json"), "{}").unwrap();
        assert!(parse_args(&os(&[
            "--model",
            "m.gguf",
            "--lora",
            incomplete_peft.to_str().unwrap()
        ]))
        .is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lora_auto_discovers_adapter_dir_or_adapter_config_beside_model() {
        let dir = temp_dir("lora_auto");
        let model_path = dir.join("model.gguf");
        std::fs::write(&model_path, "model").unwrap();

        // Fails cleanly when no adapter exists beside --model
        assert!(parse_args(&os(&[
            "--model",
            model_path.to_str().unwrap(),
            "--lora",
            "auto"
        ]))
        .is_err());

        // Discovers adapter_config.json + adapter_model.safetensors in model dir
        std::fs::write(dir.join("adapter_config.json"), "{}").unwrap();
        std::fs::write(dir.join("adapter_model.safetensors"), "weights").unwrap();
        let cfg = parse_args(&os(&[
            "--lora",
            "auto",
            "--model",
            model_path.to_str().unwrap(),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(cfg.loras[0].path, dir);

        // Prefers adapter/ subdirectory when present
        let adapter_sub = dir.join("adapter");
        std::fs::create_dir_all(&adapter_sub).unwrap();
        std::fs::write(adapter_sub.join("adapter_config.json"), "{}").unwrap();
        std::fs::write(adapter_sub.join("adapter_model.safetensors"), "weights").unwrap();
        let cfg2 = parse_args(&os(&[
            "--model",
            model_path.to_str().unwrap(),
            "--lora",
            "auto:0.75",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(cfg2.loras[0].path, adapter_sub);
        assert_eq!(cfg2.loras[0].scale, Some(0.75));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_and_forwards_draft_flags_and_validates_ranges() {
        let cfg = parse_args(&os(&[
            "--model",
            "models/mc5.gguf",
            "--draft-model",
            "models/dspark.gguf",
            "--draft-window",
            "7",
            "--draft-conf",
            "0.6",
        ]))
        .unwrap()
        .unwrap();

        assert_eq!(cfg.draft, Some(PathBuf::from("models/dspark.gguf")));
        assert_eq!(cfg.draft_window, Some(7));
        assert_eq!(cfg.draft_conf, Some(0.6));

        let args: Vec<String> = build_engine_args(&cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--draft", "models/dspark.gguf"]));
        assert!(args.windows(2).any(|w| w == ["--draft-window", "7"]));
        assert!(args.windows(2).any(|w| w == ["--draft-conf", "0.6"]));

        // Also test --draft alias
        let cfg2 = parse_args(&os(&[
            "--model",
            "models/mc5.gguf",
            "--draft",
            "models/1b.gguf",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(cfg2.draft, Some(PathBuf::from("models/1b.gguf")));

        // Boundary validations
        assert!(parse_args(&os(&["--model", "m.gguf", "--draft-window", "0"])).is_err());
        assert!(parse_args(&os(&["--model", "m.gguf", "--draft-window", "17"])).is_err());
        assert!(parse_args(&os(&["--model", "m.gguf", "--draft-conf", "-0.1"])).is_err());
        assert!(parse_args(&os(&["--model", "m.gguf", "--draft-conf", "1.1"])).is_err());
    }
}
