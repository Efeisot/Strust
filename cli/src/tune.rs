//! Native Rust implementation of `strust tune`.
//!
//! Reference Python command: `terminal/strata_cli/tune_commands.py`.
//! Runs bounded `strata-minicpm5 --bench` candidate sweeps, persists durable job
//! evidence under `~/.config/strata/tune-jobs/<job_id>.json`, and applies/rolls
//! back winning configs into `tui_store::PresetStore`.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::extra_cmds::{
    atomic_write_private, default_config_dir, parse_bench_output, parse_gpu_limit,
    should_delegate_to_strata, timestamp_iso, timestamp_slug, BenchMetrics,
};
use crate::serve;
use crate::tui_catalog;
use crate::tui_settings::PresetConfig;
use crate::tui_store::{self, Preset, PresetStore};

// ---------------------------------------------------------------------------
// Storage paths
// ---------------------------------------------------------------------------

/// Directory holding durable tune job JSON records (`$STRATA_TUNE_JOBS_DIR` or `~/.config/strata/tune-jobs`).
pub fn tune_jobs_dir() -> PathBuf {
    if let Some(explicit) = env::var_os("STRATA_TUNE_JOBS_DIR")
        .or_else(|| env::var_os("STRATA_TUNE_DIR"))
    {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    default_config_dir().join("tune-jobs")
}

fn backup_file_path(jobs_dir: &Path) -> PathBuf {
    jobs_dir.join("last_backup.json")
}

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TuneCandidate {
    pub id: String,
    pub label: String,
    pub use_draft: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_window: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft_conf: Option<f64>,
    pub gpu_usage_limit: u8,
    pub desktop_safe: bool,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TuneMode {
    #[default]
    Quick,
    Thorough,
}

impl TuneMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TuneMode::Quick => "quick",
            TuneMode::Thorough => "thorough",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quick" => Ok(TuneMode::Quick),
            "thorough" => Ok(TuneMode::Thorough),
            other => Err(format!(
                "invalid --mode '{other}' (expected quick or thorough)"
            )),
        }
    }

    pub fn default_prompt_tokens(self) -> u32 {
        match self {
            TuneMode::Quick => 256,
            TuneMode::Thorough => 512,
        }
    }

    pub fn default_gen(self) -> u32 {
        match self {
            TuneMode::Quick => 64,
            TuneMode::Thorough => 128,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TunePlan {
    pub schema_version: u32,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub prompt_tokens: u32,
    pub gen: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ctx: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_reserve_mib: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_ram: Option<u8>,
    pub candidates: Vec<TuneCandidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TuneTrial {
    pub candidate: TuneCandidate,
    pub status: String, // "ok" | "skipped" | "failed"
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<BenchMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vs_baseline_tg_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TuneJob {
    pub schema_version: u32,
    pub job_id: String,
    pub created_at: String,
    pub status: String, // "completed" | "failed"
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub prompt_tokens: u32,
    pub gen: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ctx: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_reserve_mib: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    pub trials: Vec<TuneTrial>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner_tg_tok_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain_vs_baseline_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetBackup {
    pub schema_version: u32,
    pub saved_at: String,
    pub job_id: String,
    pub preset_name: String,
    pub existed_before: bool,
    pub previous_active: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_preset: Option<Preset>,
}

// ---------------------------------------------------------------------------
// Candidate sweep construction & winner selection
// ---------------------------------------------------------------------------

pub fn build_candidates(has_draft: bool) -> Vec<TuneCandidate> {
    let draft_skip = if has_draft {
        None
    } else {
        Some("no local DSpark/draft GGUF found".to_string())
    };
    vec![
        TuneCandidate {
            id: "baseline-100".to_string(),
            label: "Baseline (no draft, 100%)".to_string(),
            use_draft: false,
            draft_window: None,
            draft_conf: None,
            gpu_usage_limit: 100,
            desktop_safe: false,
            available: true,
            skip_reason: None,
        },
        TuneCandidate {
            id: "dspark-w7-c05-100".to_string(),
            label: "DSpark win=7 conf=0.50 (100%)".to_string(),
            use_draft: true,
            draft_window: Some(7),
            draft_conf: Some(0.5),
            gpu_usage_limit: 100,
            desktop_safe: false,
            available: has_draft,
            skip_reason: draft_skip.clone(),
        },
        TuneCandidate {
            id: "dspark-w4-c05-100".to_string(),
            label: "DSpark win=4 conf=0.50 (100%)".to_string(),
            use_draft: true,
            draft_window: Some(4),
            draft_conf: Some(0.5),
            gpu_usage_limit: 100,
            desktop_safe: false,
            available: has_draft,
            skip_reason: draft_skip.clone(),
        },
        TuneCandidate {
            id: "dspark-w7-c05-85".to_string(),
            label: "DSpark win=7 conf=0.50 (85% desktop-safe)".to_string(),
            use_draft: true,
            draft_window: Some(7),
            draft_conf: Some(0.5),
            gpu_usage_limit: 85,
            desktop_safe: true,
            available: has_draft,
            skip_reason: draft_skip,
        },
    ]
}

pub fn build_candidates_for_mode(has_draft: bool, mode: TuneMode) -> Vec<TuneCandidate> {
    let all = build_candidates(has_draft);
    match mode {
        TuneMode::Thorough => all,
        TuneMode::Quick => all
            .into_iter()
            .filter(|c| matches!(c.id.as_str(), "baseline-100" | "dspark-w7-c05-100" | "dspark-w7-c05-85"))
            .collect(),
    }
}

pub fn build_candidate_args_with_reserve(
    model: &Path,
    draft: Option<&Path>,
    candidate: &TuneCandidate,
    prompt_tokens: u32,
    gen: u32,
    ctx: Option<u32>,
    vram_reserve_mib: Option<u32>,
) -> Vec<OsString> {
    let mut out = vec![
        OsString::from("--model"),
        model.as_os_str().to_os_string(),
        OsString::from("--bench"),
        OsString::from("--prompt-tokens"),
        OsString::from(prompt_tokens.to_string()),
        OsString::from("--gen"),
        OsString::from(gen.to_string()),
        OsString::from("--gpu-usage-limit"),
        OsString::from(candidate.gpu_usage_limit.to_string()),
    ];
    if let Some(c) = ctx {
        out.push(OsString::from("--ctx"));
        out.push(OsString::from(c.to_string()));
    }
    if let Some(reserve) = vram_reserve_mib {
        out.push(OsString::from("--vram-reserve-mib"));
        out.push(OsString::from(reserve.to_string()));
    }
    if candidate.use_draft {
        if let Some(d) = draft {
            out.push(OsString::from("--draft"));
            out.push(d.as_os_str().to_os_string());
        }
        if let Some(w) = candidate.draft_window {
            out.push(OsString::from("--draft-window"));
            out.push(OsString::from(w.to_string()));
        }
        if let Some(conf) = candidate.draft_conf {
            out.push(OsString::from("--draft-conf"));
            out.push(OsString::from(format!("{conf}")));
        }
    }
    out
}

pub fn build_candidate_args(
    model: &Path,
    draft: Option<&Path>,
    candidate: &TuneCandidate,
    prompt_tokens: u32,
    gen: u32,
    ctx: Option<u32>,
) -> Vec<OsString> {
    build_candidate_args_with_reserve(model, draft, candidate, prompt_tokens, gen, ctx, None)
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

fn pct_gain(base: f64, val: f64) -> Option<f64> {
    if !base.is_finite() || base <= 0.0 {
        return None;
    }
    Some(round1(((val - base) / base) * 100.0))
}

/// Annotate each successful trial with `vs_baseline_tg_pct` and return the index of the fastest
/// candidate (highest `tg_tok_s`, tie-breaking on `pp_tok_s`).
pub fn finalize_trials(trials: &mut [TuneTrial]) -> Option<usize> {
    let baseline_tg = trials
        .iter()
        .find(|t| t.candidate.id == "baseline-100" && t.status == "ok")
        .and_then(|t| t.metrics.as_ref())
        .map(|m| m.tg_tok_s);

    if let Some(base) = baseline_tg {
        for t in trials.iter_mut() {
            if let Some(ref m) = t.metrics {
                t.vs_baseline_tg_pct = pct_gain(base, m.tg_tok_s);
            }
        }
    }

    let mut best: Option<(usize, f64, f64)> = None;
    for (idx, t) in trials.iter().enumerate() {
        if t.status != "ok" {
            continue;
        }
        let Some(ref m) = t.metrics else {
            continue;
        };
        match best {
            None => best = Some((idx, m.tg_tok_s, m.pp_tok_s)),
            Some((_, best_tg, best_pp))
                if m.tg_tok_s > best_tg
                    || ((m.tg_tok_s - best_tg).abs() < 1e-9 && m.pp_tok_s > best_pp) =>
            {
                best = Some((idx, m.tg_tok_s, m.pp_tok_s));
            }
            _ => {}
        }
    }
    best.map(|(idx, _, _)| idx)
}

// ---------------------------------------------------------------------------
// Job persistence & apply / rollback
// ---------------------------------------------------------------------------

pub fn save_job_to(jobs_dir: &Path, job: &TuneJob) -> Result<PathBuf, String> {
    let path = jobs_dir.join(format!("{}.json", job.job_id));
    let mut bytes =
        serde_json::to_vec_pretty(job).map_err(|e| format!("cannot serialize tune job: {e}"))?;
    bytes.push(b'\n');
    atomic_write_private(&path, &bytes)?;
    Ok(path)
}

pub fn load_job_from(jobs_dir: &Path, job_id: &str) -> Result<TuneJob, String> {
    let clean = job_id.trim().trim_end_matches(".json");
    let path = jobs_dir.join(format!("{clean}.json"));
    if !path.is_file() {
        return Err(format!("tune job '{clean}' not found in {}", jobs_dir.display()));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("cannot read tune job '{}': {e}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|e| format!("cannot parse tune job '{}': {e}", path.display()))
}

pub fn list_jobs_in(jobs_dir: &Path) -> Vec<TuneJob> {
    let Ok(entries) = fs::read_dir(jobs_dir) else {
        return Vec::new();
    };
    let mut jobs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "last_backup.json" {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(job) = serde_json::from_str::<TuneJob>(&raw) {
                jobs.push(job);
            }
        }
    }
    jobs.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.job_id.cmp(&a.job_id)));
    jobs
}

fn default_preset_name_for_job(job: &TuneJob, store: &PresetStore) -> String {
    if let Some(ref p) = job.preset {
        if !p.trim().is_empty() {
            return p.trim().to_string();
        }
    }
    if let Some(active) = store.active_name() {
        if !active.trim().is_empty() {
            return active.to_string();
        }
    }
    Path::new(&job.model)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string()
}

pub fn apply_job_to_store(
    job: &TuneJob,
    preset_override: Option<&str>,
    store: &mut PresetStore,
    jobs_dir: &Path,
) -> Result<(Preset, PathBuf), String> {
    let winner_id = job
        .winner_id
        .as_deref()
        .ok_or("tune job has no winning candidate to apply")?;
    let winner = job
        .trials
        .iter()
        .find(|t| t.candidate.id == winner_id && t.status == "ok")
        .ok_or_else(|| format!("winning candidate '{winner_id}' missing from job '{}'", job.job_id))?;

    let target_name = preset_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| default_preset_name_for_job(job, store));

    let prev = store.get(&target_name).cloned();
    let backup = PresetBackup {
        schema_version: 1,
        saved_at: timestamp_iso(),
        job_id: job.job_id.clone(),
        preset_name: prev
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| target_name.clone()),
        existed_before: prev.is_some(),
        previous_active: store.active_name().map(ToString::to_string),
        previous_preset: prev.clone(),
    };
    let backup_path = backup_file_path(jobs_dir);
    let mut bbytes = serde_json::to_vec_pretty(&backup)
        .map_err(|e| format!("cannot serialize preset backup: {e}"))?;
    bbytes.push(b'\n');
    atomic_write_private(&backup_path, &bbytes)?;

    let mut preset = prev.unwrap_or_else(|| Preset::new(&target_name, PresetConfig::default()));
    preset.name = target_name.clone();
    if preset.config.model_path.is_none() {
        preset.config.model_path = Some(job.model.clone());
    }
    if winner.candidate.use_draft {
        preset.config.draft_model = job.draft.clone();
        preset.config.draft_window = winner.candidate.draft_window;
        preset.config.draft_conf = winner.candidate.draft_conf;
    } else {
        preset.config.draft_model = None;
        preset.config.draft_window = None;
        preset.config.draft_conf = None;
    }
    preset.config.gpu_usage_limit = Some(winner.candidate.gpu_usage_limit);
    preset.tuned_preset = Some(winner.candidate.id.clone());
    preset.tuned_at = Some(tui_store::now_text());

    let saved = store
        .upsert(preset)
        .map_err(|e| format!("cannot update preset: {e}"))?;
    store
        .set_active(Some(&saved.name))
        .map_err(|e| format!("cannot activate preset: {e}"))?;
    store
        .save()
        .map_err(|e| format!("cannot save presets store: {e}"))?;

    Ok((saved, backup_path))
}

pub fn rollback_store(store: &mut PresetStore, jobs_dir: &Path) -> Result<PresetBackup, String> {
    let backup_path = backup_file_path(jobs_dir);
    if !backup_path.is_file() {
        return Err(format!(
            "no tune backup found at {} (nothing to roll back)",
            backup_path.display()
        ));
    }
    let raw = fs::read_to_string(&backup_path)
        .map_err(|e| format!("cannot read backup '{}': {e}", backup_path.display()))?;
    let backup: PresetBackup = serde_json::from_str(&raw)
        .map_err(|e| format!("cannot parse backup '{}': {e}", backup_path.display()))?;

    if backup.existed_before {
        if let Some(ref prev_preset) = backup.previous_preset {
            store
                .upsert(prev_preset.clone())
                .map_err(|e| format!("cannot restore preset: {e}"))?;
        }
    } else if store.get(&backup.preset_name).is_some() {
        store
            .delete(&backup.preset_name)
            .map_err(|e| format!("cannot remove tuned preset during rollback: {e}"))?;
    }
    let _ = store.set_active(backup.previous_active.as_deref());
    store
        .save()
        .map_err(|e| format!("cannot save presets store after rollback: {e}"))?;
    let _ = fs::remove_file(&backup_path);
    Ok(backup)
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

fn format_plan_human(plan: &TunePlan) -> String {
    let mut lines = Vec::new();
    let model_name = Path::new(&plan.model)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&plan.model);
    lines.push(format!("Tune plan for {model_name}"));
    if let Some(ref p) = plan.preset {
        lines.push(format!("  Preset:  {p}"));
    }
    match &plan.draft {
        Some(d) => lines.push(format!("  Drafter: {d}")),
        None => lines.push("  Drafter: (none found — only baseline will run)".to_string()),
    }
    if let Some(ref mode) = plan.mode {
        lines.push(format!("  Mode:    {mode}"));
    }
    lines.push(format!(
        "  Workload: prompt-tokens={}, gen={}{}{}{}{}",
        plan.prompt_tokens,
        plan.gen,
        plan.ctx
            .map(|c| format!(", ctx={c}"))
            .unwrap_or_default(),
        plan.vram_reserve_mib
            .map(|r| format!(", vram-reserve-mib={r}"))
            .unwrap_or_default(),
        plan.gpu
            .as_deref()
            .map(|g| format!(", gpu={g}"))
            .unwrap_or_default(),
        plan.leave_ram
            .map(|r| format!(", leave-ram={r}%"))
            .unwrap_or_default(),
    ));
    lines.push(String::new());
    lines.push(format!(
        "  {:<20} {:<40} {:>6}  {}",
        "CANDIDATE", "LABEL", "LIMIT", "STATUS"
    ));
    lines.push(format!("  {}", "-".repeat(82)));
    for c in &plan.candidates {
        let status = if c.available {
            "ready".to_string()
        } else {
            format!(
                "skip ({})",
                c.skip_reason.as_deref().unwrap_or("unavailable")
            )
        };
        lines.push(format!(
            "  {:<20} {:<40} {:>5}%  {}",
            c.id, c.label, c.gpu_usage_limit, status
        ));
    }
    lines.push("\nNothing was started. Run `strust tune run` to measure these candidates.".to_string());
    lines.join("\n")
}

fn format_job_human(job: &TuneJob) -> String {
    let mut lines = Vec::new();
    let model_name = Path::new(&job.model)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&job.model);
    lines.push(format!("Tune job {} — {model_name} [{}]", job.job_id, job.status));
    lines.push(format!("  Created: {}", job.created_at));
    if let Some(ref gpu) = job.gpu_name {
        lines.push(format!("  GPU:     {gpu}"));
    }
    if let Some(ref p) = job.preset {
        lines.push(format!("  Preset:  {p}"));
    }
    lines.push(String::new());
    lines.push(format!(
        "  {:<2} {:<20} {:>11} {:>11} {:>9}  {}",
        "", "CANDIDATE", "PREFILL", "DECODE", "VS BASE", "STATUS / NOTES"
    ));
    lines.push(format!("  {}", "-".repeat(80)));
    for t in &job.trials {
        let star = if job.winner_id.as_deref() == Some(t.candidate.id.as_str()) {
            "*"
        } else {
            " "
        };
        let (pp, tg, vs, note) = match (&t.status[..], &t.metrics) {
            ("ok", Some(m)) => {
                let vs_s = t
                    .vs_baseline_tg_pct
                    .map(|p| format!("{p:+.1}%"))
                    .unwrap_or_else(|| "base".to_string());
                let extra = m
                    .dspark
                    .as_ref()
                    .map(|d| format!("{:.2} tok/step", d.tok_per_step))
                    .unwrap_or_else(|| {
                        if t.candidate.desktop_safe {
                            "desktop-safe".to_string()
                        } else {
                            "ok".to_string()
                        }
                    });
                (
                    format!("{:.1} t/s", m.pp_tok_s),
                    format!("{:.1} t/s", m.tg_tok_s),
                    vs_s,
                    extra,
                )
            }
            ("skipped", _) => (
                "—".to_string(),
                "—".to_string(),
                "—".to_string(),
                format!("skipped: {}", t.error.as_deref().unwrap_or("unavailable")),
            ),
            _ => (
                "—".to_string(),
                "—".to_string(),
                "—".to_string(),
                format!("failed: {}", t.error.as_deref().unwrap_or("error")),
            ),
        };
        lines.push(format!(
            "  {star}  {:<20} {:>11} {:>11} {:>9}  {}",
            t.candidate.id, pp, tg, vs, note
        ));
    }
    if let (Some(ref wid), Some(wtg)) = (&job.winner_id, job.winner_tg_tok_s) {
        let gain_s = job
            .gain_vs_baseline_pct
            .map(|p| format!(" ({p:+.1}% vs baseline)"))
            .unwrap_or_default();
        lines.push(format!(
            "\nWinner: {wid} at {wtg:.1} tok/s{gain_s}. Apply with: strust tune apply {}",
            job.job_id
        ));
    } else {
        lines.push("\nNo candidate completed successfully.".to_string());
    }
    lines.join("\n")
}

fn format_job_list_human(jobs: &[TuneJob]) -> String {
    if jobs.is_empty() {
        return "No saved tune jobs yet. Run `strust tune run` to create one.".to_string();
    }
    let mut lines = Vec::new();
    lines.push(format!(
        "{:<24} {:<10} {:<20} {:>10} {:>8}",
        "JOB ID", "STATUS", "WINNER", "TG TOK/S", "GAIN"
    ));
    lines.push("-".repeat(76));
    for j in jobs {
        let tg = j
            .winner_tg_tok_s
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "—".to_string());
        let gain = j
            .gain_vs_baseline_pct
            .map(|v| format!("{v:+.1}%"))
            .unwrap_or_else(|| "—".to_string());
        lines.push(format!(
            "{:<24} {:<10} {:<20} {:>10} {:>8}",
            j.job_id,
            j.status,
            j.winner_id.as_deref().unwrap_or("—"),
            tg,
            gain
        ));
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// CLI parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct TuneCommonOpts {
    model: Option<PathBuf>,
    draft: Option<PathBuf>,
    preset: Option<String>,
    engine: Option<PathBuf>,
    mode: TuneMode,
    prompt_tokens: Option<u32>,
    gen: Option<u32>,
    ctx: Option<u32>,
    vram_reserve_mib: Option<u32>,
    gpu: Option<String>,
    leave_ram: Option<u8>,
    use_case: Option<String>,
    concurrency: Option<u8>,
    time_minutes: Option<f64>,
    no_save: bool,
    allow_small_differences: bool,
    allow_not_repeatable: bool,
    gpu_lock: Option<String>,
    no_quiet_check: bool,
    apply: bool,
    dry_run: bool,
    json: bool,
}

impl TuneCommonOpts {
    fn effective_prompt_tokens(&self) -> u32 {
        self.prompt_tokens
            .unwrap_or_else(|| self.mode.default_prompt_tokens())
    }

    fn effective_gen(&self) -> u32 {
        self.gen.unwrap_or_else(|| self.mode.default_gen())
    }
}

impl Default for TuneCommonOpts {
    fn default() -> Self {
        Self {
            model: None,
            draft: None,
            preset: None,
            engine: None,
            mode: TuneMode::Quick,
            prompt_tokens: None,
            gen: None,
            ctx: None,
            vram_reserve_mib: None,
            gpu: None,
            leave_ram: None,
            use_case: None,
            concurrency: None,
            time_minutes: None,
            no_save: false,
            allow_small_differences: false,
            allow_not_repeatable: false,
            gpu_lock: None,
            no_quiet_check: false,
            apply: false,
            dry_run: false,
            json: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum TuneCmd {
    Plan(TuneCommonOpts),
    Run(TuneCommonOpts),
    Apply {
        job_id: Option<String>,
        preset: Option<String>,
        json: bool,
    },
    Rollback {
        json: bool,
    },
    Status {
        job_id: Option<String>,
        json: bool,
    },
    List {
        json: bool,
    },
}

fn print_help() {
    println!(
        "strust tune — bounded benchmark sweep for MiniCPM5/DSpark settings\n\n\
         USAGE:\n\
           strust tune plan [--model PATH] [--preset NAME] [--draft PATH] [--mode quick|thorough] [--vram-reserve-mib MIB] [--json]\n\
           strust tune run [--model PATH] [--preset NAME] [--draft PATH] [--mode quick|thorough] [--apply] [--vram-reserve-mib MIB] [--dry-run] [--json]\n\
           strust tune apply [<job_id>] [--preset NAME] [--json]\n\
           strust tune rollback [--json]\n\
           strust tune status [<job_id>] [--json]\n\
           strust tune list [--json]\n\n\
         OPTIONS:\n\
           --model, -m PATH          Model GGUF path (default: first local GGUF model)\n\
           --draft PATH              DSpark/draft GGUF path (default: first local drafter)\n\
           --preset NAME             Target launch preset name in presets.json\n\
           --engine PATH             Explicit path to strata-minicpm5 binary\n\
           --mode quick|thorough     Sweep mode (default: quick; quick=3 candidates 256/64, thorough=4 candidates 512/128)\n\
           --apply                   Automatically apply the winning candidate to --preset\n\
           --vram-reserve-mib MIB    Reserve VRAM (MiB) for the desktop compositor\n\
           --gpu LIST                Pin visible GPUs (e.g. 0 or 0,1) via HIP/ROCR/CUDA_VISIBLE_DEVICES\n\
           --leave-ram PERCENT       Leave this share of system RAM free (0-50; default: 15 or derived from preset)\n\
           --use chat|coding         Workload focus for Strata autotune (coding judges long-prompt speed)\n\
           --concurrency N           Judge settings on N requests at once (1 or 2-8)\n\
           --time MINUTES            Time budget for Strata autotune, in minutes\n\
           --no-save                 Measure and report without saving a Strata preset\n\
           --allow-small-differences Allow settings that can slightly change answers\n\
           --allow-not-repeatable    Allow settings whose answers are not repeatable\n\
           --gpu-lock PATH           Lock file held around every Strata engine run\n\
           --no-quiet-check          Do not wait for other engines or a busy CPU\n\
           --prompt-tokens N         Synthetic prompt tokens per trial (overrides mode default)\n\
           --gen N                   Generated tokens per trial (overrides mode default)\n\
           --ctx N                   Context window size\n\
           --dry-run                 Print trial commands without executing them\n\
           --json                    Emit machine-readable JSON output\n\
           --output human|json       Output format (default: human)\n\
           -h, --help                Show this help"
    );
}

fn to_utf8_words(args: &[OsString]) -> Result<Vec<&str>, String> {
    args.iter()
        .map(|a| a.to_str().ok_or_else(|| "non-UTF-8 argument".to_string()))
        .collect()
}

fn parse_pos_u32(raw: &str, flag: &str) -> Result<u32, String> {
    let v: u32 = raw
        .parse()
        .map_err(|_| format!("invalid {flag} value '{raw}' (expected positive integer)"))?;
    if v == 0 {
        return Err(format!("{flag} must be >= 1"));
    }
    Ok(v)
}

fn parse_common_opts(words: &[&str]) -> Result<Option<TuneCommonOpts>, String> {
    let mut opts = TuneCommonOpts::default();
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
                print_help();
                return Ok(None);
            }
            "--model" | "-m" | "--model-path" => {
                opts.model = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--draft" | "--draft-model" => {
                opts.draft = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--preset" => {
                opts.preset = Some(next(&mut i, arg)?.to_string());
            }
            "--engine" => {
                opts.engine = Some(PathBuf::from(next(&mut i, arg)?));
            }
            "--mode" => {
                opts.mode = TuneMode::parse(next(&mut i, arg)?)?;
            }
            "--apply" => {
                opts.apply = true;
            }
            "--vram-reserve-mib" => {
                let raw = next(&mut i, arg)?;
                opts.vram_reserve_mib = Some(
                    raw.parse::<u32>()
                        .map_err(|_| format!("invalid --vram-reserve-mib value '{raw}' (expected non-negative integer)"))?,
                );
            }
            "--gpu" => {
                opts.gpu = Some(serve::normalize_gpu_list(next(&mut i, arg)?)?);
            }
            "--leave-ram" => {
                let raw = next(&mut i, arg)?;
                let pct: u8 = raw
                    .parse()
                    .map_err(|_| format!("invalid --leave-ram value '{raw}' (expected 0..50)"))?;
                if pct > 50 {
                    return Err("--leave-ram must be a percentage from 0 to 50".to_string());
                }
                opts.leave_ram = Some(pct);
            }
            "--use" => {
                let raw = next(&mut i, arg)?.trim().to_ascii_lowercase();
                if !matches!(raw.as_str(), "chat" | "coding") {
                    return Err(format!("invalid --use '{raw}' (expected chat or coding)"));
                }
                opts.use_case = Some(raw);
            }
            "--concurrency" => {
                let raw = next(&mut i, arg)?;
                let n: u8 = raw
                    .parse()
                    .map_err(|_| format!("invalid --concurrency value '{raw}' (expected 1 or 2..8)"))?;
                if n != 1 && !(2..=8).contains(&n) {
                    return Err("--concurrency must be 1 or a number from 2 to 8".to_string());
                }
                opts.concurrency = Some(n);
            }
            "--time" => {
                let raw = next(&mut i, arg)?;
                let mins: f64 = raw
                    .parse()
                    .map_err(|_| format!("invalid --time value '{raw}' (expected positive minutes)"))?;
                if !mins.is_finite() || mins <= 0.0 {
                    return Err("--time must be a finite number > 0".to_string());
                }
                opts.time_minutes = Some(mins);
            }
            "--no-save" => {
                opts.no_save = true;
            }
            "--allow-small-differences" => {
                opts.allow_small_differences = true;
            }
            "--allow-not-repeatable" => {
                opts.allow_not_repeatable = true;
            }
            "--gpu-lock" => {
                let raw = next(&mut i, arg)?.trim();
                if raw.is_empty() {
                    return Err("--gpu-lock requires a non-empty path".to_string());
                }
                opts.gpu_lock = Some(raw.to_string());
            }
            "--no-quiet-check" => {
                opts.no_quiet_check = true;
            }
            "--prompt-tokens" => {
                opts.prompt_tokens = Some(parse_pos_u32(next(&mut i, arg)?, "--prompt-tokens")?);
            }
            "--gen" => {
                opts.gen = Some(parse_pos_u32(next(&mut i, arg)?, "--gen")?);
            }
            "--ctx" => {
                opts.ctx = Some(parse_pos_u32(next(&mut i, arg)?, "--ctx")?);
            }
            "--gpu-usage-limit" => {
                // Validate flag for compatibility, sweep controls limits explicitly.
                let _ = parse_gpu_limit(next(&mut i, arg)?)?;
            }
            "--dry-run" => opts.dry_run = true,
            "--json" => opts.json = true,
            "--output" => match next(&mut i, arg)? {
                "human" => opts.json = false,
                "json" => opts.json = true,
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
    Ok(Some(opts))
}

fn parse_args(args: &[OsString]) -> Result<Option<TuneCmd>, String> {
    let words = to_utf8_words(args)?;
    let Some(first) = words.first().copied() else {
        print_help();
        return Ok(None);
    };
    match first {
        "-h" | "--help" | "help" => {
            print_help();
            Ok(None)
        }
        "plan" => Ok(parse_common_opts(&words[1..])?.map(TuneCmd::Plan)),
        "run" => Ok(parse_common_opts(&words[1..])?.map(TuneCmd::Run)),
        "apply" => {
            let mut job_id: Option<String> = None;
            let mut preset: Option<String> = None;
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_help();
                        return Ok(None);
                    }
                    "--preset" => {
                        i += 1;
                        preset = Some(
                            words
                                .get(i)
                                .copied()
                                .ok_or("missing value for --preset")?
                                .to_string(),
                        );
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
                    pos if job_id.is_none() => job_id = Some(pos.to_string()),
                    extra => return Err(format!("unexpected argument '{extra}'")),
                }
                i += 1;
            }
            Ok(Some(TuneCmd::Apply {
                job_id,
                preset,
                json,
            }))
        }
        "rollback" => {
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_help();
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
                    other => return Err(format!("unknown option '{other}'")),
                }
                i += 1;
            }
            Ok(Some(TuneCmd::Rollback { json }))
        }
        "status" => {
            let mut job_id: Option<String> = None;
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_help();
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
                    pos if job_id.is_none() => job_id = Some(pos.to_string()),
                    extra => return Err(format!("unexpected argument '{extra}'")),
                }
                i += 1;
            }
            Ok(Some(TuneCmd::Status { job_id, json }))
        }
        "list" => {
            let mut json = false;
            let mut i = 1;
            while i < words.len() {
                match words[i] {
                    "-h" | "--help" => {
                        print_help();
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
                    other => return Err(format!("unknown option '{other}'")),
                }
                i += 1;
            }
            Ok(Some(TuneCmd::List { json }))
        }
        other => Err(format!(
            "unknown subcommand '{other}' (expected plan, run, apply, rollback, status, or list)"
        )),
    }
}

