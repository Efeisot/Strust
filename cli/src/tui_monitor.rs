//! Full-screen `ratatui` live monitor, model loading screen, detail inspector,
//! activity/logs viewer, and mobile QR pairing tab.
//!
//! Port of the Python Strata CLI monitor suite (`overview.py`, `dashboard.py`,
//! `detail_dashboard.py`, `monitor.py`, `render.py`, `nav.py`, and
//! `launch/monitor_ext.py`) using `ratatui 0.29` + `crossterm 0.28`.

use std::collections::VecDeque;
use std::io::{self, Stdout, Write};
use std::net::{IpAddr, UdpSocket};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Clear, Gauge, Paragraph, Row, Sparkline, Table, Wrap,
};
use ratatui::{Frame, Terminal};
use serde_json::{Map, Value};

use crate::client::{fetch_json, resolve_target, SnapshotError};
use crate::qr::build_payload;

// ---------------------------------------------------------------------------
// Palette (aligned with strata_cli/overview.py & detail_dashboard.py)
// ---------------------------------------------------------------------------

const C_ACCENT: Color = Color::Rgb(52, 211, 153); // #34d399 emerald
const C_CYAN: Color = Color::Rgb(34, 211, 238); // #22d3ee
const C_BLUE: Color = Color::Rgb(90, 169, 255); // #5aa9ff
const C_AMBER: Color = Color::Rgb(245, 197, 107); // #f5c56b
const C_RED: Color = Color::Rgb(242, 139, 130); // #f28b82
const C_VIOLET: Color = Color::Rgb(167, 139, 250); // #a78bfa
const C_MUTED: Color = Color::Rgb(142, 151, 159); // #8e979f
const C_BORDER: Color = Color::Rgb(89, 99, 107); // #59636b
const C_TRACK: Color = Color::Rgb(45, 52, 58);

const MONITOR_HARNESSES: &[(&str, &str, &str)] = &[
    ("opencode", "OpenCode", "~/.config/opencode/opencode.json"),
    ("pi", "pi (pi.dev)", "~/.pi/agent/models.json"),
    ("claude-code", "Claude Code", "~/.claude/settings.json"),
    ("codex", "Codex CLI", "~/.codex/config.toml"),
    ("continue", "Continue", "~/.continue/config.json"),
    ("cline", "Cline", "~/.cline/strata-provider.json"),
    ("roo-code", "Roo Code", "~/.roo-code/strata-provider.json"),
    ("aider", "Aider", "~/.aider.conf.yml"),
    ("cursor", "Cursor", "~/.cursor/strata-provider.json"),
    ("openai", "OpenAI-compatible", "~/.config/strust/openai.json"),
];

const MAX_LOG_LINES: usize = 2000;
const HISTORY_LEN: usize = 60;
const LOADING_POLL_INTERVAL: Duration = Duration::from_millis(250);
const RUNNING_POLL_INTERVAL: Duration = Duration::from_millis(1000);
const ACTIVITY_POLL_INTERVAL: Duration = Duration::from_millis(1500);
const TICK_INTERVAL: Duration = Duration::from_millis(80);
const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const MIB: f64 = 1024.0 * 1024.0;

// ---------------------------------------------------------------------------
// Public configuration & core types
// ---------------------------------------------------------------------------

pub struct MonitorLaunchConfig {
    pub url: String,
    pub api_key: Option<String>,
    pub title: String,
    pub preset_name: Option<String>,
    pub child: Option<Child>,
    pub log_rx: Option<Receiver<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MonitorPhase {
    Loading,
    Running,
    Exited(Option<i32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorTab {
    Overview,
    Detail,
    Slots,
    Hardware,
    Tuning,
    Logs,
    Qr,
}

impl MonitorTab {
    pub const ALL: [MonitorTab; 7] = [
        MonitorTab::Overview,
        MonitorTab::Detail,
        MonitorTab::Slots,
        MonitorTab::Hardware,
        MonitorTab::Tuning,
        MonitorTab::Logs,
        MonitorTab::Qr,
    ];

    pub fn index(self) -> usize {
        match self {
            MonitorTab::Overview => 0,
            MonitorTab::Detail => 1,
            MonitorTab::Slots => 2,
            MonitorTab::Hardware => 3,
            MonitorTab::Tuning => 4,
            MonitorTab::Logs => 5,
            MonitorTab::Qr => 6,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx % 7 {
            0 => MonitorTab::Overview,
            1 => MonitorTab::Detail,
            2 => MonitorTab::Slots,
            3 => MonitorTab::Hardware,
            4 => MonitorTab::Tuning,
            5 => MonitorTab::Logs,
            _ => MonitorTab::Qr,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index(self.index() + 1)
    }

    pub fn prev(self) -> Self {
        Self::from_index((self.index() + 6) % 7)
    }

    pub fn label(self) -> &'static str {
        match self {
            MonitorTab::Overview => "Overview",
            MonitorTab::Detail => "Detail",
            MonitorTab::Slots => "Slots",
            MonitorTab::Hardware => "Hardware",
            MonitorTab::Tuning => "Tuning",
            MonitorTab::Logs => "Logs",
            MonitorTab::Qr => "Connect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitAction {
    None,
    StopAndExit,
    DetachAndExit,
}

#[derive(Debug, Clone, Default)]
pub struct LoadingProgress {
    pub stage: String,
    pub mmap_active: bool,
    pub load_ms: Option<f64>,
    pub experts_gpu: Option<u64>,
    pub experts_total: Option<u64>,
    pub experts_note: Option<String>,
    pub vram_used_mib: Option<f64>,
    pub vram_budget_mib: Option<f64>,
    pub dspark_status: Option<String>,
    pub vision_detected: Option<bool>,
    pub listening_addr: Option<String>,
    pub model_hint: Option<String>,
    pub quant_hint: Option<String>,
    pub ctx_hint: Option<u64>,
    pub arch_hint: Option<String>,
    pub lines_seen: usize,
    pub error_lines: usize,
}

#[derive(Debug, Clone, Default)]
pub struct MonitorHistory {
    pub decode_tok_s: VecDeque<f64>,
    pub prefill_tok_s: VecDeque<f64>,
    pub gpu_util_pct: VecDeque<f64>,
    pub vram_pct: VecDeque<f64>,
}

impl MonitorHistory {
    pub fn push_decode(&mut self, value: f64) {
        if value.is_finite() && value >= 0.0 {
            push_bounded(&mut self.decode_tok_s, value, HISTORY_LEN);
        }
    }

    pub fn push_prefill(&mut self, value: f64) {
        if value.is_finite() && value >= 0.0 {
            push_bounded(&mut self.prefill_tok_s, value, HISTORY_LEN);
        }
    }

    pub fn push_gpu_util(&mut self, value: f64) {
        if value.is_finite() && (0.0..=100.0).contains(&value) {
            push_bounded(&mut self.gpu_util_pct, value, HISTORY_LEN);
        }
    }

    pub fn push_vram_pct(&mut self, value: f64) {
        if value.is_finite() && (0.0..=100.0).contains(&value) {
            push_bounded(&mut self.vram_pct, value, HISTORY_LEN);
        }
    }

    /// Left-pad with zeros to `width` (capped at `HISTORY_LEN`) and compute a
    /// headroomed ceiling so 1–2 early samples render as crisp proportional bars
    /// instead of a solid full-height rectangle.
    fn spark_data_padded(series: &VecDeque<f64>, scale: f64, width: usize) -> (Vec<u64>, u64) {
        let target = width.clamp(1, HISTORY_LEN);
        let raw_max = series.iter().copied().fold(0.0_f64, f64::max);
        let max_val = ((raw_max * 1.25).max(1.0) * scale).ceil().max(1.0) as u64;
        let scaled: Vec<u64> = series
            .iter()
            .rev()
            .take(target)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|v| (v.max(0.0) * scale).round() as u64)
            .collect();
        let pad = target.saturating_sub(scaled.len());
        let mut out = Vec::with_capacity(target);
        out.resize(pad, 0);
        out.extend(scaled);
        (out, max_val)
    }

    fn stats(series: &VecDeque<f64>) -> (Option<f64>, Option<f64>, Option<f64>) {
        if series.is_empty() {
            return (None, None, None);
        }
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut sum = 0.0;
        for &v in series {
            if v < min {
                min = v;
            }
            if v > max {
                max = v;
            }
            sum += v;
        }
        let avg = sum / series.len() as f64;
        (Some(avg), Some(min), Some(max))
    }
}

#[derive(Debug, Clone, Default)]
pub struct SlotRow {
    pub slot: Option<i64>,
    pub group: Option<i64>,
    pub replica: Option<i64>,
    pub state: String,
    pub request_id: String,
    pub prompt_tokens: Option<i64>,
    pub prompt_read: Option<i64>,
    pub generated: Option<i64>,
    pub held_tokens: Option<i64>,
    pub tok_s: Option<f64>,
    pub elapsed_s: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct DeviceRow {
    pub index: Option<i64>,
    pub name: String,
    pub role: String,
    pub util: Option<f64>,
    pub mem_used_bytes: Option<f64>,
    pub mem_total_bytes: Option<f64>,
    pub temp_c: Option<f64>,
    pub power_w: Option<f64>,
    pub power_limit_w: Option<f64>,
    pub pcie_gen: Option<i64>,
    pub pcie_gen_max: Option<i64>,
    pub pcie_width: Option<i64>,
    pub pcie_width_max: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct RecentRequestRow {
    pub id: String,
    pub finish: String,
    pub prompt_tokens: Option<i64>,
    pub reused: Option<i64>,
    pub output_tokens: Option<i64>,
    pub tok_s: Option<f64>,
    pub prefill_tok_s: Option<f64>,
    pub duration_s: Option<f64>,
    pub time_label: String,
}

#[derive(Debug, Clone, Default)]
pub struct DSparkStats {
    pub enabled: Option<bool>,
    pub status: Option<String>,
    pub draft_model: Option<String>,
    pub draft_window: Option<u64>,
    pub draft_conf: Option<f64>,
    pub draft_per_step: Option<f64>,
    pub tok_per_step: Option<f64>,
    pub acceptance_pct: Option<f64>,
    pub accepted: Option<u64>,
    pub drafted: Option<u64>,
    pub steps: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct ActivityRow {
    pub seq: Option<i64>,
    pub at: String,
    pub request_id: String,
    pub event: String,
    pub outcome: String,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetryView {
    pub status: String, // "READY", "BUSY", "LOADING", "DRAINING", "ERROR", "OFFLINE"
    pub server_state_raw: String,
    pub instance_id: Option<String>,
    pub boot_time_s: Option<f64>,
    pub model_id: Option<String>,
    pub quant: Option<String>,
    pub context_limit: Option<u64>,
    pub vision: Option<bool>,
    pub loras: Vec<String>,
    pub gpu_name: Option<String>,
    pub gpu_arch: Option<String>,
    pub vram_used_mib: Option<f64>,
    pub vram_budget_mib: Option<f64>,
    pub vram_reserve_mib: Option<f64>,
    pub gpu_util_pct: Option<f64>,
    pub gpu_usage_limit: Option<u64>,
    pub experts_on_gpu: Option<u64>,
    pub experts_total: Option<u64>,
    pub expert_cache_mib: Option<f64>,
    pub ram_used_gib: Option<f64>,
    pub ram_total_gib: Option<f64>,
    pub kv_used_tokens: Option<u64>,
    pub kv_capacity_tokens: Option<u64>,
    pub decode_tok_s: Option<f64>,
    pub prefill_tok_s: Option<f64>,
    pub answer_tok_s: Option<f64>,
    pub active_slots: Option<u64>,
    pub total_slots: Option<u64>,
    pub queued_requests: Option<u64>,
    pub waiting_requests: Option<u64>,
    pub total_requests: Option<u64>,
    pub total_prompt_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub topology_mode: Option<String>,
    pub dspark: DSparkStats,
    pub slots: Vec<SlotRow>,
    pub devices: Vec<DeviceRow>,
    pub recent: Vec<RecentRequestRow>,
    pub embedded_activity: Vec<ActivityRow>,
    pub tuning_flags: Vec<(String, String)>,
    pub kv_pairs: Vec<(String, String)>,
}

pub struct MonitorState {
    pub url: String,
    pub root: String,
    pub prefix: String,
    pub lan_url: String,
    pub api_key: Option<String>,
    pub title: String,
    pub preset_name: Option<String>,
    pub phase: MonitorPhase,
    pub tab: MonitorTab,
    pub started_at: Instant,
    pub spinner_tick: usize,
    pub health_ok: bool,
    pub telemetry_ok: bool,
    pub last_poll_at: Option<Instant>,
    pub last_error: Option<String>,
    pub loading: LoadingProgress,
    pub view: TelemetryView,
    pub raw_telemetry: Option<Value>,
    pub history: MonitorHistory,
    pub logs: VecDeque<String>,
    pub log_scroll: usize,
    pub log_auto_scroll: bool,
    pub activity: Vec<ActivityRow>,
    pub activity_last_seq: Option<i64>,
    pub detail_slot_selected: usize,
    pub detail_kv_scroll: usize,
    pub show_quit_modal: bool,
    pub show_api_key: bool,
    pub has_child: bool,
    pub daemonized: bool,
    pub qr_cached_payload: Option<String>,
    pub qr_cached_matrix: Option<String>,
    pub connect_harness_idx: usize,
    pub connect_status: Option<(String, bool)>,
    show_key_attempted: bool,
    child: Option<Child>,
    log_rx: Option<Receiver<String>>,
}

impl MonitorState {
    pub fn from_config(cfg: MonitorLaunchConfig) -> Self {
        let trimmed_url = cfg.url.trim().trim_end_matches('/').to_string();
        let (root, prefix) = split_root_and_prefix(&trimmed_url);
        let lan_url = compute_lan_url(&trimmed_url);
        let has_child = cfg.child.is_some();
        let mut loading = LoadingProgress::default();
        loading.stage = if has_child {
            "Starting engine process...".to_string()
        } else {
            "Connecting to Strust server...".to_string()
        };
        let mut state = Self {
            url: trimmed_url,
            root,
            prefix,
            lan_url,
            api_key: cfg.api_key.filter(|s| !s.is_empty()),
            title: if cfg.title.trim().is_empty() {
                "Strust Monitor".to_string()
            } else {
                cfg.title
            },
            preset_name: cfg.preset_name.filter(|s| !s.is_empty()),
            phase: MonitorPhase::Loading,
            tab: MonitorTab::Overview,
            started_at: Instant::now(),
            spinner_tick: 0,
            health_ok: false,
            telemetry_ok: false,
            last_poll_at: None,
            last_error: None,
            loading,
            view: TelemetryView {
                status: "LOADING".to_string(),
                ..TelemetryView::default()
            },
            raw_telemetry: None,
            history: MonitorHistory::default(),
            logs: VecDeque::with_capacity(256),
            log_scroll: 0,
            log_auto_scroll: true,
            activity: Vec::new(),
            activity_last_seq: None,
            detail_slot_selected: 0,
            detail_kv_scroll: 0,
            show_quit_modal: false,
            show_api_key: false,
            has_child,
            daemonized: false,
            qr_cached_payload: None,
            qr_cached_matrix: None,
            connect_harness_idx: 0,
            connect_status: None,
            show_key_attempted: false,
            child: cfg.child,
            log_rx: cfg.log_rx,
        };
        state.refresh_qr_cache();
        state
    }

    /// Push a raw engine output line into the bounded log ring and update loading metadata.
    pub fn push_log_line(&mut self, raw: &str) {
        let clean = sanitize_terminal_line(raw);
        if clean.is_empty() {
            return;
        }
        parse_loading_line(&clean, &mut self.loading);
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(clean);
        if self.log_auto_scroll {
            self.log_scroll = self.logs.len();
        }
    }

    /// Apply a freshly fetched `/v1/telemetry` JSON document and record history samples.
    pub fn apply_telemetry(&mut self, data: Value) {
        let parsed = extract_telemetry_view(&data, &self.loading, self.preset_name.as_deref());
        if let Some(d) = parsed.decode_tok_s {
            self.history.push_decode(d);
        }
        if let Some(p) = parsed.prefill_tok_s {
            self.history.push_prefill(p);
        }
        if let Some(u) = parsed.gpu_util_pct {
            self.history.push_gpu_util(u);
        }
        if let (Some(used), Some(budget)) = (parsed.vram_used_mib, parsed.vram_budget_mib) {
            if budget > 0.0 {
                self.history.push_vram_pct((used / budget * 100.0).clamp(0.0, 100.0));
            }
        }
        if !parsed.embedded_activity.is_empty() && self.activity.is_empty() {
            self.activity = parsed.embedded_activity.clone();
        }
        let model_changed = self.view.model_id != parsed.model_id;
        self.view = parsed;
        self.raw_telemetry = Some(data);
        self.telemetry_ok = true;
        self.last_error = None;
        self.last_poll_at = Some(Instant::now());
        if self.phase == MonitorPhase::Loading {
            self.phase = MonitorPhase::Running;
            self.loading.stage = "Ready".to_string();
        }
        if model_changed {
            self.refresh_qr_cache();
        }
    }

    /// Apply a `/v1/activity` JSON payload (or embedded `activity` object).
    pub fn apply_activity(&mut self, data: &Value) {
        let (last_seq, rows) = parse_activity_payload(data);
        if last_seq.is_some() {
            self.activity_last_seq = last_seq;
        }
        if !rows.is_empty() {
            self.activity = rows;
        }
    }

    pub fn qr_payload(&self) -> String {
        let model = self
            .view
            .model_id
            .as_deref()
            .or(self.loading.model_hint.as_deref())
            .or(self.preset_name.as_deref());
        build_payload(&self.lan_url, model, self.api_key.as_deref(), "json")
    }

    pub fn refresh_qr_cache(&mut self) {
        let payload = self.qr_payload();
        if self.qr_cached_payload.as_deref() == Some(payload.as_str()) {
            return;
        }
        self.qr_cached_matrix = render_qr_utf8(&payload);
        self.qr_cached_payload = Some(payload);
    }

    pub fn uptime_secs(&self) -> f64 {
        if let Some(boot) = self.view.boot_time_s {
            if let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) {
                let diff = now.as_secs_f64() - boot;
                if diff >= 0.0 && diff < 365.0 * 86400.0 {
                    return diff;
                }
            }
        }
        self.started_at.elapsed().as_secs_f64()
    }

    /// Return the last meaningful engine log/stderr line, skipping synthetic exit notices.
    pub fn last_meaningful_log_line(&self) -> Option<String> {
        self.logs
            .iter()
            .rev()
            .find(|line| {
                let t = line.trim();
                !t.is_empty() && !t.starts_with("[strust] engine process exited")
            })
            .cloned()
    }

    fn drain_logs(&mut self) {
        let mut drained = Vec::new();
        let mut disconnected = false;
        if let Some(ref rx) = self.log_rx {
            loop {
                match rx.try_recv() {
                    Ok(line) => drained.push(line),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for line in drained {
            self.push_log_line(&line);
        }
        if disconnected {
            self.log_rx = None;
        }
    }

    /// Returns `true` when this monitor owns either a direct child engine or a
    /// daemonized Strata server launched by the child.
    pub fn owns_server(&self) -> bool {
        self.has_child || self.daemonized
    }

    /// Handle child process exit. Returns `true` when exit code `0` marks the
    /// launcher as daemonized so live telemetry monitoring continues.
    pub(crate) fn apply_child_exit(&mut self, code: Option<i32>) -> bool {
        self.child = None;
        self.has_child = false;
        if code == Some(0) {
            self.daemonized = true;
            if self.phase == MonitorPhase::Loading {
                self.phase = MonitorPhase::Running;
            }
            self.loading.stage = "Daemonized — attached to live server".to_string();
            self.push_log_line("[strust] launcher daemonized (exit 0); attached to live server");
            return true;
        }
        self.daemonized = false;
        self.phase = MonitorPhase::Exited(code);
        self.view.status = "EXITED".to_string();
        let msg = match code {
            Some(c) => format!("engine process exited with code {c}"),
            None => "engine process terminated by signal".to_string(),
        };
        self.loading.stage = msg.clone();
        self.push_log_line(&format!("[strust] {msg}"));
        false
    }

    fn poll_child_exit(&mut self) -> bool {
        let mut exit_result: Option<Option<i32>> = None;
        if let Some(ref mut child) = self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_result = Some(status.code());
                }
                Ok(None) => {}
                Err(err) => {
                    self.last_error = Some(format!("failed checking child status: {err}"));
                }
            }
        }
        if let Some(code) = exit_result {
            return self.apply_child_exit(code);
        }
        false
    }

    fn try_fetch_strata_api_key(&mut self) -> bool {
        if self.show_key_attempted {
            return false;
        }
        self.show_key_attempted = true;
        if let Some(key) = fetch_strata_api_key() {
            let changed = self.api_key.as_deref() != Some(key.as_str());
            self.api_key = Some(key);
            self.refresh_qr_cache();
            self.push_log_line("[strust] loaded active API key from strata launcher");
            return changed;
        }
        false
    }

    fn stop_child(&mut self) -> Option<String> {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        self.has_child = false;
        if self.daemonized {
            self.daemonized = false;
            return stop_daemonized_strata(Duration::from_secs(15)).err();
        }
        None
    }

    fn detach_child(&mut self) {
        // Dropping `std::process::Child` keeps the child running in the background.
        let _ = self.child.take();
        self.has_child = false;
        self.daemonized = false;
    }
}

/// Extract an active Strata API key (`sk-...`) from `strata launch --show-key` stdout.
pub fn parse_strata_show_key_output(stdout: &str) -> Option<String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("sk-") && !trimmed.contains(char::is_whitespace) {
        return Some(trimmed.to_string());
    }
    for line in stdout.lines() {
        let l = line.trim();
        if l.starts_with("sk-") && !l.contains(char::is_whitespace) {
            return Some(l.to_string());
        }
    }
    None
}

fn is_auth_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("authentication")
        || lower.contains("permission")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
        || lower.contains("401")
        || lower.contains("403")
}

fn fetch_strata_api_key() -> Option<String> {
    let bin = crate::serve::resolve_strata_runtime(None)?;
    let output = Command::new(&bin)
        .args(["launch", "--show-key"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_strata_show_key_output(&stdout)
}

fn stop_daemonized_strata(timeout: Duration) -> Result<(), String> {
    let bin = crate::serve::resolve_strata_runtime(None)
        .ok_or_else(|| "could not locate strata runtime binary".to_string())?;
    let mut child = Command::new(&bin)
        .args(["launch", "--stop"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("failed to run '{} launch --stop': {err}", bin.display()))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "'{} launch --stop' timed out after {}s",
                    bin.display(),
                    timeout.as_secs()
                ));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "failed waiting for '{} launch --stop': {err}",
                    bin.display()
                ));
            }
        }
    };
    if status.success() {
        Ok(())
    } else {
        let mut stderr_buf = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut stderr_buf);
        }
        let msg = stderr_buf.trim();
        if msg.is_empty() {
            Err(format!("'{} launch --stop' exited with {status}", bin.display()))
        } else {
            Err(format!("'{} launch --stop' failed: {msg}", bin.display()))
        }
    }
}

