//! Native Rust `ratatui` interactive launcher TUI (`AppScreen::Home`, `PresetEditor`, `Catalog`).
//!
//! Completes the 1:1 port of Python `strata_cli/launch/screens.py` by connecting:
//! - `tui_store`: persistent `~/.config/strata/presets.json` store
//! - `tui_catalog`: local GGUF/DSpark/LoRA scan, hardware summary, and curated downloads catalog
//! - `tui_settings`: the exact 9 configuration menus and recommend-never-force validation
//! - `tui_monitor`: seamless handoff from launching a preset to the live 7-tab monitor dashboard

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Stdout, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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
    Block, BorderType, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table,
    TableState, Wrap,
};
use ratatui::{Frame, Terminal};

use crate::downloads::{self, Category};
use crate::serve::resolve_engine;
use crate::tui_catalog::{
    curated_entries_with_local, detect_hardware_summary, fit_on, format_size, scan_local_assets,
    scan_local_assets_in, verdict_for, CuratedEntry, FitVerdict, GpuCard, HardwareSummary,
    LocalAssets,
};
use crate::tui_monitor::{run_tui_monitor, run_tui_monitor_with_detail, MonitorLaunchConfig};
use crate::tui_settings::{
    access_label, context_label, generate_api_key, host_for, mask_key, split_setting, NoticeLevel,
    PresetConfig, SettingKind, SettingSection, KNOWN_EXTRA_FLAGS, MENU_TITLES,
};
use crate::tui_store::{Preset, PresetStore};

// ---------------------------------------------------------------------------
// Palette (aligned with tui_monitor.rs)
// ---------------------------------------------------------------------------

const C_ACCENT: Color = Color::Rgb(52, 211, 153); // #34d399 emerald
const C_CYAN: Color = Color::Rgb(34, 211, 238); // #22d3ee
const C_BLUE: Color = Color::Rgb(90, 169, 255); // #5aa9ff
const C_AMBER: Color = Color::Rgb(245, 197, 107); // #f5c56b
const C_RED: Color = Color::Rgb(242, 139, 130); // #f28b82
const C_VIOLET: Color = Color::Rgb(167, 139, 250); // #a78bfa
const C_MUTED: Color = Color::Rgb(142, 151, 159); // #8e979f
const C_BORDER: Color = Color::Rgb(89, 99, 107); // #59636b
const C_SEL_BG: Color = Color::Rgb(30, 58, 70);
const C_MODAL_BG: Color = Color::Rgb(20, 26, 32);

// ---------------------------------------------------------------------------
// Selectable TUI Color Themes (matching mobile StrustColorPalette)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub bg: Color,
    pub fg: Color,
    pub accent: Color,
    pub highlight: Color,
    pub success: Color,
    pub border: Color,
    pub sel_bg: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiTheme {
    StrataCyan,
    ObsidianCopper,
    OceanBlue,
    EmeraldForest,
    AmethystPurple,
    CrimsonRose,
    MonochromeSlate,
    Amoled,
    Gruvbox,
}

impl TuiTheme {
    pub const ALL: &[TuiTheme] = &[
        TuiTheme::StrataCyan,
        TuiTheme::ObsidianCopper,
        TuiTheme::OceanBlue,
        TuiTheme::EmeraldForest,
        TuiTheme::AmethystPurple,
        TuiTheme::CrimsonRose,
        TuiTheme::MonochromeSlate,
        TuiTheme::Amoled,
        TuiTheme::Gruvbox,
    ];

    pub fn name(self) -> &'static str {
        match self {
            TuiTheme::StrataCyan => "Strata Cyan",
            TuiTheme::ObsidianCopper => "Obsidian Copper",
            TuiTheme::OceanBlue => "Ocean Blue",
            TuiTheme::EmeraldForest => "Emerald Forest",
            TuiTheme::AmethystPurple => "Amethyst Purple",
            TuiTheme::CrimsonRose => "Crimson Rose",
            TuiTheme::MonochromeSlate => "Monochrome Slate",
            TuiTheme::Amoled => "AMOLED",
            TuiTheme::Gruvbox => "Gruvbox",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        let key = raw.trim().to_ascii_lowercase();
        match key.as_str() {
            "strata cyan" | "strata-cyan" | "cyan" => Some(TuiTheme::StrataCyan),
            "obsidian copper" | "obsidian-copper" | "copper" | "dynamic" => {
                Some(TuiTheme::ObsidianCopper)
            }
            "ocean blue" | "ocean-blue" | "ocean" => Some(TuiTheme::OceanBlue),
            "emerald forest" | "emerald-forest" | "emerald" => Some(TuiTheme::EmeraldForest),
            "amethyst purple" | "amethyst-purple" | "amethyst" => Some(TuiTheme::AmethystPurple),
            "crimson rose" | "crimson-rose" | "crimson" => Some(TuiTheme::CrimsonRose),
            "monochrome slate" | "monochrome-slate" | "slate" => Some(TuiTheme::MonochromeSlate),
            "amoled" | "amoled-black" | "black" => Some(TuiTheme::Amoled),
            "gruvbox" | "gruvbox-dark" | "gruvbox dark" => Some(TuiTheme::Gruvbox),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn palette(self) -> ThemePalette {
        match self {
            TuiTheme::StrataCyan => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(34, 211, 238),    // #22d3ee
                highlight: Color::Rgb(90, 169, 255), // #5aa9ff
                success: Color::Rgb(52, 211, 153),   // #34d399
                border: Color::Rgb(89, 99, 107),     // #59636b
                sel_bg: Color::Rgb(30, 58, 70),
            },
            TuiTheme::ObsidianCopper => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(217, 119, 69),     // #d97745
                highlight: Color::Rgb(245, 176, 122), // #f5b07a
                success: Color::Rgb(52, 211, 153),    // #34d399
                border: Color::Rgb(110, 90, 79),      // #6e5a4f
                sel_bg: Color::Rgb(60, 38, 28),
            },
            TuiTheme::OceanBlue => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(59, 130, 246),    // #3b82f6
                highlight: Color::Rgb(96, 165, 250), // #60a5fa
                success: Color::Rgb(52, 211, 153),   // #34d399
                border: Color::Rgb(75, 92, 120),     // #4b5c78
                sel_bg: Color::Rgb(26, 44, 74),
            },
            TuiTheme::EmeraldForest => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(16, 185, 129),    // #10b981
                highlight: Color::Rgb(52, 211, 153), // #34d399
                success: Color::Rgb(74, 222, 128),   // #4ade80
                border: Color::Rgb(71, 99, 89),      // #476359
                sel_bg: Color::Rgb(22, 56, 44),
            },
            TuiTheme::AmethystPurple => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(139, 92, 246),     // #8b5cf6
                highlight: Color::Rgb(196, 181, 253), // #c4b5fd
                success: Color::Rgb(52, 211, 153),    // #34d399
                border: Color::Rgb(93, 80, 120),      // #5d5078
                sel_bg: Color::Rgb(46, 32, 74),
            },
            TuiTheme::CrimsonRose => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(225, 29, 72),      // #e11d48
                highlight: Color::Rgb(251, 113, 133), // #fb7185
                success: Color::Rgb(52, 211, 153),    // #34d399
                border: Color::Rgb(115, 73, 84),      // #734954
                sel_bg: Color::Rgb(68, 26, 38),
            },
            TuiTheme::MonochromeSlate => ThemePalette {
                bg: Color::Reset,
                fg: Color::White,
                accent: Color::Rgb(203, 213, 225),    // #cbd5e1
                highlight: Color::Rgb(148, 163, 184), // #94a3b8
                success: Color::Rgb(163, 230, 53),    // #a3e635
                border: Color::Rgb(100, 116, 139),    // #64748b
                sel_bg: Color::Rgb(45, 55, 68),
            },
            TuiTheme::Amoled => ThemePalette {
                bg: Color::Rgb(0, 0, 0),             // pure black
                fg: Color::Rgb(255, 255, 255),       // crisp white
                accent: Color::Rgb(0, 229, 255),     // high-contrast cyan
                highlight: Color::Rgb(255, 202, 40), // amber highlight
                success: Color::Rgb(0, 230, 118),    // vivid emerald
                border: Color::Rgb(66, 66, 66),      // subtle crisp gray
                sel_bg: Color::Rgb(18, 42, 48),
            },
            TuiTheme::Gruvbox => ThemePalette {
                bg: Color::Rgb(40, 40, 40),          // #282828 bg
                fg: Color::Rgb(235, 219, 178),       // #ebdbb2 fg
                accent: Color::Rgb(250, 189, 47),    // #fabd2f yellow
                highlight: Color::Rgb(254, 128, 25), // #fe8019 orange
                success: Color::Rgb(184, 187, 38),   // #b8bb26 green
                border: Color::Rgb(131, 165, 152),   // #83a598 aqua
                sel_bg: Color::Rgb(60, 56, 54),      // #3c3836 bg1
            },
        }
    }
}

pub fn theme_config_path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("STRATA_TUI_THEME_PATH") {
        if !p.is_empty() {
            return Some(std::path::PathBuf::from(p));
        }
    }
    #[cfg(test)]
    {
        return None;
    }
    #[cfg(not(test))]
    {
        let home = std::env::var_os("HOME")?;
        if home.is_empty() {
            return None;
        }
        Some(
            std::path::PathBuf::from(home)
                .join(".config")
                .join("strata")
                .join("tui_theme"),
        )
    }
}

pub fn load_tui_theme() -> TuiTheme {
    let Some(path) = theme_config_path() else {
        return TuiTheme::StrataCyan;
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| TuiTheme::from_name(&s))
        .unwrap_or(TuiTheme::StrataCyan)
}

pub fn save_tui_theme(theme: TuiTheme) {
    let Some(path) = theme_config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, format!("{}\n", theme.name()));
}

