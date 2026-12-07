//! Re-export shared local hardware detector from core `ai_personas::local_llm::hardware`.
pub use ai_personas::local_llm::hardware::*;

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
