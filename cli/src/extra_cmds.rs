//! Native Rust implementations of `scan`, `bench`, `drafting`, `split`, `doctor`, `components`,
//! and `models explain`.
//!
//! Reference Python commands: `terminal/strata_cli/{scan_cmd.py,bench.py,bench_standard.py,drafting_cmd.py,split_cmd.py,models_explain.py}`.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::downloads::{self, Category};
use crate::families;
use crate::serve;
use crate::tui_catalog::{self, FitEstimate, HardwareSummary};
use crate::tui_store;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Default Strata config directory (`~/.config/strata` on Unix, `%APPDATA%/Strata` on Windows).
pub fn default_config_dir() -> PathBuf {
    if cfg!(windows) {
        let base = env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join("AppData").join("Roaming")))
            .unwrap_or_default();
        base.join("Strata")
    } else {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".config")))
            .unwrap_or_default();
        base.join("strata")
    }
}

/// Howard Hinnant's civil-from-days algorithm (UTC calendar without external crate).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn utc_parts() -> (i64, u32, u32, u64, u64, u64) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    (year, month, day, rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// Filename-safe UTC timestamp slug (`YYYYMMDD-HHMMSS`).
pub fn timestamp_slug() -> String {
    let (y, mo, d, h, mi, s) = utc_parts();
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn timestamp_iso() -> String {
    let (y, mo, d, h, mi, s) = utc_parts();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Atomically write bytes to `path` with `0o600` permissions on Unix.
pub fn atomic_write_private(path: &Path, payload: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!("cannot create directory '{}': {e}", parent.display())
            })?;
        }
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp = path.with_file_name(format!(".strust-{}-{fname}-{seq}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut fh = File::create(&tmp)?;
        fh.write_all(payload)?;
        fh.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write '{}': {e}", path.display()));
    }
    Ok(())
}

/// Directory for saved `strust bench` JSON reports (`$STRATA_BENCH_RUNS_DIR` or `~/.config/strata/bench-runs`).
pub fn bench_runs_dir() -> PathBuf {
    if let Some(explicit) = env::var_os("STRATA_BENCH_RUNS_DIR") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    default_config_dir().join("bench-runs")
}

pub(crate) fn parse_draft_window(raw: &str) -> Result<u8, String> {
    let v: u8 = raw
        .parse()
        .map_err(|_| format!("invalid --draft-window '{raw}' (expected 1..7)"))?;
    if !(1..=7).contains(&v) {
        return Err("--draft-window must be between 1 and 7".to_string());
    }
    Ok(v)
}

pub(crate) fn parse_draft_conf(raw: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|_| format!("invalid --draft-conf '{raw}' (expected float 0..1)"))?;
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err("--draft-conf must be between 0.0 and 1.0".to_string());
    }
    Ok(v)
}

pub(crate) fn parse_gpu_limit(raw: &str) -> Result<u8, String> {
    let v: u8 = raw
        .parse()
        .map_err(|_| format!("invalid --gpu-usage-limit '{raw}' (expected 1..100)"))?;
    if !(1..=100).contains(&v) {
        return Err("--gpu-usage-limit must be between 1 and 100".to_string());
    }
    Ok(v)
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
// 2. `strust bench [run|report <file>|compare <a.json> <b.json>] [OPTIONS]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DSparkStats {
    pub rounds: u64,
    pub accepted: u64,
    pub total: u64,
    pub draft_per_step: f64,
    pub tok_per_step: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchMetrics {
    pub pp_tokens: u64,
    pub pp_tok_s: f64,
    pub tg_tokens: u64,
    pub tg_tok_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dspark: Option<DSparkStats>,
    pub raw_line: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    pub schema_version: u32,
    pub created_at: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_window: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_conf: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gen: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_usage_limit: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    pub metrics: BenchMetrics,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BenchComparison {
    pub a_label: String,
    pub b_label: String,
    pub a_pp_tok_s: f64,
    pub b_pp_tok_s: f64,
    pub pp_delta_tok_s: f64,
    pub pp_delta_pct: Option<f64>,
    pub a_tg_tok_s: f64,
    pub b_tg_tok_s: f64,
    pub tg_delta_tok_s: f64,
    pub tg_delta_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a_tok_per_step: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b_tok_per_step: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveTarget {
    None,
    Auto,
    Path(PathBuf),
}

impl Default for SaveTarget {
    fn default() -> Self {
        SaveTarget::None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BenchConfig {
    pub model: Option<PathBuf>,
    pub draft: Option<PathBuf>,
    pub draft_window: Option<u8>,
    pub draft_conf: Option<f64>,
    pub engine: Option<PathBuf>,
    pub prompt_tokens: Option<u32>,
    pub gen: Option<u32>,
    pub ctx: Option<u32>,
    pub gpu_usage_limit: Option<u8>,
    pub save: SaveTarget,
    pub dry_run: bool,
    pub json: bool,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            model: None,
            draft: None,
            draft_window: None,
            draft_conf: None,
            engine: None,
            prompt_tokens: None,
            gen: None,
            ctx: None,
            gpu_usage_limit: None,
            save: SaveTarget::None,
            dry_run: false,
            json: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum BenchCmd {
    Run(BenchConfig),
    Report { file: PathBuf, json: bool },
    Compare { a: PathBuf, b: PathBuf, json: bool },
}

fn print_bench_help() {
    println!(
        "strust bench — run, inspect, and compare prefill/decode benchmarks via strata-minicpm5 --bench\n\n\
         USAGE:\n\
           strust bench [run] [OPTIONS]\n\
           strust bench report <file.json> [--json]\n\
           strust bench compare <a.json> <b.json> [--json]\n\n\
         SUBCOMMANDS:\n\
           run                       Execute strata-minicpm5 --bench (default)\n\
           report <file>             Print a summary table for a saved JSON report\n\
           compare <a.json> <b.json> Print side-by-side pp/tg tok/s and speedup delta\n\n\
         OPTIONS:\n\
           --model, -m PATH          Model GGUF path (default: first local GGUF model)\n\
           --draft PATH              Optional DSpark/draft GGUF path\n\
           --draft-window N          DSpark draft window 1..7\n\
           --draft-conf F            DSpark confidence threshold 0.0..1.0\n\
           --engine PATH             Explicit path to strata-minicpm5 binary\n\
           --prompt-tokens N         Synthetic prompt tokens for prefill benchmark\n\
           --gen N                   Number of tokens to generate\n\
           --ctx N                   Context window size\n\
           --gpu-usage-limit 1..100  GPU duty-cycle limit percent\n\
           --save [PATH]             Save JSON report (default: ~/.config/strata/bench-runs/bench-<ts>.json)\n\
           --dry-run                 Print the resolved command without running it\n\
           --json                    Emit machine-readable JSON output\n\
           --output human|json       Output format (default: human)\n\
           -h, --help                Show this help"
    );
}

fn parse_bench_args(args: &[OsString]) -> Result<Option<BenchConfig>, String> {
    match parse_bench_cmd(args)? {
        Some(BenchCmd::Run(cfg)) => Ok(Some(cfg)),
        None => Ok(None),
        Some(other) => Err(format!("expected run arguments, got {other:?}")),
    }
}

fn parse_bench_cmd(args: &[OsString]) -> Result<Option<BenchCmd>, String> {
    let words = to_utf8_words(args)?;
    if words.is_empty() {
        return Ok(Some(BenchCmd::Run(BenchConfig::default())));
    }
    match words[0] {
        "-h" | "--help" | "help" => {
            print_bench_help();
            return Ok(None);
        }
        "report" => {
            let mut file: Option<PathBuf> = None;
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_bench_help();
                        return Ok(None);
                    }
                    "--json" => json = true,
                    "--output" => {
                        i += 1;
                        match words.get(i).copied() {
                            Some("human") => json = false,
                            Some("json") => json = true,
                            Some(other) => {
                                return Err(format!(
                                    "invalid --output '{other}' (expected human or json)"
                                ))
                            }
                            None => return Err("missing value for --output".to_string()),
                        }
                    }
                    arg if arg.starts_with('-') => return Err(format!("unknown option '{arg}'")),
                    pos if file.is_none() => file = Some(PathBuf::from(pos)),
                    extra => return Err(format!("unexpected argument '{extra}'")),
                }
                i += 1;
            }
            let file = file.ok_or("usage: strust bench report <file.json> [--json]")?;
            return Ok(Some(BenchCmd::Report { file, json }));
        }
        "compare" => {
            let mut pos_args: Vec<PathBuf> = Vec::new();
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_bench_help();
                        return Ok(None);
                    }
                    "--json" => json = true,
                    "--output" => {
                        i += 1;
                        match words.get(i).copied() {
                            Some("human") => json = false,
                            Some("json") => json = true,
                            Some(other) => {
                                return Err(format!(
                                    "invalid --output '{other}' (expected human or json)"
                                ))
                            }
                            None => return Err("missing value for --output".to_string()),
                        }
                    }
                    arg if arg.starts_with('-') => return Err(format!("unknown option '{arg}'")),
                    pos => pos_args.push(PathBuf::from(pos)),
                }
                i += 1;
            }
            if pos_args.len() != 2 {
                return Err("usage: strust bench compare <a.json> <b.json> [--json]".to_string());
            }
            return Ok(Some(BenchCmd::Compare {
                a: pos_args.remove(0),
                b: pos_args.remove(0),
                json,
            }));
        }
        _ => {}
    }

    let start = if words[0] == "run" { 1 } else { 0 };
    let mut cfg = BenchConfig::default();
    let mut i = start;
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
            "--draft-window" => {
                cfg.draft_window = Some(parse_draft_window(next(&mut i, arg)?)?);
            }
            "--draft-conf" => {
                cfg.draft_conf = Some(parse_draft_conf(next(&mut i, arg)?)?);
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
                cfg.gpu_usage_limit = Some(parse_gpu_limit(next(&mut i, arg)?)?);
            }
            "--save" => {
                if let Some(val) = words.get(i + 1).copied() {
                    if !val.starts_with('-') {
                        cfg.save = SaveTarget::Path(PathBuf::from(val));
                        i += 1;
                    } else {
                        cfg.save = SaveTarget::Auto;
                    }
                } else {
                    cfg.save = SaveTarget::Auto;
                }
            }
            "--dry-run" => cfg.dry_run = true,
            "--json" => cfg.json = true,
            "--output" => match next(&mut i, arg)? {
                "human" => cfg.json = false,
                "json" => cfg.json = true,
                other => {
                    return Err(format!(
                        "invalid --output '{other}' (expected human or json)"
                    ))
                }
            },
            other => return Err(format!("unknown option '{other}'")),
        }
        i += 1;
    }
    Ok(Some(BenchCmd::Run(cfg)))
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
    if let Some(w) = cfg.draft_window {
        out.push(OsString::from("--draft-window"));
        out.push(OsString::from(w.to_string()));
    }
    if let Some(conf) = cfg.draft_conf {
        out.push(OsString::from("--draft-conf"));
        out.push(OsString::from(format!("{conf}")));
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

fn parse_tok_segment(seg: &str, prefix: &str) -> Option<(u64, f64)> {
    let body = seg.trim().strip_prefix(prefix)?.trim();
    // Expected: "<count> tok (<rate> tok/s)"
    let (count_str, rest) = body.split_once("tok")?;
    let count: u64 = count_str.trim().parse().ok()?;
    let open = rest.find('(')?;
    let close = rest[open + 1..].find(')')?;
    let inner = rest[open + 1..open + 1 + close].trim();
    let rate_str = inner.strip_suffix("tok/s")?.trim();
    let rate: f64 = rate_str.parse().ok()?;
    if !rate.is_finite() || rate < 0.0 {
        return None;
    }
    Some((count, rate))
}

fn parse_dspark_segment(seg: &str) -> Option<DSparkStats> {
    let body = seg.trim().strip_prefix("dspark:")?.trim();
    let mut rounds: Option<u64> = None;
    let mut accepted: Option<u64> = None;
    let mut total: Option<u64> = None;
    for part in body.split_whitespace() {
        if let Some(v) = part.strip_prefix("rounds=") {
            rounds = v.parse().ok();
        } else if let Some(v) = part.strip_prefix("accepted=") {
            if let Some((a, t)) = v.split_once('/') {
                accepted = a.parse().ok();
                total = t.parse().ok();
            }
        }
    }
    let mut draft_per_step = 0.0;
    let mut tok_per_step = 0.0;
    if let (Some(open), Some(close)) = (body.find('('), body.rfind(')')) {
        if close > open {
            for item in body[open + 1..close].split(',') {
                let it = item.trim();
                if let Some(v) = it.strip_suffix("draft/step") {
                    if let Ok(n) = v.trim().parse::<f64>() {
                        draft_per_step = n;
                    }
                } else if let Some(v) = it.strip_suffix("tok/step") {
                    if let Ok(n) = v.trim().parse::<f64>() {
                        tok_per_step = n;
                    }
                }
            }
        }
    }
    Some(DSparkStats {
        rounds: rounds?,
        accepted: accepted?,
        total: total?,
        draft_per_step,
        tok_per_step,
    })
}

/// Parse `strata-minicpm5 --bench` output line:
/// `pp: 512 tok (3468.7 tok/s) | tg: 128 tok (147.9 tok/s)`
/// optionally followed by `| dspark: rounds=38 accepted=92/266 (2.42 draft/step, 3.42 tok/step)`.
pub fn parse_bench_output(text: &str) -> Option<BenchMetrics> {
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if !trimmed.contains("pp:") || !trimmed.contains("tg:") {
            continue;
        }
        let segments: Vec<&str> = trimmed.split('|').map(str::trim).collect();
        let pp_seg = segments.iter().find(|s| s.starts_with("pp:"))?;
        let tg_seg = segments.iter().find(|s| s.starts_with("tg:"))?;
        let (pp_tokens, pp_tok_s) = parse_tok_segment(pp_seg, "pp:")?;
        let (tg_tokens, tg_tok_s) = parse_tok_segment(tg_seg, "tg:")?;
        let dspark = segments
            .iter()
            .find(|s| s.starts_with("dspark:"))
            .and_then(|s| parse_dspark_segment(s));
        return Some(BenchMetrics {
            pp_tokens,
            pp_tok_s,
            tg_tokens,
            tg_tok_s,
            dspark,
            raw_line: trimmed.to_string(),
        });
    }
    None
}

