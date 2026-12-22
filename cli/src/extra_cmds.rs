//! Native Rust implementations of `scan`, `bench`, `drafting`, and `split`.
//!
//! Reference Python commands: `terminal/strata_cli/{scan_cmd.py,bench.py,drafting_cmd.py,split_cmd.py}`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde::Serialize;
use serde_json::{json, Value};

use crate::downloads::{self, Category};
use crate::families;
use crate::serve;
use crate::tui_catalog::{self, FitEstimate, HardwareSummary};

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn to_utf8_words(args: &[OsString]) -> Result<Vec<&str>, String> {
    args.iter()
        .map(|a| a.to_str().ok_or_else(|| "non-UTF-8 argument".to_string()))
        .collect()
}

fn parse_u32_pos(raw: &str, flag: &str) -> Result<u32, String> {
    let val: u32 = raw
        .parse()
        .map_err(|_| format!("invalid {flag} value '{raw}' (expected positive integer)"))?;
    if val == 0 {
        return Err(format!("{flag} must be >= 1"));
    }
    Ok(val)
}

fn parse_u64(raw: &str, flag: &str) -> Result<u64, String> {
    raw.parse::<u64>()
        .map_err(|_| format!("invalid {flag} value '{raw}' (expected non-negative integer)"))
}

fn format_cmd_arg(s: &str) -> String {
    if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c == '\'' || c == '"') {
        format!("'{}'", s.replace('\'', "'\\''"))
    } else {
        s.to_string()
    }
}

fn format_cmd_line(exe: &str, args: &[OsString]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(format_cmd_arg(exe));
    for a in args {
        parts.push(format_cmd_arg(&a.to_string_lossy()));
    }
    parts.join(" ")
}

fn round1(n: f64) -> f64 {
    (n * 10.0).round() / 10.0
}

fn bytes_to_gb(bytes: u64) -> f64 {
    round1(bytes as f64 / 1e9)
}

// ---------------------------------------------------------------------------
// 1. `strust scan [--dir PATH] [--json] [--help]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GgufHeader {
    pub magic: String,
    pub version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
}

fn parse_gguf_header_bytes(buf: &[u8]) -> Result<GgufHeader, String> {
    if buf.len() < 8 {
        return Err("file too short for GGUF header".to_string());
    }
    if &buf[0..4] != b"GGUF" {
        let shown: String = buf[0..4]
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        return Err(format!("invalid GGUF magic '{shown}'"));
    }
    let version = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    match version {
        1 => {
            if buf.len() < 16 {
                return Err("truncated GGUF v1 header".to_string());
            }
            let tensor_count = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]) as u64;
            let kv_count = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]) as u64;
            Ok(GgufHeader {
                magic: "GGUF".to_string(),
                version,
                tensor_count,
                kv_count,
            })
        }
        2 | 3 => {
            if buf.len() < 24 {
                return Err(format!("truncated GGUF v{version} header"));
            }
            let tensor_count = u64::from_le_bytes([
                buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
            ]);
            let kv_count = u64::from_le_bytes([
                buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23],
            ]);
            Ok(GgufHeader {
                magic: "GGUF".to_string(),
                version,
                tensor_count,
                kv_count,
            })
        }
        other => Err(format!("unsupported GGUF version {other}")),
    }
}

/// Read the binary header (magic, version, tensor_count, kv_count) of a `.gguf` file.
pub fn read_gguf_header(path: &Path) -> Result<GgufHeader, String> {
    let mut file = File::open(path).map_err(|e| format!("cannot open file: {e}"))?;
    let mut buf = [0u8; 24];
    let mut read_total = 0usize;
    while read_total < buf.len() {
        match file.read(&mut buf[read_total..]) {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("read error: {e}")),
        }
    }
    parse_gguf_header_bytes(&buf[..read_total])
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScannedEntry {
    pub name: String,
    pub role: String,
    pub format: String,
    pub path: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gguf: Option<GgufHeader>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gguf_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora_rank: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora_alpha: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_model: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanReport {
    pub roots: Vec<String>,
    pub entries: Vec<ScannedEntry>,
    pub models_count: usize,
    pub drafters_count: usize,
    pub loras_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ScanConfig {
    dirs: Vec<PathBuf>,
    explicit_dir: bool,
    json: bool,
}

fn print_scan_help() {
    println!(
        "strust scan — inspect local model folders, GGUF headers, DSpark drafters & PEFT LoRAs\n\n\
         USAGE:\n\
           strust scan [PATH] [--dir PATH]... [--json] [--output human|json] [--help]\n\n\
         OPTIONS:\n\
           --dir PATH            Directory (or .gguf file) to scan (repeatable; default: local model roots)\n\
           --json                Emit machine-readable JSON output\n\
           --output human|json   Output format (default: human)\n\
           -h, --help            Show this help\n\n\
         Nothing is modified, moved, or deleted."
    );
}

fn parse_scan_args(args: &[OsString]) -> Result<Option<ScanConfig>, String> {
    let words = to_utf8_words(args)?;
    let mut cfg = ScanConfig::default();
    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" => {
                print_scan_help();
                return Ok(None);
            }
            "--dir" | "--path" => {
                i += 1;
                let v = words
                    .get(i)
                    .copied()
                    .ok_or_else(|| format!("missing value for {}", words[i - 1]))?;
                cfg.dirs.push(PathBuf::from(v));
                cfg.explicit_dir = true;
            }
            "--json" => cfg.json = true,
            "--output" => {
                i += 1;
                let v = words
                    .get(i)
                    .copied()
                    .ok_or("missing value for --output")?;
                match v {
                    "human" => cfg.json = false,
                    "json" => cfg.json = true,
                    other => return Err(format!("invalid --output '{other}' (expected human or json)")),
                }
            }
            arg if arg.starts_with('-') => return Err(format!("unknown option '{arg}'")),
            pos => {
                cfg.dirs.push(PathBuf::from(pos));
                cfg.explicit_dir = true;
            }
        }
        i += 1;
    }
    Ok(Some(cfg))
}