// ---------------------------------------------------------------------------
// Public screen & state types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    Home,
    PresetEditor,
    Catalog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorFocus {
    Sidebar,
    Fields,
    Extras,
    AdvancedFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraKind {
    Mmproj,
    Sidecar,
    Drafter,
    Lora,
}

impl ExtraKind {
    pub fn label(self) -> &'static str {
        match self {
            ExtraKind::Mmproj => "mmproj",
            ExtraKind::Sidecar => "sidecar",
            ExtraKind::Drafter => "drafter",
            ExtraKind::Lora => "lora",
        }
    }

    pub fn color(self) -> Color {
        match self {
            ExtraKind::Mmproj => C_CYAN,
            ExtraKind::Sidecar => C_AMBER,
            ExtraKind::Drafter => C_BLUE,
            ExtraKind::Lora => C_VIOLET,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtraAddon {
    pub kind: ExtraKind,
    pub download_id: String,
    pub label: String,
    pub repo: String,
    pub family: String,
    pub local_path: Option<String>,
    pub installed: bool,
    pub from_hf: bool,
    pub approx_gb: Option<f64>,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameModalMode {
    New,
    Rename { old_name: String },
    Duplicate { source_name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogFilter {
    All,
    Models,
    Drafters,
    Loras,
    Installed,
}

impl CatalogFilter {
    pub const ALL: &[CatalogFilter] = &[
        CatalogFilter::All,
        CatalogFilter::Models,
        CatalogFilter::Drafters,
        CatalogFilter::Loras,
        CatalogFilter::Installed,
    ];

    pub fn key(self) -> char {
        match self {
            CatalogFilter::All => 'a',
            CatalogFilter::Models => 'm',
            CatalogFilter::Drafters => 'd',
            CatalogFilter::Loras => 'l',
            CatalogFilter::Installed => 'i',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CatalogFilter::All => "All",
            CatalogFilter::Models => "Models",
            CatalogFilter::Drafters => "Drafters",
            CatalogFilter::Loras => "LoRAs",
            CatalogFilter::Installed => "Installed",
        }
    }

    pub fn matches(self, entry: &CuratedEntry) -> bool {
        match self {
            CatalogFilter::All => true,
            CatalogFilter::Models => entry.category == Category::Models,
            CatalogFilter::Drafters => entry.category == Category::Drafters,
            CatalogFilter::Loras => entry.category == Category::Loras,
            CatalogFilter::Installed => entry.installed,
        }
    }

    pub fn cycle(self, dir: i32) -> Self {
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0) as isize;
        let len = Self::ALL.len() as isize;
        let next = (idx + dir as isize).rem_euclid(len) as usize;
        Self::ALL[next]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitBadge {
    Fits,
    Tight,
    Offload,
    WontFit,
    Unknown,
}

impl FitBadge {
    pub fn as_str(self) -> &'static str {
        match self {
            FitBadge::Fits => "Fits",
            FitBadge::Tight => "Tight",
            FitBadge::Offload => "Offload",
            FitBadge::WontFit => "Won't fit",
            FitBadge::Unknown => "—",
        }
    }

    pub fn color(self) -> Color {
        match self {
            FitBadge::Fits => C_ACCENT,
            FitBadge::Tight => C_AMBER,
            FitBadge::Offload => C_CYAN,
            FitBadge::WontFit => C_RED,
            FitBadge::Unknown => C_MUTED,
        }
    }
}

/// Compute color-coded VRAM fit badge using `tui_catalog::fit_on` and `verdict_for`.
pub fn compute_fit_badge(
    approx_gb: Option<f64>,
    hw: &HardwareSummary,
    installed: bool,
) -> FitBadge {
    let Some(gb) = approx_gb.filter(|&g| g.is_finite() && g > 0.0) else {
        return FitBadge::Unknown;
    };
    let ram = (hw.ram_mib > 0).then(|| hw.ram_gb());
    let vram = (hw.vram_mib > 0).then(|| hw.vram_gb());
    let fit = fit_on(gb, ram, vram);
    let (verdict, _) = verdict_for(&fit, hw.disk_free_gb, Some(gb), installed);
    if verdict == FitVerdict::Disk {
        return FitBadge::WontFit;
    }
    if !fit.known {
        return FitBadge::Tight;
    }
    if fit.spill_gb > 0.1 {
        return FitBadge::WontFit;
    }
    let vram_gb = hw.vram_gb();
    if vram_gb > 0.0 {
        if gb <= vram_gb - 1.5 {
            FitBadge::Fits
        } else if gb <= vram_gb {
            FitBadge::Tight
        } else {
            FitBadge::Offload
        }
    } else {
        FitBadge::Offload
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelPickerRow {
    pub key: String,
    pub label: String,
    pub family: String,
    pub family_title: String,
    pub is_group: bool,
    pub depth: usize,
    pub size_gb: Option<f64>,
    pub installed: bool,
    pub local_path: Option<String>,
    pub curated_id: Option<String>,
    pub repo: Option<String>,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreLaunchReport {
    pub preset_name: String,
    pub model_path: String,
    pub engine_path: Option<String>,
    pub context: u32,
    pub footprint_mib: Option<u64>,
    pub vram_budget_mib: Option<u64>,
    pub vram_reserve_mib: Option<u64>,
    pub gpu_usage_limit: Option<u8>,
    pub experts_total: Option<u64>,
    pub cpu_expert_offload: Option<bool>,
    pub mmapped: Option<bool>,
    pub load_ms: Option<String>,
    pub engine_note: Option<String>,
    pub notices: Vec<(NoticeLevel, String)>,
    pub error: Option<String>,
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_parent: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBrowserState {
    pub field_id: String,
    pub label: String,
    pub help: String,
    pub current_dir: PathBuf,
    pub entries: Vec<FileBrowserEntry>,
    pub selected: usize,
    pub error: Option<String>,
}

impl FileBrowserState {
    pub fn open(
        field_id: impl Into<String>,
        label: impl Into<String>,
        help: impl Into<String>,
        current_value: &str,
        model_roots: &[PathBuf],
    ) -> Self {
        let mut preselect_name: Option<String> = None;
        let start_dir = {
            let trimmed = current_value.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_dir() {
                    Some(p)
                } else if let Some(parent) = p.parent().filter(|par| !par.as_os_str().is_empty() && par.is_dir()) {
                    preselect_name = p.file_name().and_then(|n| n.to_str()).map(ToString::to_string);
                    Some(parent.to_path_buf())
                } else {
                    None
                }
            } else {
                None
            }
        }
        .or_else(|| model_roots.iter().find(|r| r.is_dir()).cloned())
        .or_else(|| {
            let m = PathBuf::from("models");
            m.is_dir().then_some(m)
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_dir())
        })
        .unwrap_or_else(|| PathBuf::from("."));

        let mut fb = Self {
            field_id: field_id.into(),
            label: label.into(),
            help: help.into(),
            current_dir: start_dir,
            entries: Vec::new(),
            selected: 0,
            error: None,
        };
        fb.reload();
        if let Some(target_name) = preselect_name {
            if let Some(idx) = fb
                .entries
                .iter()
                .position(|e| !e.is_parent && e.name == target_name)
            {
                fb.selected = idx;
            }
        }
        fb
    }

    pub fn reload(&mut self) {
        self.entries.clear();
        self.error = None;
        if let Some(parent) = self.current_dir.parent() {
            if parent != self.current_dir {
                self.entries.push(FileBrowserEntry {
                    name: "..".to_string(),
                    path: parent.to_path_buf(),
                    is_dir: true,
                    is_parent: true,
                    size_bytes: 0,
                });
            }
        }
        match fs::read_dir(&self.current_dir) {
            Ok(rd) => {
                let mut dirs = Vec::new();
                let mut files = Vec::new();
                for item in rd.flatten() {
                    let path = item.path();
                    let name = item.file_name().to_string_lossy().to_string();
                    let meta = fs::metadata(&path).ok();
                    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir()) || path.is_dir();
                    let size_bytes = if is_dir {
                        0
                    } else {
                        meta.map(|m| m.len()).unwrap_or(0)
                    };
                    let entry = FileBrowserEntry {
                        name,
                        path,
                        is_dir,
                        is_parent: false,
                        size_bytes,
                    };
                    if is_dir {
                        dirs.push(entry);
                    } else {
                        files.push(entry);
                    }
                }
                dirs.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
                files.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
                self.entries.extend(dirs);
                self.entries.extend(files);
            }
            Err(e) => {
                self.error = Some(format!("Cannot read directory: {e}"));
            }
        }
        if self.selected >= self.entries.len() {
            self.selected = self.entries.len().saturating_sub(1);
        }
    }

    pub fn enter_dir(&mut self, dir: PathBuf) {
        self.current_dir = dir;
        self.selected = 0;
        self.reload();
    }

    pub fn go_up(&mut self) {
        if let Some(parent) = self.current_dir.parent().map(Path::to_path_buf) {
            if parent != self.current_dir {
                self.enter_dir(parent);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppModal {
    None,
    TextEdit {
        field_id: String,
        label: String,
        help: String,
        buffer: String,
        secret: bool,
        error: Option<String>,
    },
    FileBrowser(FileBrowserState),
    AddExtraFlag {
        buffer: String,
        error: Option<String>,
    },
    EditExtraFlag {
        flag: String,
        help: String,
        buffer: String,
    },
    FilterFlags {
        buffer: String,
    },
    ModelPicker {
        selected: usize,
        collapsed: BTreeSet<String>,
    },
    PresetName {
        mode: NameModalMode,
        buffer: String,
        error: Option<String>,
    },
    ConfirmDelete {
        name: String,
    },
    ConfirmDeleteModel {
        label: String,
        target_path: PathBuf,
        shards: Vec<PathBuf>,
        size_bytes: u64,
        is_symlink: bool,
        symlink_target: Option<PathBuf>,
        return_to_picker: Option<(usize, BTreeSet<String>)>,
    },
    TestResult {
        report: PreLaunchReport,
    },
}

#[derive(Debug, Clone)]
pub enum PendingAction {
    None,
    LaunchPreset(Preset),
    TestPreset {
        name: String,
        config: PresetConfig,
    },
    RunBench {
        model_path: String,
        preset_name: String,
        ctx: Option<u32>,
        draft_model: Option<String>,
        gpu_usage_limit: Option<u8>,
    },
    RunTune {
        model_path: String,
        preset_name: String,
        mode: String,
        draft_model: Option<String>,
        vram_reserve_mib: Option<u64>,
    },
    DownloadEntry { id: String, repo: String },
    DownloadAndSelect {
        id: String,
        repo: String,
        family: String,
    },
    FetchHfLoras {
        family: String,
    },
    DownloadExtra(ExtraAddon),
    DownloadTickedExtras(Vec<ExtraAddon>),
    AttachMonitor { url: String, api_key: Option<String> },
    Quit,
}

pub struct AppState {
    pub version: String,
    pub screen: AppScreen,
    pub hardware: HardwareSummary,
    pub local: LocalAssets,
    pub catalog: Vec<CuratedEntry>,
    pub store: PresetStore,
    pub sections: Vec<SettingSection>,

    // Home state
    pub presets: Vec<Preset>,
    pub home_selected: usize,
    pub has_ephemeral_default: bool,

    // Preset editor state
    pub editor_preset_name: String,
    pub editor_original_name: Option<String>,
    pub editor_config: PresetConfig,
    pub editor_menu_idx: usize,
    pub editor_field_idx: usize,
    pub editor_focus: EditorFocus,
    pub editor_dirty: bool,
    pub extras_selected: usize,
    pub hf_loras: Vec<ExtraAddon>,
    pub hf_loras_family: Option<String>,
    pub hf_loras_error: Option<String>,
    pub adv_only_experimental: bool,
    pub adv_filter: String,
    pub advanced_flag_selected: usize,

    // Catalog state
    pub catalog_selected: usize,
    pub catalog_filter: CatalogFilter,

    // Shared modal & status banner
    pub modal: AppModal,
    pub status_msg: Option<(String, Color)>,
    pub theme: TuiTheme,
}

impl AppState {
    pub fn new(
        store: PresetStore,
        hardware: HardwareSummary,
        local: LocalAssets,
    ) -> Self {
        let catalog = curated_entries_with_local(&local);
        let sections = PresetConfig::sections();
        let mut state = Self {
            version: env!("STRATA_PRODUCT_VERSION").to_string(),
            screen: AppScreen::Home,
            hardware,
            local,
            catalog,
            store,
            sections,
            presets: Vec::new(),
            home_selected: 0,
            has_ephemeral_default: false,
            editor_preset_name: String::new(),
            editor_original_name: None,
            editor_config: PresetConfig::default(),
            editor_menu_idx: 0,
            editor_field_idx: 0,
            editor_focus: EditorFocus::Fields,
            editor_dirty: false,
            extras_selected: 0,
            hf_loras: Vec::new(),
            hf_loras_family: None,
            hf_loras_error: None,
            adv_only_experimental: false,
            adv_filter: String::new(),
            advanced_flag_selected: 0,
            catalog_selected: 0,
            catalog_filter: CatalogFilter::All,
            modal: AppModal::None,
            status_msg: None,
            theme: TuiTheme::StrataCyan,
        };
        state.sync_presets_from_store(None);
        state
    }

    pub fn load_live() -> Self {
        let hardware = detect_hardware_summary();
        let local = scan_local_assets();
        let theme = load_tui_theme();
        let store = match PresetStore::load() {
            Ok(s) => s,
            Err(err) => {
                let path = crate::tui_store::presets_path();
                let mut state = Self::new(PresetStore::empty(path), hardware, local);
                state.theme = theme;
                state.set_status(format!("Preset store warning: {err}"), C_AMBER);
                return state;
            }
        };
        let mut state = Self::new(store, hardware, local);
        state.theme = theme;
        state
    }

    pub fn refresh_local_inventory(&mut self) {
        self.local = if !self.local.roots.is_empty() {
            scan_local_assets_in(&self.local.roots)
        } else {
            scan_local_assets()
        };
        self.catalog = curated_entries_with_local(&self.local);
        for addon in &mut self.hf_loras {
            let lp = find_installed_path_for_extra(&self.local, &addon.download_id, &addon.repo, None);
            addon.installed = lp.is_some();
            addon.local_path = lp;
        }
        if self.presets.is_empty() || self.has_ephemeral_default {
            self.sync_presets_from_store(None);
        }
        let filtered_len = self.filtered_catalog().len();
        if self.catalog_selected >= filtered_len && filtered_len > 0 {
            self.catalog_selected = filtered_len - 1;
        } else if filtered_len == 0 {
            self.catalog_selected = 0;
        }
        let extras_len = self.extras_addons().len();
        if self.extras_selected >= extras_len && extras_len > 0 {
            self.extras_selected = extras_len - 1;
        } else if extras_len == 0 {
            self.extras_selected = 0;
        }
    }

    pub fn extras_addons(&self) -> Vec<ExtraAddon> {
        let fam = active_family_for_extras(&self.editor_config);
        let model_path = self.editor_config.model_path.as_deref().map(Path::new);
        build_extras_addons_for_model(
            &self.catalog,
            &self.local,
            &self.hf_loras,
            fam.as_deref(),
            model_path,
        )
    }

    pub fn filtered_catalog(&self) -> Vec<&CuratedEntry> {
        self.catalog
            .iter()
            .filter(|e| self.catalog_filter.matches(e))
            .collect()
    }

    pub fn set_catalog_filter(&mut self, filter: CatalogFilter) {
        self.catalog_filter = filter;
        self.catalog_selected = 0;
    }

    pub fn model_picker_rows(&self, collapsed: &BTreeSet<String>) -> Vec<ModelPickerRow> {
        build_model_picker_rows(&self.catalog, &self.local, collapsed)
    }

    pub fn sync_presets_from_store(&mut self, select_name: Option<&str>) {
        let saved: Vec<Preset> = self.store.list().into_iter().cloned().collect();
        if saved.is_empty() {
            if let Some(auto) = build_default_preset(&self.local) {
                self.presets = vec![auto];
                self.has_ephemeral_default = true;
                self.home_selected = 0;
                return;
            }
            self.presets.clear();
            self.has_ephemeral_default = false;
            self.home_selected = 0;
            return;
        }
        self.has_ephemeral_default = false;
        self.presets = saved;
        if let Some(want) = select_name {
            if let Some(idx) = self
                .presets
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(want))
            {
                self.home_selected = idx;
                return;
            }
        }
        if let Some(active) = self.store.active_name() {
            if let Some(idx) = self
                .presets
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(active))
            {
                self.home_selected = idx;
                return;
            }
        }
        if self.home_selected >= self.presets.len() {
            self.home_selected = self.presets.len().saturating_sub(1);
        }
    }

    pub fn selected_preset(&self) -> Option<&Preset> {
        self.presets.get(self.home_selected)
    }

    pub fn set_status(&mut self, msg: impl Into<String>, color: Color) {
        self.status_msg = Some((msg.into(), color));
    }

    pub fn active_section(&self) -> &SettingSection {
        let idx = self.editor_menu_idx.min(self.sections.len().saturating_sub(1));
        &self.sections[idx]
    }

    pub fn open_editor_for_existing(&mut self, preset: &Preset) {
        self.editor_preset_name = preset.name.clone();
        self.editor_original_name = if self.has_ephemeral_default {
            None
        } else {
            Some(preset.name.clone())
        };
        self.editor_config = preset.config.clone();
        self.editor_menu_idx = 0;
        self.editor_field_idx = 0;
        self.editor_focus = EditorFocus::Fields;
        self.editor_dirty = false;
        self.extras_selected = 0;
        self.modal = AppModal::None;
        self.screen = AppScreen::PresetEditor;
        self.set_status(
            format!("Editing '{}' — 1..9 or Tab switches menus, Enter/←/→ edits", preset.name),
            C_MUTED,
        );
    }

    pub fn open_editor_for_new(&mut self, name: String) {
        let mut cfg = PresetConfig::default();
        cfg.model = None;
        cfg.model_path = None;
        cfg.family = None;
        self.editor_preset_name = name.trim().to_string();
        self.editor_original_name = None;
        self.editor_config = cfg;
        self.editor_menu_idx = 0;
        self.editor_field_idx = 0;
        self.editor_focus = EditorFocus::Fields;
        self.editor_dirty = true;
        self.extras_selected = 0;
        self.modal = AppModal::None;
        self.screen = AppScreen::PresetEditor;
        self.set_status(
            format!("New preset '{}' — choose a model or browse a file, then Ctrl+S or s to save", self.editor_preset_name),
            C_CYAN,
        );
    }

    pub fn save_editor_preset(&mut self) -> Result<Preset, String> {
        let name = self.editor_preset_name.trim().to_string();
        if name.is_empty() {
            return Err("Preset name cannot be empty.".to_string());
        }
        let mut preset = Preset::new(name.clone(), self.editor_config.clone());
        if let Some(ref orig) = self.editor_original_name {
            if let Some(existing) = self.store.get(orig) {
                preset.created = existing.created.clone();
                preset.last_used = existing.last_used.clone();
                preset.tuned_preset = existing.tuned_preset.clone();
                preset.tuned_at = existing.tuned_at.clone();
            }
        }
        let saved = self
            .store
            .upsert(preset)
            .map_err(|e| e.to_string())?;
        self.store
            .set_active(Some(&saved.name))
            .map_err(|e| e.to_string())?;
        self.store.save().map_err(|e| e.to_string())?;
        self.editor_original_name = Some(saved.name.clone());
        self.editor_dirty = false;
        self.sync_presets_from_store(Some(&saved.name));
        self.set_status(format!("Saved preset '{}'.", saved.name), C_ACCENT);
        Ok(saved)
    }

    fn clamp_editor_field(&mut self) {
        let len = self.active_section().fields.len();
        if len == 0 {
            self.editor_field_idx = 0;
        } else if self.editor_field_idx >= len {
            self.editor_field_idx = len - 1;
        }
    }

    fn switch_editor_menu(&mut self, idx: usize) {
        let n = self.sections.len();
        if n == 0 {
            return;
        }
        self.editor_menu_idx = idx % n;
        self.editor_field_idx = 0;
        if self.editor_menu_idx != 4 && self.editor_focus == EditorFocus::Extras {
            self.editor_focus = EditorFocus::Fields;
        }
        if self.editor_menu_idx != 7 && self.editor_focus == EditorFocus::AdvancedFlags {
            self.editor_focus = EditorFocus::Fields;
        }
        if self.editor_menu_idx == 4 {
            let len = self.extras_addons().len();
            if self.extras_selected >= len {
                self.extras_selected = len.saturating_sub(1);
            }
        }
        if self.editor_menu_idx == 7 {
            self.clamp_advanced_flag_selected();
        }
    }

    fn filtered_known_flags(&self) -> Vec<(&'static str, &'static str, bool)> {
        let filter_low = self.adv_filter.to_ascii_lowercase();
        KNOWN_EXTRA_FLAGS
            .iter()
            .copied()
            .filter(|&(name, desc, exp)| {
                if self.adv_only_experimental && !exp {
                    return false;
                }
                if !filter_low.is_empty() {
                    let n = name.to_ascii_lowercase();
                    let d = desc.to_ascii_lowercase();
                    if !n.contains(&filter_low) && !d.contains(&filter_low) {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    fn clamp_advanced_flag_selected(&mut self) {
        let len = self.filtered_known_flags().len();
        if len == 0 {
            self.advanced_flag_selected = 0;
        } else if self.advanced_flag_selected >= len {
            self.advanced_flag_selected = len - 1;
        }
    }

    fn persist_if_ephemeral(&mut self, preset: &Preset) {
        if self.has_ephemeral_default {
            if self.store.upsert(preset.clone()).is_ok() {
                let _ = self.store.set_active(Some(&preset.name));
                let _ = self.store.save();
                self.sync_presets_from_store(Some(&preset.name));
            }
        }
    }

    fn ensure_store_copy_for_mutation(&mut self) {
        if self.has_ephemeral_default {
            if let Some(auto) = self.selected_preset().cloned() {
                let _ = self.store.upsert(auto);
                let _ = self.store.save();
                self.sync_presets_from_store(None);
            }
        }
    }
}

/// Auto-construct an in-memory default preset from discovered local GGUF models & DSpark drafters.
pub fn build_default_preset(local: &LocalAssets) -> Option<Preset> {
    let chosen = local
        .models
        .iter()
        .find(|m| m.name.to_ascii_lowercase().contains("minicpm5"))
        .or_else(|| local.models.first())?;

    let lower = chosen.name.to_ascii_lowercase();
    let preset_name = if lower.contains("minicpm5") {
        "MiniCPM5-15B-A2.5B".to_string()
    } else {
        Path::new(&chosen.name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Default")
            .to_string()
    };

    let mut cfg = PresetConfig::default();
    cfg.family = chosen.family.clone().or_else(|| {
        if lower.contains("minicpm5") {
            Some("minicpm5".to_string())
        } else {
            None
        }
    });
    cfg.model_path = Some(chosen.path.to_string_lossy().to_string());

    let drafter = local
        .drafters
        .iter()
        .find(|d| {
            let dl = d.name.to_ascii_lowercase();
            dl.contains("dspark") && (!lower.contains("minicpm5") || dl.contains("minicpm5"))
        })
        .or_else(|| local.drafters.iter().find(|d| d.name.to_ascii_lowercase().contains("dspark")))
        .or_else(|| local.drafters.first());
    if let Some(d) = drafter {
        cfg.draft_model = Some(d.path.to_string_lossy().to_string());
    }

    Some(Preset::new(preset_name, cfg))
}

fn find_installed_path_for_id(local: &LocalAssets, id: &str) -> Option<String> {
    let needle = id.to_ascii_lowercase();
    local
        .models
        .iter()
        .chain(&local.drafters)
        .chain(&local.loras)
        .find(|a| {
            let p = a.path.to_string_lossy().to_ascii_lowercase();
            let n = a.name.to_ascii_lowercase();
            p.contains(&needle) || n.contains(&needle)
        })
        .map(|a| a.path.to_string_lossy().to_string())
}

/// Locate an existing `mmproj*.gguf` sibling file in `model_path`'s directory
/// (or `model_path` itself if it is a directory). Sorted deterministically.
fn find_sibling_mmproj(model_path: &Path) -> Option<String> {
    let dir = if model_path.is_dir() {
        model_path
    } else {
        model_path.parent()?
    };
    let mut matches: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
                    let low = name.to_ascii_lowercase();
                    low.starts_with("mmproj") && low.ends_with(".gguf")
                })
        })
        .collect();
    matches.sort_by(|a, b| {
        let ka = a
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kb = b
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        ka.cmp(&kb)
    });
    matches
        .into_iter()
        .next()
        .map(|p| p.to_string_lossy().to_string())
}

fn is_mmproj_target(id: &str, default_file: Option<&str>) -> bool {
    let id_low = id.to_ascii_lowercase();
    if id_low.contains("vision") || id_low.contains("mmproj") {
        return true;
    }
    default_file.is_some_and(|f| {
        let fl = f.to_ascii_lowercase();
        fl.contains("vision") || fl.contains("mmproj")
    })
}

fn find_installed_path_for_extra(
    local: &LocalAssets,
    download_id: &str,
    repo: &str,
    model_path: Option<&Path>,
) -> Option<String> {
    let catalog_entry = downloads::find_catalog_entry(download_id);
    let is_mmproj = match catalog_entry {
        Some(entry) => is_mmproj_target(entry.id, entry.default_file),
        None => is_mmproj_target(download_id, None),
    };
    if is_mmproj {
        if let Some(mp) = model_path {
            if let Some(sibling) = find_sibling_mmproj(mp) {
                return Some(sibling);
            }
        }
    }
    if let Some(p) = find_installed_path_for_id(local, download_id) {
        return Some(p);
    }
    if let Some(entry) = catalog_entry {
        if let Some(df) = entry.default_file {
            if !df.contains('*') && !df.contains('?') && !df.contains('/') {
                let df_low = df.to_ascii_lowercase();
                if let Some(p) = local
                    .models
                    .iter()
                    .chain(&local.drafters)
                    .chain(&local.loras)
                    .find(|a| {
                        a.name.to_ascii_lowercase() == df_low
                            || a.path
                                .to_string_lossy()
                                .to_ascii_lowercase()
                                .ends_with(&df_low)
                    })
                    .map(|a| a.path.to_string_lossy().to_string())
                {
                    return Some(p);
                }
            }
            // Do not fall back to repo name for curated entries with a distinct default_file,
            // since GSQ repos bundle weights, vision mmproj, and drafters together.
            return None;
        }
    }
    if let Some((_, repo_name)) = repo.rsplit_once('/') {
        if !repo_name.is_empty() {
            if let Some(p) = find_installed_path_for_id(local, repo_name) {
                return Some(p);
            }
        }
    }
    None
}

pub fn infer_family_from_path(path: &Path) -> Option<String> {
    let probe = path.to_string_lossy().to_ascii_lowercase();
    for (needle, fam) in [
        ("minicpm5", "minicpm5"),
        ("nemochonk", "nemochonk"),
        ("glimmer", "glimmer"),
        ("hy4", "hy4-flash"),
        ("inkling", "inkling2"),
        ("qwen4", "qwen4"),
        ("qwen3.8", "qwen38"),
        ("qwen38", "qwen38"),
        ("deepseek-v4.1", "deepseek41"),
        ("deepseek41", "deepseek41"),
        ("dsv41", "deepseek41"),
        ("ling-3.2", "ling32"),
        ("ling32", "ling32"),
    ] {
        if probe.contains(needle) {
            return Some(fam.to_string());
        }
    }
    None
}

/// Default recommended add-on catalog IDs for a newly selected model family / ID.
pub fn default_addons_for_model(family: &str, model_id: Option<&str>) -> Vec<&'static str> {
    let fam = family.trim().to_ascii_lowercase();
    let is_gsq = model_id.is_some_and(|m| m.to_ascii_lowercase().contains("gsq"));
    match fam.as_str() {
        "nemochonk" => {
            if is_gsq {
                vec!["nemochonk-gsq-vision", "nemochonk-gsq-mtp"]
            } else {
                vec!["nemochonk-vision"]
            }
        }
        "minicpm5" => vec!["minicpm5-dspark"],
        "glimmer" | "hy4" | "hy4-flash" => vec!["glimmer-vision", "glimmer-dflash"],
        "inkling2" | "inkling" => {
            if is_gsq {
                vec!["inkling2-gsq-vision", "inkling2-dspark-q8"]
            } else {
                vec!["inkling2-vision", "inkling2-dspark-q8"]
            }
        }
        "qwen4" => vec!["qwen4-gsq-vision"],
        "deepseek41" | "dsv41" | "deepseek-v4.1" => vec!["dsv41-vision", "dsv41-dspark"],
        _ => Vec::new(),
    }
}

/// Auto-tick default recommended add-ons for the selected model family, preferring already-installed
/// local files when present and otherwise using curated `hf:<catalog-id>` references.
pub fn apply_default_addons_for_model(
    cfg: &mut PresetConfig,
    catalog: &[CuratedEntry],
    local: &LocalAssets,
    family: &str,
    model_id: Option<&str>,
) -> usize {
    let defaults = default_addons_for_model(family, model_id);
    if defaults.is_empty() {
        return 0;
    }
    let model_path = cfg
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let extras = build_extras_addons_for_model(catalog, local, &[], Some(family), model_path);
    let mut enabled = 0usize;
    for want_id in defaults {
        if let Some(addon) = extras
            .iter()
            .find(|a| a.download_id.eq_ignore_ascii_case(want_id))
        {
            if !is_extra_ticked(cfg, addon) {
                if want_id == "minicpm5-dspark" && !addon.installed {
                    if let Some(local_dspark) = local.drafters.iter().find(|d| {
                        let dl = d.name.to_ascii_lowercase();
                        dl.contains("minicpm5") && dl.contains("dspark")
                    }) {
                        cfg.draft_model = Some(local_dspark.path.to_string_lossy().to_string());
                        cfg.drafting = Some("on".to_string());
                        enabled += 1;
                        continue;
                    }
                }
                toggle_extra_addon(cfg, addon);
                enabled += 1;
            }
        }
    }
    enabled
}

pub fn active_family_for_extras(cfg: &PresetConfig) -> Option<String> {
    if let Some(ref fam) = cfg.family {
        let trimmed = fam.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("custom") {
            return Some(trimmed.to_ascii_lowercase());
        }
    }
    let probe = format!(
        "{} {}",
        cfg.model_path.as_deref().unwrap_or(""),
        cfg.model.as_deref().unwrap_or("")
    )
    .to_ascii_lowercase();
    for (needle, fam) in [
        ("minicpm5", "minicpm5"),
        ("qwen4", "qwen4"),
        ("qwen3.8", "qwen38"),
        ("qwen38", "qwen38"),
        ("nemochonk", "nemochonk"),
        ("inkling", "inkling2"),
        ("ling-3.2", "ling32"),
        ("ling32", "ling32"),
        ("hy4", "hy4-flash"),
        ("glimmer", "hy4-flash"),
    ] {
        if probe.contains(needle) {
            return Some(fam.to_string());
        }
    }
    None
}

pub fn is_mmproj_entry(entry: &CuratedEntry) -> bool {
    is_mmproj_target(entry.id, entry.default_file)
}

/// Returns `true` for non-standalone sidecar shards (vision/mmproj, engram, and PLE tables)
/// that belong in Menu 5 (`Extras`) rather than Menu 1's Model Tree Picker.
pub fn is_sidecar_addon(entry: &CuratedEntry) -> bool {
    if is_mmproj_entry(entry) {
        return true;
    }
    let id_low = entry.id.to_ascii_lowercase();
    id_low.contains("engram") || id_low.contains("-ple-")
}

fn sidecar_extra_key(addon: &ExtraAddon) -> &'static str {
    let id_low = addon.download_id.to_ascii_lowercase();
    if id_low.contains("-ple-") {
        "--ple-gguf"
    } else if id_low.contains("engram") {
        "--engram"
    } else {
        "--sidecar"
    }
}

fn family_matches_extra(active: &str, entry_family: &str) -> bool {
    let a = active.trim().to_ascii_lowercase();
    let e = entry_family.trim().to_ascii_lowercase();
    if a == e {
        return true;
    }
    let is_qwen38 = |s: &str| {
        matches!(
            s,
            "qwen38" | "qwen3.8" | "qwen" | "swift" | "coder" | "unsloth" | "gyro" | "nvfp4"
        )
    };
    if is_qwen38(&a) && is_qwen38(&e) {
        return true;
    }
    let is_hy4 = |s: &str| matches!(s, "hy4" | "hy4-flash" | "glimmer");
    is_hy4(&a) && is_hy4(&e)
}

pub fn extra_target_value(addon: &ExtraAddon) -> String {
    if addon.installed {
        if let Some(ref lp) = addon.local_path {
            return lp.clone();
        }
    }
    if !addon.from_hf && downloads::find_catalog_entry(&addon.download_id).is_some() {
        return format!("hf:{}", addon.download_id);
    }
    format!("hf:{}", addon.repo)
}

pub fn is_extra_ticked(cfg: &PresetConfig, addon: &ExtraAddon) -> bool {
    let active = match addon.kind {
        ExtraKind::Mmproj => cfg.vision_mmproj.as_deref(),
        ExtraKind::Sidecar => cfg.extra.get(sidecar_extra_key(addon)).map(String::as_str),
        ExtraKind::Drafter => cfg.draft_model.as_deref(),
        ExtraKind::Lora => cfg.lora.as_deref(),
    };
    let Some(val) = active.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if let Some(ref lp) = addon.local_path {
        if val == lp {
            return true;
        }
    }
    let hf_id_ref = format!("hf:{}", addon.download_id);
    if val.eq_ignore_ascii_case(&addon.download_id) || val.eq_ignore_ascii_case(&hf_id_ref) {
        return true;
    }
    if addon.kind == ExtraKind::Sidecar {
        return false;
    }
    if !addon.from_hf && downloads::find_catalog_entry(&addon.download_id).is_some() {
        // Curated catalog add-ons may share a Hugging Face repo with weights or sibling add-ons;
        // match them strictly by catalog ID or local path.
        return false;
    }
    let hf_ref = format!("hf:{}", addon.repo);
    val.eq_ignore_ascii_case(&hf_ref) || val.eq_ignore_ascii_case(&addon.repo)
}

/// Toggle an Extras add-on checkbox on/off in `cfg`. Returns `true` if now ticked.
pub fn toggle_extra_addon(cfg: &mut PresetConfig, addon: &ExtraAddon) -> bool {
    let currently_ticked = is_extra_ticked(cfg, addon);
    if currently_ticked {
        match addon.kind {
            ExtraKind::Mmproj => {
                cfg.vision_mmproj = None;
                cfg.vision = None;
            }
            ExtraKind::Sidecar => {
                cfg.extra.remove(sidecar_extra_key(addon));
            }
            ExtraKind::Drafter => {
                cfg.draft_model = None;
                cfg.drafting = None;
            }
            ExtraKind::Lora => {
                cfg.lora = None;
            }
        }
        false
    } else {
        let target = if addon.kind == ExtraKind::Sidecar {
            addon
                .installed
                .then(|| addon.local_path.clone())
                .flatten()
                .unwrap_or_else(|| format!("hf:{}", addon.download_id))
        } else {
            extra_target_value(addon)
        };
        match addon.kind {
            ExtraKind::Mmproj => {
                cfg.vision = Some("on".to_string());
                cfg.vision_mmproj = Some(target);
            }
            ExtraKind::Sidecar => {
                cfg.extra
                    .insert(sidecar_extra_key(addon).to_string(), target);
            }
            ExtraKind::Drafter => {
                cfg.draft_model = Some(target);
                cfg.drafting = Some("on".to_string());
            }
            ExtraKind::Lora => {
                cfg.lora = Some(target);
            }
        }
        true
    }
}

/// After downloading an add-on, resolve its local path and update the preset field.
pub fn apply_downloaded_extra(
    cfg: &mut PresetConfig,
    local: &LocalAssets,
    addon: &ExtraAddon,
) -> Option<String> {
    let model_path = cfg
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let lp = find_installed_path_for_extra(local, &addon.download_id, &addon.repo, model_path)?;
    match addon.kind {
        ExtraKind::Mmproj => {
            cfg.vision = Some("on".to_string());
            cfg.vision_mmproj = Some(lp.clone());
        }
        ExtraKind::Sidecar => {
            cfg.extra
                .insert(sidecar_extra_key(addon).to_string(), lp.clone());
        }
        ExtraKind::Drafter => {
            cfg.draft_model = Some(lp.clone());
            cfg.drafting = Some("on".to_string());
        }
        ExtraKind::Lora => {
            cfg.lora = Some(lp.clone());
        }
    }
    Some(lp)
}

/// Build the Extras Add-ons Checklist for Menu 5 (`Extras`).
/// Combines `mmproj` / vision shards, engram & PLE sidecars, `Category::Drafters`,
/// `Category::Loras`, unmatched local drafters/LoRAs, and any live Hugging Face community LoRAs
/// fetched via `f`.
pub fn build_extras_addons(
    catalog: &[CuratedEntry],
    local: &LocalAssets,
    hf_loras: &[ExtraAddon],
    active_family: Option<&str>,
) -> Vec<ExtraAddon> {
    build_extras_addons_for_model(catalog, local, hf_loras, active_family, None)
}

fn build_extras_addons_for_model(
    catalog: &[CuratedEntry],
    local: &LocalAssets,
    hf_loras: &[ExtraAddon],
    active_family: Option<&str>,
    model_path: Option<&Path>,
) -> Vec<ExtraAddon> {
    let mut curated_candidates: Vec<(&CuratedEntry, ExtraKind)> = Vec::new();
    for entry in catalog {
        if is_mmproj_entry(entry) {
            curated_candidates.push((entry, ExtraKind::Mmproj));
        } else if is_sidecar_addon(entry) {
            curated_candidates.push((entry, ExtraKind::Sidecar));
        } else if entry.category == Category::Drafters {
            curated_candidates.push((entry, ExtraKind::Drafter));
        } else if entry.category == Category::Loras {
            curated_candidates.push((entry, ExtraKind::Lora));
        }
    }

    let use_family_filter = active_family
        .map(str::trim)
        .filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("custom"));

    let mut chosen: Vec<(&CuratedEntry, ExtraKind)> = if let Some(fam) = use_family_filter {
        let filtered: Vec<_> = curated_candidates
            .iter()
            .copied()
            .filter(|(e, _)| family_matches_extra(fam, e.family))
            .collect();
        if filtered.is_empty() {
            curated_candidates
        } else {
            filtered
        }
    } else {
        curated_candidates
    };

    // Stable grouping order: mmproj -> sidecars (engram/PLE) -> drafters -> loras.
    chosen.sort_by_key(|(e, kind)| {
        let ord = match kind {
            ExtraKind::Mmproj => 0,
            ExtraKind::Sidecar => 1,
            ExtraKind::Drafter => 2,
            ExtraKind::Lora => 3,
        };
        (ord, e.id)
    });

    let mut out = Vec::new();
    let mut seen_local_paths = BTreeSet::new();
    let mut seen_repos = BTreeSet::new();

    for (entry, kind) in chosen {
        let local_path = find_installed_path_for_extra(local, entry.id, entry.repo, model_path);
        let installed = entry.installed || local_path.is_some();
        if let Some(ref lp) = local_path {
            seen_local_paths.insert(lp.clone());
        }
        seen_repos.insert(entry.repo.to_ascii_lowercase());
        out.push(ExtraAddon {
            kind,
            download_id: entry.id.to_string(),
            label: entry.id.to_string(),
            repo: entry.repo.to_string(),
            family: entry.family.to_string(),
            local_path,
            installed,
            from_hf: false,
            approx_gb: entry.approx_gb,
            downloads: None,
            likes: None,
            notes: entry.notes.to_string(),
        });
    }

    // Include locally discovered drafters/LoRAs that didn't match a curated catalog entry.
    for (asset, kind) in local
        .drafters
        .iter()
        .map(|a| (a, ExtraKind::Drafter))
        .chain(local.loras.iter().map(|a| (a, ExtraKind::Lora)))
    {
        let lp = asset.path.to_string_lossy().to_string();
        if seen_local_paths.contains(&lp) {
            continue;
        }
        if let Some(fam) = use_family_filter {
            if let Some(asset_fam) = asset
                .family
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("local"))
            {
                if !family_matches_extra(fam, asset_fam) {
                    continue;
                }
            }
        }
        seen_local_paths.insert(lp.clone());
        let fam = asset.family.clone().unwrap_or_else(|| "local".to_string());
        let gb = (asset.bytes > 0).then(|| asset.bytes as f64 / (1024.0 * 1024.0 * 1024.0));
        out.push(ExtraAddon {
            kind,
            download_id: lp.clone(),
            label: asset.name.clone(),
            repo: asset.name.clone(),
            family: fam,
            local_path: Some(lp),
            installed: true,
            from_hf: false,
            approx_gb: gb,
            downloads: None,
            likes: None,
            notes: format!("local {}", asset.format),
        });
    }

    // Append live Hugging Face community LoRAs (deduplicated against curated repos).
    for hf in hf_loras {
        if seen_repos.contains(&hf.repo.to_ascii_lowercase()) {
            continue;
        }
        seen_repos.insert(hf.repo.to_ascii_lowercase());
        out.push(hf.clone());
    }

    out
}

/// Parse JSON array returned by `GET https://huggingface.co/api/models?search=...`.
pub fn parse_hf_lora_search_json(
    json_str: &str,
    family: &str,
    local: &LocalAssets,
) -> Result<Vec<ExtraAddon>, String> {
    let val: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|e| format!("Invalid JSON from Hugging Face API: {e}"))?;
    let arr = val
        .as_array()
        .ok_or_else(|| "Unexpected Hugging Face API response (expected JSON array).".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item.get("id").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        if id.is_empty() || !id.contains('/') {
            continue;
        }
        let downloads = item.get("downloads").and_then(|v| v.as_u64());
        let likes = item.get("likes").and_then(|v| v.as_u64());
        let local_path = find_installed_path_for_extra(local, id, id, None);
        let installed = local_path.is_some();
        out.push(ExtraAddon {
            kind: ExtraKind::Lora,
            download_id: id.to_string(),
            label: id.to_string(),
            repo: id.to_string(),
            family: family.to_string(),
            local_path,
            installed,
            from_hf: true,
            approx_gb: None,
            downloads,
            likes,
            notes: "Hugging Face community LoRA".to_string(),
        });
    }
    Ok(out)
}

/// Fetch live community LoRAs from Hugging Face for the given model family.
pub fn fetch_hf_loras(family: &str, local: &LocalAssets) -> Result<Vec<ExtraAddon>, String> {
    let base = std::env::var("STRATA_HF_ENDPOINT")
        .unwrap_or_else(|_| "https://huggingface.co".to_string())
        .trim_end_matches('/')
        .to_string();
    let clean_fam = {
        let t = family.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("custom") {
            "llm"
        } else {
            t
        }
    };
    let search_q = format!("{clean_fam} lora");
    let mut parsed_url = url::Url::parse(&format!("{base}/api/models"))
        .map_err(|e| format!("Invalid HF endpoint URL: {e}"))?;
    parsed_url
        .query_pairs_mut()
        .append_pair("search", &search_q)
        .append_pair("sort", "downloads")
        .append_pair("limit", "12");
    let url_str = parsed_url.to_string();

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build();
    let resp = agent
        .get(&url_str)
        .set("Accept", "application/json")
        .set("User-Agent", &format!("strata-cli/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, r) => {
                format!("Hugging Face returned HTTP {code}: {}", r.status_text())
            }
            other => format!("Offline or HF API unreachable: {other}"),
        })?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Failed reading Hugging Face response: {e}"))?;
    parse_hf_lora_search_json(&body, clean_fam, local)
}

fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn strip_model_extension(name: &str) -> &str {
    for ext in [".gguf", ".strata", ".safetensors"] {
        if name.len() >= ext.len()
            && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
        {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

fn parse_trailing_shard(stem: &str) -> Option<(&str, u32, u32)> {
    let bytes = stem.as_bytes();
    if bytes.len() < 15 {
        return None;
    }
    let start = bytes.len() - 15;
    if bytes[start] != b'-' {
        return None;
    }
    let idx_bytes = &bytes[start + 1..start + 6];
    let of_str = &stem[start + 6..start + 10];
    let tot_bytes = &bytes[start + 10..start + 15];
    if !idx_bytes.iter().all(u8::is_ascii_digit)
        || !of_str.eq_ignore_ascii_case("-of-")
        || !tot_bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let idx = std::str::from_utf8(idx_bytes).ok()?.parse::<u32>().ok()?;
    let tot = std::str::from_utf8(tot_bytes).ok()?.parse::<u32>().ok()?;
    Some((&stem[..start], idx, tot))
}

fn is_non_primary_filename(candidate: &str) -> bool {
    let stem = strip_model_extension(candidate.trim());
    if let Some((_, idx, _)) = parse_trailing_shard(stem) {
        if idx > 1 {
            return true;
        }
    }
    let low = stem.to_ascii_lowercase();
    for tok in low.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tok.is_empty() {
            continue;
        }
        if matches!(
            tok,
            "mmproj"
                | "vision"
                | "mtp"
                | "dmtp"
                | "dspark"
                | "dflash"
                | "ngram"
                | "engram"
                | "ple"
                | "lora"
                | "adapter"
        ) {
            return true;
        }
        if tok.starts_with("mmproj")
            || tok.starts_with("trunk")
            || tok.starts_with("dspark")
            || tok.starts_with("dflash")
            || tok.starts_with("ngram")
            || tok.starts_with("engram")
            || tok.starts_with("dmtp")
        {
            return true;
        }
        if let Some(rest) = tok.strip_prefix("mtp").or_else(|| tok.strip_prefix("lora")) {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// Returns `true` for vision/mmproj/drafter/sidecar files or secondary shards (`> 1`)
/// that must not appear as standalone selectable models in the Model Tree Picker.
pub fn is_non_primary_local_model(name: &str, path: &Path) -> bool {
    if is_non_primary_filename(name) {
        return true;
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_non_primary_filename)
}

/// Strip model file extensions (`.gguf`, `.strata`, `.safetensors`, case-insensitive)
/// and trailing shard suffixes (`-00001-of-0000N`) for clean display labels.
pub fn clean_local_model_label(name: &str) -> String {
    let stem = strip_model_extension(name);
    if let Some((prefix, _, _)) = parse_trailing_shard(stem) {
        if !prefix.is_empty() {
            return prefix.to_string();
        }
    }
    stem.to_string()
}

fn find_installed_path_for_model_entry(local: &LocalAssets, entry: &CuratedEntry) -> Option<String> {
    let needle = entry.id.to_ascii_lowercase();
    let literal_file = entry
        .default_file
        .filter(|f| !f.contains('*') && !f.contains('?') && !f.contains('/'))
        .map(|f| f.to_ascii_lowercase());
    local
        .models
        .iter()
        .filter(|a| !is_non_primary_local_model(&a.name, &a.path))
        .find(|a| {
            let asset_fam = a
                .family
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("local"))
                .map(ToString::to_string)
                .or_else(|| infer_family_from_path(&a.path));
            if let Some(ref fam) = asset_fam {
                if !family_matches_extra(fam, entry.family) {
                    return false;
                }
            }
            let p = a.path.to_string_lossy().to_ascii_lowercase();
            let n = a.name.to_ascii_lowercase();
            p.contains(&needle)
                || n.contains(&needle)
                || literal_file.as_deref().is_some_and(|fname| {
                    n == fname
                        || p.ends_with(&format!("/{fname}"))
                        || p.ends_with(&format!("\\{fname}"))
                })
        })
        .map(|a| a.path.to_string_lossy().to_string())
}

/// Build the grouped tree rows for Menu 1's interactive Model Tree Picker.
/// Combines curated `Category::Models` entries and discovered local GGUF models.
pub fn build_model_picker_rows(
    catalog: &[CuratedEntry],
    local: &LocalAssets,
    collapsed: &BTreeSet<String>,
) -> Vec<ModelPickerRow> {
    use std::collections::BTreeMap;

    let mut groups: BTreeMap<String, (String, Vec<ModelPickerRow>)> = BTreeMap::new();
    let mut matched_local_paths: BTreeSet<String> = BTreeSet::new();
    let mut matched_canonical_paths: BTreeSet<PathBuf> = BTreeSet::new();

    for entry in catalog.iter().filter(|e| e.category == Category::Models) {
        if is_sidecar_addon(entry) {
            if let Some(lp) = find_installed_path_for_id(local, entry.id) {
                matched_local_paths.insert(lp.clone());
                if let Ok(canon) = fs::canonicalize(&lp) {
                    matched_canonical_paths.insert(canon);
                }
            }
            continue;
        }
        let local_path = find_installed_path_for_model_entry(local, entry);
        let installed = entry.installed || local_path.is_some();
        if let Some(ref lp) = local_path {
            matched_local_paths.insert(lp.clone());
            if let Ok(canon) = fs::canonicalize(lp) {
                matched_canonical_paths.insert(canon);
            }
        }
        let g = groups
            .entry(entry.group.clone())
            .or_insert_with(|| (entry.group_title.clone(), Vec::new()));
        g.1.push(ModelPickerRow {
            key: format!("curated:{}", entry.id),
            label: entry.id.to_string(),
            family: entry.family.to_string(),
            family_title: entry.family_title.clone(),
            is_group: false,
            depth: 1,
            size_gb: entry.approx_gb,
            installed,
            local_path,
            curated_id: Some(entry.id.to_string()),
            repo: Some(entry.repo.to_string()),
            notes: entry.notes.to_string(),
        });
    }

    for asset in &local.models {
        if is_non_primary_local_model(&asset.name, &asset.path) {
            continue;
        }
        let path_str = asset.path.to_string_lossy().to_string();
        if matched_local_paths.contains(&path_str) {
            continue;
        }
        if fs::canonicalize(&asset.path)
            .ok()
            .is_some_and(|c| matched_canonical_paths.contains(&c))
        {
            continue;
        }
        let fam_key = asset
            .family
            .clone()
            .unwrap_or_else(|| "local".to_string());
        let fam_title = if fam_key == "local" {
            "Local GGUF Models".to_string()
        } else {
            fam_key.clone()
        };
        let gb = if asset.bytes > 0 {
            Some(asset.bytes as f64 / (1024.0 * 1024.0 * 1024.0))
        } else {
            None
        };
        let g = groups
            .entry(fam_key.clone())
            .or_insert_with(|| (fam_title.clone(), Vec::new()));
        g.1.push(ModelPickerRow {
            key: format!("local:{path_str}"),
            label: clean_local_model_label(&asset.name),
            family: fam_key,
            family_title: fam_title,
            is_group: false,
            depth: 1,
            size_gb: gb,
            installed: true,
            local_path: Some(path_str),
            curated_id: None,
            repo: None,
            notes: format!("local {} file", asset.format),
        });
    }

    let mut out = Vec::new();
    for (gkey, (gtitle, children)) in groups {
        let group_key = format!("@group:{gkey}");
        let is_collapsed = collapsed.contains(&group_key);
        let installed_cnt = children.iter().filter(|c| c.installed).count();
        out.push(ModelPickerRow {
            key: group_key.clone(),
            label: format!(
                "{} {}  ({} model{}, {} installed)",
                if is_collapsed { "▸" } else { "▾" },
                gtitle,
                children.len(),
                if children.len() == 1 { "" } else { "s" },
                installed_cnt
            ),
            family: gkey,
            family_title: gtitle,
            is_group: true,
            depth: 0,
            size_gb: None,
            installed: installed_cnt > 0,
            local_path: None,
            curated_id: None,
            repo: None,
            notes: String::new(),
        });
        if !is_collapsed {
            out.extend(children);
        }
    }
    out
}

fn suggest_unique_name(base: &str, existing: &[Preset]) -> String {
    let candidate = format!("{base} Copy");
    if !existing
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(&candidate))
    {
        return candidate;
    }
    for n in 2..=99 {
        let c = format!("{base} Copy {n}");
        if !existing.iter().any(|p| p.name.eq_ignore_ascii_case(&c)) {
            return c;
        }
    }
    format!("{base}-copy")
}

pub fn monitor_url_for_config(cfg: &PresetConfig) -> String {
    let host = host_for(&cfg.access, cfg.listen.as_deref());
    let connect_host = if host == "0.0.0.0" || host == "::" || host.is_empty() {
        "127.0.0.1".to_string()
    } else if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    format!("http://{connect_host}:{}", cfg.port)
}

// ---------------------------------------------------------------------------
// Key event handling (pure state transitions for easy testing)
// ---------------------------------------------------------------------------

pub fn handle_key_event(state: &mut AppState, key: KeyEvent) -> PendingAction {
    if key.kind == KeyEventKind::Release {
        return PendingAction::None;
    }

    // Ctrl+C quits immediately unless editing a modal (closes modal first).
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        if !matches!(state.modal, AppModal::None) {
            state.modal = AppModal::None;
            return PendingAction::None;
        }
        return PendingAction::Quit;
    }

    if !matches!(state.modal, AppModal::None) {
        return handle_modal_key(state, key);
    }

    match state.screen {
        AppScreen::Home => handle_home_key(state, key),
        AppScreen::PresetEditor => handle_editor_key(state, key),
        AppScreen::Catalog => handle_catalog_key(state, key),
    }
}

fn handle_modal_key(state: &mut AppState, key: KeyEvent) -> PendingAction {
    match &mut state.modal {
        AppModal::None => PendingAction::None,
        AppModal::TextEdit {
            field_id,
            buffer,
            error,
            ..
        } => match key.code {
            KeyCode::Esc => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            KeyCode::Backspace => {
                buffer.pop();
                *error = None;
                PendingAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                buffer.push(c);
                *error = None;
                PendingAction::None
            }
            KeyCode::Enter => {
                let fid = field_id.clone();
                let val = buffer.clone();
                match state.editor_config.set_value(&fid, &val) {
                    Ok(()) => {
                        state.editor_dirty = true;
                        let disp = state.editor_config.get_display(&fid);
                        state.modal = AppModal::None;
                        state.set_status(format!("Updated {fid} → {disp}"), C_ACCENT);
                    }
                    Err(msg) => {
                        *error = Some(msg);
                    }
                }
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::AddExtraFlag { buffer, error } => match key.code {
            KeyCode::Esc => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            KeyCode::Backspace => {
                buffer.pop();
                *error = None;
                PendingAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                buffer.push(c);
                *error = None;
                PendingAction::None
            }
            KeyCode::Enter => {
                let raw = buffer.trim().to_string();
                if raw.is_empty() {
                    state.modal = AppModal::None;
                    return PendingAction::None;
                }
                match split_setting(&raw) {
                    Ok((k, v)) => {
                        let low = v.to_ascii_lowercase();
                        if matches!(low.as_str(), "off" | "unset" | "none") {
                            state.editor_config.extra.remove(&k);
                            state.set_status(format!("Removed override {k}"), C_AMBER);
                        } else {
                            let shown = if v.is_empty() {
                                "on".to_string()
                            } else {
                                v.clone()
                            };
                            state.editor_config.extra.insert(k.clone(), v);
                            state.set_status(format!("Set extra {k} = {shown}"), C_ACCENT);
                        }
                        state.editor_dirty = true;
                        state.modal = AppModal::None;
                    }
                    Err(msg) => {
                        *error = Some(msg);
                    }
                }
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::EditExtraFlag { flag, buffer, .. } => match key.code {
            KeyCode::Esc => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            KeyCode::Backspace => {
                buffer.pop();
                PendingAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                buffer.push(c);
                PendingAction::None
            }
            KeyCode::Enter => {
                let flag_name = flag.clone();
                let val = buffer.trim().to_string();
                let low = val.to_ascii_lowercase();
                if val.is_empty() || matches!(low.as_str(), "off" | "unset" | "none") {
                    if state.editor_config.extra.remove(&flag_name).is_some() {
                        state.editor_dirty = true;
                        state.set_status(format!("Removed override {flag_name}"), C_AMBER);
                    } else {
                        state.set_status(format!("{flag_name} is not set."), C_MUTED);
                    }
                } else {
                    state
                        .editor_config
                        .extra
                        .insert(flag_name.clone(), val.clone());
                    state.editor_dirty = true;
                    state.set_status(format!("Set extra {flag_name} = {val}"), C_ACCENT);
                }
                state.modal = AppModal::None;
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::FilterFlags { buffer } => match key.code {
            KeyCode::Esc => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            KeyCode::Backspace => {
                buffer.pop();
                PendingAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                buffer.push(c);
                PendingAction::None
            }
            KeyCode::Enter => {
                let q = buffer.trim().to_string();
                state.adv_filter = q.clone();
                state.clamp_advanced_flag_selected();
                state.modal = AppModal::None;
                if q.is_empty() {
                    state.set_status("Cleared Advanced flag filter.", C_MUTED);
                } else {
                    state.set_status(format!("Filtering Advanced flags by '{q}'."), C_CYAN);
                }
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::ModelPicker {
            selected,
            collapsed,
        } => {
            let rows = build_model_picker_rows(&state.catalog, &state.local, collapsed);
            let len = rows.len();
            if len > 0 && *selected >= len {
                *selected = len - 1;
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                    state.modal = AppModal::None;
                    state.set_status("Closed Model Tree Picker.", C_MUTED);
                    PendingAction::None
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if len > 0 {
                        *selected = if *selected == 0 { len - 1 } else { *selected - 1 };
                    }
                    PendingAction::None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if len > 0 {
                        *selected = (*selected + 1) % len;
                    }
                    PendingAction::None
                }
                KeyCode::PageUp => {
                    *selected = selected.saturating_sub(8);
                    PendingAction::None
                }
                KeyCode::PageDown => {
                    if len > 0 {
                        *selected = (*selected + 8).min(len - 1);
                    }
                    PendingAction::None
                }
                KeyCode::Home => {
                    *selected = 0;
                    PendingAction::None
                }
                KeyCode::End => {
                    if len > 0 {
                        *selected = len - 1;
                    }
                    PendingAction::None
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    if let Some(row) = rows.get(*selected) {
                        if row.is_group {
                            collapsed.insert(row.key.clone());
                        } else {
                            let parent_key = format!("@group:{}", row.family);
                            if let Some(pidx) = rows.iter().position(|r| r.key == parent_key) {
                                *selected = pidx;
                            }
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(row) = rows.get(*selected) {
                        if row.is_group {
                            collapsed.remove(&row.key);
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Char('o') | KeyCode::Char('O') => {
                    let current = state.editor_config.get_raw("model_path");
                    state.modal = AppModal::TextEdit {
                        field_id: "model_path".to_string(),
                        label: "Model file / folder".to_string(),
                        help: "Local .gguf or .strata file (or folder) to run directly.".to_string(),
                        buffer: current,
                        secret: false,
                        error: None,
                    };
                    PendingAction::None
                }
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    if let Some(row) = rows.get(*selected).cloned() {
                        if row.is_group {
                            state.set_status("Select a model entry (not a family header) to download.", C_MUTED);
                            return PendingAction::None;
                        }
                        if row.installed {
                            apply_model_picker_selection(state, &row);
                            return PendingAction::None;
                        }
                        if let (Some(id), Some(repo)) = (row.curated_id, row.repo) {
                            state.modal = AppModal::None;
                            return PendingAction::DownloadAndSelect {
                                id,
                                repo,
                                family: row.family,
                            };
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Char('x') | KeyCode::Char('X') | KeyCode::Delete => {
                    if let Some(row) = rows.get(*selected).cloned() {
                        if row.is_group {
                            state.set_status("Select an installed model (not a family header) to delete.", C_MUTED);
                            return PendingAction::None;
                        }
                        if let Some(lp) = row.local_path.filter(|_| row.installed) {
                            let target = PathBuf::from(&lp);
                            state.modal = open_confirm_delete_model(
                                target,
                                &row.label,
                                Some((*selected, collapsed.clone())),
                            );
                        } else {
                            state.set_status("Only locally installed models can be deleted.", C_AMBER);
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Enter => {
                    if let Some(row) = rows.get(*selected).cloned() {
                        if row.is_group {
                            if collapsed.contains(&row.key) {
                                collapsed.remove(&row.key);
                            } else {
                                collapsed.insert(row.key);
                            }
                        } else {
                            apply_model_picker_selection(state, &row);
                        }
                    }
                    PendingAction::None
                }
                _ => PendingAction::None,
            }
        }
        AppModal::PresetName {
            mode,
            buffer,
            error,
        } => match key.code {
            KeyCode::Esc => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            KeyCode::Backspace => {
                buffer.pop();
                *error = None;
                PendingAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                buffer.push(c);
                *error = None;
                PendingAction::None
            }
            KeyCode::Enter => {
                let new_name = buffer.trim().to_string();
                let mode_owned = mode.clone();
                if new_name.is_empty() {
                    *error = Some("A preset needs a name.".to_string());
                    return PendingAction::None;
                }
                match mode_owned {
                    NameModalMode::New => {
                        state.open_editor_for_new(new_name);
                    }
                    NameModalMode::Rename { old_name } => {
                        let _ = error;
                        state.ensure_store_copy_for_mutation();
                        let res = state.store.rename(&old_name, &new_name).and_then(|updated| {
                            state.store.save().map(|()| updated)
                        });
                        match res {
                            Ok(updated) => {
                                state.modal = AppModal::None;
                                state.sync_presets_from_store(Some(&updated.name));
                                state.set_status(
                                    format!("Renamed '{old_name}' → '{}'.", updated.name),
                                    C_ACCENT,
                                );
                            }
                            Err(e) => {
                                if let AppModal::PresetName { error: ref mut err, .. } = state.modal {
                                    *err = Some(e.to_string());
                                }
                            }
                        }
                    }
                    NameModalMode::Duplicate { source_name } => {
                        let _ = error;
                        state.ensure_store_copy_for_mutation();
                        let res = state.store.duplicate(&source_name, &new_name).and_then(|copy| {
                            state.store.save().map(|()| copy)
                        });
                        match res {
                            Ok(copy) => {
                                state.modal = AppModal::None;
                                state.sync_presets_from_store(Some(&copy.name));
                                state.set_status(
                                    format!("Duplicated '{source_name}' → '{}'.", copy.name),
                                    C_ACCENT,
                                );
                            }
                            Err(e) => {
                                if let AppModal::PresetName { error: ref mut err, .. } = state.modal {
                                    *err = Some(e.to_string());
                                }
                            }
                        }
                    }
                }
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::FileBrowser(fb) => {
            let len = fb.entries.len();
            if len > 0 && fb.selected >= len {
                fb.selected = len - 1;
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                    state.modal = AppModal::None;
                    state.set_status("File Manager cancelled.", C_MUTED);
                    PendingAction::None
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if len > 0 {
                        fb.selected = if fb.selected == 0 { len - 1 } else { fb.selected - 1 };
                    }
                    PendingAction::None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if len > 0 {
                        fb.selected = (fb.selected + 1) % len;
                    }
                    PendingAction::None
                }
                KeyCode::PageUp => {
                    fb.selected = fb.selected.saturating_sub(8);
                    PendingAction::None
                }
                KeyCode::PageDown => {
                    if len > 0 {
                        fb.selected = (fb.selected + 8).min(len - 1);
                    }
                    PendingAction::None
                }
                KeyCode::Home => {
                    fb.selected = 0;
                    PendingAction::None
                }
                KeyCode::End => {
                    if len > 0 {
                        fb.selected = len - 1;
                    }
                    PendingAction::None
                }
                KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => {
                    fb.go_up();
                    PendingAction::None
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(entry) = fb.entries.get(fb.selected).cloned() {
                        if entry.is_dir {
                            fb.enter_dir(entry.path);
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Char('s') | KeyCode::Char('S') => {
                    let field_id = fb.field_id.clone();
                    let label = fb.label.clone();
                    let chosen_dir = fb.current_dir.clone();
                    let val = chosen_dir.to_string_lossy().to_string();
                    if let Err(err) = state.editor_config.set_value(&field_id, &val) {
                        fb.error = Some(err);
                        return PendingAction::None;
                    }
                    if field_id == "model_path" {
                        if let Some(fam) = infer_family_from_path(&chosen_dir) {
                            state.editor_config.family = Some(fam);
                        }
                    }
                    state.editor_dirty = true;
                    state.modal = AppModal::None;
                    state.set_status(format!("{label} → {val}"), C_ACCENT);
                    PendingAction::None
                }
                KeyCode::Char('e') | KeyCode::Char('E') | KeyCode::Char('o') | KeyCode::Char('O') => {
                    let field_id = fb.field_id.clone();
                    let label = fb.label.clone();
                    let help = fb.help.clone();
                    let raw = state.editor_config.get_raw(&field_id);
                    let buffer = if raw.trim().is_empty() {
                        fb.current_dir.to_string_lossy().to_string()
                    } else {
                        raw
                    };
                    state.modal = AppModal::TextEdit {
                        field_id,
                        label,
                        help,
                        buffer,
                        secret: false,
                        error: None,
                    };
                    PendingAction::None
                }
                KeyCode::Enter => {
                    if let Some(entry) = fb.entries.get(fb.selected).cloned() {
                        if entry.is_dir {
                            fb.enter_dir(entry.path);
                        } else {
                            let field_id = fb.field_id.clone();
                            let label = fb.label.clone();
                            let chosen = entry.path;
                            let val = chosen.to_string_lossy().to_string();
                            if let Err(err) = state.editor_config.set_value(&field_id, &val) {
                                fb.error = Some(err);
                                return PendingAction::None;
                            }
                            if field_id == "model_path" {
                                if let Some(fam) = infer_family_from_path(&chosen) {
                                    state.editor_config.family = Some(fam);
                                }
                            }
                            state.editor_dirty = true;
                            state.modal = AppModal::None;
                            state.set_status(format!("{label} → {val}"), C_ACCENT);
                        }
                    }
                    PendingAction::None
                }
                _ => PendingAction::None,
            }
        }
        AppModal::ConfirmDeleteModel {
            label,
            target_path,
            shards,
            size_bytes,
            is_symlink,
            symlink_target,
            return_to_picker,
        } => {
            let clear_and_finish = |state: &mut AppState,
                                    deleted_set: &BTreeSet<String>,
                                    target: &Path,
                                    back_picker: Option<(usize, BTreeSet<String>)>,
                                    msg: String,
                                    color: Color| {
                let target_str = target.to_string_lossy().to_string();
                let clear_if_deleted = |slot: &mut Option<String>, dirty: &mut bool| {
                    if let Some(ref cur) = slot {
                        if deleted_set.contains(cur) || cur == &target_str {
                            *slot = None;
                            *dirty = true;
                        }
                    }
                };
                clear_if_deleted(&mut state.editor_config.model_path, &mut state.editor_dirty);
                clear_if_deleted(&mut state.editor_config.draft_model, &mut state.editor_dirty);
                clear_if_deleted(&mut state.editor_config.vision_mmproj, &mut state.editor_dirty);
                clear_if_deleted(&mut state.editor_config.lora, &mut state.editor_dirty);

                state.refresh_local_inventory();
                if let Some((sel, collapsed)) = back_picker {
                    let rows_len =
                        build_model_picker_rows(&state.catalog, &state.local, &collapsed).len();
                    let clamped = if rows_len == 0 {
                        0
                    } else {
                        sel.min(rows_len - 1)
                    };
                    state.modal = AppModal::ModelPicker {
                        selected: clamped,
                        collapsed,
                    };
                } else {
                    state.modal = AppModal::None;
                }
                state.set_status(msg, color);
            };
            let restore_after_error =
                |state: &mut AppState,
                 back_picker: Option<(usize, BTreeSet<String>)>,
                 msg: String| {
                    if let Some((selected, collapsed)) = back_picker {
                        state.modal = AppModal::ModelPicker { selected, collapsed };
                    } else {
                        state.modal = AppModal::None;
                    }
                    state.set_status(msg, C_RED);
                };

            match key.code {
                KeyCode::Char('s') | KeyCode::Char('S') if *is_symlink => {
                    let lbl = label.clone();
                    let target = target_path.clone();
                    let back_picker = return_to_picker.clone();
                    match downloads::delete_symlink_only(&target) {
                        Ok(()) => {
                            let mut deleted_set = BTreeSet::new();
                            deleted_set.insert(target.to_string_lossy().to_string());
                            clear_and_finish(
                                state,
                                &deleted_set,
                                &target,
                                back_picker,
                                format!("Removed symlink '{lbl}' (target kept)."),
                                C_AMBER,
                            );
                        }
                        Err(e) => {
                            restore_after_error(
                                state,
                                back_picker,
                                format!("Remove symlink failed: {e}"),
                            );
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Char('a') | KeyCode::Char('A') if *is_symlink => {
                    let lbl = label.clone();
                    let target = target_path.clone();
                    let raw_link_target = symlink_target.clone();
                    let back_picker = return_to_picker.clone();
                    let resolved_target = fs::canonicalize(&target).ok().or_else(|| {
                        raw_link_target
                            .as_deref()
                            .map(|t| resolve_symlink_target(&target, t))
                    });

                    let mut deleted_set = BTreeSet::new();
                    deleted_set.insert(target.to_string_lossy().to_string());
                    let mut freed = 0u64;
                    let mut err_msg: Option<String> = None;

                    if let Some(ref real_target) = resolved_target {
                        if real_target.exists() || downloads::is_symlink_path(real_target) {
                            match downloads::delete_local_model_path(real_target) {
                                Ok((deleted, bytes)) => {
                                    freed = bytes;
                                    for p in deleted {
                                        deleted_set.insert(p.to_string_lossy().to_string());
                                    }
                                    deleted_set.insert(real_target.to_string_lossy().to_string());
                                }
                                Err(e) => err_msg = Some(e),
                            }
                        }
                    }
                    if err_msg.is_none() {
                        if let Err(e) = downloads::delete_symlink_only(&target) {
                            err_msg = Some(e);
                        }
                    }

                    if let Some(e) = err_msg {
                        restore_after_error(state, back_picker, format!("Delete failed: {e}"));
                    } else {
                        clear_and_finish(
                            state,
                            &deleted_set,
                            &target,
                            back_picker,
                            format!("Deleted symlink '{lbl}' and target (freed {}).", format_size(freed)),
                            C_AMBER,
                        );
                    }
                    PendingAction::None
                }
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter if !*is_symlink => {
                    let lbl = label.clone();
                    let target = target_path.clone();
                    let expected_shards = shards.clone();
                    let _expected_bytes = *size_bytes;
                    let back_picker = return_to_picker.clone();
                    match downloads::delete_local_model_path(&target) {
                        Ok((deleted, freed)) => {
                            let deleted_set: BTreeSet<String> = deleted
                                .iter()
                                .chain(expected_shards.iter())
                                .map(|p| p.to_string_lossy().to_string())
                                .collect();
                            let msg = if deleted.len() > 1 {
                                format!(
                                    "Deleted '{lbl}' ({} shards, freed {}).",
                                    deleted.len(),
                                    format_size(freed)
                                )
                            } else {
                                format!("Deleted '{lbl}' (freed {}).", format_size(freed))
                            };
                            clear_and_finish(state, &deleted_set, &target, back_picker, msg, C_AMBER);
                        }
                        Err(e) => {
                            restore_after_error(state, back_picker, format!("Delete failed: {e}"));
                        }
                    }
                    PendingAction::None
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    let back_picker = return_to_picker.clone();
                    if let Some((selected, collapsed)) = back_picker {
                        state.modal = AppModal::ModelPicker { selected, collapsed };
                    } else {
                        state.modal = AppModal::None;
                    }
                    state.set_status("Delete cancelled.", C_MUTED);
                    PendingAction::None
                }
                _ => PendingAction::None,
            }
        }
        AppModal::ConfirmDelete { name } => match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                let target = name.clone();
                state.modal = AppModal::None;
                if state.has_ephemeral_default {
                    state.presets.clear();
                    state.has_ephemeral_default = false;
                    state.home_selected = 0;
                    state.set_status(format!("Cleared auto preset '{target}'."), C_MUTED);
                    return PendingAction::None;
                }
                match state.store.delete(&target) {
                    Ok(_) => {
                        if let Err(e) = state.store.save() {
                            state.set_status(format!("Delete save error: {e}"), C_RED);
                        } else {
                            state.sync_presets_from_store(None);
                            state.set_status(format!("Deleted preset '{target}'."), C_AMBER);
                        }
                    }
                    Err(e) => {
                        state.set_status(e.to_string(), C_RED);
                    }
                }
                PendingAction::None
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                state.modal = AppModal::None;
                state.set_status("Delete cancelled.", C_MUTED);
                PendingAction::None
            }
            _ => PendingAction::None,
        },
        AppModal::TestResult { .. } => match key.code {
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Char('t') | KeyCode::Char('T') => {
                state.modal = AppModal::None;
                PendingAction::None
            }
            _ => PendingAction::None,
        },
    }
}

fn handle_home_key(state: &mut AppState, key: KeyEvent) -> PendingAction {
    match key.code {
        KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => PendingAction::Quit,
        KeyCode::Up | KeyCode::Char('k') => {
            if !state.presets.is_empty() {
                state.home_selected = if state.home_selected == 0 {
                    state.presets.len() - 1
                } else {
                    state.home_selected - 1
                };
            }
            PendingAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if !state.presets.is_empty() {
                state.home_selected = (state.home_selected + 1) % state.presets.len();
            }
            PendingAction::None
        }
        KeyCode::PageUp => {
            state.home_selected = state.home_selected.saturating_sub(5);
            PendingAction::None
        }
        KeyCode::PageDown => {
            if !state.presets.is_empty() {
                state.home_selected = (state.home_selected + 5).min(state.presets.len() - 1);
            }
            PendingAction::None
        }
        KeyCode::Home => {
            state.home_selected = 0;
            PendingAction::None
        }
        KeyCode::End => {
            if !state.presets.is_empty() {
                state.home_selected = state.presets.len() - 1;
            }
            PendingAction::None
        }
        KeyCode::Enter => {
            if let Some(preset) = state.selected_preset().cloned() {
                if !state.has_ephemeral_default {
                    let _ = state.store.touch_used(&preset.name);
                    let _ = state.store.save();
                } else {
                    state.persist_if_ephemeral(&preset);
                    let _ = state.store.touch_used(&preset.name);
                    let _ = state.store.save();
                }
                PendingAction::LaunchPreset(preset)
            } else {
                state.set_status(
                    "No preset or local GGUF model found — press 'c' to download or 'n' to create one.",
                    C_AMBER,
                );
                PendingAction::None
            }
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            let suggested = if state.presets.is_empty() {
                "Default".to_string()
            } else {
                format!("Preset {}", state.presets.len() + 1)
            };
            state.modal = AppModal::PresetName {
                mode: NameModalMode::New,
                buffer: suggested,
                error: None,
            };
            PendingAction::None
        }
        KeyCode::Char('e') | KeyCode::Char('E') => {
            if let Some(preset) = state.selected_preset().cloned() {
                state.open_editor_for_existing(&preset);
            } else {
                state.set_status("Create a preset first with 'n'.", C_AMBER);
            }
            PendingAction::None
        }
        KeyCode::Char('u') | KeyCode::Char('U') => {
            if let Some(preset) = state.selected_preset().cloned() {
                let suggested = suggest_unique_name(&preset.name, &state.presets);
                state.modal = AppModal::PresetName {
                    mode: NameModalMode::Duplicate {
                        source_name: preset.name,
                    },
                    buffer: suggested,
                    error: None,
                };
            }
            PendingAction::None
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            if let Some(preset) = state.selected_preset().cloned() {
                state.modal = AppModal::PresetName {
                    mode: NameModalMode::Rename {
                        old_name: preset.name.clone(),
                    },
                    buffer: preset.name,
                    error: None,
                };
            }
            PendingAction::None
        }
        KeyCode::Char('d') | KeyCode::Char('D') | KeyCode::Delete => {
            if let Some(preset) = state.selected_preset().cloned() {
                state.modal = AppModal::ConfirmDelete { name: preset.name };
            }
            PendingAction::None
        }
        KeyCode::Char('c') | KeyCode::Char('C') => {
            state.screen = AppScreen::Catalog;
            state.set_status(
                "Catalog & Downloads — a/m/d/l/i filter tabs, Enter downloads, Esc returns Home",
                C_CYAN,
            );
            PendingAction::None
        }
        KeyCode::Char('m') | KeyCode::Char('M') => {
            let (url, api_key) = if let Some(p) = state.selected_preset() {
                let key = if p.config.no_key {
                    None
                } else {
                    p.config.api_key.clone()
                };
                (monitor_url_for_config(&p.config), key)
            } else {
                ("http://127.0.0.1:8080".to_string(), None)
            };
            PendingAction::AttachMonitor { url, api_key }
        }
        KeyCode::Char('t') => {
            if let Some(preset) = state.selected_preset().cloned() {
                PendingAction::TestPreset {
                    name: preset.name,
                    config: preset.config,
                }
            } else {
                state.set_status("Select or create a preset before running a pre-launch test.", C_AMBER);
                PendingAction::None
            }
        }
        KeyCode::Char('B') => {
            if let Some(preset) = state.selected_preset().cloned() {
                let model_path = preset
                    .config
                    .model_path
                    .clone()
                    .or_else(|| preset.config.model.clone())
                    .filter(|s| !s.trim().is_empty());
                if let Some(path) = model_path {
                    PendingAction::RunBench {
                        model_path: path,
                        preset_name: preset.name,
                        ctx: preset.config.context,
                        draft_model: preset.config.draft_model,
                        gpu_usage_limit: preset.config.gpu_usage_limit,
                    }
                } else {
                    state.set_status("Selected preset has no model path to benchmark.", C_AMBER);
                    PendingAction::None
                }
            } else {
                state.set_status("Select or create a preset before running benchmark.", C_AMBER);
                PendingAction::None
            }
        }
        KeyCode::Char('T') => {
            if let Some(preset) = state.selected_preset().cloned() {
                let model_path = preset
                    .config
                    .model_path
                    .clone()
                    .or_else(|| preset.config.model.clone())
                    .filter(|s| !s.trim().is_empty());
                if let Some(path) = model_path {
                    let mode = match preset.config.tune.as_str() {
                        "thorough" => "thorough",
                        _ => "quick",
                    }
                    .to_string();
                    let drafting_off = preset
                        .config
                        .drafting
                        .as_deref()
                        .is_some_and(|d| d.eq_ignore_ascii_case("off"));
                    let draft_model = if drafting_off {
                        None
                    } else {
                        preset
                            .config
                            .draft_model
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                    };
                    PendingAction::RunTune {
                        model_path: path,
                        preset_name: preset.name,
                        mode,
                        draft_model,
                        vram_reserve_mib: preset.config.vram_reserve_mib,
                    }
                } else {
                    state.set_status("Selected preset has no model path to auto-tune.", C_AMBER);
                    PendingAction::None
                }
            } else {
                state.set_status("Select or create a preset before running auto-tune.", C_AMBER);
                PendingAction::None
            }
        }
        KeyCode::Char('p') | KeyCode::Char('P') => {
            state.theme = state.theme.next();
            save_tui_theme(state.theme);
            let accent = state.theme.palette().accent;
            let tname = state.theme.name();
            state.set_status(format!("Theme switched to {tname}."), accent);
            PendingAction::None
        }
        _ => PendingAction::None,
    }
}

fn apply_model_picker_selection(state: &mut AppState, row: &ModelPickerRow) {
    let prev_family = state.editor_config.family.clone();
    let prev_model = state.editor_config.model.clone();
    if !row.family.is_empty() && row.family != "local" {
        state.editor_config.family = Some(row.family.clone());
    }
    let selected_id = if let Some(ref cid) = row.curated_id {
        cid.clone()
    } else {
        clean_local_model_label(&row.label)
    };
    let family_changed = state.editor_config.family != prev_family;
    let model_changed = prev_model.as_deref() != Some(selected_id.as_str());
    if family_changed || model_changed {
        if family_changed {
            state.hf_loras.clear();
            state.hf_loras_family = None;
            state.hf_loras_error = None;
            state.extras_selected = 0;
        }
        state.editor_config.draft_model = None;
        state.editor_config.drafting = None;
        state.editor_config.vision_mmproj = None;
        state.editor_config.vision = None;
        state.editor_config.lora = None;
        state.editor_config.extra.remove("--ple-gguf");
        state.editor_config.extra.remove("--engram");
        state.editor_config.extra.remove("--sidecar");
    }
    state.editor_config.model = Some(selected_id.clone());
    state.editor_config.model_path = row.local_path.clone();

    let active_fam = state
        .editor_config
        .family
        .clone()
        .or_else(|| active_family_for_extras(&state.editor_config));
    let auto_ticked = if let Some(ref fam) = active_fam {
        apply_default_addons_for_model(
            &mut state.editor_config,
            &state.catalog,
            &state.local,
            fam,
            Some(&selected_id),
        )
    } else {
        0
    };

    state.editor_dirty = true;
    state.modal = AppModal::None;
    let addon_note = if auto_ticked > 0 {
        format!(" · {auto_ticked} default add-on(s) ticked in Extras")
    } else {
        String::new()
    };
    if row.installed || row.local_path.is_some() {
        state.set_status(
            format!("Selected model '{}'{addon_note}.", row.label),
            C_ACCENT,
        );
    } else {
        state.set_status(
            format!("Selected {selected_id} (will download on launch){addon_note}"),
            C_AMBER,
        );
    }
}

fn handle_editor_key(state: &mut AppState, key: KeyEvent) -> PendingAction {
    // Ctrl+S saves without leaving the editor.
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
        if let Err(err) = state.save_editor_preset() {
            state.set_status(format!("Save failed: {err}"), C_RED);
        }
        return PendingAction::None;
    }

    // Menu 5 (Extras): fetch HF LoRAs, toggle checklist focus, download add-ons.
    if state.editor_menu_idx == 4 {
        match key.code {
            KeyCode::Char('f') | KeyCode::Char('F') => {
                let family = active_family_for_extras(&state.editor_config)
                    .unwrap_or_else(|| "llm".to_string());
                return PendingAction::FetchHfLoras { family };
            }
            KeyCode::Char('c') | KeyCode::Char('C') => {
                let extras = state.extras_addons();
                if state.editor_focus == EditorFocus::Extras {
                    state.editor_focus = EditorFocus::Fields;
                } else if !extras.is_empty() {
                    state.editor_focus = EditorFocus::Extras;
                    if state.extras_selected >= extras.len() {
                        state.extras_selected = extras.len() - 1;
                    }
                    state.set_status(
                        "Extras Checklist — Space/Enter toggle [✓], d download selected, D download all ticked, f HF LoRAs",
                        C_CYAN,
                    );
                } else {
                    state.set_status(
                        "No add-ons in checklist yet — press 'f' to fetch community LoRAs from Hugging Face.",
                        C_AMBER,
                    );
                }
                return PendingAction::None;
            }
            KeyCode::Char('D') => {
                let extras = state.extras_addons();
                let pending: Vec<ExtraAddon> = extras
                    .into_iter()
                    .filter(|a| !a.installed && is_extra_ticked(&state.editor_config, a))
                    .collect();
                if pending.is_empty() {
                    state.set_status(
                        "No ticked non-installed add-ons to download (Space ticks an add-on).",
                        C_MUTED,
                    );
                    return PendingAction::None;
                }
                return PendingAction::DownloadTickedExtras(pending);
            }
            KeyCode::Char('d') if state.editor_focus == EditorFocus::Extras => {
                let extras = state.extras_addons();
                if let Some(addon) = extras.get(state.extras_selected).cloned() {
                    if addon.installed {
                        state.set_status(
                            format!("'{}' is already installed locally.", addon.label),
                            C_ACCENT,
                        );
                        return PendingAction::None;
                    }
                    return PendingAction::DownloadExtra(addon);
                }
                return PendingAction::None;
            }
            _ => {}
        }

        if state.editor_focus == EditorFocus::Extras {
            let extras = state.extras_addons();
            let len = extras.len();
            if len > 0 && state.extras_selected >= len {
                state.extras_selected = len - 1;
            }
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if state.extras_selected == 0 {
                        state.editor_focus = EditorFocus::Fields;
                        let flen = state.active_section().fields.len();
                        if flen > 0 {
                            state.editor_field_idx = flen - 1;
                        }
                    } else {
                        state.extras_selected -= 1;
                    }
                    return PendingAction::None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if len > 0 {
                        state.extras_selected = (state.extras_selected + 1) % len;
                    }
                    return PendingAction::None;
                }
                KeyCode::PageUp => {
                    state.extras_selected = state.extras_selected.saturating_sub(5);
                    return PendingAction::None;
                }
                KeyCode::PageDown => {
                    if len > 0 {
                        state.extras_selected = (state.extras_selected + 5).min(len - 1);
                    }
                    return PendingAction::None;
                }
                KeyCode::Home => {
                    state.extras_selected = 0;
                    return PendingAction::None;
                }
                KeyCode::End => {
                    if len > 0 {
                        state.extras_selected = len - 1;
                    }
                    return PendingAction::None;
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    state.editor_focus = EditorFocus::Sidebar;
                    return PendingAction::None;
                }
                KeyCode::Char(' ') | KeyCode::Enter => {
                    if let Some(addon) = extras.get(state.extras_selected) {
                        let ticked = toggle_extra_addon(&mut state.editor_config, addon);
                        state.editor_dirty = true;
                        let action = if ticked { "Enabled" } else { "Disabled" };
                        let ref_note = if ticked && !addon.installed {
                            format!(" (hf:{} — press 'd' to download)", addon.repo)
                        } else {
                            String::new()
                        };
                        state.set_status(
                            format!("{action} {} '{}'{ref_note}", addon.kind.label(), addon.label),
                            if ticked { C_ACCENT } else { C_AMBER },
                        );
                    }
                    return PendingAction::None;
                }
                _ => {}
            }
        }
    }

    // Menu 8 (Advanced) extra hotkeys mirroring Strata's AdvancedScreen.
    if state.editor_menu_idx == 7 {
        match key.code {
            KeyCode::Char('a') | KeyCode::Char('A') => {
                state.modal = AppModal::AddExtraFlag {
                    buffer: String::new(),
                    error: None,
                };
                return PendingAction::None;
            }
            KeyCode::Char('x') | KeyCode::Char('X') => {
                state.adv_only_experimental = !state.adv_only_experimental;
                state.clamp_advanced_flag_selected();
                state.set_status(
                    if state.adv_only_experimental {
                        "Showing experimental flags only."
                    } else {
                        "Showing all known flags."
                    },
                    C_CYAN,
                );
                return PendingAction::None;
            }
            KeyCode::Char('/') => {
                state.modal = AppModal::FilterFlags {
                    buffer: state.adv_filter.clone(),
                };
                return PendingAction::None;
            }
            _ => {}
        }

        if state.editor_focus == EditorFocus::AdvancedFlags {
            let flags = state.filtered_known_flags();
            let len = flags.len();
            if len > 0 && state.advanced_flag_selected >= len {
                state.advanced_flag_selected = len - 1;
            }
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    if len == 0 || state.advanced_flag_selected == 0 {
                        state.editor_focus = EditorFocus::Fields;
                        let flen = state.active_section().fields.len();
                        if flen > 0 {
                            state.editor_field_idx = flen - 1;
                        }
                    } else {
                        state.advanced_flag_selected -= 1;
                    }
                    return PendingAction::None;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if len > 0 {
                        state.advanced_flag_selected = (state.advanced_flag_selected + 1) % len;
                    }
                    return PendingAction::None;
                }
                KeyCode::PageUp => {
                    state.advanced_flag_selected = state.advanced_flag_selected.saturating_sub(5);
                    return PendingAction::None;
                }
                KeyCode::PageDown => {
                    if len > 0 {
                        state.advanced_flag_selected =
                            (state.advanced_flag_selected + 5).min(len - 1);
                    }
                    return PendingAction::None;
                }
                KeyCode::Home => {
                    state.advanced_flag_selected = 0;
                    return PendingAction::None;
                }
                KeyCode::End => {
                    if len > 0 {
                        state.advanced_flag_selected = len - 1;
                    }
                    return PendingAction::None;
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    state.editor_focus = EditorFocus::Sidebar;
                    return PendingAction::None;
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    return PendingAction::None;
                }
                KeyCode::Backspace | KeyCode::Delete => {
                    if let Some(&(name, _, _)) = flags.get(state.advanced_flag_selected) {
                        if state.editor_config.extra.remove(name).is_some() {
                            state.editor_dirty = true;
                            state.set_status(format!("Cleared {name}"), C_AMBER);
                        } else {
                            state.set_status(format!("{name} is not set."), C_MUTED);
                        }
                    }
                    return PendingAction::None;
                }
                KeyCode::Enter => {
                    if let Some(&(name, desc, _)) = flags.get(state.advanced_flag_selected) {
                        let current = state
                            .editor_config
                            .extra
                            .get(name)
                            .cloned()
                            .unwrap_or_default();
                        state.modal = AppModal::EditExtraFlag {
                            flag: name.to_string(),
                            help: desc.to_string(),
                            buffer: current,
                        };
                    }
                    return PendingAction::None;
                }
                _ => {}
            }
        }
    }

    // Menu 7 (Tuning) hotkeys: `B` speed test (bench), `T` auto-tune (tune run).
    if state.editor_menu_idx == 6 {
        match key.code {
            KeyCode::Char('B') => {
                let model_path = state
                    .editor_config
                    .model_path
                    .clone()
                    .or_else(|| state.editor_config.model.clone())
                    .filter(|s| !s.trim().is_empty());
                if let Some(path) = model_path {
                    return PendingAction::RunBench {
                        model_path: path,
                        preset_name: state.editor_preset_name.clone(),
                        ctx: state.editor_config.context,
                        draft_model: state.editor_config.draft_model.clone(),
                        gpu_usage_limit: state.editor_config.gpu_usage_limit,
                    };
                }
                state.set_status("Preset has no model path to benchmark.", C_AMBER);
                return PendingAction::None;
            }
            KeyCode::Char('T') => {
                let model_path = state
                    .editor_config
                    .model_path
                    .clone()
                    .or_else(|| state.editor_config.model.clone())
                    .filter(|s| !s.trim().is_empty());
                if let Some(path) = model_path {
                    let mode = match state.editor_config.tune.as_str() {
                        "thorough" => "thorough",
                        _ => "quick",
                    }
                    .to_string();
                    let drafting_off = state
                        .editor_config
                        .drafting
                        .as_deref()
                        .is_some_and(|d| d.eq_ignore_ascii_case("off"));
                    let draft_model = if drafting_off {
                        None
                    } else {
                        state
                            .editor_config
                            .draft_model
                            .clone()
                            .filter(|s| !s.trim().is_empty())
                    };
                    return PendingAction::RunTune {
                        model_path: path,
                        preset_name: state.editor_preset_name.clone(),
                        mode,
                        draft_model,
                        vram_reserve_mib: state.editor_config.vram_reserve_mib,
                    };
                }
                state.set_status("Preset has no model path to auto-tune.", C_AMBER);
                return PendingAction::None;
            }
            _ => {}
        }
    }

    // Menu 9 (Access) API key hotkeys (`g` generate, `t` toggle on/off).
    if state.editor_menu_idx == 8 {
        match key.code {
            KeyCode::Char('g') | KeyCode::Char('G') => {
                state.editor_config.api_key = Some(generate_api_key());
                state.editor_config.no_key = false;
                state.editor_dirty = true;
                state.set_status(
                    format!(
                        "Generated new API key: {}",
                        mask_key(state.editor_config.api_key.as_deref())
                    ),
                    C_ACCENT,
                );
                return PendingAction::None;
            }
            KeyCode::Char('t') | KeyCode::Char('T') => {
                if state.editor_config.api_key.is_some() {
                    state.editor_config.api_key = None;
                    state.editor_config.no_key = state.editor_config.access != "local";
                    state.editor_dirty = true;
                    state.set_status("API key disabled.", C_AMBER);
                } else {
                    state.editor_config.api_key = Some(generate_api_key());
                    state.editor_config.no_key = false;
                    state.editor_dirty = true;
                    state.set_status("API key enabled.", C_ACCENT);
                }
                return PendingAction::None;
            }
            _ => {}
        }
    }

    match key.code {
        KeyCode::Esc => {
            state.screen = AppScreen::Home;
            state.set_status("Returned to Presets.", C_MUTED);
            PendingAction::None
        }
        KeyCode::Char('q') | KeyCode::Char('Q') => {
            state.screen = AppScreen::Home;
            state.set_status("Returned to Presets.", C_MUTED);
            PendingAction::None
        }
        KeyCode::Char('s') | KeyCode::Char('S') => match state.save_editor_preset() {
            Ok(preset) => {
                let _ = state.store.touch_used(&preset.name);
                let _ = state.store.save();
                PendingAction::LaunchPreset(preset)
            }
            Err(err) => {
                state.set_status(format!("Save failed: {err}"), C_RED);
                PendingAction::None
            }
        },
        KeyCode::Char('t') | KeyCode::Char('T') => PendingAction::TestPreset {
            name: state.editor_preset_name.clone(),
            config: state.editor_config.clone(),
        },
        KeyCode::Char(c @ '1'..='9') => {
            let idx = (c as u8 - b'1') as usize;
            state.switch_editor_menu(idx);
            PendingAction::None
        }
        KeyCode::Tab => {
            let next = state.editor_menu_idx + 1;
            state.switch_editor_menu(next);
            PendingAction::None
        }
        KeyCode::BackTab => {
            let n = state.sections.len();
            let prev = (state.editor_menu_idx + n - 1) % n;
            state.switch_editor_menu(prev);
            PendingAction::None
        }
        KeyCode::Left | KeyCode::Char('h') => {
            if state.editor_focus == EditorFocus::Sidebar {
                let n = state.sections.len();
                let prev = (state.editor_menu_idx + n - 1) % n;
                state.switch_editor_menu(prev);
            } else {
                let field_opt = state
                    .active_section()
                    .fields
                    .get(state.editor_field_idx)
                    .cloned();
                if let Some(field) = field_opt {
                    match field.kind {
                        SettingKind::Bool
                        | SettingKind::Choice { .. }
                        | SettingKind::Int { .. }
                        | SettingKind::Float { .. } => {
                            match state.editor_config.cycle_or_toggle(field.id, -1) {
                                Ok(disp) => {
                                    state.editor_dirty = true;
                                    state.set_status(format!("{} → {disp}", field.label), C_CYAN);
                                }
                                Err(e) => state.set_status(e, C_RED),
                            }
                        }
                        SettingKind::Text | SettingKind::Path => {
                            state.editor_focus = EditorFocus::Sidebar;
                        }
                    }
                } else {
                    state.editor_focus = EditorFocus::Sidebar;
                }
            }
            PendingAction::None
        }
        KeyCode::Right | KeyCode::Char('l') => {
            if state.editor_focus == EditorFocus::Sidebar {
                state.editor_focus = EditorFocus::Fields;
                state.clamp_editor_field();
            } else {
                let field_opt = state
                    .active_section()
                    .fields
                    .get(state.editor_field_idx)
                    .cloned();
                if let Some(field) = field_opt {
                    match field.kind {
                        SettingKind::Bool
                        | SettingKind::Choice { .. }
                        | SettingKind::Int { .. }
                        | SettingKind::Float { .. } => {
                            match state.editor_config.cycle_or_toggle(field.id, 1) {
                                Ok(disp) => {
                                    state.editor_dirty = true;
                                    state.set_status(format!("{} → {disp}", field.label), C_CYAN);
                                }
                                Err(e) => state.set_status(e, C_RED),
                            }
                        }
                        SettingKind::Text | SettingKind::Path => {}
                    }
                }
            }
            PendingAction::None
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if state.editor_focus == EditorFocus::Sidebar {
                let n = state.sections.len();
                let prev = (state.editor_menu_idx + n - 1) % n;
                state.switch_editor_menu(prev);
            } else {
                let len = state.active_section().fields.len();
                if len > 0 {
                    state.editor_field_idx = if state.editor_field_idx == 0 {
                        len - 1
                    } else {
                        state.editor_field_idx - 1
                    };
                }
            }
            PendingAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.editor_focus == EditorFocus::Sidebar {
                let next = state.editor_menu_idx + 1;
                state.switch_editor_menu(next);
            } else {
                let len = state.active_section().fields.len();
                if len > 0 {
                    if state.editor_menu_idx == 4
                        && state.editor_field_idx + 1 >= len
                        && !state.extras_addons().is_empty()
                    {
                        state.editor_focus = EditorFocus::Extras;
                        state.extras_selected = 0;
                    } else if state.editor_menu_idx == 7
                        && state.editor_field_idx + 1 >= len
                        && !state.filtered_known_flags().is_empty()
                    {
                        state.editor_focus = EditorFocus::AdvancedFlags;
                        state.advanced_flag_selected = 0;
                    } else {
                        state.editor_field_idx = (state.editor_field_idx + 1) % len;
                    }
                }
            }
            PendingAction::None
        }
        KeyCode::PageUp => {
            if state.editor_focus == EditorFocus::Sidebar {
                let next = state.editor_menu_idx.saturating_sub(3);
                state.switch_editor_menu(next);
            } else {
                state.editor_field_idx = state.editor_field_idx.saturating_sub(5);
            }
            PendingAction::None
        }
        KeyCode::PageDown => {
            if state.editor_focus == EditorFocus::Sidebar {
                let next = (state.editor_menu_idx + 3).min(state.sections.len().saturating_sub(1));
                state.switch_editor_menu(next);
            } else {
                let len = state.active_section().fields.len();
                if len > 0 {
                    state.editor_field_idx = (state.editor_field_idx + 5).min(len - 1);
                }
            }
            PendingAction::None
        }
        KeyCode::Home => {
            if state.editor_focus == EditorFocus::Sidebar {
                state.switch_editor_menu(0);
            } else {
                state.editor_field_idx = 0;
            }
            PendingAction::None
        }
        KeyCode::End => {
            if state.editor_focus == EditorFocus::Sidebar {
                let last = state.sections.len().saturating_sub(1);
                state.switch_editor_menu(last);
            } else {
                let len = state.active_section().fields.len();
                if len > 0 {
                    state.editor_field_idx = len - 1;
                }
            }
            PendingAction::None
        }
        KeyCode::Backspace | KeyCode::Delete => {
            if let Some(field) = state
                .active_section()
                .fields
                .get(state.editor_field_idx)
                .cloned()
            {
                state.editor_config.reset_field(field.id);
                state.editor_dirty = true;
                let disp = state.editor_config.get_display(field.id);
                state.set_status(format!("Reset {} → {disp}", field.label), C_AMBER);
            }
            PendingAction::None
        }
        KeyCode::Enter => {
            if state.editor_focus == EditorFocus::Sidebar {
                state.editor_focus = EditorFocus::Fields;
                state.clamp_editor_field();
                return PendingAction::None;
            }
            if let Some(field) = state
                .active_section()
                .fields
                .get(state.editor_field_idx)
                .cloned()
            {
                // Menu 1 (Model): Enter on `model` opens the interactive Model Tree Picker.
                if state.editor_menu_idx == 0 && field.id == "model" {
                    state.modal = AppModal::ModelPicker {
                        selected: 0,
                        collapsed: BTreeSet::new(),
                    };
                    state.set_status(
                        "Model Tree Picker — ↑/↓ choose, Enter select, d download, x delete, o custom path, Esc close",
                        C_CYAN,
                    );
                    return PendingAction::None;
                }
                match field.kind {
                    SettingKind::Bool | SettingKind::Choice { .. } => {
                        match state.editor_config.cycle_or_toggle(field.id, 1) {
                            Ok(disp) => {
                                state.editor_dirty = true;
                                state.set_status(format!("{} → {disp}", field.label), C_CYAN);
                            }
                            Err(e) => state.set_status(e, C_RED),
                        }
                    }
                    SettingKind::Path => {
                        let current = state.editor_config.get_raw(field.id);
                        let fb = FileBrowserState::open(
                            field.id,
                            field.label,
                            field.help,
                            &current,
                            &state.local.roots,
                        );
                        state.modal = AppModal::FileBrowser(fb);
                        state.set_status(
                            "File Manager — ↑/↓ move, Enter open/select, Backspace up, s select dir, e type path, Esc cancel",
                            C_CYAN,
                        );
                    }
                    SettingKind::Text
                    | SettingKind::Int { .. }
                    | SettingKind::Float { .. } => {
                        let current = state.editor_config.get_raw(field.id);
                        state.modal = AppModal::TextEdit {
                            field_id: field.id.to_string(),
                            label: field.label.to_string(),
                            help: field.help.to_string(),
                            buffer: current,
                            secret: field.secret,
                            error: None,
                        };
                    }
                }
            }
            PendingAction::None
        }
        _ => PendingAction::None,
    }
}

fn handle_catalog_key(state: &mut AppState, key: KeyEvent) -> PendingAction {
    let len = state.filtered_catalog().len();
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
            state.screen = AppScreen::Home;
            state.set_status("Returned to Presets.", C_MUTED);
            PendingAction::None
        }
        KeyCode::Char('a') | KeyCode::Char('A') => {
            state.set_catalog_filter(CatalogFilter::All);
            state.set_status("Catalog filter: All", C_CYAN);
            PendingAction::None
        }
        KeyCode::Char('m') | KeyCode::Char('M') => {
            state.set_catalog_filter(CatalogFilter::Models);
            state.set_status("Catalog filter: Models", C_CYAN);
            PendingAction::None
        }
        KeyCode::Char('d') | KeyCode::Char('D') => {
            state.set_catalog_filter(CatalogFilter::Drafters);
            state.set_status("Catalog filter: Drafters", C_CYAN);
            PendingAction::None
        }
        KeyCode::Char('l') | KeyCode::Char('L') => {
            state.set_catalog_filter(CatalogFilter::Loras);
            state.set_status("Catalog filter: LoRAs", C_CYAN);
            PendingAction::None
        }
        KeyCode::Char('i') | KeyCode::Char('I') => {
            state.set_catalog_filter(CatalogFilter::Installed);
            state.set_status("Catalog filter: Installed", C_ACCENT);
            PendingAction::None
        }
        KeyCode::Tab | KeyCode::Right => {
            let next = state.catalog_filter.cycle(1);
            state.set_catalog_filter(next);
            state.set_status(format!("Catalog filter: {}", next.label()), C_CYAN);
            PendingAction::None
        }
        KeyCode::BackTab | KeyCode::Left => {
            let prev = state.catalog_filter.cycle(-1);
            state.set_catalog_filter(prev);
            state.set_status(format!("Catalog filter: {}", prev.label()), C_CYAN);
            PendingAction::None
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if len > 0 {
                state.catalog_selected = if state.catalog_selected == 0 {
                    len - 1
                } else {
                    state.catalog_selected - 1
                };
            }
            PendingAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if len > 0 {
                state.catalog_selected = (state.catalog_selected + 1) % len;
            }
            PendingAction::None
        }
        KeyCode::PageUp => {
            state.catalog_selected = state.catalog_selected.saturating_sub(8);
            PendingAction::None
        }
        KeyCode::PageDown => {
            if len > 0 {
                state.catalog_selected = (state.catalog_selected + 8).min(len - 1);
            }
            PendingAction::None
        }
        KeyCode::Home => {
            state.catalog_selected = 0;
            PendingAction::None
        }
        KeyCode::End => {
            if len > 0 {
                state.catalog_selected = len - 1;
            }
            PendingAction::None
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            state.refresh_local_inventory();
            state.set_status("Refreshed local model inventory.", C_ACCENT);
            PendingAction::None
        }
        KeyCode::Char('x') | KeyCode::Char('X') | KeyCode::Delete => {
            let selected_info = state
                .filtered_catalog()
                .get(state.catalog_selected)
                .map(|e| (e.id.to_string(), e.repo.to_string(), e.installed));
            if let Some((id, repo, installed)) = selected_info {
                if !installed {
                    state.set_status(format!("'{id}' is not installed locally."), C_AMBER);
                    return PendingAction::None;
                }
                if let Some(lp) = find_installed_path_for_extra(&state.local, &id, &repo, None) {
                    let target = PathBuf::from(&lp);
                    state.modal = open_confirm_delete_model(target, &id, None);
                } else {
                    state.set_status(format!("Could not locate local file for '{id}'."), C_RED);
                }
            }
            PendingAction::None
        }
        KeyCode::Enter => {
            let entry_opt = state
                .filtered_catalog()
                .get(state.catalog_selected)
                .map(|e| (e.id.to_string(), e.repo.to_string()));
            if let Some((id, repo)) = entry_opt {
                PendingAction::DownloadEntry { id, repo }
            } else {
                PendingAction::None
            }
        }
        _ => PendingAction::None,
    }
}

// ---------------------------------------------------------------------------
// Terminal lifecycle & process runners
// ---------------------------------------------------------------------------

fn resolve_symlink_target(link_path: &Path, raw_target: &Path) -> PathBuf {
    if raw_target.is_absolute() {
        raw_target.to_path_buf()
    } else if let Some(parent) = link_path.parent() {
        parent.join(raw_target)
    } else {
        raw_target.to_path_buf()
    }
}

fn open_confirm_delete_model(
    target: PathBuf,
    fallback_label: &str,
    return_to_picker: Option<(usize, BTreeSet<String>)>,
) -> AppModal {
    let is_symlink = downloads::is_symlink_path(&target);
    let symlink_target = if is_symlink {
        fs::read_link(&target).ok()
    } else {
        None
    };
    let (shards, size_bytes) = downloads::remove_targets_for_path(&target);
    let label = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(fallback_label)
        .to_string();
    AppModal::ConfirmDeleteModel {
        label,
        target_path: target,
        shards,
        size_bytes,
        is_symlink,
        symlink_target,
        return_to_picker,
    }
}

fn prepare_terminal_for_subprocess() {
    let _ = disable_raw_mode();
    let mut stdout = io::stdout();
    let _ = execute!(stdout, LeaveAlternateScreen, crossterm::cursor::Show);
    let _ = stdout.flush();
}

fn format_tune_gpu_label(cfg: &PresetConfig) -> String {
    cfg.gpus
        .as_ref()
        .filter(|g| !g.is_empty())
        .map(|g| {
            g.iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_else(|| "auto".to_string())
}

fn compute_tune_leave_ram(cfg: &PresetConfig, ram_mib: u64) -> u8 {
    let total_ram_gib = (ram_mib > 0).then(|| ram_mib as f64 / 1024.0);
    crate::tune::compute_leave_ram_pct(None, cfg.ram_budget, total_ram_gib)
}

fn format_tune_banner(
    mode: &str,
    preset_name: &str,
    model_path: &str,
    gpu_label: &str,
    leave_ram_pct: u8,
) -> String {
    let model_filename = basename_str(model_path);
    format!(
        "Strust Auto-Tune ({mode}) — Preset: {preset_name} | Model: {model_filename} | GPU: {gpu_label} | Leave RAM: {leave_ram_pct}%"
    )
}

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

/// Parse `strata-minicpm5 --show-plan` JSON output into a `PreLaunchReport`.
pub fn parse_show_plan_json(
    name: &str,
    cfg: &PresetConfig,
    engine_path: Option<String>,
    stdout: &str,
) -> PreLaunchReport {
    let ctx = cfg.context.unwrap_or(32768);
    let model_path = cfg.model_path.clone().unwrap_or_default();
    let notices: Vec<(NoticeLevel, String)> = cfg
        .validate()
        .into_iter()
        .map(|n| (n.level, n.line()))
        .collect();
    let has_error_notice = notices.iter().any(|(lvl, _)| *lvl == NoticeLevel::Error);

    let json_start = stdout.find('{');
    let parsed = json_start
        .and_then(|idx| serde_json::from_str::<serde_json::Value>(&stdout[idx..]).ok());
    let Some(val) = parsed else {
        return PreLaunchReport {
            preset_name: name.to_string(),
            model_path,
            engine_path,
            context: ctx,
            footprint_mib: None,
            vram_budget_mib: cfg.vram_mib,
            vram_reserve_mib: cfg.vram_reserve_mib,
            gpu_usage_limit: cfg.gpu_usage_limit,
            experts_total: None,
            cpu_expert_offload: None,
            mmapped: None,
            load_ms: None,
            engine_note: None,
            notices,
            error: Some("Engine --show-plan did not return valid JSON.".to_string()),
            ready: false,
        };
    };

    let layers = val.get("layers").and_then(|v| v.as_u64());
    let dense = val.get("dense_layers").and_then(|v| v.as_u64()).unwrap_or(0);
    let experts = val.get("experts").and_then(|v| v.as_u64());
    let experts_total = match (layers, experts) {
        (Some(l), Some(e)) => Some(l.saturating_sub(dense) * e),
        _ => None,
    };
    let cpu_offload = val.get("cpu_expert_offload").and_then(|v| v.as_bool());
    let footprint_mib = val.get("footprint_mib").and_then(|v| v.as_u64());
    let vram_budget_mib = val.get("vram_budget_mib").and_then(|v| v.as_u64());
    let vram_reserve_mib = val
        .get("vram_reserve_mib")
        .and_then(|v| v.as_u64())
        .or(cfg.vram_reserve_mib);
    let gpu_usage_limit = val
        .get("gpu_usage_limit")
        .and_then(|v| v.as_u64())
        .map(|v| v.min(100) as u8)
        .or(cfg.gpu_usage_limit);
    let mmapped = val.get("mmapped").and_then(|v| v.as_bool());
    let load_ms = val
        .get("load_ms")
        .and_then(|v| v.as_f64())
        .map(|m| format!("{m:.1} ms"));
    let engine_note = val
        .get("note")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let reported_model = val
        .get("model")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or(model_path);

    let ready = !has_error_notice && cpu_offload != Some(true);

    PreLaunchReport {
        preset_name: name.to_string(),
        model_path: reported_model,
        engine_path,
        context: ctx,
        footprint_mib,
        vram_budget_mib,
        vram_reserve_mib,
        gpu_usage_limit,
        experts_total,
        cpu_expert_offload: cpu_offload,
        mmapped,
        load_ms,
        engine_note,
        notices,
        error: None,
        ready,
    }
}

/// Run the pre-launch `--show-plan` check using `strata-minicpm5` via `serve::resolve_engine`.
pub fn run_prelaunch_test(name: &str, cfg: &PresetConfig) -> PreLaunchReport {
    let ctx = cfg.context.unwrap_or(32768);
    let notices: Vec<(NoticeLevel, String)> = cfg
        .validate()
        .into_iter()
        .map(|n| (n.level, n.line()))
        .collect();
    let Some(model_path) = cfg.model_path.clone().filter(|p| !p.trim().is_empty()) else {
        return PreLaunchReport {
            preset_name: name.to_string(),
            model_path: String::new(),
            engine_path: None,
            context: ctx,
            footprint_mib: None,
            vram_budget_mib: cfg.vram_mib,
            vram_reserve_mib: cfg.vram_reserve_mib,
            gpu_usage_limit: cfg.gpu_usage_limit,
            experts_total: None,
            cpu_expert_offload: None,
            mmapped: None,
            load_ms: None,
            engine_note: None,
            notices,
            error: Some("No model file path configured for this preset.".to_string()),
            ready: false,
        };
    };

    let explicit_engine = cfg.engine_path.as_deref().map(Path::new);
    let Some(engine) = resolve_engine(explicit_engine) else {
        return PreLaunchReport {
            preset_name: name.to_string(),
            model_path,
            engine_path: None,
            context: ctx,
            footprint_mib: None,
            vram_budget_mib: cfg.vram_mib,
            vram_reserve_mib: cfg.vram_reserve_mib,
            gpu_usage_limit: cfg.gpu_usage_limit,
            experts_total: None,
            cpu_expert_offload: None,
            mmapped: None,
            load_ms: None,
            engine_note: None,
            notices,
            error: Some("Could not locate strata-minicpm5 binary (set STRATA_MINICPM5_BIN or build engines/strata-minicpm5).".to_string()),
            ready: false,
        };
    };

    let mut args = vec![
        OsString::from("--model"),
        OsString::from(&model_path),
        OsString::from("--ctx"),
        OsString::from(ctx.to_string()),
    ];
    if let Some(res) = cfg.vram_reserve_mib {
        args.push(OsString::from("--vram-reserve-mib"));
        args.push(OsString::from(res.to_string()));
    }
    if let Some(lim) = cfg.gpu_usage_limit {
        args.push(OsString::from("--gpu-usage-limit"));
        args.push(OsString::from(lim.to_string()));
    }
    if let Some(cap) = cfg.vram_mib {
        args.push(OsString::from("--vram-mib"));
        args.push(OsString::from(cap.to_string()));
    }
    if cfg.no_mmap {
        args.push(OsString::from("--no-mmap"));
    }
    if cfg.cpu_only {
        args.push(OsString::from("--cpu-only"));
    }
    args.push(OsString::from("--show-plan"));

    let engine_str = engine.to_string_lossy().to_string();
    match Command::new(&engine)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            parse_show_plan_json(name, cfg, Some(engine_str), &stdout)
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if stderr.is_empty() {
                format!("Engine exited with status {}", out.status)
            } else {
                stderr
            };
            PreLaunchReport {
                preset_name: name.to_string(),
                model_path,
                engine_path: Some(engine_str),
                context: ctx,
                footprint_mib: None,
                vram_budget_mib: cfg.vram_mib,
                vram_reserve_mib: cfg.vram_reserve_mib,
                gpu_usage_limit: cfg.gpu_usage_limit,
                experts_total: None,
                cpu_expert_offload: None,
                mmapped: None,
                load_ms: None,
                engine_note: None,
                notices,
                error: Some(msg),
                ready: false,
            }
        }
        Err(err) => PreLaunchReport {
            preset_name: name.to_string(),
            model_path,
            engine_path: Some(engine_str),
            context: ctx,
            footprint_mib: None,
            vram_budget_mib: cfg.vram_mib,
            vram_reserve_mib: cfg.vram_reserve_mib,
            gpu_usage_limit: cfg.gpu_usage_limit,
            experts_total: None,
            cpu_expert_offload: None,
            mmapped: None,
            load_ms: None,
            engine_note: None,
            notices,
            error: Some(format!("Failed to run strata-minicpm5: {err}")),
            ready: false,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchAssetField {
    Model,
    DraftModel,
    VisionMmproj,
    Lora,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MissingLaunchAsset {
    field: LaunchAssetField,
    download_id: String,
    label: String,
    match_repo: Option<String>,
    default_file: Option<String>,
}

fn resolve_local_path_for_target(
    local: &LocalAssets,
    id: &str,
    repo: Option<&str>,
    default_file: Option<&str>,
) -> Option<String> {
    if let Some(p) = find_installed_path_for_id(local, id) {
        return Some(p);
    }
    if let Some(r) = repo {
        if let Some((_, repo_name)) = r.rsplit_once('/') {
            if !repo_name.is_empty() {
                if let Some(p) = find_installed_path_for_id(local, repo_name) {
                    return Some(p);
                }
            }
        }
    }
    if let Some(fname) =
        default_file.filter(|f| !f.contains('*') && !f.contains('?') && !f.contains('/'))
    {
        let fname_low = fname.to_ascii_lowercase();
        if let Some(p) = local
            .models
            .iter()
            .chain(&local.drafters)
            .chain(&local.loras)
            .find(|a| {
                a.path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(&fname_low)
            })
            .map(|a| a.path.to_string_lossy().to_string())
        {
            return Some(p);
        }
    }
    None
}

fn apply_resolved_launch_asset(
    cfg: &mut PresetConfig,
    field: LaunchAssetField,
    local_path: String,
) {
    match field {
        LaunchAssetField::Model => {
            cfg.model_path = Some(local_path);
        }
        LaunchAssetField::DraftModel => {
            cfg.draft_model = Some(local_path);
            if cfg.drafting.is_none() {
                cfg.drafting = Some("on".to_string());
            }
        }
        LaunchAssetField::VisionMmproj => {
            cfg.vision_mmproj = Some(local_path);
            cfg.vision = Some("on".to_string());
        }
        LaunchAssetField::Lora => {
            cfg.lora = Some(local_path);
        }
    }
}

fn inspect_extra_launch_asset(
    field: LaunchAssetField,
    raw_value: Option<&str>,
    local: &LocalAssets,
    model_path: Option<&Path>,
) -> (Option<String>, Option<MissingLaunchAsset>) {
    let Some(val) = raw_value.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    if val.eq_ignore_ascii_case("auto") || val.eq_ignore_ascii_case("none") {
        return (None, None);
    }

    if let Some(stripped) = val
        .strip_prefix("hf:")
        .or_else(|| val.strip_prefix("HF:"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if field == LaunchAssetField::VisionMmproj {
            if let Some(sibling) = model_path.and_then(find_sibling_mmproj) {
                return (Some(sibling), None);
            }
        }
        if let Some(entry) = downloads::find_catalog_entry(stripped) {
            if let Some(lp) = resolve_local_path_for_target(
                local,
                entry.id,
                Some(entry.repo),
                entry.default_file,
            ) {
                return (Some(lp), None);
            }
            return (
                None,
                Some(MissingLaunchAsset {
                    field,
                    download_id: entry.id.to_string(),
                    label: entry.id.to_string(),
                    match_repo: Some(entry.repo.to_string()),
                    default_file: entry.default_file.map(ToString::to_string),
                }),
            );
        }
        if let Some(lp) = resolve_local_path_for_target(local, stripped, Some(stripped), None) {
            return (Some(lp), None);
        }
        return (
            None,
            Some(MissingLaunchAsset {
                field,
                download_id: stripped.to_string(),
                label: val.to_string(),
                match_repo: Some(stripped.to_string()),
                default_file: None,
            }),
        );
    }

    if Path::new(val).exists() {
        return (None, None);
    }

    if field == LaunchAssetField::VisionMmproj {
        if let Some(sibling) = model_path.and_then(find_sibling_mmproj) {
            return (Some(sibling), None);
        }
    }

    if let Some(entry) = downloads::find_catalog_entry(val) {
        if let Some(lp) =
            resolve_local_path_for_target(local, entry.id, Some(entry.repo), entry.default_file)
        {
            return (Some(lp), None);
        }
        return (
            None,
            Some(MissingLaunchAsset {
                field,
                download_id: entry.id.to_string(),
                label: entry.id.to_string(),
                match_repo: Some(entry.repo.to_string()),
                default_file: entry.default_file.map(ToString::to_string),
            }),
        );
    }

    (None, None)
}

/// Inspect a preset config against `local`: resolves any already-downloaded catalog/`hf:` paths
/// immediately into `cfg`, and returns any assets that still need to be downloaded.
fn prepare_launch_assets(cfg: &mut PresetConfig, local: &LocalAssets) -> (bool, Vec<MissingLaunchAsset>) {
    let mut changed = false;
    let mut missing = Vec::new();

    // 1. Model: if `model_path` is unset or does not exist on disk and `model` is a catalog ID.
    let model_path_missing = cfg
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|p| !Path::new(p).exists());
    if model_path_missing {
        if let Some(model_id) = cfg.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = downloads::find_catalog_entry(model_id) {
                if let Some(lp) = resolve_local_path_for_target(
                    local,
                    entry.id,
                    Some(entry.repo),
                    entry.default_file,
                ) {
                    apply_resolved_launch_asset(cfg, LaunchAssetField::Model, lp);
                    changed = true;
                } else {
                    missing.push(MissingLaunchAsset {
                        field: LaunchAssetField::Model,
                        download_id: entry.id.to_string(),
                        label: entry.id.to_string(),
                        match_repo: Some(entry.repo.to_string()),
                        default_file: entry.default_file.map(ToString::to_string),
                    });
                }
            }
        }
    }

    // 2. Extras: `draft_model`, `vision_mmproj`, `lora`.
    let active_model_path = cfg
        .model_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let extras = [
        (LaunchAssetField::DraftModel, cfg.draft_model.clone()),
        (LaunchAssetField::VisionMmproj, cfg.vision_mmproj.clone()),
        (LaunchAssetField::Lora, cfg.lora.clone()),
    ];
    for (field, raw) in extras {
        let (resolved, need_dl) = inspect_extra_launch_asset(
            field,
            raw.as_deref(),
            local,
            active_model_path.as_deref(),
        );
        if let Some(lp) = resolved {
            apply_resolved_launch_asset(cfg, field, lp);
            changed = true;
        }
        if let Some(item) = need_dl {
            missing.push(item);
        }
    }

    (changed, missing)
}

fn ensure_preset_assets_downloaded(preset: &mut Preset) -> Result<bool, String> {
    let local = scan_local_assets();
    let (mut changed, missing) = prepare_launch_assets(&mut preset.config, &local);

    if !missing.is_empty() {
        let mut stdout = io::stdout();
        let _ = execute!(stdout, crossterm::cursor::Show);
        println!(
            "Strust Launch — Downloading {} missing asset(s) for '{}'...\n",
            missing.len(),
            preset.name
        );
        let _ = stdout.flush();

        let mut downloaded_ids = BTreeSet::new();
        for (idx, item) in missing.iter().enumerate() {
            if !downloaded_ids.insert(item.download_id.to_ascii_lowercase()) {
                continue;
            }
            println!(
                "[{}/{}] Fetching '{}'...",
                idx + 1,
                missing.len(),
                item.label
            );
            let _ = stdout.flush();
            let args = [OsString::from("get"), OsString::from(&item.download_id)];
            let code = downloads::run(&args).unwrap_or(ExitCode::from(1));
            if code != ExitCode::SUCCESS {
                return Err(format!(
                    "failed to download '{}' (exit {code:?})",
                    item.label
                ));
            }
            println!();
        }

        let refreshed = scan_local_assets();
        for item in &missing {
            if let Some(lp) = resolve_local_path_for_target(
                &refreshed,
                &item.download_id,
                item.match_repo.as_deref(),
                item.default_file.as_deref(),
            ) {
                apply_resolved_launch_asset(&mut preset.config, item.field, lp);
                changed = true;
            } else if item.field == LaunchAssetField::Model {
                return Err(format!(
                    "downloaded '{}', but could not locate its local file on disk",
                    item.label
                ));
            }
        }
    }

    if changed {
        if let Ok(mut store) = PresetStore::load() {
            if store.upsert(preset.clone()).is_ok() {
                let _ = store.touch_used(&preset.name);
                let _ = store.save();
            }
        }
    }

    Ok(changed)
}

/// Returns `Some("quick")` or `Some("thorough")` when a preset has auto-tune enabled
/// and has not been tuned yet.
pub fn should_auto_tune_on_launch(preset: &Preset) -> Option<&'static str> {
    if preset.tuned_at.is_some() {
        return None;
    }
    match preset.config.tune.trim().to_ascii_lowercase().as_str() {
        "quick" => Some("quick"),
        "thorough" => Some("thorough"),
        _ => None,
    }
}

/// Build CLI arguments for `strust tune run ... --apply`.
pub fn build_tune_run_args(
    model_path: &str,
    preset_name: &str,
    mode: &str,
    draft_model: Option<&str>,
    vram_reserve_mib: Option<u64>,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("tune"),
        OsString::from("run"),
        OsString::from("--model"),
        OsString::from(model_path),
        OsString::from("--preset"),
        OsString::from(preset_name),
        OsString::from("--mode"),
        OsString::from(mode),
        OsString::from("--apply"),
    ];
    if let Some(d) = draft_model.filter(|s| !s.trim().is_empty()) {
        args.push(OsString::from("--draft"));
        args.push(OsString::from(d));
    }
    if let Some(reserve) = vram_reserve_mib {
        args.push(OsString::from("--vram-reserve-mib"));
        args.push(OsString::from(reserve.to_string()));
    }
    args
}

/// Spawn `strust serve` with piped stdout/stderr and hand off the terminal to the live Monitor TUI.
pub fn launch_preset_with_monitor(preset: &Preset) -> ExitCode {
    launch_preset_with_monitor_detail(preset).0
}

/// Spawn `strust serve` and hand off to Monitor TUI, returning `(exit_code, last_error_detail)`.
pub fn launch_preset_with_monitor_detail(preset: &Preset) -> (ExitCode, Option<String>) {
    let mut launch_preset = preset.clone();
    if let Err(err) = ensure_preset_assets_downloaded(&mut launch_preset) {
        eprintln!("strust launch: {err}");
        return (ExitCode::from(1), Some(err));
    }

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(err) => {
            let msg = format!("failed to resolve current executable: {err}");
            eprintln!("strust launch: {msg}");
            return (ExitCode::from(1), Some(msg));
        }
    };

    if let Some(tune_mode) = should_auto_tune_on_launch(&launch_preset) {
        let model_path = launch_preset
            .config
            .model_path
            .clone()
            .or_else(|| launch_preset.config.model.clone())
            .filter(|s| !s.trim().is_empty());
        if let Some(model_path) = model_path {
            let drafting_off = launch_preset
                .config
                .drafting
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case("off"));
            let draft_model = if drafting_off {
                None
            } else {
                launch_preset
                    .config
                    .draft_model
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            };
            let tune_args = build_tune_run_args(
                &model_path,
                &launch_preset.name,
                tune_mode,
                draft_model,
                launch_preset.config.vram_reserve_mib,
            );
            let gpu_label = format_tune_gpu_label(&launch_preset.config);
            let leave_ram_pct =
                compute_tune_leave_ram(&launch_preset.config, crate::tui_catalog::detect_ram_mib());
            prepare_terminal_for_subprocess();
            let mut stdout = io::stdout();
            println!(
                "{}\n",
                format_tune_banner(
                    tune_mode,
                    &launch_preset.name,
                    &model_path,
                    &gpu_label,
                    leave_ram_pct,
                )
            );
            let _ = stdout.flush();

            match Command::new(&exe)
                .args(&tune_args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
            {
                Ok(status) if status.success() => {
                    if let Ok(store) = PresetStore::load() {
                        if let Some(reloaded) = store.get(&launch_preset.name) {
                            launch_preset = reloaded.clone();
                        }
                    }
                    println!("\nAuto-tune applied — launching '{}'...\n", launch_preset.name);
                }
                Ok(status) => {
                    eprintln!(
                        "\nWarning: auto-tune ({tune_mode}) exited with status {:?}; continuing launch with current settings for '{}'.\n",
                        status.code(),
                        launch_preset.name
                    );
                }
                Err(err) => {
                    eprintln!(
                        "\nWarning: failed to run auto-tune ({tune_mode}): {err}; continuing launch with current settings for '{}'.\n",
                        launch_preset.name
                    );
                }
            }
            let _ = stdout.flush();
        }
    }

    let mut serve_args = vec![OsString::from("serve")];
    serve_args.extend(launch_preset.config.build_serve_args());

    let mut cmd = Command::new(&exe);
    cmd.args(&serve_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let msg = format!("failed to spawn server process: {err}");
            eprintln!("strust launch: {msg}");
            return (ExitCode::from(1), Some(msg));
        }
    };

    let (tx, rx) = mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        let tx_out = tx.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if tx_out.send(line).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx_err = tx.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if tx_err.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    let url = monitor_url_for_config(&launch_preset.config);
    let api_key = if launch_preset.config.no_key {
        None
    } else {
        launch_preset.config.api_key.clone()
    };
    let title = format!("Strust — {}", launch_preset.name);

    run_tui_monitor_with_detail(MonitorLaunchConfig {
        url,
        api_key,
        title,
        preset_name: Some(launch_preset.name.clone()),
        child: Some(child),
        log_rx: Some(rx),
    })
}

fn run_catalog_download(id: &str, repo: &str) {
    let mut stdout = io::stdout();
    let _ = execute!(stdout, crossterm::cursor::Show);
    println!("Strust Downloads — Fetching '{id}' ({repo})\n");
    let _ = stdout.flush();

    let args = [OsString::from("get"), OsString::from(id)];
    let code = downloads::run(&args).unwrap_or(ExitCode::from(1));
    println!(
        "\nDownload finished (exit {:?}). Press Enter to return to Strust Launcher...",
        code
    );
    let _ = stdout.flush();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
}

fn run_extras_download_batch(addons: &[ExtraAddon]) {
    let mut stdout = io::stdout();
    let _ = execute!(stdout, crossterm::cursor::Show);
    for (idx, addon) in addons.iter().enumerate() {
        println!(
            "[{}/{}] Strust Downloads — Fetching {} '{}' ({})\n",
            idx + 1,
            addons.len(),
            addon.kind.label(),
            addon.label,
            addon.repo
        );
        let _ = stdout.flush();
        let args = [OsString::from("get"), OsString::from(&addon.download_id)];
        let code = downloads::run(&args).unwrap_or(ExitCode::from(1));
        println!("  -> finished (exit {:?})\n", code);
    }
    println!("All downloads finished. Press Enter to return to Strust Launcher...");
    let _ = stdout.flush();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
}

fn run_bench_subprocess(
    model_path: &str,
    ctx: Option<u32>,
    draft_model: Option<&str>,
    gpu_usage_limit: Option<u8>,
) -> Result<std::process::ExitStatus, String> {
    let mut stdout = io::stdout();
    let _ = execute!(stdout, crossterm::cursor::Show);
    println!("Strust Bench — Speed test for '{model_path}'\n");
    let _ = stdout.flush();

    let exe = std::env::current_exe()
        .map_err(|e| format!("failed to resolve current executable: {e}"))?;
    let mut cmd = Command::new(&exe);
    cmd.args(["bench", "--model", model_path]);
    if let Some(c) = ctx {
        cmd.args(["--ctx", &c.to_string()]);
    }
    if let Some(d) = draft_model.filter(|s| !s.trim().is_empty()) {
        cmd.args(["--draft", d]);
    }
    if let Some(lim) = gpu_usage_limit {
        cmd.args(["--gpu-usage-limit", &lim.to_string()]);
    }
    let res = cmd
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("failed to run '{} bench': {e}", exe.display()));

    match &res {
        Ok(st) => println!(
            "\nBenchmark finished (exit {:?}). Press Enter to return to Strust Launcher...",
            st.code()
        ),
        Err(err) => println!(
            "\nBenchmark failed: {err}\nPress Enter to return to Strust Launcher..."
        ),
    }
    let _ = stdout.flush();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
    res
}

fn run_tune_subprocess(
    model_path: &str,
    preset_name: &str,
    mode: &str,
    draft_model: Option<&str>,
    vram_reserve_mib: Option<u64>,
    gpu_label: &str,
    leave_ram_pct: u8,
) -> Result<std::process::ExitStatus, String> {
    prepare_terminal_for_subprocess();
    let mut stdout = io::stdout();
    println!(
        "{}\n",
        format_tune_banner(mode, preset_name, model_path, gpu_label, leave_ram_pct)
    );
    let _ = stdout.flush();

    let exe = std::env::current_exe()
        .map_err(|e| format!("failed to resolve current executable: {e}"))?;
    let tune_args = build_tune_run_args(model_path, preset_name, mode, draft_model, vram_reserve_mib);
    let res = Command::new(&exe)
        .args(&tune_args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("failed to run '{} tune run': {e}", exe.display()));

    match &res {
        Ok(st) => println!(
            "\nAuto-tune finished (exit {:?}). Press Enter to return to Strust Launcher...",
            st.code()
        ),
        Err(err) => println!(
            "\nAuto-tune failed: {err}\nPress Enter to return to Strust Launcher..."
        ),
    }
    let _ = stdout.flush();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
    res
}

#[cfg(unix)]
fn is_tty() -> bool {
    unsafe { libc::isatty(libc::STDIN_FILENO) != 0 && libc::isatty(libc::STDOUT_FILENO) != 0 }
}

#[cfg(not(unix))]
fn is_tty() -> bool {
    true
}

/// Interactive entry point for `strust launch` (and bare `strust`).
pub fn run_tui_app() -> ExitCode {
    if !is_tty() {
        eprintln!(
            "strust launch: stdin/stdout is not a TTY; pass --model PATH or --quick to launch non-interactively."
        );
        return ExitCode::from(2);
    }

    let mut state = AppState::load_live();

    loop {
        let pending = run_ui_session(&mut state);
        match pending {
            PendingAction::Quit => return ExitCode::SUCCESS,
            PendingAction::None => continue,
            PendingAction::LaunchPreset(preset) => {
                let (code, detail) = launch_preset_with_monitor_detail(&preset);
                if let Ok(reloaded) = PresetStore::load() {
                    state.store = reloaded;
                }
                state.refresh_local_inventory();
                state.sync_presets_from_store(Some(&preset.name));
                state.screen = AppScreen::Home;
                let (msg, color) = if code == ExitCode::SUCCESS {
                    (format!("Monitor closed for '{}'.", preset.name), C_ACCENT)
                } else if let Some(err_line) = detail {
                    (
                        format!("Monitor closed for '{}' ({code:?}): {err_line}", preset.name),
                        C_AMBER,
                    )
                } else {
                    (
                        format!("Monitor closed for '{}' ({code:?}).", preset.name),
                        C_AMBER,
                    )
                };
                state.set_status(msg, color);
            }
            PendingAction::TestPreset { name, config } => {
                let report = run_prelaunch_test(&name, &config);
                let color = if report.error.is_some() {
                    C_RED
                } else if report.ready {
                    C_ACCENT
                } else {
                    C_AMBER
                };
                let summary = if report.error.is_some() {
                    format!("Pre-launch test failed for '{name}'.")
                } else if report.ready {
                    format!("Pre-launch test passed — '{name}' is ready to launch.")
                } else {
                    format!("Pre-launch test finished with warnings for '{name}'.")
                };
                state.modal = AppModal::TestResult { report };
                state.set_status(summary, color);
            }
            PendingAction::RunBench {
                model_path,
                preset_name,
                ctx,
                draft_model,
                gpu_usage_limit,
            } => {
                match run_bench_subprocess(
                    &model_path,
                    ctx,
                    draft_model.as_deref(),
                    gpu_usage_limit,
                ) {
                    Ok(st) if st.success() => {
                        state.set_status(
                            format!("Benchmark completed for '{preset_name}'."),
                            state.theme.palette().success,
                        );
                    }
                    Ok(st) => {
                        state.set_status(
                            format!(
                                "Benchmark exited with status {:?} for '{preset_name}'.",
                                st.code()
                            ),
                            C_AMBER,
                        );
                    }
                    Err(err) => {
                        state.set_status(format!("Benchmark error: {err}"), C_RED);
                    }
                }
            }
            PendingAction::RunTune {
                model_path,
                preset_name,
                mode,
                draft_model,
                vram_reserve_mib,
            } => {
                let (gpu_label, leave_ram_pct) = state
                    .store
                    .get(&preset_name)
                    .map(|p| {
                        (
                            format_tune_gpu_label(&p.config),
                            compute_tune_leave_ram(&p.config, state.hardware.ram_mib),
                        )
                    })
                    .unwrap_or_else(|| {
                        (
                            "auto".to_string(),
                            crate::tune::compute_leave_ram_pct(
                                None,
                                None,
                                (state.hardware.ram_mib > 0)
                                    .then(|| state.hardware.ram_mib as f64 / 1024.0),
                            ),
                        )
                    });
                let res = run_tune_subprocess(
                    &model_path,
                    &preset_name,
                    &mode,
                    draft_model.as_deref(),
                    vram_reserve_mib,
                    &gpu_label,
                    leave_ram_pct,
                );
                if let Ok(reloaded) = PresetStore::load() {
                    state.store = reloaded;
                    state.sync_presets_from_store(Some(&preset_name));
                    if state.screen == AppScreen::PresetEditor {
                        if let Some(updated) = state.store.get(&preset_name).cloned() {
                            state.editor_config = updated.config;
                            state.editor_dirty = false;
                        }
                    }
                }
                match res {
                    Ok(st) if st.success() => {
                        state.set_status(
                            format!("Auto-tune completed and reloaded presets for '{preset_name}'."),
                            state.theme.palette().success,
                        );
                    }
                    Ok(st) => {
                        state.set_status(
                            format!(
                                "Auto-tune exited with status {:?} for '{preset_name}'.",
                                st.code()
                            ),
                            C_AMBER,
                        );
                    }
                    Err(err) => {
                        state.set_status(format!("Auto-tune error: {err}"), C_RED);
                    }
                }
            }
            PendingAction::AttachMonitor { url, api_key } => {
                let _ = run_tui_monitor(MonitorLaunchConfig {
                    url: url.clone(),
                    api_key,
                    title: format!("Strust Monitor — {url}"),
                    preset_name: state.selected_preset().map(|p| p.name.clone()),
                    child: None,
                    log_rx: None,
                });
                state.set_status(format!("Detached from monitor ({url})."), C_MUTED);
            }
            PendingAction::DownloadEntry { id, repo } => {
                run_catalog_download(&id, &repo);
                state.refresh_local_inventory();
                state.screen = AppScreen::Catalog;
                state.set_status(format!("Refreshed catalog after '{id}'."), C_ACCENT);
            }
            PendingAction::DownloadAndSelect { id, repo, family } => {
                run_catalog_download(&id, &repo);
                state.refresh_local_inventory();
                if let Some(local_path) = find_installed_path_for_id(&state.local, &id) {
                    state.editor_config.family = Some(family);
                    state.editor_config.model = Some(id.clone());
                    state.editor_config.model_path = Some(local_path.clone());
                    state.editor_dirty = true;
                    state.set_status(
                        format!("Downloaded & selected '{id}' ({}).", basename_str(&local_path)),
                        C_ACCENT,
                    );
                } else {
                    state.set_status(
                        format!("Download finished for '{id}', but no local file matched automatically."),
                        C_AMBER,
                    );
                }
                state.modal = AppModal::None;
                state.screen = AppScreen::PresetEditor;
                state.editor_menu_idx = 0;
            }
            PendingAction::FetchHfLoras { family } => {
                match fetch_hf_loras(&family, &state.local) {
                    Ok(loras) => {
                        let cnt = loras.len();
                        state.hf_loras = loras;
                        state.hf_loras_family = Some(family.clone());
                        state.hf_loras_error = None;
                        state.set_status(
                            format!("Fetched {cnt} community LoRA(s) from Hugging Face for '{family}'."),
                            C_ACCENT,
                        );
                    }
                    Err(err) => {
                        state.hf_loras_error = Some(err.clone());
                        state.set_status(format!("HF LoRA fetch failed: {err}"), C_AMBER);
                    }
                }
                state.screen = AppScreen::PresetEditor;
                state.editor_menu_idx = 4;
            }
            PendingAction::DownloadExtra(addon) => {
                run_catalog_download(&addon.download_id, &addon.repo);
                state.refresh_local_inventory();
                if let Some(lp) = apply_downloaded_extra(&mut state.editor_config, &state.local, &addon) {
                    state.editor_dirty = true;
                    state.set_status(
                        format!("Downloaded & enabled '{}' ({}).", addon.label, basename_str(&lp)),
                        C_ACCENT,
                    );
                } else {
                    state.set_status(
                        format!("Download finished for '{}', but no local file matched automatically.", addon.label),
                        C_AMBER,
                    );
                }
                state.screen = AppScreen::PresetEditor;
                state.editor_menu_idx = 4;
                state.editor_focus = EditorFocus::Extras;
            }
            PendingAction::DownloadTickedExtras(addons) => {
                run_extras_download_batch(&addons);
                state.refresh_local_inventory();
                let mut updated = 0usize;
                for addon in &addons {
                    if apply_downloaded_extra(&mut state.editor_config, &state.local, addon).is_some() {
                        updated += 1;
                    }
                }
                if updated > 0 {
                    state.editor_dirty = true;
                    state.set_status(
                        format!("Downloaded & updated {updated}/{} ticked add-on(s).", addons.len()),
                        C_ACCENT,
                    );
                } else {
                    state.set_status(
                        format!("Finished downloading {} add-on(s), but no local paths matched automatically.", addons.len()),
                        C_AMBER,
                    );
                }
                state.screen = AppScreen::PresetEditor;
                state.editor_menu_idx = 4;
                state.editor_focus = EditorFocus::Extras;
            }
        }
    }
}

fn run_ui_session(state: &mut AppState) -> PendingAction {
    let (mut guard, mut terminal) = match TerminalGuard::enter() {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("strust launch: failed to initialize terminal UI: {err}");
            return PendingAction::Quit;
        }
    };

    let action = loop {
        if let Err(err) = terminal.draw(|f| render_app_frame(f, state)) {
            state.set_status(format!("Render error: {err}"), C_RED);
            break PendingAction::Quit;
        }

        if let Ok(true) = event::poll(std::time::Duration::from_millis(120)) {
            if let Ok(Event::Key(key)) = event::read() {
                let next = handle_key_event(state, key);
                if let PendingAction::TestPreset { name, config } = next {
                    state.set_status(format!("Running pre-launch check for '{name}'..."), C_CYAN);
                    let _ = terminal.draw(|f| render_app_frame(f, state));
                    let report = run_prelaunch_test(&name, &config);
                    let color = if report.error.is_some() {
                        C_RED
                    } else if report.ready {
                        C_ACCENT
                    } else {
                        C_AMBER
                    };
                    let summary = if report.error.is_some() {
                        format!("Pre-launch test failed for '{name}'.")
                    } else if report.ready {
                        format!("Pre-launch test passed — '{name}' is ready to launch.")
                    } else {
                        format!("Pre-launch test finished with warnings for '{name}'.")
                    };
                    state.modal = AppModal::TestResult { report };
                    state.set_status(summary, color);
                    continue;
                }
                if let PendingAction::FetchHfLoras { family } = next {
                    state.set_status(
                        format!("Fetching community LoRAs from Hugging Face for '{family}'..."),
                        C_CYAN,
                    );
                    let _ = terminal.draw(|f| render_app_frame(f, state));
                    match fetch_hf_loras(&family, &state.local) {
                        Ok(loras) => {
                            let cnt = loras.len();
                            state.hf_loras = loras;
                            state.hf_loras_family = Some(family.clone());
                            state.hf_loras_error = None;
                            state.set_status(
                                format!("Fetched {cnt} community LoRA(s) from Hugging Face for '{family}'."),
                                C_ACCENT,
                            );
                        }
                        Err(err) => {
                            state.hf_loras_error = Some(err.clone());
                            state.set_status(format!("HF LoRA fetch failed: {err}"), C_AMBER);
                        }
                    }
                    continue;
                }
                if !matches!(next, PendingAction::None) {
                    break next;
                }
            }
        }
    };

    guard.restore();
    action
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

pub fn render_app_frame(f: &mut Frame, state: &AppState) {
    let area = f.area();
    let pal = state.theme.palette();
    if pal.bg != Color::Reset {
        f.render_widget(
            Block::default().style(Style::default().bg(pal.bg).fg(pal.fg)),
            area,
        );
    }
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(10),   // Main body
            Constraint::Length(2), // Footer hotkeys + status
        ])
        .split(area);

    render_header(f, outer[0], state);

    match state.screen {
        AppScreen::Home => render_home(f, outer[1], state),
        AppScreen::PresetEditor => render_preset_editor(f, outer[1], state),
        AppScreen::Catalog => render_catalog(f, outer[1], state),
    }

    render_footer(f, outer[2], state);

    if !matches!(state.modal, AppModal::None) {
        render_modal(f, area, state);
    }
}

fn render_header(f: &mut Frame, area: Rect, state: &AppState) {
    let pal = state.theme.palette();
    let screen_tag = match state.screen {
        AppScreen::Home => "PRESETS",
        AppScreen::PresetEditor => "EDITOR · 9 MENUS",
        AppScreen::Catalog => "CATALOG & DOWNLOADS",
    };

    let mut title_spans = vec![
        Span::styled(
            format!(" Strust v{} ", state.version),
            Style::default()
                .fg(Color::Black)
                .bg(pal.success)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " — Native Rust Launcher  ",
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("[{screen_tag}]"),
            Style::default().fg(pal.accent).add_modifier(Modifier::BOLD),
        ),
    ];
    if state.screen == AppScreen::Home {
        title_spans.push(Span::styled(
            format!("  [Theme: {}]", state.theme.name()),
            Style::default().fg(pal.highlight),
        ));
    }
    let title_line = Line::from(title_spans);

    let hw_line = Line::from(vec![
        Span::styled(" ", Style::default()),
        Span::styled(state.hardware.one_line(), Style::default().fg(C_MUTED)),
        Span::styled(
            format!(
                "  ·  local: {} model(s), {} drafter(s), {} LoRA(s)",
                state.local.models.len(),
                state.local.drafters.len(),
                state.local.loras.len()
            ),
            Style::default().fg(pal.border),
        ),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.border));

    let para = Paragraph::new(vec![title_line, hw_line]).block(block);
    f.render_widget(para, area);
}

fn render_home(f: &mut Frame, area: Rect, state: &AppState) {
    let pal = state.theme.palette();
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(36), Constraint::Percentage(64)])
        .split(area);

    // Left pane: saved presets list
    let items: Vec<ListItem> = if state.presets.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (No presets or local GGUF models)",
            Style::default().fg(C_MUTED),
        )))]
    } else {
        state
            .presets
            .iter()
            .map(|p| {
                let badge = if state.has_ephemeral_default {
                    " [auto]"
                } else if p.is_tuned() {
                    " [tuned]"
                } else {
                    ""
                };
                let model_short = preset_model_label(&p.config);
                let line1 = Line::from(vec![
                    Span::styled(
                        format!("{} ", p.name),
                        Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(badge, Style::default().fg(C_VIOLET)),
                ]);
                let line2 = Line::from(Span::styled(
                    format!("  {} · {} · :{}", model_short, context_label(p.config.context), p.config.port),
                    Style::default().fg(C_MUTED),
                ));
                ListItem::new(vec![line1, line2])
            })
            .collect()
    };

    let list_block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " Saved Presets ",
                Style::default().fg(pal.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("({}) ", state.presets.len()), Style::default().fg(C_MUTED)),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.accent));

    let list = List::new(items)
        .block(list_block)
        .highlight_style(
            Style::default()
                .bg(pal.sel_bg)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    let mut list_state = ListState::default();
    if !state.presets.is_empty() {
        list_state.select(Some(state.home_selected.min(state.presets.len() - 1)));
    }
    f.render_stateful_widget(list, cols[0], &mut list_state);

    // Right pane: selected preset summary
    let detail_block = Block::default()
        .title(Span::styled(
            " Preset Summary ",
            Style::default().fg(pal.success).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.border));

    let Some(preset) = state.selected_preset() else {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "No saved presets or local GGUF models detected.",
                Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from("• Press 'c' to open the Catalog & Downloads screen and fetch MiniCPM5."),
            Line::from("• Press 'n' to create a preset in the 9-menu editor."),
            Line::from("• Press 'm' to attach the live Monitor to an already running server."),
        ])
        .block(detail_block)
        .wrap(Wrap { trim: true });
        f.render_widget(empty, cols[1]);
        return;
    };

    let cfg = &preset.config;
    let model_text = preset_model_label(cfg);
    let fam_text = cfg.family.as_deref().unwrap_or("auto");
    let vram_cap = cfg
        .vram_mib
        .map(|v| format!("{v} MiB"))
        .unwrap_or_else(|| "auto".to_string());
    let reserve = cfg
        .vram_reserve_mib
        .map(|v| format!("{v} MiB"))
        .unwrap_or_else(|| "auto".to_string());
    let limit = cfg
        .gpu_usage_limit
        .map(|v| format!("{v}%"))
        .unwrap_or_else(|| "100%".to_string());
    let draft_text = cfg
        .draft_model
        .as_deref()
        .map(basename_str)
        .unwrap_or_else(|| cfg.drafting.as_deref().unwrap_or("off").to_string());
    let lora_text = cfg
        .lora
        .as_deref()
        .map(|l| match cfg.lora_scale {
            Some(sc) => format!("{} (scale {sc:.2})", basename_str(l)),
            None => basename_str(l),
        })
        .unwrap_or_else(|| "off".to_string());
    let access_text = format!(
        "{} · port {} · key {} · QR {}",
        access_label(&cfg.access),
        cfg.port,
        if cfg.no_key {
            "disabled".to_string()
        } else {
            mask_key(cfg.api_key.as_deref())
        },
        if cfg.qr { "on" } else { "off" }
    );

    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            Span::styled(
                format!("{}", preset.name),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
            if state.has_ephemeral_default {
                Span::styled("  (auto-detected from local models)", Style::default().fg(C_CYAN))
            } else {
                Span::styled("", Style::default())
            },
        ]),
        Line::from(""),
        kv_line("Model", &format!("{model_text}  (family: {fam_text})"), C_ACCENT),
        kv_line(
            "Cards / VRAM",
            &format!("cap {vram_cap} · reserve {reserve} · limit {limit}"),
            Color::White,
        ),
        kv_line(
            "Context",
            &format!(
                "{} · KV {} · parallel {}",
                context_label(cfg.context),
                cfg.kv.as_deref().unwrap_or("auto"),
                cfg.parallel
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "fit".to_string())
            ),
            Color::White,
        ),
        kv_line("DSpark / Draft", &draft_text, C_CYAN),
        kv_line("LoRA Adapter", &lora_text, C_VIOLET),
        kv_line("Access / QR", &access_text, Color::White),
    ];

    let notices = cfg.validate();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Validation Notices",
        Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD),
    )));
    if notices.is_empty() {
        lines.push(Line::from(Span::styled(
            "  ✓ Ready — no warnings or errors.",
            Style::default().fg(C_ACCENT),
        )));
    } else {
        for notice in notices.iter().take(4) {
            let (icon, color) = match notice.level {
                NoticeLevel::Error => ("  ✗ ", C_RED),
                NoticeLevel::Warn => ("  ⚠ ", C_AMBER),
            };
            lines.push(Line::from(vec![
                Span::styled(icon, Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Span::styled(notice.line(), Style::default().fg(color)),
            ]));
        }
    }

    let flags = cfg.flags_text(if state.has_ephemeral_default {
        None
    } else {
        Some(&preset.name)
    });
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Generated Command",
        Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        format!("  {flags}"),
        Style::default().fg(C_BLUE),
    )));

    let para = Paragraph::new(lines)
        .block(detail_block)
        .wrap(Wrap { trim: false });
    f.render_widget(para, cols[1]);
}

