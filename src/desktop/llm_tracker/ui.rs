//! Creative Studio Observatory UI for the Live LLM API Tracker & Multi-Billing Economics Console.
//!
//! Signature visual instruments:
//! 1. Radial Instrument Cluster (Token Observatory + 240° Prompt Cache Arc Dial + Spend/Value Bridge)
//! 2. Interactive 3-Column Sankey Flow Ribbon (`Account → Model → Purpose / Task`) with cubic Bézier curves
//! 3. Clickable Daily Activity Strip + Real-Date Chronological Usage & Cache Efficiency Timeline
//! 4. Dedicated `Accounts & Purposes` Ledger with inline account nicknaming and per-account purpose history
//! 5. Cloud GPU Cost-Crossover & Credit Runway Simulator (`Economics & Hosting`)
use super::{
    pricing::{BillingMode, RateCard, BENCHMARK_RATE_PRESETS, CLOUD_GPU_PRESETS},
    store::{
        fmt_relative_age, fmt_span, fmt_utc_date, fmt_utc_datetime, fmt_utc_datetime_sec,
        EnrichedCall, FlowGraph, FlowNode, MetricBucket, TimeWindow, TrackerRollup, TrackerScope,
    },
    BreakdownKind, CallFilter, TopBarSummary, TrackerAction, TrackerController, TrackerTab,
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

pub fn compact_f64_tokens(n: f64) -> String {
    if n >= 1e9 {
        format!("{:.2}B", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.2}M", n / 1e6)
    } else if n >= 1e3 {
        format!("{:.1}K", n / 1e3)
    } else {
        format!("{:.0}", n)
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
        .stroke(Stroke::new(0.8, tone.gamma_multiply(0.45)))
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
        .stroke(Stroke::new(1.0, p.border))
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
        if global_label {
            "API Tracker".to_owned()
        } else {
            "API · 0 tok".to_owned()
        }
    } else if compact {
        let prefix = if global_label { "API " } else { "" };
        format!(
            "{prefix}{} · ~{}",
            compact_tokens(summary.total_tokens),
            fmt_usd_short(summary.market_equiv_usd)
        )
    } else {
        let prefix = if global_label { "API · " } else { "" };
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
        Stroke::new(if has_alert { 1.1 } else { 0.85 }, border),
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

    let mut tip = format!(
        "Live LLM API Tracker ({} calls)\nTokens: {}\nActual paid: {}\nCommercial API market value: ~{}",
        fmt_int(summary.calls),
        fmt_int(summary.total_tokens),
        fmt_usd(summary.actual_usd),
        fmt_usd(summary.market_equiv_usd),
    );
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
            .stroke(Stroke::new(if selected { 1.1 } else { 0.8 }, stroke_col))
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0, 26.0));
            if ui
                .add(btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                ctrl.tab = tab_id;
            }
        }
    });

    ui.add_space(6.0);
    ui.painter().hline(
        ui.available_rect_before_wrap().x_range(),
        ui.cursor().top(),
        Stroke::new(1.0, p.hairline),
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
                    .stroke(Stroke::new(0.8, p.border))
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
                .stroke(Stroke::new(0.9, p.border))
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
                .stroke(Stroke::new(0.85, p.accent.gamma_multiply(0.5)))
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
                    .stroke(Stroke::new(0.85, p.purple))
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
                    .stroke(Stroke::new(0.85, p.teal))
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
            .stroke(Stroke::new(if selected { 1.0 } else { 0.75 }, border))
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
    if !active_alerts.is_empty() || r.openrouter_free.is_some() {
        show_quota_strip(ui, r, &active_alerts, has_workspace_context, p, actions);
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
        .stroke(Stroke::new(1.0, border))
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

            if let Some(or) = &r.openrouter_free {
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
    let ratio = t.cache_hit_ratio().unwrap_or(0.0);
    let tone = t.cache_hit_ratio().map(|v| cache_color(v, p)).unwrap_or(p.muted);
    let fresh = t.fresh_input_tokens();
    let reuse_str = if t.cached_input_tokens > 0 && fresh > 0 {
        format!("{:.2}× input reuse", t.input_tokens as f64 / fresh as f64)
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
                    .circle_stroke(center, radius + 5.0, Stroke::new(0.8, p.hairline));

                // Background track arc
                paint_arc(
                    ui.painter(),
                    center,
                    radius,
                    start_deg,
                    sweep_deg,
                    36,
                    Stroke::new(6.0, p.border.gamma_multiply(0.7)),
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
                        Stroke::new(6.0, tone),
                    );
                }
                // Center percentage readout
                let pct_txt = if t.input_tokens > 0 {
                    format!("{:.1}%", ratio * 100.0)
                } else {
                    "—".to_owned()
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
                    "HIT",
                    FontId::monospace(8.5),
                    p.muted,
                );
                resp.on_hover_text(format!(
                    "Prompt cache hit rate: {:.1}%\n{} cached tokens served out of {} total prompt tokens.\nEstimated commercial API savings from caching: {}",
                    ratio * 100.0,
                    fmt_int(t.cached_input_tokens),
                    fmt_int(t.input_tokens),
                    fmt_usd(t.cache_savings_usd),
                ));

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
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    let t = &r.total;
    let has_real_cloud = r
        .by_billing
        .get(&BillingMode::CloudSelfHosted)
        .is_some_and(|b| b.calls > 0);
    let (pill_text, pill_tone, footer_text) = if ctrl.config.cloud_hosting.enabled && has_real_cloud
    {
        let cs = &r.cloud_summary;
        let net_txt = format!("CLOUD NET {}", fmt_usd(cs.net_out_of_pocket_usd));
        let foot = format!(
            "Cloud GPU gross {} · {} credits left ({:.1}h runway)",
            fmt_usd(cs.gross_compute_usd),
            fmt_usd(cs.total_credits_remaining_usd),
            cs.runway_hours.unwrap_or(0.0)
        );
        (
            net_txt,
            if cs.net_out_of_pocket_usd <= 0.001 {
                p.green
            } else {
                p.blue
            },
            foot,
        )
    } else if let Some(sub) = r.subscription_roi.first() {
        let m_str = sub
            .value_multiplier
            .map(|m| format!("{m:.1}× ON {}/MO", fmt_usd_short(sub.monthly_usd)))
            .unwrap_or_else(|| "OAUTH PLAN".to_owned());
        let cloud_note = if ctrl.config.cloud_hosting.enabled {
            format!(
                " · Cloud sim {} gross ({} net)",
                fmt_usd(r.cloud_summary.gross_compute_usd),
                fmt_usd(r.cloud_summary.net_out_of_pocket_usd)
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
    } else if ctrl.config.cloud_hosting.enabled {
        let cs = &r.cloud_summary;
        let net_txt = format!("CLOUD SIM {}", fmt_usd(cs.net_out_of_pocket_usd));
        let foot = format!(
            "What-if Cloud GPU gross {} · {} credits left ({:.1}h runway)",
            fmt_usd(cs.gross_compute_usd),
            fmt_usd(cs.total_credits_remaining_usd),
            cs.runway_hours.unwrap_or(0.0)
        );
        (
            net_txt,
            if cs.net_out_of_pocket_usd <= 0.001 {
                p.green
            } else {
                p.blue
            },
            foot,
        )
    } else {
        let saved = t.saved_vs_market_usd();
        let foot = if t.total_tokens > 0 {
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
                    Stroke::new(1.5, p.accent.gamma_multiply(0.75)),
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
            Stroke::new(0.8, p.hairline),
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
            let cache_frac = if l.tokens > 0 {
                (l.cached_tokens as f32 / l.tokens as f32).clamp(0.0, 1.0)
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
            let cache_frac = if l.tokens > 0 {
                (l.cached_tokens as f32 / l.tokens as f32).clamp(0.0, 1.0)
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
            if node.tokens > 0 && node.cached_tokens > 0 {
                format!(
                    " ({:.0}% cached)",
                    (node.cached_tokens as f64 / node.tokens as f64) * 100.0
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
            if lit { 1.6 } else { 0.9 },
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
            if selected || hovered { 1.25 } else { 0.85 },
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
                            Stroke::new(1.25, p.accent)
                        } else if d.rate_limited > 0 {
                            Stroke::new(0.9, p.coral.gamma_multiply(0.55))
                        } else {
                            Stroke::new(0.8, p.border)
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
                Stroke::new(0.6, p.hairline.gamma_multiply(0.75)),
            );
        }
        ui.painter().hline(
            rect.x_range(),
            base_y,
            Stroke::new(0.8, p.border.gamma_multiply(0.7)),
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
                    Stroke::new(1.0, p.accent.gamma_multiply(0.65)),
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
                .add(Shape::line(cache_pts, Stroke::new(1.75, p.green)));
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
        if ctrl.config.cloud_hosting.enabled {
            rows.push((
                "Cloud GPU gross",
                r.cloud_summary.gross_compute_usd,
                p.blue,
                format!(
                    "{:.1}h × {}/hr ({})",
                    r.cloud_summary.effective_hours,
                    fmt_usd(ctrl.config.cloud_hosting.hourly_usd),
                    ctrl.config.cloud_hosting.instance_label
                ),
            ));
            rows.push((
                "Cloud net out-of-pocket",
                r.cloud_summary.net_out_of_pocket_usd,
                p.teal,
                format!(
                    "After {} claimed + {} purchased credits",
                    fmt_usd(r.cloud_summary.claimed_credits_used_usd),
                    fmt_usd(r.cloud_summary.purchased_credits_used_usd)
                ),
            ));
        } else if ctrl.config.local_hosting.enabled {
            rows.push((
                "Local GPU power/hw",
                r.local_summary.estimated_power_usd,
                p.teal,
                format!(
                    "{:.1}h × {}/hr ({})",
                    r.local_summary.effective_hours,
                    fmt_usd(ctrl.config.local_hosting.hourly_power_usd),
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
        if let Some(sub) = r.subscription_roi.first() {
            let m_txt = sub
                .value_multiplier
                .map(|m| format!("{m:.1}× market value"))
                .unwrap_or_else(|| "active".to_owned());
            ui.label(
                RichText::new(format!(
                    "OAuth plan: {} ({}/mo) · {m_txt}",
                    sub.plan_label,
                    fmt_usd_short(sub.monthly_usd)
                ))
                .size(10.5)
                .color(p.purple),
            );
        }
        if ctrl.config.cloud_hosting.enabled {
            ui.label(
                RichText::new(format!(
                    "Cloud GPU simulator: {} ({}/hr · {} credits left)",
                    ctrl.config.cloud_hosting.instance_label,
                    fmt_usd(ctrl.config.cloud_hosting.hourly_usd),
                    fmt_usd(r.cloud_summary.total_credits_remaining_usd)
                ))
                .size(10.5)
                .color(p.blue),
            );
        } else if ctrl.config.local_hosting.enabled {
            ui.label(
                RichText::new(format!(
                    "Local rig: {} ({}/hr · est. power {})",
                    ctrl.config.local_hosting.hardware_label,
                    fmt_usd(ctrl.config.local_hosting.hourly_power_usd),
                    fmt_usd(r.local_summary.estimated_power_usd)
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
                if is_filtered { 1.3 } else { 1.0 },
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
                                .stroke(Stroke::new(0.8, p.border))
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
                                    .stroke(Stroke::new(0.8, p.border))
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
                        .stroke(Stroke::new(0.8, p.hairline))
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
                            0.8,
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
                        .stroke(Stroke::new(0.8, p.hairline))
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
                        .stroke(Stroke::new(0.8, p.hairline))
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
                            0.8,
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
                for prov in &r.providers {
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(
                            0.85,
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
                                            "{} tok · Billed {} · Market ~{}",
                                            compact_tokens(prov.metrics.total_tokens),
                                            fmt_usd(prov.metrics.actual_billed_usd),
                                            fmt_usd(prov.metrics.market_equiv_usd)
                                        ))
                                        .monospace()
                                        .size(11.0)
                                        .color(p.accent),
                                    );
                                });
                            });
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

// ───────────────────────────── Tab 4: Economics & Hosting (+ Cost-Crossover Curve!) ─────────────────────────────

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

    // ── Section 1: Cloud Self-Hosted GPU Instance, Credits & Cost-Crossover Curve ──
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Cloud Self-Hosted LLM — Instance Hours, Credits & Break-Even Curve")
                    .strong()
                    .size(13.5)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .checkbox(
                        &mut ctrl.config.cloud_hosting.enabled,
                        "Include in Observatory KPIs",
                    )
                    .changed()
                {
                    changed = true;
                }
            });
        });
        ui.label(
            RichText::new(
                "Model renting your own cloud GPU instance (RunPod, Lambda, AWS, GCP): actual compute hours × hourly rate, claimed free credits vs. purchased credits, credit runway, and a live break-even curve vs. commercial token-billed APIs.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.label(RichText::new("Presets:").size(11.0).color(p.muted));
            for &(name, hr_usd, tok_s) in CLOUD_GPU_PRESETS {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("{name} (${hr_usd:.2}/h)")).size(10.5),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75, p.border))
                        .corner_radius(CornerRadius::same(6)),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    ctrl.config.cloud_hosting.instance_label = name.to_owned();
                    ctrl.config.cloud_hosting.hourly_usd = hr_usd;
                    ctrl.config.cloud_hosting.throughput_tok_per_sec = tok_s;
                    ctrl.config.cloud_hosting.enabled = true;
                    changed = true;
                }
            }
        });
        ui.add_space(8.0);

        egui::Grid::new("cloud-econ-grid")
            .num_columns(4)
            .spacing(vec2(14.0, 6.0))
            .show(ui, |ui| {
                ui.label(RichText::new("Instance").size(11.0).color(p.muted));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut ctrl.config.cloud_hosting.instance_label)
                            .desired_width(248.0),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.label(RichText::new("Rate ($/hr)").size(11.0).color(p.muted));
                if ui
                    .add(
                        egui::DragValue::new(&mut ctrl.config.cloud_hosting.hourly_usd)
                            .speed(0.05)
                            .range(0.0..=500.0)
                            .prefix("$")
                            .suffix("/hr")
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.end_row();

                ui.label(RichText::new("Instance Hours").size(11.0).color(p.muted));
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            !ctrl.config.cloud_hosting.use_manual_hours,
                            format!("Auto ({:.2}h)", r.active_runtime_hours),
                        )
                        .clicked()
                    {
                        ctrl.config.cloud_hosting.use_manual_hours = false;
                        changed = true;
                    }
                    if ui
                        .selectable_label(ctrl.config.cloud_hosting.use_manual_hours, "Manual")
                        .clicked()
                    {
                        ctrl.config.cloud_hosting.use_manual_hours = true;
                        changed = true;
                    }
                    if ctrl.config.cloud_hosting.use_manual_hours
                        && ui
                            .add(
                                egui::DragValue::new(&mut ctrl.config.cloud_hosting.manual_hours)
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
                ui.label(RichText::new("Decode tok/s").size(11.0).color(p.muted));
                if ui
                    .add(
                        egui::DragValue::new(
                            &mut ctrl.config.cloud_hosting.throughput_tok_per_sec,
                        )
                        .speed(5.0)
                        .range(1.0..=50_000.0)
                        .suffix(" out/s")
                        .fixed_decimals(0),
                    )
                    .on_hover_text(
                        "Sustained output decode tokens/sec (prefill modeled at ~20× decode speed)",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.end_row();

                ui.label(RichText::new("Claimed Credits (Free)").size(11.0).color(p.green));
                if ui
                    .add(
                        egui::DragValue::new(&mut ctrl.config.cloud_hosting.claimed_credits_usd)
                            .speed(1.0)
                            .range(0.0..=1_000_000.0)
                            .prefix("$")
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.label(RichText::new("Purchased Credits").size(11.0).color(p.blue));
                if ui
                    .add(
                        egui::DragValue::new(&mut ctrl.config.cloud_hosting.purchased_credits_usd)
                            .speed(1.0)
                            .range(0.0..=1_000_000.0)
                            .prefix("$")
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.end_row();
            });

        ui.add_space(10.0);

        // Credit Burn & Runway Bar
        let cs = &r.cloud_summary;
        let total_pool = (ctrl.config.cloud_hosting.claimed_credits_usd.max(0.0)
            + ctrl.config.cloud_hosting.purchased_credits_usd.max(0.0))
        .max(cs.gross_compute_usd)
        .max(0.01);

        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Credit Burn & Runway")
                    .strong()
                    .size(11.5)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let runway_txt = match cs.runway_hours {
                    Some(hrs) => format!(
                        "{} credits left · ~{hrs:.1}h runway",
                        fmt_usd(cs.total_credits_remaining_usd)
                    ),
                    None => format!("{} credits left", fmt_usd(cs.total_credits_remaining_usd)),
                };
                badge(
                    ui,
                    &runway_txt,
                    if cs.total_credits_remaining_usd > 0.0 {
                        p.green
                    } else {
                        p.coral
                    },
                    p,
                );
            });
        });
        ui.add_space(4.0);
        let bw = ui.available_width().max(80.0);
        let (bar_rect, _) = ui.allocate_exact_size(vec2(bw, 14.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(5), p.plinth);
        // Subtle background zones showing Claimed Free pool vs Purchased pool capacity
        let claimed_pool = ctrl.config.cloud_hosting.claimed_credits_usd.max(0.0);
        let purchased_pool = ctrl.config.cloud_hosting.purchased_credits_usd.max(0.0);
        let claimed_end_x = bar_rect.left()
            + ((claimed_pool / total_pool).clamp(0.0, 1.0) as f32) * bar_rect.width();
        let purch_end_x = bar_rect.left()
            + (((claimed_pool + purchased_pool) / total_pool).clamp(0.0, 1.0) as f32)
                * bar_rect.width();
        if claimed_pool > 0.0 {
            ui.painter().rect_filled(
                Rect::from_min_max(bar_rect.min, pos2(claimed_end_x, bar_rect.bottom())),
                CornerRadius::same(4),
                p.green.gamma_multiply(if p.dark { 0.14 } else { 0.12 }),
            );
        }
        if purchased_pool > 0.0 {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    pos2(claimed_end_x, bar_rect.top()),
                    pos2(purch_end_x, bar_rect.bottom()),
                ),
                CornerRadius::same(4),
                p.blue.gamma_multiply(if p.dark { 0.14 } else { 0.12 }),
            );
        }
        let mut x = bar_rect.left();
        for (amount, col) in [
            (cs.claimed_credits_used_usd, p.green),
            (cs.purchased_credits_used_usd, p.blue),
            (cs.net_out_of_pocket_usd, p.coral),
        ] {
            if amount > 0.0 {
                let seg_w = ((amount / total_pool) * bar_rect.width() as f64).max(2.0) as f32;
                let end_x = (x + seg_w).min(bar_rect.right());
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(x, bar_rect.top()), pos2(end_x, bar_rect.bottom())),
                    CornerRadius::same(3),
                    col,
                );
                x = end_x;
            }
        }
        // Crisp divider tick between Claimed Free credits and Purchased credits
        if claimed_pool > 0.0 && purchased_pool > 0.0 {
            ui.painter().line_segment(
                [
                    pos2(claimed_end_x, bar_rect.top() - 1.0),
                    pos2(claimed_end_x, bar_rect.bottom() + 1.0),
                ],
                Stroke::new(1.2, p.border),
            );
        }
        ui.painter().rect_stroke(
            bar_rect,
            CornerRadius::same(5),
            Stroke::new(0.8, p.hairline),
            StrokeKind::Inside,
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            legend_dot(
                ui,
                &format!(
                    "Claimed used {} ({} left)",
                    fmt_usd(cs.claimed_credits_used_usd),
                    fmt_usd(cs.claimed_credits_remaining_usd)
                ),
                p.green,
                p,
            );
            legend_dot(
                ui,
                &format!(
                    "Purchased used {} ({} left)",
                    fmt_usd(cs.purchased_credits_used_usd),
                    fmt_usd(cs.purchased_credits_remaining_usd)
                ),
                p.blue,
                p,
            );
            legend_dot(
                ui,
                &format!("Net cash out-of-pocket {}", fmt_usd(cs.net_out_of_pocket_usd)),
                p.coral,
                p,
            );
        });

        ui.add_space(10.0);

        // SIGNATURE VISUAL #5: Live Cloud GPU vs Commercial API Cost-Crossover Curve!
        paint_cost_crossover_curve(ui, cs, p);

        ui.add_space(10.0);
        let verdict_good = cs.self_host_vs_api_delta_usd >= 0.0;
        let verdict_title = if verdict_good {
            "SELF-HOSTING ADVANTAGE"
        } else {
            "API CHEAPER AT THIS VOLUME"
        };
        let verdict_val = format!(
            "{}{}",
            if verdict_good { "+" } else { "" },
            fmt_usd(cs.self_host_vs_api_delta_usd)
        );
        let be_sub = cs
            .breakeven_utilization_pct
            .map(|b| format!("Break-even util: {b:.1}% (now {:.1}%)", cs.utilization_pct))
            .unwrap_or_else(|| "Set rate > $0 to model".to_owned());

        let tiles = [
            (
                "GROSS COMPUTE COST",
                fmt_usd(cs.gross_compute_usd),
                format!(
                    "{:.2}h × {}/h · Net cash {}",
                    cs.effective_hours,
                    fmt_usd(ctrl.config.cloud_hosting.hourly_usd),
                    fmt_usd(cs.net_out_of_pocket_usd)
                ),
                p.blue,
            ),
            (
                "EFFECTIVE $/1M TOKENS",
                cs.effective_usd_per_m_tokens
                    .map(fmt_usd)
                    .unwrap_or_else(|| "—".to_owned()),
                format!(
                    "Observed {} tok across window",
                    compact_tokens(r.total.total_tokens)
                ),
                p.amber,
            ),
            (
                verdict_title,
                verdict_val,
                be_sub,
                if verdict_good { p.green } else { p.amber },
            ),
            (
                "HYPOTHETICAL CAPACITY",
                format!("{} tok", compact_f64_tokens(cs.hypothetical_capacity_tokens)),
                format!(
                    "~{} API equiv @ 100% ({:.1}% used)",
                    fmt_usd(cs.hypothetical_capacity_api_value_usd),
                    cs.utilization_pct
                ),
                p.purple,
            ),
        ];
        ui.columns(4, |cols| {
            for (col, (k, v, sub, tone)) in cols.iter_mut().zip(tiles) {
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8, p.hairline))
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
    });

    ui.add_space(10.0);

    // ── Section 2: Subscription / OAuth ROI + Local Self-Hosted Side-by-Side ──
    let wide = ui.available_width() >= 780.0;
    if wide {
        ui.columns(2, |cols| {
            if show_subscription_card(&mut cols[0], ctrl, r, p) {
                changed = true;
            }
            if show_local_hosting_card(&mut cols[1], ctrl, r, p) {
                changed = true;
            }
        });
    } else {
        if show_subscription_card(ui, ctrl, r, p) {
            changed = true;
        }
        ui.add_space(8.0);
        if show_local_hosting_card(ui, ctrl, r, p) {
            changed = true;
        }
    }

    ui.add_space(10.0);

    // ── Section 3: Model Market Rate Cards & Billing-Mode Overrides ──
    if show_rate_cards_section(ui, ctrl, r, p) {
        changed = true;
    }

    if changed {
        ctrl.save_config();
        ctrl.recompute();
    }
}