fn classify_gguf_role(path: &Path) -> (&'static str, &'static str) {
    let name_low = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let full_low = path.to_string_lossy().to_ascii_lowercase();
    if name_low.contains("lora")
        || name_low == "adapter.gguf"
        || full_low.contains("/loras/")
        || full_low.contains("\\loras\\")
    {
        return ("lora", "gguf-lora");
    }
    if name_low.contains("dspark")
        || name_low.contains("draft")
        || name_low.contains("dflash")
        || name_low.contains("-mtp")
    {
        return ("drafter", "gguf");
    }
    ("model", "gguf")
}

fn scan_gguf_file(path: &Path) -> ScannedEntry {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.gguf")
        .to_string();
    let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let (role, format) = classify_gguf_role(path);
    let (gguf, gguf_error) = match read_gguf_header(path) {
        Ok(h) => (Some(h), None),
        Err(e) => (None, Some(e)),
    };
    ScannedEntry {
        name,
        role: role.to_string(),
        format: format.to_string(),
        path: path.display().to_string(),
        bytes,
        gguf,
        gguf_error,
        lora_rank: None,
        lora_alpha: None,
        base_model: None,
    }
}

fn dir_files_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                sum += meta.len();
            }
        }
    }
    sum
}

fn read_peft_adapter(dir: &Path) -> Option<ScannedEntry> {
    let cfg_path = dir.join("adapter_config.json");
    if !cfg_path.is_file() {
        return None;
    }
    let text = fs::read_to_string(&cfg_path).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let obj = val.as_object()?;
    let lora_rank = obj.get("r").and_then(|v| v.as_u64());
    let lora_alpha = obj.get("lora_alpha").and_then(|v| v.as_f64());
    let base_model = obj
        .get("base_model_name_or_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let has_weights =
        dir.join("adapter_model.safetensors").is_file() || dir.join("adapter_model.bin").is_file();
    let format = if has_weights {
        "peft"
    } else {
        "peft-config-only"
    };
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("adapter")
        .to_string();
    Some(ScannedEntry {
        name,
        role: "lora".to_string(),
        format: format.to_string(),
        path: dir.display().to_string(),
        bytes: dir_files_bytes(dir),
        gguf: None,
        gguf_error: None,
        lora_rank,
        lora_alpha,
        base_model,
    })
}

fn scan_dir_recursive(
    dir: &Path,
    depth: usize,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<ScannedEntry>,
) {
    if depth > 6 || !dir.is_dir() {
        return;
    }
    let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !seen.insert(canon) {
        return;
    }
    if let Some(peft) = read_peft_adapter(dir) {
        out.push(peft);
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if path.is_file() {
            let is_gguf = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false);
            if is_gguf {
                out.push(scan_gguf_file(&path));
            }
        }
    }
    subdirs.sort();
    for sub in subdirs {
        scan_dir_recursive(&sub, depth + 1, seen, out);
    }
}

pub fn scan_paths(paths: &[PathBuf]) -> ScanReport {
    let mut seen_dirs = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut entries = Vec::new();

    for p in paths {
        if p.is_file() {
            let canon = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            if seen_files.insert(canon) {
                entries.push(scan_gguf_file(p));
            }
        } else if p.is_dir() {
            scan_dir_recursive(p, 0, &mut seen_dirs, &mut entries);
        }
    }

    // Deduplicate file entries that might be reached via overlapping roots.
    let mut deduped = Vec::with_capacity(entries.len());
    let mut uniq_paths = HashSet::new();
    for e in entries {
        let key = fs::canonicalize(&e.path)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| e.path.clone());
        if uniq_paths.insert(key) {
            deduped.push(e);
        }
    }

    let role_order = |r: &str| match r {
        "model" => 0,
        "drafter" => 1,
        "lora" => 2,
        _ => 3,
    };
    deduped.sort_by(|a, b| {
        role_order(&a.role)
            .cmp(&role_order(&b.role))
            .then_with(|| a.path.cmp(&b.path))
    });

    let mut report = ScanReport {
        roots: paths.iter().map(|p| p.display().to_string()).collect(),
        models_count: 0,
        drafters_count: 0,
        loras_count: 0,
        total_bytes: 0,
        entries: deduped,
    };
    for e in &report.entries {
        match e.role.as_str() {
            "model" => report.models_count += 1,
            "drafter" => report.drafters_count += 1,
            "lora" => report.loras_count += 1,
            _ => {}
        }
        report.total_bytes += e.bytes;
    }
    report
}

fn print_scan_human(report: &ScanReport) {
    if report.entries.is_empty() {
        if report.roots.is_empty() {
            println!("No model directories found (use --dir PATH to scan a folder).");
        } else {
            println!(
                "No GGUF models, drafters, or PEFT LoRAs found in: {}",
                report.roots.join(", ")
            );
        }
        println!("Nothing was changed.");
        return;
    }
    println!(
        "{:<8} {:<10} {:>10} {:<6} {:>8}  {}",
        "ROLE", "FORMAT", "SIZE", "GGUF", "TENSORS", "NAME / DETAILS"
    );
    println!("{}", "-".repeat(80));
    for e in &report.entries {
        let (ver_str, tens_str) = match (&e.gguf, &e.gguf_error) {
            (Some(h), _) => (format!("v{}", h.version), h.tensor_count.to_string()),
            (None, Some(_)) => ("bad".to_string(), "—".to_string()),
            (None, None) => ("—".to_string(), "—".to_string()),
        };
        let mut detail = e.name.clone();
        if let Some(ref err) = e.gguf_error {
            detail.push_str(&format!("  [{err}]"));
        } else if e.role == "lora" && e.format.starts_with("peft") {
            let mut tags = Vec::new();
            if let Some(r) = e.lora_rank {
                tags.push(format!("r={r}"));
            }
            if let Some(a) = e.lora_alpha {
                tags.push(format!("alpha={a}"));
            }
            if let Some(ref b) = e.base_model {
                tags.push(format!("base={b}"));
            }
            if !tags.is_empty() {
                detail.push_str(&format!("  ({})", tags.join(", ")));
            }
        }
        println!(
            "{:<8} {:<10} {:>10} {:<6} {:>8}  {}",
            e.role,
            e.format,
            tui_catalog::format_size(e.bytes),
            ver_str,
            tens_str,
            detail
        );
    }
    println!(
        "\nFound {} model(s), {} drafter(s), {} LoRA(s) · total {}. Nothing was changed.",
        report.models_count,
        report.drafters_count,
        report.loras_count,
        tui_catalog::format_size(report.total_bytes)
    );
}

