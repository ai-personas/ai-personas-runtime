//! Creative Studio Observatory UI for the Live LLM API Tracker & Multi-Billing Economics Console.
//!
//! Signature visual instruments:
//! 1. Radial Instrument Cluster (Token Observatory + Optical Vernier 240° Cache Dial + Spend/Value Bridge with Burn-Rate Sparklines)
//! 2. Interactive 3-Column Sankey Flow Ribbon (`Account → Model → Purpose / Task`) with cubic Bézier curves
//! 3. Per-Persona Cost & Efficiency Constellation + Latency & Decode-Speed Micro-Histogram
//! 4. Clickable Daily Activity Strip + Real-Date Chronological Usage & Cache Efficiency Timeline
//! 5. Dedicated `Accounts & Purposes` Ledger + Live Hardware Vitals Telemetry Dock (`Economics & Hosting`)
use super::{
    hardware::{
        format_remote_accelerator, format_remote_memory, remote_hardware_tier_badge,
        RemoteAcceleratorKind,
    },
    pricing::{
        BillingMode, CloudCreditSource, CloudDeployedInstance, CreditKind, RateCard,
        BENCHMARK_RATE_PRESETS, CLOUD_CREDIT_TEMPLATES, CLOUD_GPU_PRESETS,
        COLAB_ACCELERATOR_PRESETS,
    },
    store::{
        fmt_relative_age, fmt_span, fmt_utc_date, fmt_utc_datetime, fmt_utc_datetime_sec,
        topbar_colab_hint, topbar_local_hint, FlowGraph, FlowNode, LatencyHistogram, MetricBucket,
        PersonaRow, TimeWindow, TrackerRollup, TrackerScope,
    },
    BreakdownKind, CallFilter, EconomicsSubTab, TopBarSummary, TrackerAction, TrackerController,
    TrackerTab,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText,
    Sense, Shape, Stroke, StrokeKind, TextWrapMode, Ui,
};
use std::{path::PathBuf, time::Duration};

// ───────────────────────────── Formatting Helpers ─────────────────────────────

pub fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1e6)
    } else if n >= 10_000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else if n >= 1_000 {
        format!("{:.2}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

pub fn fmt_usd(usd: f64) -> String {
    let abs = usd.abs();
    let sign = if usd < -1e-9 { "-" } else { "" };
    if abs >= 1000.0 {
        format!("{sign}${abs:.0}")
    } else if abs >= 10.0 {
        format!("{sign}${abs:.2}")
    } else if abs >= 0.10 {
        format!("{sign}${abs:.3}")
    } else if abs >= 0.0001 {
        format!("{sign}${abs:.4}")
    } else {
        "$0.00".to_owned()
    }
}

pub fn fmt_usd_rate(usd: f64) -> String {
    let abs = usd.abs();
    if abs >= 100.0 {
        format!("${usd:.0}")
    } else if abs >= 0.01 || abs == 0.0 {
        format!("${usd:.2}")
    } else if abs >= 0.001 {
        format!("${usd:.3}")
    } else {
        format!("${usd:.4}")
    }
}

fn fmt_tok_s(measured: Option<f64>, effective: Option<f64>) -> Option<String> {
    if let Some(m) = measured.filter(|v| v.is_finite() && *v > 0.0) {
        Some(format!("{m:.1} tok/s"))
    } else if let Some(e) = effective.filter(|v| v.is_finite() && *v > 0.0) {
        Some(format!("~{e:.1} out/s"))
    } else {
        None
    }
}

pub fn fmt_usd_short(usd: f64) -> String {
    let abs = usd.abs();
    let sign = if usd < -1e-9 { "-" } else { "" };
    if abs >= 1000.0 {
        format!("{sign}${:.1}K", abs / 1000.0)
    } else if abs >= 0.01 {
        format!("{sign}${abs:.2}")
    } else if abs > 0.0001 {
        format!("{sign}${abs:.3}")
    } else {
        "$0".to_owned()
    }
}

pub fn fmt_int(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn fmt_duration_ms(ms: u64) -> String {
    if ms >= 60_000 {
        format!("{:.1}m", ms as f64 / 60_000.0)
    } else if ms >= 1_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else {
        format!("{ms}ms")
    }
}

pub fn fmt_hours_human(hours: f64) -> String {
    if hours < 1.0 / 60.0 {
        format!("{:.0}s", (hours * 3600.0).max(0.0))
    } else if hours < 1.0 {
        format!("{:.0}m", hours * 60.0)
    } else {
        format!("{hours:.1}h")
    }
}

fn billing_color(mode: BillingMode, p: theme::Palette) -> Color32 {
    match mode {
        BillingMode::PayPerToken => p.amber,
        BillingMode::FreeApi => p.green,
        BillingMode::SubscriptionOAuth => p.purple,
        BillingMode::LocalSelfHosted => p.teal,
        BillingMode::CloudSelfHosted => p.blue,
        BillingMode::ColabCompute => p.blue,
    }
}

fn cache_color(ratio: f64, p: theme::Palette) -> Color32 {
    if ratio >= 0.50 {
        p.green
    } else if ratio >= 0.20 {
        p.teal
    } else if ratio > 0.0 {
        p.amber
    } else {
        p.muted
    }
}

fn badge(ui: &mut Ui, text: &str, tone: Color32, p: theme::Palette) -> egui::Response {
    let fill = p
        .panel
        .lerp_to_gamma(tone, if p.dark { 0.17 } else { 0.11 });
    let ink = p.ink_on(tone, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, tone.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(10.0)
                        .strong()
                        .color(ink),
                )
                .wrap_mode(TextWrapMode::Extend)
                .selectable(false),
            );
        })
        .response
}

fn section_card(p: theme::Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .shadow(p.shadow())
}

fn show_section_card<R>(
    ui: &mut Ui,
    p: theme::Palette,
    accent: Option<Color32>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let inner = section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add_contents(ui)
    });
    design::specimen_card_chrome(ui.painter(), inner.response.rect, 10.0, accent, p, p.dark);
    inner
}

fn show_instrument_card<R>(
    ui: &mut Ui,
    p: theme::Palette,
    accent: Option<Color32>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let inner = section_card(p)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        });
    design::specimen_card_chrome(ui.painter(), inner.response.rect, 10.0, accent, p, p.dark);
    inner
}

fn responsive_grid_4(ui: &mut Ui, count: usize, mut render: impl FnMut(&mut Ui, usize)) {
    let avail = ui.available_width();
    let cols = if avail >= 860.0 {
        4
    } else if avail >= 480.0 {
        2
    } else {
        1
    };
    if cols == 1 {
        for idx in 0..count {
            render(ui, idx);
            if idx + 1 < count {
                ui.add_space(6.0);
            }
        }
    } else {
        let mut idx = 0;
        while idx < count {
            let row_end = (idx + cols).min(count);
            ui.columns(cols, |columns| {
                for (c, item_idx) in (idx..row_end).enumerate() {
                    render(&mut columns[c], item_idx);
                }
            });
            idx = row_end;
            if idx < count {
                ui.add_space(6.0);
            }
        }
    }
}

fn responsive_two_col(
    ui: &mut Ui,
    min_two_col_width: f32,
    left: impl FnOnce(&mut Ui),
    right: impl FnOnce(&mut Ui),
) {
    if ui.available_width() >= min_two_col_width {
        ui.columns(2, |cols| {
            left(&mut cols[0]);
            right(&mut cols[1]);
        });
    } else {
        left(ui);
        ui.add_space(8.0);
        right(ui);
    }
}

fn responsive_two_col_mut<T>(
    ui: &mut Ui,
    state: &mut T,
    min_two_col_width: f32,
    left: impl FnOnce(&mut Ui, &mut T),
    right: impl FnOnce(&mut Ui, &mut T),
) {
    if ui.available_width() >= min_two_col_width {
        ui.columns(2, |cols| {
            left(&mut cols[0], state);
            right(&mut cols[1], state);
        });
    } else {
        left(ui, state);
        ui.add_space(8.0);
        right(ui, state);
    }
}

fn clip_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn clip_to_width(painter: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
    if max_w <= 8.0 || text.is_empty() {
        return String::new();
    }
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    if full.size().x <= max_w {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = if mid == 0 {
            "…".to_owned()
        } else {
            let head: String = chars[..mid].iter().collect();
            format!("{head}…")
        };
        let w = painter
            .layout_no_wrap(cand, font.clone(), Color32::WHITE)
            .size()
            .x;
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        String::new()
    } else {
        let head: String = chars[..lo].iter().collect();
        format!("{head}…")
    }
}

fn persona_hue(label: &str, p: theme::Palette) -> Color32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in label.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    let hues = [p.teal, p.accent, p.purple, p.blue, p.green, p.amber];
    hues[(h as usize) % hues.len()]
}

fn paint_micro_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    values: &[f64],
    secondary: Option<&[f64]>,
    primary_col: Color32,
    secondary_col: Color32,
    p: theme::Palette,
) {
    painter.rect_filled(rect, CornerRadius::same(4), p.plinth);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.85)),
        StrokeKind::Inside,
    );
    let pad_x = 4.0_f32;
    let pad_y = 3.0_f32;
    let uw = (rect.width() - pad_x * 2.0).max(1.0);
    let uh = (rect.height() - pad_y * 2.0).max(1.0);
    let base_y = rect.bottom() - pad_y;

    if values.is_empty() {
        painter.hline(
            (rect.left() + pad_x)..=(rect.right() - pad_x),
            base_y - 1.0,
            Stroke::new(0.8_f32, p.hairline),
        );
        return;
    }

    let mut max_v = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    if let Some(sec) = secondary {
        for &v in sec {
            if v.is_finite() && v > max_v {
                max_v = v;
            }
        }
    }
    if max_v <= 1e-12 {
        painter.hline(
            (rect.left() + pad_x)..=(rect.right() - pad_x),
            base_y - 1.0,
            Stroke::new(0.9_f32, primary_col.gamma_multiply(0.35)),
        );
        return;
    }

    let to_pts = |series: &[f64]| -> Vec<Pos2> {
        let n = series.len();
        if n == 1 {
            let v = series[0].max(0.0);
            let y = base_y - ((v / max_v).clamp(0.0, 1.0) as f32) * uh;
            return vec![pos2(rect.left() + pad_x, y), pos2(rect.right() - pad_x, y)];
        }
        series
            .iter()
            .enumerate()
            .map(|(i, &raw)| {
                let v = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
                let x = rect.left() + pad_x + (i as f32 / (n - 1) as f32) * uw;
                let y = base_y - ((v / max_v).clamp(0.0, 1.0) as f32) * uh;
                pos2(x, y)
            })
            .collect()
    };

    let pts = to_pts(values);
    let area_alpha = if p.dark { 0.22 } else { 0.16 };
    for pair in pts.windows(2) {
        let quad = vec![
            pair[0],
            pair[1],
            pos2(pair[1].x, base_y),
            pos2(pair[0].x, base_y),
        ];
        painter.add(Shape::convex_polygon(
            quad,
            primary_col.gamma_multiply(area_alpha),
            Stroke::NONE,
        ));
    }
    painter.add(Shape::line(
        pts.clone(),
        Stroke::new(1.35_f32, p.ink_on(primary_col, p.plinth)),
    ));
    if let Some(last) = pts.last().copied() {
        painter.circle_filled(last, 2.2, p.ink_on(primary_col, p.plinth));
    }

    if let Some(sec) = secondary {
        if !sec.is_empty() {
            let spts = to_pts(sec);
            painter.add(Shape::line(
                spts,
                Stroke::new(1.2_f32, p.ink_on(secondary_col, p.plinth).gamma_multiply(0.9)),
            ));
        }
    }
}

fn legend_dot(ui: &mut Ui, label: &str, col: Color32, p: theme::Palette) {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(10.0), p.muted);
    let w = (12.0 + galley.size().x).ceil();
    let h = galley.size().y.max(12.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter()
        .circle_filled(pos2(rect.left() + 3.5, rect.center().y), 3.0, col);
    ui.painter().galley(
        pos2(rect.left() + 11.0, rect.center().y - galley.size().y * 0.5),
        galley,
        p.muted,
    );
}

// ───────────────────────────── Always-Visible Top Bar Pill ─────────────────────────────

pub fn paint_topbar_pill(
    ui: &mut Ui,
    summary: &TopBarSummary,
    global_label: bool,
    compact: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    super::register_repaint_ctx(ui.ctx());
    let has_alert = summary.active_quota_alert.is_some();
    let local_hint = topbar_local_hint(global_label, summary.calls, summary.total_tokens);
    let colab_hint = topbar_colab_hint(global_label, summary.calls, summary.total_tokens);
    let is_local_only = local_hint.is_some_and(|h| h.local_only);
    let is_local_empty = local_hint.is_some_and(|h| h.local_configured_empty);
    let is_colab_only = colab_hint.as_ref().is_some_and(|h| h.colab_only);
    let is_colab_empty = colab_hint.as_ref().is_some_and(|h| h.colab_configured_empty);
    let tone = if has_alert {
        p.coral
    } else if summary.has_data && is_colab_only {
        p.blue
    } else if summary.has_data {
        p.teal
    } else if is_colab_empty {
        p.blue
    } else {
        p.muted
    };

    let text = if has_alert {
        if compact {
            format!("Quota alert · {}", compact_tokens(summary.total_tokens))
        } else {
            format!(
                "Quota alert · {} tok · ~{} eq",
                compact_tokens(summary.total_tokens),
                fmt_usd_short(summary.market_equiv_usd)
            )
        }
    } else if !summary.has_data {
        if is_colab_empty {
            if let Some(cu) = colab_hint.as_ref().and_then(|h| h.live_balance_cu) {
                if compact {
                    format!("Colab · {cu:.1} CU")
                } else {
                    format!("Colab · 0 tok · {cu:.1} CU")
                }
            } else if global_label {
                "Colab Tracker".to_owned()
            } else {
                "Colab · 0 tok".to_owned()
            }
        } else if is_local_empty {
            if global_label {
                "Local Tracker".to_owned()
            } else {
                "Local · 0 tok".to_owned()
            }
        } else if global_label {
            "API Tracker".to_owned()
        } else {
            "API · 0 tok".to_owned()
        }
    } else if compact {
        let prefix = if is_colab_only {
            "Colab · "
        } else if is_local_only {
            "Local · "
        } else if global_label {
            "API "
        } else {
            ""
        };
        if is_colab_only {
            if let Some(cu) = colab_hint.as_ref().and_then(|h| h.live_balance_cu) {
                format!("{prefix}{} · {cu:.1} CU", compact_tokens(summary.total_tokens))
            } else {
                format!(
                    "{prefix}{} · ~{}",
                    compact_tokens(summary.total_tokens),
                    fmt_usd_short(summary.market_equiv_usd)
                )
            }
        } else {
            format!(
                "{prefix}{} · ~{}",
                compact_tokens(summary.total_tokens),
                fmt_usd_short(summary.market_equiv_usd)
            )
        }
    } else {
        let prefix = if is_colab_only {
            "Colab · "
        } else if is_local_only {
            "Local · "
        } else if global_label {
            "API · "
        } else {
            ""
        };
        let cache_part = summary
            .cache_hit_pct
            .map(|pct| format!(" · {:.0}% cache", pct))
            .unwrap_or_default();
        let cost_part = if is_colab_only {
            if let Some(h) = &colab_hint {
                if let Some(bal) = h.live_balance_cu {
                    format!(
                        "{bal:.1} CU left · ~{} eq",
                        fmt_usd_short(summary.market_equiv_usd)
                    )
                } else if h.estimated_cu_burned > 0.005 {
                    format!(
                        "~{:.2} CU · ~{} eq",
                        h.estimated_cu_burned,
                        fmt_usd_short(summary.market_equiv_usd)
                    )
                } else {
                    format!("~{} eq", fmt_usd_short(summary.market_equiv_usd))
                }
            } else {
                format!("~{} eq", fmt_usd_short(summary.market_equiv_usd))
            }
        } else if summary.actual_usd > 0.0005
            && (summary.actual_usd - summary.market_equiv_usd).abs() < 0.01
        {
            fmt_usd_short(summary.actual_usd)
        } else {
            format!(
                "{} / ~{} eq",
                fmt_usd_short(summary.actual_usd),
                fmt_usd_short(summary.market_equiv_usd)
            )
        };
        format!(
            "{prefix}{} tok{cache_part} · {cost_part}",
            compact_tokens(summary.total_tokens)
        )
    };

    let fill = if has_alert {
        p.panel
            .lerp_to_gamma(p.coral, if dark { 0.22 } else { 0.14 })
    } else if summary.has_data && is_colab_only {
        p.panel
            .lerp_to_gamma(p.blue, if dark { 0.14 } else { 0.09 })
    } else if summary.has_data {
        p.panel
            .lerp_to_gamma(p.teal, if dark { 0.10 } else { 0.07 })
    } else {
        p.field
    };
    let border = if has_alert {
        p.coral.gamma_multiply(0.72)
    } else if summary.has_data && is_colab_only {
        p.blue.gamma_multiply(0.55)
    } else if summary.has_data {
        p.teal.gamma_multiply(0.45)
    } else {
        p.border
    };

    let label_for_a11y = text.clone();
    let measure_galley = ui
        .painter()
        .layout_no_wrap(text.clone(), FontId::monospace(11.0), p.text);
    let w = (measure_galley.size().x + 28.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            label_for_a11y.clone(),
        )
    });
    let bg = if resp.hovered() {
        fill.lerp_to_gamma(p.hover, 0.45)
    } else {
        fill
    };
    let ink = if has_alert {
        p.ink_on(p.coral, bg)
    } else if summary.has_data {
        p.ink_on(p.text, bg)
    } else {
        p.ink_on(p.muted, bg)
    };
    let dot_col = p.ink_on(if has_alert { p.coral } else { tone }, bg);
    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::monospace(11.0), ink);
    ui.painter().rect(
        rect,
        CornerRadius::same(11),
        bg,
        Stroke::new(if has_alert { 1.15_f32 } else { 0.85_f32 }, border),
        StrokeKind::Inside,
    );
    let dot_c = pos2(rect.left() + 11.0, rect.center().y);
    if has_alert {
        ui.painter().circle_stroke(
            dot_c,
            5.4,
            Stroke::new(1.15_f32, dot_col.gamma_multiply(0.85)),
        );
    }
    ui.painter().circle_filled(dot_c, 3.2, dot_col);
    ui.painter().galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );

    let title = if is_colab_only || is_colab_empty {
        "Live Google Colab CLI Tracker"
    } else if is_local_only || is_local_empty {
        "Live Local LLM Tracker"
    } else {
        "Live LLM API Tracker"
    };
    let mut tip = format!(
        "{title} ({} calls)\nTokens: {}\nActual paid: {}\nCommercial API market value: ~{}",
        fmt_int(summary.calls),
        fmt_int(summary.total_tokens),
        fmt_usd(summary.actual_usd),
        fmt_usd(summary.market_equiv_usd),
    );
    if is_colab_only || is_colab_empty {
        if let Some(h) = &colab_hint {
            if let Some(accel) = &h.accelerator_label {
                tip.push_str(&format!("\nColab runtime: {accel}"));
            }
            if h.estimated_cu_burned > 0.001 {
                tip.push_str(&format!(
                    "\nEstimated Colab CU burned: ~{:.2} CU",
                    h.estimated_cu_burned
                ));
            }
            if let Some(bal) = h.live_balance_cu {
                tip.push_str(&format!("\nLive Colab CU balance: {bal:.1} CU"));
            }
            if let Some(rate) = h
                .live_consumption_rate_hourly
                .filter(|r| r.is_finite() && *r > 0.0)
            {
                tip.push_str(&format!("\nLive Colab burn rate: {rate:.2} CU/hr"));
            }
            if let Some(tps) = h.colab_tok_s {
                tip.push_str(&format!("\nColab throughput: {tps:.1} tok/s"));
            }
        }
    }
    if is_local_only {
        if let Some(h) = local_hint {
            tip.push_str(&format!(
                "\nEstimated local electricity: {}",
                fmt_usd(h.local_power_usd)
            ));
            if let Some(tps) = h.local_tok_s {
                tip.push_str(&format!("\nLocal throughput: {tps:.1} tok/s"));
            }
        }
    }
    if let Some(pct) = summary.cache_hit_pct {
        tip.push_str(&format!("\nPrompt cache hit: {pct:.1}%"));
    }
    if !is_colab_only && !is_colab_empty {
        if let Some((used, cap, hit)) = summary.free_reqs_today {
            let note = if hit && used < cap {
                format!("{cap}/{cap} DAILY CAP REACHED ({used} logged here · resets 00:00 UTC)")
            } else if hit {
                format!("{cap}+/{cap} DAILY CAP REACHED (resets 00:00 UTC)")
            } else {
                format!("{used}/{cap}")
            };
            tip.push_str(&format!("\nOpenRouter free tier today (UTC): {note}"));
        }
    }
    if let Some(alert) = &summary.active_quota_alert {
        let prov = summary
            .active_quota_provider
            .as_deref()
            .unwrap_or("Account");
        tip.push_str(&format!("\n\nACTIVE QUOTA ALERT ({prov}):\n{alert}"));
    }
    tip.push_str("\n\nClick to inspect Accounts, Purposes, Timelines & Economics");

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

// ───────────────────────────── Full Observatory Console ─────────────────────────────

pub fn show_console(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    has_workspace_context: bool,
    has_audit_tab: bool,
) -> (Vec<TrackerAction>, bool) {
    ctrl.bind_repaint_ctx(ui.ctx());
    let p = theme::palette(ui);
    let mut actions = Vec::new();

    let quota_incident_count = ctrl
        .rollup
        .as_ref()
        .map(|r| r.total.rate_limited_429.max(r.total.quota_hits))
        .unwrap_or(0);
    let acct_count = ctrl
        .rollup
        .as_ref()
        .map(|r| r.accounts.len())
        .unwrap_or(0);
    let active_quota_now = ctrl
        .rollup
        .as_ref()
        .is_some_and(|r| r.quota_alerts.iter().any(|a| a.active_now));

    if ctrl.tab == TrackerTab::Audit && (!has_workspace_context || !has_audit_tab) {
        ctrl.tab = TrackerTab::Overview;
    }

    // Layer 1: Unified Primary Navigation (`design::segmented_tabs`) + Compact Right Actions
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        let acct_badge = (acct_count > 0).then_some(acct_count);
        let calls_badge = (quota_incident_count > 0).then_some(quota_incident_count as usize);
        let tabs: Vec<(TrackerTab, &str, Option<usize>)> = if has_workspace_context && has_audit_tab
        {
            vec![
                (TrackerTab::Overview, "Observatory", None),
                (TrackerTab::Accounts, "Accounts", acct_badge),
                (TrackerTab::Breakdown, "Breakdown", None),
                (TrackerTab::Economics, "Economics", None),
                (TrackerTab::Calls, "Calls", calls_badge),
                (TrackerTab::Audit, "Receipt Audit", None),
            ]
        } else {
            vec![
                (TrackerTab::Overview, "Observatory", None),
                (TrackerTab::Accounts, "Accounts", acct_badge),
                (TrackerTab::Breakdown, "Breakdown", None),
                (TrackerTab::Economics, "Economics", None),
                (TrackerTab::Calls, "Calls", calls_badge),
            ]
        };
        let active_tone = if ctrl.tab == TrackerTab::Calls && active_quota_now {
            Some(p.coral)
        } else {
            Some(p.accent)
        };
        if design::segmented_tabs(
            ui,
            "llm-tracker-primary-tabs",
            &mut ctrl.tab,
            &tabs,
            active_tone,
        ) {
            ui.ctx().request_repaint();
        }
        if active_quota_now {
            badge(ui, "429 ACTIVE", p.coral, p);
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if theme::ghost_btn(ui, "Refresh")
                .on_hover_text("Reload SQLite telemetry, live market pricing, and provider quota")
                .clicked()
            {
                ctrl.force_refresh();
            }
            if has_workspace_context
                && theme::tinted_btn(ui, "Provider settings", p.accent)
                    .on_hover_text("Switch provider, API key, or per-persona model")
                    .clicked()
            {
                actions.push(TrackerAction::OpenConnectionSettings);
            }
            let cat_count = ctrl.catalog.models.len();
            let cat_text = if cat_count > 0 {
                format!("{cat_count} live rates")
            } else {
                "Built-in rates".to_owned()
            };
            badge(
                ui,
                &cat_text,
                if cat_count > 0 { p.teal } else { p.muted },
                p,
            )
            .on_hover_text("Live commercial API pricing catalogue used for market-equivalent value.");
        });
    });

    ui.add_space(6.0);

    // Layer 2: Single Hairline Scope + Time Window + Provenance Strip
    let rollup_opt = ctrl.rollup.clone();
    show_unified_context_strip(ui, ctrl, rollup_opt.as_deref(), p);
    ui.add_space(8.0);

    if ctrl.tab == TrackerTab::Audit {
        if matches!(ctrl.scope, TrackerScope::Global) {
            if let Some(ws) = ctrl.current_workspace() {
                let ws_name = ws
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("active workspace");
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8_f32, p.border))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!(
                                "Scope note: Verified reasoning receipts below audit the active workspace ({ws_name}). Use Observatory, Accounts, or Breakdown for multi-studio Global totals."
                            ))
                            .size(10.5)
                            .color(p.muted),
                        );
                    });
                ui.add_space(6.0);
            }
        }
        return (actions, true);
    }

    let Some(rollup) = rollup_opt else {
        ui.add_space(16.0);
        design::state_card(
            ui,
            design::StateKind::Loading,
            "Scanning workspace LLM telemetry",
            "Reading SQLite invocations, normalizing prompt cache accounting, and resolving commercial rates in the background…",
            |_| {},
        );
        return (actions, false);
    };

    egui::ScrollArea::vertical()
        .id_salt(("llm-tracker-body", ctrl.tab as u8))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            match ctrl.tab {
                TrackerTab::Overview => {
                    show_observatory_tab(ui, ctrl, &rollup, has_workspace_context, p, &mut actions);
                }
                TrackerTab::Accounts => {
                    show_accounts_and_purposes_tab(ui, ctrl, &rollup, p);
                }
                TrackerTab::Breakdown => {
                    show_breakdown_tab(ui, ctrl, &rollup, p, &mut actions);
                }
                TrackerTab::Economics => {
                    show_economics_tab(ui, ctrl, &rollup, p);
                }
                TrackerTab::Calls => {
                    show_calls_tab(ui, ctrl, &rollup, p);
                }
                TrackerTab::Audit => {}
            }
            ui.add_space(16.0);
        });

    (actions, false)
}

fn show_unified_context_strip(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    rollup: Option<&TrackerRollup>,
    p: theme::Palette,
) {
    let strip_fill = if p.dark { p.plinth } else { p.header };
    egui::Frame::new()
        .fill(strip_fill)
        .stroke(Stroke::new(0.85_f32, p.hairline))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 5.0);

                if let Some(cur_ws) = ctrl.current_workspace().map(PathBuf::from) {
                    let is_task = matches!(ctrl.scope, TrackerScope::Task { .. });
                    let is_ws = matches!(ctrl.scope, TrackerScope::Workspace(_));
                    let is_global = matches!(ctrl.scope, TrackerScope::Global);

                    if scope_chip(ui, "This task", is_task, p) && !is_task {
                        let wid = ctrl
                            .current_work()
                            .map(ToOwned::to_owned)
                            .or_else(|| {
                                ctrl.workspaces
                                    .iter()
                                    .find(|w| w.dir == cur_ws)
                                    .and_then(|w| w.works.keys().next().cloned())
                            })
                            .unwrap_or_default();
                        ctrl.scope = TrackerScope::Task {
                            workspace: cur_ws.clone(),
                            work_id: wid,
                        };
                        ctrl.recompute();
                    }
                    if scope_chip(ui, "Workspace", is_ws, p) && !is_ws {
                        ctrl.scope = TrackerScope::Workspace(cur_ws.clone());
                        ctrl.recompute();
                    }
                    if scope_chip(
                        ui,
                        &format!("Global ({})", ctrl.workspaces.len().max(1)),
                        is_global,
                        p,
                    ) && !is_global
                    {
                        ctrl.scope = TrackerScope::Global;
                        ctrl.recompute();
                    }

                    if let TrackerScope::Task {
                        workspace: ref ws_dir,
                        work_id: ref mut selected_wid,
                    } = ctrl.scope
                    {
                        if let Some(ws) = ctrl.workspaces.iter().find(|w| &w.dir == ws_dir) {
                            if ws.works.len() > 1 {
                                let current_label = ws
                                    .works
                                    .get(selected_wid)
                                    .map(|w| clip_str(&w.title, 28))
                                    .unwrap_or_else(|| "Select task".to_owned());
                                let mut next_wid = None;
                                egui::ComboBox::from_id_salt("llm-tracker-task-picker")
                                    .selected_text(RichText::new(current_label).size(11.0))
                                    .width(190.0)
                                    .show_ui(ui, |ui| {
                                        for (wid, meta) in &ws.works {
                                            if ui
                                                .selectable_label(
                                                    wid == selected_wid,
                                                    clip_str(&meta.title, 44),
                                                )
                                                .clicked()
                                            {
                                                next_wid = Some(wid.clone());
                                            }
                                        }
                                    });
                                if let Some(wid) = next_wid {
                                    *selected_wid = wid;
                                    ctrl.recompute();
                                }
                            }
                        }
                    }
                } else {
                    badge(
                        ui,
                        &format!("GLOBAL · {} WORKSPACES", ctrl.workspaces.len()),
                        p.accent,
                        p,
                    );
                }

                ui.separator();

                for &w in &TimeWindow::ALL {
                    if scope_chip(ui, w.label(), ctrl.window == w, p) && ctrl.window != w {
                        ctrl.window = w;
                        ctrl.filter_day_utc = None;
                        ctrl.recompute();
                    }
                }

                if let Some(r) = rollup {
                    ui.separator();
                    let now = super::pricing::now_unix();
                    let span = fmt_span(r.first_call_unix, r.last_call_unix);
                    let last_age = if r.last_call_unix > 0 {
                        format!(" · last {}", fmt_relative_age(r.last_call_unix, now))
                    } else {
                        String::new()
                    };
                    let accts_n = r.accounts.len();
                    let tasks_n = r.tasks.len();
                    ui.label(
                        RichText::new(format!(
                            "{span}{last_age} · {} compute · {accts_n} {} · {tasks_n} {}",
                            fmt_hours_human(r.active_runtime_hours),
                            if accts_n == 1 { "acct" } else { "accts" },
                            if tasks_n == 1 { "task" } else { "tasks" },
                        ))
                        .monospace()
                        .size(10.0)
                        .color(p.ink_on(p.muted, strip_fill)),
                    );

                    if let Some(fa) = ctrl.filter_account.clone() {
                        let label = r
                            .accounts
                            .iter()
                            .find(|a| a.account_key == fa)
                            .map(|a| a.display_name.clone())
                            .unwrap_or(fa);
                        let chip_fill = p.panel.lerp_to_gamma(p.purple, if p.dark { 0.24 } else { 0.14 });
                        let chip_ink = p.ink_on(p.purple, chip_fill);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Account: {} ×", clip_str(&label, 24)))
                                        .monospace()
                                        .size(10.0)
                                        .color(chip_ink),
                                )
                                .fill(chip_fill)
                                .stroke(Stroke::new(0.85_f32, p.border_for(p.purple)))
                                .corner_radius(CornerRadius::same(7)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Click to clear account filter")
                            .clicked()
                        {
                            ctrl.filter_account = None;
                            ctrl.recompute();
                        }
                    }
                    if let Some(day_u) = ctrl.filter_day_utc {
                        let chip_fill = p.panel.lerp_to_gamma(p.teal, if p.dark { 0.24 } else { 0.14 });
                        let chip_ink = p.ink_on(p.teal, chip_fill);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Day: {} ×", fmt_utc_date(day_u)))
                                        .monospace()
                                        .size(10.0)
                                        .color(chip_ink),
                                )
                                .fill(chip_fill)
                                .stroke(Stroke::new(0.85_f32, p.border_for(p.teal)))
                                .corner_radius(CornerRadius::same(7)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Click to clear calendar day filter")
                            .clicked()
                        {
                            ctrl.filter_day_utc = None;
                            ctrl.recompute();
                        }
                    }
                }
            });
        });
}

