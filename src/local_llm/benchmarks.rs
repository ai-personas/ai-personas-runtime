//! Internet-sourced community `llama.cpp` (`llama-bench`) benchmark database and
//! cross-hardware / cross-model tokens-per-second (tok/s) inference engine.
//!
//! Open-source users on any GPU, Apple Silicon, or CPU machine get accurate tok/s
//! predictions *before* downloading any model — inferred from published community
//! `llama-bench` measurements across 60+ hardware classes rather than requiring
//! local benchmarking of every candidate model.
//!
//! Users and contributors can also extend or override hardware entries via
//! `~/.local/state/ai-personas/local-llm/community-benchmarks.json`.
use super::hardware::LocalHardwareProfile;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkAnchor {
    /// Reference model class label (e.g. "4B Q4_K_M", "8B Q4_K_M", "30B-A3B MoE Q4_K_M").
    pub model_class: String,
    /// Active weight bytes streamed per generated token, in GiB.
    pub active_size_gb: f64,
    /// Active parameter count in billions (for prompt-processing compute scaling).
    pub active_params_b: f64,
    /// Whether this anchor is a Mixture-of-Experts model.
    pub is_moe: bool,
    /// Community-measured single-stream generation speed (`tg128`, tokens/sec).
    pub decode_tok_s: f64,
    /// Community-measured prompt processing speed (`pp512`, tokens/sec).
    pub prefill_tok_s: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HardwareBenchmarkProfile {
    pub id: String,
    pub label: String,
    pub kind: String, // "gpu", "apple_metal", "cpu"
    /// Substrings matched (all must match within a pattern group; any group matches).
    pub match_patterns: Vec<Vec<String>>,
    /// Reference memory bandwidth (GB/s) used when scaling closely related variants.
    pub ref_bandwidth_gb_s: f64,
    /// Reference physical cores (for CPU core-count prefill scaling).
    pub ref_cores: usize,
    /// Source attribution for published community results.
    pub source: String,
    pub anchors: Vec<BenchmarkAnchor>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommunityTpsInference {
    pub decode_tok_s: f64,
    pub prefill_tok_s: f64,
    pub matched_profile: String,
    pub source: String,
    pub confidence: String,
}

struct MergedBenchmarksCache {
    checked_at: Instant,
    custom_path: Option<PathBuf>,
    custom_sig: Option<(Option<SystemTime>, u64)>,
    profiles: Arc<Vec<HardwareBenchmarkProfile>>,
}

static BUILTIN_PROFILES: OnceLock<Vec<HardwareBenchmarkProfile>> = OnceLock::new();
static MERGED_PROFILES_CACHE: OnceLock<Mutex<Option<MergedBenchmarksCache>>> = OnceLock::new();

fn anchor(
    model_class: &str,
    active_size_gb: f64,
    active_params_b: f64,
    is_moe: bool,
    decode_tok_s: f64,
    prefill_tok_s: f64,
) -> BenchmarkAnchor {
    BenchmarkAnchor {
        model_class: model_class.into(),
        active_size_gb,
        active_params_b,
        is_moe,
        decode_tok_s,
        prefill_tok_s,
    }
}

#[allow(clippy::too_many_arguments)]
fn profile(
    id: &str,
    label: &str,
    kind: &str,
    patterns: &[&[&str]],
    ref_bandwidth_gb_s: f64,
    ref_cores: usize,
    source: &str,
    anchors: Vec<BenchmarkAnchor>,
) -> HardwareBenchmarkProfile {
    HardwareBenchmarkProfile {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        match_patterns: patterns
            .iter()
            .map(|group| group.iter().map(|s| (*s).to_owned()).collect())
            .collect(),
        ref_bandwidth_gb_s,
        ref_cores,
        source: source.into(),
        anchors,
    }
}

/// Optional user/community JSON override path:
/// `~/.local/state/ai-personas/local-llm/community-benchmarks.json`
pub fn custom_benchmarks_path() -> Option<PathBuf> {
    super::state_dir().map(|d| d.join("community-benchmarks.json"))
}

/// Cached reference to the built-in community benchmark table (initialized once per process).
pub fn builtin_community_benchmarks_ref() -> &'static [HardwareBenchmarkProfile] {
    BUILTIN_PROFILES.get_or_init(build_builtin_community_benchmarks)
}

/// Cached merged built-in + optional user-supplied `community-benchmarks.json` overrides.
/// Avoids repeated disk reads across rapid ranking/UI frames while refreshing automatically
/// if the custom override file changes.
pub fn cached_community_benchmarks() -> Arc<Vec<HardwareBenchmarkProfile>> {
    const STAT_TTL: Duration = Duration::from_secs(5);
    let cache_mutex = MERGED_PROFILES_CACHE.get_or_init(|| Mutex::new(None));
    let path = custom_benchmarks_path();
    let now = Instant::now();

    let cached_snapshot = {
        let guard = cache_mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.as_ref() {
            if entry.custom_path == path {
                if now.duration_since(entry.checked_at) < STAT_TTL {
                    return Arc::clone(&entry.profiles);
                }
                Some((entry.custom_sig, Arc::clone(&entry.profiles)))
            } else {
                None
            }
        } else {
            None
        }
    };

    let checked_at = Instant::now();
    let sig = path.as_ref().and_then(|p| {
        fs::metadata(p)
            .ok()
            .map(|m| (m.modified().ok(), m.len()))
    });

    if let Some((cached_sig, cached_profiles)) = cached_snapshot {
        if cached_sig == sig {
            let mut guard = cache_mutex
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = guard.as_mut() {
                if entry.custom_path == path && entry.custom_sig == sig {
                    entry.checked_at = checked_at;
                    return Arc::clone(&entry.profiles);
                }
            }
            return cached_profiles;
        }
    }

    let mut profiles = builtin_community_benchmarks_ref().to_vec();
    if let (Some(p), Some(_)) = (&path, &sig) {
        if let Ok(bytes) = fs::read(p) {
            if let Ok(custom) = serde_json::from_slice::<Vec<HardwareBenchmarkProfile>>(&bytes) {
                for item in custom {
                    if let Some(slot) = profiles.iter_mut().find(|x| x.id == item.id) {
                        *slot = item;
                    } else {
                        profiles.push(item);
                    }
                }
            }
        }
    }

    let arc = Arc::new(profiles);
    let mut guard = cache_mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(MergedBenchmarksCache {
        checked_at,
        custom_path: path,
        custom_sig: sig,
        profiles: Arc::clone(&arc),
    });
    arc
}

/// Load built-in internet-sourced community `llama.cpp` benchmarks merged with
/// any optional user-supplied `community-benchmarks.json` overrides.
pub fn load_community_benchmarks() -> Vec<HardwareBenchmarkProfile> {
    (*cached_community_benchmarks()).clone()
}

/// Built-in dataset of community-published `llama.cpp` (`llama-bench` `tg128` / `pp512`, `Q4_K_M`)
/// measurements compiled from `ggml-org/llama.cpp` discussions, public GPU/Apple Silicon/CPU
/// benchmark repositories, and published single-stream Q4_K_M evaluations.
pub fn builtin_community_benchmarks() -> Vec<HardwareBenchmarkProfile> {
    builtin_community_benchmarks_ref().to_vec()
}

fn build_builtin_community_benchmarks() -> Vec<HardwareBenchmarkProfile> {
    const SRC_CUDA: &str = "Community llama.cpp CUDA benchmarks (llama-bench Q4_K_M)";
    const SRC_AMD: &str = "Community llama.cpp ROCm/Vulkan benchmarks (llama-bench Q4_K_M)";
    const SRC_INTEL: &str = "Community llama.cpp Vulkan/SYCL benchmarks (llama-bench Q4_K_M)";
    const SRC_APPLE: &str = "Community llama.cpp Apple Metal benchmarks (ggml-org discussions)";
    const SRC_TPU: &str = "Google Cloud TPU vLLM / XLA serving benchmarks (Q4/INT8 equivalent)";
    const SRC_CPU: &str = "Community llama.cpp CPU benchmarks (llama-bench Q4_K_M)";

    vec![
        // ==================== NVIDIA LAPTOP GPUs (MUST PRECEDE DESKTOP) ====================
        profile(
            "nvidia-rtx-5090-laptop",
            "NVIDIA GeForce RTX 5090 Laptop GPU (24GB GDDR7)",
            "gpu",
            &[
                &["5090", "laptop"],
                &["5090", "mobile"],
                &["5090", "max-q"],
            ],
            896.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 200.0, 9800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 118.0, 5500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 68.0, 3100.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 162.0, 4300.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 34.0, 1450.0),
            ],
        ),
        profile(
            "nvidia-rtx-5080-laptop",
            "NVIDIA GeForce RTX 5080 Laptop GPU (16GB GDDR7)",
            "gpu",
            &[
                &["5080", "laptop"],
                &["5080", "mobile"],
                &["5080", "max-q"],
            ],
            896.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 185.0, 8500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 108.0, 4800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 62.0, 2700.0),
            ],
        ),
        profile(
            "nvidia-rtx-4090-laptop",
            "NVIDIA GeForce RTX 4090 Laptop GPU (16GB)",
            "gpu",
            &[
                &["4090", "laptop"],
                &["4090", "mobile"],
                &["4090", "max-q"],
            ],
            576.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 142.0, 6900.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 82.0, 3900.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 47.0, 2200.0),
            ],
        ),
        profile(
            "nvidia-rtx-4080-laptop",
            "NVIDIA GeForce RTX 4080 Laptop GPU (12GB)",
            "gpu",
            &[
                &["4080", "laptop"],
                &["4080", "mobile"],
                &["4080", "max-q"],
            ],
            432.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 125.0, 6600.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 110.0, 5400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 64.0, 3100.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 36.0, 1700.0),
            ],
        ),
        profile(
            "nvidia-rtx-4070-laptop",
            "NVIDIA GeForce RTX 4070 / 4060 Laptop GPU (8GB)",
            "gpu",
            &[
                &["4070", "laptop"],
                &["4070", "mobile"],
                &["4070", "max-q"],
                &["4060", "laptop"],
                &["4060", "mobile"],
                &["4060", "max-q"],
            ],
            256.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 78.0, 3900.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 68.0, 3200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 39.0, 1800.0),
            ],
        ),
        profile(
            "nvidia-rtx-3080-laptop",
            "NVIDIA GeForce RTX 3080 / 3070 Laptop GPU (8-16GB)",
            "gpu",
            &[
                &["3080", "laptop"],
                &["3080", "mobile"],
                &["3080", "max-q"],
                &["3070", "laptop"],
                &["3070", "mobile"],
                &["3070", "max-q"],
            ],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 116.0, 4200.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 102.0, 3500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 60.0, 2000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 34.0, 1100.0),
            ],
        ),
        profile(
            "nvidia-rtx-3060-laptop",
            "NVIDIA GeForce RTX 3060 Laptop GPU (6GB)",
            "gpu",
            &[
                &["3060", "laptop"],
                &["3060", "mobile"],
                &["3060", "max-q"],
                &["4050", "laptop"],
                &["3050", "laptop"],
            ],
            336.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 86.0, 3000.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 74.0, 2450.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 44.0, 1400.0),
            ],
        ),
        // ==================== NVIDIA DATACENTER & WORKSTATION GPUs ====================
        profile(
            "nvidia-b200",
            "NVIDIA B200 (192GB HBM3e)",
            "gpu",
            &[&["b200"]],
            8000.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 250.0, 20000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 185.0, 12000.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 130.0, 6000.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 78.0, 3100.0),
            ],
        ),
        profile(
            "nvidia-h200",
            "NVIDIA H200 (141GB HBM3e)",
            "gpu",
            &[&["h200"]],
            4800.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 200.0, 14500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 142.0, 8800.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 98.0, 4500.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 56.0, 2250.0),
            ],
        ),
        profile(
            "nvidia-h100",
            "NVIDIA H100 (80GB HBM3)",
            "gpu",
            &[&["h100"]],
            3350.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 172.0, 13000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 115.0, 7500.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 74.0, 3800.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 40.0, 1900.0),
            ],
        ),
        profile(
            "nvidia-a100-80",
            "NVIDIA A100 (80GB HBM2e)",
            "gpu",
            &[&["a100", "80gb"], &["a100", "80g"], &["a100", "80"]],
            2039.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 140.0, 8500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 92.0, 4900.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 56.0, 2450.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 29.0, 1200.0),
            ],
        ),
        profile(
            "nvidia-a100-40",
            "NVIDIA A100 (40GB HBM2)",
            "gpu",
            &[&["a100"]],
            1555.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 118.0, 7200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 76.0, 4100.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 44.0, 2050.0),
            ],
        ),
        profile(
            "nvidia-rtx-pro-6000-blackwell",
            "NVIDIA RTX PRO 6000 Blackwell (96GB GDDR7)",
            "gpu",
            &[&["rtx pro 6000"], &["colab g4"], &["pro 6000", "blackwell"]],
            1792.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 215.0, 14500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 130.0, 8800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 92.0, 5100.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 190.0, 6800.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 54.0, 2500.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 30.0, 1250.0),
            ],
        ),
        profile(
            "nvidia-rtx-6000-ada",
            "NVIDIA RTX 6000 Ada (48GB)",
            "gpu",
            &[&["rtx 6000 ada"], &["6000 ada"]],
            960.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 126.0, 7200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 74.0, 4100.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 172.0, 5400.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 38.0, 2000.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 21.0, 1000.0),
            ],
        ),
        profile(
            "nvidia-l40s",
            "NVIDIA L40S / L40 (48GB)",
            "gpu",
            &[&["l40s"], &["l40"]],
            864.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 120.0, 7500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 70.0, 4200.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 162.0, 5200.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 35.0, 1950.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 19.5, 950.0),
            ],
        ),
        profile(
            "nvidia-rtx-a6000",
            "NVIDIA RTX A6000 (48GB)",
            "gpu",
            &[&["a6000"]],
            768.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 105.0, 5200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 60.0, 3000.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 140.0, 3800.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 31.0, 1500.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 16.5, 750.0),
            ],
        ),
        profile(
            "nvidia-a40",
            "NVIDIA A40 (48GB)",
            "gpu",
            &[&["a40"]],
            696.0,
            0,
            SRC_CUDA,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 96.0, 4500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 55.0, 2600.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 28.0, 1300.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 14.5, 650.0),
            ],
        ),
        profile(
            "nvidia-a10",
            "NVIDIA A10 / A10G (24GB)",
            "gpu",
            &[&["a10g"], &["nvidia a10"], &["tesla a10"], &["a10"]],
            600.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 145.0, 6400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 84.0, 3600.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 48.0, 2050.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 24.0, 1000.0),
            ],
        ),
        profile(
            "nvidia-l4",
            "NVIDIA L4 (24GB)",
            "gpu",
            &[&["nvidia l4"], &["tesla l4"], &["l4"]],
            300.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 80.0, 6800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 46.0, 3800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 26.0, 2150.0),
            ],
        ),
        profile(
            "nvidia-t4",
            "NVIDIA Tesla T4 (16GB)",
            "gpu",
            &[&["tesla t4"], &["nvidia t4"], &["t4"]],
            300.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 68.0, 2450.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 39.0, 1350.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 22.0, 750.0),
            ],
        ),
        // ==================== NVIDIA CONSUMER DESKTOP GPUs ====================
        profile(
            "nvidia-rtx-5090",
            "NVIDIA GeForce RTX 5090 (32GB GDDR7)",
            "gpu",
            &[&["rtx 5090"], &["5090"]],
            1792.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 320.0, 19000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 215.0, 11500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 132.0, 6500.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 245.0, 8500.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 64.0, 3000.0),
            ],
        ),
        profile(
            "nvidia-rtx-5080",
            "NVIDIA GeForce RTX 5080 (16GB GDDR7)",
            "gpu",
            &[&["rtx 5080"], &["5080"]],
            960.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 220.0, 12200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 130.0, 7000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 76.0, 4000.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 175.0, 5400.0),
            ],
        ),
        profile(
            "nvidia-rtx-5070-ti",
            "NVIDIA GeForce RTX 5070 Ti (16GB GDDR7)",
            "gpu",
            &[&["5070 ti"]],
            896.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 206.0, 11000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 122.0, 6200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 71.0, 3550.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 162.0, 4800.0),
            ],
        ),
        profile(
            "nvidia-rtx-5070",
            "NVIDIA GeForce RTX 5070 (12GB GDDR7)",
            "gpu",
            &[&["rtx 5070"], &["5070"]],
            672.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 164.0, 8400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 96.0, 4800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 54.0, 2700.0),
            ],
        ),
        profile(
            "nvidia-rtx-5060-ti",
            "NVIDIA GeForce RTX 5060 Ti (8/16GB GDDR7)",
            "gpu",
            &[&["5060 ti"]],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 130.0, 6500.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 112.0, 5400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 66.0, 3100.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 38.0, 1750.0),
            ],
        ),
        profile(
            "nvidia-rtx-5060",
            "NVIDIA GeForce RTX 5060 (8GB GDDR7)",
            "gpu",
            &[&["rtx 5060"], &["5060"]],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 126.0, 5500.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 108.0, 4550.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 64.0, 2600.0),
            ],
        ),
        profile(
            "nvidia-rtx-4090",
            "NVIDIA GeForce RTX 4090 (24GB GDDR6X)",
            "gpu",
            &[&["rtx 4090"], &["4090"]],
            1008.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 225.0, 12000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 132.0, 7100.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 78.0, 4200.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 180.0, 5500.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 40.0, 1900.0),
            ],
        ),
        profile(
            "nvidia-rtx-4080",
            "NVIDIA GeForce RTX 4080 / Super (16GB)",
            "gpu",
            &[&["rtx 4080"], &["4080"]],
            736.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 180.0, 9500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 105.0, 5400.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 58.0, 3100.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 145.0, 4200.0),
            ],
        ),
        profile(
            "nvidia-rtx-4070-ti-super",
            "NVIDIA GeForce RTX 4070 Ti Super (16GB)",
            "gpu",
            &[&["4070 ti super"]],
            672.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 164.0, 8400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 96.0, 4800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 54.0, 2700.0),
            ],
        ),
        profile(
            "nvidia-rtx-4070-ti",
            "NVIDIA GeForce RTX 4070 Ti (12GB)",
            "gpu",
            &[&["4070 ti"]],
            504.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 158.0, 8200.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 138.0, 6800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 82.0, 3900.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 46.0, 2200.0),
            ],
        ),
        profile(
            "nvidia-rtx-4070-super",
            "NVIDIA GeForce RTX 4070 Super (12GB)",
            "gpu",
            &[&["4070 super"]],
            504.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 148.0, 7400.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 130.0, 6100.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 76.0, 3500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 43.0, 1950.0),
            ],
        ),
        profile(
            "nvidia-rtx-4070",
            "NVIDIA GeForce RTX 4070 (12GB)",
            "gpu",
            &[&["rtx 4070"], &["4070"]],
            504.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 140.0, 6300.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 122.0, 5200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 72.0, 3000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 41.0, 1700.0),
            ],
        ),
        profile(
            "nvidia-rtx-4060-ti",
            "NVIDIA GeForce RTX 4060 Ti (8/16GB)",
            "gpu",
            &[&["4060 ti"]],
            288.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 92.0, 4700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 79.0, 3850.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 46.0, 2200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 26.0, 1250.0),
            ],
        ),
        profile(
            "nvidia-rtx-4060",
            "NVIDIA GeForce RTX 4060 (8GB)",
            "gpu",
            &[&["rtx 4060"], &["4060"]],
            272.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 86.0, 3450.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 74.0, 2800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 43.0, 1600.0),
            ],
        ),
        profile(
            "nvidia-rtx-3090-ti",
            "NVIDIA GeForce RTX 3090 Ti (24GB)",
            "gpu",
            &[&["3090 ti"]],
            1008.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 212.0, 7900.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 124.0, 4500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 71.0, 2650.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 168.0, 3700.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 38.0, 1250.0),
            ],
        ),
        profile(
            "nvidia-rtx-3090",
            "NVIDIA GeForce RTX 3090 (24GB)",
            "gpu",
            &[&["rtx 3090"], &["3090"]],
            936.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 196.0, 7000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 115.0, 4000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 66.0, 2400.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 156.0, 3300.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 36.0, 1100.0),
            ],
        ),
        profile(
            "nvidia-rtx-3080-ti",
            "NVIDIA GeForce RTX 3080 Ti (12GB)",
            "gpu",
            &[&["3080 ti"]],
            912.0,
            0,
            SRC_CUDA,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 190.0, 7000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 112.0, 4000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 64.0, 2300.0),
            ],
        ),
        profile(
            "nvidia-rtx-3080",
            "NVIDIA GeForce RTX 3080 (10/12GB)",
            "gpu",
            &[&["rtx 3080"], &["3080"]],
            760.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 195.0, 7500.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 172.0, 6300.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 102.0, 3600.0),
            ],
        ),
        profile(
            "nvidia-rtx-3070-ti",
            "NVIDIA GeForce RTX 3070 Ti (8GB)",
            "gpu",
            &[&["3070 ti"]],
            608.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 160.0, 5700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 142.0, 4750.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 84.0, 2700.0),
            ],
        ),
        profile(
            "nvidia-rtx-3070",
            "NVIDIA GeForce RTX 3070 (8GB)",
            "gpu",
            &[&["rtx 3070"], &["3070"]],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 128.0, 5100.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 112.0, 4200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 66.0, 2400.0),
            ],
        ),
        profile(
            "nvidia-rtx-3060-ti",
            "NVIDIA GeForce RTX 3060 Ti (8GB)",
            "gpu",
            &[&["3060 ti"]],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 122.0, 4700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 107.0, 3850.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 63.0, 2200.0),
            ],
        ),
        profile(
            "nvidia-rtx-3060",
            "NVIDIA GeForce RTX 3060 (12GB)",
            "gpu",
            &[&["rtx 3060"], &["3060"]],
            360.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 105.0, 4100.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 92.0, 3350.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 54.0, 1900.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 30.0, 1050.0),
            ],
        ),
        profile(
            "nvidia-rtx-3050",
            "NVIDIA GeForce RTX 3050 / Entry CUDA (6-8GB)",
            "gpu",
            &[&["rtx 3050"], &["3050"], &["gtx 1660"]],
            224.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 64.0, 1850.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 55.0, 1500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 32.0, 850.0),
            ],
        ),
        profile(
            "nvidia-rtx-2080-ti",
            "NVIDIA GeForce RTX 2080 Ti (11GB)",
            "gpu",
            &[&["2080 ti"]],
            616.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 145.0, 4700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 128.0, 3850.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 75.0, 2200.0),
            ],
        ),
        profile(
            "nvidia-rtx-2080",
            "NVIDIA GeForce RTX 2080 / Super (8GB)",
            "gpu",
            &[&["rtx 2080"], &["2080"]],
            496.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 118.0, 3650.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 102.0, 3000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 60.0, 1700.0),
            ],
        ),
        profile(
            "nvidia-rtx-2070",
            "NVIDIA GeForce RTX 2070 / Super (8GB)",
            "gpu",
            &[&["rtx 2070"], &["2070"]],
            448.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 108.0, 3200.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 94.0, 2650.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 55.0, 1500.0),
            ],
        ),
        profile(
            "nvidia-rtx-2060",
            "NVIDIA GeForce RTX 2060 / Super (6-12GB)",
            "gpu",
            &[&["rtx 2060"], &["2060"]],
            336.0,
            0,
            SRC_CUDA,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 92.0, 2600.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 80.0, 2100.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 48.0, 1200.0),
            ],
        ),
        // ==================== AMD RADEON / INSTINCT / STRIX HALO GPUs ====================
        profile(
            "amd-mi300x",
            "AMD Instinct MI300X (192GB HBM3)",
            "gpu",
            &[&["mi300x"]],
            5300.0,
            0,
            SRC_AMD,
            vec![
                anchor("8B Q4_K_M", 4.7, 8.0, false, 195.0, 8000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 140.0, 4800.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 96.0, 2600.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 52.0, 1300.0),
            ],
        ),
        profile(
            "amd-rx-7900-xtx",
            "AMD Radeon RX 7900 XTX (24GB)",
            "gpu",
            &[&["7900 xtx"]],
            960.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 195.0, 6200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 122.0, 3500.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 64.0, 1900.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 150.0, 2700.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 37.0, 900.0),
            ],
        ),
        profile(
            "amd-rx-7900-xt",
            "AMD Radeon RX 7900 XT (20GB)",
            "gpu",
            &[&["7900 xt"]],
            800.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 168.0, 5100.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 102.0, 2900.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 54.0, 1600.0),
            ],
        ),
        profile(
            "amd-rx-9070-xt",
            "AMD Radeon RX 9070 XT (16GB RDNA4)",
            "gpu",
            &[&["9070 xt"]],
            640.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 142.0, 4300.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 84.0, 2400.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 46.0, 1320.0),
            ],
        ),
        profile(
            "amd-rx-9070",
            "AMD Radeon RX 9070 (16GB RDNA4)",
            "gpu",
            &[&["9070"]],
            640.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 136.0, 3600.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 80.0, 2000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 44.0, 1100.0),
            ],
        ),
        profile(
            "amd-rx-7900-gre",
            "AMD Radeon RX 7900 GRE (16GB)",
            "gpu",
            &[&["7900 gre"]],
            576.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 130.0, 3900.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 78.0, 2200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 42.0, 1200.0),
            ],
        ),
        profile(
            "amd-rx-7800-xt",
            "AMD Radeon RX 7800 XT (16GB)",
            "gpu",
            &[&["7800 xt"]],
            624.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 134.0, 2950.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 80.0, 1650.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 44.0, 920.0),
            ],
        ),
        profile(
            "amd-rx-7700-xt",
            "AMD Radeon RX 7700 XT (12GB)",
            "gpu",
            &[&["7700 xt"]],
            432.0,
            0,
            SRC_AMD,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 112.0, 2900.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 98.0, 2400.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 58.0, 1350.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 32.0, 750.0),
            ],
        ),
        profile(
            "amd-rx-7600",
            "AMD Radeon RX 7600 / XT (8-16GB)",
            "gpu",
            &[&["7600 xt"], &["rx 7600"], &["7600"]],
            288.0,
            0,
            SRC_AMD,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 74.0, 2050.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 65.0, 1680.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 38.0, 950.0),
            ],
        ),
        profile(
            "amd-rx-6900-6800",
            "AMD Radeon RX 6950 / 6900 / 6800 XT (16GB)",
            "gpu",
            &[
                &["6950 xt"],
                &["6900 xt"],
                &["6800 xt"],
                &["rx 6800"],
            ],
            512.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 128.0, 1800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 78.0, 1000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 42.0, 560.0),
            ],
        ),
        profile(
            "amd-rx-6700-xt",
            "AMD Radeon RX 6700 / 6750 XT (12GB)",
            "gpu",
            &[&["6750 xt"], &["6700 xt"], &["rx 6700"]],
            384.0,
            0,
            SRC_AMD,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 106.0, 1720.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 92.0, 1420.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 56.0, 800.0),
            ],
        ),
        profile(
            "amd-rx-6600",
            "AMD Radeon RX 6600 / 6650 XT (8GB)",
            "gpu",
            &[&["6650 xt"], &["6600 xt"], &["rx 6600"]],
            256.0,
            0,
            SRC_AMD,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 66.0, 1120.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 58.0, 920.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 34.0, 520.0),
            ],
        ),
        profile(
            "amd-strix-halo",
            "AMD Strix Halo / Ryzen AI Max+ 395 / Radeon 8060S (256 GB/s Unified)",
            "gpu",
            &[
                &["strix halo"],
                &["8060s"],
                &["8050s"],
                &["ai max+ 395"],
                &["ai max 395"],
                &["ai max+ 390"],
                &["ai max 390"],
            ],
            256.0,
            0,
            SRC_AMD,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 74.0, 4600.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 42.0, 2600.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 24.0, 1400.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 62.0, 2200.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 11.5, 650.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 5.2, 300.0),
            ],
        ),
        // ==================== INTEL ARC DISCRETE GPUs ====================
        profile(
            "intel-arc-b580",
            "Intel Arc B580 (12GB Battlemage)",
            "gpu",
            &[&["b580"]],
            456.0,
            0,
            SRC_INTEL,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 74.0, 1680.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 44.0, 950.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 23.0, 500.0),
            ],
        ),
        profile(
            "intel-arc-b570",
            "Intel Arc B570 (10GB Battlemage)",
            "gpu",
            &[&["b570"]],
            380.0,
            0,
            SRC_INTEL,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 62.0, 1320.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 36.0, 750.0),
            ],
        ),
        profile(
            "intel-arc-a770",
            "Intel Arc A770 / A750 (8-16GB Alchemist)",
            "gpu",
            &[&["a770"], &["a750"]],
            560.0,
            0,
            SRC_INTEL,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 62.0, 1850.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 36.0, 1050.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 20.0, 560.0),
            ],
        ),
        // ==================== GOOGLE CLOUD TPUs (COLAB) ====================
        profile(
            "google-tpu-v6e1",
            "Google Cloud TPU v6e-1 Trillium (31.25GB HBM)",
            "gpu",
            &[&["tpu v6e"], &["v6e1"], &["trillium"]],
            1600.0,
            0,
            SRC_TPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 225.0, 15000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 140.0, 9200.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 88.0, 5200.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 175.0, 6600.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 48.0, 2450.0),
            ],
        ),
        profile(
            "google-tpu-v5e1",
            "Google Cloud TPU v5e-1 (16GB HBM)",
            "gpu",
            &[&["tpu v5e"], &["v5e1"]],
            819.0,
            0,
            SRC_TPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 160.0, 7800.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 95.0, 4600.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 56.0, 2550.0),
            ],
        ),
        // ==================== APPLE SILICON (METAL UNIFIED MEMORY) ====================
        profile(
            "apple-m3-ultra",
            "Apple M3 Ultra (800 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m3 ultra"]],
            800.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 195.0, 8500.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 112.0, 4800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 64.0, 2700.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 125.0, 3200.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 31.0, 1200.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 14.5, 560.0),
            ],
        ),
        profile(
            "apple-m1-m2-ultra",
            "Apple M1/M2 Ultra (800 GB/s Metal)",
            "apple_metal",
            &[
                &["apple", "m2 ultra"],
                &["apple", "m1 ultra"],
                &["apple", "ultra"],
            ],
            800.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 172.0, 4900.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 98.0, 2800.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 58.0, 1600.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 110.0, 2100.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 29.0, 720.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 13.5, 340.0),
            ],
        ),
        profile(
            "apple-m4-max",
            "Apple M4 Max (546 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m4 max"]],
            546.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 145.0, 7000.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 82.0, 4000.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 46.0, 2300.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 92.0, 2700.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 21.0, 1050.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 10.0, 480.0),
            ],
        ),
        profile(
            "apple-m1-m2-m3-max",
            "Apple M1/M2/M3 Max (400 GB/s Metal)",
            "apple_metal",
            &[
                &["apple", "m3 max"],
                &["apple", "m2 max"],
                &["apple", "m1 max"],
                &["apple", "max"],
            ],
            400.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 112.0, 4200.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 64.0, 2400.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 35.0, 1350.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 74.0, 1700.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 15.5, 620.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 7.2, 290.0),
            ],
        ),
        profile(
            "apple-m4-pro",
            "Apple M4 Pro (273 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m4 pro"]],
            273.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 74.0, 3700.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 42.0, 2100.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 23.0, 1150.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 52.0, 1400.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 10.5, 520.0),
            ],
        ),
        profile(
            "apple-m1-m2-pro",
            "Apple M1/M2 Pro (200 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m2 pro"], &["apple", "m1 pro"]],
            200.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 56.0, 1950.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 32.0, 1100.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 18.0, 620.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 40.0, 780.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 7.8, 280.0),
            ],
        ),
        profile(
            "apple-m3-pro",
            "Apple M3 Pro (150 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m3 pro"], &["apple", "pro"]],
            150.0,
            0,
            SRC_APPLE,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 42.0, 1850.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 24.0, 1050.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 13.5, 580.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 31.0, 720.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 5.8, 260.0),
            ],
        ),
        profile(
            "apple-m4-base",
            "Apple M4 Base (120 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m4"]],
            120.0,
            0,
            SRC_APPLE,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 46.0, 1700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 37.0, 1350.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 19.5, 850.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 10.8, 460.0),
            ],
        ),
        profile(
            "apple-m2-m3-base",
            "Apple M2/M3 Base (100 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m3"], &["apple", "m2"]],
            100.0,
            0,
            SRC_APPLE,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 38.0, 1200.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 30.0, 950.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 16.5, 580.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 9.0, 320.0),
            ],
        ),
        profile(
            "apple-m1-base",
            "Apple M1 Base (68 GB/s Metal)",
            "apple_metal",
            &[&["apple", "m1"], &["apple"]],
            68.0,
            0,
            SRC_APPLE,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 26.0, 700.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 21.0, 550.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 11.5, 340.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 6.2, 180.0),
            ],
        ),
        // ==================== PURE CPU PLATFORMS ====================
        profile(
            "cpu-amd-epyc-ddr5",
            "AMD EPYC 9004/9005 Server (12ch DDR5 AVX-512)",
            "cpu",
            &[
                &["epyc", " 9"],
                &["epyc", "91"],
                &["epyc", "92"],
                &["epyc", "93"],
                &["epyc", "94"],
                &["epyc", "95"],
                &["epyc", "96"],
                &["epyc", "97"],
                &["epyc", "98"],
                &["epyc", "99"],
            ],
            360.0,
            32,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 78.0, 680.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 48.0, 380.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 27.0, 210.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 64.0, 430.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 13.5, 95.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 6.4, 45.0),
            ],
        ),
        profile(
            "cpu-amd-epyc-ddr4",
            "AMD EPYC 7002/7003 Server (8ch DDR4 AVX2)",
            "cpu",
            &[&["epyc"]],
            180.0,
            32,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 48.0, 390.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 28.0, 220.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 15.5, 120.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 38.0, 250.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 7.4, 55.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 3.5, 26.0),
            ],
        ),
        profile(
            "cpu-amd-threadripper-pro-ddr5",
            "AMD Threadripper PRO 7000/9000 (8ch DDR5 AVX-512)",
            "cpu",
            &[
                &["threadripper", "79", "wx"],
                &["threadripper", "99", "wx"],
            ],
            280.0,
            32,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 64.0, 570.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 38.0, 320.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 21.5, 175.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 52.0, 360.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 10.5, 80.0),
                anchor("70B Q4_K_M", 40.5, 70.6, false, 5.0, 38.0),
            ],
        ),
        profile(
            "cpu-amd-threadripper-ddr5",
            "AMD Threadripper 7000/9000 (4ch DDR5 AVX-512)",
            "cpu",
            &[&["threadripper", "79"], &["threadripper", "99"]],
            160.0,
            24,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 40.0, 490.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 23.0, 280.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 12.8, 155.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 32.0, 310.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 6.2, 70.0),
            ],
        ),
        profile(
            "cpu-amd-threadripper-pro-ddr4",
            "AMD Threadripper PRO 3000/5000 (8ch DDR4 AVX2)",
            "cpu",
            &[
                &["threadripper", "39", "wx"],
                &["threadripper", "59", "wx"],
            ],
            140.0,
            24,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 37.0, 280.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 22.0, 160.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 12.0, 88.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 29.0, 180.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 5.8, 40.0),
            ],
        ),
        profile(
            "cpu-amd-threadripper-ddr4",
            "AMD Threadripper 1000-5000 (4ch DDR4 AVX2)",
            "cpu",
            &[
                &["threadripper", "1950x"],
                &["threadripper", "2950x"],
                &["threadripper", "3960x"],
                &["threadripper", "3970x"],
                &["threadripper"],
            ],
            68.0,
            16,
            SRC_CPU,
            vec![
                anchor("1.5B Q4_K_M", 1.05, 1.5, false, 35.0, 245.0),
                anchor("3B Q4_K_M", 2.0, 3.1, false, 20.5, 132.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 16.8, 105.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 10.5, 65.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 5.6, 36.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 14.5, 75.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 2.7, 16.0),
            ],
        ),
        profile(
            "cpu-intel-xeon",
            "Intel Xeon Multi-Channel Workstation/Server",
            "cpu",
            &[&["xeon"]],
            130.0,
            16,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 34.0, 290.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 20.0, 165.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 11.0, 90.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 26.0, 185.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 5.2, 42.0),
            ],
        ),
        profile(
            "cpu-ryzen-ddr5",
            "AMD Ryzen 7000/8000/9000 (DDR5 AVX-512)",
            "cpu",
            &[
                &["ryzen", "9950"],
                &["ryzen", "9900"],
                &["ryzen", "9800"],
                &["ryzen", "9700"],
                &["ryzen", "9600"],
                &["ryzen", "7950"],
                &["ryzen", "7900"],
                &["ryzen", "7800"],
                &["ryzen", "7700"],
                &["ryzen", "7600"],
                &["ryzen", "7500"],
                &["ryzen", "8700"],
                &["ryzen", "8600"],
                &["ryzen", "7840"],
                &["ryzen", "7940"],
                &["ryzen", "7945"],
                &["ryzen", "8845"],
                &["ryzen ai"],
            ],
            75.0,
            12,
            SRC_CPU,
            vec![
                anchor("1.5B Q4_K_M", 1.05, 1.5, false, 45.0, 540.0),
                anchor("3B Q4_K_M", 2.0, 3.1, false, 26.5, 305.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 22.0, 240.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 12.0, 155.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 6.4, 90.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 18.5, 150.0),
            ],
        ),
        profile(
            "cpu-intel-ddr5",
            "Intel Core 12th/13th/14th/Ultra (DDR5)",
            "cpu",
            &[
                &["core ultra"],
                &["ultra 9"],
                &["ultra 7"],
                &["ultra 5"],
                &["14900"],
                &["14700"],
                &["14600"],
                &["14500"],
                &["13900"],
                &["13700"],
                &["13600"],
                &["13500"],
                &["12900"],
                &["12700"],
                &["12600"],
            ],
            72.0,
            12,
            SRC_CPU,
            vec![
                anchor("1.5B Q4_K_M", 1.05, 1.5, false, 42.0, 470.0),
                anchor("3B Q4_K_M", 2.0, 3.1, false, 25.0, 265.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 21.0, 210.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 11.5, 135.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 6.2, 80.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 17.0, 130.0),
            ],
        ),
        profile(
            "cpu-desktop-ddr4",
            "Desktop x86 CPU (Dual-Channel DDR4 AVX2)",
            "cpu",
            &[&["ryzen"], &["intel"], &["core"], &["amd"]],
            45.0,
            8,
            SRC_CPU,
            vec![
                anchor("1.5B Q4_K_M", 1.05, 1.5, false, 28.0, 260.0),
                anchor("3B Q4_K_M", 2.0, 3.1, false, 16.2, 145.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 13.5, 115.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 7.2, 65.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 3.8, 36.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 11.5, 68.0),
            ],
        ),
        profile(
            "cpu-snapdragon-x",
            "Qualcomm Snapdragon X Elite/Plus (LPDDR5X ARM64)",
            "cpu",
            &[&["snapdragon"], &["oryon"], &["x1e"], &["x1p"]],
            135.0,
            12,
            SRC_CPU,
            vec![
                anchor("3B Q4_K_M", 2.0, 3.1, false, 35.0, 175.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 29.0, 140.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 16.5, 80.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 9.0, 45.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 24.0, 90.0),
            ],
        ),
        profile(
            "cpu-arm-server",
            "ARM64 Server (Graviton / Ampere Altra / Neoverse)",
            "cpu",
            &[&["neoverse"], &["graviton"], &["ampere"], &["altra"]],
            220.0,
            32,
            SRC_CPU,
            vec![
                anchor("4B Q4_K_M", 2.4, 4.0, false, 54.0, 320.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 32.0, 180.0),
                anchor("14B Q4_K_M", 8.6, 14.8, false, 17.5, 100.0),
                anchor("30B-A3B MoE Q4_K_M", 2.0, 3.3, true, 42.0, 210.0),
                anchor("32B Q4_K_M", 19.0, 32.8, false, 8.5, 45.0),
            ],
        ),
        profile(
            "cpu-arm-neon",
            "ARM64 / NEON SBC CPU",
            "cpu",
            &[&["aarch64"], &["arm"], &["cortex"]],
            38.0,
            8,
            SRC_CPU,
            vec![
                anchor("1.5B Q4_K_M", 1.05, 1.5, false, 22.0, 105.0),
                anchor("3B Q4_K_M", 2.0, 3.1, false, 12.5, 58.0),
                anchor("4B Q4_K_M", 2.4, 4.0, false, 10.0, 46.0),
                anchor("8B Q4_K_M", 4.7, 8.0, false, 5.8, 26.0),
            ],
        ),
    ]
}

