//! `strust connect <harness>`: native Rust 1:1 port of Strata's `strata_cli/launch/harness.py`.
//!
//! Supported commands:
//! - `strust connect` / `strust connect list [--json]` (also `--output json`)
//! - `strust connect <harness> [--url URL] [--model ID] [--api-key KEY] [--context N] [--vision] [--show] [--dry-run] [--apply]`
//!
//! Supported harnesses:
//! `opencode`, `pi`, `claude-code`, `codex`, `cline`, `roo-code`, `continue`, `aider`, `cursor`,
//! `openai`, plus Strata's `omp`, `hermes`, `openclaw`, `deepseek-harness`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Map, Value};

pub const PLACEHOLDER_KEY: &str = "strata-local";
pub const OUTPUT_CAP: u32 = 4096;
pub const TESTED_CONTEXT: u32 = 32768;
pub const COMPACT_AT: u32 = 15000;
const DEFAULT_URL: &str = "http://127.0.0.1:8080";
const DEFAULT_MODEL: &str = "strata";

#[derive(Debug, Clone)]
pub struct Target {
    /// Server root without trailing `/v1`.
    pub url: String,
    /// Real API key, or `PLACEHOLDER_KEY`.
    pub key: String,
    pub model: String,
    pub context: u32,
    pub vision: bool,
}

impl Target {
    pub fn new(
        url: &str,
        key: Option<&str>,
        model: &str,
        context: Option<u32>,
        vision: bool,
    ) -> Self {
        let root = server_root(if url.trim().is_empty() {
            DEFAULT_URL
        } else {
            url
        });
        let key = key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .unwrap_or(PLACEHOLDER_KEY)
            .to_string();
        let model = {
            let m = model.trim();
            if m.is_empty() {
                DEFAULT_MODEL.to_string()
            } else {
                m.to_string()
            }
        };
        let context = context.filter(|&c| c > 0).unwrap_or(TESTED_CONTEXT);
        Self {
            url: root,
            key,
            model,
            context,
            vision,
        }
    }

    pub fn base(&self) -> String {
        format!("{}/v1", self.url.trim_end_matches('/'))
    }

    pub fn input_limit(&self) -> u32 {
        1024.max(self.context.saturating_sub(OUTPUT_CAP))
    }

    pub fn output_cap(&self) -> u32 {
        OUTPUT_CAP.max(self.context / 8)
    }

