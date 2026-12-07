//! Hardware profiler for Local LLM inference (CPU, RAM, SIMD, GPU/VRAM,
//! unexposed host GPU detection, memory bandwidth, accelerator selection,
//! exact KV-cache budgeting, and community-benchmark tok/s estimation).
use super::{
    benchmarks::{
        cached_community_benchmarks, infer_tps_with_profiles, HardwareBenchmarkProfile,
    },
    catalog::LocalModelSpec,
};
use serde::{Deserialize, Serialize};
use std::{
    process::Command,
    sync::{OnceLock, RwLock},
};
#[cfg(target_os = "linux")]
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcceleratorKind {
    Cuda { cuda_version: Option<String> },
    Rocm,
    Metal,
    Vulkan,
    Cpu,
}

impl AcceleratorKind {
    pub fn is_gpu(&self) -> bool {
        !matches!(self, Self::Cpu)
    }

    pub fn label(&self) -> String {
        match self {
            Self::Cuda {
                cuda_version: Some(v),
            } => format!("NVIDIA CUDA {v}"),
            Self::Cuda { cuda_version: None } => "NVIDIA CUDA".to_owned(),
            Self::Rocm => "AMD ROCm GPU".to_owned(),
            Self::Metal => "Apple Metal GPU".to_owned(),
            Self::Vulkan => "Vulkan GPU".to_owned(),
            Self::Cpu => "CPU (llama.cpp)".to_owned(),
        }
    }

