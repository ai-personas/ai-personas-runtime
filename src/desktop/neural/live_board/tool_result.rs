use super::*;

impl App {
    fn latest_tool_notice(&self, work: &str, person: &str) -> Option<(i64, &Value)> {
        let seq = self.home_index.latest_tool_event(work, person)?;
        let index = self
            .events
            .binary_search_by_key(&seq, |e| event_seq(e).unwrap_or(0))
            .ok()?;
        Some((seq, &self.events[index]))
    }

    pub(super) fn last_tool_result(&mut self, ui: &mut Ui, person: &str, now: i64) {
        let (seq, tool, reference, stamp, time, status_info, pdf_info, command_summary) = {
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
            let command_summary = CommandSummary::extract(&tool, receipt);
            (
                seq,
                tool,
                reference.to_owned(),
                stamp,
                time,
                status_info,
                pdf_info,
                command_summary,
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
                ui.label(design::semibold("Last tool result", theme::SMALL_TEXT).color(p.text));
                if !time.is_empty() {
                    ui.label(
                        RichText::new(&time)
                            .size(theme::SMALL_TEXT)
                            .color(p.muted_subtle()),
                    )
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
                let showed_exit_badge = if let Some((badge, color, tip)) =
                    command_summary.as_ref().and_then(|c| c.exit_badge.as_ref())
                {
                    compact_pill(ui, badge, *color, true, tip);
                    true
                } else {
                    false
                };
                if !showed_exit_badge {
                    if let Some((status, severity)) = status_info {
                        ui.label(
                            RichText::new(status)
                                .small()
                                .color(severity.color(p)),
                        );
                    }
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
            if let Some(cmd) = command_summary.as_ref() {
                cmd.show_snippet(ui, p, true);
            }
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExcerptFormat {
    Plain,
    Json,
    Diff,
}

struct OutputExcerpt {
    is_stderr: bool,
    format: ExcerptFormat,
    lines: Vec<String>,
    truncated_lines: bool,
    hover: String,
}

struct CommandSummary {
    command_line: Option<(String, String)>,
    has_args: bool,
    exit_badge: Option<(String, Color32, String)>,
    output: Option<OutputExcerpt>,
    failed: bool,
}

pub(super) fn command_program(receipt: &Value) -> Option<&str> {
    receipt["argv0"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| {
            receipt["program"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.starts_with("object:") && !v.starts_with("asset:"))
        })
        .or_else(|| {
            receipt["local_launcher"]["path"]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
        })
}

fn format_command_arg(arg: &str) -> String {
    let collapsed: String = arg.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "\"\"".to_owned()
    } else if collapsed.contains(' ') {
        format!("\"{collapsed}\"")
    } else {
        collapsed
    }
}

fn command_arguments(receipt: &Value) -> Option<String> {
    if let Some(items) = receipt["arguments"].as_array() {
        let parts: Vec<String> = items
            .iter()
            .filter_map(Value::as_str)
            .map(format_command_arg)
            .collect();
        if !parts.is_empty() {
            return Some(parts.join(" "));
        }
    }
    receipt["arguments"]
        .as_str()
        .map(|raw| raw.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
}

fn stream_excerpt(stream: &Value) -> Option<&str> {
    stream["excerpt"]
        .as_str()
        .or_else(|| stream["text"].as_str())
        .or_else(|| stream.as_str())
        .filter(|text| !text.trim().is_empty())
}

fn is_command_tool(tool: &str, receipt: &Value) -> bool {
    matches!(
        tool,
        "command.local" | "command.run" | "host.command" | "host.start"
    ) || receipt["receipt"]
        .as_str()
        .is_some_and(|r| r.starts_with("command_run:"))
        || receipt["argv0"]
            .as_str()
            .is_some_and(|v| !v.trim().is_empty())
        || receipt["arguments"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        || receipt["exit_code"].is_i64()
        || stream_excerpt(&receipt["stdout"]).is_some()
        || stream_excerpt(&receipt["stderr"]).is_some()
}

const JSON_EXCERPT_CACHE_CAP: usize = 128;

fn fnv64_excerpt_key(trimmed_primary: &str, max_lines: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    for b in (max_lines as u64).to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    for b in (trimmed_primary.len() as u64).to_le_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    for &b in trimmed_primary.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h
}

type CachedJsonExcerpt = Option<(Vec<String>, bool)>;

struct JsonExcerptCache {
    map: std::collections::HashMap<u64, CachedJsonExcerpt>,
    order: std::collections::VecDeque<u64>,
}

impl JsonExcerptCache {
    fn new() -> Self {
        Self {
            map: std::collections::HashMap::with_capacity(JSON_EXCERPT_CACHE_CAP),
            order: std::collections::VecDeque::with_capacity(JSON_EXCERPT_CACHE_CAP),
        }
    }

    fn get(&self, key: u64) -> Option<CachedJsonExcerpt> {
        self.map.get(&key).cloned()
    }

    fn insert(&mut self, key: u64, value: CachedJsonExcerpt) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= JSON_EXCERPT_CACHE_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                self.map.clear();
                break;
            }
        }
        self.order.push_back(key);
        self.map.insert(key, value);
    }
}

thread_local! {
    static JSON_EXCERPT_CACHE: std::cell::RefCell<JsonExcerptCache> =
        std::cell::RefCell::new(JsonExcerptCache::new());
}

fn format_json_excerpt_cached(
    trimmed_primary: &str,
    max_lines: usize,
) -> Option<(Vec<String>, bool)> {
    let key = fnv64_excerpt_key(trimmed_primary, max_lines);
    if let Some(hit) = JSON_EXCERPT_CACHE.with(|c| c.borrow().get(key)) {
        return hit;
    }
    let formatted = serde_json::from_str::<Value>(trimmed_primary).ok().map(|v| {
        let pretty =
            serde_json::to_string_pretty(&v).unwrap_or_else(|_| trimmed_primary.to_owned());
        let mut out = Vec::with_capacity(max_lines);
        let mut more = false;
        for raw_line in pretty.lines() {
            let t = raw_line.trim_end();
            if t.trim().is_empty() {
                continue;
            }
            if out.len() == max_lines {
                more = true;
                break;
            }
            out.push(excerpt(t, 120));
        }
        (out, more)
    });
    JSON_EXCERPT_CACHE.with(|c| c.borrow_mut().insert(key, formatted.clone()));
    formatted
}

fn extract_output_excerpt(receipt: &Value, failed: bool) -> Option<OutputExcerpt> {
    let stdout = stream_excerpt(&receipt["stdout"]);
    let stderr = stream_excerpt(&receipt["stderr"]);
    let (is_stderr, primary) = if failed {
        stderr
            .map(|s| (true, s))
            .or_else(|| stdout.map(|s| (false, s)))?
    } else {
        stdout
            .map(|s| (false, s))
            .or_else(|| stderr.map(|s| (true, s)))?
    };
    let trimmed_primary = primary.trim();
    let (format, lines, truncated_lines) = if let Some((out, more)) =
        (trimmed_primary.starts_with('{') || trimmed_primary.starts_with('['))
            .then(|| format_json_excerpt_cached(trimmed_primary, 6))
            .flatten()
    {
        (ExcerptFormat::Json, out, more)
    } else if looks_like_diff_excerpt(primary) {
        let mut out = Vec::with_capacity(6);
        let mut more = false;
        for raw_line in primary.lines() {
            let t = raw_line.trim_end();
            if t.trim().is_empty() {
                continue;
            }
            if out.len() == 6 {
                more = true;
                break;
            }
            out.push(excerpt(t, 120));
        }
        (ExcerptFormat::Diff, out, more)
    } else {
        let mut out = Vec::with_capacity(2);
        let mut more = false;
        for raw_line in primary.lines() {
            let trimmed = raw_line.trim_end();
            if trimmed.trim().is_empty() {
                continue;
            }
            if out.len() == 2 {
                more = true;
                break;
            }
            out.push(excerpt(trimmed, 120));
        }
        (ExcerptFormat::Plain, out, more)
    };
    if lines.is_empty() {
        return None;
    }
    let hover = match (stdout, stderr) {
        (Some(out), Some(err)) => {
            if failed {
                format!(
                    "stderr:\n{}\n\nstdout:\n{}",
                    excerpt(err.trim(), 360),
                    excerpt(out.trim(), 240)
                )
            } else {
                format!(
                    "stdout:\n{}\n\nstderr:\n{}",
                    excerpt(out.trim(), 360),
                    excerpt(err.trim(), 240)
                )
            }
        }
        (None, Some(err)) => format!("stderr:\n{}", excerpt(err.trim(), 600)),
        (Some(out), None) => excerpt(out.trim(), 600),
        (None, None) => String::new(),
    };
    Some(OutputExcerpt {
        is_stderr,
        format,
        lines,
        truncated_lines,
        hover,
    })
}

impl CommandSummary {
    fn extract(tool: &str, receipt: &Value) -> Option<Self> {
        if !is_command_tool(tool, receipt) {
            return None;
        }
        let full_program = command_program(receipt);
        let program_base = full_program.map(|p| p.rsplit('/').next().unwrap_or(p));
        let args = command_arguments(receipt);
        let has_args = args.is_some();
        let command_line = match (program_base, full_program, args.as_deref()) {
            (Some(base), Some(full), Some(args)) => Some((
                excerpt(&format!("$ {base} {args}"), 140),
                excerpt(&format!("$ {full} {args}"), 400),
            )),
            (Some(base), Some(full), None) => Some((
                excerpt(&format!("$ {base}"), 140),
                excerpt(&format!("$ {full}"), 400),
            )),
            (_, _, Some(args)) => Some((
                excerpt(&format!("$ {args}"), 140),
                excerpt(&format!("$ {args}"), 400),
            )),
            _ => None,
        };
        let problem = receipt["problem"] == true;
        let missing = receipt["missing_outputs"].as_array().map_or(0, Vec::len);
        let exit_badge = if receipt["timed_out"] == true {
            Some((
                "✗ timeout".to_owned(),
                PEER_CONCERN_COLOR,
                "Command timed out".to_owned(),
            ))
        } else if receipt["cancelled"] == true {
            Some((
                "cancelled".to_owned(),
                theme::ACCENT,
                "Command cancelled".to_owned(),
            ))
        } else if receipt["process_started"] == false {
            Some((
                "✗ no start".to_owned(),
                PEER_CONCERN_COLOR,
                "Process did not start".to_owned(),
            ))
        } else if let Some(sig) = receipt["signal"].as_i64() {
            Some((
                format!("✗ sig {sig}"),
                PEER_CONCERN_COLOR,
                format!("Terminated by signal {sig}"),
            ))
        } else if let Some(code) = receipt["exit_code"].as_i64() {
            if code == 0 && !problem && missing == 0 {
                Some((
                    "✓ 0".to_owned(),
                    theme::GREEN,
                    "Exited with code 0".to_owned(),
                ))
            } else if code == 0 && missing > 0 {
                Some((
                    format!("✓ 0 · {missing} missing"),
                    theme::ACCENT,
                    format!(
                        "Exited with code 0 ({} missing)",
                        counted(missing as u64, "required output", "required outputs")
                    ),
                ))
            } else if code == 0 {
                Some((
                    "✓ 0".to_owned(),
                    theme::ACCENT,
                    "Exited with code 0 (check result)".to_owned(),
                ))
            } else {
                Some((
                    format!("✗ {code}"),
                    PEER_CONCERN_COLOR,
                    format!("Exited with code {code}"),
                ))
            }
        } else {
            None
        };
        let failed = problem
            || receipt["timed_out"] == true
            || receipt["process_started"] == false
            || receipt["signal"].is_i64()
            || receipt["exit_code"].as_i64().is_some_and(|c| c != 0);
        let output = extract_output_excerpt(receipt, failed);
        if command_line.is_none() && exit_badge.is_none() && output.is_none() {
            return None;
        }
        Some(Self {
            command_line,
            has_args,
            exit_badge,
            output,
            failed,
        })
    }

    fn show_snippet(&self, ui: &mut Ui, p: theme::Palette, show_program_without_args: bool) {
        let show_cmd = self.command_line.is_some()
            && (show_program_without_args || self.has_args || self.output.is_some());
        if !show_cmd && self.output.is_none() {
            return;
        }
        let is_err_output = self.output.as_ref().is_some_and(|o| o.is_stderr) && self.failed;
        let fill = if p.dark { p.plinth } else { p.canvas };
        let border = if is_err_output {
            p.ink(PEER_CONCERN_COLOR).gamma_multiply(0.35_f32)
        } else {
            p.border
        };
        ui.add_space(2.0_f32);
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(0.75_f32, border))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(7, 4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.5_f32;
                if show_cmd {
                    if let Some((cmd_line, cmd_hover)) = &self.command_line {
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(cmd_line)
                                    .monospace()
                                    .size(11.0_f32)
                                    .color(p.text),
                            )
                            .truncate(),
                        );
                        if !cmd_hover.is_empty() {
                            resp.on_hover_text(cmd_hover);
                        }
                    }
                }
                if let Some(output) = &self.output {
                    match output.format {
                        ExcerptFormat::Diff => {
                            for line in &output.lines {
                                let (color, strong) = if line.starts_with("diff --git ")
                                    || line.starts_with("+++ ")
                                    || line.starts_with("--- ")
                                {
                                    (p.text, true)
                                } else if line.starts_with("@@ ") {
                                    (p.ink(theme::BLUE), false)
                                } else if line.starts_with('+') {
                                    (p.ink(theme::GREEN), false)
                                } else if line.starts_with('-') {
                                    (p.ink(PEER_CONCERN_COLOR), false)
                                } else {
                                    (p.muted, false)
                                };
                                let rich = if strong {
                                    design::mono_bold(line, 10.5_f32).color(color)
                                } else {
                                    RichText::new(line)
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(color)
                                };
                                let resp = ui.add(egui::Label::new(rich).truncate());
                                if !output.hover.is_empty() {
                                    resp.on_hover_text(&output.hover);
                                }
                            }
                            if output.truncated_lines {
                                ui.label(
                                    RichText::new("… (diff excerpt)")
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(p.muted),
                                );
                            }
                        }
                        ExcerptFormat::Json => {
                            for line in &output.lines {
                                let job = colorize_json_line(line, p);
                                let resp = ui.add(egui::Label::new(job).truncate());
                                if !output.hover.is_empty() {
                                    resp.on_hover_text(&output.hover);
                                }
                            }
                            if output.truncated_lines {
                                ui.label(
                                    RichText::new("… (JSON excerpt)")
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(p.muted),
                                );
                            }
                        }
                        ExcerptFormat::Plain => {
                            let color = if output.is_stderr && self.failed {
                                p.ink(PEER_CONCERN_COLOR)
                            } else {
                                p.muted
                            };
                            for line in &output.lines {
                                let resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(color),
                                    )
                                    .truncate(),
                                );
                                if !output.hover.is_empty() {
                                    resp.on_hover_text(&output.hover);
                                }
                            }
                        }
                    }
                }
            });
    }
}

