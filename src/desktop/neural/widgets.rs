//! Small shared widgets and helpers used across the Stage and deep tools.
use super::*;
use ai_personas::persona_model::Evaluation;
use eframe::egui::{pos2, vec2, Pos2, Rect, Sense};

pub(super) fn short_text(value: &str, limit: usize) -> String {
    let mut chars = value
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1);
    let head: String = chars.by_ref().take(limit).collect();
    document::truncate_head(head, chars.next(), limit)
}

pub(super) fn pager(ui: &mut Ui, page: &mut usize, total: usize, size: usize, noun: &str) {
    if total <= size {
        return;
    }
    ui.add_space(6.0_f32);
    ui.horizontal_wrapped(|ui| {
        let start = *page * size;
        let first = start + 1;
        let last = (start + size).min(total);
        ui.small(if first == last {
            format!("{first} of {total}")
        } else {
            format!("{first}–{last} of {total}")
        });
        let mut go = |direction: &str, enabled: bool| {
            let response = ui.add_enabled(enabled, egui::Button::new(direction).small());
            let label = format!("{direction} {noun}");
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &label)
            });
            response.on_hover_text(label).clicked()
        };
        if go("Previous", *page > 0) {
            *page -= 1;
        }
        if go("Next", *page < last_page(total, size)) {
            *page += 1;
        }
    });
}

/// Color-coded short format tag for deliverables and artifacts.
pub(super) fn format_pill(path: &str) -> (&'static str, Color32) {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "txt" | "rst" => ("MD", TEAL),
        "py" | "rs" | "js" | "ts" | "sh" | "c" | "cpp" | "h" => ("CODE", theme::BLUE),
        "json" | "csv" | "tsv" | "yaml" | "yml" | "toml" => ("DATA", PURPLE),
        "pdf" | "html" | "htm" => ("DOC", theme::ACCENT),
        "stl" | "scad" | "obj" | "step" | "stp" | "dxf" => ("CAD", theme::GREEN),
        "gbr" | "ger" | "gerber" | "gbrjob" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo"
        | "gtp" | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" | "exc" => {
            ("CAM", Color32::from_rgb(82, 206, 152))
        }
        other if is_numbered_gerber_ext(other) => ("CAM", Color32::from_rgb(82, 206, 152)),
        "kicad_sch" | "kicad_pcb" | "kicad_pro" | "kicad_mod" | "kicad_sym" | "cir" | "spice"
        | "net" => ("EDA", Color32::from_rgb(238, 178, 88)),
        "png" | "jpg" | "jpeg" | "svg" | "webp" => ("IMG", Color32::from_rgb(219, 134, 158)),
        "zip" | "tar" | "gz" => ("ZIP", Color32::from_rgb(230, 180, 96)),
        _ => {
            let probed = crate::desktop::renderers::probe_path(path, None);
            if probed.tag != "FILE" {
                (probed.tag, probed.color)
            } else {
                ("FILE", Color32::from_rgb(160, 166, 172))
            }
        }
    }
}