pub fn run_scan(args: &[OsString]) -> Option<ExitCode> {
    let cfg = match parse_scan_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust scan: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let roots = if cfg.explicit_dir {
        for p in &cfg.dirs {
            if !p.exists() {
                if cfg.json {
                    let payload = json!({
                        "schema_version": 1,
                        "ok": false,
                        "error": {
                            "code": "path_not_found",
                            "message": format!("path does not exist: {}", p.display())
                        }
                    });
                    println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                } else {
                    eprintln!("strust scan: path does not exist: {}", p.display());
                }
                return Some(ExitCode::from(5));
            }
        }
        cfg.dirs
    } else {
        tui_catalog::default_model_roots()
    };

    let report = scan_paths(&roots);
    if cfg.json {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "writes_nothing": true,
            "roots": report.roots,
            "counts": {
                "models": report.models_count,
                "drafters": report.drafters_count,
                "loras": report.loras_count,
            },
            "total_bytes": report.total_bytes,
            "entries": report.entries,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
    } else {
        print_scan_human(&report);
    }
    Some(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// 2. `strust bench [--model PATH] [--draft PATH] [--prompt-tokens N] [--gen N] [--ctx N] [--gpu-usage-limit N] [--dry-run] [--help]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BenchConfig {
    pub model: Option<PathBuf>,
    pub draft: Option<PathBuf>,
    pub engine: Option<PathBuf>,
    pub prompt_tokens: Option<u32>,
    pub gen: Option<u32>,
    pub ctx: Option<u32>,
    pub gpu_usage_limit: Option<u8>,
    pub dry_run: bool,
}

fn print_bench_help() {
    println!(
        "strust bench — run a prefill/decode benchmark via strata-minicpm5 --bench\n\n\
         USAGE:\n\
           strust bench [OPTIONS]\n\n\
         OPTIONS:\n\
           --model, -m PATH          Model GGUF path (default: first local GGUF model)\n\
           --draft PATH              Optional DSpark/draft GGUF path\n\
           --engine PATH             Explicit path to strata-minicpm5 binary\n\
           --prompt-tokens N         Synthetic prompt tokens for prefill benchmark\n\
           --gen N                   Number of tokens to generate\n\
           --ctx N                   Context window size\n\
           --gpu-usage-limit 1..100  GPU duty-cycle limit percent\n\
           --dry-run                 Print the resolved command without running it\n\
           -h, --help                Show this help"
    );
}

fn parse_bench_args(args: &[OsString]) -> Result<Option<BenchConfig>, String> {
    let words = to_utf8_words(args)?;
    let mut cfg = BenchConfig::default();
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
                print_bench_help();
                return Ok(None);
            }
            "--model" | "-m" | "--model-path" => {
                cfg.model = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--draft" | "--draft-model" => {
                cfg.draft = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--engine" => {
                cfg.engine = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--prompt-tokens" => {
                cfg.prompt_tokens = Some(parse_u32_pos(next(&mut i, arg)?, "--prompt-tokens")?);
            }
            "--gen" => {
                cfg.gen = Some(parse_u32_pos(next(&mut i, arg)?, "--gen")?);
            }
            "--ctx" => {
                cfg.ctx = Some(parse_u32_pos(next(&mut i, arg)?, "--ctx")?);
            }
            "--gpu-usage-limit" => {
                let raw = next(&mut i, arg)?;
                let v: u8 = raw
                    .parse()
                    .map_err(|_| format!("invalid --gpu-usage-limit '{raw}' (expected 1..100)"))?;
                if !(1..=100).contains(&v) {
                    return Err("--gpu-usage-limit must be between 1 and 100".to_string());
                }
                cfg.gpu_usage_limit = Some(v);
            }
            "--dry-run" => cfg.dry_run = true,
            other => return Err(format!("unknown option '{other}'")),
        }
        i += 1;
    }
    Ok(Some(cfg))
}

pub fn build_bench_args(cfg: &BenchConfig, model: &Path) -> Vec<OsString> {
    let mut out = vec![
        OsString::from("--model"),
        model.as_os_str().to_os_string(),
        OsString::from("--bench"),
    ];
    if let Some(ref draft) = cfg.draft {
        out.push(OsString::from("--draft"));
        out.push(draft.as_os_str().to_os_string());
    }
    if let Some(n) = cfg.prompt_tokens {
        out.push(OsString::from("--prompt-tokens"));
        out.push(OsString::from(n.to_string()));
    }
    if let Some(n) = cfg.gen {
        out.push(OsString::from("--gen"));
        out.push(OsString::from(n.to_string()));
    }
    if let Some(n) = cfg.ctx {
        out.push(OsString::from("--ctx"));
        out.push(OsString::from(n.to_string()));
    }
    if let Some(pct) = cfg.gpu_usage_limit {
        out.push(OsString::from("--gpu-usage-limit"));
        out.push(OsString::from(pct.to_string()));
    }
    out
}

fn resolve_bench_model(cfg: &BenchConfig, local_models: &[PathBuf]) -> Result<PathBuf, String> {
    if let Some(ref m) = cfg.model {
        return Ok(m.clone());
    }
    local_models
        .first()
        .cloned()
        .ok_or_else(|| {
            "no local GGUF model found (pass --model PATH or run `strust downloads get minicpm5-q4`)"
                .to_string()
        })
}

