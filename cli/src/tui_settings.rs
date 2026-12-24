//! 1:1 Rust port of Python `strata_cli/launch/settings.py`, `params.py`, `access.py`,
//! `harness.py`, and the 9 configuration menus of `screens.py` (`STEPS` minus `save`).
//!
//! Pure data and validation (no TUI widgets, no network calls), so presets, the interactive
//! TUI editor, and CLI argument generation cannot drift apart.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "strata.launch/1";
pub const DEFAULT_PORT: u16 = 8080;
pub const FALLBACK_CONTEXTS: &[u32] = &[
    4096, 8192, 16384, 32768, 65536, 131072, 204800, 262144, 393216, 524288,
];

pub const ACCESS_KINDS: &[&str] = &["local", "lan", "address", "cloudflare", "tailscale"];
pub const TUNE_MODES: &[&str] = &["skip", "quick", "thorough"];
pub const VISION_MODES: &[&str] = &["off", "on", "gpu", "cpu"];
pub const MTP_MODES: &[&str] = &["auto", "on", "off"];
pub const PLE_MODES: &[&str] = &["auto", "q4", "q8", "default", "bf16"];
pub const EFFORT_MODES: &[&str] = &["off", "low", "high", "xhigh"];
pub const LOOP_MODES: &[&str] = &["off", "on"];
pub const SPLIT_MODES: &[&str] = &["auto", "on", "off"];
pub const THINKING_MODES: &[&str] = &["off", "on"];
pub const TIER_MODES: &[&str] = &["auto", "A", "B", "C"];
pub const DRAFTING_MODES: &[&str] = &["auto", "on", "mtp", "dflash2", "off"];
pub const DRAFT_VOCAB_MODES: &[&str] = &["auto", "cjk", "en", "cyrillic", "fr", "latin", "arabic"];
pub const KV_MODES: &[&str] = &[
    "auto", "int8", "q4_0", "k8v4", "fp16", "fp8", "k8v8", "bf16", "q8_0",
];
pub const EXPERT_SKIP_MODES: &[&str] = &["off", "medium"];
pub const ANTHROPIC_THINKING_MODES: &[&str] = &["auto", "on_request", "always", "off"];
pub const TAIL_SKIP_MODES: &[&str] = &["off", "turbo", "turbo-max"];
pub const PLACEHOLDER_KEY: &str = "strata-local";
pub const OUTPUT_CAP: u32 = 4096;
pub const TESTED_CONTEXT: u32 = 32768;
pub const COMPACT_AT: u32 = 15000;

pub const INKLING_MAX_PARALLEL: u32 = 64;
pub const PARALLEL_BY_VRAM: &[(f64, u32)] = &[(32.0, 4), (24.0, 3), (20.0, 2), (0.0, 1)];

pub const NO_KEY_NETWORK: &str =
    "No API key: anyone who can reach this port can use the model and its tools.";
pub const NO_KEY_PUBLIC: &str =
    "No API key on a public address: anyone on the internet who finds it can use the model and its tools.";
pub const TURBO_SSD_NOTE: &str =
    "--turbo-ssd: faster, may change answers. It only acts in tier C; off unless you ask.";

/// Exact 9 configuration menus from Python `screens.py` `STEPS` (excluding the final `save` action).
pub const MENU_TITLES: &[(&str, &str)] = &[
    ("model", "Model"),
    ("cards", "Cards"),
    ("folder", "Folder"),
    ("context", "Context"),
    ("extras", "Extras"),
    ("parallel", "Parallel"),
    ("tuning", "Tuning"),
    ("advanced", "Advanced"),
    ("access", "Access"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
    pub next: String,
}

impl Notice {
    pub fn warn(text: impl Into<String>, next: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Warn,
            text: text.into(),
            next: next.into(),
        }
    }

    pub fn error(text: impl Into<String>, next: impl Into<String>) -> Self {
        Self {
            level: NoticeLevel::Error,
            text: text.into(),
            next: next.into(),
        }
    }

    pub fn line(&self) -> String {
        if self.next.is_empty() {
            self.text.clone()
        } else {
            format!("{} {}", self.text, self.next)
        }
    }
}

/// Metadata for the 9 coding harnesses from `harness.py`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub speaks: &'static str,
    pub tested: &'static str,
    pub built_in: bool,
    pub run_cmd: &'static str,
}

pub const HARNESSES: &[HarnessInfo] = &[
    HarnessInfo {
        id: "opencode",
        title: "OpenCode",
        speaks: "chat + tools",
        tested: "opencode 2.2.3",
        built_in: false,
        run_cmd: "opencode run \"your task\"",
    },
    HarnessInfo {
        id: "codex",
        title: "Codex CLI",
        speaks: "responses + tools",
        tested: "codex-cli 0.163.0",
        built_in: false,
        run_cmd: "codex exec --skip-git-repo-check \"your task\"",
    },
    HarnessInfo {
        id: "claude-code",
        title: "Claude Code",
        speaks: "messages + tools",
        tested: "Claude Code 2.1.302",
        built_in: false,
        run_cmd: "claude -p \"your task\"",
    },
    HarnessInfo {
        id: "cline",
        title: "Cline",
        speaks: "chat + tools",
        tested: "Cline 3.17",
        built_in: false,
        run_cmd: "",
    },
    HarnessInfo {
        id: "roo-code",
        title: "Roo Code",
        speaks: "chat + tools",
        tested: "OpenAI-compatible",
        built_in: false,
        run_cmd: "",
    },
    HarnessInfo {
        id: "continue",
        title: "Continue",
        speaks: "chat + autocomplete",
        tested: "OpenAI-compatible",
        built_in: false,
        run_cmd: "",
    },
    HarnessInfo {
        id: "aider",
        title: "Aider",
        speaks: "chat + edit",
        tested: "OpenAI-compatible",
        built_in: false,
        run_cmd: "aider --openai-api-base http://127.0.0.1:8080/v1 --model openai/<model>",
    },
    HarnessInfo {
        id: "cursor",
        title: "Cursor",
        speaks: "chat + tools",
        tested: "OpenAI-compatible",
        built_in: false,
        run_cmd: "",
    },
    HarnessInfo {
        id: "openai",
        title: "OpenAI-compatible",
        speaks: "chat + responses + tools",
        tested: "OpenAI v1 API",
        built_in: false,
        run_cmd: "curl http://127.0.0.1:8080/v1/chat/completions ...",
    },
    HarnessInfo {
        id: "omp",
        title: "oh-my-pi (omp)",
        speaks: "chat + tools",
        tested: "omp 18.11.2",
        built_in: false,
        run_cmd: "omp -p \"your task\"",
    },
    HarnessInfo {
        id: "pi",
        title: "pi (pi.dev)",
        speaks: "chat + tools",
        tested: "pi 0.74.2",
        built_in: false,
        run_cmd: "pi -p \"your task\"",
    },
    HarnessInfo {
        id: "hermes",
        title: "Hermes Agent",
        speaks: "chat + tools",
        tested: "Hermes Agent 2026.9.24",
        built_in: false,
        run_cmd: "hermes chat -Q --yolo -q \"your task\"",
    },
    HarnessInfo {
        id: "openclaw",
        title: "OpenClaw",
        speaks: "chat + tools",
        tested: "OpenClaw 2026.10.4",
        built_in: false,
        run_cmd: "openclaw agent --local --agent main --session-id demo --thinking low -m \"your task\"",
    },
    HarnessInfo {
        id: "deepseek-harness",
        title: "DeepSeek Harness",
        speaks: "the Strata app",
        tested: "DSH 0.2.1-alpha.3",
        built_in: true,
        run_cmd: "",
    },
];

/// Plain-English descriptions from `params.py`'s `PLAIN` table.
pub const PLAIN_PARAMS: &[(&str, &str)] = &[
    ("--expert-cache", "How many of the model's experts stay in graphics memory (auto picks the most that fit your card)."),
    ("--prefill", "How many prompt tokens are read in one go (auto picks for your card)."),
    ("--spec", "How many words the draft layer guesses ahead to speed up answers."),
    ("--spec-min-p", "How sure the draft layer must be before a guess is used."),
    ("--mtp", "The draft layer that makes answers faster."),
    ("--pack", "The folder with the model's prepared data."),
    ("--native", "The model file."),
    ("--ple-gguf", "The model file that holds the word-embedding table."),
    ("--expert-profile", "A table of which experts are used most, to decide what stays in graphics memory."),
    ("--max-context", "How much text the model remembers at once."),
    ("--kv", "The format of the conversation memory (int8 uses half of fp16; q4_0 uses less still)."),
    ("--kv-resident", "How much of the conversation memory stays in graphics memory."),
    ("--vision", "Let the model read pictures."),
    ("--vram-reserve-mib", "Graphics memory (in MiB) kept free for other programs."),
    ("--adapt-every", "How often the engine re-chooses which experts stay in graphics memory."),
    ("--pcie-frac", "How much of the link to the graphics card is used for moving experts."),
    ("--suffix-draft", "Guess the next words from text already in the conversation."),
    ("--port", "The network port the server listens on."),
    ("--gpu", "Which graphics card to use."),
    ("--gpu-roles", "A role for each graphics card: main, helper or off."),
    ("--gpus", "Which graphics cards to use together."),
];

/// Extended quick-reference list of known engine flags and env vars for Menu 8 (`Advanced`).
/// Tuple: `(flag_or_env, description, experimental)`.
pub const KNOWN_EXTRA_FLAGS: &[(&str, &str, bool)] = &[
    ("--prefill", "Prompt tokens read in one batch (auto picks for your card).", false),
    ("--expert-cache", "How many model experts stay in VRAM (auto = max that fit).", false),
    ("--kv-resident", "MiB or fraction of conversation KV cache kept in VRAM.", false),
    ("--spec", "Draft tokens guessed ahead per speculative verify step.", false),
    ("--spec-min-p", "Minimum draft confidence before accepting a speculated token.", false),
    ("--mtp", "Multi-token prediction draft layer mode (auto/on/off).", false),
    ("--suffix-draft", "Guess next tokens from repeated text in the conversation.", false),
    ("--adapt-every", "How often expert residency cache is rebalanced.", false),
    ("--pcie-frac", "Fraction of PCIe bandwidth reserved for expert transfers.", false),
    ("--skip-tau", "Ling-3.2-Air expert-skip threshold (e.g. 0.05 for medium).", true),
    ("--prefetch", "Lookahead expert prefetching (on/off).", false),
    ("--expert-host", "Host RAM buffer size for Hy4-Flash experts.", true),
    ("--temperature", "Sampling temperature override (e.g. 0.7 or 0.0).", false),
    ("--top-p", "Nucleus sampling threshold override (0.0-1.0).", false),
    ("--top-k", "Top-K sampling cap override.", false),
    ("--min-p", "Min-P sampling threshold override (0.0-1.0).", false),
    ("--repeat-penalty", "Repetition penalty multiplier override.", false),
    ("--seed", "Deterministic RNG seed for reproducible output.", false),
    ("--anthropic-thinking", "Anthropic endpoint thinking policy (on_request/always/off).", false),
    ("--conversation-cache-min-tokens", "Keep small side requests from evicting main cache (e.g. 2048).", false),
    ("--conversation-cache-slots", "Number of parked conversation cache slots (e.g. 8).", false),
    ("STRATA_PIN_BY_NEED", "Pin host pages on demand to reduce startup RSS (0/1).", false),
    ("STRATA_DETERMINISTIC", "Enable deterministic kernels for repeatable outputs (0/1).", true),
    ("STRATA_INK_FAST_KERNELS", "Enable Inkling-2-Mini fast kernels (0/1).", true),
    ("STRATA_INK_TAIL_SKIP", "Inkling-2-Mini tail-skip speed mode (turbo / turbo-max).", true),
    ("STRATA_KQP_PARALLEL", "Wide-window Qwen4 parallel slot override.", true),
];

/// Multi-value flags that keep their word value when converting `extra` to argv.
pub const WORD_VALUE_FLAGS: &[&str] = &["--draft", "--prefetch"];

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

