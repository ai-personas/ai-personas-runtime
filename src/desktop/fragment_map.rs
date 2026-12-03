//! Inspect recorded paths and exact qualification edges, without semantic inference.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

struct Node<'a> {
    reference: Value,
    entry: Option<&'a Value>,
    records: Vec<&'a Value>,
    scope: &'a str,
}

pub(super) fn entry_scope<'a>(entry: &'a Value, revision: &Value) -> &'a str {
    match entry["scope"].as_str() {
        Some(scope) => scope,
        None if !revision["source"].is_null()
            && !revision["revision"].is_null()
            && entry["reference"]["source"] == revision["source"]
            && entry["reference"]["revision"] == revision["revision"] =>
        {
            "fragments"
        }
        None => "unavailable",
    }
}

fn key(reference: &Value) -> String {
    reference.to_string()
}
fn caption(reference: &Value) -> String {
    let revision = reference["revision"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| reference["revision"].to_string());
    let short: String = revision.chars().take(12).collect();
    let suffix = if revision.chars().count() > 12 {
        "…"
    } else {
        ""
    };
    let range = match (reference["start"].as_u64(), reference["end"].as_u64()) {
        (Some(start), Some(end)) => format!(" · bytes {start}..{end}"),
        _ => String::new(),
    };
    let representation = &reference["representation"];
    let format = match representation
        .as_str()
        .or_else(|| representation["kind"].as_str())
    {
        Some("utf8") => "UTF-8".to_owned(),
        Some("json_string") => format!("JSON string {}", s(representation, "pointer")),
        Some("bytes_metadata") => "Byte metadata".to_owned(),
        Some("unsupported") => format!("Unsupported representation {}", s(representation, "name")),
        _ => "Representation unavailable".to_owned(),
    };
    format!(
        "{} · {short}{suffix} · {format}{range}",
        s(reference, "source")
    )
}
fn scope_label(scope: &str) -> &str {
    match scope {
        "fragments" => "Characteristic fragment",
        "assets" => "Supporting asset",
        _ => "Scope unavailable",
    }
}

#[derive(Default)]
struct PathTree {
    folders: BTreeMap<String, PathTree>,
    entries: Vec<String>,
}
impl PathTree {
    fn insert(&mut self, path: &str, reference: String) {
        let parts: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
        let mut branch = self;
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            branch = branch.folders.entry((*part).to_owned()).or_default();
        }
        branch.entries.push(reference);
    }
    fn show(&self, ui: &mut Ui, nodes: &BTreeMap<String, Node<'_>>, focus: &mut String) {
        for (folder, tree) in &self.folders {
            ui.push_id(folder, |ui| {
                egui::CollapsingHeader::new(folder)
                    .default_open(true)
                    .show(ui, |ui| tree.show(ui, nodes, focus));
            });
        }
        for reference in &self.entries {
            node_card(ui, nodes, reference, focus);
        }
    }
}

fn scope_tone(scope: &str, p: theme::Palette) -> Color32 {
    match scope {
        "fragments" => theme::BLUE,
        "assets" => theme::ACCENT,
        _ => p.muted,
    }
}

fn scope_short(scope: &str) -> &str {
    match scope {
        "fragments" => "FRAGMENT",
        "assets" => "ASSET",
        _ => "UNAVAILABLE",
    }
}

fn node_matches_filter(node: &Node<'_>, reference: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let path = node.entry.map(|entry| s(entry, "path")).unwrap_or("");
    let source = s(&node.reference, "source");
    path.to_lowercase().contains(query)
        || source.to_lowercase().contains(query)
        || scope_label(node.scope).to_lowercase().contains(query)
        || reference.to_lowercase().contains(query)
}

