//! Living Ecosystem Observatory: spatial view of persona minds, live work,
//! peer collaboration flows, and produced deliverables/folders.
use super::*;
use ai_personas::persona_model::Evaluation;
use eframe::egui::{pos2, vec2, Pos2, Rect, Sense};

#[derive(Default)]
pub(super) struct Ecosystem {
    selected_person: String,
    activity_filter: Option<String>,
    selected_activity: Option<String>,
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
        "gbr" | "ger" | "gerber" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp"
        | "gbp" | "gko" | "gml" | "gm1" | "drl" | "xln" => ("CAM", Color32::from_rgb(82, 206, 152)),
        "kicad_sch" | "kicad_pcb" | "cir" | "spice" | "net" => ("EDA", Color32::from_rgb(238, 178, 88)),
        "png" | "jpg" | "jpeg" | "svg" | "webp" => ("IMG", Color32::from_rgb(219, 134, 158)),
        "zip" | "tar" | "gz" => ("ZIP", Color32::from_rgb(230, 180, 96)),
        _ => ("FILE", Color32::from_rgb(160, 166, 172)),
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
        (None, None, "pending", "Initializing")
    }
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

/// Strongest live contextual shifts versus baseline, falling back to top baseline drives.
fn contextual_shifts(
    live: &Evaluation,
    baseline: Option<&Evaluation>,
    count: usize,
) -> Vec<(String, f64, Option<f64>)> {
    if let Some(base) = baseline {
        let mut shifts: Vec<(String, f64, f64)> = live
            .outputs
            .iter()
            .filter_map(|(k, v)| {
                let bv = base.outputs.get(k).map(|o| o.value)?;
                let delta = v.value - bv;
                (delta.abs() >= 0.005).then(|| (k.clone(), v.value, delta))
            })
            .collect();
        if !shifts.is_empty() {
            shifts.sort_by(|a, b| {
                b.2.abs()
                    .total_cmp(&a.2.abs())
                    .then_with(|| b.1.total_cmp(&a.1))
            });
            shifts.truncate(count);
            return shifts
                .into_iter()
                .map(|(k, v, d)| (k, v, Some(d)))
                .collect();
        }
    }
    top_drives(live, count)
        .into_iter()
        .map(|(k, v)| (k, v, None))
        .collect()
}

/// Latest recorded continuation purpose or reason for a persona (optionally scoped to an activity).
fn persona_latest_intention<'a>(
    app: &'a App,
    person: &str,
    work_filter: Option<&str>,
) -> Option<(&'static str, &'static str, &'a str, &'a str)> {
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
        let cont = &part["continuation"];
        let purpose = cont["purpose"]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let reason = cont["reason"]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty());
        let state = app.home_membership_state(part);
        let (field_label, note) = match state {
            "Chose to wait" | "Stopped" | "Resume requested" => match (reason, purpose) {
                (Some(r_txt), _) => ("Recorded reason", r_txt),
                (None, Some(p_txt)) => ("Recorded purpose", p_txt),
                (None, None) => continue,
            },
            _ => match (purpose, reason) {
                (Some(p_txt), _) => ("Recorded purpose", p_txt),
                (None, Some(r_txt)) => ("Recorded reason", r_txt),
                (None, None) => continue,
            },
        };
        let work_title = app
            .home_index
            .activity(work)
            .map(|a| a.title.as_str())
            .unwrap_or(work);
        return Some((state, field_label, note, work_title));
    }
    None
}

fn cubic_bezier(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * p0.x
                + 3.0 * u * u * t * p1.x
                + 3.0 * u * t * t * p2.x
                + t * t * t * p3.x;
            let y = u * u * u * p0.y
                + 3.0 * u * u * t * p1.y
                + 3.0 * u * t * t * p2.y
                + t * t * t * p3.y;
            pos2(x, y)
        })
        .collect()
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
    let n = contract.outputs.len().max(1);
    // Concentric guide rings (-1 at center, 0 at mid-ring, +1 at outer ring)
    painter.circle_stroke(center, radius, Stroke::new(0.8_f32, p.border));
    painter.circle_stroke(
        center,
        radius * 0.5,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.65)),
    );
    let point_for = |i: usize, val: f64| -> Pos2 {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let norm = ((val as f32).clamp(-1.0, 1.0) + 1.0) * 0.5;
        let r = radius * (0.14 + 0.86 * norm);
        center + vec2(angle.cos() * r, angle.sin() * r)
    };
    for i in 0..n {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let tip = center + vec2(angle.cos() * radius, angle.sin() * radius);
        painter.line_segment(
            [center, tip],
            Stroke::new(0.5_f32, p.border.gamma_multiply(0.5)),
        );
        if show_labels {
            let label_pos = center + vec2(angle.cos() * (radius + 14.), angle.sin() * (radius + 14.));
            let short = match contract.outputs[i].id.as_str() {
                "exploration" => "Expl",
                "initiative" => "Init",
                "persistence" => "Pers",
                "verification" => "Verif",
                "clarification" => "Clar",
                "challenge" => "Chal",
                "collaboration" => "Coll",
                "warmth" => "Warm",
                "assertiveness" => "Asst",
                "detail" => "Det",
                "revision" => "Rev",
                "integration" => "Intg",
                other => other,
            };
            painter.text(
                label_pos,
                egui::Align2::CENTER_CENTER,
                short,
                FontId::monospace(9.5),
                p.muted,
            );
        }
    }
    // Baseline reference polygon (subtle)
    if let Some(base) = baseline {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = base.outputs.get(&axis.id).map_or(0.0, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            painter.add(egui::Shape::closed_line(
                pts,
                Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45)),
            ));
        }
    }
    // Active live polygon (translucent fill + bright ink stroke)
    if let Some(eval) = live {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| {
                let v = eval.outputs.get(&axis.id).map_or(0.0, |o| o.value);
                point_for(i, v)
            })
            .collect();
        if pts.len() >= 3 {
            // Triangle fan from center for clean translucent fill even for concave stars
            let fill = hue.gamma_multiply(0.24);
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
                Stroke::new(1.6_f32, p.ink(hue)),
            ));
            if show_labels {
                for pt in &pts {
                    painter.circle_filled(*pt, 2.2, p.ink(hue));
                }
            }
        }
    }
}

/// Paint a multi-persona superimposed 12-axis Character Compass overlay.
pub(super) fn paint_overlay_radar(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    contract: &FeatureContract,
    series: &[(&str, Color32, &BTreeMap<String, f64>)],
    p: theme::Palette,
) {
    let n = contract.outputs.len().max(1);
    painter.circle_stroke(center, radius, Stroke::new(1.0_f32, p.border));
    painter.circle_stroke(
        center,
        radius * 0.5,
        Stroke::new(0.7_f32, p.border.gamma_multiply(0.7)),
    );
    let point_for = |i: usize, val: f64| -> Pos2 {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let norm = ((val as f32).clamp(-1.0, 1.0) + 1.0) * 0.5;
        let r = radius * (0.14 + 0.86 * norm);
        center + vec2(angle.cos() * r, angle.sin() * r)
    };
    for i in 0..n {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let tip = center + vec2(angle.cos() * radius, angle.sin() * radius);
        painter.line_segment(
            [center, tip],
            Stroke::new(0.6_f32, p.border.gamma_multiply(0.55)),
        );
        let label_pos = center + vec2(angle.cos() * (radius + 18.), angle.sin() * (radius + 18.));
        let label = title(&contract.outputs[i].id);
        let short = if label.len() > 7 { &label[..7] } else { &label };
        painter.text(
            label_pos,
            egui::Align2::CENTER_CENTER,
            short,
            FontId::monospace(9.5),
            p.muted,
        );
    }
    for &(_name, hue, map) in series {
        let pts: Vec<Pos2> = contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, axis)| point_for(i, map.get(&axis.id).copied().unwrap_or(0.0)))
            .collect();
        if pts.len() >= 3 {
            let fill = hue.gamma_multiply(0.14);
            for i in 0..pts.len() {
                let next = (i + 1) % pts.len();
                painter.add(egui::Shape::convex_polygon(
                    vec![center, pts[i], pts[next]],
                    fill,
                    Stroke::NONE,
                ));
            }
            let ink = p.ink(hue);
            painter.add(egui::Shape::closed_line(pts.clone(), Stroke::new(1.8_f32, ink)));
            for pt in &pts {
                painter.circle_filled(*pt, 2.5, ink);
            }
        }
    }
}

#[derive(Clone)]
enum EcoAction {
    OpenDeliveries,
    OpenDelivery(String, String),
    OpenActivity(String),
    OpenEvent(String, i64),
    OpenCharacter(String),
    OpenProfile(String),
    OpenArtifacts,
    OpenAtlas,
    OpenInbox,
    MessagePerson(String),
}

