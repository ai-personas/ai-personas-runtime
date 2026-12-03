use super::*;

impl App {
    fn latest_tool_notice(&self, work: &str, person: &str) -> Option<(i64, &Value)> {
        let seq = self.home_index.latest_tool_event(work, person)?;
        let index = self
            .events
            .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(0))
            .ok()?;
        Some((seq, &self.events[index]))
    }

    pub(super) fn last_tool_result(&mut self, ui: &mut Ui, person: &str, now: i64) {
        let (seq, tool, reference, stamp, time, status_info, pdf_info) = {
            let Some((seq, event)) = self.latest_tool_notice(&self.work, person) else {
                return;
            };
            let receipt = &event["tool_outcome"];
            let command_receipt = receipt["receipt"]
                .as_str()
                .filter(|r| r.starts_with("command_run:"));
            let Some(reference) = command_receipt.or_else(|| receipt["result"].as_str()) else {
                return;
            };
            let tool = s(&event["body"], "tool").to_owned();
            let stamp = s(event, "created_utc").to_owned();
            let time = if event["created"]
                .as_i64()
                .is_some_and(|s| s.div_euclid(86400) == now.div_euclid(86400))
            {
                stamp.get(11..).unwrap_or(&stamp).to_owned()
            } else {
                stamp.clone()
            };
            let status_info = result_status(receipt);
            let pdf_info = receipt["pdf"]
                .as_str()
                .map(|pdf| (pdf.to_owned(), s(receipt, "label").to_owned()));
            (
                seq,
                tool,
                reference.to_owned(),
                stamp,
                time,
                status_info,
                pdf_info,
            )
        };
        let is_command_run = reference.starts_with("command_run:");
        let mut open_result = false;
        let mut open_event = false;
        let mut open_pdf = None;
        let p = theme::palette(ui);
        ui.push_id(("latest-tool", seq), |ui| {
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Last tool result").small().strong());
                if !time.is_empty() {
                    ui.label(RichText::new(&time).small().weak())
                        .on_hover_text(&stamp);
                }
            });
            ui.horizontal_wrapped(|ui| {
                let link = if is_command_run {
                    ui.add_enabled(!self.busy, egui::Link::new(operation_name(&tool)))
                } else {
                    ui.link(operation_name(&tool))
                };
                open_result = link
                    .on_hover_text(format!("Open the exact {tool} receipt\n{reference}"))
                    .clicked();
                if let Some((status, severity)) = status_info {
                    ui.label(
                        RichText::new(status)
                            .small()
                            .color(severity.color(p)),
                    );
                }
                if let Some((pdf, label)) = pdf_info {
                    if text_action(ui, "Open PDF").on_hover_text(label).clicked() {
                        open_pdf = Some(pdf);
                    }
                }
                open_event = text_action(ui, &format!("Event #{seq}"))
                    .on_hover_text("Locate this recorded tool action in the activity timeline")
                    .clicked();
            });
        });
        if open_result {
            if is_command_run {
                let cmd = self.command_bench.locate(reference);
                self.command(ui.ctx(), cmd);
            } else {
                self.open_resource(ui.ctx(), reference);
            }
        } else if let Some(pdf) = open_pdf {
            self.open_resource(ui.ctx(), pdf);
        } else if open_event {
            self.live_board.show_event(&self.work, seq, self.cursor);
        }
    }
}