fn node_card(
    ui: &mut Ui,
    nodes: &BTreeMap<String, Node<'_>>,
    reference: &str,
    focus: &mut String,
) {
    let Some(node) = nodes.get(reference) else {
        return;
    };
    let p = theme::palette(ui);
    let tone = scope_tone(node.scope, p);
    let selected = focus.as_str() == reference;
    let title = node
        .entry
        .map(|entry| s(entry, "path"))
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| s(&node.reference, "source"));
    let meta = caption(&node.reference);
    let fill = if selected { p.wash(tone) } else { p.field };
    let stroke = if selected {
        egui::Stroke::new(1.0_f32, p.border_for(tone))
    } else {
        egui::Stroke::new(0.85_f32, p.hairline)
    };
    ui.push_id(reference, |ui| {
        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(6)
            .inner_margin(egui::Margin {
                left: if selected { 11 } else { 9 },
                right: 9,
                top: 6,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0_f32;
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        design::pill_tag(ui, scope_short(node.scope), tone, true, false);
                        ui.with_layout(
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(title)
                                            .size(13.0_f32)
                                            .strong()
                                            .color(p.ink_on(p.text, fill)),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            },
                        );
                    });
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(meta)
                            .monospace()
                            .size(11.0_f32)
                            .color(p.ink_on(p.muted, fill)),
                    )
                    .truncate()
                    .selectable(false),
                );
            })
            .response;
        let rect = frame_resp.rect;
        if selected && rect.height() > 8.0_f32 {
            let rail = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 1.5_f32, rect.top() + 5.0_f32),
                egui::pos2(rect.left() + 4.5_f32, rect.bottom() - 5.0_f32),
            );
            ui.painter().rect_filled(rail, 2.0_f32, p.ink_on(tone, fill));
        }
        let click_resp = ui
            .interact(rect, ui.id().with("select-node"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{title}\n{reference}"));
        if click_resp.hovered() && !selected {
            ui.painter().rect_stroke(
                rect,
                6.0_f32,
                egui::Stroke::new(1.0_f32, p.border),
                egui::StrokeKind::Inside,
            );
        }
        if click_resp.clicked() {
            *focus = reference.to_owned();
        }
    });
    ui.add_space(3.0_f32);
}

