//! Small shared widgets and helpers used across the Stage and deep tools.
use super::*;
use ai_personas::persona_model::Evaluation;
use eframe::egui::{pos2, vec2, Pos2, Rect, Sense};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    sync::Arc,
};

thread_local! {
    static PROVENANCE_KEY: RefCell<(String, String)> =
        const { RefCell::new((String::new(), String::new())) };
    static TOOLCHAIN_TEXT_CACHE: RefCell<ToolchainTextCache> =
        RefCell::new(ToolchainTextCache::default());
    static DELIVERY_CHECK_CACHE: RefCell<DeliveryCheckCache> =
        RefCell::new(DeliveryCheckCache::default());
}

const DELIVERY_CHECK_CACHE_LIMIT: usize = 512;

#[derive(Default)]
struct ToolchainTextCache {
    directories: Vec<String>,
    env_tooltip: Arc<str>,
    path_joined: Arc<str>,
    visible_dir_count: usize,
    initialized: bool,
}

#[derive(Default, PartialEq, Eq)]
struct DeliveryCheckCacheKey {
    root: PathBuf,
    home_gen: u64,
    events_len: usize,
    first_seq: i64,
    last_seq: i64,
}

#[derive(Default)]
struct DeliveryCheckCache {
    key: DeliveryCheckCacheKey,
    entries: HashMap<String, DeliveryCheckSummary>,
}

fn lowercase_ascii_stack<'a>(s: &'a str, buf: &'a mut [u8; 24]) -> Cow<'a, str> {
    if !s.bytes().any(|b| b.is_ascii_uppercase()) {
        return Cow::Borrowed(s);
    }
    if s.len() <= buf.len() {
        for (dst, &src) in buf.iter_mut().zip(s.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lowered) = std::str::from_utf8(&buf[..s.len()]) {
            return Cow::Borrowed(lowered);
        }
    }
    Cow::Owned(s.to_ascii_lowercase())
}

fn lookup_provenance<'a>(
    map: &'a BTreeMap<(String, String), Value>,
    work: &str,
    person: &str,
) -> Option<&'a Value> {
    PROVENANCE_KEY.with(|cell| {
        let mut key = cell.borrow_mut();
        if key.0.as_str() != work {
            key.0.clear();
            key.0.push_str(work);
        }
        if key.1.as_str() != person {
            key.1.clear();
            key.1.push_str(person);
        }
        map.get(&*key)
    })
}

fn cached_toolchain_text(directories: &[String]) -> (Arc<str>, Arc<str>, usize) {
    TOOLCHAIN_TEXT_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.initialized && cache.directories.as_slice() == directories {
            return (
                Arc::clone(&cache.env_tooltip),
                Arc::clone(&cache.path_joined),
                cache.visible_dir_count,
            );
        }
        let has_venv_bin = directories.iter().any(|d| d == ".venv/bin");
        let mut path_joined = String::new();
        let mut visible_dir_count = 0usize;
        for d in directories {
            if d == ".venv" && has_venv_bin {
                continue;
            }
            if visible_dir_count > 0 {
                path_joined.push_str(" : ");
            }
            path_joined.push_str(d);
            visible_dir_count += 1;
        }
        let mut env_tooltip = String::with_capacity(280 + directories.len() * 16);
        env_tooltip.push_str(
            "Workspace-local autonomous toolchain shared by all personas in command.local (directory: \"workspace\").\n\
             • PATH prepends .bin, .venv/bin, .local/bin, .local/usr/bin, node_modules/.bin\n\
             • VIRTUAL_ENV is set when .venv exists\n\
             • LD_LIBRARY_PATH prepends .lib, .local/lib, .local/usr/lib\n\
             Active directories: ",
        );
        if directories.is_empty() {
            env_tooltip.push_str("none");
        } else {
            for (i, d) in directories.iter().enumerate() {
                if i > 0 {
                    env_tooltip.push_str(", ");
                }
                env_tooltip.push_str(d);
            }
        }
        cache.directories.clear();
        cache.directories.extend(directories.iter().cloned());
        cache.env_tooltip = Arc::from(env_tooltip);
        cache.path_joined = Arc::from(path_joined);
        cache.visible_dir_count = visible_dir_count;
        cache.initialized = true;
        (
            Arc::clone(&cache.env_tooltip),
            Arc::clone(&cache.path_joined),
            visible_dir_count,
        )
    })
}

