use super::*;

const PACKAGES: usize = 4;

#[derive(Default)]
pub(super) struct Uses {
    subject: String,
    issue: (usize, String),
    offset: usize,
    page: Read<Value>,
}

impl Uses {
    fn load(&mut self, ctx: &egui::Context, root: &Path, reference: &str, offset: usize) {
        self.subject = reference.into();
        self.offset = offset;
        let root = root.to_owned();
        let reference = reference.to_owned();
        self.page.start(ctx, move || {
            data::open(&root)
                .and_then(|db| {
                    ai_personas::neural::asset_history::deliveries(
                        &db, &reference, offset, PACKAGES,
                    )
                })
                .map_err(|e| e.to_string())
        });
    }
}

impl App {
    pub(super) fn file_deliveries(
        &mut self,
        ui: &mut Ui,
        reference: &str,
        action: &mut Option<Action>,
    ) {
        // Pre-query delivery usage eagerly so the header displays the verified count immediately.
        let issues = &self.home_index.deliveries;
        let newest = issues
            .first()
            .and_then(|i| self.records("deliveries").get(*i))
            .map(inbox::handle)
            .unwrap_or_default();
        let stamp = (issues.len(), newest);
        let uses = &mut self.file_history.uses;
        if uses.subject != reference {
            *uses = Default::default();
            uses.issue = stamp;
            uses.load(ui.ctx(), &self.root, reference, 0);
        } else if uses.issue != stamp && uses.page.pending.is_none() {
            uses.issue = stamp;
            uses.load(ui.ctx(), &self.root, reference, uses.offset);
        }
        uses.page.poll();
        let result = uses.page.result.clone();
        let ready = uses.page.pending.is_none();
        let current_offset = uses.offset;

        let header_label = match &result {
            None => "Deliveries using this revision…".to_owned(),
            Some(Ok(page)) => {
                let total = page["total"].as_u64().unwrap_or(0);
                format!("Deliveries using this revision · {total}")
            }
            Some(Err(_)) => "Deliveries using this revision · unavailable".to_owned(),
        };

        let mut next_offset: Option<usize> = None;
        let mut retry = false;
        let p = theme::palette(ui);

        egui::CollapsingHeader::new(header_label)
            .id_salt(("file-edition-deliveries", reference))
            .show(ui, |ui| {
                let Some(res) = result else {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0_f32));
                        ui.label(RichText::new("Reading issued packages…").size(12.5_f32).color(p.muted));
                    });
                    return;
                };
                let page = match res {
                    Ok(page) => page,
                    Err(reason) => {
                        design::state_card(
                            ui,
                            design::StateKind::Error,
                            "Package evidence unavailable",
                            &reason,
                            |ui| {
                                if ui
                                    .small_button("Retry packages")
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    retry = true;
                                }
                            },
                        );
                        return;
                    }
                };
                let total = page["total"].as_u64().unwrap_or(0) as usize;
                if total == 0 {
                    ui.label(
                        RichText::new("No verified delivery includes this exact revision.")
                            .size(12.5_f32)
                            .color(p.muted),
                    );
                }
                for package in rows(&page) {
                    let handle = s(package, "reference");
                    let owner = s(package, "owner");
                    let work = s(package, "work");
                    egui::Frame::new()
                        .fill(p.field)
                        .stroke(Stroke::new(0.8_f32, p.hairline))
                        .corner_radius(5)
                        .inner_margin(egui::Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if ui
                                .link(RichText::new(s(package, "title")).strong())
                                .on_hover_text(handle)
                                .clicked()
                            {
                                *action = Some(Action::Open(Target::Delivery(handle.into())));
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                if self.is_persona(owner) {
                                    let (sig_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(
                                        ui,
                                        sig_rect,
                                        owner,
                                        (!work.is_empty()).then_some(work),
                                    );
                                }
                                let owner_col = if self.is_persona(owner) {
                                    p.ink_on(persona_color(owner), p.field)
                                } else {
                                    p.muted
                                };
                                ui.label(
                                    RichText::new(format!("Issued by {}", self.label(owner)))
                                        .size(12.0_f32)
                                        .color(owner_col),
                                )
                                .on_hover_text(self.work_name(work));
                                if let Some(n) = package["files"].as_u64() {
                                    ui.label(
                                        RichText::new(format!("· {}", counted(n, "file", "files")))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                }
                            });
                        });
                    ui.add_space(4.0_f32);
                }
                if page["unverified"].as_u64().unwrap_or(0) > 0 {
                    ui.label(
                        RichText::new("Some package evidence could not be verified.")
                            .size(11.5_f32)
                            .color(p.ink(theme::ACCENT)),
                    );
                }
                if total > PACKAGES {
                    let offset = page["offset"].as_u64().unwrap_or(0) as usize;
                    let range_text = format!(
                        "{}–{} of {total}",
                        offset + 1,
                        (offset + PACKAGES).min(total)
                    );
                    let (prev, next) = design::editorial_pager(
                        ui,
                        &range_text,
                        ready && offset > 0,
                        ready && offset + PACKAGES < total,
                    );
                    if prev {
                        next_offset = Some(offset.saturating_sub(PACKAGES));
                    } else if next {
                        next_offset = Some(offset + PACKAGES);
                    }
                }
            });

        if retry {
            self.file_history
                .uses
                .load(ui.ctx(), &self.root, reference, current_offset);
        } else if let Some(offset) = next_offset {
            self.file_history
                .uses
                .load(ui.ctx(), &self.root, reference, offset);
        }
    }
}