fn scope_chip(ui: &mut Ui, label: &str, selected: bool, p: theme::Palette) -> bool {
    let fill = if selected { p.selection } else { p.field };
    let ink = if selected {
        p.ink_on(p.text, fill)
    } else {
        p.ink_on(p.muted, fill)
    };
    let border = if selected { p.border_for(p.accent) } else { p.border };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.0).color(ink))
            .fill(fill)
            .stroke(Stroke::new(if selected { 1.0_f32 } else { 0.75_f32 }, border))
            .corner_radius(CornerRadius::same(6))
            .min_size(vec2(0.0, 22.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
}

// ───────────────────────────── Tab 1: Observatory (Creative Centerpiece!) ─────────────────────────────

fn show_observatory_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    has_workspace_context: bool,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
    // 1. Live Provider Quota / Account Alert Strip (with clear Free-tier vs Credits vs Colab CU wording!)
    let active_alerts: Vec<_> = r.quota_alerts.iter().filter(|a| a.active_now).collect();
    let show_openrouter_quota = r.openrouter_free.is_some()
        && (matches!(ctrl.scope, TrackerScope::Global)
            || r.accounts
                .iter()
                .any(|a| a.provider_label.to_ascii_lowercase().contains("openrouter")));
    let scope_has_colab_ws = ctrl.workspaces.iter().any(|w| {
        w.is_colab_cli_configured
            && match &ctrl.scope {
                TrackerScope::Global => true,
                TrackerScope::Workspace(dir) => &w.dir == dir,
                TrackerScope::Task { workspace, .. } => &w.dir == workspace,
            }
    });
    let show_colab_quota = r.colab_summary.calls > 0
        || r.accounts
            .iter()
            .any(|a| a.billing_mode == BillingMode::ColabCompute)
        || scope_has_colab_ws
        || (matches!(ctrl.scope, TrackerScope::Global)
            && (r.colab_summary.live_balance_cu.is_some() || ctrl.has_colab_workspace()));
    if !active_alerts.is_empty() || show_openrouter_quota || show_colab_quota {
        show_quota_strip(
            ui,
            ctrl,
            r,
            &active_alerts,
            show_openrouter_quota,
            show_colab_quota,
            has_workspace_context,
            p,
            actions,
        );
        ui.add_space(10.0);
    }

    // 2. SIGNATURE VISUAL #1: Radial Instrument Cluster (Token Observatory + Vernier 240° Cache Dial + Spend/Value Bridge)
    show_radial_instrument_cluster(ui, ctrl, r, p);
    ui.add_space(10.0);

    // 3. SIGNATURE VISUAL #2: Interactive 3-Column Sankey Flow Ribbon (`ACCOUNT → MODEL → PURPOSE`)
    show_sankey_flow_ribbon_card(ui, ctrl, &r.flow, p);
    ui.add_space(10.0);

    // 4. SIGNATURE VISUALS #3 & #4: Per-Persona Cost Constellation + Latency & Decode-Speed Histogram
    let has_constellation = !r.personas.is_empty();
    let has_latency = r.latency_hist.sample_count > 0;
    if has_constellation && has_latency {
        responsive_two_col(
            ui,
            840.0,
            |ui| show_persona_constellation_card(ui, ctrl, &r.personas, p),
            |ui| show_latency_histogram_card(ui, &r.latency_hist, p),
        );
        ui.add_space(10.0);
    } else if has_constellation {
        show_persona_constellation_card(ui, ctrl, &r.personas, p);
        ui.add_space(10.0);
    } else if has_latency {
        show_latency_histogram_card(ui, &r.latency_hist, p);
        ui.add_space(10.0);
    }

    // 5. Clickable Daily Calendar Strip + Real-Date Chronological Timeline
    show_daily_and_timeline_card(ui, ctrl, r, p);
    ui.add_space(10.0);

    // 6. Spend vs. Market API Equivalent Comparison & Call Composition
    responsive_two_col_mut(
        ui,
        ctrl,
        780.0,
        |ui, ctrl| show_economics_comparison_card(ui, ctrl, r, p),
        |ui, ctrl| show_billing_mix_compact_card(ui, ctrl, r, p),
    );
}

fn colab_cu_balance_tone(bal: f64, is_free_plan: bool, p: theme::Palette) -> Color32 {
    if is_free_plan {
        if bal > 0.0 {
            p.blue
        } else {
            p.muted
        }
    } else if bal <= 2.0 {
        p.coral
    } else if bal <= 15.0 {
        p.amber
    } else {
        p.blue
    }
}

fn colab_live_status_badge(
    live: &super::ColabLiveSnapshot,
    p: theme::Palette,
) -> (&'static str, Color32) {
    if !live.cli_available {
        ("Colab CLI not installed", p.amber)
    } else if !live.connected {
        let lower = live.status_summary.to_ascii_lowercase();
        if lower.contains("missing required scope") {
            ("Colab CLI scopes incomplete", p.amber)
        } else if lower.contains("auth error") {
            ("Colab CLI auth error", p.coral)
        } else {
            ("Colab CLI signed out", p.amber)
        }
    } else {
        ("CU balance unavailable", p.muted)
    }
}

#[allow(clippy::too_many_arguments)]
fn show_quota_strip(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    active_alerts: &[&super::store::QuotaAlert],
    show_openrouter_quota: bool,
    show_colab_quota: bool,
    has_workspace_context: bool,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
    let has_active = !active_alerts.is_empty();
    let strip_accent = if has_active {
        p.coral
    } else if show_colab_quota && !show_openrouter_quota {
        p.blue
    } else {
        p.teal
    };
    let bg = if has_active {
        p.panel
            .lerp_to_gamma(p.coral, if p.dark { 0.13 } else { 0.08 })
    } else {
        p.panel
            .lerp_to_gamma(strip_accent, if p.dark { 0.08 } else { 0.05 })
    };
    let border = if has_active {
        p.coral.gamma_multiply(0.60)
    } else {
        p.border
    };

    let inner = egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for alert in active_alerts {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let alert_badge = if alert.is_daily_free_limit {
                        format!("DAILY FREE QUOTA HIT · HTTP {}", alert.http_status)
                    } else if alert.is_quota_exhausted {
                        if alert.http_status == 0 {
                            "COLAB QUOTA EXHAUSTED".to_owned()
                        } else {
                            format!("QUOTA EXHAUSTED · HTTP {}", alert.http_status)
                        }
                    } else if alert.is_colab_disconnect {
                        if alert.http_status > 0 {
                            format!("COLAB RUNTIME DISCONNECTED · HTTP {}", alert.http_status)
                        } else {
                            "COLAB RUNTIME DISCONNECTED".to_owned()
                        }
                    } else if alert.http_status == 0 {
                        "COLAB RUNTIME DISCONNECTED".to_owned()
                    } else {
                        format!("RATE LIMITED · HTTP {}", alert.http_status)
                    };
                    badge(ui, &alert_badge, p.coral, p);
                    let hits_str = if alert.models_count > 1 {
                        format!("{}× across {} models", alert.total_hits, alert.models_count)
                    } else {
                        format!("{}×", alert.total_hits)
                    };
                    ui.label(
                        RichText::new(format!(
                            "{}  ·  {}  ·  on {} ({hits_str})",
                            alert.account_display,
                            alert.model,
                            fmt_utc_datetime(alert.last_seen_unix),
                        ))
                        .strong()
                        .size(12.0)
                        .color(p.text),
                    );
                    if has_workspace_context {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::primary_btn(ui, "Switch provider / model →").clicked() {
                                actions.push(TrackerAction::OpenConnectionSettings);
                            }
                        });
                    }
                });
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!(
                        "Purpose: {}  —  {}",
                        clip_str(&alert.work_title, 48),
                        clip_str(&alert.message, 140)
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.ink_on(p.coral, bg)),
                );
                if let Some(rl) = &alert.rate_limit {
                    ui.add_space(3.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(rem) = &rl.remaining_requests {
                            let lim = rl.limit_requests.as_deref().unwrap_or("?");
                            badge(ui, &format!("Reqs left: {rem}/{lim}"), p.amber, p);
                        }
                        if let Some(rem) = &rl.remaining_tokens {
                            let lim = rl.limit_tokens.as_deref().unwrap_or("?");
                            badge(ui, &format!("Toks left: {rem}/{lim}"), p.amber, p);
                        }
                        if let Some(ra) = &rl.retry_after {
                            badge(ui, &format!("Retry-After: {ra}"), p.coral, p);
                        }
                        if let Some(rs) = &rl.reset_requests {
                            badge(ui, &format!("Reset: {rs}"), p.muted, p);
                        }
                    });
                }
                ui.add_space(5.0);
            }

            if let Some(or) = show_openrouter_quota
                .then_some(r.openrouter_free.as_ref())
                .flatten()
            {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let hit = or.daily_limit_hit_today || or.requests_today_utc >= or.daily_cap;
                    let ratio = if or.daily_cap > 0 {
                        (or.requests_today_utc as f32 / or.daily_cap as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let bar_tone = if hit {
                        p.coral
                    } else if ratio >= 0.80 {
                        p.amber
                    } else {
                        p.green
                    };
                    let key_tag = or
                        .key_quota
                        .as_ref()
                        .and_then(|k| k.label.as_deref())
                        .map(|l| format!("OpenRouter ({l})"))
                        .unwrap_or_else(|| "OpenRouter".to_owned());
                    ui.label(
                        RichText::new(format!("{key_tag} · Today UTC"))
                            .strong()
                            .size(11.5)
                            .color(p.text),
                    );
                    let display_reqs = if hit && or.requests_today_utc > or.daily_cap {
                        format!(
                            "{0}+ / {0} free reqs · EXHAUSTED (resets 00:00 UTC)",
                            or.daily_cap
                        )
                    } else if hit && or.requests_today_utc < or.daily_cap {
                        format!(
                            "{0} / {0} daily cap EXHAUSTED ({1} logged here · resets 00:00 UTC)",
                            or.daily_cap, or.requests_today_utc
                        )
                    } else if hit {
                        format!(
                            "{0} / {0} free reqs · EXHAUSTED (resets 00:00 UTC)",
                            or.daily_cap
                        )
                    } else {
                        format!(
                            "{} / {} free reqs used today",
                            or.requests_today_utc, or.daily_cap
                        )
                    };
                    badge(ui, &display_reqs, bar_tone, p);

                    if let Some(kq) = &or.key_quota {
                        if kq.is_free_tier {
                            let cap_note = kq
                                .limit_usd
                                .map(|lim| format!("Free tier ($0 credits · {} key spend cap)", fmt_usd_short(lim)))
                                .unwrap_or_else(|| "Free tier ($0 deposited credits)".to_owned());
                            badge(ui, &cap_note, p.amber, p).on_hover_text(
                                "OpenRouter free-tier accounts have $0 deposited credits (50 free-model requests/day). Any key limit shown is a safety spend cap, not cash credit.",
                            );
                        } else {
                            if let Some(rem) = kq.limit_remaining_usd {
                                badge(ui, &format!("Credits left: {}", fmt_usd(rem)), p.teal, p);
                            }
                            if kq.usage_usd > 0.0 {
                                badge(
                                    ui,
                                    &format!(
                                        "Billed: {} ({} today)",
                                        fmt_usd(kq.usage_usd),
                                        fmt_usd(kq.usage_daily_usd)
                                    ),
                                    p.muted,
                                    p,
                                );
                            }
                        }
                    }
                    if or.all_key_quotas.len() > 1 {
                        badge(
                            ui,
                            &format!("{} OpenRouter keys tracked", or.all_key_quotas.len()),
                            p.muted,
                            p,
                        );
                    }
                });
                ui.add_space(4.0);
                let bar_w = ui.available_width().max(60.0);
                let (rect, _) = ui.allocate_exact_size(vec2(bar_w, 6.0), Sense::hover());
                let fill_ratio = if or.daily_limit_hit_today {
                    1.0
                } else if or.daily_cap > 0 {
                    (or.requests_today_utc as f32 / or.daily_cap as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let bar_tone = if or.daily_limit_hit_today || fill_ratio >= 0.99 {
                    p.coral
                } else if fill_ratio >= 0.80 {
                    p.amber
                } else {
                    p.green
                };
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(3), p.plinth);
                if fill_ratio > 0.0 {
                    ui.painter().rect_filled(
                        Rect::from_min_size(rect.min, vec2(rect.width() * fill_ratio, rect.height())),
                        CornerRadius::same(3),
                        bar_tone,
                    );
                }
            }

            if show_colab_quota {
                if show_openrouter_quota {
                    ui.add_space(8.0);
                }
                let colab = &r.colab_summary;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    badge(ui, BillingMode::ColabCompute.short_badge(), p.blue, p);
                    let acct_hdr = match &colab.live_account_email {
                        Some(email) => format!("Google Colab ({email})"),
                        None => "Google Colab CLI".to_owned(),
                    };
                    ui.label(RichText::new(acct_hdr).strong().size(11.5).color(p.text));
                    if let Some(plan_lbl) = &colab.plan_label {
                        if !plan_lbl.eq_ignore_ascii_case("google colab cli") {
                            badge(ui, plan_lbl, p.purple, p);
                        }
                    }
                    let colab_is_free = colab.plan_monthly_usd.is_some_and(|m| m <= 0.0);
                    if let Some(bal) = colab.live_balance_cu {
                        let tone = colab_cu_balance_tone(bal, colab_is_free, p);
                        let bal_txt = match colab.included_monthly_cu.filter(|&v| v > 0.0) {
                            Some(inc) => format!("{bal:.1} / {inc:.0} CU left"),
                            None => format!("{bal:.1} CU balance"),
                        };
                        badge(ui, &bal_txt, tone, p);
                    } else if let Some(live) = &ctrl.colab_live {
                        let (lbl, tone) = colab_live_status_badge(live, p);
                        badge(ui, lbl, tone, p).on_hover_text(&live.status_summary);
                    } else {
                        badge(ui, "Plan: Retrieving live from Google Colab CLI…", p.amber, p);
                    }
                    if let Some(rate) = colab.live_consumption_rate_hourly.filter(|&v| v > 0.0) {
                        badge(ui, &format!("{rate:.2} CU/hr burn"), p.teal, p);
                    }
                    if let Some(active) = colab.live_active_assignments.filter(|&n| n > 0) {
                        badge(
                            ui,
                            &format!(
                                "{active} active runtime{}",
                                if active == 1 { "" } else { "s" }
                            ),
                            p.green,
                            p,
                        );
                    }
                    if colab.estimated_cu_burned > 0.005 {
                        badge(
                            ui,
                            &format!("~{:.2} CU used in scope", colab.estimated_cu_burned),
                            p.muted,
                            p,
                        );
                    }
                });

                if let Some(bal) = colab.live_balance_cu {
                    ui.add_space(4.0);
                    let denom = colab
                        .included_monthly_cu
                        .filter(|&v| v > 0.0)
                        .unwrap_or_else(|| if bal > 100.0 { 500.0 } else { 100.0 })
                        .max(bal)
                        .max(1.0);
                    let colab_is_free = colab.plan_monthly_usd.is_some_and(|m| m <= 0.0);
                    let rem_ratio = (bal / denom).clamp(0.0, 1.0) as f32;
                    let bar_tone = if colab_is_free {
                        if bal > 0.0 {
                            p.blue
                        } else {
                            p.muted
                        }
                    } else if bal <= 2.0 || rem_ratio <= 0.05 {
                        p.coral
                    } else if bal <= 15.0 || rem_ratio <= 0.20 {
                        p.amber
                    } else {
                        p.blue
                    };
                    let bar_w = ui.available_width().max(60.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(bar_w, 6.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(3), p.plinth);
                    if rem_ratio > 0.0 {
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                rect.min,
                                vec2((rect.width() * rem_ratio).max(3.0), rect.height()),
                            ),
                            CornerRadius::same(3),
                            bar_tone,
                        );
                    }
                    let eta_line = colab
                        .live_consumption_rate_hourly
                        .filter(|&r| r > 0.001)
                        .map(|r| format!("\nEst. remaining runtime at current burn: {:.1}h", bal / r))
                        .unwrap_or_default();
                    let probed_line = colab
                        .live_probed_unix
                        .map(|ts| format!("\nLast probed: {}", fmt_utc_datetime(ts)))
                        .unwrap_or_default();
                    resp.on_hover_text(format!(
                        "Google Colab Compute Units balance: {bal:.2} CU (scale {denom:.0} CU){eta_line}\nScope usage: ~{:.2} CU across {} calls{probed_line}",
                        colab.estimated_cu_burned,
                        fmt_int(colab.calls),
                    ));
                }
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        inner.response.rect,
        10.0,
        Some(strip_accent),
        p,
        p.dark,
    );
}

// ───────────────────────────── SIGNATURE VISUAL #1: Radial Instrument Cluster ─────────────────────────────

fn show_radial_instrument_cluster(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let t = &r.total;
    let avail = ui.available_width();

    if avail >= 920.0 {
        ui.columns(3, |cols| {
            paint_token_observatory_instrument(&mut cols[0], t, r, p);
            paint_cache_arc_dial_instrument(&mut cols[1], t, p);
            paint_spend_value_bridge_instrument(&mut cols[2], ctrl, r, p);
        });
    } else if avail >= 580.0 {
        paint_token_observatory_instrument(ui, t, r, p);
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            paint_cache_arc_dial_instrument(&mut cols[0], t, p);
            paint_spend_value_bridge_instrument(&mut cols[1], ctrl, r, p);
        });
    } else {
        paint_token_observatory_instrument(ui, t, r, p);
        ui.add_space(8.0);
        paint_cache_arc_dial_instrument(ui, t, p);
        ui.add_space(8.0);
        paint_spend_value_bridge_instrument(ui, ctrl, r, p);
    }
}

fn paint_token_observatory_instrument(
    ui: &mut Ui,
    t: &MetricBucket,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    show_instrument_card(ui, p, Some(p.teal), |ui| {
        ui.set_min_height(132.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("TOKEN VOLUME")
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(1.0)
                    .color(p.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let lat = t
                    .avg_latency_ms()
                    .map(fmt_duration_ms)
                    .unwrap_or_else(|| "—".into());
                ui.label(
                    RichText::new(format!("{} calls · avg {lat}", fmt_int(t.calls)))
                        .monospace()
                        .size(9.5)
                        .color(p.muted),
                );
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(compact_tokens(t.total_tokens))
                    .size(26.0)
                    .strong()
                    .color(p.text),
            );
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!(
                        "{} prompt · {} reply",
                        compact_tokens(t.input_tokens),
                        compact_tokens(t.output_tokens)
                    ))
                    .size(10.5)
                    .color(p.muted),
                );
                ui.label(
                    RichText::new(format!(
                        "{} thinking · {} active",
                        compact_tokens(t.reasoning_tokens),
                        fmt_hours_human(r.active_runtime_hours)
                    ))
                    .size(10.0)
                    .color(p.ink_on(p.purple, p.panel)),
                );
            });
        });
        ui.add_space(6.0);

        // Micro stacked token bar
        let segs = [
            ("Fresh prompt", t.fresh_input_tokens(), p.teal),
            ("Cached prompt", t.cached_input_tokens, p.green),
            ("Cache write", t.cache_write_tokens, p.blue),
            ("Direct reply", t.direct_output_tokens(), p.amber),
            ("Thinking", t.reasoning_tokens, p.purple),
        ];
        let sum: u64 = segs.iter().map(|s| s.1).sum();
        let bw = ui.available_width().max(60.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(bw, 8.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), p.plinth);
        if sum > 0 {
            let mut x = rect.left();
            for &(_l, val, col) in &segs {
                if val == 0 {
                    continue;
                }
                let sw = ((val as f64 / sum as f64) * rect.width() as f64).max(2.0) as f32;
                let ex = (x + sw).min(rect.right());
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(x, rect.top()), pos2(ex, rect.bottom())),
                    CornerRadius::same(2),
                    col,
                );
                x = ex;
            }
            let tip = segs
                .iter()
                .filter(|s| s.1 > 0)
                .map(|(l, v, _)| {
                    format!(
                        "{l}: {} ({:.1}%)",
                        fmt_int(*v),
                        *v as f64 / sum as f64 * 100.0
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            resp.on_hover_text(tip);
        }

        // Hero KPI Burn-Rate Sparkline (token burn vs cached prompt burn over active series)
        if !r.series.is_empty() {
            ui.add_space(5.0);
            let total_pts: Vec<f64> = r
                .series
                .iter()
                .map(|pt| (pt.input_fresh + pt.input_cached + pt.output_tokens) as f64)
                .collect();
            let cached_pts: Vec<f64> = r.series.iter().map(|pt| pt.input_cached as f64).collect();
            let sw = ui.available_width().max(60.0);
            let (srect, sresp) = ui.allocate_exact_size(vec2(sw, 22.0), Sense::hover());
            paint_micro_sparkline(
                ui.painter(),
                srect,
                &total_pts,
                Some(&cached_pts),
                p.teal,
                p.green,
                p,
            );
            let peak = total_pts.iter().copied().fold(0.0_f64, f64::max) as u64;
            sresp.on_hover_text(format!(
                "Token burn sparkline ({} intervals · peak {} tok/interval)\nTeal = total tokens · Green = cached prompt tokens",
                r.series.len(),
                compact_tokens(peak),
            ));
        }

        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "{} accepted · {} appraisals · {} retries · {} failed",
                    t.accepted, t.appraisals, t.rejected, t.provider_failed
                ))
                .size(10.0)
                .color(p.muted),
            )
            .truncate(),
        );
    });
}

fn paint_cache_arc_dial_instrument(ui: &mut Ui, t: &MetricBucket, p: theme::Palette) {
    let ratio_opt = t.cache_hit_ratio();
    let ratio = ratio_opt.unwrap_or(0.0);
    let tone = ratio_opt.map(|v| cache_color(v, p)).unwrap_or(p.muted);
    let uncached = t.input_tokens.saturating_sub(t.cached_input_tokens);
    let reuse_str = if t.cached_input_tokens > 0 && uncached > 0 {
        format!("{:.2}× input reuse", t.input_tokens as f64 / uncached as f64)
    } else if t.cached_input_tokens > 0 && uncached == 0 {
        "Full cache".to_owned()
    } else {
        "Prompt prefix reuse".to_owned()
    };

    show_instrument_card(ui, p, Some(tone), |ui| {
        ui.set_min_height(132.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("PROMPT CACHE VERNIER")
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(1.0)
                    .color(p.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(ui, &reuse_str, tone, p);
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            // Optical Vernier 240° Cache-Hit Gauge (21-tick vernier scale + luminous pearl needle)
            let dial_sz = 82.0_f32;
            let (rect, resp) = ui.allocate_exact_size(vec2(dial_sz, dial_sz), Sense::hover());
            let center = pos2(rect.center().x, rect.center().y + 3.0);
            let outer_r = 38.0_f32;
            let radius = 29.0_f32;
            let start_deg = 150.0_f32; // bottom-left
            let sweep_deg = 240.0_f32; // clockwise to bottom-right

            // Recessed optical aperture well
            ui.painter().circle_filled(center, outer_r, p.plinth);
            ui.painter()
                .circle_stroke(center, outer_r, Stroke::new(0.85_f32, p.hairline));

            // 21-tick calibrated vernier scale around outer rim (0%, 25%, 50%, 75%, 100% major ticks)
            let major_col = p.ink_on(p.muted, p.plinth).gamma_multiply(0.82);
            let minor_col = p.plinth.lerp_to_gamma(p.muted, if p.dark { 0.36 } else { 0.44 });
            for tick in 0..=20 {
                let frac = tick as f32 / 20.0_f32;
                let deg = start_deg + sweep_deg * frac;
                let rad = deg.to_radians();
                let is_major = tick % 5 == 0;
                let r_in = if is_major { radius + 3.2 } else { radius + 4.8 };
                let r_out = outer_r - 1.5;
                let lit_tick = ratio_opt.is_some() && frac <= (ratio as f32) + 0.005;
                let col = if lit_tick {
                    p.ink_on(tone, p.plinth).gamma_multiply(if is_major { 0.92 } else { 0.65 })
                } else if is_major {
                    major_col
                } else {
                    minor_col
                };
                ui.painter().line_segment(
                    [
                        pos2(center.x + r_in * rad.cos(), center.y + r_in * rad.sin()),
                        pos2(center.x + r_out * rad.cos(), center.y + r_out * rad.sin()),
                    ],
                    Stroke::new(if is_major { 1.25_f32 } else { 0.8_f32 }, col),
                );
            }

            // High-contrast dark & light background track arc
            let track_col = if p.dark {
                p.plinth.lerp_to_gamma(p.muted, 0.24)
            } else {
                p.border.gamma_multiply(0.75)
            };
            paint_arc(
                ui.painter(),
                center,
                radius,
                start_deg,
                sweep_deg,
                40,
                Stroke::new(5.5_f32, track_col),
            );

            let dial_ink = p.ink_on(tone, p.plinth);
            if ratio > 0.002 {
                paint_arc(
                    ui.painter(),
                    center,
                    radius,
                    start_deg,
                    sweep_deg * (ratio as f32).clamp(0.0, 1.0),
                    40,
                    Stroke::new(5.5_f32, tone),
                );
            }

            // Luminous pearl needle tip at the exact active hit angle
            if let Some(r_val) = ratio_opt {
                let active_deg = start_deg + sweep_deg * (r_val as f32).clamp(0.0, 1.0);
                let active_rad = active_deg.to_radians();
                let needle_tail = pos2(
                    center.x + (radius - 7.5) * active_rad.cos(),
                    center.y + (radius - 7.5) * active_rad.sin(),
                );
                let pearl_pos = pos2(
                    center.x + radius * active_rad.cos(),
                    center.y + radius * active_rad.sin(),
                );
                ui.painter().line_segment(
                    [needle_tail, pearl_pos],
                    Stroke::new(1.4_f32, dial_ink.gamma_multiply(0.9)),
                );
                ui.painter()
                    .circle_filled(pearl_pos, 4.1, p.plinth.gamma_multiply(0.9));
                ui.painter().circle_filled(pearl_pos, 3.0, dial_ink);
                ui.painter().circle_filled(
                    pos2(pearl_pos.x + 0.8, pearl_pos.y - 0.8),
                    1.1,
                    Color32::from_rgb(255, 253, 247),
                );
            }

            // Center percentage readout with guaranteed WCAG AA contrast on `p.plinth`
            let pct_txt = match ratio_opt {
                Some(r) => format!("{:.1}%", r * 100.0),
                None => "—".to_owned(),
            };
            ui.painter().text(
                pos2(center.x, center.y - 2.0),
                Align2::CENTER_CENTER,
                pct_txt,
                FontId::monospace(13.0),
                dial_ink,
            );
            ui.painter().text(
                pos2(center.x, center.y + 12.5),
                Align2::CENTER_CENTER,
                if ratio_opt.is_some() { "HIT" } else { "N/R" },
                FontId::monospace(8.5),
                p.ink_on(p.muted, p.plinth),
            );
            let dial_tip = if let Some(r) = ratio_opt {
                format!(
                    "Prompt cache hit rate: {:.1}%\n{} cached tokens served out of {} prompt tokens across {} cache-reporting calls.\nGross read savings: {}\nCache write surcharge: -{}\nNet cache efficiency: {} (uncached - market)",
                    r * 100.0,
                    fmt_int(t.cached_input_tokens),
                    fmt_int(t.cache_reported_input_tokens),
                    fmt_int(t.cache_reported_calls),
                    fmt_usd(t.gross_cache_read_savings_usd),
                    fmt_usd(t.cache_write_surcharge_usd),
                    fmt_usd(t.net_cache_savings_usd),
                )
            } else {
                "Prompt cache hit rate not reported by provider receipts in this scope.".to_owned()
            };
            resp.on_hover_text(dial_tip);

            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("{} reused", compact_tokens(t.cached_input_tokens)))
                        .strong()
                        .size(14.0)
                        .color(p.text),
                );
                let net = t.net_cache_savings_usd;
                let net_tone = if net > 0.0001 {
                    p.green
                } else if net < -0.0001 {
                    p.amber
                } else {
                    p.muted
                };
                let net_prefix = if net > 0.0001 { "+" } else { "" };
                ui.label(
                    RichText::new(format!("{net_prefix}{} net cache effect", fmt_usd(net)))
                        .monospace()
                        .size(10.5)
                        .color(p.ink_on(net_tone, p.panel)),
                );

                // Gross Read Savings vs Cache Write Surcharge = Net Efficiency micro-bar
                let gross = t.gross_cache_read_savings_usd.max(0.0);
                let surcharge = t.cache_write_surcharge_usd.max(0.0);
                let total_econ = gross + surcharge;
                ui.add_space(4.0);
                let ew = ui.available_width().max(72.0);
                let (erect, eresp) = ui.allocate_exact_size(vec2(ew, 8.0), Sense::hover());
                ui.painter()
                    .rect_filled(erect, CornerRadius::same(4), p.plinth);
                if total_econ > 1e-9 {
                    let g_frac = (gross / total_econ).clamp(0.0, 1.0) as f32;
                    let g_w = erect.width() * g_frac;
                    if g_w >= 1.5 {
                        ui.painter().rect_filled(
                            Rect::from_min_size(erect.min, vec2(g_w, erect.height())),
                            CornerRadius::same(3),
                            p.green,
                        );
                    }
                    let s_w = erect.width() - g_w;
                    if s_w >= 1.5 {
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                pos2(erect.left() + g_w, erect.top()),
                                erect.max,
                            ),
                            CornerRadius::same(3),
                            p.amber,
                        );
                    }
                }
                eresp.on_hover_text(format!(
                    "Gross read savings: +{}\nCache write surcharge: -{}\nNet efficiency: {}{}",
                    fmt_usd(gross),
                    fmt_usd(surcharge),
                    net_prefix,
                    fmt_usd(net),
                ));
                ui.add_space(3.0);
                if total_econ > 1e-6 {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Read +{} · Write -{}",
                                fmt_usd_short(gross),
                                fmt_usd_short(surcharge),
                            ))
                            .monospace()
                            .size(9.5)
                            .color(p.muted),
                        )
                        .truncate(),
                    );
                } else if t.wasted_rejected_tokens > 0 {
                    ui.label(
                        RichText::new(format!(
                            "Retries: {} (~{})",
                            compact_tokens(t.wasted_rejected_tokens),
                            fmt_usd(t.wasted_rejected_market_usd)
                        ))
                        .size(10.0)
                        .color(p.ink_on(p.coral, p.panel)),
                    );
                } else {
                    ui.label(
                        RichText::new("Zero schema-retry waste")
                            .size(10.0)
                            .color(p.muted),
                    );
                }
            });
        });
    });
}

fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_deg: f32,
    sweep_deg: f32,
    steps: usize,
    stroke: Stroke,
) {
    let n = steps.max(4);
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let deg = start_deg + sweep_deg * (i as f32 / n as f32);
        let rad = deg.to_radians();
        pts.push(pos2(center.x + radius * rad.cos(), center.y + radius * rad.sin()));
    }
    painter.add(Shape::line(pts, stroke));
}

fn paint_spend_value_bridge_instrument(
    ui: &mut Ui,
    _ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let t = &r.total;
    let cs = &r.cloud_summary;
    let has_deployed_cloud = !cs.instances.is_empty() && cs.total_instance_cost_usd > 0.0;
    let (pill_text, pill_tone, footer_text) = if let Some(sub) = r.subscription_roi.first() {
        let m_str = sub
            .value_multiplier
            .map(|m| format!("{m:.1}× ON {}/MO", fmt_usd_short(sub.monthly_usd)))
            .unwrap_or_else(|| "OAUTH PLAN".to_owned());
        let cloud_note = if has_deployed_cloud {
            format!(
                " · Cloud {} ({} net cash)",
                fmt_usd(cs.total_instance_cost_usd),
                fmt_usd(cs.total_net_cash_usd)
            )
        } else {
            String::new()
        };
        let foot = format!(
            "{} API value on {} ({}/mo){cloud_note}",
            fmt_usd(sub.market_equiv_usd),
            sub.account_display,
            fmt_usd_short(sub.monthly_usd)
        );
        (m_str, p.purple, foot)
    } else if has_deployed_cloud {
        let net_txt = format!("CLOUD NET {}", fmt_usd(cs.total_net_cash_usd));
        let foot = format!(
            "Deployed cloud {} · {} credits used ({} left)",
            fmt_usd(cs.total_instance_cost_usd),
            fmt_usd(cs.total_credits_used_usd),
            fmt_usd(cs.total_credits_remaining_usd),
        );
        (
            net_txt,
            if cs.total_net_cash_usd <= 0.001 {
                p.green
            } else {
                p.blue
            },
            foot,
        )
    } else if r.colab_summary.calls > 0 {
        let colab = &r.colab_summary;
        let pill = if let Some(bal) = colab.live_balance_cu {
            format!("COLAB {bal:.1} CU LEFT")
        } else {
            format!("COLAB ~{:.2} CU", colab.estimated_cu_burned)
        };
        let bal_note = colab
            .live_balance_cu
            .map(|b| format!(" · {b:.1} CU balance"))
            .unwrap_or_default();
        let foot = format!(
            "Colab ~{:.2} CU (~{}){bal_note} → {} commercial API equiv",
            colab.estimated_cu_burned,
            fmt_usd(colab.estimated_cu_cost_usd),
            fmt_usd(colab.hypothetical_api_usd),
        );
        (pill, p.blue, foot)
    } else {
        let saved = t.saved_vs_market_usd();
        let verified_plans: Vec<String> = r
            .accounts
            .iter()
            .filter_map(|a| a.verified_plan_label.clone())
            .collect();
        let foot = if !verified_plans.is_empty() {
            format!("Verified live plans: {}", verified_plans.join(" · "))
        } else if t.total_tokens > 0 {
            format!(
                "Market benchmark: {}/1M tok · {} {}",
                fmt_usd(t.market_equiv_usd * 1e6 / t.total_tokens as f64),
                r.accounts.len(),
                if r.accounts.len() == 1 {
                    "account"
                } else {
                    "accounts"
                }
            )
        } else {
            "No billed or inferred tokens yet".to_owned()
        };
        (
            if saved > 0.0001 {
                format!("SAVED {}", fmt_usd(saved))
            } else if t.has_estimated_spend() && !t.has_measured_spend() {
                "EST. API".to_owned()
            } else {
                "MEASURED".to_owned()
            },
            if saved > 0.0001 { p.green } else { p.amber },
            foot,
        )
    };

    show_instrument_card(ui, p, Some(pill_tone), |ui| {
        ui.set_min_height(132.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("ACTUAL PAID  →  MARKET API VALUE")
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(0.9)
                    .color(p.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(ui, &pill_text, pill_tone, p);
            });
        });
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let billed_col = if t.actual_billed_usd > 0.0 {
                    p.ink_on(p.amber, p.panel)
                } else {
                    p.ink_on(p.green, p.panel)
                };
                ui.label(
                    RichText::new(fmt_usd(t.actual_billed_usd))
                        .size(22.0)
                        .strong()
                        .color(billed_col),
                )
                .on_hover_text(format!(
                    "Provider-reported measured spend: {}\nEstimated pay-per-token spend: {}",
                    fmt_usd(t.measured_billed_usd),
                    fmt_usd(t.estimated_billed_usd),
                ));
                ui.label(
                    RichText::new(t.billed_provenance_label())
                        .size(10.0)
                        .color(p.muted),
                );
            });
            ui.add_space(8.0);
            // Painted directional bridge line
            let bridge_w = (ui.available_width() - 120.0).clamp(18.0, 82.0);
            let (brect, _) = ui.allocate_exact_size(vec2(bridge_w, 28.0), Sense::hover());
            let y = brect.center().y - 4.0;
            let arrow_col = p.ink_on(p.accent, p.panel);
            ui.painter().line_segment(
                [pos2(brect.left(), y), pos2(brect.right() - 5.0, y)],
                Stroke::new(1.5_f32, arrow_col.gamma_multiply(0.75)),
            );
            ui.painter().add(Shape::convex_polygon(
                vec![
                    pos2(brect.right(), y),
                    pos2(brect.right() - 6.0, y - 3.5),
                    pos2(brect.right() - 6.0, y + 3.5),
                ],
                arrow_col,
                Stroke::NONE,
            ));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("~{}", fmt_usd(t.market_equiv_usd)))
                        .size(22.0)
                        .strong()
                        .color(p.ink_on(p.accent, p.panel)),
                );
                ui.label(
                    RichText::new("Commercial API equiv.")
                        .size(10.0)
                        .color(p.muted),
                );
            });
        });

        // Hero KPI Burn-Rate Sparkline (Market equiv vs Actual API spend across series)
        if !r.series.is_empty() {
            ui.add_space(5.0);
            let market_pts: Vec<f64> = r.series.iter().map(|pt| pt.market_usd).collect();
            let actual_pts: Vec<f64> = r.series.iter().map(|pt| pt.actual_usd).collect();
            let sw = ui.available_width().max(60.0);
            let (srect, sresp) = ui.allocate_exact_size(vec2(sw, 22.0), Sense::hover());
            paint_micro_sparkline(
                ui.painter(),
                srect,
                &market_pts,
                Some(&actual_pts),
                p.accent,
                p.amber,
                p,
            );
            let peak_m = market_pts.iter().copied().fold(0.0_f64, f64::max);
            sresp.on_hover_text(format!(
                "Burn-rate sparkline ({} intervals · peak ~{}/interval)\nAccent = market API equiv · Amber = actual billed spend",
                r.series.len(),
                fmt_usd(peak_m),
            ));
        }

        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(footer_text).size(10.0).color(p.muted)).truncate());
    });
}

