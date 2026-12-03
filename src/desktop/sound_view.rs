//! Time-aligned studio views of PCM audio (`Wave`) and Standard MIDI files (`Score`).
use super::{design, theme};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Read,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_SOUND_ID: AtomicU64 = AtomicU64::new(1);

const MAX_DISPLAY_CHANNELS: usize = 4;
const WAVE_BUCKETS: usize = 2400;

fn next_sound_id() -> u64 {
    NEXT_SOUND_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug)]
struct TimeViewportState {
    zoom: f32,
    pan: f32,
}

impl Default for TimeViewportState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: 0.0,
        }
    }
}

impl TimeViewportState {
    fn clamp(&mut self, max_zoom: f32) {
        if !self.zoom.is_finite() {
            self.zoom = 1.0;
        }
        self.zoom = self.zoom.clamp(1.0_f32, max_zoom);
        let max_pan = (1.0_f32 - 1.0_f32 / self.zoom).max(0.0_f32);
        if !self.pan.is_finite() {
            self.pan = 0.0;
        }
        self.pan = self.pan.clamp(0.0_f32, max_pan);
    }

    fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = 0.0;
    }

    fn zoom_around(&mut self, factor: f32, cursor_frac: f32, max_zoom: f32) {
        let prev = self.zoom;
        let next = (prev * factor).clamp(1.0_f32, max_zoom);
        let anchor_u = self.pan + cursor_frac.clamp(0.0_f32, 1.0_f32) / prev;
        self.zoom = next;
        self.pan = anchor_u - cursor_frac.clamp(0.0_f32, 1.0_f32) / next;
        self.clamp(max_zoom);
    }

    fn span(&self) -> (f32, f32) {
        let start = self.pan;
        let end = (self.pan + 1.0_f32 / self.zoom).min(1.0_f32);
        (start, end)
    }
}

// ---------------------------------------------------------------------------
// Wave (Multi-channel PCM WAV Audio)
// ---------------------------------------------------------------------------

pub(super) struct Wave {
    id: u64,
    channel_peaks: Vec<Vec<(f32, f32)>>,
    channel_peak_abs: Vec<f32>,
    duration: f64,
    total_frames: u64,
    channels: u16,
    rate: u32,
    bits_per_sample: u16,
    is_float: bool,
    peak_abs: f32,
    rms: f32,
}

impl Wave {
    pub fn read(
        reader: impl Read,
        cancel: &super::native_preview::Cancellation,
    ) -> Result<Self, String> {
        let mut wav = hound::WavReader::new(reader).map_err(|e| e.to_string())?;
        let spec = wav.spec();
        let channels = usize::from(spec.channels).max(1);
        let stored_channels = channels.min(MAX_DISPLAY_CHANNELS);
        let total_frames = u64::from(wav.duration());
        let buckets = WAVE_BUCKETS.min((total_frames as usize).max(1));

        let mut channel_peaks: Vec<Vec<(f32, f32)>> =
            vec![vec![(0.0_f32, 0.0_f32); buckets]; stored_channels];
        let mut channel_peak_abs: Vec<f32> = vec![0.0_f32; stored_channels];
        let mut global_peak = 0.0_f32;
        let mut sum_sq = 0.0_f64;
        let mut sample_count = 0u64;
        let mut observed_frames = 0u64;

        let mut record = |i: usize, raw_v: f32| -> Result<(), String> {
            if i % 16384 == 0 && cancel.is_cancelled() {
                return Err("Preview cancelled.".to_owned());
            }
            let v = if raw_v.is_finite() {
                raw_v.clamp(-1.0_f32, 1.0_f32)
            } else {
                0.0_f32
            };
            let abs = v.abs();
            if abs > global_peak {
                global_peak = abs;
            }
            sum_sq += f64::from(v) * f64::from(v);
            sample_count += 1;

            let frame_idx = (i / channels) as u64;
            let ch = i % channels;
            observed_frames = observed_frames.max(frame_idx + 1);
            if ch < stored_channels {
                if abs > channel_peak_abs[ch] {
                    channel_peak_abs[ch] = abs;
                }
                let denom = total_frames.max(1);
                let idx = ((frame_idx.saturating_mul(buckets as u64)) / denom) as usize;
                let slot = &mut channel_peaks[ch][idx.min(buckets - 1)];
                slot.0 = slot.0.min(v);
                slot.1 = slot.1.max(v);
            }
            Ok(())
        };

        let is_float = spec.sample_format == hound::SampleFormat::Float;
        if is_float {
            for (i, value) in wav.samples::<f32>().enumerate() {
                record(i, value.map_err(|e| e.to_string())?)?;
            }
        } else {
            let shift = spec.bits_per_sample.saturating_sub(1).min(31);
            let scale = (1_i64 << shift) as f32;
            for (i, value) in wav.samples::<i32>().enumerate() {
                record(i, value.map_err(|e| e.to_string())? as f32 / scale)?;
            }
        }

        let frames = if total_frames > 0 {
            total_frames
        } else {
            observed_frames
        };
        let duration = if spec.sample_rate > 0 {
            frames as f64 / f64::from(spec.sample_rate)
        } else {
            0.0
        };
        let rms = if sample_count > 0 {
            (sum_sq / sample_count as f64).sqrt() as f32
        } else {
            0.0_f32
        };

        Ok(Self {
            id: next_sound_id(),
            channel_peaks,
            channel_peak_abs,
            duration,
            total_frames: frames,
            channels: spec.channels,
            rate: spec.sample_rate,
            bits_per_sample: spec.bits_per_sample,
            is_float,
            peak_abs: global_peak,
            rms,
        })
    }

    fn channel_label(&self, idx: usize) -> String {
        match (self.channels, idx) {
            (1, 0) => "Mono".to_owned(),
            (2, 0) => "L".to_owned(),
            (2, 1) => "R".to_owned(),
            (_, i) => format!("Ch {}", i + 1),
        }
    }