impl ChoiceOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
    Bool,
    Int {
        min: Option<i64>,
        max: Option<i64>,
        step: i64,
    },
    Float {
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
    },
    Choice {
        options: Vec<ChoiceOption>,
    },
    Text,
    Path,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingField {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: SettingKind,
    pub experimental: bool,
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingSection {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub fields: Vec<SettingField>,
}

/// Complete launch configuration mirroring Python `LaunchSettings` plus Strust native `serve` options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetConfig {
    // --- 1. Model ---
    pub family: Option<String>,
    pub model: Option<String>,
    pub model_path: Option<String>,
    pub custom_id: Option<String>,
    pub custom_label: Option<String>,
    pub served_model_name: Option<String>,
    pub lora: Option<String>,
    pub lora_scale: Option<f64>,

    // --- 2. Cards (Hardware / GPUs) ---
    pub gpus: Option<Vec<i32>>,
    pub gpu_roles: Option<BTreeMap<String, String>>,
    pub split_engine: Option<String>,
    pub vram_mib: Option<u64>,
    pub vram_reserve_mib: Option<u64>,
    pub gpu_usage_limit: Option<u8>,
    pub vram_budget: Option<f64>,
    pub expert_vram: Option<f64>,
    pub cpu_only: bool,

    // --- 3. Folder (Paths & Storage) ---
    pub data_dir: Option<String>,
    pub engine_path: Option<String>,
    pub pack_path: Option<String>,
    pub no_mmap: bool,

    // --- 4. Context (Context, KV & Reasoning) ---
    pub context: Option<u32>,
    pub gen: Option<u32>,
    pub kv: Option<String>,
    pub kv_resident: Option<String>,
    pub ple: Option<String>,
    pub thinking: Option<String>,
    pub effort: Option<String>,
    #[serde(rename = "loop")]
    pub loop_mode: Option<String>,
    pub anthropic_thinking: Option<String>,
    pub conversation_cache_min_tokens: Option<u32>,
    pub conversation_cache_slots: Option<u32>,

    // --- 5. Extras (Vision/mmproj, Drafter, Community LoRA) ---
    pub vision: Option<String>,
    pub vision_mmproj: Option<String>,

    // --- 6. Parallel (Concurrency & Tiering) ---
    pub parallel: Option<u32>,
    pub tier: Option<String>,
    pub ram_budget: Option<f64>,
    pub expert_skip: Option<String>,
    pub turbo_ssd: bool,
    pub resident_experts: bool,
    pub prefill: Option<u32>,
    pub expert_cache: Option<String>,
    pub adapt_every: Option<u32>,
    pub pcie_frac: Option<f64>,

    // --- 7. Tuning (Auto-tune & Drafting/Speculative) ---
    pub tune: String,
    pub tune_allow_small: bool,
    pub drafting: Option<String>,
    pub mtp: Option<String>,
    pub draft_vocab: Option<String>,
    pub dfly_model: Option<String>,
    pub draft_tokens: Option<u32>,
    pub draft_model: Option<String>,
    pub draft_window: Option<u8>,
    pub draft_conf: Option<f64>,
    pub spec: Option<u32>,
    pub spec_min_p: Option<f64>,
    pub suffix_draft: bool,
    pub deterministic: bool,
    pub fast_kernels: bool,
    pub tail_skip: Option<String>,

    // --- 8. Advanced (Extra Flags & Diagnostics) ---
    pub extra: BTreeMap<String, String>,
    pub show_plan: bool,
    pub dry_run: bool,

    // --- 9. Access (Server, Network & Pairing) ---
    pub access: String,
    pub listen: Option<String>,
    pub port: u16,
    pub api_key: Option<String>,
    pub no_key: bool,
    pub qr: bool,
    pub no_discovery: bool,
    pub discovery_port: Option<u16>,
    pub harness: Option<String>,
}

impl Default for PresetConfig {
    fn default() -> Self {
        Self {
            family: None,
            model: None,
            model_path: None,
            custom_id: None,
            custom_label: None,
            served_model_name: None,
            lora: None,
            lora_scale: None,
            gpus: None,
            gpu_roles: None,
            split_engine: None,
            vram_mib: None,
            vram_reserve_mib: Some(1792),
            gpu_usage_limit: Some(85),
            vram_budget: None,
            expert_vram: None,
            cpu_only: false,
            data_dir: None,
            engine_path: None,
            pack_path: None,
            no_mmap: false,
            context: Some(32768),
            gen: None,
            kv: None,
            kv_resident: None,
            ple: None,
            thinking: None,
            effort: None,
            loop_mode: None,
            anthropic_thinking: None,
            conversation_cache_min_tokens: None,
            conversation_cache_slots: None,
            vision: None,
            vision_mmproj: None,
            parallel: None,
            tier: None,
            ram_budget: None,
            expert_skip: None,
            turbo_ssd: false,
            resident_experts: false,
            prefill: None,
            expert_cache: None,
            adapt_every: None,
            pcie_frac: None,
            tune: "skip".to_string(),
            tune_allow_small: false,
            drafting: None,
            mtp: None,
            draft_vocab: None,
            dfly_model: None,
            draft_tokens: None,
            draft_model: None,
            draft_window: Some(7),
            draft_conf: Some(0.5),
            spec: None,
            spec_min_p: None,
            suffix_draft: false,
            deterministic: false,
            fast_kernels: false,
            tail_skip: None,
            extra: BTreeMap::new(),
            show_plan: false,
            dry_run: false,
            access: "local".to_string(),
            listen: None,
            port: DEFAULT_PORT,
            api_key: None,
            no_key: false,
            qr: true,
            no_discovery: false,
            discovery_port: None,
            harness: None,
        }
    }
}

/// A parsed flag or environment variable from `params.py`'s `parse_help`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineParam {
    pub name: String,
    pub is_env: bool,
    pub metavar: String,
    pub description: String,
    pub help_default: Option<String>,
    pub experimental: bool,
    pub values: Vec<String>,
}

fn opt(v: &str, l: &str) -> ChoiceOption {
    ChoiceOption::new(v, l)
}

fn opt_eq(values: &[&str]) -> Vec<ChoiceOption> {
    values.iter().map(|v| ChoiceOption::new(*v, *v)).collect()
}

fn parse_opt_text(val: &str) -> Option<String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_opt_choice(val: &str) -> Option<String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_bool(val: &str) -> Result<bool, String> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "enabled" => Ok(true),
        "0" | "false" | "no" | "off" | "disabled" => Ok(false),
        other => Err(format!("invalid boolean '{other}' (expected on/off or true/false)")),
    }
}

fn parse_opt_i64(val: &str, min: Option<i64>, max: Option<i64>, name: &str) -> Result<Option<i64>, String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("none") || t == "0" && min.unwrap_or(0) > 0 {
        return Ok(None);
    }
    let n: i64 = t.parse().map_err(|_| format!("invalid integer '{t}' for {name}"))?;
    if let Some(lo) = min {
        if n < lo {
            return Err(format!("{name} must be >= {lo} (got {n})"));
        }
    }
    if let Some(hi) = max {
        if n > hi {
            return Err(format!("{name} must be <= {hi} (got {n})"));
        }
    }
    Ok(Some(n))
}

fn parse_opt_f64(val: &str, min: Option<f64>, max: Option<f64>, name: &str) -> Result<Option<f64>, String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let f: f64 = t.parse().map_err(|_| format!("invalid number '{t}' for {name}"))?;
    if !f.is_finite() {
        return Err(format!("{name} must be a finite number"));
    }
    if let Some(lo) = min {
        if f < lo {
            return Err(format!("{name} must be >= {lo} (got {f})"));
        }
    }
    if let Some(hi) = max {
        if f > hi {
            return Err(format!("{name} must be <= {hi} (got {f})"));
        }
    }
    Ok(Some(f))
}

fn cycle_index(len: usize, current: usize, dir: i32) -> usize {
    if len == 0 {
        return 0;
    }
    let step = if dir >= 0 { 1isize } else { -1isize };
    ((current as isize + step).rem_euclid(len as isize)) as usize
}

fn fmt_extra(extra: &BTreeMap<String, String>) -> String {
    if extra.is_empty() {
        return "none".to_string();
    }
    extra
        .iter()
        .map(|(k, v)| {
            if v.is_empty() {
                k.clone()
            } else {
                format!("{k}={v}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn parse_extra_csv(val: &str) -> Result<BTreeMap<String, String>, String> {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(BTreeMap::new());
    }
    let mut map = BTreeMap::new();
    for pair in trimmed.split(',') {
        let p = pair.trim();
        if p.is_empty() {
            continue;
        }
        let (k, v) = split_setting(p)?;
        map.insert(k, v);
    }
    Ok(map)
}

fn parse_gpus(val: &str) -> Result<Option<Vec<i32>>, String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    let mut out = Vec::new();
    for part in t.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let idx: i32 = p.parse().map_err(|_| format!("invalid GPU index '{p}'"))?;
        if idx < 0 {
            return Err(format!("GPU index must be >= 0 (got {idx})"));
        }
        out.push(idx);
    }
    Ok(if out.is_empty() { None } else { Some(out) })
}

fn parse_gpu_roles(val: &str) -> Result<Option<BTreeMap<String, String>>, String> {
    let t = val.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let mut out = BTreeMap::new();
    for part in t.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let (k, role) = p
            .split_once('=')
            .ok_or_else(|| format!("invalid gpu_role '{p}' (expected index=main|helper|off)"))?;
        let idx: u32 = k
            .trim()
            .parse()
            .map_err(|_| format!("invalid GPU index '{k}' in gpu_roles"))?;
        let r = role.trim().to_ascii_lowercase();
        if !matches!(r.as_str(), "main" | "helper" | "off") {
            return Err(format!("invalid GPU role '{r}' (expected main, helper, or off)"));
        }
        out.insert(idx.to_string(), r);
    }
    Ok(if out.is_empty() { None } else { Some(out) })
}

