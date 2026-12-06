//! Creative Studio Observatory UI for the Live LLM API Tracker & Multi-Billing Economics Console.
//!
//! Signature visual instruments:
//! 1. Radial Instrument Cluster (Token Observatory + 240° Prompt Cache Arc Dial + Spend/Value Bridge)
//! 2. Interactive 3-Column Sankey Flow Ribbon (`Account → Model → Purpose / Task`) with cubic Bézier curves
//! 3. Clickable Daily Activity Strip + Real-Date Chronological Usage & Cache Efficiency Timeline
//! 4. Dedicated `Accounts & Purposes` Ledger with inline account nicknaming and per-account purpose history
//! 5. Cloud GPU Cost-Crossover & Credit Runway Simulator (`Economics & Hosting`)
use super::{
    pricing::{
        BillingMode, CloudCreditSource, CloudDeployedInstance, CreditKind, RateCard,
        BENCHMARK_RATE_PRESETS, CLOUD_CREDIT_TEMPLATES, CLOUD_GPU_PRESETS,
    },
    store::{
        fmt_relative_age, fmt_span, fmt_utc_date, fmt_utc_datetime, fmt_utc_datetime_sec,
        topbar_local_hint, EnrichedCall, FlowGraph, FlowNode, MetricBucket, TimeWindow,
        TrackerRollup, TrackerScope,
    },
    BreakdownKind, CallFilter, EconomicsSubTab, TopBarSummary, TrackerAction, TrackerController,
    TrackerTab,
};
use crate::desktop::theme;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText,
    Sense, Shape, Stroke, StrokeKind, TextWrapMode, Ui,
};
use std::path::PathBuf;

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
}

fn clip_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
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
    let has_alert = summary.active_quota_alert.is_some();
    let local_hint = topbar_local_hint(global_label, summary.calls, summary.total_tokens);
    let is_local_only = local_hint.is_some_and(|h| h.local_only);
    let is_local_empty = local_hint.is_some_and(|h| h.local_configured_empty);
    let tone = if has_alert {
        p.coral
    } else if summary.has_data {
        p.teal
    } else {
        p.muted
    };

    let text = if has_alert {
        if compact {
            format!("Quota 429 · {}", compact_tokens(summary.total_tokens))
        } else {
            format!(
                "Quota 429 · {} tok · ~{} eq",
                compact_tokens(summary.total_tokens),
                fmt_usd_short(summary.market_equiv_usd)
            )
        }
    } else if !summary.has_data {
        if is_local_empty {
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
        let prefix = if is_local_only {
            "Local · "
        } else if global_label {
            "API "
        } else {
            ""
        };
        format!(
            "{prefix}{} · ~{}",
            compact_tokens(summary.total_tokens),
            fmt_usd_short(summary.market_equiv_usd)
        )
    } else {
        let prefix = if is_local_only {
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
        let cost_part = if summary.actual_usd > 0.0005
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
    } else if summary.has_data {
        p.panel
            .lerp_to_gamma(p.teal, if dark { 0.10 } else { 0.07 })
    } else {
        p.field
    };
    let ink = if has_alert {
        p.ink_on(p.coral, fill)
    } else if summary.has_data {
        p.ink_on(p.text, fill)
    } else {
        p.muted
    };
    let border = if has_alert {
        p.coral.gamma_multiply(0.65)
    } else if summary.has_data {
        p.teal.gamma_multiply(0.42)
    } else {
        p.border
    };

    let galley = ui
        .painter()
        .layout_no_wrap(text, FontId::monospace(11.0), ink);
    let w = (galley.size().x + 28.0).ceil();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    let bg = if resp.hovered() {
        fill.lerp_to_gamma(p.hover, 0.45)
    } else {
        fill
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(11),
        bg,
        Stroke::new(if has_alert { 1.1_f32 } else { 0.85_f32 }, border),
        StrokeKind::Inside,
    );
    let dot_c = pos2(rect.left() + 11.0, rect.center().y);
    ui.painter()
        .circle_filled(dot_c, 3.5, if has_alert { p.coral } else { tone });
    ui.painter().galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );

    let title = if is_local_only || is_local_empty {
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
    let p = theme::palette(ui);
    let mut actions = Vec::new();

    // 1. Top Control Ribbon
    show_control_ribbon(ui, ctrl, has_workspace_context, p, &mut actions);
    ui.add_space(6.0);

    // 2. Active Context & Cross-Filter Strip (answers WHEN / WHICH ACCOUNT at the very top!)
    if let Some(r) = ctrl.rollup.clone() {
        show_context_provenance_strip(ui, ctrl, &r, p);
        ui.add_space(6.0);
    }

    // 3. Navigation Tabs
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

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let tabs: &[(TrackerTab, &str)] = if has_workspace_context && has_audit_tab {
            &[
                (TrackerTab::Overview, "Observatory"),
                (TrackerTab::Accounts, "Accounts & Purposes"),
                (TrackerTab::Breakdown, "Breakdown"),
                (TrackerTab::Economics, "Economics & Hosting"),
                (TrackerTab::Calls, "Calls & Quotas"),
                (TrackerTab::Audit, "Receipt Audit"),
            ]
        } else {
            &[
                (TrackerTab::Overview, "Observatory"),
                (TrackerTab::Accounts, "Accounts & Purposes"),
                (TrackerTab::Breakdown, "Breakdown"),
                (TrackerTab::Economics, "Economics & Hosting"),
                (TrackerTab::Calls, "Calls & Quotas"),
            ]
        };
        if ctrl.tab == TrackerTab::Audit && (!has_workspace_context || !has_audit_tab) {
            ctrl.tab = TrackerTab::Overview;
        }
        for &(tab_id, label) in tabs {
            let selected = ctrl.tab == tab_id;
            let fill = if selected {
                p.panel
                    .lerp_to_gamma(p.accent, if p.dark { 0.22 } else { 0.14 })
            } else {
                p.field
            };
            let stroke_col = if selected { p.accent } else { p.border };
            let fg = if selected {
                p.ink_on(p.accent, fill)
            } else {
                p.muted
            };
            let full_label = match tab_id {
                TrackerTab::Accounts if acct_count > 0 => format!("{label} ({acct_count})"),
                TrackerTab::Calls if quota_incident_count > 0 => {
                    format!("{label} ({quota_incident_count} · 429)")
                }
                _ => label.to_owned(),
            };
            let btn = egui::Button::new(
                RichText::new(full_label)
                    .size(12.0)
                    .strong()
                    .color(if tab_id == TrackerTab::Calls && active_quota_now && !selected {
                        p.coral
                    } else {
                        fg
                    }),
            )
            .fill(fill)
            .stroke(Stroke::new(if selected { 1.1_f32 } else { 0.8_f32 }, stroke_col))
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 26.0));
            if ui
                .add(btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                ctrl.tab = tab_id;
                ui.ctx().request_repaint();
            }
        }
    });

    ui.add_space(6.0);
    ui.painter().hline(
        ui.available_rect_before_wrap().x_range(),
        ui.cursor().top(),
        Stroke::new(1.0_f32, p.hairline),
    );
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
                                "Scope note: Verified reasoning receipts below audit the active workspace ({ws_name}). Use Observatory, Accounts & Purposes, or Breakdown for multi-studio Global totals."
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

    let Some(rollup) = ctrl.rollup.clone() else {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(
                RichText::new("Scanning workspace LLM telemetry…")
                    .size(14.0)
                    .color(p.muted),
            );
        });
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