// The card describes the recorded operation. Arguments, result bodies and
// error messages are available only through an explicit inspection action.
pub(super) fn operation_name(tool: &str) -> &str {
    match tool {
        "tools.search" => "Tool catalogue search",
        "tools.describe" => "Tool definitions",
        "asset.list" => "Library folder listing",
        "asset.search" => "File catalogue search",
        "asset.history" => "File history",
        "asset.deliveries" => "File delivery history",
        "asset.zip_members" => "ZIP member listing",
        "asset.read_zip_text" => "ZIP member read",
        "asset.compare_zips" => "ZIP comparison",
        "asset.find" => "File text search",
        "asset.read" => "File or record read",
        "asset.save" => "File save",
        "asset.import" => "File import",
        "asset.register" => "File registration",
        "asset.organize" => "File organization",
        "asset.retire" => "File retirement",
        "asset.feedback" => "File feedback",
        "asset.feedback_history" => "File feedback history",
        "workspace.list" => "Directory listing",
        "workspace.open" => "Working files open",
        "workspace.find" => "Workspace text search",
        "workspace.write" => "Workspace file write",
        "workspace.edit" => "Workspace file edit",
        "workspace.bundle" => "Project ZIP capture",
        "web.fetch" => "Web source fetch",
        "command.history" => "Command history",
        "command.install" => "Command installation",
        "command.run" | "host.command" => "Command run",
        "command.local" => "Local project run",
        "host.start" => "Background job",
        "host.cancel" => "Job cancellation",
        "history.search" => "Activity history search",
        "experience.search" => "Experience search",
        "experience.images" => "Image history search",
        "persona.initialize" => "Character initialization",
        "persona.read" => "Character record read",
        "persona.evaluate" => "Character evaluation",
        "persona.revision_uses" => "Character revision history",
        "persona.paths" => "Character decision trace",
        "persona.patch" => "Character revision",
        "persona.replay_input" => "Decision replay input",
        "persona.assess" => "Character comparison",
        "persona.create" => "Persona creation",
        "relationship.contacts" => "Contact search",
        "relationship.history" => "Relationship history",
        "relationship.record" => "Relationship note",
        "relationship.retire" => "Relationship note retirement",
        "development.search" => "Development question search",
        "development.update" => "Development question update",
        "development.close" => "Development question closure",
        "compute.inspect" => "Computation interface",
        "compute.run" => "Computation",
        "geometry.inspect_stl" => "Mesh measurements",
        "geometry.profile_stl" => "Mesh profile",
        "geometry.history" => "Model render history",
        "geometry.install" => "Model compiler installation",
        "geometry.render" => "Model render",
        "image.read" => "Image read",
        "image.render_svg" => "SVG render",
        "document.render_pdf" => "PDF page render",
        "document.print_html" => "HTML print layout",
        "peer.message" => "Persona message",
        "peer.invite" => "Persona invitation",
        "peer.respond" => "Invitation response",
        "work.commitment" => "Commitment update",
        "work.agreements" | "agreement.list" | "agreement.read" => "Agreements lookup",
        "work.propose_agreement" | "agreement.propose" => "Agreement proposal",
        "work.agreement_position" | "agreement.respond" | "agreement.position" => {
            "Agreement position"
        }
        "work.leave" => "Activity departure",
        "work.assume" => "Outcome assignment",
        "work.handoff" => "Outcome handoff",
        "work.outcome" => "Outcome update",
        "work.outcomes" => "Activity outcomes lookup",
        "work.deliveries" => "Activity deliveries lookup",
        "work.briefs" => "Brief lookup",
        "work.request" => "Activity request",
        "work.requests" => "Activity request history",
        "work.sources" => "Earlier work lookup",
        "work.respond" => "Activity reply",
        "delivery.check" => "Receiving check",
        "result.review" => "Package review",
        "result.reviews" => "Package review history",
        "result.prior_checks" => "Prior receiving checks",
        "result.after_issue" => "Records after issue",
        "result.deliver" => "Package delivery",
        "human.requests" => "Outside-step lookup",
        "human.request" => "Human request",
        "human.issue_packet" => "Outside-step packet",
        "human.withdraw" => "Human request withdrawal",
        other if other.starts_with("agreement.") => "Agreement action",
        _ => tool,
    }
}

#[derive(Clone, Copy)]
enum StatusSeverity {
    Neutral,
    Info,
    Warn,
    Error,
}

impl StatusSeverity {
    fn color(self, p: theme::Palette) -> Color32 {
        match self {
            Self::Neutral => p.muted,
            Self::Info => p.ink(TEAL),
            Self::Warn => p.ink(theme::ACCENT),
            Self::Error => p.ink(PEER_CONCERN_COLOR),
        }
    }
}

fn result_status(receipt: &Value) -> Option<(&'static str, StatusSeverity)> {
    match s(receipt, "label") {
        "Superseded before dispatch" => Some(("Not dispatched", StatusSeverity::Neutral)),
        "Job submitted" => Some(("Submitted", StatusSeverity::Info)),
        "Cancellation requested" => Some(("Cancellation requested", StatusSeverity::Neutral)),
        "Canceled by control" | "Print cancelled" => Some(("Cancelled", StatusSeverity::Warn)),
        "Rendered with warnings" => Some(("Warnings", StatusSeverity::Warn)),
        "Timed out" => Some(("Timed out", StatusSeverity::Error)),
        "Failed" | "Render failed" | "Print layout failed" | "Could not complete" => {
            Some(("Failed", StatusSeverity::Error))
        }
        "Did not start" => Some(("Did not start", StatusSeverity::Error)),
        "Command outcome unavailable"
        | "Computation outcome unavailable"
        | "Outcome unavailable" => Some(("Outcome unavailable", StatusSeverity::Warn)),
        "PDF page unavailable" => Some(("Page unavailable", StatusSeverity::Warn)),
        _ if receipt["timed_out"] == true => Some(("Timed out", StatusSeverity::Error)),
        _ if receipt["cancelled"] == true => Some(("Cancelled", StatusSeverity::Warn)),
        _ if receipt["process_started"] == false => Some(("Did not start", StatusSeverity::Error)),
        _ if receipt["signal"].is_i64() => Some(("Signal received", StatusSeverity::Error)),
        _ if receipt["failure"].is_string() || receipt["error"].is_string() => {
            Some(("Failed", StatusSeverity::Error))
        }
        _ if receipt["exit_code"].as_i64().is_some_and(|code| code != 0) => {
            Some(("Nonzero exit", StatusSeverity::Error))
        }
        _ if receipt["missing_outputs"]
            .as_array()
            .is_some_and(|files| !files.is_empty()) =>
        {
            Some(("Missing outputs", StatusSeverity::Warn))
        }
        _ if receipt["problem"] == true => Some(("Check result", StatusSeverity::Warn)),
        _ => None,
    }
}
