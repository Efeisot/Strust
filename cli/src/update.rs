//! `strata update --check`: read-only check against the upstream signed feed URL or a local feed file.
//!
//! Full self-updating / component downloads keep the Python fallback when present.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{json, Value};

const PRODUCT_VERSION: &str = env!("STRATA_PRODUCT_VERSION");
const BUILD_VERSION: &str = env!("STRATA_BUILD_VERSION");
const DEFAULT_FEED_BASE: &str = "https://github.com/Niko1221/Strata/releases/latest/download";
const MAX_FEED_BYTES: usize = 4 * 1024 * 1024;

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

pub fn default_feed_url() -> String {
    let name = if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "strata-feed-linux-aarch64.json"
    } else {
        "strata-feed.json"
    };
    format!("{DEFAULT_FEED_BASE}/{name}")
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

pub fn evaluate_feed(feed_source: &str, raw: &Value) -> Result<UpdateCheckReport, String> {
    let obj = raw
        .as_object()
        .ok_or_else(|| "update feed is not a JSON object".to_string())?;

    let latest_product = obj
        .get("app")
        .and_then(Value::as_object)
        .and_then(|app| app.get("version"))
        .and_then(Value::as_str)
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

fn load_feed_json(feed: &str) -> Result<Value, String> {
    if feed.starts_with("http://") || feed.starts_with("https://") {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(15))
            .timeout(Duration::from_secs(20))
            .build();
        let resp = agent
            .get(feed)
            .set("Accept", "application/json")
            .set("User-Agent", &format!("Strata-Terminal/{PRODUCT_VERSION}"))
            .call()
            .map_err(|e| format!("failed to fetch update feed: {e}"))?;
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
        p.join("strata-feed.json")
    } else {
        p.to_path_buf()
    };
    let bytes = fs::read(&file_path)
        .map_err(|e| format!("cannot read update feed '{}': {e}", file_path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("update feed is not valid JSON: {e}"))
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<Vec<_>>>()?;
    let mut check = false;
    let mut feed: Option<String> = None;
    let mut output = "human";
    let mut json_flag = false;

    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" => {
                println!(
                    "usage: strata update --check [--feed URL_OR_PATH] [--output human|json] [--json]"
                );
                return Some(ExitCode::SUCCESS);
            }
            "--check" => {
                check = true;
                i += 1;
            }
            "--feed" => {
                let Some(val) = words.get(i + 1).copied() else {
                    eprintln!("strata update: missing value for --feed");
                    return Some(ExitCode::from(2));
                };
                feed = Some(val.to_string());
                i += 2;
            }
            "--output" => {
                let Some(val) = words.get(i + 1).copied() else {
                    eprintln!("strata update: missing value for --output");
                    return Some(ExitCode::from(2));
                };
                if !matches!(val, "human" | "json" | "jsonl") {
                    eprintln!("strata update: invalid --output '{val}'");
                    return Some(ExitCode::from(2));
                }
                output = val;
                i += 2;
            }
            "--json" => {
                json_flag = true;
                i += 1;
            }
            "--quiet" => i += 1,
            _ => return None,
        }
    }

    if !check {
        return None;
    }

    let machine = json_flag || output == "json" || output == "jsonl";
    let feed_source = feed
        .or_else(|| env::var("STRATA_UPDATE_FEED").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(default_feed_url);

    let report = match load_feed_json(&feed_source).and_then(|v| evaluate_feed(&feed_source, &v)) {
        Ok(r) => r,
        Err(msg) => {
            if machine {
                println!(
                    "{}",
                    json!({"schema_version": 1, "ok": false, "error": {"code": 6, "message": msg}})
                );
            } else {
                eprintln!("strata update: {msg}");
            }
            return Some(ExitCode::from(6));
        }
    };

    if machine {
        println!(
            "{}",
            json!({
                "schema_version": 1,
                "ok": true,
                "check_only": true,
                "feed": report.feed,
                "current_product": report.current_product,
                "current_build": report.current_build,
                "latest_product": report.latest_product,
                "latest_control": report.latest_control,
                "latest_engine": report.latest_engine,
                "product_update_available": report.product_update_available,
                "engine_update_available": report.engine_update_available,
                "update_available": report.update_available,
            })
        );
    } else {
        println!("Strata update check ({})", report.feed);
        println!(
            "  product: {} -> {}",
            report.current_product,
            report.latest_product.as_deref().unwrap_or("unknown")
        );
        println!(
            "  engine:  {} -> {}",
            report.current_build,
            report.latest_engine.as_deref().unwrap_or("unknown")
        );
        if report.update_available {
            println!("  status:  update available");
        } else {
            println!("  status:  up to date");
        }
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_and_evaluates_local_feed() {
        assert!(version_is_newer("0.2.39", "0.2.38"));
        assert!(!version_is_newer("0.2.38", "0.2.38"));
        assert!(!version_is_newer("0.2.37", "0.2.38"));
        assert!(version_is_newer("0.1.91", "0.1.90"));

        let feed = json!({
            "schema_version": 1,
            "app": {"version": "0.2.41"},
            "control": {"linux-x86_64": {"version": "0.1.93"}},
            "engine": [
                {"platform": "linux-x86_64", "backend": "hip", "version": "0.1.90"},
                {"platform": "linux-x86_64", "backend": "cuda", "version": "0.1.93"}
            ]
        });
        let report = evaluate_feed("test://feed", &feed).unwrap();
        assert_eq!(report.current_product, PRODUCT_VERSION);
        assert_eq!(report.current_build, BUILD_VERSION);
        assert_eq!(report.latest_product.as_deref(), Some("0.2.41"));
        assert_eq!(report.latest_control.as_deref(), Some("0.1.93"));
        assert_eq!(report.latest_engine.as_deref(), Some("0.1.93"));
        assert!(report.product_update_available);
        assert!(report.engine_update_available);
        assert!(report.update_available);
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
}