fn format_gpu_card_summary(card: &GpuCard) -> String {
    let raw_name = card.name.trim();
    let (base_name, backend_tag) = if let Some(pos) = raw_name.rfind(" (") {
        if raw_name.ends_with(')') {
            (&raw_name[..pos], &raw_name[pos + 1..])
        } else {
            (raw_name, "")
        }
    } else {
        (raw_name, "")
    };
    let mem_str = if card.unified {
        "shared/unified".to_string()
    } else if card.vram_mib > 0 {
        format!("{:.1} GiB", card.vram_mib as f64 / 1024.0)
    } else {
        "shared/APU".to_string()
    };
    if backend_tag.is_empty() {
        format!("GPU[{}] {} — {}", card.index, base_name, mem_str)
    } else {
        format!(
            "GPU[{}] {} — {} {}",
            card.index, base_name, mem_str, backend_tag
        )
    }
}

fn gpu_role_label_for(card_idx: usize, cfg: &PresetConfig) -> (&'static str, Color) {
    if cfg.cpu_only {
        return ("off (cpu-only)", C_MUTED);
    }
    if let Some(ref roles) = cfg.gpu_roles {
        if let Some(role) = roles.get(&card_idx.to_string()) {
            return match role.as_str() {
                "main" => ("main", C_ACCENT),
                "helper" => ("helper", C_CYAN),
                "off" => ("off", C_MUTED),
                _ => ("auto", C_MUTED),
            };
        }
    }
    if let Some(ref gpus) = cfg.gpus {
        return if gpus.contains(&(card_idx as i32)) {
            ("active", C_ACCENT)
        } else {
            ("off", C_MUTED)
        };
    }
    if card_idx == 0 {
        ("auto/main", C_ACCENT)
    } else {
        ("auto", C_MUTED)
    }
}