fn show_control_ribbon(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    has_workspace_context: bool,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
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
                &format!("Global ({} studios)", ctrl.workspaces.len().max(1)),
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
                            .map(|w| clip_str(&w.title, 30))
                            .unwrap_or_else(|| "Select task".to_owned());
                        let mut next_wid = None;
                        egui::ComboBox::from_id_salt("llm-tracker-task-picker")
                            .selected_text(RichText::new(current_label).size(11.5))
                            .width(210.0)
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

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let refresh_btn = egui::Button::new(RichText::new("Refresh").size(11.5).color(p.text))
                .fill(p.panel)
                .stroke(Stroke::new(0.9_f32, p.border))
                .corner_radius(CornerRadius::same(7))
                .min_size(vec2(0.0, 24.0));
            if ui
                .add(refresh_btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Reload SQLite telemetry, live market pricing, and provider quota")
                .clicked()
            {
                ctrl.force_refresh();
            }

            if has_workspace_context {
                let conn_btn = egui::Button::new(
                    RichText::new("Provider settings")
                        .size(11.5)
                        .color(p.accent),
                )
                .fill(p.panel.lerp_to_gamma(p.accent, 0.10))
                .stroke(Stroke::new(0.85_f32, p.accent.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(7))
                .min_size(vec2(0.0, 24.0));
                if ui
                    .add(conn_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Switch provider, API key, or per-persona model")
                    .clicked()
                {
                    actions.push(TrackerAction::OpenConnectionSettings);
                }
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
}

fn show_context_provenance_strip(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let now = super::pricing::now_unix();
    let span = fmt_span(r.first_call_unix, r.last_call_unix);
    let last_age = if r.last_call_unix > 0 {
        format!(" · last {}", fmt_relative_age(r.last_call_unix, now))
    } else {
        String::new()
    };
    let accts_n = r.accounts.len();
    let tasks_n = r.tasks.len();

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            RichText::new(format!(
                "WHEN: {span}{last_age}   ·   {} active compute   ·   {} {}   ·   {} {}",
                fmt_hours_human(r.active_runtime_hours),
                accts_n,
                if accts_n == 1 { "account" } else { "accounts" },
                tasks_n,
                if tasks_n == 1 { "purpose" } else { "purposes" },
            ))
            .monospace()
            .size(10.5)
            .color(p.muted),
        );

        // Removable active filter chips (set by clicking Sankey nodes or Daily tiles)
        if let Some(fa) = ctrl.filter_account.clone() {
            let label = r
                .accounts
                .iter()
                .find(|a| a.account_key == fa)
                .map(|a| a.display_name.clone())
                .unwrap_or(fa);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("Account: {}  ×", clip_str(&label, 28)))
                            .monospace()
                            .size(10.0)
                            .color(p.text),
                    )
                    .fill(p.panel.lerp_to_gamma(p.purple, 0.22))
                    .stroke(Stroke::new(0.85_f32, p.purple))
                    .corner_radius(CornerRadius::same(8)),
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
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("Day: {} UTC  ×", fmt_utc_date(day_u)))
                            .monospace()
                            .size(10.0)
                            .color(p.text),
                    )
                    .fill(p.panel.lerp_to_gamma(p.teal, 0.22))
                    .stroke(Stroke::new(0.85_f32, p.teal))
                    .corner_radius(CornerRadius::same(8)),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Click to clear calendar day filter")
                .clicked()
            {
                ctrl.filter_day_utc = None;
                ctrl.recompute();
            }
        }
    });
}

fn scope_chip(ui: &mut Ui, label: &str, selected: bool, p: theme::Palette) -> bool {
    let fill = if selected { p.selection } else { p.field };
    let ink = if selected { p.text } else { p.muted };
    let border = if selected { p.accent } else { p.border };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(ink))
            .fill(fill)
            .stroke(Stroke::new(if selected { 1.0_f32 } else { 0.75_f32 }, border))
            .corner_radius(CornerRadius::same(7))
            .min_size(vec2(0.0, 24.0)),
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
    // 1. Live Provider Quota / Account Alert Strip (with clear Free-tier vs Credits wording!)
    let active_alerts: Vec<_> = r.quota_alerts.iter().filter(|a| a.active_now).collect();
    let show_openrouter_quota = r.openrouter_free.is_some()
        && (matches!(ctrl.scope, TrackerScope::Global)
            || r.accounts
                .iter()
                .any(|a| a.provider_label.eq_ignore_ascii_case("openrouter")));
    if !active_alerts.is_empty() || show_openrouter_quota {
        show_quota_strip(
            ui,
            r,
            &active_alerts,
            show_openrouter_quota,
            has_workspace_context,
            p,
            actions,
        );
        ui.add_space(10.0);
    }

    // 2. SIGNATURE VISUAL #1: Radial Instrument Cluster (Token Observatory + 240° Cache Dial + Value Bridge)
    show_radial_instrument_cluster(ui, ctrl, r, p);
    ui.add_space(10.0);

    // 3. SIGNATURE VISUAL #2: Interactive 3-Column Sankey Flow Ribbon (`ACCOUNT → MODEL → PURPOSE`)
    show_sankey_flow_ribbon_card(ui, ctrl, &r.flow, p);
    ui.add_space(10.0);

    // 4. SIGNATURE VISUAL #3: Clickable Daily Calendar Strip + Real-Date Chronological Timeline
    show_daily_and_timeline_card(ui, ctrl, r, p);
    ui.add_space(10.0);

    // 5. Spend vs. Market API Equivalent Comparison & Call Composition
    let wide = ui.available_width() >= 820.0;
    if wide {
        ui.columns(2, |cols| {
            show_economics_comparison_card(&mut cols[0], ctrl, r, p);
            show_billing_mix_compact_card(&mut cols[1], ctrl, r, p);
        });
    } else {
        show_economics_comparison_card(ui, ctrl, r, p);
        ui.add_space(8.0);
        show_billing_mix_compact_card(ui, ctrl, r, p);
    }
}

