//! 1:1 Rust port of Python `strata_cli/launch/catalog.py`, `library.py`, `modelstate.py`,
//! and `mtree.py`, bridged with Strust's `crate::downloads` catalog and local MiniCPM5 /
//! DSpark / PEFT+GGUF LoRA asset discovery.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::downloads::{self, CatalogEntry, Category, LocalItem};
use crate::families;

// Exact fit constants from `catalog.py` (ported from `native-fit.ts`).
pub const DENSE_GB: f64 = 5.0;
pub const SYSTEM_ROOM_GB: f64 = 10.0;
pub const DENSE_EXTRA_GB: f64 = 1.0;
pub const DISK_ROOM_GB: f64 = 8.0;

/// Exact model-family grouping from `catalog.py:MODEL_GROUPS`.
pub const MODEL_GROUPS: &[(&str, &str, &str)] = &[
    ("qwen", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
    ("swift", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
    ("coder", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
    ("unsloth", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
    ("gyro", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
    ("nvfp4", "qwen3.8-flash-next", "Qwen3.8-Flash-Next"),
];

/// Data folder subdirectories scanned by `library.py`.
pub const DATA_ITEMS: &[&str] = &["models", "packs", "mtp"];

/// Intel Arc discrete PCI IDs from `catalog.py:INTEL_ARC`.
pub const INTEL_ARC: &[(&str, &str, f64)] = &[
    ("0x56a1", "Arc A750", 8.0),
    ("0x56a2", "Arc A580", 8.0),
    ("0x56a0", "Arc A770", 8.0),
    ("0x56a5", "Arc A380", 6.0),
    ("0x56a6", "Arc A310", 4.0),
    ("0x5690", "Arc A770M", 16.0),
    ("0xe20b", "Arc B580", 12.0),
    ("0xe20c", "Arc B570", 10.0),
    ("0xe223", "Arc Pro B70", 32.0),
    ("0xe222", "Arc Pro B65", 32.0),
    ("0xe221", "Arc Pro B60", 24.0),
    ("0xe211", "Arc Pro B60", 24.0),
    ("0xe212", "Arc B50", 16.0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FitVerdict {
    Fits,
    Tight,
    Slower,
    Disk,
    No,
}

impl FitVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            FitVerdict::Fits => "fits",
            FitVerdict::Tight => "tight",
            FitVerdict::Slower => "may run slower",
            FitVerdict::Disk => "not enough disk space",
            FitVerdict::No => "too big",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FitEstimate {
    pub memory_gb: f64,
    pub vram_use_gb: f64,
    pub ram_use_gb: f64,
    pub spill_gb: f64,
    pub known: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuCard {
    pub index: usize,
    pub vendor: String,
    pub name: String,
    pub vram_mib: u64,
    pub unified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareSummary {
    pub gpu_name: String,
    pub vendor: String,
    pub vram_mib: u64,
    pub ram_mib: u64,
    pub disk_free_gb: Option<f64>,
    pub unified: bool,
    pub avx2: bool,
    pub gpus: Vec<GpuCard>,
}

impl HardwareSummary {
    pub fn vram_gb(&self) -> f64 {
        self.vram_mib as f64 / 1024.0
    }

    pub fn ram_gb(&self) -> f64 {
        self.ram_mib as f64 / 1024.0
    }

    /// One-line hardware header matching `catalog.py:Computer.line`.
    pub fn one_line(&self) -> String {
        let gpu = if self.gpus.len() > 1 {
            format!("{} x{}", self.gpu_name, self.gpus.len())
        } else {
            self.gpu_name.clone()
        };
        let vram = if self.vram_mib > 0 {
            format!("{:.1} GiB VRAM", self.vram_gb())
        } else {
            "no GPU VRAM".to_string()
        };
        let ram = if self.ram_mib > 0 {
            if self.unified {
                format!("{:.0} GiB unified", self.ram_gb())
            } else {
                format!("{:.0} GiB RAM", self.ram_gb())
            }
        } else {
            "RAM unknown".to_string()
        };
        match self.disk_free_gb {
            Some(free) => format!("{gpu} · {vram} · {ram} · {free:.0} GB free"),
            None => format!("{gpu} · {vram} · {ram}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalAsset {
    pub name: String,
    pub category: Category,
    pub format: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub family: Option<String>,
    pub lora_rank: Option<u64>,
    pub lora_alpha: Option<f64>,
    pub base_model: Option<String>,
}

impl From<LocalItem> for LocalAsset {
    fn from(item: LocalItem) -> Self {
        Self {
            name: item.name,
            category: item.category,
            format: item.format,
            path: PathBuf::from(item.path),
            bytes: item.bytes,
            family: item.family,
            lora_rank: item.r,
            lora_alpha: item.lora_alpha,
            base_model: item.base_model_name_or_path,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LocalAssets {
    pub roots: Vec<PathBuf>,
    pub models: Vec<LocalAsset>,
    pub drafters: Vec<LocalAsset>,
    pub loras: Vec<LocalAsset>,
}

impl LocalAssets {
    pub fn total_bytes(&self) -> u64 {
        self.models
            .iter()
            .chain(&self.drafters)
            .chain(&self.loras)
            .map(|a| a.bytes)
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CuratedEntry {
    pub id: &'static str,
    pub category: Category,
    pub repo: &'static str,
    pub family: &'static str,
    pub family_title: String,
    pub group: String,
    pub group_title: String,
    pub default_file: Option<&'static str>,
    pub approx_gb: Option<f64>,
    pub harness: Option<&'static str>,
    pub format: &'static str,
    pub notes: &'static str,
    pub vision: bool,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MissingPart {
    pub kind: &'static str,
    pub label: &'static str,
    pub gb: f64,
}

/// Port of `modelstate.py:ModelState`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelState {
    pub installed: bool,
    pub own_files: bool,
    pub total_gb: f64,
    pub on_disk_gb: f64,
    pub parts: Vec<MissingPart>,
}

impl ModelState {
    pub fn remaining_gb(&self) -> f64 {
        self.parts.iter().map(|p| p.gb).sum()
    }

    pub fn only_helpers(&self) -> bool {
        !self.parts.is_empty() && self.parts.iter().all(|p| p.kind != "weights")
    }

    pub fn headline(&self) -> String {
        if self.own_files {
            if self.parts.is_empty() {
                return "Your model files are used where they are. No download needed.".to_string();
            }
            return format!(
                "Your model files are used where they are. Missing helpers: {}.",
                self.join_parts()
            );
        }
        if self.installed && self.parts.is_empty() {
            return format!(
                "Already downloaded ({:.1} GB on this computer).",
                self.total_gb
            );
        }
        if self.installed && self.only_helpers() {
            return format!(
                "Already downloaded ({:.1} GB). Missing: {}.",
                self.total_gb,
                self.join_parts()
            );
        }
        if self.on_disk_gb >= 1.0 {
            return format!(
                "{:.1} GB already in folder; {:.1} GB left to download (total {:.1} GB).",
                self.on_disk_gb,
                self.remaining_gb(),
                self.total_gb
            );
        }
        format!("Not downloaded yet: about {:.1} GB to download.", self.remaining_gb())
    }

    fn join_parts(&self) -> String {
        self.parts
            .iter()
            .map(|p| format!("{} ({:.1} GB)", p.label, p.gb))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Tree node kinds from `mtree.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeNodeKind {
    Group,
    Family,
    Model,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelTreeNode {
    pub kind: TreeNodeKind,
    pub key: String,
    pub label: String,
    pub depth: usize,
    pub entry_id: Option<String>,
    pub children: Vec<ModelTreeNode>,
}

/// Port of `catalog.py:family_group`.
pub fn family_group(family: &str, title: &str) -> (String, String) {
    for &(fam, gid, gtitle) in MODEL_GROUPS {
        if fam.eq_ignore_ascii_case(family) {
            return (gid.to_string(), gtitle.to_string());
        }
    }
    (family.to_string(), title.to_string())
}

fn round1(n: f64) -> f64 {
    (n * 10.0).round() / 10.0
}

/// Port of `catalog.py:fit_on` (exact `native-fit.ts` constants).
pub fn fit_on(memory_gb: f64, ram_gb: Option<f64>, vram_gb: Option<f64>) -> FitEstimate {
    let vram = vram_gb.unwrap_or(0.0).max(0.0);
    let Some(ram) = ram_gb.filter(|&r| r > 0.0) else {
        return FitEstimate {
            memory_gb,
            vram_use_gb: 0.0,
            ram_use_gb: 0.0,
            spill_gb: 0.0,
            known: false,
        };
    };
    let experts = (memory_gb - DENSE_EXTRA_GB).max(0.0);
    let on_gpu = experts.min((vram - DENSE_GB).max(0.0)).max(0.0);
    let ram_room = (ram - SYSTEM_ROOM_GB).max(0.0);
    let spill = (experts - on_gpu - ram_room).max(0.0);
    let in_ram = (experts - on_gpu - spill).max(0.0);
    let vram_use = if vram > 0.0 {
        vram.min(DENSE_GB + on_gpu)
    } else {
        0.0
    };
    FitEstimate {
        memory_gb,
        vram_use_gb: round1(vram_use),
        ram_use_gb: round1(in_ram + if vram <= 0.0 { DENSE_EXTRA_GB } else { 0.0 }),
        spill_gb: round1(spill),
        known: true,
    }
}

/// Compute fit verdict considering both memory spill and free disk space.
pub fn verdict_for(
    fit: &FitEstimate,
    disk_free_gb: Option<f64>,
    download_gb: Option<f64>,
    installed: bool,
) -> (FitVerdict, String) {
    if !installed {
        if let (Some(free), Some(dl)) = (disk_free_gb, download_gb) {
            let need = dl + DISK_ROOM_GB;
            if need > free {
                return (
                    FitVerdict::Disk,
                    format!("not enough disk space (need ~{need:.0} GB, {free:.0} GB free)"),
                );
            }
        }
    }
    if !fit.known {
        return (
            FitVerdict::Tight,
            "not checked (memory could not be read)".to_string(),
        );
    }
    if fit.spill_gb > 0.1 {
        (
            FitVerdict::Slower,
            format!("may run slower ({:.1} GB SSD spill)", fit.spill_gb),
        )
    } else {
        (FitVerdict::Fits, "fits".to_string())
    }
}

/// Locate the primary local `models/` directory (matching `launch.rs`).
pub fn find_models_root() -> Option<PathBuf> {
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

fn push_unique_dir(
    roots: &mut Vec<PathBuf>,
    seen_canon: &mut HashSet<PathBuf>,
    cand: PathBuf,
) {
    if !cand.is_dir() {
        return;
    }
    let canon = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
    if seen_canon.insert(canon) {
        roots.push(cand);
    }
}

fn push_data_dir_candidates(cands: &mut Vec<PathBuf>, base: PathBuf) {
    if base.as_os_str().is_empty() {
        return;
    }
    cands.push(base.clone());
    cands.push(base.join("models"));
    cands.push(base.join("packs"));
}

fn extract_data_dirs_from_json(value: &serde_json::Value, out: &mut Vec<PathBuf>) {
    let Some(obj) = value.as_object() else {
        return;
    };
    if let Some(dir) = obj.get("data_dir").and_then(|v| v.as_str()) {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            out.push(PathBuf::from(trimmed));
        }
    }
    if let Some(presets) = obj.get("presets").and_then(|v| v.as_array()) {
        for preset in presets {
            if let Some(dir) = preset.get("data_dir").and_then(|v| v.as_str()) {
                let trimmed = dir.trim();
                if !trimmed.is_empty() {
                    out.push(PathBuf::from(trimmed));
                }
            }
        }
    }
}

fn read_data_dirs_from_json_file(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}'))
    else {
        return;
    };
    extract_data_dirs_from_json(&val, out);
}

pub fn default_model_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen_canon = HashSet::new();

    if let Some(root) = find_models_root() {
        push_unique_dir(&mut roots, &mut seen_canon, root);
    }
    for extra in downloads::default_local_roots() {
        push_unique_dir(&mut roots, &mut seen_canon, extra);
    }

    let mut strata_candidates = Vec::new();
    if let Some(data_dir) = env::var_os("STRATA_DATA_DIR") {
        let p = PathBuf::from(data_dir);
        if !p.as_os_str().is_empty() {
            push_data_dir_candidates(&mut strata_candidates, p);
        }
    }

    let mut json_data_dirs = Vec::new();
    let presets_path = crate::tui_store::presets_path();
    read_data_dirs_from_json_file(&presets_path, &mut json_data_dirs);
    if let Some(home) = env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from) {
        let cfg_dir = home.join(".config").join("strata");
        for cfg_name in ["presets.json", "config.json", "settings.json"] {
            let p = cfg_dir.join(cfg_name);
            if p != presets_path {
                read_data_dirs_from_json_file(&p, &mut json_data_dirs);
            }
        }
        push_data_dir_candidates(&mut strata_candidates, home.join("StrataGit").join("models"));
        strata_candidates.push(home.join(".local").join("share").join("strata").join("models"));
        strata_candidates.push(home.join(".local").join("share").join("strata").join("packs"));
    }
    for d in json_data_dirs {
        push_data_dir_candidates(&mut strata_candidates, d);
    }

    for cand in strata_candidates {
        push_unique_dir(&mut roots, &mut seen_canon, cand);
    }
    roots
}

/// Scan default local roots for models, drafters, and PEFT/GGUF LoRAs.
pub fn scan_local_assets() -> LocalAssets {
    let roots = default_model_roots();
    scan_local_assets_in(&roots)
}

/// Scan explicit roots (reusing `crate::downloads::scan_local_roots` for PEFT metadata & classification).
pub fn scan_local_assets_in(roots: &[PathBuf]) -> LocalAssets {
    let items = downloads::scan_local_roots(roots);
    let mut assets = LocalAssets {
        roots: roots.to_vec(),
        models: Vec::new(),
        drafters: Vec::new(),
        loras: Vec::new(),
    };
    for item in items {
        let asset = LocalAsset::from(item);
        match asset.category {
            Category::Models => assets.models.push(asset),
            Category::Drafters => assets.drafters.push(asset),
            Category::Loras => assets.loras.push(asset),
        }
    }
    assets.models.sort_by(|a, b| a.name.cmp(&b.name));
    assets.drafters.sort_by(|a, b| a.name.cmp(&b.name));
    assets.loras.sort_by(|a, b| a.name.cmp(&b.name));
    assets
}

/// Bridge `crate::downloads::CATALOG` with family titles, group hierarchy, and local install status.
pub fn curated_entries() -> Vec<CuratedEntry> {
    let local = scan_local_assets();
    curated_entries_with_local(&local)
}

pub fn curated_entries_with_local(local: &LocalAssets) -> Vec<CuratedEntry> {
    downloads::CATALOG
        .iter()
        .map(|e| to_curated_entry(e, local))
        .collect()
}

/// Compute fit estimate directly against a `HardwareSummary`.
pub fn fit_on_hardware(memory_gb: f64, hw: &HardwareSummary) -> FitEstimate {
    let ram = (hw.ram_mib > 0).then(|| hw.ram_gb());
    let vram = (hw.vram_mib > 0).then(|| hw.vram_gb());
    fit_on(memory_gb, ram, vram)
}

/// Evaluate a curated catalog entry's memory placement and `FitVerdict` against `HardwareSummary`.
pub fn fit_for_entry(entry: &CuratedEntry, hw: &HardwareSummary) -> (FitEstimate, FitVerdict, String) {
    let Some(gb) = entry.approx_gb else {
        let unknown = FitEstimate {
            memory_gb: 0.0,
            vram_use_gb: 0.0,
            ram_use_gb: 0.0,
            spill_gb: 0.0,
            known: false,
        };
        return (unknown, FitVerdict::Tight, "size unknown (check repo)".to_string());
    };
    let est = fit_on_hardware(gb, hw);
    let (verdict, words) = verdict_for(&est, hw.disk_free_gb, Some(gb), entry.installed);
    (est, verdict, words)
}

/// Canonical top-level tree group `(key, label)` for `build_model_tree`.
pub fn tree_group_for_entry(entry: &CuratedEntry) -> (&'static str, &'static str) {
    match entry.category {
        Category::Drafters => ("drafters", "Drafters"),
        Category::Loras => ("loras", "LoRAs"),
        Category::Models => match entry.family.to_ascii_lowercase().as_str() {
            "minicpm5" => ("minicpm5", "MiniCPM5"),
            "qwen4" => ("qwen4", "Qwen4"),
            "nemochonk" => ("nemochonk", "NemoChonk"),
            "deepseek41" | "dsv41" | "deepseek-v4.1" => ("deepseek-v4.1", "DeepSeek-V4.1"),
            "inkling2" | "inkling" => ("inkling", "Inkling"),
            "glimmer" | "hy4-flash" | "hy4" => ("glimmer", "Glimmer"),
            "ling32" | "ling-3.2-air" => ("ling32", "Ling32"),
            "qwen" | "swift" | "coder" | "unsloth" | "gyro" | "nvfp4" | "qwen38" => {
                ("qwen3.8", "Qwen3.8")
            }
            _ => ("other", "Other"),
        },
    }
}

fn display_family_title(family: &str) -> String {
    if let Some(spec) = families::find_family(family) {
        return spec.title.to_string();
    }
    match family.to_ascii_lowercase().as_str() {
        "inkling2" => "Inkling-2-Mini".to_string(),
        "hy4-flash" => "Tencent Hy4-Flash".to_string(),
        "ling32" => "inclusionAI Ling-3.2-Air".to_string(),
        "qwen" => "Qwen3.8-Flash-Next (GSQ-RCO)".to_string(),
        "swift" => "Swift 1.5 Qwen3.8-Flash-Next".to_string(),
        "coder" => "Qwen3.8-Flash-Next Coder".to_string(),
        "unsloth" => "Qwen3.8-Flash-Next (Unsloth)".to_string(),
        "gyro" => "Qwen3.8-Flash-Next (Gyro)".to_string(),
        "nvfp4" => "Qwen3.8-Flash-Next (NVFP4)".to_string(),
        "qwen38" => "Qwen3.8".to_string(),
        "deepseek41" | "dsv41" | "deepseek-v4.1" => "DeepSeek-V4.1-Flash-1214".to_string(),
        other => other.to_string(),
    }
}

fn to_curated_entry(e: &CatalogEntry, local: &LocalAssets) -> CuratedEntry {
    let spec = families::find_family(e.family);
    let family_title = display_family_title(e.family);
    let (group, group_title) = family_group(e.family, &family_title);
    let vision = spec.is_some_and(|s| s.vision)
        || matches!(e.family, "inkling2" | "hy4-flash" | "ling32");
    let literal_file = e
        .default_file
        .filter(|f| !f.contains('*') && !f.contains('?') && !f.contains('/'))
        .map(|f| f.to_ascii_lowercase());
    let id_low = e.id.to_ascii_lowercase();
    let installed = local
        .models
        .iter()
        .chain(&local.drafters)
        .chain(&local.loras)
        .any(|a| {
            let p = a.path.to_string_lossy().to_ascii_lowercase();
            p.contains(&id_low)
                || literal_file
                    .as_deref()
                    .is_some_and(|fname| p.ends_with(fname))
        });
    CuratedEntry {
        id: e.id,
        category: e.category,
        repo: e.repo,
        family: e.family,
        family_title,
        group,
        group_title,
        default_file: e.default_file,
        approx_gb: e.approx_gb,
        harness: e.harness,
        format: e.format,
        notes: e.notes,
        vision,
        installed,
    }
}

/// Port of `mtree.py:build` for displaying curated catalog entries grouped by canonical Strata
/// family (`MiniCPM5`, `Qwen4`, `NemoChonk`, `Inkling`, `Glimmer`, `Ling32`, `Qwen3.8`,
/// `Drafters`, `LoRAs`).
pub fn build_model_tree(entries: &[CuratedEntry]) -> Vec<ModelTreeNode> {
    let canonical_order = [
        ("minicpm5", "MiniCPM5"),
        ("qwen4", "Qwen4"),
        ("nemochonk", "NemoChonk"),
        ("deepseek-v4.1", "DeepSeek-V4.1"),
        ("inkling", "Inkling"),
        ("glimmer", "Glimmer"),
        ("ling32", "Ling32"),
        ("qwen3.8", "Qwen3.8"),
        ("drafters", "Drafters"),
        ("loras", "LoRAs"),
        ("other", "Other"),
    ];

    let mut groups: BTreeMap<
        String,
        (
            String,
            Vec<String>,
            BTreeMap<String, (String, Vec<&CuratedEntry>)>,
        ),
    > = BTreeMap::new();

    for e in entries {
        let (gkey, gtitle) = tree_group_for_entry(e);
        let g = groups
            .entry(gkey.to_string())
            .or_insert_with(|| (gtitle.to_string(), Vec::new(), BTreeMap::new()));
        if !g.2.contains_key(e.family) {
            g.1.push(e.family.to_string());
        }
        let fam = g
            .2
            .entry(e.family.to_string())
            .or_insert_with(|| (e.family_title.clone(), Vec::new()));
        fam.1.push(e);
    }

    let mut roots = Vec::new();
    for (gkey, _) in canonical_order {
        let Some((gtitle, fam_order, mut fam_map)) = groups.remove(gkey) else {
            continue;
        };
        let total_entries: usize = fam_map.values().map(|(_, rows)| rows.len()).sum();
        if fam_order.len() == 1 && !matches!(gkey, "drafters" | "loras") {
            let fkey = &fam_order[0];
            let (_, rows) = fam_map.remove(fkey).unwrap();
            roots.push(family_node(fkey, &gtitle, rows, 0));
            continue;
        }
        let mut children = Vec::new();
        for fkey in &fam_order {
            if let Some((ftitle, rows)) = fam_map.remove(fkey) {
                children.push(family_node(fkey, &ftitle, rows, 1));
            }
        }
        roots.push(ModelTreeNode {
            kind: TreeNodeKind::Group,
            key: format!("@group:{gkey}"),
            label: format!("{gtitle}  ({total_entries})"),
            depth: 0,
            entry_id: None,
            children,
        });
    }
    roots
}

fn family_node(fkey: &str, ftitle: &str, rows: Vec<&CuratedEntry>, depth: usize) -> ModelTreeNode {
    let children = rows
        .iter()
        .map(|e| ModelTreeNode {
            kind: TreeNodeKind::Model,
            key: e.id.to_string(),
            label: e.notes.to_string(),
            depth: depth + 1,
            entry_id: Some(e.id.to_string()),
            children: Vec::new(),
        })
        .collect();
    ModelTreeNode {
        kind: TreeNodeKind::Family,
        key: format!("@family:{fkey}"),
        label: format!("{ftitle}  ({})", rows.len()),
        depth,
        entry_id: None,
        children,
    }
}

/// Port of `library.py:library_gb`: total GB of `models/`, `packs/`, `mtp/` in a data folder.
pub fn library_gb(folder: &Path) -> f64 {
    let mut total: u64 = 0;
    for item in DATA_ITEMS {
        total += dir_size_bytes(&folder.join(item));
    }
    total as f64 / 1e9
}

fn dir_size_bytes(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            sum += dir_size_bytes(&p);
        } else if let Ok(meta) = entry.metadata() {
            sum += meta.len();
        }
    }
    sum
}

/// Format byte sizes cleanly for TUI rows.
pub fn format_size(bytes: u64) -> String {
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

/// Detect GPU name, vendor, VRAM MiB, RAM MiB, and free disk GB.
pub fn detect_hardware_summary() -> HardwareSummary {
    let mut gpus = detect_rocm_gpus();
    if gpus.is_empty() {
        gpus = detect_nvidia_gpus();
    }
    if gpus.is_empty() {
        gpus = detect_intel_arc_gpus();
    }
    let ram_mib = detect_ram_mib();
    let probe_path = find_models_root()
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let disk_free_gb = detect_disk_free_gb(&probe_path);

    let (gpu_name, vendor, vram_mib, unified) = if let Some(primary) = pick_primary_gpu(&gpus) {
        (
            primary.name.clone(),
            primary.vendor.clone(),
            primary.vram_mib,
            primary.unified,
        )
    } else {
        ("CPU fallback".to_string(), "cpu".to_string(), 0, false)
    };

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let avx2 = std::is_x86_feature_detected!("avx2");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let avx2 = false;

    HardwareSummary {
        gpu_name,
        vendor,
        vram_mib,
        ram_mib,
        disk_free_gb,
        unified,
        avx2,
        gpus,
    }
}

fn pick_primary_gpu(gpus: &[GpuCard]) -> Option<&GpuCard> {
    gpus.iter().max_by_key(|c| c.vram_mib)
}

fn parse_rocm_gpu_index(line: &str) -> Option<usize> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("GPU[")?;
    let (idx_str, _) = rest.split_once(']')?;
    idx_str.trim().parse::<usize>().ok()
}

fn parse_rocm_product_names(text: &str) -> BTreeMap<usize, String> {
    let mut names = BTreeMap::new();
    let mut fallback_idx = 0usize;
    for line in text.lines() {
        if let Some((_, rhs)) = line.split_once("Card Series:") {
            let name = rhs.trim();
            if !name.is_empty() {
                let idx = parse_rocm_gpu_index(line).unwrap_or(fallback_idx);
                names.insert(idx, name.to_string());
                fallback_idx = idx + 1;
            }
        }
    }
    names
}

fn parse_rocm_vram_mib(text: &str) -> BTreeMap<usize, u64> {
    let mut vrams = BTreeMap::new();
    let mut fallback_idx = 0usize;
    for line in text.lines() {
        if let Some((_, rhs)) = line.split_once("VRAM Total Memory (B):") {
            if let Ok(bytes) = rhs.trim().parse::<u64>() {
                let idx = parse_rocm_gpu_index(line).unwrap_or(fallback_idx);
                vrams.insert(idx, bytes / (1024 * 1024));
                fallback_idx = idx + 1;
            }
        }
    }
    vrams
}

fn parse_rocm_pci_buses(text: &str) -> BTreeMap<usize, String> {
    let mut buses = BTreeMap::new();
    let mut fallback_idx = 0usize;
    for line in text.lines() {
        if let Some((_, rhs)) = line.split_once("PCI Bus:") {
            let bus = rhs.trim().to_ascii_lowercase();
            if !bus.is_empty() {
                let idx = parse_rocm_gpu_index(line).unwrap_or(fallback_idx);
                buses.insert(idx, bus);
                fallback_idx = idx + 1;
            }
        }
    }
    buses
}

fn build_rocm_cards(
    product_text: &str,
    mem_text: Option<&str>,
    bus_text: Option<&str>,
    sysfs_by_slot: &BTreeMap<String, u64>,
) -> Vec<GpuCard> {
    let names = parse_rocm_product_names(product_text);
    let mem_vrams = mem_text.map(parse_rocm_vram_mib).unwrap_or_default();
    let buses = bus_text.map(parse_rocm_pci_buses).unwrap_or_default();

    names
        .into_iter()
        .map(|(idx, name)| {
            let vram_mib = mem_vrams
                .get(&idx)
                .copied()
                .filter(|&v| v > 0)
                .or_else(|| {
                    buses
                        .get(&idx)
                        .and_then(|slot| sysfs_by_slot.get(slot).copied())
                })
                .unwrap_or(0);
            GpuCard {
                index: idx,
                vendor: "amd".to_string(),
                name: format!("{name} (ROCm/HIP)"),
                vram_mib,
                unified: false,
            }
        })
        .collect()
}

fn detect_rocm_gpus() -> Vec<GpuCard> {
    let Ok(out) = Command::new("rocm-smi")
        .args(["--showproductname"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mem_text = Command::new("rocm-smi")
        .args(["--showmeminfo", "vram"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let needs_bus_fallback = mem_text
        .as_deref()
        .is_none_or(|t| parse_rocm_vram_mib(t).is_empty());
    let (bus_text, sysfs_by_slot) = if needs_bus_fallback {
        let bt = Command::new("rocm-smi")
            .args(["--showbus"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        (bt, read_sysfs_amd_vram_by_pci_slot())
    } else {
        (None, BTreeMap::new())
    };
    let mut cards = build_rocm_cards(
        &text,
        mem_text.as_deref(),
        bus_text.as_deref(),
        &sysfs_by_slot,
    );
    // If `rocm-smi` gave product names but neither `--showmeminfo` nor `--showbus`
    // matched a PCI slot, fall back to the largest card only when there is a single GPU.
    if cards.len() == 1 && cards[0].vram_mib == 0 {
        let sysfs = if sysfs_by_slot.is_empty() {
            read_sysfs_amd_vram_by_pci_slot()
        } else {
            sysfs_by_slot
        };
        if let Some(&vram) = sysfs.values().max() {
            cards[0].vram_mib = vram;
        }
    }
    cards
}

fn read_sysfs_amd_vram_by_pci_slot() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            n.starts_with("card") && !n.contains('-')
        })
        .collect();
    paths.sort();
    for p in paths {
        let dev = p.join("device");
        let Ok(vendor) = fs::read_to_string(dev.join("vendor")) else {
            continue;
        };
        if !vendor.trim().eq_ignore_ascii_case("0x1002") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(dev.join("mem_info_vram_total")) else {
            continue;
        };
        let Ok(bytes) = raw.trim().parse::<u64>() else {
            continue;
        };
        let Ok(uevent) = fs::read_to_string(dev.join("uevent")) else {
            continue;
        };
        if let Some(slot) = uevent
            .lines()
            .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))
            .map(|s| s.trim().to_ascii_lowercase())
        {
            out.insert(slot, bytes / (1024 * 1024));
        }
    }
    out
}

fn detect_nvidia_gpus() -> Vec<GpuCard> {
    let mut cards = Vec::new();
    let Ok(out) = Command::new("nvidia-smi")
        .args(["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"])
        .output()
    else {
        return cards;
    };
    if !out.status.success() {
        return cards;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, ',');
        let name = parts.next().unwrap_or("").trim();
        let vram_mib = parts
            .next()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if !name.is_empty() {
            cards.push(GpuCard {
                index: idx,
                vendor: "nvidia".to_string(),
                name: format!("{name} (CUDA)"),
                vram_mib,
                unified: false,
            });
        }
    }
    cards
}

fn detect_intel_arc_gpus() -> Vec<GpuCard> {
    let mut cards = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return cards;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            n.starts_with("card") && !n.contains('-')
        })
        .collect();
    paths.sort();
    for p in paths {
        let dev = p.join("device");
        let Ok(vendor) = fs::read_to_string(dev.join("vendor")) else {
            continue;
        };
        if !vendor.trim().eq_ignore_ascii_case("0x8086") {
            continue;
        }
        let Ok(did) = fs::read_to_string(dev.join("device")) else {
            continue;
        };
        let did_low = did.trim().to_ascii_lowercase();
        if let Some(&(_, name, gb)) = INTEL_ARC.iter().find(|(id, _, _)| *id == did_low) {
            cards.push(GpuCard {
                index: cards.len(),
                vendor: "intel".to_string(),
                name: format!("Intel {name}"),
                vram_mib: (gb * 1024.0) as u64,
                unified: false,
            });
        }
    }
    cards
}

pub fn detect_ram_mib() -> u64 {
    if let Ok(meminfo) = fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb_str) = rest.split_whitespace().next() {
                    if let Ok(kb) = kb_str.parse::<u64>() {
                        return kb / 1024;
                    }
                }
            }
        }
    }
    0
}

#[cfg(unix)]
fn detect_disk_free_gb(path: &Path) -> Option<f64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    let avail = (stat.f_bavail as u128) * (stat.f_frsize as u128);
    Some(avail as f64 / 1e9)
}

#[cfg(not(unix))]
fn detect_disk_free_gb(_path: &Path) -> Option<f64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_on_matches_python_native_fit_rules() {
        let f = fit_on(18.0, Some(32.0), Some(16.0));
        assert!(f.known);
        assert_eq!(f.vram_use_gb, 16.0);
        assert_eq!(f.ram_use_gb, 6.0);
        assert_eq!(f.spill_gb, 0.0);

        let (v, _) = verdict_for(&f, Some(100.0), Some(18.0), false);
        assert_eq!(v, FitVerdict::Fits);

        let (vd, _) = verdict_for(&f, Some(10.0), Some(18.0), false);
        assert_eq!(vd, FitVerdict::Disk);
    }

    #[test]
    fn scans_local_models_drafters_and_peft_loras() {
        let root = env::temp_dir().join(format!("strust-tui-cat-test-{}", std::process::id()));
        let peft = root.join("loras").join("qwen4-pi-lora");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&peft).unwrap();
        fs::write(root.join("MiniCPM5-15B-A2.5B-Q4_K_M.gguf"), b"12345678").unwrap();
        fs::write(root.join("MiniCPM5-DSpark.gguf"), b"1234").unwrap();
        fs::write(
            peft.join("adapter_config.json"),
            r#"{"r":16,"lora_alpha":32,"base_model_name_or_path":"Qwen4-35B-A3B"}"#,
        )
        .unwrap();
        fs::write(peft.join("adapter_model.safetensors"), b"abcdef").unwrap();

        let assets = scan_local_assets_in(&[root.clone()]);
        assert_eq!(assets.models.len(), 1);
        assert_eq!(assets.drafters.len(), 1);
        assert_eq!(assets.loras.len(), 1);
        assert_eq!(assets.loras[0].lora_rank, Some(16));
        assert_eq!(assets.loras[0].family.as_deref(), Some("qwen4"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn curated_entries_and_tree_bridge_downloads_catalog() {
        let entries = curated_entries_with_local(&LocalAssets::default());
        assert_eq!(entries.len(), downloads::CATALOG.len());
        for id in [
            "minicpm5-q4",
            "qwen4-compact",
            "nemochonk",
            "nemochonk-gsq-2.75",
            "dsv41-gsq-iq1-s",
            "dsv41-gsq-iq1-m",
            "dsv41-gsq-iq2-xxs",
            "dsv41-vision",
            "dsv41-dspark",
            "inkling2-mini",
            "glimmer",
            "hy4-sq-64",
            "ling32-sq-96",
            "qwen38-q2-0",
            "qwen38-swift-iq3-s",
            "qwen38-coder-iq1-m",
            "qwen38-ud-q4-k-xl",
            "qwen38-gyro-s",
            "qwen38-nvfp4-gptq",
            "minicpm5-dspark",
            "qwen4-mtp",
            "nemochonk-dmtp5",
            "inkling2-dflash2",
            "ling32-mtp",
            "qwen4-pi-lora",
            "inkling2-hermes-lora",
        ] {
            assert!(
                entries.iter().any(|e| e.id == id),
                "missing bridged entry {id}"
            );
        }

        let tree = build_model_tree(&entries);
        let root_labels: Vec<&str> = tree.iter().map(|n| n.label.as_str()).collect();
        for expected in [
            "MiniCPM5",
            "Qwen4",
            "NemoChonk",
            "DeepSeek-V4.1",
            "Inkling",
            "Glimmer",
            "Ling32",
            "Qwen3.8",
            "Drafters",
            "LoRAs",
        ] {
            assert!(
                root_labels.iter().any(|l| l.starts_with(expected)),
                "missing tree root group {expected} in {root_labels:?}"
            );
        }

        fn count_leaves(node: &ModelTreeNode) -> usize {
            if node.kind == TreeNodeKind::Model {
                1
            } else {
                node.children.iter().map(count_leaves).sum()
            }
        }
        let leaf_count: usize = tree.iter().map(count_leaves).sum();
        assert_eq!(leaf_count, entries.len());
    }

    #[test]
    fn fit_for_entry_evaluates_against_hardware_summary() {
        let entries = curated_entries_with_local(&LocalAssets::default());
        let small_hw = HardwareSummary {
            gpu_name: "Test 12GB".to_string(),
            vendor: "nvidia".to_string(),
            vram_mib: 12 * 1024,
            ram_mib: 32 * 1024,
            disk_free_gb: Some(200.0),
            unified: false,
            avx2: true,
            gpus: Vec::new(),
        };
        let minicpm = entries.iter().find(|e| e.id == "minicpm5-q4").unwrap();
        let (est, verdict, _) = fit_for_entry(minicpm, &small_hw);
        assert!(est.known);
        assert_eq!(verdict, FitVerdict::Fits);

        let nemochonk = entries.iter().find(|e| e.id == "nemochonk").unwrap();
        let (est_big, verdict_big, _) = fit_for_entry(nemochonk, &small_hw);
        assert!(est_big.spill_gb > 0.0);
        assert_eq!(verdict_big, FitVerdict::Slower);

        let tiny_disk = HardwareSummary {
            disk_free_gb: Some(5.0),
            ..small_hw
        };
        let (_, verdict_disk, _) = fit_for_entry(minicpm, &tiny_disk);
        assert_eq!(verdict_disk, FitVerdict::Disk);
    }

    #[test]
    fn family_group_groups_flash_next_variants() {
        assert_eq!(
            family_group("swift", "Swift"),
            ("qwen3.8-flash-next".to_string(), "Qwen3.8-Flash-Next".to_string())
        );
        assert_eq!(
            family_group("minicpm5", "MiniCPM5"),
            ("minicpm5".to_string(), "MiniCPM5".to_string())
        );
    }

    #[test]
    fn model_state_headlines_are_clear() {
        let st = ModelState {
            installed: true,
            total_gb: 9.1,
            ..Default::default()
        };
        assert!(st.headline().contains("Already downloaded"));
        let partial = ModelState {
            installed: false,
            total_gb: 9.1,
            on_disk_gb: 3.0,
            parts: vec![MissingPart {
                kind: "weights",
                label: "model",
                gb: 6.1,
            }],
            ..Default::default()
        };
        assert!(partial.headline().contains("6.1 GB left"));
    }

    #[test]
    fn rocm_dual_gpu_vram_matches_gpu_index_and_picks_largest() {
        let products = "\
GPU[0]\t\t: Card Series: \t\tAMD Radeon RX 9060 XT
GPU[1]\t\t: Card Series: \t\tAMD Ryzen 9 7950X 16-Core Processor
";
        let mem = "\
GPU[0]\t\t: VRAM Total Memory (B): 17095983104
GPU[1]\t\t: VRAM Total Memory (B): 536870912
";
        let buses = "\
GPU[0]\t\t: PCI Bus: 0000:03:00.0
GPU[1]\t\t: PCI Bus: 0000:73:00.0
";
        // Sysfs card0 is the APU and card1 is the dGPU (reversed order vs rocm-smi).
        let mut sysfs_by_slot = BTreeMap::new();
        sysfs_by_slot.insert("0000:73:00.0".to_string(), 512);
        sysfs_by_slot.insert("0000:03:00.0".to_string(), 16304);

        // Path 1: rocm-smi --showmeminfo vram maps directly by GPU[idx].
        let cards_mem = build_rocm_cards(products, Some(mem), None, &sysfs_by_slot);
        assert_eq!(cards_mem.len(), 2);
        assert!(cards_mem[0].name.contains("RX 9060 XT"));
        assert_eq!(cards_mem[0].vram_mib, 16304);
        assert!(cards_mem[1].name.contains("7950X"));
        assert_eq!(cards_mem[1].vram_mib, 512);

        // Path 2: PCI bus fallback maps sysfs VRAM by PCI slot name (not card order).
        let cards_bus = build_rocm_cards(products, None, Some(buses), &sysfs_by_slot);
        assert_eq!(cards_bus[0].vram_mib, 16304);
        assert_eq!(cards_bus[1].vram_mib, 512);

        // Even if APU appeared first, primary GPU picks the card with the largest VRAM.
        let reversed = vec![cards_mem[1].clone(), cards_mem[0].clone()];
        let primary = pick_primary_gpu(&reversed).unwrap();
        assert!(primary.name.contains("RX 9060 XT"));
        assert_eq!(primary.vram_mib, 16304);
    }

    #[test]
    fn hardware_summary_returns_valid_struct() {
        let hw = detect_hardware_summary();
        assert!(!hw.one_line().is_empty());
    }

    #[test]
    fn extracts_data_dirs_and_deduplicates_symlink_roots() {
        let presets_json: serde_json::Value = serde_json::json!({
            "schema": "strata.launch.presets/1",
            "presets": [
                { "name": "a", "data_dir": "/data/one" },
                { "name": "b", "data_dir": "  " },
                { "name": "c", "data_dir": "/data/two" }
            ]
        });
        let config_json: serde_json::Value = serde_json::json!({
            "data_dir": "/data/three"
        });
        let mut extracted = Vec::new();
        extract_data_dirs_from_json(&presets_json, &mut extracted);
        extract_data_dirs_from_json(&config_json, &mut extracted);
        assert_eq!(
            extracted,
            vec![
                PathBuf::from("/data/one"),
                PathBuf::from("/data/two"),
                PathBuf::from("/data/three"),
            ]
        );

        #[cfg(unix)]
        {
            let tmp = env::temp_dir().join(format!(
                "strust_catalog_dedup_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            let real_dir = tmp.join("real_models");
            let link_dir = tmp.join("link_models");
            fs::create_dir_all(&real_dir).unwrap();
            std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();

            let mut roots = Vec::new();
            let mut seen = HashSet::new();
            push_unique_dir(&mut roots, &mut seen, link_dir.clone());
            push_unique_dir(&mut roots, &mut seen, real_dir.clone());
            assert_eq!(roots, vec![link_dir]);

            let _ = fs::remove_dir_all(&tmp);
        }
    }
}