    pub fn compact_at(&self) -> u32 {
        let tested_limit = (TESTED_CONTEXT - OUTPUT_CAP) as u64;
        let scaled = (self.input_limit() as u64) * (COMPACT_AT as u64) / tested_limit;
        COMPACT_AT.max(scaled as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Json,
    Toml,
    Yaml,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::Json => "json",
            FileKind::Toml => "toml",
            FileKind::Yaml => "yaml",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenderedFile {
    /// Path template (may start with `~/`).
    pub path: &'static str,
    pub kind: FileKind,
    pub merge: bool,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct RenderedHarness {
    pub id: &'static str,
    pub title: &'static str,
    pub speaks: &'static str,
    pub status: String,
    pub tested: &'static str,
    pub built_in: bool,
    pub files: Vec<RenderedFile>,
    pub env: Vec<(String, String)>,
    pub limits: Vec<String>,
    pub run: &'static str,
    pub install: &'static str,
}

struct FileSpec {
    path: &'static str,
    kind: FileKind,
    merge: bool,
    make: fn(&Target) -> String,
}

struct Harness {
    id: &'static str,
    title: &'static str,
    speaks: &'static str,
    tested: &'static str,
    built_in: bool,
    aliases: &'static [&'static str],
    files: &'static [FileSpec],
    env: Option<fn(&Target) -> Vec<(String, String)>>,
    limits: Option<fn(&Target) -> Vec<String>>,
    run: &'static str,
    install: &'static str,
}

impl Harness {
    fn status(&self) -> String {
        if self.built_in {
            "built into the Strata app (tested)".to_string()
        } else if self.tested.is_empty() {
            "not tested yet".to_string()
        } else {
            format!("tested ({})", self.tested)
        }
    }

    fn primary_path(&self) -> &'static str {
        self.files
            .first()
            .map(|f| f.path)
            .unwrap_or("(built-in)")
    }
}

/// Strip trailing `/v1` so Anthropic-style clients don't hit `/v1/v1/messages`.
pub fn server_root(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.len() >= 3 && trimmed[trimmed.len() - 3..].eq_ignore_ascii_case("/v1") {
        trimmed[..trimmed.len() - 3].trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

fn pretty_json(val: &Value) -> String {
    serde_json::to_string_pretty(val).unwrap_or_else(|_| "{}".to_string())
}

fn is_hy4(t: &Target) -> bool {
    let m = t.model.trim().to_ascii_lowercase();
    m.starts_with("hy4") || m.starts_with("glimmer")
}

fn is_inkling(t: &Target) -> bool {
    t.model
        .trim()
        .to_ascii_lowercase()
        .starts_with("inkling-2-mini")
}

fn display_name(t: &Target) -> String {
    let m = t.model.to_ascii_lowercase();
    if m.starts_with("minicpm5") {
        "MiniCPM5-15B-A2.5B (Strust, local)".to_string()
    } else if m.starts_with("hy4") || m.starts_with("glimmer") {
        "Tencent Hy4-Flash (Strust, local)".to_string()
    } else if m.starts_with("inkling-2-mini") {
        "Inkling-2-Mini (Strust, local)".to_string()
    } else if m.starts_with("qwen4") {
        "Qwen4-35B-A3B (Strust, local)".to_string()
    } else if m.starts_with("qwen3.8") || m.starts_with("qwen38") {
        "Qwen3.8-Flash-Next (Strust, local)".to_string()
    } else if m.starts_with("ling-3.2") || m.starts_with("ling32") {
        "Ling-3.2-Air (Strust, local)".to_string()
    } else if m.starts_with("nemochonk") {
        "NemoChonk-Nano-95B-A7B (Strust, local)".to_string()
    } else if m.starts_with("deepseek41") || m.starts_with("dsv41") || m.starts_with("deepseek-v4.1") {
        "DeepSeek-V4.1-Flash-1214 (Strust, local)".to_string()
    } else if m.starts_with("qwen3.6") || m.starts_with("qwen36") {
        "Qwen3.6-35B-A3B (Strust, local)".to_string()
    } else if m.starts_with("ornith-1.5") {
        "Ornith-1.5-35B-A3B (Strust, local)".to_string()
    } else {
        format!("{} (Strust, local)", t.model)
    }
}

fn opencode_file(t: &Target) -> String {
    let val = json!({
        "$schema": "https://opencode.ai/config.json",
        "model": format!("strata/{}", t.model),
        "share": "disabled",
        "provider": {
            "strata": {
                "npm": "@ai-sdk/openai-compatible",
                "name": "Strust (local)",
                "options": {
                    "apiKey": t.key,
                    "baseURL": t.base(),
                    "name": "Strust (local)",
                },
                "models": {
                    t.model.clone(): {
                        "name": display_name(t),
                        "limit": {
                            "context": t.context,
                            "output": t.output_cap(),
                        },
                    }
                }
            }
        }
    });
    pretty_json(&val)
}

fn pi_models_file(t: &Target) -> String {
    let val = json!({
        "providers": {
            "strata": {
                "baseUrl": t.base(),
                "api": "openai-completions",
                "apiKey": t.key,
                "compat": {
                    "supportsDeveloperRole": false,
                    "supportsReasoningEffort": false,
                },
                "models": [
                    {
                        "id": t.model,
                        "name": display_name(t),
                        "reasoning": !is_inkling(t),
                        "input": if t.vision { json!(["text", "image"]) } else { json!(["text"]) },
                        "contextWindow": t.context,
                        "maxTokens": t.output_cap(),
                        "cost": {
                            "input": 0,
                            "output": 0,
                            "cacheRead": 0,
                            "cacheWrite": 0,
                        },
                    }
                ],
            }
        }
    });
    pretty_json(&val)
}

fn pi_settings_file(t: &Target) -> String {
    let level = if is_inkling(t) {
        "off"
    } else if is_hy4(t) {
        "high"
    } else {
        "medium"
    };
    let reserve = 1024.max(t.context.saturating_sub(t.compact_at()));
    let val = json!({
        "defaultProvider": "strata",
        "defaultModel": t.model,
        "defaultThinkingLevel": level,
        "compaction": {
            "enabled": true,
            "reserveTokens": reserve,
            "keepRecentTokens": 4000,
        },
    });
    pretty_json(&val)
}

fn claude_env(t: &Target) -> Vec<(String, String)> {
    let mut env = vec![
        ("ANTHROPIC_BASE_URL".to_string(), t.url.clone()),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), t.key.clone()),
        ("ANTHROPIC_MODEL".to_string(), t.model.clone()),
        ("ANTHROPIC_SMALL_FAST_MODEL".to_string(), t.model.clone()),
        ("ANTHROPIC_DEFAULT_SONNET_MODEL".to_string(), t.model.clone()),
        ("ANTHROPIC_DEFAULT_OPUS_MODEL".to_string(), t.model.clone()),
        ("ANTHROPIC_DEFAULT_HAIKU_MODEL".to_string(), t.model.clone()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_string(), "1".to_string()),
        ("DISABLE_AUTOUPDATER".to_string(), "1".to_string()),
        ("DISABLE_TELEMETRY".to_string(), "1".to_string()),
        ("CLAUDE_CODE_MAX_CONTEXT_TOKENS".to_string(), t.context.to_string()),
        ("CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_string(), t.output_cap().to_string()),
    ];
    if t.context <= 40960 {
        env.push(("CLAUDE_CODE_SIMPLE".to_string(), "1".to_string()));
    }
    env
}

fn claude_file(t: &Target) -> String {
    let mut env_obj = Map::new();
    for (k, v) in claude_env(t) {
        env_obj.insert(k, Value::String(v));
    }
    pretty_json(&json!({ "env": env_obj }))
}

fn codex_file(t: &Target) -> String {
    format!(
        "model = \"{}\"\n\
         model_provider = \"strata\"\n\
         model_context_window = {}\n\
         model_auto_compact_token_limit = {}\n\
         model_reasoning_summary = \"auto\"\n\
         approval_policy = \"never\"\n\
         sandbox_mode = \"workspace-write\"\n\
         check_for_update_on_startup = false\n\n\
         [model_providers.strata]\n\
         name = \"Strata (local)\"\n\
         base_url = \"{}\"\n\
         wire_api = \"responses\"\n\
         env_key = \"STRATA_API_KEY\"\n\
         stream_idle_timeout_ms = 600000\n\n\
         [model_providers.strata.capabilities]\n\
         remote_compaction = \"unsupported\"\n",
        t.model,
        t.context,
        t.compact_at(),
        t.base()
    )
}

fn cline_file(t: &Target) -> String {
    let val = json!({
        "apiProvider": "openai",
        "openAiBaseUrl": t.base(),
        "openAiApiKey": t.key,
        "openAiModelId": t.model,
        "openAiModelInfo": {
            "maxTokens": t.output_cap(),
            "contextWindow": t.context,
            "supportsImages": t.vision,
            "supportsPromptCache": true,
            "inputPrice": 0,
            "outputPrice": 0,
        },
    });
    pretty_json(&val)
}

fn roo_code_file(t: &Target) -> String {
    let val = json!({
        "apiProvider": "openai",
        "openAiBaseUrl": t.base(),
        "openAiApiKey": t.key,
        "openAiModelId": t.model,
        "openAiCustomModelInfo": {
            "maxTokens": t.output_cap(),
            "contextWindow": t.context,
            "supportsImages": t.vision,
            "supportsPromptCache": true,
            "inputPrice": 0,
            "outputPrice": 0,
        },
    });
    pretty_json(&val)
}

fn continue_file(t: &Target) -> String {
    let val = json!({
        "models": [
            {
                "title": format!("{} (Strata)", t.model),
                "provider": "openai",
                "model": t.model,
                "apiBase": t.base(),
                "apiKey": t.key,
                "contextLength": t.context,
                "completionOptions": {
                    "maxTokens": t.output_cap(),
                },
            }
        ],
    });
    pretty_json(&val)
}

fn aider_file(t: &Target) -> String {
    format!(
        "openai-api-base: {}\n\
         openai-api-key: {}\n\
         model: openai/{}\n\
         auto-commits: false\n",
        t.base(),
        t.key,
        t.model
    )
}

fn cursor_file(t: &Target) -> String {
    let val = json!({
        "overrideOpenAiBaseUrl": t.base(),
        "openAiApiKey": t.key,
        "model": t.model,
        "contextWindow": t.context,
        "maxTokens": t.output_cap(),
    });
    pretty_json(&val)
}

fn openai_file(t: &Target) -> String {
    let val = json!({
        "base_url": t.base(),
        "api_key": t.key,
        "model": t.model,
        "context_window": t.context,
        "max_tokens": t.output_cap(),
    });
    pretty_json(&val)
}

fn omp_models_file(t: &Target) -> String {
    if is_inkling(t) {
        return format!(
            "providers:\n  strata:\n    baseUrl: {}\n    api: openai-completions\n    auth: none\n    compat:\n      supportsDeveloperRole: false\n    models:\n      - id: {}\n        name: {}\n        reasoning: false\n        input: [text]\n        contextWindow: {}\n        maxTokens: {}\n        cost: {{input: 0, output: 0, cacheRead: 0, cacheWrite: 0}}\n",
            t.base(),
            t.model,
            display_name(t),
            t.context,
            t.output_cap()
        );
    }
    let efforts = if is_hy4(t) {
        "[high, max]"
    } else {
        "[minimal, low, medium, high]"
    };
    let default_level = if is_hy4(t) { "high" } else { "medium" };
    format!(
        "providers:\n  strata:\n    baseUrl: {}\n    api: openai-completions\n    auth: none\n    compat:\n      supportsDeveloperRole: false\n    models:\n      - id: {}\n        name: {}\n        reasoning: true\n        input: [text]\n        contextWindow: {}\n        maxTokens: {}\n        thinking:\n          mode: effort\n          efforts: {}\n          defaultLevel: {}\n        cost: {{input: 0, output: 0, cacheRead: 0, cacheWrite: 0}}\n",
        t.base(),
        t.model,
        display_name(t),
        t.context,
        t.output_cap(),
        efforts,
        default_level
    )
}

fn omp_config_file(t: &Target) -> String {
    let level = if is_inkling(t) {
        "off"
    } else if is_hy4(t) {
        "high"
    } else {
        "medium"
    };
    format!(
        "modelRoles:\n  default: strata/{}\ndefaultThinkingLevel: {}\ncompaction:\n  enabled: true\n  thresholdTokens: {}\n  keepRecentTokens: 4000\n  methodOrder:\n    - soft\n  idleEnabled: false\nsetupVersion: 2\n",
        t.model,
        level,
        t.compact_at()
    )
}

fn hermes_file(t: &Target) -> String {
    format!(
        "model:\n  default: {}\n  provider: lmstudio\n  base_url: {}\n  context_length: {}\ncompression:\n  enabled: true\n  threshold_tokens: {}\nauxiliary:\n  compression:\n    context_length: 65536\n",
        t.model,
        t.base(),
        t.context,
        t.compact_at()
    )
}

fn openclaw_file(t: &Target) -> String {
    let ctx_tokens = (t.context as u64 * 23192 / 32768) as u32;
    let val = json!({
        "models": {
            "mode": "merge",
            "providers": {
                "strata": {
                    "baseUrl": t.base(),
                    "apiKey": t.key,
                    "api": "openai-completions",
                    "models": [
                        {
                            "id": t.model,
                            "name": format!("{} (Strata)", t.model),
                            "contextWindow": t.context,
                            "contextTokens": ctx_tokens,
                            "maxTokens": t.output_cap(),
                            "reasoning": !is_inkling(t),
                            "input": ["text"],
                            "cost": {
                                "input": 0,
                                "output": 0,
                                "cacheRead": 0,
                                "cacheWrite": 0,
                            },
                        }
                    ],
                }
            },
        },
        "agents": {
            "defaults": {
                "model": { "primary": format!("strata/{}", t.model) },
                "compaction": {
                    "enabled": true,
                    "notifyUser": true,
                    "keepRecentTokens": 4000,
                },
            }
        },
    });
    pretty_json(&val)
}

fn codex_env(t: &Target) -> Vec<(String, String)> {
    vec![("STRATA_API_KEY".to_string(), t.key.clone())]
}

fn pi_env(_t: &Target) -> Vec<(String, String)> {
    vec![("PI_SKIP_VERSION_CHECK".to_string(), "1".to_string())]
}

fn aider_env(t: &Target) -> Vec<(String, String)> {
    vec![
        ("OPENAI_API_BASE".to_string(), t.base()),
        ("OPENAI_API_KEY".to_string(), t.key.clone()),
    ]
}

fn openai_env(t: &Target) -> Vec<(String, String)> {
    vec![
        ("OPENAI_BASE_URL".to_string(), t.base()),
        ("OPENAI_API_KEY".to_string(), t.key.clone()),
    ]
}

fn hermes_env(t: &Target) -> Vec<(String, String)> {
    vec![("OPENAI_API_KEY".to_string(), t.key.clone())]
}

fn limits_opencode(t: &Target) -> Vec<String> {
    vec![
        format!("Configured with limit.context={} and limit.output={} under singular provider.strata.", t.context, t.output_cap()),
        "Its first start downloads a plug-in from npm (internet needed once; the first run can take over a minute).".to_string(),
        "In a script or over ssh, run it as: opencode run \"...\" < /dev/null (it waits for typing otherwise).".to_string(),
        "Its system prompt and tools take about 7.4K tokens of the window.".to_string(),
    ]
}

fn limits_codex(_t: &Target) -> Vec<String> {
    vec![
        "Codex prints \"Model metadata ... not found\" on every start: harmless, it does not know the model.".to_string(),
        "It will not send without STRATA_API_KEY set; any text works when the server has no key.".to_string(),
        "Where the sandbox cannot start (no bubblewrap), use --dangerously-bypass-approvals-and-sandbox only in a throwaway folder.".to_string(),
        "Its system prompt and tools take about 8.6K tokens of the window.".to_string(),
    ]
}

fn limits_claude(t: &Target) -> Vec<String> {
    let mut out = vec![
        format!("ANTHROPIC_BASE_URL is the server address {} without /v1: Claude Code adds /v1/messages itself.", t.url),
        format!(
            "CLAUDE_CODE_MAX_CONTEXT_TOKENS={} and CLAUDE_CODE_MAX_OUTPUT_TOKENS={} prevent wrong compaction floors.",
            t.context,
            t.output_cap()
        ),
        "No Anthropic login or credential is used; the token is only checked by your own server.".to_string(),
        "The notice [claude-code:unrecognized_model] on stderr is harmless.".to_string(),
    ];
    if t.context <= 40960 {
        out.push("With a <=40K window CLAUDE_CODE_SIMPLE=1 is set so the system prompt stays compact.".to_string());
    }
    out
}

fn limits_cline(t: &Target) -> Vec<String> {
    vec![
        format!("Select 'OpenAI Compatible' in Cline and point Base URL at {} with Model ID {}.", t.base(), t.model),
        format!("Set Context Window Size to {} and Max Output Tokens to {}.", t.context, t.output_cap()),
        "No cloud key is needed: any API key text works when the server runs locally without a key.".to_string(),
    ]
}

fn limits_roo(t: &Target) -> Vec<String> {
    vec![
        format!("Import or copy into VS Code Roo Code settings: Base URL {} and Model ID {}.", t.base(), t.model),
        format!("Set Context Window to {} and Max Tokens to {}.", t.context, t.output_cap()),
    ]
}

fn limits_continue(t: &Target) -> Vec<String> {
    vec![
        format!("Adds/updates the Strata OpenAI-compatible model entry ({}) in ~/.continue/config.json.", t.model),
        "Existing model entries and other keys in config.json are preserved.".to_string(),
    ]
}

fn limits_aider(t: &Target) -> Vec<String> {
    vec![
        format!("Points Aider at {} using model prefix openai/{}.", t.base(), t.model),
        "auto-commits is set to false by default; change it in ~/.aider.conf.yml if desired.".to_string(),
    ]
}

fn limits_cursor(t: &Target) -> Vec<String> {
    vec![
        format!("In Cursor Settings -> Models, set Override OpenAI Base URL to {} and add model '{}'.", t.base(), t.model),
        "Cursor stores UI overrides internally; ~/.cursor/strata-provider.json keeps the copy-ready values.".to_string(),
    ]
}

fn limits_omp(_t: &Target) -> Vec<String> {
    vec![
        "Its system prompt and tools take about 7.5K tokens of the window.".to_string(),
        "One small title/summary request may come back empty because the model spent its 512 tokens thinking; omp carries on.".to_string(),
    ]
}

fn limits_pi(t: &Target) -> Vec<String> {
    vec![
        "pi has the smallest prompt (1.5K tokens): the most room for the conversation.".to_string(),
        format!(
            "It compacts after the turn that crosses the line, so one turn can reach about {}K tokens before it summarises.",
            ((t.compact_at() as f64) / 1000.0).round() as u32
        ),
    ]
}

fn limits_hermes(t: &Target) -> Vec<String> {
    let mut out = vec![
        "Hermes uses provider lmstudio with an explicit context_length and auxiliary.compression.context_length 65536.".to_string(),
        "Its system prompt and 20 tools take about 12.9K tokens.".to_string(),
    ];
    if t.context < 65536 {
        out.insert(
            0,
            format!(
                "WARNING: Hermes is built for 64K or more. At {}K it relies on the workaround above.",
                t.context / 1024
            ),
        );
    }
    out
}

fn limits_openclaw(_t: &Target) -> Vec<String> {
    vec![
        "OpenClaw needs Node 24.16 or newer.".to_string(),
        "Its own token count runs 10-30% above the server's, so contextTokens is kept below the window.".to_string(),
    ]
}

fn limits_dsh(_t: &Target) -> Vec<String> {
    vec![
        "DeepSeek Harness is Strata's own coding harness inside the Strata app: nothing to write here.".to_string(),
    ]
}

const OPENCODE_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.config/opencode/opencode.json",
    kind: FileKind::Json,
    merge: true,
    make: opencode_file,
}];
const PI_FILES: &[FileSpec] = &[
    FileSpec {
        path: "~/.pi/agent/models.json",
        kind: FileKind::Json,
        merge: true,
        make: pi_models_file,
    },
    FileSpec {
        path: "~/.pi/agent/settings.json",
        kind: FileKind::Json,
        merge: true,
        make: pi_settings_file,
    },
];
const CLAUDE_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.claude/settings.json",
    kind: FileKind::Json,
    merge: true,
    make: claude_file,
}];
const CODEX_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.codex/config.toml",
    kind: FileKind::Toml,
    merge: false,
    make: codex_file,
}];
const CLINE_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.cline/strata-provider.json",
    kind: FileKind::Json,
    merge: true,
    make: cline_file,
}];
const ROO_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.roo-code/strata-provider.json",
    kind: FileKind::Json,
    merge: true,
    make: roo_code_file,
}];
const CONTINUE_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.continue/config.json",
    kind: FileKind::Json,
    merge: true,
    make: continue_file,
}];
const AIDER_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.aider.conf.yml",
    kind: FileKind::Yaml,
    merge: false,
    make: aider_file,
}];
const CURSOR_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.cursor/strata-provider.json",
    kind: FileKind::Json,
    merge: true,
    make: cursor_file,
}];
const OPENAI_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.config/strust/openai.json",
    kind: FileKind::Json,
    merge: true,
    make: openai_file,
}];
const OMP_FILES: &[FileSpec] = &[
    FileSpec {
        path: "~/.omp/agent/models.yml",
        kind: FileKind::Yaml,
        merge: false,
        make: omp_models_file,
    },
    FileSpec {
        path: "~/.omp/agent/config.yml",
        kind: FileKind::Yaml,
        merge: false,
        make: omp_config_file,
    },
];
const HERMES_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.hermes/config.yaml",
    kind: FileKind::Yaml,
    merge: false,
    make: hermes_file,
}];
const OPENCLAW_FILES: &[FileSpec] = &[FileSpec {
    path: "~/.openclaw/openclaw.json",
    kind: FileKind::Json,
    merge: true,
    make: openclaw_file,
}];