// ───────────────────────────── SIGNATURE VISUAL #2: Sankey Flow Ribbon ─────────────────────────────

fn show_sankey_flow_ribbon_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    flow: &FlowGraph,
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.accent), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Attribution Flow  ·  Which Account → Which Model → What Purpose")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Hover any node to trace path · Click Account or Purpose to filter")
                        .size(10.5)
                        .color(p.muted),
                );
            });
        });
        ui.add_space(8.0);

        if flow.accounts.is_empty() || flow.models.is_empty() || flow.purposes.is_empty() {
            ui.label(
                RichText::new("No API flow recorded in this scope and time window yet.")
                    .size(12.0)
                    .color(p.muted),
            );
            return;
        }

        let max_nodes = flow
            .accounts
            .len()
            .max(flow.models.len())
            .max(flow.purposes.len())
            .clamp(1, 6);
        let node_h = 44.0_f32;
        let node_gap = 8.0_f32;
        let top_header_h = 18.0_f32;
        let canvas_h = top_header_h + (max_nodes as f32) * (node_h + node_gap) + 8.0;
        let avail_w = ui.available_width();
        let canvas_w = avail_w.max(600.0);

        let mut hovered_acct: Option<usize> = None;
        let mut hovered_mod: Option<usize> = None;
        let mut hovered_purp: Option<usize> = None;
        let mut clicked_account: Option<String> = None;
        let mut clicked_task: Option<(PathBuf, String)> = None;

        egui::ScrollArea::horizontal()
            .id_salt("llm-tracker-sankey-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(canvas_w, canvas_h), Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(8), p.plinth);
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(8),
                    Stroke::new(0.8_f32, p.hairline),
                    StrokeKind::Inside,
                );

                let pad_x = 12.0_f32;
                let inner_w = (rect.width() - pad_x * 2.0).max(200.0);
                let col_w = (inner_w * 0.275).clamp(155.0, 290.0);
                let gap_w = ((inner_w - col_w * 3.0) * 0.5).max(28.0);

                let x_acct = rect.left() + pad_x;
                let x_mod = x_acct + col_w + gap_w;
                let x_purp = x_mod + col_w + gap_w;

                // Column micro-headers
                let hdr_y = rect.top() + 10.0;
                for (x, title) in [
                    (x_acct, "ACCOUNTS & BILLING"),
                    (x_mod, "MODELS"),
                    (x_purp, "PURPOSES / TASKS (WHEN USED)"),
                ] {
                    ui.painter().text(
                        pos2(x + 4.0, hdr_y),
                        Align2::LEFT_CENTER,
                        title,
                        FontId::monospace(9.0),
                        p.ink_on(p.muted, p.plinth),
                    );
                }

                let body_top = rect.top() + top_header_h + 4.0;
                let body_h = (rect.bottom() - body_top - 6.0).max(node_h);

                let layout_col = |nodes: &[FlowNode], col_x: f32| -> Vec<Rect> {
                    let n = nodes.len();
                    let total_h = (n as f32) * node_h + ((n.saturating_sub(1)) as f32) * node_gap;
                    let start_y = body_top + ((body_h - total_h) * 0.5).max(0.0);
                    (0..n)
                        .map(|i| {
                            let y = start_y + (i as f32) * (node_h + node_gap);
                            Rect::from_min_size(pos2(col_x, y), vec2(col_w, node_h))
                        })
                        .collect()
                };

                let acct_rects = layout_col(&flow.accounts, x_acct);
                let mod_rects = layout_col(&flow.models, x_mod);
                let purp_rects = layout_col(&flow.purposes, x_purp);

                // Detect hover across all 3 columns first so ribbons highlight cleanly!
                let pointer = ui.ctx().pointer_hover_pos();
                hovered_acct = pointer.and_then(|pos| acct_rects.iter().position(|r| r.contains(pos)));
                hovered_mod = pointer.and_then(|pos| mod_rects.iter().position(|r| r.contains(pos)));
                hovered_purp = pointer.and_then(|pos| purp_rects.iter().position(|r| r.contains(pos)));
                let any_hover = hovered_acct.is_some() || hovered_mod.is_some() || hovered_purp.is_some();

                // Compute connected set when hovering
                let mut lit_accts = vec![false; flow.accounts.len()];
                let mut lit_mods = vec![false; flow.models.len()];
                let mut lit_purps = vec![false; flow.purposes.len()];

                if let Some(ai) = hovered_acct {
                    lit_accts[ai] = true;
                    for l in &flow.acct_to_model {
                        if l.from_idx == ai {
                            lit_mods[l.to_idx] = true;
                        }
                    }
                    for l in &flow.model_to_purpose {
                        if lit_mods[l.from_idx] {
                            lit_purps[l.to_idx] = true;
                        }
                    }
                } else if let Some(mi) = hovered_mod {
                    lit_mods[mi] = true;
                    for l in &flow.acct_to_model {
                        if l.to_idx == mi {
                            lit_accts[l.from_idx] = true;
                        }
                    }
                    for l in &flow.model_to_purpose {
                        if l.from_idx == mi {
                            lit_purps[l.to_idx] = true;
                        }
                    }
                } else if let Some(pi) = hovered_purp {
                    lit_purps[pi] = true;
                    for l in &flow.model_to_purpose {
                        if l.to_idx == pi {
                            lit_mods[l.from_idx] = true;
                        }
                    }
                    for l in &flow.acct_to_model {
                        if lit_mods[l.to_idx] {
                            lit_accts[l.from_idx] = true;
                        }
                    }
                }

                // Paint luminous Bézier ribbons: Account → Model and Model → Purpose
                let max_link_tok = flow
                    .acct_to_model
                    .iter()
                    .chain(flow.model_to_purpose.iter())
                    .map(|l| l.tokens.max(1))
                    .max()
                    .unwrap_or(1) as f64;

                for l in &flow.acct_to_model {
                    let from_r = acct_rects[l.from_idx];
                    let to_r = mod_rects[l.to_idx];
                    let lit = !any_hover || (lit_accts[l.from_idx] && lit_mods[l.to_idx]);
                    let mode = flow.accounts[l.from_idx]
                        .billing_mode
                        .unwrap_or(BillingMode::PayPerToken);
                    let base_col = billing_color(mode, p);
                    let thickness =
                        (((l.tokens.max(1) as f64 / max_link_tok).sqrt()) * 14.0).clamp(2.5, 16.0) as f32;
                    let cache_denom = if l.cache_reported_input_tokens > 0 {
                        l.cache_reported_input_tokens
                    } else {
                        l.input_tokens
                    };
                    let cache_frac = if l.cache_reported_input_tokens > 0 && cache_denom > 0 {
                        (l.cached_tokens as f32 / cache_denom as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    paint_bezier_ribbon(
                        ui.painter(),
                        pos2(from_r.right(), from_r.center().y),
                        pos2(to_r.left(), to_r.center().y),
                        thickness,
                        base_col,
                        p.green,
                        cache_frac,
                        lit,
                        p.dark,
                    );
                }

                for l in &flow.model_to_purpose {
                    let from_r = mod_rects[l.from_idx];
                    let to_r = purp_rects[l.to_idx];
                    let lit = !any_hover || (lit_mods[l.from_idx] && lit_purps[l.to_idx]);
                    let mode = flow.models[l.from_idx]
                        .billing_mode
                        .unwrap_or(BillingMode::PayPerToken);
                    let base_col = billing_color(mode, p);
                    let thickness =
                        (((l.tokens.max(1) as f64 / max_link_tok).sqrt()) * 14.0).clamp(2.5, 16.0) as f32;
                    let cache_denom = if l.cache_reported_input_tokens > 0 {
                        l.cache_reported_input_tokens
                    } else {
                        l.input_tokens
                    };
                    let cache_frac = if l.cache_reported_input_tokens > 0 && cache_denom > 0 {
                        (l.cached_tokens as f32 / cache_denom as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    paint_bezier_ribbon(
                        ui.painter(),
                        pos2(from_r.right(), from_r.center().y),
                        pos2(to_r.left(), to_r.center().y),
                        thickness,
                        base_col,
                        p.green,
                        cache_frac,
                        lit,
                        p.dark,
                    );
                }

                // Paint interactive node cards across all 3 columns
                for (i, node) in flow.accounts.iter().enumerate() {
                    let r = acct_rects[i];
                    let lit = !any_hover || lit_accts[i];
                    let tone = node
                        .billing_mode
                        .map(|m| billing_color(m, p))
                        .unwrap_or(p.accent);
                    let active_filter = ctrl.filter_account.as_deref() == Some(node.id.as_str());
                    let resp = paint_flow_node(
                        ui,
                        ("flow-acct", i),
                        r,
                        node,
                        tone,
                        lit,
                        active_filter,
                        true,
                        p,
                    );
                    if resp.clicked() {
                        clicked_account = Some(node.id.clone());
                    }
                }

                for (i, node) in flow.models.iter().enumerate() {
                    let r = mod_rects[i];
                    let lit = !any_hover || lit_mods[i];
                    let tone = node
                        .billing_mode
                        .map(|m| billing_color(m, p))
                        .unwrap_or(p.teal);
                    let _ = paint_flow_node(ui, ("flow-mod", i), r, node, tone, lit, false, false, p);
                }

                for (i, node) in flow.purposes.iter().enumerate() {
                    let r = purp_rects[i];
                    let lit = !any_hover || lit_purps[i];
                    let tone = if node.quota_blocked { p.coral } else { p.accent };
                    let resp = paint_flow_node(
                        ui,
                        ("flow-purp", i),
                        r,
                        node,
                        tone,
                        lit,
                        false,
                        true,
                        p,
                    );
                    if resp.clicked() {
                        if let (Some(ws), Some(wid)) = (&node.workspace_dir, &node.work_id) {
                            clicked_task = Some((ws.clone(), wid.clone()));
                        }
                    }
                }
            });

        let any_hover = hovered_acct.is_some() || hovered_mod.is_some() || hovered_purp.is_some();

        // Plain-English live hover callout bar right underneath the Sankey canvas!
        ui.add_space(6.0);
        let fmt_cache_share = |node: &FlowNode| -> String {
            let denom = if node.cache_reported_input_tokens > 0 {
                node.cache_reported_input_tokens
            } else {
                node.input_tokens
            };
            if node.cache_reported_input_tokens > 0 && denom > 0 && node.cached_tokens > 0 {
                format!(
                    " ({:.0}% cached)",
                    (node.cached_tokens as f64 / denom as f64) * 100.0
                )
            } else {
                String::new()
            }
        };
        let story = if let Some(ai) = hovered_acct {
            let a = &flow.accounts[ai];
            format!(
                "ACCOUNT: {} ({})  ·  Used {}  ·  {} calls  ·  {} tok{}  ·  Actual {} / Market ~{}  ·  Click to filter",
                a.title,
                a.subtitle,
                a.span_label,
                fmt_int(a.calls),
                compact_tokens(a.tokens),
                fmt_cache_share(a),
                fmt_usd(a.actual_usd),
                fmt_usd(a.market_usd)
            )
        } else if let Some(mi) = hovered_mod {
            let m = &flow.models[mi];
            format!(
                "MODEL: {} ({})  ·  Used {}  ·  {} calls  ·  {} tok{}  ·  Actual {} / Market ~{}",
                m.title,
                m.subtitle,
                m.span_label,
                fmt_int(m.calls),
                compact_tokens(m.tokens),
                fmt_cache_share(m),
                fmt_usd(m.actual_usd),
                fmt_usd(m.market_usd)
            )
        } else if let Some(pi) = hovered_purp {
            let t = &flow.purposes[pi];
            format!(
                "PURPOSE: \"{}\" ({})  ·  When: {}  ·  {} calls  ·  {} tok{}  ·  Market ~{}  ·  Click to open task scope",
                clip_str(&t.title, 48),
                t.subtitle,
                t.span_label,
                fmt_int(t.calls),
                compact_tokens(t.tokens),
                fmt_cache_share(t),
                fmt_usd(t.market_usd)
            )
        } else {
            let total_links = flow.acct_to_model.len() + flow.model_to_purpose.len();
            format!(
                "Ribbon thickness = token volume · Green core thread = prompt cache reuse · {} accounts → {} models → {} purposes ({} active paths)",
                flow.accounts.len(),
                flow.models.len(),
                flow.purposes.len(),
                total_links
            )
        };
        ui.label(
            RichText::new(story)
                .monospace()
                .size(10.0)
                .color(if any_hover { p.text } else { p.muted }),
        );

        if let Some(ak) = clicked_account {
            if ctrl.filter_account.as_deref() == Some(ak.as_str()) {
                ctrl.filter_account = None;
            } else {
                ctrl.filter_account = Some(ak);
            }
            ctrl.recompute();
        }
        if let Some((ws, wid)) = clicked_task {
            ctrl.scope = TrackerScope::Task {
                workspace: ws,
                work_id: wid,
            };
            ctrl.recompute();
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_bezier_ribbon(
    painter: &egui::Painter,
    p0: Pos2,
    p3: Pos2,
    thickness: f32,
    color: Color32,
    cache_color: Color32,
    cache_frac: f32,
    lit: bool,
    dark: bool,
) {
    let dx = (p3.x - p0.x) * 0.48;
    let p1 = pos2(p0.x + dx, p0.y);
    let p2 = pos2(p3.x - dx, p3.y);
    let steps = 22usize;
    let mut center_pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let omt = 1.0 - t;
        let x = omt * omt * omt * p0.x
            + 3.0 * omt * omt * t * p1.x
            + 3.0 * omt * t * t * p2.x
            + t * t * t * p3.x;
        let y = omt * omt * omt * p0.y
            + 3.0 * omt * omt * t * p1.y
            + 3.0 * omt * t * t * p2.y
            + t * t * t * p3.y;
        center_pts.push(pos2(x, y));
    }

    let alpha = if lit {
        if dark { 0.34 } else { 0.28 }
    } else if dark {
        0.07
    } else {
        0.06
    };
    painter.add(Shape::line(
        center_pts.clone(),
        Stroke::new(thickness, color.gamma_multiply(alpha)),
    ));
    // Crisp luminous center spine (green-tinted proportionally to cache hit!)
    let spine_col = if cache_frac > 0.10 {
        color.lerp_to_gamma(cache_color, (cache_frac * 0.85).clamp(0.0, 0.85))
    } else {
        color
    };
    let spine_alpha = if lit { 0.82 } else { 0.14 };
    painter.add(Shape::line(
        center_pts,
        Stroke::new(
            if lit { 1.6_f32 } else { 0.9_f32 },
            spine_col.gamma_multiply(spine_alpha),
        ),
    ));
}

#[allow(clippy::too_many_arguments)]
fn paint_flow_node(
    ui: &mut Ui,
    id_salt: (&str, usize),
    rect: Rect,
    node: &FlowNode,
    tone: Color32,
    lit: bool,
    selected: bool,
    clickable: bool,
    p: theme::Palette,
) -> egui::Response {
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.interact(rect, ui.id().with(id_salt), sense);
    let hovered = resp.hovered();

    let fill = if selected {
        p.panel.lerp_to_gamma(tone, if p.dark { 0.26 } else { 0.16 })
    } else if hovered {
        p.hover
    } else {
        p.panel
    };
    let chrome_alpha = if lit { 1.0 } else { 0.55 };
    let text_alpha = if lit { 1.0 } else { 0.66 };
    let border_col = if selected || hovered {
        tone
    } else if node.quota_blocked {
        p.coral.gamma_multiply(0.75)
    } else {
        p.border
    };

    ui.painter().rect(
        rect,
        CornerRadius::same(7),
        fill,
        Stroke::new(
            if selected || hovered { 1.25_f32 } else { 0.85_f32 },
            border_col.gamma_multiply(chrome_alpha),
        ),
        StrokeKind::Inside,
    );
    // Left accent spine
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(rect.left() + 1.0, rect.top() + 5.0),
            pos2(rect.left() + 4.0, rect.bottom() - 5.0),
        ),
        CornerRadius::same(2),
        tone.gamma_multiply(chrome_alpha),
    );

    let inner_x = rect.left() + 10.0;
    let title_font = FontId::proportional(11.0);
    let title_max_w = (rect.right() - 8.0 - inner_x).max(20.0);
    let title_str = clip_to_width(ui.painter(), &node.title, &title_font, title_max_w);
    ui.painter().text(
        pos2(inner_x, rect.top() + 12.0),
        Align2::LEFT_CENTER,
        title_str,
        title_font,
        p.ink_on(p.text, fill).gamma_multiply(text_alpha),
    );

    // Measure `right_stat` width BEFORE painting `span_label` so they never collide!
    let right_stat = format!(
        "{} · ~{}",
        compact_tokens(node.tokens),
        fmt_usd_short(node.market_usd)
    );
    let right_font = FontId::monospace(9.5);
    let right_col = p.ink_on(tone, fill).gamma_multiply(text_alpha);
    let right_galley = ui
        .painter()
        .layout_no_wrap(right_stat, right_font, right_col);
    let right_w = right_galley.size().x;
    let right_x = (rect.right() - 8.0 - right_w).max(inner_x + 4.0);
    ui.painter().galley(
        pos2(right_x, rect.bottom() - 12.0 - right_galley.size().y * 0.5),
        right_galley,
        right_col,
    );

    let left_avail = (right_x - 8.0 - inner_x).max(0.0);
    if left_avail >= 24.0 {
        let sub_font = FontId::monospace(9.0);
        let sub_str = clip_to_width(ui.painter(), &node.span_label, &sub_font, left_avail);
        if !sub_str.is_empty() {
            ui.painter().text(
                pos2(inner_x, rect.bottom() - 12.0),
                Align2::LEFT_CENTER,
                sub_str,
                sub_font,
                p.ink_on(p.muted, fill).gamma_multiply(text_alpha),
            );
        }
    }

    if clickable {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ───────────────────────────── SIGNATURE VISUAL #3: Per-Persona Cost & Efficiency Constellation ─────────────────────────────

fn show_persona_constellation_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    personas: &[PersonaRow],
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.purple), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Persona Cost & Efficiency Constellation")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Size = tokens · Click bubble to filter Calls")
                        .size(10.0)
                        .color(p.muted),
                );
            });
        });
        ui.add_space(6.0);

        let plot_w = ui.available_width().max(220.0);
        let plot_h = 186.0_f32;
        let (rect, _) = ui.allocate_exact_size(vec2(plot_w, plot_h), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), p.plinth);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(0.8_f32, p.hairline),
            StrokeKind::Inside,
        );

        let pad_l = 48.0_f32;
        let pad_r = 14.0_f32;
        let pad_t = 16.0_f32;
        let pad_b = 28.0_f32;
        let inner = Rect::from_min_max(
            pos2(rect.left() + pad_l, rect.top() + pad_t),
            pos2((rect.right() - pad_r).max(rect.left() + pad_l + 40.0), (rect.bottom() - pad_b).max(rect.top() + pad_t + 40.0)),
        );
        let mid_x = inner.center().x;
        let mid_y = inner.center().y;

        // Subtle quadrant washes & cues: bottom-right = "FAST & CACHED", top-left = "COLD / HEAVY"
        let fast_rect = Rect::from_min_max(pos2(mid_x, mid_y), inner.max);
        let cold_rect = Rect::from_min_max(inner.min, pos2(mid_x, mid_y));
        ui.painter().rect_filled(
            fast_rect,
            CornerRadius::same(3),
            p.green.gamma_multiply(if p.dark { 0.08 } else { 0.06 }),
        );
        ui.painter().rect_filled(
            cold_rect,
            CornerRadius::same(3),
            p.amber.gamma_multiply(if p.dark { 0.08 } else { 0.06 }),
        );
        ui.painter().text(
            pos2(inner.right() - 6.0, inner.bottom() - 8.0),
            Align2::RIGHT_CENTER,
            "FAST & CACHED",
            FontId::monospace(8.5),
            p.ink_on(p.green, p.plinth).gamma_multiply(0.78),
        );
        ui.painter().text(
            pos2(inner.left() + 6.0, inner.top() + 8.0),
            Align2::LEFT_CENTER,
            "COLD / HEAVY",
            FontId::monospace(8.5),
            p.ink_on(p.amber, p.plinth).gamma_multiply(0.78),
        );

        // Compute Y scale (cost per call USD) & radius scale (total tokens)
        let mut max_cost_per_call = 0.0_f64;
        let mut max_tokens = 1_u64;
        for per in personas {
            let calls = per.metrics.calls.max(1) as f64;
            let cpc = per.metrics.market_equiv_usd / calls;
            if cpc.is_finite() && cpc > max_cost_per_call {
                max_cost_per_call = cpc;
            }
            max_tokens = max_tokens.max(per.metrics.total_tokens);
        }
        let y_max = if max_cost_per_call <= 1e-6 {
            0.01
        } else {
            max_cost_per_call * 1.15
        };

        // Gridlines & axis ticks
        let grid_col = p.hairline.gamma_multiply(0.8);
        for frac in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            let x = inner.left() + inner.width() * frac;
            if frac > 0.0 && frac < 1.0 {
                ui.painter().vline(
                    x,
                    inner.y_range(),
                    Stroke::new(if (frac - 0.5).abs() < 0.01 { 0.9_f32 } else { 0.55_f32 }, grid_col),
                );
            }
            if frac == 0.0 || frac == 0.5 || frac == 1.0 {
                let align = if frac == 0.0 {
                    Align2::LEFT_CENTER
                } else if frac == 1.0 {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::CENTER_CENTER
                };
                ui.painter().text(
                    pos2(x, inner.bottom() + 7.0),
                    align,
                    format!("{:.0}%", frac * 100.0),
                    FontId::monospace(8.5),
                    p.ink_on(p.muted, p.plinth),
                );
            }
        }
        for frac in [0.0_f32, 0.5, 1.0] {
            let y = inner.bottom() - inner.height() * frac;
            if frac > 0.0 && frac < 1.0 {
                ui.painter()
                    .hline(inner.x_range(), y, Stroke::new(0.85_f32, grid_col));
            }
            let val = y_max * (frac as f64);
            ui.painter().text(
                pos2(inner.left() - 6.0, y),
                Align2::RIGHT_CENTER,
                fmt_usd_short(val),
                FontId::monospace(8.5),
                p.ink_on(p.muted, p.plinth),
            );
        }
        ui.painter().text(
            pos2(inner.center().x, inner.bottom() + 20.0),
            Align2::CENTER_CENTER,
            "CACHE HIT %",
            FontId::monospace(8.0),
            p.ink_on(p.muted, p.plinth).gamma_multiply(0.82),
        );
        ui.painter().rect_stroke(
            inner,
            CornerRadius::same(2),
            Stroke::new(0.7_f32, p.border.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );

        let mut clicked_persona: Option<String> = None;
        let pointer = ui.ctx().pointer_hover_pos();
        let mut hovered_idx: Option<usize> = None;

        // Precompute node geometry (cap at 24 heaviest personas for visual clarity)
        let shown = personas.len().min(24);
        let nodes: Vec<(usize, Pos2, f32, Color32, Option<f64>, f64)> = personas
            .iter()
            .take(shown)
            .enumerate()
            .map(|(idx, per)| {
                let cache_opt = per.metrics.cache_hit_ratio();
                let x_frac = cache_opt.unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                let calls = per.metrics.calls.max(1) as f64;
                let cpc = (per.metrics.market_equiv_usd / calls).max(0.0);
                let y_frac = (cpc / y_max).clamp(0.0, 1.0) as f32;
                let r = (5.5
                    + ((per.metrics.total_tokens as f64 / max_tokens as f64).sqrt() as f32) * 11.0)
                    .clamp(5.5, 16.5);
                let cx = (inner.left() + inner.width() * x_frac).clamp(inner.left() + r, inner.right() - r);
                let cy = (inner.bottom() - inner.height() * y_frac).clamp(inner.top() + r, inner.bottom() - r);
                let col = persona_hue(&per.actor_label, p);
                (idx, pos2(cx, cy), r, col, cache_opt, cpc)
            })
            .collect();

        if let Some(pos) = pointer {
            let mut best: Option<(usize, f32)> = None;
            for &(idx, c, r, _, _, _) in &nodes {
                let d = c.distance(pos);
                if d <= r + 4.0 && best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((idx, d));
                }
            }
            hovered_idx = best.map(|(i, _)| i);
        }

        for &(idx, c, r, col, cache_opt, cpc) in &nodes {
            let per = &personas[idx];
            let is_hov = hovered_idx == Some(idx);
            let ink = p.ink_on(col, p.plinth);
            let fill_alpha = if is_hov {
                0.55
            } else if hovered_idx.is_some() {
                0.22
            } else {
                0.36
            };

            if is_hov {
                // Precision crosshair guides to X & Y axes
                ui.painter().line_segment(
                    [pos2(inner.left(), c.y), pos2(c.x - r, c.y)],
                    Stroke::new(0.8_f32, ink.gamma_multiply(0.6)),
                );
                ui.painter().line_segment(
                    [pos2(c.x, c.y + r), pos2(c.x, inner.bottom())],
                    Stroke::new(0.8_f32, ink.gamma_multiply(0.6)),
                );
                ui.painter()
                    .circle_stroke(c, r + 3.0, Stroke::new(1.25_f32, ink));
            }

            ui.painter()
                .circle_filled(c, r, col.gamma_multiply(fill_alpha));
            ui.painter().circle_stroke(
                c,
                r,
                Stroke::new(
                    if is_hov { 1.6_f32 } else if cache_opt.is_none() { 0.9_f32 } else { 1.2_f32 },
                    ink.gamma_multiply(if is_hov || hovered_idx.is_none() { 0.92 } else { 0.55 }),
                ),
            );
            // Crisp optical core dot
            ui.painter().circle_filled(
                c,
                (r * 0.24).clamp(1.6, 3.2),
                ink.gamma_multiply(if is_hov || hovered_idx.is_none() { 0.95 } else { 0.60 }),
            );

            let hit_rect = Rect::from_center_size(c, vec2((r + 3.0) * 2.0, (r + 3.0) * 2.0));
            let resp = ui
                .interact(hit_rect, ui.id().with(("persona-star", idx, &per.actor)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{} ({})\nModel: {} · Account: {}\nCalls: {} · Tokens: {}\nCache hit: {} · Cost/call: ~{}\nTotal market equiv: ~{} · Net cache: {}\n\nClick to filter Calls tab to this persona",
                    per.actor_label,
                    per.workspace_name,
                    per.primary_model,
                    per.account_display,
                    fmt_int(per.metrics.calls),
                    compact_tokens(per.metrics.total_tokens),
                    cache_opt
                        .map(|v| format!("{:.1}%", v * 100.0))
                        .unwrap_or_else(|| "Not reported".to_owned()),
                    fmt_usd(cpc),
                    fmt_usd(per.metrics.market_equiv_usd),
                    fmt_usd(per.metrics.net_cache_savings_usd),
                ));
            if resp.clicked() {
                clicked_persona = Some(per.actor_label.clone());
            }
        }

        // Deterministic greedy 2D label collision pass (below, above, right, left, NE, NW, SE, SW)
        // staying inside `inner`, drawing a delicate 1px hairline leader if shifted > 6px from bubble edge.
        let label_font = FontId::proportional(9.5);
        let bounds = inner.shrink(2.0);
        let clamp_rect_to = |r_in: Rect| -> Rect {
            let w = r_in.width();
            let h = r_in.height();
            let max_x = (bounds.right() - w).max(bounds.left());
            let max_y = (bounds.bottom() - h).max(bounds.top());
            let x = r_in.left().clamp(bounds.left(), max_x);
            let y = r_in.top().clamp(bounds.top(), max_y);
            Rect::from_min_size(pos2(x, y), vec2(w, h))
        };
        let dist_to_rect = |pt: Pos2, r_box: Rect| -> f32 {
            let nx = pt.x.clamp(r_box.left(), r_box.right());
            let ny = pt.y.clamp(r_box.top(), r_box.bottom());
            pt.distance(pos2(nx, ny))
        };

        let mut placed_rects: Vec<Rect> = Vec::new();
        for &(idx, c, r, col, _, _) in &nodes {
            let is_hov = hovered_idx == Some(idx);
            if !(is_hov || (hovered_idx.is_none() && idx < 4)) {
                continue;
            }
            let per = &personas[idx];
            let ink = p.ink_on(col, p.plinth);
            let text_col = if is_hov { p.ink_on(p.text, p.plinth) } else { ink };
            let lbl = clip_str(&per.actor_label, 14);
            let galley = ui
                .painter()
                .layout_no_wrap(lbl, label_font.clone(), text_col);
            let sz = galley.size();
            let tw = sz.x;
            let th = sz.y;

            let mut best_rect = clamp_rect_to(Rect::from_center_size(
                pos2(c.x, c.y + r + 4.0 + th * 0.5),
                sz,
            ));
            let mut best_score = (usize::MAX, usize::MAX, usize::MAX, usize::MAX, usize::MAX);

            'search: for ring in 0..3usize {
                let d = r + 4.0 + (ring as f32) * (th + 7.0);
                let diag = d * 0.72;
                let candidates = [
                    // Below
                    Rect::from_center_size(pos2(c.x, c.y + d + th * 0.5), sz),
                    // Above
                    Rect::from_center_size(pos2(c.x, c.y - d - th * 0.5), sz),
                    // Right
                    Rect::from_center_size(pos2(c.x + d + tw * 0.5, c.y), sz),
                    // Left
                    Rect::from_center_size(pos2(c.x - d - tw * 0.5, c.y), sz),
                    // NE
                    Rect::from_min_size(pos2(c.x + diag, c.y - diag - th), sz),
                    // NW
                    Rect::from_min_size(pos2(c.x - diag - tw, c.y - diag - th), sz),
                    // SE
                    Rect::from_min_size(pos2(c.x + diag, c.y + diag), sz),
                    // SW
                    Rect::from_min_size(pos2(c.x - diag - tw, c.y + diag), sz),
                ];
                for (dir_idx, raw_r) in candidates.into_iter().enumerate() {
                    let cand = clamp_rect_to(raw_r);
                    let label_hits = placed_rects
                        .iter()
                        .filter(|pr| cand.intersects(pr.expand(2.0)))
                        .count();
                    let own_hit = usize::from(dist_to_rect(c, cand) < r + 1.0);
                    let other_hits = nodes
                        .iter()
                        .filter(|&&(o_idx, oc, or, _, _, _)| {
                            o_idx != idx && dist_to_rect(oc, cand) < or + 1.0
                        })
                        .count();
                    let score = (label_hits, own_hit, other_hits, ring, dir_idx);
                    if score < best_score {
                        best_score = score;
                        best_rect = cand;
                        if label_hits == 0 && own_hit == 0 && other_hits == 0 {
                            break 'search;
                        }
                    }
                }
            }

            let nearest = pos2(
                c.x.clamp(best_rect.left(), best_rect.right()),
                c.y.clamp(best_rect.top(), best_rect.bottom()),
            );
            let center_dist = c.distance(nearest);
            if center_dist - r > 6.0 && center_dist > 1e-3 {
                let dir = (nearest - c) / center_dist;
                let start = c + dir * (r + 1.5);
                let end = nearest - dir * 1.5;
                if start.distance(end) > 2.0 {
                    ui.painter().line_segment(
                        [start, end],
                        Stroke::new(1.0_f32, ink.gamma_multiply(0.48)),
                    );
                }
            }

            ui.painter().galley(best_rect.min, galley, text_col);
            placed_rects.push(best_rect);
        }

        if let Some(actor_lbl) = clicked_persona {
            ctrl.call_search = actor_lbl;
            ctrl.call_filter = CallFilter::All;
            ctrl.tab = TrackerTab::Calls;
            ui.ctx().request_repaint();
        }
    });
}

// ───────────────────────────── SIGNATURE VISUAL #4: Latency & Decode-Speed Histogram ─────────────────────────────

