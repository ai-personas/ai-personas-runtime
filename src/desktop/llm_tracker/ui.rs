//! Visual components for the Live LLM API Tracker & Multi-Billing Economics Console.
use super::{
    pricing::{
        BillingMode, RateCard, BENCHMARK_RATE_PRESETS, CLOUD_GPU_PRESETS,
    },
    store::{EnrichedCall, MetricBucket, TimeWindow, TrackerRollup, TrackerScope},
    BreakdownKind, CallFilter, TopBarSummary, TrackerAction, TrackerController, TrackerTab,
};
use crate::desktop::theme;
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, TextWrapMode, Ui,
};
use std::path::PathBuf;

// ───────────────────────────── Formatting helpers ─────────────────────────────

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
    } else if abs >= 1.0 {
        format!("{sign}${abs:.2}")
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

fn section_card(_ui: &mut Ui, p: theme::Palette) -> egui::Frame {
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

// ───────────────────────────── Always-visible Top Bar Pill ─────────────────────────────

/// Compact live telemetry + quota status pill for the Stage top bar or Workspace Library bar.
/// Returns `true` when clicked to open the LLM API Tracker console.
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
        p.panel.lerp_to_gamma(p.coral, if dark { 0.22 } else { 0.14 })
    } else if summary.has_data {
        p.panel.lerp_to_gamma(p.teal, if dark { 0.10 } else { 0.07 })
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

    let galley = ui.painter().layout_no_wrap(
        text,
        FontId::monospace(11.0),
        ink,
    );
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
    let dot_col = if has_alert { p.coral } else { tone };
    ui.painter().circle_filled(dot_c, 3.5, dot_col);
    ui.painter().galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );

    let mut tip = format!(
        "Live LLM API Tracker ({} calls)\nTokens: {}\nActual billed: {}\nMarket API equivalent: ~{}",
        fmt_int(summary.calls),
        fmt_int(summary.total_tokens),
        fmt_usd(summary.actual_usd),
        fmt_usd(summary.market_equiv_usd),
    );
    if let Some(pct) = summary.cache_hit_pct {
        tip.push_str(&format!("\nPrompt cache hit: {pct:.1}%"));
    }
    if let Some((used, cap, hit)) = summary.free_reqs_today {
        tip.push_str(&format!(
            "\nOpenRouter free tier today (UTC): {used}/{cap}{}",
            if hit { " — DAILY LIMIT REACHED" } else { "" }
        ));
    }
    if let Some(alert) = &summary.active_quota_alert {
        let prov = summary
            .active_quota_provider
            .as_deref()
            .unwrap_or("Provider");
        tip.push_str(&format!("\n\n⚠ ACTIVE QUOTA ALERT ({prov}):\n{alert}"));
    }
    tip.push_str("\n\nClick to open LLM API Tracker & Economics Console");

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

// ───────────────────────────── Full Console UI ─────────────────────────────

/// Render the full LLM API Tracker & Economics Console inside a sheet, window, or central panel.
/// Returns `(actions, show_audit_tab)`. When `show_audit_tab` is true, the caller should render
/// the workspace's deep receipt audit / storage panel immediately below.
pub fn show_console(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    has_workspace_context: bool,
    has_audit_tab: bool,
) -> (Vec<TrackerAction>, bool) {
    let p = theme::palette(ui);
    let mut actions = Vec::new();

    // 1. Top Control Ribbon: Scope + Time Window + Catalog status + Refresh
    show_control_ribbon(ui, ctrl, has_workspace_context, p, &mut actions);
    ui.add_space(6.0);

    // 2. Navigation Tabs
    let quota_incident_count = ctrl
        .rollup
        .as_ref()
        .map(|r| r.total.rate_limited_429.max(r.total.quota_hits))
        .unwrap_or(0);
    let active_quota_now = ctrl
        .rollup
        .as_ref()
        .is_some_and(|r| r.quota_alerts.iter().any(|a| a.active_now));

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let tabs: &[(TrackerTab, &str)] = if has_workspace_context && has_audit_tab {
            &[
                (TrackerTab::Overview, "Overview"),
                (TrackerTab::Breakdown, "Breakdown"),
                (TrackerTab::Economics, "Economics & Hosting"),
                (TrackerTab::Calls, "Calls & Quotas"),
                (TrackerTab::Audit, "Receipt Audit & Storage"),
            ]
        } else {
            &[
                (TrackerTab::Overview, "Overview"),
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
                p.panel.lerp_to_gamma(p.accent, if p.dark { 0.22 } else { 0.14 })
            } else {
                p.field
            };
            let stroke_col = if selected { p.accent } else { p.border };
            let fg = if selected {
                p.ink_on(p.accent, fill)
            } else {
                p.muted
            };
            let full_label = if tab_id == TrackerTab::Calls && quota_incident_count > 0 {
                format!("{label} ({quota_incident_count} · 429)")
            } else {
                label.to_owned()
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

    // 3. Body
    if ctrl.tab == TrackerTab::Audit {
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
                    show_overview_tab(ui, ctrl, &rollup, has_workspace_context, p, &mut actions);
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

        // Scope selector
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

            // Inline task picker when in Task scope and workspace has multiple tasks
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

        // Time window chips
        for &w in &TimeWindow::ALL {
            if scope_chip(ui, w.label(), ctrl.window == w, p) && ctrl.window != w {
                ctrl.window = w;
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
                let conn_btn =
                    egui::Button::new(RichText::new("Provider settings").size(11.5).color(p.accent))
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
            badge(ui, &cat_text, if cat_count > 0 { p.teal } else { p.muted }, p)
                .on_hover_text("Market API pricing source used for hypothetical / inferred API equivalent cost.");
        });
    });
}

fn scope_chip(ui: &mut Ui, label: &str, selected: bool, p: theme::Palette) -> bool {
    let fill = if selected {
        p.selection
    } else {
        p.field
    };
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

// ───────────────────────────── Tab 1: Overview ─────────────────────────────

fn show_overview_tab(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    has_workspace_context: bool,
    p: theme::Palette,
    actions: &mut Vec<TrackerAction>,
) {
    // A. Live Provider Quota / Rate-Limit Banner & OpenRouter Free-Tier Gauge
    let active_alerts: Vec<_> = r.quota_alerts.iter().filter(|a| a.active_now).collect();
    if !active_alerts.is_empty() || r.openrouter_free.is_some() {
        show_quota_strip(ui, r, &active_alerts, has_workspace_context, p, actions);
        ui.add_space(10.0);
    }

    // B. 5 Hero KPI Cards
    show_hero_kpis(ui, ctrl, r, p);
    ui.add_space(10.0);

    // C. Dual Visual Analytics Row: Token Composition + Actual vs Hypothetical Economics
    let wide = ui.available_width() >= 820.0;
    if wide {
        ui.columns(2, |cols| {
            show_token_composition_card(&mut cols[0], &r.total, r.active_runtime_hours, p);
            show_economics_comparison_card(&mut cols[1], ctrl, r, p);
        });
    } else {
        show_token_composition_card(ui, &r.total, r.active_runtime_hours, p);
        ui.add_space(8.0);
        show_economics_comparison_card(ui, ctrl, r, p);
    }
    ui.add_space(10.0);

    // D. Chronological Volume & Cache-Efficiency Timeline Chart
    show_activity_timeline_card(ui, r, p);
    ui.add_space(10.0);

    // E. Billing Mode Breakdown Strip
    show_billing_mix_card(ui, ctrl, r, p);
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
        p.panel.lerp_to_gamma(p.coral, if p.dark { 0.14 } else { 0.09 })
    } else {
        p.panel.lerp_to_gamma(p.teal, if p.dark { 0.07 } else { 0.05 })
    };
    let border = if has_active {
        p.coral.gamma_multiply(0.65)
    } else {
        p.border
    };

    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            for alert in active_alerts {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    badge(
                        ui,
                        if alert.is_daily_free_limit {
                            "DAILY FREE QUOTA HIT · HTTP 429"
                        } else if alert.is_quota_exhausted {
                            "QUOTA EXHAUSTED"
                        } else {
                            "RATE LIMITED · HTTP 429"
                        },
                        p.coral,
                        p,
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} · {} ({}× in {} · HTTP {})",
                            alert.provider_label,
                            alert.model,
                            alert.consecutive_failures,
                            alert.workspace_name,
                            alert.http_status
                        ))
                        .strong()
                        .size(12.5)
                        .color(p.text),
                    );
                    if has_workspace_context {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(theme::primary("Switch provider / model →").min_size(vec2(0.0, 24.0)))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(TrackerAction::OpenConnectionSettings);
                            }
                        });
                    }
                });
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&alert.message)
                            .monospace()
                            .size(11.0)
                            .color(p.ink_on(p.coral, bg)),
                    )
                    .wrap(),
                );
                if let Some(rl) = &alert.rate_limit {
                    ui.add_space(4.0);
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
                ui.add_space(6.0);
            }

            // OpenRouter Free-Tier & Live Key Credits Meter
            if let Some(or) = &r.openrouter_free {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let ratio = if or.daily_cap > 0 {
                        (or.requests_today_utc as f32 / or.daily_cap as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let hit = or.daily_limit_hit_today || or.requests_today_utc >= or.daily_cap;
                    let bar_tone = if hit {
                        p.coral
                    } else if ratio >= 0.80 {
                        p.amber
                    } else {
                        p.green
                    };
                    ui.label(
                        RichText::new("OpenRouter Quota (Global Today UTC)")
                            .strong()
                            .size(12.0)
                            .color(p.text),
                    );
                    badge(
                        ui,
                        &format!(
                            "{} / {} free reqs{}",
                            or.requests_today_utc,
                            or.daily_cap,
                            if hit { " · LIMIT REACHED" } else { "" }
                        ),
                        bar_tone,
                        p,
                    );
                    if let Some(kq) = &or.key_quota {
                        badge(
                            ui,
                            if kq.is_free_tier {
                                "FREE TIER KEY"
                            } else {
                                "CREDITED KEY"
                            },
                            if kq.is_free_tier { p.amber } else { p.teal },
                            p,
                        );
                        if let Some(rem) = kq.limit_remaining_usd {
                            badge(
                                ui,
                                &format!("Key remaining: {}", fmt_usd(rem)),
                                p.teal,
                                p,
                            );
                        }
                        if kq.usage_usd > 0.0 || kq.usage_daily_usd > 0.0 {
                            badge(
                                ui,
                                &format!(
                                    "Key billed: {} total ({} today)",
                                    fmt_usd(kq.usage_usd),
                                    fmt_usd(kq.usage_daily_usd)
                                ),
                                p.muted,
                                p,
                            );
                        }
                    }
                });
                ui.add_space(5.0);
                // Painted quota progress bar
                let bar_w = ui.available_width().max(60.0);
                let (rect, _) = ui.allocate_exact_size(vec2(bar_w, 7.0), Sense::hover());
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
                    .rect_filled(rect, CornerRadius::same(4), p.plinth);
                if fill_ratio > 0.0 {
                    let fg_rect =
                        Rect::from_min_size(rect.min, vec2(rect.width() * fill_ratio, rect.height()));
                    ui.painter()
                        .rect_filled(fg_rect, CornerRadius::same(4), bar_tone);
                }
            }
        });
}

