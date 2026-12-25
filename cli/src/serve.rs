//! `strata serve`: launch `strata-minicpm5` for MiniCPM5 models or delegate
//! non-MiniCPM5 model families to the installed Strata runtime (`strata launch`).

use std::env;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::extra_cmds;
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
    pub gpu: Option<String>,
    pub gpu_usage_limit: Option<u8>,
    pub kv: Option<String>,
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

fn read_le_u32<R: Read>(r: &mut R) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_le_u64<R: Read>(r: &mut R) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn read_gguf_len<R: Read>(r: &mut R, version: u32) -> Option<u64> {
    if version == 1 {
        read_le_u32(r).map(u64::from)
    } else {
        read_le_u64(r)
    }
}

fn gguf_scalar_size(vtype: u32) -> Option<u64> {
    match vtype {
        0 | 1 | 7 => Some(1),  // uint8, int8, bool
        2 | 3 => Some(2),      // uint16, int16
        4 | 5 | 6 => Some(4),  // uint32, int32, float32
        10 | 11 | 12 => Some(8), // uint64, int64, float64
        _ => None,
    }
}

/// Read `general.architecture` from a GGUF file's metadata KV section, if present.
pub fn read_gguf_architecture(path: &Path) -> Option<String> {
    let header = extra_cmds::read_gguf_header(path).ok()?;
    if header.kv_count == 0 {
        return None;
    }
    let header_len = if header.version == 1 { 16u64 } else { 24u64 };
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(header_len)).ok()?;
    let mut reader = BufReader::new(file);

    const MAX_KVS: u64 = 128;
    const MAX_KEY_LEN: u64 = 4096;
    const MAX_ARCH_LEN: u64 = 256;
    const MAX_SKIP_LEN: u64 = 64 * 1024 * 1024;

    for _ in 0..header.kv_count.min(MAX_KVS) {
        let key_len = read_gguf_len(&mut reader, header.version)?;
        if key_len > MAX_KEY_LEN {
            return None;
        }
        let mut key_buf = vec![0u8; key_len as usize];
        reader.read_exact(&mut key_buf).ok()?;
        let key = std::str::from_utf8(&key_buf).ok()?;

        let vtype = read_le_u32(&mut reader)?;
        if let Some(sz) = gguf_scalar_size(vtype) {
            reader.seek(SeekFrom::Current(sz as i64)).ok()?;
            continue;
        }
        match vtype {
            8 => {
                // STRING
                let val_len = read_gguf_len(&mut reader, header.version)?;
                if key == "general.architecture" {
                    if val_len > MAX_ARCH_LEN {
                        return None;
                    }
                    let mut val_buf = vec![0u8; val_len as usize];
                    reader.read_exact(&mut val_buf).ok()?;
                    return Some(String::from_utf8_lossy(&val_buf).into_owned());
                }
                if val_len > MAX_SKIP_LEN {
                    return None;
                }
                reader.seek(SeekFrom::Current(val_len as i64)).ok()?;
            }
            9 => {
                // ARRAY
                let elem_type = read_le_u32(&mut reader)?;
                let count = read_gguf_len(&mut reader, header.version)?;
                if let Some(sz) = gguf_scalar_size(elem_type) {
                    let total = count.checked_mul(sz)?;
                    if total > MAX_SKIP_LEN {
                        return None;
                    }
                    reader.seek(SeekFrom::Current(total as i64)).ok()?;
                } else if elem_type == 8 {
                    let mut skipped = 0u64;
                    for _ in 0..count {
                        let slen = read_gguf_len(&mut reader, header.version)?;
                        skipped = skipped.checked_add(slen)?;
                        if skipped > MAX_SKIP_LEN {
                            return None;
                        }
                        reader.seek(SeekFrom::Current(slen as i64)).ok()?;
                    }
                } else {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}

/// Return `true` if `model` is a MiniCPM5 model (checks GGUF `general.architecture`
/// when `model` is an existing `.gguf` file, otherwise falls back to path/filename matching).
pub fn is_minicpm5_model(model: &Path) -> bool {
    let is_gguf = model
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("gguf"))
        .unwrap_or(false);
    if is_gguf && model.is_file() {
        if let Some(arch) = read_gguf_architecture(model) {
            return arch.eq_ignore_ascii_case("minicpm5_moe")
                || arch.to_ascii_lowercase().contains("minicpm5");
        }
    }
    model
        .to_string_lossy()
        .to_ascii_lowercase()
        .contains("minicpm5")
}

pub(crate) fn is_minicpm5_engine_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase().contains("strata-minicpm5"))
        .unwrap_or(false)
}