impl PresetConfig {
    /// Returns the EXACT 9 preset configuration menus matching Python `screens.py` `STEPS`.
    pub fn sections() -> Vec<SettingSection> {
        vec![
            SettingSection {
                id: "model",
                title: "Model",
                summary: "Model weights, custom build label, served alias, and LoRA adapter.",
                fields: vec![
                    SettingField {
                        id: "model",
                        label: "Model select",
                        help: "Catalog quantization/build name (e.g. Q4_K_M, Q8_0, IQ3_XXS, UD-Q4_K_XL).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "model_path",
                        label: "Model file / folder",
                        help: "Local .gguf or .strata file (or folder) to run directly without downloading.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "custom_id",
                        label: "Custom build id",
                        help: "Run config id (strata-<id>.json) for a custom fine-tune or quantization.",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "custom_label",
                        label: "Custom label",
                        help: "Display name for your custom build.",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "served_model_name",
                        label: "Served model name",
                        help: "Name returned by /v1/models (--served-model-name).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "lora",
                        label: "LoRA adapter",
                        help: "PEFT directory, .gguf/.safetensors LoRA path, or 'auto' beside model.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "lora_scale",
                        label: "LoRA scale",
                        help: "Adapter weight multiplier (> 0, default 1.0 when unset).",
                        kind: SettingKind::Float {
                            min: Some(0.05),
                            max: Some(4.0),
                            step: 0.1,
                        },
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "cards",
                title: "Cards",
                summary: "Graphics card selection, roles, VRAM budgets, desktop reserve, and CPU fallback.",
                fields: vec![
                    SettingField {
                        id: "gpus",
                        label: "GPUs",
                        help: "Comma-separated GPU indices (e.g. 0,1) or empty/auto for all usable cards.",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "gpu_roles",
                        label: "GPU roles",
                        help: "Role per card: main, helper, or off (e.g. 0=main,1=helper).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "split_engine",
                        label: "Split engine",
                        help: "All-cards split engine mode on supported multi-GPU setups (auto/on/off).",
                        kind: SettingKind::Choice {
                            options: opt_eq(SPLIT_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "vram_mib",
                        label: "VRAM cap (MiB)",
                        help: "Hard VRAM cap in MiB passed as --vram-mib (0/auto = detect).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(1_048_576),
                            step: 512,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "vram_reserve_mib",
                        label: "VRAM reserve (MiB)",
                        help: "Graphics memory kept free for desktop compositor and other apps.",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(65536),
                            step: 256,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "gpu_usage_limit",
                        label: "GPU usage limit (%)",
                        help: "Duty-cycle ceiling (1-100%) for responsive desktop multitasking.",
                        kind: SettingKind::Int {
                            min: Some(1),
                            max: Some(100),
                            step: 5,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "vram_budget",
                        label: "VRAM budget (GiB)",
                        help: "Ling-3.2-Air: GiB of VRAM the engine may use (auto = what is free).",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(1024.0),
                            step: 1.0,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "expert_vram",
                        label: "Expert VRAM (GiB)",
                        help: "Hy4-Flash: resident expert budget in GiB.",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(1024.0),
                            step: 1.0,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "cpu_only",
                        label: "CPU only",
                        help: "Force CPU execution without offloading to a GPU (--cpu-only).",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "folder",
                title: "Folder",
                summary: "Storage locations for models, engine binary, prepared packs, and mmap behavior.",
                fields: vec![
                    SettingField {
                        id: "data_dir",
                        label: "Data folder",
                        help: "Folder where model downloads and prepared packs are stored.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "engine_path",
                        label: "Engine binary",
                        help: "Optional explicit path to the engine executable (--engine).",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "pack_path",
                        label: "Pack folder",
                        help: "Prepared data pack folder for native .strata / Hy4 builds.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "no_mmap",
                        label: "Disable mmap",
                        help: "Read weights without mmap (--no-mmap); useful on some network drives.",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "context",
                title: "Context",
                summary: "Context length, generation cap, KV cache precision, PLE table, and thinking defaults.",
                fields: vec![
                    SettingField {
                        id: "context",
                        label: "Context length",
                        help: "Maximum tokens the model remembers (accepts 8k, 32k, 128k, 256k, or raw number).",
                        kind: SettingKind::Int {
                            min: Some(1024),
                            max: Some(1_048_576),
                            step: 4096,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "gen",
                        label: "Default max gen",
                        help: "Default maximum output tokens per reply (--gen; auto = engine default).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(131_072),
                            step: 512,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "kv",
                        label: "KV cache format",
                        help: "Conversation memory precision (int8, q4_0, fp16, fp8, k8v8, k8v4, bf16, q8_0).",
                        kind: SettingKind::Choice {
                            options: vec![
                                opt("auto", "auto (recommended)"),
                                opt("int8", "int8 (8-bit)"),
                                opt("q4_0", "q4_0 (4-bit)"),
                                opt("k8v4", "k8v4 (mixed 8/4-bit)"),
                                opt("k8v8", "k8v8 (8-bit K+V)"),
                                opt("fp8", "fp8 (half memory)"),
                                opt("fp16", "fp16 (full precision)"),
                                opt("q8_0", "q8_0 (NemoChonk)"),
                                opt("bf16", "bf16 (NemoChonk)"),
                            ],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "ple",
                        label: "PLE word table",
                        help: "Qwen4-35B-A3B n-gram embedding table format (auto/q4/q8/default/bf16).",
                        kind: SettingKind::Choice {
                            options: opt_eq(PLE_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "thinking",
                        label: "Thinking",
                        help: "Ling-3.2-Air default thinking toggle (auto/off/on).",
                        kind: SettingKind::Choice {
                            options: vec![opt("auto", "auto"), opt("off", "off"), opt("on", "on")],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "effort",
                        label: "Thinking effort",
                        help: "Qwen4-35B-A3B reasoning effort (auto/off/low/high/xhigh).",
                        kind: SettingKind::Choice {
                            options: vec![
                                opt("auto", "auto"),
                                opt("off", "off"),
                                opt("low", "low"),
                                opt("high", "high"),
                                opt("xhigh", "xhigh"),
                            ],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "loop_mode",
                        label: "Loop adapter",
                        help: "Qwen4-35B-A3B 2-step Loop adapter (slower, slightly closer to full model).",
                        kind: SettingKind::Choice {
                            options: vec![opt("auto", "auto"), opt("off", "off"), opt("on", "on")],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "kv_resident",
                        label: "KV resident",
                        help: "How much conversation KV memory stays pinned in VRAM (e.g. auto, 4096, 1.0).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "anthropic_thinking",
                        label: "Anthropic thinking",
                        help: "Claude Code helper/compaction thinking mode (auto/on_request/always/off).",
                        kind: SettingKind::Choice {
                            options: opt_eq(ANTHROPIC_THINKING_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "conversation_cache_min_tokens",
                        label: "Conv cache min tok",
                        help: "Prevent tiny side requests (titles, summaries) from evicting parked conversations (e.g. 2048).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(65536),
                            step: 512,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "conversation_cache_slots",
                        label: "Conv cache slots",
                        help: "Number of parked conversation cache slots (0/auto = default, e.g. 8).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(64),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "extras",
                title: "Extras",
                summary: "Vision/mmproj, speculative drafter, and community LoRA add-ons (local or Hugging Face).",
                fields: vec![
                    SettingField {
                        id: "vision",
                        label: "Read pictures",
                        help: "Vision reader mode: auto (model default), off, on, gpu (VRAM), or cpu (zero VRAM).",
                        kind: SettingKind::Choice {
                            options: vec![
                                opt("auto", "auto (default)"),
                                opt("off", "off (text only)"),
                                opt("on", "on"),
                                opt("gpu", "on (GPU reader)"),
                                opt("cpu", "on (CPU reader)"),
                            ],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "vision_mmproj",
                        label: "Vision mmproj file",
                        help: "Optional explicit path (or hf:<repo>) to an mmproj .gguf or vision shard.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_model",
                        label: "Drafter GGUF",
                        help: "Local DSpark / draft GGUF path (or hf:<repo>) passed as --draft.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_conf",
                        label: "Draft confidence",
                        help: "DSpark confidence threshold (0.0-1.0, default 0.5).",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(1.0),
                            step: 0.05,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "lora",
                        label: "LoRA adapter",
                        help: "PEFT directory, .gguf/.safetensors LoRA path, hf:<repo>, or 'auto' beside model.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "lora_scale",
                        label: "LoRA scale",
                        help: "Adapter weight multiplier (> 0, default 1.0 when unset).",
                        kind: SettingKind::Float {
                            min: Some(0.05),
                            max: Some(4.0),
                            step: 0.1,
                        },
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "parallel",
                title: "Parallel",
                summary: "Concurrent request slots, memory tiers, RAM budget, and SSD offloading.",
                fields: vec![
                    SettingField {
                        id: "parallel",
                        label: "Parallel requests",
                        help: "Concurrent requests (0/auto = fit to card; Inkling-2-Mini supports up to 64).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(64),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "tier",
                        label: "Memory tier",
                        help: "Ling-3.2-Air / NemoChonk placement tier (auto, A, B, or C).",
                        kind: SettingKind::Choice {
                            options: opt_eq(TIER_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "ram_budget",
                        label: "RAM budget (GiB)",
                        help: "Ling-3.2-Air: GiB of system RAM the engine may hold (auto = free - 6 GiB).",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(2048.0),
                            step: 2.0,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "expert_skip",
                        label: "Expert skip",
                        help: "Ling-3.2-Air expert skip: off (exact) or medium (--skip-tau 0.05, faster).",
                        kind: SettingKind::Choice {
                            options: vec![opt("auto", "auto"), opt("off", "off"), opt("medium", "medium")],
                        },
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "turbo_ssd",
                        label: "Turbo SSD",
                        help: TURBO_SSD_NOTE,
                        kind: SettingKind::Bool,
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "resident_experts",
                        label: "Resident experts",
                        help: "Hy4-Flash: split trunk experts across GPU and RAM.",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "prefill",
                        label: "Prefill chunk",
                        help: "Prompt tokens processed in one batch (--prefill; 0/auto picks for your card).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(131_072),
                            step: 256,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "expert_cache",
                        label: "Expert cache",
                        help: "Experts kept in VRAM (--expert-cache; auto picks the max that fit).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "adapt_every",
                        label: "Adapt every (tok)",
                        help: "How often the engine rebalances cached experts (--adapt-every; 0/auto = default).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(65536),
                            step: 64,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "pcie_frac",
                        label: "PCIe fraction",
                        help: "Fraction of PCIe link used to stream experts (--pcie-frac, 0.1-1.0).",
                        kind: SettingKind::Float {
                            min: Some(0.05),
                            max: Some(1.0),
                            step: 0.05,
                        },
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "tuning",
                title: "Tuning",
                summary: "Auto-tuning mode and speculative drafting (DSpark, DFlash2, MTP).",
                fields: vec![
                    SettingField {
                        id: "tune",
                        label: "Auto-tune",
                        help: "Measure speed settings before serving: skip, quick (~20 min), or thorough (~2 hr).",
                        kind: SettingKind::Choice {
                            options: vec![
                                opt("skip", "skip (defaults)"),
                                opt("quick", "quick (~20 min)"),
                                opt("thorough", "thorough (~2 hr)"),
                            ],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "tune_allow_small",
                        label: "Allow slight changes",
                        help: "Allow tuner arms that change answers very slightly for extra speed.",
                        kind: SettingKind::Bool,
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "drafting",
                        label: "Drafting mode",
                        help: "Speculative drafter choice: auto, mtp, dflash2, or off.",
                        kind: SettingKind::Choice {
                            options: opt_eq(DRAFTING_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "mtp",
                        label: "MTP draft layer",
                        help: "Multi-token prediction draft layer override (auto/on/off).",
                        kind: SettingKind::Choice {
                            options: opt_eq(MTP_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_vocab",
                        label: "Draft vocab",
                        help: "Token subset for the MTP/DFlash2 draft head.",
                        kind: SettingKind::Choice {
                            options: opt_eq(DRAFT_VOCAB_MODES),
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_model",
                        label: "Drafter GGUF",
                        help: "Local DSpark / draft GGUF path passed as --draft.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_window",
                        label: "Draft window",
                        help: "DSpark speculative tokens per verify window (1-16, default 7).",
                        kind: SettingKind::Int {
                            min: Some(1),
                            max: Some(16),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_conf",
                        label: "Draft confidence",
                        help: "DSpark confidence threshold (0.0-1.0, default 0.5).",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(1.0),
                            step: 0.05,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "dfly_model",
                        label: "Hy4 draft GGUF",
                        help: "External Hy4-Flash draft GGUF path.",
                        kind: SettingKind::Path,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "draft_tokens",
                        label: "Hy4 draft tokens",
                        help: "Hy4-Flash speculative tokens per verify window (1-7).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(7),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "spec",
                        label: "Speculate ahead",
                        help: "Tokens the draft layer proposes per step (--spec; 0/auto = default).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(32),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "spec_min_p",
                        label: "Spec min prob",
                        help: "Minimum confidence for speculative draft acceptance (--spec-min-p, 0.0-1.0).",
                        kind: SettingKind::Float {
                            min: Some(0.0),
                            max: Some(1.0),
                            step: 0.05,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "suffix_draft",
                        label: "Suffix drafting",
                        help: "Guess next words from repeated text already in the conversation (--suffix-draft).",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "tail_skip",
                        label: "Tail skip (turbo)",
                        help: "Inkling-2-Mini tail-skip mode: off, turbo, or turbo-max (faster, may change answers).",
                        kind: SettingKind::Choice {
                            options: opt_eq(TAIL_SKIP_MODES),
                        },
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "deterministic",
                        label: "Deterministic",
                        help: "Enable deterministic kernels for repeatable outputs (--deterministic).",
                        kind: SettingKind::Bool,
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "fast_kernels",
                        label: "Fast kernels",
                        help: "Enable Inkling-2-Mini fast kernels (--fast-kernels).",
                        kind: SettingKind::Bool,
                        experimental: true,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "advanced",
                title: "Advanced",
                summary: "Custom engine flags, environment variables, launch plan, and dry-run preview.",
                fields: vec![
                    SettingField {
                        id: "extra",
                        label: "Extra flags / env",
                        help: "Comma-separated key=value pairs (e.g. prefill=65536, STRATA_PIN_BY_NEED=1).",
                        kind: SettingKind::Text,
                        experimental: true,
                        secret: false,
                    },
                    SettingField {
                        id: "show_plan",
                        label: "Show plan only",
                        help: "Pass --show-plan to print engine memory placement and exit.",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "dry_run",
                        label: "Dry run",
                        help: "Print the resolved serve command without launching the engine.",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                ],
            },
            SettingSection {
                id: "access",
                title: "Access",
                summary: "Network binding, API key, QR mobile pairing, and LAN discovery.",
                fields: vec![
                    SettingField {
                        id: "access",
                        label: "Who can reach it",
                        help: "local (127.0.0.1), lan (0.0.0.0), address (one IP), cloudflare, or tailscale.",
                        kind: SettingKind::Choice {
                            options: vec![
                                opt("local", "This computer only"),
                                opt("lan", "My local network"),
                                opt("address", "One address only"),
                                opt("cloudflare", "Cloudflare tunnel"),
                                opt("tailscale", "Tailscale"),
                            ],
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "listen",
                        label: "Listen address",
                        help: "Specific IP address when access is set to 'address'.",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "port",
                        label: "Port",
                        help: "TCP port the server listens on (1-65535, default 8080).",
                        kind: SettingKind::Int {
                            min: Some(1),
                            max: Some(65535),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "api_key",
                        label: "API key",
                        help: "Bearer token required on requests (stored privately, masked in UI).",
                        kind: SettingKind::Text,
                        experimental: false,
                        secret: true,
                    },
                    SettingField {
                        id: "no_key",
                        label: "Allow no key",
                        help: "Explicitly serve beyond localhost without an API key (warning only).",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "qr",
                        label: "Print QR code",
                        help: "Print a terminal QR code for mobile pairing on start (--qr).",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "no_discovery",
                        label: "Disable discovery",
                        help: "Disable UDP LAN discovery beacon (--no-discovery).",
                        kind: SettingKind::Bool,
                        experimental: false,
                        secret: false,
                    },
                    SettingField {
                        id: "discovery_port",
                        label: "Discovery port",
                        help: "Optional custom UDP discovery port (0/auto = default).",
                        kind: SettingKind::Int {
                            min: Some(0),
                            max: Some(65535),
                            step: 1,
                        },
                        experimental: false,
                        secret: false,
                    },
                ],
            },
        ]
    }

    pub fn section(id: &str) -> Option<SettingSection> {
        let key = if id.eq_ignore_ascii_case("pictures") {
            "extras"
        } else {
            id
        };
        Self::sections().into_iter().find(|s| s.id == key)
    }

    pub fn find_field(field_id: &str) -> Option<SettingField> {
        Self::sections()
            .into_iter()
            .flat_map(|s| s.fields)
            .find(|f| f.id == field_id)
    }

    /// Raw unmasked string value (used for editing inputs).
    pub fn get_raw(&self, field_id: &str) -> String {
        match field_id {
            "family" => self.family.clone().unwrap_or_default(),
            "model" => self.model.clone().unwrap_or_default(),
            "model_path" => self.model_path.clone().unwrap_or_default(),
            "custom_id" => self.custom_id.clone().unwrap_or_default(),
            "custom_label" => self.custom_label.clone().unwrap_or_default(),
            "served_model_name" => self.served_model_name.clone().unwrap_or_default(),
            "lora" => self.lora.clone().unwrap_or_default(),
            "lora_scale" => self.lora_scale.map(|v| format!("{v}")).unwrap_or_default(),
            "gpus" => self
                .gpus
                .as_ref()
                .map(|g| {
                    g.iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default(),
            "gpu_roles" => self
                .gpu_roles
                .as_ref()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default(),
            "split_engine" => self.split_engine.clone().unwrap_or_else(|| "auto".to_string()),
            "vram_mib" => self.vram_mib.map(|v| v.to_string()).unwrap_or_default(),
            "vram_reserve_mib" => self
                .vram_reserve_mib
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "gpu_usage_limit" => self
                .gpu_usage_limit
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "vram_budget" => self.vram_budget.map(|v| format!("{v}")).unwrap_or_default(),
            "expert_vram" => self.expert_vram.map(|v| format!("{v}")).unwrap_or_default(),
            "cpu_only" => bool_word(self.cpu_only).to_string(),
            "data_dir" => self.data_dir.clone().unwrap_or_default(),
            "engine_path" => self.engine_path.clone().unwrap_or_default(),
            "pack_path" => self.pack_path.clone().unwrap_or_default(),
            "no_mmap" => bool_word(self.no_mmap).to_string(),
            "context" => self.context.map(|v| v.to_string()).unwrap_or_default(),
            "gen" => self.gen.map(|v| v.to_string()).unwrap_or_default(),
            "kv" => self.kv.clone().unwrap_or_else(|| "auto".to_string()),
            "ple" => self.ple.clone().unwrap_or_else(|| "auto".to_string()),
            "thinking" => self.thinking.clone().unwrap_or_else(|| "auto".to_string()),
            "effort" => self.effort.clone().unwrap_or_else(|| "auto".to_string()),
            "loop_mode" => self.loop_mode.clone().unwrap_or_else(|| "auto".to_string()),
            "kv_resident" => self.kv_resident.clone().unwrap_or_default(),
            "anthropic_thinking" => self
                .anthropic_thinking
                .clone()
                .unwrap_or_else(|| "auto".to_string()),
            "conversation_cache_min_tokens" => self
                .conversation_cache_min_tokens
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "conversation_cache_slots" => self
                .conversation_cache_slots
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "vision" => self.vision.clone().unwrap_or_else(|| "auto".to_string()),
            "vision_mmproj" => self.vision_mmproj.clone().unwrap_or_default(),
            "parallel" => self.parallel.map(|v| v.to_string()).unwrap_or_default(),
            "tier" => self.tier.clone().unwrap_or_else(|| "auto".to_string()),
            "ram_budget" => self.ram_budget.map(|v| format!("{v}")).unwrap_or_default(),
            "expert_skip" => self.expert_skip.clone().unwrap_or_else(|| "auto".to_string()),
            "turbo_ssd" => bool_word(self.turbo_ssd).to_string(),
            "resident_experts" => bool_word(self.resident_experts).to_string(),
            "prefill" => self.prefill.map(|v| v.to_string()).unwrap_or_default(),
            "expert_cache" => self.expert_cache.clone().unwrap_or_default(),
            "adapt_every" => self.adapt_every.map(|v| v.to_string()).unwrap_or_default(),
            "pcie_frac" => self.pcie_frac.map(|v| format!("{v:.2}")).unwrap_or_default(),
            "tune" => self.tune.clone(),
            "tune_allow_small" => bool_word(self.tune_allow_small).to_string(),
            "drafting" => self.drafting.clone().unwrap_or_else(|| "auto".to_string()),
            "mtp" => self.mtp.clone().unwrap_or_else(|| "auto".to_string()),
            "draft_vocab" => self.draft_vocab.clone().unwrap_or_else(|| "auto".to_string()),
            "draft_model" => self.draft_model.clone().unwrap_or_default(),
            "draft_window" => self.draft_window.map(|v| v.to_string()).unwrap_or_default(),
            "draft_conf" => self.draft_conf.map(|v| format!("{v:.2}")).unwrap_or_default(),
            "dfly_model" => self.dfly_model.clone().unwrap_or_default(),
            "draft_tokens" => self.draft_tokens.map(|v| v.to_string()).unwrap_or_default(),
            "spec" => self.spec.map(|v| v.to_string()).unwrap_or_default(),
            "spec_min_p" => self.spec_min_p.map(|v| format!("{v:.2}")).unwrap_or_default(),
            "suffix_draft" => bool_word(self.suffix_draft).to_string(),
            "tail_skip" => self.tail_skip.clone().unwrap_or_else(|| "off".to_string()),
            "deterministic" => bool_word(self.deterministic).to_string(),
            "fast_kernels" => bool_word(self.fast_kernels).to_string(),
            "extra" => self
                .extra
                .iter()
                .map(|(k, v)| if v.is_empty() { k.clone() } else { format!("{k}={v}") })
                .collect::<Vec<_>>()
                .join(", "),
            "show_plan" => bool_word(self.show_plan).to_string(),
            "dry_run" => bool_word(self.dry_run).to_string(),
            "access" => self.access.clone(),
            "listen" => self.listen.clone().unwrap_or_default(),
            "port" => self.port.to_string(),
            "api_key" => self.api_key.clone().unwrap_or_default(),
            "no_key" => bool_word(self.no_key).to_string(),
            "qr" => bool_word(self.qr).to_string(),
            "no_discovery" => bool_word(self.no_discovery).to_string(),
            "discovery_port" => self
                .discovery_port
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "harness" => self.harness.clone().unwrap_or_else(|| "auto".to_string()),
            _ => String::new(),
        }
    }

    /// Human-friendly display value for the TUI row (masks secrets, formats sizes/defaults).
    pub fn get_display(&self, field_id: &str) -> String {
        match field_id {
            "family" => self.family.clone().unwrap_or_else(|| "auto".to_string()),
            "model" => self.model.clone().unwrap_or_else(|| "(none)".to_string()),
            "model_path" => self
                .model_path
                .clone()
                .unwrap_or_else(|| "(none)".to_string()),
            "custom_id" => self.custom_id.clone().unwrap_or_else(|| "(none)".to_string()),
            "custom_label" => self
                .custom_label
                .clone()
                .unwrap_or_else(|| "(none)".to_string()),
            "served_model_name" => self
                .served_model_name
                .clone()
                .unwrap_or_else(|| "(default)".to_string()),
            "lora" => self.lora.clone().unwrap_or_else(|| "off".to_string()),
            "lora_scale" => self
                .lora_scale
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "1.00".to_string()),
            "gpus" => self
                .gpus
                .as_ref()
                .map(|g| {
                    g.iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_else(|| "auto".to_string()),
            "gpu_roles" => self
                .gpu_roles
                .as_ref()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "recommended".to_string()),
            "split_engine" => self.split_engine.clone().unwrap_or_else(|| "auto".to_string()),
            "vram_mib" => self
                .vram_mib
                .map(|v| format!("{v} MiB"))
                .unwrap_or_else(|| "auto".to_string()),
            "vram_reserve_mib" => self
                .vram_reserve_mib
                .map(|v| format!("{v} MiB"))
                .unwrap_or_else(|| "auto".to_string()),
            "gpu_usage_limit" => self
                .gpu_usage_limit
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "100%".to_string()),
            "vram_budget" => self
                .vram_budget
                .map(|v| format!("{v:.1} GiB"))
                .unwrap_or_else(|| "auto".to_string()),
            "expert_vram" => self
                .expert_vram
                .map(|v| format!("{v:.1} GiB"))
                .unwrap_or_else(|| "auto".to_string()),
            "cpu_only" => bool_word(self.cpu_only).to_string(),
            "data_dir" => self
                .data_dir
                .clone()
                .unwrap_or_else(|| "(default)".to_string()),
            "engine_path" => self
                .engine_path
                .clone()
                .unwrap_or_else(|| "(auto)".to_string()),
            "pack_path" => self
                .pack_path
                .clone()
                .unwrap_or_else(|| "(auto)".to_string()),
            "no_mmap" => bool_word(self.no_mmap).to_string(),
            "context" => context_label(self.context),
            "gen" => self
                .gen
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "kv" => self.kv.clone().unwrap_or_else(|| "auto".to_string()),
            "ple" => self.ple.clone().unwrap_or_else(|| "auto".to_string()),
            "thinking" => self.thinking.clone().unwrap_or_else(|| "auto".to_string()),
            "effort" => self.effort.clone().unwrap_or_else(|| "auto".to_string()),
            "loop_mode" => self.loop_mode.clone().unwrap_or_else(|| "auto".to_string()),
            "kv_resident" => self
                .kv_resident
                .clone()
                .unwrap_or_else(|| "auto".to_string()),
            "anthropic_thinking" => self
                .anthropic_thinking
                .clone()
                .unwrap_or_else(|| "auto".to_string()),
            "conversation_cache_min_tokens" => self
                .conversation_cache_min_tokens
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "conversation_cache_slots" => self
                .conversation_cache_slots
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "vision" => self.vision.clone().unwrap_or_else(|| "auto".to_string()),
            "vision_mmproj" => self
                .vision_mmproj
                .clone()
                .unwrap_or_else(|| "(auto)".to_string()),
            "parallel" => self
                .parallel
                .map(|v| format!("{v} req"))
                .unwrap_or_else(|| "fit to card".to_string()),
            "tier" => self.tier.clone().unwrap_or_else(|| "auto".to_string()),
            "ram_budget" => self
                .ram_budget
                .map(|v| format!("{v:.1} GiB"))
                .unwrap_or_else(|| "auto".to_string()),
            "expert_skip" => self.expert_skip.clone().unwrap_or_else(|| "auto".to_string()),
            "turbo_ssd" => bool_word(self.turbo_ssd).to_string(),
            "resident_experts" => bool_word(self.resident_experts).to_string(),
            "prefill" => self
                .prefill
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "expert_cache" => self
                .expert_cache
                .clone()
                .unwrap_or_else(|| "auto".to_string()),
            "adapt_every" => self
                .adapt_every
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "pcie_frac" => self
                .pcie_frac
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "auto".to_string()),
            "tune" => self.tune.clone(),
            "tune_allow_small" => bool_word(self.tune_allow_small).to_string(),
            "drafting" => self.drafting.clone().unwrap_or_else(|| "auto".to_string()),
            "mtp" => self.mtp.clone().unwrap_or_else(|| "auto".to_string()),
            "draft_vocab" => self.draft_vocab.clone().unwrap_or_else(|| "auto".to_string()),
            "draft_model" => self
                .draft_model
                .clone()
                .unwrap_or_else(|| "off".to_string()),
            "draft_window" => self
                .draft_window
                .map(|v| v.to_string())
                .unwrap_or_else(|| "7".to_string()),
            "draft_conf" => self
                .draft_conf
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "0.50".to_string()),
            "dfly_model" => self
                .dfly_model
                .clone()
                .unwrap_or_else(|| "(none)".to_string()),
            "draft_tokens" => self
                .draft_tokens
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "spec" => self
                .spec
                .map(|v| v.to_string())
                .unwrap_or_else(|| "auto".to_string()),
            "spec_min_p" => self
                .spec_min_p
                .map(|v| format!("{v:.2}"))
                .unwrap_or_else(|| "auto".to_string()),
            "suffix_draft" => bool_word(self.suffix_draft).to_string(),
            "tail_skip" => self.tail_skip.clone().unwrap_or_else(|| "off".to_string()),
            "deterministic" => bool_word(self.deterministic).to_string(),
            "fast_kernels" => bool_word(self.fast_kernels).to_string(),
            "extra" => fmt_extra(&self.extra),
            "show_plan" => bool_word(self.show_plan).to_string(),
            "dry_run" => bool_word(self.dry_run).to_string(),
            "access" => access_label(&self.access).to_string(),
            "listen" => self
                .listen
                .clone()
                .unwrap_or_else(|| "(default)".to_string()),
            "port" => self.port.to_string(),
            "api_key" => mask_key(self.api_key.as_deref()),
            "no_key" => bool_word(self.no_key).to_string(),
            "qr" => bool_word(self.qr).to_string(),
            "no_discovery" => bool_word(self.no_discovery).to_string(),
            "discovery_port" => self
                .discovery_port
                .map(|v| v.to_string())
                .unwrap_or_else(|| "default".to_string()),
            "harness" => match self.harness.as_deref() {
                None | Some("auto") => "OpenAI-compatible".to_string(),
                Some(id) => HARNESSES
                    .iter()
                    .find(|h| h.id.eq_ignore_ascii_case(id))
                    .map(|h| h.title.to_string())
                    .unwrap_or_else(|| id.to_string()),
            },
            _ => "(unknown)".to_string(),
        }
    }

    /// Cycle choices / step ints & floats / toggle bools. Returns the new display string.
    pub fn cycle_or_toggle(&mut self, field_id: &str, dir: i32) -> Result<String, String> {
        let field = Self::find_field(field_id)
            .ok_or_else(|| format!("unknown setting '{field_id}'"))?;
        match field.kind {
            SettingKind::Bool => {
                let next = !parse_bool(&self.get_raw(field_id)).unwrap_or(false);
                self.set_value(field_id, if next { "on" } else { "off" })?;
                Ok(self.get_display(field_id))
            }
            SettingKind::Choice { options } => {
                let cur_raw = self.get_raw(field_id);
                let idx = options
                    .iter()
                    .position(|o| o.value.eq_ignore_ascii_case(&cur_raw))
                    .unwrap_or(0);
                let next = &options[cycle_index(options.len(), idx, dir)];
                self.set_value(field_id, &next.value)?;
                Ok(self.get_display(field_id))
            }
            SettingKind::Int { min, max, step } => {
                if field_id == "context" {
                    let cur = self.context.unwrap_or(32768);
                    let idx = FALLBACK_CONTEXTS
                        .iter()
                        .position(|c| *c >= cur)
                        .unwrap_or(FALLBACK_CONTEXTS.len() - 1);
                    let next = FALLBACK_CONTEXTS[cycle_index(FALLBACK_CONTEXTS.len(), idx, dir)];
                    self.context = Some(next);
                    return Ok(self.get_display(field_id));
                }
                let raw = self.get_raw(field_id);
                let cur: i64 = raw.parse().unwrap_or(min.unwrap_or(0));
                let delta = if dir >= 0 { step } else { -step };
                let mut next = cur + delta;
                if let Some(lo) = min {
                    if next < lo {
                        next = lo;
                    }
                }
                if let Some(hi) = max {
                    if next > hi {
                        next = hi;
                    }
                }
                self.set_value(field_id, &next.to_string())?;
                Ok(self.get_display(field_id))
            }
            SettingKind::Float { min, max, step } => {
                let raw = self.get_raw(field_id);
                let default = match field_id {
                    "lora_scale" => 1.0,
                    "draft_conf" => 0.5,
                    _ => min.unwrap_or(0.0),
                };
                let cur: f64 = raw.parse().unwrap_or(default);
                let delta = if dir >= 0 { step } else { -step };
                let mut next = ((cur + delta) * 100.0).round() / 100.0;
                if let Some(lo) = min {
                    if next < lo {
                        next = lo;
                    }
                }
                if let Some(hi) = max {
                    if next > hi {
                        next = hi;
                    }
                }
                self.set_value(field_id, &format!("{next:.2}"))?;
                Ok(self.get_display(field_id))
            }
            SettingKind::Text | SettingKind::Path => {
                Err(format!("'{field_id}' is a free-text/path field; use set_value"))
            }
        }
    }

    /// Set a field from user text with validation.
    pub fn set_value(&mut self, field_id: &str, val: &str) -> Result<(), String> {
        let trimmed = val.trim();
        match field_id {
            "family" => self.family = parse_opt_choice(trimmed),
            "model" => self.model = parse_opt_text(trimmed),
            "model_path" => self.model_path = parse_opt_text(trimmed),
            "custom_id" => self.custom_id = parse_opt_text(trimmed),
            "custom_label" => self.custom_label = parse_opt_text(trimmed),
            "served_model_name" => self.served_model_name = parse_opt_text(trimmed),
            "lora" => {
                self.lora = if trimmed.eq_ignore_ascii_case("off") {
                    None
                } else {
                    parse_opt_text(trimmed)
                };
            }
            "lora_scale" => {
                self.lora_scale = parse_opt_f64(trimmed, Some(0.01), Some(8.0), "lora_scale")?;
            }
            "gpus" => self.gpus = parse_gpus(trimmed)?,
            "gpu_roles" => self.gpu_roles = parse_gpu_roles(trimmed)?,
            "split_engine" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !SPLIT_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid split_engine '{s}'"));
                    }
                }
                self.split_engine = v;
            }
            "vram_mib" => {
                self.vram_mib = parse_opt_i64(trimmed, Some(0), Some(1_048_576), "vram_mib")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u64);
            }
            "vram_reserve_mib" => {
                self.vram_reserve_mib =
                    parse_opt_i64(trimmed, Some(0), Some(65536), "vram_reserve_mib")?
                        .map(|n| n as u64);
            }
            "gpu_usage_limit" => {
                self.gpu_usage_limit =
                    parse_opt_i64(trimmed, Some(1), Some(100), "gpu_usage_limit")?
                        .map(|n| n as u8);
            }
            "vram_budget" => {
                self.vram_budget = parse_opt_f64(trimmed, Some(0.0), Some(1024.0), "vram_budget")?
                    .filter(|&f| f > 0.0);
            }
            "expert_vram" => {
                self.expert_vram = parse_opt_f64(trimmed, Some(0.0), Some(1024.0), "expert_vram")?
                    .filter(|&f| f > 0.0);
            }
            "cpu_only" => self.cpu_only = parse_bool(trimmed)?,
            "data_dir" => self.data_dir = parse_opt_text(trimmed),
            "engine_path" => self.engine_path = parse_opt_text(trimmed),
            "pack_path" => self.pack_path = parse_opt_text(trimmed),
            "no_mmap" => self.no_mmap = parse_bool(trimmed)?,
            "context" => {
                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                    self.context = None;
                } else {
                    self.context = Some(parse_context(trimmed)?);
                }
            }
            "gen" => {
                self.gen = parse_opt_i64(trimmed, Some(0), Some(131_072), "gen")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "kv" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !KV_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid kv format '{s}'"));
                    }
                }
                self.kv = v;
            }
            "ple" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !PLE_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid ple mode '{s}'"));
                    }
                }
                self.ple = v;
            }
            "thinking" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !THINKING_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid thinking mode '{s}'"));
                    }
                }
                self.thinking = v;
            }
            "effort" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !EFFORT_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid effort '{s}'"));
                    }
                }
                self.effort = v;
            }
            "loop_mode" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !LOOP_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid loop mode '{s}'"));
                    }
                }
                self.loop_mode = v;
            }
            "kv_resident" => self.kv_resident = parse_opt_choice(trimmed),
            "anthropic_thinking" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !ANTHROPIC_THINKING_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid anthropic_thinking '{s}'"));
                    }
                }
                self.anthropic_thinking = v;
            }
            "conversation_cache_min_tokens" => {
                self.conversation_cache_min_tokens = parse_opt_i64(
                    trimmed,
                    Some(0),
                    Some(65536),
                    "conversation_cache_min_tokens",
                )?
                .filter(|&n| n > 0)
                .map(|n| n as u32);
            }
            "conversation_cache_slots" => {
                self.conversation_cache_slots = parse_opt_i64(
                    trimmed,
                    Some(0),
                    Some(64),
                    "conversation_cache_slots",
                )?
                .filter(|&n| n > 0)
                .map(|n| n as u32);
            }
            "vision" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !VISION_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid vision mode '{s}'"));
                    }
                }
                self.vision = v;
            }
            "vision_mmproj" => self.vision_mmproj = parse_opt_text(trimmed),
            "parallel" => {
                self.parallel = parse_opt_i64(trimmed, Some(0), Some(64), "parallel")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "tier" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !TIER_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid tier '{s}'"));
                    }
                }
                self.tier = v;
            }
            "ram_budget" => {
                self.ram_budget = parse_opt_f64(trimmed, Some(0.0), Some(2048.0), "ram_budget")?
                    .filter(|&f| f > 0.0);
            }
            "expert_skip" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !EXPERT_SKIP_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid expert_skip '{s}'"));
                    }
                }
                self.expert_skip = v;
            }
            "turbo_ssd" => self.turbo_ssd = parse_bool(trimmed)?,
            "resident_experts" => self.resident_experts = parse_bool(trimmed)?,
            "prefill" => {
                self.prefill = parse_opt_i64(trimmed, Some(0), Some(131_072), "prefill")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "expert_cache" => self.expert_cache = parse_opt_choice(trimmed),
            "adapt_every" => {
                self.adapt_every = parse_opt_i64(trimmed, Some(0), Some(65536), "adapt_every")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "pcie_frac" => {
                self.pcie_frac = parse_opt_f64(trimmed, Some(0.05), Some(1.0), "pcie_frac")?;
            }
            "tune" => {
                let low = trimmed.to_ascii_lowercase();
                if !TUNE_MODES.contains(&low.as_str()) {
                    return Err(format!("invalid tune mode '{trimmed}' (expected skip, quick, or thorough)"));
                }
                self.tune = low;
            }
            "tune_allow_small" => self.tune_allow_small = parse_bool(trimmed)?,
            "drafting" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !DRAFTING_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid drafting mode '{s}'"));
                    }
                }
                self.drafting = v;
            }
            "mtp" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !MTP_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid mtp mode '{s}'"));
                    }
                }
                self.mtp = v;
            }
            "draft_vocab" => {
                let v = parse_opt_choice(trimmed);
                if let Some(ref s) = v {
                    if !DRAFT_VOCAB_MODES.contains(&s.as_str()) {
                        return Err(format!("invalid draft_vocab '{s}'"));
                    }
                }
                self.draft_vocab = v;
            }
            "draft_model" => {
                self.draft_model = if trimmed.eq_ignore_ascii_case("off") {
                    None
                } else {
                    parse_opt_text(trimmed)
                };
            }
            "draft_window" => {
                self.draft_window =
                    parse_opt_i64(trimmed, Some(1), Some(16), "draft_window")?
                        .map(|n| n as u8);
            }
            "draft_conf" => {
                self.draft_conf = parse_opt_f64(trimmed, Some(0.0), Some(1.0), "draft_conf")?;
            }
            "dfly_model" => self.dfly_model = parse_opt_text(trimmed),
            "draft_tokens" => {
                self.draft_tokens = parse_opt_i64(trimmed, Some(0), Some(7), "draft_tokens")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "spec" => {
                self.spec = parse_opt_i64(trimmed, Some(0), Some(32), "spec")?
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
            }
            "spec_min_p" => {
                self.spec_min_p = parse_opt_f64(trimmed, Some(0.0), Some(1.0), "spec_min_p")?;
            }
            "suffix_draft" => self.suffix_draft = parse_bool(trimmed)?,
            "tail_skip" => {
                let low = trimmed.to_ascii_lowercase();
                if low.is_empty() || low == "off" || low == "none" {
                    self.tail_skip = None;
                } else if TAIL_SKIP_MODES.contains(&low.as_str()) {
                    self.tail_skip = Some(low);
                } else {
                    return Err(format!("invalid tail_skip '{trimmed}' (expected off, turbo, or turbo-max)"));
                }
            }
            "deterministic" => self.deterministic = parse_bool(trimmed)?,
            "fast_kernels" => self.fast_kernels = parse_bool(trimmed)?,
            "extra" => self.extra = parse_extra_csv(trimmed)?,
            "show_plan" => self.show_plan = parse_bool(trimmed)?,
            "dry_run" => self.dry_run = parse_bool(trimmed)?,
            "access" => {
                let low = trimmed.to_ascii_lowercase();
                if !ACCESS_KINDS.contains(&low.as_str()) {
                    return Err(format!(
                        "invalid access '{trimmed}' (expected one of: {})",
                        ACCESS_KINDS.join(", ")
                    ));
                }
                self.access = low;
            }
            "listen" => self.listen = parse_opt_text(trimmed),
            "port" => {
                let p: u16 = trimmed
                    .parse()
                    .map_err(|_| format!("invalid port '{trimmed}'"))?;
                if p == 0 {
                    return Err("port must be between 1 and 65535".to_string());
                }
                self.port = p;
            }
            "api_key" => {
                self.api_key = if trimmed.eq_ignore_ascii_case("off") || trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            "no_key" => self.no_key = parse_bool(trimmed)?,
            "qr" => self.qr = parse_bool(trimmed)?,
            "no_discovery" => self.no_discovery = parse_bool(trimmed)?,
            "discovery_port" => {
                self.discovery_port =
                    parse_opt_i64(trimmed, Some(0), Some(65535), "discovery_port")?
                        .filter(|&n| n > 0)
                        .map(|n| n as u16);
            }
            "harness" => self.harness = parse_opt_choice(trimmed),
            _ => return Err(format!("unknown setting '{field_id}'")),
        }
        Ok(())
    }

    /// Reset a single setting back to its default value.
    pub fn reset_field(&mut self, field_id: &str) {
        let def = Self::default();
        match field_id {
            "family" => self.family = def.family,
            "model" => self.model = def.model,
            "model_path" => self.model_path = def.model_path,
            "custom_id" => self.custom_id = def.custom_id,
            "custom_label" => self.custom_label = def.custom_label,
            "served_model_name" => self.served_model_name = def.served_model_name,
            "lora" => self.lora = def.lora,
            "lora_scale" => self.lora_scale = def.lora_scale,
            "gpus" => self.gpus = def.gpus,
            "gpu_roles" => self.gpu_roles = def.gpu_roles,
            "split_engine" => self.split_engine = def.split_engine,
            "vram_mib" => self.vram_mib = def.vram_mib,
            "vram_reserve_mib" => self.vram_reserve_mib = def.vram_reserve_mib,
            "gpu_usage_limit" => self.gpu_usage_limit = def.gpu_usage_limit,
            "vram_budget" => self.vram_budget = def.vram_budget,
            "expert_vram" => self.expert_vram = def.expert_vram,
            "cpu_only" => self.cpu_only = def.cpu_only,
            "data_dir" => self.data_dir = def.data_dir,
            "engine_path" => self.engine_path = def.engine_path,
            "pack_path" => self.pack_path = def.pack_path,
            "no_mmap" => self.no_mmap = def.no_mmap,
            "context" => self.context = def.context,
            "gen" => self.gen = def.gen,
            "kv" => self.kv = def.kv,
            "ple" => self.ple = def.ple,
            "thinking" => self.thinking = def.thinking,
            "effort" => self.effort = def.effort,
            "loop_mode" => self.loop_mode = def.loop_mode,
            "kv_resident" => self.kv_resident = def.kv_resident,
            "anthropic_thinking" => self.anthropic_thinking = def.anthropic_thinking,
            "conversation_cache_min_tokens" => {
                self.conversation_cache_min_tokens = def.conversation_cache_min_tokens
            }
            "conversation_cache_slots" => {
                self.conversation_cache_slots = def.conversation_cache_slots
            }
            "vision" => self.vision = def.vision,
            "vision_mmproj" => self.vision_mmproj = def.vision_mmproj,
            "parallel" => self.parallel = def.parallel,
            "tier" => self.tier = def.tier,
            "ram_budget" => self.ram_budget = def.ram_budget,
            "expert_skip" => self.expert_skip = def.expert_skip,
            "turbo_ssd" => self.turbo_ssd = def.turbo_ssd,
            "resident_experts" => self.resident_experts = def.resident_experts,
            "prefill" => self.prefill = def.prefill,
            "expert_cache" => self.expert_cache = def.expert_cache,
            "adapt_every" => self.adapt_every = def.adapt_every,
            "pcie_frac" => self.pcie_frac = def.pcie_frac,
            "tune" => self.tune = def.tune,
            "tune_allow_small" => self.tune_allow_small = def.tune_allow_small,
            "drafting" => self.drafting = def.drafting,
            "mtp" => self.mtp = def.mtp,
            "draft_vocab" => self.draft_vocab = def.draft_vocab,
            "draft_model" => self.draft_model = def.draft_model,
            "draft_window" => self.draft_window = def.draft_window,
            "draft_conf" => self.draft_conf = def.draft_conf,
            "dfly_model" => self.dfly_model = def.dfly_model,
            "draft_tokens" => self.draft_tokens = def.draft_tokens,
            "spec" => self.spec = def.spec,
            "spec_min_p" => self.spec_min_p = def.spec_min_p,
            "suffix_draft" => self.suffix_draft = def.suffix_draft,
            "tail_skip" => self.tail_skip = def.tail_skip,
            "deterministic" => self.deterministic = def.deterministic,
            "fast_kernels" => self.fast_kernels = def.fast_kernels,
            "extra" => self.extra = def.extra,
            "show_plan" => self.show_plan = def.show_plan,
            "dry_run" => self.dry_run = def.dry_run,
            "access" => self.access = def.access,
            "listen" => self.listen = def.listen,
            "port" => self.port = def.port,
            "api_key" => self.api_key = def.api_key,
            "no_key" => self.no_key = def.no_key,
            "qr" => self.qr = def.qr,
            "no_discovery" => self.no_discovery = def.no_discovery,
            "discovery_port" => self.discovery_port = def.discovery_port,
            "harness" => self.harness = def.harness,
            _ => {}
        }
    }

    /// Build CLI arguments accepted by `Strust/cli/src/serve.rs`.
    pub fn build_serve_args(&self) -> Vec<OsString> {
        let mut out: Vec<OsString> = Vec::new();
        if let Some(ref mp) = self.model_path {
            out.push(OsString::from("--model"));
            out.push(OsString::from(mp));
        } else if let Some(ref m) = self.model {
            out.push(OsString::from("--model"));
            out.push(OsString::from(m));
        }
        if let Some(ref eng) = self.engine_path {
            out.push(OsString::from("--engine"));
            out.push(OsString::from(eng));
        }
        out.push(OsString::from("--host"));
        out.push(OsString::from(host_for(&self.access, self.listen.as_deref())));
        out.push(OsString::from("--port"));
        out.push(OsString::from(self.port.to_string()));
        if let Some(ctx) = self.context {
            out.push(OsString::from("--ctx"));
            out.push(OsString::from(ctx.to_string()));
        }
        if let Some(gen) = self.gen {
            out.push(OsString::from("--gen"));
            out.push(OsString::from(gen.to_string()));
        }
        if let Some(ref gpus) = self.gpus {
            if !gpus.is_empty() {
                let list = gpus
                    .iter()
                    .map(|g| g.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                out.push(OsString::from("--gpu"));
                out.push(OsString::from(list));
            }
        }
        if let Some(ref kv) = self.kv {
            let kv = kv.trim();
            if !kv.is_empty() {
                out.push(OsString::from("--kv"));
                out.push(OsString::from(kv));
            }
        }
        if let Some(ref name) = self.served_model_name {
            out.push(OsString::from("--served-model-name"));
            out.push(OsString::from(name));
        }
        if !self.no_key {
            if let Some(ref key) = self.api_key {
                if !key.is_empty() {
                    out.push(OsString::from("--api-key"));
                    out.push(OsString::from(key));
                }
            }
        }
        if let Some(v) = self.vram_mib {
            out.push(OsString::from("--vram-mib"));
            out.push(OsString::from(v.to_string()));
        }
        if let Some(v) = self.vram_reserve_mib {
            out.push(OsString::from("--vram-reserve-mib"));
            out.push(OsString::from(v.to_string()));
        }
        if let Some(v) = self.gpu_usage_limit {
            out.push(OsString::from("--gpu-usage-limit"));
            out.push(OsString::from(v.to_string()));
        }
        if let Some(ref lora) = self.lora {
            if !lora.is_empty() {
                out.push(OsString::from("--lora"));
                let spec = match self.lora_scale {
                    Some(scale) if (scale - 1.0).abs() > 1e-6 => format!("{lora}:{scale:.2}"),
                    _ => lora.clone(),
                };
                out.push(OsString::from(spec));
            }
        }
        let drafting_off = self
            .drafting
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("off"));
        if !drafting_off {
            if let Some(ref draft) = self.draft_model {
                if !draft.is_empty() {
                    out.push(OsString::from("--draft"));
                    out.push(OsString::from(PathBuf::from(draft).as_os_str()));
                    if let Some(w) = self.draft_window {
                        out.push(OsString::from("--draft-window"));
                        out.push(OsString::from(w.to_string()));
                    }
                    if let Some(c) = self.draft_conf {
                        out.push(OsString::from("--draft-conf"));
                        out.push(OsString::from(format!("{c:.2}")));
                    }
                }
            }
        }
        if self.cpu_only {
            out.push(OsString::from("--cpu-only"));
        }
        if self.no_mmap {
            out.push(OsString::from("--no-mmap"));
        }
        if self.no_discovery {
            out.push(OsString::from("--no-discovery"));
        } else if let Some(dp) = self.discovery_port {
            out.push(OsString::from("--discovery-port"));
            out.push(OsString::from(dp.to_string()));
        }
        if self.show_plan {
            out.push(OsString::from("--show-plan"));
        }
        if self.qr {
            out.push(OsString::from("--qr"));
        }
        if self.dry_run {
            out.push(OsString::from("--dry-run"));
        }
        out
    }

    /// Copyable `strust launch ...` command mirroring Python `settings.py:flags_text`.
    pub fn flags_text(&self, preset_name: Option<&str>) -> String {
        let mut parts = vec!["strust launch".to_string()];
        if let Some(name) = preset_name {
            parts.push(format!("--preset \"{name}\""));
        } else {
            if let (Some(label), Some(path)) = (&self.custom_label, &self.model_path) {
                parts.push(format!("--model-path \"{path}\""));
                parts.push(format!("--custom-label \"{label}\""));
            } else if let Some(cid) = &self.custom_id {
                parts.push(format!("--model {cid}"));
            } else {
                if let Some(path) = &self.model_path {
                    parts.push(format!("--model-path \"{path}\""));
                }
                if let Some(model) = &self.model {
                    let mut m = format!("--model {}", model.to_ascii_lowercase());
                    if let Some(fam) = &self.family {
                        if fam != "qwen" {
                            m.push_str(&format!(" --family {fam}"));
                        }
                    }
                    parts.push(m);
                }
            }
            if let Some(ref sn) = self.served_model_name {
                parts.push(format!("--served-model-name \"{sn}\""));
            }
            if let Some(ref lora) = self.lora {
                let spec = match self.lora_scale {
                    Some(sc) if (sc - 1.0).abs() > 1e-6 => format!("{lora}:{sc:.2}"),
                    _ => lora.clone(),
                };
                parts.push(format!("--lora \"{spec}\""));
            }
            if let Some(v) = self.vram_mib {
                parts.push(format!("--vram-mib {v}"));
            }
            if let Some(v) = self.vram_reserve_mib {
                parts.push(format!("--vram-reserve-mib {v}"));
            }
            if let Some(v) = self.gpu_usage_limit {
                parts.push(format!("--gpu-usage-limit {v}"));
            }
            if self.cpu_only {
                parts.push("--cpu-only".to_string());
            }
            if self.no_mmap {
                parts.push("--no-mmap".to_string());
            }
            if let Some(d) = &self.data_dir {
                parts.push(format!("--data-dir \"{d}\""));
            }
            if let Some(e) = &self.engine_path {
                parts.push(format!("--engine-path \"{e}\""));
            }
            if let Some(p) = &self.pack_path {
                parts.push(format!("--pack-path \"{p}\""));
            }
            if let Some(ev) = self.expert_vram {
                parts.push(format!("--expert-vram \"{ev}\""));
            }
            if let Some(dt) = self.draft_tokens {
                parts.push(format!("--draft-tokens \"{dt}\""));
            }
            if let Some(df) = &self.dfly_model {
                parts.push(format!("--dfly-model \"{df}\""));
            }
            if let Some(ref dm) = self.draft_model {
                parts.push(format!("--draft \"{dm}\""));
                if let Some(w) = self.draft_window {
                    parts.push(format!("--draft-window {w}"));
                }
                if let Some(c) = self.draft_conf {
                    parts.push(format!("--draft-conf {c:.2}"));
                }
            }
            if self.resident_experts {
                parts.push("--resident-experts".to_string());
            }
            if let Some(ctx) = self.context {
                parts.push(format!("--context {}", context_label(Some(ctx)).to_ascii_lowercase()));
            }
            if let Some(g) = self.gen {
                parts.push(format!("--gen {g}"));
            }
            if let Some(kv) = &self.kv {
                parts.push(format!("--kv {kv}"));
            }
            if let Some(ref kvr) = self.kv_resident {
                parts.push(format!("--kv-resident {kvr}"));
            }
            if let Some(v) = &self.vision {
                parts.push(format!("--vision {v}"));
            }
            if let Some(ref mp) = self.vision_mmproj {
                parts.push(format!("--mmproj \"{mp}\""));
            }
            if let Some(p) = self.parallel {
                parts.push(format!("--parallel {p}"));
            }
            if let Some(pf) = self.prefill {
                parts.push(format!("--prefill {pf}"));
            }
            if let Some(ref ec) = self.expert_cache {
                parts.push(format!("--expert-cache {ec}"));
            }
            if let Some(ae) = self.adapt_every {
                parts.push(format!("--adapt-every {ae}"));
            }
            if let Some(fr) = self.pcie_frac {
                parts.push(format!("--pcie-frac {fr:.2}"));
            }
            if let Some(m) = &self.mtp {
                parts.push(format!("--mtp {m}"));
            }
            if let Some(d) = &self.drafting {
                parts.push(format!("--drafting {d}"));
            }
            if let Some(dv) = &self.draft_vocab {
                parts.push(format!("--draft-vocab {dv}"));
            }
            if let Some(sp) = self.spec {
                parts.push(format!("--spec {sp}"));
            }
            if let Some(smp) = self.spec_min_p {
                parts.push(format!("--spec-min-p {smp:.2}"));
            }
            if self.suffix_draft {
                parts.push("--suffix-draft".to_string());
            }
            if let Some(ref ts) = self.tail_skip {
                parts.push(format!("--{ts}"));
            }
            if self.deterministic {
                parts.push("--deterministic".to_string());
            }
            if self.fast_kernels {
                parts.push("--fast-kernels".to_string());
            }
            if let Some(se) = &self.split_engine {
                parts.push(format!("--split-engine {se}"));
            }
            if let Some(th) = &self.thinking {
                parts.push(format!("--thinking {th}"));
            }
            if let Some(ef) = &self.effort {
                parts.push(format!("--effort {ef}"));
            }
            if let Some(lp) = &self.loop_mode {
                parts.push(format!("--loop {lp}"));
            }
            if let Some(ref at) = self.anthropic_thinking {
                parts.push(format!("--set anthropic-thinking={at}"));
            }
            if let Some(mt) = self.conversation_cache_min_tokens {
                parts.push(format!("--conversation-cache-min-tokens {mt}"));
            }
            if let Some(cs) = self.conversation_cache_slots {
                parts.push(format!("--conversation-cache-slots {cs}"));
            }
            if let Some(ple) = &self.ple {
                parts.push(format!("--ple {ple}"));
            }
            if let Some(tier) = &self.tier {
                if tier != "auto" {
                    parts.push(format!("--tier {tier}"));
                }
            }
            if let Some(vb) = self.vram_budget {
                parts.push(format!("--vram-budget-gib {vb}"));
            }
            if let Some(rb) = self.ram_budget {
                parts.push(format!("--ram-budget-gib {rb}"));
            }
            if self.turbo_ssd {
                parts.push("--turbo-ssd".to_string());
            }
            if let Some(es) = &self.expert_skip {
                parts.push(format!("--expert-skip {es}"));
            }
            parts.push(format!("--tune {}", self.tune));
            if self.tune_allow_small {
                parts.push("--tune-allow-small".to_string());
            }
            if self.access == "address" {
                if let Some(ref listen) = self.listen {
                    parts.push(format!("--listen {listen}"));
                } else {
                    parts.push(format!("--access {}", self.access));
                }
            } else {
                parts.push(format!("--access {}", self.access));
            }
            parts.push(format!("--port {}", self.port));
            if self.no_key {
                parts.push("--no-api-key".to_string());
            } else if self.api_key.as_deref().is_some_and(|k| !k.is_empty()) {
                parts.push("--api-key <set>".to_string());
            }
            if self.qr {
                parts.push("--qr".to_string());
            }
            if self.no_discovery {
                parts.push("--no-discovery".to_string());
            } else if let Some(dp) = self.discovery_port {
                parts.push(format!("--discovery-port {dp}"));
            }
            if self.show_plan {
                parts.push("--show-plan".to_string());
            }
            if self.dry_run {
                parts.push("--dry-run".to_string());
            }
            if let Some(ref roles) = self.gpu_roles {
                let mut pairs: Vec<(i64, &str)> = roles
                    .iter()
                    .map(|(k, v)| (k.parse::<i64>().unwrap_or(0), v.as_str()))
                    .collect();
                pairs.sort_by_key(|(i, _)| *i);
                parts.push(format!(
                    "--gpu-roles {}",
                    pairs
                        .into_iter()
                        .map(|(i, v)| format!("{i}={v}"))
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            } else if let Some(ref gpus) = self.gpus {
                parts.push(format!(
                    "--gpu {}",
                    gpus.iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ));
            }
        }
        for (k, v) in &self.extra {
            if k == "STRATA_INK_TAIL_SKIP" && (v == "turbo" || v == "turbo-max") {
                parts.push(format!("--{v}"));
                continue;
            }
            if k == "STRATA_DETERMINISTIC" && v == "1" {
                parts.push("--deterministic".to_string());
                continue;
            }
            if k == "STRATA_INK_FAST_KERNELS" && v == "1" {
                parts.push("--fast-kernels".to_string());
                continue;
            }
            let key = k.strip_prefix("--").unwrap_or(k);
            if v.is_empty() {
                parts.push(format!("--set {key}"));
            } else {
                parts.push(format!("--set {key}={v}"));
            }
        }
        parts.join(" ")
    }

    /// Recommend-never-force notices mirroring Python `settings.py` checks.
    pub fn validate(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        if !ACCESS_KINDS.contains(&self.access.as_str()) {
            out.push(Notice::error(
                format!("'{}' is not a way to share Strata.", self.access),
                format!("Choose one of: {}.", ACCESS_KINDS.join(", ")),
            ));
        }
        if self.port == 0 {
            out.push(Notice::error(
                "Port 0 does not exist.",
                "Use a number from 1 to 65535, for example 8080.",
            ));
        } else if self.port < 1024 {
            out.push(Notice::warn(
                format!("Port {} is below 1024; on many systems only an administrator can bind it.", self.port),
                "8080 works without special rights.",
            ));
        }
        if self.access != "local" && self.api_key.as_deref().map_or(true, str::is_empty) {
            if self.access == "cloudflare" {
                out.push(Notice::warn(NO_KEY_PUBLIC, "Add an API key in Access."));
            } else if self.no_key {
                out.push(Notice::warn(NO_KEY_NETWORK, "Unset no_key to require an API key."));
            } else {
                out.push(Notice::warn(
                    format!("{} without an API key lets anyone who can reach it use your model.", access_label(&self.access)),
                    "Add an API key in Access.",
                ));
            }
        }
        if let Some(ctx) = self.context {
            if ctx > 262_144 {
                out.push(Notice::warn(
                    format!("{} is more than standard 256K training context.", context_label(Some(ctx))),
                    "RoPE scaling may reduce answer reliability.",
                ));
            }
        }
        if let Some(p) = self.parallel {
            let cap = max_parallel(self.family.as_deref(), None);
            if p > cap {
                out.push(Notice::warn(
                    format!("{p} requests at once is above typical cap ({cap}) for this model."),
                    "Extra requests wait in queue or use more KV memory.",
                ));
            }
        }
        if self.turbo_ssd {
            out.push(Notice::warn(TURBO_SSD_NOTE, ""));
        }
        out
    }
}

fn bool_word(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

pub fn access_label(kind: &str) -> &'static str {
    match kind {
        "local" => "This computer only",
        "lan" => "My local network",
        "address" => "One address only",
        "cloudflare" => "Cloudflare tunnel",
        "tailscale" => "Tailscale",
        _ => "Unknown",
    }
}

/// Port of `access.py:host_for`.
pub fn host_for(access: &str, listen: Option<&str>) -> String {
    if access == "address" {
        if let Some(addr) = listen.filter(|s| !s.trim().is_empty()) {
            return addr.trim().to_string();
        }
    }
    if matches!(access, "local" | "cloudflare") {
        "127.0.0.1".to_string()
    } else {
        "0.0.0.0".to_string()
    }
}

/// Port of `access.py:mask_key`.
pub fn mask_key(key: Option<&str>) -> String {
    match key.filter(|s| !s.is_empty()) {
        None => "off".to_string(),
        Some(k) if k.chars().count() > 12 => {
            let prefix: String = k.chars().take(10).collect();
            format!("{prefix}{}", "•".repeat(8))
        }
        Some(_) => "•".repeat(8),
    }
}

/// Port of `settings.py:fit_parallel`.
pub fn fit_parallel(vram_gb: f64) -> u32 {
    for &(floor, n) in PARALLEL_BY_VRAM {
        if vram_gb >= floor - 0.5 {
            return n;
        }
    }
    1
}

/// Port of `settings.py:max_parallel`.
pub fn max_parallel(family: Option<&str>, vendor: Option<&str>) -> u32 {
    match family.unwrap_or("") {
        "inkling-2-mini" | "inkling2" => INKLING_MAX_PARALLEL,
        "hy4-flash" | "ling-3.2-air" | "nemochonk" => 1,
        _ => match vendor.unwrap_or("").to_ascii_lowercase().as_str() {
            "nvidia" | "amd" | "cuda" | "hip" => 16,
            _ => 8,
        },
    }
}

/// Port of `settings.py:parse_context`: `128k`, `128K`, `131072`, `1m` -> tokens.
pub fn parse_context(text: &str) -> Result<u32, String> {
    let raw: String = text
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | ','))
        .collect();
    if raw.is_empty() {
        return Err("empty context size".to_string());
    }
    let (num_part, mult) = if let Some(s) = raw.strip_suffix('k') {
        (s, 1024.0)
    } else if let Some(s) = raw.strip_suffix('m') {
        (s, 1024.0 * 1024.0)
    } else {
        (raw.as_str(), 1.0)
    };
    let value: f64 = num_part
        .parse()
        .map_err(|_| format!("'{text}' is not a context size. Use tokens or 32k, 64k, 128k, 256k."))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("'{text}' is not a valid context size."));
    }
    let n = (value * mult).round() as u64;
    if n < 1024 {
        return Err(format!(
            "A context of {n} tokens is too small to be useful; minimum is 1024."
        ));
    }
    if n > u32::MAX as u64 {
        return Err(format!("Context size {n} is too large."));
    }
    Ok(n as u32)
}

/// Port of `settings.py:context_label`.
pub fn context_label(tokens: Option<u32>) -> String {
    let Some(t) = tokens else {
        return "default".to_string();
    };
    if t >= 1_048_576 && t % 1_048_576 == 0 {
        format!("{}M", t / 1_048_576)
    } else if t % 1024 == 0 {
        format!("{}K", t / 1024)
    } else if t >= 1000 {
        format!("{}K", (t as f64 / 1000.0))
    } else {
        t.to_string()
    }
}

/// Port of `settings.py:words_for`.
pub fn words_for(tokens: u32) -> String {
    let words = tokens as f64 * 0.75;
    let digits = (words.max(1.0) as u64).to_string().len();
    let mag = 10_f64.powi(digits.saturating_sub(2) as i32);
    let rounded = (words / mag).round() * mag;
    format!("about {} words", format_commas(rounded as u64))
}

fn format_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Port of `settings.py:split_setting`: `prefill=65536`, `--prefill=65536`, `STRATA_PIN_BY_NEED=1`.
pub fn split_setting(text: &str) -> Result<(String, String), String> {
    let (raw_key, raw_val) = match text.split_once('=') {
        Some((k, v)) => (k.trim(), v.trim()),
        None => (text.trim(), ""),
    };
    if raw_key.is_empty() {
        return Err("an empty setting name".to_string());
    }
    let has_upper = raw_key.chars().any(|c| c.is_ascii_uppercase());
    let valid_env = has_upper
        && raw_key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && raw_key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid_env {
        return Ok((raw_key.to_string(), raw_val.to_string()));
    }
    let flag = raw_key
        .strip_prefix("--")
        .unwrap_or(raw_key)
        .replace('_', "-");
    let valid_flag = flag
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase())
        && flag
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid_flag {
        return Err(format!(
            "'{text}' is not a setting name. Write it like prefill=65536 or STRATA_PIN_BY_NEED=1."
        ));
    }
    Ok((format!("--{flag}"), raw_val.to_string()))
}

/// Port of `settings.py:slug` for safe preset filenames and profile IDs.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '_');
    let mut s = if trimmed.is_empty() {
        "launch".to_string()
    } else {
        trimmed.to_string()
    };
    if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        s.insert(0, 'l');
    }
    s.chars().take(48).collect()
}

/// Port of `params.py:plain_description`.
pub fn plain_param_description(name: &str, fallback: &str) -> String {
    if let Some((_, desc)) = PLAIN_PARAMS.iter().find(|(k, _)| *k == name) {
        return (*desc).to_string();
    }
    let cleaned = fallback.trim().trim_matches(|c: char| matches!(c, ' ' | ':' | ';' | ',' | '-'));
    if cleaned.is_empty() {
        return "An engine setting (the engine's help has no sentence for it).".to_string();
    }
    let mut chars = cleaned.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Port of `params.py:argv_to_dict`.
pub fn argv_to_map(argv: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut i = 0;
    while i < argv.len() {
        let tok = &argv[i];
        if tok.starts_with("--") {
            if let Some(next) = argv.get(i + 1) {
                if !next.starts_with("--") {
                    out.insert(tok.clone(), next.clone());
                    i += 2;
                    continue;
                }
            }
            out.insert(tok.clone(), String::new());
        }
        i += 1;
    }
    out
}

/// Port of `params.py:parse_help`.
pub fn parse_engine_help(text: &str) -> Vec<EngineParam> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, EngineParam> = HashMap::new();
    let mut current: Option<String> = None;

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("  --") {
            if let Some(name_end) = rest.find(|c: char| c == ' ' || c == '\t') {
                let flag = format!("--{}", &rest[..name_end]);
                let after = &rest[name_end..];
                let gap_len = after.chars().take_while(|c| *c == ' ').count();
                let body = after.trim();
                let (meta, desc) = if gap_len == 1 {
                    if let Some(pos) = body.find("  ") {
                        (body[..pos].trim().to_string(), body[pos..].trim().to_string())
                    } else {
                        (body.to_string(), String::new())
                    }
                } else {
                    (String::new(), body.to_string())
                };
                let entry = map.entry(flag.clone()).or_insert_with(|| {
                    order.push(flag.clone());
                    EngineParam {
                        name: flag.clone(),
                        is_env: false,
                        metavar: String::new(),
                        description: String::new(),
                        help_default: None,
                        experimental: false,
                        values: Vec::new(),
                    }
                });
                if entry.metavar.is_empty() && !meta.is_empty() {
                    entry.metavar = meta.clone();
                }
                if meta.contains('|') {
                    for v in meta.split('|') {
                        let vs = v.trim();
                        if !vs.is_empty() && !entry.values.iter().any(|x| x == vs) {
                            entry.values.push(vs.to_string());
                        }
                    }
                    entry.values.sort();
                }
                if !desc.is_empty() {
                    if !entry.description.is_empty() {
                        entry.description.push(' ');
                    }
                    entry.description.push_str(&desc);
                }
                current = Some(flag);
            } else {
                let flag = format!("--{}", rest.trim());
                map.entry(flag.clone()).or_insert_with(|| {
                    order.push(flag.clone());
                    EngineParam {
                        name: flag.clone(),
                        is_env: false,
                        metavar: String::new(),
                        description: String::new(),
                        help_default: None,
                        experimental: false,
                        values: Vec::new(),
                    }
                });
                current = Some(flag);
            }
        } else if line.starts_with("    ") && !line.trim().is_empty() {
            if let Some(ref cur) = current {
                if let Some(entry) = map.get_mut(cur) {
                    if !entry.description.is_empty() {
                        entry.description.push(' ');
                    }
                    entry.description.push_str(line.trim());
                }
            }
        } else if line.trim().is_empty() {
            current = None;
        }
    }

    order
        .into_iter()
        .filter_map(|k| map.remove(&k))
        .map(|mut p| {
            let low = p.description.to_ascii_lowercase();
            p.experimental = low.contains("experimental")
                || low.contains("diagnostic")
                || low.contains("a/b arm")
                || low.contains("fault injection")
                || low.contains("oracle");
            if let Some(idx) = low.find("(default:") {
                if let Some(end) = p.description[idx..].find(')') {
                    let raw_def = p.description[idx + 9..idx + end].trim();
                    if !raw_def.is_empty() {
                        p.help_default = Some(raw_def.to_string());
                    }
                }
            }
            p
        })
        .collect()
}

/// Generate a local bearer API key (`sk-strata-...`) matching Strata's `access.py:new_key` format.
pub fn generate_api_key() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = nanos ^ pid.rotate_left(17) ^ c.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    let y = x.rotate_left(29) ^ nanos.wrapping_mul(0x517c_c1b7_2722_0a95);
    format!("sk-strata-{x:016x}{:08x}", y & 0xffff_ffff)
}