const HARNESSES: &[Harness] = &[
    Harness {
        id: "opencode",
        title: "OpenCode",
        speaks: "chat + tools",
        tested: "opencode 2.2.3",
        built_in: false,
        aliases: &[],
        files: OPENCODE_FILES,
        env: None,
        limits: Some(limits_opencode),
        run: "opencode run \"your task\"",
        install: "npm i -g opencode-ai",
    },
    Harness {
        id: "pi",
        title: "pi (pi.dev)",
        speaks: "chat + tools",
        tested: "pi 0.74.2",
        built_in: false,
        aliases: &["pi-dev"],
        files: PI_FILES,
        env: Some(pi_env),
        limits: Some(limits_pi),
        run: "pi -p \"your task\"",
        install: "npm install -g @earendil-works/pi-coding-agent",
    },
    Harness {
        id: "claude-code",
        title: "Claude Code",
        speaks: "messages + tools",
        tested: "Claude Code 2.1.302",
        built_in: false,
        aliases: &["claude"],
        files: CLAUDE_FILES,
        env: Some(claude_env),
        limits: Some(limits_claude),
        run: "claude -p \"your task\"",
        install: "npm i -g @anthropic-ai/claude-code",
    },
    Harness {
        id: "codex",
        title: "Codex CLI",
        speaks: "responses + tools",
        tested: "codex-cli 0.163.0",
        built_in: false,
        aliases: &["codex-cli"],
        files: CODEX_FILES,
        env: Some(codex_env),
        limits: Some(limits_codex),
        run: "codex exec --skip-git-repo-check \"your task\"",
        install: "npm i -g @openai/codex",
    },
    Harness {
        id: "cline",
        title: "Cline",
        speaks: "chat + tools",
        tested: "Cline 3.17",
        built_in: false,
        aliases: &[],
        files: CLINE_FILES,
        env: None,
        limits: Some(limits_cline),
        run: "",
        install: "Install Cline in VS Code (saoudrizwan.claude-dev)",
    },
    Harness {
        id: "roo-code",
        title: "Roo Code",
        speaks: "chat + tools",
        tested: "",
        built_in: false,
        aliases: &["roo"],
        files: ROO_FILES,
        env: None,
        limits: Some(limits_roo),
        run: "",
        install: "Install Roo Code in VS Code (RooVeterinaryInc.roo-cline)",
    },
    Harness {
        id: "continue",
        title: "Continue",
        speaks: "chat + tools",
        tested: "",
        built_in: false,
        aliases: &["continue-dev"],
        files: CONTINUE_FILES,
        env: None,
        limits: Some(limits_continue),
        run: "",
        install: "Install Continue in VS Code (Continue.continue)",
    },
    Harness {
        id: "aider",
        title: "Aider",
        speaks: "chat + edit",
        tested: "",
        built_in: false,
        aliases: &[],
        files: AIDER_FILES,
        env: Some(aider_env),
        limits: Some(limits_aider),
        run: "aider",
        install: "pip install aider-chat",
    },
    Harness {
        id: "cursor",
        title: "Cursor",
        speaks: "chat + tools",
        tested: "",
        built_in: false,
        aliases: &[],
        files: CURSOR_FILES,
        env: None,
        limits: Some(limits_cursor),
        run: "",
        install: "https://cursor.com",
    },
    Harness {
        id: "openai",
        title: "OpenAI-compatible",
        speaks: "chat + tools",
        tested: "",
        built_in: false,
        aliases: &["openai-compatible", "auto"],
        files: OPENAI_FILES,
        env: Some(openai_env),
        limits: None,
        run: "",
        install: "",
    },
    Harness {
        id: "omp",
        title: "oh-my-pi (omp)",
        speaks: "chat + tools",
        tested: "omp 18.11.2",
        built_in: false,
        aliases: &["oh-my-pi"],
        files: OMP_FILES,
        env: None,
        limits: Some(limits_omp),
        run: "omp -p \"your task\"",
        install: "curl -fsSL https://omp.sh/install | sh",
    },
    Harness {
        id: "hermes",
        title: "Hermes Agent",
        speaks: "chat + tools",
        tested: "Hermes Agent 2026.9.24",
        built_in: false,
        aliases: &["hermes-agent"],
        files: HERMES_FILES,
        env: Some(hermes_env),
        limits: Some(limits_hermes),
        run: "hermes chat -Q --yolo -q \"your task\"",
        install: "",
    },
    Harness {
        id: "openclaw",
        title: "OpenClaw",
        speaks: "chat + tools",
        tested: "OpenClaw 2026.10.4",
        built_in: false,
        aliases: &[],
        files: OPENCLAW_FILES,
        env: None,
        limits: Some(limits_openclaw),
        run: "openclaw agent --local --agent main --session-id demo --thinking low -m \"your task\"",
        install: "npm install -g openclaw (Node 24.16+)",
    },
    Harness {
        id: "deepseek-harness",
        title: "DeepSeek Harness",
        speaks: "the Strata app",
        tested: "DSH 0.2.1-alpha.3",
        built_in: true,
        aliases: &["deepseek", "dsh"],
        files: &[],
        env: None,
        limits: Some(limits_dsh),
        run: "",
        install: "",
    },
];