fn show_latency_histogram_card(ui: &mut Ui, hist: &LatencyHistogram, p: theme::Palette) {
    show_section_card(ui, p, Some(p.teal), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Latency & Decode-Speed Distribution")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                badge(ui, &format!("P99 {}", fmt_duration_ms(hist.p99_ms)), p.coral, p);
                badge(ui, &format!("P90 {}", fmt_duration_ms(hist.p90_ms)), p.amber, p);
                badge(ui, &format!("P50 {}", fmt_duration_ms(hist.p50_ms)), p.teal, p);
            });
        });
        ui.add_space(6.0);

        let has_decode = hist.decode_sample_count > 0 && !hist.decode_bins.is_empty();
        let chart_w = ui.available_width().max(200.0);
        let chart_h = if has_decode { 126.0_f32 } else { 186.0_f32 };
        let (rect, _) = ui.allocate_exact_size(vec2(chart_w, chart_h), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), p.plinth);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(0.8_f32, p.hairline),
            StrokeKind::Inside,
        );

        let pad_x = 12.0_f32;
        let pad_bot = 20.0_f32;
        let usable_w = (rect.width() - pad_x * 2.0).max(20.0);

        // Piecewise logarithmic x-scale matching the 6 clean log-spaced buckets
        // (`<1s`, `1–3s`, `3–10s`, `10–30s`, `30–90s`, `90s+`), with general
        // `ln(1 + ms) / ln(1 + max_ms)` fallback so extreme outliers never compress P50/P90/P99.
        let is_log6 = hist.bins.len() == 6
            && hist.bins[0].0 == 0
            && hist.bins[0].1 == 1_000
            && hist.bins[4].1 == 90_000;
        let log_x_frac = |ms: u64| -> f32 {
            if is_log6 {
                const EDGES: [u64; 6] = [0, 1_000, 3_000, 10_000, 30_000, 90_000];
                let top_hi = hist.max_ms.max(180_000);
                for b in 0..6usize {
                    let lo = EDGES[b];
                    let hi = if b < 5 { EDGES[b + 1] } else { top_hi };
                    if ms <= hi || b == 5 {
                        let lo_l = (1.0 + lo as f64).ln();
                        let hi_l = (1.0 + hi.max(lo + 1) as f64).ln();
                        let v_l = (1.0 + ms.clamp(lo, hi) as f64).ln();
                        let inner_f = ((v_l - lo_l) / (hi_l - lo_l).max(1e-9)).clamp(0.0, 1.0);
                        return ((b as f64 + inner_f) / 6.0).clamp(0.0, 1.0) as f32;
                    }
                }
            }
            let denom = (1.0 + hist.max_ms.max(1) as f64).ln().max(1e-9);
            (((1.0 + ms as f64).ln()) / denom).clamp(0.0, 1.0) as f32
        };

        // Precompute P50/P90/P99 positions and stagger labels vertically when within 26px horizontally.
        let mut tier_last_x = [f32::NEG_INFINITY; 3];
        let mut max_tier = 0usize;
        let mut ref_markers: [(&str, f32, f32, Color32, usize); 3] = [
            ("P50", 0.0, 0.0, p.teal, 0),
            ("P90", 0.0, 0.0, p.amber, 0),
            ("P99", 0.0, 0.0, p.coral, 0),
        ];
        for (idx, (lbl, ms, col)) in [
            ("P50", hist.p50_ms, p.teal),
            ("P90", hist.p90_ms, p.amber),
            ("P99", hist.p99_ms, p.coral),
        ]
        .into_iter()
        .enumerate()
        {
            let x = rect.left() + pad_x + usable_w * log_x_frac(ms);
            let lx = x.clamp(rect.left() + pad_x + 12.0, rect.right() - pad_x - 12.0);
            let mut tier = 2usize;
            for (t, last_x) in tier_last_x.iter_mut().enumerate() {
                if lx - *last_x >= 26.0 {
                    tier = t;
                    *last_x = lx;
                    break;
                }
            }
            max_tier = max_tier.max(tier);
            ref_markers[idx] = (lbl, x, lx, col, tier);
        }

        let pad_top = match max_tier {
            0 => 20.0_f32,
            1 => 29.0_f32,
            _ => 38.0_f32,
        };
        let usable_h = (rect.height() - pad_top - pad_bot).max(20.0);
        let base_y = rect.bottom() - pad_bot;

        for frac in [0.33_f32, 0.66] {
            let y = base_y - usable_h * frac;
            ui.painter().hline(
                (rect.left() + pad_x)..=(rect.right() - pad_x),
                y,
                Stroke::new(0.55_f32, p.hairline.gamma_multiply(0.75)),
            );
        }
        ui.painter().hline(
            (rect.left() + pad_x)..=(rect.right() - pad_x),
            base_y,
            Stroke::new(0.8_f32, p.border.gamma_multiply(0.7)),
        );

        let n_bins = hist.bins.len().max(1);
        let max_count = hist.bins.iter().map(|b| b.2).max().unwrap_or(1).max(1);
        let slot_w = usable_w / n_bins as f32;
        let bar_w = if is_log6 {
            (slot_w * 0.72).clamp(6.0, 56.0)
        } else {
            (slot_w * 0.76).clamp(4.0, 28.0)
        };

        for (i, &(lo_ms, hi_ms, count, is_outlier)) in hist.bins.iter().enumerate() {
            let cx = rect.left() + pad_x + (i as f32 + 0.5) * slot_w;
            if count > 0 {
                let h = ((count as f32 / max_count as f32) * usable_h).max(2.5);
                let top_y = (base_y - h).max(rect.top() + pad_top);
                let bar_r = Rect::from_min_max(
                    pos2(cx - bar_w * 0.5, top_y),
                    pos2(cx + bar_w * 0.5, base_y),
                );
                let col = if is_outlier { p.coral } else { p.teal };
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(2), col.gamma_multiply(0.86));
                if is_outlier {
                    // Coral outlier marker pip above tail bins
                    ui.painter().circle_filled(
                        pos2(cx, (top_y - 4.0).max(rect.top() + pad_top - 2.0)),
                        2.3,
                        p.ink_on(p.coral, p.plinth),
                    );
                }
            }
            let slot_rect = Rect::from_min_max(
                pos2(cx - slot_w * 0.5, rect.top() + pad_top),
                pos2(cx + slot_w * 0.5, base_y),
            );
            let pct = if hist.sample_count > 0 {
                (count as f64 / hist.sample_count as f64) * 100.0
            } else {
                0.0
            };
            let resp = ui.interact(slot_rect, ui.id().with(("lat-bin", i, lo_ms)), Sense::hover());
            if resp.hovered() {
                ui.painter().rect_stroke(
                    slot_rect,
                    CornerRadius::same(2),
                    Stroke::new(0.9_f32, p.accent.gamma_multiply(0.75)),
                    StrokeKind::Inside,
                );
                let range_str = if is_log6 && i == 5 {
                    if hist.max_ms > 90_000 {
                        format!("90s+ (up to {})", fmt_duration_ms(hist.max_ms))
                    } else {
                        "90s+".to_owned()
                    }
                } else if is_log6 && i == 0 {
                    "<1s (0ms – 1.0s)".to_owned()
                } else {
                    format!("{} – {}", fmt_duration_ms(lo_ms), fmt_duration_ms(hi_ms))
                };
                resp.on_hover_text(format!(
                    "Latency: {range_str}\nCalls: {} ({:.1}%){}",
                    count,
                    pct,
                    if is_outlier { "\nTail outlier (> P90)" } else { "" },
                ));
            }
        }

        // Paint vertical P50 / P90 / P99 reference markers along the logarithmic latency axis
        for (lbl, x, lx, col, tier) in ref_markers {
            let ink = p.ink_on(col, p.plinth);
            let mut y = rect.top() + pad_top;
            while y < base_y {
                let y2 = (y + 3.5).min(base_y);
                ui.painter().line_segment(
                    [pos2(x, y), pos2(x, y2)],
                    Stroke::new(1.0_f32, ink.gamma_multiply(0.85)),
                );
                y += 6.5;
            }
            let ly = rect.top() + 8.5 + (tier as f32) * 9.5;
            ui.painter().text(
                pos2(lx, ly),
                Align2::CENTER_CENTER,
                lbl,
                FontId::monospace(8.5),
                ink,
            );
            let tick_y0 = ly + 4.5;
            let tick_y1 = (ly + 6.5).min(rect.top() + pad_top);
            if tick_y1 > tick_y0 {
                ui.painter().line_segment(
                    [pos2(x, tick_y0), pos2(x, tick_y1)],
                    Stroke::new(0.8_f32, ink.gamma_multiply(0.65)),
                );
            }
        }

        // X-axis log-spaced bucket labels (with overlap guard for ultra-narrow panes)
        let axis_ink = p.ink_on(p.muted, p.plinth);
        let axis_font = FontId::monospace(8.5);
        if is_log6 {
            const BUCKET_LABELS: [&str; 6] = ["<1s", "1–3s", "3–10s", "10–30s", "30–90s", "90s+"];
            let mut last_right_x = f32::NEG_INFINITY;
            for (i, lbl) in BUCKET_LABELS.iter().enumerate() {
                let cx = rect.left() + pad_x + (i as f32 + 0.5) * slot_w;
                let g = ui
                    .painter()
                    .layout_no_wrap((*lbl).to_owned(), axis_font.clone(), axis_ink);
                let w = g.size().x;
                let max_lx = (rect.right() - pad_x - w).max(rect.left() + pad_x);
                let lx = (cx - w * 0.5).clamp(rect.left() + pad_x, max_lx);
                if lx >= last_right_x + 4.0 {
                    ui.painter().galley(
                        pos2(lx, rect.bottom() - 9.0 - g.size().y * 0.5),
                        g,
                        axis_ink,
                    );
                    last_right_x = lx + w;
                }
            }
        } else {
            let mid_ms = ((1.0 + hist.max_ms as f64).sqrt() - 1.0).round().max(0.0) as u64;
            ui.painter().text(
                pos2(rect.left() + pad_x, rect.bottom() - 9.0),
                Align2::LEFT_CENTER,
                "0ms",
                axis_font.clone(),
                axis_ink,
            );
            ui.painter().text(
                pos2(rect.center().x, rect.bottom() - 9.0),
                Align2::CENTER_CENTER,
                fmt_duration_ms(mid_ms),
                axis_font.clone(),
                axis_ink,
            );
            ui.painter().text(
                pos2(rect.right() - pad_x, rect.bottom() - 9.0),
                Align2::RIGHT_CENTER,
                fmt_duration_ms(hist.max_ms),
                axis_font,
                axis_ink,
            );
        }

        // Compact Decode-Speed sub-strip when measured/effective throughput samples exist
        if has_decode {
            ui.add_space(7.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    RichText::new("DECODE SPEED")
                        .monospace()
                        .size(9.0)
                        .extra_letter_spacing(0.7)
                        .color(p.muted),
                );
                if let Some(p50) = hist.decode_p50_tok_s {
                    badge(ui, &format!("P50 {p50:.1} tok/s"), p.green, p);
                }
                if let Some(p90) = hist.decode_p90_tok_s {
                    badge(ui, &format!("P90 {p90:.1} tok/s"), p.teal, p);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} samples", hist.decode_sample_count))
                            .monospace()
                            .size(9.0)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(4.0);
            let dw = ui.available_width().max(120.0);
            let (drect, _) = ui.allocate_exact_size(vec2(dw, 28.0), Sense::hover());
            ui.painter()
                .rect_filled(drect, CornerRadius::same(5), p.plinth);
            let dn = hist.decode_bins.len().max(1);
            let dmax = hist.decode_bins.iter().map(|b| b.2).max().unwrap_or(1).max(1);
            let dslot = (drect.width() - 8.0) / dn as f32;
            let dbar = (dslot * 0.72).clamp(3.0, 22.0);
            for (i, &(lo_tps, hi_tps, cnt)) in hist.decode_bins.iter().enumerate() {
                let cx = drect.left() + 4.0 + (i as f32 + 0.5) * dslot;
                if cnt > 0 {
                    let h = ((cnt as f32 / dmax as f32) * (drect.height() - 6.0)).max(2.0);
                    let r = Rect::from_min_max(
                        pos2(cx - dbar * 0.5, drect.bottom() - 3.0 - h),
                        pos2(cx + dbar * 0.5, drect.bottom() - 3.0),
                    );
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(2), p.green.gamma_multiply(0.84));
                }
                let srect = Rect::from_min_max(
                    pos2(cx - dslot * 0.5, drect.top()),
                    pos2(cx + dslot * 0.5, drect.bottom()),
                );
                let dresp = ui.interact(srect, ui.id().with(("dec-bin", i)), Sense::hover());
                if dresp.hovered() {
                    dresp.on_hover_text(format!(
                        "Decode throughput: {:.1} – {:.1} tok/s\nCalls: {}",
                        lo_tps, hi_tps, cnt
                    ));
                }
            }
        }
    });
}

// ───────────────────────────── SIGNATURE VISUAL #3: Daily Strip + Real-Date Timeline ─────────────────────────────

fn show_daily_and_timeline_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.teal), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("When It Was Used  ·  Daily Usage Calendar & Chronological Timeline")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                legend_dot(ui, "429 / Quota", p.coral, p);
                legend_dot(ui, "Cache % curve", p.green, p);
                legend_dot(ui, "Output", p.amber, p);
                legend_dot(ui, "Cached in", p.green.gamma_multiply(0.75), p);
                legend_dot(ui, "Fresh in", p.teal, p);
            });
        });
        ui.add_space(6.0);

        // Clickable Daily Calendar Cards (responsive 3 -> 2 -> 1 layout)
        if !r.daily.is_empty() {
            let max_day_tok = r
                .daily
                .iter()
                .map(|d| d.tokens)
                .max()
                .unwrap_or(1)
                .max(1);
            let mut toggled_day: Option<u64> = None;
            let max_cols = if ui.available_width() >= 780.0 {
                3
            } else if ui.available_width() >= 480.0 {
                2
            } else {
                1
            };
            let per_row = r.daily.len().clamp(1, max_cols);
            for chunk in r.daily.chunks(per_row) {
                ui.columns(per_row, |cols| {
                    for (col_ui, d) in cols.iter_mut().zip(chunk.iter()) {
                        let selected = ctrl.filter_day_utc == Some(d.day_start_unix);
                        let intensity = (d.tokens as f32 / max_day_tok as f32).clamp(0.18, 1.0);
                        let tint = if d.rate_limited > 0 { p.coral } else { p.teal };
                        let fill = if selected {
                            p.panel
                                .lerp_to_gamma(p.accent, if p.dark { 0.24 } else { 0.15 })
                        } else {
                            p.field
                                .lerp_to_gamma(tint, intensity * if p.dark { 0.12 } else { 0.07 })
                        };
                        let stroke = if selected {
                            Stroke::new(1.25_f32, p.accent)
                        } else if d.rate_limited > 0 {
                            Stroke::new(0.9_f32, p.coral.gamma_multiply(0.55))
                        } else {
                            Stroke::new(0.8_f32, p.border)
                        };
                        let inner = egui::Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(11, 7))
                            .show(col_ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(
                                        RichText::new(&d.day_label)
                                            .monospace()
                                            .strong()
                                            .size(12.0)
                                            .color(p.ink_on(p.text, fill)),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · ~{}",
                                            compact_tokens(d.tokens),
                                            fmt_usd_short(d.market_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, fill)),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if d.rate_limited > 0 {
                                            badge(
                                                ui,
                                                &format!("{}× 429", d.rate_limited),
                                                p.coral,
                                                p,
                                            );
                                        } else {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} calls",
                                                    fmt_int(d.calls)
                                                ))
                                                .monospace()
                                                .size(9.5)
                                                .color(p.ink_on(p.muted, fill)),
                                            );
                                        }
                                    });
                                });
                                ui.add_space(3.0);
                                let accts = d.accounts.join(", ");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "{}  ·  {}",
                                            clip_str(&accts, 34),
                                            clip_str(&d.primary_purpose, 42)
                                        ))
                                        .size(10.0)
                                        .color(p.ink_on(p.muted, fill)),
                                    )
                                    .truncate(),
                                );
                            });
                        let tr = inner.response.rect;
                        col_ui.painter().rect_filled(
                            Rect::from_min_max(
                                pos2(tr.left() + 1.0, tr.top() + 5.0),
                                pos2(tr.left() + 4.0, tr.bottom() - 5.0),
                            ),
                            CornerRadius::same(2),
                            if selected { p.accent } else { tint },
                        );
                        let resp = inner
                            .response
                            .interact(Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{} ({})\nAccounts: {}\nPrimary purpose: {} ({} tasks)\nCalls: {} · Tokens: {} ({} cached)\nActual billed: {} · Market API equiv: ~{}\n\nClick to filter Observatory to this day",
                                d.day_label,
                                fmt_span(d.first_unix, d.last_unix),
                                d.accounts.join(", "),
                                d.primary_purpose,
                                d.purposes_count,
                                fmt_int(d.calls),
                                fmt_int(d.tokens),
                                fmt_int(d.cached_tokens),
                                fmt_usd(d.actual_usd),
                                fmt_usd(d.market_usd),
                            ));
                        if resp.clicked() {
                            toggled_day = Some(d.day_start_unix);
                        }
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(day_u) = toggled_day {
                if ctrl.filter_day_utc == Some(day_u) {
                    ctrl.filter_day_utc = None;
                } else {
                    ctrl.filter_day_utc = Some(day_u);
                }
                ctrl.recompute();
            }
            ui.add_space(8.0);
        }

        if r.series.is_empty() {
            ui.label(
                RichText::new("No invocations recorded in this scope and time window.")
                    .size(12.0)
                    .color(p.muted),
            );
            return;
        }

        let chart_w = ui.available_width().max(140.0);
        let chart_h = 148.0;
        let (rect, _) = ui.allocate_exact_size(vec2(chart_w, chart_h), Sense::hover());

        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.plinth);
        let pad_x = 12.0_f32;
        let pad_top = 14.0_f32;
        let pad_bot = 22.0_f32; // room for real date/time X-axis labels!
        let usable_w = (rect.width() - pad_x * 2.0).max(1.0);
        let usable_h = (rect.height() - pad_top - pad_bot).max(1.0);
        let base_y = rect.bottom() - pad_bot;

        for frac in [0.25_f32, 0.50, 0.75] {
            let y = base_y - usable_h * frac;
            ui.painter().hline(
                rect.x_range(),
                y,
                Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.75)),
            );
        }
        ui.painter().hline(
            rect.x_range(),
            base_y,
            Stroke::new(0.8_f32, p.border.gamma_multiply(0.7)),
        );

        let max_tok = r
            .series
            .iter()
            .map(|pt| pt.input_fresh + pt.input_cached + pt.output_tokens)
            .max()
            .unwrap_or(1)
            .max(1);

        let n = r.series.len();
        let slot_w = usable_w / (n as f32);
        let bar_w = (slot_w * 0.68).clamp(4.0, 26.0);
        let mut cache_pts: Vec<Pos2> = Vec::with_capacity(n);

        // Measure tick label widths dynamically so multi-day labels (e.g. "Dec 7 05:57")
        // never collide with each other or the right-aligned final tick.
        let axis_ink = p.ink_on(p.muted, p.plinth);
        let axis_font = FontId::monospace(9.0);
        let axis_min_gap = 10.0_f32;
        let mut final_galley = (n > 1).then(|| {
            ui.painter().layout_no_wrap(
                r.series[n - 1].axis_label.clone(),
                axis_font.clone(),
                axis_ink,
            )
        });
        let final_label_w = final_galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
        let final_label_left_x = rect.right() - pad_x - final_label_w;
        let est_tick_w = final_label_w.max(48.0) + axis_min_gap + 12.0;
        let max_ticks = (usable_w / est_tick_w).floor().max(2.0) as usize;
        let label_step = n.div_ceil(max_ticks).max(1);
        let mut last_drawn_right_x = f32::NEG_INFINITY;

        for (i, pt) in r.series.iter().enumerate() {
            let cx = rect.left() + pad_x + (i as f32 + 0.5) * slot_w;
            let total_pt = pt.input_fresh + pt.input_cached + pt.output_tokens;
            let mut cur_y = base_y;

            let stacks = [
                (pt.input_cached, p.green.gamma_multiply(0.78)),
                (pt.input_fresh, p.teal.gamma_multiply(0.85)),
                (pt.output_tokens, p.amber.gamma_multiply(0.90)),
            ];
            for (val, col) in stacks {
                if val == 0 {
                    continue;
                }
                let h = ((val as f64 / max_tok as f64) * usable_h as f64).max(1.5) as f32;
                let top_y = (cur_y - h).max(rect.top() + pad_top);
                let b_rect = Rect::from_min_max(
                    pos2(cx - bar_w * 0.5, top_y),
                    pos2(cx + bar_w * 0.5, cur_y),
                );
                ui.painter()
                    .rect_filled(b_rect, CornerRadius::same(2), col);
                cur_y = top_y;
            }

            if pt.rate_limited > 0 {
                ui.painter()
                    .circle_filled(pos2(cx, rect.top() + 7.0), 3.6, p.coral);
            }

            let cache_y = base_y - pt.cache_ratio * usable_h;
            cache_pts.push(pos2(cx, cache_y));

            if i == 0 {
                let g = ui.painter().layout_no_wrap(
                    pt.axis_label.clone(),
                    axis_font.clone(),
                    axis_ink,
                );
                let w = g.size().x;
                let lx = rect.left() + pad_x;
                ui.painter().galley(
                    pos2(lx, rect.bottom() - 10.0 - g.size().y * 0.5),
                    g,
                    axis_ink,
                );
                last_drawn_right_x = lx + w;
            } else if i + 1 == n {
                if let Some(g) = final_galley.take() {
                    if final_label_left_x >= last_drawn_right_x + axis_min_gap {
                        ui.painter().galley(
                            pos2(
                                final_label_left_x,
                                rect.bottom() - 10.0 - g.size().y * 0.5,
                            ),
                            g,
                            axis_ink,
                        );
                    }
                }
            } else if i % label_step == 0 {
                let g = ui.painter().layout_no_wrap(
                    pt.axis_label.clone(),
                    axis_font.clone(),
                    axis_ink,
                );
                let w = g.size().x;
                let left_x = cx - w * 0.5;
                let right_x = cx + w * 0.5;
                if left_x >= last_drawn_right_x + axis_min_gap
                    && right_x + axis_min_gap <= final_label_left_x
                {
                    ui.painter().galley(
                        pos2(left_x, rect.bottom() - 10.0 - g.size().y * 0.5),
                        g,
                        axis_ink,
                    );
                    last_drawn_right_x = right_x;
                }
            }

            let slot_rect = Rect::from_min_max(
                pos2(cx - slot_w * 0.5, rect.top()),
                pos2(cx + slot_w * 0.5, base_y),
            );
            let slot_resp = ui.interact(
                slot_rect,
                ui.id().with(("llm-bar", i, pt.start_unix)),
                Sense::hover(),
            );
            if slot_resp.hovered() {
                ui.painter().rect_stroke(
                    slot_rect,
                    CornerRadius::same(3),
                    Stroke::new(1.0_f32, p.accent.gamma_multiply(0.65)),
                    StrokeKind::Inside,
                );
                slot_resp.on_hover_text(format!(
                    "When: {}\nAccount(s): {}\nPurpose(s): {}\nCalls: {}  ·  Total: {} tok\nFresh in: {} · Cached in: {} ({:.1}%)\nOutput: {}\nActual billed: {} · Market API equiv: ~{}{}",
                    pt.span_label,
                    pt.accounts_summary,
                    pt.purposes_summary,
                    pt.calls,
                    fmt_int(total_pt),
                    fmt_int(pt.input_fresh),
                    fmt_int(pt.input_cached),
                    pt.cache_ratio * 100.0,
                    fmt_int(pt.output_tokens),
                    fmt_usd(pt.actual_usd),
                    fmt_usd(pt.market_usd),
                    if pt.rate_limited > 0 {
                        format!("\n{} rate-limit / quota hit(s) in this window", pt.rate_limited)
                    } else {
                        String::new()
                    }
                ));
            }
        }

        if cache_pts.len() >= 2 {
            ui.painter()
                .add(Shape::line(cache_pts, Stroke::new(1.75_f32, p.green)));
        }
    });
}

fn show_economics_comparison_card(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.accent), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Actual Spend vs. Market API Equivalent")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let net = r.total.net_cache_savings_usd;
                if net > 0.0001 {
                    badge(
                        ui,
                        &format!("Net cache +{}", fmt_usd(net)),
                        p.green,
                        p,
                    );
                } else if net < -0.0001 {
                    badge(
                        ui,
                        &format!("Net cache {}", fmt_usd(net)),
                        p.amber,
                        p,
                    )
                    .on_hover_text(format!(
                        "Gross read savings {} minus cache write surcharge {}",
                        fmt_usd(r.total.gross_cache_read_savings_usd),
                        fmt_usd(r.total.cache_write_surcharge_usd),
                    ));
                }
            });
        });
        ui.add_space(8.0);

        let mut rows: Vec<(&str, f64, Color32, String)> = vec![
            (
                "Uncached API baseline",
                r.total.uncached_equiv_usd,
                p.muted,
                "Commercial API cost if zero prompt tokens were cached".to_owned(),
            ),
            (
                "Market API equivalent",
                r.total.market_equiv_usd,
                p.accent,
                "Inferred commercial API price with observed prompt caching & cache writes".to_owned(),
            ),
            (
                r.total.billed_provenance_label(),
                r.total.actual_billed_usd,
                if r.total.has_estimated_spend() && !r.total.has_measured_spend() {
                    p.amber
                } else {
                    p.green
                },
                format!(
                    "Measured provider charges: {} · Estimated pay-per-token: {} ($0.00 for Free API / OAuth / Self-hosted)",
                    fmt_usd(r.total.measured_billed_usd),
                    fmt_usd(r.total.estimated_billed_usd),
                ),
            ),
        ];

        if let Some(sub) = r.subscription_roi.first() {
            rows.push((
                "OAuth monthly plan",
                sub.monthly_usd,
                p.purple,
                format!("Configured monthly subscription ({})", sub.plan_label),
            ));
        }
        if r.cloud_summary.total_instance_cost_usd > 0.0 {
            rows.push((
                "Deployed Cloud instances",
                r.cloud_summary.total_instance_cost_usd,
                p.blue,
                format!(
                    "{} deployed instance(s) · {} covered by credits · {} net cash",
                    r.cloud_summary.instances.len(),
                    fmt_usd(r.cloud_summary.total_credits_used_usd),
                    fmt_usd(r.cloud_summary.total_net_cash_usd)
                ),
            ));
        }
        if r.colab_summary.calls > 0 || r.colab_summary.estimated_cu_cost_usd > 0.0 {
            let colab_tip = if r.colab_summary.plan_monthly_usd.is_some_and(|m| m <= 0.0) {
                format!(
                    "{:.2}h · ~{:.2} CU (Free tier · $0) across {} runtime(s)",
                    r.colab_summary.billed_hours,
                    r.colab_summary.estimated_cu_burned,
                    r.colab_summary.runtimes.len().max(1),
                )
            } else {
                format!(
                    "{:.2}h · ~{:.2} CU @ {}/CU across {} runtime(s)",
                    r.colab_summary.billed_hours,
                    r.colab_summary.estimated_cu_burned,
                    fmt_usd_rate(ctrl.config.colab_hosting.effective_usd_per_cu()),
                    r.colab_summary.runtimes.len().max(1),
                )
            };
            rows.push((
                "Google Colab compute",
                r.colab_summary.estimated_cu_cost_usd,
                p.blue,
                colab_tip,
            ));
        }
        if r.local_summary.calls > 0 || r.local_summary.actual_power_usd > 0.0 {
            rows.push((
                "Local hardware power",
                r.local_summary.actual_power_usd,
                p.teal,
                format!(
                    "{:.2}h × {}/hr ({})",
                    r.local_summary.billed_hours,
                    fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd()),
                    ctrl.config.local_hosting.hardware_label
                ),
            ));
        }

        let max_val = rows
            .iter()
            .map(|x| x.1)
            .fold(0.0_f64, f64::max)
            .max(0.0001);

        for (label, val, col, tip) in rows {
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(148.0, 16.0),
                    egui::Label::new(RichText::new(label).size(11.0).color(p.text)).truncate(),
                );
                let avail = (ui.available_width() - 68.0).max(40.0);
                let (rect, resp) = ui.allocate_exact_size(vec2(avail, 10.0), Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(4), p.plinth);
                let frac = (val / max_val).clamp(0.0, 1.0) as f32;
                if frac > 0.0 {
                    let bar = Rect::from_min_size(
                        rect.min,
                        vec2((rect.width() * frac).max(3.0), rect.height()),
                    );
                    ui.painter().rect_filled(bar, CornerRadius::same(4), col);
                }
                resp.on_hover_text(tip);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(fmt_usd(val))
                            .monospace()
                            .size(11.0)
                            .strong()
                            .color(if val > 0.0 {
                                p.ink_on(col, p.panel)
                            } else {
                                p.muted
                            }),
                    );
                });
            });
            ui.add_space(3.0);
        }
    });
}

fn show_billing_mix_compact_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.teal), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Billing Modes & Hosting Controls")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Configure Cloud / Credits / Rates →")
                                .size(11.0)
                                .color(p.ink_on(p.accent, p.panel)),
                        )
                        .frame(false),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    ctrl.tab = TrackerTab::Economics;
                }
            });
        });
        ui.add_space(8.0);
        if r.by_billing.is_empty() {
            ui.label(RichText::new("No calls recorded yet.").color(p.muted));
            return;
        }
        for (&mode, bucket) in &r.by_billing {
            let tone = billing_color(mode, p);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                badge(ui, mode.short_badge(), tone, p);
                ui.label(
                    RichText::new(format!(
                        "{} tok · {} calls",
                        compact_tokens(bucket.total_tokens),
                        fmt_int(bucket.calls)
                    ))
                    .strong()
                    .size(11.5)
                    .color(p.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let billed_tag = if bucket.has_measured_spend() && !bucket.has_estimated_spend()
                    {
                        "Measured"
                    } else if bucket.has_estimated_spend() && !bucket.has_measured_spend() {
                        "Est. API"
                    } else {
                        "Billed"
                    };
                    ui.label(
                        RichText::new(format!(
                            "{billed_tag} {} · Market ~{}",
                            fmt_usd(bucket.actual_billed_usd),
                            fmt_usd(bucket.market_equiv_usd)
                        ))
                        .monospace()
                        .size(11.0)
                        .color(p.ink_on(tone, p.panel)),
                    );
                });
            });
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
        let verified_digest: Vec<String> = r
            .accounts
            .iter()
            .filter_map(|a| {
                let lbl = a.verified_plan_label.as_deref()?;
                let price = match a.verified_monthly_usd {
                    Some(m) if m > 0.0 => format!(" ({}/mo)", fmt_usd_short(m)),
                    Some(_) => " ($0)".to_owned(),
                    None => String::new(),
                };
                Some(format!("{lbl}{price}"))
            })
            .collect();
        if !verified_digest.is_empty() {
            ui.label(
                RichText::new(format!("Verified live plans: {}", verified_digest.join(" · ")))
                    .size(10.5)
                    .color(p.ink_on(p.teal, p.panel)),
            );
        }
        if let Some(sub) = r.subscription_roi.first() {
            let m_txt = sub
                .value_multiplier
                .map(|m| format!("{m:.1}× market value"))
                .unwrap_or_else(|| "active".to_owned());
            ui.label(
                RichText::new(format!(
                    "Paid OAuth plan: {} ({}/mo) · {m_txt}",
                    sub.plan_label,
                    fmt_usd_short(sub.monthly_usd)
                ))
                .size(10.5)
                .color(p.ink_on(p.purple, p.panel)),
            );
        }
        if r.cloud_summary.total_credit_pool_usd > 0.0 || !r.cloud_summary.instances.is_empty() {
            ui.label(
                RichText::new(format!(
                    "Cloud credits & deployments: {} instance(s) · {} used / {} left",
                    r.cloud_summary.instances.len(),
                    fmt_usd(r.cloud_summary.total_credits_used_usd),
                    fmt_usd(r.cloud_summary.total_credits_remaining_usd)
                ))
                .size(10.5)
                .color(p.ink_on(p.blue, p.panel)),
            );
        }
        if r.colab_summary.calls > 0 || r.colab_summary.live_balance_cu.is_some() {
            let bal_part = r
                .colab_summary
                .live_balance_cu
                .map(|b| format!(" · {b:.1} CU left"))
                .unwrap_or_default();
            ui.label(
                RichText::new(format!(
                    "Google Colab CLI: {} tok ({} calls) · ~{:.2} CU{bal_part}",
                    compact_tokens(r.colab_summary.total_tokens),
                    fmt_int(r.colab_summary.calls),
                    r.colab_summary.estimated_cu_burned,
                ))
                .size(10.5)
                .color(p.ink_on(p.blue, p.panel)),
            );
        }
        if r.local_summary.calls > 0 {
            ui.label(
                RichText::new(format!(
                    "Local ({}): {} tok ({} calls) · power {}",
                    ctrl.config.local_hosting.hardware_label,
                    compact_tokens(r.local_summary.total_tokens),
                    fmt_int(r.local_summary.calls),
                    fmt_usd(r.local_summary.actual_power_usd)
                ))
                .size(10.5)
                .color(p.ink_on(p.teal, p.panel)),
            );
        }
        ui.add_space(4.0);
        if ui
            .add(
                egui::Button::new(
                    RichText::new(format!(
                        "Inspect all {} accounts & their exact task purposes →",
                        r.accounts.len()
                    ))
                    .size(11.0)
                    .color(p.ink_on(p.teal, p.panel)),
                )
                .frame(false),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            ctrl.tab = TrackerTab::Accounts;
        }
    });
}

// ───────────────────────────── Tab 2: Accounts & Purposes Ledger ─────────────────────────────