/// Inner copper / plane Gerber layer extensions (`g1`, `g2`, `gp1`, `gl2`, …).
pub(super) fn is_numbered_gerber_ext(ext: &str) -> bool {
    let rest = ext
        .strip_prefix("gp")
        .or_else(|| ext.strip_prefix("gl"))
        .or_else(|| ext.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Paint a crisp 12-axis radial Character Compass / Radar Star.
pub(super) fn paint_radar(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    contract: &FeatureContract,
    live: Option<&Evaluation>,
    baseline: Option<&Evaluation>,
    hue: Color32,
    p: theme::Palette,
    show_labels: bool,
) {
    let dark = palette_is_dark(p);
    let n = contract.outputs.len().max(1);
    let point_for = |i: usize, val: f64| -> Pos2 {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let norm = ((val as f32).clamp(-1.0_f32, 1.0_f32) + 1.0_f32) * 0.5_f32;
        let r = radius * (0.14_f32 + 0.86_f32 * norm);
        center + vec2(angle.cos() * r, angle.sin() * r)
    };
    let label_pad = if radius <= 56.0_f32 { 8.0_f32 } else { 10.0_f32 };
    let label_size = if radius <= 56.0_f32 { 9.0_f32 } else { 9.5_f32 };
    let spoke_stroke = if dark {
        Stroke::new(0.5_f32, p.border.gamma_multiply(0.5_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.28_f32))
    };
    for i in 0..n {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let (cos_a, sin_a) = (angle.cos(), angle.sin());
        let tip = center + vec2(cos_a * radius, sin_a * radius);
        painter.line_segment([center, tip], spoke_stroke);
        if show_labels {
            if let Some(axis) = contract.outputs.get(i) {
                let label_pos = center
                    + vec2(
                        cos_a * (radius + label_pad),
                        sin_a * (radius + label_pad),
                    );
                painter.text(
                    label_pos,
                    radar_label_align(cos_a, sin_a),
                    radar_axis_label(axis.id.as_str()),
                    FontId::monospace(label_size),
                    p.muted,
                );
            }
        }
    }
    // Concentric guide rings (−1 at 0.14r inner floor, 0 at dashed 0.57r neutral ring, +1 at outer rim)
    let rim_stroke = if dark {
        Stroke::new(0.8_f32, p.border)
    } else {
        Stroke::new(0.95_f32, p.border.lerp_to_gamma(p.muted, 0.34_f32))
    };
    painter.circle_stroke(center, radius, rim_stroke);
    let zero_stroke = if dark {
        Stroke::new(
            if show_labels { 0.85_f32 } else { 0.7_f32 },
            p.muted.gamma_multiply(if show_labels { 0.52_f32 } else { 0.44_f32 }),
        )
    } else {
        Stroke::new(
            if show_labels { 0.95_f32 } else { 0.8_f32 },
            p.muted.gamma_multiply(if show_labels { 0.68_f32 } else { 0.60_f32 }),
        )
    };
    paint_dashed_circle(
        painter,
        center,
        radius * RADAR_ZERO_RATIO,
        zero_stroke,
        radar_zero_dashes(radius, n),
    );
    // Baseline reference polygon (subtle)
    if let Some(base) = baseline {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = base.outputs.get(&axis.id).map_or(0.0_f64, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            let base_stroke = if dark {
                Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45_f32))
            } else {
                Stroke::new(1.1_f32, p.muted.gamma_multiply(0.62_f32))
            };
            painter.add(egui::Shape::closed_line(pts, base_stroke));
        }
    }
    // Active live polygon (theme-inked translucent fill + crisp ink stroke)
    if let Some(eval) = live {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = eval.outputs.get(&axis.id).map_or(0.0_f64, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            // Triangle fan from center for clean translucent fill even for concave stars
            let ink = p.ink(hue);
            let fill = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.20_f32 });
            for i in 0..pts.len() {
                let next = (i + 1) % pts.len();
                painter.add(egui::Shape::convex_polygon(
                    vec![center, pts[i], pts[next]],
                    fill,
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(
                pts.clone(),
                Stroke::new(1.6_f32, ink),
            ));
            if show_labels {
                for pt in &pts {
                    painter.circle_filled(*pt, 2.2_f32, ink);
                }
            }
        }
    }
}

/// Active evaluation for a persona (latest contextual evaluation in the selected
/// or most recent activity, falling back to active baseline).
pub(super) fn persona_live_eval<'a>(
    app: &'a App,
    person: &str,
    work_filter: Option<&str>,
) -> (Option<&'a Evaluation>, Option<&'a Evaluation>, &'static str, &'static str) {
    let baseline = app.snapshot.characters.get(person).map(|c| &c.baseline);
    let parts = app.records("participation");
    let indices = app
        .home_index
        .participations
        .get(person)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for &idx in indices {
        let Some(part) = parts.get(idx).map(|r| &r["body"]) else {
            continue;
        };
        let work = s(part, "work");
        if work_filter.is_some_and(|w| w != work) {
            continue;
        }
        let prov = app
            .snapshot
            .appraisal_provenance
            .get(&(work.to_owned(), person.to_owned()));
        let basis = prov.and_then(|v| v["basis"].as_str()).unwrap_or("");
        let method = prov.and_then(|v| v["method"].as_str()).unwrap_or("");
        if basis == "contextual" {
            if let Some(eval_ref) = part["last_evaluation"].as_str() {
                if let Some(eval) = app.snapshot.evaluations.get(eval_ref) {
                    let label = if method == "pre_decision_appraisal" {
                        "Pre-decision appraisal"
                    } else {
                        "Contextual"
                    };
                    return (Some(eval), baseline, "contextual", label);
                }
            }
        }
    }
    if baseline.is_some() {
        (baseline, baseline, "baseline", "Baseline")
    } else {
        let person_running = app.snapshot.active.iter().any(|c| c["actor"] == person)
            || app
                .snapshot
                .active_effects
                .iter()
                .any(|e| e["actor"] == person && e["state"] == "dispatched")
            || match &app.runner_observation {
                ai_personas::neural::live::RunnerObservation::Observed { workers, .. } => {
                    workers.contains_key(person)
                }
                _ => false,
            };
        if person_running {
            (None, None, "pending", "Initializing")
        } else {
            (None, None, "pending", "Pending")
        }
    }
}

