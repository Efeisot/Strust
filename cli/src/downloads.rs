//! Native `strata downloads` subcommand: curated catalog of models, drafters, and harness LoRA
//! adapters, local `models/` + `$STRATA_HUB_DIR` inventory scanning (including PEFT
//! `adapter_config.json` metadata), and resumable SHA-256-verified downloads via `crate::hub`.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde_json::{json, Value};

use crate::hub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Models,
    Drafters,
    Loras,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Models => "models",
            Category::Drafters => "drafters",
            Category::Loras => "loras",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "model" | "models" => Some(Category::Models),
            "drafter" | "drafters" | "draft" => Some(Category::Drafters),
            "lora" | "loras" | "adapter" | "adapters" => Some(Category::Loras),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub category: Category,
    pub repo: &'static str,
    pub family: &'static str,
    pub default_file: Option<&'static str>,
    pub approx_gb: Option<f64>,
    pub harness: Option<&'static str>,
    pub format: &'static str,
    pub notes: &'static str,
}

pub const CATALOG: &[CatalogEntry] = &[
    // --- Models ---
    CatalogEntry {
        id: "minicpm5-q4",
        category: Category::Models,
        repo: "openbmb/MiniCPM5-15B-A2.5B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q4_K_M.gguf"),
        approx_gb: Some(9.12),
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-15B-A2.5B Q4_K_M",
    },
    CatalogEntry {
        id: "minicpm5-q8",
        category: Category::Models,
        repo: "openbmb/MiniCPM5-15B-A2.5B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q8_0.gguf"),
        approx_gb: Some(15.97),
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-15B-A2.5B Q8_0",
    },
    CatalogEntry {
        id: "qwen4-35b",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GGUF",
    },
    CatalogEntry {
        id: "inkling2-mini",
        category: Category::Models,
        repo: "openbmb/Inkling-2-Mini-GGUF",
        family: "inkling2",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GGUF",
    },
    CatalogEntry {
        id: "nemochonk",
        category: Category::Models,
        repo: "mistralai/NemoChonk",
        family: "nemochonk",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "safetensors/strata",
        notes: "Mistral NemoChonk",
    },
    CatalogEntry {
        id: "glimmer",
        category: Category::Models,
        repo: "ISTA-DASLab/Glimmer-GSQ-RCO",
        family: "glimmer",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "gguf/safetensors",
        notes: "Glimmer GSQ-RCO",
    },
    // --- Drafters ---
    CatalogEntry {
        id: "minicpm5-dspark",
        category: Category::Drafters,
        repo: "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF",
        family: "minicpm5",
        default_file: Some("*.gguf"),
        approx_gb: Some(0.86),
        harness: None,
        format: "gguf",
        notes: "DSpark block drafter window 7",
    },
    CatalogEntry {
        id: "minicpm5-1b-draft",
        category: Category::Drafters,
        repo: "openbmb/MiniCPM5-1B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q4_K_M.gguf"),
        approx_gb: None,
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-1B Q4_K_M speculative drafter",
    },
    // --- Harness LoRA Adapters ---
    CatalogEntry {
        id: "qwen4-pi-lora",
        category: Category::Loras,
        repo: "AtomicChat/Qwen4-35B-A3B-Pi-LoRA",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "qwen4-pi-agent-lora",
        category: Category::Loras,
        repo: "jamesarslan/Qwen4-35B-A3B-Pi-Agent-LoRA",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "qwen4-pi-merged",
        category: Category::Loras,
        repo: "harness-hub/Qwen4-35B-A3B-pi-adapted-GGUF",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "GGUF + LoRA (pi harness)",
    },
    CatalogEntry {
        id: "qwen4-opencode",
        category: Category::Loras,
        repo: "AtomicChat/Qwen4-35B-A3B-OpenCode-GGUF",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("opencode"),
        format: "gguf+lora",
        notes: "OpenCode harness adapter",
    },
    CatalogEntry {
        id: "inkling2-hermes-lora",
        category: Category::Loras,
        repo: "AtomicChat/Inkling-2-Mini-Hermes-Agent-LoRA",
        family: "inkling2",
        default_file: None,
        approx_gb: None,
        harness: Some("hermes"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "inkling2-pi-merged",
        category: Category::Loras,
        repo: "harness-hub/Inkling-2-Mini-pi-adapted-GGUF",
        family: "inkling2",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "Pi harness adapted GGUF",
    },
    CatalogEntry {
        id: "qwen38-pi",
        category: Category::Loras,
        repo: "harness-hub/Qwen3.8-27B-pi-adapted-GGUF",
        family: "qwen38",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "Qwen3.8-27B pi harness adapted GGUF",
    },
    CatalogEntry {
        id: "qwen38-hermes",
        category: Category::Loras,
        repo: "netprojects/Qwen3.8-27B-hermes-adapted-GGUF",
        family: "qwen38",
        default_file: None,
        approx_gb: None,
        harness: Some("hermes"),
        format: "gguf+lora",
        notes: "Qwen3.8-27B hermes harness adapted GGUF",
    },
];