fn show_hero_kpis(ui: &mut Ui, ctrl: &TrackerController, r: &TrackerRollup, p: theme::Palette) {
    let t = &r.total;
    let cache_pct_str = t
        .cache_hit_ratio()
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| "—".to_owned());
    let cache_tone = t
        .cache_hit_ratio()
        .map(|v| cache_color(v, p))
        .unwrap_or(p.muted);

    let eff_per_m = if t.total_tokens > 0 {
        format!(
            "{}/1M tok equiv",
            fmt_usd(t.market_equiv_usd * 1e6 / t.total_tokens as f64)
        )
    } else {
        "No tokens yet".to_owned()
    };

    // Card 5 dynamically highlights the most relevant economic insight!
    let (card5_title, card5_val, card5_sub, card5_tone) = if ctrl.config.cloud_hosting.enabled {
        let cs = &r.cloud_summary;
        let sub = match cs.runway_hours {
            Some(hrs) => format!(
                "Gross {} · {} credits ({:.1}h left)",
                fmt_usd(cs.gross_compute_usd),
                fmt_usd(cs.total_credits_remaining_usd),
                hrs
            ),
            None => format!("Gross {} · {:.1}h", fmt_usd(cs.gross_compute_usd), cs.effective_hours),
        };
        (
            "CLOUD NET OUT-OF-POCKET",
            fmt_usd(cs.net_out_of_pocket_usd),
            sub,
            if cs.net_out_of_pocket_usd <= 0.001 {
                p.green
            } else {
                p.blue
            },
        )
    } else if let Some(sub_row) = r.subscription_roi.first() {
        let mult_str = sub_row
            .value_multiplier
            .map(|m| format!("{m:.1}× plan value"))
            .unwrap_or_else(|| fmt_usd(sub_row.market_equiv_usd));
        (
            "SUBSCRIPTION VALUE",
            mult_str,
            format!(
                "{} API value on {}/mo plan",
                fmt_usd(sub_row.market_equiv_usd),
                fmt_usd_short(sub_row.monthly_usd)
            ),
            p.purple,
        )
    } else {
        let saved = t.saved_vs_market_usd();
        (
            "SAVED VS PAID API",
            fmt_usd(saved),
            format!(
                "Cache saved {} · {} calls ({} 429)",
                fmt_usd(t.cache_savings_usd),
                fmt_int(t.calls),
                t.rate_limited_429
            ),
            if saved > 0.0 { p.green } else { p.muted },
        )
    };

    let billing_summary = if r.by_billing.is_empty() {
        "No calls in window".to_owned()
    } else {
        r.by_billing
            .keys()
            .map(|m| m.short_badge())
            .collect::<Vec<_>>()
            .join(" · ")
    };

    let cards = [
        (
            "TOKEN VOLUME",
            compact_tokens(t.total_tokens),
            format!(
                "{} in · {} out ({} reas)",
                compact_tokens(t.input_tokens),
                compact_tokens(t.output_tokens),
                compact_tokens(t.reasoning_tokens)
            ),
            p.text,
        ),
        (
            "PROMPT CACHE HIT",
            cache_pct_str,
            format!(
                "{} cached · ~{} saved",
                compact_tokens(t.cached_input_tokens),
                fmt_usd(t.cache_savings_usd)
            ),
            cache_tone,
        ),
        (
            "ACTUAL BILLED",
            fmt_usd(t.actual_billed_usd),
            billing_summary,
            if t.actual_billed_usd > 0.0 {
                p.amber
            } else {
                p.green
            },
        ),
        (
            "MARKET API EQUIV",
            format!("~{}", fmt_usd(t.market_equiv_usd)),
            eff_per_m,
            p.accent,
        ),
        (card5_title, card5_val, card5_sub, card5_tone),
    ];

    let cols = if ui.available_width() >= 960.0 {
        5
    } else if ui.available_width() >= 640.0 {
        3
    } else {
        2
    };

    for (chunk_idx, chunk) in cards.chunks(cols).enumerate() {
        if chunk_idx > 0 {
            ui.add_space(7.0);
        }
        ui.columns(chunk.len(), |ui_cols| {
            for (col, (title, big, sub, tone)) in ui_cols.iter_mut().zip(chunk) {
                section_card(col, p)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(col, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(*title)
                                .monospace()
                                .size(9.5)
                                .extra_letter_spacing(0.8)
                                .color(p.muted),
                        );
                        ui.add_space(3.0);
                        ui.label(RichText::new(big).size(20.0).strong().color(*tone));
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(RichText::new(sub).size(10.5).color(p.muted))
                                .truncate(),
                        );
                    });
            }
        });
    }
}

