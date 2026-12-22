//! Native Rust `ratatui` interactive launcher TUI (`AppScreen::Home`, `PresetEditor`, `Catalog`).
//!
//! Completes the 1:1 port of Python `strata_cli/launch/screens.py` by connecting:
//! - `tui_store`: persistent `~/.config/strata/presets.json` store
//! - `tui_catalog`: local GGUF/DSpark/LoRA scan, hardware summary, and curated downloads catalog
//! - `tui_settings`: the exact 9 configuration menus and recommend-never-force validation
//! - `tui_monitor`: seamless handoff from launching a preset to the live 4-tab monitor dashboard

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Stdout, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;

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

use crate::downloads;
use crate::tui_catalog::{
    curated_entries_with_local, detect_hardware_summary, format_size, scan_local_assets,
    CuratedEntry, HardwareSummary, LocalAssets,
};
use crate::tui_monitor::{run_tui_monitor, MonitorLaunchConfig};
use crate::tui_settings::{
    access_label, context_label, host_for, mask_key, NoticeLevel, PresetConfig, SettingKind,
    SettingSection, MENU_TITLES,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameModalMode {
    New,
    Rename { old_name: String },
    Duplicate { source_name: String },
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
    PresetName {
        mode: NameModalMode,
        buffer: String,
        error: Option<String>,
    },
    ConfirmDelete {
        name: String,
    },
}

#[derive(Debug, Clone)]
pub enum PendingAction {
    None,
    LaunchPreset(Preset),
    DownloadEntry { id: String, repo: String },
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

    // Catalog state
    pub catalog_selected: usize,

    // Shared modal & status banner
    pub modal: AppModal,
    pub status_msg: Option<(String, Color)>,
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
            catalog_selected: 0,
            modal: AppModal::None,
            status_msg: None,
        };
        state.sync_presets_from_store(None);
        state
    }

    pub fn load_live() -> Self {
        let hardware = detect_hardware_summary();
        let local = scan_local_assets();
        let store = match PresetStore::load() {
            Ok(s) => s,
            Err(err) => {
                let path = crate::tui_store::presets_path();
                let mut state = Self::new(PresetStore::empty(path), hardware, local);
                state.set_status(format!("Preset store warning: {err}"), C_AMBER);
                return state;
            }
        };
        Self::new(store, hardware, local)
    }

    pub fn refresh_local_inventory(&mut self) {
        self.local = scan_local_assets();
        self.catalog = curated_entries_with_local(&self.local);
        if self.presets.is_empty() || self.has_ephemeral_default {
            self.sync_presets_from_store(None);
        }
        if self.catalog_selected >= self.catalog.len() && !self.catalog.is_empty() {
            self.catalog_selected = self.catalog.len() - 1;
        }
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
        self.modal = AppModal::None;
        self.screen = AppScreen::PresetEditor;
        self.set_status(
            format!("Editing '{}' — 1..9 or Tab switches menus, Enter/←/→ edits", preset.name),
            C_MUTED,
        );
    }

    pub fn open_editor_for_new(&mut self, name: String) {
        let mut cfg = build_default_preset(&self.local)
            .map(|p| p.config)
            .unwrap_or_default();
        if cfg.family.is_none() && cfg.model_path.is_none() {
            cfg.family = Some("minicpm5".to_string());
        }
        self.editor_preset_name = name.trim().to_string();
        self.editor_original_name = None;
        self.editor_config = cfg;
        self.editor_menu_idx = 0;
        self.editor_field_idx = 0;
        self.editor_focus = EditorFocus::Fields;
        self.editor_dirty = true;
        self.modal = AppModal::None;
        self.screen = AppScreen::PresetEditor;
        self.set_status(
            format!("New preset '{}' — configure the 9 menus, then Ctrl+S or s to save", self.editor_preset_name),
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
        KeyCode::Char('d') | KeyCode::Char('D') => {
            if let Some(preset) = state.selected_preset().cloned() {
                state.modal = AppModal::ConfirmDelete { name: preset.name };
            }
            PendingAction::None
        }
        KeyCode::Char('c') | KeyCode::Char('C') => {
            state.screen = AppScreen::Catalog;
            state.set_status(
                "Catalog & Downloads — Enter downloads selected entry, Esc returns Home",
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
        _ => PendingAction::None,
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
                    state.editor_field_idx = (state.editor_field_idx + 1) % len;
                }
            }
            PendingAction::None
        }
        KeyCode::Backspace => {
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
                    SettingKind::Text
                    | SettingKind::Path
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
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
            state.screen = AppScreen::Home;
            state.set_status("Returned to Presets.", C_MUTED);
            PendingAction::None
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if !state.catalog.is_empty() {
                state.catalog_selected = if state.catalog_selected == 0 {
                    state.catalog.len() - 1
                } else {
                    state.catalog_selected - 1
                };
            }
            PendingAction::None
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if !state.catalog.is_empty() {
                state.catalog_selected = (state.catalog_selected + 1) % state.catalog.len();
            }
            PendingAction::None
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            state.refresh_local_inventory();
            state.set_status("Refreshed local model inventory.", C_ACCENT);
            PendingAction::None
        }
        KeyCode::Enter => {
            if let Some(entry) = state.catalog.get(state.catalog_selected) {
                PendingAction::DownloadEntry {
                    id: entry.id.to_string(),
                    repo: entry.repo.to_string(),
                }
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

/// Spawn `strust serve` with piped stdout/stderr and hand off the terminal to the live Monitor TUI.
pub fn launch_preset_with_monitor(preset: &Preset) -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("strust launch: failed to resolve current executable: {err}");
            return ExitCode::from(1);
        }
    };
    let mut serve_args = vec![OsString::from("serve")];
    serve_args.extend(preset.config.build_serve_args());

    let mut cmd = Command::new(&exe);
    cmd.args(&serve_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("strust launch: failed to spawn server process: {err}");
            return ExitCode::from(1);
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

    let url = monitor_url_for_config(&preset.config);
    let api_key = if preset.config.no_key {
        None
    } else {
        preset.config.api_key.clone()
    };
    let title = format!("Strust — {}", preset.name);

    run_tui_monitor(MonitorLaunchConfig {
        url,
        api_key,
        title,
        preset_name: Some(preset.name.clone()),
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
                let code = launch_preset_with_monitor(&preset);
                state.refresh_local_inventory();
                state.screen = AppScreen::Home;
                let color = if code == ExitCode::SUCCESS {
                    C_ACCENT
                } else {
                    C_AMBER
                };
                state.set_status(
                    format!("Monitor closed for '{}' ({code:?}).", preset.name),
                    color,
                );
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
        render_modal(f, area, &state.modal);
    }
}

fn render_header(f: &mut Frame, area: Rect, state: &AppState) {
    let screen_tag = match state.screen {
        AppScreen::Home => "PRESETS",
        AppScreen::PresetEditor => "EDITOR · 9 MENUS",
        AppScreen::Catalog => "CATALOG & DOWNLOADS",
    };

    let title_line = Line::from(vec![
        Span::styled(
            format!(" Strust v{} ", state.version),
            Style::default().fg(Color::Black).bg(C_ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " — Native Rust Launcher  ",
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("[{screen_tag}]"),
            Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
        ),
    ]);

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
            Style::default().fg(C_BORDER),
        ),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));

    let para = Paragraph::new(vec![title_line, hw_line]).block(block);
    f.render_widget(para, area);
}

