//! What a recipient can learn *now*, distinct from the author's frozen release.
use super::*;
use ai_personas::neural::package_review::{
    after_issue::{self, Entry, Page},
    Verdict,
};
use std::sync::OnceLock;

const PER_PAGE: usize = 4;
const SUMMARY_BATCH: usize = 64;
const SUMMARY_LIMIT: usize = 256;

pub(super) struct Loaded {
    page: Page,
    summary: Summary,
    summarized: usize,
}

pub(super) type Read = Arc<OnceLock<Result<Loaded, String>>>;

#[derive(Clone, Copy, Default)]
pub(super) struct Summary {
    pub total: usize,
    pub concerns: usize,
    pub supported: usize,
    pub inconclusive: usize,
    pub citations: usize,
    pub unavailable: usize,
}

fn summarize_entries(items: &[Entry], out: &mut Summary) {
    for item in items {
        match item {
            Entry::Finding { verdict, .. } => match verdict {
                Verdict::Concern => out.concerns += 1,
                Verdict::Supported => out.supported += 1,
                Verdict::Inconclusive => out.inconclusive += 1,
            },
            Entry::Citation { .. } => out.citations += 1,
            Entry::Unavailable { .. } => out.unavailable += 1,
        }
    }
}

fn summarize_page(page: &Page) -> Summary {
    let mut out = Summary {
        total: page.total_candidates,
        ..Summary::default()
    };
    summarize_entries(&page.items, &mut out);
    out
}

fn summarize_all(db: &rusqlite::Connection, edition: &str, page: &Page) -> (Summary, usize) {
    if page.total_candidates <= page.items.len() {
        return (summarize_page(page), page.items.len());
    }
    let target = page.total_candidates.min(SUMMARY_LIMIT);
    let mut out = Summary {
        total: page.total_candidates,
        ..Summary::default()
    };
    let mut scanned = 0usize;
    let mut offset = 0usize;
    if page.offset == 0 {
        summarize_entries(&page.items, &mut out);
        scanned = page.items.len();
        offset = page.items.len();
    }
    while offset < target {
        let size = (target - offset).min(SUMMARY_BATCH);
        let Ok(batch) = after_issue::page(db, edition, offset, size) else {
            return (summarize_page(page), page.items.len());
        };
        if batch.items.is_empty() {
            break;
        }
        summarize_entries(&batch.items, &mut out);
        scanned += batch.items.len();
        offset += batch.items.len();
        if batch.items.len() < size {
            break;
        }
    }
    (out, scanned)
}

#[derive(Default)]
pub(super) struct Updates {
    page: usize,
    read: Option<(u64, usize, Read)>,
    cached_summary: Option<(u64, Summary, usize)>,
    expanded: Option<String>,
}

impl Updates {
    /// Summarize verified findings and citations across all pages of this edition for the desk header.
    pub(super) fn summary(&self, generation: u64) -> Summary {
        if let Some(result) = self
            .read
            .as_ref()
            .filter(|(at, p, _)| *at == generation && *p == self.page)
            .and_then(|(_, _, r)| r.get())
        {
            return match result {
                Ok(loaded) => loaded.summary,
                Err(_) => Summary {
                    total: 1,
                    unavailable: 1,
                    ..Summary::default()
                },
            };
        }
        if let Some((at, summary, _)) = self.cached_summary {
            if at == generation {
                return summary;
            }
        }
        Summary::default()
    }