pub fn find_catalog_entry(id: &str) -> Option<&'static CatalogEntry> {
    let needle = id.trim();
    CATALOG.iter().find(|e| e.id.eq_ignore_ascii_case(needle))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalItem {
    pub name: String,
    pub category: Category,
    pub format: String,
    pub path: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora_alpha: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_modules: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_model_name_or_path: Option<String>,
}

#[derive(Debug, Default)]
struct AdapterMeta {
    r: Option<u64>,
    lora_alpha: Option<f64>,
    target_modules: Option<Vec<String>>,
    base_model_name_or_path: Option<String>,
}

fn parse_adapter_config(path: &Path) -> Option<AdapterMeta> {
    let text = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let obj = val.as_object()?;
    let r = obj.get("r").and_then(|v| v.as_u64());
    let lora_alpha = obj.get("lora_alpha").and_then(|v| v.as_f64());
    let target_modules = obj.get("target_modules").and_then(|v| match v {
        Value::Array(arr) => {
            let items: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str().map(ToString::to_string))
                .collect();
            Some(items)
        }
        Value::String(s) => Some(vec![s.clone()]),
        _ => None,
    });
    let base_model_name_or_path = obj
        .get("base_model_name_or_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some(AdapterMeta {
        r,
        lora_alpha,
        target_modules,
        base_model_name_or_path,
    })
}

fn infer_family_from_text(text: &str) -> Option<String> {
    let low = text.to_ascii_lowercase();
    if low.contains("minicpm5") || low.contains("mc5") {
        Some("minicpm5".to_string())
    } else if low.contains("qwen4") {
        Some("qwen4".to_string())
    } else if low.contains("qwen3.8") || low.contains("qwen38") {
        Some("qwen38".to_string())
    } else if low.contains("inkling2") || low.contains("inkling-2") {
        Some("inkling2".to_string())
    } else if low.contains("nemochonk") {
        Some("nemochonk".to_string())
    } else if low.contains("glimmer") {
        Some("glimmer".to_string())
    } else {
        None
    }
}

fn classify_gguf(path: &Path) -> (Category, &'static str) {
    let name_low = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let full_low = path.to_string_lossy().to_ascii_lowercase();
    if name_low.contains("lora")
        || (name_low == "adapter.gguf")
        || full_low.contains("/loras/")
        || full_low.contains("\\loras\\")
    {
        return (Category::Loras, "gguf-lora");
    }
    if name_low.contains("dspark")
        || name_low.contains("draft")
        || name_low.contains("dflash")
        || name_low.contains("-mtp")
    {
        return (Category::Drafters, "gguf");
    }
    (Category::Models, "gguf")
}

fn dir_weights_bytes(dir: &Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    sum += meta.len();
                }
            }
        }
    }
    sum
}