fn render_home(f: &mut Frame, area: Rect, state: &AppState) {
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
            Span::styled(" Saved Presets ", Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD)),
            Span::styled(format!("({}) ", state.presets.len()), Style::default().fg(C_MUTED)),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_CYAN));

    let list = List::new(items)
        .block(list_block)
        .highlight_style(
            Style::default()
                .bg(C_SEL_BG)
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
            Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_BORDER));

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

fn render_preset_editor(f: &mut Frame, area: Rect, state: &AppState) {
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
                .fg(if sidebar_active { C_CYAN } else { C_MUTED })
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if sidebar_active { C_CYAN } else { C_BORDER }));

    let sidebar = List::new(menu_items)
        .block(sidebar_block)
        .highlight_style(
            Style::default()
                .bg(C_SEL_BG)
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
                    .fg(if fields_active { C_ACCENT } else { Color::White })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("— {}{dirty_mark} ", state.editor_preset_name),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if fields_active { C_ACCENT } else { C_BORDER }));

    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(fields_block.inner(cols[1]));
    f.render_widget(fields_block, cols[1]);

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            section.summary,
            Style::default().fg(C_MUTED),
        ))),
        inner_layout[0],
    );

    let rows: Vec<Row> = section
        .fields
        .iter()
        .enumerate()
        .map(|(idx, field)| {
            let value = state.editor_config.get_display(field.id);
            let kind_hint = match field.kind {
                SettingKind::Bool => "[toggle]",
                SettingKind::Choice { .. } => "[choice]",
                SettingKind::Int { .. } => "[int]",
                SettingKind::Float { .. } => "[float]",
                SettingKind::Text => "[text]",
                SettingKind::Path => "[path]",
            };
            let label_style = if field.experimental {
                Style::default().fg(C_AMBER)
            } else {
                Style::default().fg(Color::White)
            };
            let val_style = if value == "off" || value == "(default)" || value == "(auto)" || value == "(none)" || value == "none" {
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
    f.render_stateful_widget(table, inner_layout[1], &mut tstate);

    let active_help = section
        .fields
        .get(state.editor_field_idx)
        .map(|fld| fld.help)
        .unwrap_or("");
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Help: ", Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(active_help, Style::default().fg(C_MUTED)),
        ]))
        .wrap(Wrap { trim: true }),
        inner_layout[2],
    );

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
    let block = Block::default()
        .title(Line::from(vec![
            Span::styled(
                " Curated Models, DSpark Drafters & Harness LoRAs ",
                Style::default().fg(C_CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({} entries · local total {}) ", state.catalog.len(), format_size(state.local.total_bytes())),
                Style::default().fg(C_MUTED),
            ),
        ]))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(C_CYAN));

    let header = Row::new(vec!["ID", "Category", "Family", "Size", "Status", "Notes"])
        .style(Style::default().fg(C_MUTED).add_modifier(Modifier::BOLD))
        .bottom_margin(1);

    let rows: Vec<Row> = state
        .catalog
        .iter()
        .map(|entry| {
            let status_cell = if entry.installed {
                Cell::from("Installed").style(Style::default().fg(C_ACCENT).add_modifier(Modifier::BOLD))
            } else {
                Cell::from("Available").style(Style::default().fg(C_AMBER))
            };
            let size_str = entry
                .approx_gb
                .map(|g| format!("{g:.1} GB"))
                .unwrap_or_else(|| "—".to_string());
            Row::new(vec![
                Cell::from(entry.id).style(Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
                Cell::from(entry.category.as_str()).style(Style::default().fg(C_BLUE)),
                Cell::from(entry.family).style(Style::default().fg(C_VIOLET)),
                Cell::from(size_str).style(Style::default().fg(C_MUTED)),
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
            Constraint::Length(15),
            Constraint::Length(9),
            Constraint::Length(11),
            Constraint::Min(24),
        ],
    )
    .header(header)
    .block(block)
    .row_highlight_style(Style::default().bg(C_SEL_BG).add_modifier(Modifier::BOLD))
    .highlight_symbol("▸ ");

    let mut tstate = TableState::default();
    if !state.catalog.is_empty() {
        tstate.select(Some(state.catalog_selected.min(state.catalog.len() - 1)));
    }
    f.render_stateful_widget(table, area, &mut tstate);
}

fn render_footer(f: &mut Frame, area: Rect, state: &AppState) {
    let hotkeys = match state.screen {
        AppScreen::Home => {
            "Enter Launch · n New · e Edit · u Duplicate · r Rename · d Delete · c Catalog · m Monitor · q Quit"
        }
        AppScreen::PresetEditor => {
            "1..9 / Tab Menu · ↑/↓ Field · Enter Edit/Toggle · ←/→ Cycle · Backspace Reset · Ctrl+S Save · s Save & Launch · Esc Back"
        }
        AppScreen::Catalog => "↑/↓ Select · Enter Download · r Refresh · Esc Back",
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

fn render_modal(f: &mut Frame, area: Rect, modal: &AppModal) {
    let popup = centered_rect(66, 36, area);
    f.render_widget(Clear, popup);

    match modal {
        AppModal::None => {}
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
            gpus: Vec::new(),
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
    }
}