fn show_quota_strip(
    ui: &mut Ui,
    r: &TrackerRollup,
    active_alerts: &[&super::store::QuotaAlert],
    show_openrouter_quota: bool,
    has_workspace_context: bool,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
    let has_active = !active_alerts.is_empty();
    let bg = if has_active {
        p.panel
            .lerp_to_gamma(p.coral, if p.dark { 0.13 } else { 0.08 })
    } else {
        p.panel
            .lerp_to_gamma(p.teal, if p.dark { 0.07 } else { 0.05 })
    };
    let border = if has_active {
        p.coral.gamma_multiply(0.60)
    } else {
        p.border
    };

    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for alert in active_alerts {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let alert_badge = if alert.is_daily_free_limit {
                        format!("DAILY FREE QUOTA HIT · HTTP {}", alert.http_status)
                    } else if alert.is_quota_exhausted {
                        format!("QUOTA EXHAUSTED · HTTP {}", alert.http_status)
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
                            if ui
                                .add(
                                    theme::primary("Switch provider / model →")
                                        .min_size(vec2(0.0, 24.0)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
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
        });
}

// ───────────────────────────── SIGNATURE VISUAL #1: Radial Instrument Cluster ─────────────────────────────

fn show_radial_instrument_cluster(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let t = &r.total;
    let wide = ui.available_width() >= 900.0;

    if wide {
        ui.columns(3, |cols| {
            paint_token_observatory_instrument(&mut cols[0], t, r, p);
            paint_cache_arc_dial_instrument(&mut cols[1], t, p);
            paint_spend_value_bridge_instrument(&mut cols[2], ctrl, r, p);
        });
    } else {
        paint_token_observatory_instrument(ui, t, r, p);
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            paint_cache_arc_dial_instrument(&mut cols[0], t, p);
            paint_spend_value_bridge_instrument(&mut cols[1], ctrl, r, p);
        });
    }
}

