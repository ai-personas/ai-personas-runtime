//! Read-only navigation of authored library paths and original archive members.
use super::theme;
use ai_personas::library_folders;
use eframe::egui::{self, pos2, vec2, Rect, RichText, Sense, Stroke, Ui};

#[derive(Default, Clone)]
pub(super) struct Folders {
    pub directory: String,
}
impl Folders {
    /// Returns true when the user changes the location (reset paging).
    pub fn location(&mut self, ui: &mut Ui, root: &str, searching: bool) -> bool {
        let p = theme::palette(ui);
        if searching {
            ui.add(
                egui::Label::new(
                    RichText::new("Search results · all folders")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                )
                .wrap(),
            );
            return false;
        }
        let mut go: Option<String> = None;
        if self.directory.is_empty() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                theme::glyph(ui, theme::Icon::Folder, p.muted);
                ui.add(
                    egui::Label::new(RichText::new(root).size(13.5_f32).strong().color(p.text))
                        .truncate(),
                )
                .on_hover_text(root);
            });
            return false;
        }

        let mut segments: Vec<(&str, String)> = Vec::new();
        segments.push((root, String::new()));
        let mut acc = String::new();
        for part in self.directory.split('/').filter(|s| !s.is_empty()) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            segments.push((part, acc.clone()));
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0_f32;

            // Compact `↑ Up` parent-folder pill button
            let up_galley = egui::WidgetText::from(RichText::new("↑ Up").size(12.0_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::FontSelection::Default,
                );
            let up_sz = up_galley.size();
            let up_size = vec2((up_sz.x + 12.0_f32).ceil(), (up_sz.y + 6.0_f32).max(22.0_f32).ceil());
            let (up_rect, up_resp) = ui.allocate_exact_size(up_size, Sense::click());
            let up_resp = up_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Parent folder");
            let up_hovered = up_resp.hovered() || up_resp.has_focus();
            let up_fill = if up_resp.is_pointer_button_down_on() {
                p.selection
            } else if up_hovered {
                p.hover
            } else {
                p.header
            };
            let up_border = if up_resp.has_focus() {
                p.accent
            } else if up_hovered {
                p.border.lerp_to_gamma(p.muted, 0.45_f32)
            } else {
                p.border
            };
            ui.painter().rect(
                up_rect,
                5.0_f32,
                up_fill,
                Stroke::new(1.0_f32, up_border),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(
                pos2(
                    up_rect.center().x - up_sz.x * 0.5_f32,
                    up_rect.center().y - up_sz.y * 0.5_f32,
                ),
                up_galley,
                if up_hovered { p.text } else { p.muted },
            );
            up_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Parent folder")
            });
            if up_resp.clicked() {
                go = Some(
                    self.directory
                        .rsplit_once('/')
                        .map_or("", |pair| pair.0)
                        .to_owned(),
                );
            }

            ui.add_space(3.0_f32);

            let last_idx = segments.len().saturating_sub(1);
            for (idx, (label, target)) in segments.iter().enumerate() {
                if idx < last_idx {
                    let remaining_segs = (segments.len() - idx) as f32;
                    let avail = ui.available_width().max(40.0_f32);
                    let natural = egui::WidgetText::from(RichText::new(*label).size(12.5_f32))
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::FontSelection::Default,
                        );
                    let max_seg_w = (avail / remaining_segs - 18.0_f32).max(28.0_f32);
                    let galley = if natural.size().x > max_seg_w && avail < natural.size().x + 64.0_f32 {
                        egui::WidgetText::from(RichText::new(*label).size(12.5_f32)).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            max_seg_w,
                            egui::FontSelection::Default,
                        )
                    } else {
                        natural
                    };
                    let g_sz = galley.size();
                    let pad_x = 5.0_f32;
                    let pad_y = 2.5_f32;
                    let seg_size = vec2(
                        (g_sz.x + pad_x * 2.0_f32).ceil(),
                        (g_sz.y + pad_y * 2.0_f32).max(22.0_f32).ceil(),
                    );
                    let (seg_rect, seg_resp) = ui.allocate_exact_size(seg_size, Sense::click());
                    let tip = if target.is_empty() {
                        "Return to top level".to_owned()
                    } else {
                        format!("Open {target}/")
                    };
                    let seg_resp = seg_resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(tip);
                    let hovered = seg_resp.hovered() || seg_resp.has_focus();
                    if hovered {
                        ui.painter().rect_filled(seg_rect, 4.0_f32, p.hover);
                    }
                    if seg_resp.has_focus() {
                        ui.painter().rect_stroke(
                            seg_rect,
                            4.0_f32,
                            Stroke::new(1.0_f32, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.painter().galley(
                        pos2(
                            seg_rect.left() + pad_x,
                            seg_rect.center().y - g_sz.y * 0.5_f32,
                        ),
                        galley,
                        if hovered { p.text } else { p.muted },
                    );
                    seg_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            ui.is_enabled(),
                            *label,
                        )
                    });
                    if seg_resp.clicked() {
                        go = Some(target.clone());
                    }

                    // Crisp chevron separator between breadcrumb segments
                    let (sep_rect, _) =
                        ui.allocate_exact_size(vec2(9.0_f32, 16.0_f32), Sense::hover());
                    theme::paint_icon(
                        ui.painter(),
                        Rect::from_center_size(sep_rect.center(), vec2(9.0_f32, 9.0_f32)),
                        theme::Icon::ChevronRight,
                        p.muted.gamma_multiply(0.75_f32),
                    );
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(*label).size(12.5_f32).strong().color(p.text),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.directory);
                }
            }
        });

        drop(segments);
        if let Some(dir) = go {
            self.directory = dir;
            true
        } else {
            false
        }
    }

    pub fn open_button(&mut self, ui: &mut Ui, name: &str, files: usize) -> bool {
        let p = theme::palette(ui);
        let path = library_folders::child(&self.directory, name);
        let count_text = if files == 1 {
            "1 file".to_owned()
        } else {
            format!("{files} files")
        };
        let hint = format!("{path}/ · {count_text}");

        let row_w = ui.available_width().max(120.0_f32);
        let row_h = 30.0_f32;
        let (rect, mut resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
        resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&hint);
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &hint)
        });

        let hovered = resp.hovered() || resp.has_focus();
        let active = resp.is_pointer_button_down_on();
        let fill = if active {
            p.selection
        } else if hovered {
            p.hover
        } else {
            p.panel
                .lerp_to_gamma(p.header, if p.dark { 0.35_f32 } else { 0.45_f32 })
        };
        let border = if resp.has_focus() {
            p.accent
        } else if hovered {
            p.border.lerp_to_gamma(p.muted, 0.45_f32)
        } else {
            p.hairline
        };

        let painter = ui.painter();
        painter.rect(
            rect,
            6.0_f32,
            fill,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );

        // Folder glyph inside unified clickable hit area with guaranteed WCAG-AA contrast
        let icon_rect =
            Rect::from_center_size(pos2(rect.left() + 16.0_f32, rect.center().y), vec2(15.0_f32, 15.0_f32));
        let icon_col = p.ink_on(theme::ACCENT, fill);
        theme::paint_icon(painter, icon_rect, theme::Icon::Folder, icon_col);

        // Right-aligned chevron + muted file count pill
        let chev_rect =
            Rect::from_center_size(pos2(rect.right() - 13.0_f32, rect.center().y), vec2(11.0_f32, 11.0_f32));
        theme::paint_icon(
            painter,
            chev_rect,
            theme::Icon::ChevronRight,
            if hovered { p.text } else { p.muted },
        );

        let mut text_right = chev_rect.left() - 6.0_f32;
        if row_w >= 140.0_f32 {
            let count_galley =
                egui::WidgetText::from(RichText::new(&count_text).monospace().size(10.5_f32))
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::FontSelection::Default,
                    );
            let cg_sz = count_galley.size();
            let pill_w = (cg_sz.x + 12.0_f32).ceil();
            let pill_h = (cg_sz.y + 4.0_f32).min(row_h - 8.0_f32).ceil();
            let pill_right = chev_rect.left() - 6.0_f32;
            let pill_left = pill_right - pill_w;
            if pill_left > icon_rect.right() + 36.0_f32 {
                let pill_rect = Rect::from_center_size(
                    pos2((pill_left + pill_right) * 0.5_f32, rect.center().y),
                    vec2(pill_w, pill_h),
                );
                let pill_fill = if p.dark { p.plinth } else { p.header };
                painter.rect(
                    pill_rect,
                    4.5_f32,
                    pill_fill,
                    Stroke::new(0.75_f32, p.hairline),
                    egui::StrokeKind::Inside,
                );
                painter.galley(
                    pos2(
                        pill_rect.center().x - cg_sz.x * 0.5_f32,
                        pill_rect.center().y - cg_sz.y * 0.5_f32,
                    ),
                    count_galley,
                    p.muted,
                );
                text_right = pill_rect.left() - 8.0_f32;
            }
        }

        let text_left = icon_rect.right() + 8.0_f32;
        let max_name_w = (text_right - text_left).max(24.0_f32);
        let name_galley = egui::WidgetText::from(RichText::new(name).size(13.5_f32).strong())
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                max_name_w,
                egui::FontSelection::Default,
            );
        let ng_h = name_galley.size().y;
        painter.galley(
            pos2(text_left, rect.center().y - ng_h * 0.5_f32),
            name_galley,
            p.text,
        );

        let enter = resp.clicked();
        if enter {
            self.directory = path;
        }
        enter
    }
}