// ---------------------------------------------------------------------------
// Terminal lifecycle guard
// ---------------------------------------------------------------------------

struct TerminalGuard {
    active: bool,
}

impl TerminalGuard {
    fn enter() -> io::Result<(Self, Terminal<CrosstermBackend<Stdout>>)> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        let backend = CrosstermBackend::new(stdout);
        let terminal = Terminal::new(backend)?;
        Ok((Self { active: true }, terminal))
    }

    fn restore(&mut self) {
        if self.active {
            self.active = false;
            let _ = disable_raw_mode();
            let mut stdout = io::stdout();
            let _ = execute!(stdout, LeaveAlternateScreen);
            let _ = stdout.flush();
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

// ---------------------------------------------------------------------------
// Public entry point: interactive event loop
// ---------------------------------------------------------------------------

/// Runs the full-screen `ratatui` monitor until the user quits/detaches.
pub fn run_tui_monitor(cfg: MonitorLaunchConfig) -> ExitCode {
    run_tui_monitor_with_detail(cfg).0
}

/// Runs the full-screen `ratatui` monitor and returns `(exit_code, last_error_detail)`.
/// Normal `q`/Esc quit returns `(ExitCode::SUCCESS, None)`.
/// Early non-zero child exit returns the child's exit code plus the last meaningful stderr/log line.
pub fn run_tui_monitor_with_detail(cfg: MonitorLaunchConfig) -> (ExitCode, Option<String>) {
    let mut state = MonitorState::from_config(cfg);

    // Resolve credential/URL override cleanly using `crate::client::resolve_target`
    // when no explicit API key was supplied.
    if state.api_key.is_none() {
        if let Ok((r, p, cred, _)) = resolve_target(Some(&state.url), None, None, Some(1.5)) {
            state.root = r;
            state.prefix = p;
            state.api_key = cred;
            state.refresh_qr_cache();
        }
    }

    // Background polling channel so network timeouts never freeze keyboard input.
    enum PollMsg {
        Health(bool),
        Telemetry(Value),
        Activity(Value),
        Error(String),
    }

    let (poll_tx, poll_rx) = mpsc::channel::<PollMsg>();
    let mut poll_in_flight = false;
    let mut next_poll = Instant::now();
    let mut next_activity_poll = Instant::now();
    let mut last_tick = Instant::now();

    let (mut guard, mut terminal) = match TerminalGuard::enter() {
        Ok(pair) => pair,
        Err(err) => {
            let msg = format!("failed to initialize terminal UI: {err}");
            eprintln!("strust monitor: {msg}");
            return (ExitCode::from(1), Some(msg));
        }
    };

    let mut exit_code = ExitCode::SUCCESS;

    loop {
        state.drain_logs();
        if state.poll_child_exit() {
            next_poll = Instant::now();
            if state.api_key.is_none() {
                state.try_fetch_strata_api_key();
            }
        }

        // Drain completed async polls.
        while let Ok(msg) = poll_rx.try_recv() {
            poll_in_flight = false;
            match msg {
                PollMsg::Health(ok) => {
                    state.health_ok = ok;
                    if ok && state.phase == MonitorPhase::Loading {
                        state.loading.stage = "Server healthy — loading telemetry...".to_string();
                    }
                }
                PollMsg::Telemetry(val) => {
                    state.health_ok = true;
                    state.apply_telemetry(val);
                }
                PollMsg::Activity(val) => {
                    state.apply_activity(&val);
                }
                PollMsg::Error(err) => {
                    if is_auth_error(&err)
                        && !state.has_child
                        && state.try_fetch_strata_api_key()
                    {
                        state.last_error = None;
                        next_poll = Instant::now();
                    } else {
                        state.last_error = Some(err);
                        if state.phase == MonitorPhase::Running {
                            state.view.status = "OFFLINE".to_string();
                        }
                    }
                }
            }
        }

        // Schedule next poll according to phase.
        let now = Instant::now();
        let should_poll = !poll_in_flight
            && !matches!(state.phase, MonitorPhase::Exited(_))
            && now >= next_poll;
        if should_poll {
            poll_in_flight = true;
            let poll_interval = match state.phase {
                MonitorPhase::Loading => LOADING_POLL_INTERVAL,
                MonitorPhase::Running => RUNNING_POLL_INTERVAL,
                MonitorPhase::Exited(_) => RUNNING_POLL_INTERVAL,
            };
            next_poll = now + poll_interval;
            let want_activity =
                state.phase == MonitorPhase::Running && now >= next_activity_poll;
            if want_activity {
                next_activity_poll = now + ACTIVITY_POLL_INTERVAL;
            }
            let root = state.root.clone();
            let prefix = state.prefix.clone();
            let key = state.api_key.clone();
            let tx = poll_tx.clone();
            let is_loading = state.phase == MonitorPhase::Loading;
            thread::spawn(move || {
                let cred = key.as_deref();
                let timeout = if is_loading { 0.8 } else { 1.5 };
                if is_loading {
                    let health_ok = check_health(&root, &prefix, cred, timeout);
                    let _ = tx.send(PollMsg::Health(health_ok));
                    if !health_ok {
                        return;
                    }
                }
                match fetch_json(&root, &prefix, "/v1/telemetry", cred, timeout) {
                    Ok(val) => {
                        let _ = tx.send(PollMsg::Telemetry(val));
                    }
                    Err(SnapshotError::Fallback) => {
                        if is_loading {
                            // Server answered /health but has no /v1/telemetry — promote to Running with /v1/models fallback.
                            if let Ok(models) =
                                fetch_json(&root, &prefix, "/v1/models", cred, timeout)
                            {
                                let id = models
                                    .get("data")
                                    .and_then(Value::as_array)
                                    .and_then(|a| a.first())
                                    .and_then(|m| m.get("id"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let synth = serde_json::json!({
                                    "instance": {"state": "ready"},
                                    "model": {"id": id, "loaded": !id.is_empty()},
                                });
                                let _ = tx.send(PollMsg::Telemetry(synth));
                                return;
                            }
                        }
                        let _ = tx.send(PollMsg::Error(
                            "server does not expose /v1/telemetry".to_string(),
                        ));
                    }
                    Err(SnapshotError::Failure { message, .. }) => {
                        let _ = tx.send(PollMsg::Error(message));
                    }
                }
                if want_activity {
                    if let Ok(act) =
                        fetch_json(&root, &prefix, "/v1/activity", cred, timeout)
                    {
                        let _ = tx.send(PollMsg::Activity(act));
                    }
                }
            });
        }

        if now.duration_since(last_tick) >= TICK_INTERVAL {
            state.spinner_tick = state.spinner_tick.wrapping_add(1);
            last_tick = now;
        }

        if let Err(err) = terminal.draw(|f| render_monitor_frame(f, &state)) {
            state.last_error = Some(err.to_string());
            exit_code = ExitCode::from(1);
            break;
        }

        let timeout = TICK_INTERVAL.saturating_sub(last_tick.elapsed());
        if let Ok(true) = event::poll(timeout.max(Duration::from_millis(16))) {
            if let Ok(Event::Key(key)) = event::read() {
                if key.kind == KeyEventKind::Press {
                    if key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('c')
                    {
                        if state.owns_server() {
                            state.show_quit_modal = true;
                        } else {
                            break;
                        }
                    } else {
                        match handle_key_event(&mut state, key) {
                            QuitAction::None => {
                                // Check if `r` triggered immediate refresh.
                                if matches!(key.code, KeyCode::Char('r') | KeyCode::Char('R'))
                                    && !state.show_quit_modal
                                {
                                    next_poll = Instant::now();
                                    next_activity_poll = Instant::now();
                                }
                            }
                            QuitAction::StopAndExit => {
                                if state.daemonized {
                                    guard.restore();
                                    eprintln!("[strust] stopping Strata server...");
                                }
                                if let Some(err) = state.stop_child() {
                                    guard.restore();
                                    eprintln!("[strust] {err}");
                                }
                                break;
                            }
                            QuitAction::DetachAndExit => {
                                state.detach_child();
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    guard.restore();
    if let MonitorPhase::Exited(Some(code)) = state.phase {
        if code != 0 {
            let detail = state
                .last_meaningful_log_line()
                .or_else(|| state.last_error.clone());
            return (ExitCode::from(code.clamp(1, 255) as u8), detail);
        }
    }
    let detail = if exit_code != ExitCode::SUCCESS {
        state.last_error.clone()
    } else {
        None
    };
    (exit_code, detail)
}

/// Pure keyboard input handler (separated for unit testing).
pub fn handle_key_event(state: &mut MonitorState, key: KeyEvent) -> QuitAction {
    if state.show_quit_modal {
        return match key.code {
            KeyCode::Char('s') | KeyCode::Char('S') => QuitAction::StopAndExit,
            KeyCode::Char('d') | KeyCode::Char('D') => QuitAction::DetachAndExit,
            KeyCode::Char('c') | KeyCode::Char('C') | KeyCode::Esc => {
                state.show_quit_modal = false;
                QuitAction::None
            }
            _ => QuitAction::None,
        };
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => {
            if state.owns_server() {
                state.show_quit_modal = true;
                QuitAction::None
            } else {
                QuitAction::DetachAndExit
            }
        }
        KeyCode::Char('1') => {
            state.tab = MonitorTab::Overview;
            QuitAction::None
        }
        KeyCode::Char('2') => {
            state.tab = MonitorTab::Detail;
            QuitAction::None
        }
        KeyCode::Char('3') => {
            state.tab = MonitorTab::Slots;
            QuitAction::None
        }
        KeyCode::Char('4') => {
            state.tab = MonitorTab::Hardware;
            QuitAction::None
        }
        KeyCode::Char('5') => {
            state.tab = MonitorTab::Tuning;
            QuitAction::None
        }
        KeyCode::Char('6') => {
            state.tab = MonitorTab::Logs;
            QuitAction::None
        }
        KeyCode::Char('7') => {
            state.tab = MonitorTab::Qr;
            state.refresh_qr_cache();
            QuitAction::None
        }
        KeyCode::Tab | KeyCode::Right => {
            state.tab = state.tab.next();
            if state.tab == MonitorTab::Qr {
                state.refresh_qr_cache();
            }
            QuitAction::None
        }
        KeyCode::BackTab | KeyCode::Left => {
            state.tab = state.tab.prev();
            if state.tab == MonitorTab::Qr {
                state.refresh_qr_cache();
            }
            QuitAction::None
        }
        KeyCode::Char('p') | KeyCode::Char('P') => {
            if state.tab == MonitorTab::Logs || matches!(state.phase, MonitorPhase::Loading) {
                state.log_auto_scroll = !state.log_auto_scroll;
            }
            QuitAction::None
        }
        KeyCode::Char('k') | KeyCode::Char('K') => {
            if state.tab == MonitorTab::Qr {
                state.show_api_key = !state.show_api_key;
            }
            QuitAction::None
        }
        KeyCode::Char('j') | KeyCode::Char('J') | KeyCode::Char('n') | KeyCode::Char('N') => {
            if state.tab == MonitorTab::Qr {
                state.connect_harness_idx =
                    (state.connect_harness_idx + 1) % MONITOR_HARNESSES.len();
            }
            QuitAction::None
        }
        KeyCode::Char('h') | KeyCode::Char('H') => {
            if state.tab == MonitorTab::Qr {
                state.connect_harness_idx =
                    (state.connect_harness_idx + MONITOR_HARNESSES.len() - 1)
                        % MONITOR_HARNESSES.len();
            }
            QuitAction::None
        }
        KeyCode::Char('a') | KeyCode::Char('A') | KeyCode::Enter => {
            if state.tab == MonitorTab::Qr {
                apply_selected_harness(state);
            }
            QuitAction::None
        }
        KeyCode::Up => {
            if state.tab == MonitorTab::Qr {
                state.connect_harness_idx =
                    (state.connect_harness_idx + MONITOR_HARNESSES.len() - 1)
                        % MONITOR_HARNESSES.len();
                return QuitAction::None;
            }
            match state.phase {
                MonitorPhase::Loading | MonitorPhase::Exited(_) => {
                    state.log_auto_scroll = false;
                    state.log_scroll = state.log_scroll.saturating_sub(1);
                }
                MonitorPhase::Running => match state.tab {
                    MonitorTab::Logs => {
                        state.log_auto_scroll = false;
                        state.log_scroll = state.log_scroll.saturating_sub(1);
                    }
                    MonitorTab::Detail => {
                        state.detail_kv_scroll = state.detail_kv_scroll.saturating_sub(1);
                        if state.detail_slot_selected > 0 {
                            state.detail_slot_selected -= 1;
                        }
                    }
                    MonitorTab::Slots => {
                        if state.detail_slot_selected > 0 {
                            state.detail_slot_selected -= 1;
                        }
                    }
                    _ => {}
                },
            }
            QuitAction::None
        }
        KeyCode::Down => {
            if state.tab == MonitorTab::Qr {
                state.connect_harness_idx =
                    (state.connect_harness_idx + 1) % MONITOR_HARNESSES.len();
                return QuitAction::None;
            }
            match state.phase {
                MonitorPhase::Loading | MonitorPhase::Exited(_) => {
                    let max = state.logs.len();
                    state.log_scroll = (state.log_scroll + 1).min(max);
                    if state.log_scroll >= max {
                        state.log_auto_scroll = true;
                    }
                }
                MonitorPhase::Running => match state.tab {
                    MonitorTab::Logs => {
                        let max = state.logs.len();
                        state.log_scroll = (state.log_scroll + 1).min(max);
                        if state.log_scroll >= max {
                            state.log_auto_scroll = true;
                        }
                    }
                    MonitorTab::Detail => {
                        let max_kv = state.view.kv_pairs.len().saturating_sub(1);
                        state.detail_kv_scroll = (state.detail_kv_scroll + 1).min(max_kv);
                        if state.detail_slot_selected + 1 < state.view.slots.len() {
                            state.detail_slot_selected += 1;
                        }
                    }
                    MonitorTab::Slots => {
                        if state.detail_slot_selected + 1 < state.view.slots.len() {
                            state.detail_slot_selected += 1;
                        }
                    }
                    _ => {}
                },
            }
            QuitAction::None
        }
        KeyCode::PageUp => {
            if matches!(state.phase, MonitorPhase::Loading | MonitorPhase::Exited(_))
                || state.tab == MonitorTab::Logs
            {
                state.log_auto_scroll = false;
                state.log_scroll = state.log_scroll.saturating_sub(10);
            } else if state.tab == MonitorTab::Detail {
                state.detail_kv_scroll = state.detail_kv_scroll.saturating_sub(10);
            }
            QuitAction::None
        }
        KeyCode::PageDown => {
            if matches!(state.phase, MonitorPhase::Loading | MonitorPhase::Exited(_))
                || state.tab == MonitorTab::Logs
            {
                let max = state.logs.len();
                state.log_scroll = (state.log_scroll + 10).min(max);
                if state.log_scroll >= max {
                    state.log_auto_scroll = true;
                }
            } else if state.tab == MonitorTab::Detail {
                let max_kv = state.view.kv_pairs.len().saturating_sub(1);
                state.detail_kv_scroll = (state.detail_kv_scroll + 10).min(max_kv);
            }
            QuitAction::None
        }
        KeyCode::Home => {
            if matches!(state.phase, MonitorPhase::Loading | MonitorPhase::Exited(_))
                || state.tab == MonitorTab::Logs
            {
                state.log_auto_scroll = false;
                state.log_scroll = 0;
            } else if state.tab == MonitorTab::Detail || state.tab == MonitorTab::Slots {
                if state.tab == MonitorTab::Detail {
                    state.detail_kv_scroll = 0;
                }
                state.detail_slot_selected = 0;
            }
            QuitAction::None
        }
        KeyCode::End => {
            if matches!(state.phase, MonitorPhase::Loading | MonitorPhase::Exited(_))
                || state.tab == MonitorTab::Logs
            {
                state.log_scroll = state.logs.len();
                state.log_auto_scroll = true;
            } else if state.tab == MonitorTab::Detail || state.tab == MonitorTab::Slots {
                if state.tab == MonitorTab::Detail {
                    state.detail_kv_scroll = state.view.kv_pairs.len().saturating_sub(1);
                }
                state.detail_slot_selected = state.view.slots.len().saturating_sub(1);
            }
            QuitAction::None
        }
        _ => QuitAction::None,
    }
}

// ---------------------------------------------------------------------------
// Public rendering entry point
// ---------------------------------------------------------------------------

/// Renders a single frame of the monitor UI (usable with `TestBackend`).
pub fn render_monitor_frame(f: &mut Frame, state: &MonitorState) {
    let area = f.area();
    if area.width < 20 || area.height < 6 {
        let msg = Paragraph::new("Too small\n(min 20x6)")
            .style(Style::default().fg(C_AMBER))
            .wrap(Wrap { trim: false });
        f.render_widget(msg, area);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // header + tab bar
            Constraint::Min(1),    // main body
            Constraint::Length(1), // footer key hints
        ])
        .split(area);

    render_header(f, chunks[0], state);

    match (&state.phase, state.tab) {
        (MonitorPhase::Loading, MonitorTab::Qr) => render_qr_tab(f, chunks[1], state),
        (MonitorPhase::Loading, _) => render_loading_screen(f, chunks[1], state),
        (MonitorPhase::Exited(code), MonitorTab::Qr) => {
            let _ = code;
            render_qr_tab(f, chunks[1], state);
        }
        (MonitorPhase::Exited(code), _) => render_exited_screen(f, chunks[1], state, *code),
        (MonitorPhase::Running, MonitorTab::Overview) => render_overview_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Detail) => render_detail_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Slots) => render_slots_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Hardware) => render_hardware_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Tuning) => render_tuning_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Logs) => render_logs_tab(f, chunks[1], state),
        (MonitorPhase::Running, MonitorTab::Qr) => render_qr_tab(f, chunks[1], state),
    }

    render_footer(f, chunks[2], state);

    if state.show_quit_modal {
        render_quit_modal(f, area);
    }
}

// ---------------------------------------------------------------------------
// Header & Footer
// ---------------------------------------------------------------------------

fn render_header(f: &mut Frame, area: Rect, state: &MonitorState) {
    let (badge_text, badge_color) = match &state.phase {
        MonitorPhase::Loading => ("LOADING", C_AMBER),
        MonitorPhase::Exited(_) => ("EXITED", C_RED),
        MonitorPhase::Running => match state.view.status.as_str() {
            "BUSY" => ("BUSY", C_CYAN),
            "DRAINING" => ("DRAINING", C_AMBER),
            "ERROR" => ("ERROR", C_RED),
            "OFFLINE" => ("OFFLINE", C_RED),
            "LOADING" => ("LOADING", C_AMBER),
            _ => ("READY", C_ACCENT),
        },
    };

    let uptime = format_duration(state.uptime_secs());
    let title_line = Line::from(vec![
        Span::styled(
            format!(" {} ", state.title),
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", Style::default().fg(C_BORDER)),
        Span::styled(state.url.as_str(), Style::default().fg(Color::White)),
        Span::raw("  "),
        Span::styled(
            format!(" {badge_text} "),
            Style::default()
                .fg(Color::Black)
                .bg(badge_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  up {uptime}"), Style::default().fg(C_MUTED)),
    ]);

    let mut tab_spans: Vec<Span> = Vec::new();
    for tab in MonitorTab::ALL {
        let active = tab == state.tab;
        let label = format!("[{}] {}", tab.index() + 1, tab.label());
        if active {
            tab_spans.push(Span::styled(
                format!(" {label} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(C_ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            tab_spans.push(Span::styled(
                format!(" {label} "),
                Style::default().fg(C_MUTED),
            ));
        }
        tab_spans.push(Span::raw(" "));
    }
    if let Some(ref preset) = state.preset_name {
        tab_spans.push(Span::styled(
            format!(" · preset: {preset}"),
            Style::default().fg(C_VIOLET),
        ));
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if matches!(state.phase, MonitorPhase::Exited(_)) {
            C_RED
        } else {
            C_BORDER
        }));

    let inner = block.inner(area);
    f.render_widget(block, area);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(inner);
    if !rows.is_empty() {
        f.render_widget(Paragraph::new(title_line), rows[0]);
    }
    if rows.len() > 1 {
        f.render_widget(Paragraph::new(Line::from(tab_spans)), rows[1]);
    }
}

fn render_footer(f: &mut Frame, area: Rect, state: &MonitorState) {
    let mut hints = vec![
        Span::styled(" 1-7/Tab", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(" tabs  ", Style::default().fg(C_MUTED)),
    ];
    match state.tab {
        MonitorTab::Logs => {
            hints.push(Span::styled("↑/↓/PgUp/PgDn", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(" scroll  ", Style::default().fg(C_MUTED)));
            hints.push(Span::styled("p", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(
                if state.log_auto_scroll { " pause  " } else { " resume  " },
                Style::default().fg(C_MUTED),
            ));
        }
        MonitorTab::Detail | MonitorTab::Slots => {
            hints.push(Span::styled("↑/↓", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(" scroll  ", Style::default().fg(C_MUTED)));
        }
        MonitorTab::Qr => {
            hints.push(Span::styled("↑/↓/j/h/n", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(" harness  ", Style::default().fg(C_MUTED)));
            hints.push(Span::styled("a/Enter", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(" apply  ", Style::default().fg(C_MUTED)));
            hints.push(Span::styled("k", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
            hints.push(Span::styled(
                if state.show_api_key { " hide key  " } else { " show key  " },
                Style::default().fg(C_MUTED),
            ));
        }
        MonitorTab::Overview | MonitorTab::Hardware | MonitorTab::Tuning => {}
    }
    hints.push(Span::styled("r", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
    hints.push(Span::styled(" refresh  ", Style::default().fg(C_MUTED)));
    hints.push(Span::styled("q/Esc", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)));
    hints.push(Span::styled(
        if state.owns_server() { " menu" } else { " quit" },
        Style::default().fg(C_MUTED),
    ));

    if let Some(ref err) = state.last_error {
        hints.push(Span::styled("  │ ", Style::default().fg(C_BORDER)));
        hints.push(Span::styled(
            truncate_chars(err, 48),
            Style::default().fg(C_AMBER),
        ));
    }

    f.render_widget(Paragraph::new(Line::from(hints)), area);
}

// ---------------------------------------------------------------------------
// Phase: Model Loading Screen
// ---------------------------------------------------------------------------

fn render_loading_screen(f: &mut Frame, area: Rect, state: &MonitorState) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7), // spinner + parsed hardware/VRAM/expert badges
            Constraint::Min(4),    // live scrolling boot log
        ])
        .split(area);

    let spinner = SPINNER_FRAMES[state.spinner_tick % SPINNER_FRAMES.len()];
    let elapsed = format_duration(state.started_at.elapsed().as_secs_f64());

    let mut badge_spans = Vec::new();
    let push_badge = |spans: &mut Vec<Span>, label: &str, value: String, color: Color| {
        spans.push(Span::styled(
            format!(" {label}: "),
            Style::default().fg(C_MUTED),
        ));
        spans.push(Span::styled(
            format!("{value} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
    };

    if state.loading.mmap_active {
        push_badge(&mut badge_spans, "mmap", "ACTIVE".to_string(), C_ACCENT);
    }
    if let Some(ms) = state.loading.load_ms {
        push_badge(&mut badge_spans, "load", format!("{ms:.0} ms"), C_CYAN);
    }
    if let (Some(g), Some(t)) = (state.loading.experts_gpu, state.loading.experts_total) {
        push_badge(
            &mut badge_spans,
            "experts",
            format!("{g}/{t} GPU"),
            if t > 0 && g == t { C_ACCENT } else { C_AMBER },
        );
    }
    if let Some(used) = state.loading.vram_used_mib {
        let v_str = match state.loading.vram_budget_mib {
            Some(b) if b > 0.0 => format!("{used:.0}/{b:.0} MiB"),
            _ => format!("{used:.0} MiB"),
        };
        push_badge(&mut badge_spans, "VRAM", v_str, C_CYAN);
    }
    if let Some(ref ds) = state.loading.dspark_status {
        let c = if ds == "on" || ds == "active" {
            C_ACCENT
        } else {
            C_MUTED
        };
        push_badge(&mut badge_spans, "dspark", ds.to_uppercase(), c);
    }
    if let Some(vis) = state.loading.vision_detected {
        push_badge(
            &mut badge_spans,
            "vision",
            if vis { "ON" } else { "OFF" }.to_string(),
            if vis { C_VIOLET } else { C_MUTED },
        );
    }
    if badge_spans.is_empty() {
        badge_spans.push(Span::styled(
            "Waiting for engine startup telemetry...",
            Style::default().fg(C_MUTED),
        ));
    }

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{spinner} "),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                &state.loading.stage,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("   elapsed {elapsed}"),
                Style::default().fg(C_MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled("Endpoint: ", Style::default().fg(C_MUTED)),
            Span::styled(&state.url, Style::default().fg(C_CYAN)),
            Span::styled("   /health: ", Style::default().fg(C_MUTED)),
            Span::styled(
                if state.health_ok { "OK" } else { "waiting" },
                Style::default().fg(if state.health_ok { C_ACCENT } else { C_AMBER }),
            ),
            if let Some(ref addr) = state.loading.listening_addr {
                Span::styled(format!("   listening: {addr}"), Style::default().fg(C_ACCENT))
            } else {
                Span::raw("")
            },
        ]),
        Line::from(""),
        Line::from(badge_spans),
    ];

    if state.loading.model_hint.is_some()
        || state.loading.quant_hint.is_some()
        || state.loading.ctx_hint.is_some()
    {
        let mut meta = Vec::new();
        if let Some(ref m) = state.loading.model_hint {
            meta.push(format!("model={m}"));
        }
        if let Some(ref q) = state.loading.quant_hint {
            meta.push(format!("quant={q}"));
        }
        if let Some(c) = state.loading.ctx_hint {
            meta.push(format!("ctx={c}"));
        }
        if let Some(ref a) = state.loading.arch_hint {
            meta.push(format!("arch={a}"));
        }
        lines.push(Line::from(Span::styled(
            meta.join("  ·  "),
            Style::default().fg(C_MUTED),
        )));
    }

    let status_block = Block::default()
        .title(Span::styled(
            " Model Loading ",
            Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_AMBER));
    f.render_widget(
        Paragraph::new(lines).block(status_block).wrap(Wrap { trim: false }),
        sections[0],
    );

    render_log_pane(
        f,
        sections[1],
        state,
        " Boot Log (live stdout/stderr) ",
        C_BORDER,
    );
}

fn render_exited_screen(f: &mut Frame, area: Rect, state: &MonitorState, code: Option<i32>) {
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(5), Constraint::Min(4)])
        .split(area);

    let code_label = match code {
        Some(c) => format!("exit code {c}"),
        None => "terminated by signal".to_string(),
    };
    let mut banner_lines = vec![
        Line::from(vec![
            Span::styled(
                "Engine Process Exited ",
                Style::default().fg(C_RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("({code_label})"), Style::default().fg(C_AMBER)),
        ]),
    ];
    if let Some(last) = state.last_meaningful_log_line() {
        banner_lines.push(Line::from(Span::styled(
            format!("Last output: {last}"),
            Style::default().fg(C_AMBER),
        )));
    }
    banner_lines.push(Line::from(Span::styled(
        "Inspect the logs below for diagnostics. Press q/Esc to exit or 7 for QR info.",
        Style::default().fg(C_MUTED),
    )));
    let banner = Paragraph::new(banner_lines)
    .block(
        Block::default()
            .title(Span::styled(
                " Crashed / Stopped ",
                Style::default().fg(C_RED).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_RED)),
    );
    f.render_widget(banner, sections[0]);

    render_log_pane(
        f,
        sections[1],
        state,
        " Captured Engine Logs (scroll with ↑/↓/PgUp/PgDn) ",
        C_RED,
    );
}

// ---------------------------------------------------------------------------
// Tab 1: Overview (1:1 with overview.py / dashboard.py)
// ---------------------------------------------------------------------------

fn render_overview_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // Model & Engine card
            Constraint::Length(8), // GPU & Memory Gauges
            Constraint::Min(8),    // Throughput sparklines + activity + recent requests
        ])
        .split(area);

    render_model_engine_card(f, vertical[0], state);
    render_gauges_card(f, vertical[1], state);
    render_throughput_section(f, vertical[2], state);
}

fn render_model_engine_card(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let model_name = v
        .model_id
        .as_deref()
        .or(state.loading.model_hint.as_deref())
        .or(state.preset_name.as_deref())
        .unwrap_or("(loading / unknown)");
    let quant = v
        .quant
        .as_deref()
        .or(state.loading.quant_hint.as_deref())
        .unwrap_or("--");
    let ctx_str = v
        .context_limit
        .or(state.loading.ctx_hint)
        .map(format_ctx)
        .unwrap_or_else(|| "--".to_string());

    let (vision_label, vision_color) = match v.vision.or(state.loading.vision_detected) {
        Some(true) => (" VISION ON ", C_CYAN),
        Some(false) => (" TEXT ONLY ", C_MUTED),
        None => (" VISION ? ", C_MUTED),
    };

    let dspark_text = if let Some(ref s) = v.dspark.status {
        s.to_uppercase()
    } else if let Some(on) = v.dspark.enabled {
        if on { "ON" } else { "OFF" }.to_string()
    } else if let Some(ref s) = state.loading.dspark_status {
        s.to_uppercase()
    } else {
        "N/A".to_string()
    };
    let dspark_color = match dspark_text.as_str() {
        "ON" | "ACTIVE" | "ENABLED" | "DSPARK" => C_ACCENT,
        "AUTO" => C_AMBER,
        _ => C_MUTED,
    };

    let lora_text = if v.loras.is_empty() {
        "none".to_string()
    } else {
        v.loras.join(", ")
    };

    let gpu_label = v
        .gpu_name
        .as_deref()
        .map(short_gpu_name)
        .unwrap_or("GPU");

    let mut lines = vec![
        Line::from(vec![
            Span::styled("Model: ", Style::default().fg(C_MUTED)),
            Span::styled(
                model_name,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                vision_label,
                Style::default()
                    .fg(Color::Black)
                    .bg(vision_color)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Quant: ", Style::default().fg(C_MUTED)),
            Span::styled(quant, Style::default().fg(C_CYAN)),
            Span::styled("   Context: ", Style::default().fg(C_MUTED)),
            Span::styled(ctx_str, Style::default().fg(Color::White)),
            Span::styled("   DSpark: ", Style::default().fg(C_MUTED)),
            Span::styled(
                dspark_text,
                Style::default().fg(dspark_color).add_modifier(Modifier::BOLD),
            ),
            if let Some(ref arch) = v.gpu_arch {
                Span::styled(
                    format!("   GPU: {gpu_label} ({arch})"),
                    Style::default().fg(C_MUTED),
                )
            } else {
                Span::styled(format!("   GPU: {gpu_label}"), Style::default().fg(C_MUTED))
            },
        ]),
        Line::from(vec![
            Span::styled("LoRA:  ", Style::default().fg(C_MUTED)),
            Span::styled(
                truncate_chars(&lora_text, 64),
                Style::default().fg(if v.loras.is_empty() { C_MUTED } else { C_VIOLET }),
            ),
            if let Some(ref topo) = v.topology_mode {
                Span::styled(format!("   Topology: {topo}"), Style::default().fg(C_MUTED))
            } else {
                Span::raw("")
            },
        ]),
    ];
    if let Some(ref id) = v.instance_id {
        lines.push(Line::from(vec![
            Span::styled("Inst:  ", Style::default().fg(C_MUTED)),
            Span::styled(id, Style::default().fg(C_MUTED)),
        ]));
    }

    let block = Block::default()
        .title(Span::styled(
            " Model & Engine ",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));

    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_gauges_card(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let block = Block::default()
        .title(Span::styled(
            " GPU, Experts & Memory ",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(inner);

    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3)])
        .split(cols[0]);
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3)])
        .split(cols[1]);

    // 1. GPU VRAM gauge
    let (vram_ratio, vram_label) = match (v.vram_used_mib, v.vram_budget_mib) {
        (Some(used), Some(budget)) if budget > 0.0 => {
            let r = (used / budget).clamp(0.0, 1.0);
            (r, format!("{used:.0} / {budget:.0} MiB ({:.1}%)", r * 100.0))
        }
        (Some(used), _) => (0.0, format!("{used:.0} MiB")),
        _ => (0.0, "-- / -- MiB".to_string()),
    };
    let vram_color = if vram_ratio > 0.92 { C_RED } else if vram_ratio > 0.80 { C_AMBER } else { C_ACCENT };
    render_labeled_gauge(f, left_rows[0], "GPU VRAM", vram_ratio, vram_label, vram_color);

    // 2. MoE Expert residency gauge
    let (exp_ratio, exp_label) = match (v.experts_on_gpu, v.experts_total) {
        (Some(on_gpu), Some(total)) if total > 0 => {
            let r = (on_gpu as f64 / total as f64).clamp(0.0, 1.0);
            let mut label = format!("{on_gpu} / {total} GPU ({:.1}%)", r * 100.0);
            if let Some(mb) = v.expert_cache_mib {
                label.push_str(&format!(" · {:.1} GiB", mb / 1024.0));
            }
            (r, label)
        }
        (Some(on_gpu), _) => (0.0, format!("{on_gpu} experts GPU")),
        _ => (0.0, "-- / -- experts".to_string()),
    };
    render_labeled_gauge(f, left_rows[1], "MoE Experts", exp_ratio, exp_label, C_CYAN);

    // 3. System RAM gauge
    let (ram_ratio, ram_label) = match (v.ram_used_gib, v.ram_total_gib) {
        (Some(used), Some(total)) if total > 0.0 => {
            let r = (used / total).clamp(0.0, 1.0);
            (r, format!("{used:.1} / {total:.1} GiB ({:.1}%)", r * 100.0))
        }
        _ => (0.0, "-- / -- GiB".to_string()),
    };
    let ram_color = if ram_ratio > 0.90 { C_RED } else { C_VIOLET };
    render_labeled_gauge(f, right_rows[0], "System RAM", ram_ratio, ram_label, ram_color);

    // 4. GPU duty-cycle limit (or live GPU util fallback)
    let (duty_title, duty_ratio, duty_label, duty_color) = match v.gpu_usage_limit {
        Some(limit) => {
            let r = (limit as f64 / 100.0).clamp(0.0, 1.0);
            let extra = v
                .gpu_util_pct
                .map(|u| format!(" (util {u:.0}%)"))
                .unwrap_or_default();
            ("GPU Duty Limit", r, format!("{limit}% limit{extra}"), C_AMBER)
        }
        None => match v.gpu_util_pct {
            Some(util) => {
                let r = (util / 100.0).clamp(0.0, 1.0);
                ("GPU Utilization", r, format!("{util:.0}%"), C_BLUE)
            }
            None => ("GPU Duty Limit", 0.0, "--".to_string(), C_MUTED),
        },
    };
    render_labeled_gauge(f, right_rows[1], duty_title, duty_ratio, duty_label, duty_color);
}

fn render_labeled_gauge(
    f: &mut Frame,
    area: Rect,
    title: &str,
    ratio: f64,
    label: String,
    color: Color,
) {
    let gauge = Gauge::default()
        .block(
            Block::default()
                .title(Span::styled(
                    format!(" {title} "),
                    Style::default().fg(Color::White),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        )
        .gauge_style(Style::default().fg(color).bg(C_TRACK))
        .ratio(ratio.clamp(0.0, 1.0))
        .label(Span::styled(
            label,
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    f.render_widget(gauge, area);
}

fn render_throughput_section(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    // Left: Sparklines for decode + prefill tok/s (last 60 samples)
    let spark_block = Block::default()
        .title(Span::styled(
            " Throughput History (60 samples) ",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));
    let spark_inner = spark_block.inner(cols[0]);
    f.render_widget(spark_block, cols[0]);

    let srows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(2),
            Constraint::Length(1),
            Constraint::Min(2),
        ])
        .split(spark_inner);

    let (d_avg, d_min, d_max) = MonitorHistory::stats(&state.history.decode_tok_s);
    let decode_now = v.decode_tok_s.or(v.answer_tok_s);
    let d_count = state.history.decode_tok_s.len();
    let d_hint = if d_count < 3 {
        format!("  ({d_count}/{HISTORY_LEN})")
    } else {
        String::new()
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Decode  ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(
                fmt_opt_rate(decode_now),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "   avg {}  min {}  max {}{d_hint}",
                    fmt_opt_f64(d_avg, 1),
                    fmt_opt_f64(d_min, 1),
                    fmt_opt_f64(d_max, 1),
                ),
                Style::default().fg(C_MUTED),
            ),
        ])),
        srows[0],
    );
    let (decode_data, decode_max) =
        MonitorHistory::spark_data_padded(&state.history.decode_tok_s, 10.0, srows[1].width as usize);
    f.render_widget(
        Sparkline::default()
            .data(&decode_data)
            .max(decode_max)
            .style(Style::default().fg(C_ACCENT).bg(C_TRACK)),
        srows[1],
    );

    let (p_avg, p_min, p_max) = MonitorHistory::stats(&state.history.prefill_tok_s);
    let p_count = state.history.prefill_tok_s.len();
    let p_hint = if p_count < 3 {
        format!("  ({p_count}/{HISTORY_LEN})")
    } else {
        String::new()
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Prefill ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
            Span::styled(
                fmt_opt_rate(v.prefill_tok_s),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "   avg {}  min {}  max {}{p_hint}",
                    fmt_opt_f64(p_avg, 1),
                    fmt_opt_f64(p_min, 1),
                    fmt_opt_f64(p_max, 1),
                ),
                Style::default().fg(C_MUTED),
            ),
        ])),
        srows[2],
    );
    let (prefill_data, prefill_max) =
        MonitorHistory::spark_data_padded(&state.history.prefill_tok_s, 10.0, srows[3].width as usize);
    f.render_widget(
        Sparkline::default()
            .data(&prefill_data)
            .max(prefill_max)
            .style(Style::default().fg(C_CYAN).bg(C_TRACK)),
        srows[3],
    );

    // Right: Slots, totals & recent requests
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(5), Constraint::Min(3)])
        .split(cols[1]);

    let slots_text = match (v.active_slots, v.total_slots) {
        (Some(a), Some(t)) => format!("{a} / {t} active"),
        (Some(a), None) => format!("{a} active"),
        _ => "--".to_string(),
    };
    let queued_text = v
        .queued_requests
        .map(|q| q.to_string())
        .unwrap_or_else(|| "--".to_string());
    let activity_lines = vec![
        Line::from(vec![
            Span::styled("Slots:  ", Style::default().fg(C_MUTED)),
            Span::styled(slots_text, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
            Span::styled("   Queued: ", Style::default().fg(C_MUTED)),
            Span::styled(
                queued_text,
                Style::default().fg(if v.queued_requests.unwrap_or(0) > 0 {
                    C_AMBER
                } else {
                    C_MUTED
                }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Served: ", Style::default().fg(C_MUTED)),
            Span::styled(
                format!(
                    "{} reqs  ·  {} in  ·  {} out",
                    fmt_opt_u64(v.total_requests),
                    fmt_opt_u64(v.total_prompt_tokens),
                    fmt_opt_u64(v.total_output_tokens),
                ),
                Style::default().fg(C_CYAN),
            ),
        ]),
        Line::from(vec![
            Span::styled("KV Use: ", Style::default().fg(C_MUTED)),
            Span::styled(
                match (v.kv_used_tokens, v.kv_capacity_tokens) {
                    (Some(u), Some(c)) if c > 0 => {
                        format!("{} / {} ({:.0}%)", format_ctx(u), format_ctx(c), u as f64 / c as f64 * 100.0)
                    }
                    _ => "--".to_string(),
                },
                Style::default().fg(C_VIOLET),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(activity_lines).block(
            Block::default()
                .title(Span::styled(
                    " Activity & Totals ",
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        right_rows[0],
    );

    let header = Row::new(vec!["FINISH", "IN", "OUT", "TOK/S", "TIME"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let body_rows: Vec<Row> = if v.recent.is_empty() {
        vec![Row::new(vec!["no requests yet", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.recent
            .iter()
            .take(8)
            .map(|r| {
                let st_color = match r.finish.as_str() {
                    "stop" | "length" | "tool_calls" | "Done" => C_ACCENT,
                    "error" | "Error" => C_RED,
                    _ => C_AMBER,
                };
                Row::new(vec![
                    Cell::from(truncate_chars(&r.finish, 10)).style(Style::default().fg(st_color)),
                    Cell::from(fmt_opt_i64(r.prompt_tokens)),
                    Cell::from(fmt_opt_i64(r.output_tokens)),
                    Cell::from(fmt_opt_f64(r.tok_s, 1)),
                    Cell::from(r.duration_s.map(|d| format!("{d:.1}s")).unwrap_or_else(|| "--".to_string())),
                ])
            })
            .collect()
    };
    let table = Table::new(
        body_rows,
        [
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Min(6),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(Span::styled(
                " Recent Requests ",
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(table, right_rows[1]);
}

// ---------------------------------------------------------------------------
// Tab 2: Detail (1:1 with detail_dashboard.py)
// ---------------------------------------------------------------------------

fn render_detail_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // KV Cache + DSpark speculative stats
            Constraint::Length(8), // Per-slot active request table
            Constraint::Min(8),    // Devices[] table + Raw KV inspector
        ])
        .split(area);

    // Top row: KV cache utilization + DSpark speculative stats
    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(rows[0]);

    let v = &state.view;
    let kv_block = Block::default()
        .title(Span::styled(
            " KV Cache Utilization ",
            Style::default().fg(C_VIOLET).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));
    let kv_inner = kv_block.inner(top_cols[0]);
    f.render_widget(kv_block, top_cols[0]);
    let (kv_ratio, kv_label) = match (v.kv_used_tokens, v.kv_capacity_tokens) {
        (Some(u), Some(c)) if c > 0 => {
            let r = (u as f64 / c as f64).clamp(0.0, 1.0);
            (r, format!("{u} / {c} tokens ({:.1}%)", r * 100.0))
        }
        _ => (0.0, "-- / -- tokens".to_string()),
    };
    let kv_sub = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(kv_inner);
    f.render_widget(
        Gauge::default()
            .gauge_style(Style::default().fg(C_VIOLET).bg(C_TRACK))
            .ratio(kv_ratio)
            .label(kv_label),
        kv_sub[0],
    );
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Waiting: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(v.waiting_requests), Style::default().fg(Color::White)),
            Span::styled("   Queued: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(v.queued_requests), Style::default().fg(C_AMBER)),
            Span::styled("   Mode: ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.topology_mode.as_deref().unwrap_or("--"),
                Style::default().fg(C_CYAN),
            ),
        ])),
        kv_sub[1],
    );

    let ds = &v.dspark;
    let ds_status = ds
        .status
        .as_deref()
        .or(state.loading.dspark_status.as_deref())
        .unwrap_or(match ds.enabled {
            Some(true) => "on",
            Some(false) => "off",
            None => "unavailable",
        });
    let ds_lines = vec![
        Line::from(vec![
            Span::styled("Status: ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds_status.to_uppercase(),
                Style::default()
                    .fg(if matches!(ds_status, "on" | "active" | "enabled" | "dspark") {
                        C_ACCENT
                    } else {
                        C_MUTED
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("   Acceptance: ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds.acceptance_pct
                    .map(|p| format!("{p:.1}%"))
                    .unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("draft/step: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_f64(ds.draft_per_step, 2), Style::default().fg(Color::White)),
            Span::styled("   tok/step: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_f64(ds.tok_per_step, 2), Style::default().fg(C_ACCENT)),
        ]),
        Line::from(vec![
            Span::styled("Accepted: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(ds.accepted), Style::default().fg(Color::White)),
            Span::styled(" / ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(ds.drafted), Style::default().fg(Color::White)),
            Span::styled("   Steps: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(ds.steps), Style::default().fg(Color::White)),
        ]),
    ];
    f.render_widget(
        Paragraph::new(ds_lines).block(
            Block::default()
                .title(Span::styled(
                    " DSpark Speculative Decoding ",
                    Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        top_cols[1],
    );

    // Middle: Per-slot active request table
    let slot_header = Row::new(vec![
        "SLOT", "GRP", "STATE", "REQUEST ID", "PROMPT", "GEN", "HELD", "TOK/S", "ELAPSED",
    ])
    .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));

    let slot_rows: Vec<Row> = if v.slots.is_empty() {
        vec![Row::new(vec!["no slots reported", "", "", "", "", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.slots
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let st_color = match s.state.as_str() {
                    "decoding" | "generating" => C_ACCENT,
                    "reading" | "prefill" => C_AMBER,
                    "queued" => C_VIOLET,
                    _ => C_MUTED,
                };
                let prompt = if s.state == "reading" && s.prompt_read.is_some() {
                    format!(
                        "{}/{}",
                        fmt_opt_i64(s.prompt_read),
                        fmt_opt_i64(s.prompt_tokens)
                    )
                } else {
                    fmt_opt_i64(s.prompt_tokens)
                };
                let prefix = if idx == state.detail_slot_selected { "▸ " } else { "  " };
                let row = Row::new(vec![
                    Cell::from(format!("{prefix}S{}", fmt_opt_i64(s.slot))),
                    Cell::from(fmt_opt_i64(s.group)),
                    Cell::from(s.state.clone()).style(Style::default().fg(st_color)),
                    Cell::from(if s.request_id.is_empty() {
                        "--".to_string()
                    } else {
                        truncate_chars(&s.request_id, 14)
                    }),
                    Cell::from(prompt),
                    Cell::from(fmt_opt_i64(s.generated)),
                    Cell::from(fmt_opt_i64(s.held_tokens)),
                    Cell::from(fmt_opt_f64(s.tok_s, 1)),
                    Cell::from(
                        s.elapsed_s
                            .map(|e| format!("{e:.1}s"))
                            .unwrap_or_else(|| "--".to_string()),
                    ),
                ]);
                if idx == state.detail_slot_selected {
                    row.style(Style::default().bg(C_TRACK))
                } else {
                    row
                }
            })
            .collect()
    };

    let slot_table = Table::new(
        slot_rows,
        [
            Constraint::Length(7),
            Constraint::Length(5),
            Constraint::Length(11),
            Constraint::Length(15),
            Constraint::Length(11),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Min(7),
        ],
    )
    .header(slot_header)
    .block(
        Block::default()
            .title(Span::styled(
                format!(" Active Slots ({}) ", v.slots.len()),
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(slot_table, rows[1]);

    // Bottom split: devices[] table & raw telemetry key-value inspector
    let bottom_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(rows[2]);

    let dev_header = Row::new(vec!["GPU", "NAME", "UTIL", "VRAM", "TEMP", "PWR", "PCIE"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let dev_rows: Vec<Row> = if v.devices.is_empty() {
        vec![Row::new(vec!["no device sensors reported", "", "", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.devices
            .iter()
            .map(|d| {
                let vram = match (d.mem_used_bytes, d.mem_total_bytes) {
                    (Some(u), Some(t)) if t > 0.0 => format!("{:.1}/{:.0}G", u / GIB, t / GIB),
                    _ => "--".to_string(),
                };
                let pwr = match (d.power_w, d.power_limit_w) {
                    (Some(p), Some(l)) => format!("{p:.0}/{l:.0}W"),
                    (Some(p), None) => format!("{p:.0}W"),
                    _ => "--".to_string(),
                };
                Row::new(vec![
                    Cell::from(format!("#{}", fmt_opt_i64(d.index))),
                    Cell::from(truncate_chars(short_gpu_name(&d.name), 13)),
                    Cell::from(d.util.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "--".to_string())),
                    Cell::from(vram),
                    Cell::from(d.temp_c.map(|t| format!("{t:.0}C")).unwrap_or_else(|| "--".to_string())),
                    Cell::from(pwr),
                    Cell::from(format_pcie_link(d)),
                ])
            })
            .collect()
    };
    let dev_table = Table::new(
        dev_rows,
        [
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(4),
            Constraint::Length(10),
            Constraint::Length(4),
            Constraint::Length(9),
            Constraint::Length(11),
        ],
    )
    .column_spacing(1)
    .header(dev_header)
    .block(
        Block::default()
            .title(Span::styled(
                format!(" Devices ({}) ", v.devices.len()),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(dev_table, bottom_cols[0]);

    // Raw telemetry KV inspector
    let kv_height = bottom_cols[1].height.saturating_sub(2) as usize;
    let total_kv = v.kv_pairs.len();
    let start = state.detail_kv_scroll.min(total_kv.saturating_sub(kv_height));
    let kv_lines: Vec<Line> = if v.kv_pairs.is_empty() {
        vec![Line::from(Span::styled(
            "No telemetry snapshot received yet",
            Style::default().fg(C_MUTED),
        ))]
    } else {
        v.kv_pairs
            .iter()
            .skip(start)
            .take(kv_height.max(1))
            .map(|(k, val)| {
                Line::from(vec![
                    Span::styled(format!("{k}: "), Style::default().fg(C_CYAN)),
                    Span::styled(val.as_str(), Style::default().fg(Color::White)),
                ])
            })
            .collect()
    };
    let kv_title = if total_kv > 0 {
        format!(
            " Raw Telemetry ({}-{}/{total_kv}) ",
            start + 1,
            (start + kv_height).min(total_kv)
        )
    } else {
        " Raw Telemetry ".to_string()
    };
    f.render_widget(
        Paragraph::new(kv_lines).block(
            Block::default()
                .title(Span::styled(
                    kv_title,
                    Style::default().fg(C_VIOLET).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        bottom_cols[1],
    );
}

// ---------------------------------------------------------------------------
// Tab 3: Slots (dedicated full-width active & recent request slots)
// ---------------------------------------------------------------------------

fn render_slots_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),      // summary bar
            Constraint::Percentage(52), // full-width active slots table
            Constraint::Min(6),         // full-width recent requests table
        ])
        .split(area);

    let slots_summary = match (v.active_slots, v.total_slots) {
        (Some(a), Some(t)) => format!("{a} / {t} occupied"),
        (Some(a), None) => format!("{a} active"),
        _ => "--".to_string(),
    };
    let summary_lines = vec![
        Line::from(vec![
            Span::styled("Slots: ", Style::default().fg(C_MUTED)),
            Span::styled(
                slots_summary,
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   Queued: ", Style::default().fg(C_MUTED)),
            Span::styled(
                fmt_opt_u64(v.queued_requests),
                Style::default().fg(if v.queued_requests.unwrap_or(0) > 0 {
                    C_AMBER
                } else {
                    Color::White
                }),
            ),
            Span::styled("   Waiting: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_u64(v.waiting_requests), Style::default().fg(Color::White)),
            Span::styled("   Decode: ", Style::default().fg(C_MUTED)),
            Span::styled(
                fmt_opt_rate(v.decode_tok_s.or(v.answer_tok_s)),
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Totals: ", Style::default().fg(C_MUTED)),
            Span::styled(
                format!(
                    "{} reqs  ·  {} prompt tokens  ·  {} output tokens",
                    fmt_opt_u64(v.total_requests),
                    fmt_opt_u64(v.total_prompt_tokens),
                    fmt_opt_u64(v.total_output_tokens),
                ),
                Style::default().fg(Color::White),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(summary_lines).block(
            Block::default()
                .title(Span::styled(
                    " Slot & Queue Summary ",
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        rows[0],
    );

    let slot_header = Row::new(vec![
        "SLOT", "GRP", "REP", "STATE", "REQUEST ID", "PROMPT", "GEN", "HELD", "TOK/S", "ELAPSED",
    ])
    .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));

    let slot_rows: Vec<Row> = if v.slots.is_empty() {
        vec![Row::new(vec!["no active slots reported", "", "", "", "", "", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.slots
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let st_color = match s.state.as_str() {
                    "decoding" | "generating" => C_ACCENT,
                    "reading" | "prefill" => C_AMBER,
                    "queued" => C_VIOLET,
                    _ => C_MUTED,
                };
                let prompt = if s.state == "reading" && s.prompt_read.is_some() {
                    format!(
                        "{}/{}",
                        fmt_opt_i64(s.prompt_read),
                        fmt_opt_i64(s.prompt_tokens)
                    )
                } else {
                    fmt_opt_i64(s.prompt_tokens)
                };
                let prefix = if idx == state.detail_slot_selected { "▸ " } else { "  " };
                let row = Row::new(vec![
                    Cell::from(format!("{prefix}S{}", fmt_opt_i64(s.slot))),
                    Cell::from(fmt_opt_i64(s.group)),
                    Cell::from(fmt_opt_i64(s.replica)),
                    Cell::from(s.state.clone()).style(Style::default().fg(st_color)),
                    Cell::from(if s.request_id.is_empty() {
                        "--".to_string()
                    } else {
                        truncate_chars(&s.request_id, 18)
                    }),
                    Cell::from(prompt),
                    Cell::from(fmt_opt_i64(s.generated)),
                    Cell::from(fmt_opt_i64(s.held_tokens)),
                    Cell::from(fmt_opt_f64(s.tok_s, 1)),
                    Cell::from(
                        s.elapsed_s
                            .map(|e| format!("{e:.1}s"))
                            .unwrap_or_else(|| "--".to_string()),
                    ),
                ]);
                if idx == state.detail_slot_selected {
                    row.style(Style::default().bg(C_TRACK))
                } else {
                    row
                }
            })
            .collect()
    };

    let slot_table = Table::new(
        slot_rows,
        [
            Constraint::Length(7),
            Constraint::Length(5),
            Constraint::Length(5),
            Constraint::Length(12),
            Constraint::Min(16),
            Constraint::Length(11),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
        ],
    )
    .header(slot_header)
    .block(
        Block::default()
            .title(Span::styled(
                format!(" Active Request Slots ({}) ", v.slots.len()),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(slot_table, rows[1]);

    let rec_header = Row::new(vec![
        "REQUEST ID", "FINISH", "PROMPT", "REUSED", "OUTPUT", "TOK/S", "PREFILL", "DURATION", "TIME",
    ])
    .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let max_rec = rows[2].height.saturating_sub(3) as usize;
    let rec_rows: Vec<Row> = if v.recent.is_empty() {
        vec![Row::new(vec!["no recent requests yet", "", "", "", "", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.recent
            .iter()
            .take(max_rec.max(1))
            .map(|r| {
                let st_color = match r.finish.as_str() {
                    "stop" | "length" | "tool_calls" | "Done" => C_ACCENT,
                    "error" | "Error" => C_RED,
                    _ => C_AMBER,
                };
                Row::new(vec![
                    Cell::from(if r.id.is_empty() {
                        "--".to_string()
                    } else {
                        truncate_chars(&r.id, 18)
                    }),
                    Cell::from(truncate_chars(&r.finish, 12)).style(Style::default().fg(st_color)),
                    Cell::from(fmt_opt_i64(r.prompt_tokens)),
                    Cell::from(fmt_opt_i64(r.reused)),
                    Cell::from(fmt_opt_i64(r.output_tokens)),
                    Cell::from(fmt_opt_f64(r.tok_s, 1)),
                    Cell::from(fmt_opt_f64(r.prefill_tok_s, 1)),
                    Cell::from(
                        r.duration_s
                            .map(|d| format!("{d:.2}s"))
                            .unwrap_or_else(|| "--".to_string()),
                    ),
                    Cell::from(if r.time_label.is_empty() {
                        "--".to_string()
                    } else {
                        r.time_label.clone()
                    }),
                ])
            })
            .collect()
    };
    let rec_table = Table::new(
        rec_rows,
        [
            Constraint::Min(14),
            Constraint::Length(12),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(10),
        ],
    )
    .header(rec_header)
    .block(
        Block::default()
            .title(Span::styled(
                format!(" Recent Completed Requests ({}) ", v.recent.len()),
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(rec_table, rows[2]);
}

// ---------------------------------------------------------------------------
// Tab 4: Hardware (dedicated GPU devices, VRAM breakdown, PCIe, MoE, RAM)
// ---------------------------------------------------------------------------

fn render_hardware_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(8),      // VRAM / MoE / RAM / Duty gauges
            Constraint::Percentage(48), // Full-width GPU devices table
            Constraint::Min(6),         // Topology, PCIe & Memory breakdown
        ])
        .split(area);

    render_gauges_card(f, rows[0], state);

    let dev_header = Row::new(vec![
        "GPU", "NAME", "ROLE", "UTIL", "VRAM USED/TOTAL", "TEMP", "POWER", "PCIE LINK", "MAX LINK",
    ])
    .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let dev_rows: Vec<Row> = if v.devices.is_empty() {
        vec![Row::new(vec!["no GPU devices reported", "", "", "", "", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        v.devices
            .iter()
            .map(|d| {
                let vram = match (d.mem_used_bytes, d.mem_total_bytes) {
                    (Some(u), Some(t)) if t > 0.0 => {
                        format!("{:.2} / {:.2} GiB ({:.0}%)", u / GIB, t / GIB, u / t * 100.0)
                    }
                    _ => "--".to_string(),
                };
                let pwr = match (d.power_w, d.power_limit_w) {
                    (Some(p), Some(l)) => format!("{p:.0} / {l:.0} W"),
                    (Some(p), None) => format!("{p:.0} W"),
                    _ => "--".to_string(),
                };
                let max_link = match (d.pcie_gen_max, d.pcie_width_max) {
                    (Some(g), Some(w)) => format!("Gen{g} x{w}"),
                    (None, Some(w)) => format!("x{w}"),
                    (Some(g), None) => format!("Gen{g}"),
                    _ => "--".to_string(),
                };
                let temp_color = match d.temp_c {
                    Some(t) if t >= 85.0 => C_RED,
                    Some(t) if t >= 75.0 => C_AMBER,
                    Some(_) => C_ACCENT,
                    None => C_MUTED,
                };
                Row::new(vec![
                    Cell::from(format!("#{}", fmt_opt_i64(d.index))),
                    Cell::from(truncate_chars(short_gpu_name(&d.name), 22)),
                    Cell::from(if d.role.is_empty() {
                        "main".to_string()
                    } else {
                        d.role.clone()
                    }),
                    Cell::from(d.util.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "--".to_string())),
                    Cell::from(vram),
                    Cell::from(d.temp_c.map(|t| format!("{t:.0}C")).unwrap_or_else(|| "--".to_string()))
                        .style(Style::default().fg(temp_color)),
                    Cell::from(pwr),
                    Cell::from(format_pcie_link(d)),
                    Cell::from(max_link),
                ])
            })
            .collect()
    };
    let dev_table = Table::new(
        dev_rows,
        [
            Constraint::Length(4),
            Constraint::Min(16),
            Constraint::Length(8),
            Constraint::Length(6),
            Constraint::Length(22),
            Constraint::Length(6),
            Constraint::Length(12),
            Constraint::Length(12),
            Constraint::Length(10),
        ],
    )
    .header(dev_header)
    .block(
        Block::default()
            .title(Span::styled(
                format!(" GPU Devices & PCIe Links ({}) ", v.devices.len()),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(dev_table, rows[1]);

    // Bottom split: VRAM Breakdown + MoE Expert Residency & CPU/RAM
    let bcols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[2]);

    let free_vram = match (v.vram_used_mib, v.vram_budget_mib) {
        (Some(u), Some(b)) => format!("{:.0} MiB", (b - u).max(0.0)),
        _ => "--".to_string(),
    };
    let vram_lines = vec![
        Line::from(vec![
            Span::styled("Primary GPU:  ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.gpu_name.as_deref().unwrap_or("--"),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Architecture: ", Style::default().fg(C_MUTED)),
            Span::styled(v.gpu_arch.as_deref().unwrap_or("--"), Style::default().fg(C_CYAN)),
            Span::styled("   Topology: ", Style::default().fg(C_MUTED)),
            Span::styled(v.topology_mode.as_deref().unwrap_or("single-gpu"), Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("VRAM Budget:  ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.vram_budget_mib.map(|b| format!("{b:.0} MiB")).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(Color::White),
            ),
            Span::styled("   Free: ", Style::default().fg(C_MUTED)),
            Span::styled(free_vram, Style::default().fg(C_ACCENT)),
        ]),
        Line::from(vec![
            Span::styled("VRAM Reserve: ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.vram_reserve_mib.map(|r| format!("{r:.0} MiB")).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_AMBER),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(vram_lines).block(
            Block::default()
                .title(Span::styled(
                    " VRAM Breakdown & Topology ",
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        bcols[0],
    );

    let (offload_text, offload_color) = match (v.experts_on_gpu, v.experts_total) {
        (Some(on), Some(tot)) if tot > 0 && on >= tot => {
            (format!("No ({on}/{tot} on GPU)"), C_ACCENT)
        }
        (Some(on), Some(tot)) if tot > 0 => {
            (format!("Yes ({} on CPU, {on}/{tot} GPU)", tot.saturating_sub(on)), C_AMBER)
        }
        _ => ("--".to_string(), C_MUTED),
    };
    let free_ram = match (v.ram_used_gib, v.ram_total_gib) {
        (Some(u), Some(t)) => format!("{:.1} GiB", (t - u).max(0.0)),
        _ => "--".to_string(),
    };
    let moe_lines = vec![
        Line::from(vec![
            Span::styled("Expert Cache: ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.expert_cache_mib
                    .map(|m| format!("{m:.0} MiB ({:.2} GiB)", m / 1024.0))
                    .unwrap_or_else(|| "--".to_string()),
                Style::default().fg(Color::White),
            ),
        ]),
        Line::from(vec![
            Span::styled("CPU Offload:  ", Style::default().fg(C_MUTED)),
            Span::styled(offload_text, Style::default().fg(offload_color).add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled("Host RAM:     ", Style::default().fg(C_MUTED)),
            Span::styled(
                match (v.ram_used_gib, v.ram_total_gib) {
                    (Some(u), Some(t)) => format!("{u:.1} / {t:.1} GiB"),
                    _ => "--".to_string(),
                },
                Style::default().fg(C_VIOLET),
            ),
            Span::styled("   Free: ", Style::default().fg(C_MUTED)),
            Span::styled(free_ram, Style::default().fg(C_ACCENT)),
        ]),
        Line::from(vec![
            Span::styled("Duty Limit:   ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.gpu_usage_limit.map(|l| format!("{l}%")).unwrap_or_else(|| "100%".to_string()),
                Style::default().fg(C_AMBER),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(moe_lines).block(
            Block::default()
                .title(Span::styled(
                    " MoE Residency & Host Memory ",
                    Style::default().fg(C_VIOLET).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        bcols[1],
    );
}

// ---------------------------------------------------------------------------
// Tab 5: Tuning (DSpark window/conf, duty limit, context, LoRA, preset flags)
// ---------------------------------------------------------------------------

fn render_tuning_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let v = &state.view;
    let ds = &v.dspark;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(8), // DSpark + GPU/Context cards
            Constraint::Length(6), // LoRA & Runtime summary
            Constraint::Min(6),    // Active preset flags & config
        ])
        .split(area);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(rows[0]);

    let ds_status = ds
        .status
        .as_deref()
        .or(state.loading.dspark_status.as_deref())
        .unwrap_or(match ds.enabled {
            Some(true) => "on",
            Some(false) => "off",
            None => "unavailable",
        });
    let ds_lines = vec![
        Line::from(vec![
            Span::styled("Status:       ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds_status.to_uppercase(),
                Style::default()
                    .fg(if matches!(ds_status, "on" | "active" | "enabled" | "dspark") {
                        C_ACCENT
                    } else {
                        C_MUTED
                    })
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Draft Model:  ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds.draft_model.as_deref().unwrap_or("--"),
                Style::default().fg(Color::White),
            ),
        ]),
        Line::from(vec![
            Span::styled("Draft Window: ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds.draft_window.map(|w| w.to_string()).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   Conf Threshold: ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds.draft_conf.map(|c| format!("{c:.2}")).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Acceptance:   ", Style::default().fg(C_MUTED)),
            Span::styled(
                ds.acceptance_pct.map(|p| format!("{p:.1}%")).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_ACCENT),
            ),
            Span::styled("   tok/step: ", Style::default().fg(C_MUTED)),
            Span::styled(fmt_opt_f64(ds.tok_per_step, 2), Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("Drafted:      ", Style::default().fg(C_MUTED)),
            Span::styled(
                format!(
                    "{} / {}  ({} steps)",
                    fmt_opt_u64(ds.accepted),
                    fmt_opt_u64(ds.drafted),
                    fmt_opt_u64(ds.steps)
                ),
                Style::default().fg(Color::White),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(ds_lines).block(
            Block::default()
                .title(Span::styled(
                    " DSpark Speculative Tuning ",
                    Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        top_cols[0],
    );

    let ctx_str = v
        .context_limit
        .or(state.loading.ctx_hint)
        .map(|c| format!("{c} ({})", format_ctx(c)))
        .unwrap_or_else(|| "--".to_string());
    let limit_lines = vec![
        Line::from(vec![
            Span::styled("GPU Duty Limit: ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.gpu_usage_limit.map(|l| format!("{l}%")).unwrap_or_else(|| "100% (uncapped)".to_string()),
                Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Context Limit:  ", Style::default().fg(C_MUTED)),
            Span::styled(ctx_str, Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("VRAM Reserve:   ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.vram_reserve_mib.map(|r| format!("{r:.0} MiB")).unwrap_or_else(|| "--".to_string()),
                Style::default().fg(C_CYAN),
            ),
        ]),
        Line::from(vec![
            Span::styled("Quantization:   ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.quant.as_deref().or(state.loading.quant_hint.as_deref()).unwrap_or("--"),
                Style::default().fg(Color::White),
            ),
        ]),
        Line::from(vec![
            Span::styled("Vision Mode:    ", Style::default().fg(C_MUTED)),
            Span::styled(
                match v.vision.or(state.loading.vision_detected) {
                    Some(true) => "ON",
                    Some(false) => "OFF",
                    None => "--",
                },
                Style::default().fg(C_CYAN),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(limit_lines).block(
            Block::default()
                .title(Span::styled(
                    " Runtime Limits & Context ",
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        top_cols[1],
    );

    let lora_text = if v.loras.is_empty() {
        "none attached".to_string()
    } else {
        v.loras.join(", ")
    };
    let lora_lines = vec![
        Line::from(vec![
            Span::styled("Active Preset: ", Style::default().fg(C_MUTED)),
            Span::styled(
                state.preset_name.as_deref().unwrap_or("(external server)"),
                Style::default().fg(C_VIOLET).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("LoRA Adapters: ", Style::default().fg(C_MUTED)),
            Span::styled(
                lora_text,
                Style::default().fg(if v.loras.is_empty() { C_MUTED } else { C_VIOLET }),
            ),
        ]),
        Line::from(vec![
            Span::styled("Model ID:      ", Style::default().fg(C_MUTED)),
            Span::styled(
                v.model_id.as_deref().or(state.loading.model_hint.as_deref()).unwrap_or("--"),
                Style::default().fg(Color::White),
            ),
        ]),
    ];
    f.render_widget(
        Paragraph::new(lora_lines).block(
            Block::default()
                .title(Span::styled(
                    " Preset & LoRA Adapters ",
                    Style::default().fg(C_VIOLET).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        ),
        rows[1],
    );

    let flag_header = Row::new(vec!["SETTING / FLAG", "VALUE"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let flag_rows: Vec<Row> = if v.tuning_flags.is_empty() {
        vec![Row::new(vec![
            "No live preset/engine flags reported by telemetry",
            "Edit preset in launcher to customize",
        ])
        .style(Style::default().fg(C_MUTED))]
    } else {
        v.tuning_flags
            .iter()
            .map(|(k, val)| {
                Row::new(vec![
                    Cell::from(k.as_str()).style(Style::default().fg(C_CYAN)),
                    Cell::from(val.as_str()).style(Style::default().fg(Color::White)),
                ])
            })
            .collect()
    };
    let flag_table = Table::new(flag_rows, [Constraint::Length(34), Constraint::Min(20)])
        .header(flag_header)
        .block(
            Block::default()
                .title(Span::styled(
                    format!(" Live Engine & Preset Flags ({}) ", v.tuning_flags.len()),
                    Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BORDER)),
        );
    f.render_widget(flag_table, rows[2]);
}

// ---------------------------------------------------------------------------
// Tab 6: Logs & Activity
// ---------------------------------------------------------------------------

fn render_logs_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(area);

    let scroll_badge = if state.log_auto_scroll {
        "AUTO-SCROLL ON"
    } else {
        "PAUSED"
    };
    let log_title = format!(" Engine Logs (stdout/stderr) · {scroll_badge} ");
    render_log_pane(
        f,
        split[0],
        state,
        &log_title,
        if state.log_auto_scroll { C_ACCENT } else { C_AMBER },
    );

    // Bottom: /v1/activity table
    let header = Row::new(vec!["SEQ", "TIME", "REQUEST ID", "EVENT", "OUTCOME"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));
    let max_rows = split[1].height.saturating_sub(3) as usize;
    let rows: Vec<Row> = if state.activity.is_empty() {
        vec![Row::new(vec!["no activity events", "", "", "", ""])
            .style(Style::default().fg(C_MUTED))]
    } else {
        let skip = state.activity.len().saturating_sub(max_rows.max(1));
        state
            .activity
            .iter()
            .skip(skip)
            .map(|ev| {
                let color = match ev.event.as_str() {
                    "error" | "timeout" | "cancelled" | "disconnected" => C_RED,
                    "finished" | "first_token" => C_ACCENT,
                    "queued" | "reading" => C_AMBER,
                    _ => C_CYAN,
                };
                Row::new(vec![
                    Cell::from(
                        ev.seq
                            .map(|s| format!("#{s}"))
                            .unwrap_or_else(|| "--".to_string()),
                    ),
                    Cell::from(ev.at.clone()),
                    Cell::from(truncate_chars(&ev.request_id, 14)),
                    Cell::from(ev.event.clone()).style(Style::default().fg(color)),
                    Cell::from(if ev.outcome.is_empty() {
                        "--".to_string()
                    } else {
                        ev.outcome.clone()
                    }),
                ])
            })
            .collect()
    };

    let act_title = match state.activity_last_seq {
        Some(seq) => format!(" Server Activity (/v1/activity · last seq #{seq}) "),
        None => " Server Activity (/v1/activity) ".to_string(),
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(10),
            Constraint::Length(15),
            Constraint::Length(14),
            Constraint::Min(10),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(Span::styled(
                act_title,
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(C_BORDER)),
    );
    f.render_widget(table, split[1]);
}

fn render_log_pane(f: &mut Frame, area: Rect, state: &MonitorState, title: &str, border: Color) {
    let inner_h = area.height.saturating_sub(2) as usize;
    let total = state.logs.len();
    let visible_end = if state.log_auto_scroll {
        total
    } else {
        state.log_scroll.min(total)
    };
    let start = visible_end.saturating_sub(inner_h.max(1));

    let lines: Vec<Line> = if state.logs.is_empty() {
        vec![Line::from(Span::styled(
            if state.has_child {
                "Waiting for engine log lines..."
            } else {
                "Attached to external server — no local child stdout/stderr stream."
            },
            Style::default().fg(C_MUTED),
        ))]
    } else {
        state
            .logs
            .iter()
            .skip(start)
            .take(inner_h.max(1))
            .map(|line| {
                let lower = line.to_ascii_lowercase();
                let color = if lower.contains("error")
                    || lower.contains("panic")
                    || lower.contains("failed")
                    || lower.contains("oom")
                    || lower.contains("segfault")
                {
                    C_RED
                } else if lower.contains("warn") {
                    C_AMBER
                } else if lower.contains("listening")
                    || lower.contains("ready")
                    || lower.contains("loaded")
                {
                    C_ACCENT
                } else if lower.contains("experts=")
                    || lower.contains("vram")
                    || lower.contains("dspark")
                    || lower.contains("mmap")
                {
                    C_CYAN
                } else {
                    Color::White
                };
                Line::from(Span::styled(line.as_str(), Style::default().fg(color)))
            })
            .collect()
    };

    let full_title = if total > 0 {
        format!("{title}[{}-{visible_end}/{total}] ", start + 1)
    } else {
        title.to_string()
    };
    f.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .title(Span::styled(
                        full_title,
                        Style::default().fg(border).add_modifier(Modifier::BOLD),
                    ))
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(border)),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

// ---------------------------------------------------------------------------
// Tab 7: Mobile QR Pairing (reuses crate::qr::build_payload)
// ---------------------------------------------------------------------------

fn monitor_connect_model_id(state: &MonitorState) -> &str {
    state
        .view
        .model_id
        .as_deref()
        .or(state.loading.model_hint.as_deref())
        .or(state.preset_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("minicpm5-15b-a2.5b")
}

fn apply_selected_harness(state: &mut MonitorState) {
    let idx = state.connect_harness_idx % MONITOR_HARNESSES.len();
    let (harness_id, _, _) = MONITOR_HARNESSES[idx];
    let model_id = monitor_connect_model_id(state).to_string();
    match crate::connect::apply_harness_config(
        harness_id,
        &state.url,
        &model_id,
        state.api_key.as_deref(),
    ) {
        Ok(path) => {
            state.connect_status = Some((
                format!("Applied {harness_id} -> {}", path.display()),
                false,
            ));
        }
        Err(err) => {
            state.connect_status = Some((format!("Error ({harness_id}): {err}"), true));
        }
    }
}

fn render_qr_tab(f: &mut Frame, area: Rect, state: &MonitorState) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(area);

    // Left pane: Mobile QR Pairing
    let left_block = Block::default()
        .title(Span::styled(
            " Mobile QR Pairing ",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_ACCENT));
    let left_inner = left_block.inner(cols[0]);
    f.render_widget(left_block, cols[0]);

    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(9)])
        .split(left_inner);

    let qr_text = if let Some(ref matrix) = state.qr_cached_matrix {
        matrix.clone()
    } else {
        "(install `qrencode` to render the terminal QR matrix)\n\nEnter the LAN URL or payload manually in the mobile app.".to_string()
    };
    f.render_widget(
        Paragraph::new(qr_text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: false }),
        left_rows[0],
    );

    let model = monitor_connect_model_id(state);
    let key_display = match &state.api_key {
        Some(k) if state.show_api_key => k.clone(),
        Some(k) => mask_secret(k),
        None => "off".to_string(),
    };
    let payload_display = if state.show_api_key || state.api_key.is_none() {
        state.qr_payload()
    } else {
        build_payload(&state.lan_url, Some(model), Some("********"), "json")
    };

    let info_lines = vec![
        Line::from(Span::styled(
            "Pairing Details",
            Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("LAN URL: ", Style::default().fg(C_MUTED)),
            Span::styled(
                &state.lan_url,
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Local:   ", Style::default().fg(C_MUTED)),
            Span::styled(&state.url, Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("Model:   ", Style::default().fg(C_MUTED)),
            Span::styled(model, Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled("API Key: ", Style::default().fg(C_MUTED)),
            Span::styled(key_display, Style::default().fg(C_AMBER)),
            Span::styled("  (k toggle)", Style::default().fg(C_MUTED)),
        ]),
        Line::from(vec![
            Span::styled("Payload: ", Style::default().fg(C_MUTED)),
            Span::styled(payload_display, Style::default().fg(C_CYAN)),
        ]),
        Line::from(Span::styled(
            "CLI fallback: strust qr --url <LAN_URL>",
            Style::default().fg(C_MUTED),
        )),
    ];

    f.render_widget(
        Paragraph::new(info_lines).wrap(Wrap { trim: false }),
        left_rows[1],
    );

    // Right pane: Connect Coding Harness (Live)
    let selected_idx = state.connect_harness_idx % MONITOR_HARNESSES.len();
    let (_, selected_label, selected_path) = MONITOR_HARNESSES[selected_idx];

    let mut connect_lines: Vec<Line> = Vec::with_capacity(MONITOR_HARNESSES.len() + 10);
    connect_lines.push(Line::from(Span::styled(
        "Switch or apply a harness anytime while running:",
        Style::default().fg(C_MUTED),
    )));
    connect_lines.push(Line::from(""));

    for (idx, (id, label, path)) in MONITOR_HARNESSES.iter().enumerate() {
        let is_selected = idx == selected_idx;
        if is_selected {
            connect_lines.push(Line::from(vec![
                Span::styled(
                    format!(" ▸ {id:<12} "),
                    Style::default()
                        .fg(Color::Black)
                        .bg(C_ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{label:<18}"),
                    Style::default()
                        .fg(C_ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(*path, Style::default().fg(Color::White)),
            ]));
        } else {
            connect_lines.push(Line::from(vec![
                Span::styled(format!("   {id:<12} "), Style::default().fg(Color::White)),
                Span::styled(format!("{label:<18}"), Style::default().fg(C_MUTED)),
                Span::styled(*path, Style::default().fg(C_BORDER)),
            ]));
        }
    }

    connect_lines.push(Line::from(""));
    connect_lines.push(Line::from(vec![
        Span::styled("URL:    ", Style::default().fg(C_MUTED)),
        Span::styled(&state.url, Style::default().fg(C_CYAN)),
    ]));
    connect_lines.push(Line::from(vec![
        Span::styled("Model:  ", Style::default().fg(C_MUTED)),
        Span::styled(model, Style::default().fg(Color::White)),
    ]));
    connect_lines.push(Line::from(vec![
        Span::styled("Target: ", Style::default().fg(C_MUTED)),
        Span::styled(
            format!("{selected_label} -> {selected_path}"),
            Style::default().fg(C_AMBER),
        ),
    ]));
    connect_lines.push(Line::from(""));
    connect_lines.push(Line::from(vec![
        Span::styled(
            "[a / Enter] Apply Config",
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " (backs up .strust.bak)",
            Style::default().fg(C_MUTED),
        ),
    ]));

    if let Some((ref msg, is_error)) = state.connect_status {
        connect_lines.push(Line::from(""));
        let (prefix, color) = if is_error {
            ("✗ ", C_RED)
        } else {
            ("✓ ", C_ACCENT)
        };
        connect_lines.push(Line::from(vec![
            Span::styled(prefix, Style::default().fg(color).add_modifier(Modifier::BOLD)),
            Span::styled(msg.as_str(), Style::default().fg(color)),
        ]));
    }

    f.render_widget(
        Paragraph::new(connect_lines)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title(Span::styled(
                        " Connect Coding Harness (Live) ",
                        Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                    ))
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(C_CYAN)),
            ),
        cols[1],
    );
}

// ---------------------------------------------------------------------------
// Quit Confirmation Modal (when owning a child server process)
// ---------------------------------------------------------------------------

fn render_quit_modal(f: &mut Frame, area: Rect) {
    let modal_w = 56u16.min(area.width.saturating_sub(4));
    let modal_h = 8u16.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(modal_w)) / 2;
    let y = area.y + (area.height.saturating_sub(modal_h)) / 2;
    let popup = Rect::new(x, y, modal_w, modal_h);

    f.render_widget(Clear, popup);
    let text = vec![
        Line::from(Span::styled(
            "This monitor owns the running Strust server process.",
            Style::default().fg(Color::White),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("[s]", Style::default().fg(C_RED).add_modifier(Modifier::BOLD)),
            Span::raw(" Stop Server & Exit"),
        ]),
        Line::from(vec![
            Span::styled("[d]", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" Detach (keep running)"),
        ]),
        Line::from(vec![
            Span::styled("[c]", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
            Span::raw(" Cancel"),
        ]),
    ];
    let block = Block::default()
        .title(Span::styled(
            " Leave Strust Monitor? ",
            Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_AMBER));
    f.render_widget(
        Paragraph::new(text)
            .block(block)
            .alignment(Alignment::Left)
            .wrap(Wrap { trim: false }),
        popup,
    );
}

// ---------------------------------------------------------------------------
// Real-time engine loading log parser
// ---------------------------------------------------------------------------

/// Parses startup progress hints from engine stdout/stderr lines (e.g.
/// `strata-minicpm5`, `strata-inkling-metal`, `hy4flash`, `q4lite`).
pub fn parse_loading_line(line: &str, prog: &mut LoadingProgress) {
    prog.lines_seen += 1;
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("panic") || lower.contains("fatal") {
        prog.error_lines += 1;
    }

    if lower.contains("mmap") || lower.contains("map_experts=1") {
        prog.mmap_active = true;
        if prog.stage.starts_with("Starting") || prog.stage.starts_with("Connecting") {
            prog.stage = "Memory-mapping model weights...".to_string();
        }
    }

    // load=1234ms / load_ms=1234 / loaded in 1234 ms
    if let Some(ms) = parse_kv_number(&lower, "load=")
        .or_else(|| parse_kv_number(&lower, "load_ms="))
        .or_else(|| parse_number_before_unit(&lower, "loaded in ", "ms"))
    {
        prog.load_ms = Some(ms);
        if prog.listening_addr.is_none() {
            prog.stage = format!("Model loaded in {ms:.0} ms");
        }
    }

    // experts=4320/4320 GPU  OR  expert_slots=10240 experts=10240
    if let Some(raw_exp) = parse_kv_token(line, "experts=") {
        if let Some((a, b)) = raw_exp.split_once('/') {
            let gpu_n = a.trim().parse::<u64>().ok();
            let tot_n = b.trim().parse::<u64>().ok();
            if let (Some(g), Some(t)) = (gpu_n, tot_n) {
                prog.experts_gpu = Some(g);
                prog.experts_total = Some(t);
                prog.experts_note = if lower.contains("gpu") {
                    Some("GPU".to_string())
                } else {
                    None
                };
                prog.stage = format!("Placed {g}/{t} experts on GPU");
            }
        } else if let Ok(total) = raw_exp.trim().parse::<u64>() {
            prog.experts_total = Some(total);
            if let Some(slots) = parse_kv_number(&lower, "expert_slots=") {
                prog.experts_gpu = Some(slots.round() as u64);
                prog.stage = format!("Placed {:.0}/{total} experts on GPU", slots);
            }
        }
    }
    if let Some(v_exp) = parse_kv_number(&lower, "vram_experts=") {
        let g = v_exp.round() as u64;
        prog.experts_gpu = Some(g);
        if let Some(h_exp) = parse_kv_number(&lower, "host_experts=") {
            prog.experts_total = Some(g + h_exp.round() as u64);
        }
    }

    // vram=9800/14592 MiB  OR  vram=9800 MiB  OR  vram_used_mib=9800
    if let Some(raw_vram) = parse_kv_token(&lower, "vram=") {
        if let Some((a, b)) = raw_vram.split_once('/') {
            if let (Ok(used), Ok(budget)) = (
                parse_leading_f64(a.trim()),
                parse_leading_f64(b.trim()),
            ) {
                let mult = if lower.contains("gib") { 1024.0 } else { 1.0 };
                prog.vram_used_mib = Some(used * mult);
                prog.vram_budget_mib = Some(budget * mult);
            }
        } else if let Ok(used) = parse_leading_f64(raw_vram.trim()) {
            let mult = if lower.contains("gib") && !lower.contains("mib") {
                1024.0
            } else {
                1.0
            };
            prog.vram_used_mib = Some(used * mult);
        }
    } else if let Some(used) = parse_kv_number(&lower, "vram_used_mib=") {
        prog.vram_used_mib = Some(used);
    }
    if let Some(budget) = parse_kv_number(&lower, "vram_budget_mib=") {
        prog.vram_budget_mib = Some(budget);
    }

    // dspark=on|off|active|true|false  OR  drafter=dspark|none
    if let Some(val) = parse_kv_token(&lower, "dspark=") {
        let clean = val.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        if !clean.is_empty() {
            prog.dspark_status = Some(clean.to_string());
            if clean == "on" || clean == "active" || clean == "true" || clean == "1" {
                prog.stage = "DSpark speculative drafter active".to_string();
            }
        }
    } else if let Some(val) = parse_kv_token(&lower, "drafter=") {
        let clean = val.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        if clean == "dspark" {
            prog.dspark_status = Some("on".to_string());
        } else if clean == "none" || clean == "off" {
            prog.dspark_status = Some("off".to_string());
        }
    }

    // vision=on|off / images=1
    if let Some(val) = parse_kv_token(&lower, "vision=") {
        match val.as_str() {
            "on" | "true" | "1" | "yes" => prog.vision_detected = Some(true),
            "off" | "false" | "0" | "no" => prog.vision_detected = Some(false),
            _ => {}
        }
    } else if let Some(n) = parse_kv_number(&lower, "images=") {
        prog.vision_detected = Some(n >= 1.0);
    }

    // Metadata hints
    if let Some(m) = parse_kv_token(line, "model=") {
        if !m.is_empty() {
            prog.model_hint = Some(m);
        }
    }
    if let Some(q) = parse_kv_token(line, "quant=") {
        if !q.is_empty() {
            prog.quant_hint = Some(q);
        }
    }
    if let Some(c) = parse_kv_number(&lower, "ctx=").or_else(|| parse_kv_number(&lower, "max_ctx=")) {
        if c > 0.0 {
            prog.ctx_hint = Some(c.round() as u64);
        }
    }
    if let Some(a) = parse_kv_token(line, "arch=") {
        if !a.is_empty() {
            prog.arch_hint = Some(a);
        }
    }

    // listening on http://...  OR  listening on 0.0.0.0:8080
    if let Some(pos) = lower.find("listening on ") {
        let rest = line[pos + "listening on ".len()..].trim();
        let addr = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ']'));
        if !addr.is_empty() {
            prog.listening_addr = Some(addr.to_string());
            prog.stage = format!("Listening on {addr}");
        }
    }
}

// ---------------------------------------------------------------------------
// Telemetry & Activity JSON extraction
// ---------------------------------------------------------------------------

/// Extracts a normalized `TelemetryView` supporting both Strust's native
/// `/v1/telemetry` schema and Strata CLI's `/v1/telemetry` + `/metrics` fields.
pub fn extract_telemetry_view(
    data: &Value,
    loading: &LoadingProgress,
    preset_name: Option<&str>,
) -> TelemetryView {
    let mut v = TelemetryView::default();

    let instance = data.get("instance").and_then(Value::as_object);
    let model = data.get("model").and_then(Value::as_object);
    let engine = data.get("engine").and_then(Value::as_object);
    let work = data.get("work").and_then(Value::as_object);
    let live = data.get("live").and_then(Value::as_object);
    let rates = data.get("rates").and_then(Value::as_object);
    let gpu = data.get("gpu").and_then(Value::as_object);
    let ram = data.get("ram").and_then(Value::as_object);
    let topology = data.get("topology").and_then(Value::as_object);
    let totals = data.get("totals").and_then(Value::as_object);

    // Instance
    v.instance_id = instance
        .and_then(|o| o.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(sanitize_terminal_line);
    v.boot_time_s = instance.and_then(|o| o.get("boot_time")).and_then(Value::as_f64);
    v.server_state_raw = instance
        .and_then(|o| o.get("state"))
        .and_then(Value::as_str)
        .or_else(|| live.and_then(|o| o.get("state")).and_then(Value::as_str))
        .unwrap_or("ready")
        .to_string();

    // Model & Engine
    v.model_id = model
        .and_then(|o| o.get("id").or_else(|| o.get("name")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            engine
                .and_then(|o| o.get("model"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(sanitize_terminal_line)
        .or_else(|| loading.model_hint.clone())
        .or_else(|| preset_name.map(str::to_string));

    v.quant = model
        .and_then(|o| o.get("quant").or_else(|| o.get("quantization")))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(sanitize_terminal_line)
        .or_else(|| loading.quant_hint.clone())
        .or_else(|| v.model_id.as_deref().and_then(guess_quant_from_id));

    v.context_limit = model
        .and_then(|o| o.get("context").or_else(|| o.get("max_context")))
        .and_then(Value::as_u64)
        .or_else(|| engine.and_then(|o| o.get("max_context")).and_then(Value::as_u64))
        .or(loading.ctx_hint);

    v.vision = extract_vision_flag(data).or(loading.vision_detected);

    // LoRA adapters
    if let Some(s) = model
        .and_then(|o| o.get("lora"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        v.loras.push(sanitize_terminal_line(s));
    }
    for container in [model, engine].into_iter().flatten() {
        for key in ["loras", "adapters"] {
            if let Some(arr) = container.get(key).and_then(Value::as_array) {
                for item in arr {
                    if let Some(name) = item.as_str() {
                        v.loras.push(sanitize_terminal_line(name));
                    } else if let Some(obj) = item.as_object() {
                        if let Some(name) = obj
                            .get("name")
                            .or_else(|| obj.get("path"))
                            .and_then(Value::as_str)
                        {
                            v.loras.push(sanitize_terminal_line(name));
                        }
                    }
                }
            }
        }
    }
    v.loras.dedup();

    // GPU, VRAM, Experts
    v.gpu_name = gpu
        .and_then(|o| o.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(sanitize_terminal_line);
    v.gpu_arch = gpu
        .and_then(|o| o.get("arch"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(sanitize_terminal_line);
    v.vram_used_mib = gpu
        .and_then(|o| o.get("vram_used_mib"))
        .and_then(Value::as_f64)
        .or(loading.vram_used_mib);
    v.vram_budget_mib = gpu
        .and_then(|o| o.get("vram_budget_mib"))
        .and_then(Value::as_f64)
        .or(loading.vram_budget_mib);
    v.vram_reserve_mib = gpu
        .and_then(|o| o.get("vram_reserve_mib"))
        .and_then(Value::as_f64)
        .or_else(|| engine.and_then(|o| o.get("vram_reserve_mib")).and_then(Value::as_f64));
    v.gpu_util_pct = gpu
        .and_then(|o| o.get("util").or_else(|| o.get("utilization")))
        .and_then(Value::as_f64);
    v.gpu_usage_limit = gpu
        .and_then(|o| o.get("gpu_usage_limit"))
        .and_then(Value::as_u64);
    v.experts_on_gpu = gpu
        .and_then(|o| o.get("experts_on_gpu"))
        .and_then(Value::as_u64)
        .or_else(|| engine.and_then(|o| o.get("expert_slots")).and_then(Value::as_u64))
        .or(loading.experts_gpu);
    v.experts_total = gpu
        .and_then(|o| o.get("experts_total"))
        .and_then(Value::as_u64)
        .or_else(|| engine.and_then(|o| o.get("experts")).and_then(Value::as_u64))
        .or(loading.experts_total);
    v.expert_cache_mib = engine
        .and_then(|o| o.get("expert_cache_mib"))
        .and_then(Value::as_f64);

    // Devices[]
    if let Some(arr) = data.get("devices").and_then(Value::as_array) {
        let mut total_used = 0.0;
        let mut total_mem = 0.0;
        let mut max_util: Option<f64> = None;
        for item in arr.iter().take(16) {
            let Some(obj) = item.as_object() else { continue };
            let dev = DeviceRow {
                index: obj.get("index").and_then(Value::as_i64),
                name: obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(sanitize_terminal_line)
                    .unwrap_or_else(|| "GPU".to_string()),
                role: obj
                    .get("role")
                    .and_then(Value::as_str)
                    .map(sanitize_terminal_line)
                    .unwrap_or_default(),
                util: obj.get("util").and_then(Value::as_f64),
                mem_used_bytes: obj.get("mem_used").and_then(Value::as_f64),
                mem_total_bytes: obj.get("mem_total").and_then(Value::as_f64),
                temp_c: obj.get("temp").and_then(Value::as_f64),
                power_w: obj.get("power").and_then(Value::as_f64),
                power_limit_w: obj.get("power_limit").and_then(Value::as_f64),
                pcie_gen: obj.get("pcie_gen").and_then(Value::as_i64),
                pcie_gen_max: obj.get("pcie_gen_max").and_then(Value::as_i64),
                pcie_width: obj.get("pcie_width").and_then(Value::as_i64),
                pcie_width_max: obj.get("pcie_width_max").and_then(Value::as_i64),
            };
            if v.gpu_name.is_none() {
                v.gpu_name = Some(dev.name.clone());
            }
            if let Some(u) = dev.mem_used_bytes {
                total_used += u;
            }
            if let Some(t) = dev.mem_total_bytes {
                total_mem += t;
            }
            if let Some(u) = dev.util {
                max_util = Some(max_util.map_or(u, |m| m.max(u)));
            }
            v.devices.push(dev);
        }
        if v.vram_used_mib.is_none() && total_used > 0.0 {
            v.vram_used_mib = Some(total_used / MIB);
        }
        if v.vram_budget_mib.is_none() && total_mem > 0.0 {
            v.vram_budget_mib = Some(total_mem / MIB);
        }
        if v.gpu_util_pct.is_none() {
            v.gpu_util_pct = max_util;
        }
    }

    // RAM
    if let Some(r) = ram {
        v.ram_used_gib = r
            .get("used_gib")
            .and_then(Value::as_f64)
            .or_else(|| {
                r.get("used_bytes")
                    .or_else(|| r.get("used"))
                    .and_then(Value::as_f64)
                    .map(|b| b / GIB)
            });
        v.ram_total_gib = r
            .get("total_gib")
            .and_then(Value::as_f64)
            .or_else(|| {
                r.get("total_bytes")
                    .or_else(|| r.get("total"))
                    .and_then(Value::as_f64)
                    .map(|b| b / GIB)
            });
    }

    // Rates
    v.decode_tok_s = rates
        .and_then(|o| {
            o.get("decode_tok_s")
                .or_else(|| o.get("answer_tok_s"))
                .or_else(|| o.get("tok_s"))
                .or_else(|| o.get("gen_tok_s"))
        })
        .and_then(Value::as_f64)
        .or_else(|| live.and_then(|o| o.get("tok_s")).and_then(Value::as_f64));
    v.answer_tok_s = rates
        .and_then(|o| o.get("answer_tok_s"))
        .and_then(Value::as_f64);
    v.prefill_tok_s = rates
        .and_then(|o| o.get("prefill_tok_s").or_else(|| o.get("prompt_tok_s")))
        .and_then(Value::as_f64)
        .or_else(|| {
            live.and_then(|o| o.get("prefill_tok_s_mean"))
                .and_then(Value::as_f64)
        });

    // Work / slots
    if let Some(w) = work {
        v.total_slots = w.get("slots_effective").and_then(Value::as_u64);
        v.active_slots = w
            .get("occupied_slots")
            .or_else(|| w.get("active_requests"))
            .or_else(|| w.get("active"))
            .and_then(Value::as_u64);
        v.queued_requests = w
            .get("queued_requests")
            .or_else(|| w.get("queued"))
            .and_then(Value::as_u64);
        v.waiting_requests = w.get("waiting").and_then(Value::as_u64);

        if let Some(arr) = w.get("slots").and_then(Value::as_array) {
            let mut occupied = 0u64;
            let mut max_held = 0u64;
            let mut any_held = false;
            for item in arr.iter().take(64) {
                let Some(obj) = item.as_object() else { continue };
                let state_str = obj
                    .get("state")
                    .and_then(Value::as_str)
                    .map(sanitize_terminal_line)
                    .unwrap_or_else(|| "idle".to_string());
                if state_str != "idle" && state_str != "unknown" {
                    occupied += 1;
                }
                let held = obj.get("held_tokens").and_then(Value::as_i64);
                if let Some(h) = held.filter(|&h| h >= 0) {
                    any_held = true;
                    max_held = max_held.max(h as u64);
                }
                v.slots.push(SlotRow {
                    slot: obj.get("slot").and_then(Value::as_i64),
                    group: obj.get("group").and_then(Value::as_i64),
                    replica: obj.get("replica").and_then(Value::as_i64),
                    state: state_str,
                    request_id: obj
                        .get("request_id")
                        .or_else(|| obj.get("id"))
                        .and_then(Value::as_str)
                        .map(sanitize_terminal_line)
                        .unwrap_or_default(),
                    prompt_tokens: obj.get("prompt_tokens").and_then(Value::as_i64),
                    prompt_read: obj.get("prompt_read").and_then(Value::as_i64),
                    generated: obj.get("generated").and_then(Value::as_i64),
                    held_tokens: held,
                    tok_s: obj.get("tok_s").and_then(Value::as_f64),
                    elapsed_s: obj.get("elapsed_s").and_then(Value::as_f64),
                });
            }
            if v.total_slots.is_none() {
                v.total_slots = Some(v.slots.len() as u64);
            }
            if v.active_slots.is_none() {
                v.active_slots = Some(occupied);
            }
            if any_held {
                v.kv_used_tokens = Some(max_held);
            } else if occupied == 0 && !v.slots.is_empty() {
                v.kv_used_tokens = Some(0);
            }
        }
    }

    // Explicit KV cache object if server provides one
    if let Some(kv) = data.get("kv_cache").and_then(Value::as_object) {
        if let Some(u) = kv
            .get("used_tokens")
            .or_else(|| kv.get("used"))
            .and_then(Value::as_u64)
        {
            v.kv_used_tokens = Some(u);
        }
        if let Some(c) = kv
            .get("capacity_tokens")
            .or_else(|| kv.get("capacity"))
            .or_else(|| kv.get("total"))
            .and_then(Value::as_u64)
        {
            v.kv_capacity_tokens = Some(c);
        }
    }
    if v.kv_capacity_tokens.is_none() {
        v.kv_capacity_tokens = v.context_limit;
    }

    // Totals
    if let Some(t) = totals {
        v.total_requests = t.get("requests").and_then(Value::as_u64);
        v.total_prompt_tokens = t.get("prompt_tokens").and_then(Value::as_u64);
        v.total_output_tokens = t
            .get("output_tokens")
            .or_else(|| t.get("tokens"))
            .and_then(Value::as_u64);
    }

    // Topology
    v.topology_mode = topology
        .and_then(|o| o.get("mode"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(sanitize_terminal_line);

    // DSpark speculative decoding stats
    v.dspark = extract_dspark_stats(data, loading);

    // Recent requests
    let recent_arr = data
        .get("recent")
        .or_else(|| data.get("requests"))
        .and_then(Value::as_array);
    if let Some(arr) = recent_arr {
        for item in arr.iter().take(12) {
            let Some(obj) = item.as_object() else { continue };
            let out_tok = obj.get("output_tokens").and_then(Value::as_i64);
            let dec_ms = obj.get("decode_ms").and_then(Value::as_f64);
            let tok_s = obj
                .get("decode_tok_s")
                .and_then(Value::as_f64)
                .or_else(|| match (out_tok, dec_ms) {
                    (Some(o), Some(ms)) if o >= 2 && ms > 0.0 => Some(o as f64 / (ms / 1000.0)),
                    _ => None,
                });
            let p_tok = obj.get("prompt_tokens").and_then(Value::as_i64);
            let p_ms = obj.get("prompt_ms").and_then(Value::as_f64);
            let prefill_tok_s = match (p_tok, p_ms) {
                (Some(p), Some(ms)) if p > 0 && ms > 0.0 => Some(p as f64 / (ms / 1000.0)),
                _ => None,
            };
            v.recent.push(RecentRequestRow {
                id: obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(sanitize_terminal_line)
                    .unwrap_or_default(),
                finish: obj
                    .get("finish")
                    .or_else(|| obj.get("finish_reason"))
                    .and_then(Value::as_str)
                    .map(sanitize_terminal_line)
                    .unwrap_or_else(|| "done".to_string()),
                prompt_tokens: p_tok,
                reused: obj.get("reused").and_then(Value::as_i64),
                output_tokens: out_tok,
                tok_s,
                prefill_tok_s,
                duration_s: obj.get("duration_s").and_then(Value::as_f64),
                time_label: obj
                    .get("time")
                    .map(format_activity_time)
                    .unwrap_or_else(|| "--".to_string()),
            });
        }
    }

    // Embedded activity fallback
    if let Some(act) = data.get("activity") {
        let (_, rows) = parse_activity_payload(act);
        v.embedded_activity = rows;
    }

    // Status badge synthesis
    let busy = v.active_slots.unwrap_or(0) > 0
        || v.queued_requests.unwrap_or(0) > 0
        || matches!(
            v.server_state_raw.as_str(),
            "reading" | "generating" | "busy"
        );
    v.status = if v.server_state_raw == "error" {
        "ERROR".to_string()
    } else if v.server_state_raw == "draining" {
        "DRAINING".to_string()
    } else if model
        .and_then(|o| o.get("loaded"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        "LOADING".to_string()
    } else if busy {
        "BUSY".to_string()
    } else {
        "READY".to_string()
    };

    // Flattened sorted KV pairs for raw telemetry inspector
    let mut kvs = Vec::new();
    flatten_json_kv("", data, &mut kvs, 256);
    kvs.sort_by(|a, b| a.0.cmp(&b.0));
    v.kv_pairs = kvs;

    // Extract tuning/preset flags if reported by telemetry (`config`, `flags`, `preset`, or core runtime keys).
    for container_key in ["config", "flags", "preset", "settings"] {
        if let Some(obj) = data.get(container_key).and_then(Value::as_object) {
            for (k, val) in obj.iter().take(32) {
                v.tuning_flags.push((k.clone(), format_scalar(val)));
            }
        }
    }
    if v.tuning_flags.is_empty() {
        if let Some(c) = v.context_limit {
            v.tuning_flags.push(("--ctx".to_string(), c.to_string()));
        }
        if let Some(l) = v.gpu_usage_limit {
            v.tuning_flags.push(("--gpu-usage-limit".to_string(), format!("{l}%")));
        }
        if let Some(r) = v.vram_reserve_mib {
            v.tuning_flags.push(("--vram-reserve-mib".to_string(), format!("{r:.0}")));
        }
        if let Some(w) = v.dspark.draft_window {
            v.tuning_flags.push(("--draft-window".to_string(), w.to_string()));
        }
        if let Some(c) = v.dspark.draft_conf {
            v.tuning_flags.push(("--draft-conf".to_string(), format!("{c:.2}")));
        }
        if let Some(ref dm) = v.dspark.draft_model {
            v.tuning_flags.push(("--draft".to_string(), dm.clone()));
        }
        for lora in &v.loras {
            v.tuning_flags.push(("--lora".to_string(), lora.clone()));
        }
    }

    v
}

fn extract_dspark_stats(data: &Value, loading: &LoadingProgress) -> DSparkStats {
    let mut stats = DSparkStats::default();
    let obj = data
        .get("dspark")
        .or_else(|| data.get("speculative"))
        .or_else(|| data.get("spec"))
        .or_else(|| data.get("engine").and_then(|e| e.get("dspark")))
        .or_else(|| data.get("model").and_then(|m| m.get("dspark")))
        .and_then(Value::as_object);

    if let Some(o) = obj {
        stats.enabled = o.get("enabled").or_else(|| o.get("active")).and_then(Value::as_bool);
        stats.status = o
            .get("status")
            .or_else(|| o.get("mode"))
            .and_then(Value::as_str)
            .map(sanitize_terminal_line);
        stats.draft_model = o
            .get("draft_model")
            .or_else(|| o.get("model"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(sanitize_terminal_line);
        stats.draft_window = o
            .get("draft_window")
            .or_else(|| o.get("window"))
            .and_then(Value::as_u64);
        stats.draft_conf = o
            .get("draft_conf")
            .or_else(|| o.get("conf"))
            .or_else(|| o.get("confidence"))
            .and_then(Value::as_f64);
        stats.draft_per_step = o
            .get("draft_per_step")
            .or_else(|| o.get("drafts_per_step"))
            .and_then(Value::as_f64);
        stats.tok_per_step = o
            .get("tok_per_step")
            .or_else(|| o.get("tokens_per_step"))
            .or_else(|| o.get("mean_accepted"))
            .and_then(Value::as_f64);
        stats.acceptance_pct = o
            .get("acceptance_pct")
            .or_else(|| o.get("accept_pct"))
            .and_then(Value::as_f64)
            .or_else(|| {
                o.get("acceptance_rate")
                    .or_else(|| o.get("alpha"))
                    .and_then(Value::as_f64)
                    .map(|r| if r <= 1.0 { r * 100.0 } else { r })
            });
        stats.accepted = o.get("accepted").and_then(Value::as_u64);
        stats.drafted = o.get("drafted").and_then(Value::as_u64);
        stats.steps = o.get("steps").and_then(Value::as_u64);
        if stats.acceptance_pct.is_none() {
            if let (Some(a), Some(d)) = (stats.accepted, stats.drafted) {
                if d > 0 {
                    stats.acceptance_pct = Some(a as f64 / d as f64 * 100.0);
                }
            }
        }
    } else if let Some(b) = data
        .get("dspark")
        .or_else(|| data.get("model").and_then(|m| m.get("dspark")))
        .and_then(Value::as_bool)
    {
        stats.enabled = Some(b);
    } else if let Some(s) = data
        .get("dspark")
        .or_else(|| data.get("model").and_then(|m| m.get("dspark")))
        .and_then(Value::as_str)
    {
        stats.status = Some(sanitize_terminal_line(s));
    }

    if stats.status.is_none() && stats.enabled.is_none() {
        stats.status = loading.dspark_status.clone();
    }
    stats
}

fn extract_vision_flag(data: &Value) -> Option<bool> {
    if let Some(b) = data
        .get("vision")
        .or_else(|| data.get("multimodal"))
        .and_then(Value::as_bool)
    {
        return Some(b);
    }
    if let Some(b) = data
        .get("capabilities")
        .and_then(|c| c.get("vision").or_else(|| c.get("multimodal")))
        .and_then(Value::as_bool)
    {
        return Some(b);
    }
    if let Some(m) = data.get("model").and_then(Value::as_object) {
        if let Some(b) = m
            .get("vision")
            .or_else(|| m.get("multimodal"))
            .and_then(Value::as_bool)
        {
            return Some(b);
        }
        if let Some(b) = m
            .get("capabilities")
            .and_then(|c| c.get("vision").or_else(|| c.get("multimodal")))
            .and_then(Value::as_bool)
        {
            return Some(b);
        }
    }
    None
}

pub fn parse_activity_payload(data: &Value) -> (Option<i64>, Vec<ActivityRow>) {
    let last_seq = data.get("last_seq").and_then(Value::as_i64);
    let arr = data
        .get("events")
        .and_then(Value::as_array)
        .or_else(|| data.as_array());
    let Some(items) = arr else {
        return (last_seq, Vec::new());
    };
    let mut out = Vec::new();
    for item in items.iter().rev().take(64).rev() {
        let Some(obj) = item.as_object() else { continue };
        out.push(ActivityRow {
            seq: obj.get("seq").and_then(Value::as_i64),
            at: obj
                .get("at")
                .map(format_activity_time)
                .unwrap_or_else(|| "--:--:--".to_string()),
            request_id: obj
                .get("request_id")
                .and_then(Value::as_str)
                .map(sanitize_terminal_line)
                .unwrap_or_else(|| "--".to_string()),
            event: obj
                .get("event")
                .and_then(Value::as_str)
                .map(sanitize_terminal_line)
                .unwrap_or_else(|| "event".to_string()),
            outcome: obj
                .get("outcome")
                .and_then(Value::as_str)
                .map(sanitize_terminal_line)
                .unwrap_or_default(),
        });
    }
    (last_seq, out)
}

pub fn flatten_json_kv(prefix: &str, value: &Value, out: &mut Vec<(String, String)>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    match value {
        Value::Object(map) => {
            flatten_map_kv(prefix, map, out, limit);
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                out.push((prefix.to_string(), "[]".to_string()));
            } else if arr.len() <= 6 && arr.iter().all(|v| !v.is_object() && !v.is_array()) {
                let joined = arr
                    .iter()
                    .map(format_scalar)
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push((prefix.to_string(), format!("[{joined}]")));
            } else {
                for (i, item) in arr.iter().take(8).enumerate() {
                    let key = format!("{prefix}[{i}]");
                    flatten_json_kv(&key, item, out, limit);
                    if out.len() >= limit {
                        return;
                    }
                }
            }
        }
        scalar => {
            out.push((prefix.to_string(), format_scalar(scalar)));
        }
    }
}

fn flatten_map_kv(
    prefix: &str,
    map: &Map<String, Value>,
    out: &mut Vec<(String, String)>,
    limit: usize,
) {
    for (k, v) in map {
        if out.len() >= limit {
            return;
        }
        let next = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        flatten_json_kv(&next, v, out, limit);
    }
}

fn format_scalar(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                format!("{f:.2}")
            } else {
                n.to_string()
            }
        }
        Value::String(s) => truncate_chars(&sanitize_terminal_line(s), 80),
        other => truncate_chars(&other.to_string(), 80),
    }
}

// ---------------------------------------------------------------------------
// Networking & QR helpers
// ---------------------------------------------------------------------------

fn check_health(root: &str, prefix: &str, credential: Option<&str>, timeout: f64) -> bool {
    let url = format!("{root}{prefix}/health");
    let mut builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs_f64(timeout))
        .timeout_read(Duration::from_secs_f64(timeout))
        .timeout_write(Duration::from_secs_f64(timeout))
        .timeout(Duration::from_secs_f64(timeout));
    if let Ok(parsed) = url::Url::parse(&url) {
        if matches!(
            parsed.host_str(),
            Some("localhost") | Some("127.0.0.1") | Some("::1")
        ) {
            builder = builder.try_proxy_from_env(false);
        }
    }
    let agent = builder.build();
    let mut req = agent.get(&url).set("User-Agent", "Strata-Terminal/0.1");
    if let Some(cred) = credential.filter(|s| !s.is_empty()) {
        req = req.set("Authorization", &format!("Bearer {cred}"));
    }
    match req.call() {
        Ok(resp) => (200..300).contains(&resp.status()),
        Err(_) => false,
    }
}

fn split_root_and_prefix(raw_url: &str) -> (String, String) {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if let Ok(parsed) = url::Url::parse(trimmed) {
        if let Some(host) = parsed.host_str() {
            let mut root = format!("{}://{host}", parsed.scheme());
            if let Some(port) = parsed.port() {
                root.push_str(&format!(":{port}"));
            }
            let prefix = parsed.path().trim_end_matches('/').to_string();
            return (root, prefix);
        }
    }
    (trimmed.to_string(), String::new())
}

fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && matches!(ip, IpAddr::V4(_)) {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

fn compute_lan_url(raw_url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    if matches!(
        parsed.host_str(),
        Some("0.0.0.0") | Some("127.0.0.1") | Some("localhost")
    ) {
        let lan = detect_lan_ip();
        let _ = parsed.set_host(Some(&lan));
    }
    parsed.to_string().trim_end_matches('/').to_string()
}

fn render_qr_utf8(payload: &str) -> Option<String> {
    let mut child = Command::new("qrencode")
        .args(["-t", "UTF8", "-m", "1", "-o", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload.as_bytes()).ok()?;
    }
    let output = child.wait_with_output().ok()?;
    if output.status.success() {
        String::from_utf8(output.stdout).ok()
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Formatting & parsing utilities
// ---------------------------------------------------------------------------

fn push_bounded(buf: &mut VecDeque<f64>, val: f64, limit: usize) {
    if buf.len() >= limit {
        buf.pop_front();
    }
    buf.push_back(val);
}

fn sanitize_terminal_line(raw: &str) -> String {
    // Strip ANSI CSI escape sequences and control characters so child/server
    // output never corrupts the ratatui screen buffer.
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\r' || c == '\n' {
            continue;
        }
        if c == '\t' {
            out.push_str("  ");
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out.trim_end().to_string()
}

fn parse_kv_token(haystack: &str, key: &str) -> Option<String> {
    let idx = haystack.find(key)?;
    let rest = &haystack[idx + key.len()..];
    let token = rest
        .split_whitespace()
        .next()?
        .trim_end_matches(|c: char| matches!(c, ',' | ';' | ')' | ']'));
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn parse_kv_number(haystack: &str, key: &str) -> Option<f64> {
    let token = parse_kv_token(haystack, key)?;
    parse_leading_f64(&token).ok()
}

fn parse_number_before_unit(haystack: &str, prefix: &str, unit: &str) -> Option<f64> {
    let idx = haystack.find(prefix)?;
    let rest = haystack[idx + prefix.len()..].trim_start();
    let end = rest.find(unit)?;
    rest[..end].trim().parse::<f64>().ok()
}

fn parse_leading_f64(s: &str) -> Result<f64, std::num::ParseFloatError> {
    let end = s
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(s.len());
    s[..end].parse::<f64>()
}

fn guess_quant_from_id(id: &str) -> Option<String> {
    const MARKERS: &[&str] = &[
        "IQ1_S", "IQ1_M", "IQ2_XXS", "IQ2_XS", "IQ2_S", "IQ3_XXS", "IQ3_XS", "IQ3_S", "IQ4_XS",
        "IQ4_NL", "Q2_K", "Q3_K_S", "Q3_K_M", "Q3_K_L", "Q4_K_S", "Q4_K_M", "Q4_0", "Q5_K_S",
        "Q5_K_M", "Q6_K", "Q8_0", "FP8", "BF16", "FP16", "W4A4", "W4A8",
    ];
    let upper = id.to_ascii_uppercase();
    for m in MARKERS {
        if upper.contains(m) {
            return Some((*m).to_string());
        }
    }
    None
}

fn short_gpu_name(name: &str) -> &str {
    for prefix in [
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon ",
        "AMD ",
        "Intel(R) ",
        "Intel ",
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return rest;
        }
    }
    name
}

fn format_pcie_link(d: &DeviceRow) -> String {
    let gen = d
        .pcie_gen
        .map(|g| format!("Gen{g}"))
        .unwrap_or_else(|| "PCIe".to_string());
    let mut s = match d.pcie_width {
        Some(w) => format!("{gen} x{w}"),
        None if d.pcie_gen.is_some() => gen,
        None => return "--".to_string(),
    };
    if let (Some(w), Some(wmax)) = (d.pcie_width, d.pcie_width_max) {
        if wmax > w {
            s.push_str(&format!("/{wmax}"));
        }
    }
    s
}

fn format_ctx(tokens: u64) -> String {
    if tokens >= 1024 && tokens % 1024 == 0 {
        format!("{}K", tokens / 1024)
    } else if tokens >= 1024 {
        format!("{:.1}K", tokens as f64 / 1024.0)
    } else {
        tokens.to_string()
    }
}

fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}h{m:02}m{s:02}s")
    } else if m > 0 {
        format!("{m}m{s:02}s")
    } else {
        format!("{s}s")
    }
}

fn format_activity_time(v: &Value) -> String {
    match v {
        Value::String(s) => {
            if let Some(t_pos) = s.find('T') {
                let tail = &s[t_pos + 1..];
                truncate_chars(tail.trim_end_matches('Z'), 8)
            } else {
                truncate_chars(&sanitize_terminal_line(s), 8)
            }
        }
        Value::Number(n) => {
            if let Some(ts) = n.as_f64() {
                let secs = ts.max(0.0).floor() as u64;
                let tod = secs % 86400;
                format!(
                    "{:02}:{:02}:{:02}",
                    tod / 3600,
                    (tod % 3600) / 60,
                    tod % 60
                )
            } else {
                "--:--:--".to_string()
            }
        }
        _ => "--:--:--".to_string(),
    }
}

fn mask_secret(s: &str) -> String {
    let n = s.chars().count();
    if n <= 6 {
        "••••••".to_string()
    } else {
        let head: String = s.chars().take(4).collect();
        format!("{head}••••••••")
    }
}

fn fmt_opt_rate(v: Option<f64>) -> String {
    match v {
        Some(x) => format!("{x:.1} tok/s"),
        None => "-- tok/s".to_string(),
    }
}

fn fmt_opt_f64(v: Option<f64>, digits: usize) -> String {
    match v {
        Some(x) => format!("{x:.digits$}"),
        None => "--".to_string(),
    }
}

fn fmt_opt_u64(v: Option<u64>) -> String {
    match v {
        Some(x) => x.to_string(),
        None => "--".to_string(),
    }
}

fn fmt_opt_i64(v: Option<i64>) -> String {
    match v {
        Some(x) => x.to_string(),
        None => "--".to_string(),
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn make_state(has_child: bool) -> MonitorState {
        let mut s = MonitorState::from_config(MonitorLaunchConfig {
            url: "http://127.0.0.1:8080".to_string(),
            api_key: Some("sk-strust-123456".to_string()),
            title: "Strust Monitor".to_string(),
            preset_name: Some("minicpm5-fast".to_string()),
            child: None,
            log_rx: None,
        });
        s.has_child = has_child;
        s
    }

    fn sample_telemetry() -> Value {
        json!({
            "schema_version": 1,
            "instance": {"id": "inst-42", "state": "ready", "boot_time": 1700000000.0},
            "model": {
                "id": "MiniCPM5-15B-A2.5B-IQ4_XS",
                "loaded": true,
                "context": 32768,
                "vision": true,
                "loras": ["coder-v1"]
            },
            "gpu": {
                "name": "AMD Radeon RX 9060 XT",
                "arch": "gfx1200",
                "vram_used_mib": 10240,
                "vram_budget_mib": 14592,
                "experts_on_gpu": 4320,
                "experts_total": 4320,
                "gpu_usage_limit": 85,
                "util": 72.0
            },
            "dspark": {
                "enabled": true,
                "status": "active",
                "draft_per_step": 4.0,
                "tok_per_step": 3.1,
                "accepted": 310,
                "drafted": 400,
                "steps": 100
            },
            "rates": {
                "decode_tok_s": 148.5,
                "prefill_tok_s": 3360.2
            },
            "work": {
                "slots_effective": 4,
                "occupied_slots": 1,
                "queued": 2,
                "waiting": 1,
                "slots": [
                    {
                        "slot": 0,
                        "group": 0,
                        "state": "decoding",
                        "request_id": "abcd1234ef56",
                        "prompt_tokens": 512,
                        "generated": 64,
                        "held_tokens": 576,
                        "tok_s": 148.5,
                        "elapsed_s": 1.2
                    },
                    {"slot": 1, "group": 0, "state": "idle"}
                ]
            },
            "devices": [
                {
                    "index": 0,
                    "name": "AMD Radeon RX 9060 XT",
                    "util": 72.0,
                    "mem_used": 10737418240_u64,
                    "mem_total": 17179869184_u64,
                    "temp": 63.0,
                    "power": 135.0,
                    "power_limit": 160.0,
                    "pcie_gen": 4,
                    "pcie_width": 8,
                    "pcie_width_max": 16
                }
            ],
            "ram": {"used_gib": 12.4, "total_gib": 32.0},
            "totals": {"requests": 9, "prompt_tokens": 2048, "output_tokens": 1024},
            "recent": [
                {"id": "req1", "finish": "stop", "prompt_tokens": 256, "output_tokens": 128, "decode_ms": 1000.0, "duration_s": 1.1}
            ],
            "activity": {
                "last_seq": 12,
                "events": [
                    {"seq": 11, "at": "2026-12-22T21:10:05Z", "request_id": "abcd1234ef56", "event": "first_token", "outcome": null},
                    {"seq": 12, "at": "2026-12-22T21:10:07Z", "request_id": "abcd1234ef56", "event": "finished", "outcome": "stop"}
                ]
            }
        })
    }

    #[test]
    fn parses_loading_progress_from_engine_output() {
        let mut p = LoadingProgress::default();
        parse_loading_line("mmap=1 model=MiniCPM5-15B quant=IQ4_XS ctx=32768", &mut p);
        assert!(p.mmap_active);
        assert_eq!(p.model_hint.as_deref(), Some("MiniCPM5-15B"));
        assert_eq!(p.quant_hint.as_deref(), Some("IQ4_XS"));
        assert_eq!(p.ctx_hint, Some(32768));

        parse_loading_line("load=1842ms experts=4320/4320 GPU vram=10240/14592 MiB", &mut p);
        assert_eq!(p.load_ms, Some(1842.0));
        assert_eq!(p.experts_gpu, Some(4320));
        assert_eq!(p.experts_total, Some(4320));
        assert_eq!(p.vram_used_mib, Some(10240.0));
        assert_eq!(p.vram_budget_mib, Some(14592.0));

        parse_loading_line("dspark=on vision=true listening on http://0.0.0.0:8080", &mut p);
        assert_eq!(p.dspark_status.as_deref(), Some("on"));
        assert_eq!(p.vision_detected, Some(true));
        assert_eq!(p.listening_addr.as_deref(), Some("http://0.0.0.0:8080"));
    }

    #[test]
    fn renders_loading_screen_with_badges_and_logs() {
        let mut state = make_state(true);
        state.push_log_line("\x1b[32mINFO mmap=1 experts=4320/4320 GPU vram=9800 MiB dspark=on\x1b[0m");
        state.push_log_line("INFO load=1250ms listening on 127.0.0.1:8080");
        assert_eq!(state.phase, MonitorPhase::Loading);

        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("LOADING"));
        assert!(text.contains("4320/4320 GPU"));
        assert!(text.contains("9800 MiB"));
        assert!(text.contains("1250 ms"));
        assert!(text.contains("listening on 127.0.0.1:8080"));
        assert!(!text.contains("\x1b["));
    }

    #[test]
    fn renders_exited_screen_keeping_logs_visible() {
        let mut state = make_state(true);
        state.push_log_line("ERROR out of VRAM allocating KV cache");
        state.phase = MonitorPhase::Exited(Some(1));
        state.view.status = "EXITED".to_string();

        let backend = TestBackend::new(100, 26);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("EXITED"));
        assert!(text.contains("exit code 1"));
        assert!(text.contains("out of VRAM"));
    }

    #[test]
    fn renders_overview_tab_with_gauges_sparklines_and_badges() {
        let mut state = make_state(false);
        for rate in [110.0, 125.0, 140.0, 148.5] {
            state.history.push_decode(rate);
            state.history.push_prefill(rate * 20.0);
        }
        state.apply_telemetry(sample_telemetry());
        assert_eq!(state.phase, MonitorPhase::Running);
        assert_eq!(state.view.status, "BUSY");

        let backend = TestBackend::new(110, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("MiniCPM5-15B-A2.5B-IQ4_XS"));
        assert!(text.contains("VISION ON"));
        assert!(text.contains("ACTIVE")); // DSpark
        assert!(text.contains("coder-v1"));
        assert!(text.contains("10240 / 14592 MiB"));
        assert!(text.contains("4320 / 4320 GPU"));
        assert!(text.contains("85% limit"));
        assert!(text.contains("148.5 tok/s"));
        assert!(text.contains("3360.2 tok/s"));
        assert!(text.contains("1 / 4 active"));
    }

    #[test]
    fn renders_detail_tab_slots_kv_dspark_devices_and_raw_kv() {
        let mut state = make_state(false);
        state.apply_telemetry(sample_telemetry());
        state.tab = MonitorTab::Detail;

        let backend = TestBackend::new(110, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("KV Cache Utilization"));
        assert!(text.contains("576 / 32768 tokens"));
        assert!(text.contains("DSpark Speculative Decoding"));
        assert!(text.contains("77.5%"));
        assert!(text.contains("3.10"));
        assert!(text.contains("abcd1234ef56"));
        assert!(text.contains("RX 9060 XT"));
        assert!(text.contains("Gen4 x8/16"));
        assert!(text.contains("Raw Telemetry"));
    }

    #[test]
    fn renders_logs_and_qr_tabs_plus_quit_modal() {
        let mut state = make_state(true);
        state.apply_telemetry(sample_telemetry());
        state.push_log_line("INFO server ready");
        state.tab = MonitorTab::Logs;

        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let logs_text = buffer_text(&terminal);
        assert!(logs_text.contains("AUTO-SCROLL ON"));
        assert!(logs_text.contains("server ready"));
        assert!(logs_text.contains("first_token"));
        assert!(logs_text.contains("finished"));

        // Pause toggle via 'p'
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
        assert!(!state.log_auto_scroll);

        // Switch to QR tab via '7'
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Qr);
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let qr_text = buffer_text(&terminal);
        assert!(qr_text.contains("Pairing Details"));
        assert!(qr_text.contains("strust-connect"));

        // Quit modal when owning child process
        let act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert_eq!(act, QuitAction::None);
        assert!(state.show_quit_modal);
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let modal_text = buffer_text(&terminal);
        assert!(modal_text.contains("Stop Server & Exit"));
        assert!(modal_text.contains("Detach (keep running)"));
        assert!(modal_text.contains("Cancel"));

        assert_eq!(
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE)),
            QuitAction::None
        );
        assert!(!state.show_quit_modal);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)),
            QuitAction::StopAndExit
        );
        assert_eq!(
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE)),
            QuitAction::DetachAndExit
        );
    }

    #[test]
    fn attached_mode_exits_immediately_and_tabs_cycle() {
        let mut state = make_state(false);
        assert_eq!(MonitorTab::ALL.len(), 7);
        let expected = [
            MonitorTab::Overview,
            MonitorTab::Detail,
            MonitorTab::Slots,
            MonitorTab::Hardware,
            MonitorTab::Tuning,
            MonitorTab::Logs,
            MonitorTab::Qr,
        ];
        for (i, tab) in expected.iter().enumerate() {
            let key = char::from_digit((i + 1) as u32, 10).unwrap();
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
            assert_eq!(state.tab, *tab);
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Overview);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(state.tab, MonitorTab::Qr);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Overview);
        assert_eq!(
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
            QuitAction::DetachAndExit
        );
    }

    #[test]
    fn renders_slots_hardware_and_tuning_tabs() {
        let mut state = make_state(false);
        let mut tel = sample_telemetry();
        tel["dspark"]["draft_window"] = json!(7);
        tel["dspark"]["draft_conf"] = json!(0.5);
        tel["gpu"]["vram_reserve_mib"] = json!(1792);
        state.apply_telemetry(tel);

        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Slots);
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let slots_text = buffer_text(&terminal);
        assert!(slots_text.contains("Active Request Slots"));
        assert!(slots_text.contains("abcd1234ef56"));
        assert!(slots_text.contains("Recent Completed Requests"));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Hardware);
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let hw_text = buffer_text(&terminal);
        assert!(hw_text.contains("GPU Devices & PCIe Links"));
        assert!(hw_text.contains("VRAM Breakdown & Topology"));
        assert!(hw_text.contains("MoE Residency & Host Memory"));
        assert!(hw_text.contains("4320/4320 on GPU"));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Tuning);
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let tune_text = buffer_text(&terminal);
        assert!(tune_text.contains("DSpark Speculative Tuning"));
        assert!(tune_text.contains("Draft Window: 7"));
        assert!(tune_text.contains("0.50"));
        assert!(tune_text.contains("1792 MiB"));
        assert!(tune_text.contains("coder-v1"));
    }

    #[test]
    fn sparkline_padding_prevents_full_height_block_on_few_samples() {
        let mut h = MonitorHistory::default();
        h.push_decode(148.5);
        let (data, max_val) = MonitorHistory::spark_data_padded(&h.decode_tok_s, 10.0, 20);
        assert_eq!(data.len(), 20);
        assert_eq!(&data[..19], &[0; 19]);
        assert_eq!(data[19], 1485);
        assert!(max_val > data[19]);
    }

    #[test]
    fn history_keeps_last_60_samples() {
        let mut h = MonitorHistory::default();
        for i in 0..85 {
            h.push_decode(i as f64);
        }
        assert_eq!(h.decode_tok_s.len(), 60);
        assert_eq!(h.decode_tok_s.front().copied(), Some(25.0));
        assert_eq!(h.decode_tok_s.back().copied(), Some(84.0));
    }

    #[test]
    fn renders_connect_tab_with_qr_and_harness_cycling() {
        let mut state = make_state(false);
        state.apply_telemetry(sample_telemetry());
        assert_eq!(MonitorTab::Qr.label(), "Connect");
        assert_eq!(state.connect_harness_idx, 0);
        assert_eq!(MONITOR_HARNESSES[0].0, "opencode");

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE));
        assert_eq!(state.tab, MonitorTab::Qr);

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("[7] Connect"));
        assert!(text.contains("Mobile QR Pairing"));
        assert!(text.contains("Pairing Details"));
        assert!(text.contains("Connect Coding Harness (Live)"));
        assert!(text.contains("opencode"));
        assert!(text.contains("claude-code"));
        assert!(text.contains("codex"));
        assert!(text.contains("openai"));
        assert!(text.contains("[a / Enter] Apply Config"));
        assert!(text.contains("~/.config/opencode/opencode.json"));

        // Cycle down with Down, j, n
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 1);
        assert_eq!(MONITOR_HARNESSES[state.connect_harness_idx].0, "pi");
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 2);
        assert_eq!(MONITOR_HARNESSES[state.connect_harness_idx].0, "claude-code");
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 3);
        assert_eq!(MONITOR_HARNESSES[state.connect_harness_idx].0, "codex");

        // Cycle up with Up and h
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 2);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 1);

        // Wrap around from 0 backwards
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 0);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, MONITOR_HARNESSES.len() - 1);
        assert_eq!(MONITOR_HARNESSES[state.connect_harness_idx].0, "openai");

        // Wrap around forward
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.connect_harness_idx, 0);

        // Status banner renders cleanly
        state.connect_status = Some(("Applied opencode -> /tmp/opencode.json".to_string(), false));
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let updated = buffer_text(&terminal);
        assert!(updated.contains("Applied opencode -> /tmp/opencode.json"));

        // API key toggle still works on 'k'
        assert!(!state.show_api_key);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert!(state.show_api_key);
    }

    #[test]
    fn handles_tiny_terminal_without_panicking() {
        let state = make_state(false);
        let backend = TestBackend::new(15, 4);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_monitor_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("Too small"));
    }

    #[test]
    fn last_meaningful_log_line_skips_synthetic_exit_notice() {
        let mut state = make_state(false);
        state.push_log_line("error: address already in use");
        state.push_log_line("[strust] engine process exited with code 1");
        assert_eq!(
            state.last_meaningful_log_line().as_deref(),
            Some("error: address already in use")
        );
    }

    #[test]
    fn child_exit_zero_daemonizes_instead_of_exiting() {
        let mut state = make_state(true);
        let daemonized = state.apply_child_exit(Some(0));
        assert!(daemonized);
        assert!(state.daemonized);
        assert!(!state.has_child);
        assert!(state.owns_server());
        assert_eq!(state.phase, MonitorPhase::Running);
        assert_ne!(state.view.status, "EXITED");
        assert!(state
            .logs
            .iter()
            .any(|l| l.contains("launcher daemonized (exit 0); attached to live server")));

        // Pressing 'q' while daemonized must still open the quit modal so the user can stop it.
        let act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert_eq!(act, QuitAction::None);
        assert!(state.show_quit_modal);
        assert_eq!(
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)),
            QuitAction::StopAndExit
        );
    }

    #[test]
    fn child_exit_nonzero_transitions_to_exited() {
        let mut state = make_state(true);
        let daemonized = state.apply_child_exit(Some(2));
        assert!(!daemonized);
        assert!(!state.daemonized);
        assert!(!state.has_child);
        assert!(!state.owns_server());
        assert_eq!(state.phase, MonitorPhase::Exited(Some(2)));
        assert_eq!(state.view.status, "EXITED");
        assert!(state
            .logs
            .iter()
            .any(|l| l.contains("engine process exited with code 2")));

        // Signal termination (None) is also treated as exited.
        let mut state_sig = make_state(true);
        assert!(!state_sig.apply_child_exit(None));
        assert!(!state_sig.daemonized);
        assert_eq!(state_sig.phase, MonitorPhase::Exited(None));
    }

    #[test]
    fn parse_strata_show_key_output_extracts_key_and_ignores_invalid() {
        assert_eq!(
            parse_strata_show_key_output("sk-strata-abc123XYZ\n").as_deref(),
            Some("sk-strata-abc123XYZ")
        );
        assert_eq!(
            parse_strata_show_key_output("  sk-live-987654  \r\n").as_deref(),
            Some("sk-live-987654")
        );
        assert_eq!(
            parse_strata_show_key_output("active key below:\nsk-strata-multiline-key\n").as_deref(),
            Some("sk-strata-multiline-key")
        );
        assert_eq!(parse_strata_show_key_output(""), None);
        assert_eq!(parse_strata_show_key_output("   \n\t  "), None);
        assert_eq!(parse_strata_show_key_output("error: server not running\n"), None);
        assert_eq!(parse_strata_show_key_output("no api key configured"), None);
        assert_eq!(parse_strata_show_key_output("sk-not a valid key"), None);
    }
}