fn show_token_composition_card(
    ui: &mut Ui,
    t: &MetricBucket,
    active_hours: f64,
    p: theme::Palette,
) {
    section_card(ui, p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Token Composition & Prompt Cache")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let fresh = t.fresh_input_tokens();
                if t.cached_input_tokens > 0 && fresh > 0 {
                    let reuse = t.input_tokens as f64 / fresh as f64;
                    badge(ui, &format!("{reuse:.2}× input reuse"), p.green, p);
                }
            });
        });
        ui.add_space(8.0);

        let segments: [(&str, u64, Color32); 5] = [
            ("Fresh input", t.fresh_input_tokens(), p.teal),
            ("Cached read", t.cached_input_tokens, p.green),
            ("Cache write", t.cache_write_tokens, p.blue),
            ("Direct output", t.direct_output_tokens(), p.amber),
            ("Reasoning", t.reasoning_tokens, p.purple),
        ];
        let denom: u64 = segments.iter().map(|s| s.1).sum();

        let bar_w = ui.available_width().max(80.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(bar_w, 16.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.plinth);
        if denom > 0 {
            let mut x = rect.left();
            for &(_lbl, val, col) in &segments {
                if val == 0 {
                    continue;
                }
                let seg_w = ((val as f64 / denom as f64) * rect.width() as f64).max(2.0) as f32;
                let end_x = (x + seg_w).min(rect.right());
                let seg_rect = Rect::from_min_max(pos2(x, rect.top()), pos2(end_x, rect.bottom()));
                ui.painter()
                    .rect_filled(seg_rect, CornerRadius::same(3), col);
                x = end_x;
            }
        }
        if denom > 0 {
            let tip = segments
                .iter()
                .filter(|s| s.1 > 0)
                .map(|(l, v, _)| {
                    format!(
                        "{l}: {} ({:.1}%)",
                        fmt_int(*v),
                        (*v as f64 / denom as f64) * 100.0
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            resp.on_hover_text(tip);
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 4.0);
            for (lbl, val, col) in segments {
                if val == 0 && lbl == "Cache write" {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (drect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(drect.center(), 3.5, col);
                    ui.label(
                        RichText::new(format!("{lbl} {}", compact_tokens(val)))
                            .monospace()
                            .size(10.5)
                            .color(p.text),
                    );
                });
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(
                RichText::new(format!(
                    "Calls: {} ok · {} appr · {} rejected · {} failed",
                    t.accepted, t.appraisals, t.rejected, t.provider_failed
                ))
                .size(11.0)
                .color(p.muted),
            );
            if t.wasted_rejected_tokens > 0 {
                ui.label(
                    RichText::new(format!(
                        "Rejected overhead: {} (~{})",
                        compact_tokens(t.wasted_rejected_tokens),
                        fmt_usd(t.wasted_rejected_market_usd)
                    ))
                    .size(11.0)
                    .color(p.coral),
                );
            }
        });
        ui.add_space(4.0);
        let lat_str = t
            .avg_latency_ms()
            .map(fmt_duration_ms)
            .unwrap_or_else(|| "—".to_owned());
        ui.label(
            RichText::new(format!(
                "Avg call latency: {lat_str} · Active inference span: {active_hours:.2}h"
            ))
            .monospace()
            .size(10.5)
            .color(p.muted),
        );
    });
}