fn is_self_executable(path: &Path) -> bool {
    let Ok(self_exe) = env::current_exe() else {
        return false;
    };
    let Ok(self_canon) = std::fs::canonicalize(&self_exe) else {
        return false;
    };
    match std::fs::canonicalize(path) {
        Ok(cand_canon) => cand_canon == self_canon,
        Err(_) => false,
    }
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Resolve the installed Strata runtime binary for non-MiniCPM5 model families.
///
/// Lookup order:
/// 1. Explicit `--engine` path if provided
/// 2. `$STRATA_RUNTIME_BIN` if set
/// 3. `~/.local/bin/strata` (canonicalized, guarding against invoking `current_exe()`)
/// 4. `~/.local/share/strata/terminal/current/bin/strata`
pub fn resolve_strata_runtime(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if p.is_file() && !is_self_executable(p) {
            return Some(p.to_path_buf());
        }
        return None;
    }
    if let Some(env_p) = env::var_os("STRATA_RUNTIME_BIN") {
        let p = PathBuf::from(env_p);
        if p.is_file() && !is_self_executable(&p) {
            return Some(std::fs::canonicalize(&p).unwrap_or(p));
        }
    }
    if let Some(home) = home_dir() {
        let local_bin = home.join(".local").join("bin").join("strata");
        if local_bin.is_file() {
            let resolved = std::fs::canonicalize(&local_bin).unwrap_or(local_bin);
            if !is_self_executable(&resolved) {
                return Some(resolved);
            }
        }
        let terminal_bin = home
            .join(".local")
            .join("share")
            .join("strata")
            .join("terminal")
            .join("current")
            .join("bin")
            .join("strata");
        if terminal_bin.is_file() {
            let resolved = std::fs::canonicalize(&terminal_bin).unwrap_or(terminal_bin);
            if !is_self_executable(&resolved) {
                return Some(resolved);
            }
        }
    }
    None
}

pub(crate) fn normalize_gpu_list(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("--gpu requires a non-empty comma-separated list of GPU indices (e.g. 0 or 0,1)".to_string());
    }
    let mut parts = Vec::new();
    for item in trimmed.split(',') {
        let tok = item.trim();
        if tok.is_empty() {
            continue;
        }
        let idx: u32 = tok
            .parse()
            .map_err(|_| format!("invalid --gpu index '{tok}' (expected non-negative integer like 0 or 0,1)"))?;
        parts.push(idx.to_string());
    }
    if parts.is_empty() {
        return Err("--gpu requires at least one GPU index (e.g. 0 or 0,1)".to_string());
    }
    Ok(parts.join(","))
}

pub(crate) fn apply_gpu_env(cmd: &mut Command, gpu_list: Option<&str>) {
    if let Some(gpus) = gpu_list.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.env("HIP_VISIBLE_DEVICES", gpus);
        cmd.env("ROCR_VISIBLE_DEVICES", gpus);
        cmd.env("CUDA_VISIBLE_DEVICES", gpus);
    }
}

pub(crate) fn format_gpu_env_prefix(gpu_list: Option<&str>) -> String {
    match gpu_list.map(str::trim).filter(|s| !s.is_empty()) {
        Some(gpus) => format!(
            "env HIP_VISIBLE_DEVICES={gpus} ROCR_VISIBLE_DEVICES={gpus} CUDA_VISIBLE_DEVICES={gpus} "
        ),
        None => String::new(),
    }
}