fn show_accounts_and_purposes_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let now = super::pricing::now_unix();
    let mut config_changed = false;

    ui.label(
        RichText::new(
            "Every distinct API key or OAuth account detected across your studios, when it was used, which models it ran, and every concrete purpose/task it served. Give any account a friendly name to track personal vs. team/work credentials cleanly.",
        )
        .size(11.5)
        .color(p.muted),
    );
    ui.add_space(8.0);

    if r.accounts.is_empty() {
        design::state_card(
            ui,
            design::StateKind::Empty,
            "No accounts observed",
            "No API keys, OAuth accounts, or local endpoints have logged invocations in this scope and time window.",
            |_| {},
        );
        return;
    }

    let mut select_account_filter: Option<String> = None;
    let mut select_task_scope: Option<(PathBuf, String)> = None;

    for acct in &r.accounts {
        let tone = billing_color(acct.billing_mode, p);
        let is_filtered = ctrl.filter_account.as_deref() == Some(acct.account_key.as_str());
        let card_accent = if acct.quota_blocked_now {
            Some(p.coral)
        } else if is_filtered {
            Some(p.accent)
        } else {
            Some(tone)
        };
        let card_resp = section_card(p)
            .stroke(Stroke::new(
                if is_filtered { 1.3_f32 } else { 1.0_f32 },
                if acct.quota_blocked_now {
                    p.coral.gamma_multiply(0.65)
                } else if is_filtered {
                    p.accent
                } else {
                    p.border
                },
            ))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    badge(ui, acct.billing_mode.short_badge(), tone, p);
                    ui.label(
                        RichText::new(&acct.display_name)
                            .strong()
                            .size(14.0)
                            .color(p.text),
                    );
                    badge(ui, &format!("acct:{}", acct.short_hash), p.muted, p)
                        .on_hover_text("Safe one-way credential fingerprint (never stores raw API keys or tokens).");
                    if let Some(sk) = &acct.safe_key_label {
                        if !acct.display_name.contains(sk.as_str()) {
                            badge(ui, sk, p.teal, p);
                        }
                    }
                    if let Some(plan_lbl) = &acct.verified_plan_label {
                        let price_tag = match acct.verified_monthly_usd {
                            Some(m) if m > 0.0 => format!(" ({}/mo)", fmt_usd_short(m)),
                            Some(_) => " ($0)".to_owned(),
                            None => String::new(),
                        };
                        let plan_tone = match acct.verified_monthly_usd {
                            Some(m) if m > 0.0 => p.purple,
                            Some(_) => p.green,
                            None => p.teal,
                        };
                        let tip = if acct.billing_mode == BillingMode::ColabCompute
                            && ctrl.config.colab_hosting.has_explicit_plan()
                        {
                            match (&acct.verified_source, acct.verified_at_unix) {
                                (Some(src), Some(ts)) => format!(
                                    "Selected Colab plan tier · live balance via {src} on {}",
                                    fmt_utc_datetime(ts)
                                ),
                                (Some(src), None) => {
                                    format!("Selected Colab plan tier · live balance via {src}")
                                }
                                _ => "Selected Colab plan tier (configured in Economics → Cloud & Credits)"
                                    .to_owned(),
                            }
                        } else {
                            match (&acct.verified_source, acct.verified_at_unix) {
                                (Some(src), Some(ts)) => {
                                    format!("Verified live via {src} on {}", fmt_utc_datetime(ts))
                                }
                                (Some(src), None) => format!("Verified live via {src}"),
                                _ => "Live retrieved account plan".to_owned(),
                            }
                        };
                        badge(ui, &format!("{plan_lbl}{price_tag}"), plan_tone, p)
                            .on_hover_text(tip);
                    }
                    if let Some(rem_cu) = acct.verified_remaining_cu {
                        let cu_txt = match acct.verified_included_cu.filter(|&v| v > 0.0) {
                            Some(inc) => format!("{rem_cu:.1}/{inc:.0} CU left"),
                            None => format!("{rem_cu:.1} CU left"),
                        };
                        let is_free_plan = acct.verified_monthly_usd.is_some_and(|m| m <= 0.0);
                        let cu_tone = colab_cu_balance_tone(rem_cu, is_free_plan, p);
                        badge(ui, &cu_txt, cu_tone, p)
                            .on_hover_text("Live remaining Google Colab Compute Units balance.");
                    }
                    for hw_lbl in &acct.colab_accelerators {
                        badge(ui, hw_lbl, p.teal, p)
                            .on_hover_text("Observed remote Google Colab accelerator hardware.");
                    }
                    if acct.quota_blocked_now {
                        badge(ui, "QUOTA BLOCKED NOW", p.coral, p);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let filter_lbl = if is_filtered {
                            "Clear filter"
                        } else {
                            "Filter Observatory →"
                        };
                        if theme::tinted_btn(ui, filter_lbl, p.accent).clicked() {
                            select_account_filter = Some(acct.account_key.clone());
                        }
                        if theme::ghost_btn(ui, "Rename").clicked() {
                            ctrl.renaming_account = Some(acct.account_key.clone());
                            ctrl.rename_account_buf = acct.display_name.clone();
                        }
                    });
                });

                // Inline nickname editor for this account
                if ctrl.renaming_account.as_deref() == Some(acct.account_key.as_str()) {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Account nickname:").size(11.0).color(p.muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.rename_account_buf)
                                .hint_text("e.g. Personal Free Key, Work ChatGPT Plus…")
                                .desired_width(240.0),
                        );
                        if theme::primary_btn(ui, "Save name").clicked() {
                            let clean = ctrl.rename_account_buf.trim().to_owned();
                            if clean.is_empty() {
                                ctrl.config.account_nicknames.remove(&acct.account_key);
                            } else {
                                ctrl.config
                                    .account_nicknames
                                    .insert(acct.account_key.clone(), clean);
                            }
                            ctrl.renaming_account = None;
                            config_changed = true;
                        }
                        if theme::ghost_btn(ui, "Cancel").clicked() {
                            ctrl.renaming_account = None;
                        }
                    });
                }

                ui.add_space(5.0);
                // When & Volumes summary line
                let cache_str = acct
                    .metrics
                    .cache_hit_ratio()
                    .map(|v| format!("{:.1}% cache", v * 100.0))
                    .unwrap_or_else(|| "— cache".into());
                let billed_tag = if acct.metrics.has_measured_spend()
                    && !acct.metrics.has_estimated_spend()
                {
                    "Measured"
                } else if acct.metrics.has_estimated_spend() && !acct.metrics.has_measured_spend()
                {
                    "Est. API"
                } else {
                    "Actual"
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.label(
                        RichText::new(format!(
                            "WHEN USED: {}  (last {})",
                            fmt_span(acct.first_used_unix, acct.last_used_unix),
                            fmt_relative_age(acct.last_used_unix, now)
                        ))
                        .monospace()
                        .size(10.5)
                        .color(p.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} calls · {} tok · {cache_str} · {billed_tag} {} · Market ~{}",
                            fmt_int(acct.metrics.calls),
                            compact_tokens(acct.metrics.total_tokens),
                            fmt_usd(acct.metrics.actual_billed_usd),
                            fmt_usd(acct.metrics.market_equiv_usd)
                        ))
                        .monospace()
                        .size(10.5)
                        .color(p.ink_on(tone, p.panel)),
                    );
                });

                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("Models run on this account: {}", acct.models.join(", ")))
                        .size(10.5)
                        .color(p.muted),
                );
                if let Some(err) = &acct.last_error {
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(format!("Latest provider error: {}", clip_str(err, 140)))
                            .monospace()
                            .size(10.0)
                            .color(p.ink_on(p.coral, p.panel)),
                    );
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "PURPOSES / TASKS SERVED BY THIS ACCOUNT ({})",
                        acct.purposes.len()
                    ))
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(0.8)
                    .color(p.muted),
                );
                ui.add_space(4.0);

                let max_p_tok = acct
                    .purposes
                    .iter()
                    .map(|x| x.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for purp in &acct.purposes {
                    let row_resp = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.hairline))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(clip_str(&purp.work_title, 96))
                                        .strong()
                                        .size(11.5)
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · Billed {} · Market ~{}",
                                            compact_tokens(purp.metrics.total_tokens),
                                            fmt_usd(purp.metrics.actual_billed_usd),
                                            fmt_usd(purp.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(3.0);
                            mini_metric_bar(
                                ui,
                                purp.metrics.total_tokens,
                                max_p_tok,
                                purp.metrics.cache_hit_ratio(),
                                &format!(
                                    "When: {}  ·  Studio: {}  ·  {} calls  ·  {} cache",
                                    fmt_span(purp.first_unix, purp.last_unix),
                                    purp.workspace_name,
                                    fmt_int(purp.metrics.calls),
                                    purp.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into())
                                ),
                                p,
                            );
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click to inspect this exact task in Observatory");
                    if row_resp.clicked() {
                        select_task_scope = Some((purp.workspace_dir.clone(), purp.work_id.clone()));
                    }
                    ui.add_space(4.0);
                }
            });
        design::specimen_card_chrome(
            ui.painter(),
            card_resp.response.rect,
            10.0,
            card_accent,
            p,
            p.dark,
        );
        ui.add_space(8.0);
    }

    if config_changed {
        ctrl.save_config();
        ctrl.recompute();
    }
    if let Some(ak) = select_account_filter {
        if ctrl.filter_account.as_deref() == Some(ak.as_str()) {
            ctrl.filter_account = None;
        } else {
            ctrl.filter_account = Some(ak);
            ctrl.tab = TrackerTab::Overview;
        }
        ctrl.recompute();
    }
    if let Some((ws, wid)) = select_task_scope {
        ctrl.scope = TrackerScope::Task {
            workspace: ws,
            work_id: wid,
        };
        ctrl.tab = TrackerTab::Overview;
        ctrl.recompute();
    }
}

// ───────────────────────────── Tab 3: Breakdown ─────────────────────────────

fn show_breakdown_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
    let sub_tabs = [
        (BreakdownKind::Tasks, "Tasks", Some(r.tasks.len())),
        (BreakdownKind::Models, "Models & Rates", Some(r.models.len())),
        (BreakdownKind::Personas, "Personas", Some(r.personas.len())),
        (BreakdownKind::Workspaces, "Workspaces", Some(r.workspaces.len())),
        (BreakdownKind::Providers, "Providers", Some(r.providers.len())),
    ];
    design::segmented_tabs(
        ui,
        "llm-tracker-breakdown-tabs",
        &mut ctrl.breakdown,
        &sub_tabs,
        Some(p.teal),
    );
    ui.add_space(8.0);

    match ctrl.breakdown {
        BreakdownKind::Tasks => {
            show_section_card(ui, p, Some(p.teal), |ui| {
                ui.label(
                    RichText::new("Per-Task Token Volume, Account Used & Dates (click any task to scope)")
                        .strong()
                        .size(13.0)
                        .color(p.text),
                );
                ui.add_space(6.0);
                let max_tok = r
                    .tasks
                    .iter()
                    .map(|t| t.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for task in &r.tasks {
                    let row_resp = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            0.8_f32,
                            if task.quota_blocked_now {
                                p.coral.gamma_multiply(0.6)
                            } else {
                                p.hairline
                            },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                badge(
                                    ui,
                                    if task.open { "OPEN" } else { "DONE" },
                                    if task.open { p.teal } else { p.muted },
                                    p,
                                );
                                if task.quota_blocked_now {
                                    badge(ui, "429 QUOTA", p.coral, p);
                                }
                                ui.label(
                                    RichText::new(clip_str(&task.work_title, 56))
                                        .strong()
                                        .size(12.0)
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Billed {} · Market ~{}",
                                            fmt_usd(task.metrics.actual_billed_usd),
                                            fmt_usd(task.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                            mini_metric_bar(
                                ui,
                                task.metrics.total_tokens,
                                max_tok,
                                task.metrics.cache_hit_ratio(),
                                &format!(
                                    "When: {}  ·  Account: {}  ·  Studio: {}  ·  {} calls · {} tok · {} cache",
                                    fmt_span(task.first_call_unix, task.last_call_unix),
                                    task.accounts_used.join(", "),
                                    task.workspace_name,
                                    task.metrics.calls,
                                    compact_tokens(task.metrics.total_tokens),
                                    task.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into())
                                ),
                                p,
                            );
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click to scope tracker to this task");
                    if row_resp.clicked() {
                        ctrl.scope = TrackerScope::Task {
                            workspace: task.workspace_dir.clone(),
                            work_id: task.work_id.clone(),
                        };
                        ctrl.tab = TrackerTab::Overview;
                        ctrl.recompute();
                    }
                    ui.add_space(5.0);
                }
            });
        }

        BreakdownKind::Models => {
            show_section_card(ui, p, Some(p.accent), |ui| {
                ui.label(
                    RichText::new("Models, Billing Modes & Resolved Market Rates")
                        .strong()
                        .size(13.0)
                        .color(p.text),
                );
                ui.add_space(6.0);
                let max_tok = r
                    .models
                    .iter()
                    .map(|m| m.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for m in &r.models {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.hairline))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                badge(
                                    ui,
                                    m.billing_mode.short_badge(),
                                    billing_color(m.billing_mode, p),
                                    p,
                                );
                                ui.label(
                                    RichText::new(&m.model)
                                        .monospace()
                                        .strong()
                                        .size(12.0)
                                        .color(p.text),
                                );
                                badge(ui, m.rate_source.label(), p.muted, p).on_hover_text(format!(
                                    "Resolved market rate via {} → {}",
                                    m.rate_source.label(),
                                    m.matched_id
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Edit rate / mode")
                                                    .size(10.5)
                                                    .color(p.ink_on(p.accent, p.field)),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        ctrl.editing_model = Some(m.model.clone());
                                        ctrl.edit_in_str = format!("{:.3}", m.rate.input_per_m);
                                        ctrl.edit_cached_str =
                                            format!("{:.3}", m.rate.cached_read_per_m);
                                        ctrl.edit_write_str =
                                            format!("{:.3}", m.rate.cache_write_per_m);
                                        ctrl.edit_write_1h = m.rate.cache_write_1h_per_m;
                                        ctrl.edit_out_str = format!("{:.3}", m.rate.output_per_m);
                                        ctrl.tab = TrackerTab::Economics;
                                        ctrl.econ_tab = EconomicsSubTab::MarketRates;
                                    }
                                    let billed_tag = if m.metrics.has_measured_spend()
                                        && !m.metrics.has_estimated_spend()
                                    {
                                        "Measured"
                                    } else if m.metrics.has_estimated_spend()
                                        && !m.metrics.has_measured_spend()
                                    {
                                        "Est."
                                    } else {
                                        "Billed"
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{billed_tag} {} · Market ~{} (net cache {})",
                                            fmt_usd(m.metrics.actual_billed_usd),
                                            fmt_usd(m.metrics.market_equiv_usd),
                                            fmt_usd(m.metrics.net_cache_savings_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                            mini_metric_bar(
                                ui,
                                m.metrics.total_tokens,
                                max_tok,
                                m.metrics.cache_hit_ratio(),
                                &format!(
                                    "When: {} · {} · {} calls · {} tok · Rate: ${:.2} in / ${:.2} cache / ${:.2} write / ${:.2} out per 1M",
                                    fmt_span(m.first_unix, m.last_unix),
                                    m.provider_label,
                                    m.metrics.calls,
                                    compact_tokens(m.metrics.total_tokens),
                                    m.rate.input_per_m,
                                    m.rate.cached_read_per_m,
                                    m.rate.cache_write_per_m,
                                    m.rate.output_per_m,
                                ),
                                p,
                            );
                        });
                    ui.add_space(5.0);
                }
            });
        }

        BreakdownKind::Personas => {
            show_section_card(ui, p, Some(p.purple), |ui| {
                ui.label(
                    RichText::new("Per-Persona Token & Cache Breakdown (click to filter Calls)")
                        .strong()
                        .size(13.0)
                        .color(p.text),
                );
                ui.add_space(6.0);
                let max_tok = r
                    .personas
                    .iter()
                    .map(|a| a.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for per in &r.personas {
                    let row_resp = egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.hairline))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&per.actor_label)
                                        .strong()
                                        .size(12.5)
                                        .color(p.text),
                                );
                                badge(ui, &per.primary_model, p.teal, p);
                                badge(ui, &per.account_display, p.muted, p);
                                if per.metrics.rate_limited_429 > 0 {
                                    badge(
                                        ui,
                                        &format!("{} × 429", per.metrics.rate_limited_429),
                                        p.coral,
                                        p,
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Market ~{} · {} tok",
                                            fmt_usd(per.metrics.market_equiv_usd),
                                            compact_tokens(per.metrics.total_tokens)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                            mini_metric_bar(
                                ui,
                                per.metrics.total_tokens,
                                max_tok,
                                per.metrics.cache_hit_ratio(),
                                &format!(
                                    "When: {} · Studio: {} · {} calls ({} ok, {} rej, {} fail) · {} cache",
                                    fmt_span(per.first_unix, per.last_unix),
                                    per.workspace_name,
                                    per.metrics.calls,
                                    per.metrics.accepted,
                                    per.metrics.rejected,
                                    per.metrics.provider_failed,
                                    per.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into())
                                ),
                                p,
                            );
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Click to filter Calls tab to this persona");
                    if row_resp.clicked() {
                        ctrl.call_search = per.actor_label.clone();
                        ctrl.call_filter = CallFilter::All;
                        ctrl.tab = TrackerTab::Calls;
                    }
                    ui.add_space(5.0);
                }
            });
        }

        BreakdownKind::Workspaces => {
            show_section_card(ui, p, Some(p.blue), |ui| {
                ui.label(
                    RichText::new("Global Workspaces on This Machine")
                        .strong()
                        .size(13.0)
                        .color(p.text),
                );
                ui.add_space(6.0);
                let max_tok = r
                    .workspaces
                    .iter()
                    .map(|w| w.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for ws in &r.workspaces {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            0.8_f32,
                            if ws.quota_blocked_now {
                                p.coral.gamma_multiply(0.55)
                            } else {
                                p.hairline
                            },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&ws.name)
                                        .strong()
                                        .size(12.5)
                                        .color(p.text),
                                );
                                badge(ui, &format!("{} tasks", ws.work_count), p.muted, p);
                                if ws.quota_blocked_now {
                                    badge(ui, "429 QUOTA", p.coral, p);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Open studio →")
                                                    .size(10.5)
                                                    .color(p.ink_on(p.teal, p.field)),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        actions.push(TrackerAction::OpenWorkspace(ws.dir.clone()));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Filter scope")
                                                    .size(10.5)
                                                    .color(p.ink_on(p.accent, p.field)),
                                            )
                                            .frame(false),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        ctrl.scope = TrackerScope::Workspace(ws.dir.clone());
                                        ctrl.tab = TrackerTab::Overview;
                                        ctrl.recompute();
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "Billed {} · Market ~{}",
                                            fmt_usd(ws.metrics.actual_billed_usd),
                                            fmt_usd(ws.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                            mini_metric_bar(
                                ui,
                                ws.metrics.total_tokens,
                                max_tok,
                                ws.metrics.cache_hit_ratio(),
                                &format!(
                                    "When: {}  ·  Account: {}  ·  {} calls · {} tok · {} cache",
                                    fmt_span(ws.first_call_unix, ws.last_call_unix),
                                    ws.accounts_used.join(", "),
                                    fmt_int(ws.metrics.calls),
                                    compact_tokens(ws.metrics.total_tokens),
                                    ws.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into())
                                ),
                                p,
                            );
                        });
                    ui.add_space(5.0);
                }
            });
        }

        BreakdownKind::Providers => {
            show_section_card(ui, p, Some(p.teal), |ui| {
                ui.label(
                    RichText::new("Providers & Health Status")
                        .strong()
                        .size(13.0)
                        .color(p.text),
                );
                ui.add_space(6.0);
                let max_tok = r
                    .providers
                    .iter()
                    .map(|pr| pr.metrics.total_tokens)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for prov in &r.providers {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            0.85_f32,
                            if prov.quota_blocked_now {
                                p.coral.gamma_multiply(0.6)
                            } else {
                                p.hairline
                            },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&prov.provider_label)
                                        .strong()
                                        .size(12.5)
                                        .color(p.text),
                                );
                                badge(
                                    ui,
                                    prov.billing_mode.short_badge(),
                                    billing_color(prov.billing_mode, p),
                                    p,
                                );
                                if prov.billing_mode == BillingMode::ColabCompute {
                                    if let Some(bal) = r.colab_summary.live_balance_cu {
                                        badge(ui, &format!("{bal:.1} CU left"), p.blue, p);
                                    }
                                }
                                badge(ui, &fmt_utc_datetime(prov.last_call_unix), p.muted, p);
                                if prov.quota_blocked_now {
                                    badge(ui, "QUOTA BLOCKED", p.coral, p);
                                } else if let Some(code) = prov.last_status {
                                    badge(
                                        ui,
                                        &format!("HTTP {code}"),
                                        if code == 200 { p.green } else { p.amber },
                                        p,
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} tok · Billed {} · Market ~{} (net cache {})",
                                            compact_tokens(prov.metrics.total_tokens),
                                            fmt_usd(prov.metrics.actual_billed_usd),
                                            fmt_usd(prov.metrics.market_equiv_usd),
                                            fmt_usd(prov.metrics.net_cache_savings_usd),
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.ink_on(p.accent, p.field)),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                            mini_metric_bar(
                                ui,
                                prov.metrics.total_tokens,
                                max_tok,
                                prov.metrics.cache_hit_ratio(),
                                &format!(
                                    "{} calls · {} tok · Cache {} · Net cache {}",
                                    fmt_int(prov.metrics.calls),
                                    compact_tokens(prov.metrics.total_tokens),
                                    prov.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into()),
                                    fmt_usd(prov.metrics.net_cache_savings_usd),
                                ),
                                p,
                            );
                            if let Some(err) = &prov.last_error {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(clip_str(err, 140))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.ink_on(p.coral, p.field)),
                                );
                            }
                        });
                    ui.add_space(5.0);
                }
            });
        }
    }
}

fn mini_metric_bar(
    ui: &mut Ui,
    tokens: u64,
    max_tokens: u64,
    cache_ratio: Option<f64>,
    caption: &str,
    p: theme::Palette,
) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), p.plinth);
    let frac = (tokens as f64 / max_tokens.max(1) as f64).clamp(0.0, 1.0) as f32;
    if frac > 0.0 {
        let total_w = (rect.width() * frac).max(3.0);
        let full_bar = Rect::from_min_size(rect.min, vec2(total_w, rect.height()));
        ui.painter()
            .rect_filled(full_bar, CornerRadius::same(3), p.teal);
        if let Some(cr) = cache_ratio {
            let cached_w = (total_w * cr as f32).min(total_w);
            if cached_w >= 2.0 {
                let c_bar = Rect::from_min_size(rect.min, vec2(cached_w, rect.height()));
                ui.painter()
                    .rect_filled(c_bar, CornerRadius::same(3), p.green);
            }
        }
    }
    ui.add_space(3.0);
    ui.label(RichText::new(caption).size(10.5).color(p.muted));
}

// ───────────────────────────── Tab 4: Economics & Hosting (Actual Usage, Credits & Deployments) ─────────────────────────────

fn show_economics_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let mut changed = false;

    if let Some(msg) = ctrl.status_notice.clone() {
        ui.horizontal(|ui| {
            badge(ui, &msg, p.green, p);
            if ui.small_button("Dismiss").clicked() {
                ctrl.status_notice = None;
            }
        });
        ui.add_space(6.0);
    }

    // Always-visible top summary ribbon — strictly ACTUAL usage & real credit accounts!
    show_economics_verdict_ribbon(ui, ctrl, r, p);
    ui.add_space(10.0);

    let credit_n = ctrl
        .config
        .cloud_hosting
        .credit_sources
        .iter()
        .filter(|s| s.enabled)
        .count();
    let inst_n = ctrl
        .config
        .cloud_hosting
        .deployed_instances
        .iter()
        .filter(|i| i.enabled)
        .count();
    let colab_rt_n = r.colab_summary.runtimes.len();
    let cloud_badge = (inst_n + colab_rt_n > 0)
        .then_some(inst_n + colab_rt_n)
        .or_else(|| (credit_n > 0).then_some(credit_n));
    let local_badge = (r.local_summary.calls > 0).then_some(r.local_summary.calls as usize);
    let rates_badge = (!r.models.is_empty()).then_some(r.models.len());

    let econ_tabs = [
        (EconomicsSubTab::Overview, "Overview", None),
        (EconomicsSubTab::CloudCredits, "Cloud & Credits", cloud_badge),
        (EconomicsSubTab::LocalRig, "Local Rig", local_badge),
        (EconomicsSubTab::MarketRates, "Market Rates", rates_badge),
    ];
    if design::segmented_tabs(
        ui,
        "llm-tracker-econ-subtabs",
        &mut ctrl.econ_tab,
        &econ_tabs,
        Some(p.accent),
    ) {
        ui.ctx().request_repaint();
    }
    ui.add_space(10.0);

    match ctrl.econ_tab {
        EconomicsSubTab::Overview => {
            if show_econ_overview_pillar(ui, ctrl, r, p) {
                changed = true;
            }
        }
        EconomicsSubTab::CloudCredits => {
            if show_econ_cloud_pillar(ui, ctrl, r, p) {
                changed = true;
            }
        }
        EconomicsSubTab::LocalRig => {
            if show_econ_local_pillar(ui, ctrl, r, p) {
                changed = true;
            }
        }
        EconomicsSubTab::MarketRates => {
            if show_econ_rates_pillar(ui, ctrl, r, p) {
                changed = true;
            }
        }
    }

    if changed {
        ctrl.save_config();
        ctrl.recompute();
    }
}

fn show_economics_verdict_ribbon(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let sub_monthly_total: f64 = r.subscription_roi.iter().map(|s| s.monthly_usd).sum();
    let cs = &r.cloud_summary;
    let colab = &r.colab_summary;
    let ls = &r.local_summary;

    let mut spend_parts = Vec::new();
    for acct in &r.accounts {
        if acct.billing_mode == BillingMode::ColabCompute {
            continue;
        }
        if let Some(lbl) = &acct.verified_plan_label {
            match acct.verified_monthly_usd {
                Some(m) if m > 0.0 && acct.verified_month_matches_usage => {
                    spend_parts.push(format!("{lbl} ({}/mo)", fmt_usd_short(m)));
                }
                Some(m) if m <= 0.0 => {
                    spend_parts.push(format!("{lbl} ($0)"));
                }
                _ => {}
            }
        }
    }
    if r.total.actual_billed_usd > 0.0001 {
        spend_parts.push(format!("{} API", fmt_usd(r.total.actual_billed_usd)));
    }
    if cs.total_net_cash_usd > 0.0001 {
        spend_parts.push(format!("{} cloud cash", fmt_usd(cs.total_net_cash_usd)));
    }
    let colab_spend_usd = if colab.calls > 0 || colab.estimated_cu_burned > 0.005 {
        let plan_lbl = colab
            .plan_label
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Google Colab");
        match colab.plan_monthly_usd {
            Some(m) if m > 0.0 => {
                let overage_cu = colab
                    .included_monthly_cu
                    .map_or(0.0, |inc| (colab.estimated_cu_burned - inc).max(0.0));
                let overage_usd = overage_cu * ctrl.config.colab_hosting.effective_usd_per_cu();
                if overage_usd > 0.0001 {
                    spend_parts.push(format!(
                        "{plan_lbl} ({}/mo + {} overage · ~{:.2} CU)",
                        fmt_usd_short(m),
                        fmt_usd(overage_usd),
                        colab.estimated_cu_burned,
                    ));
                } else {
                    spend_parts.push(format!(
                        "{plan_lbl} ({}/mo · ~{:.2} CU)",
                        fmt_usd_short(m),
                        colab.estimated_cu_burned,
                    ));
                }
                m + overage_usd
            }
            Some(_) => {
                spend_parts.push(format!("{plan_lbl} ($0)"));
                0.0
            }
            None => {
                let slug = ctrl
                    .config
                    .colab_hosting
                    .plan_slug
                    .trim()
                    .to_ascii_lowercase();
                let is_explicit_payg =
                    matches!(slug.as_str(), "payg" | "pay_as_you_go" | "colab_payg");
                if is_explicit_payg && ctrl.config.colab_hosting.effective_usd_per_cu() > 0.0 {
                    if colab.estimated_cu_burned > 0.005 || colab.estimated_cu_cost_usd > 0.0001 {
                        spend_parts.push(format!(
                            "{plan_lbl} (~{:.2} CU · ~{})",
                            colab.estimated_cu_burned,
                            fmt_usd(colab.estimated_cu_cost_usd),
                        ));
                    }
                    colab.estimated_cu_cost_usd
                } else {
                    if colab.estimated_cu_burned > 0.005 {
                        if ctrl.config.colab_hosting.has_explicit_plan() {
                            spend_parts.push(format!(
                                "{plan_lbl} (~{:.2} CU)",
                                colab.estimated_cu_burned,
                            ));
                        } else {
                            spend_parts.push(format!(
                                "~{:.2} CU Colab",
                                colab.estimated_cu_burned,
                            ));
                        }
                    }
                    0.0
                }
            }
        }
    } else {
        0.0
    };
    if ls.actual_power_usd > 0.0001 {
        spend_parts.push(format!("{} local power", fmt_usd(ls.actual_power_usd)));
    }
    let real_out_of_pocket = r.total.actual_billed_usd
        + sub_monthly_total
        + cs.total_net_cash_usd
        + colab_spend_usd
        + ls.actual_power_usd;
    let real_sub = if spend_parts.is_empty() {
        format!("Across {} observed accounts", r.accounts.len())
    } else {
        spend_parts.join(" + ")
    };

    let active_credit_accts = ctrl
        .config
        .cloud_hosting
        .credit_sources
        .iter()
        .filter(|s| s.enabled && s.amount_usd > 0.0)
        .count();
    let show_openrouter_credits = matches!(r.scope, TrackerScope::Global)
        || r.accounts
            .iter()
            .any(|a| a.provider_label.to_ascii_lowercase().contains("openrouter"));
    let (cred_val, cred_sub, cred_tone) = if active_credit_accts > 0 {
        (
            fmt_usd(cs.total_credits_remaining_usd),
            format!(
                "{} used of {} across {} cloud {}",
                fmt_usd(cs.total_credits_used_usd),
                fmt_usd(cs.total_credit_pool_usd),
                active_credit_accts,
                if active_credit_accts == 1 {
                    "account"
                } else {
                    "accounts"
                }
            ),
            if cs.total_credits_remaining_usd > 0.0 {
                p.green
            } else {
                p.coral
            },
        )
    } else if let Some(bal_cu) = colab.live_balance_cu {
        let rate_note = colab
            .live_consumption_rate_hourly
            .filter(|&v| v > 0.0)
            .map(|r| format!(" · {r:.2} CU/hr"))
            .unwrap_or_default();
        let is_free_plan = colab.plan_monthly_usd.is_some_and(|m| m <= 0.0);
        (
            format!("{bal_cu:.1} CU"),
            format!("Google Colab live balance{rate_note}"),
            colab_cu_balance_tone(bal_cu, is_free_plan, p),
        )
    } else if let Some(or) = show_openrouter_credits
        .then_some(r.openrouter_free.as_ref())
        .flatten()
    {
        if let Some(kq) = &or.key_quota {
            if kq.is_free_tier {
                (
                    "$0.00".to_owned(),
                    "OpenRouter Free tier · 0 cloud credit accts".to_owned(),
                    p.muted,
                )
            } else if let Some(rem) = kq.limit_remaining_usd {
                (
                    fmt_usd(rem),
                    "OpenRouter key credits · 0 cloud credit accts".to_owned(),
                    p.teal,
                )
            } else {
                (
                    "$0.00".to_owned(),
                    "No cloud credit accounts registered".to_owned(),
                    p.muted,
                )
            }
        } else {
            (
                "$0.00".to_owned(),
                "No cloud credit accounts registered".to_owned(),
                p.muted,
            )
        }
    } else {
        (
            "$0.00".to_owned(),
            "No cloud credit accounts registered".to_owned(),
            p.muted,
        )
    };

    let self_hosted_tokens = cs
        .total_deployed_tokens
        .saturating_add(colab.total_tokens)
        .saturating_add(ls.total_tokens);
    let self_hosted_api =
        cs.total_deployed_api_equiv_usd + colab.hypothetical_api_usd + ls.hypothetical_api_usd;
    let (sh_val, sh_sub, sh_tone) = if self_hosted_tokens > 0 {
        let mut parts = Vec::new();
        if cs.total_deployed_tokens > 0 {
            parts.push(format!("Cloud {}", compact_tokens(cs.total_deployed_tokens)));
        }
        if colab.total_tokens > 0 {
            parts.push(format!("Colab {}", compact_tokens(colab.total_tokens)));
        }
        if ls.total_tokens > 0 {
            parts.push(format!("Local {}", compact_tokens(ls.total_tokens)));
        }
        (
            format!("{} tok", compact_tokens(self_hosted_tokens)),
            format!("{} · ~{} API eq", parts.join(" + "), fmt_usd(self_hosted_api)),
            if colab.total_tokens > 0 && cs.total_deployed_tokens == 0 && ls.total_tokens == 0 {
                p.blue
            } else {
                p.teal
            },
        )
    } else if !cs.instances.is_empty() {
        (
            format!("{} deployed", cs.instances.len()),
            format!(
                "0 matched tok yet · {} cloud billed",
                fmt_usd(cs.total_instance_cost_usd)
            ),
            p.blue,
        )
    } else {
        (
            "0 tok".to_owned(),
            "No local, Colab, or cloud-deployed calls yet".to_owned(),
            p.muted,
        )
    };

    let cards = [
        (
            "ACTUAL SPEND",
            fmt_usd(real_out_of_pocket),
            real_sub,
            if real_out_of_pocket <= 0.001 {
                p.green
            } else {
                p.purple
            },
        ),
        (
            "HYPOTHETICAL API VALUE",
            format!("~{}", fmt_usd(r.total.market_equiv_usd)),
            format!(
                "Market rate for {} tok ({} calls)",
                compact_tokens(r.total.total_tokens),
                fmt_int(r.total.calls)
            ),
            p.accent,
        ),
        ("CLOUD CREDITS LEFT", cred_val, cred_sub, cred_tone),
        ("SELF-HOSTED USAGE", sh_val, sh_sub, sh_tone),
    ];

    responsive_grid_4(ui, cards.len(), |col, idx| {
        let (k, ref v, ref sub, tone) = cards[idx];
        let inner = egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(0.9_f32, p.border))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(11, 8))
            .shadow(p.shadow())
            .show(col, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(k)
                        .monospace()
                        .size(9.0)
                        .extra_letter_spacing(0.7)
                        .color(p.muted),
                );
                ui.label(
                    RichText::new(v)
                        .strong()
                        .size(18.0)
                        .color(p.ink_on(tone, p.panel)),
                );
                ui.add(egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).truncate());
            });
        design::specimen_card_chrome(
            col.painter(),
            inner.response.rect,
            9.0,
            Some(tone),
            p,
            p.dark,
        );
    });
}