fn load_bench_report(path: &Path) -> Result<BenchReport, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("cannot read bench report '{}': {e}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|e| format!("cannot parse bench report '{}': {e}", path.display()))
}

fn save_bench_report(report: &BenchReport, target: &SaveTarget) -> Result<Option<PathBuf>, String> {
    let path = match target {
        SaveTarget::None => return Ok(None),
        SaveTarget::Auto => bench_runs_dir().join(format!("bench-{}.json", timestamp_slug())),
        SaveTarget::Path(p) => p.clone(),
    };
    let mut bytes = serde_json::to_vec_pretty(report)
        .map_err(|e| format!("cannot serialize bench report: {e}"))?;
    bytes.push(b'\n');
    atomic_write_private(&path, &bytes)?;
    Ok(Some(path))
}

fn delta_pct(base: f64, next: f64) -> Option<f64> {
    if !base.is_finite() || base <= 0.0 {
        return None;
    }
    Some(round1(((next - base) / base) * 100.0))
}

pub fn compare_bench_reports(
    a_label: &str,
    a: &BenchReport,
    b_label: &str,
    b: &BenchReport,
) -> BenchComparison {
    BenchComparison {
        a_label: a_label.to_string(),
        b_label: b_label.to_string(),
        a_pp_tok_s: a.metrics.pp_tok_s,
        b_pp_tok_s: b.metrics.pp_tok_s,
        pp_delta_tok_s: round1(b.metrics.pp_tok_s - a.metrics.pp_tok_s),
        pp_delta_pct: delta_pct(a.metrics.pp_tok_s, b.metrics.pp_tok_s),
        a_tg_tok_s: a.metrics.tg_tok_s,
        b_tg_tok_s: b.metrics.tg_tok_s,
        tg_delta_tok_s: round1(b.metrics.tg_tok_s - a.metrics.tg_tok_s),
        tg_delta_pct: delta_pct(a.metrics.tg_tok_s, b.metrics.tg_tok_s),
        a_tok_per_step: a.metrics.dspark.as_ref().map(|d| d.tok_per_step),
        b_tok_per_step: b.metrics.dspark.as_ref().map(|d| d.tok_per_step),
    }
}

fn format_bench_report_human(report: &BenchReport, saved_path: Option<&Path>) -> String {
    let mut lines = Vec::new();
    let model_name = Path::new(&report.model)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&report.model);
    lines.push(format!("Benchmark report — {model_name}"));
    lines.push(format!("  Created: {}", report.created_at));
    if let Some(ref gpu) = report.gpu_name {
        lines.push(format!("  GPU:     {gpu}"));
    }
    if let Some(ref draft) = report.draft {
        let dname = Path::new(draft)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(draft);
        let win = report
            .draft_window
            .map(|w| format!("win={w}"))
            .unwrap_or_else(|| "win=default".to_string());
        let conf = report
            .draft_conf
            .map(|c| format!("conf={c:.2}"))
            .unwrap_or_else(|| "conf=default".to_string());
        lines.push(format!("  Draft:   {dname} ({win}, {conf})"));
    } else {
        lines.push("  Draft:   none (baseline)".to_string());
    }
    if let Some(pct) = report.gpu_usage_limit {
        lines.push(format!("  Limit:   {pct}% GPU usage"));
    }
    lines.push(String::new());
    lines.push(format!(
        "  {:<12} {:>10} {:>14}",
        "METRIC", "TOKENS", "THROUGHPUT"
    ));
    lines.push(format!("  {}", "-".repeat(40)));
    lines.push(format!(
        "  {:<12} {:>10} {:>10.1} tok/s",
        "prefill (pp)", report.metrics.pp_tokens, report.metrics.pp_tok_s
    ));
    lines.push(format!(
        "  {:<12} {:>10} {:>10.1} tok/s",
        "decode (tg)", report.metrics.tg_tokens, report.metrics.tg_tok_s
    ));
    if let Some(ref ds) = report.metrics.dspark {
        lines.push(format!(
            "  {:<12} {:>10} {:>10.2} tok/step ({}/{} accepted, {:.2} draft/step)",
            "dspark", ds.rounds, ds.tok_per_step, ds.accepted, ds.total, ds.draft_per_step
        ));
    }
    if let Some(p) = saved_path {
        lines.push(format!("\nSaved report: {}", p.display()));
    }
    lines.join("\n")
}