    fn stats_summary(&self) -> String {
        let fmt = if self.is_float { "Float" } else { "PCM" };
        let ch_desc = match self.channels {
            1 => "1 channel (Mono)".to_owned(),
            2 => "2 channels (Stereo)".to_owned(),
            n => format!("{n} channels"),
        };
        let mut lines = vec![
            format!("Duration: {}", format_duration_long(self.duration)),
            format!("Sample rate: {} Hz", format_u64(u64::from(self.rate))),
            format!("Format: {}-bit {fmt}", self.bits_per_sample),
            format!("Channels: {ch_desc}"),
            format!("Frames: {}", format_u64(self.total_frames)),
            format!("Peak: {}", format_dbfs(self.peak_abs)),
            format!("RMS: {}", format_dbfs(self.rms)),
        ];
        if self.channel_peak_abs.len() > 1 {
            let per_ch: Vec<String> = self
                .channel_peak_abs
                .iter()
                .enumerate()
                .map(|(i, &pk)| format!("{}: {}", self.channel_label(i), format_dbfs(pk)))
                .collect();
            lines.push(format!("Channel peaks: {}", per_ch.join(", ")));
        }
        lines.join("\n")
    }

    pub fn ui(&self, ui: &mut Ui) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);
        let state_id = egui::Id::new(("sound-wave-view", self.id));
        let mut view: TimeViewportState = ui.data(|d| d.get_temp(state_id)).unwrap_or_default();
        view.clamp(64.0_f32);

        let fmt_pill = format!(
            "{}-bit {}",
            self.bits_per_sample,
            if self.is_float { "Float" } else { "PCM" }
        );
        let ch_pill = match self.channels {
            1 => "Mono".to_owned(),
            2 => "Stereo (2 ch)".to_owned(),
            n if usize::from(n) > MAX_DISPLAY_CHANNELS => {
                format!("{n} ch (first {MAX_DISPLAY_CHANNELS} shown)")
            }
            n => format!("{n} ch"),
        };

        // Studio WAV Toolbar
        let bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    sound_pill(ui, &format!("{} Hz", format_u64(u64::from(self.rate))), p.accent, p);
                    sound_pill(ui, &fmt_pill, p.muted, p);
                    sound_pill(ui, &ch_pill, p.muted, p);
                    sound_pill(ui, &format_duration_long(self.duration), p.text, p);
                    sound_pill(ui, &format!("Peak {}", format_dbfs(self.peak_abs)), p.muted, p);

                    ui.separator();

                    let is_fit = (view.zoom - 1.0_f32).abs() < 0.01_f32;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Fit")
                                    .size(theme::SMALL_TEXT)
                                    .color(if is_fit { p.accent } else { p.text }),
                            )
                            .small()
                            .selected(is_fit),
                        )
                        .on_hover_text("Reset timeline zoom to full duration")
                        .clicked()
                    {
                        view.reset();
                    }
                    if ui.small_button("−").on_hover_text("Zoom out time axis").clicked() {
                        view.zoom_around(1.0_f32 / 1.4_f32, 0.5_f32, 64.0_f32);
                    }
                    if ui.small_button("+").on_hover_text("Zoom in time axis").clicked() {
                        view.zoom_around(1.4_f32, 0.5_f32, 64.0_f32);
                    }
                    sound_pill(ui, &format!("{:.1}×", view.zoom), p.muted, p);

                    design::action_at_right(ui, |ui| {
                        if ui
                            .small_button("Copy stats")
                            .on_hover_text("Copy sample rate, bit depth, channels, duration, peak, and RMS dBFS")
                            .clicked()
                        {
                            ui.ctx().copy_text(self.stats_summary());
                        }
                    });
                });
            });
        design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);
        ui.add_space(6.0_f32);

        if self.total_frames == 0 || self.channel_peaks.is_empty() {
            ui.weak("Empty audio stream (0 sample frames).");
            ui.data_mut(|d| d.insert_temp(state_id, view));
            return;
        }

        let num_lanes = self.channel_peaks.len();
        let ruler_h = 24.0_f32;
        let ideal_h = ruler_h + (num_lanes as f32) * 108.0_f32;
        let canvas_h = (ui.available_height() - 12.0_f32)
            .clamp(120.0_f32, ideal_h.max(220.0_f32).min(520.0_f32));
        let (canvas, mut response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(120.0_f32), canvas_h),
            Sense::click_and_drag(),
        );
        if response.dragged() {
            response = response.on_hover_cursor(CursorIcon::Grabbing);
        } else if response.hovered() {
            response = response.on_hover_cursor(CursorIcon::Crosshair);
        }

        let gutter_w = 42.0_f32;
        let plot = Rect::from_min_max(
            egui::pos2(canvas.left() + gutter_w, canvas.top() + ruler_h),
            egui::pos2(canvas.right() - 8.0_f32, canvas.bottom() - 8.0_f32),
        );

        // Pointer-anchored wheel zoom & horizontal drag pan
        if response.hovered() && plot.width() > 4.0_f32 {
            let (zoom_delta, scroll_y) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
            let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
                zoom_delta
            } else if scroll_y.abs() > 0.01_f32 {
                (scroll_y * 0.004_f32).exp()
            } else {
                1.0_f32
            };
            if (factor - 1.0_f32).abs() > 1e-4_f32 {
                let cursor_frac = response
                    .hover_pos()
                    .map(|pos| ((pos.x - plot.left()) / plot.width()).clamp(0.0_f32, 1.0_f32))
                    .unwrap_or(0.5_f32);
                view.zoom_around(factor, cursor_frac, 64.0_f32);
            }
        }
        if response.dragged() && plot.width() > 4.0_f32 {
            let dx = ui.input(|i| i.pointer.delta().x);
            view.pan -= dx / (plot.width() * view.zoom);
            view.clamp(64.0_f32);
        }
        if response.double_clicked() {
            view.reset();
        }
        ui.data_mut(|d| d.insert_temp(state_id, view));

        let (u0, u1) = view.span();
        let t0 = f64::from(u0) * self.duration;
        let t1 = f64::from(u1) * self.duration;
        let visible_dur = (t1 - t0).max(1e-6);

        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(canvas, 7, p.plinth);

        // Top time ruler strip background
        let ruler_rect = Rect::from_min_max(
            egui::pos2(canvas.left(), canvas.top()),
            egui::pos2(canvas.right(), canvas.top() + ruler_h),
        );
        painter.rect_filled(
            ruler_rect,
            CornerRadius {
                nw: 7,
                ne: 7,
                sw: 0,
                se: 0,
            },
            p.header.gamma_multiply(0.85_f32),
        );
        painter.hline(
            canvas.x_range(),
            ruler_rect.bottom(),
            Stroke::new(0.85_f32, p.border),
        );

        // Dynamic time ruler ticks & vertical gridlines
        let tick_step = choose_nice_time_step(visible_dur, plot.width());
        if tick_step > 0.0 {
            let first_tick = (t0 / tick_step).ceil() * tick_step;
            let mut t = first_tick;
            let mut guard = 0usize;
            while t <= t1 + tick_step * 0.001 && guard < 120 {
                guard += 1;
                let frac = ((t - t0) / visible_dur) as f32;
                let x = plot.left() + frac * plot.width();
                if x >= plot.left() - 1.0_f32 && x <= plot.right() + 1.0_f32 {
                    painter.vline(
                        x,
                        plot.top()..=plot.bottom(),
                        Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32)),
                    );
                    painter.line_segment(
                        [
                            egui::pos2(x, ruler_rect.bottom() - 5.0_f32),
                            egui::pos2(x, ruler_rect.bottom()),
                        ],
                        Stroke::new(1.0_f32, p.muted),
                    );
                    painter.text(
                        egui::pos2(x + 3.0_f32, ruler_rect.center().y),
                        Align2::LEFT_CENTER,
                        format_ruler_time(t, tick_step),
                        FontId::monospace(10.0_f32),
                        p.muted,
                    );
                }
                t += tick_step;
            }
        }

        // Stacked channel waveforms
        let channel_hues = [
            p.accent,
            if dark {
                Color32::from_rgb(112, 184, 176)
            } else {
                Color32::from_rgb(44, 126, 118)
            },
            if dark {
                Color32::from_rgb(138, 166, 224)
            } else {
                theme::BLUE
            },
            if dark {
                p.amber
            } else {
                Color32::from_rgb(156, 102, 34)
            },
        ];

        let lane_h = (plot.height() / num_lanes as f32).max(18.0_f32);
        let cols = (plot.width().ceil() as usize).clamp(1, 2000);

        for (ch, peaks) in self.channel_peaks.iter().enumerate() {
            let lane_top = plot.top() + ch as f32 * lane_h;
            let lane = Rect::from_min_max(
                egui::pos2(plot.left(), lane_top),
                egui::pos2(plot.right(), (lane_top + lane_h).min(plot.bottom())),
            );
            let center_y = lane.center().y;
            let half_h = (lane.height() * 0.44_f32).max(4.0_f32);

            if ch > 0 {
                painter.hline(
                    canvas.left()..=canvas.right(),
                    lane.top(),
                    Stroke::new(0.85_f32, p.border),
                );
            }

            // Channel gutter badge
            let badge_rect = Rect::from_center_size(
                egui::pos2(canvas.left() + gutter_w * 0.5_f32, center_y),
                egui::vec2(32.0_f32, 18.0_f32),
            );
            let hue = channel_hues[ch % channel_hues.len()];
            let badge_bg = p
                .panel
                .lerp_to_gamma(hue, if dark { 0.22_f32 } else { 0.14_f32 });
            painter.rect_filled(badge_rect, 4, badge_bg);
            painter.rect_stroke(
                badge_rect,
                4,
                Stroke::new(0.75_f32, hue.gamma_multiply(0.55_f32)),
                StrokeKind::Inside,
            );
            painter.text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                self.channel_label(ch),
                FontId::monospace(10.0_f32),
                p.ink_on(hue, badge_bg),
            );

            // ±0.5 reference hairlines & 0 centerline
            let guide_stroke = Stroke::new(0.6_f32, p.hairline.gamma_multiply(0.55_f32));
            painter.hline(lane.x_range(), center_y - half_h * 0.5_f32, guide_stroke);
            painter.hline(lane.x_range(), center_y + half_h * 0.5_f32, guide_stroke);
            painter.hline(
                lane.x_range(),
                center_y,
                Stroke::new(0.85_f32, p.border.gamma_multiply(0.85_f32)),
            );

            let n_buckets = peaks.len();
            if n_buckets == 0 {
                continue;
            }
            let wave_col = p.ink_on(hue, p.plinth);
            let col_w = (lane.width() / cols as f32).max(1.0_f32);
            let stroke = Stroke::new(col_w.max(1.0_f32), wave_col);

            for c in 0..cols {
                let f0 = u0 + (u1 - u0) * (c as f32 / cols as f32);
                let f1 = u0 + (u1 - u0) * ((c + 1) as f32 / cols as f32);
                let b0 = ((f0 * n_buckets as f32).floor() as usize).min(n_buckets - 1);
                let b1 = ((f1 * n_buckets as f32).ceil() as usize).clamp(b0 + 1, n_buckets);
                let mut lo = 0.0_f32;
                let mut hi = 0.0_f32;
                for &(p_lo, p_hi) in &peaks[b0..b1] {
                    lo = lo.min(p_lo);
                    hi = hi.max(p_hi);
                }
                let x = lane.left() + (c as f32 + 0.5_f32) * (lane.width() / cols as f32);
                let y_hi = center_y - hi * half_h;
                let y_lo = center_y - lo * half_h;
                let (y0, y1) = if (y_lo - y_hi).abs() < 1.0_f32 {
                    (center_y - 0.5_f32, center_y + 0.5_f32)
                } else {
                    (y_hi, y_lo)
                };
                painter.line_segment([egui::pos2(x, y0), egui::pos2(x, y1)], stroke);
            }
        }

        // Left gutter separator
        painter.vline(
            plot.left(),
            plot.top()..=canvas.bottom(),
            Stroke::new(0.85_f32, p.border),
        );

        // Hover crosshair + HUD (`time · sample · dBFS`)
        if let Some(pos) = response.hover_pos() {
            if plot.contains(pos) && plot.width() > 1.0_f32 {
                let frac = ((pos.x - plot.left()) / plot.width()).clamp(0.0_f32, 1.0_f32);
                let u = (u0 + (u1 - u0) * frac).clamp(0.0_f32, 1.0_f32);
                let hover_t = f64::from(u) * self.duration;
                let sample_idx = ((f64::from(u) * self.total_frames as f64).round() as u64)
                    .min(self.total_frames.saturating_sub(1));
                let hovered_ch = (((pos.y - plot.top()) / lane_h).floor() as usize)
                    .min(num_lanes.saturating_sub(1));
                let peaks = &self.channel_peaks[hovered_ch];
                let bucket_idx =
                    ((u * peaks.len() as f32).floor() as usize).min(peaks.len().saturating_sub(1));
                let (lo, hi) = peaks[bucket_idx];
                let dom_sample = if hi.abs() >= lo.abs() { hi } else { lo };
                let amp = dom_sample.abs();

                painter.vline(
                    pos.x,
                    plot.top()..=plot.bottom(),
                    Stroke::new(1.0_f32, p.accent.gamma_multiply(0.9_f32)),
                );

                let hud_text = format!(
                    "{} · {} · #{} · {:+.3} ({})",
                    self.channel_label(hovered_ch),
                    format_hover_time(hover_t),
                    format_u64(sample_idx),
                    dom_sample,
                    format_dbfs(amp),
                );
                let on_right_half = frac > 0.55_f32;
                let (anchor, align) = if on_right_half {
                    (
                        egui::pos2(plot.left() + 8.0_f32, plot.top() + 8.0_f32),
                        Align2::LEFT_TOP,
                    )
                } else {
                    (
                        egui::pos2(plot.right() - 8.0_f32, plot.top() + 8.0_f32),
                        Align2::RIGHT_TOP,
                    )
                };
                paint_overlay_hud(&painter, anchor, align, &hud_text, p, dark);
            }
        }

        // Bordered plinth chrome
        painter.rect_stroke(canvas, 7, Stroke::new(1.0_f32, p.border), StrokeKind::Inside);
        design::specimen_card_chrome(&painter, canvas, 7.0_f32, None, p, dark);
    }
}