// ── Pillar 1: Active Accounts & Actual Hosting Usage Rollup (ZERO What-If Charts!) ──

fn show_econ_overview_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let changed = false;

    // Section A: Real Observed Provider Accounts & Live-Retrieved Funding Provenance (READ-ONLY — NEVER FAKE!)
    show_section_card(ui, p, Some(p.teal), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(
                    "Observed Provider Accounts — Live-Verified Plans, Actual Spend & Hypothetical API Value",
                )
                .strong()
                .size(13.0)
                .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::tinted_btn(ui, "Refresh live plans", p.accent)
                    .on_hover_text(
                        "Re-query actual live subscription tier, key quota & Colab Compute Units from Codex, OpenRouter, and Google Colab CLI (stored per billing month)",
                    )
                    .clicked()
                {
                    ctrl.refresh_live_plans();
                }
                badge(
                    ui,
                    &format!(
                        "{} observed {}",
                        r.accounts.len(),
                        if r.accounts.len() == 1 {
                            "account"
                        } else {
                            "accounts"
                        }
                    ),
                    p.teal,
                    p,
                );
            });
        });
        ui.label(
            RichText::new(
                "Actual account plans & quotas are retrieved live from each provider (Codex account/read, OpenRouter /api/v1/key & Google Colab CLI) and cached per billing month so plan changes never overwrite past months.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        if r.accounts.is_empty() {
            ui.label(
                RichText::new("No accounts observed in this scope and time window yet.")
                    .size(11.5)
                    .color(p.muted),
            );
        }

        for acct in &r.accounts {
            let tone = billing_color(acct.billing_mode, p);
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.85_f32, tone.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        badge(ui, acct.billing_mode.short_badge(), tone, p);
                        ui.label(
                            RichText::new(&acct.display_name)
                                .strong()
                                .size(13.0)
                                .color(p.text),
                        );
                        badge(ui, &format!("acct:{}", acct.short_hash), p.muted, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} tok · {} calls",
                                    fmt_span(acct.first_used_unix, acct.last_used_unix),
                                    compact_tokens(acct.metrics.total_tokens),
                                    fmt_int(acct.metrics.calls)
                                ))
                                .monospace()
                                .size(10.5)
                                .color(p.muted),
                            );
                        });
                    });
                    ui.add_space(6.0);

                    match acct.billing_mode {
                        BillingMode::SubscriptionOAuth => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if let Some(plan_lbl) = &acct.verified_plan_label {
                                    let (plan_text, plan_tone) = match acct.verified_monthly_usd {
                                        Some(m) if m > 0.0 => (
                                            format!("Actual plan: {plan_lbl} ({}/mo list)", fmt_usd_short(m)),
                                            p.purple,
                                        ),
                                        Some(_) => (format!("Actual plan: {plan_lbl} ($0/mo)"), p.green),
                                        None => (format!("Actual plan: {plan_lbl}"), p.teal),
                                    };
                                    badge(ui, &plan_text, plan_tone, p);
                                    if let (Some(src), Some(ts)) =
                                        (&acct.verified_source, acct.verified_at_unix)
                                    {
                                        let month_note = if acct.verified_month_matches_usage {
                                            format!("Verified via {src} · {}", fmt_utc_datetime(ts))
                                        } else {
                                            format!(
                                                "Current plan via {src} ({}) · prior month unrecorded",
                                                fmt_utc_datetime(ts)
                                            )
                                        };
                                        ui.label(
                                            RichText::new(month_note)
                                                .size(10.0)
                                                .color(p.muted),
                                        );
                                    }
                                } else {
                                    let lower_prov = acct.provider_label.to_ascii_lowercase();
                                    let retrieving_copy = if lower_prov.contains("colab") {
                                        "Plan: Retrieving live from Google Colab CLI…"
                                    } else if lower_prov.contains("chatgpt")
                                        || lower_prov.contains("openai")
                                        || lower_prov.contains("codex")
                                    {
                                        "Plan: Retrieving live from Codex…"
                                    } else {
                                        "Plan: Retrieving live from provider…"
                                    };
                                    badge(ui, retrieving_copy, p.amber, p);
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    match acct.verified_monthly_usd {
                                        Some(m) if m > 0.0 && acct.verified_month_matches_usage => {
                                            let mult = acct.metrics.market_equiv_usd / m;
                                            badge(
                                                ui,
                                                &format!("{mult:.1}× plan value"),
                                                p.purple,
                                                p,
                                            );
                                            let eff_m = (acct.metrics.total_tokens > 0).then_some(
                                                m * 1_000_000.0
                                                    / acct.metrics.total_tokens as f64,
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "Plan {}/mo → Hypothetical API ~{}{}",
                                                    fmt_usd_short(m),
                                                    fmt_usd(acct.metrics.market_equiv_usd),
                                                    eff_m
                                                        .map(|e| format!(" ({}/1M)", fmt_usd(e)))
                                                        .unwrap_or_default()
                                                ))
                                                .monospace()
                                                .size(10.5)
                                                .color(p.accent),
                                            );
                                        }
                                        Some(_) => {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Actual $0.00 → Hypothetical API ~{}",
                                                    fmt_usd(acct.metrics.market_equiv_usd)
                                                ))
                                                .monospace()
                                                .size(10.5)
                                                .color(p.green),
                                            );
                                        }
                                        None => {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Hypothetical API ~{}",
                                                    fmt_usd(acct.metrics.market_equiv_usd)
                                                ))
                                                .monospace()
                                                .size(10.5)
                                                .color(p.accent),
                                            );
                                        }
                                    }
                                });
                            });
                            if acct.plan_history.len() > 1 {
                                ui.add_space(4.0);
                                let trail = acct
                                    .plan_history
                                    .iter()
                                    .map(|(mo, lbl, usd)| match usd {
                                        Some(m) if *m > 0.0 => {
                                            format!("{mo}: {lbl} ({}/mo)", fmt_usd_short(*m))
                                        }
                                        Some(_) => format!("{mo}: {lbl} ($0)"),
                                        None => format!("{mo}: {lbl}"),
                                    })
                                    .collect::<Vec<_>>()
                                    .join("  →  ");
                                ui.label(
                                    RichText::new(format!("Recorded plan history: {trail}"))
                                        .monospace()
                                        .size(9.5)
                                        .color(p.muted),
                                );
                            }
                        }
                        BillingMode::FreeApi => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let plan_lbl = acct
                                    .verified_plan_label
                                    .as_deref()
                                    .unwrap_or("Provider Free Tier");
                                badge(ui, &format!("Actual plan: {plan_lbl} ($0)"), p.green, p);
                                if acct.provider_label.to_ascii_lowercase().contains("openrouter") {
                                    if let Some(or) = &r.openrouter_free {
                                        let matched_kq = or
                                            .all_key_quotas
                                            .iter()
                                            .find(|k| {
                                                !acct.account_sha256.is_empty()
                                                    && k.matched_account_hashes
                                                        .iter()
                                                        .any(|h| h == &acct.account_sha256)
                                            })
                                            .or(or.key_quota.as_ref());
                                        if let Some(kq) = matched_kq {
                                            if kq.is_free_tier {
                                                if let Some(lim) = kq.limit_usd {
                                                    badge(
                                                        ui,
                                                        &format!(
                                                            "Key safety cap: {} (not cash)",
                                                            fmt_usd_short(lim)
                                                        ),
                                                        p.muted,
                                                        p,
                                                    );
                                                }
                                            }
                                        }
                                        if or.daily_limit_hit_today {
                                            badge(
                                                ui,
                                                &format!("{0}/{0} daily cap hit", or.daily_cap),
                                                p.coral,
                                                p,
                                            );
                                        }
                                    }
                                }
                                if let (Some(src), Some(ts)) =
                                    (&acct.verified_source, acct.verified_at_unix)
                                {
                                    ui.label(
                                        RichText::new(format!(
                                            "Verified via {src} · {}",
                                            fmt_utc_datetime(ts)
                                        ))
                                        .size(10.0)
                                        .color(p.muted),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Actual $0.00 → Hypothetical API ~{}",
                                            fmt_usd(acct.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.ink_on(p.green, p.field)),
                                    );
                                });
                            });
                        }
                        BillingMode::PayPerToken => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(
                                    RichText::new("Funding: Direct Pay-Per-Token API Key")
                                        .size(11.0)
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let billed_tag = if acct.metrics.has_measured_spend()
                                        && !acct.metrics.has_estimated_spend()
                                    {
                                        "Measured"
                                    } else if acct.metrics.has_estimated_spend()
                                        && !acct.metrics.has_measured_spend()
                                    {
                                        "Est. API"
                                    } else {
                                        "Billed"
                                    };
                                    ui.label(
                                        RichText::new(format!(
                                            "{billed_tag} {} · Market ~{}",
                                            fmt_usd(acct.metrics.actual_billed_usd),
                                            fmt_usd(acct.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.ink_on(p.amber, p.field)),
                                    );
                                });
                            });
                        }
                        BillingMode::CloudSelfHosted => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Funding: Deployed Cloud GPU Instance")
                                        .size(11.0)
                                        .color(p.text),
                                );
                                if ui.small_button("View Cloud Deployments →").clicked() {
                                    ctrl.econ_tab = EconomicsSubTab::CloudCredits;
                                }
                            });
                        }
                        BillingMode::ColabCompute => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if let Some(plan_lbl) = &acct.verified_plan_label {
                                    let plan_text = match acct.verified_monthly_usd {
                                        Some(m) if m > 0.0 => {
                                            format!("Plan: {plan_lbl} ({}/mo)", fmt_usd_short(m))
                                        }
                                        Some(_) => format!("Plan: {plan_lbl} ($0/mo)"),
                                        None => format!("Plan: {plan_lbl}"),
                                    };
                                    badge(ui, &plan_text, p.blue, p);
                                } else if let Some(live) = &ctrl.colab_live {
                                    let (lbl, tone) = colab_live_status_badge(live, p);
                                    badge(ui, lbl, tone, p).on_hover_text(&live.status_summary);
                                } else {
                                    badge(
                                        ui,
                                        "Plan: Retrieving live from Google Colab CLI…",
                                        p.amber,
                                        p,
                                    );
                                }
                                if let Some(rem_cu) = acct.verified_remaining_cu {
                                    let cu_lbl = match acct.verified_included_cu.filter(|&v| v > 0.0)
                                    {
                                        Some(inc) => format!("{rem_cu:.1} / {inc:.0} CU left"),
                                        None => format!("{rem_cu:.1} CU left"),
                                    };
                                    let is_free_plan =
                                        acct.verified_monthly_usd.is_some_and(|m| m <= 0.0);
                                    badge(
                                        ui,
                                        &cu_lbl,
                                        colab_cu_balance_tone(rem_cu, is_free_plan, p),
                                        p,
                                    );
                                } else if acct.verified_plan_label.is_some() {
                                    if let Some(live) = &ctrl.colab_live {
                                        let (lbl, tone) = colab_live_status_badge(live, p);
                                        badge(ui, lbl, tone, p)
                                            .on_hover_text(&live.status_summary);
                                    }
                                }
                                for hw_lbl in &acct.colab_accelerators {
                                    badge(ui, hw_lbl, p.teal, p);
                                }
                                if ui.small_button("View Colab Runtimes →").clicked() {
                                    ctrl.econ_tab = EconomicsSubTab::CloudCredits;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Est. ~{:.2} CU (~{}) → Hypothetical API ~{}",
                                            acct.colab_estimated_cu_burned,
                                            fmt_usd(acct.colab_estimated_cu_cost_usd),
                                            fmt_usd(acct.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.ink_on(p.blue, p.field)),
                                    );
                                });
                            });
                            if let (Some(src), Some(ts)) =
                                (&acct.verified_source, acct.verified_at_unix)
                            {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(format!(
                                        "Verified via {src} · {}",
                                        fmt_utc_datetime(ts)
                                    ))
                                    .size(10.0)
                                    .color(p.muted),
                                );
                            }
                        }
                        BillingMode::LocalSelfHosted => {
                            let local_acct_count = r
                                .accounts
                                .iter()
                                .filter(|a| a.billing_mode == BillingMode::LocalSelfHosted)
                                .count();
                            let acct_power_usd = if local_acct_count <= 1 {
                                r.local_summary.actual_power_usd
                            } else {
                                (acct.metrics.elapsed_ms_total as f64 / 3_600_000.0)
                                    * ctrl.config.local_hosting.hourly_power_usd()
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Funding: Local Hardware ({})",
                                        ctrl.config.local_hosting.hardware_label
                                    ))
                                    .size(11.0)
                                    .color(p.text),
                                );
                                if ui.small_button("View Local Hardware Usage →").clicked() {
                                    ctrl.econ_tab = EconomicsSubTab::LocalRig;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Actual $0.00 (power {}) → Hypothetical API ~{}",
                                            fmt_usd(acct_power_usd),
                                            fmt_usd(acct.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.green),
                                    );
                                });
                            });
                        }
                    }
                });
            ui.add_space(6.0);
        }
    });

    ui.add_space(10.0);

    // Section B: Actual Self-Hosted Infrastructure Summary (Cloud Deployments + Local Hardware)
    let cs = &r.cloud_summary;
    let ls = &r.local_summary;

    responsive_two_col_mut(
        ui,
        ctrl,
        720.0,
        |ui, ctrl| {
            // Left card: Cloud Credits & Deployed LLM Instances (ACTUAL ONLY)
            show_section_card(ui, p, Some(p.blue), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Cloud Credits & Deployed LLMs")
                            .strong()
                            .size(12.5)
                            .color(p.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Manage Cloud & Credits →")
                                        .size(10.5)
                                        .color(p.ink_on(p.blue, p.panel)),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            ctrl.econ_tab = EconomicsSubTab::CloudCredits;
                        }
                    });
                });
                ui.add_space(6.0);
                if cs.allocations.is_empty()
                    && cs.instances.is_empty()
                    && r.colab_summary.calls == 0
                    && r.colab_summary.live_balance_cu.is_none()
                {
                    ui.label(
                        RichText::new("No cloud credit accounts, Colab runtimes, or deployed LLM instances registered yet.")
                            .size(11.0)
                            .color(p.muted),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Connect Google Colab CLI (GPU/TPU) or register GCP / AWS / RunPod / Lambda credits and deployed GPU instances to track exact CU/credit burn, token volume, and hypothetical API value.",
                        )
                        .size(10.5)
                        .color(p.muted),
                    );
                } else {
                    if r.colab_summary.calls > 0 || r.colab_summary.live_balance_cu.is_some() {
                        let colab = &r.colab_summary;
                        let bal_str = colab
                            .live_balance_cu
                            .map(|b| format!("{b:.1} CU left"))
                            .unwrap_or_else(|| "balance —".to_owned());
                        ui.label(
                            RichText::new(format!(
                                "Google Colab CLI: {} runtime(s) · {} tok ({} calls) · ~{:.2} CU · {bal_str}",
                                colab.runtimes.len(),
                                compact_tokens(colab.total_tokens),
                                fmt_int(colab.calls),
                                colab.estimated_cu_burned,
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.ink_on(p.blue, p.panel)),
                        );
                    }
                    if !cs.allocations.is_empty() || !cs.instances.is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "Credits: {} used · {} left (pool {})",
                                fmt_usd(cs.total_credits_used_usd),
                                fmt_usd(cs.total_credits_remaining_usd),
                                fmt_usd(cs.total_credit_pool_usd)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.ink_on(p.green, p.panel)),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Deployed instances: {} · Actual traffic: {} tok ({} calls)",
                                cs.instances.len(),
                                compact_tokens(cs.total_deployed_tokens),
                                fmt_int(cs.total_deployed_calls)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.text),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Instance cost: {} (net cash {}) · Hypothetical API: ~{}",
                                fmt_usd(cs.total_instance_cost_usd),
                                fmt_usd(cs.total_net_cash_usd),
                                fmt_usd(cs.total_deployed_api_equiv_usd)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.ink_on(p.accent, p.panel)),
                        );
                    }
                }
            });
        },
        |ui, ctrl| {
            let hw = &ctrl.local_hw;
            // Right card: Local Machine Hardware & Actual Local Usage (ACTUAL ONLY)
            show_section_card(ui, p, Some(p.teal), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Local Hardware Usage (This Machine)")
                            .strong()
                            .size(12.5)
                            .color(p.text),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Inspect Local Hardware →")
                                        .size(10.5)
                                        .color(p.ink_on(p.teal, p.panel)),
                                )
                                .frame(false),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            ctrl.econ_tab = EconomicsSubTab::LocalRig;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "{} · {:.1} GB RAM · {:.0}W ({}/hr)",
                        hw.recommended_rig_label,
                        hw.ram_total_gb,
                        ctrl.config.local_hosting.load_watts,
                        fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd())
                    ))
                    .size(10.5)
                    .color(p.ink_on(p.teal, p.panel)),
                );
                ui.add_space(3.0);
                if ls.calls == 0 {
                    ui.label(
                        RichText::new(
                            "Actual local usage: 0 calls · 0 tok · $0.00 power · $0.00 hypothetical API.",
                        )
                        .monospace()
                        .size(10.5)
                        .color(p.muted),
                    );
                } else {
                    let speed_suffix =
                        fmt_tok_s(ls.avg_measured_decode_tok_s, ls.effective_output_tok_s)
                            .map(|s| format!(" · {s}"))
                            .unwrap_or_default();
                    ui.label(
                        RichText::new(format!(
                            "Actual local usage: {} tok ({} calls) · {:.2}h{speed_suffix}",
                            compact_tokens(ls.total_tokens),
                            fmt_int(ls.calls),
                            ls.billed_hours
                        ))
                        .monospace()
                        .size(10.5)
                        .color(p.text),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Electricity: {} · Hypothetical API: ~{} (saved {})",
                            fmt_usd(ls.actual_power_usd),
                            fmt_usd(ls.hypothetical_api_usd),
                            fmt_usd(ls.savings_vs_api_usd)
                        ))
                        .monospace()
                        .size(10.5)
                        .color(p.ink_on(p.green, p.panel)),
                    );
                }
            });
        },
    );

    changed
}

// ── Pillar 2: Google Colab CLI Runtimes, Cloud Credit Accounts & Deployed Cloud LLM Instances ──

fn show_econ_colab_section(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    let colab = &r.colab_summary;

    show_section_card(ui, p, Some(p.blue), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            badge(ui, BillingMode::ColabCompute.short_badge(), p.blue, p);
            ui.label(
                RichText::new("1. Google Colab CLI — Live Compute Units & GPU / TPU Runtimes")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            if let Some(email) = &colab.live_account_email {
                badge(ui, email, p.teal, p);
            }
            if let Some(plan_lbl) = &colab.plan_label {
                if !plan_lbl.eq_ignore_ascii_case("google colab cli") {
                    let plan_badge = match colab.plan_monthly_usd {
                        Some(m) if m > 0.0 => format!("{plan_lbl} ({}/mo)", fmt_usd_short(m)),
                        Some(_) => format!("{plan_lbl} ($0/mo)"),
                        None => plan_lbl.clone(),
                    };
                    badge(ui, &plan_badge, p.purple, p);
                }
            }
            let colab_is_free = colab.plan_monthly_usd.is_some_and(|m| m <= 0.0);
            if let Some(bal) = colab.live_balance_cu {
                let bal_tone = colab_cu_balance_tone(bal, colab_is_free, p);
                let bal_txt = match colab.included_monthly_cu.filter(|&v| v > 0.0) {
                    Some(inc) => format!("{bal:.1} / {inc:.0} CU left"),
                    None => format!("{bal:.1} CU left"),
                };
                badge(ui, &bal_txt, bal_tone, p);
            } else if let Some(live) = &ctrl.colab_live {
                let (lbl, tone) = colab_live_status_badge(live, p);
                badge(ui, lbl, tone, p).on_hover_text(&live.status_summary);
            } else if ctrl.has_colab_workspace() {
                badge(
                    ui,
                    "Plan: Retrieving live from Google Colab CLI…",
                    p.amber,
                    p,
                );
            }
            if let Some(rate) = colab.live_consumption_rate_hourly.filter(|&v| v > 0.0) {
                badge(ui, &format!("{rate:.2} CU/hr live"), p.teal, p);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ctrl.has_colab_workspace()
                    && theme::tinted_btn(ui, "Refresh Colab usage", p.blue)
                        .on_hover_text("Re-query `colab whoami` and `colab usage` in background")
                        .clicked()
                {
                    ctrl.refresh_live_plans();
                }
            });
        });
        ui.label(
            RichText::new(
                "Tracks remote Google Colab GPU (T4, L4, G4, A100, H100) and TPU (v5e-1, v6e-1) inference routed over google-colab-cli strictly separately from host workstation specs and manual cloud GPU instances.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        // Compact plan tier, CU valuation & runtime hours controls (persisted in EconomicsConfig)
        const COLAB_PLAN_CHOICES: &[(&str, &str)] = &[
            ("", "Auto / Live (no plan price assumed)"),
            ("free", "Google Colab Free ($0 · 0 CU)"),
            ("payg", "Colab Pay As You Go (prepaid CU)"),
            ("pro", "Colab Pro ($9.99/mo · 100 CU)"),
            ("pro_plus", "Colab Pro+ ($49.99/mo · 500 CU)"),
            ("ai_pro", "Google AI Pro ($19.99/mo · 100 CU)"),
            ("ai_ultra", "Google AI Ultra ($249.99/mo · 500 CU)"),
            ("enterprise", "Colab Enterprise"),
        ];
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
            ui.label(RichText::new("Colab Plan:").size(11.0).color(p.muted));
            let cur_slug = ctrl.config.colab_hosting.plan_slug.trim().to_ascii_lowercase();
            let cur_label = COLAB_PLAN_CHOICES
                .iter()
                .find(|(slug, _)| *slug == cur_slug)
                .map(|(_, lbl)| *lbl)
                .unwrap_or("Auto / Live (no plan price assumed)");
            egui::ComboBox::from_id_salt("colab-plan-tier-picker")
                .selected_text(RichText::new(cur_label).size(10.5))
                .width(235.0)
                .show_ui(ui, |ui| {
                    for &(slug, lbl) in COLAB_PLAN_CHOICES {
                        if ui.selectable_label(cur_slug == slug, lbl).clicked() {
                            ctrl.config.colab_hosting.plan_slug = slug.to_owned();
                            changed = true;
                        }
                    }
                });
            ui.label(RichText::new("Valuation:").size(11.0).color(p.muted));
            if ui
                .add(
                    egui::DragValue::new(&mut ctrl.config.colab_hosting.usd_per_cu)
                        .speed(0.005)
                        .range(0.0..=5.0)
                        .prefix("$")
                        .suffix("/CU")
                        .fixed_decimals(2),
                )
                .on_hover_text("Reference USD per Compute Unit (published PAYG rate is ~$0.10/CU = $9.99 / 100 CU).")
                .changed()
            {
                changed = true;
            }
            ui.separator();
            ui.label(RichText::new("Runtime Hours:").size(11.0).color(p.muted));
            if ui
                .selectable_label(
                    !ctrl.config.colab_hosting.use_manual_hours,
                    format!("Auto ({:.2}h)", colab.active_hours),
                )
                .clicked()
            {
                ctrl.config.colab_hosting.use_manual_hours = false;
                changed = true;
            }
            if ui
                .selectable_label(ctrl.config.colab_hosting.use_manual_hours, "Manual")
                .clicked()
            {
                ctrl.config.colab_hosting.use_manual_hours = true;
                changed = true;
            }
            if ctrl.config.colab_hosting.use_manual_hours
                && ui
                    .add(
                        egui::DragValue::new(&mut ctrl.config.colab_hosting.manual_runtime_hours)
                            .speed(0.25)
                            .range(0.0..=100_000.0)
                            .suffix(" h")
                            .fixed_decimals(1),
                    )
                    .changed()
            {
                changed = true;
            }
        });

        ui.add_space(8.0);

        let overall_speed = fmt_tok_s(colab.avg_measured_decode_tok_s, colab.effective_output_tok_s);
        let cache_pct = colab
            .cache_hit_ratio()
            .map(|ratio| format!("{:.1}% cache", ratio * 100.0))
            .unwrap_or_else(|| "cache —".to_owned());
        let speed_sub = overall_speed
            .as_deref()
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();
        let colab_is_free = colab.plan_monthly_usd.is_some_and(|m| m <= 0.0);
        let (bal_val, bal_sub, bal_tone) = if let Some(bal) = colab.live_balance_cu {
            let rate_str = colab
                .live_consumption_rate_hourly
                .filter(|&v| v > 0.0)
                .map(|r| format!("{r:.2} CU/hr · ~{:.1}h left", bal / r))
                .unwrap_or_else(|| {
                    colab
                        .live_active_assignments
                        .map(|n| format!("{n} active runtime{}", if n == 1 { "" } else { "s" }))
                        .unwrap_or_else(|| "Live via colab usage".to_owned())
                });
            (
                format!("{bal:.1} CU"),
                rate_str,
                colab_cu_balance_tone(bal, colab_is_free, p),
            )
        } else {
            let sub = if let Some(live) = &ctrl.colab_live {
                if !live.cli_available {
                    "Colab CLI not installed · run `ai-personas colab install-cli`".to_owned()
                } else if live.connected {
                    "CU balance unavailable (signed in; retry `Refresh Colab usage`)".to_owned()
                } else {
                    live.status_summary.clone()
                }
            } else if ctrl.has_colab_workspace() {
                "Retrieving live CU from Google Colab CLI…".to_owned()
            } else {
                "No Colab workspaces detected yet".to_owned()
            };
            ("—".to_owned(), sub, p.muted)
        };
        let compute_note = if colab.elapsed_ms_total > 0 {
            format!(" · {} compute", fmt_duration_ms(colab.elapsed_ms_total))
        } else {
            String::new()
        };
        let cu_sub = if colab.plan_monthly_usd.is_some_and(|m| m <= 0.0) {
            format!("{:.2}h{compute_note} · $0 Free tier", colab.billed_hours)
        } else {
            format!(
                "{:.2}h{compute_note} · ~{} @ {}/CU",
                colab.billed_hours,
                fmt_usd(colab.estimated_cu_cost_usd),
                fmt_usd_rate(ctrl.config.colab_hosting.effective_usd_per_cu()),
            )
        };
        let hyp_sub = if colab.total_tokens > 0 {
            let cache_note = if colab.net_cache_savings_usd > 0.0001 {
                format!(
                    " (incl. ~{} net cache savings)",
                    fmt_usd(colab.net_cache_savings_usd)
                )
            } else {
                String::new()
            };
            format!(
                "{}{} vs API · {}{cache_note}",
                if colab.savings_vs_api_usd >= 0.0 { "+" } else { "" },
                fmt_usd(colab.savings_vs_api_usd),
                colab
                    .effective_usd_per_m_tokens
                    .map(|e| format!("{}/1M tok", fmt_usd(e)))
                    .unwrap_or_else(|| "—".to_owned()),
            )
        } else {
            "Commercial API equivalent of Colab tokens".to_owned()
        };
        let kpi_tiles = [
            ("LIVE CU BALANCE", bal_val, bal_sub, bal_tone),
            (
                "COLAB TOKENS & SPEED",
                format!("{} tok", compact_tokens(colab.total_tokens)),
                format!(
                    "{} calls · {} in ({cache_pct}) · {} out{speed_sub}",
                    fmt_int(colab.calls),
                    compact_tokens(colab.input_tokens),
                    compact_tokens(colab.output_tokens),
                ),
                if colab.total_tokens > 0 { p.blue } else { p.muted },
            ),
            (
                "EST. COMPUTE UNITS",
                format!("~{:.2} CU", colab.estimated_cu_burned),
                cu_sub,
                if colab.estimated_cu_burned > 0.005 {
                    p.teal
                } else {
                    p.muted
                },
            ),
            (
                "HYPOTHETICAL API VALUE",
                format!("~{}", fmt_usd(colab.hypothetical_api_usd)),
                hyp_sub,
                if colab.hypothetical_api_usd > 0.0 {
                    p.accent
                } else {
                    p.muted
                },
            ),
        ];
        responsive_grid_4(ui, kpi_tiles.len(), |col, idx| {
            let (k, ref v, ref sub, tone) = kpi_tiles[idx];
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.hairline))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 7))
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(k).monospace().size(9.0).color(p.muted));
                    ui.label(
                        RichText::new(v)
                            .strong()
                            .size(15.0)
                            .color(p.ink_on(tone, p.field)),
                    );
                    ui.add(egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).wrap());
                });
        });

        ui.add_space(10.0);

        if colab.runtimes.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(11, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No Google Colab GPU / TPU calls recorded in this scope yet.")
                            .strong()
                            .size(11.0)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(
                            "Connect a workspace via New workspace → Google Colab (or `ai-personas neural init --colab --colab-gpu a100`) to inspect per-accelerator GPU/TPU runtime cards, live Compute Unit burn, decode tok/s, and commercial API savings here.",
                        )
                        .size(10.5)
                        .color(p.muted),
                    );
                });
        } else {
            ui.label(
                RichText::new("OBSERVED COLAB GPU & TPU RUNTIMES")
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(0.8)
                    .color(p.muted),
            );
            ui.add_space(5.0);
            for rt in &colab.runtimes {
                let kind =
                    RemoteAcceleratorKind::from_variant_and_name(&rt.variant, &rt.accelerator);
                let kind_tone = match kind {
                    RemoteAcceleratorKind::NvidiaGpu => p.blue,
                    RemoteAcceleratorKind::GoogleTpu => p.purple,
                    RemoteAcceleratorKind::CloudCpu => p.teal,
                };
                let accel_headline =
                    format_remote_accelerator(kind, &rt.accelerator, rt.high_mem, rt.memory_gb);
                let tier_badge = remote_hardware_tier_badge(kind, &rt.accelerator, rt.high_mem);
                let mem_spec = format_remote_memory(kind, rt.memory_gb, rt.system_ram_gb);
                let rt_speed = fmt_tok_s(rt.avg_measured_decode_tok_s, rt.effective_output_tok_s);
                let rt_cache = rt
                    .cache_hit_ratio()
                    .map(|ratio| format!("{:.0}% cache", ratio * 100.0))
                    .unwrap_or_else(|| "cache —".to_owned());

                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.85_f32, kind_tone.gamma_multiply(0.5)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(11, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            badge(ui, kind.short_badge(), kind_tone, p);
                            ui.label(
                                RichText::new(&accel_headline)
                                    .strong()
                                    .size(12.5)
                                    .color(p.text),
                            );
                            badge(ui, tier_badge, p.muted, p);
                            badge(ui, &mem_spec, p.teal, p);
                            badge(ui, &rt.engine, p.accent, p);
                            if let Some(bridge) = &rt.bridge_kind {
                                let bridge_lbl = match bridge.as_str() {
                                    "ssh_tunnel" => "SSH Tunnel",
                                    "kernel_proxy" => "Kernel Proxy",
                                    other => other,
                                };
                                badge(ui, bridge_lbl, p.muted, p);
                            }
                            if let Some(spd) = &rt_speed {
                                badge(ui, spd, p.green, p);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let rate_lbl = if rt.cu_rate_is_live {
                                    format!("{:.2} CU/hr live", rt.cu_rate_per_hour)
                                } else {
                                    format!("~{:.2} CU/hr ref", rt.cu_rate_per_hour)
                                };
                                badge(
                                    ui,
                                    &rate_lbl,
                                    if rt.cu_rate_is_live { p.blue } else { p.muted },
                                    p,
                                );
                            });
                        });
                        if let Some(gpu_nm) = &rt.gpu_name {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!("Reported device: {gpu_nm}"))
                                    .monospace()
                                    .size(9.5)
                                    .color(p.muted),
                            );
                        }
                        ui.add_space(6.0);
                        let rt_compute_note = if rt.elapsed_ms_total > 0 {
                            format!(" · {} compute", fmt_duration_ms(rt.elapsed_ms_total))
                        } else {
                            String::new()
                        };
                        let tiles = [
                            (
                                "COMPUTE UNITS & COST",
                                format!("~{:.2} CU", rt.estimated_cu_burned),
                                format!(
                                    "{:.2}h × {:.2} CU/h · ~{}{rt_compute_note}",
                                    rt.active_hours,
                                    rt.cu_rate_per_hour,
                                    fmt_usd(rt.estimated_cu_cost_usd),
                                ),
                                kind_tone,
                            ),
                            (
                                "ACTUAL COLAB TOKENS",
                                format!("{} tok", compact_tokens(rt.total_tokens)),
                                format!(
                                    "{} calls · {} in ({rt_cache}) · {} out",
                                    fmt_int(rt.calls),
                                    compact_tokens(rt.input_tokens),
                                    compact_tokens(rt.output_tokens),
                                ),
                                p.teal,
                            ),
                            (
                                "HYPOTHETICAL API PRICE",
                                format!("~{}", fmt_usd(rt.hypothetical_api_usd)),
                                format!(
                                    "Delta {}{} vs commercial API",
                                    if rt.hypothetical_api_usd >= rt.estimated_cu_cost_usd {
                                        "+"
                                    } else {
                                        ""
                                    },
                                    fmt_usd(rt.hypothetical_api_usd - rt.estimated_cu_cost_usd),
                                ),
                                p.accent,
                            ),
                            (
                                "MODELS & SESSIONS",
                                format!(
                                    "{} model{}",
                                    rt.models_observed.len(),
                                    if rt.models_observed.len() == 1 { "" } else { "s" }
                                ),
                                if rt.session_names.is_empty() {
                                    clip_str(&rt.models_observed.join(", "), 64)
                                } else {
                                    format!(
                                        "{} · session: {}",
                                        clip_str(&rt.models_observed.join(", "), 42),
                                        rt.session_names.join(", ")
                                    )
                                },
                                p.muted,
                            ),
                        ];
                        responsive_grid_4(ui, tiles.len(), |col, idx| {
                            let (k, ref v, ref sub, tone) = tiles[idx];
                            egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(0.75_f32, p.hairline))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(egui::Margin::symmetric(8, 6))
                                .show(col, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(k).monospace().size(8.5).color(p.muted),
                                    );
                                    ui.label(
                                        RichText::new(v)
                                            .strong()
                                            .size(14.0)
                                            .color(p.ink_on(tone, p.panel)),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(sub).size(9.5).color(p.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                        });
                    });
                ui.add_space(6.0);
            }
        }

        // Reference Colab GPU / TPU Accelerator Catalog (T4, L4, G4, A100 40GB/80GB, H100, TPU v5e-1, TPU v6e-1, CPU)
        ui.add_space(6.0);
        egui::CollapsingHeader::new(
            RichText::new(format!(
                "Colab Accelerator Reference Rates ({} GPU / TPU / CPU tiers)",
                COLAB_ACCELERATOR_PRESETS.len()
            ))
            .monospace()
            .size(10.0)
            .color(p.muted),
        )
        .id_salt("colab-accelerator-presets-ref")
        .default_open(colab.runtimes.is_empty() && ctrl.has_colab_workspace())
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
                let usd_per_cu = ctrl.config.colab_hosting.effective_usd_per_cu();
                for preset in COLAB_ACCELERATOR_PRESETS {
                    let kind =
                        RemoteAcceleratorKind::from_variant_and_name(preset.variant, preset.code);
                    let tone = match kind {
                        RemoteAcceleratorKind::NvidiaGpu => p.blue,
                        RemoteAcceleratorKind::GoogleTpu => p.purple,
                        RemoteAcceleratorKind::CloudCpu => p.teal,
                    };
                    let est_hr_usd = preset.ref_cu_per_hour * usd_per_cu;
                    let chip_text = format!(
                        "{} · ~{:.2} CU/h ({}/h)",
                        preset.label,
                        preset.ref_cu_per_hour,
                        fmt_usd_rate(est_hr_usd)
                    );
                    badge(ui, &chip_text, tone, p).on_hover_text(format!(
                        "{} ({})\nAccelerator memory: {}\nReference burn rate: ~{:.2} CU/hr (~{}/hr @ {}/CU)",
                        preset.label,
                        kind.label(),
                        format_remote_memory(
                            kind,
                            (preset.memory_gb > 0.0).then_some(preset.memory_gb),
                            Some(preset.system_ram_gb),
                        ),
                        preset.ref_cu_per_hour,
                        fmt_usd_rate(est_hr_usd),
                        fmt_usd_rate(usd_per_cu),
                    ));
                }
            });
        });
    });

    changed
}

