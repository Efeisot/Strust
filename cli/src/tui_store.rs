//! 1:1 Rust port of Python `strata_cli/launch/store.py`.
//!
//! Stores saved launch presets in `~/.config/strata/presets.json` (overridable via
//! `$STRATA_PRESETS_PATH`) with private permissions (`0o600` on Unix) and atomic writes.
//! Compatible with Strata's `strata.launch/1` preset JSON fields via `#[serde(default)]`
//! for forward and backward compatibility.

use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::tui_settings::{slug, PresetConfig, SCHEMA};

const STORE_SCHEMA: &str = "strata.launch.presets/1";
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetError(pub String);

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PresetError {}

/// A saved launch preset containing metadata plus all 9-menu settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub schema: String,
    pub name: String,
    pub created: Option<String>,
    pub last_used: Option<String>,
    pub tuned_preset: Option<String>,
    pub tuned_at: Option<String>,
    #[serde(flatten)]
    pub config: PresetConfig,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            schema: SCHEMA.to_string(),
            name: String::new(),
            created: None,
            last_used: None,
            tuned_preset: None,
            tuned_at: None,
            config: PresetConfig::default(),
        }
    }
}

impl Preset {
    pub fn new(name: impl Into<String>, config: PresetConfig) -> Self {
        Self {
            schema: SCHEMA.to_string(),
            name: name.into().trim().to_string(),
            created: Some(now_text()),
            last_used: None,
            tuned_preset: None,
            tuned_at: None,
            config,
        }
    }

    /// Mirrors Python `LaunchSettings.is_tuned`.
    pub fn is_tuned(&self) -> bool {
        self.tuned_preset.is_some() || self.tuned_at.is_some()
    }

    /// Mirrors Python `LaunchSettings.to_dict(with_key=...)` for single-file Strata compatibility.
    pub fn to_strata_launch_value(&self, with_key: bool) -> serde_json::Value {
        let mut val = serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}));
        if !with_key {
            if let Some(obj) = val.as_object_mut() {
                let has_key = self
                    .config
                    .api_key
                    .as_deref()
                    .is_some_and(|k| !k.is_empty());
                obj.insert(
                    "api_key".to_string(),
                    if has_key {
                        serde_json::Value::String("set".to_string())
                    } else {
                        serde_json::Value::Null
                    },
                );
            }
        }
        val
    }

    /// Load a single Strata `strata.launch/1` preset JSON file (with optional fallback name).
    pub fn from_strata_launch_json(json: &str, fallback_name: &str) -> Result<Self, PresetError> {
        let mut preset: Self = serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .map_err(|e| PresetError(format!("cannot parse preset JSON: {e}")))?;
        if preset.name.trim().is_empty() {
            preset.name = fallback_name.to_string();
        }
        if preset.schema.trim().is_empty() {
            preset.schema = SCHEMA.to_string();
        }
        Ok(preset)
    }

    /// Mirrors Python `store.py:summary`.
    pub fn summary(&self) -> HashMap<&'static str, String> {
        let mut map = HashMap::new();
        map.insert("name", self.name.clone());
        let model = self
            .config
            .model
            .clone()
            .unwrap_or_else(|| {
                if self.config.model_path.is_some() {
                    "own files".to_string()
                } else {
                    "-".to_string()
                }
            });
        map.insert("model", model);
        map.insert(
            "context",
            crate::tui_settings::context_label(self.config.context),
        );
        map.insert(
            "parallel",
            self.config
                .parallel
                .map(|p| p.to_string())
                .unwrap_or_else(|| "fit".to_string()),
        );
        map.insert("tuned", if self.is_tuned() { "true" } else { "false" }.to_string());
        map.insert("tuned_at", self.tuned_at.clone().unwrap_or_default());
        map.insert("last_used", self.last_used.clone().unwrap_or_default());
        map.insert("access", self.config.access.clone());
        map
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct StoreFile {
    schema: String,
    active: Option<String>,
    presets: Vec<Preset>,
}

impl Default for StoreFile {
    fn default() -> Self {
        Self {
            schema: STORE_SCHEMA.to_string(),
            active: None,
            presets: Vec::new(),
        }
    }
}

/// Persistent collection of named presets stored in `~/.config/strata/presets.json`
/// (or `$STRATA_PRESETS_PATH`).
#[derive(Debug, Clone)]
pub struct PresetStore {
    path: PathBuf,
    active: Option<String>,
    presets: Vec<Preset>,
}

