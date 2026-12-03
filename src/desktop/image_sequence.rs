use super::{design, native_preview::Cancellation, theme, Body};
use eframe::egui::{self, RichText, Stroke, Ui};
use image::AnimationDecoder;
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

static NEXT_SEQUENCE_ID: AtomicU64 = AtomicU64::new(1);

const SPEED_OPTIONS: &[(f32, &str)] = &[
    (0.25, "0.25×"),
    (0.5, "0.5×"),
    (1.0, "1×"),
    (2.0, "2×"),
];

pub(super) struct Sequence {
    id: u64,
    frames: Vec<(Arc<egui::ColorImage>, Duration)>,
    info: String,
}

pub(super) struct Player {
    index: usize,
    playing: bool,
    looping: bool,
    speed: f32,
    next: Option<Instant>,
    cached_for: u64,
    cache: Vec<Option<egui::TextureHandle>>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            index: 0,
            playing: true,
            looping: true,
            speed: 1.0,
            next: None,
            cached_for: 0,
            cache: Vec::new(),
        }
    }
}

pub(super) fn animated(
    bytes: &[u8],
    ext: &str,
    cancel: &Cancellation,
) -> Result<Option<Body>, String> {
    let read = Cursor::new(bytes);
    let frames = match ext {
        "gif" => image::codecs::gif::GifDecoder::new(read)
            .map_err(|e| e.to_string())?
            .into_frames(),
        "webp" => {
            let decoder =
                image::codecs::webp::WebPDecoder::new(read).map_err(|e| e.to_string())?;
            if !decoder.has_animation() {
                return Ok(None);
            }
            decoder.into_frames()
        }
        "png" => {
            let decoder = image::codecs::png::PngDecoder::new(read).map_err(|e| e.to_string())?;
            if !decoder.is_apng().map_err(|e| e.to_string())? {
                return Ok(None);
            }
            decoder.apng().map_err(|e| e.to_string())?.into_frames()
        }
        _ => return Ok(None),
    };
    let mut images = Vec::new();
    let mut memory = 0;
    let mut limited = false;
    for frame in frames {
        if cancel.is_cancelled() {
            return Err("Preview cancelled.".into());
        }
        let frame = frame.map_err(|e| e.to_string())?;
        let (ms, denom) = frame.delay().numer_denom_ms();
        let rgba = frame.into_buffer();
        memory += rgba.len();
        if !images.is_empty() && (memory > 96 * 1024 * 1024 || images.len() >= 1200) {
            limited = true;
            break;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        images.push((
            image,
            Duration::from_secs_f64(
                (f64::from(ms) / f64::from(denom.max(1)) / 1000.).clamp(0.016, 3600.),
            ),
        ));
    }
    let Some((first, _)) = images.first() else {
        return Err("This image contains no frames.".into());
    };
    let dimensions = format!("{} × {} px", first.size[0], first.size[1]);
    if limited || images.len() == 1 {
        let text = if limited {
            format!("{dimensions} · First frame (animation exceeds the frame cache)")
        } else {
            dimensions
        };
        return Ok(Some(Body::Image(images.swap_remove(0).0, text)));
    }
    let arc_frames = images
        .into_iter()
        .map(|(img, dur)| (Arc::new(img), dur))
        .collect();
    Ok(Some(Body::Animation(Sequence {
        id: NEXT_SEQUENCE_ID.fetch_add(1, Ordering::Relaxed),
        frames: arc_frames,
        info: dimensions,
    })))
}

impl Sequence {
    pub fn ui(
        &self,
        ui: &mut Ui,
        player: &mut Player,
        texture: &mut Option<egui::TextureHandle>,
        zoom: &mut f32,
        pan: &mut egui::Vec2,
        white: &mut bool,
    ) {
        let total = self.frames.len();
        if total == 0 {
            ui.weak("This animation contains no frames.");
            return;
        }

        // Synchronize lazy per-frame GPU texture cache with this sequence instance.
        if player.cached_for != self.id || player.cache.len() != total {
            player.cached_for = self.id;
            player.cache = vec![None; total];
            player.index = player.index.min(total - 1);
            player.next = None;
        } else if player.index >= total {
            player.index = total - 1;
        }

        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);

        // Keyboard shortcuts: Space (Play/Pause), Left/Right (step frame).
        if !ui.ctx().wants_keyboard_input() && !egui::Popup::is_any_open(ui.ctx()) {
            let toggle_play =
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
            let step_prev =
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft));
            let step_next =
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight));
            if toggle_play {
                if !player.playing && !player.looping && player.index + 1 >= total {
                    player.index = 0;
                }
                player.playing = !player.playing;
                player.next = None;
            } else if step_prev {
                player.index = if player.index == 0 {
                    if player.looping {
                        total - 1
                    } else {
                        0
                    }
                } else {
                    player.index - 1
                };
                player.playing = false;
                player.next = None;
            } else if step_next {
                player.index = if player.index + 1 >= total {
                    if player.looping {
                        0
                    } else {
                        total - 1
                    }
                } else {
                    player.index + 1
                };
                player.playing = false;
                player.next = None;
            }
        }

        // Advance playback timer using active speed multiplier and loop policy.
        let now = Instant::now();
        if player.playing {
            if player.next.is_some_and(|t| now >= t) {
                if player.index + 1 < total {
                    player.index += 1;
                } else if player.looping {
                    player.index = 0;
                } else {
                    player.playing = false;
                }
                player.next = None;
            }
            if player.playing {
                let speed = if player.speed.is_finite() && player.speed > 0.0_f32 {
                    f64::from(player.speed)
                } else {
                    1.0
                };
                let effective = Duration::from_secs_f64(
                    (self.frames[player.index].1.as_secs_f64() / speed).clamp(0.008, 3600.0),
                );
                let deadline = *player.next.get_or_insert(now + effective);
                ui.ctx()
                    .request_repaint_after(deadline.saturating_duration_since(now));
            }
        }

        // Unified Studio playback transport bar.
        let bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("⏮").size(theme::SMALL_TEXT)).small(),
                        )
                        .on_hover_text("First frame")
                        .clicked()
                    {
                        player.index = 0;
                        player.playing = false;
                        player.next = None;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("◀").size(theme::SMALL_TEXT)).small(),
                        )
                        .on_hover_text("Previous frame (←)")
                        .clicked()
                    {
                        player.index = if player.index == 0 {
                            if player.looping {
                                total - 1
                            } else {
                                0
                            }
                        } else {
                            player.index - 1
                        };
                        player.playing = false;
                        player.next = None;
                    }
                    let play_label = if player.playing { "Pause" } else { "Play" };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(play_label)
                                    .size(theme::SMALL_TEXT)
                                    .color(if player.playing { p.accent } else { p.text }),
                            )
                            .small()
                            .selected(player.playing),
                        )
                        .on_hover_text("Play or pause animation (Space)")
                        .clicked()
                    {
                        if !player.playing && !player.looping && player.index + 1 >= total {
                            player.index = 0;
                        }
                        player.playing = !player.playing;
                        player.next = None;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("▶").size(theme::SMALL_TEXT)).small(),
                        )
                        .on_hover_text("Next frame (→)")
                        .clicked()
                    {
                        player.index = if player.index + 1 >= total {
                            if player.looping {
                                0
                            } else {
                                total - 1
                            }
                        } else {
                            player.index + 1
                        };
                        player.playing = false;
                        player.next = None;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("⏭").size(theme::SMALL_TEXT)).small(),
                        )
                        .on_hover_text("Last frame")
                        .clicked()
                    {
                        player.index = total - 1;
                        player.playing = false;
                        player.next = None;
                    }

                    // Interactive frame scrubber slider.
                    let mut frame_num = player.index + 1;
                    let slider = ui.add(
                        egui::Slider::new(&mut frame_num, 1..=total)
                            .show_value(false)
                            .clamping(egui::SliderClamping::Always),
                    );
                    if slider.changed() {
                        player.index = frame_num.saturating_sub(1).min(total - 1);
                        player.playing = false;
                        player.next = None;
                    }

                    ui.separator();

                    // Speed selector pills: 0.25× | 0.5× | 1× | 2×.
                    for &(val, label) in SPEED_OPTIONS {
                        let active = (player.speed - val).abs() < 0.01_f32;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(label)
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(if active { p.accent } else { p.text }),
                                )
                                .small()
                                .selected(active),
                            )
                            .on_hover_text(format!("Playback speed {label}"))
                            .clicked()
                        {
                            player.speed = val;
                            player.next = None;
                        }
                    }

                    ui.separator();

                    // Loop toggle.
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Loop")
                                    .size(theme::SMALL_TEXT)
                                    .color(if player.looping { p.accent } else { p.text }),
                            )
                            .small()
                            .selected(player.looping),
                        )
                        .on_hover_text("Loop continuously at the end of the sequence")
                        .clicked()
                    {
                        player.looping = !player.looping;
                    }

                    // Telemetry pill: `Frame X / Y · N ms`.
                    let frame_ms = self.frames[player.index].1.as_millis().max(1);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(p.plinth)
                            .stroke(Stroke::new(0.75_f32, p.hairline))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "Frame {} / {} · {} ms",
                                            player.index + 1,
                                            total,
                                            frame_ms
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend)
                                    .selectable(false),
                                );
                            });
                    });
                });
            });
        design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
        ui.add_space(5.0_f32);

        // Lazily upload current frame texture once (zero ColorImage deep clone via Arc<ColorImage>).
        let slot = &mut player.cache[player.index];
        let handle = slot.get_or_insert_with(|| {
            ui.ctx().load_texture(
                format!("animated-preview-{}-{}", self.id, player.index),
                Arc::clone(&self.frames[player.index].0),
                egui::TextureOptions::LINEAR,
            )
        });
        *texture = Some(handle.clone());

        super::image_preview(
            ui,
            Some(handle),
            zoom,
            pan,
            white,
            &self.info,
            super::Orientation::Original,
        );
    }
}