/// Live workspace-installed autonomous toolchain strip. Renders 0px on clean workspaces.
pub(super) fn toolchain_strip(
    ui: &mut Ui,
    tc: &ai_personas::neural::context::WorkspaceToolchain,
    id_salt: &str,
    max_pills: usize,
    compact: bool,
) {
    if tc.is_empty() {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let teal = p.ink(TEAL);
    let emerald = p.ink(PULSE_EMERALD);
    let has_venv_bin = tc.directories.iter().any(|d| d == ".venv/bin");
    let visible_dirs: Vec<&str> = tc
        .directories
        .iter()
        .map(String::as_str)
        .filter(|d| !(*d == ".venv" && has_venv_bin))
        .collect();
    let count_badge = if tc.total_tools > 0 {
        counted(tc.total_tools as u64, "tool", "tools")
    } else {
        counted(visible_dirs.len() as u64, "dir", "dirs")
    };
    let env_tooltip = format!(
        "Workspace-local autonomous toolchain shared by all personas in command.local (directory: \"workspace\").\n\
         • PATH prepends .bin, .venv/bin, .local/bin, .local/usr/bin, node_modules/.bin\n\
         • VIRTUAL_ENV is set when .venv exists\n\
         • LD_LIBRARY_PATH prepends .lib, .local/lib, .local/usr/lib\n\
         Active directories: {}",
        if tc.directories.is_empty() {
            "none".to_owned()
        } else {
            tc.directories.join(", ")
        },
    );
    let expand_id = ui.id().with(("toolchain-expand", id_salt));
    let expanded = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(expand_id).unwrap_or(false));
    let cap = max_pills.max(1);
    let can_expand = tc.tools.len() > cap;
    let shown_count = if expanded || !can_expand {
        tc.tools.len()
    } else {
        cap
    };
    let hidden_count = tc.total_tools.saturating_sub(shown_count);
    let unshown_cap = tc.total_tools.saturating_sub(tc.tools.len());

    let fill = if compact { p.field } else { p.panel };
    let radius = if compact { 6.0_f32 } else { 8.0_f32 };
    let margin = if compact {
        egui::Margin {
            left: 12,
            right: 9,
            top: 7,
            bottom: 7,
        }
    } else {
        egui::Margin {
            left: 14,
            right: 12,
            top: 9,
            bottom: 9,
        }
    };

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(radius)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                let (beacon_r, beacon_resp) =
                    ui.allocate_exact_size(vec2(13.0_f32, 13.0_f32), Sense::hover());
                paint_hex_socket_beacon(ui.painter(), beacon_r, TEAL, p, dark);
                beacon_resp.on_hover_text(&env_tooltip);

                ui.label(design::caption("Autonomous toolchain", teal))
                    .on_hover_text(&env_tooltip);
                theme::badge(ui, &count_badge, TEAL);

                if !visible_dirs.is_empty() {
                    let dir_size = if compact { 9.5_f32 } else { 10.5_f32 };
                    let path_joined = visible_dirs.join(" : ");
                    let pad_x = 6.5_f32;
                    let pad_y = 2.5_f32;
                    let tag_g = egui::WidgetText::from(
                        RichText::new("PATH").monospace().size(9.0_f32),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        48.0_f32,
                        egui::TextStyle::Small,
                    );
                    let max_rail_w = ui.max_rect().width().max(110.0_f32);
                    let prefix_w = pad_x + tag_g.size().x + 11.0_f32;
                    let max_dirs_w = (max_rail_w - prefix_w - pad_x).max(40.0_f32);
                    let dirs_g = egui::WidgetText::from(
                        RichText::new(&path_joined).monospace().size(dir_size),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        max_dirs_w,
                        egui::TextStyle::Small,
                    );
                    let rail_w = (prefix_w + dirs_g.size().x + pad_x).ceil().min(max_rail_w);
                    let rail_h = (tag_g.size().y.max(dirs_g.size().y) + pad_y * 2.0_f32).ceil();
                    let (rail_r, rail_resp) =
                        ui.allocate_exact_size(vec2(rail_w, rail_h), Sense::hover());
                    let rp = ui.painter();
                    rp.rect_filled(rail_r, 4.5_f32, if dark { p.plinth } else { p.field });
                    rp.rect_stroke(
                        rail_r,
                        4.5_f32,
                        Stroke::new(0.8_f32, p.hairline),
                        egui::StrokeKind::Inside,
                    );
                    let tag_x = rail_r.left() + pad_x;
                    let tag_w = tag_g.size().x;
                    let tag_h = tag_g.size().y;
                    rp.galley(
                        pos2(tag_x, rail_r.center().y - tag_h * 0.5_f32),
                        tag_g,
                        teal.gamma_multiply(0.88_f32),
                    );
                    let sep_x = tag_x + tag_w + 5.5_f32;
                    rp.line_segment(
                        [
                            pos2(sep_x, rail_r.top() + 3.0_f32),
                            pos2(sep_x, rail_r.bottom() - 3.0_f32),
                        ],
                        Stroke::new(0.8_f32, p.hairline),
                    );
                    let dirs_h = dirs_g.size().y;
                    rp.galley(
                        pos2(sep_x + 5.5_f32, rail_r.center().y - dirs_h * 0.5_f32),
                        dirs_g,
                        p.text.lerp_to_gamma(p.muted, 0.34_f32),
                    );
                    rail_resp.on_hover_text(&env_tooltip);
                }
            });

            if !tc.tools.is_empty() {
                ui.add_space(if compact { 5.0_f32 } else { 7.0_f32 });
                let pill_font = if compact { 10.5_f32 } else { 11.0_f32 };
                let mut toggle_clicked = false;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
                    for tool in tc.tools.iter().take(shown_count) {
                        let dom_col = p.ink(toolchain_domain_color(tool));
                        let chip_fill = p
                            .field
                            .lerp_to_gamma(dom_col, if dark { 0.10_f32 } else { 0.06_f32 });
                        let chip_stroke = p
                            .border
                            .lerp_to_gamma(dom_col, if dark { 0.40_f32 } else { 0.32_f32 });
                        let chip_fg = p
                            .text
                            .lerp_to_gamma(dom_col, if dark { 0.24_f32 } else { 0.18_f32 });
                        toolchain_pill(
                            ui,
                            tool,
                            ToolchainChipStyle {
                                fg: chip_fg,
                                fill: chip_fill,
                                stroke: chip_stroke,
                                dot: Some(dom_col),
                                font_size: pill_font,
                            },
                            None,
                            None,
                        );
                    }
                    if can_expand {
                        let toggle_label = if expanded {
                            "Show fewer".to_owned()
                        } else {
                            format!("+{hidden_count} more")
                        };
                        let toggle_tip = if expanded {
                            format!(
                                "Show first {}",
                                counted(cap as u64, "workspace tool", "workspace tools")
                            )
                        } else {
                            format!(
                                "Show all {} listed",
                                counted(tc.tools.len() as u64, "workspace tool", "workspace tools")
                            )
                        };
                        if toolchain_pill(
                            ui,
                            &toggle_label,
                            ToolchainChipStyle {
                                fg: p.text,
                                fill: p.header,
                                stroke: p.border,
                                dot: None,
                                font_size: pill_font,
                            },
                            Some(expand_id.with("toggle")),
                            Some(&toggle_tip),
                        )
                        .clicked()
                        {
                            toggle_clicked = true;
                        }
                    }
                    if (!can_expand || expanded) && unshown_cap > 0 {
                        ui.label(
                            RichText::new(format!("+{unshown_cap} additional"))
                                .monospace()
                                .size(pill_font)
                                .color(p.muted),
                        )
                        .on_hover_text(format!(
                            "Showing the first {} of {} discovered executables in this workspace",
                            tc.tools.len(),
                            tc.total_tools
                        ));
                    }
                });
                if toggle_clicked {
                    ui.ctx().data_mut(|d| d.insert_temp(expand_id, !expanded));
                }
            }
        });

    let rect = frame_resp.response.rect;
    design::specimen_card_chrome(ui.painter(), rect, radius, None, p, dark);
    let inset = 6.0_f32.min((rect.height() * 0.25_f32).max(2.0_f32));
    paint_workbench_spine(ui.painter(), rect, teal, emerald, inset);
}

