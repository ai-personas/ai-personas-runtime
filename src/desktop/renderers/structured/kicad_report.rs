//! KiCad DRC / ERC `.rpt` violation report parser and virtualized layout cache.

use super::common::{contains_ignore_case, format_count, safe_prefix};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ViolationSeverity {
    Error,
    Warning,
    Unconnected,
    Info,
}

impl ViolationSeverity {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Unconnected => "UNCONNECTED",
            Self::Info => "INFO",
        }
    }
}

pub(super) struct KicadViolation {
    pub(super) code: String,
    pub(super) title: String,
    pub(super) severity: ViolationSeverity,
    pub(super) sheet: Option<String>,
    pub(super) rule: Option<String>,
    pub(super) locations: Vec<String>,
    pub(super) line: usize,
}

pub(super) struct KicadReport {
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) created: String,
    pub(super) violations: Vec<KicadViolation>,
    pub(super) errors: usize,
    pub(super) warnings: usize,
    pub(super) unconnected: usize,
}

pub(super) fn parse_kicad_report(text: &str) -> Option<KicadReport> {
    let head = safe_prefix(text, 2048);
    let head_lower = head.to_ascii_lowercase();
    let looks_kicad = head_lower.contains("drc report")
        || head_lower.contains("erc report")
        || (head_lower.contains("found ")
            && (head_lower.contains("drc violations") || head_lower.contains("unconnected")))
        || text.lines().take(80).any(|l| {
            let t = l.trim();
            t.starts_with('[') && t.contains("]: ")
        });
    if !looks_kicad {
        return None;
    }

    let mut kind = if head_lower.contains("erc report") {
        "ERC Report".to_owned()
    } else if head_lower.contains("drc report") {
        "DRC Report".to_owned()
    } else {
        "KiCad Report".to_owned()
    };
    let mut target = String::new();
    let mut created = String::new();
    let mut current_sheet: Option<String> = None;
    let mut in_unconnected_section = false;
    let mut violations: Vec<KicadViolation> = Vec::new();

    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("** ") && trimmed.ends_with(" **") && trimmed.len() > 6 {
            let inner = trimmed[3..trimmed.len() - 3].trim();
            let low = inner.to_ascii_lowercase();
            if let Some(rest) = inner
                .strip_prefix("Drc report for ")
                .or_else(|| inner.strip_prefix("DRC report for "))
            {
                kind = "DRC Report".to_owned();
                target = rest.trim().to_owned();
            } else if let Some(rest) = inner.strip_prefix("Created on ") {
                created = rest.trim().to_owned();
            } else if low.contains("unconnected") {
                in_unconnected_section = true;
            } else if low.contains("drc violations")
                || low.contains("footprint errors")
                || low.contains("end of report")
            {
                in_unconnected_section = false;
            }
            continue;
        }
        if trimmed.starts_with("ERC report") {
            kind = "ERC Report".to_owned();
            if let Some(inner) = trimmed
                .strip_prefix("ERC report")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                created = inner.trim_matches(['(', ')']).to_owned();
            }
            continue;
        }
        if let Some(sheet) = trimmed.strip_prefix("***** Sheet ") {
            current_sheet = Some(sheet.trim().to_owned());
            continue;
        }
        if trimmed.starts_with('[') {
            if let Some(close) = trimmed.find("]:") {
                let code = trimmed[1..close].trim().to_owned();
                let title = trimmed[close + 2..].trim().to_owned();
                let default_sev = if in_unconnected_section
                    || code.contains("unconnected")
                    || title.to_ascii_lowercase().contains("unconnected")
                {
                    ViolationSeverity::Unconnected
                } else {
                    ViolationSeverity::Warning
                };
                violations.push(KicadViolation {
                    code,
                    title,
                    severity: default_sev,
                    sheet: current_sheet.clone(),
                    rule: None,
                    locations: Vec::new(),
                    line: line_no,
                });
                continue;
            }
        }
        // Indented metadata lines belonging to the latest violation
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if let Some(last) = violations.last_mut() {
                let low = trimmed.to_ascii_lowercase();
                if let Some(rule_rest) = trimmed.strip_prefix("Rule:") {
                    last.rule = Some(rule_rest.trim().to_owned());
                    if last.severity != ViolationSeverity::Unconnected {
                        if low.contains("error") {
                            last.severity = ViolationSeverity::Error;
                        } else if low.contains("warning") {
                            last.severity = ViolationSeverity::Warning;
                        } else if low.contains("info") || low.contains("exclusion") {
                            last.severity = ViolationSeverity::Info;
                        }
                    }
                } else if let Some(sev_rest) = trimmed
                    .strip_prefix("Severity:")
                    .or_else(|| trimmed.strip_prefix(';'))
                {
                    let s_low = sev_rest.trim().to_ascii_lowercase();
                    if last.severity != ViolationSeverity::Unconnected {
                        if s_low.contains("error") {
                            last.severity = ViolationSeverity::Error;
                        } else if s_low.contains("warning") {
                            last.severity = ViolationSeverity::Warning;
                        } else if s_low.contains("info") || s_low.contains("ignore") {
                            last.severity = ViolationSeverity::Info;
                        }
                    }
                } else {
                    last.locations.push(trimmed.to_owned());
                }
            }
        }
    }

    let errors = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Error)
        .count();
    let warnings = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Warning)
        .count();
    let unconnected = violations
        .iter()
        .filter(|v| v.severity == ViolationSeverity::Unconnected)
        .count();

    Some(KicadReport {
        kind,
        target,
        created,
        violations,
        errors,
        warnings,
        unconnected,
    })
}

