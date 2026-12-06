//! Lightweight, zero-dependency local hardware detector for accurate Local LLM
//! self-hosting economics (CPU, RAM, GPU model, VRAM, load wattage, electricity
//! rate, decode throughput estimate, and runnable quantized model class).
use std::{fs, path::Path, process::Command};

#[derive(Clone, Debug)]
pub struct DetectedGpu {
    pub name: String,
    pub vram_gb: f64,
    pub tdp_watts: f64,
    pub unified_memory: bool,
    pub detection_source: String,
}

#[derive(Clone, Debug)]
pub struct LocalHardwareProfile {
    pub cpu_model: String,
    pub logical_cores: usize,
    pub ram_total_gb: f64,
    pub ram_available_gb: f64,
    pub gpus: Vec<DetectedGpu>,
    pub total_vram_gb: f64,
    pub estimated_load_watts: f64,
    pub electricity_usd_per_kwh: f64,
    pub estimated_hourly_power_usd: f64,
    pub estimated_decode_tok_s: f64,
    pub estimated_rig_usd: f64,
    pub recommended_rig_label: String,
    pub runnable_models_note: String,
    pub capability_tier: String,
}

impl LocalHardwareProfile {
    pub fn detect() -> Self {
        let (cpu_model, logical_cores) = detect_cpu();
        let (ram_total_gb, ram_available_gb) = detect_ram_gb();
        let gpus = detect_gpus(&cpu_model, ram_total_gb);

        let total_vram_gb: f64 = gpus.iter().map(|g| g.vram_gb).sum();
        let gpu_tdp_sum: f64 = gpus.iter().map(|g| g.tdp_watts).sum();
        let cpu_base_watts = estimate_cpu_watts(&cpu_model, logical_cores);

        // Under sustained LLM inference: GPU near ~85% TDP + CPU/RAM/fans overhead (or CPU-heavy if no GPU).
        let estimated_load_watts = if !gpus.is_empty() {
            if gpus.iter().all(|g| g.unified_memory) {
                gpu_tdp_sum.max(45.0)
            } else {
                (gpu_tdp_sum * 0.85 + cpu_base_watts * 0.55 + 45.0).round()
            }
        } else {
            (cpu_base_watts + 45.0).round()
        };

        let electricity_usd_per_kwh = 0.18;
        let estimated_hourly_power_usd =
            ((estimated_load_watts / 1000.0) * electricity_usd_per_kwh * 100.0).round() / 100.0;
        let estimated_hourly_power_usd = estimated_hourly_power_usd.max(0.02);

        let (estimated_decode_tok_s, estimated_rig_usd, capability_tier, runnable_models_note) =
            synthesize_llm_capability(&gpus, total_vram_gb, ram_total_gb, logical_cores);

        let recommended_rig_label = if gpus.len() == 1 {
            let g = &gpus[0];
            if g.vram_gb > 0.0 {
                format!("1× {} ({:.0} GB)", short_gpu_name(&g.name), g.vram_gb)
            } else {
                short_gpu_name(&g.name)
            }
        } else if gpus.len() > 1 {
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

        Self {
            cpu_model,
            logical_cores,
            ram_total_gb,
            ram_available_gb,
            gpus,
            total_vram_gb,
            estimated_load_watts,
            electricity_usd_per_kwh,
            estimated_hourly_power_usd,
            estimated_decode_tok_s,
            estimated_rig_usd,
            recommended_rig_label,
            runnable_models_note,
            capability_tier,
        }
    }

    pub fn gpu_headline(&self) -> String {
        if self.gpus.is_empty() {
            "No discrete GPU detected (CPU inference mode)".to_owned()
        } else if self.gpus.len() == 1 {
            let g = &self.gpus[0];
            let mem_kind = if g.unified_memory {
                "unified Metal"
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
}

fn detect_cpu() -> (String, usize) {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/cpuinfo") {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim();
                    if key == "model name" || key == "Hardware" || key == "Model" {
                        let clean = v.trim();
                        if !clean.is_empty() {
                            return (clean.to_owned(), logical);
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(brand) = run_cmd_stdout("sysctl", &["-n", "machdep.cpu.brand_string"]) {
            if !brand.is_empty() {
                return (brand, logical);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(id) = std::env::var("PROCESSOR_IDENTIFIER") {
            if !id.trim().is_empty() {
                return (id.trim().to_owned(), logical);
            }
        }
    }

    (format!("{} ({logical} threads)", std::env::consts::ARCH), logical)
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

    (16.0, 8.0)
}

fn detect_gpus(cpu_model: &str, ram_total_gb: f64) -> Vec<DetectedGpu> {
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
            return gpus;
        }
    }

    // 2. Linux kernel NVIDIA driver procfs (works cleanly even without nvidia-smi in PATH).
    #[cfg(target_os = "linux")]
    {
        let nv_dir = Path::new("/proc/driver/nvidia/gpus");
        if let Ok(entries) = fs::read_dir(nv_dir) {
            let mut gpus = Vec::new();
            for entry in entries.flatten() {
                let info_path = entry.path().join("information");
                if let Ok(text) = fs::read_to_string(&info_path) {
                    for line in text.lines() {
                        if let Some(rest) = line.strip_prefix("Model:") {
                            let name = rest.trim();
                            if !name.is_empty() {
                                let (vram_gb, tdp_watts, _, _) = lookup_gpu_specs(name);
                                gpus.push(DetectedGpu {
                                    name: name.to_owned(),
                                    vram_gb,
                                    tdp_watts,
                                    unified_memory: false,
                                    detection_source: "/proc/driver/nvidia".to_owned(),
                                });
                            }
                        }
                    }
                }
            }
            if !gpus.is_empty() {
                return gpus;
            }
        }

        // 3. Linux DRM sysfs fallback (AMD ROCm/amdgpu, Intel Arc, or PCI ID lookup).
        let drm_dir = Path::new("/sys/class/drm");
        if let Ok(entries) = fs::read_dir(drm_dir) {
            let mut gpus = Vec::new();
            let mut seen_slots = std::collections::BTreeSet::new();
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().into_owned();
                if !fname.starts_with("card") || fname.contains('-') {
                    continue;
                }
                let dev = entry.path().join("device");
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
                        slot = v.trim().to_owned();
                    } else if let Some(v) = line.strip_prefix("DRIVER=") {
                        driver = v.trim().to_owned();
                    }
                }
                if !slot.is_empty() && !seen_slots.insert(slot) {
                    continue;
                }
                if pci_id.is_empty() {
                    continue;
                }
                let sys_vram_gb = fs::read_to_string(dev.join("mem_info_vram_total"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|b| (b as f64 / (1024.0 * 1024.0 * 1024.0)).round());
                let prod_name = fs::read_to_string(dev.join("product_name"))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());

                let (name, default_vram, tdp_w) = if let Some(p) = prod_name {
                    let (v, w, _, _) = lookup_gpu_specs(&p);
                    (p, v, w)
                } else if let Some((n, v, w)) = lookup_pci_gpu(&pci_id) {
                    (n.to_owned(), v, w)
                } else if pci_id.starts_with("10DE:") {
                    (format!("NVIDIA GPU ({pci_id})"), 12.0, 250.0)
                } else if pci_id.starts_with("1002:") {
                    (format!("AMD Radeon GPU ({pci_id})"), 16.0, 250.0)
                } else if pci_id.starts_with("8086:") && driver == "xe" {
                    (format!("Intel Arc GPU ({pci_id})"), 12.0, 180.0)
                } else {
                    continue;
                };
                gpus.push(DetectedGpu {
                    name,
                    vram_gb: sys_vram_gb.unwrap_or(default_vram),
                    tdp_watts: tdp_w,
                    unified_memory: false,
                    detection_source: "/sys/class/drm".to_owned(),
                });
            }
            if !gpus.is_empty() {
                return gpus;
            }
        }
    }

    // 4. Apple Silicon unified memory (Metal GPU shares ~75% of total RAM).
    let lower_cpu = cpu_model.to_ascii_lowercase();
    if lower_cpu.contains("apple m") {
        let usable_vram = (ram_total_gb * 0.75).round().max(8.0);
        let tdp = if lower_cpu.contains("ultra") {
            135.0
        } else if lower_cpu.contains("max") {
            85.0
        } else if lower_cpu.contains("pro") {
            55.0
        } else {
            32.0
        };
        return vec![DetectedGpu {
            name: format!("{} Integrated Metal GPU", cpu_model.trim()),
            vram_gb: usable_vram,
            tdp_watts: tdp,
            unified_memory: true,
            detection_source: "Apple Silicon unified memory".to_owned(),
        }];
    }

    Vec::new()
}

/// Returns `(vram_gb, tdp_watts, est_decode_tok_s, est_rig_usd)` for common GPUs.
fn lookup_gpu_specs(name: &str) -> (f64, f64, f64, f64) {
    let l = name.to_ascii_lowercase();
    const TABLE: &[(&[&str], f64, f64, f64, f64)] = &[
        (&["b200"], 192.0, 1000.0, 260.0, 35000.0),
        (&["h200"], 141.0, 700.0, 210.0, 32000.0),
        (&["h100"], 80.0, 700.0, 180.0, 28000.0),
        (&["mi300x"], 192.0, 750.0, 175.0, 18000.0),
        (&["a100", "80gb"], 80.0, 400.0, 130.0, 14000.0),
        (&["a100"], 40.0, 400.0, 115.0, 9000.0),
        (&["l40s", "l40"], 48.0, 350.0, 95.0, 8500.0),
        (&["rtx 6000 ada", "a6000"], 48.0, 300.0, 95.0, 6800.0),
        (&["rtx 5090"], 32.0, 575.0, 135.0, 2900.0),
        (&["rtx 5080"], 16.0, 360.0, 92.0, 1800.0),
        (&["rtx 4090"], 24.0, 450.0, 95.0, 2200.0),
        (&["rtx 4080"], 16.0, 320.0, 72.0, 1600.0),
        (&["rtx 4070 ti super"], 16.0, 285.0, 65.0, 1350.0),
        (&["rtx 4070"], 12.0, 200.0, 55.0, 1100.0),
        (&["rtx 4060 ti"], 16.0, 165.0, 42.0, 900.0),
        (&["rtx 3090"], 24.0, 350.0, 70.0, 1400.0),
        (&["rtx 3080"], 10.0, 320.0, 52.0, 1000.0),
        (&["rtx 3060"], 12.0, 170.0, 35.0, 700.0),
        (&["7900 xtx"], 24.0, 355.0, 68.0, 1400.0),
        (&["7900 xt"], 20.0, 315.0, 58.0, 1200.0),
        (&["m4 max", "m3 max", "m2 max"], 48.0, 85.0, 55.0, 3600.0),
        (&["m3 ultra", "m2 ultra"], 96.0, 135.0, 48.0, 5200.0),
    ];
    for &(needles, vram, tdp, tok_s, rig_usd) in TABLE {
        if needles.iter().all(|n| l.contains(n)) {
            return (vram, tdp, tok_s, rig_usd);
        }
    }
    (12.0, 220.0, 45.0, 1400.0)
}

fn lookup_pci_gpu(pci_id: &str) -> Option<(&'static str, f64, f64)> {
    match pci_id {
        "10DE:2B85" => Some(("NVIDIA GeForce RTX 5090", 32.0, 575.0)),
        "10DE:2684" => Some(("NVIDIA GeForce RTX 4090", 24.0, 450.0)),
        "10DE:2704" | "10DE:2702" => Some(("NVIDIA GeForce RTX 4080", 16.0, 320.0)),
        "10DE:2204" | "10DE:2208" => Some(("NVIDIA GeForce RTX 3090", 24.0, 350.0)),
        "10DE:2330" | "10DE:2331" => Some(("NVIDIA H100 80GB", 80.0, 700.0)),
        "10DE:20B0" | "10DE:20B2" => Some(("NVIDIA A100 80GB", 80.0, 400.0)),
        "10DE:26B9" => Some(("NVIDIA L40S 48GB", 48.0, 350.0)),
        "1002:744C" => Some(("AMD Radeon RX 7900 XTX", 24.0, 355.0)),
        _ => None,
    }
}

fn synthesize_llm_capability(
    gpus: &[DetectedGpu],
    total_vram_gb: f64,
    ram_total_gb: f64,
    logical_cores: usize,
) -> (f64, f64, String, String) {
    if gpus.is_empty() {
        let tok_s = ((logical_cores as f64) * 0.65).clamp(6.0, 22.0).round();
        let tier = "CPU-Only Inference".to_owned();
        let note = if ram_total_gb >= 64.0 {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 14B–32B Q4 in RAM (~{tok_s:.0} out/s via llama.cpp)")
        } else if ram_total_gb >= 24.0 {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 7B–14B Q4 in RAM (~{tok_s:.0} out/s via llama.cpp)")
        } else {
            format!("CPU-only ({ram_total_gb:.0} GB RAM) · Fits 3B–8B Q4 models (~{tok_s:.0} out/s)")
        };
        return (tok_s, 1200.0, tier, note);
    }

    let mut total_tok_s = 0.0_f64;
    let mut total_rig_usd = 0.0_f64;
    for (i, g) in gpus.iter().enumerate() {
        let (_, _, base_tok, base_usd) = lookup_gpu_specs(&g.name);
        // Multi-GPU scaling (~0.85× per additional card for tensor parallel overhead).
        total_tok_s += if i == 0 { base_tok } else { base_tok * 0.85 };
        total_rig_usd += if i == 0 { base_usd } else { base_usd * 0.72 };
    }

    let (tier, note) = if total_vram_gb >= 80.0 {
        (
            "Datacenter / Heavy Local".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 70B FP8 or 120B+ Q4 fully in GPU memory (~{total_tok_s:.0} out/s)"
            ),
        )
    } else if total_vram_gb >= 44.0 {
        (
            "Workstation Pro Local".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 70B Q4 or 32B Q8 fully in GPU memory (~{total_tok_s:.0} out/s)"
            ),
        )
    } else if total_vram_gb >= 22.0 {
        (
            "Enthusiast 24GB+ GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 14B–32B Q4 (e.g. Qwen3-32B, DeepSeek-R1-32B) 100% in VRAM (~{total_tok_s:.0} out/s)"
            ),
        )
    } else if total_vram_gb >= 14.0 {
        (
            "Mid-High 16GB GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 8B–14B Q4 fully in VRAM (~{total_tok_s:.0} out/s)"
            ),
        )
    } else {
        (
            "Entry Local GPU".to_owned(),
            format!(
                "{total_vram_gb:.0} GB VRAM · Fits 7B–9B Q4 models in VRAM (~{total_tok_s:.0} out/s)"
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