    pub fn short_tag(&self) -> &'static str {
        match self {
            Self::Cuda { .. } => "CUDA GPU",
            Self::Rocm => "ROCm GPU",
            Self::Metal => "Metal GPU",
            Self::Vulkan => "Vulkan GPU",
            Self::Cpu => "CPU",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DetectedGpu {
    pub name: String,
    pub vram_gb: f64,
    pub tdp_watts: f64,
    pub unified_memory: bool,
    pub detection_source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalHardwareProfile {
    pub cpu_model: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub has_avx2: bool,
    pub has_avx512: bool,
    pub has_neon: bool,
    pub ram_total_gb: f64,
    pub ram_available_gb: f64,
    pub gpus: Vec<DetectedGpu>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unexposed_host_gpus: Vec<DetectedGpu>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_access_hint: Option<String>,
    pub total_vram_gb: f64,
    pub accelerator: AcceleratorKind,
    pub gpu_bandwidth_gb_s: f64,
    pub cpu_bandwidth_gb_s: f64,
    pub estimated_load_watts: f64,
    pub electricity_usd_per_kwh: f64,
    pub estimated_hourly_power_usd: f64,
    pub recommended_rig_label: String,
    pub runnable_models_note: String,
    pub capability_tier: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionFit {
    /// Fits comfortably 100% in GPU VRAM with KV cache headroom.
    GpuOptimal,
    /// Partially offloads layers to GPU VRAM and spills remaining layers to RAM.
    GpuPartial,
    /// Fits comfortably in system RAM for CPU inference.
    CpuOptimal,
    /// Fits tightly in system RAM (low headroom for large context).
    CpuTight,
    /// Exceeds available system memory / VRAM envelope.
    TooLarge,
}

impl ExecutionFit {
    pub fn runnable(self) -> bool {
        !matches!(self, Self::TooLarge)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GpuOptimal => "GPU 100% VRAM",
            Self::GpuPartial => "Hybrid GPU+CPU",
            Self::CpuOptimal => "CPU RAM",
            Self::CpuTight => "CPU Tight RAM",
            Self::TooLarge => "Too Large",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelHardwareEstimate {
    pub fit: ExecutionFit,
    pub gpu_offload_pct: u8,
    pub estimated_decode_tok_s: f64,
    pub estimated_prefill_tok_s: f64,
    pub required_memory_gb: f64,
    pub recommended_ctx_size: u32,
    pub recommendation_score: f64,
    pub fit_note: String,
    #[serde(default)]
    pub benchmark_source: String,
    #[serde(default)]
    pub matched_profile: String,
    #[serde(default)]
    pub confidence: String,
}

static CACHED_HARDWARE_PROFILE: OnceLock<RwLock<Option<LocalHardwareProfile>>> = OnceLock::new();

impl LocalHardwareProfile {
    /// Return a cached `LocalHardwareProfile` (populated on first call via `detect()`).
    /// Prefer this on UI paths so subprocess probes (`nvidia-smi`, `sysctl`, PowerShell)
    /// are not re-executed repeatedly; call `detect()` explicitly to force a refresh.
    pub fn detect_cached() -> Self {
        let lock = CACHED_HARDWARE_PROFILE.get_or_init(|| RwLock::new(None));
        if let Ok(guard) = lock.read() {
            if let Some(cached) = guard.as_ref() {
                return cached.clone();
            }
        }
        Self::detect()
    }

    /// Perform fresh cross-platform hardware detection (also refreshes the cached profile).
    pub fn detect() -> Self {
        let (cpu_model, physical_cores, logical_cores, has_avx2, has_avx512, has_neon) =
            detect_cpu();
        let (ram_total_gb, ram_available_gb) = detect_ram_gb();
        let (gpus, unexposed_host_gpus, mut gpu_access_hint) =
            detect_gpus(&cpu_model, ram_total_gb);
        let accelerator = detect_accelerator(&gpus);

        let active_gpu = !gpus.is_empty() && accelerator.is_gpu();
        if !gpus.is_empty() && !accelerator.is_gpu() && gpu_access_hint.is_none() {
            let names = format_gpu_list(&gpus);
            gpu_access_hint = Some(if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
                format!(
                    "GPU detected ({names}), but macOS x86_64 llama.cpp builds run in CPU mode (Metal disabled on Intel Mac)."
                )
            } else {
                format!(
                    "GPU detected ({names}), but no usable GPU compute backend (CUDA, ROCm, or hardware Vulkan ICD) is available; falling back to CPU."
                )
            });
        }

        let total_vram_gb: f64 = gpus.iter().map(|g| g.vram_gb).sum();
        let gpu_tdp_sum: f64 = gpus.iter().map(|g| g.tdp_watts).sum();
        let cpu_base_watts = estimate_cpu_watts(&cpu_model, logical_cores);

        let gpu_bandwidth_gb_s = estimate_total_gpu_bandwidth_gb_s(&gpus);
        let cpu_bandwidth_gb_s =
            estimate_cpu_bandwidth_gb_s(&cpu_model, physical_cores, ram_total_gb);

        // Under sustained LLM inference: GPU near ~85% TDP + CPU/RAM/fans overhead (or CPU-heavy if no active GPU).
        let estimated_load_watts = if active_gpu {
            if gpus.iter().all(|g| g.unified_memory) {
                gpu_tdp_sum.max(28.0)
            } else {
                (gpu_tdp_sum * 0.85 + cpu_base_watts * 0.55 + 45.0).round()
            }
        } else {
            (cpu_base_watts + 45.0).round()
        };

        let electricity_usd_per_kwh = 0.15;
        let estimated_hourly_power_usd =
            (((estimated_load_watts / 1000.0) * electricity_usd_per_kwh) * 10_000.0).round()
                / 10_000.0;

        let effective_gpus = if active_gpu { &gpus[..] } else { &[] };
        let (_, _, capability_tier, runnable_models_note) = synthesize_llm_capability(
            effective_gpus,
            if active_gpu { total_vram_gb } else { 0.0 },
            ram_total_gb,
            physical_cores,
        );

        let recommended_rig_label = if active_gpu && gpus.len() == 1 {
            let g = &gpus[0];
            if g.vram_gb > 0.0 {
                format!("1× {} ({:.0} GB)", short_gpu_name(&g.name), g.vram_gb)
            } else {
                short_gpu_name(&g.name)
            }
        } else if active_gpu && gpus.len() > 1 {
            let first = short_gpu_name(&gpus[0].name);
            format!(
                "{}× {} ({:.0} GB VRAM)",
                gpus.len(),
                first,
                total_vram_gb
            )
        } else {
            format!(
                "CPU-only ({} · {:.0} GB RAM)",
                short_cpu_name(&cpu_model),
                ram_total_gb
            )
        };

        let profile = Self {
            cpu_model,
            physical_cores,
            logical_cores,
            has_avx2,
            has_avx512,
            has_neon,
            ram_total_gb,
            ram_available_gb,
            gpus,
            unexposed_host_gpus,
            gpu_access_hint,
            total_vram_gb,
            accelerator,
            gpu_bandwidth_gb_s,
            cpu_bandwidth_gb_s,
            estimated_load_watts,
            electricity_usd_per_kwh,
            estimated_hourly_power_usd,
            recommended_rig_label,
            runnable_models_note,
            capability_tier,
        };

        let lock = CACHED_HARDWARE_PROFILE.get_or_init(|| RwLock::new(None));
        if let Ok(mut guard) = lock.write() {
            *guard = Some(profile.clone());
        }
        profile
    }

    pub fn has_gpu(&self) -> bool {
        !self.gpus.is_empty() && self.accelerator.is_gpu()
    }

    /// Single-card memory bandwidth (GB/s) of the primary GPU, used for profile matching
    /// and unknown-SKU scaling without double-counting multi-GPU aggregate bandwidth.
    pub fn primary_gpu_bandwidth_gb_s(&self) -> f64 {
        if self.gpus.is_empty() {
            return 0.0;
        }
        if self.gpus.len() == 1 && self.gpu_bandwidth_gb_s > 0.0 {
            return self.gpu_bandwidth_gb_s;
        }
        if let Some((_, _, _, _, bw)) = lookup_gpu_specs_opt(&self.gpus[0].name) {
            return bw;
        }
        if self.gpu_bandwidth_gb_s > 0.0 {
            self.gpu_bandwidth_gb_s / (1.0 + (self.gpus.len() - 1) as f64 * 0.85)
        } else {
            400.0
        }
    }

    pub fn gpu_headline(&self) -> String {
        if self.gpus.is_empty() {
            if let Some(first) = self.unexposed_host_gpus.first() {
                if self.unexposed_host_gpus.len() == 1 {
                    return format!(
                        "Host GPU not accessible ({}) — CPU inference mode",
                        first.name
                    );
                }
                return format!(
                    "Host GPUs not accessible ({}× {}) — CPU inference mode",
                    self.unexposed_host_gpus.len(),
                    first.name
                );
            }
            "No discrete GPU detected (CPU inference mode)".to_owned()
        } else if !self.accelerator.is_gpu() {
            format!(
                "{} (no active GPU backend — CPU inference mode)",
                self.gpus[0].name
            )
        } else if self.gpus.len() == 1 {
            let g = &self.gpus[0];
            let mem_kind = if g.unified_memory {
                if g.name.to_ascii_lowercase().contains("apple") {
                    "unified Metal"
                } else {
                    "unified memory"
                }
            } else {
                "VRAM"
            };
            format!(
                "{} · {:.0} GB {mem_kind} (~{:.0}W TDP)",
                g.name, g.vram_gb, g.tdp_watts
            )
        } else {
            format!(
                "{}× {} · {:.0} GB total VRAM",
                self.gpus.len(),
                self.gpus[0].name,
                self.total_vram_gb
            )
        }
    }

    pub fn summary_line(&self) -> String {
        if self.has_gpu() {
            format!(
                "{} · {:.0} GB VRAM · {} ({}c/{}t) · {:.0} GB RAM",
                self.accelerator.label(),
                self.total_vram_gb,
                short_cpu_name(&self.cpu_model),
                self.physical_cores,
                self.logical_cores,
                self.ram_total_gb
            )
        } else {
            let simd = if self.has_avx512 {
                "AVX-512"
            } else if self.has_avx2 {
                "AVX2"
            } else if self.has_neon {
                "NEON"
            } else {
                "scalar"
            };
            format!(
                "CPU Mode · {} ({} physical cores / {} threads, {}) · {:.1} GB RAM ({:.1} GB free)",
                short_cpu_name(&self.cpu_model),
                self.physical_cores,
                self.logical_cores,
                simd,
                self.ram_total_gb,
                self.ram_available_gb
            )
        }
    }

    /// Optimal CPU thread count for llama.cpp GEMV generation (physical cores outperform SMT).
    pub fn recommended_cpu_threads(&self) -> usize {
        self.physical_cores.clamp(1, 32)
    }

    /// Ergonomic wrapper that estimates throughput, memory fit, and recommendation score
    /// directly from a `LocalModelSpec`.
    pub fn estimate_spec(&self, spec: &LocalModelSpec) -> ModelHardwareEstimate {
        let profiles = cached_community_benchmarks();
        self.estimate_spec_with_profiles(&profiles, spec)
    }

    /// Same as `estimate_spec`, reusing a preloaded benchmark profile slice.
    pub fn estimate_spec_with_profiles(
        &self,
        profiles: &[HardwareBenchmarkProfile],
        spec: &LocalModelSpec,
    ) -> ModelHardwareEstimate {
        self.estimate_model_with_profiles(
            profiles,
            spec.size_bytes,
            spec.total_params_b,
            spec.active_params_b,
            spec.context_length,
            (spec.kv_bytes_per_token_f16 > 0).then_some(spec.kv_bytes_per_token_f16),
            &spec.quant,
            spec.quality_tier,
            spec.supports_thinking,
            spec.supports_tools,
        )
    }

    /// Estimate decode/prefill throughput, exact KV-cache memory fit, and recommendation score
    /// for a GGUF model on this exact machine using the internet-sourced community benchmark DB.
    #[allow(clippy::too_many_arguments)]
    pub fn estimate_model(
        &self,
        size_bytes: u64,
        total_params_b: f64,
        active_params_b: f64,
        max_context: u32,
        kv_bytes_per_token_f16: Option<u32>,
        quant: &str,
        quality_tier: u8,
        supports_thinking: bool,
        supports_tools: bool,
    ) -> ModelHardwareEstimate {
        let profiles = cached_community_benchmarks();
        self.estimate_model_with_profiles(
            &profiles,
            size_bytes,
            total_params_b,
            active_params_b,
            max_context,
            kv_bytes_per_token_f16,
            quant,
            quality_tier,
            supports_thinking,
            supports_tools,
        )
    }

    /// Estimate throughput, memory fit, and recommendation score reusing preloaded benchmark profiles.
    #[allow(clippy::too_many_arguments)]
    pub fn estimate_model_with_profiles(
        &self,
        profiles: &[HardwareBenchmarkProfile],
        size_bytes: u64,
        total_params_b: f64,
        active_params_b: f64,
        max_context: u32,
        kv_bytes_per_token_f16: Option<u32>,
        quant: &str,
        quality_tier: u8,
        supports_thinking: bool,
        supports_tools: bool,
    ) -> ModelHardwareEstimate {
        const GIB: f64 = 1_073_741_824.0;
        let file_gb = (size_bytes as f64) / GIB;
        let active_ratio = if total_params_b > 0.0 {
            (active_params_b / total_params_b).clamp(0.05, 1.0)
        } else {
            1.0
        };
        let is_moe = active_ratio < 0.75;
        let active_gb = (file_gb * active_ratio).max(0.35);

        // Exact unquantized (f16) KV-cache bytes per token.
        // Fallback approximates standard GQA architectures when metadata is absent.
        let kv_f16_bytes_per_tok: f64 = kv_bytes_per_token_f16
            .filter(|&b| b > 0)
            .map(f64::from)
            .unwrap_or_else(|| {
                (28_000.0 + total_params_b.max(0.5).sqrt() * 38_000.0).clamp(28_672.0, 360_000.0)
            });

        // Full GPU runs with q8_0 KV cache (34 bytes per 32-element block vs 64 bytes for f16).
        // CPU and partial GPU offload run with f16 KV cache for tiled Flash Attention stability.
        let kv_bytes_gpu_q8 = kv_f16_bytes_per_tok * (34.0 / 64.0);
        let kv_bytes_cpu_f16 = kv_f16_bytes_per_tok;

        // Deduplicated descending candidate context sizes clamped to the model's native max_context.
        let ctx_ceiling = max_context.max(2_048);
        let mut candidates: Vec<u32> = Vec::with_capacity(4);
        for &c in &[65_536_u32, 49_152, 32_768, 16_384] {
            let clamped = c.min(ctx_ceiling);
            if !candidates.contains(&clamped) {
                candidates.push(clamped);
            }
        }
        let smallest_ctx = *candidates.last().unwrap_or(&ctx_ceiling);

        // Weight footprint plus runtime compute graph & scratch buffers.
        let weight_overhead_gb = (file_gb * 1.08) + 0.45;
        let mem_for = |ctx: u32, kv_bytes_per_tok: f64, slots: u32| -> f64 {
            let kv_gb = (kv_bytes_per_tok * (ctx as f64) * (slots as f64)) / GIB;
            weight_overhead_gb + kv_gb
        };

        let effective_avail_ram = if self.ram_available_gb > 0.5 {
            self.ram_available_gb
        } else {
            self.ram_total_gb * 0.75
        };
        let cpu_optimal_limit = (self.ram_total_gb * 0.72).min(effective_avail_ram * 0.85);
        let cpu_tight_limit = (self.ram_total_gb * 0.86).min(effective_avail_ram * 0.95);

        let is_unified = !self.gpus.is_empty() && self.gpus.iter().all(|g| g.unified_memory);
        // Unified-memory vram_gb already encodes the OS-allocatable GPU pool; do not double-discount 0.75 * 0.90.
        let usable_vram = if is_unified {
            self.total_vram_gb * 0.95
        } else {
            self.total_vram_gb * 0.90
        };

        let (
            fit,
            gpu_offload_pct,
            decode_tok_s,
            prefill_tok_s,
            required_memory_gb,
            recommended_ctx_size,
            fit_note,
            benchmark_source,
            matched_profile,
            confidence,
        ) = if self.has_gpu() && self.total_vram_gb >= 4.0 {
            // Budget for 2 parallel slots (with --kv-unified) on >=20 GB GPUs, else 1 slot.
            let gpu_slots: u32 = if self.total_vram_gb >= 20.0 { 2 } else { 1 };

            if let Some((ctx, req)) = candidates.iter().find_map(|&c| {
                let r = mem_for(c, kv_bytes_gpu_q8, gpu_slots);
                (r <= usable_vram).then_some((c, r))
            }) {
                let inf = infer_tps_with_profiles(
                    self,
                    profiles,
                    active_gb,
                    active_params_b,
                    is_moe,
                    quant,
                    100,
                );
                let slot_note = if gpu_slots > 1 {
                    format!("{}K×{} q8 KV", ctx / 1024, gpu_slots)
                } else {
                    format!("{}K q8 KV", ctx / 1024)
                };
                let mem_label = if is_unified { "unified GPU memory" } else { "VRAM" };
                (
                    ExecutionFit::GpuOptimal,
                    100,
                    inf.decode_tok_s,
                    inf.prefill_tok_s,
                    req,
                    ctx,
                    format!(
                        "Fits 100% in {:.0} GB {mem_label} ({req:.1} GB needed incl. {slot_note})",
                        self.total_vram_gb
                    ),
                    inf.source,
                    inf.matched_profile,
                    inf.confidence,
                )
            } else if !is_unified {
                // Discrete GPU + separate system RAM: check hybrid partial GPU offload (f16 KV for CPU Flash Attn).
                let max_hybrid_mem = usable_vram + cpu_tight_limit;
                if let Some((ctx, req)) = candidates.iter().find_map(|&c| {
                    let r = mem_for(c, kv_bytes_cpu_f16, 1);
                    (r <= max_hybrid_mem).then_some((c, r))
                }) {
                    let offload = ((usable_vram / req).clamp(0.15, 0.90) * 100.0).round() as u8;
                    let inf = infer_tps_with_profiles(
                        self,
                        profiles,
                        active_gb,
                        active_params_b,
                        is_moe,
                        quant,
                        offload,
                    );
                    (
                        ExecutionFit::GpuPartial,
                        offload,
                        inf.decode_tok_s,
                        inf.prefill_tok_s,
                        req,
                        ctx,
                        format!(
                            "Hybrid {offload}% GPU + {}% CPU RAM ({req:.1} GB needed at {}K f16 KV)",
                            100 - offload,
                            ctx / 1024
                        ),
                        inf.source,
                        inf.matched_profile,
                        inf.confidence,
                    )
                } else {
                    let min_req = mem_for(smallest_ctx, kv_bytes_cpu_f16, 1);
                    (
                        ExecutionFit::TooLarge,
                        0,
                        0.0,
                        0.0,
                        min_req,
                        smallest_ctx,
                        format!(
                            "Requires {min_req:.1} GB at {}K ctx; exceeds {:.0} GB VRAM + {:.0} GB RAM",
                            smallest_ctx / 1024,
                            self.total_vram_gb,
                            self.ram_total_gb
                        ),
                        String::new(),
                        String::new(),
                        "Exceeds memory envelope".to_owned(),
                    )
                }
            } else {
                // Unified memory shares one physical pool with system RAM — do NOT double-count VRAM + RAM.
                let min_req = mem_for(smallest_ctx, kv_bytes_gpu_q8, 1);
                (
                    ExecutionFit::TooLarge,
                    0,
                    0.0,
                    0.0,
                    min_req,
                    smallest_ctx,
                    format!(
                        "Requires {min_req:.1} GB at {}K ctx; exceeds {:.0} GB unified GPU memory budget",
                        smallest_ctx / 1024,
                        self.total_vram_gb
                    ),
                    String::new(),
                    String::new(),
                    "Exceeds unified memory budget".to_owned(),
                )
            }
        } else {
            // Pure CPU inference with f16 KV cache (for tiled Flash Attention).
            // Check comfortable RAM budget across descending candidate contexts first;
            // then fall back to tight RAM budget at <=32K then 16K before TooLarge.
            if let Some((ctx, req)) = candidates.iter().find_map(|&c| {
                let r = mem_for(c, kv_bytes_cpu_f16, 1);
                (r <= cpu_optimal_limit).then_some((c, r))
            }) {
                let inf = infer_tps_with_profiles(
                    self,
                    profiles,
                    active_gb,
                    active_params_b,
                    is_moe,
                    quant,
                    0,
                );
                (
                    ExecutionFit::CpuOptimal,
                    0,
                    inf.decode_tok_s,
                    inf.prefill_tok_s,
                    req,
                    ctx,
                    format!(
                        "Fits comfortably in {:.0} GB RAM ({req:.1} GB needed incl. {}K f16 KV)",
                        self.ram_total_gb,
                        ctx / 1024
                    ),
                    inf.source,
                    inf.matched_profile,
                    inf.confidence,
                )
            } else if let Some((ctx, req)) = candidates
                .iter()
                .copied()
                .filter(|&c| c <= 32_768 || candidates.len() == 1)
                .find_map(|c| {
                    let r = mem_for(c, kv_bytes_cpu_f16, 1);
                    (r <= cpu_tight_limit).then_some((c, r))
                })
            {
                let inf = infer_tps_with_profiles(
                    self,
                    profiles,
                    active_gb,
                    active_params_b,
                    is_moe,
                    quant,
                    0,
                );
                (
                    ExecutionFit::CpuTight,
                    0,
                    (inf.decode_tok_s * 0.95 * 10.0).round() / 10.0,
                    (inf.prefill_tok_s * 0.95 * 10.0).round() / 10.0,
                    req,
                    ctx,
                    format!(
                        "Fits in {:.0} GB RAM with tight headroom ({req:.1} GB needed at {}K f16 KV)",
                        self.ram_total_gb,
                        ctx / 1024
                    ),
                    inf.source,
                    inf.matched_profile,
                    inf.confidence,
                )
            } else {
                let min_req = mem_for(smallest_ctx, kv_bytes_cpu_f16, 1);
                (
                    ExecutionFit::TooLarge,
                    0,
                    0.0,
                    0.0,
                    min_req,
                    smallest_ctx,
                    format!(
                        "Needs {min_req:.1} GB RAM at {}K ctx (exceeds safe limit for {:.0} GB RAM / {:.1} GB free)",
                        smallest_ctx / 1024,
                        self.ram_total_gb,
                        effective_avail_ram
                    ),
                    String::new(),
                    String::new(),
                    "Exceeds safe RAM limit".to_owned(),
                )
            }
        };

        let recommendation_score = self.compute_recommendation_score(
            fit,
            decode_tok_s,
            prefill_tok_s,
            required_memory_gb,
            recommended_ctx_size,
            file_gb,
            total_params_b,
            active_params_b,
            kv_f16_bytes_per_tok,
            quality_tier,
            supports_thinking,
            supports_tools,
        );

        ModelHardwareEstimate {
            fit,
            gpu_offload_pct,
            estimated_decode_tok_s: (decode_tok_s * 10.0).round() / 10.0,
            estimated_prefill_tok_s: (prefill_tok_s * 10.0).round() / 10.0,
            required_memory_gb: (required_memory_gb * 10.0).round() / 10.0,
            recommended_ctx_size,
            recommendation_score: (recommendation_score * 10.0).round() / 10.0,
            fit_note,
            benchmark_source,
            matched_profile,
            confidence,
        }
    }

    /// Recompute the composite recommendation score using an observed local decode tok/s
    /// measurement when available (used by `rank_models_for_hardware`).
    #[allow(clippy::too_many_arguments)]
    pub fn recompute_score_with_measured_tps(
        &self,
        est: &ModelHardwareEstimate,
        spec: &LocalModelSpec,
        measured_decode_tok_s: f64,
    ) -> f64 {
        let kv_f16_bytes_per_tok = if spec.kv_bytes_per_token_f16 > 0 {
            f64::from(spec.kv_bytes_per_token_f16)
        } else {
            (28_000.0 + spec.total_params_b.max(0.5).sqrt() * 38_000.0).clamp(28_672.0, 360_000.0)
        };
        let score = self.compute_recommendation_score(
            est.fit,
            measured_decode_tok_s,
            est.estimated_prefill_tok_s,
            est.required_memory_gb,
            est.recommended_ctx_size,
            spec.size_gb(),
            spec.total_params_b,
            spec.active_params_b,
            kv_f16_bytes_per_tok,
            spec.quality_tier,
            spec.supports_thinking,
            spec.supports_tools,
        );
        (score * 10.0).round() / 10.0
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_recommendation_score(
        &self,
        fit: ExecutionFit,
        decode_tok_s: f64,
        prefill_tok_s: f64,
        required_memory_gb: f64,
        recommended_ctx_size: u32,
        file_gb: f64,
        total_params_b: f64,
        active_params_b: f64,
        kv_f16_bytes_per_tok: f64,
        quality_tier: u8,
        supports_thinking: bool,
        supports_tools: bool,
    ) -> f64 {
        if !fit.runnable() {
            return -1000.0;
        }
        let is_moe = total_params_b > 0.0 && (active_params_b / total_params_b) < 0.75;
        let effective_avail_ram = if self.ram_available_gb > 0.5 {
            self.ram_available_gb
        } else {
            self.ram_total_gb * 0.75
        };

        // Diminishing returns above 50 tok/s so 8B-14B models beat 4B on 12-16 GB GPUs.
        let base_speed = (decode_tok_s.min(50.0) / 8.0).ln_1p() * 21.0;
        let extra_speed = (decode_tok_s - 50.0).max(0.0).min(150.0) / 50.0;
        let speed_score = base_speed + extra_speed;

        let prefill_score = (prefill_tok_s.min(2000.0) / 40.0).ln_1p() * 10.0;

        // Finer quality differentiation combining quality_tier and log(effective_params).
        let effective_params_b = if is_moe {
            (total_params_b * 0.72).max(active_params_b)
        } else {
            total_params_b
        };
        let quality_score =
            (quality_tier as f64) * 14.0 + effective_params_b.max(1.0).ln() * 11.5;

        // Active multi-persona agent prompts with core_tool_schemas use ~28-30K tokens;
        // 48K-64K context gives comfortable multi-turn web/tool headroom whereas 32K is tight.
        let ctx_bonus = if recommended_ctx_size >= 49_152 {
            16.0
        } else if recommended_ctx_size >= 32_768 {
            4.0
        } else {
            -16.0
        };

        let fit_bonus = match fit {
            ExecutionFit::GpuOptimal => 24.0,
            ExecutionFit::CpuOptimal => 14.0,
            ExecutionFit::GpuPartial => 2.0,
            ExecutionFit::CpuTight => -10.0,
            ExecutionFit::TooLarge => -1000.0,
        };

        // Prefer tool-calling models for agentic persona loops.
        let tool_bonus = if supports_tools { 8.0 } else { -4.0 };

        let slow_penalty = if decode_tok_s < 4.5 {
            -28.0
        } else if decode_tok_s < 8.0 {
            -10.0
        } else {
            0.0
        };

        let tiny_penalty = if total_params_b < 2.5 { -24.0 } else { 0.0 };

        // Default effort disables invisible <think> chains on Local LLM, so thinking-capable
        // models carry only a tiny complexity adjustment unless the user opts into medium/high.
        let thinking_adjust = if supports_thinking { -2.0 } else { 0.0 };

        // On CPU-only rigs, multi-turn agent contexts (12K-32K tokens) stream KV cache from
        // RAM on every decode token. Reward low-KV-per-token architectures (e.g., hybrid linear
        // attention / DeltaNet at ~32 KiB/tok vs full attention at ~144 KiB/tok) based on the
        // actual 16K-token KV bandwidth fraction relative to active weights.
        let cpu_kv_efficiency = if !self.has_gpu() {
            const GIB: f64 = 1_073_741_824.0;
            let active_ratio = if total_params_b > 0.0 {
                (active_params_b / total_params_b).clamp(0.05, 1.0)
            } else {
                1.0
            };
            let active_gb = (file_gb * active_ratio).max(0.5);
            let kv_16k_gb = (kv_f16_bytes_per_tok * 16_384.0) / GIB;
            let kv_frac = kv_16k_gb / (active_gb + kv_16k_gb);
            // Low KV fraction (~0.15) gets +5; high KV fraction (~0.45+) gets -6.
            ((0.30 - kv_frac) * 32.0).clamp(-8.0, 6.0)
        } else {
            0.0
        };

        // Practical download-size & RAM-pressure penalty on CPU-only rigs:
        // keeps 16-core 31-32 GB CPU machines recommending fast, practical 4B instruct models
        // as #1 while larger MoE models remain runnable & surface as HIGHEST QUALITY.
        let cpu_size_penalty = if !self.has_gpu() {
            let mut pen = 0.0;
            if file_gb > 8.0 && effective_avail_ram < 36.0 {
                pen -= (8.0 + (file_gb - 8.0) * 2.0).min(24.0);
            }
            let ram_frac = required_memory_gb / self.ram_total_gb.max(1.0);
            if ram_frac > 0.55 {
                pen -= ((ram_frac - 0.55) * 45.0).min(16.0);
            }
            pen
        } else {
            0.0
        };

        speed_score
            + prefill_score
            + quality_score
            + ctx_bonus
            + fit_bonus
            + tool_bonus
            + slow_penalty
            + tiny_penalty
            + thinking_adjust
            + cpu_kv_efficiency
            + cpu_size_penalty
    }
}

fn detect_cpu() -> (String, usize, usize, bool, bool, bool) {
    #[cfg(target_os = "windows")]
    let mut logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    #[cfg(not(target_os = "windows"))]
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut model = format!("{} ({logical} threads)", std::env::consts::ARCH);
    let mut physical = if cfg!(target_arch = "aarch64") {
        logical
    } else {
        (logical / 2).max(1)
    };
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let (mut has_avx2, mut has_avx512) = (
        std::arch::is_x86_feature_detected!("avx2"),
        std::arch::is_x86_feature_detected!("avx512f"),
    );
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let (mut has_avx2, mut has_avx512) = (false, false);
    let has_neon = cfg!(target_arch = "aarch64");

    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
            let mut found_model = false;
            let mut core_pairs = BTreeSet::new();
            let mut cur_phys = None::<usize>;
            let mut cur_core = None::<usize>;
            let mut reported_cpu_cores = None::<usize>;

            for line in text.lines() {
                if line.trim().is_empty() {
                    if let (Some(p), Some(c)) = (cur_phys.take(), cur_core.take()) {
                        core_pairs.insert((p, c));
                    }
                    continue;
                }
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    let val = v.trim();
                    if !found_model
                        && (key == "model name" || key == "Hardware" || key == "Model")
                        && !val.is_empty()
                    {
                        model = val.to_owned();
                        found_model = true;
                    } else if key == "physical id" {
                        cur_phys = val.parse::<usize>().ok();
                    } else if key == "core id" {
                        cur_core = val.parse::<usize>().ok();
                    } else if key == "cpu cores" && reported_cpu_cores.is_none() {
                        reported_cpu_cores = val.parse::<usize>().ok();
                    } else if key == "flags" {
                        for flag in val.split_whitespace() {
                            if flag == "avx2" {
                                has_avx2 = true;
                            } else if flag == "avx512f" {
                                has_avx512 = true;
                            }
                        }
                    }
                }
            }
            if let (Some(p), Some(c)) = (cur_phys, cur_core) {
                core_pairs.insert((p, c));
            }
            if !core_pairs.is_empty() {
                physical = core_pairs.len();
            } else if let Some(sysfs_cores) = detect_linux_sysfs_physical_cores() {
                physical = sysfs_cores;
            } else if let Some(c) = reported_cpu_cores.filter(|&c| c > 0) {
                physical = c;
            } else if cfg!(target_arch = "aarch64") {
                physical = logical;
            }
        } else if let Some(sysfs_cores) = detect_linux_sysfs_physical_cores() {
            physical = sysfs_cores;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(brand) = run_cmd_stdout("sysctl", &["-n", "machdep.cpu.brand_string"]) {
            if !brand.is_empty() {
                model = brand;
            }
        }
        if let Some(p) = run_cmd_stdout("sysctl", &["-n", "hw.physicalcpu"])
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n > 0)
        {
            physical = p;
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some((win_name, win_phys, win_log)) = detect_windows_cpu() {
            if !win_name.is_empty() {
                model = win_name;
            }
            if win_phys > 0 {
                physical = win_phys;
            }
            if win_log > 0 {
                logical = win_log;
            }
        } else if let Ok(id) = std::env::var("PROCESSOR_IDENTIFIER") {
            if !id.trim().is_empty() {
                model = id.trim().to_owned();
            }
        }
    }

    (
        model,
        physical.min(logical).max(1),
        logical,
        has_avx2,
        has_avx512,
        has_neon,
    )
}

#[cfg(target_os = "linux")]
fn detect_linux_sysfs_physical_cores() -> Option<usize> {
    let entries = fs::read_dir("/sys/devices/system/cpu").ok()?;
    let mut sibling_groups = BTreeSet::new();
    let mut pkg_core_pairs = BTreeSet::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name
            .strip_prefix("cpu")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        let topo = entry.path().join("topology");
        if let Ok(siblings) = fs::read_to_string(topo.join("thread_siblings_list"))
            .or_else(|_| fs::read_to_string(topo.join("core_cpus_list")))
        {
            let trimmed = siblings.trim();
            if !trimmed.is_empty() {
                sibling_groups.insert(trimmed.to_owned());
                continue;
            }
        }
        if let (Ok(pkg), Ok(core)) = (
            fs::read_to_string(topo.join("physical_package_id")),
            fs::read_to_string(topo.join("core_id")),
        ) {
            if let (Ok(p), Ok(c)) = (pkg.trim().parse::<i32>(), core.trim().parse::<i32>()) {
                if c >= 0 {
                    pkg_core_pairs.insert((p, c));
                }
            }
        }
    }

    if !sibling_groups.is_empty() {
        Some(sibling_groups.len())
    } else if !pkg_core_pairs.is_empty() {
        Some(pkg_core_pairs.len())
    } else {
        None
    }
}

fn detect_ram_gb() -> (f64, f64) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/meminfo") {
            let mut total_kb = 0_u64;
            let mut avail_kb = 0_u64;
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    total_kb = parse_first_u64(rest);
                } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                    avail_kb = parse_first_u64(rest);
                }
            }
            if total_kb > 0 {
                return (
                    total_kb as f64 / (1024.0 * 1024.0),
                    avail_kb as f64 / (1024.0 * 1024.0),
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(bytes_str) = run_cmd_stdout("sysctl", &["-n", "hw.memsize"]) {
            let bytes = parse_first_u64(&bytes_str);
            if bytes > 0 {
                let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                return (gb, gb * 0.65);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some((total_gb, avail_gb)) = detect_windows_ram_gb() {
            return (total_gb, avail_gb);
        }
    }

    (16.0, 8.0)
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum DevAccess {
    Accessible,
    PermissionDenied,
    Missing,
}

#[cfg(target_os = "linux")]
fn check_dev_access(path: &Path) -> DevAccess {
    use std::os::unix::fs::OpenOptionsExt;
    match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    {
        Ok(_) => DevAccess::Accessible,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => DevAccess::PermissionDenied,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DevAccess::Missing,
        Err(_) => DevAccess::Missing,
    }
}

#[cfg(target_os = "linux")]
fn any_dri_render_accessible() -> bool {
    let Ok(entries) = fs::read_dir("/dev/dri") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("renderD") && check_dev_access(&entry.path()) == DevAccess::Accessible {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn has_linux_rocm_support() -> bool {
    if check_dev_access(Path::new("/dev/kfd")) != DevAccess::Accessible {
        return false;
    }
    // Check standard ROCm HIP runtime library locations.
    for lib in [
        "/opt/rocm/lib/libamdhip64.so",
        "/usr/lib/x86_64-linux-gnu/libamdhip64.so",
        "/usr/lib64/libamdhip64.so",
        "/usr/lib/libamdhip64.so",
    ] {
        if Path::new(lib).exists() {
            return true;
        }
    }
    if let Ok(entries) = fs::read_dir("/opt/rocm/lib") {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("libamdhip64.so")
            {
                return true;
            }
        }
    }
    // Check ROCm userspace tools in /opt/rocm/bin or PATH.
    for tool in ["rocm-smi", "amd-smi", "rocminfo"] {
        if Path::new("/opt/rocm/bin").join(tool).is_file() || executable_in_path(tool) {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn has_linux_hardware_vulkan_icd() -> bool {
    if !any_dri_render_accessible() {
        return false;
    }

    let is_hardware_icd_file = |path: &Path| -> bool {
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            return false;
        }
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if fname.contains("lvp")
            || fname.contains("llvmpipe")
            || fname.contains("lavapipe")
            || fname.contains("swiftshader")
        {
            return false;
        }
        let Ok(content) = fs::read_to_string(path) else {
            return false;
        };
        let lower = content.to_ascii_lowercase();
        if lower.contains("libvulkan_lvp")
            || lower.contains("llvmpipe")
            || lower.contains("lavapipe")
            || lower.contains("swiftshader")
        {
            return false;
        }
        lower.contains("library_path")
    };

    for var in ["VK_ICD_FILENAMES", "VK_DRIVER_FILES"] {
        if let Ok(val) = std::env::var(var) {
            for p in std::env::split_paths(&val) {
                if is_hardware_icd_file(&p) {
                    return true;
                }
            }
        }
    }

    for dir in [
        "/usr/share/vulkan/icd.d",
        "/etc/vulkan/icd.d",
        "/usr/local/share/vulkan/icd.d",
    ] {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if is_hardware_icd_file(&entry.path()) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn executable_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(name).is_file() {
            return true;
        }
    }
    false
}

fn detect_accelerator(gpus: &[DetectedGpu]) -> AcceleratorKind {
    if gpus.is_empty() {
        return AcceleratorKind::Cpu;
    }

    // b13033 macOS x64 builds compile with GGML_METAL=OFF.
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return AcceleratorKind::Cpu;
    }

    // Only classify Apple Silicon unified GPUs as Metal (never AMD Strix Halo!).
    if gpus
        .iter()
        .all(|g| g.unified_memory && g.name.to_ascii_lowercase().contains("apple"))
    {
        return AcceleratorKind::Metal;
    }

    let first_lower = gpus[0].name.to_ascii_lowercase();
    if first_lower.contains("nvidia")
        || first_lower.contains("geforce")
        || first_lower.contains("rtx")
        || first_lower.contains("quadro")
        || first_lower.contains("tesla")
        || first_lower.contains("a100")
        || first_lower.contains("h100")
        || first_lower.contains("h200")
        || first_lower.contains("b200")
        || first_lower.contains("l40")
        || gpus[0].detection_source.contains("nvidia")
    {
        let cuda_version = detect_cuda_version();
        return AcceleratorKind::Cuda { cuda_version };
    }

    if first_lower.contains("amd")
        || first_lower.contains("radeon")
        || first_lower.contains("mi300")
        || first_lower.contains("instinct")
        || first_lower.contains("strix halo")
        || first_lower.contains("8060s")
        || first_lower.contains("8050s")
    {
        #[cfg(target_os = "linux")]
        {
            if has_linux_rocm_support() {
                return AcceleratorKind::Rocm;
            }
            if has_linux_hardware_vulkan_icd() {
                return AcceleratorKind::Vulkan;
            }
            return AcceleratorKind::Cpu;
        }
        #[cfg(target_os = "windows")]
        {
            let has_hip = std::env::var_os("HIP_PATH").is_some()
                || executable_in_path("hipinfo.exe")
                || Path::new(r"C:\Windows\System32\amdhip64.dll").exists();
            return if has_hip {
                AcceleratorKind::Rocm
            } else {
                AcceleratorKind::Vulkan
            };
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            return AcceleratorKind::Vulkan;
        }
    }

    // Intel Arc or other discrete GPUs.
    #[cfg(target_os = "linux")]
    {
        if has_linux_hardware_vulkan_icd() {
            AcceleratorKind::Vulkan
        } else {
            AcceleratorKind::Cpu
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        AcceleratorKind::Vulkan
    }
}

fn detect_cuda_version() -> Option<String> {
    let out = run_cmd_stdout("nvidia-smi", &[])?;
    let idx = out.find("CUDA Version:")?;
    let rest = &out[idx + "CUDA Version:".len()..];
    let ver = rest.split_whitespace().next()?.trim();
    if !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit() || c == '.') {
        Some(ver.to_owned())
    } else {
        None
    }
}

fn apple_unified_vram_gb(ram_total_gb: f64) -> f64 {
    let vram = if ram_total_gb >= 32.0 {
        (ram_total_gb * 0.75).min((ram_total_gb - 6.0).max(20.0))
    } else {
        (ram_total_gb * 0.67).min((ram_total_gb - 2.0).max(4.0))
    };
    (vram * 10.0).round() / 10.0
}

fn format_gpu_list(gpus: &[DetectedGpu]) -> String {
    if gpus.is_empty() {
        return String::new();
    }
    if gpus.len() == 1 {
        return gpus[0].name.clone();
    }
    let all_same = gpus.iter().all(|g| g.name == gpus[0].name);
    if all_same {
        format!("{}× {}", gpus.len(), gpus[0].name)
    } else {
        gpus.iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum LinuxGpuVendor {
    Nvidia,
    Amd,
    Intel,
}

#[cfg(target_os = "linux")]
fn build_unexposed_gpu_hint(
    unexposed: &[DetectedGpu],
    vendor: Option<LinuxGpuVendor>,
    had_permission_denied: bool,
) -> String {
    let names = format_gpu_list(unexposed);
    match (vendor, had_permission_denied) {
        (Some(LinuxGpuVendor::Nvidia), true) => format!(
            "Host GPU detected ({names}) but permission was denied accessing /dev/nvidia* (EACCES); falling back to CPU. Check device permissions or run Docker with --gpus all to enable GPU acceleration."
        ),
        (Some(LinuxGpuVendor::Nvidia), false) => format!(
            "Host GPU detected ({names}) but not accessible in this container/environment (missing /dev/nvidia*); falling back to CPU. Run Docker with --gpus all to enable GPU acceleration."
        ),
        (Some(LinuxGpuVendor::Amd), true) => format!(
            "Host GPU detected ({names}) but permission was denied accessing /dev/kfd or /dev/dri (EACCES); falling back to CPU. Add your user to the 'render'/'video' groups or run Docker with --device=/dev/kfd --device=/dev/dri."
        ),
        (Some(LinuxGpuVendor::Amd), false) => format!(
            "Host GPU detected ({names}) but not accessible in this container/environment (missing /dev/kfd and /dev/dri); falling back to CPU. Run Docker with --device=/dev/kfd --device=/dev/dri to enable GPU acceleration."
        ),
        (Some(LinuxGpuVendor::Intel), true) => format!(
            "Host GPU detected ({names}) but permission was denied accessing /dev/dri (EACCES); falling back to CPU. Add your user to the 'render'/'video' groups or run Docker with --device=/dev/dri."
        ),
        (Some(LinuxGpuVendor::Intel), false) => format!(
            "Host GPU detected ({names}) but not accessible in this container/environment (missing /dev/dri); falling back to CPU. Run Docker with --device=/dev/dri to enable GPU acceleration."
        ),
        (None, _) => format!(
            "Host GPU detected ({names}) but not accessible in this container/environment; falling back to CPU."
        ),
    }
}

fn detect_gpus(
    cpu_model: &str,
    ram_total_gb: f64,
) -> (Vec<DetectedGpu>, Vec<DetectedGpu>, Option<String>) {
    // 1. Try nvidia-smi first (exact model, VRAM MiB, and power limit W on Linux & Windows).
    if let Some(out) = run_cmd_stdout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,power.limit",
            "--format=csv,noheader,nounits",
        ],
    ) {
        let mut gpus = Vec::new();
        for line in out.lines() {
            let cols: Vec<&str> = line.split(',').map(str::trim).collect();
            if let Some(name) = cols.first().filter(|s| !s.is_empty()) {
                let vram_gb = cols
                    .get(1)
                    .and_then(|s| s.parse::<f64>().ok())
                    .map(|mib| (mib / 1024.0).round())
                    .unwrap_or_else(|| lookup_gpu_specs(name).0);
                let tdp_w = cols
                    .get(2)
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|&w| w > 10.0)
                    .unwrap_or_else(|| lookup_gpu_specs(name).1);
                gpus.push(DetectedGpu {
                    name: (*name).to_owned(),
                    vram_gb,
                    tdp_watts: tdp_w,
                    unified_memory: false,
                    detection_source: "nvidia-smi".to_owned(),
                });
            }
        }
        if !gpus.is_empty() {
            return (gpus, Vec::new(), None);
        }
    }

    // 2. Linux NVIDIA kernel procfs + DRM sysfs with per-device openability checks
    // and unexposed host GPU reporting (deduplicated by PCI slot name).
    #[cfg(target_os = "linux")]
    {
        let mut accessible = Vec::new();
        let mut unexposed = Vec::new();
        let mut seen_slots = BTreeSet::new();
        let mut unexposed_vendor = None::<LinuxGpuVendor>;
        let mut unexposed_eacces = false;

        let nv_dir = Path::new("/proc/driver/nvidia/gpus");
        if let Ok(entries) = fs::read_dir(nv_dir) {
            let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            dirs.sort();
            let ctl_access = check_dev_access(Path::new("/dev/nvidiactl"));

            for (idx, dir) in dirs.into_iter().enumerate() {
                let info_path = dir.join("information");
                let Ok(text) = fs::read_to_string(&info_path) else {
                    continue;
                };
                let mut model_name = None::<String>;
                let mut minor = None::<u32>;
                let mut bus_loc = None::<String>;
                for line in text.lines() {
                    if let Some(rest) = line.strip_prefix("Model:") {
                        let s = rest.trim();
                        if !s.is_empty() {
                            model_name = Some(s.to_owned());
                        }
                    } else if let Some(rest) = line.strip_prefix("Device Minor:") {
                        minor = rest.trim().parse::<u32>().ok();
                    } else if let Some(rest) = line.strip_prefix("Bus Location:") {
                        let s = rest.trim();
                        if !s.is_empty() {
                            bus_loc = Some(s.to_owned());
                        }
                    }
                }
                let Some(name) = model_name else {
                    continue;
                };
                let slot = bus_loc
                    .or_else(|| {
                        dir.file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                    })
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if !slot.is_empty() {
                    seen_slots.insert(slot);
                }

                let dev_minor = minor.unwrap_or(idx as u32);
                let gpu_dev_path = PathBuf::from(format!("/dev/nvidia{dev_minor}"));
                let dev_access = check_dev_access(&gpu_dev_path);
                let (vram_gb, tdp_watts, _, _, _) = lookup_gpu_specs(&name);

                if ctl_access == DevAccess::Accessible && dev_access == DevAccess::Accessible {
                    accessible.push(DetectedGpu {
                        name,
                        vram_gb,
                        tdp_watts,
                        unified_memory: false,
                        detection_source: "/proc/driver/nvidia".to_owned(),
                    });
                } else {
                    if unexposed_vendor.is_none() {
                        unexposed_vendor = Some(LinuxGpuVendor::Nvidia);
                    }
                    if ctl_access == DevAccess::PermissionDenied
                        || dev_access == DevAccess::PermissionDenied
                    {
                        unexposed_eacces = true;
                    }
                    unexposed.push(DetectedGpu {
                        name,
                        vram_gb,
                        tdp_watts,
                        unified_memory: false,
                        detection_source: "/proc/driver/nvidia (unexposed host GPU)".to_owned(),
                    });
                }
            }
        }

        // 3. Linux DRM sysfs scan (AMD ROCm/amdgpu, Intel Arc xe/i915, NVIDIA fallback).
        let drm_dir = Path::new("/sys/class/drm");
        if let Ok(entries) = fs::read_dir(drm_dir) {
            let mut card_entries: Vec<(u32, String, PathBuf)> = Vec::new();
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().into_owned();
                if let Some(rest) = fname.strip_prefix("card") {
                    if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                        let num = rest.parse::<u32>().unwrap_or(u32::MAX);
                        card_entries.push((num, fname, entry.path()));
                    }
                }
            }
            card_entries.sort_by_key(|(num, _, _)| *num);

            for (_, fname, card_path) in card_entries {
                let dev = card_path.join("device");
                let Ok(uevent) = fs::read_to_string(dev.join("uevent")) else {
                    continue;
                };
                let mut pci_id = String::new();
                let mut slot = String::new();
                let mut driver = String::new();
                for line in uevent.lines() {
                    if let Some(v) = line.strip_prefix("PCI_ID=") {
                        pci_id = v.trim().to_ascii_uppercase();
                    } else if let Some(v) = line.strip_prefix("PCI_SLOT_NAME=") {
                        slot = v.trim().to_ascii_lowercase();
                    } else if let Some(v) = line.strip_prefix("DRIVER=") {
                        driver = v.trim().to_ascii_lowercase();
                    }
                }
                if !slot.is_empty() && !seen_slots.insert(slot) {
                    continue;
                }
                if pci_id.is_empty() {
                    continue;
                }
                // Skip virtual / display-only framebuffer drivers.
                if matches!(
                    driver.as_str(),
                    "simpledrm"
                        | "vkms"
                        | "virtio-pci"
                        | "virtio_gpu"
                        | "qxl"
                        | "bochs-drm"
                        | "cirrus"
                        | "mgag200"
                        | "ast"
                        | "hyperv_drm"
                        | "vmwgfx"
                        | "udl"
                        | "evdi"
                ) {
                    continue;
                }

                let sys_vram_gb = fs::read_to_string(dev.join("mem_info_vram_total"))
                    .or_else(|_| fs::read_to_string(dev.join("lmem_total")))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|b| (b as f64 / (1024.0 * 1024.0 * 1024.0)).round());
                let prod_name = fs::read_to_string(dev.join("product_name"))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());

                let vendor = if pci_id.starts_with("10DE:") {
                    LinuxGpuVendor::Nvidia
                } else if pci_id.starts_with("1002:") {
                    LinuxGpuVendor::Amd
                } else if pci_id.starts_with("8086:") {
                    LinuxGpuVendor::Intel
                } else {
                    continue;
                };

                let known_pci = lookup_pci_gpu(&pci_id);

                // For Intel, allow `xe` driver OR `i915` with VRAM >= 4 GB or known Arc PCI ID.
                if vendor == LinuxGpuVendor::Intel {
                    let is_arc_i915 = driver == "i915"
                        && (known_pci.is_some() || sys_vram_gb.unwrap_or(0.0) >= 4.0);
                    if driver != "xe" && !is_arc_i915 {
                        continue;
                    }
                }

                let (name, default_vram, tdp_w) = if let Some(p) = prod_name {
                    let (v, w, _, _, _) = lookup_gpu_specs(&p);
                    (p, v, w)
                } else if let Some((n, v, w)) = known_pci {
                    (n.to_owned(), v, w)
                } else if vendor == LinuxGpuVendor::Nvidia {
                    (format!("NVIDIA GPU ({pci_id})"), 12.0, 250.0)
                } else if vendor == LinuxGpuVendor::Amd {
                    // Skip tiny display-only AMD iGPUs (< 2 GB VRAM) unless Strix Halo.
                    if sys_vram_gb.is_some_and(|v| v < 2.0) {
                        continue;
                    }
                    (format!("AMD Radeon GPU ({pci_id})"), 16.0, 250.0)
                } else {
                    (format!("Intel Arc GPU ({pci_id})"), 12.0, 180.0)
                };

                let name_lower = name.to_ascii_lowercase();
                let is_strix_halo = pci_id == "1002:1586"
                    || name_lower.contains("strix halo")
                    || name_lower.contains("8060s")
                    || name_lower.contains("8050s")
                    || name_lower.contains("ai max");

                let vram_gb = if is_strix_halo {
                    sys_vram_gb
                        .filter(|&v| v >= 8.0)
                        .unwrap_or_else(|| (ram_total_gb * 0.75).round().max(16.0))
                } else {
                    sys_vram_gb.filter(|&v| v > 0.0).unwrap_or(default_vram)
                };

                // Per-card render node check in /sys/class/drm/<card>/device/drm/renderD*
                let render_node = fs::read_dir(dev.join("drm"))
                    .ok()
                    .and_then(|entries| {
                        entries
                            .flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .find(|n| n.starts_with("renderD"))
                    });
                let dri_dev_path = match &render_node {
                    Some(r) => Path::new("/dev/dri").join(r),
                    None => Path::new("/dev/dri").join(&fname),
                };
                let render_access = check_dev_access(&dri_dev_path);

                let (is_accessible, had_eacces) = match vendor {
                    LinuxGpuVendor::Nvidia => {
                        let ctl = check_dev_access(Path::new("/dev/nvidiactl"));
                        let ok =
                            ctl == DevAccess::Accessible || render_access == DevAccess::Accessible;
                        let eacces = ctl == DevAccess::PermissionDenied
                            || render_access == DevAccess::PermissionDenied;
                        (ok, eacces)
                    }
                    LinuxGpuVendor::Amd => {
                        let kfd = check_dev_access(Path::new("/dev/kfd"));
                        let ok =
                            kfd == DevAccess::Accessible || render_access == DevAccess::Accessible;
                        let eacces = kfd == DevAccess::PermissionDenied
                            || render_access == DevAccess::PermissionDenied;
                        (ok, eacces)
                    }
                    LinuxGpuVendor::Intel => (
                        render_access == DevAccess::Accessible,
                        render_access == DevAccess::PermissionDenied,
                    ),
                };

                if is_accessible {
                    accessible.push(DetectedGpu {
                        name,
                        vram_gb,
                        tdp_watts: tdp_w,
                        unified_memory: is_strix_halo,
                        detection_source: "/sys/class/drm".to_owned(),
                    });
                } else {
                    if unexposed_vendor.is_none() {
                        unexposed_vendor = Some(vendor);
                    }
                    if had_eacces {
                        unexposed_eacces = true;
                    }
                    unexposed.push(DetectedGpu {
                        name,
                        vram_gb,
                        tdp_watts: tdp_w,
                        unified_memory: is_strix_halo,
                        detection_source: "/sys/class/drm (unexposed host GPU)".to_owned(),
                    });
                }
            }
        }

        if !accessible.is_empty() {
            return (accessible, unexposed, None);
        }
        if !unexposed.is_empty() {
            let hint = build_unexposed_gpu_hint(&unexposed, unexposed_vendor, unexposed_eacces);
            return (Vec::new(), unexposed, Some(hint));
        }
    }

    // 4. macOS GPU detection via system_profiler SPDisplaysDataType -json.
    #[cfg(target_os = "macos")]
    {
        if let Some(mac_gpus) = detect_macos_gpus(cpu_model, ram_total_gb) {
            if !mac_gpus.is_empty() {
                return (mac_gpus, Vec::new(), None);
            }
        }
    }

    // 5. Windows GPU fallback via PowerShell Win32_VideoController + registry qwMemorySize.
    #[cfg(target_os = "windows")]
    {
        let win_gpus = detect_windows_gpus(ram_total_gb);
        if !win_gpus.is_empty() {
            return (win_gpus, Vec::new(), None);
        }
    }

    // 6. Apple Silicon unified memory fallback (if system_profiler unavailable).
    let lower_cpu = cpu_model.to_ascii_lowercase();
    if lower_cpu.contains("apple m") {
        let usable_vram = apple_unified_vram_gb(ram_total_gb);
        let (_, tdp, _, _, _) = lookup_gpu_specs(cpu_model);
        return (
            vec![DetectedGpu {
                name: format!("{} Integrated Metal GPU", cpu_model.trim()),
                vram_gb: usable_vram,
                tdp_watts: tdp,
                unified_memory: true,
                detection_source: "Apple Silicon unified memory".to_owned(),
            }],
            Vec::new(),
            None,
        );
    }

    (Vec::new(), Vec::new(), None)
}