/// Detect a mixed-quant sharded GGUF inside a Strata `<data_dir>/models/<family_dir>/`
/// layout (e.g. `Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf` paired with a
/// differently-named `-00002-of-00002.gguf` PLE shard). Upstream `strata launch` rejects
/// `--model-path <shard1>` when shard 2 has a different prefix, but accepts
/// `--family <family_dir> --model <quant> --data-dir <data_dir>`.
fn resolve_strata_mixed_shard(model: &Path) -> Option<(String, String, PathBuf)> {
    let fname = model.file_name()?.to_str()?;
    let lower = fname.to_ascii_lowercase();
    if !lower.ends_with(".gguf") {
        return None;
    }
    let stem = &fname[..fname.len() - 5];
    // Look for `-00001-of-0000N` suffix.
    if stem.len() <= 15 {
        return None;
    }
    let suffix = &stem[stem.len() - 15..];
    let sb = suffix.as_bytes();
    if !(sb[0] == b'-'
        && sb[1..6] == *b"00001"
        && sb[6..10].eq_ignore_ascii_case(b"-of-")
        && sb[10..15].iter().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let prefix = &stem[..stem.len() - 15];
    let parent = model.parent()?;
    // If the matching `-00002-of-0000N.gguf` exists, `--model-path` works directly.
    let sibling2 = parent.join(format!("{prefix}-00002-of-{}.gguf", &suffix[10..15]));
    if sibling2.is_file() {
        return None;
    }
    let family_dir = parent.file_name()?.to_str()?;
    let models_dir = parent.parent()?;
    if !models_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("models"))
    {
        return None;
    }
    let data_dir = models_dir.parent()?.to_path_buf();
    let fl = family_dir.to_ascii_lowercase();
    let known_family = matches!(
        fl.as_str(),
        "qwen4-35b-a3b"
            | "qwen"
            | "inkling-2-mini"
            | "ling-3.2-air"
            | "nemochonk"
            | "glimmer"
            | "deepseek41"
            | "hy4-flash"
            | "hy41-flash"
            | "hy_v4_flash"
    );
    if !known_family {
        return None;
    }
    // Strip leading `<family_dir>-` (case-insensitive) from `prefix` to get the quant name.
    let quant = if prefix.len() > family_dir.len() + 1
        && prefix[..family_dir.len()].eq_ignore_ascii_case(family_dir)
        && prefix.as_bytes()[family_dir.len()] == b'-'
    {
        prefix[family_dir.len() + 1..].to_string()
    } else {
        prefix.to_string()
    };
    Some((family_dir.to_string(), quant, data_dir))
}