impl PresetStore {
    pub fn empty(path: PathBuf) -> Self {
        Self {
            path,
            active: None,
            presets: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load presets from the default path (`$STRATA_PRESETS_PATH` or `~/.config/strata/presets.json`).
    pub fn load() -> Result<Self, PresetError> {
        let path = presets_path();
        Self::load_from(&path)
    }

    /// Load presets from an explicit JSON file path. If missing, returns an empty store
    /// (and imports any legacy per-file `launch-presets/*.json` only if using default dir and empty).
    pub fn load_from(path: &Path) -> Result<Self, PresetError> {
        if !path.is_file() {
            return Ok(Self::empty(path.to_path_buf()));
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| PresetError(format!("cannot read presets file '{}': {e}", path.display())))?;
        let text = raw.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Ok(Self::empty(path.to_path_buf()));
        }

        // Accept either the StoreFile envelope or a bare array of Preset objects.
        if let Ok(mut file) = serde_json::from_str::<StoreFile>(text) {
            sort_presets(&mut file.presets);
            return Ok(Self {
                path: path.to_path_buf(),
                active: file.active,
                presets: file.presets,
            });
        }
        if let Ok(mut list) = serde_json::from_str::<Vec<Preset>>(text) {
            sort_presets(&mut list);
            return Ok(Self {
                path: path.to_path_buf(),
                active: None,
                presets: list,
            });
        }
        // Also support a single Strata launch preset JSON object.
        if let Ok(single) = serde_json::from_str::<Preset>(text) {
            if !single.name.is_empty() {
                let name = single.name.clone();
                return Ok(Self {
                    path: path.to_path_buf(),
                    active: Some(name),
                    presets: vec![single],
                });
            }
        }
        Err(PresetError(format!(
            "the presets file '{}' is damaged and cannot be parsed",
            path.display()
        )))
    }

    /// Import legacy Python `store.py` per-file presets from a `launch-presets/` directory.
    pub fn import_legacy_dir(&mut self, dir: &Path) -> usize {
        if !dir.is_dir() {
            return 0;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        let mut imported = 0;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&p) else {
                continue;
            };
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("launch");
            if let Ok(preset) = Preset::from_strata_launch_json(&raw, stem) {
                if self.get(&preset.name).is_none() {
                    self.presets.push(preset);
                    imported += 1;
                }
            }
        }
        sort_presets(&mut self.presets);
        imported
    }

    /// Atomically write the store JSON with `0o600` permissions on Unix.
    pub fn save(&self) -> Result<(), PresetError> {
        self.save_to(&self.path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), PresetError> {
        let mut sorted = self.presets.clone();
        sort_presets(&mut sorted);
        let payload = StoreFile {
            schema: STORE_SCHEMA.to_string(),
            active: self.active.clone(),
            presets: sorted,
        };
        let mut bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| PresetError(format!("cannot serialize presets: {e}")))?;
        bytes.push(b'\n');
        private_atomic_write(path, &bytes)
    }

    /// Saved presets ordered newest use / creation first (matching Python `list_presets`).
    pub fn list(&self) -> Vec<&Preset> {
        self.presets.iter().collect()
    }