fn render_detected_gpus_box(f: &mut Frame, area: Rect, state: &AppState) {
    let mut lines: Vec<Line> = Vec::new();
    if state.hardware.gpus.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No discrete GPU detected — running in CPU fallback mode.",
            Style::default().fg(C_AMBER),
        )));
    } else {
        for card in &state.hardware.gpus {
            let summary = format_gpu_card_summary(card);
            let (role, role_color) = gpu_role_label_for(card.index, &state.editor_config);
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {summary}  "),
                    Style::default().fg(Color::White),
                ),
                Span::styled(
                    format!("[{role}]"),
                    Style::default().fg(role_color).add_modifier(Modifier::BOLD),
                ),
            ]));
        }
    }
    let block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " Detected GPUs ",
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({}) ", state.hardware.gpus.len()),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_CYAN));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_extras_checklist_box(f: &mut Frame, area: Rect, state: &AppState) {
    let extras = state.extras_addons();
    let focused = state.editor_focus == EditorFocus::Extras;
    let fam_label = active_family_for_extras(&state.editor_config).unwrap_or_else(|| "all".to_string());
    let ticked_pending = extras
        .iter()
        .filter(|a| !a.installed && is_extra_ticked(&state.editor_config, a))
        .count();

    let border_color = if focused { C_CYAN } else { C_BORDER };
    let title_color = if focused { C_CYAN } else { C_BLUE };
    let mut title_spans = vec![
        Span::styled(
            format!(" Extras Add-ons Checklist ({}) ", extras.len()),
            Style::default().fg(title_color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("[family: {fam_label} · f HF LoRAs · c focus · Space tick · d/D download] "),
            Style::default().fg(C_MUTED),
        ),
    ];
    if ticked_pending > 0 {
        title_spans.push(Span::styled(
            format!("({ticked_pending} to dl) "),
            Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
        ));
    }

    let block = Block::default()
        .title(Line::from(title_spans))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let (notice_area, table_area) = if state.hf_loras_error.is_some() && inner.height > 3 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(2)])
            .split(inner);
        (Some(chunks[0]), chunks[1])
    } else {
        (None, inner)
    };

    if let (Some(narea), Some(ref err)) = (notice_area, &state.hf_loras_error) {
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("HF note: ", Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD)),
                Span::styled(err.as_str(), Style::default().fg(C_AMBER)),
            ])),
            narea,
        );
    }

    if extras.is_empty() {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "  No matching add-ons yet. Press 'f' to fetch community LoRAs from Hugging Face.",
                Style::default().fg(C_MUTED),
            ))),
            table_area,
        );
        return;
    }

    let rows: Vec<Row> = extras
        .iter()
        .enumerate()
        .map(|(idx, addon)| {
            let ticked = is_extra_ticked(&state.editor_config, addon);
            let marker = if focused && idx == state.extras_selected {
                "▸"
            } else {
                " "
            };
            let check = if ticked { "[✓]" } else { "[ ]" };
            let check_style = if ticked {
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(C_MUTED)
            };
            let type_text = if addon.from_hf {
                "hf-lora"
            } else {
                addon.kind.label()
            };
            let info = if let (Some(dl), likes) = (addon.downloads, addon.likes) {
                match likes {
                    Some(lk) => format!("↓{} ★{}", format_compact_count(dl), format_compact_count(lk)),
                    None => format!("↓{}", format_compact_count(dl)),
                }
            } else if let Some(gb) = addon.approx_gb {
                format!("{gb:.2} GB")
            } else if addon.from_hf {
                "HF repo".to_string()
            } else {
                addon.family.clone()
            };
            let (status_text, status_color) = if addon.installed {
                ("Installed", C_ACCENT)
            } else if addon.from_hf {
                ("HF", C_CYAN)
            } else {
                ("Available", C_AMBER)
            };

            Row::new(vec![
                Cell::from(marker).style(Style::default().fg(C_CYAN)),
                Cell::from(check).style(check_style),
                Cell::from(type_text).style(Style::default().fg(addon.kind.color())),
                Cell::from(addon.label.as_str()).style(
                    Style::default()
                        .fg(if ticked { Color::White } else { Color::Gray })
                        .add_modifier(if ticked { Modifier::BOLD } else { Modifier::empty() }),
                ),
                Cell::from(info).style(Style::default().fg(C_MUTED)),
                Cell::from(status_text).style(
                    Style::default()
                        .fg(status_color)
                        .add_modifier(Modifier::BOLD),
                ),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(2),
            Constraint::Length(4),
            Constraint::Length(8),
            Constraint::Min(22),
            Constraint::Length(14),
            Constraint::Length(10),
        ],
    )
    .header(
        Row::new(vec!["", "On", "Type", "Add-on", "Info", "Status"])
            .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD)),
    )
    .row_highlight_style(if focused {
        Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    });

    let mut tstate = TableState::default();
    tstate.select(Some(state.extras_selected.min(extras.len() - 1)));
    f.render_stateful_widget(table, table_area, &mut tstate);
}

