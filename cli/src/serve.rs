//! `strata serve`: launch `strata-minicpm5` natively with desktop safety flags,
//! optional `--api-key`, UDP LAN discovery beacon, and optional terminal `--qr` pairing.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::qr;

#[derive(Debug, Clone, PartialEq, Eq)]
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
}