fn paint_token_observatory_instrument(
    ui: &mut Ui,
    t: &MetricBucket,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    section_card(p)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(114.0);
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
                        .color(p.purple),
                    );
                });
            });
            ui.add_space(7.0);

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
            let (rect, resp) = ui.allocate_exact_size(vec2(bw, 9.0), Sense::hover());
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
                        format!("{l}: {} ({:.1}%)", fmt_int(*v), *v as f64 / sum as f64 * 100.0)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                resp.on_hover_text(tip);
            }
            ui.add_space(5.0);
            ui.label(
                RichText::new(format!(
                    "{} accepted · {} character appraisals · {} retries/rejected · {} failed",
                    t.accepted, t.appraisals, t.rejected, t.provider_failed
                ))
                .size(10.0)
                .color(p.muted),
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

    section_card(p)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(114.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("PROMPT CACHE DIAL")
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
                // Custom 240° painted radial arc dial
                let dial_sz = 76.0_f32;
                let (rect, resp) = ui.allocate_exact_size(vec2(dial_sz, dial_sz), Sense::hover());
                let center = pos2(rect.center().x, rect.center().y + 3.0);
                let radius = 31.0_f32;
                let start_deg = 150.0_f32; // bottom-left
                let sweep_deg = 240.0_f32; // clockwise to bottom-right

                // Recessed aperture background
                ui.painter().circle_filled(center, radius + 5.0, p.plinth);
                ui.painter()
                    .circle_stroke(center, radius + 5.0, Stroke::new(0.8_f32, p.hairline));

                // Background track arc
                paint_arc(
                    ui.painter(),
                    center,
                    radius,
                    start_deg,
                    sweep_deg,
                    36,
                    Stroke::new(6.0_f32, p.border.gamma_multiply(0.7)),
                );
                // Active luminous progress arc
                if ratio > 0.002 {
                    paint_arc(
                        ui.painter(),
                        center,
                        radius,
                        start_deg,
                        sweep_deg * (ratio as f32).clamp(0.0, 1.0),
                        36,
                        Stroke::new(6.0_f32, tone),
                    );
                }
                // Center percentage readout
                let pct_txt = match ratio_opt {
                    Some(r) => format!("{:.1}%", r * 100.0),
                    None => "—".to_owned(),
                };
                ui.painter().text(
                    pos2(center.x, center.y - 2.0),
                    Align2::CENTER_CENTER,
                    pct_txt,
                    FontId::monospace(13.5),
                    tone,
                );
                ui.painter().text(
                    pos2(center.x, center.y + 13.0),
                    Align2::CENTER_CENTER,
                    if ratio_opt.is_some() { "HIT" } else { "N/R" },
                    FontId::monospace(8.5),
                    p.muted,
                );
                let dial_tip = if let Some(r) = ratio_opt {
                    format!(
                        "Prompt cache hit rate: {:.1}%\n{} cached tokens served out of {} prompt tokens across {} cache-reporting calls.\nEstimated commercial API savings from caching: {}",
                        r * 100.0,
                        fmt_int(t.cached_input_tokens),
                        fmt_int(t.cache_reported_input_tokens),
                        fmt_int(t.cache_reported_calls),
                        fmt_usd(t.cache_savings_usd),
                    )
                } else {
                    "Prompt cache hit rate not reported by provider receipts in this scope.".to_owned()
                };
                resp.on_hover_text(dial_tip);

                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("{} reused", compact_tokens(t.cached_input_tokens)))
                            .strong()
                            .size(14.5)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(format!("~{} saved via cache", fmt_usd(t.cache_savings_usd)))
                            .monospace()
                            .size(11.0)
                            .color(p.green),
                    );
                    ui.add_space(3.0);
                    if t.wasted_rejected_tokens > 0 {
                        ui.label(
                            RichText::new(format!(
                                "Schema retries: {} (~{})",
                                compact_tokens(t.wasted_rejected_tokens),
                                fmt_usd(t.wasted_rejected_market_usd)
                            ))
                            .size(10.0)
                            .color(p.coral),
                        );
                    } else {
                        ui.label(
                            RichText::new("Zero schema-retry token waste")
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
                "Market benchmark rate: {}/1M tokens · {} {}",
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
            } else {
                "DIRECT BILLED".to_owned()
            },
            if saved > 0.0001 { p.green } else { p.amber },
            foot,
        )
    };

    section_card(p)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(114.0);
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
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(fmt_usd(t.actual_billed_usd))
                            .size(23.0)
                            .strong()
                            .color(if t.actual_billed_usd > 0.0 {
                                p.amber
                            } else {
                                p.green
                            }),
                    );
                    ui.label(RichText::new("Actual API billed").size(10.0).color(p.muted));
                });
                ui.add_space(10.0);
                // Painted directional bridge line
                let bridge_w = (ui.available_width() - 125.0).clamp(24.0, 90.0);
                let (brect, _) = ui.allocate_exact_size(vec2(bridge_w, 30.0), Sense::hover());
                let y = brect.center().y - 4.0;
                ui.painter().line_segment(
                    [pos2(brect.left(), y), pos2(brect.right() - 5.0, y)],
                    Stroke::new(1.5_f32, p.accent.gamma_multiply(0.75)),
                );
                ui.painter().add(Shape::convex_polygon(
                    vec![
                        pos2(brect.right(), y),
                        pos2(brect.right() - 6.0, y - 3.5),
                        pos2(brect.right() - 6.0, y + 3.5),
                    ],
                    p.accent,
                    Stroke::NONE,
                ));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!("~{}", fmt_usd(t.market_equiv_usd)))
                            .size(23.0)
                            .strong()
                            .color(p.accent),
                    );
                    ui.label(
                        RichText::new("Commercial API equiv.")
                            .size(10.0)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(7.0);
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
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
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
        let canvas_w = ui.available_width().max(520.0);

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
        let col_w = (inner_w * 0.275).clamp(145.0, 290.0);
        let gap_w = ((inner_w - col_w * 3.0) * 0.5).max(26.0);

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
                p.muted,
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
        let hovered_acct = pointer.and_then(|pos| acct_rects.iter().position(|r| r.contains(pos)));
        let hovered_mod = pointer.and_then(|pos| mod_rects.iter().position(|r| r.contains(pos)));
        let hovered_purp = pointer.and_then(|pos| purp_rects.iter().position(|r| r.contains(pos)));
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
        let mut clicked_account: Option<String> = None;
        let mut clicked_task: Option<(PathBuf, String)> = None;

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
    let alpha_mul = if lit { 1.0 } else { 0.38 };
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
            border_col.gamma_multiply(alpha_mul),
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
        tone.gamma_multiply(alpha_mul),
    );

    let inner_x = rect.left() + 10.0;
    let max_chars = ((rect.width() - 22.0) / 6.3).max(12.0) as usize;
    let title_str = clip_str(&node.title, max_chars);
    ui.painter().text(
        pos2(inner_x, rect.top() + 12.0),
        Align2::LEFT_CENTER,
        title_str,
        FontId::proportional(11.0),
        p.text.gamma_multiply(alpha_mul),
    );

    let right_stat = format!(
        "{} · ~{}",
        compact_tokens(node.tokens),
        fmt_usd_short(node.market_usd)
    );
    ui.painter().text(
        pos2(rect.right() - 8.0, rect.bottom() - 12.0),
        Align2::RIGHT_CENTER,
        right_stat,
        FontId::monospace(9.5),
        tone.gamma_multiply(alpha_mul),
    );

    let sub_max = max_chars.saturating_sub(14).max(8);
    let sub_str = clip_str(&node.span_label, sub_max);
    ui.painter().text(
        pos2(inner_x, rect.bottom() - 12.0),
        Align2::LEFT_CENTER,
        sub_str,
        FontId::monospace(9.0),
        p.muted.gamma_multiply(alpha_mul),
    );

    if clickable {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

// ───────────────────────────── SIGNATURE VISUAL #3: Daily Strip + Real-Date Timeline ─────────────────────────────

fn show_daily_and_timeline_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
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

        // Clickable Daily Calendar Cards (2-line structured tiles: exact date, volume, 429s, account & purpose!)
        if !r.daily.is_empty() {
            let max_day_tok = r
                .daily
                .iter()
                .map(|d| d.tokens)
                .max()
                .unwrap_or(1)
                .max(1);
            let mut toggled_day: Option<u64> = None;
            let per_row = r.daily.len().clamp(1, 3);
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
                                            .color(p.text),
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "{} · ~{}",
                                            compact_tokens(d.tokens),
                                            fmt_usd_short(d.market_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.accent),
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
                                                .color(p.muted),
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
                                        .color(p.muted),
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

        // Pick 5 evenly spaced real date/time tick indices along the X-axis
        let label_step = (n / 5).max(1);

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

            if i == 0 || i + 1 == n || (i % label_step == 0 && i + label_step / 2 < n) {
                let align = if i == 0 {
                    Align2::LEFT_CENTER
                } else if i + 1 == n {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::CENTER_CENTER
                };
                let lx = if i == 0 {
                    rect.left() + pad_x
                } else if i + 1 == n {
                    rect.right() - pad_x
                } else {
                    cx
                };
                ui.painter().text(
                    pos2(lx, rect.bottom() - 10.0),
                    align,
                    &pt.axis_label,
                    FontId::monospace(9.0),
                    p.muted,
                );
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
                    "When: {}\nAccount(s): {}\nPurpose(s): {}\nCalls: {}  ·  Total: {} tok\nFresh in: {} · Cached in: {} ({:.1}%)\nOutput: {}\nMarket API equiv: ~{}{}",
                    pt.span_label,
                    pt.accounts_summary,
                    pt.purposes_summary,
                    pt.calls,
                    fmt_int(total_pt),
                    fmt_int(pt.input_fresh),
                    fmt_int(pt.input_cached),
                    pt.cache_ratio * 100.0,
                    fmt_int(pt.output_tokens),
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
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Actual Spend vs. Market API Equivalent")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if r.total.cache_savings_usd > 0.0001 {
                    badge(
                        ui,
                        &format!("Cache saved {}", fmt_usd(r.total.cache_savings_usd)),
                        p.green,
                        p,
                    );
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
                "Inferred commercial API price with observed prompt caching".to_owned(),
            ),
            (
                "Actual billed API",
                r.total.actual_billed_usd,
                p.green,
                "Measured token charges ($0.00 for Free API / OAuth / Self-hosted)".to_owned(),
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
                            .color(if val > 0.0 { col } else { p.muted }),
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
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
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
                                .color(p.accent),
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
                    ui.label(
                        RichText::new(format!(
                            "Billed {} · Market ~{}",
                            fmt_usd(bucket.actual_billed_usd),
                            fmt_usd(bucket.market_equiv_usd)
                        ))
                        .monospace()
                        .size(11.0)
                        .color(tone),
                    );
                });
            });
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
        // Active Subscription / Hosting configuration digest for balance & instant clarity
        // Live verified provider plan digest (read-only from Codex / OpenRouter)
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
                    .color(p.teal),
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
                .color(p.purple),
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
                .color(p.blue),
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
                .color(p.teal),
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
                    .color(p.teal),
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
        section_card(p).show(ui, |ui| {
            ui.label(
                RichText::new("No accounts observed in this scope and time window.")
                    .color(p.muted),
            );
        });
        return;
    }

    let mut select_account_filter: Option<String> = None;
    let mut select_task_scope: Option<(PathBuf, String)> = None;

    for acct in &r.accounts {
        let tone = billing_color(acct.billing_mode, p);
        let is_filtered = ctrl.filter_account.as_deref() == Some(acct.account_key.as_str());
        section_card(p)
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
                        let tip = match (&acct.verified_source, acct.verified_at_unix) {
                            (Some(src), Some(ts)) => {
                                format!("Verified live via {src} on {}", fmt_utc_datetime(ts))
                            }
                            (Some(src), None) => format!("Verified live via {src}"),
                            _ => "Live retrieved account plan".to_owned(),
                        };
                        badge(ui, &format!("{plan_lbl}{price_tag}"), plan_tone, p)
                            .on_hover_text(tip);
                    }
                    if acct.quota_blocked_now {
                        badge(ui, "QUOTA BLOCKED NOW", p.coral, p);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if is_filtered {
                                        "Clear filter"
                                    } else {
                                        "Filter Observatory →"
                                    })
                                    .size(11.0)
                                    .color(p.accent),
                                )
                                .fill(p.field)
                                .stroke(Stroke::new(0.8_f32, p.border))
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            select_account_filter = Some(acct.account_key.clone());
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Rename").size(11.0).color(p.muted))
                                    .fill(p.field)
                                    .stroke(Stroke::new(0.8_f32, p.border))
                                    .corner_radius(CornerRadius::same(6)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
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
                        if ui.add(theme::primary("Save name")).clicked() {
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
                        if ui.button("Cancel").clicked() {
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
                            "{} calls · {} tok · {cache_str} · Actual {} · Market ~{}",
                            fmt_int(acct.metrics.calls),
                            compact_tokens(acct.metrics.total_tokens),
                            fmt_usd(acct.metrics.actual_billed_usd),
                            fmt_usd(acct.metrics.market_equiv_usd)
                        ))
                        .monospace()
                        .size(10.5)
                        .color(tone),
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
                            .color(p.coral),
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
                                        .color(p.accent),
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
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let opts = [
            (BreakdownKind::Tasks, format!("Tasks / Purposes ({})", r.tasks.len())),
            (BreakdownKind::Models, format!("Models & Rates ({})", r.models.len())),
            (BreakdownKind::Personas, format!("Personas ({})", r.personas.len())),
            (BreakdownKind::Workspaces, format!("Workspaces ({})", r.workspaces.len())),
            (BreakdownKind::Providers, format!("Providers ({})", r.providers.len())),
        ];
        for (k, lbl) in opts {
            if scope_chip(ui, &lbl, ctrl.breakdown == k, p) {
                ctrl.breakdown = k;
            }
        }
    });
    ui.add_space(8.0);

    match ctrl.breakdown {
        BreakdownKind::Tasks => {
            section_card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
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
                                        .color(p.accent),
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
            section_card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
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
                                                    .color(p.accent),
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
                                        ctrl.edit_out_str = format!("{:.3}", m.rate.output_per_m);
                                        ctrl.tab = TrackerTab::Economics;
                                        ctrl.econ_tab = EconomicsSubTab::MarketRates;
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "Billed {} · Market ~{} (saved {})",
                                            fmt_usd(m.metrics.actual_billed_usd),
                                            fmt_usd(m.metrics.market_equiv_usd),
                                            fmt_usd(m.metrics.cache_savings_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.accent),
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
                                    "When: {} · {} · {} calls · {} tok · Rate: ${:.2} in / ${:.2} cache / ${:.2} out per 1M",
                                    fmt_span(m.first_unix, m.last_unix),
                                    m.provider_label,
                                    m.metrics.calls,
                                    compact_tokens(m.metrics.total_tokens),
                                    m.rate.input_per_m,
                                    m.rate.cached_read_per_m,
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
            section_card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Per-Persona Token & Cache Breakdown")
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
                    egui::Frame::new()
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
                                        .color(p.accent),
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
                        });
                    ui.add_space(5.0);
                }
            });
        }

        BreakdownKind::Workspaces => {
            section_card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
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
                                                    .color(p.teal),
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
                                                    .color(p.accent),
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
                                        .color(p.accent),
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
            section_card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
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
                                            "{} tok · Billed {} · Market ~{} (cache saved ~{})",
                                            compact_tokens(prov.metrics.total_tokens),
                                            fmt_usd(prov.metrics.actual_billed_usd),
                                            fmt_usd(prov.metrics.market_equiv_usd),
                                            fmt_usd(prov.metrics.cache_savings_usd),
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.accent),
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
                                    "{} calls · {} tok · Cache {} · Cache savings ~{}",
                                    fmt_int(prov.metrics.calls),
                                    compact_tokens(prov.metrics.total_tokens),
                                    prov.metrics
                                        .cache_hit_ratio()
                                        .map(|v| format!("{:.1}%", v * 100.0))
                                        .unwrap_or_else(|| "—".into()),
                                    fmt_usd(prov.metrics.cache_savings_usd),
                                ),
                                p,
                            );
                            if let Some(err) = &prov.last_error {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(clip_str(err, 140))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.coral),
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
    let cloud_lbl = if inst_n > 0 {
        format!("2. Cloud Credits & Deployed LLMs ({inst_n} live)")
    } else if credit_n > 0 {
        format!(
            "2. Cloud Credits & Deployed LLMs ({credit_n} {})",
            if credit_n == 1 { "acct" } else { "accts" }
        )
    } else {
        "2. Cloud Credits & Deployed LLMs".to_owned()
    };
    let local_lbl = if r.local_summary.calls > 0 {
        format!(
            "3. Local Hardware ({} tok)",
            compact_tokens(r.local_summary.total_tokens)
        )
    } else {
        "3. Local Hardware Usage".to_owned()
    };
    let rates_lbl = format!("4. Market Rates ({} models)", r.models.len());

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (sub, lbl) in [
            (
                EconomicsSubTab::Overview,
                "1. Active Accounts & Funding".to_owned(),
            ),
            (EconomicsSubTab::CloudCredits, cloud_lbl),
            (EconomicsSubTab::LocalRig, local_lbl),
            (EconomicsSubTab::MarketRates, rates_lbl),
        ] {
            if scope_chip(ui, &lbl, ctrl.econ_tab == sub, p) {
                ctrl.econ_tab = sub;
                ui.ctx().request_repaint();
            }
        }
    });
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
    let ls = &r.local_summary;
    let real_out_of_pocket =
        r.total.actual_billed_usd + sub_monthly_total + cs.total_net_cash_usd + ls.actual_power_usd;

    let mut spend_parts = Vec::new();
    for acct in &r.accounts {
        if let Some(lbl) = &acct.verified_plan_label {
            match acct.verified_monthly_usd {
                Some(m) if m > 0.0 && acct.verified_month_matches_usage => {
                    spend_parts.push(format!("{lbl} ({}/mo)", fmt_usd_short(m)));
                }
                Some(_) => {
                    spend_parts.push(format!("{lbl} ($0)"));
                }
                None => {}
            }
        }
    }
    if r.total.actual_billed_usd > 0.0001 {
        spend_parts.push(format!("{} API", fmt_usd(r.total.actual_billed_usd)));
    }
    if cs.total_net_cash_usd > 0.0001 {
        spend_parts.push(format!("{} cloud cash", fmt_usd(cs.total_net_cash_usd)));
    }
    if ls.actual_power_usd > 0.0001 {
        spend_parts.push(format!("{} local power", fmt_usd(ls.actual_power_usd)));
    }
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
    } else if let Some(or) = &r.openrouter_free {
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

    let self_hosted_tokens = cs.total_deployed_tokens.saturating_add(ls.total_tokens);
    let self_hosted_api = cs.total_deployed_api_equiv_usd + ls.hypothetical_api_usd;
    let (sh_val, sh_sub, sh_tone) = if self_hosted_tokens > 0 {
        (
            format!("{} tok", compact_tokens(self_hosted_tokens)),
            format!(
                "Cloud {} + Local {} · ~{} API eq",
                compact_tokens(cs.total_deployed_tokens),
                compact_tokens(ls.total_tokens),
                fmt_usd(self_hosted_api)
            ),
            p.teal,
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
            "No local or cloud-deployed calls yet".to_owned(),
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

    ui.columns(4, |cols| {
        for (col, (k, v, sub, tone)) in cols.iter_mut().zip(cards) {
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(0.9_f32, p.border))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(egui::Margin::symmetric(11, 8))
                .show(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(k)
                            .monospace()
                            .size(9.0)
                            .extra_letter_spacing(0.7)
                            .color(p.muted),
                    );
                    ui.label(RichText::new(v).strong().size(18.0).color(tone));
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).truncate(),
                    );
                });
        }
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
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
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
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Refresh live plans").size(10.5).color(p.accent),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.accent.gamma_multiply(0.5)))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(
                        "Re-query actual live subscription tier & key quota from Codex and OpenRouter (stored per billing month)",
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
                "Actual account plans are retrieved live from each provider (Codex account/read & OpenRouter /api/v1/key) and cached per billing month so plan changes never overwrite past months.",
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
                                    badge(
                                        ui,
                                        "Plan: Retrieving live from Codex…",
                                        p.amber,
                                        p,
                                    );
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
                                if acct.provider_label.contains("OpenRouter") {
                                    if let Some(or) = &r.openrouter_free {
                                        if let Some(kq) = &or.key_quota {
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
                                            badge(ui, "50/50 daily cap hit", p.coral, p);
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
                                        .color(p.green),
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
                                    ui.label(
                                        RichText::new(format!(
                                            "Billed {} · Market ~{}",
                                            fmt_usd(acct.metrics.actual_billed_usd),
                                            fmt_usd(acct.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.amber),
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
    let hw = &ctrl.local_hw;

    ui.columns(2, |cols| {
        // Left card: Cloud Credits & Deployed LLM Instances (ACTUAL ONLY)
        section_card(p).show(&mut cols[0], |ui| {
            ui.set_width(ui.available_width());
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
                                    .color(p.blue),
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
            if cs.allocations.is_empty() && cs.instances.is_empty() {
                ui.label(
                    RichText::new("No cloud credit accounts or deployed LLM instances registered yet.")
                        .size(11.0)
                        .color(p.muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Register your GCP / AWS / RunPod / Lambda credits and deployed GPU instances to track exact credit burn, deployed token volume, and hypothetical API value.",
                    )
                    .size(10.5)
                    .color(p.muted),
                );
            } else {
                ui.label(
                    RichText::new(format!(
                        "Credits: {} used · {} left (pool {})",
                        fmt_usd(cs.total_credits_used_usd),
                        fmt_usd(cs.total_credits_remaining_usd),
                        fmt_usd(cs.total_credit_pool_usd)
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.green),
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
                    .color(p.accent),
                );
            }
        });

        // Right card: Local Machine Hardware & Actual Local Usage (ACTUAL ONLY)
        section_card(p).show(&mut cols[1], |ui| {
            ui.set_width(ui.available_width());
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
                                    .color(p.teal),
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
                .color(p.teal),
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
                    .color(p.green),
                );
            }
        });
    });

    changed
}

// ── Pillar 2: Cloud Credit Accounts & Deployed Cloud LLM Instances (ACTUAL TRACKER — NO BREAK-EVEN CURVE!) ──

fn show_econ_cloud_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    let cs = &r.cloud_summary;

    // ── Section A: Where Your Cloud Credits Live & How Much Is Used ──
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("1. Cloud Credit Accounts — Where Credits Come From & Balance Used")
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
                        if ui.add(theme::primary("Add")).clicked() {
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

    // ── Section B: Deployed Cloud LLM API Instances (Actual Token Volume, Instance Cost & Hypothetical API Price) ──
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("2. Deployed LLM API Instances — Actual Token Volume, Credit Burn & Hypothetical API Price")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(theme::primary(if ctrl.adding_cloud_instance {
                        "Close form"
                    } else {
                        "+ Register Deployed Cloud LLM"
                    }))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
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
                    ui.columns(2, |cols| {
                        // Left column: Deployment identity & telemetry matcher
                        cols[0].horizontal(|ui| {
                            ui.add_sized(
                                vec2(126.0, 20.0),
                                egui::Label::new(
                                    RichText::new("Deployment Name").size(11.0).color(p.muted),
                                ),
                            );
                            let w = (ui.available_width() - 6.0).max(160.0);
                            ui.add_sized(
                                vec2(w, 22.0),
                                egui::TextEdit::singleline(&mut ctrl.new_inst_name)
                                    .hint_text("e.g. vllm-qwen3-32b"),
                            );
                        });
                        cols[0].add_space(5.0);
                        cols[0].horizontal(|ui| {
                            ui.add_sized(
                                vec2(126.0, 20.0),
                                egui::Label::new(
                                    RichText::new("GPU Instance").size(11.0).color(p.muted),
                                ),
                            );
                            let w = (ui.available_width() - 6.0).max(160.0);
                            ui.add_sized(
                                vec2(w, 22.0),
                                egui::TextEdit::singleline(&mut ctrl.new_inst_gpu),
                            );
                        });
                        cols[0].add_space(5.0);
                        cols[0].horizontal(|ui| {
                            ui.add_sized(
                                vec2(126.0, 20.0),
                                egui::Label::new(
                                    RichText::new("Match Model / Acct").size(11.0).color(p.muted),
                                ),
                            );
                            let w = (ui.available_width() - 6.0).max(160.0);
                            ui.add_sized(
                                vec2(w, 22.0),
                                egui::TextEdit::singleline(&mut ctrl.new_inst_match_model)
                                    .hint_text("Optional substring (blank = Cloud calls)"),
                            );
                        });

                        // Right column: Billed Cloud Account, Hourly Rate & Uptime, Save
                        cols[1].horizontal(|ui| {
                            ui.add_sized(
                                vec2(124.0, 20.0),
                                egui::Label::new(
                                    RichText::new("Billed Cloud Acct").size(11.0).color(p.muted),
                                ),
                            );
                            if credit_accts.is_empty() {
                                let w = (ui.available_width() - 6.0).max(150.0);
                                ui.add_sized(
                                    vec2(w, 22.0),
                                    egui::TextEdit::singleline(&mut ctrl.new_inst_account)
                                        .hint_text("e.g. Google Cloud · personal"),
                                );
                            } else {
                                let w = (ui.available_width() - 72.0).max(120.0);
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
                        cols[1].add_space(5.0);
                        cols[1].horizontal(|ui| {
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
                        cols[1].add_space(5.0);
                        cols[1].horizontal(|ui| {
                            ui.add_space(128.0);
                            if ui
                                .add(theme::primary("Save Deployed Instance"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                save_inst = true;
                            }
                        });
                    });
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
                            let cache_pct = if u.input_tokens > 0 {
                                format!("{:.0}% cache", (u.cached_tokens as f64 / u.input_tokens as f64) * 100.0)
                            } else {
                                "0% cache".to_owned()
                            };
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
                            ui.columns(4, |cols| {
                                for (col, (k, v, sub, tone)) in cols.iter_mut().zip(tiles) {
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
                                                RichText::new(v).strong().size(14.0).color(tone),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(sub).size(9.5).color(p.muted),
                                                )
                                                .wrap(),
                                            );
                                        });
                                }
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

    // Section A: Real Hardware Specs Detected on This Exact Machine
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            badge(ui, "THIS MACHINE · AUTO-DETECTED", p.teal, p);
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
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Reset to Detected Hardware")
                                    .size(10.5)
                                    .color(p.teal),
                            )
                            .fill(p.panel.lerp_to_gamma(p.teal, 0.12))
                            .stroke(Stroke::new(0.8_f32, p.teal.gamma_multiply(0.55)))
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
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
                if hw.gpus.is_empty() {
                    hw.accelerator.label()
                } else {
                    format!("{:.0} GB VRAM", hw.total_vram_gb)
                },
                if hw.has_gpu() {
                    format!("{} · {}", hw.accelerator.label(), hw.gpu_headline())
                } else {
                    hw.gpu_headline()
                },
                if hw.gpus.is_empty() { p.amber } else { p.green },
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

        ui.columns(4, |cols| {
            for (col, (k, v, sub, tone)) in cols.iter_mut().zip(hw_cards) {
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8_f32, p.hairline))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(col, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(k).monospace().size(9.0).color(p.muted));
                        ui.label(RichText::new(v).strong().size(15.0).color(tone));
                        ui.add(
                            egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).wrap(),
                        );
                    });
            }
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
                            .color(p.teal),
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

    // Section B: STRICTLY ACTUAL Local LLM Usage on This Machine
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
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
                .color(p.teal),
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
        let hyp_sub = if ls.cache_savings_usd > 0.0001 {
            format!(
                "Commercial API equiv (incl. ~{} cache savings)",
                fmt_usd(ls.cache_savings_usd)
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

        ui.columns(4, |cols| {
            for (col, (k, v, sub, tone)) in cols.iter_mut().zip(tiles) {
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8_f32, p.hairline))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(9, 7))
                    .show(col, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(k).monospace().size(9.0).color(p.muted));
                        ui.label(RichText::new(v).strong().size(15.0).color(tone));
                        ui.add(
                            egui::Label::new(RichText::new(sub).size(10.0).color(p.muted)).wrap(),
                        );
                    });
            }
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

// ── Pillar 4: Market Rates & Per-Model Billing Overrides (Clean Tabular Ledger) ──

fn show_econ_rates_pillar(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Commercial API Market Rates & Billing-Mode Overrides")
                .strong()
                .size(13.0)
                .color(p.text),
        );
        ui.label(
            RichText::new(
                "When actual spend is $0 (Free API, OAuth Subscription, Local LLM, or Cloud GPU), these per-1M-token rates calculate the commercial API equivalent value. Live OpenRouter catalog rates apply automatically.",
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
                            egui::TextEdit::singleline(&mut ctrl.edit_in_str).desired_width(60.0),
                        );
                        ui.label("Cached $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_cached_str)
                                .desired_width(60.0),
                        );
                        ui.label("Output $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_out_str).desired_width(60.0),
                        );
                        if ui.add(theme::primary("Save rate")).clicked() {
                            let inp = ctrl.edit_in_str.trim().parse::<f64>().unwrap_or(0.5);
                            let cac = ctrl
                                .edit_cached_str
                                .trim()
                                .parse::<f64>()
                                .unwrap_or(inp * 0.25);
                            let out = ctrl.edit_out_str.trim().parse::<f64>().unwrap_or(2.0);
                            ctrl.config.custom_model_rates.insert(
                                editing.clone(),
                                RateCard {
                                    input_per_m: inp.max(0.0),
                                    cached_read_per_m: cac.max(0.0),
                                    cache_write_per_m: inp.max(0.0),
                                    output_per_m: out.max(0.0),
                                    label: "User custom".to_owned(),
                                },
                            );
                            ctrl.editing_model = None;
                            changed = true;
                        }
                        if ctrl.config.custom_model_rates.contains_key(&editing)
                            && ui.button("Reset to Auto").clicked()
                        {
                            ctrl.config.custom_model_rates.remove(&editing);
                            ctrl.editing_model = None;
                            changed = true;
                        }
                        if ui.button("Cancel").clicked() {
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

        // Crisp Column Headers so every dollar rate is 100% self-explanatory!
        egui::Grid::new("market-rates-table")
            .num_columns(5)
            .spacing(vec2(14.0, 6.0))
            .striped(true)
            .show(ui, |ui| {
                for hdr in [
                    "MODEL",
                    "BILLING MODE",
                    "INPUT / CACHED / OUTPUT (PER 1M TOK)",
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
                    if !mq.is_empty() && !m.model.to_ascii_lowercase().contains(&mq) {
                        continue;
                    }
                    ui.label(
                        RichText::new(&m.model)
                            .monospace()
                            .size(11.0)
                            .strong()
                            .color(p.text),
                    );
                    let cur_override = ctrl.config.billing_overrides.get(&m.model).copied();
                    let combo_label = match cur_override {
                        Some(bm) => bm.label().to_owned(),
                        None => format!("Auto ({})", m.billing_mode.short_badge()),
                    };
                    egui::ComboBox::from_id_salt(("billing-override", &m.model, &m.provider_label))
                        .selected_text(RichText::new(combo_label).size(10.5))
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(cur_override.is_none(), "Auto-detect")
                                .clicked()
                            {
                                ctrl.config.billing_overrides.remove(&m.model);
                                changed = true;
                            }
                            for bm in BillingMode::ALL {
                                if ui
                                    .selectable_label(cur_override == Some(bm), bm.label())
                                    .clicked()
                                {
                                    ctrl.config.billing_overrides.insert(m.model.clone(), bm);
                                    changed = true;
                                }
                            }
                        });
                    ui.label(
                        RichText::new(format!(
                            "${:.2} in  ·  ${:.2} cached  ·  ${:.2} out",
                            m.rate.input_per_m, m.rate.cached_read_per_m, m.rate.output_per_m,
                        ))
                        .monospace()
                        .size(10.5)
                        .color(p.text),
                    );
                    badge(ui, m.rate_source.label(), p.muted, p).on_hover_text(format!(
                        "Matched pricing entry: {}",
                        m.matched_id
                    ));
                    if ui.small_button("Edit rate").clicked() {
                        ctrl.editing_model = Some(m.model.clone());
                        ctrl.edit_in_str = format!("{:.3}", m.rate.input_per_m);
                        ctrl.edit_cached_str = format!("{:.3}", m.rate.cached_read_per_m);
                        ctrl.edit_out_str = format!("{:.3}", m.rate.output_per_m);
                    }
                    ui.end_row();
                }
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
        ui.spacing_mut().item_spacing.x = 6.0;
        for (f, lbl) in [
            (CallFilter::All, "All"),
            (CallFilter::QuotaAnd429, "429 & Quotas"),
            (CallFilter::Failed, "Failed"),
            (CallFilter::Rejected, "Rejected"),
            (CallFilter::Cached, "Cache Hits"),
        ] {
            if scope_chip(ui, lbl, ctrl.call_filter == f, p) {
                ctrl.call_filter = f;
            }
        }
        ui.add_space(8.0);
        ui.add(
            egui::TextEdit::singleline(&mut ctrl.call_search)
                .hint_text("Search account, model, purpose, error…")
                .desired_width(335.0),
        );
    });
    ui.add_space(8.0);

    let q = ctrl.call_search.trim().to_ascii_lowercase();
    let filtered: Vec<&EnrichedCall> = r
        .recent_calls
        .iter()
        .filter(|c| match ctrl.call_filter {
            CallFilter::All => true,
            CallFilter::QuotaAnd429 => c.raw.is_rate_limit || c.raw.is_quota_error,
            CallFilter::Failed => c.raw.state == "provider_failed",
            CallFilter::Rejected => c.raw.state == "rejected" || c.raw.state == "probe_invalid",
            CallFilter::Cached => c.raw.cached_input_tokens > 0,
        })
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            c.account_display.to_ascii_lowercase().contains(&q)
                || c.raw.actor_label.to_ascii_lowercase().contains(&q)
                || c.raw.model.to_ascii_lowercase().contains(&q)
                || c.raw.work_title.to_ascii_lowercase().contains(&q)
                || c.raw.workspace_name.to_ascii_lowercase().contains(&q)
                || c.raw.invocation_id.to_ascii_lowercase().contains(&q)
                || c.raw
                    .error_message
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains(&q))
        })
        .collect();

    ui.label(
        RichText::new(format!(
            "Showing {} of {} matching invocations (newest first · UTC timestamps)",
            filtered.len().min(120),
            filtered.len()
        ))
        .size(11.0)
        .color(p.muted),
    );
    ui.add_space(4.0);

    for item in filtered.into_iter().take(120) {
        let c = &item.raw;
        let (st_label, st_tone) = if c.is_daily_free_limit {
            ("429 DAILY LIMIT", p.coral)
        } else if c.is_quota_error {
            ("QUOTA HIT", p.coral)
        } else if c.is_rate_limit {
            ("429 RATE LIMIT", p.amber)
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
                        ui.label(
                            RichText::new(format!(
                                "Billed {} · Market ~{}",
                                fmt_usd(item.actual_usd),
                                fmt_usd(item.market_equiv_usd)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.accent),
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
                        format!(
                            "{} cached [{:.0}%, saved {}]",
                            fmt_int(c.cached_input_tokens),
                            cache_pct,
                            fmt_usd(item.cache_savings_usd)
                        )
                    } else if c.cache_reported {
                        format!("{} cached [—]", fmt_int(c.cached_input_tokens))
                    } else {
                        "cache —".to_owned()
                    };
                    ui.label(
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
                                .color(p.coral),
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
                                .color(p.amber),
                        );
                    }
                }
            });
        ui.add_space(4.0);
    }
}