fn show_economics_comparison_card(
    ui: &mut Ui,
    ctrl: &TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    section_card(ui, p).show(ui, |ui| {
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
                "If all input tokens were uncached at commercial API prices".to_owned(),
            ),
            (
                "Market API equivalent",
                r.total.market_equiv_usd,
                p.accent,
                "Inferred commercial API price with observed prompt cache discount".to_owned(),
            ),
            (
                "Actual billed API",
                r.total.actual_billed_usd,
                p.green,
                "Measured provider API charges ($0.00 for Free API / OAuth / Self-hosted)".to_owned(),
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

fn show_activity_timeline_card(ui: &mut Ui, r: &TrackerRollup, p: theme::Palette) {
    section_card(ui, p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Token Volume, Cache Efficiency & Quota Incidents Over Time")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                legend_dot(ui, "429 / Quota", p.coral, p);
                legend_dot(ui, "Cache % curve", p.green, p);
                legend_dot(ui, "Output", p.amber, p);
                legend_dot(ui, "Cached in", p.green.gamma_multiply(0.7), p);
                legend_dot(ui, "Fresh in", p.teal, p);
            });
        });
        ui.add_space(8.0);

        if r.series.is_empty() {
            ui.label(
                RichText::new("No invocations recorded in this scope and time window.")
                    .size(12.0)
                    .color(p.muted),
            );
            return;
        }

        let chart_w = ui.available_width().max(120.0);
        let chart_h = 136.0;
        let (rect, _) = ui.allocate_exact_size(vec2(chart_w, chart_h), Sense::hover());

        // Subtle recessed plinth & horizontal guide lines
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), p.plinth);
        for frac in [0.25_f32, 0.50, 0.75] {
            let y = rect.bottom() - rect.height() * frac;
            ui.painter().hline(
                rect.x_range(),
                y,
                Stroke::new(0.6, p.hairline.gamma_multiply(0.75)),
            );
        }

        let max_tok = r
            .series
            .iter()
            .map(|pt| pt.input_fresh + pt.input_cached + pt.output_tokens)
            .max()
            .unwrap_or(1)
            .max(1);

        let pad_x = 10.0_f32;
        let pad_top = 14.0_f32;
        let pad_bot = 8.0_f32;
        let usable_w = (rect.width() - pad_x * 2.0).max(1.0);
        let usable_h = (rect.height() - pad_top - pad_bot).max(1.0);
        let n = r.series.len();
        let slot_w = usable_w / (n as f32);
        let bar_w = (slot_w * 0.68).clamp(4.0, 26.0);

        let mut cache_pts: Vec<Pos2> = Vec::with_capacity(n);

        for (i, pt) in r.series.iter().enumerate() {
            let cx = rect.left() + pad_x + (i as f32 + 0.5) * slot_w;
            let base_y = rect.bottom() - pad_bot;
            let total_pt = pt.input_fresh + pt.input_cached + pt.output_tokens;
            let mut cur_y = base_y;

            let stacks = [
                (pt.input_cached, p.green.gamma_multiply(0.78)),
                (pt.input_fresh, p.teal.gamma_multiply(0.85)),
                (pt.output_tokens, p.amber.gamma_multiply(0.9)),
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

            // Interactive hover region for each bar
            let slot_rect = Rect::from_min_max(
                pos2(cx - slot_w * 0.5, rect.top()),
                pos2(cx + slot_w * 0.5, rect.bottom()),
            );
            let slot_resp = ui.interact(
                slot_rect,
                ui.id().with(("llm-bar", i, pt.calls)),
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
                    "Calls {} ({} invocations)\nTotal: {} tok\nFresh in: {} · Cached in: {} ({:.1}%)\nOutput: {}\nMarket API equiv: ~{}{}",
                    pt.label,
                    pt.calls,
                    fmt_int(total_pt),
                    fmt_int(pt.input_fresh),
                    fmt_int(pt.input_cached),
                    pt.cache_ratio * 100.0,
                    fmt_int(pt.output_tokens),
                    fmt_usd(pt.market_usd),
                    if pt.rate_limited > 0 {
                        format!("\n⚠ {} rate-limit / quota hit(s)", pt.rate_limited)
                    } else {
                        String::new()
                    }
                ));
            }
        }

        if cache_pts.len() >= 2 {
            ui.painter()
                .add(egui::Shape::line(cache_pts, Stroke::new(1.75, p.green)));
        }
    });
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