fn paint_cost_crossover_curve(
    ui: &mut Ui,
    cs: &super::pricing::CloudEconomicsSummary,
    p: theme::Palette,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Cost-Crossover Curve  ·  Cloud GPU vs. Commercial Token API (0% → 100% GPU Utilization)")
                .strong()
                .size(11.5)
                .color(p.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            legend_dot(ui, "Current workload", p.green, p);
            legend_dot(ui, "Cloud GPU gross", p.blue, p);
            legend_dot(ui, "Commercial API", p.accent, p);
        });
    });
    ui.add_space(4.0);

    let cw = ui.available_width().max(200.0);
    let ch = 104.0;
    let (rect, _) = ui.allocate_exact_size(vec2(cw, ch), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), p.plinth);

    let pad_l = 48.0_f32;
    let pad_r = 16.0_f32;
    let pad_t = 12.0_f32;
    let pad_b = 20.0_f32;
    let plot = Rect::from_min_max(
        pos2(rect.left() + pad_l, rect.top() + pad_t),
        pos2(rect.right() - pad_r, rect.bottom() - pad_b),
    );
    let max_y = cs
        .hypothetical_capacity_api_value_usd
        .max(cs.gross_compute_usd * 1.25)
        .max(1.0);

    let y_of = |usd: f64| -> f32 {
        let frac = (usd / max_y).clamp(0.0, 1.0) as f32;
        plot.bottom() - frac * plot.height()
    };
    let x_of = |pct: f64| -> f32 {
        let frac = (pct / 100.0).clamp(0.0, 1.0) as f32;
        plot.left() + frac * plot.width()
    };

    // Grid & Y labels
    ui.painter().hline(
        plot.x_range(),
        plot.bottom(),
        Stroke::new(0.8, p.border),
    );
    ui.painter().hline(
        plot.x_range(),
        plot.center().y,
        Stroke::new(0.6, p.hairline),
    );
    ui.painter().text(
        pos2(plot.left() - 6.0, plot.top()),
        Align2::RIGHT_CENTER,
        fmt_usd_short(max_y),
        FontId::monospace(9.0),
        p.muted,
    );
    ui.painter().text(
        pos2(plot.left() - 6.0, plot.bottom()),
        Align2::RIGHT_CENTER,
        "$0",
        FontId::monospace(9.0),
        p.muted,
    );
    for pct in [0, 25, 50, 75, 100] {
        ui.painter().text(
            pos2(x_of(pct as f64), rect.bottom() - 9.0),
            Align2::CENTER_CENTER,
            format!("{pct}%"),
            FontId::monospace(9.0),
            p.muted,
        );
    }

    // Shaded translucent emerald "Self-hosting savings zone" to the right of Break-even!
    let gpu_y = y_of(cs.gross_compute_usd);
    let api_100_y = y_of(cs.hypothetical_capacity_api_value_usd);
    if let Some(be) = cs.breakeven_utilization_pct.filter(|&b| b > 0.0 && b < 100.0) {
        let bx = x_of(be);
        if cs.hypothetical_capacity_api_value_usd > cs.gross_compute_usd {
            ui.painter().add(Shape::convex_polygon(
                vec![
                    pos2(bx, gpu_y),
                    pos2(plot.right(), api_100_y),
                    pos2(plot.right(), gpu_y),
                ],
                p.green.gamma_multiply(if p.dark { 0.11 } else { 0.10 }),
                Stroke::NONE,
            ));
        }
    }

    // Commercial API sloping line: $0 at 0% -> hypothetical_capacity_api_value_usd at 100%
    ui.painter().line_segment(
        [pos2(x_of(0.0), y_of(0.0)), pos2(x_of(100.0), api_100_y)],
        Stroke::new(2.0, p.accent),
    );

    // Cloud GPU flat gross line + crisp right-edge readout
    ui.painter().line_segment(
        [pos2(plot.left(), gpu_y), pos2(plot.right(), gpu_y)],
        Stroke::new(2.0, p.blue),
    );
    ui.painter().text(
        pos2(plot.right() - 4.0, (gpu_y - 8.0).max(plot.top() + 8.0)),
        Align2::RIGHT_CENTER,
        format!("{} GPU", fmt_usd_short(cs.gross_compute_usd)),
        FontId::monospace(8.5),
        p.blue,
    );

    // Break-even vertical marker
    if let Some(be) = cs.breakeven_utilization_pct.filter(|&b| b > 0.0 && b <= 100.0) {
        let bx = x_of(be);
        ui.painter().line_segment(
            [pos2(bx, plot.top()), pos2(bx, plot.bottom())],
            Stroke::new(1.0, p.amber.gamma_multiply(0.8)),
        );
        ui.painter().text(
            pos2((bx + 4.0).min(plot.right() - 78.0), plot.top() + 7.0),
            Align2::LEFT_CENTER,
            format!("Break-even {be:.1}%"),
            FontId::monospace(9.0),
            p.amber,
        );
    }

    // Current workload glowing marker + non-overlapping pill callout cleanly offset above/below the line
    let cur_x = x_of(cs.utilization_pct.clamp(0.0, 100.0));
    let cur_api_usd = (cs.utilization_pct.clamp(0.0, 100.0) / 100.0)
        * cs.hypothetical_capacity_api_value_usd;
    let cur_y = y_of(cur_api_usd);
    ui.painter()
        .circle_filled(pos2(cur_x, cur_y), 7.5, p.green.gamma_multiply(0.25));
    ui.painter()
        .circle_filled(pos2(cur_x, cur_y), 4.0, p.green);

    let now_txt = format!("Now ({:.1}%)", cs.utilization_pct);
    let galley = ui
        .painter()
        .layout_no_wrap(now_txt, FontId::monospace(9.5), p.green);
    let pill_pad = vec2(6.0, 2.0);
    let pill_sz = galley.size() + pill_pad * 2.0;
    let pill_cx = if cs.utilization_pct > 75.0 {
        (cur_x - pill_sz.x * 0.5 - 6.0).max(plot.left() + pill_sz.x * 0.5 + 4.0)
    } else {
        (cur_x + pill_sz.x * 0.5 + 6.0).min(plot.right() - pill_sz.x * 0.5 - 4.0)
    };
    // Place pill cleanly below the API line when near the top of the plot so it never overlaps the slope!
    let pill_cy = if cur_y < plot.top() + 26.0 {
        (cur_y + 15.0).min(gpu_y - 12.0).max(cur_y + 12.0)
    } else {
        (cur_y - 15.0).max(plot.top() + 9.0)
    };
    let pill_rect = Rect::from_center_size(pos2(pill_cx, pill_cy), pill_sz);
    ui.painter().rect(
        pill_rect,
        CornerRadius::same(5),
        p.panel.lerp_to_gamma(p.green, if p.dark { 0.16 } else { 0.10 }),
        Stroke::new(0.8, p.green.gamma_multiply(0.65)),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(
            pill_rect.left() + pill_pad.x,
            pill_rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        p.green,
    );
}

