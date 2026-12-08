//! Re-export shared local hardware detector from core `ai_personas::local_llm::hardware`,
//! plus strictly separate remote cloud/Colab accelerator taxonomy and formatting helpers.
pub use ai_personas::local_llm::hardware::*;

use serde::{Deserialize, Serialize};

/// Remote cloud / Google Colab accelerator taxonomy.
///
/// Kept strictly separate from [`LocalHardwareProfile`] and [`AcceleratorKind`]
/// so remote Colab GPUs/TPUs never pollute host workstation specs, local power
/// draw calculations, or local hardware vitals telemetry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAcceleratorKind {
    NvidiaGpu,
    GoogleTpu,
    CloudCpu,
}

impl RemoteAcceleratorKind {
    /// Classify a remote accelerator from its reported variant (`"GPU"`, `"TPU"`, `"DEFAULT"`)
    /// and hardware name (`"T4"`, `"L4"`, `"G4"`, `"A100"`, `"H100"`, `"V5E1"`, `"V6E1"`, `"CPU"`).
    pub fn from_variant_and_name(variant: &str, accelerator_name: &str) -> Self {
        let v = variant.trim().to_ascii_lowercase();
        let n = accelerator_name.trim().to_ascii_lowercase();
        if v.contains("tpu")
            || n.contains("tpu")
            || n.contains("v5e")
            || n.contains("v6e")
            || n.contains("v2-")
            || n.contains("v3-")
        {
            Self::GoogleTpu
        } else if v.contains("gpu")
            || n.contains("nvidia")
            || n.contains("tesla")
            || n.contains("cuda")
            || n.contains("h100")
            || n.contains("a100")
            || n.contains("l40")
            || n.contains("l4")
            || n.contains("g4")
            || n.contains("t4")
            || n.contains("v100")
            || n.contains("p100")
            || n.contains("rtx")
        {
            Self::NvidiaGpu
        } else {
            Self::CloudCpu
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NvidiaGpu => "NVIDIA GPU",
            Self::GoogleTpu => "Google Cloud TPU",
            Self::CloudCpu => "Cloud CPU",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::NvidiaGpu => "GPU",
            Self::GoogleTpu => "TPU",
            Self::CloudCpu => "CPU",
        }
    }

    pub fn memory_unit(self) -> &'static str {
        match self {
            Self::NvidiaGpu => "VRAM",
            Self::GoogleTpu => "HBM",
            Self::CloudCpu => "RAM",
        }
    }
}

/// Format a concise human-readable remote accelerator headline (e.g.
/// `"NVIDIA A100 High-RAM (80 GB VRAM)"`, `"Google TPU v6e1 (31.3 GB HBM)"`,
/// `"Cloud CPU (High-RAM)"`).
pub fn format_remote_accelerator(
    kind: RemoteAcceleratorKind,
    name: &str,
    high_mem: bool,
    memory_gb: Option<f64>,
) -> String {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let base = match kind {
        RemoteAcceleratorKind::NvidiaGpu => {
            if trimmed.is_empty() || lower == "gpu" || lower == "colab" {
                "NVIDIA GPU".to_owned()
            } else if lower.contains("nvidia") || lower.contains("tesla") {
                trimmed.to_owned()
            } else {
                format!("NVIDIA {}", trimmed.to_ascii_uppercase())
            }
        }
        RemoteAcceleratorKind::GoogleTpu => {
            if trimmed.is_empty() || lower == "tpu" {
                "Google TPU".to_owned()
            } else if lower.starts_with("google tpu") {
                trimmed.to_owned()
            } else if let Some(rest) = lower
                .strip_prefix("tpu_")
                .or_else(|| lower.strip_prefix("tpu-"))
                .or_else(|| lower.strip_prefix("tpu "))
            {
                let clean = rest.trim();
                if clean.is_empty() {
                    "Google TPU".to_owned()
                } else {
                    format!("Google TPU {clean}")
                }
            } else if lower.contains("tpu") {
                trimmed.to_owned()
            } else {
                format!("Google TPU {lower}")
            }
        }
        RemoteAcceleratorKind::CloudCpu => {
            if trimmed.is_empty() || lower == "cpu" || lower == "default" {
                "Cloud CPU".to_owned()
            } else {
                trimmed.to_owned()
            }
        }
    };

    let mem_str = memory_gb.filter(|m| m.is_finite() && *m > 0.05).map(|m| {
        if (m - m.round()).abs() < 0.05 {
            format!("{:.0} GB {}", m, kind.memory_unit())
        } else {
            format!("{m:.1} GB {}", kind.memory_unit())
        }
    });

    match (high_mem, mem_str) {
        (true, Some(mem)) => format!("{base} High-RAM ({mem})"),
        (true, None) => format!("{base} (High-RAM)"),
        (false, Some(mem)) => format!("{base} ({mem})"),
        (false, None) => base,
    }
}