// ---------------------------------------------------------------------------
// Score (Standard MIDI Piano Roll)
// ---------------------------------------------------------------------------

struct Note {
    start: u64,
    end: u64,
    pitch: u8,
    velocity: u8,
    track: usize,
}

#[derive(Clone, Debug, Default)]
struct ScoreViewState {
    vp: TimeViewportState,
    solo: Option<usize>,
    muted: Vec<bool>,
}

pub(super) struct Score {
    id: u64,
    notes: Vec<Note>,
    tracks: Vec<String>,
    track_note_counts: Vec<usize>,
    duration: u64,
    unit: String,
    ticks_per_beat: Option<u16>,
    initial_bpm: f64,
    tempo_changes: usize,
    time_sig: (u8, u8),
}

impl Score {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        use midly::{MetaMessage, MidiMessage, Smf, TrackEventKind};
        let midi = Smf::parse(bytes).map_err(|e| e.to_string())?;
        let ticks_per_beat = match midi.header.timing {
            midly::Timing::Metrical(t) => Some(t.as_int().max(1)),
            midly::Timing::Timecode(_, _) => None,
        };
        let unit = match midi.header.timing {
            midly::Timing::Metrical(t) => {
                let ticks = t.as_int();
                format!(
                    "{ticks} {} / quarter",
                    if ticks == 1 { "tick" } else { "ticks" }
                )
            }
            midly::Timing::Timecode(fps, sub) => {
                format!(
                    "{} fps · {sub} {} / frame",
                    fps.as_f32(),
                    if sub == 1 { "tick" } else { "ticks" }
                )
            }
        };

