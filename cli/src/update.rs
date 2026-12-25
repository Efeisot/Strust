//! `strust update`: native Rust self-updater for `Efeisot/Strust`.
//!
//! Supports two update modes:
//! - **Source mode** (auto-selected when running from a Strust git checkout or when
//!   `STRUST_REPO_DIR` is set, or via `--from-source`): fetches and fast-forwards `origin/main`,
//!   builds `cli/Cargo.toml` in release mode, and atomically updates `~/.local/bin/strust`.
//!   Never touches `~/.local/bin/strata`.
//! - **Release mode** (auto-selected when installed standalone outside a git checkout, or via
//!   `--from-release`): fetches the latest `Efeisot/Strust` GitHub release JSON, downloads the
//!   matching Linux binary asset to a temporary file, marks it executable, and atomically replaces
//!   the current `strust` binary.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

const PRODUCT_VERSION: &str = env!("STRATA_PRODUCT_VERSION");
const BUILD_VERSION: &str = env!("STRATA_BUILD_VERSION");
const DEFAULT_RELEASE_API_URL: &str = "https://api.github.com/repos/Efeisot/Strust/releases/latest";
const MAX_FEED_BYTES: usize = 4 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;
const HELP_TEXT: &str = "\
usage: strust update [OPTIONS]

Check for or install Strust updates natively in Rust (Efeisot/Strust).

OPTIONS:
  --check                  Check current version vs latest release (and git commits behind)
  --from-source            Update from the Strust git checkout (fetch, pull --ff-only, cargo build)
  --from-release           Update from the latest GitHub Release binary asset
  --dry-run                Print the exact update plan without modifying anything
  --yes, -y                Skip interactive confirmation prompts
  --feed <URL_OR_PATH>     Override the release/feed URL or local JSON path
  --output <human|json>    Output format (human, json, jsonl)
  --json                   Shorthand for --output json
  --quiet, -q              Reduce non-essential output
  -h, --help               Show this help

ENVIRONMENT:
  STRUST_UPDATE_URL        Override default GitHub Releases API URL
  STRUST_REPO_DIR          Path to a Strust git checkout for source mode
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckReport {
    pub feed: String,
    pub current_product: String,
    pub current_build: String,
    pub latest_product: Option<String>,
    pub latest_control: Option<String>,
    pub latest_engine: Option<String>,
    pub product_update_available: bool,
    pub engine_update_available: bool,
    pub update_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub name: Option<String>,
    pub html_url: Option<String>,
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    Auto,
    Source,
    Release,
}

impl UpdateMode {
    fn as_str(self) -> &'static str {
        match self {
            UpdateMode::Auto => "auto",
            UpdateMode::Source => "source",
            UpdateMode::Release => "release",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOptions {
    pub check: bool,
    pub mode: UpdateMode,
    pub dry_run: bool,
    pub yes: bool,
    pub feed: Option<String>,
    pub output: String,
    pub json: bool,
    pub quiet: bool,
}

impl UpdateOptions {
    fn is_machine(&self) -> bool {
        self.json || self.output == "json" || self.output == "jsonl"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedPlan {
    Source {
        repo_dir: PathBuf,
        built_binary: PathBuf,
        target_binary: PathBuf,
    },
    Release {
        feed_url: String,
        target_binary: PathBuf,
    },
}

pub fn default_feed_url() -> String {
    DEFAULT_RELEASE_API_URL.to_string()
}

pub fn parse_version_tuple(raw: &str) -> Option<Vec<u64>> {
    let clean = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
    let base = clean.split('-').next()?;
    if base.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for seg in base.split('.') {
        if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(seg.parse::<u64>().ok()?);
    }
    while parts.len() < 4 {
        parts.push(0);
    }
    Some(parts)
}

pub fn version_is_newer(candidate: &str, current: &str) -> bool {
    match (
        parse_version_tuple(candidate),
        parse_version_tuple(current),
    ) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn max_version<'a>(versions: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut best: Option<(Vec<u64>, String)> = None;
    for v in versions {
        let Some(key) = parse_version_tuple(v) else {
            continue;
        };
        if best.as_ref().is_none_or(|(b, _)| key > *b) {
            best = Some((key, v.to_string()));
        }
    }
    best.map(|(_, s)| s)
}

/// Evaluates either a legacy Strata update feed JSON or a GitHub Release JSON object.
pub fn evaluate_feed(feed_source: &str, raw: &Value) -> Result<UpdateCheckReport, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "update feed is not a JSON object".to_string())?;

    let latest_product = obj
        .get("app")
        .and_then(Value::as_object)
        .and_then(|app| app.get("version"))
        .and_then(Value::as_str)
        .or_else(|| obj.get("tag_name").and_then(Value::as_str))
        .map(str::to_string);

    let latest_control = match obj.get("control") {
        Some(Value::Object(map)) => map
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                max_version(
                    map.values()
                        .filter_map(|v| v.as_object())
                        .filter_map(|m| m.get("version").and_then(Value::as_str)),
                )
            }),
        Some(Value::Array(items)) => max_version(
            items
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|m| m.get("version").and_then(Value::as_str)),
        ),
        _ => None,
    };

    let latest_engine = match obj.get("engine") {
        Some(Value::Array(items)) => max_version(
            items
                .iter()
                .filter_map(Value::as_object)
                .filter_map(|m| m.get("version").and_then(Value::as_str)),
        ),
        Some(Value::Object(map)) => map
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    };

    let product_update_available = latest_product
        .as_deref()
        .is_some_and(|v| version_is_newer(v, PRODUCT_VERSION));
    let engine_update_available = latest_engine
        .as_deref()
        .is_some_and(|v| version_is_newer(v, BUILD_VERSION));
    let update_available = product_update_available || engine_update_available;

    Ok(UpdateCheckReport {
        feed: feed_source.to_string(),
        current_product: PRODUCT_VERSION.to_string(),
        current_build: BUILD_VERSION.to_string(),
        latest_product,
        latest_control,
        latest_engine,
        product_update_available,
        engine_update_available,
        update_available,
    })
}