fn resolve_bench_command_line(
    cfg: &BenchConfig,
    local_models: &[PathBuf],
    resolved_engine: Option<&Path>,
) -> Result<(PathBuf, Vec<OsString>, String), String> {
    let model = resolve_bench_model(cfg, local_models)?;
    let args = build_bench_args(cfg, &model);
    let exe_str = resolved_engine
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "strata-minicpm5".to_string());
    let line = format_cmd_line(&exe_str, &args);
    Ok((model, args, line))
}

pub fn run_bench(args: &[OsString]) -> Option<ExitCode> {
    let cfg = match parse_bench_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust bench: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let local_models: Vec<PathBuf> = if cfg.model.is_none() {
        tui_catalog::scan_local_assets()
            .models
            .into_iter()
            .map(|a| a.path)
            .collect()
    } else {
        Vec::new()
    };

    let engine_path = serve::resolve_engine(cfg.engine.as_deref());
    let (_model, engine_args, cmd_line) =
        match resolve_bench_command_line(&cfg, &local_models, engine_path.as_deref()) {
            Ok(res) => res,
            Err(msg) => {
                eprintln!("strust bench: {msg}");
                return Some(ExitCode::from(5));
            }
        };

    if cfg.dry_run {
        println!("{cmd_line}");
        return Some(ExitCode::SUCCESS);
    }

    let Some(exe) = engine_path else {
        eprintln!(
            "strust bench: could not locate `strata-minicpm5` (set --engine PATH or $STRATA_MINICPM5_BIN)"
        );
        return Some(ExitCode::from(5));
    };

    match Command::new(&exe).args(&engine_args).status() {
        Ok(status) => Some(ExitCode::from(status.code().unwrap_or(1) as u8)),
        Err(err) => {
            eprintln!("strust bench: failed to launch '{}': {err}", exe.display());
            Some(ExitCode::from(5))
        }
    }
}

// ---------------------------------------------------------------------------
// 3. `strust drafting [status|list|help] [--json]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DraftingSubcmd {
    Status,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DraftingConfig {
    subcmd: DraftingSubcmd,
    json: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RecommendedDraftFlags {
    drafter: &'static str,
    profile: &'static str,
    draft_window: u8,
    draft_conf: f64,
    cli_flags: String,
    note: &'static str,
}

fn recommended_draft_flags() -> Vec<RecommendedDraftFlags> {
    let presets = [
        (
            "minicpm5-dspark",
            "balanced",
            7,
            0.50,
            "Recommended default for DSpark block drafter",
        ),
        (
            "minicpm5-dspark",
            "aggressive",
            7,
            0.00,
            "Unfiltered draft window (strata-minicpm5 engine default)",
        ),
        (
            "minicpm5-dspark",
            "conservative",
            5,
            0.70,
            "Higher confidence gate to limit wasted verifications",
        ),
        (
            "minicpm5-1b-draft",
            "balanced",
            4,
            0.50,
            "Shorter window for smaller 1B speculative drafter",
        ),
    ];
    presets
        .into_iter()
        .map(|(drafter, profile, w, conf, note)| RecommendedDraftFlags {
            drafter,
            profile,
            draft_window: w,
            draft_conf: conf,
            cli_flags: format!("--draft-window {w} --draft-conf {conf:.2}"),
            note,
        })
        .collect()
}

fn print_drafting_help() {
    println!(
        "strust drafting — inspect local DSpark/draft models, curated drafters & tuning flags\n\n\
         USAGE:\n\
           strust drafting [status|list|help] [--json] [--output human|json]\n\n\
         SUBCOMMANDS:\n\
           status                Summary of local drafters and recommended flags (default)\n\
           list                  Detailed tables of local, curated & family drafters\n\
           help                  Show this help\n\n\
         OPTIONS:\n\
           --json                Emit machine-readable JSON output\n\
           --output human|json   Output format (default: human)\n\
           -h, --help            Show this help"
    );
}

fn parse_drafting_args(args: &[OsString]) -> Result<Option<DraftingConfig>, String> {
    let words = to_utf8_words(args)?;
    let mut subcmd: Option<DraftingSubcmd> = None;
    let mut json = false;
    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" | "help" => {
                print_drafting_help();
                return Ok(None);
            }
            "status" if subcmd.is_none() => subcmd = Some(DraftingSubcmd::Status),
            "list" if subcmd.is_none() => subcmd = Some(DraftingSubcmd::List),
            "--json" => json = true,
            "--output" => {
                i += 1;
                let v = words
                    .get(i)
                    .copied()
                    .ok_or("missing value for --output")?;
                match v {
                    "human" => json = false,
                    "json" => json = true,
                    other => return Err(format!("invalid --output '{other}' (expected human or json)")),
                }
            }
            other => return Err(format!("unknown argument '{other}' (expected status, list, or help)")),
        }
        i += 1;
    }
    Ok(Some(DraftingConfig {
        subcmd: subcmd.unwrap_or(DraftingSubcmd::Status),
        json,
    }))
}