pub(super) fn short_text(value: &str, limit: usize) -> String {
    let mut head = String::with_capacity(value.len().min(limit).saturating_add(4));
    let mut count = 0usize;
    let mut next_char = None;
    for (i, word) in value.split_whitespace().enumerate() {
        if i > 0 {
            if count == limit {
                next_char = Some(' ');
                break;
            }
            head.push(' ');
            count += 1;
        }
        if count == limit {
            next_char = word.chars().next();
            break;
        }
        let rem = limit - count;
        if word.is_ascii() && word.len() <= rem {
            head.push_str(word);
            count += word.len();
            continue;
        }
        for c in word.chars() {
            if count == limit {
                next_char = Some(c);
                break;
            }
            head.push(c);
            count += 1;
        }
        if next_char.is_some() {
            break;
        }
    }
    document::truncate_head(head, next_char, limit)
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
    let mut stack = [0u8; 24];
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| lowercase_ascii_stack(e, &mut stack))
        .unwrap_or(Cow::Borrowed(""));
    match ext.as_ref() {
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
    let cull_margin = radius + if show_labels { 80.0_f32 } else { 4.0_f32 };
    if !painter.clip_rect().intersects(Rect::from_center_size(
        center,
        vec2(cull_margin * 2.0_f32, cull_margin * 2.0_f32),
    )) {
        return;
    }
    let dark = palette_is_dark(p);
    let n = contract.outputs.len().max(1);
    let mut stack_dirs = [(0.0_f32, 0.0_f32); 16];
    let mut heap_dirs = Vec::new();
    let dirs: &mut [(f32, f32)] = if n <= stack_dirs.len() {
        &mut stack_dirs[..n]
    } else {
        heap_dirs.resize(n, (0.0_f32, 0.0_f32));
        &mut heap_dirs
    };
    let label_pad = if radius <= 56.0_f32 { 8.0_f32 } else { 10.0_f32 };
    let label_size = if radius <= 56.0_f32 { 9.0_f32 } else { 9.5_f32 };
    let spoke_stroke = if dark {
        Stroke::new(0.5_f32, p.border.gamma_multiply(0.5_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.28_f32))
    };
    let label_font = FontId::monospace(label_size);
    for (i, dir) in dirs.iter_mut().enumerate() {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let (sin_a, cos_a) = angle.sin_cos();
        *dir = (cos_a, sin_a);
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
                    label_font.clone(),
                    p.muted,
                );
            }
        }
    }
    let point_for = |i: usize, val: f64| -> Pos2 {
        let (cos_a, sin_a) = dirs[i];
        let norm = ((val as f32).clamp(-1.0_f32, 1.0_f32) + 1.0_f32) * 0.5_f32;
        let r = radius * (0.14_f32 + 0.86_f32 * norm);
        center + vec2(cos_a * r, sin_a * r)
    };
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
        let len = pts.len();
        if len >= 3 {
            // Single (n + 1)-vertex triangle-fan Mesh from center for clean translucent fill even for concave stars
            let ink = p.ink(hue);
            let fill = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.20_f32 });
            let mut mesh = egui::Mesh::default();
            mesh.reserve_vertices(len + 1);
            mesh.reserve_triangles(len);
            mesh.colored_vertex(center, fill);
            for &pt in &pts {
                mesh.colored_vertex(pt, fill);
            }
            let len_u32 = len as u32;
            for i in 0..len_u32 {
                mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % len_u32));
            }
            painter.add(mesh);
            if show_labels {
                if len <= 16 {
                    let mut dots = [Pos2::ZERO; 16];
                    dots[..len].copy_from_slice(&pts);
                    painter.add(egui::Shape::closed_line(pts, Stroke::new(1.6_f32, ink)));
                    painter.extend(
                        dots[..len]
                            .iter()
                            .map(|&pt| egui::Shape::circle_filled(pt, 2.2_f32, ink)),
                    );
                } else {
                    painter.add(egui::Shape::closed_line(
                        pts.clone(),
                        Stroke::new(1.6_f32, ink),
                    ));
                    painter.extend(
                        pts.into_iter()
                            .map(|pt| egui::Shape::circle_filled(pt, 2.2_f32, ink)),
                    );
                }
            } else {
                painter.add(egui::Shape::closed_line(pts, Stroke::new(1.6_f32, ink)));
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
    if !app.snapshot.appraisal_provenance.is_empty() && !app.snapshot.evaluations.is_empty() {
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
            let Some(eval_ref) = part["last_evaluation"].as_str() else {
                continue;
            };
            let prov = lookup_provenance(&app.snapshot.appraisal_provenance, work, person);
            if prov.and_then(|v| v["basis"].as_str()) == Some("contextual") {
                if let Some(eval) = app.snapshot.evaluations.get(eval_ref) {
                    let label = if prov.and_then(|v| v["method"].as_str())
                        == Some("pre_decision_appraisal")
                    {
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
        let person_running = match &app.runner_observation {
            ai_personas::neural::live::RunnerObservation::Observed { workers, .. } => {
                workers.contains_key(person)
            }
            _ => false,
        } || app.snapshot.active.iter().any(|c| c["actor"] == person)
            || app
                .snapshot
                .active_effects
                .iter()
                .any(|e| e["actor"] == person && e["state"] == "dispatched");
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
    let (env_tooltip, path_joined, visible_dir_count) = cached_toolchain_text(&tc.directories);
    let count_badge = if tc.total_tools > 0 {
        counted(tc.total_tools as u64, "tool", "tools")
    } else {
        counted(visible_dir_count as u64, "dir", "dirs")
    };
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
                if ui.is_rect_visible(beacon_r.expand(2.0_f32)) {
                    paint_hex_socket_beacon(ui.painter(), beacon_r, TEAL, teal, emerald, p, dark);
                }
                beacon_resp.on_hover_text(env_tooltip.as_ref());

                ui.label(design::caption("Autonomous toolchain", teal))
                    .on_hover_text(env_tooltip.as_ref());
                theme::badge(ui, &count_badge, TEAL);

                if visible_dir_count > 0 {
                    let dir_size = if compact { 9.5_f32 } else { 10.5_f32 };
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
                        RichText::new(path_joined.as_ref()).monospace().size(dir_size),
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
                    if ui.is_rect_visible(rail_r.expand(2.0_f32)) {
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
                    }
                    rail_resp.on_hover_text(env_tooltip.as_ref());
                }
            });

            if !tc.tools.is_empty() {
                ui.add_space(if compact { 5.0_f32 } else { 7.0_f32 });
                let pill_font = if compact { 10.5_f32 } else { 11.0_f32 };
                let mut toggle_clicked = false;
                let mut domain_styles: [Option<ToolchainChipStyle>; 6] = [None; 6];
                let fill_t = if dark { 0.10_f32 } else { 0.06_f32 };
                let stroke_t = if dark { 0.40_f32 } else { 0.32_f32 };
                let fg_t = if dark { 0.24_f32 } else { 0.18_f32 };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
                    for tool in tc.tools.iter().take(shown_count) {
                        let domain = toolchain_domain_index(tool);
                        let style = *domain_styles[domain].get_or_insert_with(|| {
                            let dom_col = p.ink(TOOLCHAIN_DOMAIN_COLORS[domain]);
                            ToolchainChipStyle {
                                fg: p.text.lerp_to_gamma(dom_col, fg_t),
                                fill: p.field.lerp_to_gamma(dom_col, fill_t),
                                stroke: p.border.lerp_to_gamma(dom_col, stroke_t),
                                dot: Some(dom_col),
                                font_size: pill_font,
                            }
                        });
                        toolchain_pill(ui, tool, style, None, None);
                    }
                    if can_expand {
                        let toggle_label: Cow<'_, str> = if expanded {
                            Cow::Borrowed("Show fewer")
                        } else {
                            Cow::Owned(format!("+{hidden_count} more"))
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
                            toggle_label.as_ref(),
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
    if ui.is_rect_visible(rect.expand(2.0_f32)) {
        design::specimen_card_chrome(ui.painter(), rect, radius, None, p, dark);
        let inset = 6.0_f32.min((rect.height() * 0.25_f32).max(2.0_f32));
        paint_workbench_spine(ui.painter(), rect, teal, emerald, inset);
    }
}

/// Top N strongest inclination axes for a persona, sorted by magnitude/positive drive.
pub(super) fn top_drives(eval: &Evaluation, count: usize) -> Vec<(String, f64)> {
    if count == 0 || eval.outputs.is_empty() {
        return Vec::new();
    }
    let len = eval.outputs.len();
    let take = count.min(len);
    if len <= 16 {
        let mut stack = [("", 0.0_f64); 16];
        for (slot, (k, v)) in stack.iter_mut().zip(eval.outputs.iter()) {
            *slot = (k.as_str(), v.value);
        }
        let slice = &mut stack[..len];
        slice.sort_by(|a, b| b.1.total_cmp(&a.1));
        slice[..take]
            .iter()
            .map(|&(k, v)| (k.to_owned(), v))
            .collect()
    } else {
        let mut pairs: Vec<(&str, f64)> = eval
            .outputs
            .iter()
            .map(|(k, v)| (k.as_str(), v.value))
            .collect();
        pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
        pairs
            .into_iter()
            .take(take)
            .map(|(k, v)| (k.to_owned(), v))
            .collect()
    }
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
    if ui.is_rect_visible(rect.expand(2.0_f32)) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let ink = p.ink(color);
        let wash = dual_wash(p, dark, color);
        let stroke_col = p
            .border
            .lerp_to_gamma(ink, if dark { 0.58_f32 } else { 0.48_f32 });
        ui.painter().rect(
            rect,
            5,
            wash,
            Stroke::new(1.0_f32, stroke_col),
            egui::StrokeKind::Inside,
        );
        let center = egui::pos2(rect.left() + pad.x + medallion_d * 0.5_f32, rect.center().y);
        paint_seal_medallion_styled(ui.painter(), center, medallion_d, ink, wash, p, dark, is_issue);
        ui.painter().galley(
            egui::pos2(
                rect.left() + pad.x + medallion_d + gap,
                rect.center().y - text_h * 0.5_f32,
            ),
            galley,
            ink,
        );
    }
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
    if ui.is_rect_visible(rect.expand(2.0_f32)) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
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
    }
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
    paint_seal_medallion_styled(painter, center, diameter, ink, wash, p, dark, is_issue);
}

fn paint_seal_medallion_styled(
    painter: &egui::Painter,
    center: egui::Pos2,
    diameter: f32,
    ink: Color32,
    wash: Color32,
    p: theme::Palette,
    dark: bool,
    is_issue: bool,
) {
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
    let half_span = step * 0.275_f32;
    let (hs_sin, hs_cos) = half_span.sin_cos();
    painter.extend((0..dashes).map(|i| {
        let mid = std::f32::consts::TAU * i as f32 / dashes as f32 - std::f32::consts::FRAC_PI_2;
        let (sin_m, cos_m) = mid.sin_cos();
        let cos_0 = cos_m * hs_cos + sin_m * hs_sin;
        let sin_0 = sin_m * hs_cos - cos_m * hs_sin;
        let cos_1 = cos_m * hs_cos - sin_m * hs_sin;
        let sin_1 = sin_m * hs_cos + cos_m * hs_sin;
        let p0 = center + vec2(cos_0 * radius, sin_0 * radius);
        let pm = center + vec2(cos_m * radius, sin_m * radius);
        let p1 = center + vec2(cos_1 * radius, sin_1 * radius);
        egui::Shape::line(vec![p0, pm, p1], stroke)
    }));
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

const HEX_UNIT: [(f32, f32); 6] = [
    (0.866_025_4_f32, -0.5_f32),
    (0.866_025_4_f32, 0.5_f32),
    (0.0_f32, 1.0_f32),
    (-0.866_025_4_f32, 0.5_f32),
    (-0.866_025_4_f32, -0.5_f32),
    (0.0_f32, -1.0_f32),
];

/// Paint a crisp `13×13px` 6-sided machined hex-socket workbench beacon.
fn paint_hex_socket_beacon(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    ink: Color32,
    pin_col: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let center = rect.center();
    let outer_r = (rect.width().min(rect.height()) * 0.46_f32).max(3.5_f32);
    let inner_r = outer_r * 0.56_f32;
    let hex_pts = |r: f32| -> Vec<Pos2> {
        HEX_UNIT
            .iter()
            .map(|&(cx, cy)| center + vec2(cx * r, cy * r))
            .collect()
    };
    let outer = hex_pts(outer_r);
    let inner = hex_pts(inner_r);
    let body_fill = p
        .plinth
        .lerp_to_gamma(color, if dark { 0.28_f32 } else { 0.16_f32 });
    painter.add(egui::Shape::convex_polygon(
        outer,
        body_fill,
        Stroke::new(1.15_f32, ink),
    ));
    painter.add(egui::Shape::convex_polygon(
        inner,
        p.plinth,
        Stroke::new(0.7_f32, p.hairline.lerp_to_gamma(ink, 0.35_f32)),
    ));
    painter.circle_filled(center, (outer_r * 0.27_f32).max(1.3_f32), pin_col);
    if dark {
        painter.circle_filled(
            center + vec2(0.45_f32, -0.45_f32),
            0.75_f32,
            Color32::from_rgb(245, 255, 248),
        );
    }
}

const TOOLCHAIN_DOMAIN_COLORS: [Color32; 6] = [
    PULSE_SKY,
    PULSE_EMERALD,
    theme::ACCENT,
    PULSE_GOLD,
    PURPLE,
    TEAL,
];

/// Semantic workbench domain index for an installed autonomous CLI executable.
fn toolchain_domain_index(tool: &str) -> usize {
    let raw = tool.rsplit('/').next().unwrap_or(tool).trim();
    let mut stack = [0u8; 24];
    let base = lowercase_ascii_stack(raw, &mut stack);
    let base = base.as_ref();
    if base.starts_with("python")
        || base.starts_with("pip")
        || base.starts_with("py")
        || matches!(
            base,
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
        0
    } else if matches!(
        base,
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
        1
    } else if matches!(
        base,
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
        2
    } else if base.starts_with("kicad")
        || base.starts_with("freecad")
        || matches!(
            base,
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
        3
    } else if matches!(
        base,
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
        4
    } else {
        5
    }
}

fn toolchain_pill(
    ui: &mut Ui,
    text: &str,
    style: ToolchainChipStyle,
    click_id: Option<egui::Id>,
    tooltip: Option<&str>,
) -> egui::Response {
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
    let natural = egui::WidgetText::from(
        RichText::new(text)
            .monospace()
            .size(style.font_size)
            .color(style.fg),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::FontSelection::Default,
    );
    let clipped = natural.size().x > max_text_w;
    let galley = if clipped {
        egui::WidgetText::from(
            RichText::new(text)
                .monospace()
                .size(style.font_size)
                .color(style.fg),
        )
        .into_galley(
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
    if ui.is_rect_visible(rect.expand(2.0_f32)) {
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
    }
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

#[derive(Clone)]
pub(super) struct DeliveryCheckSummary {
    pub(super) total: usize,
    pub(super) passed: usize,
    pub(super) issues: usize,
    latest_detail: Option<Arc<str>>,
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
        let mut hover = String::with_capacity(
            64 + self.latest_detail.as_deref().map_or(0, |d| d.len() + 9),
        );
        if self.total < 1000 {
            let _ = write!(
                hover,
                "Receiving verification: {} {}",
                self.total,
                if self.total == 1 { "run" } else { "runs" }
            );
        } else {
            let _ = write!(
                hover,
                "Receiving verification: {}",
                counted(self.total as u64, "run", "runs")
            );
        }
        let unresolved = self.total.saturating_sub(self.passed + self.issues);
        if self.passed > 0 || self.issues > 0 || unresolved > 0 {
            hover.push_str(" (");
            let mut sep = false;
            if self.passed > 0 {
                let _ = write!(hover, "{} passed", self.passed);
                sep = true;
            }
            if self.issues > 0 {
                if sep {
                    hover.push_str(", ");
                }
                let _ = write!(hover, "{} with issues", self.issues);
                sep = true;
            }
            if unresolved > 0 {
                if sep {
                    hover.push_str(", ");
                }
                let _ = write!(hover, "{unresolved} awaiting details");
            }
            hover.push(')');
        }
        if let Some(detail) = self.latest_detail.as_deref() {
            hover.push_str("\nLatest: ");
            hover.push_str(detail);
        }
        hover
    }
}

fn receiving_check_passed(check: &Value) -> bool {
    check["timed_out"] != true
        && check["cancelled"] != true
        && check["process_started"] == true
        && check["exit_code"].as_i64() == Some(0)
        && check["missing_outputs"]
            .as_array()
            .is_none_or(|items| items.is_empty())
        && (check["error"].is_null()
            || check["error"]
                .as_str()
                .is_some_and(|e| e.trim().is_empty()))
        && check["success"].as_bool() != Some(false)
}

impl App {
    pub(super) fn delivery_check_summary(&self, href: &str) -> Option<DeliveryCheckSummary> {
        let seqs = self.home_index.receiving_checks(href);
        if seqs.is_empty() {
            return None;
        }
        let first_seq = self
            .events
            .first()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0);
        let last_seq = self
            .events
            .last()
            .and_then(|e| e["event"].as_i64())
            .unwrap_or(0);
        if let Some(cached) = DELIVERY_CHECK_CACHE.with(|cell| {
            let cache = cell.borrow();
            if cache.key.home_gen == self.home_index.generation
                && cache.key.events_len == self.events.len()
                && cache.key.first_seq == first_seq
                && cache.key.last_seq == last_seq
                && cache.key.root == self.root
            {
                cache.entries.get(href).cloned()
            } else {
                None
            }
        }) {
            return Some(cached);
        }
        let mut passed = 0usize;
        let mut issues = 0usize;
        let mut latest_idx: Option<usize> = None;
        let mut search_from = 0usize;
        let mut prev_seq = i64::MIN;
        for &seq in seqs {
            let base = if seq >= prev_seq { search_from } else { 0 };
            prev_seq = seq;
            let Ok(rel) = self.events[base..]
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            else {
                continue;
            };
            let idx = base + rel;
            search_from = idx + 1;
            let check = &self.events[idx]["body"];
            if receiving_check_passed(check) {
                passed += 1;
            } else {
                issues += 1;
            }
            latest_idx = Some(idx);
        }
        let latest_detail = latest_idx.map(|idx| {
            let ev = &self.events[idx];
            let check = &ev["body"];
            let (status_txt, _) = classify_receiving_check(check);
            let checker = self.label(s(ev, "actor"));
            let program = s(check, "program");
            let mut detail =
                String::with_capacity(checker.len() + program.len() + status_txt.len() + 6);
            if !checker.is_empty() {
                detail.push_str(checker);
            }
            if !program.is_empty() {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(program);
            }
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            detail.push_str(&status_txt);
            Arc::<str>::from(detail)
        });
        let summary = DeliveryCheckSummary {
            total: seqs.len(),
            passed,
            issues,
            latest_detail,
        };
        DELIVERY_CHECK_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            let same_key = cache.key.home_gen == self.home_index.generation
                && cache.key.events_len == self.events.len()
                && cache.key.first_seq == first_seq
                && cache.key.last_seq == last_seq
                && cache.key.root == self.root;
            if !same_key {
                cache.entries.clear();
                cache.key.root.clear();
                cache.key.root.push(&self.root);
                cache.key.home_gen = self.home_index.generation;
                cache.key.events_len = self.events.len();
                cache.key.first_seq = first_seq;
                cache.key.last_seq = last_seq;
            } else if cache.entries.len() >= DELIVERY_CHECK_CACHE_LIMIT {
                cache.entries.clear();
            }
            cache.entries.insert(href.to_owned(), summary.clone());
        });
        Some(summary)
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
    if ui.is_rect_visible(rect.expand(2.0_f32)) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let ink = p.ink(color);
        let border_col = p
            .border
            .lerp_to_gamma(ink, if dark { 0.42_f32 } else { 0.34_f32 });
        ui.painter().rect(
            rect,
            5,
            dual_wash(p, dark, color),
            Stroke::new(0.8_f32, border_col),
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
    }
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