fn pattern_matches(haystack_lower: &str, patterns: &[Vec<String>]) -> bool {
    patterns
        .iter()
        .any(|group| !group.is_empty() && group.iter().all(|tok| haystack_lower.contains(tok)))
}

fn pattern_matches_word_bounded(haystack_lower: &str, patterns: &[Vec<String>]) -> bool {
    patterns.iter().any(|group| {
        !group.is_empty()
            && group.iter().all(|tok| {
                super::hardware::contains_word(haystack_lower, &tok.to_ascii_lowercase())
            })
    })
}

/// Relative dequantization/GEMM kernel efficiency factors `(decode_factor, prefill_factor)`
/// normalized to `Q4_K_M = (1.0, 1.0)`.
///
/// Does NOT double-count weight byte size — byte-size impact on memory-bound decode
/// is already captured directly via `active_size_gb` interpolation.
pub fn quant_kernel_factors(quant: &str) -> (f64, f64) {
    let q = quant.trim().to_ascii_uppercase().replace('-', "_");
    if q.is_empty() || q == "GGUF" {
        return (1.0, 1.0);
    }
    if q.contains("Q4_K") {
        (1.00, 1.00)
    } else if q == "Q4_0" || q == "Q4_1" {
        (1.04, 1.04)
    } else if q.contains("MXFP4") {
        (1.03, 1.06)
    } else if q.contains("Q8_0") || q.contains("Q8_K") {
        (1.05, 1.08)
    } else if q == "F16" || q == "FP16" || q == "BF16" || q == "F32" {
        (1.06, 1.15)
    } else if q.contains("Q6_K") {
        (0.97, 0.95)
    } else if q.contains("Q5_K") || q == "Q5_0" || q == "Q5_1" {
        (0.96, 0.94)
    } else if q.contains("IQ4_NL") || q.contains("IQ4_XS") {
        (0.92, 0.88)
    } else if q.contains("Q3_K") || q.contains("Q2_K") {
        (0.90, 0.85)
    } else if q.contains("IQ3") || q.contains("IQ2") || q.contains("IQ1") || q.contains("TQ") {
        (0.84, 0.78)
    } else {
        (1.00, 1.00)
    }
}