pub fn run_drafting(args: &[OsString]) -> Option<ExitCode> {
    let cfg = match parse_drafting_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust drafting: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let local_assets = tui_catalog::scan_local_assets();
    let local_drafters: Vec<Value> = local_assets
        .drafters
        .iter()
        .map(|d| {
            let gguf = read_gguf_header(&d.path).ok();
            json!({
                "name": d.name,
                "path": d.path.display().to_string(),
                "bytes": d.bytes,
                "family": d.family,
                "format": d.format,
                "gguf": gguf,
            })
        })
        .collect();

    let curated_drafters: Vec<Value> = downloads::CATALOG
        .iter()
        .filter(|e| e.category == Category::Drafters)
        .map(|e| {
            let id_low = e.id.to_ascii_lowercase();
            let installed = local_assets.drafters.iter().any(|d| {
                let p = d.path.to_string_lossy().to_ascii_lowercase();
                p.contains(&id_low) || p.contains("dspark") && id_low.contains("dspark")
            });
            json!({
                "id": e.id,
                "repo": e.repo,
                "family": e.family,
                "default_file": e.default_file,
                "approx_gb": e.approx_gb,
                "format": e.format,
                "notes": e.notes,
                "installed": installed,
                "download_cmd": format!("strust downloads get {}", e.id),
            })
        })
        .collect();

    let family_drafters: Vec<Value> = families::FAMILIES
        .iter()
        .filter_map(|f| {
            f.drafter.map(|d| {
                json!({
                    "family": f.id,
                    "title": f.title,
                    "engine": f.engine,
                    "drafter": d,
                })
            })
        })
        .collect();

    let recs = recommended_draft_flags();

    if cfg.json {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "subcommand": match cfg.subcmd {
                DraftingSubcmd::Status => "status",
                DraftingSubcmd::List => "list",
            },
            "local_drafters": local_drafters,
            "curated_drafters": curated_drafters,
            "family_drafters": family_drafters,
            "recommended_flags": recs,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        return Some(ExitCode::SUCCESS);
    }

    if cfg.subcmd == DraftingSubcmd::Status {
        println!(
            "Local drafters: {} found · Curated downloadable: {}",
            local_assets.drafters.len(),
            curated_drafters.len()
        );
        if let Some(first) = local_assets.drafters.first() {
            println!(
                "Ready: {} ({}) at {}",
                first.name,
                tui_catalog::format_size(first.bytes),
                first.path.display()
            );
            println!(
                "Example: strust serve --model <MODEL.gguf> --draft {} --draft-window 7 --draft-conf 0.50",
                format_cmd_arg(&first.path.display().to_string())
            );
        } else {
            println!("No local drafter GGUF found. Download one with:");
            println!("  strust downloads get minicpm5-dspark");
        }
        println!();
    }

    println!("Local DSpark / draft models:");
    if local_assets.drafters.is_empty() {
        println!("  (none found)");
    } else {
        for d in &local_assets.drafters {
            let hdr = read_gguf_header(&d.path)
                .map(|h| format!("GGUF v{}, {} tensors", h.version, h.tensor_count))
                .unwrap_or_else(|_| "header unreadable".to_string());
            println!(
                "  {:<36} {:>10}  {}  ({})",
                d.name,
                tui_catalog::format_size(d.bytes),
                hdr,
                d.path.display()
            );
        }
    }

    println!("\nCurated downloadable drafters:");
    println!(
        "  {:<18} {:<10} {:>7} {:<9}  {}",
        "ID", "FAMILY", "SIZE", "STATUS", "REPO / NOTES"
    );
    for c in &curated_drafters {
        let size = c["approx_gb"]
            .as_f64()
            .map(|g| format!("{g:.2} GB"))
            .unwrap_or_else(|| "—".to_string());
        let status = if c["installed"].as_bool().unwrap_or(false) {
            "installed"
        } else {
            "available"
        };
        println!(
            "  {:<18} {:<10} {:>7} {:<9}  {} ({})",
            c["id"].as_str().unwrap_or(""),
            c["family"].as_str().unwrap_or(""),
            size,
            status,
            c["repo"].as_str().unwrap_or(""),
            c["notes"].as_str().unwrap_or("")
        );
    }

    if cfg.subcmd == DraftingSubcmd::List && !family_drafters.is_empty() {
        println!("\nBuilt-in family drafters:");
        for f in &family_drafters {
            println!(
                "  {:<12} {:<20} {}",
                f["family"].as_str().unwrap_or(""),
                f["drafter"].as_str().unwrap_or(""),
                f["title"].as_str().unwrap_or("")
            );
        }
    }

    println!("\nRecommended flags:");
    for r in &recs {
        println!(
            "  {:<18} {:<13} {:<36} {}",
            r.drafter, r.profile, r.cli_flags, r.note
        );
    }

    Some(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// 4. `strust split [plan|info] [--model PATH] [--vram-mib N] [--vram-reserve-mib N] [--json] [--help]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitSubcmd {
    Plan,
    Info,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitConfig {
    subcmd: Option<SplitSubcmd>,
    pub model: Option<PathBuf>,
    pub engine: Option<PathBuf>,
    pub vram_mib: Option<u64>,
    pub vram_reserve_mib: Option<u64>,
    pub json: bool,
}

fn print_split_help() {
    println!(
        "strust split — detected GPUs and hybrid VRAM/RAM expert split plan\n\n\
         USAGE:\n\
           strust split [plan|info] [OPTIONS]\n\n\
         SUBCOMMANDS:\n\
           plan                  Show split plan (runs strata-minicpm5 --show-plan if --model is set)\n\
           info                  Show detected GPUs and curated model fit table\n\n\
         OPTIONS:\n\
           --model, -m PATH      Model GGUF path (invokes strata-minicpm5 --show-plan)\n\
           --engine PATH         Explicit path to strata-minicpm5 binary\n\
           --vram-mib N          Hard VRAM budget cap in MiB\n\
           --vram-reserve-mib N  VRAM reserve in MiB for desktop compositor\n\
           --json                Emit machine-readable JSON output\n\
           --output human|json   Output format (default: human)\n\
           -h, --help            Show this help"
    );
}

fn parse_split_args(args: &[OsString]) -> Result<Option<SplitConfig>, String> {
    let words = to_utf8_words(args)?;
    let mut cfg = SplitConfig::default();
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
                print_split_help();
                return Ok(None);
            }
            "plan" if cfg.subcmd.is_none() => cfg.subcmd = Some(SplitSubcmd::Plan),
            "info" if cfg.subcmd.is_none() => cfg.subcmd = Some(SplitSubcmd::Info),
            "--model" | "-m" | "--model-path" => {
                cfg.model = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--engine" => {
                cfg.engine = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--vram-mib" => {
                cfg.vram_mib = Some(parse_u64(next(&mut i, arg)?, "--vram-mib")?);
            }
            "--vram-reserve-mib" => {
                cfg.vram_reserve_mib = Some(parse_u64(next(&mut i, arg)?, "--vram-reserve-mib")?);
            }
            "--json" => cfg.json = true,
            "--output" => {
                let v = next(&mut i, "--output")?;
                match v {
                    "human" => cfg.json = false,
                    "json" => cfg.json = true,
                    other => return Err(format!("invalid --output '{other}' (expected human or json)")),
                }
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
        i += 1;
    }
    Ok(Some(cfg))
}

pub fn build_split_engine_args(
    model: &Path,
    vram_mib: Option<u64>,
    vram_reserve_mib: Option<u64>,
) -> Vec<OsString> {
    let mut out = vec![
        OsString::from("--model"),
        model.as_os_str().to_os_string(),
        OsString::from("--show-plan"),
    ];
    if let Some(v) = vram_mib {
        out.push(OsString::from("--vram-mib"));
        out.push(OsString::from(v.to_string()));
    }
    if let Some(r) = vram_reserve_mib {
        out.push(OsString::from("--vram-reserve-mib"));
        out.push(OsString::from(r.to_string()));
    }
    out
}

fn effective_vram_mib(hw: &HardwareSummary, cfg: &SplitConfig) -> u64 {
    let base = cfg.vram_mib.unwrap_or(hw.vram_mib);
    base.saturating_sub(cfg.vram_reserve_mib.unwrap_or(0))
}

fn print_hardware_header(hw: &HardwareSummary, cfg: &SplitConfig, eff_vram_mib: u64) {
    println!("Hardware: {}", hw.one_line());
    if hw.gpus.is_empty() {
        println!("  GPU: (none detected — CPU fallback)");
    } else {
        for g in &hw.gpus {
            let mem_kind = if g.unified { "unified" } else { "VRAM" };
            println!(
                "  GPU {}: {} [{}] — {} MiB ({:.1} GiB) {}",
                g.index,
                g.name,
                g.vendor,
                g.vram_mib,
                g.vram_mib as f64 / 1024.0,
                mem_kind
            );
        }
    }
    if cfg.vram_mib.is_some() || cfg.vram_reserve_mib.is_some() {
        println!(
            "  Budget: effective {} MiB ({:.1} GiB) (cap={}, reserve={})",
            eff_vram_mib,
            eff_vram_mib as f64 / 1024.0,
            cfg.vram_mib
                .map(|v| format!("{v} MiB"))
                .unwrap_or_else(|| "auto".to_string()),
            cfg.vram_reserve_mib
                .map(|v| format!("{v} MiB"))
                .unwrap_or_else(|| "0 MiB".to_string())
        );
    }
}

fn build_fit_rows(hw: &HardwareSummary, eff_vram_mib: u64) -> Vec<Value> {
    let ram_gb = (hw.ram_mib > 0).then(|| hw.ram_mib as f64 / 1024.0);
    let vram_gb = Some(eff_vram_mib as f64 / 1024.0);
    let curated = tui_catalog::curated_entries();
    let mut rows = Vec::new();
    for entry in curated.into_iter().filter(|e| e.category == Category::Models) {
        if let Some(size_gb) = entry.approx_gb {
            let fit: FitEstimate = tui_catalog::fit_on(size_gb, ram_gb, vram_gb);
            let (verdict, reason) =
                tui_catalog::verdict_for(&fit, hw.disk_free_gb, Some(size_gb), entry.installed);
            rows.push(json!({
                "id": entry.id,
                "family": entry.family,
                "size_gb": size_gb,
                "installed": entry.installed,
                "vram_use_gb": fit.vram_use_gb,
                "ram_use_gb": fit.ram_use_gb,
                "spill_gb": fit.spill_gb,
                "verdict": verdict.as_str(),
                "reason": reason,
            }));
        } else {
            rows.push(json!({
                "id": entry.id,
                "family": entry.family,
                "size_gb": Value::Null,
                "installed": entry.installed,
                "vram_use_gb": Value::Null,
                "ram_use_gb": Value::Null,
                "spill_gb": Value::Null,
                "verdict": "unknown",
                "reason": "size varies by quantization",
            }));
        }
    }
    rows
}

fn print_fit_table(rows: &[Value]) {
    println!("\nHybrid VRAM/RAM fit table:");
    println!(
        "  {:<18} {:>7} {:>8} {:>8} {:>8}  {}",
        "MODEL", "SIZE", "VRAM", "RAM", "SPILL", "VERDICT"
    );
    for r in rows {
        let fmt_gb = |key: &str| {
            r[key]
                .as_f64()
                .map(|v| format!("{v:.1} GB"))
                .unwrap_or_else(|| "—".to_string())
        };
        println!(
            "  {:<18} {:>7} {:>8} {:>8} {:>8}  {}",
            r["id"].as_str().unwrap_or(""),
            fmt_gb("size_gb"),
            fmt_gb("vram_use_gb"),
            fmt_gb("ram_use_gb"),
            fmt_gb("spill_gb"),
            r["reason"].as_str().unwrap_or(r["verdict"].as_str().unwrap_or(""))
        );
    }
}

pub fn run_split(args: &[OsString]) -> Option<ExitCode> {
    let cfg = match parse_split_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust split: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let subcmd = cfg.subcmd.unwrap_or(SplitSubcmd::Plan);
    let hw = tui_catalog::detect_hardware_summary();
    let eff_vram_mib = effective_vram_mib(&hw, &cfg);

    if subcmd == SplitSubcmd::Plan {
        if let Some(ref model) = cfg.model {
            let engine_args =
                build_split_engine_args(model, cfg.vram_mib, cfg.vram_reserve_mib);
            if let Some(engine_path) = serve::resolve_engine(cfg.engine.as_deref()) {
                match Command::new(&engine_path).args(&engine_args).output() {
                    Ok(output) if output.status.success() => {
                        let stdout = String::from_utf8_lossy(&output.stdout);
                        let plan_json: Option<Value> = serde_json::from_str(stdout.trim()).ok();
                        if cfg.json {
                            let payload = json!({
                                "schema_version": 1,
                                "ok": true,
                                "subcommand": "plan",
                                "hardware": hw,
                                "effective_vram_mib": eff_vram_mib,
                                "engine": engine_path.display().to_string(),
                                "engine_plan": plan_json,
                                "raw_plan": if plan_json.is_none() { Value::String(stdout.trim().to_string()) } else { Value::Null },
                            });
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&payload).unwrap_or_default()
                            );
                        } else {
                            print_hardware_header(&hw, &cfg, eff_vram_mib);
                            println!("\nEngine split plan ({}):", engine_path.display());
                            match plan_json {
                                Some(val) => {
                                    println!(
                                        "{}",
                                        serde_json::to_string_pretty(&val).unwrap_or_default()
                                    );
                                }
                                None => println!("{}", stdout.trim()),
                            }
                        }
                        return Some(ExitCode::SUCCESS);
                    }
                    Ok(output) => {
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        let code = output.status.code().unwrap_or(1) as u8;
                        if cfg.json {
                            let payload = json!({
                                "schema_version": 1,
                                "ok": false,
                                "error": {
                                    "code": "show_plan_failed",
                                    "message": stderr.trim(),
                                }
                            });
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&payload).unwrap_or_default()
                            );
                        } else {
                            eprintln!("strust split: engine --show-plan failed: {}", stderr.trim());
                        }
                        return Some(ExitCode::from(code));
                    }
                    Err(err) => {
                        eprintln!(
                            "strust split: failed to execute '{}': {err}",
                            engine_path.display()
                        );
                        return Some(ExitCode::from(5));
                    }
                }
            } else {
                // Static fallback fit estimate when strata-minicpm5 is not installed.
                let size_gb = fs::metadata(model)
                    .map(|m| bytes_to_gb(m.len()))
                    .unwrap_or(0.0);
                let ram_gb = (hw.ram_mib > 0).then(|| hw.ram_mib as f64 / 1024.0);
                let vram_gb = Some(eff_vram_mib as f64 / 1024.0);
                let fit = tui_catalog::fit_on(size_gb, ram_gb, vram_gb);
                let (verdict, reason) =
                    tui_catalog::verdict_for(&fit, hw.disk_free_gb, Some(size_gb), true);
                let note =
                    "strata-minicpm5 not found; showing static VRAM/RAM fit estimate".to_string();
                if cfg.json {
                    let payload = json!({
                        "schema_version": 1,
                        "ok": true,
                        "subcommand": "plan",
                        "hardware": hw,
                        "effective_vram_mib": eff_vram_mib,
                        "engine_plan": Value::Null,
                        "note": note,
                        "model_fit": {
                            "path": model.display().to_string(),
                            "size_gb": size_gb,
                            "vram_use_gb": fit.vram_use_gb,
                            "ram_use_gb": fit.ram_use_gb,
                            "spill_gb": fit.spill_gb,
                            "verdict": verdict.as_str(),
                            "reason": reason,
                        }
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&payload).unwrap_or_default()
                    );
                } else {
                    print_hardware_header(&hw, &cfg, eff_vram_mib);
                    println!("\nNote: {note}");
                    println!(
                        "Model: {} ({:.1} GB) -> VRAM {:.1} GB · RAM {:.1} GB · spill {:.1} GB ({})",
                        model.display(),
                        size_gb,
                        fit.vram_use_gb,
                        fit.ram_use_gb,
                        fit.spill_gb,
                        reason
                    );
                }
                return Some(ExitCode::SUCCESS);
            }
        }
    }

    let fit_rows = build_fit_rows(&hw, eff_vram_mib);
    if cfg.json {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "subcommand": match subcmd {
                SplitSubcmd::Plan => "plan",
                SplitSubcmd::Info => "info",
            },
            "hardware": hw,
            "effective_vram_mib": eff_vram_mib,
            "fit_table": fit_rows,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
    } else {
        print_hardware_header(&hw, &cfg, eff_vram_mib);
        print_fit_table(&fit_rows);
    }
    Some(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "strust_extra_cmds_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_synthetic_gguf_v3(path: &Path, tensor_count: u64, kv_count: u64) {
        let mut buf = Vec::with_capacity(24);
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&tensor_count.to_le_bytes());
        buf.extend_from_slice(&kv_count.to_le_bytes());
        fs::write(path, buf).unwrap();
    }

    #[test]
    fn parses_scan_args() {
        let cfg = parse_scan_args(&os(&["--dir", "/tmp/m", "--json"]))
            .unwrap()
            .unwrap();
        assert_eq!(cfg.dirs, vec![PathBuf::from("/tmp/m")]);
        assert!(cfg.explicit_dir);
        assert!(cfg.json);

        let pos = parse_scan_args(&os(&["/tmp/a", "--output", "json"]))
            .unwrap()
            .unwrap();
        assert_eq!(pos.dirs, vec![PathBuf::from("/tmp/a")]);
        assert!(pos.json);

        assert!(parse_scan_args(&os(&["--help"])).unwrap().is_none());
        assert!(parse_scan_args(&os(&["--bogus"])).is_err());
        assert!(parse_scan_args(&os(&["--output", "xml"])).is_err());
    }

    #[test]
    fn reads_gguf_headers_and_scans_directory() {
        let dir = temp_dir("scan");
        let model_path = dir.join("MiniCPM5-15B-A2.5B-Q4_K_M.gguf");
        let draft_path = dir.join("MiniCPM5-DSpark.gguf");
        let bad_path = dir.join("corrupt.gguf");
        let peft_dir = dir.join("loras").join("qwen4-pi-lora");
        fs::create_dir_all(&peft_dir).unwrap();

        write_synthetic_gguf_v3(&model_path, 412, 37);
        write_synthetic_gguf_v3(&draft_path, 68, 12);
        fs::write(&bad_path, b"NOTG\x03\x00\x00\x00").unwrap();
        fs::write(
            peft_dir.join("adapter_config.json"),
            r#"{"r":16,"lora_alpha":32,"base_model_name_or_path":"Qwen4-35B-A3B"}"#,
        )
        .unwrap();
        fs::write(peft_dir.join("adapter_model.safetensors"), b"weights").unwrap();

        let hdr = read_gguf_header(&model_path).unwrap();
        assert_eq!(hdr.magic, "GGUF");
        assert_eq!(hdr.version, 3);
        assert_eq!(hdr.tensor_count, 412);
        assert_eq!(hdr.kv_count, 37);

        let v1_path = dir.join("old-v1.gguf");
        let mut v1 = Vec::new();
        v1.extend_from_slice(b"GGUF");
        v1.extend_from_slice(&1u32.to_le_bytes());
        v1.extend_from_slice(&99u32.to_le_bytes());
        v1.extend_from_slice(&7u32.to_le_bytes());
        fs::write(&v1_path, v1).unwrap();
        let h1 = read_gguf_header(&v1_path).unwrap();
        assert_eq!(h1.version, 1);
        assert_eq!(h1.tensor_count, 99);
        assert_eq!(h1.kv_count, 7);

        assert!(read_gguf_header(&bad_path).is_err());

        let report = scan_paths(&[dir.clone()]);
        assert_eq!(report.models_count, 3); // model + corrupt + old-v1
        assert_eq!(report.drafters_count, 1);
        assert_eq!(report.loras_count, 1);

        let lora = report.entries.iter().find(|e| e.role == "lora").unwrap();
        assert_eq!(lora.format, "peft");
        assert_eq!(lora.lora_rank, Some(16));
        assert_eq!(lora.base_model.as_deref(), Some("Qwen4-35B-A3B"));

        let corrupt = report
            .entries
            .iter()
            .find(|e| e.name == "corrupt.gguf")
            .unwrap();
        assert!(corrupt.gguf.is_none());
        assert!(corrupt.gguf_error.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_bench_args_and_resolves_dry_run() {
        let cfg = parse_bench_args(&os(&[
            "--draft",
            "/tmp/dspark.gguf",
            "--prompt-tokens",
            "512",
            "--gen",
            "128",
            "--ctx",
            "4096",
            "--gpu-usage-limit",
            "85",
            "--dry-run",
        ]))
        .unwrap()
        .unwrap();
        assert!(cfg.dry_run);
        assert_eq!(cfg.prompt_tokens, Some(512));
        assert_eq!(cfg.gen, Some(128));
        assert_eq!(cfg.ctx, Some(4096));
        assert_eq!(cfg.gpu_usage_limit, Some(85));

        let auto_models = vec![PathBuf::from("/models/minicpm5 q4.gguf")];
        let (model, args, line) = resolve_bench_command_line(
            &cfg,
            &auto_models,
            Some(Path::new("/bin/strata-minicpm5")),
        )
        .unwrap();
        assert_eq!(model, auto_models[0]);
        assert!(args.windows(2).any(|w| w == ["--prompt-tokens", "512"]));
        assert!(args.windows(2).any(|w| w == ["--gen", "128"]));
        assert!(args.windows(2).any(|w| w == ["--ctx", "4096"]));
        assert!(args.windows(2).any(|w| w == ["--gpu-usage-limit", "85"]));
        assert!(args.contains(&OsString::from("--bench")));
        assert!(line.contains("/bin/strata-minicpm5"));
        assert!(line.contains("'/models/minicpm5 q4.gguf'"));
        assert!(line.contains("--bench"));

        assert!(resolve_bench_command_line(&cfg, &[], None).is_err());
        assert!(parse_bench_args(&os(&["--gpu-usage-limit", "0"])).is_err());
        assert!(parse_bench_args(&os(&["--gpu-usage-limit", "101"])).is_err());
        assert!(parse_bench_args(&os(&["--gen", "0"])).is_err());
        assert!(parse_bench_args(&os(&["--help"])).unwrap().is_none());
    }

    #[test]
    fn parses_drafting_and_split_args() {
        let d_default = parse_drafting_args(&os(&[])).unwrap().unwrap();
        assert_eq!(d_default.subcmd, DraftingSubcmd::Status);
        assert!(!d_default.json);

        let d_list = parse_drafting_args(&os(&["list", "--json"]))
            .unwrap()
            .unwrap();
        assert_eq!(d_list.subcmd, DraftingSubcmd::List);
        assert!(d_list.json);

        assert!(parse_drafting_args(&os(&["help"])).unwrap().is_none());
        assert!(parse_drafting_args(&os(&["bogus"])).is_err());

        let s_cfg = parse_split_args(&os(&[
            "plan",
            "--model",
            "/tmp/m.gguf",
            "--vram-mib",
            "12288",
            "--vram-reserve-mib",
            "1792",
            "--json",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(s_cfg.subcmd, Some(SplitSubcmd::Plan));
        assert_eq!(s_cfg.model, Some(PathBuf::from("/tmp/m.gguf")));
        assert_eq!(s_cfg.vram_mib, Some(12288));
        assert_eq!(s_cfg.vram_reserve_mib, Some(1792));
        assert!(s_cfg.json);

        let eargs = build_split_engine_args(
            Path::new("/tmp/m.gguf"),
            s_cfg.vram_mib,
            s_cfg.vram_reserve_mib,
        );
        assert!(eargs.contains(&OsString::from("--show-plan")));
        assert!(eargs.windows(2).any(|w| w == ["--vram-mib", "12288"]));
        assert!(eargs
            .windows(2)
            .any(|w| w == ["--vram-reserve-mib", "1792"]));

        assert!(parse_split_args(&os(&["info", "--output", "json"]))
            .unwrap()
            .is_some());
        assert!(parse_split_args(&os(&["--vram-mib", "abc"])).is_err());
        assert!(parse_split_args(&os(&["--help"])).unwrap().is_none());
    }
}