fn show_billing_mix_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) {
    section_card(ui, p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Billing Modes Observed & Hypothetical Value")
                    .strong()
                    .size(13.0)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Configure Hosting, Credits & Rates →")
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

        let entries: Vec<_> = r.by_billing.iter().collect();
        let cols = entries.len().clamp(1, 4);
        ui.columns(cols, |ui_cols| {
            for (col, (&mode, bucket)) in ui_cols.iter_mut().zip(entries.iter()) {
                let tone = billing_color(mode, p);
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(0.85, tone.gamma_multiply(0.4)))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(col, |ui| {
                        ui.set_width(ui.available_width());
                        badge(ui, mode.short_badge(), tone, p);
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("{} tok", compact_tokens(bucket.total_tokens)))
                                .strong()
                                .size(14.5)
                                .color(p.text),
                        );
                        ui.label(
                            RichText::new(format!(
                                "Billed {} · Market ~{}",
                                fmt_usd(bucket.actual_billed_usd),
                                fmt_usd(bucket.market_equiv_usd)
                            ))
                            .monospace()
                            .size(10.5)
                            .color(p.muted),
                        );
                        let cache_s = bucket
                            .cache_hit_ratio()
                            .map(|v| format!("{:.0}% cache", v * 100.0))
                            .unwrap_or_else(|| "— cache".to_owned());
                        ui.label(
                            RichText::new(format!("{} calls · {cache_s}", fmt_int(bucket.calls)))
                                .size(10.5)
                                .color(p.muted),
                        );
                    });
            }
        });
    });
}