fn format_pct_delta(pct: Option<f64>) -> String {
    match pct {
        Some(p) => format!("{p:+.1}%"),
        None => "—".to_string(),
    }
}

fn format_comparison_human(cmp: &BenchComparison) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "Benchmark comparison: {} vs {}",
        cmp.a_label, cmp.b_label
    ));
    lines.push(format!(
        "  {:<14} {:>13} {:>13} {:>12} {:>9}",
        "METRIC", "A (base)", "B (candidate)", "DELTA", "SPEEDUP"
    ));
    lines.push(format!("  {}", "-".repeat(66)));
    lines.push(format!(
        "  {:<14} {:>9.1} t/s {:>9.1} t/s {:>+9.1} t/s {:>9}",
        "prefill (pp)",
        cmp.a_pp_tok_s,
        cmp.b_pp_tok_s,
        cmp.pp_delta_tok_s,
        format_pct_delta(cmp.pp_delta_pct)
    ));
    lines.push(format!(
        "  {:<14} {:>9.1} t/s {:>9.1} t/s {:>+9.1} t/s {:>9}",
        "decode (tg)",
        cmp.a_tg_tok_s,
        cmp.b_tg_tok_s,
        cmp.tg_delta_tok_s,
        format_pct_delta(cmp.tg_delta_pct)
    ));
    if cmp.a_tok_per_step.is_some() || cmp.b_tok_per_step.is_some() {
        let a_s = cmp
            .a_tok_per_step
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "—".to_string());
        let b_s = cmp
            .b_tok_per_step
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "—".to_string());
        lines.push(format!(
            "  {:<14} {:>13} {:>13}",
            "dspark tok/st", a_s, b_s
        ));
    }
    lines.join("\n")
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
    let cmd = match parse_bench_cmd(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust bench: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    match cmd {
        BenchCmd::Report { file, json } => {
            let report = match load_bench_report(&file) {
                Ok(r) => r,
                Err(msg) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "schema_version": 1,
                                "ok": false,
                                "error": { "code": "report_read_failed", "message": msg }
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        eprintln!("strust bench report: {msg}");
                    }
                    return Some(ExitCode::from(5));
                }
            };
            if json {
                let payload = json!({
                    "schema_version": 1,
                    "ok": true,
                    "file": file.display().to_string(),
                    "report": report,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                println!("{}", format_bench_report_human(&report, None));
            }
            Some(ExitCode::SUCCESS)
        }
        BenchCmd::Compare { a, b, json } => {
            let rep_a = match load_bench_report(&a) {
                Ok(r) => r,
                Err(msg) => {
                    eprintln!("strust bench compare: {msg}");
                    return Some(ExitCode::from(5));
                }
            };
            let rep_b = match load_bench_report(&b) {
                Ok(r) => r,
                Err(msg) => {
                    eprintln!("strust bench compare: {msg}");
                    return Some(ExitCode::from(5));
                }
            };
            let a_label = a
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("A");
            let b_label = b
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("B");
            let cmp = compare_bench_reports(a_label, &rep_a, b_label, &rep_b);
            if json {
                let payload = json!({
                    "schema_version": 1,
                    "ok": true,
                    "comparison": cmp,
                    "a": rep_a,
                    "b": rep_b,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                println!("{}", format_comparison_human(&cmp));
            }
            Some(ExitCode::SUCCESS)
        }
        BenchCmd::Run(cfg) => run_bench_exec(&cfg),
    }
}

pub(crate) fn should_delegate_to_strata(model: &Path, explicit_engine: Option<&Path>) -> bool {
    if explicit_engine.is_some_and(serve::is_minicpm5_engine_path) {
        return false;
    }
    !serve::is_minicpm5_model(model)
}

pub(crate) fn build_strata_bench_args(cfg: &BenchConfig, model: &Path) -> Vec<OsString> {
    let mut out = vec![
        OsString::from("bench"),
        OsString::from("run"),
        OsString::from("--profile"),
        model.as_os_str().to_os_string(),
    ];
    if cfg.json {
        out.push(OsString::from("--output"));
        out.push(OsString::from("json"));
    }
    out
}

fn delegate_bench_to_strata(cfg: &BenchConfig, model: &Path) -> ExitCode {
    let strata_args = build_strata_bench_args(cfg, model);
    let strata_path = serve::resolve_strata_runtime(cfg.engine.as_deref());
    let exe_str = strata_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "strata".to_string());
    let cmd_line = format_cmd_line(&exe_str, &strata_args);

    if cfg.dry_run {
        if cfg.json {
            let payload = json!({
                "schema_version": 1,
                "ok": true,
                "dry_run": true,
                "backend": "strata",
                "command": cmd_line,
                "model": model.display().to_string(),
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        } else {
            println!("{cmd_line}");
        }
        return ExitCode::SUCCESS;
    }

    let Some(exe) = strata_path else {
        let msg = format!(
            "`strata-minicpm5` only benchmarks MiniCPM5 models, and no Strata runtime binary was found for '{}'. \
             Install the Strata runtime (`~/.local/bin/strata` or `~/.local/share/strata/terminal/current/bin/strata`) \
             or set $STRATA_RUNTIME_BIN.",
            model.display()
        );
        if cfg.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "schema_version": 1,
                    "ok": false,
                    "error": { "code": "strata_runtime_not_found", "message": msg }
                }))
                .unwrap_or_default()
            );
        } else {
            eprintln!("strust bench: {msg}");
        }
        return ExitCode::from(5);
    };

    match Command::new(&exe).args(&strata_args).status() {
        Ok(st) => ExitCode::from(st.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("strust bench: failed to launch '{}': {err}", exe.display());
            ExitCode::from(5)
        }
    }
}