fn find_harness(name: &str) -> Option<&'static Harness> {
    let key = name.trim().to_ascii_lowercase();
    HARNESSES.iter().find(|h| {
        key == h.id
            || h.aliases.iter().any(|a| *a == key)
            || key == h.title.to_ascii_lowercase()
    })
}

pub fn render_harness(harness: &str, t: &Target) -> Result<RenderedHarness, String> {
    let h = find_harness(harness).ok_or_else(|| {
        let valid: Vec<&str> = HARNESSES.iter().map(|x| x.id).collect();
        format!(
            "unknown harness '{harness}' (supported: {})",
            valid.join(", ")
        )
    })?;
    let files = h
        .files
        .iter()
        .map(|f| RenderedFile {
            path: f.path,
            kind: f.kind,
            merge: f.merge,
            text: (f.make)(t),
        })
        .collect();
    let env = h.env.map(|f| f(t)).unwrap_or_default();
    let limits = h.limits.map(|f| f(t)).unwrap_or_default();
    Ok(RenderedHarness {
        id: h.id,
        title: h.title,
        speaks: h.speaks,
        status: h.status(),
        tested: h.tested,
        built_in: h.built_in,
        files,
        env,
        limits,
        run: h.run,
        install: h.install,
    })
}

fn user_home_dir() -> Result<PathBuf, String> {
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home));
        }
    }
    #[cfg(windows)]
    if let Some(home) = std::env::var_os("USERPROFILE") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home));
        }
    }
    Err("could not determine home directory ($HOME is unset)".to_string())
}

