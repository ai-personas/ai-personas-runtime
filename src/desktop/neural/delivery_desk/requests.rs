use super::*;
use std::cmp::Reverse;

const PER_PAGE: usize = 3;

/// A request can name an entire issued package or pick individual files. Use
/// the original request event and its current record to preserve that distinction.
pub(super) fn using_edition(app: &App, edition: &str) -> Vec<usize> {
    let records = app.records("human_requests");
    let mut matching: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| {
            let body = &record["body"];
            if !strings(&body["deliveries"]).any(|r| r == edition) {
                return None;
            }
            let origin = body["field_packet"]["edition"].as_str().map(str::to_owned)
                .unwrap_or_else(|| format!("human_request:{}@1", s(&record["reference"], "id")));
            let seq = app.home_index.request_origin(&origin)?;
            let pos = app
                .events
                .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
                .ok()?;
            let issue = &app.events[pos];
            let call = issue["invocation"].as_str()?;
            let (kind, decision) = if body["field_packet"].is_object() {
                ("human_request_packet", &body["field_packet"]["decision"])
            } else { ("human_request", &body["decision"]) };
            (issue["kind"] == kind
                && issue["target"] == "user"
                && issue["work"] == body["work"]
                && issue["actor"] == body["requester"]
                && issue["body"]["reference"] == origin
                && issue["body"]["deliveries"] == body["deliveries"]
                && decision == &format!("experience:{call}@1"))
            .then_some(index)
        })
        .collect();
    matching.sort_by_cached_key(|&index| {
        let record = &records[index];
        let body = &record["body"];
        (
            !matches!(s(body, "state"), "open" | "in_progress"),
            Reverse(app.home_index.request_event(&inbox::handle(record))),
            index,
        )
    });
    matching
}

impl App {
    pub(super) fn package_briefs(&mut self, ui: &mut Ui, package: &Package) {
        let total = package.briefs.len();
        if total == 0 { return; }
        let mut page = self.delivery_desk.brief_page.min((total - 1) / PER_PAGE);
        let mut open = None;
        ui.add_space(10.);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "Briefs from this edition");
            for &index in package.briefs.iter().skip(page * PER_PAGE).take(PER_PAGE) {
                let brief = &self.records("work")[index]["body"];
                let work = s(brief, "id");
                let need = self.work_name(work);
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{} asked", self.label(s(brief, "requester"))));
                    let length = (ui.available_width() / 8.).clamp(30., 92.) as usize;
                    if ui.link(widgets::short_text(&need, length)).on_hover_text(&need).clicked() {
                        open = Some(work.to_owned());
                    }
                });
            }
            super::super::widgets::pager(ui, &mut page, total, PER_PAGE, "briefs");
        });
        self.delivery_desk.brief_page = page;
        if let Some(work) = open { self.open_home_activity(&work); }
    }

    pub(super) fn package_human_requests(&mut self, ui: &mut Ui, package: &Package) {
        let total = package.requests.len();
        if total == 0 {
            return;
        }
        let mut selected = None;
        let mut page = self.delivery_desk.request_page.min((total - 1) / PER_PAGE);
        ui.add_space(10.);
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            heading(ui, "Human requests using this edition");
            let records = self.records("human_requests");
            for (position, &index) in package
                .requests
                .iter()
                .skip(page * PER_PAGE)
                .take(PER_PAGE)
                .enumerate()
            {
                if position > 0 {
                    ui.separator();
                }
                let record = &records[index];
                let body = &record["body"];
                let id = s(&record["reference"], "id");
                ui.push_id(id, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let (state, color) = inbox::phase(s(body, "state"));
                        theme::badge(ui, state, color);
                        ui.small(format!("From {}", self.label(s(body, "requester"))));
                        let origin = format!("human_request:{id}@1");
                        if let Some(seq) = self.home_index.request_origin(&origin) {
                            ui.small(format!("Request #{seq}")).on_hover_text(origin);
                        }
                        if let Some(operator) = body["claimed_by"].as_str() {
                            let verb = if body["state"] == "in_progress" {
                                "Taken by"
                            } else {
                                "Reported by"
                            };
                            ui.small(format!("{verb} {operator}"));
                        }
                    });
                    if ui
                        .link(RichText::new(s(body, "title")).strong())
                        .on_hover_text(
                            "Open the requested action, return instructions and conversation",
                        )
                        .clicked()
                    {
                        selected = Some(id.to_owned());
                    }
                    let action = s(body, "action");
                    if !action.is_empty() && action != s(body, "title") {
                        ui.label(excerpt(action, 155)).on_hover_text(action);
                    }
                });
            }
            super::super::widgets::pager(ui, &mut page, total, PER_PAGE, "requests");
        });
        self.delivery_desk.request_page = page;
        if let Some(id) = selected {
            self.show_human_request(&id);
        }
    }
}