fn run_bench_exec(cfg: &BenchConfig) -> Option<ExitCode> {
    let local_models: Vec<PathBuf> = if cfg.model.is_none() {
        tui_catalog::scan_local_assets()
            .models
            .into_iter()
            .map(|a| a.path)
            .collect()
    } else {
        Vec::new()
    };

    let model = match resolve_bench_model(cfg, &local_models) {
        Ok(m) => m,
        Err(msg) => {
            if cfg.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "schema_version": 1,
                        "ok": false,
                        "error": { "code": "bench_setup_failed", "message": msg }
                    }))
                    .unwrap_or_default()
                );
            } else {
                eprintln!("strust bench: {msg}");
            }
            return Some(ExitCode::from(5));
        }
    };

    if should_delegate_to_strata(&model, cfg.engine.as_deref()) {
        return Some(delegate_bench_to_strata(cfg, &model));
    }

    let engine_path = serve::resolve_engine(cfg.engine.as_deref());
    let (model, engine_args, cmd_line) =
        match resolve_bench_command_line(cfg, &local_models, engine_path.as_deref()) {
            Ok(res) => res,
            Err(msg) => {
                if cfg.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "schema_version": 1,
                            "ok": false,
                            "error": { "code": "bench_setup_failed", "message": msg }
                        }))
                        .unwrap_or_default()
                    );
                } else {
                    eprintln!("strust bench: {msg}");
                }
                return Some(ExitCode::from(5));
            }
        };

    if cfg.dry_run {
        if cfg.json {
            let payload = json!({
                "schema_version": 1,
                "ok": true,
                "dry_run": true,
                "command": cmd_line,
                "model": model.display().to_string(),
                "draft": cfg.draft.as_ref().map(|p| p.display().to_string()),
                "draft_window": cfg.draft_window,
                "draft_conf": cfg.draft_conf,
                "prompt_tokens": cfg.prompt_tokens,
                "gen": cfg.gen,
                "ctx": cfg.ctx,
                "gpu_usage_limit": cfg.gpu_usage_limit,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        } else {
            println!("{cmd_line}");
        }
        return Some(ExitCode::SUCCESS);
    }

    let Some(exe) = engine_path else {
        let msg = "could not locate `strata-minicpm5` (set --engine PATH or $STRATA_MINICPM5_BIN)";
        if cfg.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "schema_version": 1,
                    "ok": false,
                    "error": { "code": "engine_not_found", "message": msg }
                }))
                .unwrap_or_default()
            );
        } else {
            eprintln!("strust bench: {msg}");
        }
        return Some(ExitCode::from(5));
    };

    let output = match Command::new(&exe).args(&engine_args).output() {
        Ok(o) => o,
        Err(err) => {
            eprintln!("strust bench: failed to launch '{}': {err}", exe.display());
            return Some(ExitCode::from(5));
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let code = output.status.code().unwrap_or(1) as u8;
        if cfg.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "schema_version": 1,
                    "ok": false,
                    "exit_code": code,
                    "stderr": stderr.trim(),
                    "stdout": stdout.trim(),
                }))
                .unwrap_or_default()
            );
        } else {
            if !stdout.trim().is_empty() {
                print!("{stdout}");
            }
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
        }
        return Some(ExitCode::from(code));
    }

    let combined = format!("{stdout}\n{stderr}");
    let Some(metrics) = parse_bench_output(&combined) else {
        if cfg.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "schema_version": 1,
                    "ok": true,
                    "metrics": Value::Null,
                    "raw_stdout": stdout.trim(),
                    "raw_stderr": stderr.trim(),
                }))
                .unwrap_or_default()
            );
        } else {
            print!("{stdout}");
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
        }
        return Some(ExitCode::SUCCESS);
    };

    let hw = tui_catalog::detect_hardware_summary();
    let report = BenchReport {
        schema_version: 1,
        created_at: timestamp_iso(),
        model: model.display().to_string(),
        draft: cfg.draft.as_ref().map(|p| p.display().to_string()),
        draft_window: cfg.draft_window,
        draft_conf: cfg.draft_conf,
        prompt_tokens: cfg.prompt_tokens,
        gen: cfg.gen,
        ctx: cfg.ctx,
        gpu_usage_limit: cfg.gpu_usage_limit,
        engine: Some(exe.display().to_string()),
        metrics,
        gpu_name: Some(hw.gpu_name),
    };

    let saved_path = match save_bench_report(&report, &cfg.save) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("strust bench: warning: {msg}");
            None
        }
    };

    if cfg.json {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "saved_path": saved_path.as_ref().map(|p| p.display().to_string()),
            "report": report,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
    } else {
        println!("{}", format_bench_report_human(&report, saved_path.as_deref()));
    }
    Some(ExitCode::SUCCESS)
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
// 5. `strust doctor [--json]` & `strust components [--json]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DoctorCheck {
    pub id: String,
    pub name: String,
    pub status: String, // "ok" | "warn" | "miss"
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComponentStatus {
    pub name: String,
    pub kind: String, // "engine" | "helper" | "shim"
    pub required: bool,
    pub found: bool,
    pub executable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symlink_target: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub schema_version: u32,
    pub ok: bool,
    pub hardware: HardwareSummary,
    pub components: Vec<ComponentStatus>,
    pub checks: Vec<DoctorCheck>,
    pub models_count: usize,
    pub drafters_count: usize,
    pub loras_count: usize,
    pub ok_count: usize,
    pub warn_count: usize,
    pub miss_count: usize,
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_sibling_or_path_binary(name: &str, engine_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = engine_dir {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    if let Ok(exe) = env::current_exe() {
        for anc in exe.ancestors().skip(1).take(6) {
            let cand = anc.join("engines").join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let cwd_cand = PathBuf::from("engines").join(name);
    if cwd_cand.is_file() {
        return Some(cwd_cand);
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn inspect_shim(name: &str) -> ComponentStatus {
    let shim_path = home_dir().map(|h| h.join(".local").join("bin").join(name));
    let Some(path) = shim_path else {
        return ComponentStatus {
            name: name.to_string(),
            kind: "shim".to_string(),
            required: false,
            found: false,
            executable: false,
            path: None,
            symlink_target: None,
        };
    };
    let meta = fs::symlink_metadata(&path).ok();
    let symlink_target = if meta.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        fs::read_link(&path)
            .ok()
            .map(|t| t.display().to_string())
    } else {
        None
    };
    let found = path.is_file();
    let executable = is_executable(&path);
    ComponentStatus {
        name: name.to_string(),
        kind: "shim".to_string(),
        required: false,
        found,
        executable,
        path: Some(path.display().to_string()),
        symlink_target,
    }
}

pub fn build_doctor_report() -> DoctorReport {
    let minicpm = serve::resolve_engine(None);
    let engine_dir = minicpm.as_deref().and_then(Path::parent);
    let mut components = Vec::new();
    let mut checks = Vec::new();

    // 1. Primary engine & sibling components
    let minicpm_exec = minicpm.as_deref().is_some_and(is_executable);
    components.push(ComponentStatus {
        name: "strata-minicpm5".to_string(),
        kind: "engine".to_string(),
        required: true,
        found: minicpm.is_some(),
        executable: minicpm_exec,
        path: minicpm.as_ref().map(|p| p.display().to_string()),
        symlink_target: None,
    });
    if let Some(ref p) = minicpm {
        let status = if minicpm_exec { "ok" } else { "warn" };
        checks.push(DoctorCheck {
            id: "engine.minicpm5".to_string(),
            name: "strata-minicpm5".to_string(),
            status: status.to_string(),
            detail: if minicpm_exec {
                p.display().to_string()
            } else {
                format!("found at {} but not executable", p.display())
            },
            fix: if minicpm_exec {
                None
            } else {
                Some(format!("chmod +x '{}'", p.display()))
            },
        });
    } else {
        checks.push(DoctorCheck {
            id: "engine.minicpm5".to_string(),
            name: "strata-minicpm5".to_string(),
            status: "miss".to_string(),
            detail: "binary not found in engines/, $STRATA_MINICPM5_BIN, or PATH".to_string(),
            fix: Some("Install/build engines/strata-minicpm5 or set $STRATA_MINICPM5_BIN".to_string()),
        });
    }

    for helper in ["strata", "strata-device", "strata-gguf", "strata-topo"] {
        let found = find_sibling_or_path_binary(helper, engine_dir);
        let executable = found.as_deref().is_some_and(is_executable);
        components.push(ComponentStatus {
            name: helper.to_string(),
            kind: "helper".to_string(),
            required: false,
            found: found.is_some(),
            executable,
            path: found.as_ref().map(|p| p.display().to_string()),
            symlink_target: None,
        });
    }

    // 2. CLI shims (~/.local/bin/{strust,strata})
    for shim_name in ["strust", "strata"] {
        let st = inspect_shim(shim_name);
        let (status, detail, fix) = match (st.found, st.executable, &st.symlink_target, &st.path) {
            (true, true, Some(target), Some(p)) => (
                "ok",
                format!("{p} -> {target}"),
                None,
            ),
            (true, true, None, Some(p)) => ("ok", p.clone(), None),
            (true, false, _, Some(p)) => (
                "warn",
                format!("{p} exists but is not executable"),
                Some(format!("chmod +x '{p}'")),
            ),
            (false, _, Some(target), Some(p)) => (
                "warn",
                format!("{p} is a broken symlink -> {target}"),
                Some("Run `strust install` or recreate the symlink".to_string()),
            ),
            (false, _, None, Some(p)) => (
                "warn",
                format!("{p} not installed"),
                Some("Run `strust install` to link ~/.local/bin/strust and strata".to_string()),
            ),
            _ => (
                "warn",
                format!("~/.local/bin/{shim_name} could not be resolved"),
                None,
            ),
        };
        checks.push(DoctorCheck {
            id: format!("shim.{shim_name}"),
            name: format!("~/.local/bin/{shim_name}"),
            status: status.to_string(),
            detail,
            fix,
        });
        components.push(st);
    }

    // 3. Hardware (GPU / VRAM / RAM / disk)
    let hw = tui_catalog::detect_hardware_summary();
    if !hw.gpus.is_empty() {
        checks.push(DoctorCheck {
            id: "hardware.gpu".to_string(),
            name: "GPU".to_string(),
            status: "ok".to_string(),
            detail: hw.one_line(),
            fix: None,
        });
    } else {
        checks.push(DoctorCheck {
            id: "hardware.gpu".to_string(),
            name: "GPU".to_string(),
            status: "warn".to_string(),
            detail: format!("no discrete GPU detected ({})", hw.one_line()),
            fix: Some("CPU fallback will be used; install ROCm/CUDA drivers for GPU acceleration".to_string()),
        });
    }
    checks.push(DoctorCheck {
        id: "hardware.ram".to_string(),
        name: "System RAM".to_string(),
        status: if hw.ram_mib >= 16 * 1024 {
            "ok".to_string()
        } else if hw.ram_mib > 0 {
            "warn".to_string()
        } else {
            "warn".to_string()
        },
        detail: if hw.ram_mib > 0 {
            format!("{:.1} GiB ({} MiB) · AVX2={}", hw.ram_gb(), hw.ram_mib, hw.avx2)
        } else {
            format!("RAM unknown · AVX2={}", hw.avx2)
        },
        fix: None,
    });

    // 4. Local assets (models, drafters, LoRAs)
    let assets = tui_catalog::scan_local_assets();
    let models_count = assets.models.len();
    let drafters_count = assets.drafters.len();
    let loras_count = assets.loras.len();
    checks.push(DoctorCheck {
        id: "assets.models".to_string(),
        name: "Local models".to_string(),
        status: if models_count > 0 { "ok" } else { "warn" }.to_string(),
        detail: if models_count > 0 {
            let first = &assets.models[0];
            format!(
                "{models_count} model(s) found (e.g. {}, {})",
                first.name,
                tui_catalog::format_size(first.bytes)
            )
        } else {
            "no local GGUF models found".to_string()
        },
        fix: if models_count > 0 {
            None
        } else {
            Some("strust downloads get minicpm5-q4".to_string())
        },
    });
    checks.push(DoctorCheck {
        id: "assets.drafters".to_string(),
        name: "Local drafters".to_string(),
        status: if drafters_count > 0 { "ok" } else { "warn" }.to_string(),
        detail: if drafters_count > 0 {
            format!("{drafters_count} drafter(s) found (e.g. {})", assets.drafters[0].name)
        } else {
            "no DSpark/draft GGUF found (optional)".to_string()
        },
        fix: if drafters_count > 0 {
            None
        } else {
            Some("strust downloads get minicpm5-dspark".to_string())
        },
    });
    checks.push(DoctorCheck {
        id: "assets.loras".to_string(),
        name: "Local LoRAs".to_string(),
        status: "ok".to_string(),
        detail: format!("{loras_count} LoRA adapter(s) found"),
        fix: None,
    });

    // 5. Config & store paths
    let presets_file = tui_store::presets_path();
    checks.push(DoctorCheck {
        id: "config.presets".to_string(),
        name: "Presets store".to_string(),
        status: "ok".to_string(),
        detail: format!(
            "{} ({})",
            presets_file.display(),
            if presets_file.is_file() { "present" } else { "will be created on save" }
        ),
        fix: None,
    });

    let ok_count = checks.iter().filter(|c| c.status == "ok").count();
    let warn_count = checks.iter().filter(|c| c.status == "warn").count();
    let miss_count = checks.iter().filter(|c| c.status == "miss").count();
    let ok = miss_count == 0;

    DoctorReport {
        schema_version: 1,
        ok,
        hardware: hw,
        components,
        checks,
        models_count,
        drafters_count,
        loras_count,
        ok_count,
        warn_count,
        miss_count,
    }
}

fn print_doctor_help() {
    println!(
        "strust doctor / components — inspect engine binaries, GPU/RAM, models, and CLI shims\n\n\
         USAGE:\n\
           strust doctor [--json] [--output human|json] [--help]\n\
           strust components [--json] [--output human|json] [--help]\n\
           strust components prune [--keep N] [--dry-run] [--json] [--output human|json]\n\n\
         OPTIONS:\n\
           --keep N              Max versions to retain per component category (default: 3)\n\
           --dry-run             Show which old backups would be removed without deleting them\n\
           --json                Emit machine-readable JSON output\n\
           --output human|json   Output format (default: human)\n\
           -h, --help            Show this help"
    );
}

fn format_doctor_human(report: &DoctorReport) -> String {
    let mut lines = Vec::new();
    lines.push("Strust Doctor — local environment checklist".to_string());
    lines.push(String::new());
    for c in &report.checks {
        let badge = match c.status.as_str() {
            "ok" => "[OK]  ",
            "warn" => "[WARN]",
            _ => "[MISS]",
        };
        lines.push(format!("  {badge} {:<24} {}", c.name, c.detail));
        if let Some(ref fix) = c.fix {
            lines.push(format!("         fix: {fix}"));
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "Summary: {} ok · {} warn · {} missing · {} model(s), {} drafter(s), {} LoRA(s)",
        report.ok_count,
        report.warn_count,
        report.miss_count,
        report.models_count,
        report.drafters_count,
        report.loras_count
    ));
    lines.join("\n")
}

fn format_components_human(report: &DoctorReport) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "{:<18} {:<8} {:<10} {:<8} {}",
        "COMPONENT", "KIND", "STATUS", "EXEC", "PATH"
    ));
    lines.push("-".repeat(76));
    for c in &report.components {
        let status = if c.found {
            "found"
        } else if c.required {
            "missing"
        } else {
            "optional"
        };
        let path_str = match (&c.path, &c.symlink_target) {
            (Some(p), Some(t)) => format!("{p} -> {t}"),
            (Some(p), None) => p.clone(),
            (None, _) => "—".to_string(),
        };
        lines.push(format!(
            "{:<18} {:<8} {:<10} {:<8} {}",
            c.name,
            c.kind,
            status,
            if c.executable { "yes" } else { "no" },
            path_str
        ));
    }
    lines.join("\n")
}

pub fn run_doctor(args: &[OsString]) -> Option<ExitCode> {
    let words = match to_utf8_words(args) {
        Ok(w) => w,
        Err(msg) => {
            eprintln!("strust doctor: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    let mut json = false;
    let mut components_mode = false;
    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" | "help" => {
                print_doctor_help();
                return Some(ExitCode::SUCCESS);
            }
            "components" if i == 0 => components_mode = true,
            "--components" => components_mode = true,
            "--json" => json = true,
            "--output" => {
                i += 1;
                match words.get(i).copied() {
                    Some("human") => json = false,
                    Some("json") => json = true,
                    Some(other) => {
                        eprintln!("strust doctor: invalid --output '{other}' (expected human or json)");
                        return Some(ExitCode::from(2));
                    }
                    None => {
                        eprintln!("strust doctor: missing value for --output");
                        return Some(ExitCode::from(2));
                    }
                }
            }
            other => {
                eprintln!("strust doctor: unknown argument '{other}'");
                return Some(ExitCode::from(2));
            }
        }
        i += 1;
    }

    let report = build_doctor_report();
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else if components_mode {
        println!("{}", format_components_human(&report));
    } else {
        println!("{}", format_doctor_human(&report));
    }
    Some(ExitCode::SUCCESS)
}

/// Default Strata components directory (`$STRATA_COMPONENTS_DIR`, or `~/.local/share/strata/components` on Unix).
pub fn default_components_dir() -> PathBuf {
    if let Some(explicit) = env::var_os("STRATA_COMPONENTS_DIR") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if cfg!(windows) {
        let base = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join("AppData").join("Local")))
            .unwrap_or_default();
        base.join("Strata").join("components")
    } else {
        let base = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".local").join("share")))
            .unwrap_or_default();
        base.join("strata").join("components")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrunedComponent {
    pub category: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PruneCategoryReport {
    pub category: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    pub kept: Vec<String>,
    pub pruned: Vec<PrunedComponent>,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    pub components_dir: String,
    pub max_keep: usize,
    pub dry_run: bool,
    pub categories: Vec<PruneCategoryReport>,
    pub pruned_count: usize,
    pub total_bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PruneOptions {
    keep: usize,
    dry_run: bool,
    json: bool,
}

impl Default for PruneOptions {
    fn default() -> Self {
        Self {
            keep: 3,
            dry_run: false,
            json: false,
        }
    }
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_file() {
            sum += entry.metadata().map(|m| m.len()).unwrap_or(0);
        } else if ft.is_dir() {
            sum += dir_size_bytes(&entry.path());
        }
    }
    sum
}

fn detect_active_component(cat_dir: &Path) -> Option<String> {
    let active_json = cat_dir.join("active.json");
    if active_json.is_file() {
        if let Ok(raw) = fs::read_to_string(&active_json) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                for key in ["folder", "version"] {
                    if let Some(s) = val.get(key).and_then(Value::as_str).map(str::trim) {
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                }
            }
        }
    }
    let current = cat_dir.join("current");
    if let Ok(meta) = fs::symlink_metadata(&current) {
        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::read_link(&current) {
                let resolved = if target.is_absolute() {
                    target
                } else {
                    cat_dir.join(target)
                };
                if let Some(name) = resolved.file_name().and_then(|n| n.to_str()) {
                    if !name.is_empty() {
                        return Some(name.to_string());
                    }
                }
            }
        }
    }
    None
}