    // The desk resets this state on navigation. Keep at most one worker for
    // this edition, and never paint a page from a previous workspace snapshot.
    pub(super) fn load(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        edition: &str,
        generation: u64,
    ) -> Option<Read> {
        if let Some((at, page, read)) = &self.read {
            if *at == generation && *page == self.page {
                if let Some(Ok(loaded)) = read.get() {
                    self.cached_summary = Some((generation, loaded.summary, loaded.summarized));
                }
                return Some(read.clone());
            }
            if read.get().is_none() {
                return None;
            }
        }
        let cached = self
            .cached_summary
            .filter(|(at, _, _)| *at == generation)
            .map(|(_, summary, summarized)| (summary, summarized));
        let edition = edition.to_owned();
        let offset = self.page * PER_PAGE;
        let root = root.to_owned();
        let ctx = ctx.clone();
        let read = Arc::new(OnceLock::new());
        let output = read.clone();
        std::thread::spawn(move || {
            let loaded = data::open(&root).and_then(|db| {
                let page = after_issue::page(&db, &edition, offset, PER_PAGE)?;
                let (summary, summarized) = match cached {
                    Some((summary, summarized)) if summary.total == page.total_candidates => {
                        (summary, summarized)
                    }
                    _ => summarize_all(&db, &edition, &page),
                };
                Ok(Loaded {
                    page,
                    summary,
                    summarized,
                })
            });
            let _ = output.set(loaded.map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        self.read = Some((generation, self.page, read.clone()));
        Some(read)
    }
}

impl App {
    pub(super) fn edition_updates(&mut self, ui: &mut Ui, p: &Package) {
        let read = self.delivery_desk.updates.load(
            ui.ctx(),
            &self.root,
            &p.reference,
            self.home_index.generation,
        );
        let colors = theme::palette(ui);
        let mut edition = None;
        let mut evidence = None;
        let mut evidence_file = None;
        let mut retry = false;
        let mut save_handoff = false;
        ui.add_space(8.0_f32);
        let Some(result) = read.as_ref().and_then(|r| r.get()) else {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Looking for verification findings and later citations…");
                });
            });
            return;
        };
        if result.as_ref().is_ok_and(|r| r.page.total_candidates == 0) {
            panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    theme::glyph(ui, Icon::Conversation, colors.muted);
                    eyebrow(ui, "After issue");
                    ui.weak("No verification findings on this edition or later citations found.");
                });
            });
            return;
        }
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let loaded = match result {
                Ok(loaded) => loaded,
                Err(e) => {
                    ui.horizontal_wrapped(|ui| {
                        theme::glyph(ui, Icon::Conversation, colors.ink(theme::ACCENT));
                        heading(ui, "After this edition was issued");
                        status_pill(
                            ui,
                            "! Lookup failed",
                            theme::ACCENT,
                            "Could not read after-issue findings from the workspace",
                        );
                    });
                    ui.add_space(4.0_f32);
                    ui.add(egui::Label::new(e).wrap());
                    retry = ui.small_button("Retry lookup").clicked();
                    return;
                }
            };
            let report = &loaded.page;
            let counts = loaded.summary;
            let all_checked = loaded.summarized >= counts.total;
            let scope_note = if counts.total <= report.items.len() {
                "on this edition"
            } else if all_checked {
                "across all pages"
            } else {
                "across checked records"
            };
            ui.horizontal_wrapped(|ui| {
                theme::glyph(ui, Icon::Conversation, colors.muted);
                heading(ui, "After this edition was issued");
                if counts.concerns > 0 {
                    status_pill(
                        ui,
                        &format!("! {}", counted(counts.concerns as u64, "concern", "concerns")),
                        theme::ACCENT,
                        &format!("Verification findings flagging a concern {scope_note}"),
                    );
                }
                if counts.supported > 0 {
                    status_pill(
                        ui,
                        &format!("✓ {} supported", counts.supported),
                        theme::GREEN,
                        &format!("Verification findings supporting a criterion {scope_note}"),
                    );
                }
                if counts.inconclusive > 0 {
                    status_pill(
                        ui,
                        &format!("? {} inconclusive", counts.inconclusive),
                        colors.muted,
                        &format!("Verification findings marked inconclusive {scope_note}"),
                    );
                }
                if counts.citations > 0 {
                    status_pill(
                        ui,
                        &format!(
                            "↗ {}",
                            counted(counts.citations as u64, "later citation", "later citations")
                        ),
                        PURPLE,
                        &format!("Later deliveries citing this edition as evidence or review input {scope_note}"),
                    );
                }
                if counts.unavailable > 0 {
                    status_pill(
                        ui,
                        &format!("! {} unverified", counts.unavailable),
                        theme::ACCENT,
                        &format!("Records that could not be verified {scope_note}"),
                    );
                }
                if counts.total > loaded.summarized {
                    let unchecked = counts.total - loaded.summarized;
                    let older_records = if unchecked == 1 {
                        "older record"
                    } else {
                        "older records"
                    };
                    status_pill(
                        ui,
                        &format!("+{unchecked} more"),
                        colors.muted,
                        &format!(
                            "Showing {} on this page · summary checked latest {} of {} total records ({unchecked} {older_records} not yet summarized)",
                            report.items.len(),
                            loaded.summarized,
                            counts.total
                        ),
                    );
                } else if counts.total > report.items.len() {
                    let other_pages = counts.total - report.items.len();
                    status_pill(
                        ui,
                        &format!("+{other_pages} more"),
                        colors.muted,
                        &format!(
                            "Showing {} of {} total records ({other_pages} on other pages) · summary badges include all {} records",
                            report.items.len(),
                            counts.total,
                            counts.total
                        ),
                    );
                }
            });
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.weak("These records do not replace this edition or record acceptance.");
                save_handoff = ui
                    .small_button("Save with edition notes…")
                    .on_hover_text("Take the full offline sheet with verified findings and later issuers’ terms, beside this edition’s original files.")
                    .clicked();
            });
            ui.add_space(6.0_f32);
            for item in &report.items {
                match item {
                    Entry::Finding {
                        reference,
                        author,
                        author_kind,
                        author_label,
                        criterion,
                        verdict,
                        finding,
                        evidence: sources,
                        attachments,
                        ..
                    } => {
                        let expanded =
                            self.delivery_desk.updates.expanded.as_ref() == Some(reference);
                        let (verdict_label, verdict_tint) = match verdict {
                            Verdict::Concern => ("! Concern", theme::ACCENT),
                            Verdict::Supported => ("✓ Supported", theme::GREEN),
                            Verdict::Inconclusive => ("? Inconclusive", colors.muted),
                        };
                        let stripe_col = colors.ink(verdict_tint);
                        let mut toggle = false;
                        let card_resp = egui::Frame::new()
                            .fill(colors.field)
                            .stroke(Stroke::new(0.8_f32, colors.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 8,
                                bottom: 8,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    status_pill(
                                        ui,
                                        verdict_label,
                                        verdict_tint,
                                        "Reviewer verdict for this verification criterion",
                                    );
                                    if author_kind == "operator" {
                                        status_pill(
                                            ui,
                                            "Operator",
                                            colors.muted,
                                            "Human operator verification finding",
                                        );
                                        ui.strong(author);
                                    } else {
                                        let display_name =
                                            author_label.as_deref().unwrap_or(author);
                                        let (av, _) = ui.allocate_exact_size(
                                            egui::vec2(20.0_f32, 20.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        let work_id = s(&p.body, "work");
                                        self.paint_persona_sigil(
                                            ui,
                                            av,
                                            author,
                                            (!work_id.is_empty()).then_some(work_id),
                                        );
                                        ui.strong(display_name).on_hover_text(author);
                                    }
                                    if !sources.is_empty() {
                                        ui.small(format!(
                                            "·  {} cited",
                                            counted(sources.len() as u64, "source", "sources")
                                        ));
                                    }
                                    if !attachments.is_empty() {
                                        ui.small(format!(
                                            "·  {}",
                                            counted(
                                                attachments.len() as u64,
                                                "attachment",
                                                "attachments"
                                            )
                                        ));
                                    }
                                    toggle = ui
                                        .small_button(if expanded {
                                            "Hide finding"
                                        } else {
                                            "Read finding"
                                        })
                                        .on_hover_text(reference)
                                        .clicked();
                                });
                                ui.add_space(3.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(criterion).strong().color(colors.text),
                                    )
                                    .wrap(),
                                );
                                if expanded {
                                    ui.add_space(5.0_f32);
                                    ui.separator();
                                    ui.add_space(4.0_f32);
                                    ui.add(egui::Label::new(finding).wrap().selectable(true));
                                    if !sources.is_empty() {
                                        ui.add_space(4.0_f32);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.small("Cited evidence:");
                                            for (i, r) in sources.iter().enumerate() {
                                                if ui
                                                    .link(format!(
                                                        "{} {} ↗",
                                                        match r.split_once(':').map(|(k, _)| k) {
                                                            Some("command_run") => "Command receipt",
                                                            Some("asset") => "File",
                                                            Some("object") => "Object",
                                                            Some("delivery") => "Edition",
                                                            _ => "Record",
                                                        },
                                                        i + 1
                                                    ))
                                                    .on_hover_text(r)
                                                    .clicked()
                                                {
                                                    evidence = Some(r.clone());
                                                }
                                            }
                                        });
                                    }
                                    if !attachments.is_empty() {
                                        ui.add_space(5.0_f32);
                                        egui::Frame::new()
                                            .fill(colors.panel)
                                            .stroke(Stroke::new(0.75_f32, colors.border))
                                            .corner_radius(5)
                                            .inner_margin(egui::Margin::symmetric(8, 6))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.strong(
                                                    "Reviewer’s files · not part of the issued package",
                                                );
                                                for f in attachments {
                                                    if let Some(file) =
                                                        super::super::package_reviews::file_button(
                                                            ui,
                                                            reference,
                                                            &f.name,
                                                            &f.reference,
                                                            f.bytes,
                                                        )
                                                    {
                                                        evidence_file = Some(file);
                                                    }
                                                }
                                            });
                                    }
                                    ui.add_space(4.0_f32);
                                    exact_ref(ui, reference);
                                }
                            })
                            .response;
                        paint_left_stripe(ui, card_resp.rect, 3.0_f32, 3.0_f32, 6.0_f32, stripe_col);
                        if toggle {
                            self.delivery_desk.updates.expanded =
                                (!expanded).then(|| reference.clone());
                        }
                        ui.add_space(6.0_f32);
                    }
                    Entry::Citation {
                        reference,
                        issuer,
                        issuer_label,
                        title,
                        in_evidence,
                        in_review_inputs,
                        ..
                    } => {
                        let stripe_col = colors.ink(PURPLE);
                        let card_resp = egui::Frame::new()
                            .fill(colors.field)
                            .stroke(Stroke::new(0.8_f32, colors.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 8,
                                bottom: 8,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    status_pill(
                                        ui,
                                        "↗ Later citation",
                                        PURPLE,
                                        "A subsequent edition explicitly citing this delivery",
                                    );
                                    let display_name = issuer_label.as_deref().unwrap_or(issuer);
                                    let (av, _) = ui.allocate_exact_size(
                                        egui::vec2(20.0_f32, 20.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let work_id = s(&p.body, "work");
                                    self.paint_persona_sigil(
                                        ui,
                                        av,
                                        issuer,
                                        (!work_id.is_empty()).then_some(work_id),
                                    );
                                    ui.strong(display_name).on_hover_text(issuer);
                                    ui.weak(match (in_evidence, in_review_inputs) {
                                        (true, true) => {
                                            "cited this edition as evidence and a review input"
                                        }
                                        (true, _) => "cited this edition as evidence",
                                        _ => "named this edition as a review input",
                                    });
                                });
                                ui.add_space(3.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .link(RichText::new(title).strong())
                                        .on_hover_text(format!("Open this later edition\n{reference}"))
                                        .clicked()
                                    {
                                        edition = Some(reference.clone());
                                    }
                                    if let Some(rev) = revision(reference) {
                                        ui.weak(format!("·  Rev {rev}")).on_hover_text(reference);
                                    }
                                });
                            })
                            .response;
                        paint_left_stripe(ui, card_resp.rect, 3.0_f32, 3.0_f32, 6.0_f32, stripe_col);
                        ui.add_space(6.0_f32);
                    }
                    Entry::Unavailable { reason } => {
                        let stripe_col = colors.ink(theme::ACCENT);
                        let card_resp = egui::Frame::new()
                            .fill(colors.field)
                            .stroke(Stroke::new(0.8_f32, colors.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 10,
                                top: 8,
                                bottom: 8,
                            })
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    status_pill(
                                        ui,
                                        "! Unverified",
                                        theme::ACCENT,
                                        "This later record could not be verified",
                                    );
                                    ui.strong("A later record could not be verified");
                                    retry |= ui.small_button("Retry lookup").clicked();
                                });
                                ui.add_space(2.0_f32);
                                ui.add(egui::Label::new(reason).wrap());
                            })
                            .response;
                        paint_left_stripe(ui, card_resp.rect, 3.0_f32, 3.0_f32, 6.0_f32, stripe_col);
                        ui.add_space(6.0_f32);
                    }
                }
            }
            let page = &mut self.delivery_desk.updates.page;
            *page = (*page).min(report.total_candidates.saturating_sub(1) / PER_PAGE);
            home::pager(ui, page, report.total_candidates, PER_PAGE, "later records");
        });
        if let Some(f) = evidence_file {
            self.save_review_file(f);
        }
        if save_handoff {
            self.save_delivery_handoff(&p.reference, s(&p.body, "title"), p.files.len());
        }
        if retry {
            self.delivery_desk.updates.read = None;
            self.delivery_desk.updates.cached_summary = None;
            ui.ctx().request_repaint();
        }
        if let Some(r) = edition {
            self.open_issued_package(ui.ctx(), &r);
        }
        if let Some(r) = evidence {
            self.open_choice_or_record(ui.ctx(), r);
        }
    }
}