// ---------------------------------------------------------------------------
// Target resolution & entrypoint
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct ResolvedTuneTarget {
    model: PathBuf,
    draft: Option<PathBuf>,
    vram_reserve_mib: Option<u32>,
    gpu: Option<String>,
    leave_ram: u8,
    use_case: Option<String>,
    concurrency: Option<u8>,
    allow_small_differences: bool,
}

pub const DEFAULT_LEAVE_RAM_PCT: u8 = 15;

pub fn detect_total_ram_gib() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
                if kb.is_finite() && kb > 0.0 {
                    return Some(kb / (1024.0 * 1024.0));
                }
            }
        }
    }
    None
}

pub fn compute_leave_ram_pct(
    explicit: Option<u8>,
    ram_budget_gib: Option<f64>,
    total_ram_gib: Option<f64>,
) -> u8 {
    if let Some(pct) = explicit {
        return pct.min(50);
    }
    if let (Some(budget), Some(total)) = (ram_budget_gib, total_ram_gib) {
        if budget.is_finite() && budget > 0.0 && total.is_finite() && total > 0.0 {
            let free_pct = ((total - budget) / total * 100.0).round();
            if free_pct >= 1.0 {
                return free_pct.clamp(1.0, 50.0) as u8;
            }
        }
    }
    DEFAULT_LEAVE_RAM_PCT
}