/// Parses a GitHub Releases API JSON payload into a structured [`GitHubRelease`].
pub fn parse_github_release(raw: &Value) -> Result<GitHubRelease, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "GitHub release response is not a JSON object".to_string())?;
    let tag_name = obj
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub release JSON is missing 'tag_name'".to_string())?
        .to_string();
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let html_url = obj
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut assets = Vec::new();
    if let Some(items) = obj.get("assets").and_then(Value::as_array) {
        for item in items {
            let Some(map) = item.as_object() else {
                continue;
            };
            let Some(asset_name) = map
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(url) = map
                .get("browser_download_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let size = map.get("size").and_then(Value::as_u64);
            assets.push(ReleaseAsset {
                name: asset_name.to_string(),
                browser_download_url: url.to_string(),
                size,
            });
        }
    }
    Ok(GitHubRelease {
        tag_name,
        name,
        html_url,
        assets,
    })
}

fn is_non_binary_asset_name(lower: &str) -> bool {
    [
        ".sha256",
        ".sha512",
        ".sig",
        ".asc",
        ".txt",
        ".json",
        ".md",
        ".tar.gz",
        ".tar.xz",
        ".tar.zst",
        ".tgz",
        ".zip",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Selects a matching standalone executable asset for the specified `(os, arch)`.
pub fn select_release_asset_for<'a>(
    release: &'a GitHubRelease,
    os: &str,
    arch: &str,
) -> Option<&'a ReleaseAsset> {
    if os != "linux" {
        return None;
    }
    let (exact_names, arch_tokens): (&[&str], &[&str]) = match arch {
        "x86_64" => (
            &[
                "strust-linux-x86_64",
                "strust-linux-amd64",
                "strust-x86_64-unknown-linux-gnu",
                "strust-x86_64-unknown-linux-musl",
            ],
            &["x86_64", "amd64"],
        ),
        "aarch64" => (
            &[
                "strust-linux-aarch64",
                "strust-linux-arm64",
                "strust-aarch64-unknown-linux-gnu",
                "strust-aarch64-unknown-linux-musl",
            ],
            &["aarch64", "arm64"],
        ),
        _ => return None,
    };

    for expected in exact_names {
        if let Some(asset) = release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(expected))
        {
            return Some(asset);
        }
    }

    release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        !is_non_binary_asset_name(&lower)
            && lower.contains("strust")
            && lower.contains("linux")
            && arch_tokens.iter().any(|tok| lower.contains(tok))
    })
}

pub fn select_release_asset(release: &GitHubRelease) -> Option<&ReleaseAsset> {
    select_release_asset_for(release, env::consts::OS, env::consts::ARCH)
}

fn current_platform_label() -> String {
    format!("{}-{}", env::consts::OS, env::consts::ARCH)
}