fn render_known_flags_box(f: &mut Frame, area: Rect, state: &AppState) {
    let focused = state.editor_focus == EditorFocus::AdvancedFlags;
    let flags = state.filtered_known_flags();

    let border_color = if focused { C_CYAN } else { C_BORDER };
    let title_color = if focused { C_CYAN } else { C_BLUE };
    let filter_badge = match (state.adv_only_experimental, state.adv_filter.is_empty()) {
        (true, true) => " [experimental]".to_string(),
        (false, false) => format!(" [filter: {}]", state.adv_filter),
        (true, false) => format!(" [exp · filter: {}]", state.adv_filter),
        (false, true) => String::new(),
    };
    let title_hint = " (Enter Edit · Backspace Clear · a Add · x Exp · / Filter) ";
    let block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " Known Engine Flags & Env",
                Style::default().fg(title_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(filter_badge, Style::default().fg(C_AMBER)),
            Span::styled(title_hint, Style::default().fg(C_MUTED)),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color));

    if flags.is_empty() {
        let inner = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "  No flags match current filter. Press '/' to change filter or 'x' to toggle experimental.",
                Style::default().fg(C_MUTED),
            ))),
            inner,
        );
        return;
    }

    let selected = state.advanced_flag_selected.min(flags.len() - 1);
    let rows: Vec<Row> = flags
        .iter()
        .enumerate()
        .map(|(idx, &(name, desc, exp))| {
            let marker = if focused && idx == selected {
                "▸"
            } else {
                " "
            };
            let val = state
                .editor_config
                .extra
                .get(name)
                .map(|v| {
                    if v.is_empty() {
                        "on".to_string()
                    } else {
                        v.clone()
                    }
                })
                .unwrap_or_else(|| "—".to_string());
            let name_style = if exp {
                Style::default().fg(C_AMBER)
            } else {
                Style::default().fg(Color::White)
            };
            let val_style = if val == "—" {
                Style::default().fg(C_BORDER)
            } else {
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)
            };
            let label_desc = if exp {
                format!("[exp] {desc}")
            } else {
                desc.to_string()
            };
            Row::new(vec![
                Cell::from(marker).style(Style::default().fg(C_CYAN)),
                Cell::from(name).style(name_style),
                Cell::from(val).style(val_style),
                Cell::from(label_desc).style(Style::default().fg(C_MUTED)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(2),
            Constraint::Length(31),
            Constraint::Length(12),
            Constraint::Min(20),
        ],
    )
    .header(
        Row::new(vec!["", "Flag / Env", "Yours", "What it does"])
            .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD)),
    )
    .row_highlight_style(if focused {
        Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    })
    .block(block);

    let mut tstate = TableState::default();
    tstate.select(Some(selected));
    f.render_stateful_widget(table, area, &mut tstate);
}