fn show_subscription_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Subscription / OAuth API Value")
                .strong()
                .size(13.0)
                .color(p.text),
        );
        ui.label(
            RichText::new(
                "Compare flat monthly OAuth plans (e.g., ChatGPT Plus $20 / Pro $200) against the commercial API price of the exact tokens consumed.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(6.0);

        let keys: Vec<String> = ctrl.config.subscription_plans.keys().cloned().collect();
        for key in keys {
            if let Some(plan) = ctrl.config.subscription_plans.get_mut(&key) {
                ui.horizontal_wrapped(|ui| {
                    if ui.checkbox(&mut plan.enabled, "").changed() {
                        changed = true;
                    }
                    ui.label(RichText::new(&key).strong().size(11.5).color(p.text));
                    if ui
                        .add(
                            egui::DragValue::new(&mut plan.monthly_usd)
                                .speed(1.0)
                                .range(0.0..=5000.0)
                                .prefix("$")
                                .suffix("/mo")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if ui.small_button("$20").clicked() {
                        plan.monthly_usd = 20.0;
                        changed = true;
                    }
                    if ui.small_button("$200").clicked() {
                        plan.monthly_usd = 200.0;
                        changed = true;
                    }
                });
            }
        }

        ui.add_space(6.0);
        if r.subscription_roi.is_empty() {
            ui.label(
                RichText::new("No OAuth subscription calls in the current scope/window (switch to Global to view ChatGPT OAuth workspaces).")
                    .size(11.0)
                    .color(p.muted),
            );
        } else {
            for row in &r.subscription_roi {
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.8, p.purple.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&row.account_display)
                                    .strong()
                                    .size(12.0)
                                    .color(p.text),
                            );
                            if let Some(m) = row.value_multiplier {
                                badge(ui, &format!("{m:.2}× plan value"), p.purple, p);
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} tok · Market API equiv ~{} vs {}/mo plan{}",
                                compact_tokens(row.tokens),
                                fmt_usd(row.market_equiv_usd),
                                fmt_usd_short(row.monthly_usd),
                                row.effective_usd_per_m
                                    .map(|e| format!(" · Effective {}/1M tok", fmt_usd(e)))
                                    .unwrap_or_default()
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.muted),
                        );
                    });
                ui.add_space(4.0);
            }
        }
    });
    changed
}