fn resolve_feed_url(cli_feed: Option<&str>) -> String {
    if let Some(f) = cli_feed.map(str::trim).filter(|s| !s.is_empty()) {
        return f.to_string();
    }
    if let Ok(env_url) = env::var("STRUST_UPDATE_URL") {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    default_feed_url()
}

fn is_strust_repo(dir: &Path) -> bool {
    dir.join(".git").exists() && dir.join("cli").join("Cargo.toml").is_file()
}

fn find_repo_in_ancestors(start: &Path) -> Option<PathBuf> {
    let mut cur = start;
    loop {
        if is_strust_repo(cur) {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

fn detect_repo_dir(
    env_repo: Option<&OsStr>,
    exe_path: Option<&Path>,
    cwd: Option<&Path>,
    allow_cwd_fallback: bool,
) -> Option<PathBuf> {
    if let Some(raw) = env_repo.filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(raw);
        if is_strust_repo(&candidate) {
            return Some(candidate);
        }
        return find_repo_in_ancestors(&candidate);
    }

    if let Some(exe) = exe_path {
        if let Ok(canon) = fs::canonicalize(exe) {
            if let Some(found) = find_repo_in_ancestors(&canon) {
                return Some(found);
            }
        }
        if let Some(found) = find_repo_in_ancestors(exe) {
            return Some(found);
        }
    }

    if allow_cwd_fallback {
        if let Some(dir) = cwd {
            return find_repo_in_ancestors(dir);
        }
    }

    None
}

fn default_local_strust_bin() -> Result<PathBuf, String> {
    let home = env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "HOME is not set; cannot determine ~/.local/bin/strust".to_string())?;
    Ok(PathBuf::from(home).join(".local").join("bin").join("strust"))
}

fn ensure_not_strata_target(path: &Path) -> Result<(), String> {
    if path.file_name() == Some(OsStr::new("strata")) {
        return Err(format!(
            "refusing to modify '{}' (strust update never touches strata)",
            path.display()
        ));
    }
    Ok(())
}

fn release_target_binary() -> Result<PathBuf, String> {
    if let Ok(exe) = env::current_exe() {
        let resolved = fs::canonicalize(&exe).unwrap_or(exe);
        if resolved.file_name() == Some(OsStr::new("strust")) {
            return Ok(resolved);
        }
    }
    let fallback = default_local_strust_bin()?;
    ensure_not_strata_target(&fallback)?;
    Ok(fallback)
}

fn resolve_plan(opts: &UpdateOptions) -> Result<ResolvedPlan, String> {
    let env_repo = env::var_os("STRUST_REPO_DIR");
    let exe_path = env::current_exe().ok();
    let cwd = env::current_dir().ok();

    match opts.mode {
        UpdateMode::Source => {
            if let Some(raw) = env_repo.as_deref().filter(|v| !v.is_empty()) {
                let candidate = PathBuf::from(raw);
                if !is_strust_repo(&candidate) {
                    return Err(format!(
                        "STRUST_REPO_DIR '{}' is not a valid Strust git checkout (missing .git or cli/Cargo.toml)",
                        candidate.display()
                    ));
                }
            }
            let repo_dir = detect_repo_dir(env_repo.as_deref(), exe_path.as_deref(), cwd.as_deref(), true)
                .ok_or_else(|| {
                    "could not locate a Strust git checkout; set STRUST_REPO_DIR or use --from-release"
                        .to_string()
                })?;
            let target_binary = default_local_strust_bin()?;
            ensure_not_strata_target(&target_binary)?;
            let built_binary = repo_dir.join("cli").join("target").join("release").join("strust");
            Ok(ResolvedPlan::Source {
                repo_dir,
                built_binary,
                target_binary,
            })
        }
        UpdateMode::Release => {
            let feed_url = resolve_feed_url(opts.feed.as_deref());
            let target_binary = release_target_binary()?;
            ensure_not_strata_target(&target_binary)?;
            Ok(ResolvedPlan::Release {
                feed_url,
                target_binary,
            })
        }
        UpdateMode::Auto => {
            if let Some(repo_dir) =
                detect_repo_dir(env_repo.as_deref(), exe_path.as_deref(), cwd.as_deref(), false)
            {
                let target_binary = default_local_strust_bin()?;
                ensure_not_strata_target(&target_binary)?;
                let built_binary = repo_dir.join("cli").join("target").join("release").join("strust");
                Ok(ResolvedPlan::Source {
                    repo_dir,
                    built_binary,
                    target_binary,
                })
            } else {
                let feed_url = resolve_feed_url(opts.feed.as_deref());
                let target_binary = release_target_binary()?;
                ensure_not_strata_target(&target_binary)?;
                Ok(ResolvedPlan::Release {
                    feed_url,
                    target_binary,
                })
            }
        }
    }
}

fn http_agent(read_timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(read_timeout_secs))
        .timeout(Duration::from_secs(read_timeout_secs.max(20)))
        .build()
}

fn load_feed_json(feed: &str) -> Result<Value, String> {
    if feed.starts_with("http://") || feed.starts_with("https://") {
        let resp = http_agent(15)
            .get(feed)
            .set("Accept", "application/vnd.github+json, application/json")
            .set("User-Agent", &format!("Strust/{PRODUCT_VERSION}"))
            .set("X-GitHub-Api-Version", "2022-11-28")
            .call()
            .map_err(|e| format!("failed to fetch update feed '{feed}': {e}"))?;
        let mut buf = Vec::new();
        resp.into_reader()
            .take((MAX_FEED_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed reading update feed: {e}"))?;
        if buf.len() > MAX_FEED_BYTES {
            return Err("update feed exceeds 4 MiB limit".to_string());
        }
        return serde_json::from_slice(&buf)
            .map_err(|e| format!("update feed is not valid JSON: {e}"));
    }

    let p = Path::new(feed);
    let file_path = if p.is_dir() {
        let candidates = ["strust-release.json", "release.json", "strata-feed.json"];
        candidates
            .iter()
            .map(|name| p.join(name))
            .find(|c| c.is_file())
            .unwrap_or_else(|| p.join("strata-feed.json"))
    } else {
        p.to_path_buf()
    };
    let bytes = fs::read(&file_path)
        .map_err(|e| format!("cannot read update feed '{}': {e}", file_path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("update feed is not valid JSON: {e}"))
}

fn git_commits_behind_origin_main(repo_dir: &Path) -> Option<u64> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_dir)
        .args(["rev-list", "--count", "HEAD..origin/main"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    text.trim().parse::<u64>().ok()
}

fn format_dry_run_plan(plan: &ResolvedPlan, machine: bool) -> String {
    match plan {
        ResolvedPlan::Source {
            repo_dir,
            built_binary,
            target_binary,
        } => {
            let manifest = repo_dir.join("cli").join("Cargo.toml");
            let steps = vec![
                format!("git -C {} fetch origin main", repo_dir.display()),
                format!("git -C {} pull --ff-only origin main", repo_dir.display()),
                format!("cargo build --release --manifest-path {}", manifest.display()),
                format!(
                    "atomically symlink {} -> {}",
                    target_binary.display(),
                    built_binary.display()
                ),
            ];
            if machine {
                json!({
                    "schema_version": 1,
                    "ok": true,
                    "dry_run": true,
                    "mode": "source",
                    "repo_dir": repo_dir.display().to_string(),
                    "built_binary": built_binary.display().to_string(),
                    "target_binary": target_binary.display().to_string(),
                    "touches_strata": false,
                    "steps": steps,
                })
                .to_string()
            } else {
                format!(
                    "Strust update plan (dry-run)\n\
                     \x20 mode:   source\n\
                     \x20 repo:   {}\n\
                     \x20 target: {}\n\
                     \x20 note:   ~/.local/bin/strata will NOT be touched\n\
                     \x20 steps:\n\
                     \x20   1. {}\n\
                     \x20   2. {}\n\
                     \x20   3. {}\n\
                     \x20   4. {}",
                    repo_dir.display(),
                    target_binary.display(),
                    steps[0],
                    steps[1],
                    steps[2],
                    steps[3],
                )
            }
        }
        ResolvedPlan::Release {
            feed_url,
            target_binary,
        } => {
            let platform = current_platform_label();
            let steps = vec![
                format!("fetch release JSON from {feed_url}"),
                format!("select matching binary asset for {platform}"),
                format!(
                    "download asset to a temporary file next to {} and chmod +x",
                    target_binary.display()
                ),
                format!("atomically replace {}", target_binary.display()),
            ];
            if machine {
                json!({
                    "schema_version": 1,
                    "ok": true,
                    "dry_run": true,
                    "mode": "release",
                    "feed": feed_url,
                    "platform": platform,
                    "target_binary": target_binary.display().to_string(),
                    "touches_strata": false,
                    "steps": steps,
                })
                .to_string()
            } else {
                format!(
                    "Strust update plan (dry-run)\n\
                     \x20 mode:   release\n\
                     \x20 feed:   {feed_url}\n\
                     \x20 arch:   {platform}\n\
                     \x20 target: {}\n\
                     \x20 note:   ~/.local/bin/strata will NOT be touched\n\
                     \x20 steps:\n\
                     \x20   1. {}\n\
                     \x20   2. {}\n\
                     \x20   3. {}\n\
                     \x20   4. {}",
                    target_binary.display(),
                    steps[0],
                    steps[1],
                    steps[2],
                    steps[3],
                )
            }
        }
    }
}

fn confirm_action(prompt: &str, opts: &UpdateOptions) -> bool {
    if opts.yes || opts.is_machine() || !io::stdin().is_terminal() {
        return true;
    }
    print!("{prompt} [Y/n] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    let ans = line.trim().to_ascii_lowercase();
    ans.is_empty() || ans == "y" || ans == "yes"
}

fn run_checked_command(cmd: &mut Command, label: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("failed to run {label}: {e}"))?;
    if !status.success() {
        return Err(format!("{label} exited with status {status}"));
    }
    Ok(())
}

fn atomically_update_symlink(target: &Path, link_to: &Path) -> Result<(), String> {
    ensure_not_strata_target(target)?;
    if target.file_name() != Some(OsStr::new("strust")) {
        return Err(format!(
            "refusing to update unexpected symlink target '{}'",
            target.display()
        ));
    }
    let parent = target
        .parent()
        .ok_or_else(|| format!("target path '{}' has no parent directory", target.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;

    let tmp_link = parent.join(format!(".strust.tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp_link);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(link_to, &tmp_link).map_err(|e| {
            format!(
                "failed to create temporary symlink '{}' -> '{}': {e}",
                tmp_link.display(),
                link_to.display()
            )
        })?;
    }
    #[cfg(not(unix))]
    {
        fs::copy(link_to, &tmp_link).map_err(|e| {
            format!(
                "failed to copy binary '{}' -> '{}': {e}",
                link_to.display(),
                tmp_link.display()
            )
        })?;
    }

    if let Err(e) = fs::rename(&tmp_link, target) {
        let _ = fs::remove_file(&tmp_link);
        return Err(format!(
            "failed to atomically replace '{}': {e}",
            target.display()
        ));
    }
    Ok(())
}

fn execute_source_update(
    repo_dir: &Path,
    built_binary: &Path,
    target_binary: &Path,
    opts: &UpdateOptions,
) -> Result<Value, String> {
    if !opts.quiet && !opts.is_machine() {
        println!(
            "Updating Strust from source ({})",
            repo_dir.display()
        );
    }

    let mut fetch_cmd = Command::new("git");
    fetch_cmd
        .arg("-C")
        .arg(repo_dir)
        .args(["fetch", "origin", "main"]);
    run_checked_command(&mut fetch_cmd, "git fetch origin main")?;

    let mut pull_cmd = Command::new("git");
    pull_cmd
        .arg("-C")
        .arg(repo_dir)
        .args(["pull", "--ff-only", "origin", "main"]);
    run_checked_command(&mut pull_cmd, "git pull --ff-only origin main")?;

    let manifest = repo_dir.join("cli").join("Cargo.toml");
    let mut build_cmd = Command::new("cargo");
    build_cmd.args(["build", "--release", "--manifest-path"]);
    build_cmd.arg(&manifest);
    run_checked_command(&mut build_cmd, "cargo build --release")?;

    if !built_binary.is_file() {
        return Err(format!(
            "expected built binary not found at '{}'",
            built_binary.display()
        ));
    }

    atomically_update_symlink(target_binary, built_binary)?;

    Ok(json!({
        "schema_version": 1,
        "ok": true,
        "mode": "source",
        "repo_dir": repo_dir.display().to_string(),
        "built_binary": built_binary.display().to_string(),
        "target_binary": target_binary.display().to_string(),
        "touches_strata": false,
    }))
}

fn download_and_replace_binary(
    asset: &ReleaseAsset,
    target_binary: &Path,
) -> Result<u64, String> {
    ensure_not_strata_target(target_binary)?;
    let parent = target_binary.parent().ok_or_else(|| {
        format!(
            "target binary '{}' has no parent directory",
            target_binary.display()
        )
    })?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory '{}': {e}", parent.display()))?;

    let tmp_path = parent.join(format!(".strust-update-{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp_path);

    let result = (|| -> Result<u64, String> {
        let resp = http_agent(120)
            .get(&asset.browser_download_url)
            .set("Accept", "application/octet-stream")
            .set("User-Agent", &format!("Strust/{PRODUCT_VERSION}"))
            .call()
            .map_err(|e| {
                format!(
                    "failed to download asset '{}' from '{}': {e}",
                    asset.name, asset.browser_download_url
                )
            })?;

        let mut file = File::create(&tmp_path)
            .map_err(|e| format!("failed to create temp file '{}': {e}", tmp_path.display()))?;
        let mut reader = resp.into_reader().take(MAX_BINARY_BYTES + 1);
        let written = io::copy(&mut reader, &mut file)
            .map_err(|e| format!("failed while downloading '{}': {e}", asset.name))?;

        if written == 0 {
            return Err(format!("downloaded asset '{}' is empty", asset.name));
        }
        if written > MAX_BINARY_BYTES {
            return Err(format!(
                "downloaded asset '{}' exceeds {} MiB safety limit",
                asset.name,
                MAX_BINARY_BYTES / (1024 * 1024)
            ));
        }
        if let Some(expected) = asset.size {
            if written != expected {
                return Err(format!(
                    "size mismatch for '{}': downloaded {written} bytes, expected {expected} bytes",
                    asset.name
                ));
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = file
                .metadata()
                .map_err(|e| format!("failed to stat temp file '{}': {e}", tmp_path.display()))?
                .permissions();
            perms.set_mode(0o755);
            file.set_permissions(perms)
                .map_err(|e| format!("failed to chmod '{}': {e}", tmp_path.display()))?;
        }

        file.sync_all()
            .map_err(|e| format!("failed to flush '{}': {e}", tmp_path.display()))?;
        drop(file);

        fs::rename(&tmp_path, target_binary).map_err(|e| {
            format!(
                "failed to atomically replace '{}': {e}",
                target_binary.display()
            )
        })?;
        Ok(written)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

fn execute_release_update(
    feed_url: &str,
    target_binary: &Path,
    opts: &UpdateOptions,
) -> Result<Value, String> {
    let raw = load_feed_json(feed_url)?;
    let release = parse_github_release(&raw)?;
    let newer = version_is_newer(&release.tag_name, PRODUCT_VERSION);

    if !newer {
        if !opts.quiet && !opts.is_machine() {
            println!(
                "Strust is already up to date (current: {PRODUCT_VERSION}, latest: {}).",
                release.tag_name
            );
        }
        return Ok(json!({
            "schema_version": 1,
            "ok": true,
            "mode": "release",
            "feed": feed_url,
            "current_product": PRODUCT_VERSION,
            "latest_release_tag": release.tag_name,
            "updated": false,
            "target_binary": target_binary.display().to_string(),
        }));
    }

    let Some(asset) = select_release_asset(&release) else {
        let platform = current_platform_label();
        let asset_list = if release.assets.is_empty() {
            "none attached".to_string()
        } else {
            release
                .assets
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Err(format!(
            "release {} has no prebuilt binary asset for {platform} (assets: {asset_list}); \
             try `strust update --from-source` instead",
            release.tag_name
        ));
    };

    if !opts.quiet && !opts.is_machine() {
        println!(
            "Downloading {} ({}) -> {}",
            asset.name,
            release.tag_name,
            target_binary.display()
        );
    }

    let bytes = download_and_replace_binary(asset, target_binary)?;

    Ok(json!({
        "schema_version": 1,
        "ok": true,
        "mode": "release",
        "feed": feed_url,
        "current_product": PRODUCT_VERSION,
        "latest_release_tag": release.tag_name,
        "asset_name": asset.name,
        "asset_url": asset.browser_download_url,
        "bytes_downloaded": bytes,
        "target_binary": target_binary.display().to_string(),
        "updated": true,
        "touches_strata": false,
    }))
}

fn parse_args(args: &[OsString]) -> Result<Option<UpdateOptions>, String> {
    let mut words = Vec::with_capacity(args.len());
    for arg in args {
        let s = arg
            .to_str()
            .ok_or_else(|| "invalid non-UTF-8 argument".to_string())?;
        words.push(s);
    }

    let mut check = false;
    let mut mode = UpdateMode::Auto;
    let mut dry_run = false;
    let mut yes = false;
    let mut feed: Option<String> = None;
    let mut output = "human".to_string();
    let mut json_flag = false;
    let mut quiet = false;

    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" => return Ok(None),
            "--check" => {
                check = true;
                i += 1;
            }
            "--from-source" => {
                if mode == UpdateMode::Release {
                    return Err("cannot combine --from-source and --from-release".to_string());
                }
                mode = UpdateMode::Source;
                i += 1;
            }
            "--from-release" => {
                if mode == UpdateMode::Source {
                    return Err("cannot combine --from-source and --from-release".to_string());
                }
                mode = UpdateMode::Release;
                i += 1;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--yes" | "-y" => {
                yes = true;
                i += 1;
            }
            "--feed" => {
                let Some(val) = words.get(i + 1).copied() else {
                    return Err("missing value for --feed".to_string());
                };
                feed = Some(val.to_string());
                i += 2;
            }
            "--output" => {
                let Some(val) = words.get(i + 1).copied() else {
                    return Err("missing value for --output".to_string());
                };
                if !matches!(val, "human" | "json" | "jsonl") {
                    return Err(format!("invalid --output '{val}' (expected human|json|jsonl)"));
                }
                output = val.to_string();
                i += 2;
            }
            "--json" => {
                json_flag = true;
                i += 1;
            }
            "--quiet" | "-q" => {
                quiet = true;
                i += 1;
            }
            other => {
                return Err(format!(
                    "unknown option '{other}' — run `strust update --help` for usage"
                ));
            }
        }
    }

    Ok(Some(UpdateOptions {
        check,
        mode,
        dry_run,
        yes,
        feed,
        output,
        json: json_flag,
        quiet,
    }))
}

fn emit_error(msg: &str, machine: bool, code: u8) -> ExitCode {
    if machine {
        println!(
            "{}",
            json!({
                "schema_version": 1,
                "ok": false,
                "error": { "code": code, "message": msg }
            })
        );
    } else {
        eprintln!("strust update: {msg}");
    }
    ExitCode::from(code)
}

fn run_check(opts: &UpdateOptions) -> ExitCode {
    let machine = opts.is_machine();
    let feed_source = resolve_feed_url(opts.feed.as_deref());
    let env_repo = env::var_os("STRUST_REPO_DIR");
    let exe_path = env::current_exe().ok();
    let cwd = env::current_dir().ok();
    let repo_dir = detect_repo_dir(
        env_repo.as_deref(),
        exe_path.as_deref(),
        cwd.as_deref(),
        opts.mode == UpdateMode::Source,
    );
    let git_behind = repo_dir.as_deref().and_then(git_commits_behind_origin_main);
    let detected_mode = match opts.mode {
        UpdateMode::Source => "source",
        UpdateMode::Release => "release",
        UpdateMode::Auto => {
            if repo_dir.is_some() {
                "source"
            } else {
                "release"
            }
        }
    };

    let raw_result = load_feed_json(&feed_source);
    let raw = match raw_result {
        Ok(v) => v,
        Err(msg) => {
            // When inside a Strust git checkout and no explicit feed override was supplied,
            // gracefully report git status even if no GitHub release exists yet or offline.
            if opts.feed.is_none()
                && env::var("STRUST_UPDATE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .is_none()
                && repo_dir.is_some()
            {
                let git_update = git_behind.is_some_and(|n| n > 0);
                if machine {
                    println!(
                        "{}",
                        json!({
                            "schema_version": 1,
                            "ok": true,
                            "check_only": true,
                            "feed": feed_source,
                            "mode": detected_mode,
                            "repo_dir": repo_dir.as_ref().map(|p| p.display().to_string()),
                            "current_product": PRODUCT_VERSION,
                            "current_build": BUILD_VERSION,
                            "latest_product": Value::Null,
                            "latest_release_tag": Value::Null,
                            "git_commits_behind": git_behind,
                            "release_error": msg,
                            "update_available": git_update,
                        })
                    );
                } else {
                    println!("Strust update check ({feed_source})");
                    println!(
                        "  mode:    {detected_mode}{}",
                        repo_dir
                            .as_ref()
                            .map(|p| format!(" ({})", p.display()))
                            .unwrap_or_default()
                    );
                    println!("  version: {PRODUCT_VERSION} (release unavailable: {msg})");
                    if let Some(n) = git_behind {
                        println!("  git:     {n} commit(s) behind origin/main");
                    }
                    println!(
                        "  status:  {}",
                        if git_update {
                            "update available"
                        } else {
                            "unable to reach latest release"
                        }
                    );
                }
                return ExitCode::SUCCESS;
            }
            return emit_error(&msg, machine, 6);
        }
    };

    let is_github_release = raw.get("tag_name").is_some();
    let release = if is_github_release {
        match parse_github_release(&raw) {
            Ok(r) => Some(r),
            Err(msg) => return emit_error(&msg, machine, 6),
        }
    } else {
        None
    };

    let report = match evaluate_feed(&feed_source, &raw) {
        Ok(r) => r,
        Err(msg) => return emit_error(&msg, machine, 6),
    };

    let git_update = git_behind.is_some_and(|n| n > 0);
    let update_available = report.update_available || git_update;
    let selected_asset = release.as_ref().and_then(select_release_asset);

    if machine {
        println!(
            "{}",
            json!({
                "schema_version": 1,
                "ok": true,
                "check_only": true,
                "feed": report.feed,
                "mode": detected_mode,
                "repo_dir": repo_dir.as_ref().map(|p| p.display().to_string()),
                "current_product": report.current_product,
                "current_build": report.current_build,
                "latest_product": report.latest_product,
                "latest_control": report.latest_control,
                "latest_engine": report.latest_engine,
                "latest_release_tag": release.as_ref().map(|r| &r.tag_name),
                "release_url": release.as_ref().and_then(|r| r.html_url.as_deref()),
                "asset_name": selected_asset.map(|a| a.name.as_str()),
                "asset_url": selected_asset.map(|a| a.browser_download_url.as_str()),
                "git_commits_behind": git_behind,
                "product_update_available": report.product_update_available,
                "engine_update_available": report.engine_update_available,
                "update_available": update_available,
            })
        );
    } else {
        println!("Strust update check ({})", report.feed);
        println!(
            "  mode:    {detected_mode}{}",
            repo_dir
                .as_ref()
                .map(|p| format!(" ({})", p.display()))
                .unwrap_or_default()
        );
        println!(
            "  version: {} -> {}",
            report.current_product,
            report.latest_product.as_deref().unwrap_or("unknown")
        );
        if report.latest_engine.is_some() {
            println!(
                "  engine:  {} -> {}",
                report.current_build,
                report.latest_engine.as_deref().unwrap_or("unknown")
            );
        }
        if let Some(n) = git_behind {
            println!("  git:     {n} commit(s) behind origin/main");
        }
        if let Some(rel) = release.as_ref() {
            if let Some(url) = rel.html_url.as_deref() {
                println!("  release: {url}");
            }
            if let Some(asset) = selected_asset {
                println!("  asset:   {}", asset.name);
            }
        }
        if update_available {
            println!("  status:  update available");
        } else {
            println!("  status:  up to date");
        }
    }
    ExitCode::SUCCESS
}

/// Entry point for `strust update`. Always returns `Some(ExitCode)` (never falls back to Python).
pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let opts = match parse_args(args) {
        Ok(Some(o)) => o,
        Ok(None) => {
            print!("{HELP_TEXT}");
            return Some(ExitCode::SUCCESS);
        }
        Err(msg) => {
            eprintln!("strust update: {msg}");
            return Some(ExitCode::from(2));
        }
    };

    if opts.check {
        return Some(run_check(&opts));
    }

    let machine = opts.is_machine();
    let plan = match resolve_plan(&opts) {
        Ok(p) => p,
        Err(msg) => return Some(emit_error(&msg, machine, 6)),
    };

    if opts.dry_run {
        println!("{}", format_dry_run_plan(&plan, machine));
        return Some(ExitCode::SUCCESS);
    }

    let prompt = match &plan {
        ResolvedPlan::Source { repo_dir, .. } => format!(
            "Update Strust from source ({}) and replace ~/.local/bin/strust?",
            repo_dir.display()
        ),
        ResolvedPlan::Release {
            feed_url,
            target_binary,
        } => format!(
            "Update {} from {}?",
            target_binary.display(),
            feed_url
        ),
    };

    if !confirm_action(&prompt, &opts) {
        if machine {
            println!(
                "{}",
                json!({
                    "schema_version": 1,
                    "ok": true,
                    "cancelled": true,
                    "mode": opts.mode.as_str(),
                })
            );
        } else {
            println!("Update cancelled.");
        }
        return Some(ExitCode::SUCCESS);
    }

    let result = match &plan {
        ResolvedPlan::Source {
            repo_dir,
            built_binary,
            target_binary,
        } => execute_source_update(repo_dir, built_binary, target_binary, &opts),
        ResolvedPlan::Release {
            feed_url,
            target_binary,
        } => execute_release_update(feed_url, target_binary, &opts),
    };

    match result {
        Ok(mut payload) => {
            if let Some(strata_bin) = crate::serve::resolve_strata_runtime(None) {
                if !opts.quiet && !opts.json {
                    println!(
                        "Updating Strata backend engines & control ({} update)...",
                        strata_bin.display()
                    );
                }
                let strata_status = Command::new(&strata_bin)
                    .arg("update")
                    .stdin(Stdio::inherit())
                    .stdout(if opts.json || opts.quiet {
                        Stdio::null()
                    } else {
                        Stdio::inherit()
                    })
                    .stderr(if opts.json || opts.quiet {
                        Stdio::null()
                    } else {
                        Stdio::inherit()
                    })
                    .status();
                let strata_ok = strata_status.as_ref().is_ok_and(|s| s.success());
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("strata_backend_updated".to_string(), json!(strata_ok));
                }
                if !strata_ok && !opts.quiet && !opts.json {
                    eprintln!(
                        "strust update: warning: Strata backend update did not complete cleanly (exit {:?})",
                        strata_status.ok().and_then(|s| s.code())
                    );
                }
            }
            let prune_res = crate::extra_cmds::prune_component_backups(
                &crate::extra_cmds::default_components_dir(),
                3,
                false,
            );
            if let Ok(ref rep) = prune_res {
                if rep.pruned_count > 0 {
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert(
                            "pruned_backups".to_string(),
                            json!({
                                "count": rep.pruned_count,
                                "bytes_freed": rep.total_bytes_freed,
                            }),
                        );
                    }
                }
            }

            if machine {
                println!("{payload}");
            } else if !opts.quiet {
                match &plan {
                    ResolvedPlan::Source { target_binary, .. } => {
                        println!(
                            "Updated {} from source (strata was not touched).",
                            target_binary.display()
                        );
                    }
                    ResolvedPlan::Release { target_binary, .. } => {
                        if payload.get("updated").and_then(Value::as_bool) == Some(true) {
                            let tag = payload
                                .get("latest_release_tag")
                                .and_then(Value::as_str)
                                .unwrap_or("latest");
                            println!(
                                "Updated {} to {} (strata was not touched).",
                                target_binary.display(),
                                tag
                            );
                        }
                    }
                }
                match prune_res {
                    Ok(rep) if rep.pruned_count > 0 => {
                        println!(
                            "Pruned {} old component backup(s), freed {}.",
                            rep.pruned_count,
                            crate::tui_catalog::format_size(rep.total_bytes_freed)
                        );
                    }
                    Err(err) => {
                        eprintln!("strust update: warning: failed to prune old component backups: {err}");
                    }
                    _ => {}
                }
            }
            Some(ExitCode::SUCCESS)
        }
        Err(msg) => Some(emit_error(&msg, machine, 6)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn make_fake_repo(base: &Path) -> PathBuf {
        let repo = base.join("Strust");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(repo.join("cli")).unwrap();
        fs::write(repo.join("cli").join("Cargo.toml"), "[package]\nname = \"strata-cli\"\n").unwrap();
        repo
    }

    #[test]
    fn default_url_points_to_efeisot_strust_releases() {
        assert_eq!(
            default_feed_url(),
            "https://api.github.com/repos/Efeisot/Strust/releases/latest"
        );
    }

    #[test]
    fn compares_versions_and_evaluates_local_feed() {
        assert!(version_is_newer("0.2.39", "0.2.38"));
        assert!(!version_is_newer("0.2.38", "0.2.38"));
        assert!(!version_is_newer("0.2.37", "0.2.38"));
        assert!(version_is_newer("0.1.91", "0.1.90"));
        assert!(version_is_newer("v0.2.41", "0.2.40"));
        assert!(!version_is_newer("v0.2.40", "0.2.40"));

        let next_product = bump_patch(PRODUCT_VERSION);
        let next_build = bump_patch(BUILD_VERSION);
        let feed = json!({
            "schema_version": 1,
            "app": {"version": next_product},
            "control": {"linux-x86_64": {"version": next_build}},
            "engine": [
                {"platform": "linux-x86_64", "backend": "hip", "version": "0.1.90"},
                {"platform": "linux-x86_64", "backend": "cuda", "version": next_build}
            ]
        });
        let report = evaluate_feed("test://feed", &feed).unwrap();
        assert_eq!(report.current_product, PRODUCT_VERSION);
        assert_eq!(report.current_build, BUILD_VERSION);
        assert_eq!(report.latest_product.as_deref(), Some(next_product.as_str()));
        assert_eq!(report.latest_control.as_deref(), Some(next_build.as_str()));
        assert_eq!(report.latest_engine.as_deref(), Some(next_build.as_str()));
        assert!(report.product_update_available);
        assert!(report.engine_update_available);
        assert!(report.update_available);
    }

    #[test]
    fn parses_github_release_newer_equal_older() {
        let higher = format!("v{}", bump_patch(PRODUCT_VERSION));
        let equal = format!("v{PRODUCT_VERSION}");
        let lower = "v0.0.1".to_string();

        let make_release = |tag: &str| {
            json!({
                "tag_name": tag,
                "name": format!("Strust {tag}"),
                "html_url": format!("https://github.com/Efeisot/Strust/releases/tag/{tag}"),
                "assets": [
                    {
                        "name": "strust-linux-x86_64.sha256",
                        "browser_download_url": "https://example.com/strust-linux-x86_64.sha256",
                        "size": 90
                    },
                    {
                        "name": "strust-linux-x86_64",
                        "browser_download_url": "https://example.com/strust-linux-x86_64",
                        "size": 123456
                    },
                    {
                        "name": "strust-linux-aarch64",
                        "browser_download_url": "https://example.com/strust-linux-aarch64",
                        "size": 123000
                    }
                ]
            })
        };

        let newer_json = make_release(&higher);
        let rel = parse_github_release(&newer_json).unwrap();
        assert_eq!(rel.tag_name, higher);
        assert_eq!(
            rel.html_url.as_deref(),
            Some(format!("https://github.com/Efeisot/Strust/releases/tag/{higher}").as_str())
        );
        assert!(version_is_newer(&rel.tag_name, PRODUCT_VERSION));
        assert_eq!(
            select_release_asset_for(&rel, "linux", "x86_64").map(|a| a.name.as_str()),
            Some("strust-linux-x86_64")
        );
        assert_eq!(
            select_release_asset_for(&rel, "linux", "aarch64").map(|a| a.name.as_str()),
            Some("strust-linux-aarch64")
        );
        assert_eq!(select_release_asset_for(&rel, "macos", "aarch64"), None);
        let no_bin_rel = GitHubRelease {
            tag_name: higher.clone(),
            name: None,
            html_url: None,
            assets: vec![ReleaseAsset {
                name: "strust-linux-x86_64.sha256".to_string(),
                browser_download_url: "https://example.com/sha".to_string(),
                size: Some(64),
            }],
        };
        assert_eq!(select_release_asset_for(&no_bin_rel, "linux", "x86_64"), None);
        let report_newer = evaluate_feed("test://gh", &newer_json).unwrap();
        assert!(report_newer.product_update_available);
        assert!(report_newer.update_available);

        let eq_json = make_release(&equal);
        let rel_eq = parse_github_release(&eq_json).unwrap();
        assert!(!version_is_newer(&rel_eq.tag_name, PRODUCT_VERSION));
        let report_eq = evaluate_feed("test://gh", &eq_json).unwrap();
        assert!(!report_eq.product_update_available);
        assert!(!report_eq.update_available);

        let old_json = make_release(&lower);
        let rel_old = parse_github_release(&old_json).unwrap();
        assert!(!version_is_newer(&rel_old.tag_name, PRODUCT_VERSION));
        let report_old = evaluate_feed("test://gh", &old_json).unwrap();
        assert!(!report_old.product_update_available);
        assert!(!report_old.update_available);
    }

    #[test]
    fn parses_cli_flags_and_rejects_conflicts() {
        let check = parse_args(&os_args(&["--check", "--json"]))
            .unwrap()
            .unwrap();
        assert!(check.check);
        assert!(check.json);
        assert!(check.is_machine());
        assert_eq!(check.mode, UpdateMode::Auto);

        let src = parse_args(&os_args(&["--from-source", "--dry-run", "--yes"]))
            .unwrap()
            .unwrap();
        assert_eq!(src.mode, UpdateMode::Source);
        assert!(src.dry_run);
        assert!(src.yes);
        assert!(!src.check);

        let rel = parse_args(&os_args(&[
            "--from-release",
            "--feed",
            "https://example.com/release.json",
            "--output",
            "json",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(rel.mode, UpdateMode::Release);
        assert_eq!(rel.feed.as_deref(), Some("https://example.com/release.json"));
        assert_eq!(rel.output, "json");
        assert!(rel.is_machine());

        assert!(parse_args(&os_args(&["--help"])).unwrap().is_none());
        assert!(parse_args(&os_args(&["--from-source", "--from-release"])).is_err());
        assert!(parse_args(&os_args(&["--unknown-flag"])).is_err());
        assert!(parse_args(&os_args(&["--feed"])).is_err());
    }

    #[test]
    fn dry_run_source_mode_plan_and_strata_safety() {
        let dir = env::temp_dir().join(format!("strust-update-dryrun-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let repo = make_fake_repo(&dir);
        let target = dir.join(".local").join("bin").join("strust");
        let built = repo.join("cli").join("target").join("release").join("strust");

        let detected = detect_repo_dir(Some(repo.as_os_str()), None, None, false);
        assert_eq!(detected.as_deref(), Some(repo.as_path()));

        let plan = ResolvedPlan::Source {
            repo_dir: repo.clone(),
            built_binary: built.clone(),
            target_binary: target.clone(),
        };

        let human = format_dry_run_plan(&plan, false);
        assert!(human.contains("mode:   source"));
        assert!(human.contains(&repo.display().to_string()));
        assert!(human.contains("git -C"));
        assert!(human.contains("pull --ff-only origin main"));
        assert!(human.contains("cargo build --release --manifest-path"));
        assert!(human.contains(&target.display().to_string()));
        assert!(human.contains("strata will NOT be touched"));

        let json_str = format_dry_run_plan(&plan, true);
        let parsed: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["dry_run"], true);
        assert_eq!(parsed["mode"], "source");
        assert_eq!(parsed["touches_strata"], false);
        assert_eq!(parsed["repo_dir"], repo.display().to_string());
        assert_eq!(parsed["target_binary"], target.display().to_string());
        assert_eq!(parsed["steps"].as_array().unwrap().len(), 4);

        // Safety check: refuse to modify any binary named strata.
        assert!(ensure_not_strata_target(Path::new("/home/user/.local/bin/strata")).is_err());
        assert!(ensure_not_strata_target(Path::new("/home/user/.local/bin/strust")).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_local_feed_file_and_reports_up_to_date() {
        let dir = env::temp_dir().join(format!("strust-feed-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let feed_path = dir.join("strata-feed.json");
        fs::write(
            &feed_path,
            serde_json::to_vec(&json!({
                "schema_version": 1,
                "app": {"version": PRODUCT_VERSION},
                "engine": [{"version": BUILD_VERSION}]
            }))
            .unwrap(),
        )
        .unwrap();

        let code = run(&[
            OsString::from("--check"),
            OsString::from("--feed"),
            OsString::from(dir.as_os_str()),
            OsString::from("--json"),
        ]);
        assert_eq!(code, Some(ExitCode::SUCCESS));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_never_returns_none_even_on_invalid_args() {
        assert_eq!(run(&os_args(&["--bogus-flag"])), Some(ExitCode::from(2)));
        assert_eq!(
            run(&os_args(&["--from-source", "--from-release"])),
            Some(ExitCode::from(2))
        );
    }

    #[test]
    fn atomically_updates_strust_symlink_without_touching_strata() {
        let dir = env::temp_dir().join(format!("strust-symlink-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let bin_dir = dir.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let strata_file = bin_dir.join("strata");
        fs::write(&strata_file, b"keep-strata").unwrap();

        let target = bin_dir.join("strust");
        let built_v1 = dir.join("v1");
        let built_v2 = dir.join("v2");
        fs::write(&built_v1, b"v1").unwrap();
        fs::write(&built_v2, b"v2").unwrap();

        atomically_update_symlink(&target, &built_v1).unwrap();
        assert_eq!(fs::read_link(&target).unwrap(), built_v1);
        atomically_update_symlink(&target, &built_v2).unwrap();
        assert_eq!(fs::read_link(&target).unwrap(), built_v2);
        assert_eq!(fs::read(&strata_file).unwrap(), b"keep-strata");
        assert!(atomically_update_symlink(&strata_file, &built_v2).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    fn bump_patch(version: &str) -> String {
        let mut parts: Vec<u64> = version
            .trim_start_matches('v')
            .split('.')
            .filter_map(|p| p.parse::<u64>().ok())
            .collect();
        if let Some(last) = parts.last_mut() {
            *last += 1;
        } else {
            parts.push(1);
        }
        parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }
}