fn scan_dir(dir: &Path, depth: usize, seen_dirs: &mut HashSet<PathBuf>, out: &mut Vec<LocalItem>) {
    if depth > 6 || !dir.is_dir() {
        return;
    }
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !seen_dirs.insert(canonical) {
        return;
    }

    let cfg_path = dir.join("adapter_config.json");
    let st_path = dir.join("adapter_model.safetensors");
    let bin_path = dir.join("adapter_model.bin");
    if cfg_path.is_file() && (st_path.is_file() || bin_path.is_file()) {
        let meta = parse_adapter_config(&cfg_path).unwrap_or_default();
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("adapter")
            .to_string();
        let path_str = dir.display().to_string();
        let family = meta
            .base_model_name_or_path
            .as_deref()
            .and_then(infer_family_from_text)
            .or_else(|| infer_family_from_text(&path_str));
        out.push(LocalItem {
            name,
            category: Category::Loras,
            format: "peft".to_string(),
            path: path_str,
            bytes: dir_weights_bytes(dir),
            family,
            r: meta.r,
            lora_alpha: meta.lora_alpha,
            target_modules: meta.target_modules,
            base_model_name_or_path: meta.base_model_name_or_path,
        });
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if path.is_file() {
            let ext_is_gguf = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false);
            if ext_is_gguf {
                let (category, format) = classify_gguf(&path);
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                let path_str = path.display().to_string();
                let meta = if category == Category::Loras && cfg_path.is_file() {
                    parse_adapter_config(&cfg_path)
                } else {
                    None
                };
                let family = meta
                    .as_ref()
                    .and_then(|m| m.base_model_name_or_path.as_deref())
                    .and_then(infer_family_from_text)
                    .or_else(|| infer_family_from_text(&path_str));
                out.push(LocalItem {
                    name: name_str.into_owned(),
                    category,
                    format: format.to_string(),
                    path: path_str,
                    bytes,
                    family,
                    r: meta.as_ref().and_then(|m| m.r),
                    lora_alpha: meta.as_ref().and_then(|m| m.lora_alpha),
                    target_modules: meta.as_ref().and_then(|m| m.target_modules.clone()),
                    base_model_name_or_path: meta
                        .and_then(|m| m.base_model_name_or_path),
                });
            }
        }
    }
    subdirs.sort();
    for sub in subdirs {
        scan_dir(&sub, depth + 1, seen_dirs, out);
    }
}

pub fn default_local_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("models")];
    if let Some(hub_dir) = env::var_os("STRATA_HUB_DIR") {
        let p = PathBuf::from(hub_dir);
        if !p.as_os_str().is_empty() {
            roots.push(p);
        }
    }
    roots
}

pub fn scan_local_roots(roots: &[PathBuf]) -> Vec<LocalItem> {
    let mut seen_dirs = HashSet::new();
    let mut items = Vec::new();
    for root in roots {
        if root.is_dir() {
            scan_dir(root, 0, &mut seen_dirs, &mut items);
        }
    }
    items.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.path.cmp(&b.path)));
    items
}

#[derive(Debug, PartialEq, Eq)]
pub struct GetPlan {
    pub repo: String,
    pub default_file: Option<String>,
    pub dest: PathBuf,
    pub category: Option<Category>,
}

pub fn resolve_get_plan(
    id_or_repo: &str,
    explicit_dest: Option<&Path>,
    has_explicit_files: bool,
) -> Result<GetPlan, String> {
    if let Some(entry) = find_catalog_entry(id_or_repo) {
        let dest = match explicit_dest {
            Some(d) => d.to_path_buf(),
            None => match entry.category {
                Category::Loras => PathBuf::from("models").join("loras").join(entry.id),
                Category::Models | Category::Drafters => PathBuf::from("models").join(entry.id),
            },
        };
        let default_file = if !has_explicit_files {
            entry.default_file.map(ToString::to_string)
        } else {
            None
        };
        return Ok(GetPlan {
            repo: entry.repo.to_string(),
            default_file,
            dest,
            category: Some(entry.category),
        });
    }

    let trimmed = id_or_repo.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(format!(
            "unknown catalog id '{id_or_repo}'; pass a catalog id (see `strata downloads list`) or a Hugging Face repo 'owner/repo'"
        ));
    }
    let repo_name = parts[1];
    let dest = match explicit_dest {
        Some(d) => d.to_path_buf(),
        None => PathBuf::from("models").join(repo_name),
    };
    Ok(GetPlan {
        repo: trimmed.to_string(),
        default_file: None,
        dest,
        category: None,
    })
}

fn filter_catalog(category: Option<Category>, family: Option<&str>) -> Vec<&'static CatalogEntry> {
    let fam_needle = family.map(|f| f.trim().to_ascii_lowercase());
    CATALOG
        .iter()
        .filter(|e| category.map_or(true, |c| e.category == c))
        .filter(|e| {
            fam_needle
                .as_deref()
                .map_or(true, |f| e.family.eq_ignore_ascii_case(f))
        })
        .collect()
}

