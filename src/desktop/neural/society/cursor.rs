use super::*;

impl View {
    pub(super) fn time_cursor(&mut self, ui: &mut Ui, app: &App, history: &History) -> usize {
        let timeline = history.time;
        let total = timeline.entries.len();
        if total == 0 && self.held.is_none() {
            return 0;
        }
        let p = theme::palette(ui);
        let inks = [p.ink(TEAL), p.ink(PURPLE), p.muted];
        egui::Frame::new()
            .fill(p.panel)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut end = timeline.end(self.held);
                let wide = ui.available_width() >= 900.0_f32;
                let narrow = ui.available_width() < 600.0_f32;
                let stamp = self
                    .held
                    .or_else(|| timeline.entries.last().map(|e| e.event));
                let held = self.held.is_some();
                let previous = |at: Option<usize>| {
                    let at = at.or_else(|| timeline.entries.last().map(|e| e.event))?;
                    let count = timeline.entries.partition_point(|e| e.event < at);
                    (count > 0).then_some(count)
                };
                let mut controls = |ui: &mut Ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        let earlier = previous(self.held);
                        if ui
                            .add_enabled(earlier.is_some(), egui::Button::new("Earlier").small())
                            .on_hover_text("Step one contribution earlier (←)")
                            .clicked()
                        {
                            if let Some(n) = earlier {
                                self.held = Some(timeline.entries[n - 1].event);
                            }
                        }
                        if ui
                            .add_enabled(end < total, egui::Button::new("Later").small())
                            .on_hover_text("Step one contribution later (→)")
                            .clicked()
                        {
                            self.held = Some(timeline.entries[end].event);
                        }
                        let hold_btn = ui
                            .small_button(if held { "Follow latest" } else { "Hold here" })
                            .on_hover_text(if held {
                                "Return to live workspace stream"
                            } else {
                                "Freeze the map and reader at this contribution"
                            });
                        if hold_btn.clicked() {
                            self.held = if held { None } else { stamp };
                        }
                    });
                };
                let legend = |ui: &mut Ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    for (label, ink) in ["Addressed", "Shared", "Individual work"]
                        .into_iter()
                        .zip(inks)
                    {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            let (r, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(8.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(r.center(), 3.0_f32, ink);
                            ui.label(RichText::new(label).size(12.0_f32).color(p.muted));
                        });
                    }
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                    let label = if self.activity.is_some() {
                        "Activity history"
                    } else {
                        "Workspace history"
                    };
                    ui.label(design::caption(label, p.muted));
                    if let Some(e) = stamp.and_then(|i| app.events.get(i)) {
                        let at = if held { "Held at" } else { "Latest" };
                        ui.label(
                            RichText::new(format!(
                                "{at} #{} · {}",
                                e["event"],
                                s(e, "created_utc")
                            ))
                            .size(12.0_f32)
                            .color(if held { p.accent } else { p.muted }),
                        );
                    }
                    if total > 0 {
                        ui.label(
                            RichText::new(format!("{end}/{total}"))
                                .monospace()
                                .size(11.5_f32)
                                .color(if held { p.accent } else { p.muted }),
                        );
                    }
                    if !narrow {
                        ui.add_space(4.0_f32);
                        controls(ui);
                    }
                    if wide && total > 0 {
                        ui.add_space(6.0_f32);
                        ui.separator();
                        ui.add_space(2.0_f32);
                        legend(ui);
                    }
                });
                if narrow {
                    ui.add_space(4.0_f32);
                    ui.horizontal_wrapped(|ui| controls(ui));
                }
                if total == 0 {
                    return 0;
                }
                ui.add_space(6.0_f32);
                end = timeline.end(self.held);
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 32.0_f32),
                    egui::Sense::click_and_drag(),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::slider(true, end as f64, "History cursor")
                });
                let strip = rect.shrink2(egui::vec2(5.0_f32, 4.0_f32));
                let at_x = |x: f32| {
                    let fraction =
                        ((x - strip.left()) / strip.width().max(1.0_f32)).clamp(0.0_f32, 1.0_f32);
                    1 + (fraction * (total - 1) as f32).round() as usize
                };
                if response.clicked() || response.dragged() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        end = at_x(pos.x);
                        self.held = Some(timeline.entries[end - 1].event);
                        response.request_focus();
                    }
                }
                if response.has_focus() {
                    ui.input_mut(|input| {
                        for (key, dest) in [
                            (egui::Key::ArrowLeft, previous(self.held)),
                            (egui::Key::ArrowRight, (end < total).then_some(end + 1)),
                            (egui::Key::Home, Some(1)),
                            (egui::Key::End, Some(total)),
                        ] {
                            if input.consume_key(egui::Modifiers::NONE, key) {
                                let Some(dest) = dest else {
                                    continue;
                                };
                                end = dest;
                                self.held = Some(timeline.entries[dest - 1].event);
                            }
                        }
                    });
                }
                let is_held = self.held.is_some();
                let paint = ui.painter();
                paint.rect_filled(rect, 5, p.field);
                let bins = total.min((strip.width() / 5.0_f32).clamp(1.0_f32, 180.0_f32) as usize);
                let step = strip.width() / bins as f32;
                let bar_radius = if step > 3.5_f32 { 1.0_f32 } else { 0.0_f32 };
                for bin in 0..bins {
                    let lo = total * bin / bins;
                    let hi = total * (bin + 1) / bins;
                    let left = strip.left() + step * bin as f32;
                    let mut bottom = strip.bottom();
                    for (channel, ink) in timeline.channels.iter().zip(inks) {
                        let count = channel.partition_point(|i| *i < hi)
                            - channel.partition_point(|i| *i < lo);
                        if count == 0 {
                            continue;
                        }
                        let top = bottom - strip.height() * count as f32 / (hi - lo) as f32;
                        let color = p
                            .field
                            .lerp_to_gamma(ink, if lo < end { 0.84_f32 } else { 0.27_f32 });
                        paint.rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(left, top),
                                egui::pos2(left + (step - 1.0_f32).max(1.0_f32), bottom),
                            ),
                            bar_radius,
                            color,
                        );
                        bottom = top;
                    }
                }
                let fraction = if end == 0 {
                    0.0_f32
                } else if total == 1 {
                    1.0_f32
                } else {
                    end.saturating_sub(1) as f32 / (total - 1) as f32
                };
                let x = strip.left() + fraction * strip.width();
                paint.line_segment(
                    [
                        egui::pos2(strip.left(), rect.bottom() - 1.5_f32),
                        egui::pos2(x, rect.bottom() - 1.5_f32),
                    ],
                    Stroke::new(
                        2.0_f32,
                        if is_held {
                            p.accent.gamma_multiply(0.65_f32)
                        } else {
                            p.muted.gamma_multiply(0.45_f32)
                        },
                    ),
                );
                let track_border = if response.has_focus() {
                    p.accent
                } else if response.hovered() || response.dragged() {
                    p.border.lerp_to_gamma(p.muted, 0.50_f32)
                } else {
                    p.border
                };
                paint.rect_stroke(
                    rect,
                    5,
                    Stroke::new(1.0_f32, track_border),
                    egui::StrokeKind::Inside,
                );
                if let Some(pos) = response.hover_pos() {
                    let hx = pos.x.clamp(strip.left(), strip.right());
                    paint.vline(
                        hx,
                        strip.y_range(),
                        Stroke::new(1.0_f32, p.muted.gamma_multiply(0.55_f32)),
                    );
                }
                let cursor_ink = if is_held { p.accent } else { p.text };
                paint.vline(x, rect.y_range(), Stroke::new(2.0_f32, cursor_ink));
                paint.circle_filled(egui::pos2(x, rect.top() + 4.0_f32), 4.0_f32, cursor_ink);
                paint.circle_stroke(
                    egui::pos2(x, rect.top() + 4.0_f32),
                    4.0_f32,
                    Stroke::new(1.0_f32, p.panel),
                );
                let hover = response.hover_pos().map(|pos| at_x(pos.x));
                response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        if let Some(point) = hover {
                            let entry = timeline.entries[point - 1];
                            if let Some(event) = app.events.get(entry.event) {
                                ui.strong(format!("Contribution {point} of {total}"));
                                ui.label(format!(
                                    "#{} · {}",
                                    event["event"],
                                    s(event, "created_utc")
                                ));
                                ui.label(format!(
                                    "{} {}",
                                    history.name(entry.from),
                                    app.event_heading(event)
                                ));
                            }
                        }
                        ui.small("Click or drag to inspect this point in history.");
                    });
                if !wide {
                    ui.add_space(5.0_f32);
                    ui.horizontal_wrapped(legend);
                }
                end
            })
            .inner
    }
}