        let mut score = Self {
            id: next_sound_id(),
            notes: Vec::new(),
            tracks: Vec::new(),
            track_note_counts: Vec::new(),
            duration: 0,
            unit,
            ticks_per_beat,
            initial_bpm: 120.0,
            tempo_changes: 0,
            time_sig: (4, 4),
        };
        let mut saw_tempo = false;
        let mut saw_time_sig = false;

        for (track_index, track) in midi.tracks.iter().enumerate() {
            let mut name = format!("Track {}", track_index + 1);
            let mut starts: BTreeMap<(u8, u8), VecDeque<(u64, u8)>> = BTreeMap::new();
            let mut tick = 0u64;
            let mut track_notes = 0usize;

            for event in track {
                tick += u64::from(event.delta.as_int());
                match event.kind {
                    TrackEventKind::Meta(MetaMessage::TrackName(value)) if !value.is_empty() => {
                        let decoded = String::from_utf8_lossy(value).trim().to_owned();
                        if !decoded.is_empty() {
                            name = decoded;
                        }
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(us_per_beat)) => {
                        let us = us_per_beat.as_int().max(1);
                        if !saw_tempo {
                            score.initial_bpm = 60_000_000.0 / f64::from(us);
                            saw_tempo = true;
                        }
                        score.tempo_changes += 1;
                    }
                    TrackEventKind::Meta(MetaMessage::TimeSignature(num, den_pow, _, _)) => {
                        if !saw_time_sig {
                            let den = 1u8.checked_shl(u32::from(den_pow)).unwrap_or(4).max(1);
                            score.time_sig = (num.max(1), den);
                            saw_time_sig = true;
                        }
                    }
                    TrackEventKind::Midi { channel, message } => match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                            starts
                                .entry((channel.as_int(), key.as_int()))
                                .or_default()
                                .push_back((tick, vel.as_int()));
                        }
                        MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. } => {
                            if let Some((start, velocity)) = starts
                                .get_mut(&(channel.as_int(), key.as_int()))
                                .and_then(VecDeque::pop_front)
                            {
                                score.notes.push(Note {
                                    start,
                                    end: tick.max(start + 1),
                                    pitch: key.as_int(),
                                    velocity,
                                    track: track_index,
                                });
                                track_notes += 1;
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            for ((_, pitch), held) in starts {
                for (start, velocity) in held {
                    score.notes.push(Note {
                        start,
                        end: tick.max(start + 1),
                        pitch,
                        velocity,
                        track: track_index,
                    });
                    track_notes += 1;
                }
            }
            score.tracks.push(name);
            score.track_note_counts.push(track_notes);
            score.duration = score.duration.max(tick);
        }
        Ok(score)
    }

    pub fn ui(&self, ui: &mut Ui) {
        let dark = ui.visuals().dark_mode;
        let p = theme::palette(ui);
        let state_id = egui::Id::new(("sound-score-view", self.id));
        let mut state: ScoreViewState = ui.data(|d| d.get_temp(state_id)).unwrap_or_default();
        if state.muted.len() != self.tracks.len() {
            state.muted = vec![false; self.tracks.len()];
            state.solo = None;
        }
        state.vp.clamp(32.0_f32);

        let track_hues = [
            Color32::from_rgb(206, 114, 78),
            Color32::from_rgb(66, 152, 142),
            Color32::from_rgb(142, 114, 188),
            Color32::from_rgb(78, 128, 186),
            Color32::from_rgb(194, 148, 66),
            Color32::from_rgb(104, 166, 116),
            Color32::from_rgb(186, 98, 134),
            Color32::from_rgb(112, 158, 178),
        ];

        let tempo_pill = if self.tempo_changes > 1 {
            format!(
                "{:.1} BPM ({}×) · {}/{}",
                self.initial_bpm, self.tempo_changes, self.time_sig.0, self.time_sig.1
            )
        } else {
            format!(
                "{:.1} BPM · {}/{}",
                self.initial_bpm, self.time_sig.0, self.time_sig.1
            )
        };
        let approx_secs = self.ticks_per_beat.map(|tpb| {
            let beats = self.duration as f64 / f64::from(tpb.max(1));
            beats * (60.0 / self.initial_bpm.max(1.0))
        });

        // Studio MIDI Toolbar
        let bar = egui::Frame::new()
            .fill(p.header)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().max(1.0_f32));
                ui.horizontal_wrapped(|ui| {
                    sound_pill(
                        ui,
                        &format!(
                            "{} {}",
                            format_u64(self.notes.len() as u64),
                            if self.notes.len() == 1 { "note" } else { "notes" }
                        ),
                        p.accent,
                        p,
                    );
                    sound_pill(
                        ui,
                        &format!(
                            "{} {}",
                            self.tracks.len(),
                            if self.tracks.len() == 1 {
                                "track"
                            } else {
                                "tracks"
                            }
                        ),
                        p.muted,
                        p,
                    );
                    sound_pill(ui, &tempo_pill, p.text, p);
                    if let Some(secs) = approx_secs {
                        sound_pill(ui, &format_duration_long(secs), p.muted, p);
                    }
                    sound_pill(ui, &self.unit, p.muted, p);

                    ui.separator();

                    let is_fit = (state.vp.zoom - 1.0_f32).abs() < 0.01_f32;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Fit")
                                    .size(theme::SMALL_TEXT)
                                    .color(if is_fit { p.accent } else { p.text }),
                            )
                            .small()
                            .selected(is_fit),
                        )
                        .on_hover_text("Fit entire MIDI sequence inside piano roll")
                        .clicked()
                    {
                        state.vp.reset();
                    }
                    if ui.small_button("−").on_hover_text("Zoom out beats").clicked() {
                        state.vp.zoom_around(1.0_f32 / 1.35_f32, 0.5_f32, 32.0_f32);
                    }
                    if ui.small_button("+").on_hover_text("Zoom in beats").clicked() {
                        state.vp.zoom_around(1.35_f32, 0.5_f32, 32.0_f32);
                    }
                    sound_pill(ui, &format!("{:.1}×", state.vp.zoom), p.muted, p);
                });
            });
        design::specimen_card_chrome(ui.painter(), bar.response.rect, 6.0_f32, None, p, dark);

        if self.notes.is_empty() {
            ui.add_space(6.0_f32);
            ui.weak("No note events in this sequence.");
            ui.data_mut(|d| d.insert_temp(state_id, state));
            return;
        }

        // Track visibility helper
        let is_track_visible = |track_idx: usize, st: &ScoreViewState| -> bool {
            if let Some(solo_idx) = st.solo {
                track_idx == solo_idx
            } else {
                !st.muted.get(track_idx).copied().unwrap_or(false)
            }
        };

        // Compute pitch bounds across all notes (stable even while soloing/muting tracks)
        let low = self
            .notes
            .iter()
            .map(|n| n.pitch)
            .min()
            .unwrap_or(48)
            .saturating_sub(2);
        let high = self
            .notes
            .iter()
            .map(|n| n.pitch)
            .max()
            .unwrap_or(72)
            .saturating_add(2)
            .min(127);
        let rows = (u16::from(high) - u16::from(low) + 1).max(1);

        ui.add_space(6.0_f32);

        let canvas_h = (ui.available_height() - 62.0_f32).clamp(160.0_f32, 460.0_f32);
        let (canvas, mut response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(160.0_f32), canvas_h),
            Sense::click_and_drag(),
        );
        if response.dragged() {
            response = response.on_hover_cursor(CursorIcon::Grabbing);
        }

        let key_ruler_w = 48.0_f32;
        let top_ruler_h = 24.0_f32;
        let plot = Rect::from_min_max(
            egui::pos2(canvas.left() + key_ruler_w, canvas.top() + top_ruler_h),
            egui::pos2(canvas.right() - 6.0_f32, canvas.bottom() - 6.0_f32),
        );

        // Pointer-anchored horizontal zoom & drag pan
        if response.hovered() && plot.width() > 4.0_f32 {
            let (zoom_delta, scroll_y) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
            let factor = if (zoom_delta - 1.0_f32).abs() > 1e-4_f32 {
                zoom_delta
            } else if scroll_y.abs() > 0.01_f32 {
                (scroll_y * 0.004_f32).exp()
            } else {
                1.0_f32
            };
            if (factor - 1.0_f32).abs() > 1e-4_f32 {
                let cursor_frac = response
                    .hover_pos()
                    .map(|pos| ((pos.x - plot.left()) / plot.width()).clamp(0.0_f32, 1.0_f32))
                    .unwrap_or(0.5_f32);
                state.vp.zoom_around(factor, cursor_frac, 32.0_f32);
            }
        }
        if response.dragged() && plot.width() > 4.0_f32 {
            let dx = ui.input(|i| i.pointer.delta().x);
            state.vp.pan -= dx / (plot.width() * state.vp.zoom);
            state.vp.clamp(32.0_f32);
        }
        if response.double_clicked() {
            state.vp.reset();
        }

        let (u0, u1) = state.vp.span();
        let dur_f = self.duration.max(1) as f64;
        let tick_start = f64::from(u0) * dur_f;
        let tick_end = f64::from(u1) * dur_f;
        let visible_ticks = (tick_end - tick_start).max(1.0);

        let painter = ui.painter().with_clip_rect(canvas);
        painter.rect_filled(canvas, 7, p.plinth);

        // Top Beat / Tempo Ruler strip
        let ruler_rect = Rect::from_min_max(
            egui::pos2(canvas.left(), canvas.top()),
            egui::pos2(canvas.right(), canvas.top() + top_ruler_h),
        );
        painter.rect_filled(
            ruler_rect,
            CornerRadius {
                nw: 7,
                ne: 7,
                sw: 0,
                se: 0,
            },
            p.header.gamma_multiply(0.88_f32),
        );
        painter.text(
            egui::pos2(canvas.left() + key_ruler_w * 0.5_f32, ruler_rect.center().y),
            Align2::CENTER_CENTER,
            "KEY",
            FontId::monospace(9.5_f32),
            p.muted,
        );

        let row_h = plot.height() / f32::from(rows);
        let y_for_pitch = |pitch: u8| plot.top() + f32::from(high - pitch) * row_h;

        // Vertical Piano-Key Left Ruler + pitch row stripes
        let white_key_fill = if dark {
            Color32::from_rgb(218, 214, 204)
        } else {
            Color32::from_rgb(252, 250, 245)
        };
        let black_key_fill = if dark {
            Color32::from_rgb(30, 32, 36)
        } else {
            Color32::from_rgb(44, 46, 50)
        };
        let black_row_bg = if dark {
            Color32::from_rgba_unmultiplied(0, 0, 0, 42)
        } else {
            Color32::from_rgba_unmultiplied(90, 86, 78, 22)
        };

        for pitch in low..=high {
            let py = y_for_pitch(pitch);
            let is_black = matches!(pitch % 12, 1 | 3 | 6 | 8 | 10);
            let row_rect = Rect::from_min_size(
                egui::pos2(plot.left(), py),
                egui::vec2(plot.width(), row_h),
            );
            if is_black {
                painter.rect_filled(row_rect, 0, black_row_bg);
            }
            if pitch % 12 == 0 {
                // Octave divider line at bottom of C row (between B and C)
                painter.hline(
                    plot.x_range(),
                    py + row_h,
                    Stroke::new(0.85_f32, p.border.gamma_multiply(0.85_f32)),
                );
            }

            // Piano key in left gutter
            let full_key = Rect::from_min_size(
                egui::pos2(canvas.left() + 1.0_f32, py),
                egui::vec2(key_ruler_w - 2.0_f32, row_h),
            );
            painter.rect_filled(full_key, 0, white_key_fill);
            if is_black {
                let black_key = Rect::from_min_size(
                    egui::pos2(canvas.left() + 1.0_f32, py + 0.3_f32),
                    egui::vec2((key_ruler_w - 2.0_f32) * 0.62_f32, (row_h - 0.6_f32).max(1.0_f32)),
                );
                painter.rect_filled(black_key, 1, black_key_fill);
            }
            painter.hline(
                full_key.x_range(),
                py + row_h,
                Stroke::new(0.5_f32, Color32::from_rgba_unmultiplied(120, 118, 112, 90)),
            );
            if pitch % 12 == 0 {
                let c_label = format!("C{}", i16::from(pitch) / 12 - 1);
                let c_fg = p.ink_on(Color32::from_rgb(38, 38, 34), white_key_fill);
                painter.text(
                    egui::pos2(full_key.right() - 3.0_f32, py + row_h * 0.5_f32),
                    Align2::RIGHT_CENTER,
                    c_label,
                    FontId::monospace(row_h.clamp(8.0_f32, 10.5_f32)),
                    c_fg,
                );
            }
        }

        // Beat / Bar Ruler Gridlines
        let x_for_tick = |tick: f64| -> f32 {
            plot.left() + ((tick - tick_start) / visible_ticks) as f32 * plot.width()
        };

        if let Some(tpb) = self.ticks_per_beat {
            let beat_ticks = f64::from(tpb.max(1));
            let beats_per_bar = f64::from(self.time_sig.0.max(1));
            let bar_ticks = beat_ticks * beats_per_bar;
            let visible_beats = visible_ticks / beat_ticks;
            let px_per_beat = plot.width() as f64 / visible_beats.max(0.01);

            let (major_step, minor_step) = if px_per_beat >= 46.0 {
                (bar_ticks, Some(beat_ticks))
            } else if px_per_beat * beats_per_bar >= 54.0 {
                (bar_ticks, None)
            } else {
                let mult = ((64.0 / (px_per_beat * beats_per_bar).max(0.1)).ceil() as u64)
                    .next_power_of_two()
                    .max(2);
                (bar_ticks * mult as f64, None)
            };

            if let Some(mstep) = minor_step {
                let mut t = (tick_start / mstep).ceil() * mstep;
                let mut guard = 0usize;
                while t <= tick_end + 0.5 && guard < 260 {
                    guard += 1;
                    let x = x_for_tick(t);
                    if x >= plot.left() && x <= plot.right() {
                        painter.vline(
                            x,
                            plot.top()..=plot.bottom(),
                            Stroke::new(0.55_f32, p.hairline.gamma_multiply(0.55_f32)),
                        );
                    }
                    t += mstep;
                }
            }

            let mut t = (tick_start / major_step).ceil() * major_step;
            let mut guard = 0usize;
            while t <= tick_end + 0.5 && guard < 160 {
                guard += 1;
                let x = x_for_tick(t);
                if x >= plot.left() - 1.0_f32 && x <= plot.right() + 1.0_f32 {
                    painter.vline(
                        x,
                        plot.top()..=plot.bottom(),
                        Stroke::new(0.9_f32, p.border.gamma_multiply(0.85_f32)),
                    );
                    let bar_num = (t / bar_ticks).round() as u64 + 1;
                    painter.text(
                        egui::pos2(x + 3.0_f32, ruler_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("Bar {bar_num}"),
                        FontId::monospace(10.0_f32),
                        p.muted,
                    );
                }
                t += major_step;
            }
        } else {
            // Fallback ruler for SMPTE timecode MIDI
            for i in 0..=8 {
                let frac = i as f64 / 8.0;
                let t = tick_start + visible_ticks * frac;
                let x = plot.left() + frac as f32 * plot.width();
                painter.vline(
                    x,
                    plot.top()..=plot.bottom(),
                    Stroke::new(0.75_f32, p.hairline.gamma_multiply(0.75_f32)),
                );
                if i < 8 {
                    painter.text(
                        egui::pos2(x + 3.0_f32, ruler_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("{}t", t.round() as u64),
                        FontId::monospace(10.0_f32),
                        p.muted,
                    );
                }
            }
        }

        // Ruler borders
        painter.hline(
            canvas.x_range(),
            ruler_rect.bottom(),
            Stroke::new(0.85_f32, p.border),
        );
        painter.vline(
            plot.left(),
            canvas.top()..=canvas.bottom(),
            Stroke::new(1.0_f32, p.border),
        );

        // Paint visible notes with velocity opacity shading
        let plot_painter = ui.painter().with_clip_rect(plot);
        let pointer = response.hover_pos();
        let mut hovered_note: Option<(&Note, Rect)> = None;

        for n in &self.notes {
            if !is_track_visible(n.track, &state) {
                continue;
            }
            if (n.end as f64) < tick_start || (n.start as f64) > tick_end {
                continue;
            }
            let x0 = x_for_tick(n.start as f64);
            let x1 = x_for_tick(n.end as f64).max(x0 + 2.5_f32);
            let py = y_for_pitch(n.pitch);
            let note_rect = Rect::from_min_max(
                egui::pos2(x0, py + 0.6_f32),
                egui::pos2(x1, py + (row_h - 0.6_f32).max(1.5_f32)),
            );

            let base_hue = track_hues[n.track % track_hues.len()];
            let vel_norm = (f32::from(n.velocity) / 127.0_f32).clamp(0.05_f32, 1.0_f32);
            let alpha = 0.38_f32 + 0.62_f32 * vel_norm;
            let note_fill = p
                .ink_on(base_hue, p.plinth)
                .lerp_to_gamma(base_hue, if dark { 0.45_f32 } else { 0.35_f32 })
                .gamma_multiply(alpha);

            plot_painter.rect_filled(note_rect, 2, note_fill);
            if note_rect.width() >= 4.0_f32 && note_rect.height() >= 3.0_f32 {
                plot_painter.rect_stroke(
                    note_rect,
                    2,
                    Stroke::new(0.65_f32, base_hue.gamma_multiply(0.95_f32)),
                    StrokeKind::Inside,
                );
            }

            if pointer.is_some_and(|pos| plot.contains(pos) && note_rect.contains(pos)) {
                hovered_note = Some((n, note_rect));
            }
        }

        // Highlight hovered note & paint crisp note telemetry HUD
        if let Some((n, rect)) = hovered_note {
            plot_painter.rect_stroke(
                rect.expand(0.5_f32),
                2,
                Stroke::new(1.5_f32, if dark { Color32::WHITE } else { p.text }),
                StrokeKind::Outside,
            );
            let note_name = midi_note_name(n.pitch);
            let hud = format!(
                "{note_name} ({}) · vel {} · {}",
                n.pitch, n.velocity, self.tracks[n.track]
            );
            paint_overlay_hud(
                &painter,
                egui::pos2(plot.right() - 8.0_f32, plot.top() + 8.0_f32),
                Align2::RIGHT_TOP,
                &hud,
                p,
                dark,
            );
        }

        // Bordered plinth frame
        painter.rect_stroke(canvas, 7, Stroke::new(1.0_f32, p.border), StrokeKind::Inside);
        design::specimen_card_chrome(&painter, canvas, 7.0_f32, None, p, dark);

        // Musical note name tooltip on hover
        if let Some((n, _)) = hovered_note {
            let note_name = midi_note_name(n.pitch);
            let dur_info = if let Some(tpb) = self.ticks_per_beat {
                let beats = (n.end.saturating_sub(n.start)) as f64 / f64::from(tpb.max(1));
                format!(" · {beats:.2} beats")
            } else {
                String::new()
            };
            response.on_hover_text(format!(
                "{note_name} ({}) · vel {}\n{} · ticks {}–{}{dur_info}",
                n.pitch, n.velocity, self.tracks[n.track], n.start, n.end
            ));
        }

        // Clickable Track Solo / Mute Filter Chips
        ui.add_space(6.0_f32);
        let any_filtered = state.solo.is_some() || state.muted.iter().any(|&m| m);
        ui.horizontal_wrapped(|ui| {
            if any_filtered {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Show all")
                                .size(theme::SMALL_TEXT)
                                .color(p.accent),
                        )
                        .small(),
                    )
                    .on_hover_text("Clear all track mute and solo filters")
                    .clicked()
                {
                    state.solo = None;
                    for m in &mut state.muted {
                        *m = false;
                    }
                }
            }
            for (index, track) in self.tracks.iter().enumerate() {
                let note_count = self.track_note_counts.get(index).copied().unwrap_or(0);
                if note_count == 0 && self.tracks.len() > 6 {
                    continue;
                }
                let hue = track_hues[index % track_hues.len()];
                let visible = is_track_visible(index, &state);
                let is_solo = state.solo == Some(index);

                let chip_bg = if is_solo {
                    p.panel
                        .lerp_to_gamma(hue, if dark { 0.30_f32 } else { 0.20_f32 })
                } else if visible {
                    p.panel
                        .lerp_to_gamma(hue, if dark { 0.14_f32 } else { 0.09_f32 })
                } else {
                    p.field
                };
                let fg = if visible {
                    p.ink_on(hue, chip_bg)
                } else {
                    p.muted.gamma_multiply(0.65_f32)
                };
                let dot = if visible { "●" } else { "○" };
                let label = format!("{dot} {track} ({note_count})");

                let chip_resp = ui
                    .add(
                        egui::Button::new(RichText::new(label).size(12.0_f32).color(fg))
                            .fill(chip_bg)
                            .stroke(Stroke::new(
                                if is_solo { 1.25_f32 } else { 0.75_f32 },
                                if is_solo {
                                    hue
                                } else if visible {
                                    hue.gamma_multiply(0.45_f32)
                                } else {
                                    p.hairline
                                },
                            ))
                            .small(),
                    )
                    .on_hover_text(
                        "Click to mute/unmute track · Right-click or press S to solo",
                    );
                if chip_resp.clicked() {
                    if state.solo == Some(index) {
                        state.solo = None;
                    } else if state.solo.is_some() {
                        state.solo = Some(index);
                    } else if let Some(slot) = state.muted.get_mut(index) {
                        *slot = !*slot;
                    }
                } else if chip_resp.secondary_clicked() {
                    state.solo = if is_solo { None } else { Some(index) };
                }

                let solo_btn = ui
                    .add(
                        egui::Button::new(
                            RichText::new("S")
                                .monospace()
                                .size(10.5_f32)
                                .color(if is_solo { p.accent } else { p.muted }),
                        )
                        .small()
                        .selected(is_solo),
                    )
                    .on_hover_text(if is_solo {
                        "Unsolo track"
                    } else {
                        "Solo this track"
                    });
                if solo_btn.clicked() {
                    state.solo = if is_solo { None } else { Some(index) };
                }
            }
        });

        ui.data_mut(|d| d.insert_temp(state_id, state));
    }
}