// ───────────────────────────── Tab 2: Breakdown ─────────────────────────────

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
            (BreakdownKind::Tasks, format!("Tasks ({})", r.tasks.len())),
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
            section_card(ui, p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Per-Task Token Volume & Economics (click any task to scope)")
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
                                    RichText::new(clip_str(&task.work_title, 58))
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
                                    "{} · {} calls · {} tok · {} cache",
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
            section_card(ui, p).show(ui, |ui| {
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
                                badge(ui, m.billing_mode.short_badge(), billing_color(m.billing_mode, p), p);
                                ui.label(
                                    RichText::new(&m.model)
                                        .monospace()
                                        .strong()
                                        .size(12.0)
                                        .color(p.text),
                                );
                                badge(ui, m.rate_source.label(), p.muted, p).on_hover_text(
                                    format!("Resolved market rate via {} → {}", m.rate_source.label(), m.matched_id),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Edit rate / mode").size(10.5).color(p.accent),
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
                                    "{} · {} calls · {} tok · Rate: ${:.2} in / ${:.2} cache / ${:.2} out per 1M",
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
            section_card(ui, p).show(ui, |ui| {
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
                                    "{} · {} calls ({} ok, {} rej, {} fail) · {} cache",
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
            section_card(ui, p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("Global Workspaces on This Machine (click to inspect)")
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
                                                RichText::new("Open studio →").size(10.5).color(p.teal),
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
                                                RichText::new("Filter scope").size(10.5).color(p.accent),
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
                                    "{} calls · {} tok · {} cache",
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
            section_card(ui, p).show(ui, |ui| {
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

// ───────────────────────────── Tab 3: Economics & Hosting ─────────────────────────────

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

    // ── Section 1: Cloud Self-Hosted GPU Instance & Credits Ledger ──
    section_card(ui, p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Cloud Self-Hosted LLM — Instance Hours, Credits & Capacity Model")
                    .strong()
                    .size(13.5)
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .checkbox(&mut ctrl.config.cloud_hosting.enabled, "Include in Overview KPIs")
                    .changed()
                {
                    changed = true;
                }
            });
        });
        ui.label(
            RichText::new(
                "Model renting your own cloud GPU instance (e.g., RunPod, Lambda, AWS, GCP): actual compute hours × hourly rate, claimed grant credits vs. purchased credits, credit runway, break-even utilization, and hypothetical commercial API value.",
            )
            .size(11.0)
            .color(p.muted),
        );
        ui.add_space(8.0);

        // GPU Presets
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

        // Editable cloud parameters grid
        egui::Grid::new("cloud-econ-grid")
            .num_columns(4)
            .spacing(vec2(14.0, 6.0))
            .show(ui, |ui| {
                ui.label(RichText::new("Instance").size(11.0).color(p.muted));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut ctrl.config.cloud_hosting.instance_label)
                            .desired_width(230.0),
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
                    .on_hover_text("Sustained output decode tokens/sec (prefill modeled at ~20× decode speed)")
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

        // Visual Credit Burn & Runway Bar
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
        // 4 Computed Decision Tiles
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
                        ui.label(
                            RichText::new(k)
                                .monospace()
                                .size(9.0)
                                .color(p.muted),
                        );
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

fn show_subscription_card(
    ui: &mut Ui,
    ctrl: &mut TrackerController,
    r: &TrackerRollup,
    p: theme::Palette,
) -> bool {
    let mut changed = false;
    section_card(ui, p).show(ui, |ui| {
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
                                RichText::new(&row.provider_label)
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
    section_card(ui, p).show(ui, |ui| {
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
                "Track local machine inference (Ollama / vLLM / llama.cpp): optional electricity & hardware amortization vs. hypothetical cloud API spend.",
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
    section_card(ui, p).show(ui, |ui| {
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

        // Fallback benchmark presets
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Fallback benchmark:").size(11.0).color(p.muted));
            for &(label, inp, cac, out) in BENCHMARK_RATE_PRESETS {
                if ui
                    .add(
                        egui::Button::new(RichText::new(format!("{label} (${inp:.2}/${out:.2})")).size(10.5))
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

        // Active custom model editor (when user clicks "Edit rate" on any model)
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
                        ui.add(egui::TextEdit::singleline(&mut ctrl.edit_in_str).desired_width(60.0));
                        ui.label("Cached $:");
                        ui.add(
                            egui::TextEdit::singleline(&mut ctrl.edit_cached_str).desired_width(60.0),
                        );
                        ui.label("Out $:");
                        ui.add(egui::TextEdit::singleline(&mut ctrl.edit_out_str).desired_width(60.0));
                        if ui.add(theme::primary("Save rate")).clicked() {
                            let inp = ctrl.edit_in_str.trim().parse::<f64>().unwrap_or(0.5);
                            let cac = ctrl.edit_cached_str.trim().parse::<f64>().unwrap_or(inp * 0.25);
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

        // Search filter for observed models
        if r.models.len() > 3 {
            ui.add(
                egui::TextEdit::singleline(&mut ctrl.model_search)
                    .hint_text("Filter models…")
                    .desired_width(220.0),
            );
            ui.add_space(5.0);
        }
        let mq = ctrl.model_search.trim().to_ascii_lowercase();

        // Observed models override table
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

// ───────────────────────────── Tab 4: Calls & Quotas ─────────────────────────────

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
                .hint_text("Filter by persona, model, task, error…")
                .desired_width(275.0),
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
            c.raw.actor_label.to_ascii_lowercase().contains(&q)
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
            "Showing {} of {} matching invocations (newest first)",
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
                    badge(ui, st_label, st_tone, p);
                    badge(
                        ui,
                        item.billing_mode.short_badge(),
                        billing_color(item.billing_mode, p),
                        p,
                    );
                    ui.label(
                        RichText::new(&c.actor_label)
                            .strong()
                            .size(11.5)
                            .color(p.text),
                    );
                    ui.label(
                        RichText::new(&c.model)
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
                        .size(10.5)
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
                if c.tokens_reported {
                    let cache_pct = if c.input_tokens > 0 {
                        (c.cached_input_tokens as f64 / c.input_tokens as f64) * 100.0
                    } else {
                        0.0
                    };
                    ui.label(
                        RichText::new(format!(
                            "Tokens: {} total ({} in · {} cached [{:.0}%, saved {}] · {} out · {} reas) · {} · {} [{}]",
                            fmt_int(c.total_tokens),
                            fmt_int(c.input_tokens),
                            fmt_int(c.cached_input_tokens),
                            cache_pct,
                            fmt_usd(item.cache_savings_usd),
                            fmt_int(c.output_tokens),
                            fmt_int(c.reasoning_tokens),
                            c.workspace_name,
                            clip_str(&c.work_title, 38),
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