impl App {
    pub(super) fn ecosystem_view(&mut self, ui: &mut Ui) {
        let mut action: Option<EcoAction> = None;
        let contract = FeatureContract::standard();
        let p = theme::palette(ui);

        let personas: Vec<Value> = self.records("personas").to_vec();
        if self.home.ecosystem.selected_person.is_empty()
            || !personas
                .iter()
                .any(|pr| s(&pr["body"], "id") == self.home.ecosystem.selected_person)
        {
            if let Some(first) = personas.first() {
                self.home.ecosystem.selected_person = s(&first["body"], "id").to_owned();
            }
        }

        // 1. Live Telemetry Pulse Strip
        self.ecosystem_kpi_strip(ui, &personas, &mut action);
        ui.add_space(10.);

        // Optional Activity scope filter pills
        if self.home_index.activities.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(design::caption("Scope", p.muted));
                if ui
                    .selectable_label(self.home.ecosystem.activity_filter.is_none(), "Whole ecosystem")
                    .clicked()
                {
                    self.home.ecosystem.activity_filter = None;
                }
                for act in self.home_index.activities.iter().take(6) {
                    let active = self.home.ecosystem.activity_filter.as_deref() == Some(&act.id);
                    if ui
                        .selectable_label(active, home::short_text(&act.title, 34))
                        .on_hover_text(&act.title)
                        .clicked()
                    {
                        self.home.ecosystem.activity_filter = Some(act.id.clone());
                        if self.home.ecosystem.selected_activity.as_deref() != Some(act.id.as_str())
                        {
                            self.home.ecosystem.selected_activity = None;
                        }
                    }
                }
            });
            ui.add_space(6.);
        }

        // 2. Interactive Spatial Ecosystem Canvas
        self.ecosystem_canvas(ui, &personas, &contract, &mut action);
        ui.add_space(12.);

        // 3. Lower 2-column Deck: Selected Persona Mind Inspector + Deliverables & Live Pulse
        let width = (ui.available_width() - 6.).max(200.);
        if width >= 920. {
            let gap = 14.;
            let left_w = ((width - gap) * 0.45).floor();
            let right_w = (width - gap - left_w).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    self.ecosystem_mind_inspector(ui, &contract, &mut action);
                });
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    self.ecosystem_deliverables_and_pulse(ui, &mut action);
                });
            });
        } else {
            self.ecosystem_mind_inspector(ui, &contract, &mut action);
            ui.add_space(12.);
            self.ecosystem_deliverables_and_pulse(ui, &mut action);
        }

        match action {
            Some(EcoAction::OpenDeliveries) => self.layout.editor = Editor::Deliveries,
            Some(EcoAction::OpenDelivery(reference, work)) => {
                self.open_home_delivery(&reference, &work);
            }
            Some(EcoAction::OpenActivity(work)) => self.open_home_activity(&work),
            Some(EcoAction::OpenEvent(work, seq)) => self.open_home_event(&work, seq),
            Some(EcoAction::OpenCharacter(id)) => {
                self.persona = id;
                self.layout.editor = Editor::Character;
            }
            Some(EcoAction::OpenProfile(id)) => self.open_roster_profile(&id),
            Some(EcoAction::OpenArtifacts) => {
                self.artifact_mode = ArtifactView::Retained;
                self.layout.editor = Editor::Artifacts;
            }
            Some(EcoAction::OpenAtlas) => self.layout.editor = Editor::Atlas,
            Some(EcoAction::OpenInbox) => {
                self.inbox.active_list();
                self.layout.editor = Editor::Inbox;
            }
            Some(EcoAction::MessagePerson(id)) => {
                let target_work = self
                    .home
                    .ecosystem
                    .activity_filter
                    .clone()
                    .or_else(|| self.home_index.activities.first().map(|a| a.id.clone()))
                    .unwrap_or_else(|| self.work.clone());
                if !target_work.is_empty() {
                    self.open_home_activity(&target_work);
                    self.address_in_live(&id);
                }
            }
            None => {}
        }
    }

    fn ecosystem_kpi_strip(
        &self,
        ui: &mut Ui,
        personas: &[Value],
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let live_workers = match &self.runner_observation {
            ai_personas::neural::live::RunnerObservation::Observed { workers, .. } => workers.len(),
            _ => 0,
        };
        let active_calls = self.snapshot.active.len();
        let active_tools = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["state"] == "dispatched")
            .count();
        let max_epoch = personas
            .iter()
            .filter_map(|pr| pr["body"]["epoch"].as_u64())
            .max()
            .unwrap_or(0);
        let trials = self
            .character_decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "trial")
            .count();
        let assessments = self.snapshot.assessments.len();

        // Contextual mind rate across ordinary active-model decisions
        let mut ctx_total = 0usize;
        let mut ctx_hits = 0usize;
        for d in &self.character_decisions {
            if let Some(basis) = d["basis"].as_str() {
                ctx_total += 1;
                if basis == "contextual" {
                    ctx_hits += 1;
                }
            }
        }
        let ctx_label = if ctx_total > 0 {
            format!("{:.0}%", 100.0 * ctx_hits as f64 / ctx_total as f64)
        } else {
            "—".into()
        };
        let ctx_sub = if ctx_total > 0 {
            format!("{ctx_hits}/{ctx_total} contextual")
        } else {
            "Awaiting active choices".into()
        };

        let active_assets = self
            .snapshot
            .assets
            .iter()
            .filter(|a| a["current"] != false && a["body"]["retired"] != true)
            .count();
        let deliveries_count = self.home_index.deliveries.len();
        let verified_checks: usize = self
            .records("deliveries")
            .iter()
            .filter(|d| !self.home_index.receiving_checks(&inbox::handle(d)).is_empty())
            .count();
        let open_requests = self.home_index.requests.len();

        let live_busy = live_workers > 0 || active_calls > 0 || active_tools > 0;
        let cards: Vec<(&str, String, String, Color32, Option<EcoAction>, &str)> = vec![
            (
                "LIVE PULSE",
                if live_busy {
                    format!("{}", live_workers.max(active_calls).max(active_tools))
                } else {
                    "Idle".into()
                },
                if active_calls > 0 || active_tools > 0 {
                    format!("{active_calls} calls · {active_tools} tools")
                } else {
                    format!("{} accepted decisions", self.character_decisions.len())
                },
                if live_busy { TEAL } else { p.muted },
                self.home_index
                    .activities
                    .first()
                    .map(|a| EcoAction::OpenActivity(a.id.clone())),
                if self.home_index.activities.is_empty() {
                    "No activities yet"
                } else {
                    "Click to open latest activity workspace"
                },
            ),
            (
                "PERSONAS & MINDS",
                format!("{}", personas.len()),
                if trials > 0 || assessments > 0 {
                    format!("Max E{max_epoch} · {trials} trials · {assessments} cmp")
                } else {
                    format!("Max epoch E{max_epoch}")
                },
                PURPLE,
                Some(EcoAction::OpenAtlas),
                "Click to open Mind Atlas",
            ),
            (
                "CONTEXTUAL MIND",
                ctx_label,
                ctx_sub,
                TEAL,
                Some(EcoAction::OpenAtlas),
                "Click to open Mind Atlas · share of active choices using contextual appraisal",
            ),
            (
                "ARTIFACTS",
                format!("{active_assets}"),
                "Active library files".into(),
                theme::BLUE,
                Some(EcoAction::OpenArtifacts),
                "Click to open Retained Artifact Library",
            ),
            (
                "DELIVERIES",
                format!("{deliveries_count}"),
                if verified_checks > 0 {
                    format!("{verified_checks} independently checked")
                } else {
                    "Issued packages".into()
                },
                theme::ACCENT,
                Some(EcoAction::OpenDeliveries),
                "Click to open Deliveries showcase",
            ),
            (
                "NEEDS YOU",
                format!("{open_requests}"),
                if open_requests > 0 {
                    "Open human steps".into()
                } else {
                    "All clear".into()
                },
                if open_requests > 0 {
                    theme::ACCENT
                } else {
                    theme::GREEN
                },
                Some(EcoAction::OpenInbox),
                "Click to open Human Inbox",
            ),
        ];

        let cols = if ui.available_width() >= 980. {
            6
        } else if ui.available_width() >= 640. {
            3
        } else {
            2
        };
        let gap = 8.;
        let avail_kpi = (ui.available_width() - 6.).max(200.);
        let tile_w = ((avail_kpi - gap * (cols - 1) as f32) / cols as f32).max(110.).floor();
        for row in cards.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (eyebrow_txt, big, sub, tint, target, hint) in row {
                    let ink = p.ink(*tint);
                    let clickable = target.is_some();
                    let tile_id = ui.id().with(("eco-kpi", *eyebrow_txt));
                    let was_hovered = ui
                        .ctx()
                        .data(|d| d.get_temp::<bool>(tile_id).unwrap_or(false));
                    let fill = if clickable && was_hovered {
                        p.panel.lerp_to_gamma(p.hover, 0.55)
                    } else {
                        p.panel
                    };
                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin {
                            left: 11,
                            right: 11,
                            top: 10,
                            bottom: 9,
                        })
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width((tile_w - 24.).max(80.));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(*eyebrow_txt)
                                            .monospace()
                                            .size(10.)
                                            .color(if clickable && was_hovered {
                                                ink
                                            } else {
                                                p.muted
                                            })
                                            .extra_letter_spacing(0.9),
                                    )
                                    .truncate(),
                                );
                                ui.add_space(2.);
                                ui.label(RichText::new(big).size(22.).strong().color(ink));
                                ui.add(
                                    egui::Label::new(RichText::new(sub).size(11.5).color(p.muted))
                                        .truncate(),
                                );
                            });
                        })
                        .response;

                    let r = resp.rect;
                    let sense = if clickable {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    let mut click = resp.interact(sense).on_hover_text(*hint);
                    if clickable {
                        click = click.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                    let hovered = clickable && (click.hovered() || click.has_focus());
                    ui.ctx().data_mut(|d| d.insert_temp(tile_id, hovered));

                    // Subtle hover border brightening tinted with the tile's semantic color
                    if hovered {
                        let hover_border = p.border.lerp_to_gamma(ink, 0.62);
                        ui.painter().rect_stroke(
                            r,
                            8,
                            Stroke::new(1.25_f32, hover_border),
                            egui::StrokeKind::Inside,
                        );
                    }
                    // Subtle 2px colored top micro-accent bar matching the card's semantic color
                    let bar_rect = Rect::from_min_max(
                        pos2(r.left() + 8.0_f32, r.top() + 1.0_f32),
                        pos2(r.right() - 8.0_f32, r.top() + 3.0_f32),
                    );
                    ui.painter().rect_filled(
                        bar_rect,
                        1,
                        if hovered {
                            ink
                        } else {
                            ink.gamma_multiply(0.84)
                        },
                    );
                    if clickable && r.width() >= 156.0_f32 {
                        ui.painter().text(
                            pos2(r.right() - 10.0_f32, r.top() + 15.0_f32),
                            egui::Align2::RIGHT_CENTER,
                            "→",
                            FontId::proportional(11.0_f32),
                            if hovered {
                                ink
                            } else {
                                p.muted.gamma_multiply(0.45)
                            },
                        );
                    }
                    if click.clicked() {
                        if let Some(t) = target {
                            *action = Some(t.clone());
                        }
                    }
                }
            });
            ui.add_space(6.);
        }
    }

    fn ecosystem_canvas(
        &mut self,
        ui: &mut Ui,
        personas: &[Value],
        contract: &FeatureContract,
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let scope = self.home.ecosystem.activity_filter.clone();

        // Filter activities
        let activities: Vec<_> = self
            .home_index
            .activities
            .iter()
            .filter(|a| scope.as_deref().is_none_or(|w| w == a.id))
            .take(5)
            .collect();

        // Collect deliveries in scope + top folder clusters
        let all_deliveries = self.records("deliveries");
        let deliveries: Vec<(String, &Value)> = self
            .home_index
            .deliveries
            .iter()
            .filter_map(|&i| all_deliveries.get(i))
            .filter(|d| scope.as_deref().is_none_or(|w| s(&d["body"], "work") == w))
            .take(4)
            .map(|d| (inbox::handle(d), d))
            .collect();

        let mut folder_counts: BTreeMap<String, usize> = BTreeMap::new();
        for a in &self.snapshot.assets {
            if a["current"] == false || a["body"]["retired"] == true {
                continue;
            }
            if scope
                .as_deref()
                .is_some_and(|w| s(&a["body"], "work") != w)
            {
                continue;
            }
            let path = s(&a["body"], "path");
            let folder = path
                .split_once('/')
                .map(|(dir, _)| format!("{dir}/"))
                .unwrap_or_else(|| "root/".into());
            *folder_counts.entry(folder).or_default() += 1;
        }
        let mut folders: Vec<(String, usize)> = folder_counts.into_iter().collect();
        folders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        folders.truncate(3);

        // Compute peer-to-peer message counts
        let mut peer_links: BTreeMap<(usize, usize), (usize, String)> = BTreeMap::new();
        for ev in &self.events {
            if scope.as_deref().is_some_and(|w| s(ev, "work") != w) {
                continue;
            }
            if !matches!(s(ev, "kind"), "message" | "invitation" | "package_review") {
                continue;
            }
            let from = personas.iter().position(|pr| s(&pr["body"], "id") == s(ev, "actor"));
            let to = personas.iter().position(|pr| s(&pr["body"], "id") == s(ev, "target"));
            if let (Some(a), Some(b)) = (from, to) {
                if a != b {
                    let preview = home::short_text(live_board::event_text(ev), 90);
                    let entry = peer_links.entry((a, b)).or_insert((0, String::new()));
                    entry.0 += 1;
                    if !preview.is_empty() {
                        entry.1 = preview;
                    }
                }
            }
        }

        let right_nodes = deliveries.len() + if deliveries.len() < 4 { folders.len().min(4 - deliveries.len()) } else { 0 };
        let max_rows = personas.len().max(activities.len()).max(right_nodes).max(2);
        let canvas_h = (max_rows as f32 * 82. + 54.).clamp(290., 460.);
        let active_selected_act_idx: Option<usize> = self
            .home
            .ecosystem
            .selected_activity
            .as_deref()
            .and_then(|aid| activities.iter().position(|a| a.id == aid));
        let mut picked_person: Option<String> = None;
        let mut toggled_activity: Option<Option<String>> = None;
        let mut clear_activity_from_bg = false;

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "LIVING ECOSYSTEM  /  MINDS · ACTIVITIES · PRODUCTION");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(ai) = active_selected_act_idx {
                            let act = activities[ai];
                            if ui.small_button("Clear").clicked() {
                                toggled_activity = Some(None);
                            }
                            if ui
                                .small_button("Open activity →")
                                .on_hover_text(&act.title)
                                .clicked()
                            {
                                *action = Some(EcoAction::OpenActivity(act.id.clone()));
                            }
                            ui.label(
                                RichText::new(format!(
                                    "● {} · {}",
                                    home::short_text(&act.title, 28),
                                    counted(act.members.len() as u64, "member", "members")
                                ))
                                .small()
                                .color(p.ink(TEAL)),
                            );
                        } else {
                            ui.small(
                                "Hover persona to trace flows · Click activity to highlight members · Double-click to open",
                            );
                        }
                    });
                });
                ui.add_space(6.);

                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(vec2(width, canvas_h), Sense::hover());
                let painter = ui.painter_at(rect);

                // Dark/light canvas backdrop + subtle dot grid
                painter.rect_filled(rect, 8, p.field);
                painter.rect_stroke(rect, 8, Stroke::new(1.0_f32, p.border), egui::StrokeKind::Inside);
                let step = 26;
                for gx in (14..rect.width() as i32).step_by(step) {
                    for gy in (28..rect.height() as i32).step_by(step) {
                        painter.circle_filled(
                            rect.min + vec2(gx as f32, gy as f32),
                            0.8,
                            p.muted.gamma_multiply(0.14),
                        );
                    }
                }

                // Three horizontal spatial lanes
                let pad_x = 18.;
                let inner_w = (rect.width() - pad_x * 2.).max(320.);
                let col1_x = rect.left() + pad_x + 28.; // leave space on far left for peer arcs!
                let col1_w = (inner_w * 0.30).clamp(185., 310.);
                let col3_w = (inner_w * 0.29).clamp(180., 300.);
                let col3_x = rect.right() - pad_x - col3_w;
                let col2_w = (inner_w * 0.25).clamp(155., 265.);
                let col2_x = ((col1_x + col1_w) + col3_x - col2_w) * 0.5;

                // Column header labels
                for (x, heading) in [
                    (col1_x, "PERSONA MINDS"),
                    (col2_x, "ACTIVITIES"),
                    (col3_x, "DELIVERIES & OUTPUTS"),
                ] {
                    painter.text(
                        pos2(x + 2., rect.top() + 10.),
                        egui::Align2::LEFT_TOP,
                        heading,
                        FontId::monospace(10.5),
                        p.muted,
                    );
                }

                let top_y = rect.top() + 34.;
                let body_h = (rect.bottom() - top_y - 12.).max(100.);
                let slot_y = |idx: usize, count: usize| -> f32 {
                    if count <= 1 {
                        top_y + body_h * 0.5
                    } else {
                        top_y + (idx as f32 + 0.5) * body_h / count as f32
                    }
                };

                // Precompute node centers
                let persona_rects: Vec<Rect> = (0..personas.len())
                    .map(|i| {
                        let cy = slot_y(i, personas.len());
                        let h = (body_h / personas.len().max(1) as f32 - 10.).clamp(58., 78.);
                        Rect::from_center_size(pos2(col1_x + col1_w * 0.5, cy), vec2(col1_w, h))
                    })
                    .collect();

                let activity_rects: Vec<Rect> = (0..activities.len())
                    .map(|i| {
                        let cy = slot_y(i, activities.len());
                        let h = (body_h / activities.len().max(1) as f32 - 12.).clamp(56., 82.);
                        Rect::from_center_size(pos2(col2_x + col2_w * 0.5, cy), vec2(col2_w, h))
                    })
                    .collect();

                let output_total = deliveries.len() + if deliveries.len() < 4 { folders.len().min(4 - deliveries.len()) } else { 0 };
                let output_rects: Vec<Rect> = (0..output_total)
                    .map(|i| {
                        let cy = slot_y(i, output_total);
                        let h = (body_h / output_total.max(1) as f32 - 10.).clamp(48., 68.);
                        Rect::from_center_size(pos2(col3_x + col3_w * 0.5, cy), vec2(col3_w, h))
                    })
                    .collect();

                // Register node interactions upfront so hover state drives curve highlighting with zero lag
                let persona_resps: Vec<egui::Response> = personas
                    .iter()
                    .enumerate()
                    .map(|(i, person)| {
                        let pid = s(&person["body"], "id");
                        ui.interact(
                            persona_rects[i],
                            ui.id().with(("eco-person", pid)),
                            Sense::click(),
                        )
                    })
                    .collect();
                let activity_resps: Vec<egui::Response> = activities
                    .iter()
                    .enumerate()
                    .map(|(i, act)| {
                        ui.interact(
                            activity_rects[i],
                            ui.id().with(("eco-act", &act.id)),
                            Sense::click(),
                        )
                    })
                    .collect();
                let hovered_person_idx: Option<usize> =
                    persona_resps.iter().position(|r| r.hovered());
                let hovered_activity_idx: Option<usize> =
                    activity_resps.iter().position(|r| r.hovered());

                #[derive(Clone, Copy)]
                enum CanvasFocus {
                    None,
                    HoverPerson(usize),
                    Activity(usize),
                }
                let focus = if let Some(pi) = hovered_person_idx {
                    CanvasFocus::HoverPerson(pi)
                } else if let Some(ai) = active_selected_act_idx {
                    CanvasFocus::Activity(ai)
                } else if let Some(ai) = hovered_activity_idx {
                    CanvasFocus::Activity(ai)
                } else {
                    CanvasFocus::None
                };

                // A) Paint Peer-to-Peer Collaboration Arcs on the left margin (faded first, highlighted on top)
                for pass_highlighted in [false, true] {
                    for ((a, b), (count, preview)) in &peer_links {
                        let id_a = s(&personas[*a]["body"], "id");
                        let id_b = s(&personas[*b]["body"], "id");
                        let is_highlighted = match focus {
                            CanvasFocus::HoverPerson(hp) => *a == hp || *b == hp,
                            CanvasFocus::Activity(ai) => {
                                let members = &activities[ai].members;
                                members.iter().any(|m| m == id_a)
                                    && members.iter().any(|m| m == id_b)
                            }
                            CanvasFocus::None => {
                                self.home.ecosystem.selected_person == id_a
                                    || self.home.ecosystem.selected_person == id_b
                            }
                        };
                        if is_highlighted != pass_highlighted {
                            continue;
                        }
                        let ra = persona_rects[*a];
                        let rb = persona_rects[*b];
                        let p0 = pos2(ra.left(), ra.center().y - 6.);
                        let p3 = pos2(rb.left(), rb.center().y + 6.);
                        let bow = 26. + ((*a as isize - *b as isize).abs() as f32 * 8.).min(24.);
                        let c1 = pos2((p0.x - bow).max(rect.left() + 6.), p0.y);
                        let c2 = pos2((p3.x - bow).max(rect.left() + 6.), p3.y);
                        let pts = cubic_bezier(p0, c1, c2, p3, 20);
                        let hue = p.ink(persona_color(id_a));
                        let base_w = (1.2_f32 + (*count as f32).log2() * 0.65_f32).min(3.5_f32);
                        match focus {
                            CanvasFocus::HoverPerson(_) | CanvasFocus::Activity(_) => {
                                if is_highlighted {
                                    painter.add(egui::Shape::line(
                                        pts.clone(),
                                        Stroke::new(
                                            (base_w + 2.8_f32).min(6.0_f32),
                                            hue.gamma_multiply(0.18),
                                        ),
                                    ));
                                    painter.add(egui::Shape::line(
                                        pts.clone(),
                                        Stroke::new(
                                            (base_w + 0.8_f32).min(4.0_f32),
                                            hue.gamma_multiply(0.95),
                                        ),
                                    ));
                                    painter.circle_filled(p0, 2.4_f32, hue.gamma_multiply(0.9));
                                    painter.circle_filled(p3, 3.8_f32, hue);
                                } else {
                                    painter.add(egui::Shape::line(
                                        pts.clone(),
                                        Stroke::new(1.0_f32, hue.gamma_multiply(0.14)),
                                    ));
                                    painter.circle_filled(p3, 2.0_f32, hue.gamma_multiply(0.18));
                                }
                            }
                            CanvasFocus::None => {
                                let alpha = if is_highlighted { 0.84_f32 } else { 0.62_f32 };
                                let w = if is_highlighted {
                                    (base_w + 0.25_f32).min(3.7_f32)
                                } else {
                                    base_w
                                };
                                painter.add(egui::Shape::line(
                                    pts.clone(),
                                    Stroke::new(w, hue.gamma_multiply(alpha)),
                                ));
                                painter.circle_filled(
                                    p3,
                                    if is_highlighted { 3.2_f32 } else { 2.8_f32 },
                                    hue.gamma_multiply(alpha),
                                );
                            }
                        }
                        if let Some(&mid) = pts.get(pts.len() / 2) {
                            let hit = Rect::from_center_size(mid, vec2(18., 18.));
                            let tip = format!(
                                "{} → {} · {}\n{}",
                                self.label(id_a),
                                self.label(id_b),
                                counted(*count as u64, "peer exchange", "peer exchanges"),
                                home::short_text(preview, 110)
                            );
                            ui.interact(hit, ui.id().with(("eco-arc", *a, *b)), Sense::hover())
                                .on_hover_text(tip);
                        }
                    }
                }

                // B) Paint Persona -> Activity Flow Curves (faded first, highlighted on top)
                for pass_highlighted in [false, true] {
                    for (pi, person) in personas.iter().enumerate() {
                        let pid = s(&person["body"], "id");
                        let hue = p.ink(persona_color(pid));
                        let is_selected = self.home.ecosystem.selected_person == pid;
                        for (ai, act) in activities.iter().enumerate() {
                            if !act.members.iter().any(|m| m == pid) {
                                continue;
                            }
                            let is_highlighted = match focus {
                                CanvasFocus::HoverPerson(hp) => pi == hp,
                                CanvasFocus::Activity(fa) => ai == fa,
                                CanvasFocus::None => is_selected,
                            };
                            if is_highlighted != pass_highlighted {
                                continue;
                            }
                            let active_here = self.runner_observation.has_worker(&act.id, pid)
                                || self
                                    .snapshot
                                    .active
                                    .iter()
                                    .any(|c| c["actor"] == pid && c["work"] == act.id);
                            let p0 = pos2(persona_rects[pi].right(), persona_rects[pi].center().y);
                            let p3 = pos2(activity_rects[ai].left(), activity_rects[ai].center().y);
                            let mid_x = (p0.x + p3.x) * 0.5;
                            let pts =
                                cubic_bezier(p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3, 22);
                            match focus {
                                CanvasFocus::HoverPerson(_) | CanvasFocus::Activity(_) => {
                                    if is_highlighted {
                                        let glow_w = if active_here { 6.0_f32 } else { 5.0_f32 };
                                        let line_w = if active_here { 2.8_f32 } else { 2.3_f32 };
                                        painter.add(egui::Shape::line(
                                            pts.clone(),
                                            Stroke::new(glow_w, hue.gamma_multiply(0.18)),
                                        ));
                                        painter.add(egui::Shape::line(
                                            pts,
                                            Stroke::new(line_w, hue.gamma_multiply(0.95)),
                                        ));
                                        painter.circle_filled(
                                            p0,
                                            2.8_f32,
                                            hue.gamma_multiply(0.92),
                                        );
                                        painter.circle_filled(
                                            p3,
                                            if active_here { 4.2_f32 } else { 3.5_f32 },
                                            hue,
                                        );
                                    } else {
                                        let alpha = if active_here { 0.24_f32 } else { 0.12_f32 };
                                        painter.add(egui::Shape::line(
                                            pts,
                                            Stroke::new(1.0_f32, hue.gamma_multiply(alpha)),
                                        ));
                                        painter.circle_filled(
                                            p3,
                                            2.0_f32,
                                            hue.gamma_multiply(alpha),
                                        );
                                    }
                                }
                                CanvasFocus::None => {
                                    let alpha = if active_here {
                                        0.90_f32
                                    } else if is_selected {
                                        0.72_f32
                                    } else {
                                        0.34_f32
                                    };
                                    let width_line = if active_here {
                                        2.4_f32
                                    } else if is_selected {
                                        1.8_f32
                                    } else {
                                        1.2_f32
                                    };
                                    if active_here {
                                        painter.add(egui::Shape::line(
                                            pts.clone(),
                                            Stroke::new(5.2_f32, hue.gamma_multiply(0.15)),
                                        ));
                                    }
                                    painter.add(egui::Shape::line(
                                        pts,
                                        Stroke::new(width_line, hue.gamma_multiply(alpha)),
                                    ));
                                    painter.circle_filled(
                                        p3,
                                        if active_here { 3.5_f32 } else { 2.4_f32 },
                                        hue.gamma_multiply(alpha),
                                    );
                                }
                            }
                        }
                    }
                }

                // C) Paint Activity -> Delivery/Folder Flow Curves (faded first, highlighted on top)
                for pass_highlighted in [false, true] {
                    for (di, (_href, deliv)) in deliveries.iter().enumerate() {
                        let work = s(&deliv["body"], "work");
                        let owner = s(&deliv["body"], "owner");
                        let hue = p.ink(persona_color(owner));
                        let Some(ai) = activities.iter().position(|a| a.id == work) else {
                            continue;
                        };
                        let (is_highlighted, alpha, line_w, dot_r) = match focus {
                            CanvasFocus::HoverPerson(hp) => {
                                let hpid = s(&personas[hp]["body"], "id");
                                if owner == hpid {
                                    (true, 0.94_f32, 2.2_f32, 3.6_f32)
                                } else if activities[ai].members.iter().any(|m| m == hpid) {
                                    (false, 0.45_f32, 1.4_f32, 2.5_f32)
                                } else {
                                    (false, 0.14_f32, 1.0_f32, 2.0_f32)
                                }
                            }
                            CanvasFocus::Activity(fa) => {
                                if ai == fa {
                                    (true, 0.92_f32, 2.2_f32, 3.6_f32)
                                } else {
                                    (false, 0.14_f32, 1.0_f32, 2.0_f32)
                                }
                            }
                            CanvasFocus::None => (false, 0.65_f32, 1.6_f32, 3.0_f32),
                        };
                        if is_highlighted != pass_highlighted {
                            continue;
                        }
                        let p0 = pos2(activity_rects[ai].right(), activity_rects[ai].center().y);
                        let p3 = pos2(output_rects[di].left(), output_rects[di].center().y);
                        let mid_x = (p0.x + p3.x) * 0.5;
                        let pts = cubic_bezier(p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3, 22);
                        if is_highlighted {
                            painter.add(egui::Shape::line(
                                pts.clone(),
                                Stroke::new(4.8_f32, hue.gamma_multiply(0.16)),
                            ));
                        }
                        painter.add(egui::Shape::line(
                            pts,
                            Stroke::new(line_w, hue.gamma_multiply(alpha)),
                        ));
                        painter.circle_filled(p3, dot_r, hue.gamma_multiply(alpha));
                    }
                }
                let shown_folders = output_total.saturating_sub(deliveries.len());
                let folder_alpha = match focus {
                    CanvasFocus::None => 0.40_f32,
                    CanvasFocus::Activity(0) => 0.55_f32,
                    _ => 0.16_f32,
                };
                for fi in 0..shown_folders {
                    let oi = deliveries.len() + fi;
                    if let Some(first_act) = activity_rects.first() {
                        let p0 = pos2(first_act.right(), first_act.center().y);
                        let p3 = pos2(output_rects[oi].left(), output_rects[oi].center().y);
                        let mid_x = (p0.x + p3.x) * 0.5;
                        let pts = cubic_bezier(p0, pos2(mid_x, p0.y), pos2(mid_x, p3.y), p3, 20);
                        painter.extend(egui::Shape::dashed_line(
                            &pts,
                            Stroke::new(1.0_f32, p.muted.gamma_multiply(folder_alpha)),
                            5.,
                            4.,
                        ));
                    }
                }

                // D) Render Interactive Persona Mind Nodes (with embedded 12-axis mini radar!)
                let scope_is_none = scope.is_none();
                for (i, (person, resp)) in personas
                    .iter()
                    .zip(persona_resps.into_iter())
                    .enumerate()
                {
                    let body = &person["body"];
                    let pid = s(body, "id");
                    let name = body["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(pid);
                    let epoch = body["epoch"].as_u64().unwrap_or(0);
                    let hue = persona_color(pid);
                    let ink = p.ink(hue);
                    let r = persona_rects[i];
                    let selected = self.home.ecosystem.selected_person == pid;
                    let working = self.snapshot.active.iter().any(|c| c["actor"] == pid)
                        || self
                            .snapshot
                            .active_effects
                            .iter()
                            .any(|e| e["actor"] == pid && e["state"] == "dispatched");
                    let is_member_of_pinned_act = active_selected_act_idx
                        .is_some_and(|ai| activities[ai].members.iter().any(|m| m == pid));
                    let is_member_of_hovered_act = hovered_activity_idx
                        .is_some_and(|ai| activities[ai].members.iter().any(|m| m == pid));
                    let is_peer_of_hovered = hovered_person_idx.is_some_and(|hp| {
                        hp != i
                            && (peer_links.contains_key(&(hp, i))
                                || peer_links.contains_key(&(i, hp)))
                    });
                    let dimmed_by_activity = active_selected_act_idx.is_some()
                        && !is_member_of_pinned_act
                        && hovered_person_idx != Some(i);

                    let eval_scope = scope.as_deref().or_else(|| {
                        active_selected_act_idx
                            .filter(|&ai| activities[ai].members.iter().any(|m| m == pid))
                            .map(|ai| activities[ai].id.as_str())
                    });
                    let (live_eval, base_eval, basis_code, basis_label) = {
                        let res = persona_live_eval(self, pid, eval_scope);
                        if res.2 == "contextual" || eval_scope == scope.as_deref() {
                            res
                        } else {
                            persona_live_eval(self, pid, scope.as_deref())
                        }
                    };
                    let intention = eval_scope
                        .and_then(|w| persona_latest_intention(self, pid, Some(w)))
                        .or_else(|| persona_latest_intention(self, pid, scope.as_deref()));

                    let bg = if selected {
                        p.panel.lerp_to_gamma(p.selection, 0.72)
                    } else if resp.hovered() {
                        p.hover
                    } else if dimmed_by_activity {
                        p.field.lerp_to_gamma(p.panel, 0.50)
                    } else {
                        p.panel
                    };
                    if working {
                        painter.rect_stroke(
                            r.expand(2.5),
                            10,
                            Stroke::new(1.5_f32, p.ink(TEAL).gamma_multiply(0.55)),
                            egui::StrokeKind::Outside,
                        );
                    } else if is_member_of_pinned_act {
                        painter.rect_stroke(
                            r.expand(2.0),
                            10,
                            Stroke::new(1.6_f32, ink.gamma_multiply(0.40)),
                            egui::StrokeKind::Outside,
                        );
                    }
                    painter.rect_filled(r, 8, bg);
                    let border_stroke = if selected || is_member_of_pinned_act {
                        Stroke::new(1.8_f32, ink)
                    } else if resp.hovered() || is_member_of_hovered_act || is_peer_of_hovered {
                        Stroke::new(1.4_f32, p.border.lerp_to_gamma(ink, 0.65))
                    } else if dimmed_by_activity {
                        Stroke::new(1.0_f32, p.border.gamma_multiply(0.55))
                    } else {
                        Stroke::new(1.0_f32, p.border)
                    };
                    painter.rect_stroke(r, 8, border_stroke, egui::StrokeKind::Inside);
                    // Left color accent bar
                    painter.rect_filled(
                        Rect::from_min_max(
                            pos2(r.left() + 1., r.top() + 7.),
                            pos2(r.left() + 4.5, r.bottom() - 7.),
                        ),
                        2,
                        if dimmed_by_activity {
                            ink.gamma_multiply(0.28)
                        } else {
                            ink
                        },
                    );

                    // Mini 12-axis character compass inside the left side of the node!
                    let radar_r = (r.height() * 0.37).clamp(18., 25.);
                    let radar_c = pos2(r.left() + 14. + radar_r, r.center().y);
                    paint_radar(
                        &painter,
                        radar_c,
                        radar_r,
                        contract,
                        live_eval,
                        base_eval,
                        if dimmed_by_activity {
                            hue.lerp_to_gamma(p.muted, 0.55)
                        } else {
                            hue
                        },
                        p,
                        false,
                    );

                    // Text block to the right of the mini radar
                    let tx = radar_c.x + radar_r + 10.;
                    let tw = (r.right() - tx - 8.).max(40.);
                    let show_member_tag = is_member_of_pinned_act && tw >= 96.;
                    let name_w = if show_member_tag {
                        (tw - 46.).max(40.)
                    } else {
                        tw
                    };
                    let name_galley = egui::WidgetText::from(
                        RichText::new(format!("{name}  E{epoch}")).size(14.5),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        name_w,
                        egui::TextStyle::Body,
                    );
                    painter.galley(
                        pos2(tx, r.top() + 9.),
                        name_galley,
                        if dimmed_by_activity { p.muted } else { p.text },
                    );
                    if show_member_tag {
                        painter.text(
                            pos2(r.right() - 8., r.top() + 11.),
                            egui::Align2::RIGHT_TOP,
                            "MEMBER",
                            FontId::monospace(9.0_f32),
                            ink,
                        );
                    }
                    // Basis & working pill line
                    let status_txt = if working {
                        format!("● Active · {basis_label}")
                    } else if basis_code == "contextual" {
                        format!("◆ {basis_label}")
                    } else {
                        basis_label.to_owned()
                    };
                    let status_col = if dimmed_by_activity {
                        p.muted.gamma_multiply(0.75)
                    } else if working {
                        p.ink(TEAL)
                    } else if basis_code == "contextual" {
                        ink
                    } else {
                        p.muted
                    };
                    let status_galley = egui::WidgetText::from(RichText::new(status_txt).size(11.))
                        .into_galley(ui, Some(egui::TextWrapMode::Truncate), tw, egui::TextStyle::Small);
                    painter.galley(pos2(tx, r.top() + 29.), status_galley, status_col);

                    if let Some(ev) = live_eval {
                        let drives = top_drives(ev, 2)
                            .into_iter()
                            .map(|(k, v)| format!("{k} {:+.2}", v))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        let dg = egui::WidgetText::from(RichText::new(drives).monospace().size(10.5))
                            .into_galley(ui, Some(egui::TextWrapMode::Truncate), tw, egui::TextStyle::Small);
                        painter.galley(
                            pos2(tx, r.bottom() - 18.),
                            dg,
                            if dimmed_by_activity {
                                p.muted.gamma_multiply(0.7)
                            } else {
                                p.muted
                            },
                        );
                    }

                    if resp.double_clicked() {
                        *action = Some(EcoAction::OpenCharacter(pid.to_owned()));
                    } else if resp.clicked() {
                        picked_person = Some(pid.to_owned());
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            ui.set_max_width(305.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(name).strong().color(ink));
                                ui.label(
                                    RichText::new(format!("({pid}) · Epoch {epoch}"))
                                        .small()
                                        .color(p.muted),
                                );
                            });
                            ui.label(
                                RichText::new(if working {
                                    format!("● Active · {basis_label}")
                                } else {
                                    format!("Character basis: {basis_label}")
                                })
                                .small()
                                .color(if working {
                                    p.ink(TEAL)
                                } else if basis_code == "contextual" {
                                    ink
                                } else {
                                    p.muted
                                }),
                            );
                            if let Some(ev) = live_eval {
                                let shifts = contextual_shifts(ev, base_eval, 4);
                                if !shifts.is_empty() {
                                    let has_deltas = shifts.iter().any(|(_, _, d)| d.is_some());
                                    ui.add_space(4.0_f32);
                                    ui.label(design::caption(
                                        if has_deltas {
                                            "Live shifts vs baseline"
                                        } else {
                                            "Top baseline drives"
                                        },
                                        p.muted,
                                    ));
                                    egui::Grid::new(("eco-tip-shifts", pid))
                                        .spacing([10.0_f32, 2.0_f32])
                                        .show(ui, |ui| {
                                            for (axis, val, delta) in shifts {
                                                ui.label(
                                                    RichText::new(title(&axis))
                                                        .size(12.0_f32)
                                                        .color(p.text),
                                                );
                                                if let Some(d) = delta {
                                                    let d_col = if d >= 0.0 {
                                                        p.ink(TEAL)
                                                    } else {
                                                        p.ink(theme::ACCENT)
                                                    };
                                                    ui.label(
                                                        RichText::new(format!("{:+.2}", val))
                                                            .monospace()
                                                            .size(11.5_f32)
                                                            .color(p.text),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("({:+.2})", d))
                                                            .monospace()
                                                            .size(11.5_f32)
                                                            .color(d_col),
                                                    );
                                                } else {
                                                    ui.label(
                                                        RichText::new(format!("{:+.2}", val))
                                                            .monospace()
                                                            .size(11.5_f32)
                                                            .color(p.muted),
                                                    );
                                                }
                                                ui.end_row();
                                            }
                                        });
                                }
                            }
                            if let Some((state, field_label, note, work_title)) = intention {
                                ui.add_space(4.0_f32);
                                ui.separator();
                                ui.add_space(2.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(design::caption(field_label, p.muted));
                                    ui.label(
                                        RichText::new(format!("· {state}"))
                                            .small()
                                            .color(p.ink(TEAL)),
                                    );
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(home::short_text(note, 180))
                                            .size(12.0_f32)
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                                if scope_is_none && !work_title.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "in {}",
                                            home::short_text(work_title, 44)
                                        ))
                                        .small()
                                        .color(p.muted),
                                    );
                                }
                            }
                            ui.add_space(3.0_f32);
                            ui.label(
                                RichText::new(
                                    "Click to inspect mind below · Double-click for Character Lab",
                                )
                                .small()
                                .color(p.muted),
                            );
                        });
                }

                // E) Render Interactive Activity Hub Nodes
                for (i, (act, resp)) in activities
                    .iter()
                    .zip(activity_resps.into_iter())
                    .enumerate()
                {
                    let r = activity_rects[i];
                    let active_run = self.snapshot.active.iter().any(|c| c["work"] == act.id)
                        || self
                            .snapshot
                            .active_effects
                            .iter()
                            .any(|e| e["work"] == act.id && e["state"] == "dispatched");
                    let is_pinned = active_selected_act_idx == Some(i);
                    let hovered_person_ink = hovered_person_idx.and_then(|hp| {
                        let hpid = s(&personas[hp]["body"], "id");
                        act.members
                            .iter()
                            .any(|m| m == hpid)
                            .then(|| p.ink(persona_color(hpid)))
                    });
                    let dot_col = if active_run {
                        p.ink(TEAL)
                    } else if act.phase == "dissolved" {
                        p.muted
                    } else {
                        p.ink(theme::ACCENT)
                    };
                    let act_accent = if active_run {
                        p.ink(TEAL)
                    } else {
                        p.ink(theme::ACCENT)
                    };
                    let bg = if is_pinned {
                        p.panel.lerp_to_gamma(p.selection, 0.72)
                    } else if resp.hovered() {
                        p.hover
                    } else if active_selected_act_idx.is_some()
                        && hovered_person_ink.is_none()
                    {
                        p.field.lerp_to_gamma(p.panel, 0.55)
                    } else {
                        p.panel
                    };
                    if is_pinned {
                        painter.rect_stroke(
                            r.expand(2.0),
                            10,
                            Stroke::new(1.5_f32, act_accent.gamma_multiply(0.42)),
                            egui::StrokeKind::Outside,
                        );
                    }
                    painter.rect_filled(r, 8, bg);
                    let border_stroke = if is_pinned {
                        Stroke::new(2.0_f32, act_accent)
                    } else if let Some(hp_ink) = hovered_person_ink {
                        Stroke::new(1.5_f32, p.border.lerp_to_gamma(hp_ink, 0.72))
                    } else if resp.hovered() {
                        Stroke::new(1.3_f32, p.border.lerp_to_gamma(act_accent, 0.60))
                    } else if active_run {
                        Stroke::new(1.5_f32, p.ink(TEAL))
                    } else {
                        Stroke::new(1.0_f32, p.border)
                    };
                    painter.rect_stroke(r, 8, border_stroke, egui::StrokeKind::Inside);
                    if is_pinned {
                        painter.rect_filled(
                            Rect::from_min_max(
                                pos2(r.left() + 1., r.top() + 7.),
                                pos2(r.left() + 4.5, r.bottom() - 7.),
                            ),
                            2,
                            act_accent,
                        );
                    }

                    painter.circle_filled(pos2(r.left() + 14., r.top() + 15.), 4.0, dot_col);
                    let phase_txt = if active_run {
                        "LIVE"
                    } else if act.phase == "dissolved" {
                        "ENDED"
                    } else {
                        "OPEN"
                    };
                    painter.text(
                        pos2(r.left() + 24., r.top() + 9.),
                        egui::Align2::LEFT_TOP,
                        phase_txt,
                        FontId::monospace(10.),
                        dot_col,
                    );
                    if is_pinned && r.width() >= 145. {
                        painter.text(
                            pos2(r.right() - 9., r.top() + 10.),
                            egui::Align2::RIGHT_TOP,
                            "MEMBERS",
                            FontId::monospace(9.0_f32),
                            act_accent,
                        );
                    }

                    let tg = egui::WidgetText::from(
                        RichText::new(home::short_text(&act.title, 44))
                            .size(12.5)
                            .strong(),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (r.width() - 20.).max(40.),
                        egui::TextStyle::Body,
                    );
                    painter.galley(pos2(r.left() + 10., r.top() + 25.), tg, p.text);

                    let sub = format!(
                        "{} personas · {} deliveries",
                        act.members.len(),
                        act.deliveries.len()
                    );
                    painter.text(
                        pos2(r.left() + 10., r.bottom() - 18.),
                        egui::Align2::LEFT_TOP,
                        sub,
                        FontId::proportional(11.),
                        p.muted,
                    );
                    if resp.double_clicked() {
                        *action = Some(EcoAction::OpenActivity(act.id.clone()));
                    } else if resp.clicked() {
                        if self.home.ecosystem.selected_activity.as_deref()
                            == Some(act.id.as_str())
                        {
                            toggled_activity = Some(None);
                        } else {
                            toggled_activity = Some(Some(act.id.clone()));
                        }
                    }
                    let member_chips: Vec<(String, Color32)> = act
                        .members
                        .iter()
                        .take(6)
                        .map(|m| (self.label(m).to_owned(), p.ink(persona_color(m))))
                        .collect();
                    let extra_members = act.members.len().saturating_sub(6);
                    let act_title = act.title.clone();
                    let act_kind = if act.kind == "social" {
                        "Conversation"
                    } else {
                        "Task"
                    };
                    let act_deliveries = act.deliveries.len();
                    let act_open_requests = act.open_requests;
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(move |ui| {
                            ui.set_max_width(290.0_f32);
                            ui.label(RichText::new(&act_title).strong().color(p.text));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(phase_txt)
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(dot_col),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "· {act_kind} · {}",
                                        counted(act_deliveries as u64, "delivery", "deliveries")
                                    ))
                                    .small()
                                    .color(p.muted),
                                );
                                if act_open_requests > 0 {
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}",
                                            counted(
                                                act_open_requests as u64,
                                                "human request",
                                                "human requests"
                                            )
                                        ))
                                        .small()
                                        .color(p.ink(theme::ACCENT)),
                                    );
                                }
                            });
                            if !member_chips.is_empty() {
                                ui.add_space(3.0_f32);
                                ui.label(design::caption("Members", p.muted));
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, (m_name, m_col)) in member_chips.iter().enumerate() {
                                        if idx > 0 {
                                            ui.label(RichText::new("·").small().color(p.muted));
                                        }
                                        ui.label(
                                            RichText::new(m_name)
                                                .size(12.0_f32)
                                                .strong()
                                                .color(*m_col),
                                        );
                                    }
                                    if extra_members > 0 {
                                        ui.label(
                                            RichText::new(format!("+{extra_members} more"))
                                                .small()
                                                .color(p.muted),
                                        );
                                    }
                                });
                            }
                            ui.add_space(3.0_f32);
                            ui.label(
                                RichText::new(if is_pinned {
                                    "Click to clear member highlight · Double-click to open Activity"
                                } else {
                                    "Click to highlight members · Double-click to open Activity"
                                })
                                .small()
                                .color(p.muted),
                            );
                        });
                }

                // F) Render Interactive Delivery Package & Output Folder Nodes
                for (i, (href, deliv)) in deliveries.iter().enumerate() {
                    let r = output_rects[i];
                    let body = &deliv["body"];
                    let owner = s(body, "owner");
                    let work = s(body, "work");
                    let hue = p.ink(persona_color(owner));
                    let checks = self.home_index.receiving_checks(href).len();
                    let files = body["artifacts"].as_array().map_or(0, Vec::len);
                    let is_focused_deliv = match focus {
                        CanvasFocus::HoverPerson(hp) => owner == s(&personas[hp]["body"], "id"),
                        CanvasFocus::Activity(fa) => work == activities[fa].id.as_str(),
                        CanvasFocus::None => false,
                    };
                    let resp = ui.interact(r, ui.id().with(("eco-deliv", href)), Sense::click());
                    painter.rect_filled(r, 8, if resp.hovered() { p.hover } else { p.panel });
                    painter.rect_stroke(
                        r,
                        8,
                        Stroke::new(
                            if resp.hovered() || is_focused_deliv {
                                1.5_f32
                            } else {
                                1.0_f32
                            },
                            if resp.hovered() || is_focused_deliv {
                                hue
                            } else {
                                p.border
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    painter.rect_filled(
                        Rect::from_min_max(pos2(r.right() - 4.5, r.top() + 7.), pos2(r.right() - 1., r.bottom() - 7.)),
                        2,
                        hue,
                    );
                    let badge_txt = if checks > 0 {
                        format!("DELIVERY · {files} FILES · ✓ CHECKED")
                    } else {
                        format!("DELIVERY · {files} FILES")
                    };
                    painter.text(
                        pos2(r.left() + 10., r.top() + 8.),
                        egui::Align2::LEFT_TOP,
                        badge_txt,
                        FontId::monospace(9.5),
                        if checks > 0 { p.ink(theme::GREEN) } else { p.ink(TEAL) },
                    );
                    let tg = egui::WidgetText::from(RichText::new(home::short_text(s(body, "title"), 42)).size(12.5).strong())
                        .into_galley(ui, Some(egui::TextWrapMode::Truncate), (r.width() - 22.).max(40.), egui::TextStyle::Body);
                    painter.galley(pos2(r.left() + 10., r.top() + 23.), tg, p.text);
                    painter.text(
                        pos2(r.left() + 10., r.bottom() - 17.),
                        egui::Align2::LEFT_TOP,
                        format!("by {}", self.label(owner)),
                        FontId::proportional(11.),
                        p.muted,
                    );
                    if resp.clicked() {
                        *action = Some(EcoAction::OpenDelivery(href.clone(), work.to_owned()));
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("{}\nClick to inspect in Delivery Desk", s(body, "title")));
                }

                for fi in 0..shown_folders {
                    let (folder, count) = &folders[fi];
                    let oi = deliveries.len() + fi;
                    let r = output_rects[oi];
                    let resp = ui.interact(r, ui.id().with(("eco-folder", folder)), Sense::click());
                    painter.rect_filled(r, 8, if resp.hovered() { p.hover } else { p.panel.gamma_multiply(0.85) });
                    painter.rect_stroke(
                        r,
                        8,
                        Stroke::new(
                            1.0_f32,
                            if resp.hovered() {
                                p.border.lerp_to_gamma(p.ink(theme::BLUE), 0.55)
                            } else {
                                p.border
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        pos2(r.left() + 12., r.top() + 10.),
                        egui::Align2::LEFT_TOP,
                        "OUTPUT FOLDER",
                        FontId::monospace(9.5),
                        p.muted,
                    );
                    painter.text(
                        pos2(r.left() + 12., r.top() + 25.),
                        egui::Align2::LEFT_TOP,
                        format!("{folder}  ({count})"),
                        FontId::proportional(13.),
                        p.text,
                    );
                    if resp.clicked() {
                        *action = Some(EcoAction::OpenArtifacts);
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("{folder} · {} active files\nClick to browse Retained Artifacts", count));
                }

                if active_selected_act_idx.is_some()
                    && ui.rect_contains_pointer(rect)
                    && ui.input(|i| i.pointer.primary_clicked())
                    && picked_person.is_none()
                    && toggled_activity.is_none()
                    && action.is_none()
                {
                    clear_activity_from_bg = true;
                }

                if personas.is_empty() {
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Add personas and create a task to see the live ecosystem.",
                        FontId::proportional(14.),
                        p.muted,
                    );
                }
            });
        if let Some(new_act) = toggled_activity {
            if let Some(ref aid) = new_act {
                if let Some(act) = self.home_index.activity(aid) {
                    if !act.members.is_empty()
                        && !act
                            .members
                            .iter()
                            .any(|m| m == &self.home.ecosystem.selected_person)
                    {
                        self.home.ecosystem.selected_person = act.members[0].clone();
                    }
                }
            }
            self.home.ecosystem.selected_activity = new_act;
        } else if let Some(pid) = picked_person {
            let outside_pinned = self
                .home
                .ecosystem
                .selected_activity
                .as_deref()
                .and_then(|aid| self.home_index.activity(aid))
                .is_some_and(|a| !a.members.iter().any(|m| m == &pid));
            if outside_pinned {
                self.home.ecosystem.selected_activity = None;
            }
            self.home.ecosystem.selected_person = pid;
        } else if clear_activity_from_bg && action.is_none() {
            self.home.ecosystem.selected_activity = None;
        }
    }

    fn ecosystem_mind_inspector(
        &self,
        ui: &mut Ui,
        contract: &FeatureContract,
        action: &mut Option<EcoAction>,
    ) {
        let p = theme::palette(ui);
        let pid = &self.home.ecosystem.selected_person;
        let person = self
            .records("personas")
            .iter()
            .find(|pr| s(&pr["body"], "id") == pid);
        let Some(person) = person else {
            card(ui).show(ui, |ui| {
                ui.weak("Select a persona on the ecosystem map to inspect its live mind.");
            });
            return;
        };
        let body = &person["body"];
        let name = body["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(pid);
        let epoch = body["epoch"].as_u64().unwrap_or(0);
        let hue = persona_color(pid);
        let ink = p.ink(hue);
        let scope = self.home.ecosystem.activity_filter.as_deref();
        let effective_scope = scope.or_else(|| {
            self.home
                .ecosystem
                .selected_activity
                .as_deref()
                .filter(|aid| {
                    self.home_index
                        .activity(aid)
                        .is_some_and(|a| a.members.iter().any(|m| m == pid))
                })
        });
        let (live_eval, base_eval, basis_code, basis_label) = {
            let res = persona_live_eval(self, pid, effective_scope);
            if res.2 == "contextual" || effective_scope == scope {
                res
            } else {
                persona_live_eval(self, pid, scope)
            }
        };
        let intention = effective_scope
            .and_then(|w| persona_latest_intention(self, pid, Some(w)))
            .or_else(|| persona_latest_intention(self, pid, scope));

        let authored_files = self
            .snapshot
            .assets
            .iter()
            .filter(|a| a["current"] != false && a["body"]["retired"] != true && a["body"]["owner"] == pid.as_str())
            .count();
        let authored_deliveries = self
            .records("deliveries")
            .iter()
            .filter(|d| s(&d["body"], "owner") == pid)
            .count();
        let open_questions = self
            .records("development")
            .iter()
            .filter(|q| {
                s(&q["body"], "owner") == pid
                    && !matches!(s(&q["body"]["interpretation"], "disposition"), "closed" | "rejected")
            })
            .count();
        let trials_count = self
            .character_decisions
            .iter()
            .filter(|d| d["actor"] == pid.as_str() && d["maintenance"]["kind"] == "trial")
            .count();

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let (av_r, _) = ui.allocate_exact_size(vec2(32., 32.), Sense::hover());
                    design::persona_mark(ui, av_r, name, hue);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(name).size(19.).strong().color(ink));
                            theme::badge(ui, &format!("Epoch {epoch}"), ink);
                            theme::badge(
                                ui,
                                basis_label,
                                if basis_code == "contextual" { TEAL } else { p.muted },
                            );
                        });
                        ui.small(format!(
                            "{authored_files} files · {authored_deliveries} deliveries · {open_questions} open questions · {trials_count} trials"
                        ));
                    });
                });
                ui.add_space(8.);

                // Full 12-axis Radar + Top Drives side-by-side
                let wide = ui.available_width() >= 380.;
                let draw_radar_widget = |ui: &mut Ui| {
                    let size_px = 164.;
                    let (r, _) = ui.allocate_exact_size(vec2(size_px, size_px), Sense::hover());
                    paint_radar(
                        ui.painter(),
                        r.center(),
                        56.,
                        contract,
                        live_eval,
                        base_eval,
                        hue,
                        p,
                        true,
                    );
                };
                let draw_drive_bars = |ui: &mut Ui| {
                    ui.label(design::caption("Active drives", p.muted));
                    if let Some(ev) = live_eval {
                        let drives = top_drives(ev, 5);
                        for (axis, val) in drives {
                            let base_val = base_eval
                                .and_then(|b| b.outputs.get(&axis))
                                .map(|o| o.value);
                            let delta = base_val.map(|b| val - b).unwrap_or(0.0);
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [76., 16.],
                                    egui::Label::new(RichText::new(title(&axis)).size(11.5)).truncate(),
                                );
                                let bar_w = (ui.available_width() - 94.).clamp(28., 118.);
                                let (br, _) = ui.allocate_exact_size(vec2(bar_w, 8.), Sense::hover());
                                let bp = ui.painter();
                                bp.rect_filled(br, 4, p.field);
                                let mid = br.center().x;
                                let frac = (val as f32).clamp(-1.0, 1.0);
                                let fill_r = if frac >= 0.0 {
                                    Rect::from_min_max(pos2(mid, br.top()), pos2(mid + frac * bar_w * 0.5, br.bottom()))
                                } else {
                                    Rect::from_min_max(pos2(mid + frac * bar_w * 0.5, br.top()), pos2(mid, br.bottom()))
                                };
                                bp.rect_filled(fill_r, 4, if frac >= 0.0 { ink } else { p.muted });
                                bp.vline(mid, br.y_range(), Stroke::new(1.0_f32, p.border));
                                if basis_code == "contextual" && delta.abs() >= 0.01 {
                                    let d_col = if delta >= 0.0 {
                                        p.ink(TEAL)
                                    } else {
                                        p.ink(theme::ACCENT)
                                    };
                                    let mut job = egui::text::LayoutJob::default();
                                    let mono = FontId::monospace(11.0_f32);
                                    job.append(
                                        &format!("{:+.2}", val),
                                        0.0_f32,
                                        egui::TextFormat::simple(mono.clone(), p.text),
                                    );
                                    job.append(
                                        &format!(" ({:+.2})", delta),
                                        0.0_f32,
                                        egui::TextFormat::simple(mono, d_col),
                                    );
                                    ui.label(job);
                                } else {
                                    ui.label(
                                        RichText::new(format!("{:+.2}", val))
                                            .monospace()
                                            .size(11.)
                                            .color(p.muted),
                                    );
                                }
                            });
                        }
                    } else {
                        ui.weak("Waiting for character package activation.");
                    }
                };

                if wide {
                    ui.horizontal_top(|ui| {
                        draw_radar_widget(ui);
                        ui.add_space(6.);
                        ui.vertical(draw_drive_bars);
                    });
                } else {
                    draw_radar_widget(ui);
                    ui.add_space(6.);
                    draw_drive_bars(ui);
                }

                if let Some((state, field_label, note, work_title)) = intention {
                    ui.add_space(6.0_f32);
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(9, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(design::caption(field_label, p.muted));
                                ui.label(
                                    RichText::new(format!("· {state}"))
                                        .small()
                                        .color(p.ink(TEAL)),
                                );
                                if scope.is_none() && !work_title.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "· {}",
                                            home::short_text(work_title, 34)
                                        ))
                                        .small()
                                        .color(p.muted),
                                    );
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(home::short_text(note, 220))
                                        .size(12.5_f32)
                                        .color(p.text),
                                )
                                .wrap(),
                            )
                            .on_hover_text(note);
                        });
                }

                ui.add_space(8.);
                ui.separator();
                ui.add_space(6.);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(theme::primary("Character Lab →")).clicked() {
                        *action = Some(EcoAction::OpenCharacter(pid.to_owned()));
                    }
                    if ui.button("Full profile →").clicked() {
                        *action = Some(EcoAction::OpenProfile(pid.to_owned()));
                    }
                    if ui.button("Message…").clicked() {
                        *action = Some(EcoAction::MessagePerson(pid.to_owned()));
                    }
                });
            });
    }

    fn ecosystem_deliverables_and_pulse(&self, ui: &mut Ui, action: &mut Option<EcoAction>) {
        let p = theme::palette(ui);
        let scope = self.home.ecosystem.activity_filter.as_deref();
        let all_deliveries = self.records("deliveries");
        let deliveries: Vec<&Value> = self
            .home_index
            .deliveries
            .iter()
            .filter_map(|&i| all_deliveries.get(i))
            .filter(|d| scope.is_none_or(|w| s(&d["body"], "work") == w))
            .take(3)
            .collect();

        // A) Latest Deliverables Showcase
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    eyebrow(ui, "LATEST DELIVERABLES");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(4.);
                        if ui.link("All deliveries →").clicked() {
                            *action = Some(EcoAction::OpenDeliveries);
                        }
                    });
                });
                ui.add_space(6.);
                if deliveries.is_empty() {
                    ui.weak("No formal delivery packages issued yet. Deliverables will appear here as personas publish verified work.");
                } else {
                    let asset_paths: BTreeMap<&str, &str> = self
                        .snapshot
                        .assets
                        .iter()
                        .map(|a| (s(a, "reference"), s(&a["body"], "path")))
                        .collect();
                    for deliv in deliveries {
                        let b = &deliv["body"];
                        let href = inbox::handle(deliv);
                        let owner = s(b, "owner");
                        let work = s(b, "work");
                        let hue = p.ink(persona_color(owner));
                        let checks = self.home_index.receiving_checks(&href).len();
                        let files = b["artifacts"].as_array().map(Vec::as_slice).unwrap_or(&[]);

                        let mut counts: BTreeMap<&'static str, (usize, Color32)> = BTreeMap::new();
                        for f in files.iter().filter_map(Value::as_str) {
                            let path = asset_paths.get(f).copied().unwrap_or(f);
                            let (tag, col) = format_pill(path);
                            counts.entry(tag).or_insert((0, col)).0 += 1;
                        }

                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(7)
                            .inner_margin(10)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .link(RichText::new(home::short_text(s(b, "title"), 68)).strong())
                                        .on_hover_text(&href)
                                        .clicked()
                                    {
                                        *action = Some(EcoAction::OpenDelivery(href.clone(), work.to_owned()));
                                    }
                                    if checks > 0 {
                                        theme::badge(ui, &format!("✓ {checks} checked"), theme::GREEN);
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new(self.label(owner)).size(12.).color(hue));
                                    ui.weak("·");
                                    for (tag, (n, col)) in &counts {
                                        theme::badge(ui, &format!("{n} {tag}"), *col);
                                    }
                                });
                            });
                        ui.add_space(6.);
                    }
                }
            });

        ui.add_space(10.);

        // B) Live Ecosystem Activity Pulse
        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(10)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                eyebrow(ui, "RECENT ECOSYSTEM PULSE");
                ui.add_space(6.);
                let highlights: Vec<&Value> = self
                    .events
                    .iter()
                    .rev()
                    .filter(|e| scope.is_none_or(|w| s(e, "work") == w))
                    .filter(|e| {
                        let k = s(e, "kind");
                        (k == "delivery" && s(e, "target") == "*")
                            || matches!(
                                k,
                                "delivery_check"
                                    | "package_review"
                                    | "personal_trial_proposed"
                                    | "model_changed"
                                    | "message"
                                    | "reply"
                                    | "user_message"
                            )
                            || (k == "tool_result"
                                && matches!(
                                    s(&e["body"], "tool"),
                                    "asset.save" | "command.local" | "persona.assess"
                                ))
                    })
                    .take(7)
                    .collect();

                if highlights.is_empty() {
                    ui.weak("Ecosystem events will stream here as personas collaborate and build.");
                } else {
                    for ev in highlights {
                        let kind = s(ev, "kind");
                        let actor = s(ev, "actor");
                        let work = s(ev, "work");
                        let seq = ev["event"].as_i64().unwrap_or(0);
                        let (tag, tint) = match kind {
                            "delivery" => ("DELIVERY", theme::ACCENT),
                            "delivery_check" | "package_review" => ("VERIFIED", theme::GREEN),
                            "personal_trial_proposed" | "model_changed" => ("EVOLUTION", PURPLE),
                            "message" | "reply" | "user_message" => ("EXCHANGE", TEAL),
                            _ => ("BUILD", theme::BLUE),
                        };
                        let detail = {
                            let t = live_board::event_text(ev);
                            if !t.is_empty() {
                                home::short_text(t, 76)
                            } else {
                                home::short_text(
                                    ev["tool_outcome"]["file_path"]
                                        .as_str()
                                        .or(ev["tool_outcome"]["label"].as_str())
                                        .or(ev["body"]["title"].as_str())
                                        .unwrap_or(kind),
                                    76,
                                )
                            }
                        };
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(time_label(ev["created"].as_i64().unwrap_or(0)))
                                    .monospace()
                                    .size(10.5)
                                    .weak(),
                            );
                            theme::badge(ui, tag, tint);
                            ui.label(
                                RichText::new(self.label(actor))
                                    .size(12.)
                                    .strong()
                                    .color(p.ink(persona_color(actor))),
                            );
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(detail).size(12.).color(p.muted))
                                        .truncate()
                                        .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *action = Some(EcoAction::OpenEvent(work.to_owned(), seq));
                            }
                        });
                    }
                }
            });
    }
}