/// Live copy-ready coding harness connection snippet (ported from `harness.py`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessSnippet {
    pub id: &'static str,
    pub title: &'static str,
    pub target_file: &'static str,
    pub base_url: String,
    pub model: String,
    pub api_key_display: String,
    pub snippet: String,
}

fn compact_at(ctx: u32) -> u32 {
    let input_limit = ctx.saturating_sub(OUTPUT_CAP).max(1024);
    let tested_limit = TESTED_CONTEXT - OUTPUT_CAP;
    COMPACT_AT.max(((input_limit as u64 * COMPACT_AT as u64) / tested_limit as u64) as u32)
}

fn output_cap(ctx: u32) -> u32 {
    OUTPUT_CAP.max(ctx / 8)
}

/// Build a copy-ready connection snippet for Menu 9 (`Access`) matching `strata_cli/launch/harness.py`.
pub fn harness_connection_snippet(
    harness_id: Option<&str>,
    url_root: &str,
    model: &str,
    api_key: Option<&str>,
    no_key: bool,
    context: Option<u32>,
) -> HarnessSnippet {
    let root = url_root.trim().trim_end_matches('/');
    let root = root
        .strip_suffix("/v1")
        .or_else(|| root.strip_suffix("/V1"))
        .unwrap_or(root)
        .trim_end_matches('/');
    let base_v1 = format!("{root}/v1");
    let model_name = if model.trim().is_empty() {
        "strata"
    } else {
        model.trim()
    };
    let key_display = if no_key || api_key.as_deref().is_none_or(str::is_empty) {
        PLACEHOLDER_KEY.to_string()
    } else {
        mask_key(api_key)
    };
    let ctx = context.unwrap_or(TESTED_CONTEXT);
    let out_cap = output_cap(ctx);
    let compact = compact_at(ctx);
    let id_norm = harness_id
        .unwrap_or("openai")
        .trim()
        .to_ascii_lowercase();

    match id_norm.as_str() {
        "claude-code" | "claude" => HarnessSnippet {
            id: "claude-code",
            title: "Claude Code",
            target_file: "~/.claude/settings.json",
            base_url: root.to_string(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "ANTHROPIC_BASE_URL={root} \\\nANTHROPIC_AUTH_TOKEN={key_display} \\\nANTHROPIC_MODEL={model_name} \\\nCLAUDE_CODE_MAX_CONTEXT_TOKENS={ctx} CLAUDE_CODE_MAX_OUTPUT_TOKENS={out_cap} claude"
            ),
        },
        "codex" => HarnessSnippet {
            id: "codex",
            title: "Codex",
            target_file: "~/.codex/config.toml",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "model = \"{model_name}\"  model_provider = \"strata\"  model_auto_compact_token_limit = {compact}\n[model_providers.strata]  base_url = \"{base_v1}\"  wire_api = \"responses\"  env_key = \"STRATA_API_KEY\"\nexport STRATA_API_KEY={key_display}"
            ),
        },
        "opencode" => HarnessSnippet {
            id: "opencode",
            title: "OpenCode",
            target_file: "~/.config/opencode/opencode.json",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "{{\"model\":\"strata/{model_name}\",\"providers\":{{\"strata\":{{\"settings\":{{\"baseURL\":\"{base_v1}\",\"apiKey\":\"{key_display}\"}}}}}}}}"
            ),
        },
        "cline" => HarnessSnippet {
            id: "cline",
            title: "Cline",
            target_file: "~/.cline/strata-provider.json",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "{{\"apiProvider\":\"openai\",\"openAiBaseUrl\":\"{base_v1}\",\"openAiApiKey\":\"{key_display}\",\"openAiModelId\":\"{model_name}\",\"contextWindow\":{ctx},\"maxTokens\":{out_cap}}}"
            ),
        },
        "roo-code" => HarnessSnippet {
            id: "roo-code",
            title: "Roo Code",
            target_file: "VS Code Roo Code settings",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "Provider: OpenAI Compatible  Base URL: {base_v1}\nModel ID: {model_name}  API Key: {key_display}  Context: {ctx}"
            ),
        },
        "continue" => HarnessSnippet {
            id: "continue",
            title: "Continue",
            target_file: "~/.continue/config.yaml",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "models:\n  - name: {model_name}\n    provider: openai\n    apiBase: {base_v1}\n    apiKey: {key_display}"
            ),
        },
        "aider" => HarnessSnippet {
            id: "aider",
            title: "Aider",
            target_file: "CLI / ~/.aider.conf.yml",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "OPENAI_API_BASE={base_v1} OPENAI_API_KEY={key_display} \\\naider --model openai/{model_name}"
            ),
        },
        "cursor" => HarnessSnippet {
            id: "cursor",
            title: "Cursor",
            target_file: "Cursor Settings → Models",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "Override OpenAI Base URL: {base_v1}\nModel Name: {model_name}  API Key: {key_display}"
            ),
        },
        "omp" | "oh-my-pi" => HarnessSnippet {
            id: "omp",
            title: "oh-my-pi (omp)",
            target_file: "~/.omp/agent/models.yml",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "providers:\n  strata: {{ baseUrl: {base_v1}, api: openai-completions, model: {model_name} }}"
            ),
        },
        "pi" => HarnessSnippet {
            id: "pi",
            title: "pi (pi.dev)",
            target_file: "~/.pi/agent/models.json",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "{{\"defaultProvider\":\"strata\",\"baseUrl\":\"{base_v1}\",\"apiKey\":\"{key_display}\",\"defaultModel\":\"{model_name}\"}}"
            ),
        },
        "hermes" | "hermes-agent" => HarnessSnippet {
            id: "hermes",
            title: "Hermes Agent",
            target_file: "~/.hermes/config.yaml",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "model: {{ default: {model_name}, provider: lmstudio, base_url: {base_v1}, context_length: {ctx} }}"
            ),
        },
        "openclaw" => HarnessSnippet {
            id: "openclaw",
            title: "OpenClaw",
            target_file: "~/.openclaw/openclaw.json",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "{{\"baseUrl\":\"{base_v1}\",\"apiKey\":\"{key_display}\",\"primary\":\"strata/{model_name}\"}}"
            ),
        },
        "deepseek-harness" | "dsh" => HarnessSnippet {
            id: "deepseek-harness",
            title: "DeepSeek Harness",
            target_file: "Built into Strata app",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "Built-in bridge -> base_url={base_v1}  model={model_name}  api_key={key_display}"
            ),
        },
        _ => HarnessSnippet {
            id: "openai",
            title: "OpenAI-compatible",
            target_file: "Any OpenAI v1 client",
            base_url: base_v1.clone(),
            model: model_name.to_string(),
            api_key_display: key_display.clone(),
            snippet: format!(
                "base_url = \"{base_v1}\"   model = \"{model_name}\"   api_key = \"{key_display}\"\ncurl {base_v1}/chat/completions -H \"Authorization: Bearer {key_display}\" -d '{{\"model\":\"{model_name}\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}]}}'"
            ),
        },
    }
}