/// Top N strongest inclination axes for a persona, sorted by magnitude/positive drive.
pub(super) fn top_drives(eval: &Evaluation, count: usize) -> Vec<(String, f64)> {
    let mut pairs: Vec<(String, f64)> = eval
        .outputs
        .iter()
        .map(|(k, v)| (k.clone(), v.value))
        .collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
    pairs.truncate(count);
    pairs
}

pub(super) const PEER_CONCERN_COLOR: Color32 = Color32::from_rgb(237, 133, 130);

/// Framed monospace verification stamp paired with a `14.0_f32` concentric vector medallion.
pub(super) fn verification_seal_stamp(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    is_issue: bool,
    hover: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let wash = dual_wash(p, dark, color);
    let stroke_col = p
        .border
        .lerp_to_gamma(ink, if dark { 0.58_f32 } else { 0.48_f32 });
    let medallion_d = 14.0_f32;
    let pad = egui::vec2(6.0_f32, 3.0_f32);
    let gap = 5.0_f32;
    let max_text_w =
        (ui.max_rect().width() - medallion_d - gap - pad.x * 2.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .strong()
            .extra_letter_spacing(0.6_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let text_w = galley.size().x;
    let text_h = galley.size().y;
    let size = egui::vec2(
        (pad.x * 2.0_f32 + medallion_d + gap + text_w).min(ui.max_rect().width().max(60.0_f32)),
        medallion_d.max(text_h) + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        wash,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.left() + pad.x + medallion_d * 0.5_f32, rect.center().y);
    paint_seal_medallion(ui.painter(), center, medallion_d, color, p, dark, is_issue);
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x + medallion_d + gap,
            rect.center().y - text_h * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

/// Framed monospace operator-acceptance stamp used when an operator accepted an edition
/// that has zero recorded receiving checks — visually and verbally distinct from `VERIFIED SEAL`.
pub(super) fn operator_accepted_stamp(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    clickable: bool,
    hover: &str,
) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let mark_d = 12.0_f32;
    let pad = egui::vec2(6.0_f32, 3.0_f32);
    let gap = 5.0_f32;
    let max_text_w =
        (ui.max_rect().width() - mark_d - gap - pad.x * 2.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .strong()
            .extra_letter_spacing(0.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let text_w = galley.size().x;
    let text_h = galley.size().y;
    let size = egui::vec2(
        (pad.x * 2.0_f32 + mark_d + gap + text_w).min(ui.max_rect().width().max(60.0_f32)),
        mark_d.max(text_h) + pad.y * 2.0_f32,
    );
    let sense = if clickable {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(size, sense);
    let hovered = clickable && resp.hovered();
    let wash = if hovered {
        p.panel
            .lerp_to_gamma(color, if dark { 0.22_f32 } else { 0.14_f32 })
    } else {
        dual_wash(p, dark, color)
    };
    let ink = p.ink_on(color, wash);
    let stroke_col = p.border.lerp_to_gamma(
        ink,
        if hovered {
            if dark { 0.72_f32 } else { 0.62_f32 }
        } else if dark {
            0.52_f32
        } else {
            0.44_f32
        },
    );
    ui.painter().rect(
        rect,
        5,
        wash,
        Stroke::new(1.0_f32, stroke_col),
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.left() + pad.x + mark_d * 0.5_f32, rect.center().y);
    let outer_r = mark_d * 0.5_f32;
    ui.painter().circle_stroke(center, outer_r, Stroke::new(1.05_f32, ink));
    let d = 2.4_f32;
    let diamond = vec![
        egui::pos2(center.x, center.y - d),
        egui::pos2(center.x + d, center.y),
        egui::pos2(center.x, center.y + d),
        egui::pos2(center.x - d, center.y),
    ];
    ui.painter()
        .add(egui::Shape::closed_line(diamond, Stroke::new(1.05_f32, ink)));
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x + mark_d + gap,
            rect.center().y - text_h * 0.5_f32,
        ),
        galley,
        ink,
    );
    if clickable {
        resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if !hover.is_empty() {
        resp = resp.on_hover_text(hover);
    }
    clickable && resp.clicked()
}

pub(super) fn dual_wash(p: theme::Palette, _dark: bool, color: Color32) -> Color32 {
    p.wash(color)
}

pub(super) fn dual_border(p: theme::Palette, _dark: bool, color: Color32) -> Color32 {
    p.border_for(color)
}

pub(super) fn folio_shadow(dark: bool) -> egui::Shadow {
    theme::Palette::new(dark).shadow()
}

/// Paints a concentric vector double-circle blueprint seal medallion (`diameter` px)
/// with either a vector checkmark (verified) or exclamation mark (issue).
pub(super) fn paint_seal_medallion(
    painter: &egui::Painter,
    center: egui::Pos2,
    diameter: f32,
    color: Color32,
    p: theme::Palette,
    dark: bool,
    is_issue: bool,
) {
    let ink = p.ink(color);
    let wash = dual_wash(p, dark, color);
    let outer_r = diameter * 0.5_f32;
    let inner_r = (outer_r - 2.1_f32).max(2.5_f32);
    painter.circle_filled(center, outer_r, wash);
    painter.circle_stroke(center, outer_r, Stroke::new(1.1_f32, ink));
    painter.circle_stroke(
        center,
        inner_r,
        Stroke::new(
            0.65_f32,
            p.border
                .lerp_to_gamma(ink, if dark { 0.65_f32 } else { 0.55_f32 }),
        ),
    );
    let s = inner_r * 0.62_f32;
    if is_issue {
        painter.line_segment(
            [
                egui::pos2(center.x, center.y - s * 0.85_f32),
                egui::pos2(center.x, center.y + s * 0.16_f32),
            ],
            Stroke::new(1.45_f32, ink),
        );
        painter.circle_filled(egui::pos2(center.x, center.y + s * 0.72_f32), 0.9_f32, ink);
    } else {
        let pts = vec![
            egui::pos2(center.x - s * 0.85_f32, center.y + s * 0.05_f32),
            egui::pos2(center.x - s * 0.18_f32, center.y + s * 0.72_f32),
            egui::pos2(center.x + s * 0.92_f32, center.y - s * 0.62_f32),
        ];
        painter.add(egui::Shape::line(pts, Stroke::new(1.45_f32, ink)));
    }
}

fn last_page(total: usize, size: usize) -> usize {
    total.saturating_sub(1) / size
}

/// Detect Graphite (dark) vs Paper (light) directly from the active theme palette.
pub(super) fn palette_is_dark(p: theme::Palette) -> bool {
    p.dark
}

/// Stroke a symmetric dashed reference circle aligned with radial spokes so the
/// neutral `0.0` boundary separates positive (`> 0`) from restrained (`< 0`) poles.
pub fn paint_dashed_circle(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke: Stroke,
    dashes: usize,
) {
    let dashes = dashes.max(8);
    let step = std::f32::consts::TAU / dashes as f32;
    let dash_span = step * 0.55_f32;
    for i in 0..dashes {
        let mid = std::f32::consts::TAU * i as f32 / dashes as f32 - std::f32::consts::FRAC_PI_2;
        let a0 = mid - dash_span * 0.5_f32;
        let a1 = mid + dash_span * 0.5_f32;
        let p0 = center + vec2(a0.cos() * radius, a0.sin() * radius);
        let pm = center + vec2(mid.cos() * radius, mid.sin() * radius);
        let p1 = center + vec2(a1.cos() * radius, a1.sin() * radius);
        painter.add(egui::Shape::line(vec![p0, pm, p1], stroke));
    }
}

pub(super) const RADAR_ZERO_RATIO: f32 = 0.57_f32;

const PULSE_EMERALD: Color32 = Color32::from_rgb(82, 206, 152);

#[derive(Clone, Copy)]
struct ToolchainChipStyle {
    fg: Color32,
    fill: Color32,
    stroke: Color32,
    dot: Option<Color32>,
    font_size: f32,
}

/// Perimeter text anchor matching a spoke's unit direction `(cos_a, sin_a)` so
/// labels project cleanly outward without clipping against card edges.
fn radar_label_align(cos_a: f32, sin_a: f32) -> egui::Align2 {
    if cos_a.abs() < 0.2_f32 {
        if sin_a < 0.0_f32 {
            egui::Align2::CENTER_BOTTOM
        } else {
            egui::Align2::CENTER_TOP
        }
    } else if cos_a > 0.0_f32 {
        if sin_a < -0.75_f32 {
            egui::Align2::LEFT_BOTTOM
        } else if sin_a > 0.75_f32 {
            egui::Align2::LEFT_TOP
        } else {
            egui::Align2::LEFT_CENTER
        }
    } else if sin_a < -0.75_f32 {
        egui::Align2::RIGHT_BOTTOM
    } else if sin_a > 0.75_f32 {
        egui::Align2::RIGHT_TOP
    } else {
        egui::Align2::RIGHT_CENTER
    }
}

fn canonical_axis_abbr(id: &str) -> Option<&'static str> {
    match id {
        "exploration" => Some("Expl"),
        "initiative" => Some("Init"),
        "persistence" => Some("Pers"),
        "verification" => Some("Verif"),
        "clarification" => Some("Clar"),
        "challenge" => Some("Chal"),
        "collaboration" => Some("Coll"),
        "warmth" => Some("Warm"),
        "assertiveness" => Some("Asst"),
        "detail" => Some("Det"),
        "revision" => Some("Rev"),
        "integration" => Some("Intg"),
        _ => None,
    }
}

/// Canonical compact `'static` label for the 12 behavioral inclination axes.
#[allow(dead_code)]
pub fn short_axis_label(id: &str) -> &'static str {
    canonical_axis_abbr(id).unwrap_or("Axis")
}

/// Crisp canonical short label for a radar spoke so perimeter text stays compact.
pub(super) fn radar_axis_label(id: &str) -> &str {
    canonical_axis_abbr(id).unwrap_or(id)
}

/// Choose a spoke-aligned dash count for the neutral `0.0` ring based on radar size.
pub(super) fn radar_zero_dashes(radius: f32, spokes: usize) -> usize {
    let raw = if radius < 32.0_f32 {
        spokes
    } else if radius < 68.0_f32 {
        spokes * 2
    } else {
        spokes * 3
    };
    raw.clamp(12, 48)
}

/// Paint a crisp `13×13px` 6-sided machined hex-socket workbench beacon.
fn paint_hex_socket_beacon(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let center = rect.center();
    let outer_r = (rect.width().min(rect.height()) * 0.46_f32).max(3.5_f32);
    let inner_r = outer_r * 0.56_f32;
    let hex_pts = |r: f32| -> Vec<Pos2> {
        (0..6)
            .map(|k| {
                let a = (k as f32) * (std::f32::consts::TAU / 6.0_f32) - std::f32::consts::FRAC_PI_6;
                center + vec2(a.cos() * r, a.sin() * r)
            })
            .collect()
    };
    let ink = p.ink(color);
    let outer = hex_pts(outer_r);
    let inner = hex_pts(inner_r);
    let body_fill = p
        .plinth
        .lerp_to_gamma(color, if dark { 0.28_f32 } else { 0.16_f32 });
    painter.add(egui::Shape::convex_polygon(
        outer.clone(),
        body_fill,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(outer, Stroke::new(1.15_f32, ink)));
    painter.add(egui::Shape::convex_polygon(
        inner.clone(),
        p.plinth,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::closed_line(
        inner,
        Stroke::new(0.7_f32, p.hairline.lerp_to_gamma(ink, 0.35_f32)),
    ));
    let pin_col = p.ink(PULSE_EMERALD);
    painter.circle_filled(center, (outer_r * 0.27_f32).max(1.3_f32), pin_col);
    if dark {
        painter.circle_filled(
            center + vec2(0.45_f32, -0.45_f32),
            0.75_f32,
            Color32::from_rgb(245, 255, 248),
        );
    }
}

/// Semantic workbench domain color for an installed autonomous CLI executable.
fn toolchain_domain_color(tool: &str) -> Color32 {
    let base = tool
        .rsplit('/')
        .next()
        .unwrap_or(tool)
        .trim()
        .to_ascii_lowercase();
    if base.starts_with("python")
        || base.starts_with("pip")
        || base.starts_with("py")
        || matches!(
            base.as_str(),
            "uv" | "ruff"
                | "mypy"
                | "black"
                | "flake8"
                | "jupyter"
                | "ipython"
                | "conda"
                | "poetry"
                | "pdm"
                | "hatch"
                | "flask"
                | "uvicorn"
                | "gunicorn"
        )
    {
        PULSE_SKY
    } else if matches!(
        base.as_str(),
        "node"
            | "npm"
            | "npx"
            | "yarn"
            | "pnpm"
            | "bun"
            | "deno"
            | "tsc"
            | "tsx"
            | "eslint"
            | "prettier"
            | "vite"
            | "esbuild"
            | "webpack"
            | "playwright"
            | "vitest"
            | "jest"
    ) {
        PULSE_EMERALD
    } else if matches!(
        base.as_str(),
        "cargo"
            | "rustc"
            | "rustfmt"
            | "rustup"
            | "clippy"
            | "gcc"
            | "g++"
            | "clang"
            | "clang++"
            | "cmake"
            | "make"
            | "ninja"
            | "meson"
            | "lld"
            | "gdb"
            | "go"
            | "zig"
            | "maturin"
            | "pkg-config"
    ) {
        theme::ACCENT
    } else if base.starts_with("kicad")
        || base.starts_with("freecad")
        || matches!(
            base.as_str(),
            "openscad"
                | "ngspice"
                | "spice"
                | "iverilog"
                | "verilator"
                | "yosys"
                | "gerbv"
                | "gmsh"
                | "calculix"
                | "ccx"
                | "blender"
                | "meshlab"
                | "povray"
        )
    {
        PULSE_GOLD
    } else if matches!(
        base.as_str(),
        "pandoc"
            | "pdflatex"
            | "xelatex"
            | "lualatex"
            | "typst"
            | "latexmk"
            | "gs"
            | "pdftoppm"
            | "pdfinfo"
            | "mutool"
            | "convert"
            | "magick"
            | "ffmpeg"
            | "ffprobe"
            | "sox"
            | "dot"
            | "graphviz"
            | "inkscape"
            | "rsvg-convert"
            | "d2"
            | "mmdc"
    ) {
        PURPLE
    } else {
        TEAL
    }
}

fn toolchain_pill(
    ui: &mut Ui,
    text: &str,
    style: ToolchainChipStyle,
    click_id: Option<egui::Id>,
    tooltip: Option<&str>,
) -> egui::Response {
    let rich = RichText::new(text)
        .monospace()
        .size(style.font_size)
        .color(style.fg);
    let pad_l = if style.dot.is_some() { 15.0_f32 } else { 7.0_f32 };
    let pad_r = 7.0_f32;
    let pad_y = 2.5_f32;
    let clip_cap = ui.clip_rect().width().clamp(88.0_f32, 320.0_f32);
    let max_row_w = if ui.max_rect().width().is_finite() && ui.max_rect().width() >= 88.0_f32 {
        ui.max_rect().width().min(clip_cap)
    } else {
        clip_cap
    };
    let max_text_w = (max_row_w - pad_l - pad_r).max(28.0_f32);
    let natural = egui::WidgetText::from(rich.clone()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let clipped = natural.size().x > max_text_w;
    let galley = if clipped {
        egui::WidgetText::from(rich).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_text_w,
            egui::FontSelection::Default,
        )
    } else {
        natural
    };
    let desired = vec2(
        (galley.size().x + pad_l + pad_r).ceil().min(max_row_w),
        (galley.size().y + pad_y * 2.0_f32).ceil(),
    );
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::hover());
    if let Some(id) = click_id {
        resp = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let hovered = click_id.is_some() && (resp.hovered() || resp.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0_f32, style.fill);
    painter.rect_stroke(
        rect,
        5.0_f32,
        Stroke::new(
            if hovered { 1.0_f32 } else { 0.8_f32 },
            if hovered { style.fg } else { style.stroke },
        ),
        egui::StrokeKind::Inside,
    );
    if let Some(dot_col) = style.dot {
        let dot_c = pos2(rect.left() + 7.5_f32, rect.center().y);
        painter.circle_filled(dot_c, 3.6_f32, dot_col.gamma_multiply(0.20_f32));
        painter.circle_filled(dot_c, 2.2_f32, dot_col);
    }
    painter.galley(
        pos2(
            rect.left() + pad_l,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        style.fg,
    );
    if let Some(tip) = tooltip {
        resp = resp.on_hover_text(tip);
    } else if clipped {
        resp = resp.on_hover_text(text);
    }
    resp
}

/// Paint a `3px` vertical Teal → Emerald workbench spine via a 4-vertex GPU mesh.
fn paint_workbench_spine(
    painter: &egui::Painter,
    rect: Rect,
    top_col: Color32,
    bot_col: Color32,
    inset: f32,
) {
    let x0 = rect.left() + 1.5_f32;
    let x1 = x0 + 3.0_f32;
    let y0 = rect.top() + inset;
    let y1 = rect.bottom() - inset;
    if y1 <= y0 + 2.0_f32 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(pos2(x0, y0), top_col);
    mesh.colored_vertex(pos2(x1, y0), top_col);
    mesh.colored_vertex(pos2(x1, y1), bot_col);
    mesh.colored_vertex(pos2(x0, y1), bot_col);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    let cap_x = (x0 + x1) * 0.5_f32;
    painter.circle_filled(pos2(cap_x, y0), 1.5_f32, top_col);
    painter.circle_filled(pos2(cap_x, y1), 1.5_f32, bot_col);
}

pub(super) struct DeliveryCheckSummary {
    pub(super) total: usize,
    pub(super) passed: usize,
    pub(super) issues: usize,
    latest_detail: Option<String>,
}

impl DeliveryCheckSummary {
    pub(super) fn all_passed(&self) -> bool {
        self.total > 0 && self.passed == self.total && self.issues == 0
    }

    pub(super) fn has_issues(&self) -> bool {
        self.issues > 0
    }

    pub(super) fn is_partially_resolved(&self) -> bool {
        self.issues == 0 && self.passed > 0 && self.passed < self.total
    }

    pub(super) fn hover_text(&self) -> String {
        let mut hover = format!(
            "Receiving verification: {}",
            counted(self.total as u64, "run", "runs")
        );
        let unresolved = self.total.saturating_sub(self.passed + self.issues);
        let mut parts = Vec::new();
        if self.passed > 0 {
            parts.push(format!("{} passed", self.passed));
        }
        if self.issues > 0 {
            parts.push(format!("{} with issues", self.issues));
        }
        if unresolved > 0 {
            parts.push(format!("{unresolved} awaiting details"));
        }
        if !parts.is_empty() {
            hover.push_str(&format!(" ({})", parts.join(", ")));
        }
        if let Some(detail) = &self.latest_detail {
            hover.push_str(&format!("\nLatest: {detail}"));
        }
        hover
    }
}

impl App {
    pub(super) fn delivery_check_summary(&self, href: &str) -> Option<DeliveryCheckSummary> {
        let seqs = self.home_index.receiving_checks(href);
        if seqs.is_empty() {
            return None;
        }
        let mut passed = 0usize;
        let mut issues = 0usize;
        let mut latest_detail: Option<String> = None;
        for &seq in seqs {
            let Ok(idx) = self
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            else {
                continue;
            };
            let ev = &self.events[idx];
            let check = &ev["body"];
            let (status_txt, ok) = classify_receiving_check(check);
            if ok {
                passed += 1;
            } else {
                issues += 1;
            }
            let checker = self.label(s(ev, "actor"));
            let program = s(check, "program");
            let mut parts = Vec::new();
            if !checker.is_empty() {
                parts.push(checker.to_owned());
            }
            if !program.is_empty() {
                parts.push(program.to_owned());
            }
            parts.push(status_txt);
            latest_detail = Some(parts.join(" · "));
        }
        Some(DeliveryCheckSummary {
            total: seqs.len(),
            passed,
            issues,
            latest_detail,
        })
    }
}

pub(super) fn classify_receiving_check(check: &Value) -> (String, bool) {
    if check["timed_out"] == true {
        ("Timed out".to_owned(), false)
    } else if check["cancelled"] == true {
        ("Cancelled".to_owned(), false)
    } else if check["process_started"] != true {
        ("Did not start".to_owned(), false)
    } else if let Some(code) = check["exit_code"].as_i64() {
        let missing = check["missing_outputs"]
            .as_array()
            .is_some_and(|items| !items.is_empty());
        let has_error = !check["error"].is_null()
            && check["error"]
                .as_str()
                .map_or(true, |e| !e.trim().is_empty());
        if missing {
            (format!("Exit {code} · missing output"), false)
        } else if has_error {
            (format!("Exit {code} · error"), false)
        } else {
            let ok = code == 0 && check["success"].as_bool() != Some(false);
            let status = if code == 0 && !ok {
                "Exit 0 · failed".to_owned()
            } else {
                format!("Exit {code}")
            };
            (status, ok)
        }
    } else {
        ("Interrupted".to_owned(), false)
    }
}

const PULSE_SKY: Color32 = Color32::from_rgb(121, 166, 230);

const PULSE_GOLD: Color32 = Color32::from_rgb(238, 178, 88);

/// Atomic pill badge that measures its text before allocation so `horizontal_wrapped`
/// always wraps cleanly onto the next row with zero right-edge overflow.
pub(super) fn micro_badge(ui: &mut Ui, text: &str, color: Color32, hover: &str) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let max_text_w = (ui.max_rect().width() - 16.0_f32).max(40.0_f32);
    let galley = egui::WidgetText::from(RichText::new(text).size(11.5_f32)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(6.0_f32, 2.5_f32);
    let size = egui::vec2(
        (galley.size().x + pad.x * 2.0_f32).min(ui.max_rect().width().max(40.0_f32)),
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        5,
        dual_wash(p, dark, color),
        Stroke::new(0.8_f32, dual_border(p, dark, color)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