impl App {
    pub(super) fn persona_relationships(&mut self, ui: &mut Ui, snapshot: &Value) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        theme::header(ui, Icon::People, "Fragment relationships", "RECORDED LINKS");
        ui.add_space(4.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Paths show recorded file organization. Arrows show exact required qualifications or current character references. Shared wording, topics, and folder placement do not establish semantic links.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(6.0_f32);
        let filter_id = ui.id().with(("fragment-filter", s(snapshot, "persona")));
        let mut filter_text = ui
            .data(|data| data.get_temp::<String>(filter_id))
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0_f32;
            let search_w = ui.available_width().clamp(160.0_f32, 320.0_f32);
            ui.allocate_ui_with_layout(
                egui::vec2(search_w, ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    design::search_field(
                        ui,
                        &mut filter_text,
                        "Filter paths, sources, or references…",
                        ("fragment-filter-input", s(snapshot, "persona")),
                    );
                },
            );
            ui.checkbox(&mut self.profile_history, "Include historical revisions");
        });
        ui.data_mut(|data| data.insert_temp(filter_id, filter_text.clone()));
        let filter_lc = filter_text.trim().to_lowercase();
        ui.add_space(6.0_f32);

        let mut nodes = BTreeMap::new();
        let mut edges = BTreeSet::new();
        let mut character = Vec::new();
        for revision in models_at(snapshot, "characteristic_revisions")
            .iter()
            .filter(|revision| self.profile_history || revision["current"] == true)
        {
            for entry in models_at(&revision["context"], "entries") {
                let reference = &entry["reference"];
                if reference.is_null() {
                    continue;
                }
                let target = key(reference);
                let node = nodes.entry(target.clone()).or_insert_with(|| Node {
                    reference: reference.clone(),
                    entry: None,
                    records: Vec::new(),
                    scope: "unavailable",
                });
                node.entry = Some(entry);
                node.scope = entry_scope(entry, revision);
                node.records.push(entry);
                for role in models_at(entry, "roles")
                    .iter()
                    .filter(|role| role["role"] == "qualification")
                {
                    let parent = &role["required_by"];
                    if parent.is_null() {
                        continue;
                    }
                    let from = key(parent);
                    nodes.entry(from.clone()).or_insert_with(|| Node {
                        reference: parent.clone(),
                        entry: None,
                        records: Vec::new(),
                        scope: "unavailable",
                    });
                    edges.insert((from, target.clone()));
                }
            }
        }
        for reference in models_at(&snapshot["character"], "own_voice") {
            let id = key(reference);
            nodes.entry(id.clone()).or_insert_with(|| Node {
                reference: reference.clone(),
                entry: None,
                records: Vec::new(),
                scope: "unavailable",
            });
            character.push(id);
        }
        let state_id = ui.id().with(("fragment-focus", s(snapshot, "persona")));
        let retained = ui.data(|data| data.get_temp::<String>(state_id));
        let outside_view = retained
            .as_ref()
            .filter(|id| !nodes.contains_key(*id))
            .cloned();
        if let Some(id) = &outside_view {
            if let Ok(reference) = serde_json::from_str::<Value>(id) {
                nodes.insert(
                    id.clone(),
                    Node {
                        reference,
                        entry: None,
                        records: Vec::new(),
                        scope: "unavailable",
                    },
                );
            }
        }
        if nodes.is_empty() {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No recorded links",
                "No characteristic references or qualification links are available in this inspection.",
                |_| {},
            );
            return;
        }
        let mut focus = retained
            .filter(|id| nodes.contains_key(id))
            .unwrap_or_else(|| {
                character
                    .first()
                    .cloned()
                    .unwrap_or_else(|| nodes.keys().next().unwrap().clone())
            });

        let mut tree = PathTree::default();
        let mut matched_paths = 0usize;
        for (id, node) in &nodes {
            if let Some(entry) = node.entry {
                if node_matches_filter(node, id, &filter_lc) {
                    tree.insert(s(entry, "path"), id.clone());
                    matched_paths += 1;
                }
            }
        }
        let filtered_character: Vec<&String> = character
            .iter()
            .filter(|id| {
                nodes
                    .get(id.as_str())
                    .is_some_and(|node| node_matches_filter(node, id, &filter_lc))
            })
            .collect();

        let draw_index = |ui: &mut Ui, focus: &mut String| {
            let plate = egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .shadow(p.shadow())
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::CollapsingHeader::new(format!(
                        "Current character · own-voice ({})",
                        filtered_character.len()
                    ))
                    .id_salt("fragment-own-voice")
                    .default_open(false)
                    .show(ui, |ui| {
                        if filtered_character.is_empty() {
                            ui.label(
                                RichText::new(if character.is_empty() {
                                    "No own-voice reference is available in the current character record."
                                } else {
                                    "No own-voice references match this filter."
                                })
                                .size(12.0_f32)
                                .color(p.muted),
                            );
                        }
                        for reference in &filtered_character {
                            node_card(ui, &nodes, reference, focus);
                        }
                    });
                    ui.add_space(6.0_f32);
                    design::section_header(
                        ui,
                        "Recorded path hierarchy",
                        Some(&format!("{matched_paths} shown")),
                    );
                    if matched_paths == 0 {
                        ui.label(
                            RichText::new("No recorded paths match this filter.")
                                .size(12.0_f32)
                                .color(p.muted),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("fragment-paths")
                            .max_height(260.0_f32)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                tree.show(ui, &nodes, focus);
                            });
                    }
                })
                .response;
            design::specimen_card_chrome(ui.painter(), plate.rect, 8.0_f32, None, p, dark);
        };

        let draw_detail = |app: &mut Self, ui: &mut Ui, focus: &mut String| {
            let selected = focus.clone();
            let node = &nodes[&selected];
            let tone = scope_tone(node.scope, p);
            let plate = egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .shadow(p.shadow())
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if outside_view.as_ref() == Some(&selected) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "The selected exact reference is outside the visible snapshot or history filter. Its identity is retained; no other revision or range is substituted.",
                                )
                                .size(12.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0_f32);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        design::pill_tag(ui, scope_label(node.scope), tone, false, true);
                        if character.contains(&selected) {
                            design::pill_tag(ui, "OWN-VOICE", theme::GREEN, true, false);
                        }
                        ui.label(
                            RichText::new(caption(&node.reference))
                                .monospace()
                                .size(11.5_f32)
                                .color(p.muted),
                        )
                        .on_hover_text(selected.clone());
                    });
                    ui.add_space(6.0_f32);
                    let incoming: Vec<_> = edges.iter().filter(|(_, to)| to == &selected).collect();
                    let outgoing: Vec<_> =
                        edges.iter().filter(|(from, _)| from == &selected).collect();
                    if incoming.is_empty() && outgoing.is_empty() {
                        ui.label(
                            RichText::new(
                                "No qualification edge is recorded for this exact reference in the visible snapshot.",
                            )
                            .size(12.0_f32)
                            .color(p.muted),
                        );
                    } else {
                        if !incoming.is_empty() {
                            design::section_header(
                                ui,
                                "Required by",
                                Some(&incoming.len().to_string()),
                            );
                            for (from, _) in incoming {
                                node_card(ui, &nodes, from, focus);
                            }
                        }
                        if !outgoing.is_empty() {
                            design::section_header(
                                ui,
                                "Requires qualification",
                                Some(&outgoing.len().to_string()),
                            );
                            for (_, to) in outgoing {
                                node_card(ui, &nodes, to, focus);
                            }
                        }
                    }
                    if let Some(entry) = node.entry {
                        ui.add_space(6.0_f32);
                        design::divider_h(ui);
                        ui.add_space(6.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(s(entry, "path"));
                            if entry["retired"] == true {
                                design::pill_tag(ui, "RETIRED", theme::ACCENT, true, false);
                            }
                        });
                        if !s(entry, "author").is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Recorded author")
                                        .size(12.0_f32)
                                        .color(p.muted),
                                );
                                app.persona_link(ui, s(entry, "author"));
                            });
                        }
                        ui.add_space(4.0_f32);
                        egui::ScrollArea::vertical()
                            .id_salt(("linked-entry", &selected))
                            .max_height(280.0_f32)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                theme::message_body(ui, s(entry, "text"));
                            });
                        ui.add_space(4.0_f32);
                        egui::CollapsingHeader::new(
                            "Exact reference, roles & all visible context records",
                        )
                        .id_salt(("fragment-raw-records", &selected))
                        .show(ui, |ui| {
                            for (index, record) in node.records.iter().enumerate() {
                                ui.label(format!("Context record {}", index + 1));
                                json_view(ui, record);
                            }
                        });
                    } else {
                        ui.add_space(6.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "This exact reference is recorded, but its body is not included under the current filter. Include historical revisions to inspect any retained older bodies. A different range or revision is not substituted.",
                                )
                                .size(12.0_f32)
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.collapsing("Exact reference", |ui| json_view(ui, &node.reference));
                    }
                })
                .response;
            design::specimen_card_chrome(ui.painter(), plate.rect, 8.0_f32, Some(tone), p, dark);
        };

        if ui.available_width() >= 760.0_f32 {
            let total_w = ui.available_width();
            let gap = 12.0_f32;
            let left_w = ((total_w - gap) * 0.42_f32).clamp(240.0_f32, 380.0_f32);
            let right_w = (total_w - gap - left_w).max(260.0_f32);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    draw_index(ui, &mut focus);
                });
                ui.add_space((gap - ui.spacing().item_spacing.x).max(0.0_f32));
                ui.vertical(|ui| {
                    ui.set_width(right_w);
                    draw_detail(self, ui, &mut focus);
                });
            });
        } else {
            draw_index(ui, &mut focus);
            ui.add_space(8.0_f32);
            draw_detail(self, ui, &mut focus);
        }

        ui.data_mut(|data| data.insert_temp(state_id, focus));
        ui.add_space(6.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Supporting assets remain separate from characteristic fragments. These links do not establish that a later invocation supplied or used the referenced body.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
    }
}