#[cfg(target_os = "macos")]
fn detect_macos_gpus(cpu_model: &str, ram_total_gb: f64) -> Option<Vec<DetectedGpu>> {
    let raw = run_cmd_stdout("system_profiler", &["SPDisplaysDataType", "-json"])?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let displays = val["SPDisplaysDataType"].as_array()?;
    let mut gpus = Vec::new();

    for item in displays {
        let Some(model) = item["sppci_model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let lower = model.to_ascii_lowercase();
        if lower.contains("apple") || cpu_model.to_ascii_lowercase().contains("apple m") {
            let gpu_label = if lower.contains("apple m") {
                format!("{model} Metal GPU")
            } else {
                format!("{} Integrated Metal GPU", cpu_model.trim())
            };
            let (_, tdp, _, _, _) = lookup_gpu_specs(&gpu_label);
            gpus.push(DetectedGpu {
                name: gpu_label,
                vram_gb: apple_unified_vram_gb(ram_total_gb),
                tdp_watts: tdp,
                unified_memory: true,
                detection_source: "system_profiler".to_owned(),
            });
        } else {
            let parsed_vram = item["spdisplays_vram"]
                .as_str()
                .or_else(|| item["_spdisplays_vram"].as_str())
                .or_else(|| item["spdisplays_vram_shared"].as_str())
                .and_then(parse_human_vram_gb);
            let (spec_vram, spec_tdp, _, _, _) = lookup_gpu_specs(model);
            let vram = parsed_vram.unwrap_or(spec_vram);
            if vram < 3.5 {
                continue;
            }
            gpus.push(DetectedGpu {
                name: model.to_owned(),
                vram_gb: vram,
                tdp_watts: spec_tdp,
                unified_memory: false,
                detection_source: "system_profiler".to_owned(),
            });
        }
    }
    Some(gpus)
}

#[cfg(target_os = "macos")]
fn parse_human_vram_gb(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    let num = parts.first()?.parse::<f64>().ok()?;
    let unit = parts.get(1).copied().unwrap_or("GB").to_ascii_uppercase();
    if unit.starts_with("MB") {
        Some((num / 1024.0 * 10.0).round() / 10.0)
    } else if unit.starts_with("GB") {
        Some(num)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn run_powershell_json(script: &str) -> Option<serde_json::Value> {
    let out = run_cmd_stdout(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", script],
    )?;
    if out.is_empty() {
        return None;
    }
    serde_json::from_str(&out).ok()
}

#[cfg(target_os = "windows")]
fn detect_windows_cpu() -> Option<(String, usize, usize)> {
    let val = run_powershell_json(
        "Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors | ConvertTo-Json -Compress",
    )?;
    let items: Vec<&serde_json::Value> = if let Some(arr) = val.as_array() {
        arr.iter().collect()
    } else {
        vec![&val]
    };
    let name = items
        .first()
        .and_then(|v| v["Name"].as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    let phys: usize = items
        .iter()
        .filter_map(|v| v["NumberOfCores"].as_u64())
        .map(|n| n as usize)
        .sum();
    let log: usize = items
        .iter()
        .filter_map(|v| v["NumberOfLogicalProcessors"].as_u64())
        .map(|n| n as usize)
        .sum();
    if name.is_empty() && phys == 0 {
        None
    } else {
        Some((name, phys, log))
    }
}

#[cfg(target_os = "windows")]
fn detect_windows_ram_gb() -> Option<(f64, f64)> {
    let val = run_powershell_json(
        "Get-CimInstance Win32_OperatingSystem | Select-Object TotalVisibleMemorySize,FreePhysicalMemory | ConvertTo-Json -Compress",
    )?;
    let total_kb = val["TotalVisibleMemorySize"].as_u64()?;
    let free_kb = val["FreePhysicalMemory"].as_u64().unwrap_or(total_kb / 2);
    if total_kb == 0 {
        return None;
    }
    Some((
        total_kb as f64 / (1024.0 * 1024.0),
        free_kb as f64 / (1024.0 * 1024.0),
    ))
}

#[cfg(target_os = "windows")]
fn detect_windows_gpus(ram_total_gb: f64) -> Vec<DetectedGpu> {
    const SCRIPT: &str = r#"
$reg = @{};
Get-ItemProperty 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.DriverDesc -and $_.'HardwareInformation.qwMemorySize') {
        $reg[$_.DriverDesc] = [uint64]$_.'HardwareInformation.qwMemorySize'
    }
};
Get-CimInstance Win32_VideoController | ForEach-Object {
    [PSCustomObject]@{
        Name = $_.Name
        AdapterRAM = [uint64]($_.AdapterRAM)
        QwMem = if ($reg.ContainsKey($_.Name)) { $reg[$_.Name] } else { [uint64]0 }
    }
} | ConvertTo-Json -Compress
"#;
    let Some(val) = run_powershell_json(SCRIPT) else {
        return Vec::new();
    };
    let items: Vec<&serde_json::Value> = if let Some(arr) = val.as_array() {
        arr.iter().collect()
    } else {
        vec![&val]
    };
    let mut gpus = Vec::new();
    for item in items {
        let Some(name) = item["Name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.contains("microsoft basic")
            || lower.contains("virtual")
            || lower.contains("remote")
            || lower.contains("parsec")
            || lower.contains("citrix")
        {
            continue;
        }
        let is_strix_halo = lower.contains("8060s")
            || lower.contains("8050s")
            || lower.contains("strix halo")
            || lower.contains("ai max");
        let qw_gb = item["QwMem"]
            .as_u64()
            .filter(|&b| b >= 1_073_741_824)
            .map(|b| (b as f64 / 1_073_741_824.0).round());
        let adapter_gb = item["AdapterRAM"]
            .as_u64()
            .filter(|&b| b >= 1_073_741_824 && b < 4_290_000_000)
            .map(|b| (b as f64 / 1_073_741_824.0).round());

        let spec = lookup_gpu_specs_opt(name);
        let vram_gb = if is_strix_halo {
            qw_gb
                .filter(|&v| v >= 8.0)
                .unwrap_or_else(|| (ram_total_gb * 0.75).round().max(16.0))
        } else {
            qw_gb
                .or_else(|| spec.map(|s| s.0))
                .or(adapter_gb)
                .unwrap_or(0.0)
        };
        if vram_gb < 4.0 && spec.is_none() {
            continue;
        }
        let tdp_watts = spec.map(|s| s.1).unwrap_or(200.0);
        gpus.push(DetectedGpu {
            name: name.to_owned(),
            vram_gb,
            tdp_watts,
            unified_memory: is_strix_halo,
            detection_source: "Win32_VideoController".to_owned(),
        });
    }
    gpus
}

/// DNF table matching: any group matches; all tokens within a group must be present.
/// Returns `Some((vram_gb, tdp_watts, est_8b_decode_tok_s, est_rig_usd, vram_bandwidth_gb_s))`.
fn lookup_gpu_specs_opt(name: &str) -> Option<(f64, f64, f64, f64, f64)> {
    let l = name.to_ascii_lowercase();
    #[allow(clippy::type_complexity)]
    const TABLE: &[(&[&[&str]], f64, f64, f64, f64, f64)] = &[
        // ---- NVIDIA Laptop GPUs (MUST precede desktop entries) ----
        (
            &[
                &["5090", "laptop"],
                &["5090", "mobile"],
                &["5090", "max-q"],
            ],
            24.0,
            175.0,
            118.0,
            3800.0,
            896.0,
        ),
        (
            &[
                &["5080", "laptop"],
                &["5080", "mobile"],
                &["5080", "max-q"],
            ],
            16.0,
            175.0,
            108.0,
            3000.0,
            896.0,
        ),
        (
            &[
                &["4090", "laptop"],
                &["4090", "mobile"],
                &["4090", "max-q"],
            ],
            16.0,
            175.0,
            82.0,
            3200.0,
            576.0,
        ),
        (
            &[
                &["4080", "laptop"],
                &["4080", "mobile"],
                &["4080", "max-q"],
            ],
            12.0,
            175.0,
            64.0,
            2400.0,
            432.0,
        ),
        (
            &[
                &["4070", "laptop"],
                &["4070", "mobile"],
                &["4070", "max-q"],
                &["4060", "laptop"],
                &["4060", "mobile"],
                &["4060", "max-q"],
            ],
            8.0,
            115.0,
            39.0,
            1500.0,
            256.0,
        ),
        (
            &[
                &["3080", "laptop"],
                &["3080", "mobile"],
                &["3080", "max-q"],
            ],
            16.0,
            150.0,
            60.0,
            1800.0,
            448.0,
        ),
        (
            &[
                &["3070", "laptop"],
                &["3070", "mobile"],
                &["3070", "max-q"],
            ],
            8.0,
            140.0,
            58.0,
            1500.0,
            448.0,
        ),
        (
            &[
                &["3060", "laptop"],
                &["3060", "mobile"],
                &["3060", "max-q"],
                &["4050", "laptop"],
                &["3050", "laptop"],
            ],
            6.0,
            115.0,
            44.0,
            1100.0,
            336.0,
        ),
        // ---- NVIDIA Datacenter & Workstation ----
        (&[&["b200"]], 192.0, 1000.0, 250.0, 35000.0, 8000.0),
        (&[&["h200"]], 141.0, 700.0, 200.0, 32000.0, 4800.0),
        (&[&["h100"]], 80.0, 700.0, 172.0, 28000.0, 3350.0),
        (&[&["a100", "80"]], 80.0, 400.0, 140.0, 14000.0, 2039.0),
        (&[&["a100"]], 40.0, 400.0, 118.0, 9000.0, 1555.0),
        (
            &[&["rtx 6000 ada"], &["6000 ada"]],
            48.0,
            300.0,
            126.0,
            6800.0,
            960.0,
        ),
        (&[&["l40s"]], 48.0, 350.0, 120.0, 8500.0, 864.0),
        (&[&["l40"]], 48.0, 300.0, 115.0, 7800.0, 864.0),
        (&[&["a6000"]], 48.0, 300.0, 105.0, 4500.0, 768.0),
        (&[&["a40"]], 48.0, 300.0, 96.0, 4800.0, 696.0),
        (
            &[&["a10g"], &["nvidia a10"], &["tesla a10"], &["a10"]],
            24.0,
            150.0,
            84.0,
            2500.0,
            600.0,
        ),
        (&[&["nvidia l4"], &["tesla l4"], &["l4"]], 24.0, 72.0, 46.0, 2200.0, 300.0),
        (&[&["tesla t4"], &["nvidia t4"], &["t4"]], 16.0, 70.0, 39.0, 900.0, 300.0),
        // ---- NVIDIA Consumer Desktop ----
        (&[&["5090"]], 32.0, 575.0, 215.0, 2900.0, 1792.0),
        (&[&["5080"]], 16.0, 360.0, 130.0, 1400.0, 960.0),
        (&[&["5070 ti"]], 16.0, 300.0, 122.0, 1000.0, 896.0),
        (&[&["5070"]], 12.0, 250.0, 96.0, 750.0, 672.0),
        (&[&["5060 ti"]], 16.0, 180.0, 66.0, 550.0, 448.0),
        (&[&["5060"]], 8.0, 145.0, 64.0, 400.0, 448.0),
        (&[&["4090"]], 24.0, 450.0, 132.0, 2200.0, 1008.0),
        (&[&["4080 super"]], 16.0, 320.0, 105.0, 1300.0, 736.0),
        (&[&["4080"]], 16.0, 320.0, 102.0, 1400.0, 717.0),
        (&[&["4070 ti super"]], 16.0, 285.0, 96.0, 1050.0, 672.0),
        (&[&["4070 ti"]], 12.0, 285.0, 82.0, 900.0, 504.0),
        (&[&["4070 super"]], 12.0, 220.0, 76.0, 800.0, 504.0),
        (&[&["4070"]], 12.0, 200.0, 72.0, 700.0, 504.0),
        (&[&["4060 ti"]], 16.0, 165.0, 46.0, 550.0, 288.0),
        (&[&["4060"]], 8.0, 115.0, 43.0, 400.0, 272.0),
        (&[&["3090 ti"]], 24.0, 450.0, 124.0, 1500.0, 1008.0),
        (&[&["3090"]], 24.0, 350.0, 115.0, 1100.0, 936.0),
        (&[&["3080 ti"]], 12.0, 350.0, 112.0, 950.0, 912.0),
        (&[&["3080"]], 10.0, 320.0, 102.0, 750.0, 760.0),
        (&[&["3070 ti"]], 8.0, 290.0, 84.0, 600.0, 608.0),
        (&[&["3070"]], 8.0, 220.0, 66.0, 500.0, 448.0),
        (&[&["3060 ti"]], 8.0, 200.0, 63.0, 450.0, 448.0),
        (&[&["3060"]], 12.0, 170.0, 54.0, 400.0, 360.0),
        (&[&["3050"], &["gtx 1660"]], 8.0, 130.0, 32.0, 300.0, 224.0),
        (&[&["2080 ti"]], 11.0, 250.0, 75.0, 500.0, 616.0),
        (&[&["2080"]], 8.0, 225.0, 60.0, 400.0, 496.0),
        (&[&["2070"]], 8.0, 185.0, 55.0, 350.0, 448.0),
        (&[&["2060"]], 6.0, 160.0, 48.0, 280.0, 336.0),
        // ---- AMD Radeon / Instinct / Strix Halo ----
        (&[&["mi300x"]], 192.0, 750.0, 195.0, 18000.0, 5300.0),
        (&[&["7900 xtx"]], 24.0, 355.0, 122.0, 1100.0, 960.0),
        (&[&["7900 xt"]], 20.0, 315.0, 102.0, 900.0, 800.0),
        (&[&["9070 xt"]], 16.0, 304.0, 84.0, 800.0, 640.0),
        (&[&["9070"]], 16.0, 220.0, 80.0, 700.0, 640.0),
        (&[&["7900 gre"]], 16.0, 260.0, 78.0, 700.0, 576.0),
        (&[&["7800 xt"]], 16.0, 263.0, 80.0, 650.0, 624.0),
        (&[&["7700 xt"]], 12.0, 245.0, 58.0, 550.0, 432.0),
        (&[&["7600 xt"]], 16.0, 190.0, 38.0, 420.0, 288.0),
        (&[&["7600"]], 8.0, 165.0, 38.0, 350.0, 288.0),
        (
            &[&["6950 xt"], &["6900 xt"], &["6800 xt"], &["rx 6800"]],
            16.0,
            300.0,
            78.0,
            600.0,
            512.0,
        ),
        (
            &[&["6750 xt"], &["6700 xt"], &["rx 6700"]],
            12.0,
            230.0,
            56.0,
            420.0,
            384.0,
        ),
        (
            &[&["6650 xt"], &["6600 xt"], &["rx 6600"]],
            8.0,
            160.0,
            34.0,
            300.0,
            256.0,
        ),
        (
            &[
                &["strix halo"],
                &["8060s"],
                &["8050s"],
                &["ai max+ 395"],
                &["ai max 395"],
                &["ai max+ 390"],
                &["ai max 390"],
            ],
            64.0,
            120.0,
            42.0,
            2200.0,
            256.0,
        ),
        // ---- Intel Arc Discrete ----
        (&[&["b580"]], 12.0, 190.0, 44.0, 350.0, 456.0),
        (&[&["b570"]], 10.0, 150.0, 36.0, 300.0, 380.0),
        (&[&["a770"]], 16.0, 225.0, 36.0, 400.0, 560.0),
        (&[&["a750"]], 8.0, 225.0, 35.0, 320.0, 512.0),
        // ---- Apple Silicon ----
        (&[&["m3 ultra"]], 96.0, 140.0, 112.0, 5000.0, 800.0),
        (
            &[&["m2 ultra"], &["m1 ultra"], &["apple m", "ultra"]],
            96.0,
            135.0,
            98.0,
            4500.0,
            800.0,
        ),
        (&[&["m4 max"]], 48.0, 85.0, 82.0, 3800.0, 546.0),
        (
            &[&["m3 max"], &["m2 max"], &["m1 max"], &["apple m", "max"]],
            48.0,
            85.0,
            64.0,
            3400.0,
            400.0,
        ),
        (&[&["m4 pro"]], 24.0, 55.0, 42.0, 2400.0, 273.0),
        (&[&["m2 pro"], &["m1 pro"]], 24.0, 55.0, 32.0, 2000.0, 200.0),
        (
            &[&["m3 pro"], &["apple m", "pro"]],
            18.0,
            50.0,
            24.0,
            2100.0,
            150.0,
        ),
        (&[&["apple m4"], &["m4"]], 16.0, 32.0, 19.5, 1500.0, 120.0),
        (
            &[&["apple m3"], &["apple m2"]],
            16.0,
            30.0,
            16.5,
            1300.0,
            100.0,
        ),
        (&[&["apple m1"], &["apple m"]], 16.0, 28.0, 11.5, 1100.0, 68.0),
    ];

    for &(groups, vram, tdp, tok_s, rig_usd, bw) in TABLE {
        if groups
            .iter()
            .any(|group| !group.is_empty() && group.iter().all(|tok| l.contains(tok)))
        {
            return Some((vram, tdp, tok_s, rig_usd, bw));
        }
    }
    None
}

/// Returns `(vram_gb, tdp_watts, est_8b_decode_tok_s, est_rig_usd, vram_bandwidth_gb_s)` for common GPUs.
fn lookup_gpu_specs(name: &str) -> (f64, f64, f64, f64, f64) {
    lookup_gpu_specs_opt(name).unwrap_or((12.0, 220.0, 45.0, 1400.0, 400.0))
}

fn estimate_total_gpu_bandwidth_gb_s(gpus: &[DetectedGpu]) -> f64 {
    if gpus.is_empty() {
        return 0.0;
    }
    let mut total = 0.0;
    for (i, g) in gpus.iter().enumerate() {
        let (_, _, _, _, bw) = lookup_gpu_specs(&g.name);
        total += if i == 0 { bw } else { bw * 0.85 };
    }
    total
}

fn estimate_cpu_bandwidth_gb_s(cpu_model: &str, physical_cores: usize, ram_total_gb: f64) -> f64 {
    let l = cpu_model.to_ascii_lowercase();
    if l.contains("epyc") {
        if l.contains(" 9") || l.contains("9654") || l.contains("9554") || l.contains("9354") {
            360.0
        } else {
            180.0
        }
    } else if l.contains("threadripper") {
        if (l.contains("79") || l.contains("99")) && l.contains("wx") {
            280.0
        } else if l.contains("79") || l.contains("99") {
            160.0
        } else if (l.contains("39") || l.contains("59")) && l.contains("wx") {
            140.0
        } else {
            68.0
        }
    } else if l.contains("xeon") {
        if physical_cores >= 24 {
            150.0
        } else {
            110.0
        }
    } else if l.contains("apple m") {
        if l.contains("ultra") {
            800.0
        } else if l.contains("m4 max") {
            546.0
        } else if l.contains("max") {
            400.0
        } else if l.contains("m4 pro") {
            273.0
        } else if l.contains("m3 pro") {
            150.0
        } else if l.contains("pro") {
            200.0
        } else if l.contains("m4") {
            120.0
        } else if l.contains("m2") || l.contains("m3") {
            100.0
        } else {
            68.0
        }
    } else if l.contains("snapdragon") || l.contains("oryon") || l.contains("x1e") || l.contains("x1p") {
        135.0
    } else if l.contains("neoverse") || l.contains("graviton") || l.contains("ampere") || l.contains("altra") {
        220.0
    } else if l.contains("ryzen 9") || l.contains("i9") || l.contains("ultra 9") {
        75.0
    } else if physical_cores >= 8 || ram_total_gb >= 32.0 {
        50.0
    } else {
        38.0
    }
}

#[cfg(target_os = "linux")]
fn lookup_pci_gpu(pci_id: &str) -> Option<(&'static str, f64, f64)> {
    match pci_id {
        // NVIDIA RTX 50 series
        "10DE:2B85" => Some(("NVIDIA GeForce RTX 5090", 32.0, 575.0)),
        "10DE:2C02" => Some(("NVIDIA GeForce RTX 5080", 16.0, 360.0)),
        "10DE:2C05" => Some(("NVIDIA GeForce RTX 5070 Ti", 16.0, 300.0)),
        "10DE:2F04" => Some(("NVIDIA GeForce RTX 5070", 12.0, 250.0)),
        // NVIDIA RTX 40 series Desktop & Laptop
        "10DE:2684" => Some(("NVIDIA GeForce RTX 4090", 24.0, 450.0)),
        "10DE:2704" => Some(("NVIDIA GeForce RTX 4080", 16.0, 320.0)),
        "10DE:2702" => Some(("NVIDIA GeForce RTX 4080 Super", 16.0, 320.0)),
        "10DE:2705" => Some(("NVIDIA GeForce RTX 4070 Ti Super", 16.0, 285.0)),
        "10DE:2782" => Some(("NVIDIA GeForce RTX 4070 Ti", 12.0, 285.0)),
        "10DE:2783" => Some(("NVIDIA GeForce RTX 4070 Super", 12.0, 220.0)),
        "10DE:2786" => Some(("NVIDIA GeForce RTX 4070", 12.0, 200.0)),
        "10DE:2803" | "10DE:2805" => Some(("NVIDIA GeForce RTX 4060 Ti", 8.0, 165.0)),
        "10DE:2882" => Some(("NVIDIA GeForce RTX 4060", 8.0, 115.0)),
        "10DE:2757" => Some(("NVIDIA GeForce RTX 4090 Laptop GPU", 16.0, 175.0)),
        "10DE:27E0" => Some(("NVIDIA GeForce RTX 4080 Laptop GPU", 12.0, 175.0)),
        "10DE:2860" => Some(("NVIDIA GeForce RTX 4070 Laptop GPU", 8.0, 115.0)),
        "10DE:28E0" => Some(("NVIDIA GeForce RTX 4060 Laptop GPU", 8.0, 115.0)),
        // NVIDIA RTX 30 series
        "10DE:2203" => Some(("NVIDIA GeForce RTX 3090 Ti", 24.0, 450.0)),
        "10DE:2204" => Some(("NVIDIA GeForce RTX 3090", 24.0, 350.0)),
        "10DE:2208" => Some(("NVIDIA GeForce RTX 3080 Ti", 12.0, 350.0)),
        "10DE:2206" | "10DE:2216" => Some(("NVIDIA GeForce RTX 3080", 10.0, 320.0)),
        "10DE:2482" => Some(("NVIDIA GeForce RTX 3070 Ti", 8.0, 290.0)),
        "10DE:2484" | "10DE:2488" => Some(("NVIDIA GeForce RTX 3070", 8.0, 220.0)),
        "10DE:2486" | "10DE:2489" => Some(("NVIDIA GeForce RTX 3060 Ti", 8.0, 200.0)),
        "10DE:2503" | "10DE:2504" => Some(("NVIDIA GeForce RTX 3060", 12.0, 170.0)),
        // NVIDIA Datacenter & Workstation
        "10DE:2901" | "10DE:2941" => Some(("NVIDIA B200", 192.0, 1000.0)),
        "10DE:2335" => Some(("NVIDIA H200", 141.0, 700.0)),
        "10DE:2330" | "10DE:2331" | "10DE:2324" => Some(("NVIDIA H100 80GB", 80.0, 700.0)),
        "10DE:20B2" | "10DE:20B5" => Some(("NVIDIA A100 80GB", 80.0, 400.0)),
        "10DE:20B0" | "10DE:20F1" => Some(("NVIDIA A100 40GB", 40.0, 400.0)),
        "10DE:26B1" => Some(("NVIDIA RTX 6000 Ada", 48.0, 300.0)),
        "10DE:26B9" => Some(("NVIDIA L40S 48GB", 48.0, 350.0)),
        "10DE:26B5" => Some(("NVIDIA L40 48GB", 48.0, 300.0)),
        "10DE:2230" => Some(("NVIDIA RTX A6000", 48.0, 300.0)),
        "10DE:2235" => Some(("NVIDIA A40", 48.0, 300.0)),
        "10DE:2236" | "10DE:2237" => Some(("NVIDIA A10", 24.0, 150.0)),
        "10DE:27B8" => Some(("NVIDIA L4", 24.0, 72.0)),
        "10DE:1EB8" => Some(("NVIDIA Tesla T4", 16.0, 70.0)),
        // AMD Radeon / Instinct / Strix Halo
        "1002:74A1" => Some(("AMD Instinct MI300X", 192.0, 750.0)),
        "1002:744C" => Some(("AMD Radeon RX 7900 XTX", 24.0, 355.0)),
        "1002:7550" => Some(("AMD Radeon RX 9070 XT", 16.0, 304.0)),
        "1002:747E" => Some(("AMD Radeon RX 7800 XT", 16.0, 263.0)),
        "1002:7480" => Some(("AMD Radeon RX 7600", 8.0, 165.0)),
        "1002:73BF" => Some(("AMD Radeon RX 6900 XT", 16.0, 300.0)),
        "1002:73DF" => Some(("AMD Radeon RX 6700 XT", 12.0, 230.0)),
        "1002:1586" => Some(("AMD Radeon 8060S Strix Halo", 64.0, 120.0)),
        // Intel Arc
        "8086:E20B" => Some(("Intel Arc B580", 12.0, 190.0)),
        "8086:E20C" => Some(("Intel Arc B570", 10.0, 150.0)),
        "8086:56A0" => Some(("Intel Arc A770", 16.0, 225.0)),
        "8086:56A1" => Some(("Intel Arc A750", 8.0, 225.0)),
        _ => None,
    }
}

fn synthesize_llm_capability(
    gpus: &[DetectedGpu],
    total_vram_gb: f64,
    ram_total_gb: f64,
    physical_cores: usize,
) -> (f64, f64, String, String) {
    if gpus.is_empty() {
        let tok_s = ((physical_cores as f64) * 1.0).clamp(5.0, 24.0).round();
        let tier = "CPU-Only Inference".to_owned();
        let note = if ram_total_gb >= 64.0 {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 4B–30B-A3B MoE Q4 in RAM (~{tok_s:.0} out/s via llama.cpp)")
        } else if ram_total_gb >= 24.0 {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 3B–14B dense or 30B-A3B MoE Q4 in RAM (~{tok_s:.0} out/s via llama.cpp)")
        } else {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 1.5B–8B Q4 models (~{tok_s:.0} out/s)")
        };
        return (tok_s, 1200.0, tier, note);
    }

    let (_, _, base_tok, _, _) = lookup_gpu_specs(&gpus[0].name);
    let extra = gpus.len().saturating_sub(1) as f64;
    let total_tok_s = base_tok * 0.95_f64.powf(extra);
    let mut total_rig_usd = 0.0_f64;
    for (i, g) in gpus.iter().enumerate() {
        let (_, _, _, base_usd, _) = lookup_gpu_specs(&g.name);
        total_rig_usd += if i == 0 { base_usd } else { base_usd * 0.72 };
    }

    let (tier, note) = if total_vram_gb >= 80.0 {
        (
            "Datacenter / Heavy Local".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 70B Q4/Q8 or 30B-A3B MoE 100% in GPU memory (~{total_tok_s:.0} out/s on 8B)"
            ),
        )
    } else if total_vram_gb >= 44.0 {
        (
            "Workstation Pro Local".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 70B Q4 or 32B Q8 fully in GPU memory (~{total_tok_s:.0} out/s on 8B)"
            ),
        )
    } else if total_vram_gb >= 22.0 {
        (
            "Enthusiast 24GB+ GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 14B–30B MoE Q4 100% in VRAM (~{total_tok_s:.0} out/s on 8B)"
            ),
        )
    } else if total_vram_gb >= 14.0 {
        (
            "Mid-High 16GB GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 8B–20B MoE Q4 fully in VRAM (~{total_tok_s:.0} out/s on 8B)"
            ),
        )
    } else {
        (
            "Entry Local GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 3B–9B Q4 models in VRAM (~{total_tok_s:.0} out/s on 8B)"
            ),
        )
    };

    (total_tok_s.round(), total_rig_usd.round(), tier, note)
}

fn estimate_cpu_watts(cpu_model: &str, logical_cores: usize) -> f64 {
    let l = cpu_model.to_ascii_lowercase();
    if l.contains("threadripper") || l.contains("epyc") || l.contains("xeon") {
        180.0
    } else if l.contains("ryzen 9") || l.contains("i9") || l.contains("ultra 9") {
        125.0
    } else if l.contains("apple m") {
        35.0
    } else {
        ((logical_cores as f64) * 5.0).clamp(35.0, 140.0)
    }
}

fn short_gpu_name(s: &str) -> String {
    s.replace("NVIDIA GeForce ", "")
        .replace("NVIDIA ", "")
        .replace("AMD Radeon ", "RX ")
        .trim()
        .to_owned()
}

fn short_cpu_name(s: &str) -> String {
    s.replace(" Processor", "")
        .replace(" 16-Core", "")
        .replace(" 32-Core", "")
        .trim()
        .to_owned()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn parse_first_u64(s: &str) -> u64 {
    s.split_whitespace()
        .find_map(|w| w.parse::<u64>().ok())
        .unwrap_or(0)
}

fn run_cmd_stdout(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