pub fn build_strata_launch_args(cfg: &ServeConfig) -> Vec<OsString> {
    let mut out = Vec::new();
    out.push(OsString::from("launch"));
    if let Some((family, quant, data_dir)) = resolve_strata_mixed_shard(&cfg.model) {
        out.push(OsString::from("--family"));
        out.push(OsString::from(family));
        out.push(OsString::from("--model"));
        out.push(OsString::from(quant));
        out.push(OsString::from("--data-dir"));
        out.push(data_dir.into_os_string());
    } else {
        out.push(OsString::from("--model-path"));
        out.push(cfg.model.as_os_str().to_os_string());
    }
    if cfg.show_plan {
        out.push(OsString::from("--plan"));
    } else {
        match cfg.host.as_str() {
            "0.0.0.0" | "::" => {
                out.push(OsString::from("--access"));
                out.push(OsString::from("lan"));
            }
            "127.0.0.1" | "localhost" | "::1" => {
                out.push(OsString::from("--access"));
                out.push(OsString::from("local"));
            }
            other => {
                out.push(OsString::from("--listen"));
                out.push(OsString::from(other));
            }
        }
        out.push(OsString::from("--port"));
        out.push(OsString::from(cfg.port.to_string()));
    }
    if let Some(ctx) = cfg.ctx {
        out.push(OsString::from("--context"));
        out.push(OsString::from(ctx.to_string()));
    }
    if let Some(ref kv) = cfg.kv {
        if !kv.trim().is_empty() {
            out.push(OsString::from("--kv"));
            out.push(OsString::from(kv.trim()));
        }
    }
    if let Some(ref gpu) = cfg.gpu {
        if !gpu.trim().is_empty() {
            out.push(OsString::from("--gpu"));
            out.push(OsString::from(gpu.trim()));
        }
    }
    if let Some(ref key) = cfg.api_key {
        out.push(OsString::from("--api-key"));
        out.push(OsString::from(key));
    } else {
        out.push(OsString::from("--no-api-key"));
    }
    if let Some(v) = cfg.vram_reserve_mib {
        out.push(OsString::from("--vram-reserve-mib"));
        out.push(OsString::from(v.to_string()));
    }
    if let Some(stem) = cfg.model.file_stem().and_then(|s| s.to_str()) {
        let slug: String = stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-');
        if !slug.is_empty() {
            out.push(OsString::from("--save-preset"));
            out.push(OsString::from(slug));
        }
    }
    out.push(OsString::from("--no-tui"));
    out.push(OsString::from("--yes"));
    out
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
    let mut gpu: Option<String> = None;
    let mut gpu_usage_limit: Option<u8> = None;
    let mut kv: Option<String> = None;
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
                     \x20      [--vram-mib N] [--vram-reserve-mib N] [--gpu LIST] [--gpu-usage-limit 1..100] [--kv FORMAT]\n\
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
            "--gpu" => {
                let v = next(&mut i, "--gpu")?;
                gpu = Some(normalize_gpu_list(v)?);
            }
            "--kv" => {
                let v = next(&mut i, "--kv")?.trim();
                if v.is_empty() {
                    return Err("--kv requires a non-empty format".to_string());
                }
                kv = Some(v.to_string());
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
        gpu,
        gpu_usage_limit,
        kv,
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
    } else {
        out.push(OsString::from("--no-api-key"));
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

    let use_minicpm5 = cfg
        .engine
        .as_deref()
        .is_some_and(is_minicpm5_engine_path)
        || is_minicpm5_model(&cfg.model);

    let engine_args = if use_minicpm5 {
        build_engine_args(&cfg)
    } else {
        build_strata_launch_args(&cfg)
    };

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
        let exe = if use_minicpm5 {
            resolve_engine(cfg.engine.as_deref())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "strata-minicpm5".to_string())
        } else {
            resolve_strata_runtime(cfg.engine.as_deref())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "strata".to_string())
        };
        let joined = engine_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        let env_prefix = format_gpu_env_prefix(cfg.gpu.as_deref());
        println!("{env_prefix}{exe} {joined}");
        return Some(ExitCode::SUCCESS);
    }

    let engine_path = if use_minicpm5 {
        match resolve_engine(cfg.engine.as_deref()) {
            Some(p) => p,
            None => {
                eprintln!(
                    "strata serve: could not locate `strata-minicpm5` (set --engine PATH or $STRATA_MINICPM5_BIN)"
                );
                return Some(ExitCode::from(5));
            }
        }
    } else {
        match resolve_strata_runtime(cfg.engine.as_deref()) {
            Some(p) => p,
            None => {
                eprintln!(
                    "strata serve: `strata-minicpm5` only runs MiniCPM5 models, and no Strata runtime binary was found for '{}'. \
                     Install the Strata engine (`~/.local/bin/strata` or `~/.local/share/strata/terminal/current/bin/strata`), \
                     or pass --engine PATH / set $STRATA_RUNTIME_BIN.",
                    cfg.model.display()
                );
                return Some(ExitCode::from(5));
            }
        }
    };

    let mut cmd = Command::new(engine_path);
    apply_gpu_env(&mut cmd, cfg.gpu.as_deref());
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

    fn write_gguf_with_arch(path: &Path, arch: &str) {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&0u64.to_le_bytes()); // tensor_count
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // STRING
        buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
        buf.extend_from_slice(arch.as_bytes());
        std::fs::write(path, buf).unwrap();
    }

    #[test]
    fn is_minicpm5_model_detects_architecture_and_filename_fallback() {
        let dir = temp_dir("arch_detect");

        // Filename fallback when files do not exist
        assert!(is_minicpm5_model(Path::new("models/MiniCPM5-15B-A2.5B-Q4_K_M.gguf")));
        assert!(!is_minicpm5_model(Path::new(
            "/home/efeisot/strust/Strust/models/nemochonk-gsq-iq3-xxs/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ3_XXS.gguf"
        )));

        // GGUF metadata takes precedence over filename
        let disguised_nemo = dir.join("minicpm5-alias.gguf");
        write_gguf_with_arch(&disguised_nemo, "nemochonk");
        assert_eq!(read_gguf_architecture(&disguised_nemo).as_deref(), Some("nemochonk"));
        assert!(!is_minicpm5_model(&disguised_nemo));

        let disguised_mc5 = dir.join("model.gguf");
        write_gguf_with_arch(&disguised_mc5, "minicpm5_moe");
        assert_eq!(read_gguf_architecture(&disguised_mc5).as_deref(), Some("minicpm5_moe"));
        assert!(is_minicpm5_model(&disguised_mc5));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_strata_launch_args_produces_valid_headless_flags() {
        let cfg = parse_args(&os(&[
            "--model",
            "/models/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ3_XXS.gguf",
            "--host",
            "127.0.0.1",
            "--port",
            "8081",
            "--ctx",
            "32768",
            "--api-key",
            "sk-test",
            "--vram-reserve-mib",
            "1536",
            "--draft",
            "/models/draft.gguf",
        ]))
        .unwrap()
        .unwrap();

        let args: Vec<String> = build_strata_launch_args(&cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();

        assert_eq!(args[0], "launch");
        assert!(args.windows(2).any(|w| w == [
            "--model-path",
            "/models/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ3_XXS.gguf"
        ]));
        assert!(args.windows(2).any(|w| w == ["--access", "local"]));
        assert!(args.windows(2).any(|w| w == ["--port", "8081"]));
        assert!(args.windows(2).any(|w| w == ["--context", "32768"]));
        assert!(args.windows(2).any(|w| w == ["--api-key", "sk-test"]));
        assert!(args.windows(2).any(|w| w == ["--vram-reserve-mib", "1536"]));
        assert!(args.contains(&"--no-tui".to_string()));
        assert!(args.contains(&"--yes".to_string()));
        // Must NOT forward MiniCPM5-only flags (or --draft <path>, since strata launch expects on|off).
        assert!(!args.contains(&"--model".to_string()));
        assert!(!args.contains(&"--host".to_string()));
        assert!(!args.contains(&"--ctx".to_string()));
        assert!(!args.contains(&"--draft".to_string()));

        // --show-plan maps to --plan without --listen/--port
        let plan_cfg = parse_args(&os(&[
            "--model",
            "/models/NemoChonk.gguf",
            "--show-plan",
        ]))
        .unwrap()
        .unwrap();
        let plan_args: Vec<String> = build_strata_launch_args(&plan_cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(plan_args.contains(&"--plan".to_string()));
        assert!(!plan_args.contains(&"--listen".to_string()));
        assert!(!plan_args.contains(&"--port".to_string()));
    }

    #[test]
    fn parses_and_forwards_gpu_and_kv_and_pins_gpu_env() {
        let cfg = parse_args(&os(&[
            "--model",
            "/models/NemoChonk.gguf",
            "--gpu",
            "0",
            "--kv",
            "k8v4",
            "--ctx",
            "262144",
            "--vram-reserve-mib",
            "4000",
        ]))
        .unwrap()
        .unwrap();

        assert_eq!(cfg.gpu.as_deref(), Some("0"));
        assert_eq!(cfg.kv.as_deref(), Some("k8v4"));

        let args: Vec<String> = build_strata_launch_args(&cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--gpu", "0"]));
        assert!(args.windows(2).any(|w| w == ["--kv", "k8v4"]));
        assert!(args.windows(2).any(|w| w == ["--context", "262144"]));
        assert!(args.windows(2).any(|w| w == ["--vram-reserve-mib", "4000"]));

        // MiniCPM5 engine args must not include unknown --gpu/--kv flags.
        let mc5_args: Vec<String> = build_engine_args(&cfg)
            .into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!mc5_args.contains(&"--gpu".to_string()));
        assert!(!mc5_args.contains(&"--kv".to_string()));

        // Multi-GPU normalization and validation.
        let multi = parse_args(&os(&["--model", "m.gguf", "--gpu", "0, 1"]))
            .unwrap()
            .unwrap();
        assert_eq!(multi.gpu.as_deref(), Some("0,1"));
        assert!(parse_args(&os(&["--model", "m.gguf", "--gpu", ""])).is_err());
        assert!(parse_args(&os(&["--model", "m.gguf", "--gpu", "abc"])).is_err());
        assert!(parse_args(&os(&["--model", "m.gguf", "--kv", "   "])).is_err());

        // Env pinning sets HIP, ROCR, and CUDA visible devices.
        let mut cmd = Command::new("true");
        apply_gpu_env(&mut cmd, cfg.gpu.as_deref());
        let envs: std::collections::HashMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect();
        assert_eq!(envs.get("HIP_VISIBLE_DEVICES").map(String::as_str), Some("0"));
        assert_eq!(envs.get("ROCR_VISIBLE_DEVICES").map(String::as_str), Some("0"));
        assert_eq!(envs.get("CUDA_VISIBLE_DEVICES").map(String::as_str), Some("0"));

        assert_eq!(
            format_gpu_env_prefix(Some("0")),
            "env HIP_VISIBLE_DEVICES=0 ROCR_VISIBLE_DEVICES=0 CUDA_VISIBLE_DEVICES=0 "
        );
        assert_eq!(format_gpu_env_prefix(None), "");
    }
}