fn resolve_target_with_preset(
    opts: &TuneCommonOpts,
    preset_cfg: Option<&PresetConfig>,
    total_ram_gib: Option<f64>,
) -> Result<ResolvedTuneTarget, String> {
    let local = if opts.model.is_none() || opts.draft.is_none() {
        Some(tui_catalog::scan_local_assets())
    } else {
        None
    };

    let preset_model = preset_cfg
        .and_then(|c| c.model_path.clone())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    let preset_draft = preset_cfg
        .and_then(|c| c.draft_model.clone())
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    let preset_reserve = preset_cfg
        .and_then(|c| c.vram_reserve_mib)
        .and_then(|v| u32::try_from(v).ok());

    let preset_gpu = preset_cfg.and_then(|c| {
        let gpus = c.gpus.as_ref()?;
        if gpus.is_empty() {
            return None;
        }
        Some(
            gpus.iter()
                .map(|g| g.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
    });

    let preset_concurrency = preset_cfg
        .and_then(|c| c.parallel)
        .filter(|&p| p > 1)
        .map(|p| p.min(8) as u8);

    let preset_allow_small = preset_cfg.is_some_and(|c| c.tune_allow_small);

    let preset_ram_budget = preset_cfg.and_then(|c| c.ram_budget);

    let model = opts
        .model
        .clone()
        .or(preset_model)
        .or_else(|| {
            local
                .as_ref()
                .and_then(|a| a.models.first().map(|m| m.path.clone()))
        })
        .ok_or_else(|| {
            "no local GGUF model found (pass --model PATH or run `strust downloads get minicpm5-q4`)"
                .to_string()
        })?;

    let draft = opts.draft.clone().or(preset_draft).or_else(|| {
        local
            .as_ref()
            .and_then(|a| a.drafters.first().map(|d| d.path.clone()))
    });

    let vram_reserve_mib = opts.vram_reserve_mib.or(preset_reserve);
    let gpu = opts.gpu.clone().or(preset_gpu);
    let leave_ram = compute_leave_ram_pct(opts.leave_ram, preset_ram_budget, total_ram_gib);
    let concurrency = opts.concurrency.or(preset_concurrency);
    let allow_small_differences = opts.allow_small_differences || preset_allow_small;

    Ok(ResolvedTuneTarget {
        model,
        draft,
        vram_reserve_mib,
        gpu,
        leave_ram,
        use_case: opts.use_case.clone(),
        concurrency,
        allow_small_differences,
    })
}

fn resolve_target(opts: &TuneCommonOpts) -> Result<ResolvedTuneTarget, String> {
    let preset_cfg = opts.preset.as_deref().and_then(|name| {
        PresetStore::load()
            .ok()
            .and_then(|s| s.get(name).map(|p| p.config.clone()))
    });
    resolve_target_with_preset(opts, preset_cfg.as_ref(), detect_total_ram_gib())
}

fn build_plan(
    opts: &TuneCommonOpts,
    resolved: &ResolvedTuneTarget,
) -> TunePlan {
    TunePlan {
        schema_version: 1,
        model: resolved.model.display().to_string(),
        preset: opts.preset.clone(),
        draft: resolved.draft.as_ref().map(|p| p.display().to_string()),
        mode: Some(opts.mode.as_str().to_string()),
        prompt_tokens: opts.effective_prompt_tokens(),
        gen: opts.effective_gen(),
        ctx: opts.ctx,
        vram_reserve_mib: resolved.vram_reserve_mib,
        gpu: resolved.gpu.clone(),
        leave_ram: Some(resolved.leave_ram),
        candidates: build_candidates_for_mode(resolved.draft.is_some(), opts.mode),
    }
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let cmd = match parse_args(args) {
        Ok(Some(c)) => c,
        Ok(None) => return Some(ExitCode::SUCCESS),
        Err(msg) => {
            eprintln!("strust tune: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    let jobs_dir = tune_jobs_dir();

    match cmd {
        TuneCmd::Plan(opts) => {
            let resolved = match resolve_target(&opts) {
                Ok(r) => r,
                Err(msg) => {
                    eprintln!("strust tune plan: {msg}");
                    return Some(ExitCode::from(5));
                }
            };
            if should_delegate_to_strata(&resolved.model, opts.engine.as_deref()) {
                return Some(delegate_tune_to_strata(&opts, &resolved, true));
            }
            let plan = build_plan(&opts, &resolved);
            if opts.json {
                let payload = json!({
                    "schema_version": 1,
                    "ok": true,
                    "plan": plan,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                println!("{}", format_plan_human(&plan));
            }
            Some(ExitCode::SUCCESS)
        }
        TuneCmd::Run(opts) => run_sweep(&opts, &jobs_dir),
        TuneCmd::Apply {
            job_id,
            preset,
            json,
        } => {
            let job = match job_id {
                Some(ref id) => load_job_from(&jobs_dir, id),
                None => list_jobs_in(&jobs_dir)
                    .into_iter()
                    .next()
                    .ok_or_else(|| "no saved tune jobs found (run `strust tune run` first)".to_string()),
            };
            let job = match job {
                Ok(j) => j,
                Err(msg) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "schema_version": 1,
                                "ok": false,
                                "error": { "code": "job_not_found", "message": msg }
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        eprintln!("strust tune apply: {msg}");
                    }
                    return Some(ExitCode::from(5));
                }
            };
            let mut store = match PresetStore::load() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("strust tune apply: {e}");
                    return Some(ExitCode::from(5));
                }
            };
            match apply_job_to_store(&job, preset.as_deref(), &mut store, &jobs_dir) {
                Ok((saved, backup_path)) => {
                    if json {
                        let payload = json!({
                            "schema_version": 1,
                            "ok": true,
                            "job_id": job.job_id,
                            "preset_name": saved.name,
                            "tuned_preset": saved.tuned_preset,
                            "tuned_at": saved.tuned_at,
                            "backup_path": backup_path.display().to_string(),
                        });
                        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                    } else {
                        println!(
                            "Applied tune job '{}' ({}) to preset '{}'.",
                            job.job_id,
                            saved.tuned_preset.as_deref().unwrap_or("unknown"),
                            saved.name
                        );
                        println!("Backup saved to: {}", backup_path.display());
                        println!("Undo with: strust tune rollback");
                    }
                    Some(ExitCode::SUCCESS)
                }
                Err(msg) => {
                    eprintln!("strust tune apply: {msg}");
                    Some(ExitCode::from(5))
                }
            }
        }
        TuneCmd::Rollback { json } => {
            let mut store = match PresetStore::load() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("strust tune rollback: {e}");
                    return Some(ExitCode::from(5));
                }
            };
            match rollback_store(&mut store, &jobs_dir) {
                Ok(backup) => {
                    if json {
                        let payload = json!({
                            "schema_version": 1,
                            "ok": true,
                            "restored_preset": backup.preset_name,
                            "existed_before": backup.existed_before,
                            "job_id": backup.job_id,
                        });
                        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                    } else if backup.existed_before {
                        println!(
                            "Rolled back preset '{}' (undid tune job '{}').",
                            backup.preset_name, backup.job_id
                        );
                    } else {
                        println!(
                            "Removed newly created preset '{}' (undid tune job '{}').",
                            backup.preset_name, backup.job_id
                        );
                    }
                    Some(ExitCode::SUCCESS)
                }
                Err(msg) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "schema_version": 1,
                                "ok": false,
                                "error": { "code": "rollback_failed", "message": msg }
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        eprintln!("strust tune rollback: {msg}");
                    }
                    Some(ExitCode::from(5))
                }
            }
        }
        TuneCmd::Status { job_id, json } => {
            let job = match job_id {
                Some(ref id) => load_job_from(&jobs_dir, id),
                None => list_jobs_in(&jobs_dir)
                    .into_iter()
                    .next()
                    .ok_or_else(|| "no saved tune jobs found".to_string()),
            };
            match job {
                Ok(j) => {
                    if json {
                        let payload = json!({
                            "schema_version": 1,
                            "ok": true,
                            "job": j,
                        });
                        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
                    } else {
                        println!("{}", format_job_human(&j));
                    }
                    Some(ExitCode::SUCCESS)
                }
                Err(msg) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "schema_version": 1,
                                "ok": false,
                                "error": { "code": "job_not_found", "message": msg }
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        eprintln!("strust tune status: {msg}");
                    }
                    Some(ExitCode::from(5))
                }
            }
        }
        TuneCmd::List { json } => {
            let jobs = list_jobs_in(&jobs_dir);
            if json {
                let payload = json!({
                    "schema_version": 1,
                    "ok": true,
                    "jobs_dir": jobs_dir.display().to_string(),
                    "jobs": jobs,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
            } else {
                println!("{}", format_job_list_human(&jobs));
            }
            Some(ExitCode::SUCCESS)
        }
    }
}