pub(super) struct KicadReportCache {
    pub(super) all_label: String,
    pub(super) err_label: String,
    pub(super) warn_label: String,
    pub(super) unconn_label: String,
    pub(super) filtered: Vec<usize>,
    pub(super) heights: Vec<f32>,
    pub(super) prefix_y: Vec<f32>,
    measured_width: f32,
    pub(super) prefix_dirty: bool,
}

impl KicadReportCache {
    pub(super) fn new(rep: &KicadReport) -> Self {
        let mut cache = Self {
            all_label: format!("All ({})", format_count(rep.violations.len())),
            err_label: format!("Errors ({})", format_count(rep.errors)),
            warn_label: format!("Warnings ({})", format_count(rep.warnings)),
            unconn_label: format!("Unconnected ({})", format_count(rep.unconnected)),
            filtered: Vec::with_capacity(rep.violations.len()),
            heights: Vec::new(),
            prefix_y: Vec::new(),
            measured_width: 0.0_f32,
            prefix_dirty: true,
        };
        cache.rebuild_filter(rep, None, "");
        cache
    }

    pub(super) fn rebuild_filter(
        &mut self,
        rep: &KicadReport,
        severity_filter: Option<ViolationSeverity>,
        needle_lower: &str,
    ) {
        self.filtered.clear();
        let filtering = !needle_lower.is_empty();
        for (idx, v) in rep.violations.iter().enumerate() {
            if let Some(sev) = severity_filter {
                if v.severity != sev {
                    continue;
                }
            }
            if filtering {
                let matched = contains_ignore_case(&v.code, needle_lower)
                    || contains_ignore_case(&v.title, needle_lower)
                    || v.rule
                        .as_deref()
                        .is_some_and(|r| contains_ignore_case(r, needle_lower))
                    || v.sheet
                        .as_deref()
                        .is_some_and(|s| contains_ignore_case(s, needle_lower))
                    || v.locations
                        .iter()
                        .any(|l| contains_ignore_case(l, needle_lower));
                if !matched {
                    continue;
                }
            }
            self.filtered.push(idx);
        }
        self.prefix_dirty = true;
    }

    pub(super) fn ensure_layout(&mut self, rep: &KicadReport, avail_w: f32, card_gap: f32) {
        if self.heights.len() != rep.violations.len()
            || (avail_w - self.measured_width).abs() > 1.0_f32
        {
            let inner_w = (avail_w - 26.0_f32).max(80.0_f32);
            self.heights.clear();
            self.heights.reserve(rep.violations.len());
            for v in &rep.violations {
                let title_lines = ((v.title.len() as f32 * 7.2_f32) / inner_w)
                    .ceil()
                    .max(1.0_f32);
                let rule_h = if v.rule.is_some() { 18.0_f32 } else { 0.0_f32 };
                let loc_h: f32 = v
                    .locations
                    .iter()
                    .map(|l| {
                        ((l.len() as f32 * 7.0_f32) / inner_w)
                            .ceil()
                            .max(1.0_f32)
                            * 16.0_f32
                            + 2.0_f32
                    })
                    .sum();
                let est = 46.0_f32 + title_lines * 17.0_f32 + rule_h + loc_h + card_gap;
                self.heights.push(est);
            }
            self.measured_width = avail_w;
            self.prefix_dirty = true;
        }
        if self.prefix_dirty || self.prefix_y.len() != self.filtered.len() + 1 {
            self.prefix_y.clear();
            self.prefix_y.reserve(self.filtered.len() + 1);
            let mut acc = 0.0_f32;
            self.prefix_y.push(acc);
            for &v_idx in &self.filtered {
                acc += self.heights[v_idx];
                self.prefix_y.push(acc);
            }
            self.prefix_dirty = false;
        }
    }
}