struct ComponentDirEntry {
    name: String,
    path: PathBuf,
    version: Option<Vec<u64>>,
    mtime: SystemTime,
}

/// Prune old versioned component backups under `components_dir/{engine,control,terminal}`.
///
/// Always preserves the active version (from `active.json` or `current` symlink) and retains
/// at least the `max_keep` newest versions per category.
pub fn prune_component_backups(
    components_dir: &Path,
    max_keep: usize,
    dry_run: bool,
) -> Result<PruneReport, String> {
    let mut categories = Vec::new();
    let mut pruned_count = 0usize;
    let mut total_bytes_freed = 0u64;

    for category in ["engine", "control", "terminal"] {
        let cat_dir = components_dir.join(category);
        if !cat_dir.is_dir() {
            continue;
        }
        let active_hint = detect_active_component(&cat_dir);

        let Ok(read_dir) = fs::read_dir(&cat_dir) else {
            continue;
        };
        let mut entries: Vec<ComponentDirEntry> = Vec::new();
        for entry in read_dir.flatten() {
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy().into_owned();
            if name.starts_with('.') || name == "current" {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let path = entry.path();
            let version = crate::update::parse_version_tuple(&name);
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            entries.push(ComponentDirEntry {
                name,
                path,
                version,
                mtime,
            });
        }

        let active_name = active_hint.and_then(|hint| {
            if let Some(exact) = entries.iter().find(|e| e.name == hint) {
                Some(exact.name.clone())
            } else {
                let prefix = format!("{hint}-");
                entries
                    .iter()
                    .find(|e| e.name.starts_with(&prefix))
                    .map(|e| e.name.clone())
            }
        });

        entries.sort_by(|a, b| {
            match (&a.version, &b.version) {
                (Some(va), Some(vb)) => vb.cmp(va),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then_with(|| b.mtime.cmp(&a.mtime))
            .then_with(|| b.name.cmp(&a.name))
        });

        let mut kept = Vec::new();
        let mut pruned = Vec::new();
        let mut bytes_freed = 0u64;

        for (idx, entry) in entries.into_iter().enumerate() {
            let is_active = active_name.as_deref() == Some(entry.name.as_str());
            if is_active || idx < max_keep {
                kept.push(entry.name);
                continue;
            }
            let bytes = dir_size_bytes(&entry.path);
            let removed = if dry_run {
                false
            } else {
                fs::remove_dir_all(&entry.path).map_err(|e| {
                    format!(
                        "failed to remove old component backup '{}': {e}",
                        entry.path.display()
                    )
                })?;
                true
            };
            bytes_freed += bytes;
            pruned.push(PrunedComponent {
                category: category.to_string(),
                name: entry.name,
                path: entry.path.display().to_string(),
                bytes,
                removed,
            });
        }

        pruned_count += pruned.len();
        total_bytes_freed += bytes_freed;
        categories.push(PruneCategoryReport {
            category: category.to_string(),
            path: cat_dir.display().to_string(),
            active: active_name,
            kept,
            pruned,
            bytes_freed,
        });
    }

    Ok(PruneReport {
        components_dir: components_dir.display().to_string(),
        max_keep,
        dry_run,
        categories,
        pruned_count,
        total_bytes_freed,
    })
}

fn parse_components_prune_args(args: &[OsString]) -> Result<Option<PruneOptions>, String> {
    let words = to_utf8_words(args)?;
    let mut opts = PruneOptions::default();
    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" | "help" => {
                println!(
                    "strust components prune — remove old engine/control/terminal backups while keeping active + newest N\n\n\
                     USAGE:\n\
                       strust components prune [--keep N] [--dry-run] [--json] [--output human|json]\n\n\
                     OPTIONS:\n\
                       --keep N              Maximum versions to retain per category (default: 3)\n\
                       --dry-run             List old backups that would be deleted without modifying disk\n\
                       --json                Emit machine-readable JSON output\n\
                       --output human|json   Output format (default: human)\n\
                       -h, --help            Show this help"
                );
                return Ok(None);
            }
            "--keep" => {
                i += 1;
                let raw = words
                    .get(i)
                    .copied()
                    .ok_or("missing value for --keep")?;
                let val: usize = raw
                    .parse()
                    .map_err(|_| format!("invalid --keep value '{raw}' (expected positive integer)"))?;
                if val == 0 {
                    return Err("--keep must be >= 1".to_string());
                }
                opts.keep = val;
            }
            "--dry-run" => opts.dry_run = true,
            "--json" => opts.json = true,
            "--output" => {
                i += 1;
                match words.get(i).copied() {
                    Some("human") => opts.json = false,
                    Some("json") => opts.json = true,
                    Some(other) => {
                        return Err(format!(
                            "invalid --output '{other}' (expected human or json)"
                        ))
                    }
                    None => return Err("missing value for --output".to_string()),
                }
            }
            other => return Err(format!("unknown option '{other}'")),
        }
        i += 1;
    }
    Ok(Some(opts))
}