// ---------------------------------------------------------------------------
// Formatting & Visual Helpers
// ---------------------------------------------------------------------------

fn midi_note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = i16::from(pitch) / 12 - 1;
    format!("{}{octave}", NAMES[usize::from(pitch % 12)])
}

fn format_dbfs(amp: f32) -> String {
    if amp < 1e-6_f32 {
        "-∞ dBFS".to_owned()
    } else {
        let db = 20.0_f32 * amp.log10();
        format!("{db:.1} dBFS")
    }
}

fn choose_nice_time_step(visible_secs: f64, width_px: f32) -> f64 {
    let target_ticks = ((width_px / 92.0_f32).clamp(2.0_f32, 16.0_f32)) as f64;
    let raw = visible_secs / target_ticks;
    const STEPS: &[f64] = &[
        0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0,
        30.0, 60.0, 120.0, 300.0, 600.0,
    ];
    for &step in STEPS {
        if step >= raw {
            return step;
        }
    }
    raw.max(600.0)
}

fn format_ruler_time(secs: f64, step: f64) -> String {
    if secs < 0.0 {
        return "0s".to_owned();
    }
    if step < 0.05 {
        format!("{:.0} ms", secs * 1000.0)
    } else if secs >= 60.0 {
        if step >= 1.0 {
            let total_s = secs.round() as u64;
            format!("{}:{:02}", total_s / 60, total_s % 60)
        } else {
            let total_tenths = (secs * 10.0).round() as u64;
            let mins = total_tenths / 600;
            let rem_tenths = total_tenths % 600;
            format!("{mins}:{:02}.{}", rem_tenths / 10, rem_tenths % 10)
        }
    } else if step >= 1.0 {
        format!("{secs:.0}s")
    } else {
        format!("{secs:.2}s")
    }
}