fn render_preset_editor(f: &mut Frame, area: Rect, state: &AppState) {
    let pal = state.theme.palette();
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Length(5)])
        .split(area);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(24), Constraint::Min(40)])
        .split(vert[0]);

    // Left sidebar: exact 9 menus
    let sidebar_active = state.editor_focus == EditorFocus::Sidebar;
    let menu_items: Vec<ListItem> = MENU_TITLES
        .iter()
        .enumerate()
        .map(|(i, (_id, title))| {
            let label = format!("{}. {title}", i + 1);
            ListItem::new(Line::from(Span::raw(label)))
        })
        .collect();

    let sidebar_block = Block::default()
        .title(Span::styled(
            " 9 Menus ",
            Style::default()
                .fg(if sidebar_active { pal.accent } else { C_MUTED })
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if sidebar_active { pal.accent } else { pal.border }));

    let sidebar = List::new(menu_items)
        .block(sidebar_block)
        .highlight_style(
            Style::default()
                .bg(pal.sel_bg)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");

    let mut side_state = ListState::default();
    side_state.select(Some(state.editor_menu_idx.min(MENU_TITLES.len() - 1)));
    f.render_stateful_widget(sidebar, cols[0], &mut side_state);

    // Right pane: interactive field list for active menu
    let section = state.active_section();
    let fields_active = state.editor_focus == EditorFocus::Fields;
    let dirty_mark = if state.editor_dirty { " *" } else { "" };
    let fields_block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                format!(" {}. {} ", state.editor_menu_idx + 1, section.title),
                Style::default()
                    .fg(if fields_active { pal.success } else { Color::White })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("— {}{dirty_mark} ", state.editor_preset_name),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if fields_active { pal.success } else { pal.border }));

    let inner_area = fields_block.inner(cols[1]);
    f.render_widget(fields_block, cols[1]);

    // Menu-specific contextual panels:
    // - Menu 2 (Cards): compact live Detected GPUs box at top
    // - Menu 5 (Extras): interactive Extras Add-ons Checklist (mmproj, drafters, LoRAs + HF fetch)
    // - Menu 8 (Advanced): Known Engine Flags & Env quick reference box below fields
    let (summary_area, gpu_box_area, table_area, help_area, extra_bottom_area) =
        match state.editor_menu_idx {
            1 => {
                let gpu_rows = state.hardware.gpus.len().max(1).min(4) as u16 + 2;
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Length(gpu_rows),
                        Constraint::Min(4),
                        Constraint::Length(2),
                    ])
                    .split(inner_area);
                (chunks[0], Some(chunks[1]), chunks[2], chunks[3], None)
            }
            4 => {
                let field_h = (section.fields.len() as u16)
                    .min(inner_area.height.saturating_sub(9))
                    .max(3);
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Length(field_h),
                        Constraint::Length(2),
                        Constraint::Min(6),
                    ])
                    .split(inner_area);
                (chunks[0], None, chunks[1], chunks[2], Some(chunks[3]))
            }
            7 => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Length(4),
                        Constraint::Length(2),
                        Constraint::Min(5),
                    ])
                    .split(inner_area);
                (chunks[0], None, chunks[1], chunks[2], Some(chunks[3]))
            }
            8 => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Min(4),
                        Constraint::Length(3),
                    ])
                    .split(inner_area);
                (chunks[0], None, chunks[1], chunks[2], None)
            }
            _ => {
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([
                        Constraint::Length(1),
                        Constraint::Min(4),
                        Constraint::Length(2),
                    ])
                    .split(inner_area);
                (chunks[0], None, chunks[1], chunks[2], None)
            }
        };

    let summary_text = if state.editor_menu_idx == 0 {
        format!(
            "{}  (Enter on Model select opens Model Tree Picker; Enter on Model file/folder opens File Manager)",
            section.summary
        )
    } else {
        section.summary.to_string()
    };
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            summary_text,
            Style::default().fg(C_MUTED),
        ))),
        summary_area,
    );

    if let Some(garea) = gpu_box_area {
        render_detected_gpus_box(f, garea, state);
    }

    let rows: Vec<Row> = section
        .fields
        .iter()
        .enumerate()
        .map(|(idx, field)| {
            let value = state.editor_config.get_display(field.id);
            let kind_hint = if state.editor_menu_idx == 0 && field.id == "model" {
                "[picker]"
            } else {
                match field.kind {
                    SettingKind::Bool => "[toggle]",
                    SettingKind::Choice { .. } => "[choice]",
                    SettingKind::Int { .. } => "[int]",
                    SettingKind::Float { .. } => "[float]",
                    SettingKind::Text => "[text]",
                    SettingKind::Path => "[browse]",
                }
            };
            let label_style = if field.experimental {
                Style::default().fg(C_AMBER)
            } else {
                Style::default().fg(Color::White)
            };
            let val_style = if value == "off"
                || value == "(default)"
                || value == "(auto)"
                || value == "(none)"
                || value == "none"
            {
                Style::default().fg(C_MUTED)
            } else {
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)
            };
            let marker = if idx == state.editor_field_idx && fields_active {
                "▸"
            } else {
                " "
            };
            Row::new(vec![
                Cell::from(marker).style(Style::default().fg(C_ACCENT)),
                Cell::from(field.label).style(label_style),
                Cell::from(value).style(val_style),
                Cell::from(kind_hint).style(Style::default().fg(C_BORDER)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(2),
            Constraint::Length(24),
            Constraint::Min(18),
            Constraint::Length(10),
        ],
    )
    .row_highlight_style(Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD));

    let mut tstate = TableState::default();
    if !section.fields.is_empty() {
        tstate.select(Some(state.editor_field_idx.min(section.fields.len() - 1)));
    }
    f.render_stateful_widget(table, table_area, &mut tstate);

    let active_help = section
        .fields
        .get(state.editor_field_idx)
        .map(|fld| fld.help)
        .unwrap_or("");
    let mut help_lines = vec![Line::from(vec![
        Span::styled("Help: ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(active_help, Style::default().fg(C_MUTED)),
    ])];
    if state.editor_menu_idx == 8 {
        help_lines.push(Line::from(vec![
            Span::styled("Note: ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
            Span::styled(
                "Connect coding harnesses live after launch in Monitor [7] Connect.",
                Style::default().fg(C_MUTED),
            ),
        ]));
    }
    f.render_widget(Paragraph::new(help_lines).wrap(Wrap { trim: true }), help_area);

    if let Some(barea) = extra_bottom_area {
        if state.editor_menu_idx == 4 {
            render_extras_checklist_box(f, barea, state);
        } else if state.editor_menu_idx == 7 {
            render_known_flags_box(f, barea, state);
        }
    }

    // Bottom bar: live validation notices + command preview
    let notices = state.editor_config.validate();
    let notice_line = if let Some(first) = notices.first() {
        let color = if first.level == NoticeLevel::Error {
            C_RED
        } else {
            C_AMBER
        };
        Line::from(vec![
            Span::styled("Notice: ", Style::default().fg(color).add_modifier(Modifier::BOLD)),
            Span::styled(first.line(), Style::default().fg(color)),
            if notices.len() > 1 {
                Span::styled(
                    format!("  (+{} more)", notices.len() - 1),
                    Style::default().fg(C_MUTED),
                )
            } else {
                Span::raw("")
            },
        ])
    } else {
        Line::from(Span::styled(
            "Validation: ✓ All settings look good.",
            Style::default().fg(C_ACCENT),
        ))
    };

    let preview_line = Line::from(vec![
        Span::styled("Command: ", Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD)),
        Span::styled(
            state.editor_config.flags_text(None),
            Style::default().fg(C_BLUE),
        ),
    ]);

    let bottom_block = Block::default()
        .title(Span::styled(" Live Preview & Validation ", Style::default().fg(C_MUTED)))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));

    f.render_widget(
        Paragraph::new(vec![notice_line, preview_line])
            .block(bottom_block)
            .wrap(Wrap { trim: true }),
        vert[1],
    );
}

fn render_catalog(f: &mut Frame, area: Rect, state: &AppState) {
    let pal = state.theme.palette();
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    // Filter tabs bar: [a] All  [m] Models  [d] Drafters  [l] LoRAs  [i] Installed
    let mut tab_spans: Vec<Span> = Vec::new();
    for (idx, &flt) in CatalogFilter::ALL.iter().enumerate() {
        if idx > 0 {
            tab_spans.push(Span::styled("  ", Style::default()));
        }
        let count = state.catalog.iter().filter(|e| flt.matches(e)).count();
        let label = format!(" [{}] {} ({}) ", flt.key(), flt.label(), count);
        let style = if flt == state.catalog_filter {
            Style::default()
                .fg(Color::Black)
                .bg(pal.success)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_MUTED)
        };
        tab_spans.push(Span::styled(label, style));
    }

    let tabs_block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " Curated Models, DSpark Drafters & Harness LoRAs ",
                Style::default().fg(pal.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "(local total {}) ",
                    format_size(state.local.total_bytes())
                ),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.accent));
    f.render_widget(Paragraph::new(Line::from(tab_spans)).block(tabs_block), layout[0]);

    let filtered = state.filtered_catalog();
    let table_block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                format!(" {} ", state.catalog_filter.label()),
                Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({} shown) ", filtered.len()),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));

    let header = Row::new(vec!["ID", "Category", "Family", "Size", "Fit", "Status", "Notes"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD))
        .bottom_margin(1);

    let rows: Vec<Row> = filtered
        .iter()
        .map(|entry| {
            let status_cell = if entry.installed {
                Cell::from("Installed").style(Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))
            } else {
                Cell::from("Available").style(Style::default().fg(C_AMBER))
            };
            let fit = compute_fit_badge(entry.approx_gb, &state.hardware, entry.installed);
            let fit_cell = Cell::from(fit.as_str()).style(
                Style::default()
                    .fg(fit.color())
                    .add_modifier(Modifier::BOLD),
            );
            let size_str = entry
                .approx_gb
                .map(|g| format!("{g:.1} GB"))
                .unwrap_or_else(|| "—".to_string());
            Row::new(vec![
                Cell::from(entry.id).style(Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                Cell::from(entry.category.as_str()).style(Style::default().fg(C_BLUE)),
                Cell::from(entry.family).style(Style::default().fg(C_VIOLET)),
                Cell::from(size_str).style(Style::default().fg(C_MUTED)),
                fit_cell,
                status_cell,
                Cell::from(entry.notes).style(Style::default().fg(C_MUTED)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(22),
            Constraint::Length(10),
            Constraint::Length(14),
            Constraint::Length(9),
            Constraint::Length(10),
            Constraint::Length(11),
            Constraint::Min(20),
        ],
    )
    .header(header)
    .block(table_block)
    .row_highlight_style(Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD))
    .highlight_symbol("▸ ");

    let mut tstate = TableState::default();
    if !filtered.is_empty() {
        tstate.select(Some(state.catalog_selected.min(filtered.len() - 1)));
    }
    f.render_stateful_widget(table, layout[1], &mut tstate);
}

fn render_footer(f: &mut Frame, area: Rect, state: &AppState) {
    let hotkeys = match state.screen {
        AppScreen::Home => {
            "Enter Launch · t Test · B Bench · T Tune · p Theme · n New · e Edit · u Dup · r Ren · d Del · c Catalog · m Mon · q Quit"
        }
        AppScreen::PresetEditor => match state.editor_menu_idx {
            0 => "1..9/Tab Menu · ↑/↓ Field · Enter Picker/File Mgr · ←/→ Cycle · Backspace Reset · t Test · Ctrl+S Save · s Launch · Esc Back",
            4 => "1..9/Tab Menu · ↑/↓ Move · c Focus Checklist · Space/Enter Tick [✓] · f HF LoRAs · d Download · D Download Ticked · Ctrl+S Save · Esc Back",
            6 => "1..9/Tab Menu · ↑/↓ Field · Enter Edit/Toggle · ←/→ Cycle · B Bench · T Tune · t Test · Ctrl+S Save · s Launch · Esc Back",
            7 => "1..9/Tab Menu · ↑/↓ Move · Enter Edit · Backspace Clear · a Add · x Exp · / Filter · Ctrl+S Save · Esc Back",
            8 => "1..9/Tab Menu · ↑/↓ Field · Enter Edit · g New Key · t Toggle Key · Ctrl+S Save · s Launch · Esc Back · Monitor [7] Connect",
            _ => "1..9/Tab Menu · ↑/↓ Field · Enter Edit/Toggle · ←/→ Cycle · Backspace Reset · t Test · Ctrl+S Save · s Launch · Esc Back",
        },
        AppScreen::Catalog => {
            let selected_installed = state
                .filtered_catalog()
                .get(state.catalog_selected)
                .is_some_and(|e| e.installed);
            if selected_installed {
                "[a] All · [m] Models · [d] Drafters · [l] LoRAs · [i] Installed · ←/→ Tab · ↑/↓ Select · Enter Download · x Delete · r Refresh · Esc Back"
            } else {
                "[a] All · [m] Models · [d] Drafters · [l] LoRAs · [i] Installed · ←/→ Tab · ↑/↓ Select · Enter Download · r Refresh · Esc Back"
            }
        }
    };

    let status_line = match &state.status_msg {
        Some((msg, color)) => Line::from(Span::styled(format!(" {msg}"), Style::default().fg(*color))),
        None => Line::from(Span::styled(
            format!(" Presets file: {}", state.store.path().display()),
            Style::default().fg(C_BORDER),
        )),
    };

    let keys_line = Line::from(Span::styled(
        format!(" {hotkeys}"),
        Style::default().fg(C_MUTED),
    ));

    f.render_widget(Paragraph::new(vec![status_line, keys_line]), area);
}

fn render_modal(f: &mut Frame, area: Rect, state: &AppState) {
    let modal = &state.modal;
    let popup = centered_rect(66, 36, area);
    if !matches!(
        modal,
        AppModal::ModelPicker { .. }
            | AppModal::FileBrowser(_)
            | AppModal::ConfirmDeleteModel { .. }
    ) {
        f.render_widget(Clear, popup);
    }

    match modal {
        AppModal::None => {}
        AppModal::AddExtraFlag { buffer, error } => {
            let mut lines = vec![
                Line::from(Span::styled(
                    "Add or override an engine flag or env var (e.g. prefill=65536 or STRATA_PIN_BY_NEED=1).",
                    Style::default().fg(C_MUTED),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(buffer.as_str(), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                    Span::styled("█", Style::default().fg(C_ACCENT)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter Apply ('key=off' removes override) · Backspace Delete · Esc Cancel",
                    Style::default().fg(C_BORDER),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(C_RED))));
            }
            let block = Block::default()
                .title(Span::styled(
                    " Add Engine Flag / Env ",
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_CYAN))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
                popup,
            );
        }
        AppModal::EditExtraFlag { flag, help, buffer } => {
            let lines = vec![
                Line::from(Span::styled(help.as_str(), Style::default().fg(C_MUTED))),
                Line::from(""),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(
                        buffer.as_str(),
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("█", Style::default().fg(C_ACCENT)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter Apply (empty or 'off' removes) · Backspace Delete · Esc Cancel",
                    Style::default().fg(C_BORDER),
                )),
            ];
            let block = Block::default()
                .title(Span::styled(
                    format!(" Edit {flag} "),
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_CYAN))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
                popup,
            );
        }
        AppModal::FilterFlags { buffer } => {
            let lines = vec![
                Line::from(Span::styled(
                    "Type part of a flag name or description (empty clears filter):",
                    Style::default().fg(C_MUTED),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("/ ", Style::default().fg(C_BLUE).add_modifier(Modifier::BOLD)),
                    Span::styled(buffer.as_str(), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                    Span::styled("█", Style::default().fg(C_ACCENT)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter Apply · Esc Cancel",
                    Style::default().fg(C_BORDER),
                )),
            ];
            let block = Block::default()
                .title(Span::styled(
                    " Filter Known Engine Flags ",
                    Style::default().fg(C_BLUE).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_BLUE))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
                popup,
            );
        }
        AppModal::ModelPicker {
            selected,
            collapsed,
        } => {
            let mp_area = centered_rect(84, 78, area);
            f.render_widget(Clear, mp_area);

            let rows_data = build_model_picker_rows(&state.catalog, &state.local, collapsed);
            let outer_block = Block::default()
                .title(Line::from(vec![
                    Span::styled(
                        " Model Tree Picker ",
                        Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("({} · {}) ", state.hardware.one_line(), rows_data.len()),
                        Style::default().fg(C_MUTED),
                    ),
                ]))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_CYAN))
                .style(Style::default().bg(C_MODAL_BG));

            let inner = outer_block.inner(mp_area);
            f.render_widget(outer_block, mp_area);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(5), Constraint::Length(2)])
                .split(inner);

            let table_rows: Vec<Row> = rows_data
                .iter()
                .map(|r| {
                    if r.is_group {
                        Row::new(vec![
                            Cell::from(r.label.clone()).style(
                                Style::default()
                                    .fg(C_ACCENT)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Cell::from(""),
                            Cell::from(""),
                            Cell::from(""),
                        ])
                    } else {
                        let indent = "  ".repeat(r.depth);
                        let size_s = r
                            .size_gb
                            .map(|g| format!("{g:.1} GB"))
                            .unwrap_or_else(|| "—".to_string());
                        let fit = compute_fit_badge(r.size_gb, &state.hardware, r.installed);
                        let (st_text, st_color) = if r.installed {
                            ("Installed", C_ACCENT)
                        } else {
                            ("Download", C_AMBER)
                        };
                        Row::new(vec![
                            Cell::from(format!("{indent}{}", r.label))
                                .style(Style::default().fg(Color::White)),
                            Cell::from(size_s).style(Style::default().fg(C_MUTED)),
                            Cell::from(fit.as_str()).style(
                                Style::default()
                                    .fg(fit.color())
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Cell::from(st_text).style(
                                Style::default()
                                    .fg(st_color)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ])
                    }
                })
                .collect();

            let header = Row::new(vec!["Model / Family", "Size", "VRAM Fit", "Status"])
                .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));

            let table = Table::new(
                table_rows,
                [
                    Constraint::Min(28),
                    Constraint::Length(10),
                    Constraint::Length(11),
                    Constraint::Length(11),
                ],
            )
            .header(header)
            .row_highlight_style(Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD))
            .highlight_symbol("▸ ");

            let mut tstate = TableState::default();
            if !rows_data.is_empty() {
                tstate.select(Some((*selected).min(rows_data.len() - 1)));
            }
            f.render_stateful_widget(table, chunks[0], &mut tstate);

            let detail = rows_data
                .get(*selected)
                .map(|r| {
                    if r.is_group {
                        "Group header — Enter/←/→ expands or collapses family".to_string()
                    } else if let Some(ref lp) = r.local_path {
                        format!("{}  ·  {}", r.notes, lp)
                    } else if let Some(ref repo) = r.repo {
                        format!("{}  ·  {}", r.notes, repo)
                    } else {
                        r.notes.clone()
                    }
                })
                .unwrap_or_default();

            let selected_installed = rows_data
                .get(*selected)
                .is_some_and(|r| !r.is_group && r.installed && r.local_path.is_some());
            let picker_keys = if selected_installed {
                "↑/↓ Select · ←/→ Collapse/Expand · Enter Select · d Download · x Delete · o Custom Path · Esc Cancel"
            } else {
                "↑/↓ Select · ←/→ Collapse/Expand · Enter Select · d Download · o Custom Path · Esc Cancel"
            };
            let hint = Paragraph::new(vec![
                Line::from(Span::styled(detail, Style::default().fg(C_MUTED))),
                Line::from(Span::styled(picker_keys, Style::default().fg(C_CYAN))),
            ]);
            f.render_widget(hint, chunks[1]);
        }
        AppModal::FileBrowser(fb) => {
            let fb_area = centered_rect(84, 76, area);
            f.render_widget(Clear, fb_area);

            let outer_block = Block::default()
                .title(Line::from(vec![
                    Span::styled(
                        format!(" File Manager — {} ", fb.label),
                        Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("({}) ", fb.entries.len()),
                        Style::default().fg(C_MUTED),
                    ),
                ]))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_CYAN))
                .style(Style::default().bg(C_MODAL_BG));

            let inner = outer_block.inner(fb_area);
            f.render_widget(outer_block, fb_area);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Min(5),
                    Constraint::Length(2),
                ])
                .split(inner);

            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("Dir: ", Style::default().fg(C_MUTED)),
                    Span::styled(
                        fb.current_dir.to_string_lossy().to_string(),
                        Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
                    ),
                ])),
                chunks[0],
            );

            let table_rows: Vec<Row> = fb
                .entries
                .iter()
                .map(|entry| {
                    let lower = entry.name.to_ascii_lowercase();
                    let is_model_file = lower.ends_with(".gguf")
                        || lower.ends_with(".safetensors")
                        || lower.ends_with(".json");
                    if entry.is_parent {
                        Row::new(vec![
                            Cell::from("../").style(
                                Style::default()
                                    .fg(C_BLUE)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Cell::from("parent").style(Style::default().fg(C_MUTED)),
                            Cell::from("—").style(Style::default().fg(C_MUTED)),
                        ])
                    } else if entry.is_dir {
                        Row::new(vec![
                            Cell::from(format!("{}/", entry.name)).style(
                                Style::default()
                                    .fg(C_BLUE)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Cell::from("dir").style(Style::default().fg(C_MUTED)),
                            Cell::from("—").style(Style::default().fg(C_MUTED)),
                        ])
                    } else {
                        let name_style = if lower.ends_with(".gguf") {
                            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)
                        } else if lower.ends_with(".safetensors") || lower.ends_with(".json") {
                            Style::default().fg(C_CYAN)
                        } else {
                            Style::default().fg(Color::White)
                        };
                        let kind = if lower.ends_with(".gguf") {
                            "gguf"
                        } else if lower.ends_with(".safetensors") {
                            "safetensors"
                        } else if lower.ends_with(".json") {
                            "json"
                        } else if is_model_file {
                            "model"
                        } else {
                            "file"
                        };
                        Row::new(vec![
                            Cell::from(entry.name.clone()).style(name_style),
                            Cell::from(kind).style(Style::default().fg(C_MUTED)),
                            Cell::from(format_size(entry.size_bytes)).style(Style::default().fg(C_MUTED)),
                        ])
                    }
                })
                .collect();

            let header = Row::new(vec!["Name", "Type", "Size"])
                .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD));

            let table = Table::new(
                table_rows,
                [
                    Constraint::Min(32),
                    Constraint::Length(12),
                    Constraint::Length(12),
                ],
            )
            .header(header)
            .row_highlight_style(Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD))
            .highlight_symbol("▸ ");

            let mut tstate = TableState::default();
            if !fb.entries.is_empty() {
                tstate.select(Some(fb.selected.min(fb.entries.len() - 1)));
            }
            f.render_stateful_widget(table, chunks[1], &mut tstate);

            let msg_line = if let Some(ref err) = fb.error {
                Line::from(Span::styled(err.as_str(), Style::default().fg(C_RED)))
            } else {
                Line::from(Span::styled(fb.help.as_str(), Style::default().fg(C_MUTED)))
            };
            f.render_widget(
                Paragraph::new(vec![
                    msg_line,
                    Line::from(Span::styled(
                        "↑/↓ Move · Enter Open/Select · Backspace Up · s Select Dir · e Type Path · Esc Cancel",
                        Style::default().fg(C_CYAN),
                    )),
                ]),
                chunks[2],
            );
        }
        AppModal::TextEdit {
            label,
            help,
            buffer,
            secret,
            error,
            ..
        } => {
            let shown = if *secret && !buffer.is_empty() {
                "•".repeat(buffer.chars().count())
            } else {
                buffer.clone()
            };
            let mut lines = vec![
                Line::from(Span::styled(help.as_str(), Style::default().fg(C_MUTED))),
                Line::from(""),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(shown, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                    Span::styled("█", Style::default().fg(C_ACCENT)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter Apply · Backspace Delete · Esc Cancel (empty clears value)",
                    Style::default().fg(C_BORDER),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(C_RED))));
            }
            let block = Block::default()
                .title(Span::styled(
                    format!(" Edit: {label} "),
                    Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_CYAN))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
                popup,
            );
        }
        AppModal::PresetName {
            mode,
            buffer,
            error,
        } => {
            let title = match mode {
                NameModalMode::New => " New Preset Name ",
                NameModalMode::Rename { .. } => " Rename Preset ",
                NameModalMode::Duplicate { .. } => " Duplicate Preset As ",
            };
            let mut lines = vec![
                Line::from(Span::styled(
                    "Enter a name for this launch preset:",
                    Style::default().fg(C_MUTED),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
                    Span::styled(buffer.as_str(), Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                    Span::styled("█", Style::default().fg(C_ACCENT)),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter Confirm · Esc Cancel",
                    Style::default().fg(C_BORDER),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err.as_str(), Style::default().fg(C_RED))));
            }
            let block = Block::default()
                .title(Span::styled(
                    title,
                    Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_ACCENT))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
                popup,
            );
        }
        AppModal::ConfirmDeleteModel {
            label,
            shards,
            size_bytes,
            is_symlink,
            symlink_target,
            ..
        } => {
            let modal_area = centered_rect(if *is_symlink { 68 } else { 58 }, 28, area);
            f.render_widget(Clear, modal_area);
            let mut lines = vec![Line::from("")];
            if *is_symlink {
                let target_disp = symlink_target
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<unknown>".to_string());
                lines.push(Line::from(Span::styled(
                    format!("'{label}' is a symlink -> {target_disp}"),
                    Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
                )));
                if *size_bytes > 0 {
                    lines.push(Line::from(Span::styled(
                        format!("Target size: {}", format_size(*size_bytes)),
                        Style::default().fg(C_MUTED),
                    )));
                }
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "[s] Remove symlink only (keep target) · [a] Delete symlink & target · [n/Esc] Cancel",
                    Style::default().fg(C_MUTED),
                )));
            } else {
                lines.push(Line::from(Span::styled(
                    format!("Delete '{label}' ({})? [y/N]", format_size(*size_bytes)),
                    Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
                )));
                if shards.len() > 1 {
                    lines.push(Line::from(Span::styled(
                        format!("Includes all {} matching shard files in this directory.", shards.len()),
                        Style::default().fg(C_MUTED),
                    )));
                }
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "[y] Delete · [n/Esc] Cancel",
                    Style::default().fg(C_MUTED),
                )));
            }
            let block = Block::default()
                .title(Span::styled(
                    " Delete Local Model ",
                    Style::default().fg(C_RED).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_RED))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines)
                    .block(block)
                    .alignment(Alignment::Center)
                    .wrap(Wrap { trim: true }),
                modal_area,
            );
        }
        AppModal::ConfirmDelete { name } => {
            let lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    format!("Delete preset '{name}'?"),
                    Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "y / Enter Confirm delete · n / Esc Cancel",
                    Style::default().fg(C_MUTED),
                )),
            ];
            let block = Block::default()
                .title(Span::styled(
                    " Confirm Delete ",
                    Style::default().fg(C_RED).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(C_RED))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines)
                    .block(block)
                    .alignment(Alignment::Center)
                    .wrap(Wrap { trim: true }),
                centered_rect(50, 24, area),
            );
        }
        AppModal::TestResult { report } => {
            let modal_area = centered_rect(76, 62, area);
            f.render_widget(Clear, modal_area);

            let (verdict_label, verdict_color) = if report.error.is_some() {
                (" CHECK FAILED ", C_RED)
            } else if report.ready {
                (" READY TO LAUNCH ", C_ACCENT)
            } else {
                (" WARNING ", C_AMBER)
            };

            let model_disp = if report.model_path.is_empty() {
                "(not set)".to_string()
            } else {
                basename_str(&report.model_path)
            };
            let vram_line = match (report.footprint_mib, report.vram_budget_mib) {
                (Some(fp), Some(bud)) if bud > 0 => {
                    format!("{fp} MiB / {bud} MiB ({:.1}%)", fp as f64 / bud as f64 * 100.0)
                }
                (Some(fp), _) => format!("{fp} MiB / unknown budget"),
                _ => "--".to_string(),
            };
            let (offload_text, offload_color) = match (report.cpu_expert_offload, report.experts_total) {
                (Some(false), Some(tot)) => (format!("No ({tot}/{tot} GPU)"), C_ACCENT),
                (Some(false), None) => ("No (all experts on GPU)".to_string(), C_ACCENT),
                (Some(true), Some(tot)) => (
                    format!("Yes — warning: partial CPU offload ({tot} total experts)"),
                    C_AMBER,
                ),
                (Some(true), None) => ("Yes — warning: CPU expert offload enabled".to_string(), C_AMBER),
                (None, _) => ("--".to_string(), C_MUTED),
            };

            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        verdict_label,
                        Style::default()
                            .fg(Color::Black)
                            .bg(verdict_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  preset: {}", report.preset_name),
                        Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                kv_line("Model", &model_disp, Color::White),
                kv_line(
                    "Context",
                    &format!("{} ({})", report.context, context_label(Some(report.context))),
                    C_CYAN,
                ),
                kv_line("Footprint/VRAM", &vram_line, Color::White),
                kv_line("CPU offload", &offload_text, offload_color),
                kv_line(
                    "Reserve / Limit",
                    &format!(
                        "{} MiB reserve · {}% duty limit",
                        report.vram_reserve_mib.map(|v| v.to_string()).unwrap_or_else(|| "auto".to_string()),
                        report.gpu_usage_limit.map(|v| v.to_string()).unwrap_or_else(|| "100".to_string()),
                    ),
                    C_MUTED,
                ),
            ];

            if report.mmapped.is_some() || report.load_ms.is_some() {
                lines.push(kv_line(
                    "Load / mmap",
                    &format!(
                        "{} · mmap {}",
                        report.load_ms.as_deref().unwrap_or("--"),
                        match report.mmapped {
                            Some(true) => "on",
                            Some(false) => "off",
                            None => "--",
                        }
                    ),
                    C_MUTED,
                ));
            }
            if let Some(ref note) = report.engine_note {
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    Span::styled("  Note: ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(note.as_str(), Style::default().fg(Color::White)),
                ]));
            }
            if let Some(ref err) = report.error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!("  Error: {err}"),
                    Style::default().fg(C_RED).add_modifier(Modifier::BOLD),
                )));
            }
            if !report.notices.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "  Validation notices:",
                    Style::default().fg(C_AMBER).add_modifier(Modifier::BOLD),
                )));
                for (lvl, msg) in &report.notices {
                    let (tag, col) = match lvl {
                        NoticeLevel::Warn => ("WARN", C_AMBER),
                        NoticeLevel::Error => ("ERR ", C_RED),
                    };
                    lines.push(Line::from(vec![
                        Span::styled(format!("    [{tag}] "), Style::default().fg(col).add_modifier(Modifier::BOLD)),
                        Span::styled(msg.as_str(), Style::default().fg(col)),
                    ]));
                }
            }

            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "  Enter / Esc Close",
                Style::default().fg(C_BORDER),
            )));

            let block = Block::default()
                .title(Span::styled(
                    " Pre-Launch Test (--show-plan) ",
                    Style::default().fg(verdict_color).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(verdict_color))
                .style(Style::default().bg(C_MODAL_BG));
            f.render_widget(
                Paragraph::new(lines).block(block).wrap(Wrap { trim: false }),
                modal_area,
            );
        }
    }
}