fn format_prune_human(report: &PruneReport) -> String {
    let mut lines = Vec::new();
    let mode_label = if report.dry_run { " (dry-run)" } else { "" };
    lines.push(format!(
        "Component backup retention{mode_label}: keep {} newest (+ active) in {}",
        report.max_keep, report.components_dir
    ));
    if report.categories.is_empty() {
        lines.push("  (no component directories found)".to_string());
    } else {
        for cat in &report.categories {
            let active_s = cat.active.as_deref().unwrap_or("none detected");
            lines.push(format!(
                "  [{}] kept {} (active: {})",
                cat.category,
                cat.kept.len(),
                active_s
            ));
            for p in &cat.pruned {
                let verb = if report.dry_run { "would prune" } else { "pruned" };
                lines.push(format!(
                    "    - {verb} {} ({})",
                    p.name,
                    tui_catalog::format_size(p.bytes)
                ));
            }
        }
    }
    if report.pruned_count == 0 {
        lines.push(format!(
            "Nothing to prune (all categories have <= {} version(s)).",
            report.max_keep
        ));
    } else if report.dry_run {
        lines.push(format!(
            "Dry-run: would prune {} old backup(s), freeing {}.",
            report.pruned_count,
            tui_catalog::format_size(report.total_bytes_freed)
        ));
    } else {
        lines.push(format!(
            "Pruned {} old backup(s), freed {}.",
            report.pruned_count,
            tui_catalog::format_size(report.total_bytes_freed)
        ));
    }
    lines.join("\n")
}

fn run_components_prune(args: &[OsString]) -> Option<ExitCode> {
    let opts = match parse_components_prune_args(args) {
        Ok(Some(o)) => o,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust components prune: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let dir = default_components_dir();
    match prune_component_backups(&dir, opts.keep, opts.dry_run) {
        Ok(report) => {
            if opts.json {
                let payload = json!({
                    "schema_version": 1,
                    "ok": true,
                    "components_dir": report.components_dir,
                    "max_keep": report.max_keep,
                    "dry_run": report.dry_run,
                    "pruned_count": report.pruned_count,
                    "total_bytes_freed": report.total_bytes_freed,
                    "categories": report.categories,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                println!("{}", format_prune_human(&report));
            }
            Some(ExitCode::SUCCESS)
        }
        Err(msg) => {
            if opts.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "schema_version": 1,
                        "ok": false,
                        "error": { "code": "prune_failed", "message": msg }
                    }))
                    .unwrap_or_default()
                );
            } else {
                eprintln!("strust components prune: {msg}");
            }
            Some(ExitCode::from(5))
        }
    }
}

pub fn run_components(args: &[OsString]) -> Option<ExitCode> {
    if args.first().and_then(|a| a.to_str()) == Some("prune") {
        return run_components_prune(&args[1..]);
    }
    let mut forwarded = Vec::with_capacity(args.len() + 1);
    forwarded.push(OsString::from("--components"));
    forwarded.extend(args.iter().cloned());
    run_doctor(&forwarded)
}

// ---------------------------------------------------------------------------
// 6. `strust models explain [MODEL] [--json]`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ExplainedSearchDir {
    pub path: String,
    pub rule: String,
    pub exists: bool,
    pub is_primary_launch_root: bool,
    pub files: Vec<ScannedEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelsExplainReport {
    pub schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub primary_root: Option<String>,
    pub search_dirs: Vec<ExplainedSearchDir>,
    pub found: bool,
    pub matches: Vec<ScannedEntry>,
    pub suggestions: Vec<String>,
}

fn collect_launch_search_candidates() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    if let Some(dir) = env::var_os("STRATA_MODELS_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            out.push((p, "env $STRATA_MODELS_DIR".to_string()));
        }
    }
    if let Ok(cwd) = env::current_dir() {
        out.push((cwd.join("models"), "cwd ./models".to_string()));
        out.push((
            cwd.join("Strust").join("models"),
            "cwd ./Strust/models".to_string(),
        ));
    }
    if let Ok(exe) = env::current_exe() {
        let canon = fs::canonicalize(&exe).unwrap_or(exe);
        for (idx, anc) in canon.ancestors().skip(1).take(6).enumerate() {
            let cand = anc.join("models");
            if cand.is_dir() || idx == 0 {
                out.push((cand, format!("exe ancestor +{} models/", idx + 1)));
            }
        }
    }
    if let Some(manifest_models) = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.join("models"))
    {
        out.push((manifest_models, "source checkout models/".to_string()));
    }
    if let Some(hub_dir) = env::var_os("STRATA_HUB_DIR") {
        let p = PathBuf::from(hub_dir);
        if !p.as_os_str().is_empty() {
            out.push((p, "env $STRATA_HUB_DIR".to_string()));
        }
    }
    // Deduplicate while preserving search order.
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for (path, rule) in out {
        let key = if path.exists() {
            fs::canonicalize(&path).unwrap_or_else(|_| path.clone())
        } else {
            path.clone()
        };
        if seen.insert(key) {
            deduped.push((path, rule));
        }
    }
    deduped
}

fn entry_matches_query(entry: &ScannedEntry, query_low: &str) -> bool {
    let q_norm = query_low.replace('/', "-");
    let name_low = entry.name.to_ascii_lowercase();
    let path_low = entry.path.to_ascii_lowercase();
    name_low.contains(query_low)
        || name_low.contains(&q_norm)
        || path_low.contains(query_low)
        || path_low.contains(&q_norm)
}