fn format_hover_time(secs: f64) -> String {
    if secs < 1.0 {
        format!("{:.1} ms", secs * 1000.0)
    } else if secs >= 60.0 {
        let mins = (secs / 60.0).floor() as u64;
        let rem = secs - mins as f64 * 60.0;
        format!("{mins}:{rem:06.3}")
    } else {
        format!("{secs:.3} s")
    }
}

fn format_duration_long(secs: f64) -> String {
    if secs >= 60.0 {
        let mins = (secs / 60.0).floor() as u64;
        let rem = secs - mins as f64 * 60.0;
        format!("{mins}:{rem:05.2}")
    } else {
        format!("{secs:.2} s")
    }
}

fn format_u64(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn sound_pill(ui: &mut Ui, text: &str, color: Color32, p: theme::Palette) {
    let ink = p.ink_on(color, p.plinth);
    egui::Frame::new()
        .fill(p.plinth)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(11.5_f32)
                        .color(ink),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

fn paint_overlay_hud(
    painter: &egui::Painter,
    anchor: Pos2,
    align: Align2,
    text: &str,
    p: theme::Palette,
    dark: bool,
) {
    let bg = if dark {
        Color32::from_rgba_unmultiplied(20, 22, 26, 232)
    } else {
        Color32::from_rgba_unmultiplied(250, 248, 242, 238)
    };
    let fg = p.ink_on(p.text, bg);
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::monospace(10.5_f32), fg);
    let size = galley.size() + egui::vec2(12.0_f32, 6.0_f32);
    let min = egui::pos2(
        match align.x() {
            egui::Align::Min => anchor.x,
            egui::Align::Center => anchor.x - size.x * 0.5_f32,
            egui::Align::Max => anchor.x - size.x,
        },
        match align.y() {
            egui::Align::Min => anchor.y,
            egui::Align::Center => anchor.y - size.y * 0.5_f32,
            egui::Align::Max => anchor.y - size.y,
        },
    );
    let pill = Rect::from_min_size(min, size);
    painter.rect_filled(pill, 5, bg);
    painter.rect_stroke(pill, 5, Stroke::new(0.75_f32, p.border), StrokeKind::Inside);
    painter.galley(
        egui::pos2(pill.left() + 6.0_f32, pill.center().y - galley.size().y * 0.5_f32),
        galley,
        fg,
    );
}
