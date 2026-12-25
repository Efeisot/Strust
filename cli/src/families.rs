//! `strata families`: built-in model family metadata shared by `strata families` and `strata estimate`.

use std::ffi::OsString;
use std::process::ExitCode;

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FamilySpec {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub title: &'static str,
    pub arch: &'static str,
    pub engine: &'static str,
    pub total_params_b: f64,
    pub active_params_b: f64,
    pub default_active_gb: f64,
    pub default_quant: &'static str,
    pub max_context: u32,
    pub kv_formats: &'static [&'static str],
    pub vision: bool,
    pub drafter: Option<&'static str>,
    pub notes: &'static str,
}

pub const FAMILIES: &[FamilySpec] = &[
    FamilySpec {
        id: "minicpm5",
        aliases: &["minicpm5_moe", "minicpm5-15b-a2.5b", "mc5"],
        title: "OpenBMB MiniCPM5-15B-A2.5B",
        arch: "minicpm5_moe",
        engine: "strata-minicpm5",
        total_params_b: 15.0,
        active_params_b: 2.5,
        default_active_gb: 2.0,
        default_quant: "Q4_K_M",
        max_context: 131_072,
        kv_formats: &["fp16", "q8_0"],
        vision: false,
        drafter: None,
        notes: "Native Strust HIP/CPU engine; dense gated attention + 160 experts top-16 + 1 leading dense FFN.",
    },
    FamilySpec {
        id: "glimmer",
        aliases: &["muse-glimmer", "muse_glimmer", "muse-glimmer-1.5-30b"],
        title: "Meta Muse-Glimmer 1.5 30B",
        arch: "muse-glimmer",
        engine: "strata-glimmer",
        total_params_b: 30.0,
        active_params_b: 30.0,
        default_active_gb: 11.0,
        default_quant: "GSQ-RCO-IQ2_XS",
        max_context: 131_072,
        kv_formats: &["fp16", "q8_0", "q4_0"],
        vision: true,
        drafter: Some("dflash-2 (Q4_K)"),
        notes: "Upstream v0.2.38 52-layer hybrid sliding/full attention + QK-norm + logit softcap; ViT-G/14 mmproj.",
    },
    FamilySpec {
        id: "qwen4",
        aliases: &["qwen4-35b-a3b", "qwen4exp", "qwen3.8-flash-next"],
        title: "Qwen4-35B-A3B / Qwen3.8-Flash-Next",
        arch: "qwen4exp",
        engine: "strata",
        total_params_b: 35.0,
        active_params_b: 3.0,
        default_active_gb: 3.2,
        default_quant: "UD-Q4_K_XL",
        max_context: 1_048_576,
        kv_formats: &["fp16", "q8_0", "q4_0", "k8v4"],
        vision: true,
        drafter: Some("mtp / dflash-2"),
        notes: "Hybrid Gated-DeltaNet + gated attention with PLE and 1M context.",
    },
    FamilySpec {
        id: "nemochonk",
        aliases: &["nemochonk-nano-95b-a7b", "mistral5-nemochonk"],
        title: "Mistral 5 NemoChonk-Nano-95B-A7B",
        arch: "nemochonk",
        engine: "strata-nemochonk",
        total_params_b: 95.2,
        active_params_b: 6.7,
        default_active_gb: 6.7,
        default_quant: "Compact / Ultra (.strata)",
        max_context: 262_144,
        kv_formats: &["bf16", "q8_0", "q4_0"],
        vision: true,
        drafter: Some("DMTP-5"),
        notes: "Upstream v0.2.36/v0.2.40 72-sublayer Megatron hybrid (32 GDP, 8 NoPE DSA, 28 x 512-expert MoE, 4 dense); GSQ-RCO GGUF ready.",
    },
    FamilySpec {
        id: "deepseek41",
        aliases: &["dsv41", "deepseek-v4.1", "deepseek-v4.1-flash", "deepseek-v4.1-flash-1214"],
        title: "DeepSeek-V4.1-Flash-1214",
        arch: "deepseek41",
        engine: "strata-dsv41",
        total_params_b: 550.0,
        active_params_b: 14.0,
        default_active_gb: 7.2,
        default_quant: "GSQ-RCO-IQ1_S",
        max_context: 1_048_576,
        kv_formats: &["fp16", "q8_0", "q4_0"],
        vision: true,
        drafter: Some("DSpark-3 MoE (MXFP4)"),
        notes: "Upstream v0.2.40 40-layer MoE (hidden 5120, 384 routed experts top-6, Engram layers 1 & 14); direct 5-shard GSQ-RCO GGUF + DSpark-3 + Vision mmproj; param counts estimated from shard geometry.",
    },
    FamilySpec {
        id: "hy4-flash",
        aliases: &["hy41-flash", "hy_v4_flash", "hy4flash", "hy4"],
        title: "Tencent Hy4.1-Flash",
        arch: "hy_v4_flash",
        engine: "strata-hy4",
        total_params_b: 220.0,
        active_params_b: 12.0,
        default_active_gb: 10.0,
        default_quant: "IQ2_CH",
        max_context: 1_048_576,
        kv_formats: &["int8", "fp16"],
        vision: true,
        drafter: Some("DFly2.1 (Q8_0)"),
        notes: "Upstream v0.2.43 AngelSlim Hy4.1-Flash GGUF (220B-A12B, 30x512 SWA ring KV up to 1M ctx, shared FP8 Engram shard 2); DFly2.1 Q8_0 drafter + BF16 Vision mmproj.",
    },
];