pub fn build_models_explain_report_with_dirs(
    query: Option<&str>,
    candidates: &[(PathBuf, String)],
    primary_root: Option<&Path>,
) -> ModelsExplainReport {
    let primary_canon = primary_root.map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    let mut search_dirs = Vec::new();
    let mut all_entries = Vec::new();
    let mut seen_entry_paths = HashSet::new();

    for (dir, rule) in candidates {
        let exists = dir.is_dir();
        let is_primary = primary_canon.as_ref().is_some_and(|pc| {
            let dc = if exists {
                fs::canonicalize(dir).unwrap_or_else(|_| dir.clone())
            } else {
                dir.clone()
            };
            &dc == pc
        });
        let files = if exists {
            scan_paths(&[dir.clone()]).entries
        } else {
            Vec::new()
        };
        for f in &files {
            let key = fs::canonicalize(&f.path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| f.path.clone());
            if seen_entry_paths.insert(key) {
                all_entries.push(f.clone());
            }
        }
        search_dirs.push(ExplainedSearchDir {
            path: dir.display().to_string(),
            rule: rule.clone(),
            exists,
            is_primary_launch_root: is_primary,
            files,
        });
    }

    let (found, matches, suggestions) = if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty())
    {
        let ql = q.to_ascii_lowercase();
        let hits: Vec<ScannedEntry> = all_entries
            .iter()
            .filter(|e| entry_matches_query(e, &ql))
            .cloned()
            .collect();
        let found = !hits.is_empty();
        let suggestions = if found {
            Vec::new()
        } else {
            let mut names: Vec<String> = all_entries.iter().map(|e| e.name.clone()).collect();
            names.sort();
            names.dedup();
            names.into_iter().take(10).collect()
        };
        (found, hits, suggestions)
    } else {
        (!all_entries.is_empty(), all_entries, Vec::new())
    };

    ModelsExplainReport {
        schema_version: 1,
        query: query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        primary_root: primary_root.map(|p| p.display().to_string()),
        search_dirs,
        found,
        matches,
        suggestions,
    }
}

pub fn build_models_explain_report(query: Option<&str>) -> ModelsExplainReport {
    let candidates = collect_launch_search_candidates();
    let primary = tui_catalog::find_models_root();
    build_models_explain_report_with_dirs(query, &candidates, primary.as_deref())
}

fn print_models_explain_help() {
    println!(
        "strust models explain — show every directory `strust launch` checks and what files it finds\n\n\
         USAGE:\n\
           strust models explain [MODEL] [--json] [--output human|json] [--help]\n\n\
         OPTIONS:\n\
           --json                Emit machine-readable JSON output\n\
           --output human|json   Output format (default: human)\n\
           -h, --help            Show this help\n\n\
         Read-only: nothing is downloaded, moved, or written."
    );
}

fn format_models_explain_human(report: &ModelsExplainReport) -> String {
    let mut lines = Vec::new();
    match &report.query {
        Some(q) => lines.push(format!("Model lookup for '{q}'")),
        None => lines.push("Model search paths checked by `strust launch`".to_string()),
    }
    if let Some(ref primary) = report.primary_root {
        lines.push(format!("Primary launch root: {primary}"));
    } else {
        lines.push("Primary launch root: (none found)".to_string());
    }
    lines.push(String::new());
    lines.push("Checked directories:".to_string());
    for d in &report.search_dirs {
        let state = if d.exists { "exists" } else { "missing" };
        let star = if d.is_primary_launch_root { " *" } else { "" };
        lines.push(format!("  [{state:<7}]{star} {}  ({})", d.path, d.rule));
        if d.exists {
            if d.files.is_empty() {
                lines.push("              (no GGUF or PEFT LoRA files found)".to_string());
            } else {
                for f in &d.files {
                    let marker = if report
                        .query
                        .as_deref()
                        .is_some_and(|q| entry_matches_query(f, &q.to_ascii_lowercase()))
                    {
                        " [MATCH]"
                    } else {
                        ""
                    };
                    lines.push(format!(
                        "              - [{}] {} ({}){marker}",
                        f.role,
                        f.name,
                        tui_catalog::format_size(f.bytes)
                    ));
                }
            }
        }
    }
    lines.push(String::new());
    if let Some(ref q) = report.query {
        if report.found {
            lines.push(format!("Found {} matching file(s) for '{q}':", report.matches.len()));
            for m in &report.matches {
                lines.push(format!(
                    "  {} ({}, {})",
                    m.path,
                    m.role,
                    tui_catalog::format_size(m.bytes)
                ));
            }
        } else {
            lines.push(format!("Not found: no local model matches '{q}'."));
            if !report.suggestions.is_empty() {
                lines.push(format!(
                    "Available local files: {}",
                    report.suggestions.join(", ")
                ));
            }
        }
    } else {
        lines.push(format!(
            "Total unique local files discovered: {}",
            report.matches.len()
        ));
    }
    lines.join("\n")
}