fn show_econ_cloud_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    let cs = &r.cloud_summary;

    // ── Section 1: Google Colab CLI — Live Compute Units & GPU/TPU Runtimes ──
    if show_econ_colab_section(ui, ctrl, r, p) {
        changed = true;
    }
    ui.add_space(10.0);

    // ── Section 2: Where Your Cloud Credits Live & How Much Is Used ──
    show_section_card(ui, p, Some(p.green), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("2. Cloud Credit Accounts — Where Credits Come From & Balance Used")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(
                    ui,
                    "Per-account burn: 1st Claimed Grant → 2nd Purchased → 3rd Cash",
                    p.muted,
                    p,
                );
            });
        });
        ui.label(
            RichText::new(
                "Track each cloud provider account where you have claimed free credits or purchased prepaid balances. Deployed LLM instances below automatically burn credits from their own cloud account.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        if ctrl.config.cloud_hosting.credit_sources.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No cloud credit accounts added yet.")
                            .strong()
                            .size(11.5)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new("Add the cloud account(s) where you hold free trial/grant credits or prepaid GPU balances below.")
                            .size(10.5)
                            .color(p.muted),
                    );
                });
            ui.add_space(8.0);
        } else {
            let mut remove_idx: Option<usize> = None;
            let alloc_map: std::collections::HashMap<&str, &super::pricing::CreditBurnAllocation> =
                cs.allocations
                    .iter()
                    .map(|a| (a.source_id.as_str(), a))
                    .collect();

            for (idx, src) in ctrl
                .config
                .cloud_hosting
                .credit_sources
                .iter_mut()
                .enumerate()
            {
                let tone = match src.kind {
                    CreditKind::ClaimedFree => p.green,
                    CreditKind::PurchasedPrepaid => p.blue,
                };
                let alloc = alloc_map.get(src.id.as_str()).copied();
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(
                        0.85_f32,
                        if src.enabled {
                            tone.gamma_multiply(0.5)
                        } else {
                            p.hairline
                        },
                    ))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            if ui.checkbox(&mut src.enabled, "").changed() {
                                changed = true;
                            }
                            badge(ui, src.kind.burn_order_label(), tone, p);
                            ui.label(
                                RichText::new(&src.account_name)
                                    .strong()
                                    .size(12.0)
                                    .color(if src.enabled { p.text } else { p.muted }),
                            );
                            ui.label(
                                RichText::new(format!("— {}", src.label))
                                    .size(11.0)
                                    .color(p.muted),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(12.0).color(p.coral),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Remove this credit account")
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut src.amount_usd)
                                            .speed(1.0)
                                            .range(0.0..=1_000_000.0)
                                            .prefix("$")
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                if let Some(a) = alloc {
                                    let status = if a.used_usd > 0.001 {
                                        format!(
                                            "Used {} · {} left",
                                            fmt_usd(a.used_usd),
                                            fmt_usd(a.remaining_usd)
                                        )
                                    } else {
                                        format!("$0.00 used · {} left", fmt_usd(a.remaining_usd))
                                    };
                                    ui.label(
                                        RichText::new(status)
                                            .monospace()
                                            .size(10.5)
                                            .color(if a.used_usd > 0.001 { tone } else { p.muted }),
                                    );
                                }
                            });
                        });
                        if let Some(a) = alloc {
                            if a.original_usd > 0.0 {
                                ui.add_space(4.0);
                                let bw = ui.available_width().max(60.0);
                                let (br, _) =
                                    ui.allocate_exact_size(vec2(bw, 5.0), Sense::hover());
                                ui.painter()
                                    .rect_filled(br, CornerRadius::same(2), p.plinth);
                                let used_frac =
                                    (a.used_usd / a.original_usd).clamp(0.0, 1.0) as f32;
                                if used_frac > 0.0 {
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(
                                            br.min,
                                            vec2((br.width() * used_frac).max(3.0), br.height()),
                                        ),
                                        CornerRadius::same(2),
                                        tone,
                                    );
                                }
                            }
                        }
                    });
                ui.add_space(5.0);
            }
            if let Some(idx) = remove_idx {
                ctrl.config.cloud_hosting.credit_sources.remove(idx);
                changed = true;
            }
        }

        // Quick-add cloud credit templates + Custom form
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.label(RichText::new("Add credit account:").size(10.5).color(p.muted));
            for &(acct, lbl, kind, amt) in CLOUD_CREDIT_TEMPLATES {
                let kcol = match kind {
                    CreditKind::ClaimedFree => p.green,
                    CreditKind::PurchasedPrepaid => p.blue,
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!(
                                "+ {acct} ({} · {})",
                                fmt_usd_short(amt),
                                kind.short_label()
                            ))
                            .size(10.0)
                            .color(p.text),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75_f32, kcol.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    let id = format!(
                        "cr-{}-{}",
                        super::pricing::now_unix(),
                        ctrl.config.cloud_hosting.credit_sources.len()
                    );
                    ctrl.config
                        .cloud_hosting
                        .credit_sources
                        .push(CloudCreditSource {
                            id,
                            account_name: acct.to_owned(),
                            label: lbl.to_owned(),
                            kind,
                            amount_usd: amt,
                            enabled: true,
                        });
                    changed = true;
                }
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if ctrl.adding_credit_source {
                            "Close form"
                        } else {
                            "+ Custom credit account…"
                        })
                        .size(10.5)
                        .color(p.accent),
                    )
                    .fill(p.panel.lerp_to_gamma(p.accent, 0.12))
                    .stroke(Stroke::new(0.8_f32, p.accent.gamma_multiply(0.55)))
                    .corner_radius(CornerRadius::same(6)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                ctrl.adding_credit_source = !ctrl.adding_credit_source;
            }
        });

        if ctrl.adding_credit_source {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.9_f32, p.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(7.0, 5.0);
                        ui.label(RichText::new("Account:").size(11.0).color(p.muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.new_credit_account)
                                .hint_text("e.g. Modal · personal, GCP · ml")
                                .desired_width(185.0),
                        );
                        ui.label(RichText::new("Grant / Note:").size(11.0).color(p.muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.new_credit_label)
                                .hint_text("e.g. Free Trial, Prepaid Top-Up")
                                .desired_width(165.0),
                        );
                        if ui
                            .selectable_label(
                                ctrl.new_credit_kind == CreditKind::ClaimedFree,
                                "Claimed Free",
                            )
                            .clicked()
                        {
                            ctrl.new_credit_kind = CreditKind::ClaimedFree;
                        }
                        if ui
                            .selectable_label(
                                ctrl.new_credit_kind == CreditKind::PurchasedPrepaid,
                                "Purchased",
                            )
                            .clicked()
                        {
                            ctrl.new_credit_kind = CreditKind::PurchasedPrepaid;
                        }
                        ui.label(RichText::new("$").size(11.0).color(p.muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.new_credit_amount_str)
                                .desired_width(64.0),
                        );
                        if theme::primary_btn(ui, "Add").clicked() {
                            let amt = ctrl
                                .new_credit_amount_str
                                .trim()
                                .parse::<f64>()
                                .unwrap_or(0.0)
                                .max(0.0);
                            if amt > 0.0 {
                                let acct = if ctrl.new_credit_account.trim().is_empty() {
                                    "Custom Cloud Account".to_owned()
                                } else {
                                    ctrl.new_credit_account.trim().to_owned()
                                };
                                let lbl = if ctrl.new_credit_label.trim().is_empty() {
                                    ctrl.new_credit_kind.short_label().to_owned()
                                } else {
                                    ctrl.new_credit_label.trim().to_owned()
                                };
                                let id = format!(
                                    "cr-{}-{}",
                                    super::pricing::now_unix(),
                                    ctrl.config.cloud_hosting.credit_sources.len()
                                );
                                ctrl.config
                                    .cloud_hosting
                                    .credit_sources
                                    .push(CloudCreditSource {
                                        id,
                                        account_name: acct,
                                        label: lbl,
                                        kind: ctrl.new_credit_kind,
                                        amount_usd: amt,
                                        enabled: true,
                                    });
                                ctrl.new_credit_account.clear();
                                ctrl.new_credit_label.clear();
                                ctrl.adding_credit_source = false;
                                changed = true;
                            }
                        }
                    });
                });
        }

        if cs.total_credit_pool_usd > 0.0 || cs.total_instance_cost_usd > 0.0 {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                legend_dot(
                    ui,
                    &format!(
                        "Claimed used {} ({} left)",
                        fmt_usd(cs.claimed_used_usd),
                        fmt_usd(cs.claimed_remaining_usd)
                    ),
                    p.green,
                    p,
                );
                legend_dot(
                    ui,
                    &format!(
                        "Purchased used {} ({} left)",
                        fmt_usd(cs.purchased_used_usd),
                        fmt_usd(cs.purchased_remaining_usd)
                    ),
                    p.blue,
                    p,
                );
                legend_dot(
                    ui,
                    &format!("Net cash out-of-pocket {}", fmt_usd(cs.total_net_cash_usd)),
                    p.coral,
                    p,
                );
            });
        }
    });

    ui.add_space(10.0);

    // ── Section 3: Deployed Cloud LLM API Instances (Actual Token Volume, Instance Cost & Hypothetical API Price) ──
    show_section_card(ui, p, Some(p.blue), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("3. Deployed LLM API Instances — Actual Token Volume, Credit Burn & Hypothetical API Price")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn_lbl = if ctrl.adding_cloud_instance {
                    "Close form"
                } else {
                    "+ Register Deployed Cloud LLM"
                };
                if theme::primary_btn(ui, btn_lbl).clicked() {
                    ctrl.adding_cloud_instance = !ctrl.adding_cloud_instance;
                    if ctrl.adding_cloud_instance && ctrl.new_inst_account.trim().is_empty() {
                        if let Some(first_cr) = ctrl.config.cloud_hosting.credit_sources.first() {
                            ctrl.new_inst_account = first_cr.account_name.clone();
                        }
                    }
                }
            });
        });
        ui.label(
            RichText::new(
                "Register each LLM API instance you actually deployed on a cloud VM/GPU. Each instance burns ONLY its own cloud account's credits and tracks ONLY actual calls routed to that deployment.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        // Inline "+ Register Deployed Cloud LLM" Form
        if ctrl.adding_cloud_instance {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.95_f32, p.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                        ui.label(RichText::new("GPU Presets:").size(10.5).color(p.muted));
                        for &(gpu, hr) in CLOUD_GPU_PRESETS {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("{gpu} (${hr:.2}/h)")).size(10.0),
                                    )
                                    .fill(p.panel)
                                    .stroke(Stroke::new(0.75_f32, p.border))
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                ctrl.new_inst_gpu = gpu.to_owned();
                                ctrl.new_inst_hourly_str = format!("{hr:.2}");
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let credit_accts: Vec<String> = ctrl
                        .config
                        .cloud_hosting
                        .credit_sources
                        .iter()
                        .map(|s| s.account_name.clone())
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    let mut save_inst = false;
                    responsive_two_col(
                        ui,
                        680.0,
                        |ui| {
                            // Left column: Deployment identity & telemetry matcher
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    vec2(126.0, 20.0),
                                    egui::Label::new(
                                        RichText::new("Deployment Name").size(11.0).color(p.muted),
                                    ),
                                );
                                let w = (ui.available_width() - 6.0).max(140.0);
                                ui.add_sized(
                                    vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_name)
                                        .hint_text("e.g. vllm-qwen3-32b"),
                                );
                            });
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    vec2(126.0, 20.0),
                                    egui::Label::new(
                                        RichText::new("GPU Instance").size(11.0).color(p.muted),
                                    ),
                                );
                                let w = (ui.available_width() - 6.0).max(140.0);
                                ui.add_sized(
                                    vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_gpu),
                                );
                            });
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    vec2(126.0, 20.0),
                                    egui::Label::new(
                                        RichText::new("Match Model / Acct").size(11.0).color(p.muted),
                                    ),
                                );
                                let w = (ui.available_width() - 6.0).max(140.0);
                                ui.add_sized(
                                    vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_match_model)
                                        .hint_text("Optional substring (blank = Cloud calls)"),
                                );
                            });
                        },
                        |ui| {
                            // Right column: Billed Cloud Account, Hourly Rate & Uptime, Save
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    vec2(124.0, 20.0),
                                    egui::Label::new(
                                        RichText::new("Billed Cloud Acct").size(11.0).color(p.muted),
                                    ),
                                );
                                if credit_accts.is_empty() {
                                    let w = (ui.available_width() - 6.0).max(140.0);
                                    ui.add_sized(
                                        vec2(w, 22.0),
                                        egui::TextEdit::singleline(&mut ctrl.new_inst_account)
                                            .hint_text("e.g. Google Cloud · personal"),
                                    );
                                } else {
                                    let w = (ui.available_width() - 72.0).max(110.0);
                                    ui.add_sized(
                                        vec2(w, 22.0),
                                        egui::TextEdit::singleline(&mut ctrl.new_inst_account)
                                            .hint_text("Cloud account name"),
                                    );
                                    egui::ComboBox::from_id_salt("pick-credit-acct")
                                        .selected_text(RichText::new("Pick").size(10.0))
                                        .width(58.0)
                                        .show_ui(ui, |ui| {
                                            for a in &credit_accts {
                                                if ui
                                                    .selectable_label(ctrl.new_inst_account == *a, a)
                                                    .clicked()
                                                {
                                                    ctrl.new_inst_account = a.clone();
                                                }
                                            }
                                        });
                                }
                            });
                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.add_sized(
                                    vec2(124.0, 20.0),
                                    egui::Label::new(
                                        RichText::new("Rate & Uptime").size(11.0).color(p.muted),
                                    ),
                                );
                                ui.label("$");
                                ui.add_sized(
                                    vec2(58.0, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_hourly_str),
                                );
                                ui.label("/hr   Uptime:");
                                ui.add_sized(
                                    vec2(56.0, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_hours_str)
                                        .hint_text("0=auto"),
                                );
                                ui.label("h");
                            });
                            ui.add_space(5.0);
                            ui.horizontal(|ui| {
                                ui.add_space(128.0);
                                if theme::primary_btn(ui, "Save Deployed Instance").clicked() {
                                    save_inst = true;
                                }
                            });
                        },
                    );
                    if save_inst {
                        let name = if ctrl.new_inst_name.trim().is_empty() {
                            format!(
                                "Cloud LLM #{}",
                                ctrl.config.cloud_hosting.deployed_instances.len() + 1
                            )
                        } else {
                            ctrl.new_inst_name.trim().to_owned()
                        };
                        let acct = if ctrl.new_inst_account.trim().is_empty() {
                            "Unassigned Cloud Account".to_owned()
                        } else {
                            ctrl.new_inst_account.trim().to_owned()
                        };
                        let hourly = ctrl
                            .new_inst_hourly_str
                            .trim()
                            .parse::<f64>()
                            .unwrap_or(1.69)
                            .max(0.0);
                        let hrs = ctrl
                            .new_inst_hours_str
                            .trim()
                            .parse::<f64>()
                            .unwrap_or(0.0)
                            .max(0.0);
                        let id = format!(
                            "inst-{}-{}",
                            super::pricing::now_unix(),
                            ctrl.config.cloud_hosting.deployed_instances.len()
                        );
                        ctrl.config
                            .cloud_hosting
                            .deployed_instances
                            .push(CloudDeployedInstance {
                                id,
                                name,
                                gpu_label: ctrl.new_inst_gpu.trim().to_owned(),
                                cloud_account: acct,
                                hourly_usd: hourly,
                                use_manual_hours: hrs > 0.0,
                                manual_uptime_hours: hrs,
                                match_model_or_account: ctrl.new_inst_match_model.trim().to_owned(),
                                enabled: true,
                            });
                        ctrl.new_inst_name.clear();
                        ctrl.new_inst_hours_str = "0".to_owned();
                        ctrl.new_inst_match_model.clear();
                        ctrl.adding_cloud_instance = false;
                        changed = true;
                    }
                });
            ui.add_space(8.0);
        }

        if ctrl.config.cloud_hosting.deployed_instances.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No deployed cloud LLM instances tracked yet (0 actual cloud calls · 0 tokens · $0.00 billed).")
                            .size(11.5)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new("Click \"+ Register Deployed Cloud LLM\" above when you spin up vLLM / Ollama / SGLang on a cloud GPU to track its actual uptime cost, credit burn on that account, token volume, and hypothetical commercial API price.")
                            .size(10.5)
                            .color(p.muted),
                    );
                });
        } else {
            let usage_map: std::collections::HashMap<&str, &super::pricing::DeployedInstanceUsage> =
                cs.instances
                    .iter()
                    .map(|u| (u.instance_id.as_str(), u))
                    .collect();
            let mut remove_inst: Option<usize> = None;

            for (idx, inst) in ctrl
                .config
                .cloud_hosting
                .deployed_instances
                .iter_mut()
                .enumerate()
            {
                let u = usage_map.get(inst.id.as_str()).copied();
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.85_f32, p.blue.gamma_multiply(0.5)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(11, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            if ui.checkbox(&mut inst.enabled, "").changed() {
                                changed = true;
                            }
                            badge(ui, "DEPLOYED CLOUD LLM", p.blue, p);
                            ui.label(RichText::new(&inst.name).strong().size(12.5).color(p.text));
                            badge(
                                ui,
                                &format!("{} · {}/hr", inst.gpu_label, fmt_usd_rate(inst.hourly_usd)),
                                p.muted,
                                p,
                            );
                            badge(ui, &format!("Billed to: {}", inst.cloud_account), p.teal, p);

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×").size(12.0).color(p.coral),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Remove deployed instance")
                                    .clicked()
                                {
                                    remove_inst = Some(idx);
                                }
                                if inst.use_manual_hours
                                    && ui
                                        .add(
                                            egui::DragValue::new(&mut inst.manual_uptime_hours)
                                                .speed(0.25)
                                                .range(0.0..=100_000.0)
                                                .suffix(" h")
                                                .fixed_decimals(1),
                                        )
                                        .changed()
                                {
                                    changed = true;
                                }
                                if ui
                                    .selectable_label(inst.use_manual_hours, "Manual hrs")
                                    .clicked()
                                {
                                    inst.use_manual_hours = true;
                                    changed = true;
                                }
                                let auto_h = u.map(|x| x.active_call_hours).unwrap_or(0.0);
                                if ui
                                    .selectable_label(
                                        !inst.use_manual_hours,
                                        format!("Auto ({auto_h:.2}h)"),
                                    )
                                    .clicked()
                                {
                                    inst.use_manual_hours = false;
                                    changed = true;
                                }
                            });
                        });

                        if let Some(u) = u {
                            ui.add_space(7.0);
                            let cache_pct = u
                                .cache_hit_ratio()
                                .map(|ratio| format!("{:.0}% cache", ratio * 100.0))
                                .unwrap_or_else(|| "cache —".to_owned());
                            let tiles = [
                                (
                                    "INSTANCE COST & CREDIT BURN",
                                    fmt_usd(u.instance_cost_usd),
                                    format!(
                                        "{:.2}h × {}/h · Credits {} · Cash {}",
                                        u.billed_hours,
                                        fmt_usd_rate(u.hourly_usd),
                                        fmt_usd(u.covered_by_credits_usd),
                                        fmt_usd(u.net_cash_usd)
                                    ),
                                    p.blue,
                                ),
                                (
                                    "ACTUAL DEPLOYED TOKENS",
                                    format!("{} tok", compact_tokens(u.total_tokens)),
                                    format!(
                                        "{} calls · {} in ({cache_pct}) · {} out",
                                        fmt_int(u.calls),
                                        compact_tokens(u.input_tokens),
                                        compact_tokens(u.output_tokens)
                                    ),
                                    p.teal,
                                ),
                                (
                                    "HYPOTHETICAL API PRICE",
                                    format!("~{}", fmt_usd(u.hypothetical_api_usd)),
                                    if u.models_observed.is_empty() {
                                        "No calls matched this deployment yet".to_owned()
                                    } else {
                                        format!("Models: {}", u.models_observed.join(", "))
                                    },
                                    p.accent,
                                ),
                                (
                                    "EFFECTIVE $/1M & DELTA",
                                    u.effective_usd_per_m_tokens
                                        .map(fmt_usd)
                                        .unwrap_or_else(|| "—".to_owned()),
                                    if u.total_tokens > 0 {
                                        format!(
                                            "{}{} vs commercial API",
                                            if u.savings_vs_api_usd >= 0.0 { "+" } else { "" },
                                            fmt_usd(u.savings_vs_api_usd)
                                        )
                                    } else {
                                        "Awaiting deployed API traffic".to_owned()
                                    },
                                    if u.savings_vs_api_usd >= 0.0 && u.total_tokens > 0 {
                                        p.green
                                    } else {
                                        p.muted
                                    },
                                ),
                            ];
                            responsive_grid_4(ui, tiles.len(), |col, idx| {
                                let (k, ref v, ref sub, tone) = tiles[idx];
                                egui::Frame::new()
                                    .fill(p.panel)
                                    .stroke(Stroke::new(0.75_f32, p.hairline))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(col, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            RichText::new(k)
                                                .monospace()
                                                .size(8.5)
                                                .color(p.muted),
                                        );
                                        ui.label(
                                            RichText::new(v)
                                                .strong()
                                                .size(14.0)
                                                .color(p.ink_on(tone, p.panel)),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub).size(9.5).color(p.muted),
                                            )
                                            .wrap(),
                                        );
                                    });
                            });
                        }
                    });
                ui.add_space(6.0);
            }
            if let Some(idx) = remove_inst {
                ctrl.config.cloud_hosting.deployed_instances.remove(idx);
                changed = true;
            }
        }
    });

    changed
}

// ── Pillar 3: Auto-Detected Local Hardware & ACTUAL Local LLM Usage Tracker ──

fn show_econ_local_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    let hw = ctrl.local_hw.clone();
    let ls = &r.local_summary;

    // Schedule 0.5 Hz live vitals polling ONLY while the Local Rig tab is actively visible (0.0 Hz everywhere else!)
    let vitals_refresh = if ctrl.live_vitals.len() < 2 {
        Duration::from_millis(500)
    } else {
        Duration::from_secs(2)
    };
    ui.ctx().request_repaint_after(vitals_refresh);

    // Section A: Real Hardware Specs Detected on This Exact Machine
    show_section_card(ui, p, Some(p.teal), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            badge(
                ui,
                if ctrl.local_hw_ready {
                    "THIS MACHINE · AUTO-DETECTED"
                } else {
                    "DETECTING HARDWARE…"
                },
                p.teal,
                p,
            );
            badge(ui, &hw.capability_tier, p.green, p);
            badge(
                ui,
                &hw.accelerator.label(),
                if hw.has_gpu() { p.green } else { p.amber },
                p,
            );
            if let Some(g) = hw.gpus.first() {
                badge(ui, &format!("via {}", g.detection_source), p.muted, p);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ctrl.config.local_hosting.user_customized {
                    if theme::tinted_btn(ui, "Reset to Detected Hardware", p.teal).clicked() {
                        ctrl.config.local_hosting.user_customized = false;
                        ctrl.config.local_hosting.hardware_label = hw.recommended_rig_label.clone();
                        ctrl.config.local_hosting.load_watts = hw.estimated_load_watts;
                        ctrl.config.local_hosting.electricity_usd_per_kwh = hw.electricity_usd_per_kwh;
                        changed = true;
                    }
                } else {
                    badge(ui, "AUTO-APPLIED TO TRACKER", p.green, p);
                }
            });
        });
        ui.add_space(8.0);

        let simd_label = if hw.has_avx512 {
            "AVX-512"
        } else if hw.has_avx2 {
            "AVX2"
        } else if hw.has_neon {
            "NEON"
        } else {
            "scalar"
        };
        let hw_cards = [
            (
                "DETECTED ACCELERATOR",
                if !hw.has_gpu() {
                    hw.accelerator.label()
                } else {
                    format!("{:.0} GB VRAM", hw.total_vram_gb)
                },
                if hw.has_gpu() {
                    format!("{} · {}", hw.accelerator.label(), hw.gpu_headline())
                } else {
                    hw.gpu_headline()
                },
                if !hw.has_gpu() { p.amber } else { p.green },
            ),
            (
                "DETECTED CPU",
                format!("{}c / {}t · {simd_label}", hw.physical_cores, hw.logical_cores),
                hw.cpu_model.clone(),
                p.teal,
            ),
            (
                "SYSTEM MEMORY",
                format!("{:.1} GB RAM", hw.ram_total_gb),
                format!("{:.1} GB currently available", hw.ram_available_gb),
                p.blue,
            ),
            (
                "EST. LLM POWER DRAW",
                format!("{:.0}W", hw.estimated_load_watts),
                format!(
                    "{}/hr @ ${:.2}/kWh electricity",
                    fmt_usd_rate(hw.estimated_hourly_power_usd),
                    hw.electricity_usd_per_kwh
                ),
                p.accent,
            ),
        ];

        responsive_grid_4(ui, hw_cards.len(), |col, idx| {
            let (k, ref v, ref sub, tone) = hw_cards[idx];
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.hairline))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 7))
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(k).monospace().size(9.0).color(p.muted));
                    ui.label(
                        RichText::new(v)
                            .strong()
                            .size(15.0)
                            .color(p.ink_on(tone, p.field)),
                    );
                    ui.add(egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).wrap());
                });
        });
        ui.add_space(7.0);
        egui::Frame::new()
            .fill(p.plinth)
            .stroke(Stroke::new(0.8_f32, p.hairline))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("RUNNABLE LOCAL MODEL ENVELOPE:")
                            .monospace()
                            .size(9.5)
                            .strong()
                            .color(p.ink_on(p.teal, p.plinth)),
                    );
                    ui.label(
                        RichText::new(&hw.runnable_models_note)
                            .size(10.5)
                            .color(p.text),
                    );
                });
            });
        if let Some(hint) = hw
            .gpu_access_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(
                    p.panel
                        .lerp_to_gamma(p.amber, if p.dark { 0.16 } else { 0.11 }),
                )
                .stroke(Stroke::new(0.9_f32, p.amber.gamma_multiply(0.65)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        badge(ui, "HOST GPU NOT EXPOSED", p.amber, p);
                        if !hw.unexposed_host_gpus.is_empty() {
                            let names = hw
                                .unexposed_host_gpus
                                .iter()
                                .map(|g| g.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            ui.label(
                                RichText::new(names)
                                    .monospace()
                                    .strong()
                                    .size(10.5)
                                    .color(p.text),
                            );
                        }
                    });
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(hint)
                                .size(10.5)
                                .color(p.text.gamma_multiply(0.92)),
                        )
                        .wrap(),
                    );
                });
        }
    });

    ui.add_space(10.0);

    // SIGNATURE VISUAL #5: Live Hardware Vitals Telemetry Dock (4 synchronized 0.5 Hz sparkline cards)
    show_live_vitals_dock(ui, ctrl, &hw, p);
    ui.add_space(10.0);

    // Section B: STRICTLY ACTUAL Local LLM Usage on This Machine
    show_section_card(ui, p, Some(p.green), |ui| {
        let overall_speed = fmt_tok_s(ls.avg_measured_decode_tok_s, ls.effective_output_tok_s);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Actual Local LLM Usage on This Machine")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(
                    ui,
                    if ls.calls > 0 {
                        "LIVE LOCAL TRAFFIC"
                    } else {
                        "0 LOCAL CALLS YET"
                    },
                    if ls.calls > 0 { p.green } else { p.muted },
                    p,
                );
                if let Some(spd) = &overall_speed {
                    badge(ui, spd, p.teal, p);
                }
            });
        });
        ui.label(
            RichText::new(
                "Tracks strictly calls served by Persona Studio's built-in Local LLM server or external local runtimes (Ollama / vLLM / llama.cpp / models marked Local self-hosted) — never mixes cloud or OAuth tokens into local stats.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        // Compact electricity & actual runtime settings
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 5.0);
            ui.label(RichText::new("Load Watts:").size(11.0).color(p.muted));
            if ui
                .add(
                    egui::DragValue::new(&mut ctrl.config.local_hosting.load_watts)
                        .speed(5.0)
                        .range(10.0..=5000.0)
                        .suffix(" W")
                        .fixed_decimals(0),
                )
                .changed()
            {
                ctrl.config.local_hosting.user_customized = true;
                changed = true;
            }
            ui.label(RichText::new("Utility Rate:").size(11.0).color(p.muted));
            if ui
                .add(
                    egui::DragValue::new(&mut ctrl.config.local_hosting.electricity_usd_per_kwh)
                        .speed(0.01)
                        .range(0.0..=2.0)
                        .prefix("$")
                        .suffix("/kWh")
                        .fixed_decimals(2),
                )
                .changed()
            {
                ctrl.config.local_hosting.user_customized = true;
                changed = true;
            }
            ui.label(
                RichText::new(format!(
                    "= {}/hr",
                    fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd())
                ))
                .monospace()
                .size(11.0)
                .color(p.ink_on(p.teal, p.panel)),
            );
            ui.separator();
            ui.label(RichText::new("Inference Hours:").size(11.0).color(p.muted));
            if ui
                .selectable_label(
                    !ctrl.config.local_hosting.use_manual_hours,
                    format!("Auto ({:.2}h local calls)", ls.active_hours),
                )
                .clicked()
            {
                ctrl.config.local_hosting.use_manual_hours = false;
                changed = true;
            }
            if ui
                .selectable_label(ctrl.config.local_hosting.use_manual_hours, "Manual")
                .clicked()
            {
                ctrl.config.local_hosting.use_manual_hours = true;
                changed = true;
            }
            if ctrl.config.local_hosting.use_manual_hours
                && ui
                    .add(
                        egui::DragValue::new(&mut ctrl.config.local_hosting.manual_hours)
                            .speed(0.25)
                            .range(0.0..=100_000.0)
                            .suffix(" h")
                            .fixed_decimals(1),
                    )
                    .changed()
            {
                changed = true;
            }
        });

        ui.add_space(10.0);

        let cache_pct = ls
            .cache_hit_ratio()
            .map(|r| format!("{:.1}% cache", r * 100.0))
            .unwrap_or_else(|| "cache —".to_owned());
        let speed_sub = overall_speed
            .as_deref()
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();
        let hyp_sub = if ls.net_cache_savings_usd > 0.0001 {
            format!(
                "Commercial API equiv (incl. ~{} net cache savings)",
                fmt_usd(ls.net_cache_savings_usd)
            )
        } else {
            "Commercial API cost of your actual local tokens".to_owned()
        };
        let tiles = [
            (
                "ACTUAL LOCAL TOKENS",
                format!("{} tok", compact_tokens(ls.total_tokens)),
                format!(
                    "{} calls · {} in ({cache_pct}) · {} out{speed_sub}",
                    fmt_int(ls.calls),
                    compact_tokens(ls.input_tokens),
                    compact_tokens(ls.output_tokens)
                ),
                if ls.total_tokens > 0 { p.teal } else { p.muted },
            ),
            (
                "ACTUAL ELECTRICITY COST",
                fmt_usd(ls.actual_power_usd),
                if ls.elapsed_ms_total > 0 {
                    format!(
                        "{:.2}h × {}/hr ({:.0}W · {} compute)",
                        ls.billed_hours,
                        fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd()),
                        ctrl.config.local_hosting.load_watts,
                        fmt_duration_ms(ls.elapsed_ms_total)
                    )
                } else {
                    format!(
                        "{:.2}h × {}/hr ({:.0}W)",
                        ls.billed_hours,
                        fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd()),
                        ctrl.config.local_hosting.load_watts
                    )
                },
                if ls.actual_power_usd > 0.0 { p.amber } else { p.muted },
            ),
            (
                "HYPOTHETICAL API PRICE",
                format!("~{}", fmt_usd(ls.hypothetical_api_usd)),
                hyp_sub,
                if ls.hypothetical_api_usd > 0.0 { p.accent } else { p.muted },
            ),
            (
                "NET LOCAL SAVINGS",
                if ls.total_tokens > 0 {
                    format!(
                        "{}{}",
                        if ls.savings_vs_api_usd >= 0.0 { "+" } else { "" },
                        fmt_usd(ls.savings_vs_api_usd)
                    )
                } else {
                    "$0.00".to_owned()
                },
                ls.effective_usd_per_m_tokens
                    .map(|e| format!("Effective {}/1M tok (electricity)", fmt_usd(e)))
                    .unwrap_or_else(|| "Run a local model to measure".to_owned()),
                if ls.savings_vs_api_usd > 0.0 { p.green } else { p.muted },
            ),
        ];

        responsive_grid_4(ui, tiles.len(), |col, idx| {
            let (k, ref v, ref sub, tone) = tiles[idx];
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.hairline))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 7))
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(k).monospace().size(9.0).color(p.muted));
                    ui.label(
                        RichText::new(v)
                            .strong()
                            .size(15.0)
                            .color(p.ink_on(tone, p.field)),
                    );
                    ui.add(egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).wrap());
                });
        });

        ui.add_space(10.0);
        if ls.models.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.border))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(11, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("No local LLM calls recorded in this scope yet.")
                            .strong()
                            .size(11.0)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new("Use Persona Studio's built-in Local LLM setup or connect an external Ollama, vLLM, or llama.cpp endpoint — or set a model's billing mode to \"Local self-hosted LLM\" in Market Rates — to track live local throughput (tok/s), cache reuse, electricity cost, and hypothetical API savings here.")
                            .size(10.5)
                            .color(p.muted),
                    );
                });
        } else {
            ui.label(
                RichText::new("LOCAL MODELS SERVED ON THIS MACHINE")
                    .monospace()
                    .size(9.5)
                    .extra_letter_spacing(0.8)
                    .color(p.muted),
            );
            ui.add_space(4.0);
            for lm in &ls.models {
                let lm_speed = fmt_tok_s(lm.avg_measured_decode_tok_s, lm.effective_output_tok_s);
                let lm_cache = lm
                    .cache_hit_ratio()
                    .map(|r| {
                        format!(
                            "{} cached ({:.1}%)",
                            compact_tokens(lm.cached_tokens),
                            r * 100.0
                        )
                    })
                    .unwrap_or_else(|| "cache —".to_owned());
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8_f32, p.hairline))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&lm.model)
                                    .monospace()
                                    .strong()
                                    .size(11.5)
                                    .color(p.text),
                            );
                            if let Some(spd) = &lm_speed {
                                badge(ui, spd, p.teal, p);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} calls · {} tok ({} in / {} out · {lm_cache}) · {} · Hypothetical API ~{}",
                                        fmt_int(lm.calls),
                                        compact_tokens(lm.total_tokens),
                                        compact_tokens(lm.input_tokens),
                                        compact_tokens(lm.output_tokens),
                                        fmt_duration_ms(lm.elapsed_ms_total),
                                        fmt_usd(lm.hypothetical_api_usd)
                                    ))
                                    .monospace()
                                    .size(10.5)
                                    .color(p.accent),
                                );
                            });
                        });
                    });
                ui.add_space(4.0);
            }
        }
    });

    changed
}

