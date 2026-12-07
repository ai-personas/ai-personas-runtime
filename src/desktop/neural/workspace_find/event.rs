//! Exact operator navigation in this workspace's recorded timeline. Do not
//! index message bodies or turn a search into a message, request or run.
use super::*;

pub(super) enum Address {
    Number(i64),
    Invalid,
}

/// Reserve canonical event handles and numeric # shortcuts in All. Ordinary
/// text (including a filename such as #2.dxf) stays a catalogue query.
impl Address {
    pub(super) fn parse(query: &str) -> Option<Self> {
        let query = query.trim();
        let digits = if let Some(tail) = query.strip_prefix("experience:event-") {
            let Some(digits) = tail.strip_suffix("@1") else {
                return Some(Self::Invalid);
            };
            digits
        } else {
            let digits = query.strip_prefix('#')?;
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits
        };
        Some(match digits.parse::<i64>() {
            Ok(n) if n > 0 && n.to_string() == digits => Self::Number(n),
            _ => Self::Invalid,
        })
    }

    pub(super) fn result(
        &self,
        ui: &mut Ui,
        app: &App,
        enter: bool,
    ) -> Option<(Kind, String, String)> {
        let p = theme::palette(ui);
        ui.add_space(2.0_f32);
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(0.85_f32, p.hairline),
        );
        ui.add_space(6.0_f32);

        let Self::Number(seq) = self else {
            notice_plate(
                ui,
                Some(theme::CORAL),
                false,
                "Invalid event address",
                "Use a number like #123 (no leading zeros), or an exact handle like experience:event-123@1.",
            );
            return None;
        };
        if app.snapshot.status.is_null() {
            let unavailable = app.error.is_some();
            notice_plate(
                ui,
                unavailable.then_some(theme::CORAL),
                !unavailable,
                if unavailable {
                    "Workspace unavailable"
                } else {
                    "Opening workspace…"
                },
                if unavailable {
                    "Workspace data is unavailable."
                } else {
                    "Timeline events will be searchable once the snapshot loads."
                },
            );
            return None;
        }
        let reference = format!("experience:event-{seq}@1");
        let Some(i) = home_navigation::event_position(&app.events, &reference) else {
            notice_plate(
                ui,
                Some(theme::ACCENT),
                false,
                &format!("Event #{seq} not found"),
                "No event with this sequence number exists in the loaded workspace timeline.",
            );
            return None;
        };
        let event = &app.events[i];
        let work = s(event, "work");
        let Some(activity) = app.home_index.activity(work) else {
            notice_plate(
                ui,
                Some(theme::CORAL),
                false,
                &format!("Activity unavailable for #{seq}"),
                "The activity owning this event is not available in the current index.",
            );
            return None;
        };
        let title = format!(
            "#{seq} · {} {}",
            app.event_author(event),
            app.event_heading(event)
        );
        let when = calm_utc(s(event, "created_utc"));
        let subtitle = if when.is_empty() {
            activity.title.clone()
        } else {
            format!("{when}  ·  {}", activity.title)
        };
        let badge = format!("#{seq}");
        let meta = RowMeta {
            actor: s(event, "actor"),
            badge: &badge,
            members: &[],
            tokens: &[],
            match_reason: None,
        };
        let open =
            result_row(ui, app, Kind::Event, &reference, &title, &subtitle, &meta, true).clicked()
                || enter;
        ui.add_space(6.0_f32);
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(0.85_f32, p.hairline),
        );
        ui.add_space(5.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            keycap_hint(ui, "Enter", "Open at event");
            ui.label(
                RichText::new("·  Holds the timeline here, without resuming work.")
                    .size(11.5_f32)
                    .color(p.muted),
            );
        });
        open.then(|| (Kind::Event, reference, work.to_owned()))
    }
}

fn calm_utc(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let bytes = trimmed.as_bytes();
    let is_iso_date_t = bytes.len() > 10
        && bytes[10] == b'T'
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    if is_iso_date_t {
        let date = &trimmed[..10];
        let rest = trimmed[11..].trim();
        let no_tz = rest
            .strip_suffix("UTC")
            .or_else(|| rest.strip_suffix("utc"))
            .unwrap_or(rest)
            .trim_end()
            .trim_end_matches(['Z', 'z']);
        let time = no_tz.split('.').next().unwrap_or(no_tz);
        let hm = if time.len() >= 5 && time.is_char_boundary(5) {
            &time[..5]
        } else {
            time
        };
        if hm.is_empty() {
            return date.to_owned();
        }
        return format!("{date} {hm} UTC");
    }
    trimmed.to_owned()
}

fn notice_plate(
    ui: &mut Ui,
    tone: Option<Color32>,
    loading: bool,
    heading: &str,
    detail: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let (fill, border, heading_col, detail_col) = if let Some(col) = tone {
        let wash = p.wash(col);
        (
            wash,
            p.border_for(col),
            p.ink_on(col, wash),
            p.ink_on(p.text, wash),
        )
    } else {
        (p.field, p.hairline, p.text, p.muted)
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.9_f32, border))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                if loading {
                    design::inline_calm_spinner(ui, 15.0_f32, tone.unwrap_or(p.accent));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0_f32;
                    ui.label(
                        RichText::new(heading)
                            .strong()
                            .size(13.0_f32)
                            .color(heading_col),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(detail).size(12.0_f32).color(detail_col),
                        )
                        .wrap(),
                    );
                });
            });
        })
        .response;
    design::specimen_card_chrome(ui.painter(), resp.rect, 7.0_f32, tone, p, dark);
}

pub(super) fn open(app: &mut App, reference: &str, work: &str) {
    let sequence = home_navigation::event_position(&app.events, reference)
        .map(|i| &app.events[i])
        .filter(|event| event["work"] == work && app.home_index.activity(work).is_some())
        .and_then(|event| event["event"].as_i64());
    if let Some(seq) = sequence {
        // Unlike a conversation shortcut, inspecting an event is not a reply.
        app.select_activity(work);
        app.tool = Some(Tool::Activity);
        app.live_board.show_event(work, seq, app.cursor);
    } else {
        app.error = Some("This event is no longer in the loaded activity timeline.".into());
    }
}