/// Format remote accelerator memory alongside optional host VM RAM (e.g.
/// `"40 GB VRAM · 83.5 GB RAM"`, `"31.3 GB HBM · 172 GB RAM"`, `"51 GB RAM"`).
pub fn format_remote_memory(
    kind: RemoteAcceleratorKind,
    memory_gb: Option<f64>,
    system_ram_gb: Option<f64>,
) -> String {
    let fmt_gb = |v: f64| -> String {
        if (v - v.round()).abs() < 0.05 {
            format!("{v:.0} GB")
        } else {
            format!("{v:.1} GB")
        }
    };
    let accel_part = memory_gb
        .filter(|m| m.is_finite() && *m > 0.05)
        .map(|m| format!("{} {}", fmt_gb(m), kind.memory_unit()));
    let ram_part = system_ram_gb
        .filter(|r| r.is_finite() && *r > 0.05)
        .map(|r| format!("{} RAM", fmt_gb(r)));
    match (accel_part, ram_part) {
        (Some(a), Some(r)) => format!("{a} · {r}"),
        (Some(a), None) => a,
        (None, Some(r)) => r,
        (None, None) => "Memory unknown".to_owned(),
    }
}

/// Classify a remote Colab accelerator into a concise capability tier badge.
pub fn remote_hardware_tier_badge(
    kind: RemoteAcceleratorKind,
    accelerator_name: &str,
    high_mem: bool,
) -> &'static str {
    let n = accelerator_name.trim().to_ascii_lowercase();
    let norm = n.replace(['-', ' '], "_");
    match kind {
        RemoteAcceleratorKind::NvidiaGpu => {
            if n.contains("h100") {
                "Flagship 80 GB GPU"
            } else if norm.contains("g4")
                || norm.contains("rtx_pro_6000")
                || norm.contains("rtx_6000_pro")
            {
                "High-VRAM 96 GB GPU"
            } else if n.contains("a100") {
                if high_mem {
                    "Pro 80 GB GPU"
                } else {
                    "Pro 40 GB GPU"
                }
            } else if !n.contains("l40") && n.contains("l4") {
                "Mid-Tier 24 GB GPU"
            } else if n.contains("t4") {
                "Entry 16 GB GPU"
            } else {
                "Cloud NVIDIA GPU"
            }
        }
        RemoteAcceleratorKind::GoogleTpu => {
            if n.contains("v6e") {
                "Next-Gen TPU (v6e1)"
            } else if n.contains("v5e") {
                "Efficient TPU (v5e1)"
            } else {
                "Google Cloud TPU"
            }
        }
        RemoteAcceleratorKind::CloudCpu => {
            if high_mem {
                "High-RAM Cloud CPU"
            } else {
                "Standard Cloud CPU"
            }
        }
    }
}

/// Instant non-blocking placeholder profile returned while background hardware
/// detection (`spawn_background_detect`) is still warming up on startup.
pub fn placeholder_profile() -> LocalHardwareProfile {
    LocalHardwareProfile {
        cpu_model: "Detecting local hardware…".to_owned(),
        physical_cores: 1,
        logical_cores: 1,
        has_avx2: false,
        has_avx512: false,
        has_neon: false,
        ram_total_gb: 0.0,
        ram_available_gb: 0.0,
        gpus: Vec::new(),
        unexposed_host_gpus: Vec::new(),
        gpu_access_hint: None,
        total_vram_gb: 0.0,
        accelerator: AcceleratorKind::Cpu,
        gpu_bandwidth_gb_s: 0.0,
        cpu_bandwidth_gb_s: 0.0,
        estimated_load_watts: 120.0,
        electricity_usd_per_kwh: 0.15,
        estimated_hourly_power_usd: 0.018,
        recommended_rig_label: "Detecting local machine…".to_owned(),
        runnable_models_note: "Profiling CPU, RAM, and GPU accelerators in background…".to_owned(),
        capability_tier: "Detecting…".to_owned(),
    }
}