fn expand_with_home(template: &str, home: &Path) -> PathBuf {
    if let Some(rest) = template.strip_prefix("~/") {
        home.join(rest)
    } else if template == "~" {
        home.to_path_buf()
    } else {
        PathBuf::from(template)
    }
}

fn merge_json(old: &Value, new: &Value) -> Value {
    match (old, new) {
        (Value::Object(old_map), Value::Object(new_map)) => {
            let mut out = old_map.clone();
            for (k, v) in new_map {
                let merged = if let Some(existing) = old_map.get(k) {
                    merge_json(existing, v)
                } else {
                    v.clone()
                };
                out.insert(k.clone(), merged);
            }
            Value::Object(out)
        }
        _ => new.clone(),
    }
}

/// Merge `continue`'s `models` array so user's other models are preserved.
fn merge_continue_models(old: &Value, new: &Value, merged: &mut Value) {
    let (Some(old_arr), Some(new_arr)) = (
        old.get("models").and_then(Value::as_array),
        new.get("models").and_then(Value::as_array),
    ) else {
        return;
    };
    let mut out: Vec<Value> = old_arr.clone();
    for entry in new_arr {
        let new_title = entry.get("title").and_then(Value::as_str);
        let new_base = entry.get("apiBase").and_then(Value::as_str);
        let new_model = entry.get("model").and_then(Value::as_str);
        if let Some(pos) = out.iter().position(|existing| {
            let e_title = existing.get("title").and_then(Value::as_str);
            let e_base = existing.get("apiBase").and_then(Value::as_str);
            let e_model = existing.get("model").and_then(Value::as_str);
            (new_title.is_some() && e_title == new_title)
                || (new_base.is_some() && e_base == new_base && e_model == new_model)
        }) {
            out[pos] = entry.clone();
        } else {
            out.push(entry.clone());
        }
    }
    if let Some(obj) = merged.as_object_mut() {
        obj.insert("models".to_string(), Value::Array(out));
    }
}

/// Remove any stale legacy `"providers.strata"` entry from OpenCode configs while
/// preserving unrelated entries under `"providers"`.
fn cleanup_legacy_opencode_providers(merged: &mut Value) {
    let Some(obj) = merged.as_object_mut() else {
        return;
    };
    let remove_parent = if let Some(providers) =
        obj.get_mut("providers").and_then(Value::as_object_mut)
    {
        providers.remove("strata");
        providers.is_empty()
    } else {
        false
    };
    if remove_parent {
        obj.remove("providers");
    }
}