/// Port of `params.py:check_name`.
pub fn check_param_name(name: &str, known_flags: &[String]) -> Option<String> {
    if !name.starts_with("--") || known_flags.is_empty() {
        return None;
    }
    if known_flags.iter().any(|f| f == name) {
        return None;
    }
    Some(format!(
        "This engine does not list {name}. It is kept as you typed it; a newer engine may know it."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_exact_nine_menus_in_python_order() {
        let secs = PresetConfig::sections();
        let ids: Vec<&str> = secs.iter().map(|s| s.id).collect();
        let titles: Vec<&str> = secs.iter().map(|s| s.title).collect();
        assert_eq!(secs.len(), 9);
        assert_eq!(
            ids,
            vec!["model", "cards", "folder", "context", "extras", "parallel", "tuning", "advanced", "access"]
        );
        assert_eq!(
            titles,
            vec!["Model", "Cards", "Folder", "Context", "Extras", "Parallel", "Tuning", "Advanced", "Access"]
        );
        // Backwards-compatible alias for Menu 5 ("pictures" -> "extras").
        assert_eq!(PresetConfig::section("pictures").unwrap().id, "extras");
        assert_eq!(PresetConfig::section("extras").unwrap().title, "Extras");
        let extras_fields: Vec<&str> = secs[4].fields.iter().map(|f| f.id).collect();
        assert_eq!(
            extras_fields,
            vec!["vision", "vision_mmproj", "draft_model", "draft_conf", "lora", "lora_scale"]
        );
        // Family is auto-inferred / kept on PresetConfig, not cluttered into Menu 1 UI.
        assert!(!secs[0].fields.iter().any(|f| f.id == "family"));
        assert_eq!(secs[0].fields[0].id, "model");
        assert_eq!(secs[0].fields[0].label, "Model select");
        // Harness connect lives post-launch in Monitor [7] Connect; kept on PresetConfig for JSON compat.
        assert!(!secs[8].fields.iter().any(|f| f.id == "harness"));
        let compat: PresetConfig = serde_json::from_str(r#"{"harness":"claude-code"}"#).unwrap();
        assert_eq!(compat.harness.as_deref(), Some("claude-code"));
        // Default context is 32K (32768) — KV cache grows lazily in 16K chunks so experts stay on GPU.
        assert_eq!(PresetConfig::default().context, Some(32768));
    }

    #[test]
    fn cycle_toggle_and_set_value_work_across_kinds() {
        let mut cfg = PresetConfig::default();
        assert_eq!(cfg.get_display("cpu_only"), "off");
        assert_eq!(cfg.cycle_or_toggle("cpu_only", 1).unwrap(), "on");
        assert!(cfg.cpu_only);

        assert_eq!(cfg.get_display("tune"), "skip");
        assert_eq!(cfg.cycle_or_toggle("tune", 1).unwrap(), "quick (~20 min)".split(' ').next().unwrap());
        assert_eq!(cfg.tune, "quick");

        cfg.set_value("context", "128k").unwrap();
        assert_eq!(cfg.context, Some(131_072));
        assert_eq!(cfg.get_display("context"), "128K");

        cfg.set_value("extra", "prefill=65536, STRATA_PIN_BY_NEED=1")
            .unwrap();
        assert_eq!(cfg.extra.get("--prefill").map(String::as_str), Some("65536"));
        assert_eq!(
            cfg.extra.get("STRATA_PIN_BY_NEED").map(String::as_str),
            Some("1")
        );

        assert!(cfg.set_value("port", "0").is_err());
        assert!(cfg.set_value("access", "telepathy").is_err());
    }

    #[test]
    fn build_serve_args_emits_strust_serve_flags() {
        let mut cfg = PresetConfig::default();
        cfg.model_path = Some("models/minicpm5.gguf".to_string());
        cfg.draft_model = Some("models/dspark.gguf".to_string());
        cfg.draft_window = Some(7);
        cfg.draft_conf = Some(0.5);
        cfg.lora = Some("models/loras/pi".to_string());
        cfg.lora_scale = Some(0.8);
        cfg.access = "lan".to_string();
        cfg.port = 9090;
        cfg.api_key = Some("sk-strata-secret123456".to_string());
        cfg.qr = true;

        let args: Vec<String> = cfg
            .build_serve_args()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["--model", "models/minicpm5.gguf"]));
        assert!(args.windows(2).any(|w| w == ["--host", "0.0.0.0"]));
        assert!(args.windows(2).any(|w| w == ["--port", "9090"]));
        assert!(args.windows(2).any(|w| w == ["--draft", "models/dspark.gguf"]));
        assert!(args.windows(2).any(|w| w == ["--draft-window", "7"]));
        assert!(args.windows(2).any(|w| w == ["--draft-conf", "0.50"]));
        assert!(args.windows(2).any(|w| w == ["--lora", "models/loras/pi:0.80"]));
        assert!(args.windows(2).any(|w| w == ["--api-key", "sk-strata-secret123456"]));
        assert!(args.iter().any(|a| a == "--qr"));
        assert!(!args.iter().any(|a| a == "--gpu"));
        assert!(!args.iter().any(|a| a == "--kv"));

        cfg.gpus = Some(vec![0]);
        cfg.kv = Some("k8v4".to_string());
        let args_with_gpu_kv: Vec<String> = cfg
            .build_serve_args()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args_with_gpu_kv.windows(2).any(|w| w == ["--gpu", "0"]));
        assert!(args_with_gpu_kv.windows(2).any(|w| w == ["--kv", "k8v4"]));

        cfg.gpus = Some(vec![0, 1]);
        cfg.kv = Some("  ".to_string());
        let args_multi_gpu: Vec<String> = cfg
            .build_serve_args()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args_multi_gpu.windows(2).any(|w| w == ["--gpu", "0,1"]));
        assert!(!args_multi_gpu.iter().any(|a| a == "--kv"));
    }

    #[test]
    fn parse_context_and_slug_and_mask_key_match_python() {
        assert_eq!(parse_context("128k").unwrap(), 131_072);
        assert_eq!(parse_context("1M").unwrap(), 1_048_576);
        assert_eq!(context_label(Some(131_072)), "128K");
        assert_eq!(context_label(Some(1_048_576)), "1M");
        assert_eq!(slug("My Fast 128K Preset!"), "my-fast-128k-preset");
        assert_eq!(slug("42-test"), "l42-test");
        assert_eq!(mask_key(None), "off");
        assert_eq!(mask_key(Some("sk-strata-abcdefghijkl")), "sk-strata-••••••••");
    }

    #[test]
    fn validates_access_and_turbo_ssd_notices() {
        let mut cfg = PresetConfig::default();
        cfg.access = "cloudflare".to_string();
        cfg.turbo_ssd = true;
        let notices = cfg.validate();
        assert!(notices.iter().any(|n| n.text.contains("No API key")));
        assert!(notices.iter().any(|n| n.text.contains("--turbo-ssd")));
    }

    #[test]
    fn parses_engine_help_flags() {
        let sample = concat!(
            "  --kv FORMAT      KV cache format (default: int8)\n",
            "  --exp-arm        Experimental A/B arm for testing\n",
            "                   continued description\n",
        );
        let params = parse_engine_help(sample);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].name, "--kv");
        assert_eq!(params[0].help_default.as_deref(), Some("int8"));
        assert!(params[1].experimental);
        assert!(params[1].description.contains("continued description"));
    }

    #[test]
    fn exposes_extended_inner_options_and_flags_text() {
        let mut cfg = PresetConfig::default();
        cfg.set_value("kv_resident", "4096").unwrap();
        cfg.set_value("anthropic_thinking", "on_request").unwrap();
        cfg.set_value("conversation_cache_min_tokens", "2048").unwrap();
        cfg.set_value("conversation_cache_slots", "8").unwrap();
        cfg.set_value("prefill", "4096").unwrap();
        cfg.set_value("spec", "6").unwrap();
        cfg.set_value("spec_min_p", "0.4").unwrap();
        cfg.set_value("suffix_draft", "on").unwrap();
        cfg.set_value("deterministic", "on").unwrap();
        cfg.set_value("tail_skip", "turbo").unwrap();
        cfg.set_value("vision_mmproj", "models/mmproj.gguf").unwrap();
        cfg.set_value("harness", "claude-code").unwrap();

        let txt = cfg.flags_text(None);
        assert!(txt.starts_with("strust launch"));
        assert_eq!(
            cfg.flags_text(Some("Preset 23")),
            "strust launch --preset \"Preset 23\""
        );
        assert!(txt.contains("--kv-resident 4096"));
        assert!(txt.contains("--conversation-cache-min-tokens 2048"));
        assert!(txt.contains("--conversation-cache-slots 8"));
        assert!(txt.contains("--prefill 4096"));
        assert!(txt.contains("--spec 6"));
        assert!(txt.contains("--spec-min-p 0.40"));
        assert!(txt.contains("--suffix-draft"));
        assert!(txt.contains("--deterministic"));
        assert!(txt.contains("--turbo"));
        assert!(txt.contains("--mmproj \"models/mmproj.gguf\""));
        assert_eq!(cfg.get_display("harness"), "Claude Code");

        let snip = harness_connection_snippet(
            Some("claude-code"),
            "http://127.0.0.1:8080/v1",
            "minicpm5-q4",
            None,
            false,
            Some(32768),
        );
        // Claude Code expects root URL without trailing /v1.
        assert_eq!(snip.base_url, "http://127.0.0.1:8080");
        assert!(snip.snippet.contains("ANTHROPIC_BASE_URL=http://127.0.0.1:8080"));
        assert!(snip.snippet.contains("ANTHROPIC_AUTH_TOKEN=strata-local"));

        let oai = harness_connection_snippet(
            Some("openai"),
            "http://127.0.0.1:8080",
            "minicpm5-q4",
            Some("sk-strata-1234567890abcdef"),
            false,
            Some(32768),
        );
        assert_eq!(oai.base_url, "http://127.0.0.1:8080/v1");
        assert!(oai.api_key_display.starts_with("sk-strata-"));
        assert!(oai.api_key_display.contains("••••••••"));

        let key = generate_api_key();
        assert!(key.starts_with("sk-strata-"));
        assert!(key.len() > 24);
    }
}