/// Convert `resolved.model` into a safe positional `target` for `strata tune auto`.
///
/// Upstream `strata_cli/tune_commands.py:_load_target()` treats any existing file path
/// as a JSON run-config and calls `read_text()` on it — passing a multi-GB `.gguf` file
/// path causes Python to read the entire model weights into RAM (100+ GiB OOM!).
/// Only `.json` paths or non-path model identifiers/stems may be passed as `target`.
fn safe_strata_tune_target(model: &Path) -> OsString {
    let ext = model
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let is_json = matches!(ext.as_deref(), Some("json"));
    let is_binary_weight = matches!(
        ext.as_deref(),
        Some("gguf" | "safetensors" | "strata" | "bin" | "pt" | "pth")
    );
    if is_binary_weight || (!is_json && model.is_file()) {
        if let Some(stem) = model.file_stem().filter(|s| !s.is_empty()) {
            return stem.to_os_string();
        }
    }
    model.as_os_str().to_os_string()
}

fn build_strata_tune_args(
    opts: &TuneCommonOpts,
    resolved: &ResolvedTuneTarget,
    is_plan: bool,
) -> Vec<OsString> {
    let mut out = vec![OsString::from("tune"), OsString::from("auto")];
    if is_plan {
        out.push(OsString::from("--plan"));
    }
    out.push(OsString::from("--mode"));
    out.push(OsString::from(opts.mode.as_str()));
    if let Some(reserve) = resolved.vram_reserve_mib {
        out.push(OsString::from("--goal"));
        out.push(OsString::from(format!("room:{reserve}")));
    }
    out.push(OsString::from("--leave-ram"));
    out.push(OsString::from(resolved.leave_ram.to_string()));
    if let Some(ref use_case) = resolved.use_case {
        out.push(OsString::from("--use"));
        out.push(OsString::from(use_case));
    }
    if let Some(conc) = resolved.concurrency {
        if conc > 1 {
            out.push(OsString::from("--concurrency"));
            out.push(OsString::from(conc.to_string()));
        }
    }
    if resolved.allow_small_differences {
        out.push(OsString::from("--allow-small-differences"));
    }
    if opts.allow_not_repeatable {
        out.push(OsString::from("--allow-not-repeatable"));
    }
    if let Some(ref preset) = opts.preset {
        out.push(OsString::from("--name"));
        out.push(OsString::from(preset));
    }
    if let Some(mins) = opts.time_minutes {
        out.push(OsString::from("--time"));
        out.push(OsString::from(format!("{mins}")));
    }
    if opts.no_save {
        out.push(OsString::from("--no-save"));
    }
    if let Some(ref lock) = opts.gpu_lock {
        out.push(OsString::from("--gpu-lock"));
        out.push(OsString::from(lock));
    }
    if opts.no_quiet_check {
        out.push(OsString::from("--no-quiet-check"));
    }
    if opts.json {
        out.push(OsString::from("--output"));
        out.push(OsString::from("json"));
    }
    out.push(safe_strata_tune_target(&resolved.model));
    out
}