fn show_local_hosting_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Local Self-Hosted LLM Economics")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .checkbox(&mut ctrl.config.local_hosting.enabled, "Enable")
                    .changed()
                {
                    changed = true;
                }
            });
        });
        ui.label(
            RichText::new(
                "Track local machine inference (Ollama / vLLM / llama.cpp): electricity & hardware amortization vs. hypothetical cloud API spend.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Rig:").size(11.0).color(p.muted));
            if ui
                .add(
                    egui::TextEdit::singleline(&mut ctrl.config.local_hosting.hardware_label)
                        .desired_width(185.0),
                )
                .changed()
            {
                changed = true;
            }
            ui.label(RichText::new("Power/HW:").size(11.0).color(p.muted));
            if ui
                .add(
                    egui::DragValue::new(&mut ctrl.config.local_hosting.hourly_power_usd)
                        .speed(0.01)
                        .range(0.0..=50.0)
                        .prefix("$")
                        .suffix("/hr")
                        .fixed_decimals(2),
                )
                .changed()
            {
                changed = true;
            }
        });
        ui.add_space(6.0);
        let ls = &r.local_summary;
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(0.8, p.teal.gamma_multiply(0.4)))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "Est. local power/hw: {} ({:.2}h) · Hypothetical cloud API: ~{}",
                        fmt_usd(ls.estimated_power_usd),
                        ls.effective_hours,
                        fmt_usd(ls.hypothetical_api_usd)
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.text),
                );
                ui.label(
                    RichText::new(format!(
                        "Net local savings vs API: {}{} · Est. decode capacity: {} tok",
                        if ls.savings_vs_api_usd >= 0.0 { "+" } else { "" },
                        fmt_usd(ls.savings_vs_api_usd),
                        compact_f64_tokens(ls.hypothetical_capacity_tokens)
                    ))
                    .size(11.0)
                    .strong()
                    .color(if ls.savings_vs_api_usd >= 0.0 {
                        p.green
                    } else {
                        p.amber
                    }),
                );
            });
    });
    changed
}