    pub fn get(&self, name: &str) -> Option<&Preset> {
        let want = name.trim();
        let want_slug = slug(want);
        self.presets
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(want) || slug(&p.name) == want_slug)
    }

    pub fn upsert(&mut self, mut preset: Preset) -> Result<Preset, PresetError> {
        let name = preset.name.trim().to_string();
        if name.is_empty() {
            return Err(PresetError("A preset needs a name.".to_string()));
        }
        preset.name = name.clone();
        if preset.schema.trim().is_empty() {
            preset.schema = SCHEMA.to_string();
        }
        let target_slug = slug(&name);
        if let Some(existing) = self
            .presets
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(&name) || slug(&p.name) == target_slug)
        {
            if preset.created.is_none() {
                preset.created = existing.created.clone();
            }
            if preset.created.is_none() {
                preset.created = Some(now_text());
            }
            *existing = preset.clone();
        } else {
            if preset.created.is_none() {
                preset.created = Some(now_text());
            }
            self.presets.push(preset.clone());
        }
        sort_presets(&mut self.presets);
        Ok(preset)
    }

    pub fn rename(&mut self, old: &str, new_name: &str) -> Result<Preset, PresetError> {
        let new_trimmed = new_name.trim();
        if new_trimmed.is_empty() {
            return Err(PresetError("A preset needs a name.".to_string()));
        }
        let old_slug = slug(old.trim());
        let new_slug = slug(new_trimmed);
        let idx = self
            .presets
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(old.trim()) || slug(&p.name) == old_slug)
            .ok_or_else(|| PresetError(format!("There is no saved preset called '{old}'.")))?;
        if old_slug != new_slug
            && self
                .presets
                .iter()
                .enumerate()
                .any(|(i, p)| i != idx && (p.name.eq_ignore_ascii_case(new_trimmed) || slug(&p.name) == new_slug))
        {
            return Err(PresetError(format!(
                "A preset called '{new_trimmed}' already exists."
            )));
        }
        let prev_name = self.presets[idx].name.clone();
        self.presets[idx].name = new_trimmed.to_string();
        if self.active.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&prev_name)) {
            self.active = Some(new_trimmed.to_string());
        }
        let updated = self.presets[idx].clone();
        sort_presets(&mut self.presets);
        Ok(updated)
    }

    pub fn delete(&mut self, name: &str) -> Result<Preset, PresetError> {
        let want = name.trim();
        let want_slug = slug(want);
        let idx = self
            .presets
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(want) || slug(&p.name) == want_slug)
            .ok_or_else(|| PresetError(format!("There is no saved preset called '{name}'.")))?;
        let removed = self.presets.remove(idx);
        if self
            .active
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(&removed.name) || slug(a) == want_slug)
        {
            self.active = self.presets.first().map(|p| p.name.clone());
        }
        Ok(removed)
    }

    pub fn duplicate(&mut self, name: &str, new_name: &str) -> Result<Preset, PresetError> {
        let target = new_name.trim();
        if target.is_empty() {
            return Err(PresetError("A preset needs a name.".to_string()));
        }
        let source = self
            .get(name)
            .cloned()
            .ok_or_else(|| PresetError(format!("There is no saved preset called '{name}'.")))?;
        let target_slug = slug(target);
        if self
            .presets
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(target) || slug(&p.name) == target_slug)
        {
            return Err(PresetError(format!("A preset called '{target}' already exists.")));
        }
        let mut copy = source;
        copy.name = target.to_string();
        copy.created = Some(now_text());
        copy.last_used = None;
        self.presets.push(copy.clone());
        sort_presets(&mut self.presets);
        Ok(copy)
    }

    pub fn active_name(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub fn set_active(&mut self, name: Option<&str>) -> Result<(), PresetError> {
        match name.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                self.active = None;
                Ok(())
            }
            Some(want) => {
                let found = self
                    .get(want)
                    .map(|p| p.name.clone())
                    .ok_or_else(|| PresetError(format!("There is no saved preset called '{want}'.")))?;
                self.active = Some(found);
                Ok(())
            }
        }
    }

    /// Mirrors Python `store.py:touch_used`.
    pub fn touch_used(&mut self, name: &str) -> Result<(), PresetError> {
        let want = name.trim();
        let want_slug = slug(want);
        let p = self
            .presets
            .iter_mut()
            .find(|p| p.name.eq_ignore_ascii_case(want) || slug(&p.name) == want_slug)
            .ok_or_else(|| PresetError(format!("There is no saved preset called '{name}'.")))?;
        p.last_used = Some(now_text());
        let active_name = p.name.clone();
        self.active = Some(active_name);
        sort_presets(&mut self.presets);
        Ok(())
    }
}

fn sort_presets(presets: &mut [Preset]) {
    presets.sort_by(|a, b| {
        let ka = a.last_used.as_deref().or(a.created.as_deref()).unwrap_or("");
        let kb = b.last_used.as_deref().or(b.created.as_deref()).unwrap_or("");
        kb.cmp(ka).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn expand_tilde(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text == "~" {
        if let Some(h) = home_dir() {
            return h;
        }
    } else if let Some(rest) = text.strip_prefix("~/") {
        if let Some(h) = home_dir() {
            return h.join(rest);
        }
    }
    path.to_path_buf()
}

/// Default presets JSON file path: `$STRATA_PRESETS_PATH` or `~/.config/strata/presets.json`.
pub fn presets_path() -> PathBuf {
    if let Some(explicit) = env::var_os("STRATA_PRESETS_PATH") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return expand_tilde(&p);
        }
    }
    if cfg!(windows) {
        let base = env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join("AppData").join("Roaming")))
            .unwrap_or_default();
        base.join("Strata").join("presets.json")
    } else {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".config")))
            .unwrap_or_default();
        base.join("strata").join("presets.json")
    }
}

/// Legacy Python `store.py:preset_dir` (`$STRATA_LAUNCH_PRESET_DIR` or `~/.config/strata/launch-presets`).
pub fn legacy_preset_dir() -> PathBuf {
    if let Some(explicit) = env::var_os("STRATA_LAUNCH_PRESET_DIR") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return expand_tilde(&p);
        }
    }
    presets_path()
        .parent()
        .map(|p| p.join("launch-presets"))
        .unwrap_or_else(|| PathBuf::from("launch-presets"))
}