fn delegate_tune_to_strata(
    opts: &TuneCommonOpts,
    resolved: &ResolvedTuneTarget,
    is_plan: bool,
) -> ExitCode {
    let strata_args = build_strata_tune_args(opts, resolved, is_plan);
    let strata_path = serve::resolve_strata_runtime(opts.engine.as_deref());
    let exe_str = strata_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "strata".to_string());
    let env_prefix = serve::format_gpu_env_prefix(resolved.gpu.as_deref());
    let cmd_line = format!("{env_prefix}{}", format_cmd_line(&exe_str, &strata_args));

    if opts.dry_run {
        if opts.json {
            let payload = json!({
                "schema_version": 1,
                "ok": true,
                "dry_run": true,
                "backend": "strata",
                "command": cmd_line,
                "gpu": resolved.gpu,
                "leave_ram": resolved.leave_ram,
                "model": resolved.model.display().to_string(),
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        } else {
            println!("{cmd_line}");
        }
        return ExitCode::SUCCESS;
    }

    let Some(exe) = strata_path else {
        let msg = format!(
            "`strata-minicpm5` only tunes MiniCPM5 models, and no Strata runtime binary was found for '{}'. \
             Install the Strata runtime (`~/.local/bin/strata` or `~/.local/share/strata/terminal/current/bin/strata`) \
             or set $STRATA_RUNTIME_BIN.",
            resolved.model.display()
        );
        let sub = if is_plan { "plan" } else { "run" };
        if opts.json {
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
            eprintln!("strust tune {sub}: {msg}");
        }
        return ExitCode::from(5);
    };

    let sub = if is_plan { "plan" } else { "run" };
    let mut cmd = Command::new(&exe);
    serve::apply_gpu_env(&mut cmd, resolved.gpu.as_deref());
    cmd.args(&strata_args);
    match cmd.status() {
        Ok(st) => ExitCode::from(st.code().unwrap_or(1) as u8),
        Err(err) => {
            eprintln!("strust tune {sub}: failed to launch '{}': {err}", exe.display());
            ExitCode::from(5)
        }
    }
}

fn run_sweep(opts: &TuneCommonOpts, jobs_dir: &Path) -> Option<ExitCode> {
    let resolved = match resolve_target(opts) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("strust tune run: {msg}");
            return Some(ExitCode::from(5));
        }
    };
    if should_delegate_to_strata(&resolved.model, opts.engine.as_deref()) {
        return Some(delegate_tune_to_strata(opts, &resolved, false));
    }
    let model = &resolved.model;
    let draft = resolved.draft.as_deref();
    let vram_reserve_mib = resolved.vram_reserve_mib;
    let env_prefix = serve::format_gpu_env_prefix(resolved.gpu.as_deref());
    let engine_path = serve::resolve_engine(opts.engine.as_deref());
    let plan = build_plan(opts, &resolved);
    let prompt_tokens = opts.effective_prompt_tokens();
    let gen = opts.effective_gen();

    if opts.dry_run {
        let exe_str = engine_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "strata-minicpm5".to_string());
        let planned_cmds: Vec<serde_json::Value> = plan
            .candidates
            .iter()
            .map(|c| {
                let cargs = build_candidate_args_with_reserve(
                    model,
                    draft,
                    c,
                    prompt_tokens,
                    gen,
                    opts.ctx,
                    vram_reserve_mib,
                );
                json!({
                    "id": c.id,
                    "label": c.label,
                    "available": c.available,
                    "skip_reason": c.skip_reason,
                    "command": format!("{env_prefix}{}", format_cmd_line(&exe_str, &cargs)),
                })
            })
            .collect();
        if opts.json {
            let payload = json!({
                "schema_version": 1,
                "ok": true,
                "dry_run": true,
                "apply": opts.apply,
                "plan": plan,
                "commands": planned_cmds,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
        } else {
            println!(
                "Tune dry-run [mode={}, prompt-tokens={}, gen={}]{} (no engine launched, no job saved):",
                opts.mode.as_str(),
                prompt_tokens,
                gen,
                if opts.apply { " [--apply enabled]" } else { "" }
            );
            for item in &planned_cmds {
                let id = item["id"].as_str().unwrap_or("");
                if item["available"].as_bool().unwrap_or(false) {
                    println!("  [{id}] {}", item["command"].as_str().unwrap_or(""));
                } else {
                    println!(
                        "  [{id}] (skip: {})",
                        item["skip_reason"].as_str().unwrap_or("unavailable")
                    );
                }
            }
        }
        return Some(ExitCode::SUCCESS);
    }

    let Some(exe) = engine_path else {
        let msg = "could not locate `strata-minicpm5` (set --engine PATH or $STRATA_MINICPM5_BIN)";
        if opts.json {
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
            eprintln!("strust tune run: {msg}");
        }
        return Some(ExitCode::from(5));
    };

    let exe_str = exe.display().to_string();
    let mut trials = Vec::with_capacity(plan.candidates.len());

    if !opts.json {
        eprintln!(
            "[tune] mode={} prompt-tokens={} gen={}{}",
            opts.mode.as_str(),
            prompt_tokens,
            gen,
            vram_reserve_mib
                .map(|r| format!(" vram-reserve-mib={r}"))
                .unwrap_or_default()
        );
    }

    for cand in &plan.candidates {
        let cargs = build_candidate_args_with_reserve(
            model,
            draft,
            cand,
            prompt_tokens,
            gen,
            opts.ctx,
            vram_reserve_mib,
        );
        let cmd_line = format!("{env_prefix}{}", format_cmd_line(&exe_str, &cargs));
        if !cand.available {
            trials.push(TuneTrial {
                candidate: cand.clone(),
                status: "skipped".to_string(),
                command: cmd_line,
                metrics: None,
                error: cand.skip_reason.clone(),
                vs_baseline_tg_pct: None,
            });
            continue;
        }
        if !opts.json {
            eprintln!("[tune] running {} ...", cand.label);
        }
        let mut cmd = Command::new(&exe);
        serve::apply_gpu_env(&mut cmd, resolved.gpu.as_deref());
        cmd.args(&cargs);
        match cmd.output() {
            Ok(output) if output.status.success() => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let combined = format!("{stdout}\n{stderr}");
                match parse_bench_output(&combined) {
                    Some(m) => {
                        if !opts.json {
                            eprintln!(
                                "[tune]   -> ok: prefill {:.1} t/s, decode {:.1} t/s",
                                m.pp_tok_s, m.tg_tok_s
                            );
                        }
                        trials.push(TuneTrial {
                            candidate: cand.clone(),
                            status: "ok".to_string(),
                            command: cmd_line,
                            metrics: Some(m),
                            error: None,
                            vs_baseline_tg_pct: None,
                        });
                    }
                    None => {
                        let tail = combined
                            .lines()
                            .rev()
                            .find(|l| !l.trim().is_empty())
                            .map(|l| format!("could not parse pp/tg tok/s (last output: {})", l.trim()))
                            .unwrap_or_else(|| "could not parse pp/tg tok/s from engine output".to_string());
                        if !opts.json {
                            eprintln!("[tune]   -> failed {}: {tail}", cand.label);
                        }
                        trials.push(TuneTrial {
                            candidate: cand.clone(),
                            status: "failed".to_string(),
                            command: cmd_line,
                            metrics: None,
                            error: Some(tail),
                            vs_baseline_tg_pct: None,
                        });
                    }
                }
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let tail = stderr
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .or_else(|| stdout.lines().rev().find(|l| !l.trim().is_empty()))
                    .map(|l| l.trim().to_string())
                    .unwrap_or_else(|| format!("exit code {:?}", output.status.code()));
                if !opts.json {
                    eprintln!(
                        "[tune]   -> failed {} (exit {:?}): {tail}",
                        cand.label,
                        output.status.code()
                    );
                }
                trials.push(TuneTrial {
                    candidate: cand.clone(),
                    status: "failed".to_string(),
                    command: cmd_line,
                    metrics: None,
                    error: Some(tail),
                    vs_baseline_tg_pct: None,
                });
            }
            Err(err) => {
                let msg = format!("failed to spawn engine '{}': {err}", exe.display());
                if !opts.json {
                    eprintln!("[tune]   -> failed {}: {msg}", cand.label);
                }
                trials.push(TuneTrial {
                    candidate: cand.clone(),
                    status: "failed".to_string(),
                    command: cmd_line,
                    metrics: None,
                    error: Some(msg),
                    vs_baseline_tg_pct: None,
                });
            }
        }
    }

    let winner_idx = finalize_trials(&mut trials);
    let (winner_id, winner_label, winner_tg_tok_s, gain_vs_baseline_pct) = match winner_idx {
        Some(idx) => {
            let t = &trials[idx];
            (
                Some(t.candidate.id.clone()),
                Some(t.candidate.label.clone()),
                t.metrics.as_ref().map(|m| m.tg_tok_s),
                t.vs_baseline_tg_pct,
            )
        }
        None => (None, None, None, None),
    };

    let hw = tui_catalog::detect_hardware_summary();
    let job_id = format!("tune-{}", timestamp_slug());
    let job = TuneJob {
        schema_version: 1,
        job_id: job_id.clone(),
        created_at: timestamp_iso(),
        status: if winner_id.is_some() {
            "completed".to_string()
        } else {
            "failed".to_string()
        },
        model: model.display().to_string(),
        preset: opts.preset.clone(),
        draft: draft.map(|p| p.display().to_string()),
        engine: Some(exe_str),
        mode: Some(opts.mode.as_str().to_string()),
        prompt_tokens,
        gen,
        ctx: opts.ctx,
        vram_reserve_mib,
        gpu_name: Some(hw.gpu_name),
        trials,
        winner_id,
        winner_label,
        winner_tg_tok_s,
        gain_vs_baseline_pct,
    };

    let saved_path = match save_job_to(jobs_dir, &job) {
        Ok(p) => Some(p),
        Err(msg) => {
            eprintln!("strust tune run: warning: {msg}");
            None
        }
    };

    let mut applied_info: Option<(Preset, PathBuf)> = None;
    let mut apply_error: Option<String> = None;
    if opts.apply && job.winner_id.is_some() {
        match PresetStore::load() {
            Ok(mut store) => {
                match apply_job_to_store(&job, opts.preset.as_deref(), &mut store, jobs_dir) {
                    Ok(pair) => applied_info = Some(pair),
                    Err(msg) => apply_error = Some(msg.to_string()),
                }
            }
            Err(msg) => apply_error = Some(msg.to_string()),
        }
    }

    if opts.json {
        let applied_json = applied_info.as_ref().map(|(saved, backup_path)| {
            json!({
                "preset_name": saved.name,
                "tuned_preset": saved.tuned_preset,
                "tuned_at": saved.tuned_at,
                "backup_path": backup_path.display().to_string(),
            })
        });
        let payload = json!({
            "schema_version": 1,
            "ok": job.winner_id.is_some() && apply_error.is_none(),
            "saved_path": saved_path.as_ref().map(|p| p.display().to_string()),
            "applied": applied_json,
            "apply_error": apply_error,
            "job": job,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap_or_default());
    } else {
        println!("{}", format_job_human(&job));
        if let Some(p) = saved_path {
            println!("Saved job evidence: {}", p.display());
        }
        if let Some((saved, backup_path)) = applied_info {
            println!(
                "Applied tune winner '{}' to preset '{}' (backup: {}).",
                saved.tuned_preset.as_deref().unwrap_or("unknown"),
                saved.name,
                backup_path.display()
            );
        }
        if let Some(ref err) = apply_error {
            eprintln!("strust tune run: failed to apply winner: {err}");
        }
    }

    if job.winner_id.is_some() && apply_error.is_none() {
        Some(ExitCode::SUCCESS)
    } else {
        Some(ExitCode::from(5))
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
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
            "strust_tune_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builds_bounded_candidate_sweep() {
        let with_draft = build_candidates(true);
        assert_eq!(with_draft.len(), 4);
        assert!(with_draft.iter().all(|c| c.available));
        assert_eq!(with_draft[0].id, "baseline-100");
        assert!(!with_draft[0].use_draft);
        assert_eq!(with_draft[1].draft_window, Some(7));
        assert_eq!(with_draft[2].draft_window, Some(4));
        assert_eq!(with_draft[3].gpu_usage_limit, 85);
        assert!(with_draft[3].desktop_safe);

        let no_draft = build_candidates(false);
        assert!(no_draft[0].available);
        assert!(no_draft[1..].iter().all(|c| !c.available));
    }

    #[test]
    fn parses_tune_subcommands() {
        let plan = parse_args(&os(&["plan", "--model", "/m.gguf", "--preset", "work", "--json"]))
            .unwrap()
            .unwrap();
        assert!(matches!(plan, TuneCmd::Plan(o) if o.json && o.preset.as_deref() == Some("work")));

        let run_cmd = parse_args(&os(&["run", "--dry-run", "--prompt-tokens", "256", "--gen", "64"]))
            .unwrap()
            .unwrap();
        assert!(matches!(
            run_cmd,
            TuneCmd::Run(o)
                if o.dry_run
                    && o.mode == TuneMode::Quick
                    && o.effective_prompt_tokens() == 256
                    && o.effective_gen() == 64
        ));

        let thorough_cmd = parse_args(&os(&[
            "run",
            "--mode",
            "thorough",
            "--apply",
            "--vram-reserve-mib",
            "4000",
        ]))
        .unwrap()
        .unwrap();
        assert!(matches!(
            thorough_cmd,
            TuneCmd::Run(o)
                if o.mode == TuneMode::Thorough
                    && o.apply
                    && o.vram_reserve_mib == Some(4000)
                    && o.effective_prompt_tokens() == 512
                    && o.effective_gen() == 128
        ));

        let plan_mode = parse_args(&os(&["plan", "--mode", "quick", "--vram-reserve-mib", "2048"]))
            .unwrap()
            .unwrap();
        assert!(matches!(
            plan_mode,
            TuneCmd::Plan(o) if o.mode == TuneMode::Quick && o.vram_reserve_mib == Some(2048)
        ));

        assert!(parse_args(&os(&["run", "--mode", "bogus"])).is_err());

        let apply = parse_args(&os(&["apply", "tune-123", "--preset", "fast"]))
            .unwrap()
            .unwrap();
        assert!(matches!(apply, TuneCmd::Apply { job_id: Some(_), preset: Some(_), json: false }));

        assert!(matches!(
            parse_args(&os(&["rollback", "--json"])).unwrap().unwrap(),
            TuneCmd::Rollback { json: true }
        ));
        assert!(matches!(
            parse_args(&os(&["status"])).unwrap().unwrap(),
            TuneCmd::Status { job_id: None, json: false }
        ));
        assert!(matches!(
            parse_args(&os(&["list", "--json"])).unwrap().unwrap(),
            TuneCmd::List { json: true }
        ));
        assert!(parse_args(&os(&["--help"])).unwrap().is_none());
        assert!(parse_args(&os(&["bogus"])).is_err());
    }

    #[test]
    fn finalize_trials_picks_fastest_and_computes_deltas() {
        let cands = build_candidates(true);
        let mk_trial = |c: &TuneCandidate, pp: f64, tg: f64| TuneTrial {
            candidate: c.clone(),
            status: "ok".to_string(),
            command: "strata-minicpm5 --bench".to_string(),
            metrics: Some(BenchMetrics {
                pp_tokens: 512,
                pp_tok_s: pp,
                tg_tokens: 128,
                tg_tok_s: tg,
                dspark: None,
                raw_line: String::new(),
            }),
            error: None,
            vs_baseline_tg_pct: None,
        };
        let mut trials = vec![
            mk_trial(&cands[0], 3400.0, 120.0),
            mk_trial(&cands[1], 3200.0, 150.0),
            mk_trial(&cands[2], 3250.0, 140.0),
            mk_trial(&cands[3], 3000.0, 132.0),
        ];
        let winner = finalize_trials(&mut trials).unwrap();
        assert_eq!(winner, 1);
        assert_eq!(trials[0].vs_baseline_tg_pct, Some(0.0));
        assert_eq!(trials[1].vs_baseline_tg_pct, Some(25.0));
        assert_eq!(trials[3].vs_baseline_tg_pct, Some(10.0));
    }

    #[test]
    fn apply_and_rollback_roundtrip_preset_store() {
        let dir = temp_dir("apply_rollback");
        let jobs_dir = dir.join("tune-jobs");
        let store_path = dir.join("presets.json");

        let mut store = PresetStore::load_from(&store_path).unwrap();
        let mut orig_cfg = PresetConfig::default();
        orig_cfg.gpu_usage_limit = Some(90);
        orig_cfg.draft_window = Some(4);
        store.upsert(Preset::new("work", orig_cfg)).unwrap();
        store.set_active(Some("work")).unwrap();
        store.save().unwrap();

        let cands = build_candidates(true);
        let mut trials = vec![
            TuneTrial {
                candidate: cands[0].clone(),
                status: "ok".to_string(),
                command: "cmd0".to_string(),
                metrics: Some(BenchMetrics {
                    pp_tokens: 512,
                    pp_tok_s: 3400.0,
                    tg_tokens: 128,
                    tg_tok_s: 120.0,
                    dspark: None,
                    raw_line: String::new(),
                }),
                error: None,
                vs_baseline_tg_pct: None,
            },
            TuneTrial {
                candidate: cands[1].clone(),
                status: "ok".to_string(),
                command: "cmd1".to_string(),
                metrics: Some(BenchMetrics {
                    pp_tokens: 512,
                    pp_tok_s: 3300.0,
                    tg_tokens: 128,
                    tg_tok_s: 147.9,
                    dspark: None,
                    raw_line: String::new(),
                }),
                error: None,
                vs_baseline_tg_pct: None,
            },
        ];
        let win_idx = finalize_trials(&mut trials).unwrap();
        let job = TuneJob {
            schema_version: 1,
            job_id: "tune-20261223-070000".to_string(),
            created_at: "2026-12-23T07:00:00Z".to_string(),
            status: "completed".to_string(),
            model: "/models/MiniCPM5-Q4.gguf".to_string(),
            preset: Some("work".to_string()),
            draft: Some("/models/MiniCPM5-DSpark.gguf".to_string()),
            engine: Some("strata-minicpm5".to_string()),
            mode: Some("thorough".to_string()),
            prompt_tokens: 512,
            gen: 128,
            ctx: None,
            vram_reserve_mib: None,
            gpu_name: Some("Test GPU".to_string()),
            trials: trials.clone(),
            winner_id: Some(trials[win_idx].candidate.id.clone()),
            winner_label: Some(trials[win_idx].candidate.label.clone()),
            winner_tg_tok_s: Some(147.9),
            gain_vs_baseline_pct: trials[win_idx].vs_baseline_tg_pct,
        };
        save_job_to(&jobs_dir, &job).unwrap();
        assert_eq!(list_jobs_in(&jobs_dir).len(), 1);
        assert_eq!(load_job_from(&jobs_dir, "tune-20261223-070000").unwrap().job_id, job.job_id);

        // Apply winner
        let (applied, backup_path) =
            apply_job_to_store(&job, Some("work"), &mut store, &jobs_dir).unwrap();
        assert!(backup_path.is_file());
        assert_eq!(applied.tuned_preset.as_deref(), Some("dspark-w7-c05-100"));
        assert!(applied.tuned_at.is_some());
        assert_eq!(applied.config.draft_window, Some(7));
        assert_eq!(applied.config.draft_conf, Some(0.5));
        assert_eq!(applied.config.gpu_usage_limit, Some(100));
        assert_eq!(
            applied.config.draft_model.as_deref(),
            Some("/models/MiniCPM5-DSpark.gguf")
        );

        let human = format_job_human(&job);
        assert!(human.contains("147.9 t/s"));
        assert!(human.contains("dspark-w7-c05-100"));

        // Rollback restores original preset values
        rollback_store(&mut store, &jobs_dir).unwrap();
        assert!(!backup_path.is_file());
        let restored = store.get("work").unwrap();
        assert_eq!(restored.config.gpu_usage_limit, Some(90));
        assert_eq!(restored.config.draft_window, Some(4));
        assert_eq!(restored.tuned_preset, None);
        assert_eq!(restored.tuned_at, None);

        // Apply to a brand-new preset and roll it back (removes the created preset)
        let (created, backup2) =
            apply_job_to_store(&job, Some("new-preset"), &mut store, &jobs_dir).unwrap();
        assert_eq!(created.name, "new-preset");
        assert!(store.get("new-preset").is_some());
        assert!(backup2.is_file());
        let bk = rollback_store(&mut store, &jobs_dir).unwrap();
        assert!(!bk.existed_before);
        assert!(store.get("new-preset").is_none());
        assert_eq!(store.active_name(), Some("work"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn candidate_args_include_expected_flags() {
        let cands = build_candidates(true);
        let args = build_candidate_args(
            Path::new("/m.gguf"),
            Some(Path::new("/d.gguf")),
            &cands[3],
            512,
            128,
            Some(4096),
        );
        assert!(args.contains(&OsString::from("--bench")));
        assert!(args.windows(2).any(|w| w == ["--draft", "/d.gguf"]));
        assert!(args.windows(2).any(|w| w == ["--draft-window", "7"]));
        assert!(args.windows(2).any(|w| w == ["--draft-conf", "0.5"]));
        assert!(args.windows(2).any(|w| w == ["--gpu-usage-limit", "85"]));
        assert!(args.windows(2).any(|w| w == ["--ctx", "4096"]));

        let base_args = build_candidate_args(
            Path::new("/m.gguf"),
            Some(Path::new("/d.gguf")),
            &cands[0],
            512,
            128,
            None,
        );
        assert!(!base_args.contains(&OsString::from("--draft")));
        assert!(base_args.windows(2).any(|w| w == ["--gpu-usage-limit", "100"]));

        let reserve_args = build_candidate_args_with_reserve(
            Path::new("/m.gguf"),
            Some(Path::new("/d.gguf")),
            &cands[1],
            256,
            64,
            None,
            Some(4000),
        );
        assert!(reserve_args.windows(2).any(|w| w == ["--prompt-tokens", "256"]));
        assert!(reserve_args.windows(2).any(|w| w == ["--gen", "64"]));
        assert!(reserve_args.windows(2).any(|w| w == ["--vram-reserve-mib", "4000"]));
    }

    #[test]
    fn quick_and_thorough_modes_select_expected_candidates_and_workloads() {
        let quick = build_candidates_for_mode(true, TuneMode::Quick);
        assert_eq!(quick.len(), 3);
        assert_eq!(quick[0].id, "baseline-100");
        assert_eq!(quick[1].id, "dspark-w7-c05-100");
        assert_eq!(quick[2].id, "dspark-w7-c05-85");

        let quick_no_draft = build_candidates_for_mode(false, TuneMode::Quick);
        assert_eq!(quick_no_draft.len(), 3);
        assert!(quick_no_draft[0].available);
        assert!(quick_no_draft[1..].iter().all(|c| !c.available));

        let thorough = build_candidates_for_mode(true, TuneMode::Thorough);
        assert_eq!(thorough.len(), 4);

        assert_eq!(TuneMode::Quick.default_prompt_tokens(), 256);
        assert_eq!(TuneMode::Quick.default_gen(), 64);
        assert_eq!(TuneMode::Thorough.default_prompt_tokens(), 512);
        assert_eq!(TuneMode::Thorough.default_gen(), 128);
    }

    #[test]
    fn tune_delegates_non_minicpm5_models_to_strata() {
        assert!(should_delegate_to_strata(
            Path::new("models/Qwen4-35B-A3B-Q4.gguf"),
            None
        ));
        assert!(!should_delegate_to_strata(
            Path::new("models/MiniCPM5-15B-A2.5B-Q4_K_M.gguf"),
            None
        ));
        assert!(!should_delegate_to_strata(
            Path::new("models/Qwen4-35B-A3B-Q4.gguf"),
            Some(Path::new("/usr/bin/strata-minicpm5"))
        ));

        let mut opts = TuneCommonOpts::default();
        opts.mode = TuneMode::Thorough;
        opts.preset = Some("fast-qwen".to_string());
        opts.time_minutes = Some(30.0);
        opts.no_save = true;
        opts.allow_not_repeatable = true;
        opts.gpu_lock = Some("/tmp/gpu.lock".to_string());
        opts.no_quiet_check = true;
        opts.json = true;

        let resolved = ResolvedTuneTarget {
            model: PathBuf::from("/m/Qwen4.gguf"),
            draft: None,
            vram_reserve_mib: Some(2048),
            gpu: Some("0".to_string()),
            leave_ram: 15,
            use_case: Some("coding".to_string()),
            concurrency: Some(4),
            allow_small_differences: true,
        };

        let plan_args: Vec<String> =
            build_strata_tune_args(&opts, &resolved, true)
                .into_iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
        assert_eq!(
            plan_args,
            vec![
                "tune",
                "auto",
                "--plan",
                "--mode",
                "thorough",
                "--goal",
                "room:2048",
                "--leave-ram",
                "15",
                "--use",
                "coding",
                "--concurrency",
                "4",
                "--allow-small-differences",
                "--allow-not-repeatable",
                "--name",
                "fast-qwen",
                "--time",
                "30",
                "--no-save",
                "--gpu-lock",
                "/tmp/gpu.lock",
                "--no-quiet-check",
                "--output",
                "json",
                "Qwen4",
            ]
        );

        let default_resolved = ResolvedTuneTarget {
            model: PathBuf::from("/m/Qwen4.gguf"),
            draft: None,
            vram_reserve_mib: None,
            gpu: None,
            leave_ram: 15,
            use_case: None,
            concurrency: None,
            allow_small_differences: false,
        };
        let run_args: Vec<String> =
            build_strata_tune_args(&TuneCommonOpts::default(), &default_resolved, false)
                .into_iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
        assert_eq!(
            run_args,
            vec!["tune", "auto", "--mode", "quick", "--leave-ram", "15", "Qwen4"]
        );
    }

    #[test]
    fn inherits_preset_gpu_ram_safety_and_tune_flags() {
        let mut preset = PresetConfig::default();
        preset.model_path = Some("/models/NemoChonk.gguf".to_string());
        preset.gpus = Some(vec![0]);
        preset.vram_reserve_mib = Some(4000);
        preset.tune_allow_small = true;
        preset.parallel = Some(3);
        preset.ram_budget = None;

        // Defaults to --leave-ram 15 when ram_budget is unset.
        let resolved = resolve_target_with_preset(&TuneCommonOpts::default(), Some(&preset), Some(64.0))
            .unwrap();
        assert_eq!(resolved.gpu.as_deref(), Some("0"));
        assert_eq!(resolved.vram_reserve_mib, Some(4000));
        assert_eq!(resolved.leave_ram, 15);
        assert_eq!(resolved.concurrency, Some(3));
        assert!(resolved.allow_small_differences);

        // Computes --leave-ram from ram_budget and total system RAM.
        preset.ram_budget = Some(48.0);
        let derived = resolve_target_with_preset(&TuneCommonOpts::default(), Some(&preset), Some(64.0))
            .unwrap();
        assert_eq!(derived.leave_ram, 25);

        // Explicit --gpu and --leave-ram override preset.
        let mut explicit = TuneCommonOpts::default();
        explicit.gpu = Some("0,1".to_string());
        explicit.leave_ram = Some(30);
        explicit.concurrency = Some(2);
        let overridden = resolve_target_with_preset(&explicit, Some(&preset), Some(64.0)).unwrap();
        assert_eq!(overridden.gpu.as_deref(), Some("0,1"));
        assert_eq!(overridden.leave_ram, 30);
        assert_eq!(overridden.concurrency, Some(2));

        // Clamping extreme budgets.
        assert_eq!(compute_leave_ram_pct(None, Some(20.0), Some(61.0)), 50);
        assert_eq!(compute_leave_ram_pct(None, Some(64.0), Some(61.0)), 15);
        assert_eq!(compute_leave_ram_pct(Some(10), Some(20.0), Some(61.0)), 10);

        // New CLI flags validate cleanly.
        let parsed = parse_args(&os(&[
            "plan",
            "--gpu",
            "0",
            "--leave-ram",
            "20",
            "--use",
            "coding",
            "--concurrency",
            "4",
            "--time",
            "15",
            "--no-save",
            "--allow-small-differences",
            "--allow-not-repeatable",
            "--no-quiet-check",
        ]))
        .unwrap()
        .unwrap();
        assert!(matches!(
            parsed,
            TuneCmd::Plan(o)
                if o.gpu.as_deref() == Some("0")
                    && o.leave_ram == Some(20)
                    && o.use_case.as_deref() == Some("coding")
                    && o.concurrency == Some(4)
                    && o.time_minutes == Some(15.0)
                    && o.no_save
                    && o.allow_small_differences
                    && o.allow_not_repeatable
                    && o.no_quiet_check
        ));
        assert!(parse_args(&os(&["plan", "--leave-ram", "60"])).is_err());
        assert!(parse_args(&os(&["plan", "--use", "gaming"])).is_err());
        assert!(parse_args(&os(&["plan", "--concurrency", "9"])).is_err());
        assert!(parse_args(&os(&["plan", "--time", "0"])).is_err());
        assert!(parse_args(&os(&["plan", "--gpu", "bad"])).is_err());
    }
}