fn interpolate_log_log(
    mut points: Vec<(f64, f64)>,
    target_x: f64,
    lo_exp: f64,
    hi_exp: f64,
    single_exp: f64,
    fallback_y: f64,
) -> f64 {
    points.retain(|(x, y)| x.is_finite() && *x > 0.0 && y.is_finite() && *y > 0.0);
    if points.is_empty() {
        return fallback_y;
    }
    points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    if points.len() == 1 {
        let (x0, y0) = points[0];
        return y0 * (x0 / target_x).powf(single_exp);
    }
    if target_x <= points[0].0 {
        let (x0, y0) = points[0];
        return y0 * (x0 / target_x).powf(lo_exp);
    }
    let last = points[points.len() - 1];
    if target_x >= last.0 {
        return last.1 * (last.0 / target_x).powf(hi_exp);
    }

    let mut lo = points[0];
    let mut hi = last;
    for win in points.windows(2) {
        if target_x >= win[0].0 && target_x <= win[1].0 {
            lo = win[0];
            hi = win[1];
            break;
        }
    }
    let span = (hi.0.ln() - lo.0.ln()).max(1e-6);
    let t = ((target_x.ln() - lo.0.ln()) / span).clamp(0.0, 1.0);
    let log_y = lo.1.max(0.1).ln() * (1.0 - t) + hi.1.max(0.1).ln() * t;
    log_y.exp()
}