/// Timestamp matching Python `store.py:now_text` (`YYYY-MM-DD HH:MM:SS.ffffff` UTC).
pub fn now_text() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let micros = dur.subsec_micros();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}.{micros:06}")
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

fn private_atomic_write(path: &Path, payload: &[u8]) -> Result<(), PresetError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                PresetError(format!("cannot create directory '{}': {e}", parent.display()))
            })?;
        }
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(
        ".launch-{}-{}-{seq}.tmp",
        std::process::id(),
        path.file_name().and_then(|n| n.to_str()).unwrap_or("presets")
    ));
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
        return Err(PresetError(format!(
            "cannot save presets to '{}': {e}",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store_path(tag: &str) -> PathBuf {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        env::temp_dir().join(format!("strust-tui-store-test-{}-{tag}-{n}.json", std::process::id()))
    }

    #[test]
    fn roundtrips_crud_and_active_preset() {
        let path = temp_store_path("crud");
        let mut store = PresetStore::load_from(&path).unwrap();
        assert!(store.list().is_empty());
        assert_eq!(store.active_name(), None);

        let mut cfg = PresetConfig::default();
        cfg.model = Some("Q4_K_M".to_string());
        cfg.family = Some("minicpm5".to_string());
        cfg.context = Some(65_536);
        cfg.port = 9001;
        cfg.api_key = Some("sk-strata-secret".to_string());
        cfg.lora = Some("models/loras/pi".to_string());

        store.upsert(Preset::new("Work", cfg)).unwrap();
        store.set_active(Some("Work")).unwrap();
        store.duplicate("Work", "Work Copy").unwrap();
        store.rename("Work Copy", "Fast").unwrap();
        store.save().unwrap();

        let reloaded = PresetStore::load_from(&path).unwrap();
        assert_eq!(reloaded.list().len(), 2);
        assert_eq!(reloaded.active_name(), Some("Work"));
        let work = reloaded.get("work").unwrap();
        assert_eq!(work.config.model.as_deref(), Some("Q4_K_M"));
        assert_eq!(work.config.context, Some(65_536));
        assert_eq!(work.config.port, 9001);
        assert_eq!(work.config.lora.as_deref(), Some("models/loras/pi"));
        assert_eq!(
            work.to_strata_launch_value(false)["api_key"],
            serde_json::json!("set")
        );

        let mut mut_store = reloaded;
        mut_store.delete("Work").unwrap();
        assert_eq!(mut_store.list().len(), 1);
        assert_eq!(mut_store.active_name(), Some("Fast"));
        assert!(mut_store.delete("Missing").is_err());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn deserializes_python_strata_launch_preset_with_defaults() {
        let legacy = r#"{
            "schema": "strata.launch/1",
            "name": "legacy-qwen",
            "family": "qwen",
            "model": "IQ3_XXS",
            "context": 131072,
            "parallel": 2,
            "access": "lan",
            "port": 8181,
            "extra": {"--prefill": "65536"}
        }"#;
        let p = Preset::from_strata_launch_json(legacy, "fallback").unwrap();
        assert_eq!(p.name, "legacy-qwen");
        assert_eq!(p.config.family.as_deref(), Some("qwen"));
        assert_eq!(p.config.model.as_deref(), Some("IQ3_XXS"));
        assert_eq!(p.config.context, Some(131_072));
        assert_eq!(p.config.parallel, Some(2));
        assert_eq!(p.config.access, "lan");
        assert_eq!(p.config.port, 8181);
        assert_eq!(p.config.extra.get("--prefill").map(String::as_str), Some("65536"));
        // Strust-specific fields default cleanly
        assert!(p.config.qr);
        assert_eq!(p.config.tune, "skip");
    }

    #[test]
    fn imports_legacy_directory_and_formats_timestamp() {
        let dir = env::temp_dir().join(format!(
            "strust-legacy-dir-{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        fs::write(
            dir.join("demo.json"),
            r#"{"family":"minicpm5","model":"Q8_0","context":32768}"#,
        )
        .unwrap();
        let mut store = PresetStore::empty(temp_store_path("legacy"));
        assert_eq!(store.import_legacy_dir(&dir), 1);
        let p = store.get("demo").unwrap();
        assert_eq!(p.config.model.as_deref(), Some("Q8_0"));
        let ts = now_text();
        assert_eq!(ts.len(), 26);

        let _ = fs::remove_dir_all(&dir);
    }
}