// ── SIGNATURE VISUAL #5: Live Hardware Vitals Telemetry Dock (0.5 Hz ONLY while Local Rig is visible) ──

fn show_live_vitals_dock(
    ui: &mut Ui,
    ctrl: &TrackerController,
    hw: &super::hardware::LocalHardwareProfile,
    p: theme::Palette,
) {
    show_section_card(ui, p, Some(p.blue), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Live Hardware Vitals Telemetry Dock")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sample_n = ctrl.live_vitals.len();
                badge(
                    ui,
                    &format!("0.5 Hz LIVE · {sample_n}/60 SAMPLES"),
                    if sample_n > 0 { p.teal } else { p.muted },
                    p,
                );
            });
        });
        ui.add_space(7.0);

        let latest = ctrl.live_vitals.back();

        // 1. CPU % series
        let cpu_series: Vec<f64> = ctrl
            .live_vitals
            .iter()
            .filter_map(|s| s.cpu_percent.map(|v| f64::from(v.clamp(0.0, 100.0))))
            .collect();
        let cpu_cur = latest.and_then(|s| s.cpu_percent);
        let cpu_val = cpu_cur
            .map(|v| format!("{v:.1}%"))
            .unwrap_or_else(|| "Sampling…".to_owned());
        let cpu_sub = format!("{}c / {}t host CPU", hw.physical_cores, hw.logical_cores);

        // 2. Live RAM series
        let ram_total = latest
            .map(|s| s.ram_total_gb)
            .filter(|v| *v > 0.0)
            .unwrap_or(hw.ram_total_gb as f32)
            .max(0.1);
        let ram_series: Vec<f64> = ctrl
            .live_vitals
            .iter()
            .map(|s| f64::from(s.ram_used_gb.max(0.0)))
            .collect();
        let (ram_val, ram_sub) = if let Some(s) = latest {
            let pct = ((s.ram_used_gb / ram_total) * 100.0).clamp(0.0, 100.0);
            (
                format!("{:.1} / {:.1} GB", s.ram_used_gb, ram_total),
                format!("{:.1} GB free ({pct:.0}% used)", s.ram_available_gb),
            )
        } else {
            (
                format!("— / {:.1} GB", ram_total),
                format!("{:.1} GB detected available", hw.ram_available_gb),
            )
        };

        // 3. GPU % & VRAM headroom
        let gpu_series: Vec<f64> = ctrl
            .live_vitals
            .iter()
            .filter_map(|s| {
                s.gpu_percent
                    .map(|v| f64::from(v.clamp(0.0, 100.0)))
                    .or_else(|| {
                        let used = s.vram_used_gb?;
                        let tot = s.vram_total_gb.filter(|t| *t > 0.0)?;
                        Some(f64::from(((used / tot) * 100.0).clamp(0.0, 100.0)))
                    })
            })
            .collect();
        let gpu_cur = latest.and_then(|s| s.gpu_percent);
        let vram_used = latest.and_then(|s| s.vram_used_gb);
        let vram_total = latest
            .and_then(|s| s.vram_total_gb)
            .filter(|t| *t > 0.0)
            .or_else(|| (hw.has_gpu() && hw.total_vram_gb > 0.0).then_some(hw.total_vram_gb as f32));
        let (gpu_val, gpu_sub, gpu_tone) = if let Some(gp) = gpu_cur {
            let vram_note = match (vram_used, vram_total) {
                (Some(u), Some(t)) => {
                    format!("VRAM {u:.1}/{t:.1} GB ({:.1} GB free)", (t - u).max(0.0))
                }
                (None, Some(t)) => format!("{t:.0} GB VRAM total"),
                _ => hw.accelerator.label(),
            };
            (format!("{gp:.0}% GPU"), vram_note, p.green)
        } else if let (Some(u), Some(t)) = (vram_used, vram_total) {
            (
                format!("{u:.1} / {t:.1} GB"),
                format!("VRAM headroom: {:.1} GB free", (t - u).max(0.0)),
                p.green,
            )
        } else if hw.has_gpu() {
            (
                format!("{:.0} GB VRAM", hw.total_vram_gb),
                format!("{} · telemetry unavailable", hw.accelerator.label()),
                p.teal,
            )
        } else {
            (
                "CPU-only".to_owned(),
                "No exposed GPU sensor on this host".to_owned(),
                p.muted,
            )
        };

        // 4. Live Power Watts & Thermals
        let power_series: Vec<f64> = ctrl
            .live_vitals
            .iter()
            .filter_map(|s| s.power_watts.map(|v| f64::from(v.max(0.0))))
            .collect();
        let power_cur = latest.and_then(|s| s.power_watts);
        let temp_cur = latest.and_then(|s| s.temp_celsius);
        let (pwr_val, pwr_sub, pwr_tone) = if let Some(w) = power_cur {
            let hourly = (f64::from(w) / 1000.0) * ctrl.config.local_hosting.electricity_usd_per_kwh;
            let temp_str = temp_cur
                .map(|c| format!(" · {c:.0}°C"))
                .unwrap_or_default();
            let hot = temp_cur.is_some_and(|c| c >= 82.0);
            (
                format!("{w:.1} W"),
                format!("Live draw ({}/hr){temp_str}", fmt_usd_rate(hourly)),
                if hot { p.coral } else { p.amber },
            )
        } else {
            let est_w = ctrl.config.local_hosting.load_watts;
            let temp_str = temp_cur
                .map(|c| format!(" · {c:.0}°C"))
                .unwrap_or_default();
            let hot = temp_cur.is_some_and(|c| c >= 82.0);
            (
                format!("~{est_w:.0} W est."),
                format!(
                    "No power sensor · {}/hr{temp_str}",
                    fmt_usd_rate(ctrl.config.local_hosting.hourly_power_usd())
                ),
                if hot { p.coral } else { p.muted },
            )
        };

        struct VitalCard<'a> {
            title: &'a str,
            value: String,
            sub: String,
            tone: Color32,
            series: Vec<f64>,
            fixed_max: Option<f64>,
            unit: &'a str,
        }

        let cards = [
            VitalCard {
                title: "CPU UTILIZATION",
                value: cpu_val,
                sub: cpu_sub,
                tone: p.teal,
                series: cpu_series,
                fixed_max: Some(100.0),
                unit: "%",
            },
            VitalCard {
                title: "LIVE SYSTEM RAM",
                value: ram_val,
                sub: ram_sub,
                tone: p.blue,
                series: ram_series,
                fixed_max: Some(f64::from(ram_total)),
                unit: " GB",
            },
            VitalCard {
                title: "GPU & VRAM HEADROOM",
                value: gpu_val,
                sub: gpu_sub,
                tone: gpu_tone,
                series: gpu_series,
                fixed_max: Some(100.0),
                unit: "%",
            },
            VitalCard {
                title: "POWER & THERMALS",
                value: pwr_val,
                sub: pwr_sub,
                tone: pwr_tone,
                series: power_series,
                fixed_max: None,
                unit: " W",
            },
        ];

        responsive_grid_4(ui, cards.len(), |col, idx| {
            let c = &cards[idx];
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(0.8_f32, p.hairline))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(9, 7))
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(c.title).monospace().size(8.5).color(p.muted));
                    ui.label(
                        RichText::new(&c.value)
                            .strong()
                            .size(15.0)
                            .color(p.ink_on(c.tone, p.field)),
                    );
                    ui.add_space(4.0);
                    let sw = ui.available_width().max(64.0);
                    let (srect, sresp) = ui.allocate_exact_size(vec2(sw, 30.0), Sense::hover());
                    paint_vital_sparkline(
                        ui.painter(),
                        srect,
                        &c.series,
                        c.fixed_max,
                        c.tone,
                        p,
                    );
                    if !c.series.is_empty() {
                        let min_v = c.series.iter().copied().fold(f64::INFINITY, f64::min);
                        let max_v = c.series.iter().copied().fold(0.0_f64, f64::max);
                        let avg_v = c.series.iter().sum::<f64>() / c.series.len() as f64;
                        sresp.on_hover_text(format!(
                            "{} ({} samples)\nMin: {:.1}{} · Avg: {:.1}{} · Max: {:.1}{}",
                            c.title,
                            c.series.len(),
                            min_v,
                            c.unit,
                            avg_v,
                            c.unit,
                            max_v,
                            c.unit,
                        ));
                    }
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(RichText::new(&c.sub).size(9.5).color(p.muted)).truncate(),
                    );
                });
        });
    });
}

fn paint_vital_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    values: &[f64],
    fixed_max: Option<f64>,
    tone: Color32,
    p: theme::Palette,
) {
    painter.rect_filled(rect, CornerRadius::same(4), p.plinth);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.85)),
        StrokeKind::Inside,
    );
    let pad_x = 4.0_f32;
    let pad_y = 4.0_f32;
    let uw = (rect.width() - pad_x * 2.0).max(1.0);
    let uh = (rect.height() - pad_y * 2.0).max(1.0);
    let base_y = rect.bottom() - pad_y;

    // Subtle 50% horizontal guide hairline
    painter.hline(
        (rect.left() + pad_x)..=(rect.right() - pad_x),
        base_y - uh * 0.5,
        Stroke::new(0.5_f32, p.hairline.gamma_multiply(0.55)),
    );

    if values.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "—",
            FontId::monospace(9.0),
            p.ink_on(p.muted, p.plinth).gamma_multiply(0.75),
        );
        return;
    }

    let obs_max = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    let y_max = fixed_max
        .map(|fm| fm.max(obs_max))
        .unwrap_or_else(|| (obs_max * 1.15).max(1.0))
        .max(1e-6);

    let n = values.len();
    let pts: Vec<Pos2> = if n == 1 {
        let frac = (values[0].max(0.0) / y_max).clamp(0.0, 1.0) as f32;
        let y = base_y - frac * uh;
        vec![pos2(rect.left() + pad_x, y), pos2(rect.right() - pad_x, y)]
    } else {
        // Right-aligned rolling window (up to 60 samples) so incoming points stream smoothly left-to-right
        let cap = 60.0_f32.max(n as f32);
        let start_slot = cap - n as f32;
        values
            .iter()
            .enumerate()
            .map(|(i, &raw)| {
                let v = if raw.is_finite() { raw.max(0.0) } else { 0.0 };
                let x = rect.left() + pad_x + ((start_slot + i as f32) / (cap - 1.0).max(1.0)) * uw;
                let y = base_y - ((v / y_max).clamp(0.0, 1.0) as f32) * uh;
                pos2(x, y)
            })
            .collect()
    };

    let area_alpha = if p.dark { 0.24 } else { 0.16 };
    for pair in pts.windows(2) {
        let quad = vec![
            pair[0],
            pair[1],
            pos2(pair[1].x, base_y),
            pos2(pair[0].x, base_y),
        ];
        painter.add(Shape::convex_polygon(
            quad,
            tone.gamma_multiply(area_alpha),
            Stroke::NONE,
        ));
    }
    let ink = p.ink_on(tone, p.plinth);
    painter.add(Shape::line(pts.clone(), Stroke::new(1.4_f32, ink)));
    if let Some(last) = pts.last().copied() {
        painter.circle_filled(last, 2.4, ink);
    }
}

// ── Pillar 4: Market Rates & Per-Model Billing Overrides (Clean Tabular Ledger) ──

fn show_econ_rates_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    show_section_card(ui, p, Some(p.accent), |ui| {
        ui.label(
            RichText::new("Commercial API Market Rates & Billing-Mode Overrides")
                .strong()
                .size(13.0)
                .color(p.text),
        );
        ui.label(
            RichText::new(
                "When actual spend is $0 (Free API, OAuth Subscription, Local LLM, Cloud GPU, or Google Colab Compute Units), these per-1M-token rates calculate the commercial API equivalent value. Live OpenRouter catalog rates apply automatically.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new("Fallback benchmark (unknown models):").size(11.0).color(p.muted));
            for &(label, inp, cac, out) in BENCHMARK_RATE_PRESETS {
                let active = (ctrl.config.default_fallback_rate.input_per_m - inp).abs() < 0.001
                    && (ctrl.config.default_fallback_rate.output_per_m - out).abs() < 0.001;
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("{label} (${inp:.2} in / ${out:.2} out)"))
                                .size(10.5)
                                .color(if active { p.text } else { p.muted }),
                        )
                        .fill(if active { p.selection } else { p.field })
                        .stroke(Stroke::new(
                            if active { 1.0_f32 } else { 0.75_f32 },
                            if active { p.accent } else { p.border },
                        ))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    ctrl.config.default_fallback_rate = RateCard {
                        input_per_m: inp,
                        cached_read_per_m: cac,
                        cache_write_per_m: inp,
                        cache_write_1h_per_m: None,
                        output_per_m: out,
                        label: label.to_owned(),
                    };
                    changed = true;
                }
            }
        });
        ui.add_space(8.0);

        if let Some(editing) = ctrl.editing_model.clone() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0_f32, p.accent))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Custom Rate for {editing} (USD per 1M tokens):"))
                                .strong()
                                .size(11.5)
                                .color(p.text),
                        );
                        ui.label("Input $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_in_str).desired_width(58.0),
                        );
                        ui.label("Cached $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_cached_str)
                                .desired_width(58.0),
                        );
                        ui.label("Write $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_write_str)
                                .desired_width(58.0),
                        );
                        ui.label("Output $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_out_str).desired_width(58.0),
                        );
                        if theme::primary_btn(ui, "Save rate").clicked() {
                            let inp = ctrl.edit_in_str.trim().parse::<f64>().unwrap_or(0.5);
                            let cac = ctrl
                                .edit_cached_str
                                .trim()
                                .parse::<f64>()
                                .unwrap_or(inp * 0.25);
                            let wrt = ctrl
                                .edit_write_str
                                .trim()
                                .parse::<f64>()
                                .unwrap_or(inp);
                            let out = ctrl.edit_out_str.trim().parse::<f64>().unwrap_or(2.0);
                            ctrl.config.custom_model_rates.insert(
                                editing.clone(),
                                RateCard {
                                    input_per_m: inp.max(0.0),
                                    cached_read_per_m: cac.max(0.0),
                                    cache_write_per_m: wrt.max(0.0),
                                    cache_write_1h_per_m: ctrl.edit_write_1h,
                                    output_per_m: out.max(0.0),
                                    label: "User custom".to_owned(),
                                },
                            );
                            ctrl.editing_model = None;
                            changed = true;
                        }
                        if ctrl.config.custom_model_rates.contains_key(&editing)
                            && theme::ghost_btn(ui, "Reset to Auto").clicked()
                        {
                            ctrl.config.custom_model_rates.remove(&editing);
                            ctrl.editing_model = None;
                            changed = true;
                        }
                        if theme::ghost_btn(ui, "Cancel").clicked() {
                            ctrl.editing_model = None;
                        }
                    });
                });
            ui.add_space(8.0);
        }

        if r.models.len() > 3 {
            ui.add(
                egui::TextEdit::singleline(&mut ctrl.model_search)
                    .hint_text("Filter observed models…")
                    .desired_width(240.0),
            );
            ui.add_space(6.0);
        }
        let mq = ctrl.model_search.trim().to_ascii_lowercase();

        // Horizontal scroll guarantees zero clipping on narrow viewports!
        egui::ScrollArea::horizontal()
            .id_salt("llm-tracker-rates-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("market-rates-table")
                    .num_columns(5)
                    .spacing(vec2(14.0, 6.0))
                    .striped(true)
                    .show(ui, |ui| {
                        for hdr in [
                            "MODEL & PROVIDER",
                            "BILLING MODE",
                            "IN / CACHE READ / WRITE / OUT (PER 1M)",
                            "RATE SOURCE",
                            "",
                        ] {
                            ui.label(
                                RichText::new(hdr)
                                    .monospace()
                                    .size(9.0)
                                    .extra_letter_spacing(0.7)
                                    .color(p.muted),
                            );
                        }
                        ui.end_row();

                        for m in &r.models {
                            if !mq.is_empty()
                                && !m.model.to_ascii_lowercase().contains(&mq)
                                && !m.provider_label.to_ascii_lowercase().contains(&mq)
                            {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(&m.model)
                                        .monospace()
                                        .size(11.0)
                                        .strong()
                                        .color(p.text),
                                );
                                ui.label(
                                    RichText::new(format!("({})", m.provider_label))
                                        .size(10.0)
                                        .color(p.muted),
                                );
                            });
                            let cur_override =
                                ctrl.config.billing_override(&m.provider_label, &m.model);
                            let combo_label = match cur_override {
                                Some(bm) => bm.label().to_owned(),
                                None => format!("Auto ({})", m.billing_mode.short_badge()),
                            };
                            egui::ComboBox::from_id_salt((
                                "billing-override",
                                &m.model,
                                &m.provider_label,
                            ))
                            .selected_text(RichText::new(combo_label).size(10.5))
                            .width(160.0)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(cur_override.is_none(), "Auto-detect")
                                    .clicked()
                                {
                                    ctrl.config
                                        .clear_billing_override(&m.provider_label, &m.model);
                                    changed = true;
                                }
                                for bm in BillingMode::ALL {
                                    if ui
                                        .selectable_label(cur_override == Some(bm), bm.label())
                                        .clicked()
                                    {
                                        ctrl.config.set_billing_override(
                                            &m.provider_label,
                                            &m.model,
                                            bm,
                                        );
                                        changed = true;
                                    }
                                }
                            });
                            ui.label(
                                RichText::new(format!(
                                    "${:.2} in · ${:.2} read · ${:.2} write · ${:.2} out",
                                    m.rate.input_per_m,
                                    m.rate.cached_read_per_m,
                                    m.rate.cache_write_per_m,
                                    m.rate.output_per_m,
                                ))
                                .monospace()
                                .size(10.5)
                                .color(p.text),
                            );
                            badge(ui, m.rate_source.label(), p.muted, p).on_hover_text(format!(
                                "Matched pricing entry: {}",
                                m.matched_id
                            ));
                            if theme::ghost_btn(ui, "Edit rate").clicked() {
                                ctrl.editing_model = Some(m.model.clone());
                                ctrl.edit_in_str = format!("{:.3}", m.rate.input_per_m);
                                ctrl.edit_cached_str = format!("{:.3}", m.rate.cached_read_per_m);
                                ctrl.edit_write_str = format!("{:.3}", m.rate.cache_write_per_m);
                                ctrl.edit_write_1h = m.rate.cache_write_1h_per_m;
                                ctrl.edit_out_str = format!("{:.3}", m.rate.output_per_m);
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    changed
}

// ───────────────────────────── Tab 5: Calls & Quotas (With Exact Date, Account & Purpose!) ─────────────────────────────

fn show_calls_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        let filter_tabs = [
            (CallFilter::All, "All", Some(r.recent_calls.len())),
            (CallFilter::QuotaAnd429, "429 & Quotas", None),
            (CallFilter::Failed, "Failed", None),
            (CallFilter::Rejected, "Rejected", None),
            (CallFilter::Cached, "Cache Hits", None),
        ];
        design::segmented_tabs(
            ui,
            "llm-tracker-call-filters",
            &mut ctrl.call_filter,
            &filter_tabs,
            Some(p.teal),
        );
        ui.add(
            egui::TextEdit::singleline(&mut ctrl.call_search)
                .hint_text("Search persona, model, purpose, error…")
                .desired_width((ui.available_width().min(320.0)).max(180.0)),
        );
        if !ctrl.call_search.is_empty() && theme::ghost_btn(ui, "Clear").clicked() {
            ctrl.call_search.clear();
        }
    });
    ui.add_space(8.0);

    // Memoized CallFilterCache: only rescan `recent_calls` when rollup, filter, or query changes!
    let q = ctrl.call_search.trim().to_ascii_lowercase();
    if ctrl.call_filter_cache.rollup_seq != ctrl.rollup_seq
        || ctrl.call_filter_cache.filter != ctrl.call_filter
        || ctrl.call_filter_cache.query_lower != q
    {
        ctrl.call_filter_cache.indices.clear();
        for (idx, c) in r.recent_calls.iter().enumerate() {
            let matches_filter = match ctrl.call_filter {
                CallFilter::All => true,
                CallFilter::QuotaAnd429 => c.raw.is_rate_limit || c.raw.is_quota_error,
                CallFilter::Failed => c.raw.state == "provider_failed",
                CallFilter::Rejected => c.raw.state == "rejected" || c.raw.state == "probe_invalid",
                CallFilter::Cached => c.raw.cached_input_tokens > 0,
            };
            if !matches_filter {
                continue;
            }
            if !q.is_empty() {
                let hit = c.account_display.to_ascii_lowercase().contains(&q)
                    || c.raw.actor_label.to_ascii_lowercase().contains(&q)
                    || c.raw.model.to_ascii_lowercase().contains(&q)
                    || c.raw.work_title.to_ascii_lowercase().contains(&q)
                    || c.raw.workspace_name.to_ascii_lowercase().contains(&q)
                    || c.raw.invocation_id.to_ascii_lowercase().contains(&q)
                    || c.raw.colab_runtime.as_ref().is_some_and(|rt| {
                        rt.accelerator.to_ascii_lowercase().contains(&q)
                            || rt.variant.to_ascii_lowercase().contains(&q)
                            || rt
                                .gpu_name
                                .as_deref()
                                .is_some_and(|g| g.to_ascii_lowercase().contains(&q))
                            || rt
                                .engine
                                .as_deref()
                                .is_some_and(|e| e.to_ascii_lowercase().contains(&q))
                            || rt
                                .session_name
                                .as_deref()
                                .is_some_and(|s| s.to_ascii_lowercase().contains(&q))
                    })
                    || c.raw
                        .error_message
                        .as_deref()
                        .is_some_and(|e| e.to_ascii_lowercase().contains(&q));
                if !hit {
                    continue;
                }
            }
            ctrl.call_filter_cache.indices.push(idx);
        }
        ctrl.call_filter_cache.rollup_seq = ctrl.rollup_seq;
        ctrl.call_filter_cache.filter = ctrl.call_filter;
        ctrl.call_filter_cache.query_lower = q;
    }

    let match_count = ctrl.call_filter_cache.indices.len();
    ui.label(
        RichText::new(format!(
            "Showing {} of {} matching invocations (newest first · UTC timestamps)",
            match_count.min(120),
            match_count
        ))
        .size(11.0)
        .color(p.muted),
    );
    ui.add_space(4.0);

    if match_count == 0 {
        design::state_card(
            ui,
            design::StateKind::Empty,
            "No matching invocations",
            "Try clearing the search query or switching to All calls.",
            |_| {},
        );
        return;
    }

    for &idx in ctrl.call_filter_cache.indices.iter().take(120) {
        let Some(item) = r.recent_calls.get(idx) else {
            continue;
        };
        let c = &item.raw;
        let (st_label, st_tone) = if c.is_daily_free_limit {
            ("429 DAILY LIMIT", p.coral)
        } else if c.is_quota_error {
            ("QUOTA HIT", p.coral)
        } else if c.is_rate_limit {
            if c.http_status == Some(429) {
                ("429 RATE LIMIT", p.amber)
            } else if c.is_colab_disconnect {
                ("COLAB DISCONNECT", p.amber)
            } else {
                ("RATE LIMIT", p.amber)
            }
        } else if c.state == "provider_failed" {
            ("PROVIDER FAIL", p.coral)
        } else if c.state == "rejected" || c.state == "probe_invalid" {
            ("REJECTED", p.amber)
        } else if c.state == "probe_complete" {
            ("APPRAISAL", p.blue)
        } else if c.state == "accepted" {
            ("ACCEPTED", p.green)
        } else {
            ("LIVE", p.teal)
        };

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(
                0.8_f32,
                if c.is_quota_error || c.is_rate_limit {
                    p.coral.gamma_multiply(0.55)
                } else {
                    p.hairline
                },
            ))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(fmt_utc_datetime_sec(c.created_unix))
                            .monospace()
                            .size(10.0)
                            .color(p.muted),
                    );
                    badge(ui, st_label, st_tone, p);
                    badge(
                        ui,
                        item.billing_mode.short_badge(),
                        billing_color(item.billing_mode, p),
                        p,
                    );
                    if let Some(rt) = &c.colab_runtime {
                        let kind =
                            RemoteAcceleratorKind::from_variant_and_name(&rt.variant, &rt.accelerator);
                        let hw_tone = match kind {
                            RemoteAcceleratorKind::NvidiaGpu => p.blue,
                            RemoteAcceleratorKind::GoogleTpu => p.purple,
                            RemoteAcceleratorKind::CloudCpu => p.teal,
                        };
                        let hw_short = format_remote_accelerator(
                            kind,
                            &rt.accelerator,
                            rt.high_mem,
                            rt.memory_gb,
                        );
                        let engine_part = rt
                            .engine
                            .as_deref()
                            .map(|e| format!(" · {e}"))
                            .unwrap_or_default();
                        let mut hw_tip = format!(
                            "Remote Colab runtime: {hw_short}\nTier: {}\nMemory: {}",
                            remote_hardware_tier_badge(kind, &rt.accelerator, rt.high_mem),
                            format_remote_memory(kind, rt.memory_gb, rt.system_ram_gb),
                        );
                        if let Some(gpu_nm) = &rt.gpu_name {
                            hw_tip.push_str(&format!("\nDevice: {gpu_nm}"));
                        }
                        if let Some(sess) = &rt.session_name {
                            hw_tip.push_str(&format!("\nSession: {sess}"));
                        }
                        if let Some(br) = &rt.bridge_kind {
                            hw_tip.push_str(&format!("\nBridge: {br}"));
                        }
                        if let Some(rate) = rt.cu_rate_per_hour {
                            if rt.cu_rate_is_live {
                                hw_tip.push_str(&format!("\nBurn rate: {rate:.2} CU/hr (live)"));
                            } else {
                                hw_tip.push_str(&format!("\nBurn rate: ~{rate:.2} CU/hr (ref)"));
                            }
                        }
                        if let Some(bal) = rt.cu_balance_snapshot {
                            hw_tip.push_str(&format!("\nCU balance at call: {bal:.1} CU"));
                        }
                        badge(ui, &format!("{hw_short}{engine_part}"), hw_tone, p)
                            .on_hover_text(hw_tip);
                    }
                    ui.label(
                        RichText::new(&item.account_display)
                            .strong()
                            .size(11.0)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(format!("· {} · {}", c.actor_label, c.model))
                            .monospace()
                            .size(10.5)
                            .color(p.muted),
                    );
                    let effort_part = if c.effort != "default" && !c.effort.is_empty() {
                        format!(" · {}", c.effort)
                    } else {
                        String::new()
                    };
                    let speed_part = fmt_tok_s(c.measured_decode_tok_s, c.effective_output_tok_s())
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default();
                    ui.label(
                        RichText::new(format!(
                            "· {}{effort_part} · {}{speed_part}",
                            c.kind.label(),
                            fmt_duration_ms(c.elapsed_ms)
                        ))
                        .monospace()
                        .size(10.0)
                        .color(p.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let cost_tag = if item.actual_is_measured {
                            "Measured"
                        } else if item.actual_usd > 1e-9 {
                            "Est. API"
                        } else {
                            "Billed"
                        };
                        ui.label(
                            RichText::new(format!(
                                "{cost_tag} {} · Market ~{}",
                                fmt_usd(item.actual_usd),
                                fmt_usd(item.market_equiv_usd)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.ink_on(p.accent, p.panel)),
                        );
                    });
                });
                ui.label(
                    RichText::new(format!(
                        "Purpose: {} ({})",
                        clip_str(&c.work_title, 72),
                        c.workspace_name
                    ))
                    .size(10.5)
                    .color(p.text.gamma_multiply(0.85)),
                );
                if c.tokens_reported {
                    let cache_part = if c.cache_reported && c.input_tokens > 0 {
                        let cache_pct =
                            (c.cached_input_tokens as f64 / c.input_tokens as f64) * 100.0;
                        let write_note = if c.cache_write_tokens > 0 {
                            format!(", {} write", fmt_int(c.cache_write_tokens))
                        } else {
                            String::new()
                        };
                        format!(
                            "{} cached [{:.0}%{write_note}, net {}]",
                            fmt_int(c.cached_input_tokens),
                            cache_pct,
                            fmt_usd(item.net_cache_savings_usd)
                        )
                    } else if c.cache_reported {
                        format!("{} cached [—]", fmt_int(c.cached_input_tokens))
                    } else {
                        "cache —".to_owned()
                    };
                    let tok_resp = ui.label(
                        RichText::new(format!(
                            "Tokens: {} total ({} in · {cache_part} · {} out · {} reas)  [{}]",
                            fmt_int(c.total_tokens),
                            fmt_int(c.input_tokens),
                            fmt_int(c.output_tokens),
                            fmt_int(c.reasoning_tokens),
                            item.rate_source.label()
                        ))
                        .monospace()
                        .size(10.0)
                        .color(p.muted),
                    );
                    if item.gross_cache_read_savings_usd > 1e-6
                        || item.cache_write_surcharge_usd > 1e-6
                    {
                        tok_resp.on_hover_text(format!(
                            "Cache economics: gross read savings {} minus cache write surcharge {} = net {}",
                            fmt_usd(item.gross_cache_read_savings_usd),
                            fmt_usd(item.cache_write_surcharge_usd),
                            fmt_usd(item.net_cache_savings_usd),
                        ));
                    }
                }
                if let Some(err) = &c.error_message {
                    ui.add_space(2.0);
                    let err_line = match c.http_status {
                        Some(s) => format!("HTTP {s} · {err}"),
                        None => err.clone(),
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(err_line)
                                .monospace()
                                .size(10.0)
                                .color(p.ink_on(p.coral, p.panel)),
                        )
                        .wrap(),
                    );
                }
                if let Some(rl) = &c.rate_limit {
                    let mut parts = Vec::new();
                    if let Some(rem) = &rl.remaining_requests {
                        parts.push(format!("req_rem={rem}"));
                    }
                    if let Some(rem) = &rl.remaining_tokens {
                        parts.push(format!("tok_rem={rem}"));
                    }
                    if let Some(ra) = &rl.retry_after {
                        parts.push(format!("retry_after={ra}"));
                    }
                    if !parts.is_empty() {
                        ui.label(
                            RichText::new(format!("Headers: {}", parts.join(" · ")))
                                .monospace()
                                .size(9.5)
                                .color(p.ink_on(p.amber, p.panel)),
                        );
                    }
                }
            });
        ui.add_space(4.0);
    }
}