fn show_rate_cards_section(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    section_card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Market Benchmark & Per-Model Billing / Rate Overrides")
                .strong()
                .size(13.0)
                .color(p.text),
        );
        ui.label(
            RichText::new(
                "Used to compute hypothetical API cost for free models, OAuth subscriptions, local LLMs, or custom deployments. Live OpenRouter catalogue rates apply automatically when available.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Fallback benchmark:").size(11.0).color(p.muted));
            for &(label, inp, cac, out) in BENCHMARK_RATE_PRESETS {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("{label} (${inp:.2}/${out:.2})")).size(10.5),
                        )
                        .fill(p.field)
                        .stroke(Stroke::new(0.75, p.border))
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
        ui.add_space(6.0);

        if let Some(editing) = ctrl.editing_model.clone() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(Stroke::new(1.0, p.accent))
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
                        ui.label("In $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_in_str).desired_width(60.0),
                        );
                        ui.label("Cached $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_cached_str)
                                .desired_width(60.0),
                        );
                        ui.label("Out $:");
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
            ui.add_space(6.0);
        }

        if r.models.len() > 3 {
            ui.add(
                egui::TextEdit::singleline(&mut ctrl.model_search)
                    .hint_text("Filter models…")
                    .desired_width(220.0),
            );
            ui.add_space(5.0);
        }
        let mq = ctrl.model_search.trim().to_ascii_lowercase();

        for m in &r.models {
            if !mq.is_empty() && !m.model.to_ascii_lowercase().contains(&mq) {
                continue;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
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
                    .width(155.0)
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
                        "${:.2} / ${:.2} / ${:.2} ({})",
                        m.rate.input_per_m,
                        m.rate.cached_read_per_m,
                        m.rate.output_per_m,
                        m.rate_source.label()
                    ))
                    .monospace()
                    .size(10.5)
                    .color(p.muted),
                );
                if ui.small_button("Edit rate").clicked() {
                    ctrl.editing_model = Some(m.model.clone());
                    ctrl.edit_in_str = format!("{:.3}", m.rate.input_per_m);
                    ctrl.edit_cached_str = format!("{:.3}", m.rate.cached_read_per_m);
                    ctrl.edit_out_str = format!("{:.3}", m.rate.output_per_m);
                }
            });
            ui.add_space(3.0);
        }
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
                0.8,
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
                    ui.label(
                        RichText::new(format!(
                            "· {}{effort_part} · {}",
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
                    let cache_pct = if c.input_tokens > 0 {
                        (c.cached_input_tokens as f64 / c.input_tokens as f64) * 100.0
                    } else {
                        0.0
                    };
                    ui.label(
                        RichText::new(format!(
                            "Tokens: {} total ({} in · {} cached [{:.0}%, saved {}] · {} out · {} reas)  [{}]",
                            fmt_int(c.total_tokens),
                            fmt_int(c.input_tokens),
                            fmt_int(c.cached_input_tokens),
                            cache_pct,
                            fmt_usd(item.cache_savings_usd),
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
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "HTTP {} · {err}",
                                c.http_status
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| "?".into())
                            ))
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