fn interpolate_on_profile(
    prof: &HardwareBenchmarkProfile,
    active_size_gb: f64,
    active_params_b: f64,
    is_moe: bool,
) -> (f64, f64) {
    let target_gb = active_size_gb.max(0.35);
    let target_b = active_params_b.max(0.5);

    // Prefer same architecture family (MoE vs dense) when anchors exist; fall back to all anchors.
    let same_kind: Vec<&BenchmarkAnchor> = prof
        .anchors
        .iter()
        .filter(|a| a.is_moe == is_moe)
        .collect();
    let pool: Vec<&BenchmarkAnchor> = if !same_kind.is_empty() {
        same_kind
    } else {
        prof.anchors.iter().collect()
    };

    if pool.is_empty() {
        return (10.0, 50.0);
    }

    // Separate axes: decode (tg128) is memory-bandwidth bound -> interpolate along active_size_gb;
    // prefill (pp512) is compute bound (GEMM FLOPs) -> interpolate along active_params_b.
    let decode_pts: Vec<(f64, f64)> = pool
        .iter()
        .map(|a| (a.active_size_gb, a.decode_tok_s))
        .collect();
    let prefill_pts: Vec<(f64, f64)> = pool
        .iter()
        .map(|a| (a.active_params_b, a.prefill_tok_s))
        .collect();

    let mut decode = interpolate_log_log(decode_pts, target_gb, 0.85, 0.95, 0.92, 10.0);
    let mut prefill = interpolate_log_log(prefill_pts, target_b, 0.92, 0.95, 0.95, 50.0);

    // If an MoE model had to fall back to dense anchors, apply community-observed routing overhead.
    if is_moe && !prof.anchors.iter().any(|a| a.is_moe) {
        decode *= 0.85;
        prefill *= 0.88;
    }
    (decode, prefill)
}