fn filter_local(
    items: Vec<LocalItem>,
    category: Option<Category>,
    family: Option<&str>,
) -> Vec<LocalItem> {
    let fam_needle = family.map(|f| f.trim().to_ascii_lowercase());
    items
        .into_iter()
        .filter(|item| category.map_or(true, |c| item.category == c))
        .filter(|item| {
            fam_needle.as_deref().map_or(true, |f| {
                item.family
                    .as_deref()
                    .map(|ifam| ifam.eq_ignore_ascii_case(f))
                    .unwrap_or(false)
            })
        })
        .collect()
}

fn take_val(args: &[OsString], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .and_then(|s| s.to_str())
        .map(ToString::to_string)
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn run_list(args: &[OsString], force_loras: bool) -> Result<ExitCode, String> {
    let mut category: Option<Category> = if force_loras {
        Some(Category::Loras)
    } else {
        None
    };
    let mut family: Option<String> = None;
    let mut local_only = false;
    let mut json_flag = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].to_str().ok_or("non-UTF-8 argument")?;
        match arg {
            "-h" | "--help" => {
                println!("{}", list_help(force_loras));
                return Ok(ExitCode::SUCCESS);
            }
            "--category" if !force_loras => {
                let v = take_val(args, &mut i, "--category")?;
                if v.eq_ignore_ascii_case("all") {
                    category = None;
                } else {
                    category = Some(Category::parse(&v).ok_or_else(|| {
                        format!("invalid --category '{v}' (expected models|drafters|loras|all)")
                    })?);
                }
            }
            "--family" => family = Some(take_val(args, &mut i, "--family")?),
            "--local" => local_only = true,
            "--json" => json_flag = true,
            "--output" => {
                let v = take_val(args, &mut i, "--output")?;
                match v.as_str() {
                    "json" => json_flag = true,
                    "human" => {}
                    _ => return Err(format!("invalid --output '{v}' (expected human or json)")),
                }
            }
            "--quiet" => {}
            other => {
                let cmd = if force_loras { "loras" } else { "list" };
                return Err(format!("unknown option for `strata downloads {cmd}`: {other}"));
            }
        }
        i += 1;
    }

    let catalog = if local_only {
        Vec::new()
    } else {
        filter_catalog(category, family.as_deref())
    };
    let local = filter_local(
        scan_local_roots(&default_local_roots()),
        category,
        family.as_deref(),
    );

    if json_flag {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "category": category.map_or("all", Category::as_str),
            "family": family,
            "local_only": local_only,
            "catalog": catalog,
            "local": local,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_default()
        );
        return Ok(ExitCode::SUCCESS);
    }

    if !local_only {
        if catalog.is_empty() {
            println!("No catalog entries matched.");
        } else {
            println!(
                "{:<22} {:<9} {:<10} {:<44} {:<10} {}",
                "ID", "CATEGORY", "FAMILY", "REPOSITORY", "SIZE/FMT", "NOTES"
            );
            println!("{}", "-".repeat(118));
            for e in &catalog {
                let size_fmt = match e.approx_gb {
                    Some(gb) => format!("{gb:.2} GB"),
                    None => e.format.to_string(),
                };
                let notes = match e.harness {
                    Some(h) => format!("[{h}] {}", e.notes),
                    None => e.notes.to_string(),
                };
                println!(
                    "{:<22} {:<9} {:<10} {:<44} {:<10} {}",
                    e.id,
                    e.category.as_str(),
                    e.family,
                    e.repo,
                    size_fmt,
                    notes
                );
            }
        }
    }

    if local_only || !local.is_empty() {
        if !local_only {
            println!();
        }
        println!("Local installed (models/ and $STRATA_HUB_DIR):");
        if local.is_empty() {
            println!("  (none found)");
        } else {
            for item in &local {
                let gb = item.bytes as f64 / 1e9;
                print!(
                    "  {:<9} {:<36} {:<10} {:>6.2} GB  {}",
                    item.category.as_str(),
                    item.name,
                    item.format,
                    gb,
                    item.path
                );
                if item.r.is_some()
                    || item.lora_alpha.is_some()
                    || item.target_modules.is_some()
                    || item.base_model_name_or_path.is_some()
                {
                    let mut parts = Vec::new();
                    if let Some(r) = item.r {
                        parts.push(format!("r={r}"));
                    }
                    if let Some(a) = item.lora_alpha {
                        parts.push(format!("lora_alpha={a}"));
                    }
                    if let Some(ref mods) = item.target_modules {
                        parts.push(format!("target_modules=[{}]", mods.join(",")));
                    }
                    if let Some(ref base) = item.base_model_name_or_path {
                        parts.push(format!("base={base}"));
                    }
                    print!("  ({})", parts.join(", "));
                }
                println!();
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn run_get(args: &[OsString]) -> Result<ExitCode, String> {
    let mut target: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut dest: Option<PathBuf> = None;
    let mut revision: Option<String> = None;
    let mut merged = false;
    let mut dry_run = false;
    let mut json_flag = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].to_str().ok_or("non-UTF-8 argument")?;
        match arg {
            "-h" | "--help" => {
                println!("{}", get_help());
                return Ok(ExitCode::SUCCESS);
            }
            "--file" => files.push(take_val(args, &mut i, "--file")?),
            "--dest" | "--output-dir" => {
                dest = Some(PathBuf::from(take_val(args, &mut i, "--dest")?))
            }
            "--revision" => revision = Some(take_val(args, &mut i, "--revision")?),
            "--merged" => merged = true,
            "--dry-run" => dry_run = true,
            "--json" => json_flag = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option for `strata downloads get`: {other}"))
            }
            other => {
                if target.is_some() {
                    return Err("`strata downloads get` accepts one id or owner/repo".to_string());
                }
                target = Some(other.to_string());
            }
        }
        i += 1;
    }

    let id_or_repo = target.ok_or_else(|| {
        "missing id or repository; try `strata downloads get minicpm5-dspark --dry-run`".to_string()
    })?;
    let plan = resolve_get_plan(&id_or_repo, dest.as_deref(), !files.is_empty())?;
    let hub_args = build_hub_download_args(&plan, &files, revision.as_deref(), merged, dry_run, json_flag);
    Ok(hub::run(&hub_args))
}

