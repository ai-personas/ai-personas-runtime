use super::*;

impl View {
    pub(super) fn time_cursor(&mut self, ui: &mut Ui, app: &App, history: &History) -> usize {
        let timeline = history.time;
        let total = timeline.entries.len();
        if total == 0 && self.held.is_none() {
            return 0;
        }
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let inks = [p.ink(TEAL), p.ink(PURPLE), p.muted];
        let frame_out = egui::Frame::new()
            .fill(p.panel)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 7))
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
                ui.add_space(4.0_f32);
                end = timeline.end(self.held);
                let (rect, response) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 24.0_f32),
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
                paint.rect_filled(rect, 5, p.plinth);
                let bins = total.min((strip.width() / 5.0_f32).clamp(1.0_f32, 180.0_f32) as usize);
                let step = strip.width() / bins as f32;
                let bar_radius = if step > 3.5_f32 { 1.0_f32 } else { 0.0_f32 };

                // Compute real Exchange Density Histogram per bin (burst cadence + collaborative ratio, 0Hz idle)
                struct BinStats {
                    lo: usize,
                    hi: usize,
                    counts: [usize; 3],
                    score: f32,
                }
                let mut bin_stats = Vec::with_capacity(bins);
                let mut max_score = 0.0001_f32;
                for bin in 0..bins {
                    let lo = total * bin / bins;
                    let hi = (total * (bin + 1) / bins).max(lo + 1).min(total);
                    let mut counts = [0usize; 3];
                    for (ci, channel) in timeline.channels.iter().enumerate() {
                        counts[ci] = channel.partition_point(|i| *i < hi)
                            - channel.partition_point(|i| *i < lo);
                    }
                    let n_bin = (hi - lo).max(1) as f32;
                    let t_lo = app
                        .events
                        .get(timeline.entries[lo].event)
                        .and_then(|e| e["created"].as_i64())
                        .unwrap_or(0);
                    let t_hi = app
                        .events
                        .get(timeline.entries[hi - 1].event)
                        .and_then(|e| e["created"].as_i64())
                        .unwrap_or(t_lo);
                    let dt_secs = (t_hi - t_lo).max(1) as f32;
                    let rate_signal = (1.0_f32 + (n_bin / dt_secs) * 180.0_f32).ln();
                    let collab_share = (counts[0] + counts[1]) as f32 / n_bin;
                    let score = rate_signal * (0.45_f32 + 0.95_f32 * collab_share);
                    if score > max_score {
                        max_score = score;
                    }
                    bin_stats.push(BinStats {
                        lo,
                        hi,
                        counts,
                        score,
                    });
                }

                // Subtle horizon baseline inside scrubber rail
                paint.line_segment(
                    [
                        egui::pos2(strip.left(), strip.bottom()),
                        egui::pos2(strip.right(), strip.bottom()),
                    ],
                    Stroke::new(0.6_f32, p.border.gamma_multiply(0.70_f32)),
                );

                let mut crest_active: Vec<egui::Pos2> = Vec::with_capacity(bins);
                for (bin, bs) in bin_stats.iter().enumerate() {
                    let left = strip.left() + step * bin as f32;
                    let bw = (step - 1.0_f32).max(1.2_f32);
                    let density_frac = (0.20_f32 + 0.80_f32 * (bs.score / max_score).powf(0.75_f32))
                        .clamp(0.20_f32, 1.0_f32);
                    let total_h = strip.height() * density_frac;
                    let n_bin = (bs.hi - bs.lo).max(1) as f32;
                    let past = bs.lo < end;
                    let mut bottom = strip.bottom();
                    for (count, ink) in bs.counts.into_iter().zip(inks) {
                        if count == 0 {
                            continue;
                        }
                        let seg_h = total_h * (count as f32 / n_bin);
                        let top = (bottom - seg_h).max(strip.top());
                        let color = p
                            .plinth
                            .lerp_to_gamma(ink, if past { 0.86_f32 } else { 0.25_f32 });
                        paint.rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(left, top),
                                egui::pos2(left + bw, bottom),
                            ),
                            bar_radius,
                            color,
                        );
                        bottom = top;
                    }
                    if past {
                        crest_active.push(egui::pos2(
                            left + bw * 0.5_f32,
                            (strip.bottom() - total_h).max(strip.top()),
                        ));
                    }
                }
                if crest_active.len() >= 2 {
                    paint.add(egui::Shape::line(
                        crest_active,
                        Stroke::new(
                            1.0_f32,
                            p.ink(TEAL).gamma_multiply(if dark { 0.52_f32 } else { 0.44_f32 }),
                        ),
                    ));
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
                let hover_bin = response.hover_pos().map(|pos| {
                    let frac = ((pos.x - strip.left()) / strip.width().max(1.0_f32))
                        .clamp(0.0_f32, 0.9999_f32);
                    ((frac * bins as f32) as usize).min(bins.saturating_sub(1))
                });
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
                        if let Some(bi) = hover_bin.and_then(|idx| bin_stats.get(idx)) {
                            let burst_tag = if (bi.score / max_score) >= 0.72_f32 {
                                " · Peak collaboration burst"
                            } else {
                                ""
                            };
                            ui.label(
                                RichText::new(format!(
                                    "Window: {} addressed · {} shared · {} individual{burst_tag}",
                                    bi.counts[0], bi.counts[1], bi.counts[2]
                                ))
                                .size(10.5_f32)
                                .color(p.muted),
                            );
                        }
                        ui.small("Click or drag to inspect this point in history.");
                    });
                if !wide {
                    ui.add_space(5.0_f32);
                    ui.horizontal_wrapped(legend);
                }
                end
            });
        design::specimen_card_chrome(ui.painter(), frame_out.response.rect, 8.0_f32, None, p, dark);
        frame_out.inner
    }
}