fn match_cpu_profile<'a>(
    hw: &LocalHardwareProfile,
    profiles: &'a [HardwareBenchmarkProfile],
) -> (&'a HardwareBenchmarkProfile, bool) {
    let lower = hw.cpu_model.to_ascii_lowercase();
    for p in profiles.iter().filter(|p| p.kind == "cpu") {
        if pattern_matches(&lower, &p.match_patterns) {
            if p.id == "cpu-desktop-ddr4" && hw.has_avx512 {
                if let Some(ddr5) = profiles.iter().find(|x| x.id == "cpu-ryzen-ddr5") {
                    return (ddr5, false);
                }
            }
            let exact = p.id != "cpu-desktop-ddr4" && p.id != "cpu-arm-neon";
            return (p, exact);
        }
    }
    if hw.has_neon {
        if let Some(arm) = profiles.iter().find(|p| p.id == "cpu-arm-neon") {
            return (arm, false);
        }
    }
    let fallback = profiles
        .iter()
        .find(|p| p.id == "cpu-desktop-ddr4")
        .unwrap_or(&profiles[0]);
    (fallback, false)
}

fn match_gpu_profile<'a>(
    hw: &LocalHardwareProfile,
    profiles: &'a [HardwareBenchmarkProfile],
) -> Option<(&'a HardwareBenchmarkProfile, bool)> {
    let first = hw.gpus.first()?;
    let lower = first.name.to_ascii_lowercase();
    let is_apple_metal = !hw.gpus.is_empty()
        && hw
            .gpus
            .iter()
            .all(|g| g.unified_memory && g.name.to_ascii_lowercase().contains("apple"));
    let target_kind = if is_apple_metal { "apple_metal" } else { "gpu" };

    for p in profiles.iter().filter(|p| p.kind == target_kind) {
        if pattern_matches_word_bounded(&lower, &p.match_patterns) {
            return Some((p, true));
        }
    }

    // Nearest single-card memory-bandwidth match among same GPU kind if unknown SKU.
    let per_card_bw = hw.primary_gpu_bandwidth_gb_s();
    let nearest = profiles
        .iter()
        .filter(|p| p.kind == target_kind)
        .min_by(|a, b| {
            (a.ref_bandwidth_gb_s - per_card_bw)
                .abs()
                .partial_cmp(&(b.ref_bandwidth_gb_s - per_card_bw).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    nearest.map(|p| (p, false))
}

/// Infer realistic single-stream `decode_tok_s` and `prefill_tok_s` for ANY model
/// on the user's detected local hardware using a preloaded slice of benchmark profiles.
pub fn infer_tps_with_profiles(
    hw: &LocalHardwareProfile,
    profiles: &[HardwareBenchmarkProfile],
    active_size_gb: f64,
    active_params_b: f64,
    is_moe: bool,
    quant: &str,
    gpu_offload_pct: u8,
) -> CommunityTpsInference {
    let (q_dec_factor, q_pre_factor) = quant_kernel_factors(quant);

    let (cpu_prof, cpu_exact) = match_cpu_profile(hw, profiles);
    let (mut cpu_dec, mut cpu_pre) =
        interpolate_on_profile(cpu_prof, active_size_gb, active_params_b, is_moe);
    cpu_dec *= q_dec_factor;
    cpu_pre *= q_pre_factor;

    // Adjust CPU prefill proportionally if this user's core count differs from the benchmark reference chip.
    if cpu_prof.ref_cores > 0 {
        let core_ratio = (hw.physical_cores as f64 / cpu_prof.ref_cores as f64).clamp(0.35, 2.2);
        cpu_pre *= core_ratio.powf(0.75);
        // Decode is mostly memory-bandwidth bound, with mild core scaling on small/low-core CPUs.
        cpu_dec *= core_ratio.powf(0.20);
    }
    // SIMD penalty when a chip lacks AVX2 or NEON.
    if !hw.has_avx2 && !hw.has_neon {
        cpu_dec *= 0.65;
        cpu_pre *= 0.55;
    }

    if gpu_offload_pct == 0 || !hw.has_gpu() {
        return CommunityTpsInference {
            decode_tok_s: (cpu_dec.clamp(0.5, 150.0) * 10.0).round() / 10.0,
            prefill_tok_s: (cpu_pre.clamp(2.0, 2_500.0) * 10.0).round() / 10.0,
            matched_profile: cpu_prof.label.clone(),
            source: cpu_prof.source.clone(),
            confidence: if cpu_exact {
                "Community benchmark match".into()
            } else {
                "Interpolated from community CPU benchmarks".into()
            },
        };
    }

    if let Some((gpu_prof, gpu_exact)) = match_gpu_profile(hw, profiles) {
        let (mut gpu_dec, mut gpu_pre) =
            interpolate_on_profile(gpu_prof, active_size_gb, active_params_b, is_moe);
        gpu_dec *= q_dec_factor;
        gpu_pre *= q_pre_factor;

        // If unknown GPU SKU matched by nearest bandwidth, scale by per-card bandwidth ratio (never double-scaled).
        let per_card_bw = hw.primary_gpu_bandwidth_gb_s();
        if !gpu_exact && gpu_prof.ref_bandwidth_gb_s > 0.0 && per_card_bw > 0.0 {
            let bw_ratio = (per_card_bw / gpu_prof.ref_bandwidth_gb_s).clamp(0.35, 2.5);
            gpu_dec *= bw_ratio;
            gpu_pre *= bw_ratio.powf(0.85);
        }

        // Multi-GPU layer-split single-stream execution (`--split-mode layer`, llama.cpp default)
        // runs layers sequentially across cards with a ~5% inter-GPU activation-transfer cost per extra GPU.
        if hw.gpus.len() > 1 {
            let extra = (hw.gpus.len() - 1) as f64;
            gpu_dec *= 0.95_f64.powf(extra);
            gpu_pre *= 0.97_f64.powf(extra);
        }

        if gpu_offload_pct >= 100 {
            return CommunityTpsInference {
                decode_tok_s: (gpu_dec.clamp(2.0, 600.0) * 10.0).round() / 10.0,
                prefill_tok_s: (gpu_pre.clamp(40.0, 30_000.0) * 10.0).round() / 10.0,
                matched_profile: gpu_prof.label.clone(),
                source: gpu_prof.source.clone(),
                confidence: if gpu_exact {
                    "Direct community GPU benchmark".into()
                } else {
                    "Scaled from nearest community GPU benchmark".into()
                },
            };
        }

        // Hybrid GPU + CPU partial offload: layer execution times add -> harmonic mean of tok/s.
        let f = (gpu_offload_pct as f64 / 100.0).clamp(0.05, 0.95);
        let hybrid_dec = 1.0 / ((f / gpu_dec.max(0.5)) + ((1.0 - f) / cpu_dec.max(0.5)));
        let hybrid_pre = 1.0 / ((f / gpu_pre.max(1.0)) + ((1.0 - f) / cpu_pre.max(1.0)));
        return CommunityTpsInference {
            decode_tok_s: (hybrid_dec.clamp(0.8, 300.0) * 10.0).round() / 10.0,
            prefill_tok_s: (hybrid_pre.clamp(5.0, 12_000.0) * 10.0).round() / 10.0,
            matched_profile: format!("Hybrid {} + {}", gpu_prof.label, cpu_prof.label),
            source: gpu_prof.source.clone(),
            confidence: "Hybrid GPU+CPU community model".into(),
        };
    }

    CommunityTpsInference {
        decode_tok_s: (cpu_dec.clamp(0.5, 150.0) * 10.0).round() / 10.0,
        prefill_tok_s: (cpu_pre.clamp(2.0, 2_500.0) * 10.0).round() / 10.0,
        matched_profile: cpu_prof.label.clone(),
        source: cpu_prof.source.clone(),
        confidence: "Community CPU benchmark fallback".into(),
    }
}

/// Infer realistic single-stream `decode_tok_s` and `prefill_tok_s` for ANY model
/// on the user's detected local hardware using the cached community benchmark dataset.
pub fn infer_tps_from_community_benchmarks(
    hw: &LocalHardwareProfile,
    active_size_gb: f64,
    active_params_b: f64,
    is_moe: bool,
    quant: &str,
    gpu_offload_pct: u8,
) -> CommunityTpsInference {
    let profiles = cached_community_benchmarks();
    infer_tps_with_profiles(
        hw,
        &profiles,
        active_size_gb,
        active_params_b,
        is_moe,
        quant,
        gpu_offload_pct,
    )
}