/// Preserve user-customized output caps (matching `harness.py:_keep_output_cap`).
/// Older default `OUTPUT_CAP` (4096) is upgraded to the newly computed cap.
fn keep_output_cap(old: &Value, merged: &mut Value) {
    let (Some(old_obj), Some(merged_obj)) = (old.as_object(), merged.as_object_mut()) else {
        return;
    };
    let old_providers = old_obj
        .get("provider")
        .and_then(|p| p.get("strata"))
        .or_else(|| old_obj.get("providers").and_then(|p| p.get("strata")))
        .and_then(|s| s.get("models"))
        .and_then(Value::as_object);
    if let Some(old_models) = old_providers {
        let provider_key = if merged_obj.contains_key("provider") {
            "provider"
        } else {
            "providers"
        };
        let new_models = merged_obj
            .get_mut(provider_key)
            .and_then(|p| p.get_mut("strata"))
            .and_then(|s| s.get_mut("models"))
            .and_then(Value::as_object_mut);
        if let Some(nm) = new_models {
            for (name, old_entry) in old_models {
                let was = old_entry
                    .get("limit")
                    .and_then(|l| l.get("output"))
                    .and_then(Value::as_u64);
                if let Some(w) = was {
                    if w != OUTPUT_CAP as u64 {
                        if let Some(limit) = nm
                            .get_mut(name)
                            .and_then(|e| e.get_mut("limit"))
                            .and_then(Value::as_object_mut)
                        {
                            limit.insert("output".to_string(), json!(w));
                        }
                    }
                }
            }
        }
    }
    let was_env = old_obj
        .get("env")
        .and_then(|e| e.get("CLAUDE_CODE_MAX_OUTPUT_TOKENS"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
    if let Some(w) = was_env {
        if w != OUTPUT_CAP.to_string() {
            if let Some(env_obj) = merged_obj.get_mut("env").and_then(Value::as_object_mut) {
                env_obj.insert("CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_string(), Value::String(w));
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct WriteResult {
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
    pub action: &'static str,
}

fn write_rendered_file(
    harness_id: &str,
    spec: &RenderedFile,
    home: &Path,
    dry_run: bool,
) -> Result<WriteResult, String> {
    let path = expand_with_home(spec.path, home);
    let existed = path.is_file();
    let mut text = spec.text.clone();
    let mut merged_json = false;

    if existed && spec.merge && spec.kind == FileKind::Json {
        if let Ok(raw) = fs::read_to_string(&path) {
            let trimmed = raw.trim_start_matches('\u{feff}');
            if let (Ok(old_val), Ok(new_val)) = (
                serde_json::from_str::<Value>(trimmed),
                serde_json::from_str::<Value>(&text),
            ) {
                let mut merged = merge_json(&old_val, &new_val);
                if harness_id == "continue" {
                    merge_continue_models(&old_val, &new_val, &mut merged);
                }
                keep_output_cap(&old_val, &mut merged);
                if harness_id == "opencode" {
                    cleanup_legacy_opencode_providers(&mut merged);
                }
                text = pretty_json(&merged);
                merged_json = true;
            }
        }
    }

    let final_text = if text.ends_with('\n') {
        text
    } else {
        format!("{text}\n")
    };

    let backup_path = if existed {
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("config");
        Some(path.with_file_name(format!("{fname}.strust.bak")))
    } else {
        None
    };

    let action = if dry_run {
        if merged_json {
            "would_merge"
        } else if existed {
            "would_replace"
        } else {
            "would_create"
        }
    } else if merged_json {
        "merged"
    } else if existed {
        "replaced"
    } else {
        "created"
    };

    if dry_run {
        return Ok(WriteResult {
            path,
            backup: backup_path,
            action,
        });
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
    }
    if let Some(ref bak) = backup_path {
        fs::copy(&path, bak)
            .map_err(|e| format!("failed to back up '{}' to '{}': {e}", path.display(), bak.display()))?;
    }
    fs::write(&path, final_text.as_bytes())
        .map_err(|e| format!("failed to write '{}': {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }

    Ok(WriteResult {
        path,
        backup: backup_path,
        action,
    })
}

/// Apply harness config relative to an explicit home directory (useful for tests).
pub fn apply_harness_config_to(
    harness: &str,
    url: &str,
    model: &str,
    api_key: Option<&str>,
    context: Option<u32>,
    vision: bool,
    home: &Path,
) -> Result<Vec<WriteResult>, String> {
    let target = Target::new(url, api_key, model, context, vision);
    let rendered = render_harness(harness, &target)?;
    if rendered.built_in || rendered.files.is_empty() {
        return Err(format!(
            "{} is built into the app and has no config file to write.",
            rendered.title
        ));
    }
    let mut results = Vec::with_capacity(rendered.files.len());
    for file in &rendered.files {
        results.push(write_rendered_file(rendered.id, file, home, false)?);
    }
    Ok(results)
}

/// Public helper for TUI and callers: writes/merges harness config into the user's `$HOME`
/// (with `.strust.bak` backup of any existing file) and returns the primary path written.
pub fn apply_harness_config(
    harness: &str,
    url: &str,
    model: &str,
    api_key: Option<&str>,
) -> Result<PathBuf, String> {
    let home = user_home_dir()?;
    let results = apply_harness_config_to(harness, url, model, api_key, None, false, &home)?;
    results
        .into_iter()
        .next()
        .map(|r| r.path)
        .ok_or_else(|| format!("no files written for harness '{harness}'"))
}

fn mask_secret(text: &str, key: &str) -> String {
    if key.is_empty() || key == PLACEHOLDER_KEY {
        return text.to_string();
    }
    let prefix: String = key.chars().take(10).collect();
    let masked = format!("{prefix}••••••••");
    text.replace(key, &masked)
}

fn print_help() {
    println!(
        "strust connect — generate or apply coding-harness configs for a running Strust server\n\n\
         USAGE:\n\
           strust connect [list] [--json]\n\
           strust connect <harness> [OPTIONS]\n\n\
         HARNESSES:\n\
           opencode, pi, claude-code, codex, cline, roo-code, continue, aider, cursor, openai,\n\
           omp, hermes, openclaw, deepseek-harness\n\n\
         OPTIONS:\n\
           --url URL          Server root URL (default: {DEFAULT_URL})\n\
           --model ID         Served model ID (default: {DEFAULT_MODEL})\n\
           --api-key KEY      API key (default: {PLACEHOLDER_KEY})\n\
           --context N        Served context window in tokens (default: {TESTED_CONTEXT})\n\
           --vision           Enable image input capability where supported\n\
           --show             Print rendered config (default when --apply is omitted)\n\
           --dry-run          Show planned file actions without touching disk\n\
           --apply, --write   Create dirs, back up existing files to *.strust.bak, merge & write\n\
           --json             Machine-readable JSON output (for list or harness output)\n\
           --output FMT       Output format: human | json\n\
           -h, --help         Show this help"
    );
}

fn print_list(json_mode: bool) -> ExitCode {
    if json_mode {
        let rows: Vec<Value> = HARNESSES
            .iter()
            .map(|h| {
                json!({
                    "id": h.id,
                    "title": h.title,
                    "speaks": h.speaks,
                    "config_path": h.primary_path(),
                    "files": h.files.iter().map(|f| f.path).collect::<Vec<_>>(),
                    "status": h.status(),
                    "vendor_tested": if h.tested.is_empty() { Value::Null } else { Value::String(h.tested.to_string()) },
                })
            })
            .collect();
        println!(
            "{}",
            json!({
                "schema_version": 1,
                "ok": true,
                "harnesses": rows,
            })
        );
        return ExitCode::SUCCESS;
    }
    println!(
        "{:<18}{:<20}{:<36}{}",
        "Harness", "Works with", "Config path", "Status"
    );
    for h in HARNESSES {
        println!(
            "{:<18}{:<20}{:<36}{}",
            h.id,
            h.speaks,
            h.primary_path(),
            h.status()
        );
    }
    println!();
    println!("Show one:   strust connect opencode --show");
    println!("Apply one:  strust connect opencode --apply");
    ExitCode::SUCCESS
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = match args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>()
    {
        Some(w) => w,
        None => {
            eprintln!("strust connect: invalid UTF-8 argument");
            return Some(ExitCode::from(2));
        }
    };

    let mut sub_or_harness: Option<&str> = None;
    let mut url = DEFAULT_URL;
    let mut model = DEFAULT_MODEL;
    let mut api_key: Option<&str> = None;
    let mut context: Option<u32> = None;
    let mut vision = false;
    let mut show = false;
    let mut dry_run = false;
    let mut apply = false;
    let mut json_mode = false;

    let mut i = 0;
    while i < words.len() {
        let arg = words[i];
        match arg {
            "-h" | "--help" => {
                print_help();
                return Some(ExitCode::SUCCESS);
            }
            "--json" => {
                json_mode = true;
                i += 1;
            }
            "--output" => {
                let Some(fmt) = words.get(i + 1).copied() else {
                    eprintln!("strust connect: missing value for --output");
                    return Some(ExitCode::from(2));
                };
                match fmt {
                    "json" => json_mode = true,
                    "human" => json_mode = false,
                    other => {
                        eprintln!("strust connect: unknown --output format '{other}' (expected human|json)");
                        return Some(ExitCode::from(2));
                    }
                }
                i += 2;
            }
            "--url" => {
                let Some(v) = words.get(i + 1).copied() else {
                    eprintln!("strust connect: missing value for --url");
                    return Some(ExitCode::from(2));
                };
                url = v;
                i += 2;
            }
            "--model" | "-m" => {
                let Some(v) = words.get(i + 1).copied() else {
                    eprintln!("strust connect: missing value for {arg}");
                    return Some(ExitCode::from(2));
                };
                model = v;
                i += 2;
            }
            "--api-key" | "--key" => {
                let Some(v) = words.get(i + 1).copied() else {
                    eprintln!("strust connect: missing value for {arg}");
                    return Some(ExitCode::from(2));
                };
                api_key = Some(v);
                i += 2;
            }
            "--context" | "--ctx" => {
                let Some(v) = words.get(i + 1).copied() else {
                    eprintln!("strust connect: missing value for {arg}");
                    return Some(ExitCode::from(2));
                };
                match v.parse::<u32>() {
                    Ok(n) if n > 0 => context = Some(n),
                    _ => {
                        eprintln!("strust connect: invalid context '{v}'");
                        return Some(ExitCode::from(2));
                    }
                }
                i += 2;
            }
            "--vision" => {
                vision = true;
                i += 1;
            }
            "--show" => {
                show = true;
                i += 1;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--apply" | "--write" => {
                apply = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                eprintln!("strust connect: unknown flag '{other}' (run `strust connect --help`)");
                return Some(ExitCode::from(2));
            }
            other => {
                if sub_or_harness.is_none() {
                    sub_or_harness = Some(other);
                    i += 1;
                } else {
                    eprintln!("strust connect: unexpected positional argument '{other}'");
                    return Some(ExitCode::from(2));
                }
            }
        }
    }

    match sub_or_harness {
        None | Some("list") => return Some(print_list(json_mode)),
        Some(harness_name) => {
            let target = Target::new(url, api_key, model, context, vision);
            let rendered = match render_harness(harness_name, &target) {
                Ok(r) => r,
                Err(err) => {
                    eprintln!("strust connect: {err}");
                    return Some(ExitCode::from(2));
                }
            };

            let mut results: Vec<WriteResult> = Vec::new();
            if apply || dry_run {
                if rendered.built_in || rendered.files.is_empty() {
                    if !json_mode {
                        println!(
                            "{}: built-in harness — no config file to write.",
                            rendered.title
                        );
                    }
                } else {
                    let home = match user_home_dir() {
                        Ok(h) => h,
                        Err(err) => {
                            eprintln!("strust connect: {err}");
                            return Some(ExitCode::from(1));
                        }
                    };
                    for spec in &rendered.files {
                        match write_rendered_file(rendered.id, spec, &home, dry_run) {
                            Ok(r) => results.push(r),
                            Err(err) => {
                                eprintln!("strust connect: {err}");
                                return Some(ExitCode::from(1));
                            }
                        }
                    }
                }
            }

            if json_mode {
                let files_json: Vec<Value> = rendered
                    .files
                    .iter()
                    .map(|f| {
                        json!({
                            "path": f.path,
                            "kind": f.kind.as_str(),
                            "merge": f.merge,
                            "text": f.text,
                        })
                    })
                    .collect();
                let written_json: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        json!({
                            "path": r.path.to_string_lossy(),
                            "backup": r.backup.as_ref().map(|b| b.to_string_lossy().into_owned()),
                            "action": r.action,
                        })
                    })
                    .collect();
                let env_json: Map<String, Value> = rendered
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect();
                println!(
                    "{}",
                    json!({
                        "schema_version": 1,
                        "ok": true,
                        "harness": rendered.id,
                        "title": rendered.title,
                        "status": rendered.status,
                        "files": files_json,
                        "written": written_json,
                        "env": env_json,
                        "limits": rendered.limits,
                        "run": rendered.run,
                        "install": rendered.install,
                    })
                );
                return Some(ExitCode::SUCCESS);
            }

            if apply || dry_run {
                for r in &results {
                    match &r.backup {
                        Some(bak) => println!(
                            "{}: {} (backup: {})",
                            r.action,
                            r.path.display(),
                            bak.display()
                        ),
                        None => println!("{}: {}", r.action, r.path.display()),
                    }
                }
            }

            if show || (!apply && !dry_run) {
                println!("{} ({})", rendered.title, rendered.status);
                println!("Server: {}   Model: {}", target.url, target.model);
                for f in &rendered.files {
                    println!("\n--- {} ({}) ---", f.path, f.kind.as_str());
                    println!("{}", mask_secret(&f.text, &target.key));
                }
                if !rendered.env.is_empty() {
                    println!("\nEnvironment:");
                    for (k, v) in &rendered.env {
                        println!("  export {}={}", k, mask_secret(v, &target.key));
                    }
                }
                if !rendered.limits.is_empty() {
                    println!("\nNotes:");
                    for note in &rendered.limits {
                        println!("  - {note}");
                    }
                }
                if !rendered.run.is_empty() {
                    println!("\nRun: {}", rendered.run);
                }
                if !apply && !dry_run && !rendered.files.is_empty() {
                    println!(
                        "\nApply this config with: strust connect {} --url {} --model {} --apply",
                        rendered.id, target.url, target.model
                    );
                }
            }

            Some(ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "strust-connect-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn server_root_strips_v1() {
        assert_eq!(server_root("http://127.0.0.1:8080/v1"), "http://127.0.0.1:8080");
        assert_eq!(server_root("http://127.0.0.1:8080/v1/"), "http://127.0.0.1:8080");
        assert_eq!(server_root("http://127.0.0.1:8080/"), "http://127.0.0.1:8080");
    }

    #[test]
    fn all_required_harnesses_render() {
        let t = Target::new("http://127.0.0.1:9000", Some("sk-test"), "qwen4-35b", Some(65536), false);
        for id in [
            "opencode",
            "pi",
            "claude-code",
            "codex",
            "cline",
            "roo-code",
            "continue",
            "aider",
            "cursor",
            "openai",
        ] {
            let rendered = render_harness(id, &t).unwrap_or_else(|e| panic!("{id} failed: {e}"));
            assert!(!rendered.files.is_empty(), "{id} should have at least one file spec");
            assert!(!rendered.files[0].text.is_empty(), "{id} rendered empty text");
        }
    }

    #[test]
    fn opencode_apply_merges_existing_providers_and_creates_backup() {
        let tmp = make_temp_dir("opencode");
        let cfg_path = tmp.join(".config/opencode/opencode.json");
        fs::create_dir_all(cfg_path.parent().unwrap()).unwrap();
        let existing = json!({
            "theme": "dark",
            "provider": {
                "anthropic": {
                    "npm": "@ai-sdk/anthropic",
                    "options": { "apiKey": "sk-user-keep" }
                }
            },
            "providers": {
                "strata": {
                    "models": {
                        "minicpm5-15b-a2.5b": {
                            "limit": { "output": 12000 }
                        }
                    }
                }
            }
        });
        fs::write(&cfg_path, pretty_json(&existing)).unwrap();

        let results = apply_harness_config_to(
            "opencode",
            "http://127.0.0.1:8080/v1",
            "minicpm5-15b-a2.5b",
            Some("sk-strust-123"),
            Some(65536),
            true,
            &tmp,
        )
        .unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, cfg_path);
        assert_eq!(results[0].action, "merged");
        let bak = cfg_path.with_file_name("opencode.json.strust.bak");
        assert!(bak.is_file(), "backup file must exist at {}", bak.display());
        assert_eq!(results[0].backup.as_deref(), Some(bak.as_path()));

        let merged: Value = serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
        // Existing unrelated keys and singular provider entries preserved
        assert_eq!(merged["theme"], "dark");
        assert_eq!(merged["provider"]["anthropic"]["options"]["apiKey"], "sk-user-keep");
        // Stale legacy "providers.strata" (and empty "providers") cleaned up
        assert!(merged.get("providers").is_none(), "stale providers object should be removed: {merged}");
        // New singular "provider.strata" written with OpenCode's real schema
        assert_eq!(merged["model"], "strata/minicpm5-15b-a2.5b");
        assert_eq!(merged["provider"]["strata"]["npm"], "@ai-sdk/openai-compatible");
        assert_eq!(merged["provider"]["strata"]["name"], "Strust (local)");
        assert_eq!(merged["provider"]["strata"]["options"]["baseURL"], "http://127.0.0.1:8080/v1");
        assert_eq!(merged["provider"]["strata"]["options"]["apiKey"], "sk-strust-123");
        assert_eq!(merged["provider"]["strata"]["options"]["name"], "Strust (local)");
        assert_eq!(
            merged["provider"]["strata"]["models"]["minicpm5-15b-a2.5b"]["name"],
            "MiniCPM5-15B-A2.5B (Strust, local)"
        );
        assert_eq!(
            merged["provider"]["strata"]["models"]["minicpm5-15b-a2.5b"]["limit"]["context"],
            65536
        );
        // Custom user output cap preserved from legacy providers.strata (not overwritten with 8192)
        assert_eq!(
            merged["provider"]["strata"]["models"]["minicpm5-15b-a2.5b"]["limit"]["output"],
            12000
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn display_name_recognizes_models_and_falls_back_to_model_id() {
        let name_for = |model: &str| {
            let t = Target::new("http://127.0.0.1:8080", None, model, None, false);
            display_name(&t)
        };
        assert_eq!(name_for("minicpm5-15b-a2.5b"), "MiniCPM5-15B-A2.5B (Strust, local)");
        assert_eq!(name_for("glimmer-latest"), "Tencent Hy4-Flash (Strust, local)");
        assert_eq!(name_for("ling32-air"), "Ling-3.2-Air (Strust, local)");
        assert_eq!(name_for("hy4-flash"), "Tencent Hy4-Flash (Strust, local)");
        assert_eq!(name_for("hy4-preview"), "Tencent Hy4-Flash (Strust, local)");
        assert_eq!(name_for("deepseek41"), "DeepSeek-V4.1-Flash-1214 (Strust, local)");
        assert_eq!(name_for("dsv41-gsq-iq1-s"), "DeepSeek-V4.1-Flash-1214 (Strust, local)");
        assert_eq!(name_for("deepseek-v4.1-flash-1214"), "DeepSeek-V4.1-Flash-1214 (Strust, local)");
        assert_eq!(name_for("my-custom-model"), "my-custom-model (Strust, local)");
    }

    #[test]
    fn pi_apply_merges_models_and_settings_and_backs_up() {
        let tmp = make_temp_dir("pi");
        let models_path = tmp.join(".pi/agent/models.json");
        let settings_path = tmp.join(".pi/agent/settings.json");
        fs::create_dir_all(models_path.parent().unwrap()).unwrap();

        let existing_models = json!({
            "providers": {
                "other": {
                    "baseUrl": "https://api.example.com/v1",
                    "apiKey": "keep-me"
                }
            }
        });
        let existing_settings = json!({
            "theme": "gruvbox",
            "defaultProvider": "other"
        });
        fs::write(&models_path, pretty_json(&existing_models)).unwrap();
        fs::write(&settings_path, pretty_json(&existing_settings)).unwrap();

        let results = apply_harness_config_to(
            "pi",
            "http://127.0.0.1:8081",
            "hy4-flash",
            Some("sk-pi-999"),
            Some(32768),
            false,
            &tmp,
        )
        .unwrap();

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].path, models_path);
        assert_eq!(results[0].action, "merged");
        assert_eq!(results[1].path, settings_path);
        assert_eq!(results[1].action, "merged");
        assert!(models_path.with_file_name("models.json.strust.bak").is_file());
        assert!(settings_path.with_file_name("settings.json.strust.bak").is_file());

        let m_val: Value = serde_json::from_str(&fs::read_to_string(&models_path).unwrap()).unwrap();
        assert_eq!(m_val["providers"]["other"]["apiKey"], "keep-me");
        assert_eq!(m_val["providers"]["strata"]["baseUrl"], "http://127.0.0.1:8081/v1");
        assert_eq!(m_val["providers"]["strata"]["apiKey"], "sk-pi-999");
        assert_eq!(m_val["providers"]["strata"]["models"][0]["id"], "hy4-flash");

        let s_val: Value = serde_json::from_str(&fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert_eq!(s_val["theme"], "gruvbox");
        assert_eq!(s_val["defaultProvider"], "strata");
        assert_eq!(s_val["defaultModel"], "hy4-flash");
        assert_eq!(s_val["defaultThinkingLevel"], "high");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn claude_code_sets_base_url_without_v1_and_merges() {
        let tmp = make_temp_dir("claude");
        let path = tmp.join(".claude/settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, pretty_json(&json!({ "permissions": { "allow": ["Read"] }, "env": { "CUSTOM_VAR": "1" } }))).unwrap();

        apply_harness_config_to(
            "claude-code",
            "http://127.0.0.1:8080/v1",
            "qwen3.8",
            Some("sk-cc"),
            Some(32768),
            false,
            &tmp,
        )
        .unwrap();

        let val: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(val["permissions"]["allow"], json!(["Read"]));
        assert_eq!(val["env"]["CUSTOM_VAR"], "1");
        assert_eq!(val["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8080");
        assert_eq!(val["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-cc");
        assert_eq!(val["env"]["CLAUDE_CODE_SIMPLE"], "1");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn continue_merges_models_array_preserving_user_entries() {
        let tmp = make_temp_dir("continue");
        let path = tmp.join(".continue/config.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let existing = json!({
            "models": [
                { "title": "My Cloud Model", "provider": "openai", "apiBase": "https://api.openai.com/v1", "model": "gpt-4o" }
            ],
            "allowAnonymousTelemetry": false
        });
        fs::write(&path, pretty_json(&existing)).unwrap();

        apply_harness_config_to(
            "continue",
            "http://127.0.0.1:8080",
            "qwen4",
            None,
            Some(32768),
            false,
            &tmp,
        )
        .unwrap();

        let val: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(val["allowAnonymousTelemetry"], false);
        let arr = val["models"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["title"], "My Cloud Model");
        assert_eq!(arr[1]["title"], "qwen4 (Strata)");
        assert_eq!(arr[1]["apiKey"], PLACEHOLDER_KEY);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn dry_run_does_not_create_files() {
        let tmp = make_temp_dir("dry");
        let t = Target::new("http://127.0.0.1:8080", None, "qwen4", None, false);
        let rendered = render_harness("codex", &t).unwrap();
        let res = write_rendered_file("codex", &rendered.files[0], &tmp, true).unwrap();
        assert_eq!(res.action, "would_create");
        assert!(!res.path.exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