pub(super) fn show_command_snippet(
    ui: &mut Ui,
    tool: &str,
    receipt: &Value,
    p: theme::Palette,
    show_program_without_args: bool,
) {
    if let Some(summary) = CommandSummary::extract(tool, receipt) {
        summary.show_snippet(ui, p, show_program_without_args);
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
        "web.search" => "Web search",
        "web.browse" => "Web browser",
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

fn looks_like_diff_excerpt(text: &str) -> bool {
    if crate::desktop::renderers::diff::is_unified_diff(text) {
        return true;
    }
    let mut has_old = false;
    let mut has_new = false;
    let mut has_hunk = false;
    let mut plus_or_minus = 0usize;
    for raw in text.lines().take(24) {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("diff --git ") {
            return true;
        }
        if line.starts_with("--- ") {
            has_old = true;
        } else if line.starts_with("+++ ") {
            has_new = true;
        } else if line.starts_with("@@ ") && line.contains(" @@") {
            has_hunk = true;
        } else if (line.starts_with('+') && !line.starts_with("+++"))
            || (line.starts_with('-') && !line.starts_with("---"))
        {
            plus_or_minus += 1;
        }
    }
    (has_old && has_new) || (has_hunk && plus_or_minus > 0)
}

fn colorize_json_line(line: &str, p: theme::Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(10.5_f32);
    let append = |job: &mut egui::text::LayoutJob, text: &str, color: Color32| {
        if !text.is_empty() {
            job.append(
                text,
                0.0_f32,
                egui::TextFormat {
                    font_id: font.clone(),
                    color,
                    ..Default::default()
                },
            );
        }
    };

    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        let b = bytes[i];
        if b == b'"' {
            let start = i;
            i += 1;
            let mut escaped = false;
            while i < len {
                let c = bytes[i];
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let mut look = i;
            while look < len && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let is_key = look < len && bytes[look] == b':';
            let color = if is_key {
                p.ink(theme::BLUE)
            } else {
                p.ink(TEAL)
            };
            append(&mut job, &line[start..i], color);
        } else if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < len
                && matches!(
                    bytes[i],
                    b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                )
            {
                i += 1;
            }
            append(&mut job, &line[start..i], p.ink(theme::ACCENT));
        } else if line[i..].starts_with("true")
            || line[i..].starts_with("false")
            || line[i..].starts_with("null")
        {
            let kw_len = if line[i..].starts_with("false") { 5 } else { 4 };
            let after = bytes.get(i + kw_len).copied();
            if after.is_none_or(|c| !c.is_ascii_alphanumeric() && c != b'_') {
                append(&mut job, &line[i..i + kw_len], p.ink(PURPLE));
                i += kw_len;
            } else {
                append(&mut job, &line[i..i + 1], p.muted);
                i += 1;
            }
        } else {
            let start = i;
            let ch = line[i..].chars().next().unwrap_or(' ');
            i += ch.len_utf8();
            while i < len {
                let nb = bytes[i];
                if nb == b'"'
                    || nb.is_ascii_digit()
                    || (nb == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit())
                    || line[i..].starts_with("true")
                    || line[i..].starts_with("false")
                    || line[i..].starts_with("null")
                {
                    break;
                }
                let nch = line[i..].chars().next().unwrap_or(' ');
                i += nch.len_utf8();
            }
            append(&mut job, &line[start..i], p.muted);
        }
    }
    job
}