pub fn build_hub_download_args(
    plan: &GetPlan,
    explicit_files: &[String],
    revision: Option<&str>,
    merged: bool,
    dry_run: bool,
    json_flag: bool,
) -> Vec<OsString> {
    let mut out = vec![OsString::from("download"), OsString::from(&plan.repo)];
    if explicit_files.is_empty() {
        if let Some(ref pat) = plan.default_file {
            out.push(OsString::from("--file"));
            out.push(OsString::from(pat));
        }
    } else {
        for pat in explicit_files {
            out.push(OsString::from("--file"));
            out.push(OsString::from(pat));
        }
    }
    out.push(OsString::from("--dest"));
    out.push(plan.dest.as_os_str().to_os_string());
    if let Some(rev) = revision {
        out.push(OsString::from("--revision"));
        out.push(OsString::from(rev));
    }
    if merged {
        out.push(OsString::from("--merged"));
    }
    if dry_run {
        out.push(OsString::from("--dry-run"));
    }
    if json_flag {
        out.push(OsString::from("--json"));
    }
    out
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let Some(first) = args.first().and_then(|s| s.to_str()) else {
        return Some(match run_list(&[], false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        });
    };

    if first.starts_with('-') {
        if matches!(first, "-h" | "--help") && args.len() == 1 {
            println!("{}", downloads_help());
            return Some(ExitCode::SUCCESS);
        }
        return Some(match run_list(args, false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        });
    }

    let rest = &args[1..];
    match first {
        "help" => {
            println!("{}", downloads_help());
            Some(ExitCode::SUCCESS)
        }
        "list" => Some(match run_list(rest, false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        "loras" => Some(match run_list(rest, true) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        "get" => Some(match run_get(rest) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        // Keep Python's background download queue subcommands working via fallback.
        "add" | "pause" | "resume" | "cancel" | "clear" | "worker" => None,
        other => {
            eprintln!("strata downloads: unknown subcommand '{other}'; try `strata downloads --help`");
            Some(ExitCode::from(2))
        }
    }
}

fn list_help(force_loras: bool) -> String {
    if force_loras {
        "strata downloads loras [--family NAME] [--local] [--json]\n\
         \n\
         Lists curated harness LoRA adapters (catalog) and locally installed PEFT / GGUF LoRA adapters."
            .to_string()
    } else {
        "strata downloads list [--category models|drafters|loras|all] [--family NAME] [--local] [--json]\n\
         \n\
         Lists curated models, drafters, and harness LoRA adapters alongside locally downloaded files\n\
         in models/ and $STRATA_HUB_DIR."
            .to_string()
    }
}

fn get_help() -> String {
    "strata downloads get <id-or-repo> [--file GLOB]... [--dest DIR] [--revision REV] [--merged] [--dry-run] [--json]\n\
     \n\
     Downloads a curated catalog entry (e.g. minicpm5-q4, minicpm5-dspark, qwen4-pi-lora) or any Hugging Face\n\
     repository (owner/repo) via `strata hub download` with resumable SHA-256 verification.\n\
     Defaults --dest to models/<id> (or models/loras/<id> for LoRA adapters)."
        .to_string()
}

fn downloads_help() -> String {
    "strata downloads - curated catalog and local inventory of models, drafters, and harness LoRA adapters\n\
     \n\
     usage:\n\
       strata downloads [list] [--category models|drafters|loras|all] [--family NAME] [--local] [--json]\n\
       strata downloads get <id-or-repo> [--file GLOB]... [--dest DIR] [--merged] [--dry-run] [--json]\n\
       strata downloads loras [--family NAME] [--local] [--json]\n\
     \n\
     examples:\n\
       strata downloads list --json\n\
       strata downloads list --category drafters\n\
       strata downloads loras --family qwen4\n\
       strata downloads get minicpm5-dspark --dry-run\n\
       strata downloads get qwen4-pi-lora --dry-run"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "strata_downloads_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn catalog_contains_all_curated_models_drafters_and_loras() {
        for id in [
            "minicpm5-q4",
            "minicpm5-q8",
            "qwen4-35b",
            "inkling2-mini",
            "nemochonk",
            "glimmer",
            "minicpm5-dspark",
            "minicpm5-1b-draft",
            "qwen4-pi-lora",
            "qwen4-pi-agent-lora",
            "qwen4-pi-merged",
            "qwen4-opencode",
            "inkling2-hermes-lora",
            "inkling2-pi-merged",
            "qwen38-pi",
            "qwen38-hermes",
        ] {
            assert!(
                find_catalog_entry(id).is_some(),
                "missing catalog entry {id}"
            );
        }

        let dspark = find_catalog_entry("minicpm5-dspark").unwrap();
        assert_eq!(dspark.category, Category::Drafters);
        assert_eq!(dspark.repo, "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF");
        assert_eq!(dspark.default_file, Some("*.gguf"));
        assert_eq!(dspark.approx_gb, Some(0.86));
        assert_eq!(dspark.family, "minicpm5");

        let pi_lora = find_catalog_entry("qwen4-pi-lora").unwrap();
        assert_eq!(pi_lora.category, Category::Loras);
        assert_eq!(pi_lora.repo, "AtomicChat/Qwen4-35B-A3B-Pi-LoRA");
        assert_eq!(pi_lora.harness, Some("pi"));
    }

    #[test]
    fn filters_by_category_and_family() {
        let drafters = filter_catalog(Some(Category::Drafters), None);
        assert_eq!(drafters.len(), 2);
        assert!(drafters.iter().all(|e| e.category == Category::Drafters));

        let qwen4_loras = filter_catalog(Some(Category::Loras), Some("QWEN4"));
        assert_eq!(qwen4_loras.len(), 4);
        assert!(qwen4_loras.iter().all(|e| e.family == "qwen4"));

        let qwen38_loras = filter_catalog(Some(Category::Loras), Some("qwen38"));
        assert_eq!(qwen38_loras.len(), 2);
    }

    #[test]
    fn resolves_get_plan_for_catalog_ids_and_raw_repos() {
        let model_plan = resolve_get_plan("minicpm5-q4", None, false).unwrap();
        assert_eq!(model_plan.repo, "openbmb/MiniCPM5-15B-A2.5B-GGUF");
        assert_eq!(model_plan.default_file.as_deref(), Some("*Q4_K_M.gguf"));
        assert_eq!(model_plan.dest, PathBuf::from("models/minicpm5-q4"));

        let lora_plan = resolve_get_plan("qwen4-pi-lora", None, false).unwrap();
        assert_eq!(lora_plan.repo, "AtomicChat/Qwen4-35B-A3B-Pi-LoRA");
        assert_eq!(lora_plan.default_file, None);
        assert_eq!(
            lora_plan.dest,
            PathBuf::from("models/loras/qwen4-pi-lora")
        );

        let dspark_plan = resolve_get_plan("minicpm5-dspark", None, false).unwrap();
        let hub_args = build_hub_download_args(&dspark_plan, &[], None, false, true, true);
        let strs: Vec<String> = hub_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            strs,
            vec![
                "download",
                "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF",
                "--file",
                "*.gguf",
                "--dest",
                "models/minicpm5-dspark",
                "--dry-run",
                "--json"
            ]
        );

        let explicit_file_plan = resolve_get_plan("minicpm5-q4", Some(Path::new("/tmp/x")), true).unwrap();
        assert_eq!(explicit_file_plan.default_file, None);
        assert_eq!(explicit_file_plan.dest, PathBuf::from("/tmp/x"));

        let raw_plan = resolve_get_plan("someorg/Custom-Model-GGUF", None, false).unwrap();
        assert_eq!(raw_plan.repo, "someorg/Custom-Model-GGUF");
        assert_eq!(raw_plan.dest, PathBuf::from("models/Custom-Model-GGUF"));

        assert!(resolve_get_plan("nonexistent-id", None, false).is_err());
    }

    #[test]
    fn scans_local_peft_adapters_and_gguf_loras_and_drafters() {
        let root = temp_dir("scan");
        let peft_dir = root.join("loras").join("qwen4-pi-lora");
        fs::create_dir_all(&peft_dir).unwrap();
        fs::write(
            peft_dir.join("adapter_config.json"),
            r#"{
                "r": 16,
                "lora_alpha": 32,
                "target_modules": ["q_proj", "k_proj", "v_proj", "o_proj"],
                "base_model_name_or_path": "Qwen/Qwen4-35B-A3B"
            }"#,
        )
        .unwrap();
        fs::write(peft_dir.join("adapter_model.safetensors"), b"safetensors-data").unwrap();

        let gguf_dir = root.join("openbmb-minicpm5");
        fs::create_dir_all(&gguf_dir).unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-Q4_K_M.gguf"), b"model").unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-DSpark.gguf"), b"draft").unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-DSpark.gguf.part"), b"partial").unwrap();
        fs::write(gguf_dir.join("custom-pi-lora.gguf"), b"lora").unwrap();

        let items = scan_local_roots(&[root.clone()]);
        assert_eq!(items.len(), 4);

        let peft = items.iter().find(|i| i.format == "peft").unwrap();
        assert_eq!(peft.category, Category::Loras);
        assert_eq!(peft.r, Some(16));
        assert_eq!(peft.lora_alpha, Some(32.0));
        assert_eq!(
            peft.target_modules.as_ref().unwrap(),
            &vec!["q_proj", "k_proj", "v_proj", "o_proj"]
        );
        assert_eq!(
            peft.base_model_name_or_path.as_deref(),
            Some("Qwen/Qwen4-35B-A3B")
        );
        assert_eq!(peft.family.as_deref(), Some("qwen4"));

        let gguf_lora = items.iter().find(|i| i.format == "gguf-lora").unwrap();
        assert_eq!(gguf_lora.category, Category::Loras);
        assert_eq!(gguf_lora.name, "custom-pi-lora.gguf");

        let drafter = items
            .iter()
            .find(|i| i.category == Category::Drafters)
            .unwrap();
        assert_eq!(drafter.name, "MiniCPM5-15B-A2.5B-DSpark.gguf");

        let model = items.iter().find(|i| i.category == Category::Models).unwrap();
        assert_eq!(model.name, "MiniCPM5-15B-A2.5B-Q4_K_M.gguf");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_and_loras_commands_run_and_reject_bad_options() {
        let os = |s: &[&str]| s.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            run(&os(&["list", "--category", "drafters", "--json"])),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(
            run(&os(&["loras", "--family", "qwen4", "--json"])),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(
            run(&os(&["list", "--category", "bogus"])),
            Some(ExitCode::from(2))
        );
        assert_eq!(run(&os(&["unknown-sub"])), Some(ExitCode::from(2)));
        assert_eq!(run(&os(&["add"])), None);
    }
}
