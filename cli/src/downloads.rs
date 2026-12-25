//! Native `strata downloads` subcommand: curated catalog of models, drafters, and harness LoRA
//! adapters, local `models/` + `$STRATA_HUB_DIR` inventory scanning (including PEFT
//! `adapter_config.json` metadata), and resumable SHA-256-verified downloads via `crate::hub`.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde_json::{json, Value};

use crate::hub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Models,
    Drafters,
    Loras,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Models => "models",
            Category::Drafters => "drafters",
            Category::Loras => "loras",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "model" | "models" => Some(Category::Models),
            "drafter" | "drafters" | "draft" => Some(Category::Drafters),
            "lora" | "loras" | "adapter" | "adapters" => Some(Category::Loras),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub category: Category,
    pub repo: &'static str,
    pub family: &'static str,
    pub default_file: Option<&'static str>,
    pub approx_gb: Option<f64>,
    pub harness: Option<&'static str>,
    pub format: &'static str,
    pub notes: &'static str,
}

pub const CATALOG: &[CatalogEntry] = &[
    // --- Models: MiniCPM5-15B-A2.5B ---
    CatalogEntry {
        id: "minicpm5-q4",
        category: Category::Models,
        repo: "openbmb/MiniCPM5-15B-A2.5B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q4_K_M.gguf"),
        approx_gb: Some(9.12),
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-15B-A2.5B Q4_K_M",
    },
    CatalogEntry {
        id: "minicpm5-q8",
        category: Category::Models,
        repo: "openbmb/MiniCPM5-15B-A2.5B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q8_0.gguf"),
        approx_gb: Some(15.97),
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-15B-A2.5B Q8_0",
    },
    // --- Models: Qwen4-35B-A3B (Strata native + Unsloth + GSQ-RCO + Swift) ---
    CatalogEntry {
        id: "qwen4-compact",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-Compact-v3.strata"),
        approx_gb: Some(15.26),
        harness: None,
        format: "strata",
        notes: "Qwen4-35B-A3B Compact v3 (.strata QAT; 12-16 GB GPU)",
    },
    CatalogEntry {
        id: "qwen4-balanced",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-Balanced-v3.strata"),
        approx_gb: Some(24.87),
        harness: None,
        format: "strata",
        notes: "Qwen4-35B-A3B Balanced v3 (.strata QAT; 24 GB GPU)",
    },
    CatalogEntry {
        id: "qwen4-ultra",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-Ultra.strata"),
        approx_gb: Some(28.08),
        harness: None,
        format: "strata",
        notes: "Qwen4-35B-A3B Ultra (.strata; 32+ GB GPU)",
    },
    CatalogEntry {
        id: "qwen4-ple-q4",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-PLE-Q4.gguf"),
        approx_gb: Some(11.52),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B PLE n-gram table (Q4)",
    },
    CatalogEntry {
        id: "qwen4-ple-q8",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-PLE-Q8_0.gguf"),
        approx_gb: Some(21.76),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B PLE n-gram table (Q8_0)",
    },
    CatalogEntry {
        id: "qwen4-vision",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-Vision.strata"),
        approx_gb: Some(0.89),
        harness: None,
        format: "strata",
        notes: "Qwen4-35B-A3B Vision encoder shard",
    },
    CatalogEntry {
        id: "qwen4-loop",
        category: Category::Models,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-Loop.safetensors"),
        approx_gb: Some(0.15),
        harness: None,
        format: "safetensors",
        notes: "Qwen4-35B-A3B dual-coda loop adapter",
    },
    CatalogEntry {
        id: "qwen4-35b",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-Q4_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(24.72),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-Q4_K_XL (shard 1; +PLE)",
    },
    CatalogEntry {
        id: "qwen4-ud-iq3-xxs",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-IQ3_XXS-00001-of-00002.gguf"),
        approx_gb: Some(17.21),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-IQ3_XXS (12-16 GB GPU; +PLE)",
    },
    CatalogEntry {
        id: "qwen4-ud-iq4-xs",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-IQ4_XS-00001-of-00002.gguf"),
        approx_gb: Some(20.52),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-IQ4_XS (24 GB GPU; +PLE)",
    },
    CatalogEntry {
        id: "qwen4-ud-q4-k-m",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-Q4_K_M-00001-of-00002.gguf"),
        approx_gb: Some(23.66),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-Q4_K_M (shard 1; +PLE)",
    },
    CatalogEntry {
        id: "qwen4-ud-q5-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-Q5_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(27.84),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-Q5_K_XL (shard 1; +PLE Q5_1)",
    },
    CatalogEntry {
        id: "qwen4-ud-q6-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-Q6_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(30.45),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-Q6_K_XL (near-lossless; +PLE Q8_0)",
    },
    CatalogEntry {
        id: "qwen4-ud-q8-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen4-35B-A3B-GGUF",
        family: "qwen4",
        default_file: Some("*UD-Q8_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(40.53),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B Unsloth UD-Q8_K_XL (highest quality; +PLE Q8_0)",
    },
    CatalogEntry {
        id: "qwen4-gsq-iq2-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf"),
        approx_gb: Some(13.39),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO IQ2_S (2.75 bpw; in-file MTP)",
    },
    CatalogEntry {
        id: "qwen4-gsq-q2-k-xl",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(14.46),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Q2_K_XL (3.00 bpw K-quant; SYCL)",
    },
    CatalogEntry {
        id: "qwen4-gsq-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"),
        approx_gb: Some(15.54),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO IQ3_XXS (3.25 bpw; in-file MTP)",
    },
    CatalogEntry {
        id: "qwen4-gsq-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf"),
        approx_gb: Some(16.61),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO IQ3_S (3.50 bpw; in-file MTP)",
    },
    CatalogEntry {
        id: "qwen4-gsq-q3-k-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-Q3_K_XXS-00001-of-00002.gguf"),
        approx_gb: Some(14.46),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Q3_K_XXS (3.0 bpw K-quant)",
    },
    CatalogEntry {
        id: "qwen4-gsq-q3-k",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-Q3_K-00001-of-00002.gguf"),
        approx_gb: Some(16.61),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Q3_K (3.5 bpw K-quant)",
    },
    CatalogEntry {
        id: "qwen4-gsq-q3-k-xl",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(18.77),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Q3_K_XL (4.0 bpw K-quant)",
    },
    CatalogEntry {
        id: "qwen4-gsq-q4-k-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00001-of-00002.gguf"),
        approx_gb: Some(20.92),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Q4_K_S (4.5 bpw K-quant)",
    },
    CatalogEntry {
        id: "qwen4-gsq-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("mmproj-Qwen4-35B-A3B-BF16.gguf"),
        approx_gb: Some(0.84),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "qwen4-gsq-ngram-q8",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf"),
        approx_gb: Some(20.27),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO n-gram PLE table (Q8_0)",
    },
    CatalogEntry {
        id: "qwen4-gsq-ngram-bf16",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("ngram/Qwen4-35B-A3B-ngram-BF16.gguf"),
        approx_gb: Some(38.15),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B GSQ-RCO n-gram PLE table (BF16)",
    },
    CatalogEntry {
        id: "qwen4-gsq-iq2-s-abl",
        category: Category::Models,
        repo: "SC117/Qwen4-35B-A3B-abliterated-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ2_S-abliterated-00001-of-00002.gguf"),
        approx_gb: Some(13.39),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B SC117 abliterated GSQ-RCO IQ2_S (2.75 bpw)",
    },
    CatalogEntry {
        id: "qwen4-gsq-iq3-xxs-abl",
        category: Category::Models,
        repo: "SC117/Qwen4-35B-A3B-abliterated-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-abliterated-00001-of-00002.gguf"),
        approx_gb: Some(15.54),
        harness: None,
        format: "gguf",
        notes: "Qwen4-35B-A3B SC117 abliterated GSQ-RCO IQ3_XXS (3.25 bpw)",
    },
    CatalogEntry {
        id: "qwen4-swift-iq2-s",
        category: Category::Models,
        repo: "ukisai/Swift-Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Swift-Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf"),
        approx_gb: Some(13.39),
        harness: None,
        format: "gguf",
        notes: "Swift Qwen4-35B-A3B UkisAI GSQ-RCO IQ2_S (2.75 bpw)",
    },
    CatalogEntry {
        id: "qwen4-swift-q2-k-xl",
        category: Category::Models,
        repo: "ukisai/Swift-Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Swift-Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf"),
        approx_gb: Some(14.46),
        harness: None,
        format: "gguf",
        notes: "Swift Qwen4-35B-A3B UkisAI GSQ-RCO Q2_K_XL (3.00 bpw; SYCL)",
    },
    CatalogEntry {
        id: "qwen4-swift-iq3-xxs",
        category: Category::Models,
        repo: "ukisai/Swift-Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Swift-Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"),
        approx_gb: Some(15.54),
        harness: None,
        format: "gguf",
        notes: "Swift Qwen4-35B-A3B UkisAI GSQ-RCO IQ3_XXS (3.25 bpw)",
    },
    CatalogEntry {
        id: "qwen4-swift-iq3-s",
        category: Category::Models,
        repo: "ukisai/Swift-Qwen4-35B-A3B-GSQ-RCO-GGUF",
        family: "qwen4",
        default_file: Some("Swift-Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf"),
        approx_gb: Some(16.61),
        harness: None,
        format: "gguf",
        notes: "Swift Qwen4-35B-A3B UkisAI GSQ-RCO IQ3_S (3.50 bpw)",
    },
    // --- Models: NemoChonk-Nano-95B-A7B ---
    CatalogEntry {
        id: "nemochonk",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Ultra.strata"),
        approx_gb: Some(50.70),
        harness: None,
        format: "strata",
        notes: "NemoChonk-Nano-95B-A7B Ultra (.strata; 47.22 GiB MXFP4)",
    },
    CatalogEntry {
        id: "nemochonk-compact",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Compact.strata"),
        approx_gb: Some(38.15),
        harness: None,
        format: "strata",
        notes: "NemoChonk-Nano-95B-A7B Compact (.strata; 35.53 GiB)",
    },
    CatalogEntry {
        id: "nemochonk-vision",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Vision.strata"),
        approx_gb: Some(1.74),
        harness: None,
        format: "strata",
        notes: "NemoChonk-Nano-95B-A7B Vision encoder shard",
    },
    CatalogEntry {
        id: "nemochonk-original",
        category: Category::Models,
        repo: "mistralai/NemoChonk-Nano-95B-A7B-Preview",
        family: "nemochonk",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "safetensors",
        notes: "Mistral NemoChonk-Nano-95B-A7B original BF16+MXFP4",
    },
    CatalogEntry {
        id: "nemochonk-gsq-2.75",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-GSQ-RCO-2.75.gguf"),
        approx_gb: Some(31.71),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B GSQ-RCO 2.75-bit GGUF (pending public URL)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-3.0",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-GSQ-RCO-3.0.gguf"),
        approx_gb: Some(34.47),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B GSQ-RCO 3.0-bit GGUF (pending public URL)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-3.25",
        category: Category::Models,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-GSQ-RCO-3.25.gguf"),
        approx_gb: Some(37.22),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B GSQ-RCO 3.25-bit GGUF (pending public URL)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-iq2-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ2_XXS.gguf"),
        approx_gb: Some(26.21),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview GSQ-RCO IQ2_XXS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-iq2-xs",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ2_XS.gguf"),
        approx_gb: Some(28.95),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview GSQ-RCO IQ2_XS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-iq2-s",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ2_S.gguf"),
        approx_gb: Some(31.71),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview GSQ-RCO IQ2_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ3_XXS.gguf"),
        approx_gb: Some(34.47),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview GSQ-RCO IQ3_XXS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-IQ3_S.gguf"),
        approx_gb: Some(37.22),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview GSQ-RCO IQ3_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("mmproj-NemoChonk-Nano-95B-A7B-Preview-Q8_0.gguf"),
        approx_gb: Some(1.70),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview Vision mmproj (Q8_0)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-vision-bf16",
        category: Category::Models,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("mmproj-NemoChonk-Nano-95B-A7B-Preview-BF16.gguf"),
        approx_gb: Some(3.14),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview Vision mmproj (BF16)",
    },
    // --- Models: DeepSeek-V4.1-Flash-1214 (v0.2.40 official 5-shard GSQ-RCO GGUF) ---
    CatalogEntry {
        id: "dsv41-gsq-iq1-s",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-0000*-of-00005.gguf"),
        approx_gb: Some(96.71),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 GSQ-RCO IQ1_S (1.50 bpw, 5-shard; default)",
    },
    CatalogEntry {
        id: "dsv41-gsq-iq1-m",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_M-0000*-of-00005.gguf"),
        approx_gb: Some(112.73),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 GSQ-RCO IQ1_M (1.75 bpw, 5-shard)",
    },
    CatalogEntry {
        id: "dsv41-gsq-iq2-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ2_XXS-0000*-of-00005.gguf"),
        approx_gb: Some(129.27),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 GSQ-RCO IQ2_XXS (2.00 bpw, 5-shard)",
    },
    CatalogEntry {
        id: "dsv41-engram-iq4",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1214-Engram-IQ4_NL.gguf"),
        approx_gb: Some(103.00),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 Engram table (IQ4_NL GGUF; default)",
    },
    CatalogEntry {
        id: "dsv41-engram-q8",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1214-Engram-Q8_0.gguf"),
        approx_gb: Some(100.80),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 Engram table (Q8_0 GGUF)",
    },
    CatalogEntry {
        id: "dsv41-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("mmproj-DeepSeek-V4.1-Flash-1214-Q8_0.gguf"),
        approx_gb: Some(0.48),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 Vision mmproj (Q8_0; CPU <22 GB, GPU >=24 GB)",
    },
    CatalogEntry {
        id: "dsv41-vision-bf16",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("mmproj-DeepSeek-V4.1-Flash-1214-BF16.gguf"),
        approx_gb: Some(0.91),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "dsv41-official",
        category: Category::Models,
        repo: "deepseek-ai/DeepSeek-V4.1-Flash-1214",
        family: "deepseek41",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "safetensors",
        notes: "DeepSeek-V4.1-Flash-1214 official weights (MXFP8 Engram model-00047/00048)",
    },
    // --- Models: DeepSeek-V4.1-Flash-1017 (ISTA-DASLab GSQ-RCO + Coder GGUF) ---
    CatalogEntry {
        id: "dsv41-1017-gsq-iq1-m",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1017-GSQ-RCO-IQ1_M-0000*-of-00006.gguf"),
        approx_gb: Some(112.43),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 GSQ-RCO IQ1_M (shards 1-5 of 6)",
    },
    CatalogEntry {
        id: "dsv41-1017-gsq-iq2-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1017-GSQ-RCO-IQ2_XXS-0000*-of-00006.gguf"),
        approx_gb: Some(128.75),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 GSQ-RCO IQ2_XXS (shards 1-5 of 6)",
    },
    CatalogEntry {
        id: "dsv41-1017-gsq-iq2-xs",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-1017-GSQ-RCO-IQ2_XS-0000*-of-00006.gguf"),
        approx_gb: Some(144.57),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 GSQ-RCO IQ2_XS (shards 1-5 of 6)",
    },
    CatalogEntry {
        id: "dsv41-1017-engram-iq4",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("DeepSeek-V4.1-Flash-Engram-IQ4_NL.gguf"),
        approx_gb: Some(103.00),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 Engram table (IQ4_NL GGUF)",
    },
    CatalogEntry {
        id: "dsv41-1017-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("mmproj-DeepSeek-V4.1-Flash-1017-BF16.gguf"),
        approx_gb: Some(0.91),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "dsv41-1017-coder-iq2-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-Coder-GGUF",
        family: "deepseek41",
        default_file: Some("IQ2_XXS/*"),
        approx_gb: Some(67.17),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1017 Coder GSQ-RCO IQ2_XXS (shards 1-5 of 6)",
    },
    // --- Models: Inkling-2-Mini ---
    CatalogEntry {
        id: "inkling2-mini",
        category: Category::Models,
        repo: "strata-engine/Inkling-2-Mini-Strata",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-SQv2-20.strata"),
        approx_gb: Some(19.37),
        harness: None,
        format: "strata",
        notes: "Inkling-2-Mini SQ-20 v2 (.strata; lossless SF4+MX8)",
    },
    CatalogEntry {
        id: "inkling2-sq-15",
        category: Category::Models,
        repo: "strata-engine/Inkling-2-Mini-Strata",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-SQ-15.strata"),
        approx_gb: Some(14.35),
        harness: None,
        format: "strata",
        notes: "Inkling-2-Mini SQ-15 (.strata; 12-20+ GB GPU)",
    },
    CatalogEntry {
        id: "inkling2-sq-10",
        category: Category::Models,
        repo: "strata-engine/Inkling-2-Mini-Strata",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-SQ-10.strata"),
        approx_gb: Some(10.47),
        harness: None,
        format: "strata",
        notes: "Inkling-2-Mini SQ-10 (.strata; compact 12 GB GPU/iGPU)",
    },
    CatalogEntry {
        id: "inkling2-vision",
        category: Category::Models,
        repo: "strata-engine/Inkling-2-Mini-Strata",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-Vision-v2.strata"),
        approx_gb: Some(0.64),
        harness: None,
        format: "strata",
        notes: "Inkling-2-Mini Vision v2 encoder shard",
    },
    CatalogEntry {
        id: "inkling2-gsq-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-GSQ-RCO-IQ3_S.gguf"),
        approx_gb: Some(11.43),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GSQ-RCO IQ3_S (3.5-bit GGUF)",
    },
    CatalogEntry {
        id: "inkling2-gsq-iq2-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-GSQ-RCO-IQ2_S.gguf"),
        approx_gb: Some(8.36),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GSQ-RCO IQ2_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "inkling2-gsq-q2-k-xl",
        category: Category::Models,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"),
        approx_gb: Some(9.12),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GSQ-RCO Q2_K_XL (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "inkling2-gsq-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-GSQ-RCO-IQ3_XXS.gguf"),
        approx_gb: Some(9.88),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GSQ-RCO IQ3_XXS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "inkling2-gsq-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("mmproj-Inkling-2-Mini-BF16.gguf"),
        approx_gb: Some(0.60),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini GSQ-RCO Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "inkling2-ud-q4-k-xl",
        category: Category::Models,
        repo: "unsloth/Inkling-2-Mini-GGUF",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-UD-Q4_K_XL.gguf"),
        approx_gb: Some(17.63),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini Unsloth UD-Q4_K_XL GGUF",
    },
    // --- Models: Glimmer & Tencent Hy4-Flash ---
    CatalogEntry {
        id: "glimmer",
        category: Category::Models,
        repo: "ISTA-DASLab/Glimmer-GSQ-RCO",
        family: "glimmer",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "gguf/safetensors",
        notes: "Muse-Glimmer 1.5 30B GSQ-RCO",
    },
    CatalogEntry {
        id: "glimmer-gsq-iq2-xs",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-IQ2_XS.gguf"),
        approx_gb: Some(10.23),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO IQ2_XS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "glimmer-gsq-iq2-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-IQ2_S.gguf"),
        approx_gb: Some(10.99),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO IQ2_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "glimmer-gsq-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_XXS.gguf"),
        approx_gb: Some(11.76),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO IQ3_XXS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "glimmer-gsq-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_S.gguf"),
        approx_gb: Some(12.52),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO IQ3_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "glimmer-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("mmproj-Muse-Glimmer-1.5-30B-Q8_0.gguf"),
        approx_gb: Some(1.91),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B Vision mmproj (Q8_0)",
    },
    CatalogEntry {
        id: "glimmer-vision-bf16",
        category: Category::Models,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("mmproj-Muse-Glimmer-1.5-30B-BF16.gguf"),
        approx_gb: Some(3.59),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "glimmer-chips-iq2-xs",
        category: Category::Models,
        repo: "Kujirachan/Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-IQ2_XS.gguf"),
        approx_gb: Some(10.23),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO CHiPS-Abliterated IQ2_XS (Kujirachan)",
    },
    CatalogEntry {
        id: "glimmer-chips-iq2-s",
        category: Category::Models,
        repo: "Kujirachan/Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-IQ2_S.gguf"),
        approx_gb: Some(10.99),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO CHiPS-Abliterated IQ2_S (Kujirachan)",
    },
    CatalogEntry {
        id: "glimmer-chips-iq3-xxs",
        category: Category::Models,
        repo: "Kujirachan/Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-IQ3_XXS.gguf"),
        approx_gb: Some(11.76),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO CHiPS-Abliterated IQ3_XXS (Kujirachan)",
    },
    CatalogEntry {
        id: "glimmer-chips-iq3-s",
        category: Category::Models,
        repo: "Kujirachan/Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-GGUF",
        family: "glimmer",
        default_file: Some("Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-IQ3_S.gguf"),
        approx_gb: Some(12.52),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B GSQ-RCO CHiPS-Abliterated IQ3_S (Kujirachan)",
    },
    CatalogEntry {
        id: "hy4-sq-64",
        category: Category::Models,
        repo: "strata-engine/Hy4-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("*Hy4-Flash-SQ-64.strata*"),
        approx_gb: Some(62.03),
        harness: None,
        format: "strata",
        notes: "Tencent Hy4-Flash SQ-64 (.strata; 64 GB RAM)",
    },
    CatalogEntry {
        id: "hy4-sq-96",
        category: Category::Models,
        repo: "strata-engine/Hy4-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("*Hy4-Flash-SQ-96.strata*"),
        approx_gb: Some(89.58),
        harness: None,
        format: "strata",
        notes: "Tencent Hy4-Flash SQ-96 (.strata; 96 GB RAM)",
    },
    CatalogEntry {
        id: "hy4-sq-128",
        category: Category::Models,
        repo: "strata-engine/Hy4-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("*Hy4-Flash-SQ-128.strata*"),
        approx_gb: Some(113.65),
        harness: None,
        format: "strata",
        notes: "Tencent Hy4-Flash SQ-128 (.strata; 128 GB RAM)",
    },
    CatalogEntry {
        id: "hy4-engram-q8",
        category: Category::Models,
        repo: "strata-engine/Hy4-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("*Hy4-Flash-Engram-Q8.strata*"),
        approx_gb: Some(67.58),
        harness: None,
        format: "strata",
        notes: "Tencent Hy4-Flash shared Engram Q8 shard",
    },
    CatalogEntry {
        id: "hy4-vision",
        category: Category::Models,
        repo: "strata-engine/Hy4-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("Hy4-Flash-Vision.strata"),
        approx_gb: Some(0.93),
        harness: None,
        format: "strata",
        notes: "Tencent Hy4-Flash Vision encoder shard",
    },
    // --- Models: Tencent Hy4.1-Flash GGUF (v0.2.43 AngelSlim 2-shard + companion repo) ---
    CatalogEntry {
        id: "hy41-iq2-ch",
        category: Category::Models,
        repo: "AngelSlim/Hy4.1-flash-GGUF",
        family: "hy4-flash",
        default_file: Some("Hy4.1-flash-IQ2_CH-0000*-of-00002.gguf"),
        approx_gb: Some(126.10),
        harness: None,
        format: "gguf",
        notes: "Tencent Hy4.1-Flash AngelSlim IQ2_CH (compact, 2-shard; +59 GiB shared FP8 Engram)",
    },
    CatalogEntry {
        id: "hy41-iq2-ah",
        category: Category::Models,
        repo: "AngelSlim/Hy4.1-flash-GGUF",
        family: "hy4-flash",
        default_file: Some("Hy4.1-flash-IQ2_AH-0000*-of-00002.gguf"),
        approx_gb: Some(135.00),
        harness: None,
        format: "gguf",
        notes: "Tencent Hy4.1-Flash AngelSlim IQ2_AH (balanced, 2-shard; +59 GiB shared FP8 Engram)",
    },
    CatalogEntry {
        id: "hy41-q4-k-m",
        category: Category::Models,
        repo: "AngelSlim/Hy4.1-flash-GGUF",
        family: "hy4-flash",
        default_file: Some("Hy4.1-flash-Q4_K_M-0000*-of-00002.gguf"),
        approx_gb: Some(168.35),
        harness: None,
        format: "gguf",
        notes: "Tencent Hy4.1-Flash AngelSlim Q4_K_M (full quality, 2-shard; +59 GiB shared FP8 Engram)",
    },
    CatalogEntry {
        id: "hy41-vision",
        category: Category::Models,
        repo: "strata-engine/Hy4.1-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("mmproj-Hy4.1-flash-bf16.gguf"),
        approx_gb: Some(0.97),
        harness: None,
        format: "gguf",
        notes: "Tencent Hy4.1-Flash Vision mmproj (BF16; CPU <22 GB, GPU >=24 GB / UMA)",
    },
    // --- Models: inclusionAI Ling-3.2-Air ---
    CatalogEntry {
        id: "ling32-sq-96",
        category: Category::Models,
        repo: "strata-engine/Ling-3.2-Air-Strata",
        family: "ling32",
        default_file: Some("*Ling-3.2-Air-SQ-96.strata*"),
        approx_gb: Some(86.85),
        harness: None,
        format: "strata",
        notes: "Ling-3.2-Air SQ-96 (104B-A7.4B .strata; split parts)",
    },
    CatalogEntry {
        id: "ling32-vision",
        category: Category::Models,
        repo: "strata-engine/Ling-3.2-Air-Strata",
        family: "ling32",
        default_file: Some("Ling-3.2-Air-Vision.strata"),
        approx_gb: Some(0.87),
        harness: None,
        format: "strata",
        notes: "Ling-3.2-Air Vision encoder shard",
    },
    // --- Models: Qwen3.8-Flash-Next (GSQ-RCO, Swift, Coder, Unsloth, Gyro, NVFP4) ---
    CatalogEntry {
        id: "qwen38-q2-0",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "qwen",
        default_file: Some("Q2_0/*"),
        approx_gb: Some(66.41),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next GSQ-RCO Q2_0 (2.25 bpw experts)",
    },
    CatalogEntry {
        id: "qwen38-iq2-xs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "qwen",
        default_file: Some("IQ2_XS/*"),
        approx_gb: Some(68.02),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next GSQ-RCO IQ2_XS (2.35 bpw experts)",
    },
    CatalogEntry {
        id: "qwen38-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "qwen",
        default_file: Some("IQ3_XXS/*"),
        approx_gb: Some(75.83),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next GSQ-RCO IQ3_XXS (2.84 bpw experts)",
    },
    CatalogEntry {
        id: "qwen38-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "qwen",
        default_file: Some("IQ3_S/*"),
        approx_gb: Some(83.61),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next GSQ-RCO IQ3_S (3.33 bpw experts)",
    },
    CatalogEntry {
        id: "qwen38-flash-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "qwen",
        default_file: Some("mmproj-Qwen3.8-Flash-Next-BF16.gguf"),
        approx_gb: Some(0.85),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Vision mmproj (BF16)",
    },
    CatalogEntry {
        id: "qwen38-swift-q2-0",
        category: Category::Models,
        repo: "ukisai/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "swift",
        default_file: Some("*Q2_0*.gguf"),
        approx_gb: Some(66.54),
        harness: None,
        format: "gguf",
        notes: "Swift 1.5 Qwen3.8-Flash-Next GSQ-RCO Q2_0",
    },
    CatalogEntry {
        id: "qwen38-swift-iq2-xs",
        category: Category::Models,
        repo: "ukisai/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "swift",
        default_file: Some("*IQ2_XS*.gguf"),
        approx_gb: Some(68.14),
        harness: None,
        format: "gguf",
        notes: "Swift 1.5 Qwen3.8-Flash-Next GSQ-RCO IQ2_XS",
    },
    CatalogEntry {
        id: "qwen38-swift-iq3-xxs",
        category: Category::Models,
        repo: "ukisai/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "swift",
        default_file: Some("*IQ3_XXS*.gguf"),
        approx_gb: Some(75.96),
        harness: None,
        format: "gguf",
        notes: "Swift 1.5 Qwen3.8-Flash-Next GSQ-RCO IQ3_XXS",
    },
    CatalogEntry {
        id: "qwen38-swift-iq3-s",
        category: Category::Models,
        repo: "ukisai/Swift-1.5-Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
        family: "swift",
        default_file: Some("*IQ3_S*.gguf"),
        approx_gb: Some(83.73),
        harness: None,
        format: "gguf",
        notes: "Swift 1.5 Qwen3.8-Flash-Next GSQ-RCO IQ3_S",
    },
    CatalogEntry {
        id: "qwen38-coder-iq1-m",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-Coder-GGUF",
        family: "coder",
        default_file: Some("IQ1_M/*"),
        approx_gb: Some(58.40),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Coder GSQ-RCO IQ1_M (expert-pruned)",
    },
    CatalogEntry {
        id: "qwen38-ud-iq1-m",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-IQ1_M/*"),
        approx_gb: Some(68.00),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-IQ1_M",
    },
    CatalogEntry {
        id: "qwen38-ud-q2-0",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q2_0/*"),
        approx_gb: Some(70.54),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q2_0",
    },
    CatalogEntry {
        id: "qwen38-ud-iq2-xs",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-IQ2_XS/*"),
        approx_gb: Some(75.82),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-IQ2_XS",
    },
    CatalogEntry {
        id: "qwen38-ud-q2-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q2_K_XL/*"),
        approx_gb: Some(79.57),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q2_K_XL",
    },
    CatalogEntry {
        id: "qwen38-ud-iq3-xxs",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-IQ3_XXS/*"),
        approx_gb: Some(83.62),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-IQ3_XXS",
    },
    CatalogEntry {
        id: "qwen38-ud-q3-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q3_K_XL/*"),
        approx_gb: Some(89.45),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q3_K_XL",
    },
    CatalogEntry {
        id: "qwen38-ud-iq4-xs",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-IQ4_XS/*"),
        approx_gb: Some(93.67),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-IQ4_XS",
    },
    CatalogEntry {
        id: "qwen38-ud-q4-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q4_K_XL/*"),
        approx_gb: Some(111.32),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q4_K_XL",
    },
    CatalogEntry {
        id: "qwen38-ud-q5-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q5_K_XL/*"),
        approx_gb: Some(158.28),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q5_K_XL",
    },
    CatalogEntry {
        id: "qwen38-ud-q6-k-xl",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("UD-Q6_K_XL/*"),
        approx_gb: Some(169.15),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth UD-Q6_K_XL",
    },
    CatalogEntry {
        id: "qwen38-q8-0",
        category: Category::Models,
        repo: "unsloth/Qwen3.8-Flash-Next-GGUF",
        family: "unsloth",
        default_file: Some("Q8_0/*"),
        approx_gb: Some(188.21),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Unsloth Q8_0",
    },
    CatalogEntry {
        id: "qwen38-gyro-s",
        category: Category::Models,
        repo: "agentionai/Qwen3.8-Flash-Next-Gyro-GGUF",
        family: "gyro",
        default_file: Some("Qwen3.8-Flash-Next-Gyro-S-TQ1_0.gguf"),
        approx_gb: Some(58.48),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Gyro-S TQ1_0 (trellis experts)",
    },
    CatalogEntry {
        id: "qwen38-gyro-m",
        category: Category::Models,
        repo: "agentionai/Qwen3.8-Flash-Next-Gyro-GGUF",
        family: "gyro",
        default_file: Some("Qwen3.8-Flash-Next-Gyro-M-TQ2_0.gguf"),
        approx_gb: Some(91.95),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-Flash-Next Gyro-M TQ2_0 (trellis experts)",
    },
    CatalogEntry {
        id: "qwen38-nvfp4-gptq",
        category: Category::Models,
        repo: "Maximilian228/Qwen3.8-Flash-Next-NVFP4-GPTQ-Strata",
        family: "nvfp4",
        default_file: Some("pack/*"),
        approx_gb: Some(75.48),
        harness: None,
        format: "nvfp4/strata",
        notes: "Qwen3.8-Flash-Next NVFP4 GPTQ pack (NVIDIA only)",
    },
    CatalogEntry {
        id: "qwen38-nvfp4-nvidia",
        category: Category::Models,
        repo: "Maximilian228/Qwen3.8-Flash-Next-NVIDIA-NVFP4-Strata",
        family: "nvfp4",
        default_file: Some("pack/*"),
        approx_gb: Some(75.48),
        harness: None,
        format: "nvfp4/strata",
        notes: "Qwen3.8-Flash-Next NVIDIA NVFP4 pack (NVIDIA only)",
    },
    CatalogEntry {
        id: "qwen38-fp4-local",
        category: Category::Models,
        repo: "nvidia/Qwen3.8-Flash-Next-FP4-Local",
        family: "nvfp4",
        default_file: None,
        approx_gb: None,
        harness: None,
        format: "safetensors",
        notes: "Qwen3.8-Flash-Next FP4-Local ModelOpt (NVIDIA only)",
    },
    // --- Models: Qwen3.8-27B (ISTA-DASLab GSQ-RCO GGUF) ---
    CatalogEntry {
        id: "qwen38-27b-gsq-iq2-xs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ2_XS.gguf"),
        approx_gb: Some(7.84),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ2_XS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq2-xs-mtp",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ2_XS-mtp.gguf"),
        approx_gb: Some(8.17),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ2_XS with MTP (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq2-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ2_S.gguf"),
        approx_gb: Some(8.62),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ2_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq2-s-mtp",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf"),
        approx_gb: Some(8.95),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ2_S with MTP (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq3-xxs",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ3_XXS.gguf"),
        approx_gb: Some(9.40),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ3_XXS (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq3-xxs-mtp",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ3_XXS-mtp.gguf"),
        approx_gb: Some(9.73),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ3_XXS with MTP (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq3-s",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ3_S.gguf"),
        approx_gb: Some(10.96),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ3_S (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-gsq-iq3-s-mtp",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("Qwen3.8-27B-GSQ-RCO-IQ3_S-mtp.gguf"),
        approx_gb: Some(11.29),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B GSQ-RCO IQ3_S with MTP (ISTA-DASLab)",
    },
    CatalogEntry {
        id: "qwen38-27b-vision",
        category: Category::Models,
        repo: "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
        family: "qwen38",
        default_file: Some("mmproj-Qwen3.8-27B-BF16.gguf"),
        approx_gb: Some(0.87),
        harness: None,
        format: "gguf",
        notes: "Qwen3.8-27B Vision mmproj (BF16)",
    },
    // --- Drafters (DSpark, MTP, DMTP5, DFlash2) ---
    CatalogEntry {
        id: "minicpm5-dspark",
        category: Category::Drafters,
        repo: "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF",
        family: "minicpm5",
        default_file: Some("*.gguf"),
        approx_gb: Some(0.86),
        harness: None,
        format: "gguf",
        notes: "DSpark block drafter window 7",
    },
    CatalogEntry {
        id: "minicpm5-1b-draft",
        category: Category::Drafters,
        repo: "openbmb/MiniCPM5-1B-GGUF",
        family: "minicpm5",
        default_file: Some("*Q4_K_M.gguf"),
        approx_gb: None,
        harness: None,
        format: "gguf",
        notes: "MiniCPM5-1B Q4_K_M speculative drafter",
    },
    CatalogEntry {
        id: "qwen4-mtp",
        category: Category::Drafters,
        repo: "strata-engine/Qwen4-35B-A3B-Strata",
        family: "qwen4",
        default_file: Some("Qwen4-35B-A3B-MTP-ptq-e45bb9529f2e.strata"),
        approx_gb: Some(0.38),
        harness: None,
        format: "strata",
        notes: "Qwen4-35B-A3B MTP PTQ draft sidecar",
    },
    CatalogEntry {
        id: "nemochonk-dmtp5",
        category: Category::Drafters,
        repo: "strata-engine/NemoChonk-Nano-95B-A7B-Preview-Strata",
        family: "nemochonk",
        default_file: Some("NemoChonk-Nano-95B-A7B-DMTP5.strata"),
        approx_gb: Some(1.08),
        harness: None,
        format: "strata",
        notes: "NemoChonk-Nano-95B-A7B DMTP-5 draft sidecar",
    },
    CatalogEntry {
        id: "inkling2-dflash2",
        category: Category::Drafters,
        repo: "strata-engine/Inkling-2-Mini-DFlash2",
        family: "inkling2",
        default_file: Some("Inkling-2-Mini-DFlash2-mix.safetensors"),
        approx_gb: Some(0.55),
        harness: None,
        format: "safetensors",
        notes: "Inkling-2-Mini DFlash2 pre-quantized mix drafter",
    },
    CatalogEntry {
        id: "inkling2-dflash2-bf16",
        category: Category::Drafters,
        repo: "incoai/Inkling-2-Mini-DFlash2",
        family: "inkling2",
        default_file: Some("model.safetensors"),
        approx_gb: Some(0.99),
        harness: None,
        format: "safetensors",
        notes: "Inkling-2-Mini DFlash2 BF16 original drafter",
    },
    CatalogEntry {
        id: "ling32-mtp",
        category: Category::Drafters,
        repo: "strata-engine/Ling-3.2-Air-Strata",
        family: "ling32",
        default_file: Some("Ling-3.2-Air-MTP.strata"),
        approx_gb: Some(0.99),
        harness: None,
        format: "strata",
        notes: "Ling-3.2-Air MTP draft sidecar (MIT)",
    },
    CatalogEntry {
        id: "dsv41-dspark",
        category: Category::Drafters,
        repo: "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
        family: "deepseek41",
        default_file: Some("dspark-DeepSeek-V4.1-Flash-1214-MXFP4.gguf"),
        approx_gb: Some(7.92),
        harness: None,
        format: "gguf",
        notes: "DeepSeek-V4.1-Flash-1214 DSpark-3 MoE drafter (MXFP4; adaptive)",
    },
    CatalogEntry {
        id: "nemochonk-gsq-mtp",
        category: Category::Drafters,
        repo: "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
        family: "nemochonk",
        default_file: Some("mtp-NemoChonk-Nano-95B-A7B-Preview-MXFP4.gguf"),
        approx_gb: Some(3.29),
        harness: None,
        format: "gguf",
        notes: "NemoChonk-Nano-95B-A7B Preview MTP drafter (MXFP4)",
    },
    CatalogEntry {
        id: "glimmer-dflash",
        category: Category::Drafters,
        repo: "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
        family: "glimmer",
        default_file: Some("dflash-Muse-Glimmer-1.5-30B-Q4_K.gguf"),
        approx_gb: Some(1.75),
        harness: None,
        format: "gguf",
        notes: "Muse-Glimmer-1.5-30B DFlash drafter (Q4_K)",
    },
    CatalogEntry {
        id: "inkling2-dspark-q8",
        category: Category::Drafters,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("dspark-Inkling-2-Mini-Q8_0.gguf"),
        approx_gb: Some(0.38),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini DSpark drafter (Q8_0)",
    },
    CatalogEntry {
        id: "inkling2-dspark-bf16",
        category: Category::Drafters,
        repo: "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
        family: "inkling2",
        default_file: Some("dspark-Inkling-2-Mini-BF16.gguf"),
        approx_gb: Some(0.70),
        harness: None,
        format: "gguf",
        notes: "Inkling-2-Mini DSpark drafter (BF16)",
    },
    CatalogEntry {
        id: "hy41-dfly21",
        category: Category::Drafters,
        repo: "strata-engine/Hy4.1-Flash-Strata",
        family: "hy4-flash",
        default_file: Some("Hy4.1-flash-DFly2.1-Q8_0.gguf"),
        approx_gb: Some(0.91),
        harness: None,
        format: "gguf",
        notes: "Tencent Hy4.1-Flash DFly2.1 drafter (Q8_0)",
    },
    // --- Harness LoRA Adapters ---
    CatalogEntry {
        id: "qwen4-pi-lora",
        category: Category::Loras,
        repo: "AtomicChat/Qwen4-35B-A3B-Pi-LoRA",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "qwen4-pi-agent-lora",
        category: Category::Loras,
        repo: "jamesarslan/Qwen4-35B-A3B-Pi-Agent-LoRA",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "qwen4-pi-merged",
        category: Category::Loras,
        repo: "harness-hub/Qwen4-35B-A3B-pi-adapted-GGUF",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "GGUF + LoRA (pi harness)",
    },
    CatalogEntry {
        id: "qwen4-opencode",
        category: Category::Loras,
        repo: "AtomicChat/Qwen4-35B-A3B-OpenCode-GGUF",
        family: "qwen4",
        default_file: None,
        approx_gb: None,
        harness: Some("opencode"),
        format: "gguf+lora",
        notes: "OpenCode harness adapter",
    },
    CatalogEntry {
        id: "inkling2-hermes-lora",
        category: Category::Loras,
        repo: "AtomicChat/Inkling-2-Mini-Hermes-Agent-LoRA",
        family: "inkling2",
        default_file: None,
        approx_gb: None,
        harness: Some("hermes"),
        format: "peft+gguf",
        notes: "PEFT safetensors + GGUF LoRA",
    },
    CatalogEntry {
        id: "inkling2-pi-merged",
        category: Category::Loras,
        repo: "harness-hub/Inkling-2-Mini-pi-adapted-GGUF",
        family: "inkling2",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "Pi harness adapted GGUF",
    },
    CatalogEntry {
        id: "qwen38-pi",
        category: Category::Loras,
        repo: "harness-hub/Qwen3.8-27B-pi-adapted-GGUF",
        family: "qwen38",
        default_file: None,
        approx_gb: None,
        harness: Some("pi"),
        format: "gguf+lora",
        notes: "Qwen3.8-27B pi harness adapted GGUF",
    },
    CatalogEntry {
        id: "qwen38-hermes",
        category: Category::Loras,
        repo: "netprojects/Qwen3.8-27B-hermes-adapted-GGUF",
        family: "qwen38",
        default_file: None,
        approx_gb: None,
        harness: Some("hermes"),
        format: "gguf+lora",
        notes: "Qwen3.8-27B hermes harness adapted GGUF",
    },
];

pub fn find_catalog_entry(id: &str) -> Option<&'static CatalogEntry> {
    let needle = id.trim();
    CATALOG.iter().find(|e| e.id.eq_ignore_ascii_case(needle))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalItem {
    pub name: String,
    pub category: Category,
    pub format: String,
    pub path: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora_alpha: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_modules: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_model_name_or_path: Option<String>,
}

#[derive(Debug, Default)]
struct AdapterMeta {
    r: Option<u64>,
    lora_alpha: Option<f64>,
    target_modules: Option<Vec<String>>,
    base_model_name_or_path: Option<String>,
}

fn parse_adapter_config(path: &Path) -> Option<AdapterMeta> {
    let text = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let obj = val.as_object()?;
    let r = obj.get("r").and_then(|v| v.as_u64());
    let lora_alpha = obj.get("lora_alpha").and_then(|v| v.as_f64());
    let target_modules = obj.get("target_modules").and_then(|v| match v {
        Value::Array(arr) => {
            let items: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str().map(ToString::to_string))
                .collect();
            Some(items)
        }
        Value::String(s) => Some(vec![s.clone()]),
        _ => None,
    });
    let base_model_name_or_path = obj
        .get("base_model_name_or_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some(AdapterMeta {
        r,
        lora_alpha,
        target_modules,
        base_model_name_or_path,
    })
}

fn infer_family_from_text(text: &str) -> Option<String> {
    let low = text.to_ascii_lowercase();
    if low.contains("minicpm5") || low.contains("mc5") {
        Some("minicpm5".to_string())
    } else if low.contains("qwen4") {
        Some("qwen4".to_string())
    } else if low.contains("qwen3.8") || low.contains("qwen38") {
        Some("qwen38".to_string())
    } else if low.contains("inkling2") || low.contains("inkling-2") {
        Some("inkling2".to_string())
    } else if low.contains("nemochonk") {
        Some("nemochonk".to_string())
    } else if low.contains("deepseek-v4.1") || low.contains("deepseek41") || low.contains("dsv41") {
        Some("deepseek41".to_string())
    } else if low.contains("glimmer") {
        Some("glimmer".to_string())
    } else if low.contains("hy4") || low.contains("hy-4") {
        Some("hy4-flash".to_string())
    } else if low.contains("ling32") || low.contains("ling-3.2") || low.contains("ling_3") {
        Some("ling32".to_string())
    } else {
        None
    }
}

fn classify_gguf(path: &Path) -> (Category, &'static str) {
    let name_low = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let full_low = path.to_string_lossy().to_ascii_lowercase();
    if name_low.contains("lora")
        || (name_low == "adapter.gguf")
        || full_low.contains("/loras/")
        || full_low.contains("\\loras\\")
    {
        return (Category::Loras, "gguf-lora");
    }
    if name_low.contains("dspark")
        || name_low.contains("draft")
        || name_low.contains("dflash")
        || name_low.contains("-mtp")
    {
        return (Category::Drafters, "gguf");
    }
    (Category::Models, "gguf")
}

fn dir_weights_bytes(dir: &Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    sum += meta.len();
                }
            }
        }
    }
    sum
}

fn scan_dir(dir: &Path, depth: usize, seen_dirs: &mut HashSet<PathBuf>, out: &mut Vec<LocalItem>) {
    if depth > 6 || !dir.is_dir() {
        return;
    }
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !seen_dirs.insert(canonical) {
        return;
    }

    let cfg_path = dir.join("adapter_config.json");
    let st_path = dir.join("adapter_model.safetensors");
    let bin_path = dir.join("adapter_model.bin");
    if cfg_path.is_file() && (st_path.is_file() || bin_path.is_file()) {
        let meta = parse_adapter_config(&cfg_path).unwrap_or_default();
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("adapter")
            .to_string();
        let path_str = dir.display().to_string();
        let family = meta
            .base_model_name_or_path
            .as_deref()
            .and_then(infer_family_from_text)
            .or_else(|| infer_family_from_text(&path_str));
        out.push(LocalItem {
            name,
            category: Category::Loras,
            format: "peft".to_string(),
            path: path_str,
            bytes: dir_weights_bytes(dir),
            family,
            r: meta.r,
            lora_alpha: meta.lora_alpha,
            target_modules: meta.target_modules,
            base_model_name_or_path: meta.base_model_name_or_path,
        });
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            subdirs.push(path);
        } else if path.is_file() {
            let ext_is_gguf = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false);
            if ext_is_gguf {
                let (category, format) = classify_gguf(&path);
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                let path_str = path.display().to_string();
                let meta = if category == Category::Loras && cfg_path.is_file() {
                    parse_adapter_config(&cfg_path)
                } else {
                    None
                };
                let family = meta
                    .as_ref()
                    .and_then(|m| m.base_model_name_or_path.as_deref())
                    .and_then(infer_family_from_text)
                    .or_else(|| infer_family_from_text(&path_str));
                out.push(LocalItem {
                    name: name_str.into_owned(),
                    category,
                    format: format.to_string(),
                    path: path_str,
                    bytes,
                    family,
                    r: meta.as_ref().and_then(|m| m.r),
                    lora_alpha: meta.as_ref().and_then(|m| m.lora_alpha),
                    target_modules: meta.as_ref().and_then(|m| m.target_modules.clone()),
                    base_model_name_or_path: meta
                        .and_then(|m| m.base_model_name_or_path),
                });
            }
        }
    }
    subdirs.sort();
    for sub in subdirs {
        scan_dir(&sub, depth + 1, seen_dirs, out);
    }
}

pub fn default_local_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("models")];
    if let Some(hub_dir) = env::var_os("STRATA_HUB_DIR") {
        let p = PathBuf::from(hub_dir);
        if !p.as_os_str().is_empty() {
            roots.push(p);
        }
    }
    roots
}

pub fn scan_local_roots(roots: &[PathBuf]) -> Vec<LocalItem> {
    let mut seen_dirs = HashSet::new();
    let mut items = Vec::new();
    for root in roots {
        if root.is_dir() {
            scan_dir(root, 0, &mut seen_dirs, &mut items);
        }
    }
    items.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.path.cmp(&b.path)));
    items
}

#[derive(Debug, PartialEq, Eq)]
pub struct GetPlan {
    pub repo: String,
    pub default_file: Option<String>,
    pub dest: PathBuf,
    pub category: Option<Category>,
}

pub fn resolve_get_plan(
    id_or_repo: &str,
    explicit_dest: Option<&Path>,
    has_explicit_files: bool,
) -> Result<GetPlan, String> {
    if let Some(entry) = find_catalog_entry(id_or_repo) {
        let dest = match explicit_dest {
            Some(d) => d.to_path_buf(),
            None => match entry.category {
                Category::Loras => PathBuf::from("models").join("loras").join(entry.id),
                Category::Models | Category::Drafters => PathBuf::from("models").join(entry.id),
            },
        };
        let default_file = if !has_explicit_files {
            entry.default_file.map(ToString::to_string)
        } else {
            None
        };
        return Ok(GetPlan {
            repo: entry.repo.to_string(),
            default_file,
            dest,
            category: Some(entry.category),
        });
    }

    let trimmed = id_or_repo.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(format!(
            "unknown catalog id '{id_or_repo}'; pass a catalog id (see `strata downloads list`) or a Hugging Face repo 'owner/repo'"
        ));
    }
    let repo_name = parts[1];
    let dest = match explicit_dest {
        Some(d) => d.to_path_buf(),
        None => PathBuf::from("models").join(repo_name),
    };
    Ok(GetPlan {
        repo: trimmed.to_string(),
        default_file: None,
        dest,
        category: None,
    })
}

fn filter_catalog(category: Option<Category>, family: Option<&str>) -> Vec<&'static CatalogEntry> {
    let fam_needle = family.map(|f| f.trim().to_ascii_lowercase());
    CATALOG
        .iter()
        .filter(|e| category.map_or(true, |c| e.category == c))
        .filter(|e| {
            fam_needle
                .as_deref()
                .map_or(true, |f| e.family.eq_ignore_ascii_case(f))
        })
        .collect()
}

fn filter_local(
    items: Vec<LocalItem>,
    category: Option<Category>,
    family: Option<&str>,
) -> Vec<LocalItem> {
    let fam_needle = family.map(|f| f.trim().to_ascii_lowercase());
    items
        .into_iter()
        .filter(|item| category.map_or(true, |c| item.category == c))
        .filter(|item| {
            fam_needle.as_deref().map_or(true, |f| {
                item.family
                    .as_deref()
                    .map(|ifam| ifam.eq_ignore_ascii_case(f))
                    .unwrap_or(false)
            })
        })
        .collect()
}

fn take_val(args: &[OsString], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .and_then(|s| s.to_str())
        .map(ToString::to_string)
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn run_list(args: &[OsString], force_loras: bool) -> Result<ExitCode, String> {
    let mut category: Option<Category> = if force_loras {
        Some(Category::Loras)
    } else {
        None
    };
    let mut family: Option<String> = None;
    let mut local_only = false;
    let mut json_flag = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].to_str().ok_or("non-UTF-8 argument")?;
        match arg {
            "-h" | "--help" => {
                println!("{}", list_help(force_loras));
                return Ok(ExitCode::SUCCESS);
            }
            "--category" if !force_loras => {
                let v = take_val(args, &mut i, "--category")?;
                if v.eq_ignore_ascii_case("all") {
                    category = None;
                } else {
                    category = Some(Category::parse(&v).ok_or_else(|| {
                        format!("invalid --category '{v}' (expected models|drafters|loras|all)")
                    })?);
                }
            }
            "--family" => family = Some(take_val(args, &mut i, "--family")?),
            "--local" => local_only = true,
            "--json" => json_flag = true,
            "--output" => {
                let v = take_val(args, &mut i, "--output")?;
                match v.as_str() {
                    "json" => json_flag = true,
                    "human" => {}
                    _ => return Err(format!("invalid --output '{v}' (expected human or json)")),
                }
            }
            "--quiet" => {}
            other => {
                let cmd = if force_loras { "loras" } else { "list" };
                return Err(format!("unknown option for `strata downloads {cmd}`: {other}"));
            }
        }
        i += 1;
    }

    let catalog = if local_only {
        Vec::new()
    } else {
        filter_catalog(category, family.as_deref())
    };
    let local = filter_local(
        scan_local_roots(&default_local_roots()),
        category,
        family.as_deref(),
    );

    if json_flag {
        let payload = json!({
            "schema_version": 1,
            "ok": true,
            "category": category.map_or("all", Category::as_str),
            "family": family,
            "local_only": local_only,
            "catalog": catalog,
            "local": local,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_default()
        );
        return Ok(ExitCode::SUCCESS);
    }

    if !local_only {
        if catalog.is_empty() {
            println!("No catalog entries matched.");
        } else {
            println!(
                "{:<22} {:<9} {:<10} {:<44} {:<10} {}",
                "ID", "CATEGORY", "FAMILY", "REPOSITORY", "SIZE/FMT", "NOTES"
            );
            println!("{}", "-".repeat(118));
            for e in &catalog {
                let size_fmt = match e.approx_gb {
                    Some(gb) => format!("{gb:.2} GB"),
                    None => e.format.to_string(),
                };
                let notes = match e.harness {
                    Some(h) => format!("[{h}] {}", e.notes),
                    None => e.notes.to_string(),
                };
                println!(
                    "{:<22} {:<9} {:<10} {:<44} {:<10} {}",
                    e.id,
                    e.category.as_str(),
                    e.family,
                    e.repo,
                    size_fmt,
                    notes
                );
            }
        }
    }

    if local_only || !local.is_empty() {
        if !local_only {
            println!();
        }
        println!("Local installed (models/ and $STRATA_HUB_DIR):");
        if local.is_empty() {
            println!("  (none found)");
        } else {
            for item in &local {
                let gb = item.bytes as f64 / 1e9;
                print!(
                    "  {:<9} {:<36} {:<10} {:>6.2} GB  {}",
                    item.category.as_str(),
                    item.name,
                    item.format,
                    gb,
                    item.path
                );
                if item.r.is_some()
                    || item.lora_alpha.is_some()
                    || item.target_modules.is_some()
                    || item.base_model_name_or_path.is_some()
                {
                    let mut parts = Vec::new();
                    if let Some(r) = item.r {
                        parts.push(format!("r={r}"));
                    }
                    if let Some(a) = item.lora_alpha {
                        parts.push(format!("lora_alpha={a}"));
                    }
                    if let Some(ref mods) = item.target_modules {
                        parts.push(format!("target_modules=[{}]", mods.join(",")));
                    }
                    if let Some(ref base) = item.base_model_name_or_path {
                        parts.push(format!("base={base}"));
                    }
                    print!("  ({})", parts.join(", "));
                }
                println!();
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn run_get(args: &[OsString]) -> Result<ExitCode, String> {
    let mut target: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut dest: Option<PathBuf> = None;
    let mut revision: Option<String> = None;
    let mut merged = false;
    let mut dry_run = false;
    let mut json_flag = false;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].to_str().ok_or("non-UTF-8 argument")?;
        match arg {
            "-h" | "--help" => {
                println!("{}", get_help());
                return Ok(ExitCode::SUCCESS);
            }
            "--file" => files.push(take_val(args, &mut i, "--file")?),
            "--dest" | "--output-dir" => {
                dest = Some(PathBuf::from(take_val(args, &mut i, "--dest")?))
            }
            "--revision" => revision = Some(take_val(args, &mut i, "--revision")?),
            "--merged" => merged = true,
            "--dry-run" => dry_run = true,
            "--json" => json_flag = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option for `strata downloads get`: {other}"))
            }
            other => {
                if target.is_some() {
                    return Err("`strata downloads get` accepts one id or owner/repo".to_string());
                }
                target = Some(other.to_string());
            }
        }
        i += 1;
    }

    let id_or_repo = target.ok_or_else(|| {
        "missing id or repository; try `strata downloads get minicpm5-dspark --dry-run`".to_string()
    })?;
    let plan = resolve_get_plan(&id_or_repo, dest.as_deref(), !files.is_empty())?;
    let hub_args = build_hub_download_args(&plan, &files, revision.as_deref(), merged, dry_run, json_flag);
    Ok(hub::run(&hub_args))
}

pub fn build_hub_download_args(
    plan: &GetPlan,
    explicit_files: &[String],
    revision: Option<&str>,
    merged: bool,
    dry_run: bool,
    json_flag: bool,
) -> Vec<OsString> {
    let mut out = vec![OsString::from("download"), OsString::from(&plan.repo)];
    if explicit_files.is_empty() {
        if let Some(ref pat) = plan.default_file {
            out.push(OsString::from("--file"));
            out.push(OsString::from(pat));
        }
    } else {
        for pat in explicit_files {
            out.push(OsString::from("--file"));
            out.push(OsString::from(pat));
        }
    }
    out.push(OsString::from("--dest"));
    out.push(plan.dest.as_os_str().to_os_string());
    if let Some(rev) = revision {
        out.push(OsString::from("--revision"));
        out.push(OsString::from(rev));
    }
    if merged {
        out.push(OsString::from("--merged"));
    }
    if dry_run {
        out.push(OsString::from("--dry-run"));
    }
    if json_flag {
        out.push(OsString::from("--json"));
    }
    out
}

pub fn run(args: &[OsString]) -> Option<ExitCode> {
    let Some(first) = args.first().and_then(|s| s.to_str()) else {
        return Some(match run_list(&[], false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        });
    };

    if first.starts_with('-') {
        if matches!(first, "-h" | "--help") && args.len() == 1 {
            println!("{}", downloads_help());
            return Some(ExitCode::SUCCESS);
        }
        return Some(match run_list(args, false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        });
    }

    let rest = &args[1..];
    match first {
        "help" => {
            println!("{}", downloads_help());
            Some(ExitCode::SUCCESS)
        }
        "list" => Some(match run_list(rest, false) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        "loras" => Some(match run_list(rest, true) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        "get" => Some(match run_get(rest) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        "remove" | "rm" | "delete" => Some(match run_remove(rest) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("strata downloads: {msg}");
                ExitCode::from(2)
            }
        }),
        // Keep Python's background download queue subcommands working via fallback.
        "add" | "pause" | "resume" | "cancel" | "clear" | "worker" => None,
        other => {
            eprintln!("strata downloads: unknown subcommand '{other}'; try `strata downloads --help`");
            Some(ExitCode::from(2))
        }
    }
}

fn list_help(force_loras: bool) -> String {
    if force_loras {
        "strata downloads loras [--family NAME] [--local] [--json]\n\
         \n\
         Lists curated harness LoRA adapters (catalog) and locally installed PEFT / GGUF LoRA adapters."
            .to_string()
    } else {
        "strata downloads list [--category models|drafters|loras|all] [--family NAME] [--local] [--json]\n\
         \n\
         Lists curated models, drafters, and harness LoRA adapters alongside locally downloaded files\n\
         in models/ and $STRATA_HUB_DIR."
            .to_string()
    }
}

fn get_help() -> String {
    "strata downloads get <id-or-repo> [--file GLOB]... [--dest DIR] [--revision REV] [--merged] [--dry-run] [--json]\n\
     \n\
     Downloads a curated catalog entry (e.g. minicpm5-q4, minicpm5-dspark, qwen4-pi-lora) or any Hugging Face\n\
     repository (owner/repo) via `strata hub download` with resumable SHA-256 verification.\n\
     Defaults --dest to models/<id> (or models/loras/<id> for LoRA adapters)."
        .to_string()
}

fn remove_help() -> String {
    "strata downloads remove <id-or-path> [--yes|-y] [--dry-run] [--json]\n\
     aliases: rm, delete\n\
     \n\
     Removes an installed curated catalog asset or local model file/folder.\n\
     For sharded GGUF files (e.g. *-00001-of-00005.gguf), all matching shards in the same\n\
     directory are removed together."
        .to_string()
}

fn format_bytes_human(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Split a sharded filename like `model-00001-of-00005.gguf` into `(prefix, total_digits, ext)`.
fn parse_shard_pattern(file_name: &str) -> Option<(String, String, String)> {
    let dot = file_name.rfind('.')?;
    let stem = &file_name[..dot];
    let ext = &file_name[dot + 1..];
    if ext.is_empty() {
        return None;
    }
    let of_pos = stem.rfind("-of-")?;
    let total = &stem[of_pos + 4..];
    if total.is_empty() || !total.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let before_of = &stem[..of_pos];
    let dash = before_of.rfind('-')?;
    let shard = &before_of[dash + 1..];
    if shard.is_empty() || !shard.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix = &before_of[..dash];
    if prefix.is_empty() {
        return None;
    }
    Some((
        prefix.to_ascii_lowercase(),
        total.to_string(),
        ext.to_ascii_lowercase(),
    ))
}

/// Given a file path, returns all matching shard siblings if it follows `*-NNNNN-of-NNNNN.<ext>`.
/// Otherwise returns `vec![path.to_path_buf()]` when the path exists.
pub fn find_matching_shards(path: &Path) -> Vec<PathBuf> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return if path.exists() {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    };
    let Some((prefix, total, ext)) = parse_shard_pattern(name) else {
        return if path.exists() {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    };
    let Some(parent) = path.parent() else {
        return if path.exists() {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    };
    let Ok(rd) = fs::read_dir(parent) else {
        return if path.exists() {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    };
    let mut matches = Vec::new();
    for entry in rd.flatten() {
        let ep = entry.path();
        if !ep.is_file() {
            continue;
        }
        let Some(en) = ep.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some((p, t, e)) = parse_shard_pattern(en) {
            if p == prefix && t == total && e == ext {
                matches.push(ep);
            }
        }
    }
    matches.sort();
    if matches.is_empty() && path.exists() {
        matches.push(path.to_path_buf());
    }
    matches
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = fs::read_dir(path) else {
        return 0;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    total
}

/// Returns `true` if `path` itself is a symbolic link (even if dangling).
pub fn is_symlink_path(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Remove only the symbolic link at `path`, leaving its target untouched.
pub fn delete_symlink_only(path: &Path) -> Result<(), String> {
    if !is_symlink_path(path) {
        return Err(format!("not a symlink: {}", path.display()));
    }
    fs::remove_file(path)
        .map_err(|e| format!("failed to remove symlink '{}': {e}", path.display()))
}

/// Resolve a single file or directory path into the list of files/dirs to delete and total bytes.
pub fn remove_targets_for_path(path: &Path) -> (Vec<PathBuf>, u64) {
    if !path.exists() {
        return (Vec::new(), 0);
    }
    if path.is_dir() {
        let bytes = dir_size_bytes(path);
        return (vec![path.to_path_buf()], bytes);
    }
    let shards = find_matching_shards(path);
    let bytes = shards
        .iter()
        .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .sum();
    (shards, bytes)
}

/// Safely delete a local model file (including matching GGUF shards) or directory.
/// Returns `(deleted_paths, freed_bytes)`.
pub fn delete_local_model_path(path: &Path) -> Result<(Vec<PathBuf>, u64), String> {
    let (targets, bytes) = remove_targets_for_path(path);
    if targets.is_empty() {
        return Err(format!("path not found: {}", path.display()));
    }
    let mut deleted = Vec::new();
    for target in &targets {
        let res = if target.is_dir() {
            fs::remove_dir_all(target)
        } else {
            fs::remove_file(target)
        };
        if let Err(e) = res {
            return Err(format!("failed to delete '{}': {e}", target.display()));
        }
        deleted.push(target.clone());
    }
    Ok((deleted, bytes))
}

/// Resolve a catalog ID or local path into concrete deletion targets and total byte size.
pub fn resolve_remove_targets(id_or_path: &str, roots: &[PathBuf]) -> Result<(Vec<PathBuf>, u64), String> {
    let trimmed = id_or_path.trim();
    if trimmed.is_empty() {
        return Err("missing <id-or-path>".to_string());
    }

    let direct = Path::new(trimmed);
    if direct.exists() {
        let (targets, bytes) = remove_targets_for_path(direct);
        if targets.is_empty() {
            return Err(format!("nothing found to remove at '{trimmed}'"));
        }
        return Ok((targets, bytes));
    }

    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    let push_path = |p: &Path, seen: &mut HashSet<PathBuf>, targets: &mut Vec<PathBuf>| {
        let (expanded, _) = remove_targets_for_path(p);
        for t in expanded {
            if seen.insert(t.clone()) {
                targets.push(t);
            }
        }
    };

    if let Some(entry) = find_catalog_entry(trimmed) {
        let id_low = entry.id.to_ascii_lowercase();
        let exact_df = entry
            .default_file
            .filter(|f| !f.contains('*') && !f.contains('?') && !f.contains('/'))
            .map(|f| f.to_ascii_lowercase());

        for root in roots {
            let direct_dir = match entry.category {
                Category::Loras => root.join("loras").join(entry.id),
                Category::Models | Category::Drafters => root.join(entry.id),
            };
            if direct_dir.exists() {
                push_path(&direct_dir, &mut seen, &mut targets);
            }
        }

        let items = scan_local_roots(roots);
        for item in items {
            let p = PathBuf::from(&item.path);
            let p_low = item.path.to_ascii_lowercase();
            let n_low = item.name.to_ascii_lowercase();
            let matches_id = p_low.contains(&id_low) || n_low.contains(&id_low);
            let matches_df = exact_df
                .as_deref()
                .is_some_and(|df| n_low == df || p_low.ends_with(df));
            if matches_id || matches_df {
                push_path(&p, &mut seen, &mut targets);
            }
        }

        if targets.is_empty() {
            return Err(format!("catalog entry '{}' is not installed locally", entry.id));
        }
        targets.sort();
        let bytes = targets
            .iter()
            .map(|p| {
                if p.is_dir() {
                    dir_size_bytes(p)
                } else {
                    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
                }
            })
            .sum();
        return Ok((targets, bytes));
    }

    Err(format!("no installed catalog entry or local file found for '{trimmed}'"))
}

fn run_remove(args: &[OsString]) -> Result<ExitCode, String> {
    let mut yes = false;
    let mut dry_run = false;
    let mut as_json = false;
    let mut target: Option<String> = None;

    for arg in args {
        let s = arg.to_string_lossy();
        match s.as_ref() {
            "-h" | "--help" => {
                println!("{}", remove_help());
                return Ok(ExitCode::SUCCESS);
            }
            "-y" | "--yes" => yes = true,
            "--dry-run" => dry_run = true,
            "--json" => as_json = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option '{other}'; try `strata downloads remove --help`"));
            }
            other => {
                if target.is_some() {
                    return Err(format!("unexpected extra argument '{other}'"));
                }
                target = Some(other.to_string());
            }
        }
    }

    let id_or_path = target.ok_or_else(|| {
        "missing <id-or-path>; try `strata downloads remove --help`".to_string()
    })?;
    let roots = default_local_roots();
    let (targets, total_bytes) = resolve_remove_targets(&id_or_path, &roots)?;

    if dry_run {
        if as_json {
            let paths: Vec<String> = targets.iter().map(|p| p.display().to_string()).collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "dry_run": true,
                    "target": id_or_path,
                    "paths": paths,
                    "bytes": total_bytes,
                }))
                .unwrap_or_else(|_| "{}".to_string())
            );
        } else {
            println!(
                "Would remove {} item(s) ({}):",
                targets.len(),
                format_bytes_human(total_bytes)
            );
            for p in &targets {
                println!("  {}", p.display());
            }
        }
        return Ok(ExitCode::SUCCESS);
    }

    if !yes {
        if !io::stdin().is_terminal() {
            return Err(format!(
                "refusing to delete {} item(s) ({}) without confirmation; pass --yes",
                targets.len(),
                format_bytes_human(total_bytes)
            ));
        }
        let display = if targets.len() == 1 {
            targets[0]
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&id_or_path)
                .to_string()
        } else {
            format!("{} files for '{id_or_path}'", targets.len())
        };
        print!("Delete '{display}' ({})? [y/N] ", format_bytes_human(total_bytes));
        let _ = io::stdout().flush();
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|e| format!("failed to read confirmation: {e}"))?;
        let trimmed = answer.trim().to_ascii_lowercase();
        if trimmed != "y" && trimmed != "yes" {
            println!("Cancelled.");
            return Ok(ExitCode::SUCCESS);
        }
    }

    let mut deleted = Vec::new();
    for p in &targets {
        let res = if p.is_dir() {
            fs::remove_dir_all(p)
        } else {
            fs::remove_file(p)
        };
        if let Err(e) = res {
            return Err(format!("failed to delete '{}': {e}", p.display()));
        }
        deleted.push(p.display().to_string());
    }

    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "removed": deleted,
                "bytes_freed": total_bytes,
            }))
            .unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        println!(
            "Removed {} item(s) ({}).",
            deleted.len(),
            format_bytes_human(total_bytes)
        );
        for d in &deleted {
            println!("  {d}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn downloads_help() -> String {
    "strata downloads - curated catalog and local inventory of models, drafters, and harness LoRA adapters\n\
     \n\
     usage:\n\
       strata downloads [list] [--category models|drafters|loras|all] [--family NAME] [--local] [--json]\n\
       strata downloads get <id-or-repo> [--file GLOB]... [--dest DIR] [--merged] [--dry-run] [--json]\n\
       strata downloads remove <id-or-path> [--yes|-y] [--dry-run] [--json]   (aliases: rm, delete)\n\
       strata downloads loras [--family NAME] [--local] [--json]\n\
     \n\
     examples:\n\
       strata downloads list --json\n\
       strata downloads list --category drafters\n\
       strata downloads loras --family qwen4\n\
       strata downloads get minicpm5-dspark --dry-run\n\
       strata downloads remove minicpm5-dspark --dry-run\n\
       strata downloads get qwen4-pi-lora --dry-run"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "strata_downloads_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn catalog_contains_all_curated_models_drafters_and_loras() {
        for id in [
            // MiniCPM5
            "minicpm5-q4",
            "minicpm5-q8",
            // Qwen4-35B-A3B
            "qwen4-compact",
            "qwen4-balanced",
            "qwen4-ultra",
            "qwen4-ple-q4",
            "qwen4-ple-q8",
            "qwen4-35b",
            "qwen4-ud-iq3-xxs",
            "qwen4-ud-q8-k-xl",
            "qwen4-gsq-iq2-s",
            "qwen4-gsq-q4-k-s",
            "qwen4-swift-iq3-s",
            // NemoChonk
            "nemochonk",
            "nemochonk-compact",
            "nemochonk-vision",
            "nemochonk-gsq-2.75",
            "nemochonk-gsq-3.0",
            "nemochonk-gsq-3.25",
            // DeepSeek-V4.1-Flash-1214
            "dsv41-gsq-iq1-s",
            "dsv41-gsq-iq1-m",
            "dsv41-gsq-iq2-xxs",
            "dsv41-engram-iq4",
            "dsv41-engram-q8",
            "dsv41-vision",
            "dsv41-vision-bf16",
            "dsv41-official",
            // Inkling-2-Mini
            "inkling2-mini",
            "inkling2-sq-15",
            "inkling2-sq-10",
            "inkling2-gsq-iq3-s",
            "inkling2-ud-q4-k-xl",
            // Glimmer / Hy4-Flash / Hy4.1-Flash
            "glimmer",
            "hy4-sq-64",
            "hy4-sq-96",
            "hy4-sq-128",
            "hy4-engram-q8",
            "hy41-iq2-ch",
            "hy41-iq2-ah",
            "hy41-q4-k-m",
            "hy41-vision",
            "hy41-dfly21",
            // Ling-3.2-Air
            "ling32-sq-96",
            "ling32-vision",
            // Qwen3.8-Flash-Next
            "qwen38-q2-0",
            "qwen38-iq3-s",
            "qwen38-swift-iq3-s",
            "qwen38-coder-iq1-m",
            "qwen38-ud-q4-k-xl",
            "qwen38-gyro-s",
            "qwen38-nvfp4-gptq",
            // Drafters
            "minicpm5-dspark",
            "minicpm5-1b-draft",
            "qwen4-mtp",
            "nemochonk-dmtp5",
            "inkling2-dflash2",
            "inkling2-dflash2-bf16",
            "ling32-mtp",
            "dsv41-dspark",
            // LoRAs
            "qwen4-pi-lora",
            "qwen4-pi-agent-lora",
            "qwen4-pi-merged",
            "qwen4-opencode",
            "inkling2-hermes-lora",
            "inkling2-pi-merged",
            "qwen38-pi",
            "qwen38-hermes",
        ] {
            assert!(
                find_catalog_entry(id).is_some(),
                "missing catalog entry {id}"
            );
        }

        // Verify unique IDs and non-empty repos/notes.
        let mut seen = HashSet::new();
        for e in CATALOG {
            assert!(seen.insert(e.id), "duplicate catalog id {}", e.id);
            assert!(e.repo.contains('/'), "invalid repo {} for {}", e.repo, e.id);
            assert!(!e.notes.is_empty(), "empty notes for {}", e.id);
        }

        let dspark = find_catalog_entry("minicpm5-dspark").unwrap();
        assert_eq!(dspark.category, Category::Drafters);
        assert_eq!(dspark.repo, "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF");
        assert_eq!(dspark.default_file, Some("*.gguf"));
        assert_eq!(dspark.approx_gb, Some(0.86));
        assert_eq!(dspark.family, "minicpm5");

        let pi_lora = find_catalog_entry("qwen4-pi-lora").unwrap();
        assert_eq!(pi_lora.category, Category::Loras);
        assert_eq!(pi_lora.repo, "AtomicChat/Qwen4-35B-A3B-Pi-LoRA");
        assert_eq!(pi_lora.harness, Some("pi"));
    }

    #[test]
    fn filters_by_category_and_family() {
        let drafters = filter_catalog(Some(Category::Drafters), None);
        assert_eq!(drafters.len(), 13);
        assert!(drafters.iter().all(|e| e.category == Category::Drafters));

        let dsv41_models = filter_catalog(Some(Category::Models), Some("deepseek41"));
        assert_eq!(dsv41_models.len(), 14);
        assert!(dsv41_models.iter().all(|e| e.family == "deepseek41"));
        assert_eq!(
            find_catalog_entry("dsv41-gsq-iq1-s").unwrap().default_file,
            Some("DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-0000*-of-00005.gguf")
        );
        assert_eq!(
            find_catalog_entry("dsv41-vision").unwrap().default_file,
            Some("mmproj-DeepSeek-V4.1-Flash-1214-Q8_0.gguf")
        );

        let nemochonk_models = filter_catalog(Some(Category::Models), Some("nemochonk"));
        assert_eq!(nemochonk_models.len(), 14);

        let qwen4_loras = filter_catalog(Some(Category::Loras), Some("QWEN4"));
        assert_eq!(qwen4_loras.len(), 4);
        assert!(qwen4_loras.iter().all(|e| e.family == "qwen4"));

        let qwen38_loras = filter_catalog(Some(Category::Loras), Some("qwen38"));
        assert_eq!(qwen38_loras.len(), 2);

        let ling32_models = filter_catalog(Some(Category::Models), Some("ling32"));
        assert_eq!(ling32_models.len(), 2);

        let hy4_models = filter_catalog(Some(Category::Models), Some("hy4-flash"));
        assert_eq!(hy4_models.len(), 9);
        assert_eq!(
            find_catalog_entry("hy41-iq2-ch").unwrap().default_file,
            Some("Hy4.1-flash-IQ2_CH-0000*-of-00002.gguf")
        );
        assert_eq!(
            find_catalog_entry("hy41-dfly21").unwrap().repo,
            "strata-engine/Hy4.1-Flash-Strata"
        );
        assert_eq!(
            find_catalog_entry("hy41-vision").unwrap().default_file,
            Some("mmproj-Hy4.1-flash-bf16.gguf")
        );
    }

    #[test]
    fn gsq_rco_and_chips_entries_are_unique_and_cover_all_families() {
        let mut seen = HashSet::new();
        for entry in CATALOG {
            assert!(
                seen.insert(entry.id),
                "duplicate catalog id '{}'",
                entry.id
            );
        }

        let ista_gsq_entries: Vec<&CatalogEntry> = CATALOG
            .iter()
            .filter(|e| e.repo.starts_with("ISTA-DASLab/") && e.repo.contains("GSQ-RCO"))
            .collect();
        let families: HashSet<&str> = ista_gsq_entries.iter().map(|e| e.family).collect();
        for expected_family in [
            "glimmer",
            "qwen4",
            "deepseek41",
            "nemochonk",
            "qwen",
            "coder",
            "qwen38",
            "inkling2",
        ] {
            assert!(
                families.contains(expected_family),
                "missing ISTA-DASLab GSQ-RCO coverage for family '{expected_family}'"
            );
        }

        for expected_repo in [
            "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF",
            "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
            "ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF",
            "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF",
            "ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-Coder-GGUF",
            "ISTA-DASLab/NemoChonk-Nano-95B-A7B-Preview-GSQ-RCO-GGUF",
            "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-GGUF",
            "ISTA-DASLab/Qwen3.8-Flash-Next-GSQ-RCO-Coder-GGUF",
            "ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF",
            "ISTA-DASLab/Inkling-2-Mini-GSQ-RCO-GGUF",
            "Kujirachan/Muse-Glimmer-1.5-30B-GSQ-RCO-CHiPS-Abliterated-GGUF",
        ] {
            assert!(
                CATALOG.iter().any(|e| e.repo == expected_repo),
                "missing catalog entries for repo '{expected_repo}'"
            );
        }

        for id in [
            "glimmer-gsq-iq2-xs",
            "glimmer-gsq-iq3-s",
            "glimmer-dflash",
            "glimmer-chips-iq2-xs",
            "glimmer-chips-iq3-s",
            "qwen4-gsq-vision",
            "qwen4-gsq-ngram-q8",
            "dsv41-1017-gsq-iq1-m",
            "dsv41-1017-gsq-iq2-xxs",
            "dsv41-1017-gsq-iq2-xs",
            "dsv41-1017-coder-iq2-xxs",
            "nemochonk-gsq-iq2-xxs",
            "nemochonk-gsq-iq3-s",
            "nemochonk-gsq-mtp",
            "qwen38-flash-vision",
            "qwen38-27b-gsq-iq2-xs",
            "qwen38-27b-gsq-iq3-s-mtp",
            "qwen38-27b-vision",
            "inkling2-gsq-iq2-s",
            "inkling2-gsq-q2-k-xl",
            "inkling2-gsq-iq3-xxs",
            "inkling2-dspark-q8",
            "inkling2-dspark-bf16",
        ] {
            let entry = find_catalog_entry(id).unwrap_or_else(|| panic!("missing id '{id}'"));
            assert!(entry.default_file.is_some(), "missing default_file for '{id}'");
            assert!(entry.approx_gb.is_some(), "missing approx_gb for '{id}'");
        }
    }

    #[test]
    fn resolves_get_plan_for_catalog_ids_and_raw_repos() {
        let model_plan = resolve_get_plan("minicpm5-q4", None, false).unwrap();
        assert_eq!(model_plan.repo, "openbmb/MiniCPM5-15B-A2.5B-GGUF");
        assert_eq!(model_plan.default_file.as_deref(), Some("*Q4_K_M.gguf"));
        assert_eq!(model_plan.dest, PathBuf::from("models/minicpm5-q4"));

        let lora_plan = resolve_get_plan("qwen4-pi-lora", None, false).unwrap();
        assert_eq!(lora_plan.repo, "AtomicChat/Qwen4-35B-A3B-Pi-LoRA");
        assert_eq!(lora_plan.default_file, None);
        assert_eq!(
            lora_plan.dest,
            PathBuf::from("models/loras/qwen4-pi-lora")
        );

        let dspark_plan = resolve_get_plan("minicpm5-dspark", None, false).unwrap();
        let hub_args = build_hub_download_args(&dspark_plan, &[], None, false, true, true);
        let strs: Vec<String> = hub_args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            strs,
            vec![
                "download",
                "openbmb/MiniCPM5-15B-A2.5B-DSpark-GGUF",
                "--file",
                "*.gguf",
                "--dest",
                "models/minicpm5-dspark",
                "--dry-run",
                "--json"
            ]
        );

        let explicit_file_plan = resolve_get_plan("minicpm5-q4", Some(Path::new("/tmp/x")), true).unwrap();
        assert_eq!(explicit_file_plan.default_file, None);
        assert_eq!(explicit_file_plan.dest, PathBuf::from("/tmp/x"));

        let raw_plan = resolve_get_plan("someorg/Custom-Model-GGUF", None, false).unwrap();
        assert_eq!(raw_plan.repo, "someorg/Custom-Model-GGUF");
        assert_eq!(raw_plan.dest, PathBuf::from("models/Custom-Model-GGUF"));

        assert!(resolve_get_plan("nonexistent-id", None, false).is_err());
    }

    #[test]
    fn scans_local_peft_adapters_and_gguf_loras_and_drafters() {
        let root = temp_dir("scan");
        let peft_dir = root.join("loras").join("qwen4-pi-lora");
        fs::create_dir_all(&peft_dir).unwrap();
        fs::write(
            peft_dir.join("adapter_config.json"),
            r#"{
                "r": 16,
                "lora_alpha": 32,
                "target_modules": ["q_proj", "k_proj", "v_proj", "o_proj"],
                "base_model_name_or_path": "Qwen/Qwen4-35B-A3B"
            }"#,
        )
        .unwrap();
        fs::write(peft_dir.join("adapter_model.safetensors"), b"safetensors-data").unwrap();

        let gguf_dir = root.join("openbmb-minicpm5");
        fs::create_dir_all(&gguf_dir).unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-Q4_K_M.gguf"), b"model").unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-DSpark.gguf"), b"draft").unwrap();
        fs::write(gguf_dir.join("MiniCPM5-15B-A2.5B-DSpark.gguf.part"), b"partial").unwrap();
        fs::write(gguf_dir.join("custom-pi-lora.gguf"), b"lora").unwrap();

        let items = scan_local_roots(&[root.clone()]);
        assert_eq!(items.len(), 4);

        let peft = items.iter().find(|i| i.format == "peft").unwrap();
        assert_eq!(peft.category, Category::Loras);
        assert_eq!(peft.r, Some(16));
        assert_eq!(peft.lora_alpha, Some(32.0));
        assert_eq!(
            peft.target_modules.as_ref().unwrap(),
            &vec!["q_proj", "k_proj", "v_proj", "o_proj"]
        );
        assert_eq!(
            peft.base_model_name_or_path.as_deref(),
            Some("Qwen/Qwen4-35B-A3B")
        );
        assert_eq!(peft.family.as_deref(), Some("qwen4"));

        let gguf_lora = items.iter().find(|i| i.format == "gguf-lora").unwrap();
        assert_eq!(gguf_lora.category, Category::Loras);
        assert_eq!(gguf_lora.name, "custom-pi-lora.gguf");

        let drafter = items
            .iter()
            .find(|i| i.category == Category::Drafters)
            .unwrap();
        assert_eq!(drafter.name, "MiniCPM5-15B-A2.5B-DSpark.gguf");

        let model = items.iter().find(|i| i.category == Category::Models).unwrap();
        assert_eq!(model.name, "MiniCPM5-15B-A2.5B-Q4_K_M.gguf");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_and_loras_commands_run_and_reject_bad_options() {
        let os = |s: &[&str]| s.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            run(&os(&["list", "--category", "drafters", "--json"])),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(
            run(&os(&["loras", "--family", "qwen4", "--json"])),
            Some(ExitCode::SUCCESS)
        );
        assert_eq!(
            run(&os(&["list", "--category", "bogus"])),
            Some(ExitCode::from(2))
        );
        assert_eq!(run(&os(&["unknown-sub"])), Some(ExitCode::from(2)));
        assert_eq!(run(&os(&["add"])), None);
    }

    #[test]
    fn remove_command_handles_single_files_and_sharded_ggufs() {
        let dir = temp_dir("remove_shards");
        let s1 = dir.join("Demo-IQ3_XXS-00001-of-00003.gguf");
        let s2 = dir.join("Demo-IQ3_XXS-00002-of-00003.gguf");
        let s3 = dir.join("Demo-IQ3_XXS-00003-of-00003.gguf");
        let unrelated = dir.join("Other-00001-of-00003.gguf");
        fs::write(&s1, vec![1u8; 100]).unwrap();
        fs::write(&s2, vec![2u8; 200]).unwrap();
        fs::write(&s3, vec![3u8; 300]).unwrap();
        fs::write(&unrelated, vec![4u8; 50]).unwrap();

        let shards = find_matching_shards(&s1);
        assert_eq!(shards, vec![s1.clone(), s2.clone(), s3.clone()]);

        let os = |s: &[&str]| s.iter().map(OsString::from).collect::<Vec<_>>();
        let s1_str = s1.to_string_lossy().to_string();

        // Dry-run must leave all shards intact.
        assert_eq!(
            run(&os(&["remove", &s1_str, "--dry-run", "--json"])),
            Some(ExitCode::SUCCESS)
        );
        assert!(s1.exists() && s2.exists() && s3.exists());

        // Alias `rm --yes` removes all matching shards and spares unrelated files.
        assert_eq!(
            run(&os(&["rm", &s1_str, "--yes"])),
            Some(ExitCode::SUCCESS)
        );
        assert!(!s1.exists() && !s2.exists() && !s3.exists());
        assert!(unrelated.exists());

        // Alias `delete --yes` removes remaining single file.
        let unrel_str = unrelated.to_string_lossy().to_string();
        assert_eq!(
            run(&os(&["delete", &unrel_str, "--yes"])),
            Some(ExitCode::SUCCESS)
        );
        assert!(!unrelated.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_detection_and_unlink_preserves_target() {
        let dir = temp_dir("symlink_only");
        let target = dir.join("real-model.gguf");
        let link = dir.join("linked-model.gguf");
        fs::write(&target, b"important-weights").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert!(is_symlink_path(&link));
        assert!(!is_symlink_path(&target));
        assert!(delete_symlink_only(&target).is_err());
        assert!(target.exists());

        delete_symlink_only(&link).unwrap();
        assert!(!is_symlink_path(&link));
        assert!(target.exists());
        assert_eq!(fs::read(&target).unwrap(), b"important-weights");

        // Dangling symlink is still detected and cleanly removed.
        let dangling = dir.join("dangling.gguf");
        std::os::unix::fs::symlink(dir.join("missing.gguf"), &dangling).unwrap();
        assert!(is_symlink_path(&dangling));
        delete_symlink_only(&dangling).unwrap();
        assert!(!is_symlink_path(&dangling));

        let _ = fs::remove_dir_all(&dir);
    }
}