pub fn find_family(name: &str) -> Option<&'static FamilySpec> {
    let needle = name.trim().to_ascii_lowercase();
    FAMILIES.iter().find(|f| {
        f.id == needle
            || f.arch.eq_ignore_ascii_case(&needle)
            || f.aliases.iter().any(|a| *a == needle)
    })
}

pub fn family_json(f: &FamilySpec) -> Value {
    json!({
        "id": f.id,
        "title": f.title,
        "arch": f.arch,
        "engine": f.engine,
        "total_params_b": f.total_params_b,
        "active_params_b": f.active_params_b,
        "default_active_gb": f.default_active_gb,
        "default_quant": f.default_quant,
        "max_context": f.max_context,
        "kv_formats": f.kv_formats,
        "vision": f.vision,
        "drafter": f.drafter,
        "notes": f.notes,
    })
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let words: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<Vec<_>>>()?;
    let mut output = "human";
    let mut json_flag = false;
    let mut target: Option<&str> = None;
    let mut i = 0;
    while i < words.len() {
        match words[i] {
            "-h" | "--help" => {
                println!(
                    "usage: strata families [FAMILY] [--output human|json] [--json]\n\
                     \x20      List supported model family metadata (minicpm5, glimmer, qwen4, nemochonk, deepseek41, hy4-flash)."
                );
                return Some(ExitCode::SUCCESS);
            }
            "--output" => {
                let v = words.get(i + 1).copied()?;
                if !matches!(v, "human" | "json") {
                    eprintln!("strata families: invalid --output '{v}' (expected human or json)");
                    return Some(ExitCode::from(2));
                }
                output = v;
                i += 2;
            }
            "--json" => {
                json_flag = true;
                i += 1;
            }
            "--quiet" => i += 1,
            arg if arg.starts_with('-') => {
                eprintln!("strata families: unknown argument '{arg}'");
                return Some(ExitCode::from(2));
            }
            arg => {
                if target.is_some() {
                    eprintln!("strata families: unexpected extra argument '{arg}'");
                    return Some(ExitCode::from(2));
                }
                target = Some(arg);
                i += 1;
            }
        }
    }

    let selected: Vec<&'static FamilySpec> = match target {
        Some(name) => match find_family(name) {
            Some(spec) => vec![spec],
            None => {
                eprintln!(
                    "strata families: unknown family '{name}' (known: minicpm5, glimmer, qwen4, nemochonk, deepseek41, hy4-flash)"
                );
                return Some(ExitCode::from(2));
            }
        },
        None => FAMILIES.iter().collect(),
    };

    if json_flag || output == "json" {
        let rows: Vec<Value> = selected.iter().map(|f| family_json(f)).collect();
        let payload = if target.is_some() {
            json!({
                "schema_version": 1,
                "ok": true,
                "family": rows[0],
            })
        } else {
            json!({
                "schema_version": 1,
                "ok": true,
                "families": rows,
            })
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_default()
        );
        return Some(ExitCode::SUCCESS);
    }

    println!(
        "{:<11} {:<13} {:<16} {:>7} {:>8} {:>9} {:<6}",
        "FAMILY", "ARCH", "ENGINE", "ACTIVE", "MAX_CTX", "DRAFTER", "VISION"
    );
    println!("{}", "-".repeat(76));
    for f in selected {
        println!(
            "{:<11} {:<13} {:<16} {:>5.1}GB {:>8} {:>9} {:<6}",
            f.id,
            f.arch,
            f.engine,
            f.default_active_gb,
            f.max_context,
            f.drafter.unwrap_or("-"),
            if f.vision { "yes" } else { "no" },
        );
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_canonical_and_alias_family_names() {
        assert_eq!(find_family("minicpm5").unwrap().arch, "minicpm5_moe");
        assert_eq!(find_family("minicpm5_moe").unwrap().id, "minicpm5");
        assert_eq!(find_family("glimmer").unwrap().arch, "muse-glimmer");
        assert_eq!(find_family("muse_glimmer").unwrap().id, "glimmer");
        assert_eq!(find_family("qwen4").unwrap().arch, "qwen4exp");
        assert_eq!(find_family("qwen4-35b-a3b").unwrap().id, "qwen4");
        assert_eq!(find_family("nemochonk").unwrap().arch, "nemochonk");
        assert_eq!(find_family("deepseek41").unwrap().arch, "deepseek41");
        assert_eq!(find_family("dsv41").unwrap().id, "deepseek41");
        assert_eq!(find_family("deepseek-v4.1").unwrap().id, "deepseek41");
        assert_eq!(find_family("hy4-flash").unwrap().arch, "hy_v4_flash");
        assert_eq!(find_family("hy41-flash").unwrap().id, "hy4-flash");
        assert_eq!(find_family("hy_v4_flash").unwrap().id, "hy4-flash");
        assert_eq!(find_family("hy4flash").unwrap().id, "hy4-flash");
        assert_eq!(find_family("hy4").unwrap().id, "hy4-flash");
        assert!(find_family("unknown-family").is_none());
    }

    #[test]
    fn json_payload_includes_v0243_hy41_flash_fields() {
        let h = find_family("hy41-flash").unwrap();
        let j = family_json(h);
        assert_eq!(j["id"], "hy4-flash");
        assert_eq!(j["arch"], "hy_v4_flash");
        assert_eq!(j["engine"], "strata-hy4");
        assert_eq!(j["vision"], true);
        assert_eq!(j["default_quant"], "IQ2_CH");
        assert_eq!(j["drafter"], "DFly2.1 (Q8_0)");
        assert_eq!(j["max_context"], 1_048_576);
    }

    #[test]
    fn json_payload_includes_v0238_glimmer_and_vision_fields() {
        let g = find_family("glimmer").unwrap();
        let j = family_json(g);
        assert_eq!(j["arch"], "muse-glimmer");
        assert_eq!(j["vision"], true);
        assert_eq!(j["drafter"], "dflash-2 (Q4_K)");
        assert_eq!(j["max_context"], 131_072);
    }

    #[test]
    fn json_payload_includes_v0240_deepseek41_and_vision_fields() {
        let d = find_family("dsv41").unwrap();
        let j = family_json(d);
        assert_eq!(j["id"], "deepseek41");
        assert_eq!(j["arch"], "deepseek41");
        assert_eq!(j["engine"], "strata-dsv41");
        assert_eq!(j["vision"], true);
        assert_eq!(j["default_quant"], "GSQ-RCO-IQ1_S");
        assert_eq!(j["drafter"], "DSpark-3 MoE (MXFP4)");
        assert_eq!(j["max_context"], 1_048_576);
    }
}