pub fn run_models_explain(args: &[OsString]) -> Option<ExitCode> {
    let words = match to_utf8_words(args) {
        Ok(w) => w,
        Err(msg) => {
            eprintln!("strust models explain: {msg}");
            return Some(ExitCode::from(2));
        }
    };
    let start = if words.first().copied() == Some("explain") {
        1
    } else {
        0
    };
    let mut query: Option<String> = None;
    let mut json = false;
    let mut i = start;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" | "help" => {
                print_models_explain_help();
                return Some(ExitCode::SUCCESS);
            }
            "--json" => json = true,
            "--output" => {
                i += 1;
                match words.get(i).copied() {
                    Some("human") => json = false,
                    Some("json") => json = true,
                    Some(other) => {
                        eprintln!(
                            "strust models explain: invalid --output '{other}' (expected human or json)"
                        );
                        return Some(ExitCode::from(2));
                    }
                    None => {
                        eprintln!("strust models explain: missing value for --output");
                        return Some(ExitCode::from(2));
                    }
                }
            }
            arg if arg.starts_with('-') => {
                eprintln!("strust models explain: unknown option '{arg}'");
                return Some(ExitCode::from(2));
            }
            pos if query.is_none() => query = Some(pos.to_string()),
            extra => {
                eprintln!("strust models explain: unexpected argument '{extra}'");
                return Some(ExitCode::from(2));
            }
        }
        i += 1;
    }

    let report = build_models_explain_report(query.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        println!("{}", format_models_explain_human(&report));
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

    #[test]
    fn parses_strata_minicpm5_bench_output() {
        let baseline = "loading weights...\npp: 512 tok (3468.7 tok/s) | tg: 128 tok (121.5 tok/s)\n";
        let m = parse_bench_output(baseline).unwrap();
        assert_eq!(m.pp_tokens, 512);
        assert!((m.pp_tok_s - 3468.7).abs() < 1e-6);
        assert_eq!(m.tg_tokens, 128);
        assert!((m.tg_tok_s - 121.5).abs() < 1e-6);
        assert!(m.dspark.is_none());

        let dspark =
            "pp: 2048 tok (3361.7 tok/s) | tg: 128 tok (147.9 tok/s) | dspark: rounds=38 accepted=92/266 (2.42 draft/step, 3.42 tok/step)";
        let m2 = parse_bench_output(dspark).unwrap();
        assert_eq!(m2.pp_tokens, 2048);
        assert!((m2.tg_tok_s - 147.9).abs() < 1e-6);
        let ds = m2.dspark.unwrap();
        assert_eq!(ds.rounds, 38);
        assert_eq!(ds.accepted, 92);
        assert_eq!(ds.total, 266);
        assert!((ds.draft_per_step - 2.42).abs() < 1e-6);
        assert!((ds.tok_per_step - 3.42).abs() < 1e-6);

        assert!(parse_bench_output("no metrics here").is_none());
    }

    #[test]
    fn bench_subcommands_report_and_compare() {
        let dir = temp_dir("bench_cmp");
        let a_path = dir.join("base.json");
        let b_path = dir.join("dspark.json");

        let rep_a = BenchReport {
            schema_version: 1,
            created_at: "2026-12-23T07:00:00Z".to_string(),
            model: "/models/MiniCPM5-Q4.gguf".to_string(),
            draft: None,
            draft_window: None,
            draft_conf: None,
            prompt_tokens: Some(512),
            gen: Some(128),
            ctx: Some(2048),
            gpu_usage_limit: Some(100),
            engine: Some("strata-minicpm5".to_string()),
            metrics: BenchMetrics {
                pp_tokens: 512,
                pp_tok_s: 3400.0,
                tg_tokens: 128,
                tg_tok_s: 120.0,
                dspark: None,
                raw_line: "pp: 512 tok (3400.0 tok/s) | tg: 128 tok (120.0 tok/s)".to_string(),
            },
            gpu_name: Some("Test GPU".to_string()),
        };
        let rep_b = BenchReport {
            draft: Some("/models/DSpark.gguf".to_string()),
            draft_window: Some(7),
            draft_conf: Some(0.5),
            metrics: BenchMetrics {
                pp_tokens: 512,
                pp_tok_s: 3230.0,
                tg_tokens: 128,
                tg_tok_s: 150.0,
                dspark: Some(DSparkStats {
                    rounds: 35,
                    accepted: 90,
                    total: 245,
                    draft_per_step: 2.57,
                    tok_per_step: 3.57,
                }),
                raw_line: "pp: 512 tok (3230.0 tok/s) | tg: 128 tok (150.0 tok/s)".to_string(),
            },
            ..rep_a.clone()
        };

        save_bench_report(&rep_a, &SaveTarget::Path(a_path.clone())).unwrap();
        save_bench_report(&rep_b, &SaveTarget::Path(b_path.clone())).unwrap();

        let loaded = load_bench_report(&b_path).unwrap();
        let human = format_bench_report_human(&loaded, Some(&b_path));
        assert!(human.contains("150.0 tok/s"));
        assert!(human.contains("3.57 tok/step"));
        assert!(human.contains("win=7"));

        let cmp = compare_bench_reports("base.json", &rep_a, "dspark.json", &rep_b);
        assert_eq!(cmp.tg_delta_pct, Some(25.0));
        assert_eq!(cmp.pp_delta_pct, Some(-5.0));
        let cmp_txt = format_comparison_human(&cmp);
        assert!(cmp_txt.contains("+25.0%"));
        assert!(cmp_txt.contains("-5.0%"));

        // Parse compare & report subcommands
        let parsed_rep = parse_bench_cmd(&os(&["report", a_path.to_str().unwrap(), "--json"]))
            .unwrap()
            .unwrap();
        assert!(matches!(parsed_rep, BenchCmd::Report { json: true, .. }));
        let parsed_cmp = parse_bench_cmd(&os(&[
            "compare",
            a_path.to_str().unwrap(),
            b_path.to_str().unwrap(),
        ]))
        .unwrap()
        .unwrap();
        assert!(matches!(parsed_cmp, BenchCmd::Compare { json: false, .. }));
        let parsed_run = parse_bench_cmd(&os(&[
            "run",
            "--draft-window",
            "4",
            "--draft-conf",
            "0.5",
            "--save",
            "--json",
        ]))
        .unwrap()
        .unwrap();
        match parsed_run {
            BenchCmd::Run(c) => {
                assert_eq!(c.draft_window, Some(4));
                assert_eq!(c.draft_conf, Some(0.5));
                assert_eq!(c.save, SaveTarget::Auto);
                assert!(c.json);
            }
            _ => panic!("expected Run"),
        }

        // Zero-baseline division safety
        let mut zero_a = rep_a.clone();
        zero_a.metrics.tg_tok_s = 0.0;
        let cmp_zero = compare_bench_reports("z", &zero_a, "b", &rep_b);
        assert_eq!(cmp_zero.tg_delta_pct, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn doctor_report_has_expected_checks_and_components() {
        let rep = build_doctor_report();
        assert_eq!(rep.schema_version, 1);
        assert!(rep.components.iter().any(|c| c.name == "strata-minicpm5" && c.required));
        assert!(rep.components.iter().any(|c| c.name == "strust" && c.kind == "shim"));
        assert!(rep.components.iter().any(|c| c.name == "strata" && c.kind == "shim"));
        assert!(rep.checks.iter().any(|c| c.id == "hardware.gpu"));
        assert!(rep.checks.iter().any(|c| c.id == "assets.models"));
        let txt = format_doctor_human(&rep);
        assert!(txt.contains("Strust Doctor"));
        let comp_txt = format_components_human(&rep);
        assert!(comp_txt.contains("strata-minicpm5"));
    }

    #[test]
    fn models_explain_lists_dirs_matches_and_suggestions() {
        let dir = temp_dir("explain");
        let existing = dir.join("models");
        let missing = dir.join("nope");
        fs::create_dir_all(&existing).unwrap();
        write_synthetic_gguf_v3(&existing.join("MiniCPM5-15B-Q4_K_M.gguf"), 10, 2);
        write_synthetic_gguf_v3(&existing.join("MiniCPM5-DSpark.gguf"), 5, 1);

        let cands = vec![
            (existing.clone(), "test primary".to_string()),
            (missing.clone(), "test missing".to_string()),
        ];

        let rep_all = build_models_explain_report_with_dirs(None, &cands, Some(&existing));
        assert!(rep_all.found);
        assert_eq!(rep_all.search_dirs.len(), 2);
        assert!(rep_all.search_dirs[0].is_primary_launch_root);
        assert!(!rep_all.search_dirs[1].exists);
        assert_eq!(rep_all.matches.len(), 2);

        let rep_hit =
            build_models_explain_report_with_dirs(Some("q4_k_m"), &cands, Some(&existing));
        assert!(rep_hit.found);
        assert_eq!(rep_hit.matches.len(), 1);
        assert!(format_models_explain_human(&rep_hit).contains("[MATCH]"));

        let rep_miss =
            build_models_explain_report_with_dirs(Some("nonexistent-model"), &cands, Some(&existing));
        assert!(!rep_miss.found);
        assert!(!rep_miss.suggestions.is_empty());
        assert!(format_models_explain_human(&rep_miss).contains("Not found"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_component_backups_keeps_three_newest_and_active() {
        let dir = temp_dir("prune_components");
        let engine_dir = dir.join("engine");
        fs::create_dir_all(&engine_dir).unwrap();

        for ver in [
            "0.1.89-linux-x86_64-hip-rx9070",
            "0.1.90-linux-x86_64-hip-rx9070",
            "0.1.91-linux-x86_64-hip-rx9070",
            "0.1.92-linux-x86_64-hip-rx9070",
            "0.1.93-linux-x86_64-hip-rx9070",
        ] {
            let vdir = engine_dir.join(ver);
            fs::create_dir_all(&vdir).unwrap();
            fs::write(vdir.join("lib.so"), vec![42u8; 1024]).unwrap();
        }
        // Hidden directory should be ignored.
        fs::create_dir_all(dir.join(".updates")).unwrap();
        // active.json pointing at newest version.
        fs::write(
            engine_dir.join("active.json"),
            r#"{"version":"0.1.93","folder":"0.1.93-linux-x86_64-hip-rx9070"}"#,
        )
        .unwrap();

        // Dry-run must not delete anything.
        let dry = prune_component_backups(&dir, 3, true).unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.pruned_count, 2);
        assert_eq!(dry.total_bytes_freed, 2048);
        assert!(engine_dir.join("0.1.89-linux-x86_64-hip-rx9070").is_dir());
        assert!(engine_dir.join("0.1.90-linux-x86_64-hip-rx9070").is_dir());
        assert!(format_prune_human(&dry).contains("would prune"));

        // Real prune keeps 3 newest + active and deletes the 2 oldest.
        let real = prune_component_backups(&dir, 3, false).unwrap();
        assert!(!real.dry_run);
        assert_eq!(real.pruned_count, 2);
        assert_eq!(real.total_bytes_freed, 2048);
        assert!(!engine_dir.join("0.1.89-linux-x86_64-hip-rx9070").exists());
        assert!(!engine_dir.join("0.1.90-linux-x86_64-hip-rx9070").exists());
        assert!(engine_dir.join("0.1.91-linux-x86_64-hip-rx9070").is_dir());
        assert!(engine_dir.join("0.1.92-linux-x86_64-hip-rx9070").is_dir());
        assert!(engine_dir.join("0.1.93-linux-x86_64-hip-rx9070").is_dir());

        // Active version older than top 3 must NEVER be deleted.
        let old_dir = engine_dir.join("0.1.80-linux-x86_64-hip-rx9070");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join("lib.so"), vec![7u8; 512]).unwrap();
        fs::write(
            engine_dir.join("active.json"),
            r#"{"version":"0.1.80"}"#,
        )
        .unwrap();
        let kept_active = prune_component_backups(&dir, 2, false).unwrap();
        assert!(old_dir.is_dir(), "pinned active version must never be deleted");
        assert_eq!(kept_active.pruned_count, 1);
        assert!(!engine_dir.join("0.1.91-linux-x86_64-hip-rx9070").exists());
        assert!(engine_dir.join("0.1.92-linux-x86_64-hip-rx9070").is_dir());
        assert!(engine_dir.join("0.1.93-linux-x86_64-hip-rx9070").is_dir());

        // Parse CLI args for `components prune`.
        let def_opts = parse_components_prune_args(&os(&[])).unwrap().unwrap();
        assert_eq!(def_opts.keep, 3);
        assert!(!def_opts.dry_run);
        assert!(!def_opts.json);
        let parsed = parse_components_prune_args(&os(&["--keep", "5", "--dry-run", "--json"]))
            .unwrap()
            .unwrap();
        assert_eq!(parsed.keep, 5);
        assert!(parsed.dry_run);
        assert!(parsed.json);
        assert!(parse_components_prune_args(&os(&["--keep", "0"])).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bench_delegates_non_minicpm5_models_to_strata() {
        assert!(should_delegate_to_strata(
            Path::new("models/Qwen4-35B-A3B-IQ3_S.gguf"),
            None
        ));
        assert!(should_delegate_to_strata(
            Path::new("models/Nemochonk-40B-Q4_K_M.gguf"),
            None
        ));
        assert!(!should_delegate_to_strata(
            Path::new("models/MiniCPM5-15B-A2.5B-Q4_K_M.gguf"),
            None
        ));
        assert!(!should_delegate_to_strata(
            Path::new("models/custom-model.gguf"),
            Some(Path::new("/bin/strata-minicpm5"))
        ));

        let mut cfg = BenchConfig::default();
        cfg.json = true;
        let args: Vec<String> = build_strata_bench_args(&cfg, Path::new("/m/Qwen4.gguf"))
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["bench", "run", "--profile", "/m/Qwen4.gguf", "--output", "json"]);
    }
}