fn kv_line<'a>(key: &'a str, val: &str, val_color: Color) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("  {key:<16} "), Style::default().fg(C_MUTED)),
        Span::styled(val.to_string(), Style::default().fg(val_color)),
    ])
}

fn preset_model_label(cfg: &PresetConfig) -> String {
    if let Some(ref mp) = cfg.model_path {
        basename_str(mp)
    } else if let Some(ref m) = cfg.model {
        m.clone()
    } else {
        "(not set)".to_string()
    }
}

fn basename_str(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}

// ---------------------------------------------------------------------------
// Tests (TestBackend rendering & interaction across all 3 screens + 9 menus)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::Category;
    use crate::tui_catalog::LocalAsset;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;

    fn sample_hardware() -> HardwareSummary {
        HardwareSummary {
            gpu_name: "AMD Radeon RX 7900 XTX (ROCm/HIP)".to_string(),
            vendor: "amd".to_string(),
            vram_mib: 24576,
            ram_mib: 65536,
            disk_free_gb: Some(120.0),
            unified: false,
            avx2: true,
            gpus: vec![
                GpuCard {
                    index: 0,
                    vendor: "amd".to_string(),
                    name: "AMD Radeon RX 9060 XT (ROCm/HIP)".to_string(),
                    vram_mib: 16384,
                    unified: false,
                },
                GpuCard {
                    index: 1,
                    vendor: "amd".to_string(),
                    name: "AMD Radeon Graphics (ROCm/HIP)".to_string(),
                    vram_mib: 0,
                    unified: false,
                },
            ],
        }
    }

    fn sample_local_assets() -> LocalAssets {
        LocalAssets {
            roots: vec![PathBuf::from("/models")],
            models: vec![LocalAsset {
                name: "MiniCPM5-15B-A2.5B-Q4_K_M.gguf".to_string(),
                category: Category::Models,
                format: "gguf".to_string(),
                path: PathBuf::from("/models/MiniCPM5-15B-A2.5B-Q4_K_M.gguf"),
                bytes: 9 * 1024 * 1024 * 1024,
                family: Some("minicpm5".to_string()),
                lora_rank: None,
                lora_alpha: None,
                base_model: None,
            }],
            drafters: vec![LocalAsset {
                name: "MiniCPM5-DSpark.gguf".to_string(),
                category: Category::Drafters,
                format: "gguf".to_string(),
                path: PathBuf::from("/models/MiniCPM5-DSpark.gguf"),
                bytes: 512 * 1024 * 1024,
                family: Some("minicpm5".to_string()),
                lora_rank: None,
                lora_alpha: None,
                base_model: None,
            }],
            loras: Vec::new(),
        }
    }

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

    fn make_state() -> AppState {
        let store_path = std::env::temp_dir().join(format!(
            "strust-tui-app-test-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&store_path);
        AppState::new(
            PresetStore::empty(store_path),
            sample_hardware(),
            sample_local_assets(),
        )
    }

    #[test]
    fn renders_home_with_auto_detected_minicpm5_preset() {
        let state = make_state();
        assert!(state.has_ephemeral_default);
        assert_eq!(state.presets.len(), 1);
        assert_eq!(state.presets[0].name, "MiniCPM5-15B-A2.5B");
        assert!(state.presets[0]
            .config
            .draft_model
            .as_deref()
            .unwrap()
            .contains("DSpark"));

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("Native Rust Launcher"));
        assert!(text.contains("MiniCPM5-15B-A2.5B"));
        assert!(text.contains("Saved Presets"));
        assert!(text.contains("Preset Summary"));
        assert!(text.contains("Generated Command"));
        assert!(text.contains("Enter Launch"));
    }

    #[test]
    fn renders_preset_editor_for_all_9_menus_and_handles_editing() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);
        assert_eq!(state.screen, AppScreen::PresetEditor);
        assert_eq!(MENU_TITLES.len(), 9);

        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();

        for (idx, (_id, title)) in MENU_TITLES.iter().enumerate() {
            let digit = (b'1' + idx as u8) as char;
            handle_key_event(
                &mut state,
                KeyEvent::new(KeyCode::Char(digit), KeyModifiers::NONE),
            );
            assert_eq!(state.editor_menu_idx, idx);
            terminal.draw(|f| render_app_frame(f, &state)).unwrap();
            let text = buffer_text(&terminal);
            assert!(
                text.contains(&format!("{}. {title}", idx + 1)),
                "missing menu title {title} in rendered frame"
            );
        }

        // Test Tab cycling wraps around from menu 9 -> menu 1.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(state.editor_menu_idx, 0);

        // Test Shift+Tab wraps back to menu 9 (Access).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        assert_eq!(state.editor_menu_idx, 8);

        // Open Access menu, navigate to port, open inline edit modal, set 9001.
        state.editor_field_idx = 2; // port
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::TextEdit { .. }));
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        assert!(buffer_text(&terminal).contains("Edit: "));
        // Clear existing "8080" and type "9001".
        for _ in 0..4 {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        }
        for c in "9001".chars() {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert_eq!(state.editor_config.port, 9001);

        // Clean up temp file after Ctrl+S save check.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
        assert!(!state.editor_dirty);
        assert_eq!(state.store.get("MiniCPM5-15B-A2.5B").unwrap().config.port, 9001);
        let _ = std::fs::remove_file(state.store.path());
    }

    #[test]
    fn renders_catalog_screen_with_local_status() {
        let mut state = make_state();
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(state.screen, AppScreen::Catalog);
        assert!(!state.catalog.is_empty());

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("CATALOG & DOWNLOADS"));
        assert!(text.contains("Curated Models, DSpark Drafters & Harness LoRAs"));
        assert!(text.contains("minicpm5-q4"));
        assert!(text.contains("Available") || text.contains("Installed"));
        assert!(text.contains("[a] All"));
        assert!(text.contains("[m] Models"));
        assert!(text.contains("[d] Drafters"));
        assert!(text.contains("[l] LoRAs"));
        assert!(text.contains("[i] Installed"));
        assert!(text.contains("Fit"));

        // Switch through category filter tabs.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        assert_eq!(state.catalog_filter, CatalogFilter::Models);
        assert!(state.filtered_catalog().iter().all(|e| e.category == Category::Models));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(state.catalog_filter, CatalogFilter::Drafters);
        assert!(state.filtered_catalog().iter().all(|e| e.category == Category::Drafters));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        assert_eq!(state.catalog_filter, CatalogFilter::Loras);
        assert!(state.filtered_catalog().iter().all(|e| e.category == Category::Loras));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert_eq!(state.catalog_filter, CatalogFilter::Installed);
        assert!(state.filtered_catalog().iter().all(|e| e.installed));
    }

    #[test]
    fn menu1_model_tree_picker_and_download_action() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);
        assert_eq!(state.editor_menu_idx, 0);

        // Field 0 is `model`, field 1 is `model_path` -> Enter opens ModelPicker.
        state.editor_field_idx = 0;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::ModelPicker { .. }));

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("Model Tree Picker"));
        assert!(text.contains("VRAM Fit"));
        assert!(text.contains("Installed") || text.contains("Download"));
        assert!(text.contains("Enter Select · d Download"));
        assert!(!text.contains("Enter Select Installed"));

        // Find a non-installed curated entry and verify `d` triggers DownloadAndSelect.
        let rows = build_model_picker_rows(&state.catalog, &state.local, &BTreeSet::new());
        let non_inst_idx = rows
            .iter()
            .position(|r| !r.is_group && !r.installed && r.curated_id.is_some())
            .expect("expected at least one non-installed curated model");
        let target_row = rows[non_inst_idx].clone();
        if let AppModal::ModelPicker { selected, .. } = &mut state.modal {
            *selected = non_inst_idx;
        }
        let act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(matches!(act, PendingAction::DownloadAndSelect { .. }));

        // Re-open ModelPicker and verify `Enter` selects the un-downloaded model directly
        // with `model_path = None` and sets `family` so Menu 5 Extras shows its add-ons.
        state.modal = AppModal::ModelPicker {
            selected: non_inst_idx,
            collapsed: BTreeSet::new(),
        };
        let enter_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(enter_act, PendingAction::None));
        assert!(matches!(state.modal, AppModal::None));
        assert_eq!(state.editor_config.family.as_deref(), Some(target_row.family.as_str()));
        assert_eq!(state.editor_config.model.as_deref(), target_row.curated_id.as_deref());
        assert!(state.editor_config.model_path.is_none());
        let status_msg = state.status_msg.as_ref().map(|(s, _)| s.as_str()).unwrap_or("");
        assert!(status_msg.contains("will download on launch"), "unexpected status: {status_msg}");
    }

    #[test]
    fn prepare_launch_assets_detects_missing_model_and_hf_extras_and_resolves_local() {
        let local = sample_local_assets();

        // Missing catalog model + `hf:` extras + non-installed catalog ID extra.
        let mut cfg = PresetConfig::default();
        cfg.family = Some("qwen4".to_string());
        cfg.model = Some("qwen4-compact".to_string());
        cfg.model_path = None;
        cfg.draft_model = Some("hf:example/qwen4-draft".to_string());
        cfg.vision_mmproj = Some("dsv41-vision".to_string());
        cfg.lora = Some("hf:example/qwen4-lora".to_string());

        let (changed, missing) = prepare_launch_assets(&mut cfg, &local);
        assert!(!changed);
        assert_eq!(missing.len(), 4);
        assert_eq!(missing[0].field, LaunchAssetField::Model);
        assert_eq!(missing[0].download_id, "qwen4-compact");
        assert_eq!(missing[1].field, LaunchAssetField::DraftModel);
        assert_eq!(missing[1].download_id, "example/qwen4-draft");
        assert_eq!(missing[2].field, LaunchAssetField::VisionMmproj);
        assert_eq!(missing[2].download_id, "dsv41-vision");
        assert_eq!(missing[3].field, LaunchAssetField::Lora);
        assert_eq!(missing[3].download_id, "example/qwen4-lora");

        // When a catalog model IS present locally (even with model_path = None), resolve without downloading.
        let mut local_with_id = local;
        local_with_id.models.push(LocalAsset {
            name: "MiniCPM5-15B-A2.5B-Q4_K_M.gguf".to_string(),
            category: Category::Models,
            format: "gguf".to_string(),
            path: PathBuf::from("/models/minicpm5-q4/MiniCPM5-15B-A2.5B-Q4_K_M.gguf"),
            bytes: 9 * 1024 * 1024 * 1024,
            family: Some("minicpm5".to_string()),
            lora_rank: None,
            lora_alpha: None,
            base_model: None,
        });
        let mut cfg_local = PresetConfig::default();
        cfg_local.model = Some("minicpm5-q4".to_string());
        cfg_local.model_path = None;
        cfg_local.lora = Some("auto".to_string());
        let (changed_local, missing_local) = prepare_launch_assets(&mut cfg_local, &local_with_id);
        assert!(changed_local);
        assert!(missing_local.is_empty());
        assert_eq!(
            cfg_local.model_path.as_deref(),
            Some("/models/minicpm5-q4/MiniCPM5-15B-A2.5B-Q4_K_M.gguf")
        );
    }

    #[test]
    fn menu2_cards_shows_detected_gpus_and_menu9_shows_connect_note() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);

        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();

        // Menu 2: Cards
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let cards_text = buffer_text(&terminal);
        assert!(cards_text.contains("Detected GPUs"));
        assert!(cards_text.contains("GPU[0] AMD Radeon RX 9060 XT"));
        assert!(cards_text.contains("16.0 GiB"));
        assert!(cards_text.contains("GPU[1] AMD Radeon Graphics"));

        // Menu 9: Access omits harness field/snippet and points to Monitor [7] Connect.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE));
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let access_text = buffer_text(&terminal);
        assert!(!access_text.contains("Connect harness"));
        assert!(!access_text.contains("Connection Snippet"));
        assert!(!access_text.contains("a Apply Config"));
        assert!(access_text.contains("Connect coding harnesses live after launch in Monitor [7] Connect"));

        // Generate API key hotkey (`g`) and toggle off (`t`).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        assert!(state.editor_config.api_key.as_deref().is_some_and(|k| k.starts_with("sk-strata-")));
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(state.editor_config.api_key.is_none());
    }

    #[test]
    fn menu8_advanced_flags_navigate_edit_inline_and_clear() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);

        // Open Menu 8 (Advanced) on first top field (Extra flags / env).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE));
        assert_eq!(state.editor_menu_idx, 7);
        assert_eq!(state.editor_focus, EditorFocus::Fields);
        assert_eq!(state.editor_field_idx, 0);

        // Arrow down to last top field (`Dry run`, idx 2), then down into Known Engine Flags & Env.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.editor_field_idx, 2);
        assert_eq!(state.editor_focus, EditorFocus::Fields);

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.editor_focus, EditorFocus::AdvancedFlags);
        assert_eq!(state.advanced_flag_selected, 0);

        // Arrow up from row 0 returns to last top field (`Dry run`).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(state.editor_focus, EditorFocus::Fields);
        assert_eq!(state.editor_field_idx, 2);

        // Arrow back down into Known Engine Flags & Env and move to `--temperature`.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(state.editor_focus, EditorFocus::AdvancedFlags);
        let temp_idx = KNOWN_EXTRA_FLAGS
            .iter()
            .position(|&(name, _, _)| name == "--temperature")
            .expect("--temperature in KNOWN_EXTRA_FLAGS");
        for _ in 0..temp_idx {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(state.advanced_flag_selected, temp_idx);

        // Press Enter to open inline edit modal for `--temperature`, type `0.3`, submit.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            &state.modal,
            AppModal::EditExtraFlag { flag, buffer, .. }
                if flag == "--temperature" && buffer.is_empty()
        ));
        for c in "0.3".chars() {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert_eq!(
            state.editor_config.extra.get("--temperature").map(String::as_str),
            Some("0.3")
        );

        // Render and verify scrolled table shows `--temperature`, `0.3`, and key hints.
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("Enter Edit · Backspace Clear · a Add · x Exp · / Filter"));
        assert!(text.contains("--temperature"));
        assert!(text.contains("0.3"));

        // Re-opening Enter pre-fills the existing value `0.3`; Esc cancels without change.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            &state.modal,
            AppModal::EditExtraFlag { flag, buffer, .. }
                if flag == "--temperature" && buffer == "0.3"
        ));
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(
            state.editor_config.extra.get("--temperature").map(String::as_str),
            Some("0.3")
        );

        // Pressing Backspace clears `--temperature` immediately.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert!(!state.editor_config.extra.contains_key("--temperature"));
    }

    #[test]
    fn menu8_advanced_add_flag_modal_and_filter() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE));
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::AddExtraFlag { .. }));
        for c in "prefill=4096".chars() {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            state.editor_config.extra.get("--prefill").map(String::as_str),
            Some("4096")
        );

        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("Known Engine Flags & Env"));
        assert!(text.contains("--prefill"));
        assert!(text.contains("4096"));
    }

    #[test]
    fn compute_fit_badge_classifies_all_tiers() {
        let mut hw = sample_hardware();
        hw.vram_mib = 16384; // 16 GiB VRAM, 64 GiB RAM, 120 GB free disk
        assert_eq!(compute_fit_badge(Some(9.12), &hw, false), FitBadge::Fits);
        assert_eq!(compute_fit_badge(Some(15.97), &hw, false), FitBadge::Tight);
        assert_eq!(compute_fit_badge(Some(24.0), &hw, false), FitBadge::Offload);
        assert_eq!(compute_fit_badge(Some(90.0), &hw, true), FitBadge::WontFit);
        assert_eq!(compute_fit_badge(None, &hw, false), FitBadge::Unknown);
    }

    #[test]
    fn prelaunch_test_hotkey_and_modal_render() {
        let mut state = make_state();
        // Home screen `t` triggers PendingAction::TestPreset.
        let act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(matches!(act, PendingAction::TestPreset { .. }));

        // PresetEditor Menu 1 `t` also triggers PendingAction::TestPreset.
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);
        let act2 = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(matches!(act2, PendingAction::TestPreset { .. }));

        // Parse READY --show-plan JSON
        let ready_json = r#"{
            "model": "/models/MiniCPM5-15B-A2.5B-Q4_K_M.gguf",
            "layers": 32,
            "dense_layers": 2,
            "experts": 144,
            "mmapped": true,
            "load_ms": 42.5,
            "footprint_mib": 9120,
            "vram_budget_mib": 14512,
            "vram_reserve_mib": 1792,
            "cpu_expert_offload": false,
            "gpu_usage_limit": 85,
            "note": "All experts fit in VRAM."
        }"#;
        let report = parse_show_plan_json(&p.name, &p.config, Some("/engines/strata-minicpm5".into()), ready_json);
        assert!(report.ready);
        assert_eq!(report.experts_total, Some(4320));
        assert_eq!(report.cpu_expert_offload, Some(false));

        state.modal = AppModal::TestResult { report };
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("READY TO LAUNCH"));
        assert!(text.contains("9120 MiB / 14512 MiB"));
        assert!(text.contains("No (4320/4320 GPU)"));

        // Dismiss modal with Esc.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));

        // Parse WARNING --show-plan JSON (CPU expert offload = true).
        let warn_json = r#"{
            "model": "/models/MiniCPM5-15B-A2.5B-Q8_0.gguf",
            "layers": 32,
            "dense_layers": 2,
            "experts": 144,
            "footprint_mib": 16200,
            "vram_budget_mib": 14512,
            "cpu_expert_offload": true
        }"#;
        let warn_report = parse_show_plan_json(&p.name, &p.config, None, warn_json);
        assert!(!warn_report.ready);
        state.modal = AppModal::TestResult { report: warn_report };
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let warn_text = buffer_text(&terminal);
        assert!(warn_text.contains("WARNING"));
        assert!(warn_text.contains("partial CPU offload"));
    }

    #[test]
    fn menu5_extras_checklist_renders_toggles_and_parses_hf_loras() {
        let mut state = make_state();
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);
        // Set family to qwen4 so mmproj (qwen4-vision), drafter (qwen4-mtp), and LoRAs all appear.
        state.editor_config.family = Some("qwen4".to_string());
        state.editor_config.vision = None;
        state.editor_config.vision_mmproj = None;
        state.editor_config.draft_model = None;
        state.editor_config.drafting = None;
        state.editor_config.lora = None;

        // Parse live HF community LoRA JSON and attach to state.
        let hf_json = r#"[
            {"id": "community/Qwen4-Coding-LoRA", "downloads": 1540, "likes": 42},
            {"id": "org/qwen4-fast-lora", "downloads": 230, "likes": 7},
            {"id": "invalid-no-slash", "downloads": 99}
        ]"#;
        let parsed = parse_hf_lora_search_json(hf_json, "qwen4", &state.local).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].downloads, Some(1540));
        assert_eq!(parsed[0].likes, Some(42));
        assert!(parsed[0].from_hf);
        assert!(parse_hf_lora_search_json("{bad json", "qwen4", &state.local).is_err());
        state.hf_loras = parsed;

        // Switch to Menu 5 (Extras).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
        assert_eq!(state.editor_menu_idx, 4);

        // Press `f` -> FetchHfLoras action.
        let fetch_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        assert!(matches!(fetch_act, PendingAction::FetchHfLoras { ref family } if family == "qwen4"));

        // Focus checklist via `c`.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(state.editor_focus, EditorFocus::Extras);

        let extras = state.extras_addons();
        let mm_idx = extras.iter().position(|a| a.kind == ExtraKind::Mmproj).expect("mmproj entry");
        let dr_idx = extras.iter().position(|a| a.kind == ExtraKind::Drafter && !a.installed).expect("drafter entry");
        let hf_idx = extras.iter().position(|a| a.from_hf).expect("hf lora entry");

        // Toggle mmproj on with Space.
        state.extras_selected = mm_idx;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert_eq!(state.editor_config.vision.as_deref(), Some("on"));
        assert!(state
            .editor_config
            .vision_mmproj
            .as_deref()
            .unwrap()
            .starts_with("hf:"));

        // Toggle drafter on with Enter.
        state.extras_selected = dr_idx;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(state.editor_config.drafting.as_deref(), Some("on"));
        assert!(state
            .editor_config
            .draft_model
            .as_deref()
            .unwrap()
            .starts_with("hf:"));

        // Toggle live HF community LoRA on with Space.
        state.extras_selected = hf_idx;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert_eq!(
            state.editor_config.lora.as_deref(),
            Some("hf:community/Qwen4-Coding-LoRA")
        );

        // `d` downloads selected non-installed HF LoRA.
        let dl_one = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(matches!(dl_one, PendingAction::DownloadExtra(ref a) if a.download_id == "community/Qwen4-Coding-LoRA"));

        // `D` downloads all ticked non-installed add-ons (mmproj + drafter + HF LoRA = 3).
        let dl_all = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT));
        match dl_all {
            PendingAction::DownloadTickedExtras(items) => assert_eq!(items.len(), 3),
            other => panic!("expected DownloadTickedExtras, got {other:?}"),
        }

        // Render Menu 5 and verify UI contains title, fields, checklist, [✓], and HF stats.
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let text = buffer_text(&terminal);
        assert!(text.contains("5. Extras"));
        assert!(text.contains("Extras Add-ons Checklist"));
        assert!(text.contains("[✓]"));
        assert!(text.contains("mmproj"));
        assert!(text.contains("drafter"));
        assert!(text.contains("community/Qwen4-Coding-LoRA"));
        assert!(text.contains("↓1.5k ★42"));

        // Untick HF LoRA clears `lora`.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(state.editor_config.lora.is_none());

        // Custom/empty family falls back to all curated add-ons.
        let all_extras = build_extras_addons(&state.catalog, &state.local, &[], Some("custom"));
        assert!(all_extras.iter().any(|a| a.kind == ExtraKind::Mmproj));
        assert!(all_extras.iter().any(|a| a.kind == ExtraKind::Sidecar));
        assert!(all_extras.iter().any(|a| a.kind == ExtraKind::Drafter));
        assert!(all_extras.iter().any(|a| a.kind == ExtraKind::Lora));

        // Sidecar add-ons (vision/mmproj, engram, PLE) are excluded from Menu 1 Model Tree Picker
        // and included in Menu 5 Extras for their matching model families.
        let picker_rows = build_model_picker_rows(&state.catalog, &state.local, &BTreeSet::new());
        let picker_ids: BTreeSet<&str> = picker_rows
            .iter()
            .filter_map(|r| r.curated_id.as_deref())
            .collect();
        for sidecar_id in [
            "qwen4-vision",
            "qwen4-ple-q4",
            "qwen4-ple-q8",
            "dsv41-vision",
            "dsv41-vision-bf16",
            "dsv41-engram-iq4",
            "dsv41-engram-q8",
            "hy4-vision",
            "hy4-engram-q8",
            "ling32-vision",
            "nemochonk-vision",
            "inkling2-vision",
        ] {
            assert!(
                !picker_ids.contains(sidecar_id),
                "sidecar {sidecar_id} must not appear in Model Tree Picker"
            );
        }
        for base_id in ["dsv41-gsq-iq1-s", "dsv41-official", "hy4-sq-64", "qwen4-balanced"] {
            assert!(
                picker_ids.contains(base_id),
                "base model {base_id} must remain in Model Tree Picker"
            );
        }

        let dsv41_extras = build_extras_addons(&state.catalog, &state.local, &[], Some("deepseek41"));
        assert!(dsv41_extras.iter().any(|a| a.download_id == "dsv41-vision" && a.kind == ExtraKind::Mmproj));
        assert!(dsv41_extras.iter().any(|a| a.download_id == "dsv41-engram-iq4" && a.kind == ExtraKind::Sidecar));
        assert!(dsv41_extras.iter().any(|a| a.download_id == "dsv41-engram-q8" && a.kind == ExtraKind::Sidecar));
        assert!(dsv41_extras.iter().any(|a| a.download_id == "dsv41-dspark" && a.kind == ExtraKind::Drafter));
        assert!(
            !dsv41_extras.iter().any(|a| a.label.contains("MiniCPM5")),
            "local minicpm5 drafter must not appear under deepseek41"
        );

        let hy4_extras = build_extras_addons(&state.catalog, &state.local, &[], Some("hy4-flash"));
        assert!(hy4_extras.iter().any(|a| a.download_id == "hy4-vision" && a.kind == ExtraKind::Mmproj));
        assert!(hy4_extras.iter().any(|a| a.download_id == "hy4-engram-q8" && a.kind == ExtraKind::Sidecar));

        let qwen4_extras = build_extras_addons(&state.catalog, &state.local, &[], Some("qwen4"));
        assert!(qwen4_extras.iter().any(|a| a.download_id == "qwen4-vision" && a.kind == ExtraKind::Mmproj));
        assert!(qwen4_extras.iter().any(|a| a.download_id == "qwen4-ple-q4" && a.kind == ExtraKind::Sidecar));
        assert!(qwen4_extras.iter().any(|a| a.download_id == "qwen4-ple-q8" && a.kind == ExtraKind::Sidecar));
        assert!(qwen4_extras.iter().any(|a| a.download_id == "qwen4-mtp" && a.kind == ExtraKind::Drafter));

        // Ticking qwen4-ple-q4 must not also mark qwen4-ple-q8 as ticked (they share a repo).
        let ple_q4 = qwen4_extras.iter().find(|a| a.download_id == "qwen4-ple-q4").unwrap();
        let ple_q8 = qwen4_extras.iter().find(|a| a.download_id == "qwen4-ple-q8").unwrap();
        let mut sc_cfg = PresetConfig::default();
        assert!(toggle_extra_addon(&mut sc_cfg, ple_q4));
        assert!(is_extra_ticked(&sc_cfg, ple_q4));
        assert!(!is_extra_ticked(&sc_cfg, ple_q8));
        assert!(!toggle_extra_addon(&mut sc_cfg, ple_q4));
        assert!(!is_extra_ticked(&sc_cfg, ple_q4));

        // apply_downloaded_extra resolves local path after download.
        let mut local_after = sample_local_assets();
        local_after.loras.push(LocalAsset {
            name: "Qwen4-Coding-LoRA".to_string(),
            category: Category::Loras,
            format: "peft".to_string(),
            path: PathBuf::from("/models/Qwen4-Coding-LoRA"),
            bytes: 128 * 1024 * 1024,
            family: Some("qwen4".to_string()),
            lora_rank: Some(16),
            lora_alpha: Some(32.0),
            base_model: None,
        });
        let hf_addon = &state.hf_loras[0];
        let resolved = apply_downloaded_extra(&mut state.editor_config, &local_after, hf_addon);
        assert_eq!(resolved.as_deref(), Some("/models/Qwen4-Coding-LoRA"));
        assert_eq!(state.editor_config.lora.as_deref(), Some("/models/Qwen4-Coding-LoRA"));

        // Switching model family clears stale family-specific extras fields
        // and auto-ticks default recommended add-ons for the new model family.
        state.editor_config.family = Some("minicpm5".to_string());
        state.editor_config.draft_model = Some("/models/MiniCPM5-DSpark.gguf".to_string());
        state.editor_config.vision_mmproj = Some("/models/MiniCPM5-mmproj.gguf".to_string());
        state.editor_config.lora = Some("/models/MiniCPM5-lora.gguf".to_string());
        let dsv41_row = picker_rows
            .iter()
            .find(|r| r.curated_id.as_deref() == Some("dsv41-gsq-iq1-s"))
            .unwrap()
            .clone();
        apply_model_picker_selection(&mut state, &dsv41_row);
        assert_eq!(state.editor_config.family.as_deref(), Some("deepseek41"));
        assert!(state.editor_config.lora.is_none());
        assert_eq!(
            state.editor_config.vision_mmproj.as_deref(),
            Some("hf:dsv41-vision")
        );
        assert_eq!(
            state.editor_config.draft_model.as_deref(),
            Some("hf:dsv41-dspark")
        );
    }

    #[test]
    fn end_to_end_new_preset_nemochonk_file_manager_and_delete() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_root = std::env::temp_dir().join(format!(
            "strust-tui-e2e-{}-{nanos}",
            std::process::id()
        ));
        let sub_dir = temp_root.join("custom");
        fs::create_dir_all(&sub_dir).unwrap();
        let temp_model = sub_dir.join("NemoChonk-Local-Test.gguf");
        fs::write(&temp_model, vec![7u8; 4096]).unwrap();

        let store_path = temp_root.join("presets.json");
        let mut local = sample_local_assets();
        local.roots = vec![temp_root.clone()];
        local.models.push(LocalAsset {
            name: "NemoChonk-Local-Test.gguf".to_string(),
            category: Category::Models,
            format: "gguf".to_string(),
            path: temp_model.clone(),
            bytes: 4096,
            family: Some("nemochonk".to_string()),
            lora_rank: None,
            lora_alpha: None,
            base_model: None,
        });
        let mut state = AppState::new(PresetStore::empty(store_path), sample_hardware(), local);

        // 1. From Home, press `n` (New Preset) -> type name -> Enter.
        // Verify model AND model_path are None (no stale MiniCPM5 path!).
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::PresetName { .. }));
        for c in "NemoChonk-Test".chars() {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(state.screen, AppScreen::PresetEditor);
        assert_eq!(state.editor_config.model, None);
        assert_eq!(state.editor_config.model_path, None);
        assert_eq!(state.editor_config.family, None);

        // 2. In Menu 1 (`1. Model`), Enter on `Model select` (field 0) opens Model Tree Picker
        // and selects `nemochonk-gsq-iq3-xxs`.
        assert_eq!(state.editor_menu_idx, 0);
        state.editor_field_idx = 0;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::ModelPicker { .. }));
        let rows = build_model_picker_rows(&state.catalog, &state.local, &BTreeSet::new());
        let nemo_idx = rows
            .iter()
            .position(|r| r.curated_id.as_deref() == Some("nemochonk-gsq-iq3-xxs"))
            .expect("nemochonk-gsq-iq3-xxs must exist in Model Tree Picker");
        if let AppModal::ModelPicker { selected, .. } = &mut state.modal {
            *selected = nemo_idx;
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert_eq!(
            state.editor_config.model.as_deref(),
            Some("nemochonk-gsq-iq3-xxs")
        );
        assert_eq!(state.editor_config.family.as_deref(), Some("nemochonk"));

        // 3. Switch to Menu 5 (`Extras`) -> verify `nemochonk-gsq-vision` and `nemochonk-gsq-mtp`
        // are automatically ticked `[✓]`!
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
        assert_eq!(state.editor_menu_idx, 4);
        let extras = state.extras_addons();
        let vision = extras
            .iter()
            .find(|a| a.download_id == "nemochonk-gsq-vision")
            .expect("nemochonk-gsq-vision missing from Extras");
        let mtp = extras
            .iter()
            .find(|a| a.download_id == "nemochonk-gsq-mtp")
            .expect("nemochonk-gsq-mtp missing from Extras");
        assert!(is_extra_ticked(&state.editor_config, vision));
        assert!(is_extra_ticked(&state.editor_config, mtp));
        let backend = TestBackend::new(120, 38);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let extras_frame = buffer_text(&terminal);
        assert!(extras_frame.contains("[✓]"));
        assert!(extras_frame.contains("nemochonk-gsq-vision"));
        assert!(extras_frame.contains("nemochonk-gsq-mtp"));

        // 4. Verify `prepare_launch_assets` cleanly queues model + ticked default add-ons for launch.
        let mut launch_cfg = state.editor_config.clone();
        let (_changed, missing) = prepare_launch_assets(&mut launch_cfg, &state.local);
        let missing_ids: BTreeSet<&str> = missing.iter().map(|m| m.download_id.as_str()).collect();
        assert!(missing_ids.contains("nemochonk-gsq-iq3-xxs"));
        assert!(missing_ids.contains("nemochonk-gsq-vision"));
        assert!(missing_ids.contains("nemochonk-gsq-mtp"));

        // 5. Switch back to Menu 1 -> move to `Model file / folder` -> press Enter ->
        // verify File Manager modal opens (NOT Model Tree Picker!), navigate into `custom/`,
        // select `NemoChonk-Local-Test.gguf`, and verify `model_path` updates.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        let model_path_idx = state
            .active_section()
            .fields
            .iter()
            .position(|f| f.id == "model_path")
            .expect("model_path field missing");
        state.editor_field_idx = model_path_idx;
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            matches!(state.modal, AppModal::FileBrowser(_)),
            "Enter on model_path must open File Manager, not Model Tree Picker"
        );
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        assert!(buffer_text(&terminal).contains("File Manager"));
        if let AppModal::FileBrowser(ref mut fb) = state.modal {
            fb.enter_dir(temp_root.clone());
            let dir_idx = fb
                .entries
                .iter()
                .position(|e| e.is_dir && e.name == "custom")
                .expect("custom subdir missing");
            fb.selected = dir_idx;
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        if let AppModal::FileBrowser(ref mut fb) = state.modal {
            assert_eq!(fb.current_dir, sub_dir);
            let file_idx = fb
                .entries
                .iter()
                .position(|e| !e.is_dir && e.name == "NemoChonk-Local-Test.gguf")
                .expect("temp gguf missing");
            fb.selected = file_idx;
        }
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert_eq!(
            state.editor_config.model_path.as_deref(),
            Some(temp_model.to_string_lossy().as_ref())
        );

        // 6. Test Model Deletion in Model Tree Picker (`x` -> confirm `y`).
        state.editor_field_idx = 0; // model
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::ModelPicker { .. }));
        let rows_del = build_model_picker_rows(&state.catalog, &state.local, &BTreeSet::new());
        let local_idx = rows_del
            .iter()
            .position(|r| !r.is_group && r.local_path.as_deref() == Some(temp_model.to_string_lossy().as_ref()))
            .expect("temp local model must appear as installed in Model Tree Picker");
        if let AppModal::ModelPicker { selected, .. } = &mut state.modal {
            *selected = local_idx;
        }
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        assert!(buffer_text(&terminal).contains("x Delete"));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::ConfirmDeleteModel { .. }));
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let confirm_text = buffer_text(&terminal);
        assert!(confirm_text.contains("Delete 'NemoChonk-Local-Test.gguf'"));
        assert!(confirm_text.contains("[y/N]"));

        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(!temp_model.exists(), "deleted model file must be removed from disk");
        assert!(
            state.editor_config.model_path.is_none(),
            "model_path pointing to deleted file must be cleared"
        );
        assert!(
            !state
                .local
                .models
                .iter()
                .any(|m| m.path == temp_model),
            "inventory must refresh and drop deleted model"
        );

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn home_and_tuning_bench_tune_and_theme_hotkeys() {
        let mut state = make_state();
        assert_eq!(state.theme, TuiTheme::StrataCyan);

        // Home `B` triggers RunBench, `T` triggers RunTune, lowercase `t` stays TestPreset.
        let bench_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT));
        assert!(matches!(bench_act, PendingAction::RunBench { .. }));
        let tune_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('T'), KeyModifiers::SHIFT));
        assert!(matches!(tune_act, PendingAction::RunTune { .. }));
        let test_act = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(matches!(test_act, PendingAction::TestPreset { .. }));

        // Home `p` cycles through all 9 themes and wraps back to Strata Cyan.
        let mut seen = Vec::new();
        for _ in 0..TuiTheme::ALL.len() {
            handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
            seen.push(state.theme);
        }
        assert_eq!(seen.len(), 9);
        assert!(seen.contains(&TuiTheme::Amoled));
        assert!(seen.contains(&TuiTheme::Gruvbox));
        assert_eq!(state.theme, TuiTheme::StrataCyan);

        // Render Home header and confirm theme badge appears.
        let backend = TestBackend::new(140, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let home_text = buffer_text(&terminal);
        assert!(home_text.contains("[Theme: Strata Cyan]"));
        assert!(home_text.contains("B Bench"));
        assert!(home_text.contains("T Tune"));
        assert!(home_text.contains("p Theme"));

        // Menu 7 (Tuning): `B` and `T` trigger RunBench and RunTune.
        let p = state.selected_preset().unwrap().clone();
        state.open_editor_for_existing(&p);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE));
        let m7_bench = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT));
        assert!(matches!(m7_bench, PendingAction::RunBench { .. }));
        let m7_tune = handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('T'), KeyModifiers::SHIFT));
        assert!(matches!(m7_tune, PendingAction::RunTune { .. }));

        // Menu 9 (Access): footer points to Monitor [7] Connect and no longer shows `a Apply Config`.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE));
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let m9_text = buffer_text(&terminal);
        assert!(!m9_text.contains("a Apply Config"));
        assert!(m9_text.contains("Monitor [7] Connect"));
    }

    #[test]
    fn auto_tune_launch_guard_and_args_builder() {
        let mut p = Preset::new("Preset 23", PresetConfig::default());
        p.config.tune = "skip".to_string();
        assert_eq!(should_auto_tune_on_launch(&p), None);

        p.config.tune = "quick".to_string();
        assert_eq!(should_auto_tune_on_launch(&p), Some("quick"));

        p.config.tune = "thorough".to_string();
        assert_eq!(should_auto_tune_on_launch(&p), Some("thorough"));

        p.tuned_at = Some("2026-12-23 10:00:00".to_string());
        assert_eq!(should_auto_tune_on_launch(&p), None);

        let args = build_tune_run_args(
            "/models/m.gguf",
            "Preset 23",
            "quick",
            Some("/models/d.gguf"),
            Some(4000),
        );
        let strs: Vec<String> = args.iter().map(|s| s.to_string_lossy().to_string()).collect();
        assert!(strs.windows(2).any(|w| w == ["tune", "run"]));
        assert!(strs.windows(2).any(|w| w == ["--model", "/models/m.gguf"]));
        assert!(strs.windows(2).any(|w| w == ["--preset", "Preset 23"]));
        assert!(strs.windows(2).any(|w| w == ["--mode", "quick"]));
        assert!(strs.contains(&"--apply".to_string()));
        assert!(strs.windows(2).any(|w| w == ["--draft", "/models/d.gguf"]));
        assert!(strs.windows(2).any(|w| w == ["--vram-reserve-mib", "4000"]));

        let banner = format_tune_banner("quick", "Preset 23", "/models/m.gguf", "0", 15);
        assert_eq!(
            banner,
            "Strust Auto-Tune (quick) — Preset: Preset 23 | Model: m.gguf | GPU: 0 | Leave RAM: 15%"
        );
    }

    #[cfg(unix)]
    #[test]
    fn confirm_delete_model_symlink_keys_s_vs_a_vs_cancel() {
        let dir = std::env::temp_dir().join(format!(
            "strust_tui_symlink_del_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        // Case 1: 'n' cancels and leaves both intact.
        let target_cancel = dir.join("real-cancel.gguf");
        let link_cancel = dir.join("link-cancel.gguf");
        fs::write(&target_cancel, b"keep-both").unwrap();
        std::os::unix::fs::symlink(&target_cancel, &link_cancel).unwrap();

        let mut state = make_state();
        state.modal = open_confirm_delete_model(link_cancel.clone(), "link-cancel.gguf", None);
        let backend = TestBackend::new(140, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_app_frame(f, &state)).unwrap();
        let rendered = buffer_text(&terminal);
        assert!(rendered.contains("is a symlink ->"));
        assert!(rendered.contains("[s] Remove symlink only (keep target)"));
        assert!(rendered.contains("[a] Delete symlink & target"));
        assert!(rendered.contains("[n/Esc] Cancel"));

        // Pressing 'y' on a symlink must NOT delete anything.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::ConfirmDeleteModel { .. }));
        assert!(downloads::is_symlink_path(&link_cancel));
        assert!(target_cancel.exists());

        // Pressing 'n' cancels cleanly.
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert!(downloads::is_symlink_path(&link_cancel));
        assert!(target_cancel.exists());

        // Case 2: 's' removes only the symlink and preserves the target file.
        state.editor_config.model_path = Some(link_cancel.to_string_lossy().to_string());
        state.modal = open_confirm_delete_model(link_cancel.clone(), "link-cancel.gguf", None);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert!(!downloads::is_symlink_path(&link_cancel));
        assert!(target_cancel.exists());
        assert!(state.editor_config.model_path.is_none());

        // Case 3: 'a' deletes both symlink and target file.
        let target_all = dir.join("real-all.gguf");
        let link_all = dir.join("link-all.gguf");
        fs::write(&target_all, b"delete-both").unwrap();
        std::os::unix::fs::symlink(&target_all, &link_all).unwrap();

        state.editor_config.model_path = Some(link_all.to_string_lossy().to_string());
        state.modal = open_confirm_delete_model(link_all.clone(), "link-all.gguf", None);
        handle_key_event(&mut state, KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert!(matches!(state.modal, AppModal::None));
        assert!(!downloads::is_symlink_path(&link_all));
        assert!(!target_all.exists());
        assert!(state.editor_config.model_path.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_picker_filters_non_primary_cleans_labels_and_deduplicates() {
        assert_eq!(
            clean_local_model_label("Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf"),
            "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S"
        );
        assert_eq!(
            clean_local_model_label("MiniCPM5-15B-A2.5B-Q8_0.gguf"),
            "MiniCPM5-15B-A2.5B-Q8_0"
        );
        assert_eq!(
            clean_local_model_label("Custom-Model-00001-of-00004.SAFETENSORS"),
            "Custom-Model"
        );
        assert_eq!(
            clean_local_model_label("Packed-Model.strata"),
            "Packed-Model"
        );

        for excluded in [
            "mmproj-DeepSeek-V4.1-Flash-1214-BF16.gguf",
            "mtp-Qwen4.gguf",
            "dmtp-Qwen4.gguf",
            "dspark-MiniCPM5-15B.gguf",
            "dflash-Muse-Glimmer-1.5-30B-Q4_K.gguf",
            "ngram-table.gguf",
            "engram-DeepSeek-V4.1-IQ4.gguf",
            "qwen4-ple-q8.gguf",
            "qwen4-coding-lora.gguf",
            "adapter_model.safetensors",
            "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00002-of-00002.gguf",
            "DeepSeek-V4.1-00003-of-00005.gguf",
        ] {
            assert!(
                is_non_primary_local_model(excluded, Path::new(excluded)),
                "{excluded} should be classified as non-primary"
            );
        }
        for allowed in [
            "MiniCPM5-15B-A2.5B-Q8_0.gguf",
            "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf",
            "Simple-7B-Q4_K_M.gguf",
            "Explore-8B-Q8_0.gguf",
        ] {
            assert!(
                !is_non_primary_local_model(allowed, Path::new(allowed)),
                "{allowed} should remain selectable as primary model"
            );
        }

        let make_asset = |name: &str, path: &str, family: Option<&str>| LocalAsset {
            name: name.to_string(),
            category: Category::Models,
            format: "gguf".to_string(),
            path: PathBuf::from(path),
            bytes: 1024 * 1024 * 1024,
            family: family.map(ToString::to_string),
            lora_rank: None,
            lora_alpha: None,
            base_model: None,
        };

        let matched_path = "/models/minicpm5-q8/MiniCPM5-15B-A2.5B-Q8_0.gguf";
        let local = LocalAssets {
            roots: vec![PathBuf::from("/models")],
            models: vec![
                make_asset("mmproj-Qwen3.8-BF16.gguf", "/models/mmproj-Qwen3.8-BF16.gguf", Some("qwen38")),
                make_asset("mtp-Qwen4.gguf", "/models/mtp-Qwen4.gguf", Some("qwen4")),
                make_asset("engram-DeepSeek-V4.1-IQ4.gguf", "/models/engram-DeepSeek-V4.1-IQ4.gguf", Some("deepseek41")),
                make_asset(
                    "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00002-of-00002.gguf",
                    "/models/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00002-of-00002.gguf",
                    Some("qwen38"),
                ),
                make_asset(
                    "MiniCPM5-15B-A2.5B-Q8_0.gguf",
                    matched_path,
                    Some("minicpm5"),
                ),
                make_asset(
                    "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf",
                    "/models/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf",
                    Some("qwen38"),
                ),
                make_asset(
                    "Custom-Flash-IQ3_S-00001-of-00002.gguf",
                    "/models/Custom-Flash-IQ3_S-00001-of-00002.gguf",
                    None,
                ),
            ],
            drafters: Vec::new(),
            loras: Vec::new(),
        };

        let catalog = vec![
            CuratedEntry {
                id: "minicpm5-q8",
                category: Category::Models,
                repo: "openbmb/MiniCPM5-15B-A2.5B-GGUF",
                family: "minicpm5",
                family_title: "MiniCPM5".to_string(),
                group: "minicpm5".to_string(),
                group_title: "MiniCPM5".to_string(),
                default_file: Some("MiniCPM5-15B-A2.5B-Q8_0.gguf"),
                approx_gb: Some(15.0),
                harness: Some("strata"),
                format: "gguf",
                notes: "MiniCPM5 Q8_0",
                vision: false,
                installed: true,
            },
            CuratedEntry {
                id: "qwen38-gsq-iq3-s",
                category: Category::Models,
                repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
                family: "qwen38",
                family_title: "Qwen3.8".to_string(),
                group: "qwen3.8".to_string(),
                group_title: "Qwen3.8".to_string(),
                default_file: Some("Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf"),
                approx_gb: Some(32.0),
                harness: Some("strata"),
                format: "gguf",
                notes: "Qwen3.8 IQ3_S",
                vision: false,
                installed: true,
            },
        ];

        let rows = build_model_picker_rows(&catalog, &local, &BTreeSet::new());
        let model_rows: Vec<&ModelPickerRow> = rows.iter().filter(|r| !r.is_group).collect();

        // Excluded sidecars and secondary shard must not appear.
        for bad in [
            "mmproj-Qwen3.8-BF16.gguf",
            "mtp-Qwen4.gguf",
            "engram-DeepSeek-V4.1-IQ4.gguf",
            "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00002-of-00002.gguf",
        ] {
            assert!(
                !model_rows.iter().any(|r| r.local_path.as_deref().is_some_and(|p| p.ends_with(bad))),
                "non-primary file {bad} must be excluded from Model Tree Picker"
            );
        }

        // Curated installed entry matches `matched_path` with NO duplicate raw local row.
        let matching_rows: Vec<&&ModelPickerRow> = model_rows
            .iter()
            .filter(|r| r.local_path.as_deref() == Some(matched_path))
            .collect();
        assert_eq!(matching_rows.len(), 1, "must deduplicate curated + local row for same path");
        assert_eq!(matching_rows[0].curated_id.as_deref(), Some("minicpm5-q8"));
        assert!(matching_rows[0].installed);

        // Deduplication also works when matched by literal default_file (without entry.id in path).
        let qwen_path = "/models/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-00001-of-00002.gguf";
        let qwen_rows: Vec<&&ModelPickerRow> = model_rows
            .iter()
            .filter(|r| r.local_path.as_deref() == Some(qwen_path))
            .collect();
        assert_eq!(qwen_rows.len(), 1, "must deduplicate default_file match + local row");
        assert_eq!(qwen_rows[0].curated_id.as_deref(), Some("qwen38-gsq-iq3-s"));
        assert!(qwen_rows[0].installed);

        // Unmatched local primary shard displays clean label while keeping full local_path.
        let custom_row = model_rows
            .iter()
            .find(|r| r.local_path.as_deref() == Some("/models/Custom-Flash-IQ3_S-00001-of-00002.gguf"))
            .expect("primary local shard must appear in Model Tree Picker");
        assert_eq!(custom_row.label, "Custom-Flash-IQ3_S");
    }

    #[test]
    fn trunk_files_excluded_from_model_picker() {
        for excluded in [
            "trunk40-GSQ-RCO-IQ3_XXS.gguf",
            "trunk-layer-0.gguf",
            "Model-trunk.gguf",
        ] {
            assert!(
                is_non_primary_local_model(excluded, Path::new(excluded)),
                "{excluded} must be filtered as non-primary"
            );
        }

        let trunk_path = "/models/qwen4-35b-a3b/trunk40-GSQ-RCO-IQ3_XXS.gguf";
        let local = LocalAssets {
            roots: vec![PathBuf::from("/models")],
            models: vec![LocalAsset {
                name: "trunk40-GSQ-RCO-IQ3_XXS.gguf".to_string(),
                category: Category::Models,
                format: "gguf".to_string(),
                path: PathBuf::from(trunk_path),
                bytes: 1024 * 1024,
                family: Some("qwen4".to_string()),
                lora_rank: None,
                lora_alpha: None,
                base_model: None,
            }],
            drafters: Vec::new(),
            loras: Vec::new(),
        };
        let rows = build_model_picker_rows(&[], &local, &BTreeSet::new());
        assert!(
            !rows
                .iter()
                .any(|r| r.local_path.as_deref() == Some(trunk_path)),
            "trunk40-GSQ-RCO-IQ3_XXS.gguf must not appear in Model Tree Picker"
        );
    }

    #[test]
    fn reuses_sibling_mmproj_without_redownloading() {
        let unique = format!(
            "strust-sibling-mmproj-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique).join("qwen4-35b-a3b");
        fs::create_dir_all(&dir).unwrap();
        let model_file = dir.join("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf");
        let mmproj_file = dir.join("mmproj-BF16.gguf");
        let mmproj_done = dir.join("mmproj-BF16.gguf.done");
        fs::write(&model_file, b"model").unwrap();
        fs::write(&mmproj_file, b"mmproj").unwrap();
        fs::write(&mmproj_done, b"done").unwrap();

        let expected_mmproj = mmproj_file.to_string_lossy().to_string();
        let local = LocalAssets {
            roots: vec![dir.parent().unwrap().to_path_buf()],
            models: vec![LocalAsset {
                name: "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf".to_string(),
                category: Category::Models,
                format: "gguf".to_string(),
                path: model_file.clone(),
                bytes: 5,
                family: Some("qwen4".to_string()),
                lora_rank: None,
                lora_alpha: None,
                base_model: None,
            }],
            drafters: Vec::new(),
            loras: Vec::new(),
        };

        // 1. `find_installed_path_for_extra` resolves sibling mmproj*.gguf directly.
        assert_eq!(
            find_installed_path_for_extra(
                &local,
                "qwen4-gsq-vision",
                "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
                Some(&model_file),
            ),
            Some(expected_mmproj.clone())
        );

        // 2. `apply_default_addons_for_model` selects the sibling file, not `hf:...`.
        let catalog = curated_entries_with_local(&local);
        let mut cfg = PresetConfig::default();
        cfg.family = Some("qwen4".to_string());
        cfg.model = Some("qwen4-gsq-iq3-xxs".to_string());
        cfg.model_path = Some(model_file.to_string_lossy().to_string());
        let ticked = apply_default_addons_for_model(
            &mut cfg,
            &catalog,
            &local,
            "qwen4",
            Some("qwen4-gsq-iq3-xxs"),
        );
        assert_eq!(ticked, 1);
        assert_eq!(cfg.vision.as_deref(), Some("on"));
        assert_eq!(cfg.vision_mmproj.as_deref(), Some(expected_mmproj.as_str()));

        // 3. `prepare_launch_assets` resolves `hf:qwen4-gsq-vision` and `qwen4-gsq-vision`
        // to the sibling mmproj*.gguf with no download queued.
        for raw_ref in ["hf:qwen4-gsq-vision", "qwen4-gsq-vision"] {
            let mut launch_cfg = PresetConfig::default();
            launch_cfg.family = Some("qwen4".to_string());
            launch_cfg.model = Some("qwen4-gsq-iq3-xxs".to_string());
            launch_cfg.model_path = Some(model_file.to_string_lossy().to_string());
            launch_cfg.vision_mmproj = Some(raw_ref.to_string());
            let (changed, missing) = prepare_launch_assets(&mut launch_cfg, &local);
            assert!(changed, "expected {raw_ref} to resolve to sibling mmproj");
            assert!(
                missing.is_empty(),
                "must not queue download when sibling mmproj exists (got {missing:?})"
            );
            assert_eq!(
                launch_cfg.vision_mmproj.as_deref(),
                Some(expected_mmproj.as_str())
            );
            assert_eq!(launch_cfg.vision.as_deref(), Some("on"));
        }

        // 4. Folder `model_path` also resolves sibling mmproj*.gguf.
        let mut dir_cfg = PresetConfig::default();
        dir_cfg.model_path = Some(dir.to_string_lossy().to_string());
        dir_cfg.vision_mmproj = Some("hf:qwen4-gsq-vision".to_string());
        let (changed, missing) = prepare_launch_assets(&mut dir_cfg, &local);
        assert!(changed);
        assert!(missing.is_empty());
        assert_eq!(dir_cfg.vision_mmproj.as_deref(), Some(expected_mmproj.as_str()));

        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn no_cross_family_iq3_xxs_false_installed_match() {
        let make_asset = |name: &str, path: &str, family: Option<&str>| LocalAsset {
            name: name.to_string(),
            category: Category::Models,
            format: "gguf".to_string(),
            path: PathBuf::from(path),
            bytes: 1024 * 1024,
            family: family.map(ToString::to_string),
            lora_rank: None,
            lora_alpha: None,
            base_model: None,
        };

        let qwen4_path = "/models/qwen4-35b-a3b/Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf";
        let trunk_path = "/models/qwen4-35b-a3b/trunk40-GSQ-RCO-IQ3_XXS.gguf";
        let local_with_family = LocalAssets {
            roots: vec![PathBuf::from("/models")],
            models: vec![
                make_asset("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf", qwen4_path, Some("qwen4")),
                make_asset("trunk40-GSQ-RCO-IQ3_XXS.gguf", trunk_path, None),
            ],
            drafters: Vec::new(),
            loras: Vec::new(),
        };
        let local_inferred_family = LocalAssets {
            roots: vec![PathBuf::from("/models")],
            models: vec![
                make_asset("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf", qwen4_path, None),
                make_asset("trunk40-GSQ-RCO-IQ3_XXS.gguf", trunk_path, None),
            ],
            drafters: Vec::new(),
            loras: Vec::new(),
        };

        let foreign_entry = CuratedEntry {
            id: "iq3-xxs",
            category: Category::Models,
            repo: "example/Other-Model-GGUF",
            family: "nemochonk",
            family_title: "NemoChonk".to_string(),
            group: "nemochonk".to_string(),
            group_title: "NemoChonk".to_string(),
            default_file: None,
            approx_gb: Some(20.0),
            harness: Some("strata"),
            format: "gguf",
            notes: "Foreign iq3-xxs entry",
            vision: false,
            installed: false,
        };
        let qwen4_entry = CuratedEntry {
            id: "qwen4-gsq-iq3-xxs",
            category: Category::Models,
            repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
            family: "qwen4",
            family_title: "Qwen4".to_string(),
            group: "qwen4".to_string(),
            group_title: "Qwen4".to_string(),
            default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"),
            approx_gb: Some(15.0),
            harness: Some("strata"),
            format: "gguf",
            notes: "Qwen4 GSQ IQ3_XXS",
            vision: true,
            installed: false,
        };
        let other_iq3_entries = [
            ("nemochonk-gsq-iq3-xxs", "nemochonk"),
            ("inkling2-gsq-iq3-xxs", "inkling2"),
            ("glimmer-gsq-iq3-xxs", "glimmer"),
            ("qwen38-iq3-xxs", "qwen38"),
        ];

        for local in [&local_with_family, &local_inferred_family] {
            assert_eq!(
                find_installed_path_for_model_entry(local, &foreign_entry),
                None,
                "qwen4/trunk iq3-xxs must not falsely match a different family's iq3-xxs entry"
            );
            for (id, fam) in other_iq3_entries {
                let entry = CuratedEntry {
                    id,
                    family: fam,
                    ..foreign_entry.clone()
                };
                assert_eq!(find_installed_path_for_model_entry(local, &entry), None);
            }
            assert_eq!(
                find_installed_path_for_model_entry(local, &qwen4_entry),
                Some(qwen4_path.to_string())
            );
        }
    }
}
