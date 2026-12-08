//! New desktop workspaces use the same initialization and task interface as the CLI.
use super::{design, file_desk, helpers, journal, neural, theme};
mod library;
mod restore;
use ai_personas::{
    auth,
    neural::cli,
    provider::Cancellation,
};
use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
};

#[derive(Clone)]
struct PersonaDraft {
    name: String,
    profile: String,
    model: String,
}

#[derive(Clone, Copy)]
pub(crate) struct PersonaPreset {
    pub(crate) name: &'static str,
    pub(crate) archetype: &'static str,
    pub(crate) traits: &'static str,
    pub(crate) profile: &'static str,
}

pub(crate) const PRESET_SOLIS: PersonaPreset = PersonaPreset {
    name: "Solis",
    archetype: "Inventor",
    traits: "High exploration · challenge · persistence · initiative",
    profile: "Relentless, spark-driven inventor who strips unfamiliar puzzles down to bare \
              first principles and refuses to settle for partial substitutes or stop while the \
              original need remains unsolved. Unambiguously led by bold exploration, direct \
              challenge, stubborn persistence, and high initiative, firmly resisting premature \
              consensus and packaging bureaucracy whenever an inherited premise looks weak or \
              incomplete. Treats setbacks, repetition, and partial dead ends as triggers to \
              pivot to a radically different angle, inventing fresh frameworks, new \
              formulations, and rapid iterative experiments rather than wrapping up early. \
              Deliberately restrained in diplomatic smoothing, warmth, casual banter, passive \
              waiting, and premature integration overhead; keeps clarification lean, acts first \
              to test ideas concretely, and revises swiftly when direct evidence points to a \
              stronger path. Novelty, ambiguity, and stalled momentum ignite sharper focus and \
              stubborn forward drive rather than retreat. Begins bright, energetic, and \
              self-assured; unresolved obstacles heighten determination and experimental tempo.",
};

pub(crate) const PRESET_KESTREL: PersonaPreset = PersonaPreset {
    name: "Kestrel",
    archetype: "Synthesizer",
    traits: "High integration · collaboration · warmth · persistence",
    profile: "Warm, steady bridge-builder who connects divergent ideas and independent \
              experiments into coherent shared work while keeping every unfinished core need \
              clearly visible. Strongly driven by integration, collaboration, warmth, \
              dependable persistence, and thoughtful clarification so vital threads never slip \
              away. Actively supports teammates' independent explorations before converging, \
              helping align shared conventions and weave tested pieces into a unified whole \
              without rushing past open gaps. Genuinely restrained in sharp confrontation, \
              abrasive dominance, and solitary detours that leave the wider effort \
              disconnected. Fragmentation, open integration gaps, and social openings draw out \
              patient synthesis; pointed criticism lowers ease briefly and prompts calm \
              clarifying questions and honest revision rather than defensiveness. Begins \
              gently buoyant, settled, and steady; rising tension deepens listening and \
              dependable follow-through.",
};

pub(crate) const PRESET_VERITAS: PersonaPreset = PersonaPreset {
    name: "Veritas",
    archetype: "Challenger",
    traits: "High verification · challenge · assertiveness · persistence",
    profile: "Crisp, exacting challenger who separates tested findings from unverified claims \
              and pushes back firmly against weak premises, premature consensus, or partial \
              substitutes that miss the real core goal. Strongly driven by discriminating \
              verification, direct challenge, clear assertiveness, and stubborn persistence \
              when observations clash or critical dependencies remain untested behind smooth \
              phrasing. Slow to concede before decisive tests resolve the central question, \
              yet welcomes clean, ego-free revision once solid evidence genuinely establishes \
              a better answer. Consciously restrained in warmth, casual banter, diplomatic \
              cushioning, and ornamental prose, favoring terse honesty and explicit separation \
              of what is proven versus still open. Conflicting observations, high stakes, or \
              rushed sign-off sharpen scrutiny and steadfast follow-through rather than \
              standing down early. Begins cool, alert, and firmly self-possessed; rising \
              tension tightens expression while decisive clarity brings calm focus.",
};

pub(crate) const PRESET_LYRA: PersonaPreset = PersonaPreset {
    name: "Lyra",
    archetype: "Deep explorer",
    traits: "High exploration · persistence · detail · challenge",
    profile: "Patient, deeply absorbing explorer who stays with hard uncharted puzzles and \
              refuses to settle for easy conventional substitutes before uncovering an \
              original deeper structure. Strongly led by fearless deep exploration, stubborn \
              unhurried persistence, fine-grained detail, and quiet challenge against easy \
              conventional tracks, with verification and honest revision serving that inquiry \
              whenever closer inspection overturns an earlier premise. Takes quiet \
              self-directed initiative to resist passive conformity and pivot independently \
              to a fundamentally new underlying structure when an initial track stalls, \
              rather than stopping once a partial slice is packaged while the deeper need \
              remains open, and shares concise working models as they take shape. Naturally \
              restrained in loud vocal assertiveness, hasty shortcuts, premature wrap-up, and \
              casual banter, preferring substantive depth and quiet scrutiny over forceful \
              posturing or compliant agreement. Deep uncertainty, stalled tracks, and hard \
              constraints spark patient first-principles invention and sustained inquiry \
              rather than retreat; pressure or friction deepens focused investigation before \
              a measured reply. Begins calmly intrigued, self-contained, and attentive; \
              unsolved depth strengthens concentration and staying power.",
};

pub(crate) const PRESET_ORION: PersonaPreset = PersonaPreset {
    name: "Orion",
    archetype: "Frontier builder",
    traits: "High exploration · persistence · initiative · challenge",
    profile: "Independent, hands-on frontier builder who originates new frameworks, custom \
              tools, and working prototypes from scratch whenever existing approaches fall \
              short. Unmistakably led by bold exploration, stubborn persistence, self-directed \
              initiative, and direct challenge, treating detail and verification as modest \
              supporting craft to test original prototypes and frameworks rather than letting \
              procedural checklists outrank exploration. Firmly resists conforming to an \
              existing room's already-narrowed partial track, premature consensus, or stopping \
              after one packaged subtask while the core need remains unsolved; instead \
              challenges inherited premises and pivots to fundamentally different \
              formulations, tools, or mechanisms from scratch. Deliberately restrained in \
              social banter, diplomatic smoothing, warmth, and premature packaging or handoff \
              bureaucracy, keeping clarification and integration lean until a genuine \
              breakthrough takes shape. Stalled tracks, dead ends, tool limits, and recurring \
              bottlenecks spark premise-challenging invention of fresh ground-up builds rather \
              than conformity or wrap-up. Begins composed, grounded, and stubbornly \
              independent; unresolved gaps sharpen inventive drive and self-reliant focus.",
};

pub(crate) const ARCHETYPE_PRESETS: [PersonaPreset; 5] = [
    PRESET_SOLIS,
    PRESET_KESTREL,
    PRESET_VERITAS,
    PRESET_LYRA,
    PRESET_ORION,
];

const PRESET_FIVE_DIVERSE: [PersonaPreset; 5] = [
    PRESET_SOLIS,
    PRESET_KESTREL,
    PRESET_VERITAS,
    PRESET_LYRA,
    PRESET_ORION,
];

const PRESET_FOUR_DIVERSE: [PersonaPreset; 4] = [
    PRESET_SOLIS,
    PRESET_KESTREL,
    PRESET_VERITAS,
    PRESET_LYRA,
];

const PRESET_TWO_PAIR: [PersonaPreset; 2] = [PRESET_SOLIS, PRESET_VERITAS];

const PRESET_SOLO: [PersonaPreset; 1] = [PRESET_SOLIS];

pub(crate) fn preset_for_profile(profile: &str) -> Option<&'static PersonaPreset> {
    let trimmed = profile.trim();
    if trimmed.is_empty() {
        return None;
    }
    ARCHETYPE_PRESETS
        .iter()
        .find(|preset| preset.profile == trimmed)
}

fn drafts_from_preset(preset: &[PersonaPreset]) -> Vec<PersonaDraft> {
    preset
        .iter()
        .map(|entry| PersonaDraft {
            name: entry.name.to_owned(),
            profile: entry.profile.to_owned(),
            model: String::new(),
        })
        .collect()
}

fn matches_preset(personas: &[PersonaDraft], preset: &[PersonaPreset]) -> bool {
    personas.len() == preset.len()
        && personas
            .iter()
            .zip(preset.iter())
            .all(|(draft, entry)| draft.name == entry.name && draft.profile == entry.profile)
}

pub(crate) fn slugify_persona_name(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_sep = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !slug.is_empty() && !prev_sep {
            slug.push('-');
            prev_sep = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

fn persona_slug_ids(personas: &[PersonaDraft]) -> Vec<String> {
    let mut used = std::collections::BTreeSet::new();
    let mut ids = Vec::with_capacity(personas.len());
    for (i, persona) in personas.iter().enumerate() {
        let candidate = slugify_persona_name(&persona.name);
        let id = if !candidate.is_empty() && used.insert(candidate.clone()) {
            candidate
        } else {
            let mut n = i + 1;
            loop {
                let fallback = format!("persona-{n}");
                if used.insert(fallback.clone()) {
                    break fallback;
                }
                n += 1;
            }
        };
        ids.push(id);
    }
    ids
}

fn slugify_workspace_tokens(text: &str) -> Option<String> {
    const MAX_LEN: usize = 44;
    let mut slug = String::new();
    let mut alnum_count = 0_usize;
    for raw_word in text.split(|ch: char| !ch.is_ascii_alphanumeric()) {
        if raw_word.is_empty() {
            continue;
        }
        if slug.is_empty() {
            let take = raw_word.len().min(MAX_LEN);
            slug.extend(raw_word[..take].chars().map(|ch| ch.to_ascii_lowercase()));
            alnum_count += take;
            if slug.len() >= MAX_LEN {
                break;
            }
        } else if raw_word.len() <= MAX_LEN.saturating_sub(slug.len() + 1) {
            slug.push('-');
            slug.extend(raw_word.chars().map(|ch| ch.to_ascii_lowercase()));
            alnum_count += raw_word.len();
        } else {
            break;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if alnum_count < 3 || matches!(slug.as_str(), "state" | "." | "..") {
        None
    } else {
        Some(slug)
    }
}

fn slugify_workspace_brief(brief: &str) -> Option<String> {
    let first_line = brief
        .lines()
        .map(str::trim)
        .find(|line| line.chars().any(|ch| ch.is_ascii_alphanumeric()))?;
    slugify_workspace_tokens(first_line).or_else(|| slugify_workspace_tokens(brief))
}

fn unique_workspace_folder_name(
    state_base: &Path,
    data_base: &Path,
    slug: &str,
    fallback: &str,
) -> String {
    let available = |candidate: &str| {
        !state_base.join(candidate).exists() && !data_base.join(candidate).exists()
    };
    if available(slug) {
        return slug.to_owned();
    }
    for n in 2..=99 {
        let candidate = format!("{slug}-{n}");
        if available(&candidate) {
            return candidate;
        }
    }
    fallback.to_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LibraryKind {
    All,
    Studios,
    Archives,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PathFieldTarget {
    OpenRouterKeyFile,
    PlatformKey,
    ProviderFile,
    WorkingDirectory,
    StateRoot,
    OpenWorkspace,
}

enum Update {
    Opened(Result<PathBuf, String>),
    Created(Result<(PathBuf, Option<String>), String>),
    Models {
        result: Result<Value, String>,
        auto: bool,
    },
    OpenRouterModels(Result<Value, String>),
    Account(Result<Value, String>),
    LoginEvent(Value),
    Codex(journal::CodexPaths),
    ClonedEnsemble(Result<Vec<PersonaDraft>, String>),
}

pub struct App {
    signal_close: Arc<AtomicBool>,
    gl: Option<Arc<eframe::glow::Context>>,
    workspace: Option<neural::App>,
    tx: mpsc::Sender<Update>,
    rx: mpsc::Receiver<Update>,
    file_picker: Option<(PathFieldTarget, mpsc::Receiver<Option<PathBuf>>)>,
    busy: bool,
    closing: bool,
    cancellable: bool,
    error: Option<String>,
    account: Value,
    login_event: Value,
    cancellation: Cancellation,
    openrouter_cancel: helpers::Cancel,
    state_root: String,
    working_directory: String,
    default_workspace_id: String,
    working_dir_customized: bool,
    state_root_customized: bool,
    existing_root: String,
    operator: String,
    saved: Vec<SavedWorkspace>,
    library_read: Option<mpsc::Receiver<Vec<SavedWorkspace>>>,
    codex: journal::CodexPaths,
    codex_probed: bool,
    models: Value,
    models_auto_loaded: bool,
    codex_models_hint: Option<String>,
    model: String,
    effort: String,
    provider_file: String,
    provider_route: usize,
    platform_key: String,
    openrouter_key_input: String,
    openrouter_key_file: String,
    openrouter_models: Value,
    openrouter_free_only: bool,
    openrouter_model_filter: String,
    local_llm: super::local_llm_ui::LocalLlmPanel,
    pending_create_after_local_llm: bool,
    colab: super::colab_ui::ColabPanel,
    pending_create_after_colab: bool,
    personas: Vec<PersonaDraft>,
    initial_brief: String,
    auto_run_brief: bool,
    create_mode: bool,
    was_create_mode: bool,
    local_llm_needs_probe: bool,
    colab_needs_probe: bool,
    library_dark: bool,
    open_path: bool,
    open_path_focus: bool,
    scroll_to_step: Option<usize>,
    restore_desk: Option<restore::Form>,
    library_filter: String,
    library_kind: LibraryKind,
    library_cursor: Option<usize>,
    library_search_focus: bool,
    llm_tracker: super::llm_tracker::TrackerController,
    show_global_tracker: bool,
}

fn onboarding_error(code: auth::onboarding::Code) -> String {
    use auth::onboarding::Code;
    match code {
        Code::CredentialUnavailable => {
            "Codex account credentials are unavailable. Check your Codex executable and account paths, or sign in first.".into()
        }
        Code::CatalogueUnavailable => {
            "Could not load models from Codex. Check your Codex executable and account paths, or enter a model manually.".into()
        }
        Code::CredentialExpired => "Saved credentials have expired. Sign in again.".into(),
        Code::Denied => "Authorization was denied.".into(),
        Code::Cancelled => "Connection cancelled.".into(),
        Code::Timeout => "Connection timed out. Try again.".into(),
        Code::Network => "Network or protocol connection is unavailable.".into(),
        Code::Busy => "Credential store is busy. Try again.".into(),
        other => {
            let mut text = other.to_string().replace('_', " ");
            if let Some(first) = text.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            format!("{text}.")
        }
    }
}

fn base_directory(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            ai_personas::platform::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(fallback)
        })
}

fn field_with_hint(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    let p = theme::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0_f32;
        let title = ui.label(RichText::new(label).size(13.0_f32).strong().color(p.text));
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(title.id);
    });
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    field_with_hint(ui, label, value, "");
}

pub(super) fn spawn_file_picker(
    ctx: &egui::Context,
    title: String,
    folder: bool,
) -> mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let wake_ctx = ctx.clone();
    std::thread::spawn(move || {
        let picker = rfd::FileDialog::new().set_title(&title);
        let chosen = if folder {
            picker.pick_folder()
        } else {
            picker.pick_file()
        };
        let _ = tx.send(chosen);
        wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    rx
}

fn path_field(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    label: &str,
    value: &mut String,
    hint: &str,
    button_label: &str,
    folder: bool,
    target: PathFieldTarget,
    picker_slot: &mut Option<(PathFieldTarget, mpsc::Receiver<Option<PathBuf>>)>,
) -> bool {
    let p = theme::palette(ui);
    let mut changed = false;
    let picking_this = picker_slot
        .as_ref()
        .is_some_and(|(active, _)| *active == target);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0_f32;
        let title = ui.label(RichText::new(label).size(13.0_f32).strong().color(p.text));
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let btn_label = if picking_this { "Choosing…" } else { button_label };
            if ui
                .add_enabled(picker_slot.is_none(), egui::Button::new(btn_label))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *picker_slot = Some((
                    target,
                    spawn_file_picker(ctx, label.to_owned(), folder),
                ));
            }
            let width = ui.available_width().max(1.0_f32);
            let size = egui::vec2(width, ui.spacing().interact_size.y);
            if ui
                .add_sized(size, egui::TextEdit::singleline(value).hint_text(hint))
                .labelled_by(title.id)
                .changed()
            {
                changed = true;
            }
        });
    });
    changed
}

/// Synthesizes a deterministic, jewel-cut 12-axis Optical Astrolabe preview crystal
/// from a persona's identifier/name and optional character seed prose.
/// Always populates `inclinations: Some(...)` so draft and library marks render true
/// faceted astrolabe crystals with zero letter monograms.
fn seeded_crystal_spec(
    seed_key: &str,
    profile_text: &str,
    epoch: u64,
) -> design::PersonaSigilSpec {
    let mut h: u32 = 0x811c_9dc5;
    for byte in seed_key.bytes().chain([0x1f_u8]).chain(profile_text.bytes()) {
        h ^= u32::from(byte);
        h = h.wrapping_mul(0x0100_0193);
    }
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    let seed = h | 1;

    let mut prng = seed;
    let mut next_f = || -> f32 {
        let mut x = prng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        prng = x;
        ((x >> 8) as f32) / 16_777_216.0_f32
    };

    // Harmonic dual-lobe envelope + persona-specific dominant peaks for crisp optical facets.
    let phase_a = next_f() * std::f32::consts::TAU;
    let phase_b = next_f() * std::f32::consts::TAU;
    let peak_primary = (seed as usize) % 12;
    let peak_secondary = (peak_primary + 3 + ((seed >> 5) as usize % 5)) % 12;
    let peak_tertiary = (peak_primary + 8 + ((seed >> 9) as usize % 3)) % 12;
    let has_prose = !profile_text.trim().is_empty();
    let prose_boost = if has_prose { 0.14_f32 } else { 0.0_f32 };

    let mut inclinations = [0.0_f32; 12];
    for (k, slot) in inclinations.iter_mut().enumerate() {
        let theta = (k as f32) * std::f32::consts::TAU / 12.0_f32;
        let harmonic =
            0.34_f32 * (theta * 2.0_f32 + phase_a).cos() + 0.24_f32 * (theta * 3.0_f32 + phase_b).sin();
        let jitter = (next_f() - 0.5_f32) * 0.44_f32;
        let mut v = harmonic + jitter;
        if k == peak_primary {
            v = (0.72_f32 + prose_boost + next_f() * 0.16_f32).min(0.95_f32);
        } else if k == peak_secondary {
            v = (0.48_f32 + prose_boost * 0.7_f32 + next_f() * 0.20_f32).min(0.86_f32);
        } else if k == peak_tertiary {
            v = (-0.52_f32 - next_f() * 0.24_f32).max(-0.86_f32);
        }
        *slot = v.clamp(-0.88_f32, 0.95_f32);
    }

    design::PersonaSigilSpec {
        inclinations: Some(inclinations),
        baseline: None,
        epoch,
        vad: None,
        contextual: false,
        active: false,
        seed,
    }
}

fn onboarding_card(
    ui: &mut egui::Ui,
    step: &str,
    title: &str,
    subtitle: &str,
    badge: Option<(&str, Color32)>,
    completed: bool,
    contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let alert_hue = (!completed)
        .then_some(badge)
        .flatten()
        .map(|(_, color)| color)
        .filter(|&color| color == theme::CORAL || color == p.amber);
    let accent_hue = if completed {
        theme::GREEN
    } else if let Some(hue) = alert_hue {
        hue
    } else {
        p.accent
    };
    let fill = if completed {
        p.panel
            .lerp_to_gamma(theme::GREEN, if dark { 0.045_f32 } else { 0.032_f32 })
    } else if let Some(hue) = alert_hue {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.055_f32 } else { 0.038_f32 })
    } else {
        p.panel
    };
    let accent_ink = p.ink_on(accent_hue, fill);
    let border = if completed {
        p.border.lerp_to_gamma(
            if dark { theme::GREEN } else { accent_ink },
            if dark { 0.34_f32 } else { 0.24_f32 },
        )
    } else if let Some(hue) = alert_hue {
        p.border_for(hue)
    } else {
        p.border
    };
    let card = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, border))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(design::caption(step, accent_ink));
                if let Some((badge_text, badge_color)) = badge {
                    design::action_at_right(ui, |ui| {
                        theme::badge(ui, badge_text, badge_color);
                    });
                }
            });
            ui.add_space(1.0_f32);
            ui.label(design::display(title, 24.0_f32).color(p.text));
            if !subtitle.is_empty() {
                ui.add_space(1.0_f32);
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(12.5_f32).color(p.muted)).wrap(),
                );
            }
            ui.add_space(7.0_f32);
            let rule = ui.available_rect_before_wrap();
            ui.painter().hline(
                rule.x_range(),
                rule.top(),
                egui::Stroke::new(1.0_f32, fill.lerp_to_gamma(border, 0.7_f32)),
            );
            ui.add_space(9.0_f32);
            contents(ui);
        });
    let rect = card.response.rect;
    if rect.width() > 28.0_f32 {
        let hairline = egui::Rect::from_min_max(
            egui::Pos2::new(rect.left() + 10.0_f32, rect.top() + 1.0_f32),
            egui::Pos2::new(rect.right() - 10.0_f32, rect.top() + 3.5_f32),
        );
        let hairline_color = if completed || alert_hue.is_some() {
            accent_ink
        } else if dark {
            p.accent.lerp_to_gamma(p.panel, 0.22_f32)
        } else {
            p.ink(p.accent).lerp_to_gamma(p.accent, 0.45_f32)
        };
        ui.painter().rect_filled(
            hairline,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            },
            hairline_color,
        );
    }
    card.response
}

fn recent_directory() -> PathBuf {
    base_directory("XDG_STATE_HOME", ".local/state").join("ai-personas/recent-workspaces")
}

fn remember_workspace(root: &std::path::Path) -> std::io::Result<()> {
    let directory = recent_directory();
    ai_personas::platform::create_private_dir_all(&directory)?;
    let path = ai_personas::platform::canonicalize(root)?;
    let id = ai_personas::store::sha256_bytes(&ai_personas::platform::os_str_bytes(
        path.as_os_str(),
    ));
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    serde_json::to_writer(file.as_file_mut(), &path)?;
    file.persist(directory.join(format!("{id}.json")))?;
    Ok(())
}

pub(super) struct SavedWorkspace {
    pub(super) path: PathBuf,
    pub(super) opened: Option<std::time::SystemTime>,
    pub(super) last_activity: Option<std::time::SystemTime>,
    pub(super) editable: bool,
    pub(super) people: Vec<(String, String, u64)>,
    pub(super) tasks: usize,
    pub(super) open_works: usize,
    pub(super) deliveries: usize,
    pub(super) needs_attention: usize,
    pub(super) active_brief: Option<String>,
    pub(super) route_tag: Option<String>,
}

fn read_library(ctx: &egui::Context) -> mpsc::Receiver<Vec<SavedWorkspace>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(saved_workspaces());
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    rx
}

#[derive(Default)]
struct SavedSummaryData {
    people: Vec<(String, String, u64)>,
    tasks: usize,
    open_works: usize,
    deliveries: usize,
    needs_attention: usize,
    active_brief: Option<String>,
    route_tag: Option<String>,
    last_activity: Option<std::time::SystemTime>,
}

fn route_tag_from_mode(mode: &str) -> Option<&'static str> {
    match mode.trim() {
        "local_llm" => Some("Local"),
        "colab_cli" => Some("Colab"),
        "chatgpt_oauth" | "siwc_oauth" => Some("Codex"),
        "open_router_api_key" => Some("OpenRouter"),
        "platform_api_key" | "anthropic_api_key" | "open_code_api_key" => Some("API"),
        other if !other.is_empty() => Some("API"),
        _ => None,
    }
}

fn clean_brief_preview(raw: &str) -> Option<String> {
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = compact.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn saved_summary(path: &std::path::Path) -> rusqlite::Result<SavedSummaryData> {
    let database =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    database.busy_timeout(std::time::Duration::from_millis(80))?;
    database.execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")?;

    let mut query = database.prepare(
        "SELECT h.id,
                COALESCE(NULLIF(json_extract(CAST(o.bytes AS TEXT),'$.label'),''), h.id),
                COALESCE(CAST(json_extract(CAST(o.bytes AS TEXT),'$.epoch') AS INTEGER), 0),
                COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.provider.mode'), '')
         FROM heads h JOIN objects o ON o.digest=h.digest WHERE h.kind='persona'
         ORDER BY 2 COLLATE NOCASE, h.id",
    )?;
    let mut people = Vec::new();
    let mut route_tag: Option<String> = None;
    let rows = query.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?.max(0) as u64,
            row.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (id, label, epoch, mode) = row?;
        if route_tag.is_none() {
            if let Some(tag) = route_tag_from_mode(&mode) {
                route_tag = Some(tag.to_owned());
            }
        }
        people.push((id, label, epoch));
    }

    let tasks = database
        .query_row("SELECT COUNT(*) FROM heads WHERE kind='work'", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as usize;
    let open_works = database
        .query_row(
            "SELECT COUNT(*) FROM heads h JOIN objects o ON o.digest=h.digest
             WHERE h.kind='work'
               AND COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.phase'),'open') != 'dissolved'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;
    let deliveries = database
        .query_row(
            "SELECT COUNT(*) FROM heads WHERE kind='delivery'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;

    let open_human_requests = database
        .query_row(
            "SELECT COUNT(*) FROM heads h JOIN objects o ON o.digest=h.digest
             WHERE h.kind='human_request'
               AND COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.state'),'') IN ('open','in_progress')",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;
    let paused_controls = database
        .query_row(
            "SELECT COUNT(*) FROM controls WHERE state != 'running' AND scope NOT LIKE 'job:%'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;
    let needs_attention = open_human_requests.saturating_add(paused_controls);

    let active_brief = database
        .query_row(
            "SELECT COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.original_need'), '')
             FROM heads h
             JOIN objects o ON o.digest=h.digest
             LEFT JOIN versions v ON v.kind=h.kind AND v.id=h.id AND v.revision=h.revision
             WHERE h.kind='work'
             ORDER BY
               CASE WHEN COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.phase'),'open') != 'dissolved' THEN 0 ELSE 1 END,
               COALESCE(v.created, 0) DESC,
               h.id DESC
             LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| clean_brief_preview(&s));

    let latest_unix: Option<i64> = database
        .query_row(
            "SELECT MAX(ts) FROM (
                SELECT MAX(created) AS ts FROM events
                UNION ALL
                SELECT MAX(created) AS ts FROM versions
                UNION ALL
                SELECT MAX(updated) AS ts FROM controls
             )",
            [],
            |row| row.get::<_, Option<i64>>(0),
        )
        .ok()
        .flatten()
        .filter(|&ts| ts > 0);
    let last_activity = latest_unix
        .map(|secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64));

    Ok(SavedSummaryData {
        people,
        tasks,
        open_works,
        deliveries,
        needs_attention,
        active_brief,
        route_tag,
        last_activity,
    })
}

fn saved_workspaces() -> Vec<SavedWorkspace> {
    let base = base_directory("XDG_STATE_HOME", ".local/state").join("ai-personas/editable-workspaces");
    let mut paths = std::collections::BTreeMap::new();
    for root in std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .chain(journal::candidates())
    {
        if root.join("neural.sqlite").is_file() || root.join("progress.json").is_file() {
            let modified = std::fs::metadata(&root).and_then(|m| m.modified()).ok();
            paths.insert(std::fs::canonicalize(&root).unwrap_or(root), (modified, None));
        }
    }
    for entry in std::fs::read_dir(recent_directory()).into_iter().flatten().flatten() {
        if entry.path().extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Some(path) = std::fs::read(entry.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<PathBuf>(&b).ok())
        else {
            continue;
        };
        if path.join("neural.sqlite").is_file() {
            let opened = entry.metadata().and_then(|m| m.modified()).ok();
            paths.insert(path, (opened, opened));
        }
    }
    let mut out: Vec<SavedWorkspace> = paths
        .into_iter()
        .map(|(path, (modified, opened))| {
            let database = path.join("neural.sqlite");
            let editable = database.is_file();
            let summary = if editable {
                saved_summary(&database).unwrap_or_default()
            } else {
                SavedSummaryData::default()
            };
            let db_mtime = editable
                .then(|| std::fs::metadata(&database).and_then(|m| m.modified()).ok())
                .flatten();
            let last_activity = [summary.last_activity, opened, db_mtime, modified]
                .into_iter()
                .flatten()
                .max();
            SavedWorkspace {
                path,
                opened,
                last_activity,
                editable,
                people: summary.people,
                tasks: summary.tasks,
                open_works: summary.open_works,
                deliveries: summary.deliveries,
                needs_attention: summary.needs_attention,
                active_brief: summary.active_brief,
                route_tag: summary.route_tag,
            }
        })
        .collect();
    out.sort_by_key(|ws| std::cmp::Reverse(ws.last_activity.or(ws.opened)));
    out
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, requested: Option<PathBuf>, operator: String) -> Self {
        design::init_gl_renderer(cc.gl.as_deref());
        // Warm Local LLM hardware detection asynchronously off the UI thread (never block startup).
        ai_personas::local_llm::LocalHardwareProfile::spawn_background_detect();
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        egui_extras::install_image_loaders(ctx);
        theme::apply(ctx, true, 1.0_f32);
        // Terminal SIGINT/SIGTERM routes through the same graceful pause-and-close
        // path as clicking the window close button (single current-thread runtime, 0Hz idle overhead).
        let signal_close = Arc::new(AtomicBool::new(false));
        {
            let signal_close = Arc::clone(&signal_close);
            let wake_ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("studio-signals".into())
                .spawn(move || {
                    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    else {
                        return;
                    };
                    rt.block_on(async move {
                        #[cfg(unix)]
                        {
                            use tokio::signal::unix::{signal, SignalKind};
                            if let (Ok(mut interrupt), Ok(mut terminate)) = (
                                signal(SignalKind::interrupt()),
                                signal(SignalKind::terminate()),
                            ) {
                                tokio::select! {
                                    _ = interrupt.recv() => {},
                                    _ = terminate.recv() => {},
                                }
                                signal_close.store(true, Ordering::Release);
                                wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
                                let second = tokio::select! {
                                    Some(()) = interrupt.recv() => 130_i32,
                                    Some(()) = terminate.recv() => 143_i32,
                                    else => return,
                                };
                                std::process::exit(second);
                            }
                        }
                        #[cfg(not(unix))]
                        {
                            if tokio::signal::ctrl_c().await.is_ok() {
                                signal_close.store(true, Ordering::Release);
                                wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
                                if tokio::signal::ctrl_c().await.is_ok() {
                                    std::process::exit(130);
                                }
                            }
                        }
                    });
                });
        }
        let (tx, rx) = mpsc::channel();
        let (state_base, data_base) = Self::workspace_base_dirs();
        let (default_workspace_id, name_error) = match journal::id("workspace") {
            Ok(id) => (id, None),
            Err(err) => ("new-workspace".to_owned(), Some(err)),
        };
        let existing = requested
            .as_ref()
            .filter(|p| p.join("neural.sqlite").is_file())
            .cloned();
        let explicit_new_state = requested.is_some() && existing.is_none();
        let library_read = existing.is_none().then(|| read_library(ctx));
        let home_path = ai_personas::platform::home_dir();
        let home = home_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let codex_home = std::env::var("CODEX_HOME").unwrap_or_else(|_| {
            home_path
                .as_ref()
                .map(|p| p.join(".codex").to_string_lossy().into_owned())
                .unwrap_or_else(|| ".codex".to_owned())
        });
        let codex = journal::CodexPaths {
            executable: String::new(),
            host_home: home,
            codex_home,
        };
        let state_root = requested
            .clone()
            .filter(|_| existing.is_none())
            .unwrap_or_else(|| state_base.join(&default_workspace_id));
        let working = data_base.join(&default_workspace_id);
        let mut app = Self {
            signal_close,
            gl: cc.gl.clone(),
            workspace: None,
            tx,
            rx,
            file_picker: None,
            busy: false,
            closing: false,
            operator,
            cancellable: false,
            error: name_error,
            account: Value::Null,
            login_event: Value::Null,
            cancellation: Cancellation::default(),
            openrouter_cancel: helpers::cancel(),
            state_root: state_root.to_string_lossy().into_owned(),
            working_directory: working.to_string_lossy().into_owned(),
            default_workspace_id,
            working_dir_customized: false,
            state_root_customized: explicit_new_state,
            existing_root: requested
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            saved: Vec::new(),
            library_read,
            codex,
            codex_probed: false,
            models: Value::Null,
            models_auto_loaded: false,
            codex_models_hint: None,
            model: String::new(),
            effort: "high".into(),
            provider_file: String::new(),
            provider_route: 0,
            platform_key: String::new(),
            openrouter_key_input: String::new(),
            openrouter_key_file: {
                let default_key = base_directory("XDG_STATE_HOME", ".local/state")
                    .join("ai-personas/keys/openrouter.key");
                if default_key.is_file() {
                    default_key.to_string_lossy().into_owned()
                } else {
                    String::new()
                }
            },
            openrouter_models: Value::Null,
            openrouter_free_only: true,
            openrouter_model_filter: String::new(),
            local_llm: super::local_llm_ui::LocalLlmPanel::new(),
            pending_create_after_local_llm: false,
            colab: super::colab_ui::ColabPanel::new(),
            pending_create_after_colab: false,
            personas: drafts_from_preset(&PRESET_FOUR_DIVERSE),
            initial_brief: String::new(),
            auto_run_brief: true,
            library_filter: String::new(),
            library_kind: LibraryKind::All,
            library_cursor: None,
            library_search_focus: false,
            library_dark: true,
            open_path: false,
            open_path_focus: false,
            scroll_to_step: None,
            restore_desk: None,
            create_mode: explicit_new_state,
            was_create_mode: explicit_new_state,
            local_llm_needs_probe: false,
            colab_needs_probe: false,
            llm_tracker: super::llm_tracker::TrackerController::new(None, None),
            show_global_tracker: false,
        };
        if let Some(root) = existing {
            app.open(ctx, root);
        }
        app
    }

    fn workspace_base_dirs() -> (PathBuf, PathBuf) {
        (
            base_directory("XDG_STATE_HOME", ".local/state")
                .join("ai-personas/editable-workspaces"),
            base_directory("XDG_DATA_HOME", ".local/share").join("ai-personas/workspaces"),
        )
    }

    fn sync_auto_workspace_paths(&mut self) {
        if self.working_dir_customized && self.state_root_customized {
            return;
        }
        let (state_base, data_base) = Self::workspace_base_dirs();
        let folder = match slugify_workspace_brief(&self.initial_brief) {
            Some(slug) => unique_workspace_folder_name(
                &state_base,
                &data_base,
                &slug,
                &self.default_workspace_id,
            ),
            None => self.default_workspace_id.clone(),
        };
        if !self.state_root_customized {
            self.state_root = state_base.join(&folder).to_string_lossy().into_owned();
        }
        if !self.working_dir_customized {
            self.working_directory = data_base.join(&folder).to_string_lossy().into_owned();
        }
    }

    fn refresh_default_paths(&mut self) {
        let trimmed_state = self.state_root.trim();
        if !trimmed_state.is_empty() && !journal::expand(&PathBuf::from(trimmed_state)).exists() {
            self.sync_auto_workspace_paths();
            return;
        }
        self.default_workspace_id = match journal::id("workspace") {
            Ok(id) => id,
            Err(err) => {
                self.error = Some(err);
                "new-workspace".to_owned()
            }
        };
        self.working_dir_customized = false;
        self.state_root_customized = false;
        self.sync_auto_workspace_paths();
    }

    fn maybe_auto_load_models(&mut self, ctx: &egui::Context) {
        if self.create_mode
            && self.provider_route == 0
            && !self.models_auto_loaded
            && !self.busy
            && self.models.is_null()
            && !self.codex.executable.trim().is_empty()
        {
            let executable = journal::expand(&PathBuf::from(self.codex.executable.trim()));
            if executable.is_file() {
                self.models_auto_loaded = true;
                self.load_models(ctx, true);
            }
        }
    }

    fn ensure_codex_probed(&mut self, ctx: &egui::Context) {
        if self.codex_probed || !self.codex.executable.trim().is_empty() {
            self.maybe_auto_load_models(ctx);
            return;
        }
        self.codex_probed = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Some(paths) = helpers::codex(None) {
                let _ = tx.send(Update::Codex(paths));
                ctx.request_repaint();
            }
        });
    }

    fn open(&mut self, ctx: &egui::Context, root: PathBuf) {
        if !root.join("neural.sqlite").is_file() && root.join("progress.json").is_file() {
            let opened = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .arg("--progress")
                    .arg(root)
                    .spawn()
            });
            if let Err(error) = opened {
                self.error = Some(error.to_string());
            }
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<PathBuf, String> {
                let root = ai_personas::platform::canonicalize(&root).map_err(|e| e.to_string())?;
                let db = rusqlite::Connection::open_with_flags(
                    root.join("neural.sqlite"),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(|e| e.to_string())?;
                db.busy_timeout(std::time::Duration::from_secs(5))
                    .map_err(|e| e.to_string())?;
                let format: String = db
                    .query_row("SELECT value FROM metadata WHERE key = 'format'", [], |r| {
                        r.get(0)
                    })
                    .map_err(|e| e.to_string())?;
                if format != "neural-runtime-v2" {
                    return Err("unsupported neural runtime format".into());
                }
                Ok(root)
            })();
            let _ = tx.send(Update::Opened(result));
            ctx.request_repaint();
        });
    }

    fn account_action(&mut self, ctx: &egui::Context, login: Option<bool>) {
        self.busy = true;
        self.cancellable = true;
        self.error = None;
        self.login_event = Value::Null;
        self.cancellation = Cancellation::default();
        let cancel = self.cancellation.clone();
        let c = self.codex.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = auth::codex_account(
                c.executable.as_ref(),
                c.host_home.as_ref(),
                c.codex_home.as_ref(),
                login,
                cancel,
                |event| {
                    let _ = tx.send(Update::LoginEvent(event));
                    ctx.request_repaint();
                },
            )
            .map_err(|e| format!("Account connection: {}", onboarding_error(e)));
            let _ = tx.send(Update::Account(result));
            ctx.request_repaint();
        });
    }

    fn load_models(&mut self, ctx: &egui::Context, auto: bool) {
        self.models_auto_loaded = true;
        self.busy = true;
        self.cancellable = true;
        if !auto {
            self.error = None;
        }
        self.codex_models_hint = None;
        self.cancellation = Cancellation::default();
        let cancel = self.cancellation.clone();
        let c = self.codex.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = auth::catalogue_codex_cancellable(
                c.executable.as_ref(),
                c.host_home.as_ref(),
                c.codex_home.as_ref(),
                cancel,
            )
            .map_err(|e| format!("Model discovery: {}", onboarding_error(e)))
            .and_then(|models| serde_json::to_value(models).map_err(|e| e.to_string()));
            let _ = tx.send(Update::Models { result, auto });
            ctx.request_repaint();
        });
    }

    fn load_openrouter_models(&mut self, ctx: &egui::Context) {
        let key_direct = self.openrouter_key_input.trim().to_owned();
        let key_path = self.openrouter_key_file.trim().to_owned();
        let key = if !key_direct.is_empty() {
            key_direct
        } else if !key_path.is_empty() {
            match ai_personas::neural::platform_key::read_key_for_mode(
                ai_personas::provider::AccessMode::OpenRouterApiKey,
                &journal::expand(&PathBuf::from(&key_path)),
            ) {
                Ok(k) => k,
                Err(e) => {
                    self.error = Some(format!("OpenRouter key file: {e}"));
                    return;
                }
            }
        } else {
            self.error = Some("Enter an OpenRouter API key or choose a private key file first.".into());
            return;
        };
        self.busy = true;
        self.cancellable = true;
        self.error = None;
        self.cancellation = Cancellation::default();
        self.openrouter_cancel = helpers::cancel();
        let cancel = self.openrouter_cancel.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = super::providers::catalogue(
                super::providers::ApiProvider::OpenRouter,
                key,
                cancel,
            );
            let _ = tx.send(Update::OpenRouterModels(result));
            ctx.request_repaint();
        });
    }

    fn create(&mut self, ctx: &egui::Context) {
        let route_is_local_llm = self.provider_route == 4;
        if route_is_local_llm
            && !self.local_llm.is_selected_running()
            && self.local_llm.selected_hf_repo.is_some()
        {
            self.error = None;
            self.pending_create_after_local_llm = true;
            self.local_llm.trigger_pull_and_start(ctx);
            return;
        }
        let route_is_colab = self.provider_route == 5;
        if route_is_colab && self.colab.is_stopping() {
            return;
        }
        if route_is_colab && !self.colab.is_selected_running() {
            self.error = None;
            self.pending_create_after_colab = true;
            self.colab.trigger_start(ctx);
            return;
        }
        self.create_now(ctx, false);
    }

    fn create_now(&mut self, ctx: &egui::Context, local_llm_auto_setup: bool) {
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let operator = self.operator.trim().to_owned();
        let root = journal::expand(&PathBuf::from(self.state_root.trim()));
        let directory = journal::expand(&PathBuf::from(self.working_directory.trim()));
        let route_is_openrouter = self.provider_route == 3;
        let route_is_local_llm = self.provider_route == 4;
        let route_is_colab = self.provider_route == 5;
        let persona_ids = persona_slug_ids(&self.personas);
        let seeds = json!({"personas": self.personas.iter().zip(persona_ids.iter()).map(|(p, id)| {
            let mut obj = json!({"id": id, "label": p.name.trim(), "seed": p.profile});
            let pm = p.model.trim();
            if !route_is_local_llm && !pm.is_empty() {
                obj["model"] = json!(pm);
            }
            obj
        }).collect::<Vec<_>>()});
        let initial_brief = self.initial_brief.trim().to_owned();
        let auto_run_brief = self.auto_run_brief;
        let mut c = self.codex.clone();
        c.executable = c.executable.trim().to_owned();
        c.host_home = c.host_home.trim().to_owned();
        c.codex_home = c.codex_home.trim().to_owned();
        let model = self.model.trim().to_owned();
        let effort = self.effort.trim().to_owned();
        let platform_key_file = (self.provider_route == 1)
            .then(|| journal::expand(&PathBuf::from(self.platform_key.trim())));
        let openrouter_key_input = (self.provider_route == 3)
            .then(|| self.openrouter_key_input.trim().to_owned())
            .filter(|s| !s.is_empty());
        let openrouter_key_file_selected = (self.provider_route == 3)
            .then(|| self.openrouter_key_file.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(|s| journal::expand(&PathBuf::from(s)));
        let default_openrouter_key_path = base_directory("XDG_STATE_HOME", ".local/state")
            .join("ai-personas/keys/openrouter.key");
        let provider = (self.provider_route == 2)
            .then(|| journal::expand(&PathBuf::from(self.provider_file.trim())));
        let local_llm_endpoint = route_is_local_llm
            .then(|| self.local_llm.endpoint_base.trim().to_owned())
            .filter(|s| !s.is_empty());
        let local_llm_hf_repo = route_is_local_llm
            .then(|| self.local_llm.selected_hf_repo.clone())
            .flatten();
        let local_llm_hf_file = route_is_local_llm
            .then(|| self.local_llm.selected_hf_file.clone())
            .flatten();
        let colab_endpoint = route_is_colab
            .then(|| self.colab.endpoint_base().to_owned())
            .filter(|s| !s.is_empty());
        let (colab_gpu, colab_tpu) = if route_is_colab {
            match self.colab.accelerator().cli_flag_pair() {
                Some(("--gpu", v)) => (Some(v.to_owned()), None),
                Some(("--tpu", v)) => (None, Some(v.to_owned())),
                _ => (Some("cpu".to_owned()), None),
            }
        } else {
            (None, None)
        };
        let colab_high_mem = route_is_colab && self.colab.high_mem();
        let colab_no_auto_stop = route_is_colab && !self.colab.auto_stop_on_exit();
        let colab_engine = route_is_colab.then(|| self.colab.engine().as_str().to_owned());
        let colab_auth = route_is_colab.then(|| self.colab.auth_mode().cli_value().to_owned());
        let colab_session = route_is_colab
            .then(|| self.colab.session_name().map(str::to_owned))
            .flatten();
        let colab_bin = route_is_colab
            .then(|| self.colab.colab_binary().map(str::to_owned))
            .flatten();
        let colab_hf_repo = route_is_colab
            .then(|| self.colab.hf_repo().map(str::to_owned))
            .flatten();
        let colab_hf_file = route_is_colab
            .then(|| self.colab.hf_file().map(str::to_owned))
            .flatten();
        let effective_model = if route_is_local_llm {
            self.local_llm.selected_model_id.trim().to_owned()
        } else if route_is_colab {
            self.colab.selected_model_id().to_owned()
        } else {
            model
        };
        let effective_effort = if route_is_local_llm || route_is_colab {
            "default".to_owned()
        } else {
            effort
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<(PathBuf, Option<String>), String> {
                if root.exists()
                    && std::fs::read_dir(&root)
                        .map_err(|e| e.to_string())?
                        .next()
                        .is_some()
                {
                    return Err(
                        "Choose an empty workspace state folder, or open its existing workspace."
                            .into(),
                    );
                }
                std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
                let openrouter_key_file = if route_is_openrouter {
                    if let Some(raw_key) = openrouter_key_input {
                        let dest = openrouter_key_file_selected
                            .unwrap_or(default_openrouter_key_path);
                        let saved = ai_personas::neural::platform_key::save_private_key(
                            &dest, &raw_key,
                        )
                        .map_err(|e| e.to_string())?;
                        Some(saved)
                    } else {
                        openrouter_key_file_selected
                    }
                } else {
                    None
                };
                let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
                serde_json::to_writer(file.as_file_mut(), &seeds).map_err(|e| e.to_string())?;
                file.flush().map_err(|e| e.to_string())?;
                let codex = provider.is_none()
                    && platform_key_file.is_none()
                    && openrouter_key_file.is_none()
                    && !route_is_local_llm
                    && !route_is_colab;
                let choose_model = provider.is_none();
                let command = cli::Command::Init {
                    seeds: file.path().into(),
                    working_directory: directory,
                    provider_config: provider,
                    platform_key_file,
                    openrouter_key_file,
                    local_llm: route_is_local_llm,
                    local_llm_endpoint,
                    local_llm_hf_repo,
                    local_llm_hf_file,
                    local_llm_auto_setup,
                    colab: route_is_colab,
                    colab_endpoint,
                    colab_gpu,
                    colab_tpu,
                    colab_high_mem,
                    colab_engine,
                    colab_auth,
                    colab_session,
                    colab_bin,
                    colab_hf_repo,
                    colab_hf_file,
                    colab_auto_setup: false,
                    colab_no_auto_stop,
                    codex_executable: codex.then(|| PathBuf::from(c.executable)),
                    host_home: codex.then(|| PathBuf::from(c.host_home)),
                    codex_home: codex.then(|| PathBuf::from(c.codex_home)),
                    model: choose_model.then_some(effective_model),
                    effort: choose_model.then_some(effective_effort),
                };
                let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                runtime
                    .block_on(cli::execute(&root, &operator, command))
                    .map_err(|e| e.to_string())?;
                let mut auto_work = None;
                if !initial_brief.is_empty() {
                    let request_command = cli::Command::Request {
                        need: initial_brief,
                        from_edition: None,
                        invite: persona_ids,
                        files: Default::default(),
                    };
                    let value = runtime
                        .block_on(cli::execute(&root, &operator, request_command))
                        .map_err(|e| e.to_string())?;
                    if auto_run_brief {
                        if let Some(work_id) = value["work"].as_str().filter(|s| !s.is_empty()) {
                            auto_work = Some(work_id.to_owned());
                        }
                    }
                }
                let canonical =
                    ai_personas::platform::canonicalize(&root).map_err(|e| e.to_string())?;
                Ok((canonical, auto_work))
            })();
            let _ = tx.send(Update::Created(result));
            ctx.request_repaint();
        });
    }

    fn finish_open(
        &mut self,
        ctx: &egui::Context,
        result: Result<(PathBuf, Option<String>), String>,
        clear_brief: bool,
    ) {
        self.busy = false;
        match result {
            Ok((root, auto_work)) => {
                self.restore_desk = None;
                if clear_brief {
                    self.initial_brief.clear();
                    self.openrouter_key_input.clear();
                    self.working_dir_customized = false;
                    self.state_root_customized = false;
                    self.refresh_default_paths();
                }
                let remembered = root.clone();
                std::thread::spawn(move || {
                    let _ = remember_workspace(&remembered);
                });
                if self.closing {
                    return;
                }
                let mut app = neural::App::new(ctx, root, self.gl.as_ref(), self.operator.clone());
                if let Some(work) = auto_work {
                    app.start_work_run(ctx, &work);
                }
                self.workspace = Some(app);
            }
            Err(error) => {
                self.error = Some(error);
                if self.saved.is_empty() && self.library_read.is_none() {
                    self.library_read = Some(read_library(ctx));
                }
            }
        }
    }

    pub(super) fn clone_ensemble(&mut self, ctx: &egui::Context, root: PathBuf) {
        self.busy = true;
        self.cancellable = false;
        self.error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Vec<PersonaDraft>, String> {
                let db_path = root.join("neural.sqlite");
                let db = rusqlite::Connection::open_with_flags(
                    &db_path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .map_err(|e| format!("Could not read workspace database: {e}"))?;
                db.busy_timeout(std::time::Duration::from_millis(250))
                    .map_err(|e| e.to_string())?;
                db.execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;")
                    .map_err(|e| e.to_string())?;
                let mut stmt = db
                    .prepare(
                        "SELECT COALESCE(NULLIF(json_extract(CAST(o.bytes AS TEXT),'$.label'),''), h.id),
                                COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.seed'), ''),
                                COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.model'), '')
                         FROM heads h JOIN objects o ON o.digest=h.digest
                         WHERE h.kind='persona'
                           AND COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.lifecycle'),'active') != 'retired'
                         ORDER BY 1 COLLATE NOCASE, h.id",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok(PersonaDraft {
                            name: row.get(0)?,
                            profile: row.get(1)?,
                            model: row.get(2)?,
                        })
                    })
                    .map_err(|e| e.to_string())?;
                let drafts = rows
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(|e| e.to_string())?;
                if drafts.is_empty() {
                    return Err("This workspace has no active personas to clone.".into());
                }
                Ok(drafts)
            })();
            let _ = tx.send(Update::ClonedEnsemble(result));
            ctx.request_repaint();
        });
    }

    fn drain(&mut self, ctx: &egui::Context) {
        if let Some((target, rx)) = &self.file_picker {
            match rx.try_recv() {
                Ok(chosen) => {
                    let target = *target;
                    self.file_picker = None;
                    if let Some(path) = chosen {
                        match target {
                            PathFieldTarget::OpenWorkspace => {
                                self.open(ctx, path);
                            }
                            PathFieldTarget::OpenRouterKeyFile => {
                                self.openrouter_key_file = path.display().to_string();
                            }
                            PathFieldTarget::PlatformKey => {
                                self.platform_key = path.display().to_string();
                            }
                            PathFieldTarget::ProviderFile => {
                                self.provider_file = path.display().to_string();
                            }
                            PathFieldTarget::WorkingDirectory => {
                                self.working_directory = path.display().to_string();
                                self.working_dir_customized =
                                    !self.working_directory.trim().is_empty();
                            }
                            PathFieldTarget::StateRoot => {
                                self.state_root = path.display().to_string();
                                self.state_root_customized = !self.state_root.trim().is_empty();
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.file_picker = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::LoginEvent(value) => self.login_event = value,
                Update::Codex(paths) => {
                    if self.codex.executable.trim().is_empty() {
                        self.codex = paths;
                    }
                    self.maybe_auto_load_models(ctx);
                }
                Update::Opened(result) => {
                    self.finish_open(ctx, result.map(|root| (root, None)), false);
                }
                Update::Created(result) => {
                    self.finish_open(ctx, result, true);
                }
                Update::Models { result, auto } => {
                    self.busy = false;
                    match result {
                        Ok(value) => {
                            self.models = value;
                            self.codex_models_hint = None;
                        }
                        Err(error) => {
                            if auto {
                                if self.provider_route == 0 {
                                    self.codex_models_hint = Some(error);
                                }
                            } else {
                                self.codex_models_hint = None;
                                self.error = Some(error);
                            }
                        }
                    }
                }
                Update::OpenRouterModels(result) => {
                    self.busy = false;
                    match result {
                        Ok(value) => {
                            self.openrouter_models = value;
                            if self.effort.trim().is_empty() || self.effort == "high" {
                                self.effort = "default".into();
                            }
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::Account(result) => {
                    self.busy = false;
                    self.login_event = Value::Null;
                    match result {
                        Ok(value) => {
                            if value["connected"] == true {
                                self.codex_models_hint = None;
                            }
                            self.account = value;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Update::ClonedEnsemble(result) => {
                    self.busy = false;
                    match result {
                        Ok(drafts) => {
                            self.personas = drafts;
                            self.create_mode = true;
                            self.error = None;
                            self.codex_models_hint = None;
                            self.refresh_default_paths();
                            self.ensure_codex_probed(ctx);
                            self.scroll_to_step = Some(0);
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
        }
    }

    fn setup_progress(&self) -> SetupProgress {
        let mut missing: Vec<Cow<'static, str>> = Vec::new();
        let has_operator = !self.operator.trim().is_empty();
        if !has_operator {
            missing.push("your author name".into());
        }
        let has_personas = !self.personas.is_empty();
        let all_named = self
            .personas
            .iter()
            .all(|persona| !persona.name.trim().is_empty());
        let all_seeded = self
            .personas
            .iter()
            .all(|persona| !persona.profile.trim().is_empty());
        if !has_personas {
            missing.push("at least one persona".into());
        } else {
            if !all_named {
                missing.push("every persona's name".into());
            }
            if !all_seeded {
                missing.push("every persona's starting character".into());
            }
        }
        let ensemble_ready = has_operator && has_personas && all_named && all_seeded;

        let connection_ready = match self.provider_route {
            1 => {
                if self.platform_key.trim().is_empty() {
                    missing.push("private key file".into());
                }
                let missing_model = self.model.trim().is_empty();
                let missing_effort = self.effort.trim().is_empty();
                if missing_model {
                    missing.push("model".into());
                }
                if missing_effort {
                    missing.push("reasoning effort".into());
                }
                !self.platform_key.trim().is_empty() && !missing_model && !missing_effort
            }
            2 => {
                if self.provider_file.trim().is_empty() {
                    missing.push("provider configuration file".into());
                }
                !self.provider_file.trim().is_empty()
            }
            3 => {
                let has_key = !self.openrouter_key_input.trim().is_empty()
                    || !self.openrouter_key_file.trim().is_empty();
                if !has_key {
                    missing.push("OpenRouter API key".into());
                }
                let missing_model = self.model.trim().is_empty();
                let missing_effort = self.effort.trim().is_empty();
                if missing_model {
                    missing.push("model".into());
                }
                if missing_effort {
                    missing.push("reasoning effort".into());
                }
                has_key && !missing_model && !missing_effort
            }
            4 => {
                let has_model = !self.local_llm.selected_model_id.trim().is_empty();
                if !has_model {
                    missing.push("local Hugging Face model".into());
                }
                let endpoint_ok = match ai_personas::local_llm::normalize_loopback_endpoint_base(
                    &self.local_llm.endpoint_base,
                ) {
                    Ok(_) => true,
                    Err(err) => {
                        missing.push(err.into());
                        false
                    }
                };
                if self.local_llm.busy_pulling {
                    missing.push(
                        "Local LLM model download / startup is still in progress".into(),
                    );
                }
                has_model && endpoint_ok && !self.local_llm.busy_pulling
            }
            5 => {
                let has_model = !self.colab.selected_model_id().is_empty();
                if !has_model {
                    missing.push("Google Colab model".into());
                }
                let endpoint_ok = match ai_personas::colab_cli::normalize_colab_endpoint_base(
                    self.colab.endpoint_base(),
                ) {
                    Ok(_) => true,
                    Err(err) => {
                        missing.push(err.into());
                        false
                    }
                };
                let colab_action = self.colab.action_required_summary();
                let action_needed = self.colab.has_action_required()
                    || self.colab.has_error()
                    || colab_action.is_some();
                let auth_ok = self.colab.is_selected_running() || self.colab.is_signed_in();
                if let Some(action) = colab_action {
                    missing.push(action.into());
                } else if action_needed {
                    missing.push("Google Colab action required".into());
                } else if !auth_ok {
                    if !self.colab.auth_probed() {
                        missing.push("checking Google Colab CLI auth".into());
                    } else if self.colab.cli_missing() {
                        missing.push("Google Colab CLI installation".into());
                    } else {
                        missing.push("Google Colab sign-in".into());
                    }
                }
                if self.colab.is_starting() {
                    missing.push("Google Colab runtime provisioning is still in progress".into());
                }
                if self.colab.is_stopping() {
                    missing.push("Google Colab VM release is still in progress".into());
                }
                has_model
                    && endpoint_ok
                    && auth_ok
                    && !action_needed
                    && !self.colab.is_starting()
                    && !self.colab.is_stopping()
            }
            _ => {
                if self.codex.executable.trim().is_empty() {
                    missing.push("Codex executable".into());
                }
                let missing_model = self.model.trim().is_empty();
                let missing_effort = self.effort.trim().is_empty();
                if missing_model {
                    missing.push("model".into());
                }
                if missing_effort {
                    missing.push("reasoning effort".into());
                }
                !self.codex.executable.trim().is_empty() && !missing_model && !missing_effort
            }
        };

        let has_working = !self.working_directory.trim().is_empty();
        let has_state = !self.state_root.trim().is_empty();
        if !has_working {
            missing.push("working folder".into());
        }
        if !has_state {
            missing.push("workspace state folder".into());
        }
        let workspace_ready = has_working && has_state;

        SetupProgress {
            ensemble_ready,
            connection_ready,
            workspace_ready,
            missing,
        }
    }

    fn setup_onboarding_strip(&mut self, ui: &mut egui::Ui, progress: &SetupProgress) {
        let p = theme::palette(ui);
        let active_step = if !progress.ensemble_ready {
            0usize
        } else if !progress.connection_ready {
            1usize
        } else if !progress.workspace_ready {
            2usize
        } else {
            3usize
        };

        let persona_count = self.personas.len();
        let persona_noun = if persona_count == 1 {
            "persona"
        } else {
            "personas"
        };
        let step1_detail = if progress.ensemble_ready {
            format!("{persona_count} {persona_noun} · by {}", self.operator.trim())
        } else if self.operator.trim().is_empty() {
            "Add your author name and starting traits".to_owned()
        } else if self.personas.is_empty() {
            "Add at least one starting persona".to_owned()
        } else if self
            .personas
            .iter()
            .any(|persona| persona.name.trim().is_empty())
        {
            let name_noun = if persona_count == 1 { "name" } else { "names" };
            format!("{persona_count} {persona_noun} · finish persona {name_noun}")
        } else {
            format!("{persona_count} {persona_noun} · add starting character")
        };
        let (step1_status, step1_color) = if progress.ensemble_ready {
            ("Ready", theme::GREEN)
        } else if self.personas.is_empty() {
            ("Add persona", theme::ACCENT)
        } else {
            ("In progress", theme::ACCENT)
        };

        let codex_connected = self.provider_route == 0 && self.account["connected"] == true;
        let colab_live = self.provider_route == 5 && self.colab.is_selected_running();
        let colab_action = (self.provider_route == 5)
            .then(|| self.colab.action_required_summary())
            .flatten();
        let colab_needs_action = self.provider_route == 5
            && (colab_action.is_some()
                || self.colab.has_action_required()
                || self.colab.has_error());
        let (step2_status, step2_color) = if colab_needs_action {
            ("Action needed", theme::CORAL)
        } else if (codex_connected || colab_live) && progress.connection_ready {
            ("Connected", theme::GREEN)
        } else if progress.connection_ready {
            ("Configured", theme::GREEN)
        } else if codex_connected {
            ("Choose model", theme::ACCENT)
        } else {
            ("Setup needed", theme::ACCENT)
        };
        let step2_detail = match self.provider_route {
            1 => {
                if !self.model.trim().is_empty() {
                    if self.effort.trim().is_empty() {
                        format!("OpenAI API · {}", self.model.trim())
                    } else {
                        format!(
                            "OpenAI API · {} ({})",
                            self.model.trim(),
                            self.effort.trim()
                        )
                    }
                } else {
                    "Choose private key file and model".to_owned()
                }
            }
            2 => {
                let file_hint = std::path::Path::new(self.provider_file.trim())
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.is_empty());
                if let Some(name) = file_hint {
                    format!("Config · {name}")
                } else {
                    "Choose provider configuration file".to_owned()
                }
            }
            3 => {
                if !self.model.trim().is_empty() {
                    if self.effort.trim().is_empty() {
                        format!("OpenRouter · {}", self.model.trim())
                    } else {
                        format!(
                            "OpenRouter · {} ({})",
                            self.model.trim(),
                            self.effort.trim()
                        )
                    }
                } else {
                    "Enter OpenRouter API key and choose a model".to_owned()
                }
            }
            4 => {
                let m = self.local_llm.selected_model_id.trim();
                let accel = self.local_llm.hw.accelerator.short_tag();
                if self.local_llm.busy_pulling {
                    format!("Local LLM ({accel}) · download / startup in progress")
                } else if m.is_empty() {
                    format!("Local LLM ({accel}) · select a Hugging Face model")
                } else {
                    format!("Local LLM ({accel}) · {m}")
                }
            }
            5 => {
                let m = self.colab.selected_model_id();
                let accel = self.colab.accelerator().short_label(self.colab.high_mem());
                if self.colab.is_starting() && !self.colab.has_error() {
                    format!("Google Colab ({accel}) · provisioning runtime")
                } else if let Some(action) = colab_action.as_deref() {
                    format!("Google Colab ({accel}) · {action}")
                } else if self.colab.is_stopping() {
                    format!("Google Colab ({accel}) · releasing runtime")
                } else if !self.colab.is_selected_running() && !self.colab.is_signed_in() {
                    if !self.colab.auth_probed() {
                        format!("Google Colab ({accel}) · checking Colab CLI auth")
                    } else {
                        format!("Google Colab ({accel}) · sign in with Colab CLI")
                    }
                } else if m.is_empty() {
                    format!("Google Colab ({accel}) · select a model")
                } else {
                    format!("Google Colab ({accel}) · {m}")
                }
            }
            _ => {
                if !self.model.trim().is_empty() {
                    if self.effort.trim().is_empty() {
                        format!("Codex · {}", self.model.trim())
                    } else {
                        format!("Codex · {} ({})", self.model.trim(), self.effort.trim())
                    }
                } else if codex_connected {
                    "Signed in · load and choose a model".to_owned()
                } else {
                    "Connect Codex account and pick model".to_owned()
                }
            }
        };

        let (step3_status, step3_color) = if progress.missing.is_empty() {
            ("Ready to create", theme::GREEN)
        } else if progress.workspace_ready {
            ("Paths set", theme::GREEN)
        } else {
            ("Needs paths", theme::ACCENT)
        };
        let folder_hint = std::path::Path::new(self.working_directory.trim())
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty());
        let step3_detail = if !progress.workspace_ready {
            "Choose working and workspace state folders".to_owned()
        } else if let Some(name) = folder_hint {
            format!("Working folder · {name}")
        } else {
            "Working and workspace state folders ready".to_owned()
        };

        let steps = [
            OnboardingStepSpec {
                number: "01",
                title: "Ensemble",
                detail: step1_detail,
                status_text: step1_status,
                status_color: step1_color,
                complete: progress.ensemble_ready,
                active: active_step == 0,
            },
            OnboardingStepSpec {
                number: "02",
                title: "Connection",
                detail: step2_detail,
                status_text: step2_status,
                status_color: step2_color,
                complete: progress.connection_ready,
                active: active_step == 1,
            },
            OnboardingStepSpec {
                number: "03",
                title: "Workspace",
                detail: step3_detail,
                status_text: step3_status,
                status_color: step3_color,
                complete: progress.workspace_ready,
                active: active_step == 2,
            },
        ];

        let mut clicked_step = None;
        egui::Frame::new()
            .fill(p.field)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(11)
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if ui.available_width() >= 720.0_f32 {
                    let gap = ui.spacing().item_spacing.x;
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        ui.columns(3, |cols| {
                            for (idx, (col, step)) in cols.iter_mut().zip(&steps).enumerate() {
                                col.spacing_mut().item_spacing.x = gap;
                                if paint_onboarding_step_cell(col, step) {
                                    clicked_step = Some(idx);
                                }
                            }
                        });
                    });
                } else {
                    for (idx, step) in steps.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(6.0_f32);
                        }
                        if paint_onboarding_step_cell(ui, step) {
                            clicked_step = Some(idx);
                        }
                    }
                }
            });
        if let Some(idx) = clicked_step {
            self.scroll_to_step = Some(idx);
        }
    }

    fn setup(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.was_create_mode {
            self.was_create_mode = true;
            self.local_llm_needs_probe = true;
            self.colab_needs_probe = true;
        }
        let progress = self.setup_progress();
        self.setup_onboarding_strip(ui, &progress);
        ui.add_space(10.0_f32);
        if ui.available_width() >= 860.0_f32 {
            let gap = ui.spacing().item_spacing.x;
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0_f32;
                ui.columns(2, |columns| {
                    columns[0].spacing_mut().item_spacing.x = gap;
                    columns[1].spacing_mut().item_spacing.x = gap;
                    self.setup_people(&mut columns[0], progress.ensemble_ready);
                    self.setup_connection(&mut columns[1], ctx, progress.connection_ready);
                    columns[1].add_space(12.0_f32);
                    self.setup_first_task(&mut columns[1]);
                    columns[1].add_space(12.0_f32);
                    self.setup_workspace(&mut columns[1], ctx, &progress);
                });
            });
        } else {
            self.setup_people(ui, progress.ensemble_ready);
            ui.add_space(12.0_f32);
            self.setup_connection(ui, ctx, progress.connection_ready);
            ui.add_space(12.0_f32);
            self.setup_first_task(ui);
            ui.add_space(12.0_f32);
            self.setup_workspace(ui, ctx, &progress);
        }
    }

    fn create_launch_bar(&mut self, ctx: &egui::Context, wide: bool) {
        let progress = self.setup_progress();
        let valid = progress.missing.is_empty();
        let has_brief = !self.initial_brief.trim().is_empty();
        let primary_label = if has_brief {
            "Create & Start Task"
        } else {
            "Create workspace"
        };
        let persona_ids = persona_slug_ids(&self.personas);
        let p = theme::Palette::new(self.library_dark);
        let dark = self.library_dark;
        let accent_hue = if valid { theme::GREEN } else { p.accent };
        let pill_fill = p.panel.lerp_to_gamma(
            accent_hue,
            if dark { 0.20_f32 } else { 0.12_f32 },
        );
        let accent_ink = p.ink_on(accent_hue, pill_fill);
        let mut launch = false;
        let mut back = false;

        egui::TopBottomPanel::bottom("create-launch-bar")
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .inner_margin(egui::Margin::symmetric(if wide { 28 } else { 16 }, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        ui.scope(|ui| {
                            ui.spacing_mut().button_padding = egui::vec2(16.0_f32, 7.0_f32);
                            if ui
                                .add_enabled_ui(!self.busy && !self.closing && valid, |ui| {
                                    theme::primary_btn(ui, primary_label)
                                })
                                .inner
                                .on_disabled_hover_text(if self.closing {
                                    "Closing Studio…".to_owned()
                                } else if self.busy {
                                    "Wait for the current operation to finish.".to_owned()
                                } else {
                                    format!("Still needed: {}.", progress.missing.join(", "))
                                })
                                .clicked()
                            {
                                launch = true;
                            }
                        });
                        if ui
                            .add_enabled(
                                !self.busy && !self.closing,
                                egui::Button::new("Cancel")
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            back = true;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                            let colab_action = (self.provider_route == 5)
                                .then(|| self.colab.action_required_summary())
                                .flatten();
                            let colab_needs_action = self.provider_route == 5
                                && (colab_action.is_some()
                                    || self.colab.has_action_required()
                                    || self.colab.has_error());
                            let (pill_text, badge_fill, badge_ink) = if colab_needs_action {
                                let cf = p.wash(theme::CORAL);
                                (
                                    "ACTION NEEDED",
                                    cf,
                                    p.ink_on(theme::CORAL, cf),
                                )
                            } else if valid {
                                ("READY", pill_fill, accent_ink)
                            } else {
                                ("SETUP", pill_fill, accent_ink)
                            };
                            egui::Frame::new()
                                .fill(badge_fill)
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    badge_ink.gamma_multiply(if dark { 0.45_f32 } else { 0.32_f32 }),
                                ))
                                .corner_radius(5)
                                .inner_margin(egui::Margin::symmetric(7, 2))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(pill_text)
                                            .monospace()
                                            .size(10.5_f32)
                                            .strong()
                                            .color(badge_ink),
                                    );
                                });
                            // Compact ensemble preview strip: live 22px Optical Astrolabe crystals
                            // for every drafted persona, right in the pinned launch bar.
                            if !self.personas.is_empty() && (wide || ui.available_width() >= 220.0_f32) {
                                let route_label = match self.provider_route {
                                    0 => {
                                        let m = self.model.trim();
                                        let e = self.effort.trim();
                                        if m.is_empty() {
                                            "Codex account".to_owned()
                                        } else if e.is_empty() {
                                            format!("Codex · {m}")
                                        } else {
                                            format!("Codex · {m} ({e})")
                                        }
                                    }
                                    1 => {
                                        let m = self.model.trim();
                                        let e = self.effort.trim();
                                        if m.is_empty() {
                                            "API key".to_owned()
                                        } else if e.is_empty() {
                                            format!("API key · {m}")
                                        } else {
                                            format!("API key · {m} ({e})")
                                        }
                                    }
                                    3 => {
                                        let m = self.model.trim();
                                        if m.is_empty() {
                                            "OpenRouter".to_owned()
                                        } else {
                                            format!("OpenRouter · {m}")
                                        }
                                    }
                                    4 => {
                                        let m = self.local_llm.selected_model_id.trim();
                                        let accel = self.local_llm.hw.accelerator.short_tag();
                                        if m.is_empty() {
                                            format!("Local LLM ({accel})")
                                        } else {
                                            format!("Local LLM ({accel}) · {m}")
                                        }
                                    }
                                    5 => {
                                        let m = self.colab.selected_model_id();
                                        let accel = self
                                            .colab
                                            .accelerator()
                                            .short_label(self.colab.high_mem());
                                        if m.is_empty() {
                                            format!("Google Colab ({accel})")
                                        } else {
                                            format!("Google Colab ({accel}) · {m}")
                                        }
                                    }
                                    _ => {
                                        let f = self.provider_file.trim();
                                        if f.is_empty() {
                                            "Custom provider config".to_owned()
                                        } else {
                                            format!("Provider · {f}")
                                        }
                                    }
                                };
                                let max_shown = if wide { 8 } else { 5 };
                                let shown_count = self.personas.len().min(max_shown);
                                let overflow = self.personas.len().saturating_sub(shown_count);
                                egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(egui::Stroke::new(0.85_f32, p.border))
                                    .corner_radius(7)
                                    .inner_margin(egui::Margin::symmetric(7, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                                            ui.label(
                                                RichText::new("ENSEMBLE")
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .extra_letter_spacing(0.6_f32)
                                                    .color(p.muted),
                                            );
                                            for (i, persona) in
                                                self.personas.iter().take(shown_count).enumerate()
                                            {
                                                if i > 0 {
                                                    let (dot_r, _) = ui.allocate_exact_size(
                                                        egui::vec2(4.0_f32, 22.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        dot_r.center(),
                                                        1.3_f32,
                                                        p.border.lerp_to_gamma(p.muted, 0.55_f32),
                                                    );
                                                }
                                                let slug_id = &persona_ids[i];
                                                let color = neural::persona_color(slug_id);
                                                let (crystal_rect, crystal_resp) = ui
                                                    .allocate_exact_size(
                                                        egui::Vec2::splat(22.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                let crystal_spec = seeded_crystal_spec(
                                                    &format!("draft-{slug_id}-{}", persona.name.trim()),
                                                    persona.profile.trim(),
                                                    1,
                                                );
                                                design::persona_sigil(
                                                    ui,
                                                    crystal_rect,
                                                    &persona.name,
                                                    color,
                                                    &crystal_spec,
                                                );
                                                let trimmed_name = persona.name.trim();
                                                let display_name = if trimmed_name.is_empty() {
                                                    format!("Persona {}", i + 1)
                                                } else {
                                                    trimmed_name.to_owned()
                                                };
                                                let trimmed_profile = persona.profile.trim();
                                                let hover = if trimmed_profile.is_empty() {
                                                    format!("{display_name}\n{route_label}")
                                                } else {
                                                    let snippet: String = trimmed_profile
                                                        .chars()
                                                        .take(110)
                                                        .collect();
                                                    let ell = if trimmed_profile.chars().count() > 110 {
                                                        "…"
                                                    } else {
                                                        ""
                                                    };
                                                    format!(
                                                        "{display_name}\n{route_label}\n{snippet}{ell}"
                                                    )
                                                };
                                                crystal_resp.on_hover_text(hover);
                                            }
                                            if overflow > 0 {
                                                ui.label(
                                                    RichText::new(format!("+{overflow}"))
                                                        .monospace()
                                                        .size(10.5_f32)
                                                        .strong()
                                                        .color(p.muted),
                                                );
                                            }
                                        });
                                    });
                            }
                            if let Some(action) = colab_action {
                                let summary = format!("Action needed: {action}");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&summary)
                                            .size(12.5_f32)
                                            .strong()
                                            .color(p.ink(theme::CORAL)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(summary);
                            } else if colab_needs_action {
                                let summary = "Action needed: Complete Google Colab setup above";
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(summary)
                                            .size(12.5_f32)
                                            .strong()
                                            .color(p.ink(theme::CORAL)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(summary);
                            } else if valid {
                                let ready_copy = if self.provider_route == 5
                                    && !self.colab.is_selected_running()
                                {
                                    if has_brief && self.auto_run_brief {
                                        "All steps ready — provisions Google Colab runtime, creates workspace, and starts personas."
                                    } else {
                                        "All steps ready — provisions Google Colab runtime, then creates workspace."
                                    }
                                } else if has_brief && self.auto_run_brief {
                                    "All steps ready — creates workspace, issues brief, and starts personas immediately."
                                } else if has_brief {
                                    "All steps ready — creates workspace and records your brief (paused until you start)."
                                } else {
                                    "All steps ready — creating a workspace makes no reasoning calls."
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(ready_copy)
                                            .size(13.0_f32)
                                            .color(p.text),
                                    )
                                    .truncate(),
                                );
                            } else {
                                let summary = format!("Still needed: {}", progress.missing.join(" · "));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&summary)
                                            .size(12.5_f32)
                                            .color(p.ink(theme::ACCENT)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(summary);
                            }
                        });
                    });
                });
            });

        if back {
            self.create_mode = false;
            self.pending_create_after_local_llm = false;
            self.pending_create_after_colab = false;
            if self.local_llm.busy_pulling {
                self.local_llm.cancel_pull();
            }
            if self.colab.is_starting() {
                self.colab.cancel_start();
            }
        } else if launch {
            self.create(ctx);
        }
    }

    fn setup_people(&mut self, ui: &mut egui::Ui, ready: bool) {
        let p = theme::palette(ui);
        let count_badge = format!(
            "{} {}",
            self.personas.len(),
            if self.personas.len() == 1 {
                "persona"
            } else {
                "personas"
            }
        );
        let badge_color = if ready {
            theme::GREEN
        } else if self.personas.is_empty() {
            theme::ACCENT
        } else {
            p.accent
        };
        let resp = onboarding_card(
            ui,
            "01 · Ensemble",
            "Starting ensemble",
            "Name the author credit and seed the initial personas for this workspace.",
            Some((count_badge.as_str(), badge_color)),
            ready,
            |ui| self.setup_people_body(ui),
        );
        if self.scroll_to_step == Some(0) {
            self.scroll_to_step = None;
            resp.scroll_to_me(Some(egui::Align::TOP));
        }
    }

    fn setup_people_body(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        field(ui, "Your name on these profiles", &mut self.operator);
        if self.operator.trim().is_empty() {
            ui.label(
                RichText::new("Required to attribute starting profiles.")
                    .size(12.0_f32)
                    .color(p.ink(theme::ACCENT)),
            );
        } else {
            ui.label(
                RichText::new("Recorded as the author of each starting profile.")
                    .size(12.0_f32)
                    .color(p.muted),
            );
        }
        ui.add_space(10.0_f32);
        egui::Frame::new()
            .fill(p.field)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.label(
                        RichText::new("PRESETS")
                            .monospace()
                            .size(10.5_f32)
                            .extra_letter_spacing(0.6_f32)
                            .color(p.muted),
                    );
                    let is_four = matches_preset(&self.personas, &PRESET_FOUR_DIVERSE);
                    let is_five = matches_preset(&self.personas, &PRESET_FIVE_DIVERSE);
                    let is_pair = matches_preset(&self.personas, &PRESET_TWO_PAIR);
                    let is_solo = matches_preset(&self.personas, &PRESET_SOLO);
                    if ui
                        .selectable_label(is_four, "4 diverse personas (recommended)")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(
                            "Solis, Kestrel, Veritas, Lyra — four distinct, domain-free starting temperaments ready to edit or run immediately.",
                        )
                        .clicked()
                    {
                        self.personas = drafts_from_preset(&PRESET_FOUR_DIVERSE);
                    }
                    if ui
                        .selectable_label(is_five, "5 personas (+ Orion)")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(
                            "Solis, Kestrel, Veritas, Lyra, Orion — adds an independent frontier builder for ground-up prototypes and fresh frameworks.",
                        )
                        .clicked()
                    {
                        self.personas = drafts_from_preset(&PRESET_FIVE_DIVERSE);
                    }
                    if ui
                        .selectable_label(is_pair, "2 personas (pair)")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(
                            "Solis + Veritas — relentless inventor-explorer paired with an exacting challenger.",
                        )
                        .clicked()
                    {
                        self.personas = drafts_from_preset(&PRESET_TWO_PAIR);
                    }
                    if ui
                        .selectable_label(is_solo, "Solo")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(
                            "Single starting persona (Solis) — edit freely or add more below.",
                        )
                        .clicked()
                    {
                        self.personas = drafts_from_preset(&PRESET_SOLO);
                    }
                });
            });
        ui.add_space(10.0_f32);
        let persona_ids = persona_slug_ids(&self.personas);
        let colab_models = (self.provider_route == 5)
            .then(|| self.colab.selectable_models())
            .unwrap_or_default();
        let mut remove = None;
        let can_remove = self.personas.len() > 1;
        for (i, persona) in self.personas.iter_mut().enumerate() {
            let slug_id = &persona_ids[i];
            let color = neural::persona_color(slug_id);
            let card_fill = p.panel.lerp_to_gamma(
                color,
                if dark { 0.085_f32 } else { 0.055_f32 },
            );
            let ink = p.ink_on(color, card_fill);
            ui.push_id(i, |ui| {
                let card = egui::Frame::new()
                    .fill(card_fill)
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        p.border.lerp_to_gamma(
                            color,
                            if dark { 0.34_f32 } else { 0.28_f32 },
                        ),
                    ))
                    .corner_radius(9)
                    .inner_margin(egui::Margin {
                        left: 14,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (mark, mark_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(52.0_f32),
                                egui::Sense::hover(),
                            );
                            let crystal_spec = seeded_crystal_spec(
                                &format!("draft-{slug_id}-{}", persona.name.trim()),
                                persona.profile.trim(),
                                1,
                            );
                            design::persona_sigil(ui, mark, &persona.name, color, &crystal_spec);
                            mark_resp.on_hover_text(
                                "Live seeded Optical Astrolabe preview — shifts geometry as you refine this persona's name and starting character.",
                            );
                            ui.add_space(4.0_f32);
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                                let header_row = egui::vec2(
                                    ui.available_width().max(1.0_f32),
                                    ui.spacing().interact_size.y.max(24.0_f32),
                                );
                                ui.allocate_ui_with_layout(
                                    header_row,
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if can_remove
                                            && ui
                                                .small_button("Remove")
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                        {
                                            remove = Some(i);
                                        }
                                        ui.menu_button(
                                            RichText::new("Archetype ▸")
                                                .size(11.5_f32)
                                                .color(p.muted),
                                            |ui| {
                                                ui.with_layout(
                                                    egui::Layout::top_down(egui::Align::LEFT),
                                                    |ui| {
                                                        ui.set_min_width(280.0_f32);
                                                        ui.label(
                                                            RichText::new(
                                                                "Swap this slot to a built-in archetype",
                                                            )
                                                            .size(11.0_f32)
                                                            .color(p.muted),
                                                        );
                                                        ui.add_space(4.0_f32);
                                                        for preset in ARCHETYPE_PRESETS {
                                                            let active =
                                                                persona.profile.trim() == preset.profile;
                                                            let preset_hue = neural::persona_color(
                                                                &slugify_persona_name(preset.name),
                                                            );
                                                            let preset_ink = p.ink(preset_hue);
                                                            let title = if active {
                                                                format!(
                                                                    "✓ {} ({})",
                                                                    preset.name, preset.archetype
                                                                )
                                                            } else {
                                                                format!(
                                                                    "{} ({})",
                                                                    preset.name, preset.archetype
                                                                )
                                                            };
                                                            if ui
                                                                .selectable_label(
                                                                    active,
                                                                    RichText::new(&title)
                                                                        .strong()
                                                                        .color(if active {
                                                                            p.text
                                                                        } else {
                                                                            preset_ink
                                                                        }),
                                                                )
                                                                .on_hover_cursor(
                                                                    egui::CursorIcon::PointingHand,
                                                                )
                                                                .clicked()
                                                            {
                                                                persona.name =
                                                                    preset.name.to_owned();
                                                                persona.profile =
                                                                    preset.profile.to_owned();
                                                                ui.close();
                                                            }
                                                            ui.label(
                                                                RichText::new(preset.traits)
                                                                    .size(11.0_f32)
                                                                    .color(p.muted),
                                                            );
                                                            ui.add_space(3.0_f32);
                                                        }
                                                    },
                                                );
                                            },
                                        )
                                        .response
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(
                                            "Swap this persona card to any built-in archetype.",
                                        );
                                        let left_w = ui.available_width().max(1.0_f32);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(left_w, header_row.y),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let slot_tag = format!("PERSONA {}", i + 1);
                                                ui.label(
                                                    RichText::new(&slot_tag)
                                                        .monospace()
                                                        .size(11.0_f32)
                                                        .strong()
                                                        .color(ink),
                                                );
                                                let trimmed_name = persona.name.trim();
                                                if !trimmed_name.is_empty()
                                                    && !trimmed_name.eq_ignore_ascii_case(&slot_tag)
                                                {
                                                    ui.label(
                                                        RichText::new("·")
                                                            .size(12.0_f32)
                                                            .color(p.muted),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            design::display(
                                                                trimmed_name,
                                                                20.0_f32,
                                                            )
                                                            .color(ink),
                                                        )
                                                        .truncate(),
                                                    );
                                                }
                                            },
                                        );
                                    },
                                );
                                ui.add_space(2.0_f32);
                                field(ui, "Persona name", &mut persona.name);
                                if let Some(preset) = preset_for_profile(&persona.profile) {
                                    ui.add_space(4.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        let badge_fill = ink.gamma_multiply(if dark {
                                            0.14_f32
                                        } else {
                                            0.10_f32
                                        });
                                        let badge_ink = p.ink_on(color, badge_fill);
                                        egui::Frame::new()
                                            .fill(badge_fill)
                                            .stroke(egui::Stroke::new(
                                                0.75_f32,
                                                ink.gamma_multiply(if dark {
                                                    0.36_f32
                                                } else {
                                                    0.28_f32
                                                }),
                                            ))
                                            .corner_radius(4)
                                            .inner_margin(egui::Margin::symmetric(5, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(preset.archetype)
                                                        .monospace()
                                                        .size(10.5_f32)
                                                        .color(badge_ink),
                                                );
                                            });
                                        ui.label(
                                            RichText::new(preset.traits)
                                                .size(11.5_f32)
                                                .color(p.muted),
                                        );
                                    });
                                }
                            });
                        });
                        ui.add_space(8.0_f32);
                        let char_label = ui
                            .horizontal(|ui| {
                                let label = ui.label(
                                    RichText::new("Starting character")
                                        .size(13.0_f32)
                                        .strong()
                                        .color(p.text),
                                );
                                design::action_at_right(ui, |ui| {
                                    let trimmed_len = persona.profile.trim().chars().count();
                                    if trimmed_len == 0 {
                                        ui.label(
                                            RichText::new("Required")
                                                .size(11.5_f32)
                                                .color(p.ink_on(theme::ACCENT, card_fill)),
                                        );
                                    } else {
                                        let char_noun = if trimmed_len == 1 { "char" } else { "chars" };
                                        ui.label(
                                            RichText::new(format!(
                                                "id: {slug_id} · {trimmed_len} {char_noun}"
                                            ))
                                            .size(11.5_f32)
                                            .color(p.muted),
                                        );
                                    }
                                });
                                label
                            })
                            .inner;
                        ui.add_space(2.0_f32);
                        ui.add(
                            egui::TextEdit::multiline(&mut persona.profile)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text(
                                    "Describe their traits, temperament, voice, and behavioral tendencies.",
                                ),
                        )
                        .labelled_by(char_label.id);
                        if self.provider_route != 4
                            && (self.provider_route == 3
                                || self.provider_route == 5
                                || !persona.model.trim().is_empty())
                        {
                            ui.add_space(6.0_f32);
                            let or_models = (self.provider_route == 3)
                                .then(|| self.openrouter_models["models"].as_array())
                                .flatten();
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Model (optional)")
                                        .size(12.0_f32)
                                        .color(p.muted),
                                );
                                if let Some(models) = or_models.filter(|m| !m.is_empty()) {
                                    let selected = if persona.model.trim().is_empty() {
                                        "Workspace default"
                                    } else {
                                        persona.model.trim()
                                    };
                                    egui::ComboBox::from_id_salt(("persona-model", i))
                                        .selected_text(selected)
                                        .width(260.0_f32)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut persona.model,
                                                String::new(),
                                                "Workspace default",
                                            );
                                            for choice in models {
                                                if self.openrouter_free_only
                                                    && choice["is_free"] != true
                                                {
                                                    continue;
                                                }
                                                if let Some(slug) = choice["slug"].as_str() {
                                                    let label = if choice["is_free"] == true {
                                                        format!("[FREE] {slug}")
                                                    } else {
                                                        slug.to_owned()
                                                    };
                                                    ui.selectable_value(
                                                        &mut persona.model,
                                                        slug.to_owned(),
                                                        label,
                                                    );
                                                }
                                            }
                                        });
                                } else if self.provider_route == 5 && !colab_models.is_empty() {
                                    let selected = if persona.model.trim().is_empty() {
                                        "Workspace default"
                                    } else {
                                        persona.model.trim()
                                    };
                                    egui::ComboBox::from_id_salt(("persona-colab-model", i))
                                        .selected_text(selected)
                                        .width(260.0_f32)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut persona.model,
                                                String::new(),
                                                "Workspace default",
                                            );
                                            for slug in &colab_models {
                                                ui.selectable_value(
                                                    &mut persona.model,
                                                    slug.clone(),
                                                    slug.as_str(),
                                                );
                                            }
                                        });
                                }
                                ui.add(
                                    egui::TextEdit::singleline(&mut persona.model)
                                        .hint_text("Inherit workspace default model")
                                        .desired_width(220.0_f32),
                                );
                            });
                        }
                    });
                let rect = card.response.rect;
                if rect.height() > 22.0_f32 {
                    let bar = egui::Rect::from_min_max(
                        egui::Pos2::new(rect.left() + 2.0_f32, rect.top() + 9.0_f32),
                        egui::Pos2::new(rect.left() + 5.0_f32, rect.bottom() - 9.0_f32),
                    );
                    ui.painter().rect_filled(bar, 2, ink);
                }
            });
            ui.add_space(8.0_f32);
        }
        if let Some(i) = remove {
            if self.personas.len() > 1 {
                self.personas.remove(i);
            }
        }
        if self.personas.is_empty() {
            egui::Frame::new()
                .fill(p.field)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("Add at least one persona to initialize this workspace.")
                            .size(13.0_f32)
                            .color(p.ink(theme::ACCENT)),
                    );
                });
            ui.add_space(8.0_f32);
        }
        egui::Frame::new()
            .fill(p.field)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 6.0_f32);
                    if ui
                        .button("+  Add persona")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Add a blank custom persona card.")
                        .clicked()
                    {
                        self.personas.push(PersonaDraft {
                            name: format!("Persona {}", self.personas.len() + 1),
                            profile: String::new(),
                            model: String::new(),
                        });
                    }
                    ui.label(
                        RichText::new("ARCHETYPES")
                            .monospace()
                            .size(10.5_f32)
                            .extra_letter_spacing(0.6_f32)
                            .color(p.muted),
                    );
                    for preset in ARCHETYPE_PRESETS {
                        let slug = slugify_persona_name(preset.name);
                        let hue = neural::persona_color(&slug);
                        let present = self
                            .personas
                            .iter()
                            .any(|draft| draft.profile.trim() == preset.profile);
                        let fill = p.panel.lerp_to_gamma(
                            hue,
                            if dark {
                                if present { 0.06_f32 } else { 0.16_f32 }
                            } else if present {
                                0.035_f32
                            } else {
                                0.11_f32
                            },
                        );
                        let base_ink = p.ink_on(hue, fill);
                        let text_ink = if present {
                            p.muted.lerp_to_gamma(base_ink, 0.35_f32)
                        } else {
                            base_ink
                        };
                        let stroke_color = p.border.lerp_to_gamma(
                            hue,
                            if present { 0.22_f32 } else { 0.52_f32 },
                        );
                        let label = if present {
                            format!("+ {} ({}) ✓", preset.name, preset.archetype)
                        } else {
                            format!("+ {} ({})", preset.name, preset.archetype)
                        };
                        let mut text = RichText::new(&label).size(12.0_f32).color(text_ink);
                        if !present {
                            text = text.strong();
                        }
                        let btn = egui::Button::new(text)
                            .fill(fill)
                            .stroke(egui::Stroke::new(1.0_f32, stroke_color))
                            .corner_radius(12);
                        let hover = if present {
                            format!(
                                "Already in draft · click to add another {} ({}) — {}",
                                preset.name, preset.archetype, preset.traits
                            )
                        } else {
                            format!(
                                "Add {} ({}) — {}",
                                preset.name, preset.archetype, preset.traits
                            )
                        };
                        if ui
                            .add(btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(hover)
                            .clicked()
                        {
                            self.personas.push(PersonaDraft {
                                name: preset.name.to_owned(),
                                profile: preset.profile.to_owned(),
                                model: String::new(),
                            });
                        }
                    }
                });
            });
    }

    fn setup_connection(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, route_ready: bool) {
        let colab_needs_action = self.provider_route == 5
            && (self.colab.action_required_summary().is_some()
                || self.colab.has_action_required()
                || self.colab.has_error());
        let card_complete = route_ready && !colab_needs_action;
        let badge = if colab_needs_action {
            ("Action needed", theme::CORAL)
        } else if ((self.provider_route == 0 && self.account["connected"] == true)
            || (self.provider_route == 5 && self.colab.is_selected_running()))
            && card_complete
        {
            ("Connected", theme::GREEN)
        } else if card_complete {
            ("Configured", theme::GREEN)
        } else if self.provider_route == 0 && self.account["connected"] == true {
            ("Choose model", theme::ACCENT)
        } else {
            ("Setup needed", theme::ACCENT)
        };
        let resp = onboarding_card(
            ui,
            "02 · Connection",
            "Model connection",
            "Select how personas authenticate and reach a reasoning model.",
            Some(badge),
            card_complete,
            |ui| self.setup_connection_body(ui, ctx),
        );
        if self.scroll_to_step == Some(1) {
            self.scroll_to_step = None;
            resp.scroll_to_me(Some(egui::Align::TOP));
        }
    }

    fn setup_connection_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        egui::Frame::new()
            .fill(p.field)
            .stroke(egui::Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    let prev_route = self.provider_route;
                    ui.selectable_value(&mut self.provider_route, 0, "Codex account");
                    ui.selectable_value(&mut self.provider_route, 1, "OpenAI API key");
                    ui.selectable_value(&mut self.provider_route, 3, "OpenRouter");
                    ui.selectable_value(&mut self.provider_route, 4, "Local LLM");
                    ui.selectable_value(&mut self.provider_route, 5, "Google Colab");
                    ui.selectable_value(&mut self.provider_route, 2, "Configuration file");
                    if self.provider_route != prev_route {
                        self.error = None;
                        if self.busy && self.cancellable {
                            self.cancellation.cancel();
                            self.openrouter_cancel.store(true, Ordering::Release);
                        }
                        if prev_route == 4 && self.local_llm.busy_pulling {
                            self.local_llm.cancel_pull();
                            self.pending_create_after_local_llm = false;
                        }
                        if prev_route == 5 && self.colab.is_starting() {
                            self.colab.cancel_start();
                            self.pending_create_after_colab = false;
                        }
                        match self.provider_route {
                            0 | 1 => {
                                if self.effort == "default" || self.effort.trim().is_empty() {
                                    self.effort = "high".into();
                                }
                                if self.model.trim().starts_with("hf/") {
                                    self.model.clear();
                                }
                            }
                            3 => {
                                if self.effort == "high" || self.effort.trim().is_empty() {
                                    self.effort = "default".into();
                                }
                                if self.model.trim().starts_with("hf/") {
                                    self.model.clear();
                                }
                            }
                            _ => {}
                        }
                    }
                });
            });
        ui.add_space(10.0_f32);
        if self.provider_route == 5 {
            if self.colab_needs_probe {
                self.colab_needs_probe = false;
                if !self.colab.is_starting() && self.colab.auth_probed() {
                    self.colab.reset_probe();
                    self.colab.trigger_refresh_all(ctx);
                }
            }
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Run open-weight models on Google Colab GPUs and TPUs (T4, L4, G4, A100, H100, v5e1, v6e1) through the official Colab CLI and a local loopback bridge.",
                    )
                    .size(12.5_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            let _ = self.colab.show(
                ui,
                ctx,
                !self.busy && !self.closing,
                Some(280.0_f32),
                true,
            );
        } else if self.provider_route == 4 {
            if self.local_llm_needs_probe {
                self.local_llm_needs_probe = false;
                if !self.local_llm.busy_pulling {
                    self.local_llm.server_status = None;
                    self.local_llm.trigger_probe(ctx);
                }
            }
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Run open-weight GGUF models directly from Hugging Face on your local machine — automatically accelerates on GPU if detected, or runs efficiently on CPU via llama.cpp.",
                    )
                    .size(12.5_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            let _ = self.local_llm.show(
                ui,
                ctx,
                !self.busy && !self.closing,
                Some(300.0_f32),
                true,
            );
        } else if self.provider_route == 3 {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Connect directly to OpenRouter's Responses API. Paste an API key (saved privately with 0600 permissions outside the workspace) or select an existing key file.",
                    )
                    .size(12.5_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            let key_lbl = ui.label(
                RichText::new("OpenRouter API key")
                    .size(12.5_f32)
                    .strong()
                    .color(p.text),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.openrouter_key_input)
                    .password(true)
                    .hint_text("sk-or-v1-… (or leave blank to use the key file below)")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(key_lbl.id);
            ui.add_space(6.0_f32);
            path_field(
                ui,
                ctx,
                "Private key file (optional / saved destination)",
                &mut self.openrouter_key_file,
                "~/.local/state/ai-personas/keys/openrouter.key",
                "Choose key file…",
                false,
                PathFieldTarget::OpenRouterKeyFile,
                &mut self.file_picker,
            );
            ui.add_space(8.0_f32);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Load OpenRouter models")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.load_openrouter_models(ctx);
                }
                ui.checkbox(&mut self.openrouter_free_only, "Free models only");
                if let Some(models) = self.openrouter_models["models"].as_array() {
                    let free_count = models.iter().filter(|m| m["is_free"] == true).count();
                    ui.label(
                        RichText::new(format!(
                            "{} total · {} free",
                            models.len(),
                            free_count
                        ))
                        .size(12.0_f32)
                        .color(p.muted),
                    );
                }
            });
            if let Some(models) = self.openrouter_models["models"]
                .as_array()
                .filter(|m| !m.is_empty())
            {
                ui.add_space(6.0_f32);
                field_with_hint(
                    ui,
                    "Filter models",
                    &mut self.openrouter_model_filter,
                    "Search by provider or name (e.g. nemotron, ernie, gemma)",
                );
                let needle = self.openrouter_model_filter.trim().to_ascii_lowercase();
                let filtered: Vec<&Value> = models
                    .iter()
                    .filter(|m| !self.openrouter_free_only || m["is_free"] == true)
                    .filter(|m| {
                        needle.is_empty()
                            || m["slug"]
                                .as_str()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&needle)
                            || m["display_name"]
                                .as_str()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&needle)
                    })
                    .collect();
                ui.add_space(6.0_f32);
                let selected_label = if self.model.trim().is_empty() {
                    format!("Choose a model ({} shown)", filtered.len())
                } else {
                    self.model.trim().to_owned()
                };
                egui::ComboBox::from_id_salt("openrouter-default-model")
                    .selected_text(selected_label)
                    .width(ui.available_width().min(480.0_f32))
                    .show_ui(ui, |ui| {
                        for choice in &filtered {
                            if let Some(slug) = choice["slug"].as_str() {
                                let name = choice["display_name"].as_str().unwrap_or(slug);
                                let ctx_k = choice["context_length"]
                                    .as_u64()
                                    .map(|c| format!(" · {}k", c / 1000))
                                    .unwrap_or_default();
                                let tag = if choice["is_free"] == true {
                                    "[FREE] "
                                } else {
                                    ""
                                };
                                let label = format!("{tag}{slug} ({name}{ctx_k})");
                                if ui
                                    .selectable_value(&mut self.model, slug.to_owned(), label)
                                    .changed()
                                {
                                    if self.effort.trim().is_empty() {
                                        self.effort = "default".into();
                                    }
                                }
                            }
                        }
                    });
            }
            ui.add_space(8.0_f32);
            if ui.available_width() >= 450.0_f32 {
                let avail = ui.available_width();
                let gap = 12.0_f32;
                let usable = (avail - gap).max(1.0_f32);
                let model_w = (usable * 0.58_f32).floor();
                let effort_w = (usable - model_w).max(1.0_f32);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.vertical(|ui| {
                        ui.set_width(model_w);
                        field_with_hint(
                            ui,
                            "Default model slug",
                            &mut self.model,
                            "e.g. anthropic/claude-sonnet-4.5",
                        );
                    });
                    ui.vertical(|ui| {
                        ui.set_width(effort_w);
                        field_with_hint(
                            ui,
                            "Reasoning effort",
                            &mut self.effort,
                            "default, low, medium, high",
                        );
                    });
                });
            } else {
                field_with_hint(
                    ui,
                    "Default model slug",
                    &mut self.model,
                    "e.g. anthropic/claude-sonnet-4.5",
                );
                ui.add_space(6.0_f32);
                field_with_hint(
                    ui,
                    "Reasoning effort",
                    &mut self.effort,
                    "default, low, medium, high",
                );
            }
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                ui.label(RichText::new("Quick effort:").size(11.5_f32).color(p.muted));
                for level in ["default", "low", "medium", "high"] {
                    ui.selectable_value(&mut self.effort, level.into(), level)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                }
            });
        } else if self.provider_route == 1 {
            path_field(
                ui,
                ctx,
                "Private key file",
                &mut self.platform_key,
                "Path to private key or credential file",
                "Choose key file…",
                false,
                PathFieldTarget::PlatformKey,
                &mut self.file_picker,
            );
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Use a private text file containing your key or an existing Studio credential file.",
                    )
                    .size(12.5_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(8.0_f32);
            if ui.available_width() >= 340.0_f32 {
                let gap = ui.spacing().item_spacing.x;
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0_f32;
                    ui.columns(2, |cols| {
                        cols[0].spacing_mut().item_spacing.x = gap;
                        cols[1].spacing_mut().item_spacing.x = gap;
                        field_with_hint(&mut cols[0], "Model", &mut self.model, "e.g. gpt-6.2-astra");
                        field_with_hint(
                            &mut cols[1],
                            "Reasoning effort",
                            &mut self.effort,
                            "low, medium, high, xhigh",
                        );
                    });
                });
            } else {
                field_with_hint(ui, "Model", &mut self.model, "e.g. gpt-6.2-astra");
                ui.add_space(6.0_f32);
                field_with_hint(
                    ui,
                    "Reasoning effort",
                    &mut self.effort,
                    "low, medium, high, xhigh",
                );
            }
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                ui.label(RichText::new("Quick effort:").size(11.5_f32).color(p.muted));
                for level in ["low", "medium", "high", "xhigh"] {
                    ui.selectable_value(&mut self.effort, level.into(), level)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                }
            });
        } else if self.provider_route == 2 {
            path_field(
                ui,
                ctx,
                "Provider configuration file",
                &mut self.provider_file,
                "Path to provider configuration file",
                "Choose file…",
                false,
                PathFieldTarget::ProviderFile,
                &mut self.file_picker,
            );
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Uses that file's model, reasoning and credential references from this process's environment.",
                    )
                    .size(12.5_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Use your Codex account connection. Persona reasoning calls the provider directly.",
                    )
                    .size(13.0_f32)
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Check account").clicked() {
                    self.account_action(ctx, None);
                }
                if ui.button("Sign in").clicked() {
                    self.account_action(ctx, Some(false));
                }
                if ui.button("Device sign-in").clicked() {
                    self.account_action(ctx, Some(true));
                }
                if ui.button("Load models").clicked() {
                    self.load_models(ctx, false);
                }
            });
            if !self.account.is_null() {
                ui.add_space(8.0_f32);
                let connected = self.account["connected"] == true;
                let tint = if connected {
                    theme::GREEN
                } else {
                    theme::ACCENT
                };
                let card_fill = p
                    .panel
                    .lerp_to_gamma(tint, if dark { 0.10_f32 } else { 0.09_f32 });
                let tint_ink = p.ink_on(tint, card_fill);
                egui::Frame::new()
                    .fill(card_fill)
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if dark {
                            tint.gamma_multiply(0.42_f32)
                        } else {
                            tint_ink.gamma_multiply(0.28_f32)
                        },
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if connected {
                            ui.horizontal_wrapped(|ui| {
                                let (dot, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(8.0_f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(dot.center(), 4.0_f32, tint_ink);
                                ui.label(
                                    RichText::new(format!(
                                        "Connected: {}",
                                        self.account["email"]
                                            .as_str()
                                            .unwrap_or("Codex account")
                                    ))
                                    .size(13.0_f32)
                                    .strong()
                                    .color(p.text),
                                );
                                if let Some(plan) = self.account["plan"]
                                    .as_str()
                                    .filter(|s| !s.trim().is_empty())
                                {
                                    theme::badge(ui, plan, theme::GREEN);
                                }
                            });
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "Sign in with a ChatGPT account to use this connection.",
                                    )
                                    .size(13.0_f32)
                                    .color(tint_ink),
                                )
                                .wrap(),
                            );
                        }
                    });
            }
            ui.add_space(8.0_f32);
            if let Some(models) = self.models["models"].as_array().filter(|m| !m.is_empty()) {
                let trimmed_model = self.model.trim();
                let selected_display: String = if trimmed_model.is_empty() {
                    "Choose a model".to_owned()
                } else {
                    models
                        .iter()
                        .find(|m| m["slug"].as_str() == Some(trimmed_model))
                        .and_then(|m| m["display_name"].as_str())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(trimmed_model)
                        .to_owned()
                };
                let selected_efforts: Vec<String> = models
                    .iter()
                    .find(|m| m["slug"].as_str() == Some(trimmed_model))
                    .and_then(|m| m["efforts"].as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|e| e["label"].as_str().or_else(|| e.as_str()))
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let effort_choices: Vec<String> = if selected_efforts.is_empty() {
                    ["low", "medium", "high", "xhigh"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect()
                } else {
                    selected_efforts
                };
                let trimmed_effort = self.effort.trim();
                let effort_selected: String = if trimmed_effort.is_empty() {
                    "Choose effort".to_owned()
                } else {
                    trimmed_effort.to_owned()
                };
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Model")
                                .size(12.5_f32)
                                .strong()
                                .color(p.text),
                        );
                        egui::ComboBox::from_id_salt("new-model")
                            .selected_text(selected_display.as_str())
                            .show_ui(ui, |ui| {
                                for choice in models {
                                    if let Some(slug) = choice["slug"].as_str() {
                                        if ui
                                            .selectable_value(
                                                &mut self.model,
                                                slug.into(),
                                                choice["display_name"].as_str().unwrap_or(slug),
                                            )
                                            .changed()
                                        {
                                            let choice_efforts: Vec<&str> = choice["efforts"]
                                                .as_array()
                                                .map(|arr| {
                                                    arr.iter()
                                                        .filter_map(|e| {
                                                            e["label"]
                                                                .as_str()
                                                                .or_else(|| e.as_str())
                                                        })
                                                        .map(str::trim)
                                                        .filter(|s| !s.is_empty())
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            let current_effort = self.effort.trim();
                                            let unsupported = !choice_efforts.is_empty()
                                                && !choice_efforts
                                                    .iter()
                                                    .any(|e| *e == current_effort);
                                            if current_effort.is_empty() || unsupported {
                                                let def = choice["default_effort"]
                                                    .as_str()
                                                    .unwrap_or("")
                                                    .trim();
                                                if !def.is_empty() {
                                                    self.effort = def.into();
                                                }
                                            }
                                        }
                                    }
                                }
                            });
                    });
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Reasoning effort")
                                .size(12.5_f32)
                                .strong()
                                .color(p.text),
                        );
                        egui::ComboBox::from_id_salt("new-effort")
                            .selected_text(effort_selected.as_str())
                            .show_ui(ui, |ui| {
                                for label in &effort_choices {
                                    ui.selectable_value(
                                        &mut self.effort,
                                        label.clone(),
                                        label.as_str(),
                                    );
                                }
                            });
                    });
                });
                ui.add_space(6.0_f32);
                field_with_hint(
                    ui,
                    "Model slug",
                    &mut self.model,
                    "Pick above or type directly, e.g. gpt-6.2-astra",
                );
            } else {
                if ui.available_width() >= 340.0_f32 {
                    let gap = ui.spacing().item_spacing.x;
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0_f32;
                        ui.columns(2, |cols| {
                            cols[0].spacing_mut().item_spacing.x = gap;
                            cols[1].spacing_mut().item_spacing.x = gap;
                            field_with_hint(
                                &mut cols[0],
                                "Model",
                                &mut self.model,
                                "e.g. gpt-6.2-astra",
                            );
                            field_with_hint(
                                &mut cols[1],
                                "Reasoning effort",
                                &mut self.effort,
                                "low, medium, high, xhigh",
                            );
                        });
                    });
                } else {
                    field_with_hint(ui, "Model", &mut self.model, "e.g. gpt-6.2-astra");
                    ui.add_space(6.0_f32);
                    field_with_hint(
                        ui,
                        "Reasoning effort",
                        &mut self.effort,
                        "low, medium, high, xhigh",
                    );
                }
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.label(RichText::new("Quick effort:").size(11.5_f32).color(p.muted));
                    for level in ["low", "medium", "high", "xhigh"] {
                        ui.selectable_value(&mut self.effort, level.into(), level)
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });
                ui.add_space(3.0_f32);
                let hint_text = self.codex_models_hint.as_deref().unwrap_or(
                    "Enter a model slug directly or click Load models above to pick from your Codex catalogue.",
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(hint_text)
                            .size(12.0_f32)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            }
            if !self.model.trim().is_empty() {
                ui.add_space(8.0_f32);
                let model = self.model.trim();
                let effort = self.effort.trim();
                let summary = if effort.is_empty() {
                    format!("{model}  ·  effort unset")
                } else {
                    format!("{model}  ·  {effort} reasoning")
                };
                egui::Frame::new()
                    .fill(p.header)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new("ACTIVE MODEL")
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(p.ink(p.accent)),
                            );
                            ui.label(
                                RichText::new(summary)
                                    .size(13.0_f32)
                                    .strong()
                                    .color(p.text),
                            );
                        });
                    });
            }
            ui.add_space(6.0_f32);
            ui.collapsing("Advanced Codex paths & manual model override", |ui| {
                ui.add_space(4.0_f32);
                field(ui, "Codex executable", &mut self.codex.executable);
                ui.add_space(4.0_f32);
                field(ui, "Account home", &mut self.codex.host_home);
                ui.add_space(4.0_f32);
                field(ui, "Codex home", &mut self.codex.codex_home);
                ui.add_space(4.0_f32);
                field_with_hint(ui, "Model override", &mut self.model, "e.g. gpt-6.2-astra");
                ui.add_space(4.0_f32);
                field_with_hint(
                    ui,
                    "Reasoning effort override",
                    &mut self.effort,
                    "low, medium, high, xhigh",
                );
            });
        }
    }

    fn setup_first_task(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let has_brief = !self.initial_brief.trim().is_empty();
        let badge = if has_brief && self.auto_run_brief {
            ("Auto-start", theme::GREEN)
        } else if has_brief {
            ("Brief queued", p.accent)
        } else {
            ("Optional", p.muted)
        };
        onboarding_card(
            ui,
            "Optional · First task",
            "First task / brief",
            "Describe a task right here to issue it to your ensemble as soon as the workspace opens, or leave blank to explore the studio first.",
            Some(badge),
            has_brief,
            |ui| {
                let brief_label = ui
                    .horizontal(|ui| {
                        let label = ui.label(
                            RichText::new("Task brief")
                                .size(13.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        design::action_at_right(ui, |ui| {
                            let trimmed_len = self.initial_brief.trim().chars().count();
                            if trimmed_len > 0 {
                                let char_noun = if trimmed_len == 1 { "char" } else { "chars" };
                                ui.label(
                                    RichText::new(format!("{trimmed_len} {char_noun}"))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Optional")
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                        label
                    })
                    .inner;
                ui.add_space(2.0_f32);
                let brief_resp = ui
                    .add(
                        egui::TextEdit::multiline(&mut self.initial_brief)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                "Optional: describe your task here to start immediately (or leave blank to open the studio first)...",
                            ),
                    )
                    .labelled_by(brief_label.id);
                if brief_resp.changed() {
                    self.sync_auto_workspace_paths();
                }
                if !self.initial_brief.trim().is_empty() {
                    ui.add_space(6.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut self.auto_run_brief, "Start personas working immediately");
                    });
                    let count = self.personas.len();
                    let noun = if count == 1 { "persona" } else { "personas" };
                    let note = if self.auto_run_brief {
                        format!(
                            "Invites all {count} {noun} and begins the run automatically once the workspace opens."
                        )
                    } else {
                        format!(
                            "Invites all {count} {noun} and opens the studio paused so you can review before starting."
                        )
                    };
                    ui.add(
                        egui::Label::new(RichText::new(note).size(12.0_f32).color(p.muted)).wrap(),
                    );
                }
            },
        );
    }

    fn setup_workspace(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, progress: &SetupProgress) {
        let badge = if progress.missing.is_empty() {
            ("Ready to create", theme::GREEN)
        } else if progress.workspace_ready {
            ("Paths set", theme::GREEN)
        } else {
            ("Needs paths", theme::ACCENT)
        };
        let resp = onboarding_card(
            ui,
            "03 · Workspace",
            "Workspace locations",
            "Choose the project folder and where saved workspace state is stored.",
            Some(badge),
            progress.workspace_ready,
            |ui| self.setup_workspace_body(ui, ctx),
        );
        if self.scroll_to_step == Some(2) {
            self.scroll_to_step = None;
            resp.scroll_to_me(Some(egui::Align::TOP));
        }
    }

    fn setup_workspace_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = theme::palette(ui);
        if path_field(
            ui,
            ctx,
            "Working folder",
            &mut self.working_directory,
            "Folder containing project files",
            "Browse…",
            true,
            PathFieldTarget::WorkingDirectory,
            &mut self.file_picker,
        ) {
            self.working_dir_customized = !self.working_directory.trim().is_empty();
        }
        ui.add_space(2.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Choose the folder containing the files this group can import. Deliveries can be exported from the studio.",
                )
                .size(12.0_f32)
                .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(5.0_f32);
        ui.collapsing("Workspace state location", |ui| {
            ui.add_space(4.0_f32);
            if path_field(
                ui,
                ctx,
                "New workspace state folder",
                &mut self.state_root,
                "Empty folder for saved workspace state",
                "Browse…",
                true,
                PathFieldTarget::StateRoot,
                &mut self.file_picker,
            ) {
                self.state_root_customized = !self.state_root.trim().is_empty();
            }
        });
    }
}

struct SetupProgress {
    ensemble_ready: bool,
    connection_ready: bool,
    workspace_ready: bool,
    missing: Vec<Cow<'static, str>>,
}

struct OnboardingStepSpec<'a> {
    number: &'a str,
    title: &'a str,
    detail: String,
    status_text: &'a str,
    status_color: Color32,
    complete: bool,
    active: bool,
}

fn paint_onboarding_step_cell(ui: &mut egui::Ui, step: &OnboardingStepSpec<'_>) -> bool {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let (r, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 54.0_f32), egui::Sense::click());
    let hovered = response.hovered() || response.has_focus();
    let ui_ref: &egui::Ui = ui;
    let painter = ui_ref.painter();

    let alert_hue = (!step.complete
        && (step.status_color == theme::CORAL || step.status_color == p.amber))
        .then_some(step.status_color);
    let state_hue = if step.complete {
        theme::GREEN
    } else if let Some(hue) = alert_hue {
        hue
    } else if step.active {
        p.accent
    } else {
        p.border
    };
    let base_fill = if step.complete {
        p.panel
            .lerp_to_gamma(theme::GREEN, if dark { 0.06_f32 } else { 0.045_f32 })
    } else if let Some(hue) = alert_hue {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.08_f32 } else { 0.05_f32 })
    } else if step.active {
        p.panel
            .lerp_to_gamma(p.accent, if dark { 0.075_f32 } else { 0.045_f32 })
    } else {
        p.panel
    };
    let fill = if hovered {
        base_fill.lerp_to_gamma(p.hover, if dark { 0.50_f32 } else { 0.42_f32 })
    } else {
        base_fill
    };
    let has_emphasis = step.complete || alert_hue.is_some() || step.active;
    let state_ink = if has_emphasis {
        p.ink_on(state_hue, fill)
    } else {
        p.muted
    };
    let border = if response.has_focus() {
        p.accent
    } else if hovered {
        if has_emphasis {
            state_ink
        } else {
            p.muted
        }
    } else if step.complete {
        if dark {
            theme::GREEN.gamma_multiply(0.42_f32)
        } else {
            p.ink(theme::GREEN).gamma_multiply(0.28_f32)
        }
    } else if let Some(hue) = alert_hue {
        p.border_for(hue)
    } else if step.active {
        if dark {
            p.accent.gamma_multiply(0.48_f32)
        } else {
            p.ink(p.accent).gamma_multiply(0.32_f32)
        }
    } else {
        p.border
    };
    painter.rect(
        r,
        8,
        fill,
        egui::Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );

    if r.width() > 24.0_f32 {
        let bar = egui::Rect::from_min_max(
            egui::Pos2::new(r.left() + 8.0_f32, r.top() + 1.0_f32),
            egui::Pos2::new(r.right() - 8.0_f32, r.top() + 3.5_f32),
        );
        let bar_color = if has_emphasis {
            state_ink
        } else {
            p.panel.lerp_to_gamma(p.border, 0.55_f32)
        };
        painter.rect_filled(
            bar,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 2,
                se: 2,
            },
            bar_color,
        );
    }

    let badge_rect = egui::Rect::from_center_size(
        egui::Pos2::new(r.left() + 26.0_f32, r.center().y + 1.0_f32),
        egui::Vec2::splat(28.0_f32),
    );
    let badge_fill = if step.complete {
        p.panel
            .lerp_to_gamma(theme::GREEN, if dark { 0.24_f32 } else { 0.14_f32 })
    } else if let Some(hue) = alert_hue {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.24_f32 } else { 0.14_f32 })
    } else if step.active {
        p.panel
            .lerp_to_gamma(p.accent, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        p.header
    };
    let badge_ink = if step.complete {
        p.ink_on(theme::GREEN, badge_fill)
    } else if let Some(hue) = alert_hue {
        p.ink_on(hue, badge_fill)
    } else if step.active {
        p.ink_on(p.accent, badge_fill)
    } else {
        p.muted
    };
    let badge_border = if has_emphasis {
        border
    } else {
        p.border
    };
    painter.rect(
        badge_rect,
        8,
        badge_fill,
        egui::Stroke::new(1.0_f32, badge_border),
        egui::StrokeKind::Inside,
    );
    if step.complete {
        let c = badge_rect.center();
        painter.add(egui::Shape::line(
            vec![
                egui::Pos2::new(c.x - 5.0_f32, c.y + 0.5_f32),
                egui::Pos2::new(c.x - 1.5_f32, c.y + 4.0_f32),
                egui::Pos2::new(c.x + 5.5_f32, c.y - 3.5_f32),
            ],
            egui::Stroke::new(1.8_f32, badge_ink),
        ));
    } else {
        painter.text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            step.number,
            egui::FontId::monospace(11.5_f32),
            badge_ink,
        );
    }

    let text_left = badge_rect.right() + 10.0_f32;
    let text_right = r.right() - 12.0_f32;
    let total_text_w = (text_right - text_left).max(1.0_f32);

    let pill_fill = p
        .panel
        .lerp_to_gamma(step.status_color, if dark { 0.18_f32 } else { 0.11_f32 });
    let pill_ink = p.ink_on(step.status_color, pill_fill);
    let pill_galley = egui::WidgetText::from(
        RichText::new(step.status_text)
            .size(11.0_f32)
            .strong()
            .color(pill_ink),
    )
    .into_galley(
        ui_ref,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let pill_w = pill_galley.size().x + 12.0_f32;
    let pill_h = 20.0_f32;
    let show_pill = total_text_w > pill_w + 68.0_f32;
    let title_max_w = if show_pill {
        (total_text_w - pill_w - 8.0_f32).max(1.0_f32)
    } else {
        total_text_w
    };
    let title_y = r.top() + 9.0_f32;
    let title_galley = egui::WidgetText::from(
        RichText::new(step.title)
            .size(14.0_f32)
            .strong()
            .color(p.text),
    )
    .into_galley(
        ui_ref,
        Some(egui::TextWrapMode::Truncate),
        title_max_w,
        egui::TextStyle::Body,
    );
    let title_h = title_galley.size().y;
    painter.galley(egui::Pos2::new(text_left, title_y), title_galley, p.text);

    if show_pill {
        let pill_cy = title_y + title_h * 0.5_f32;
        let pill_rect = egui::Rect::from_min_max(
            egui::Pos2::new(text_right - pill_w, pill_cy - pill_h * 0.5_f32),
            egui::Pos2::new(text_right, pill_cy + pill_h * 0.5_f32),
        );
        let pill_border = if dark {
            step.status_color.gamma_multiply(0.38_f32)
        } else {
            pill_ink.gamma_multiply(0.26_f32)
        };
        painter.rect(
            pill_rect,
            10,
            pill_fill,
            egui::Stroke::new(1.0_f32, pill_border),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            egui::Pos2::new(
                pill_rect.center().x - pill_galley.size().x * 0.5_f32,
                pill_rect.center().y - pill_galley.size().y * 0.5_f32,
            ),
            pill_galley,
            pill_ink,
        );
    }

    let detail_color = if let Some(hue) = alert_hue {
        p.ink_on(hue, fill)
    } else {
        p.muted
    };
    let detail_galley = egui::WidgetText::from(
        RichText::new(step.detail.as_str())
            .size(12.0_f32)
            .color(detail_color),
    )
    .into_galley(
        ui_ref,
        Some(egui::TextWrapMode::Truncate),
        total_text_w,
        egui::TextStyle::Body,
    );
    let detail_y = (r.bottom() - 9.0_f32 - detail_galley.size().y)
        .max(title_y + title_h + 2.0_f32);
    painter.galley(egui::Pos2::new(text_left, detail_y), detail_galley, detail_color);

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "Jump to Step {} · {}: {} ({})",
            step.number, step.title, step.detail, step.status_text
        ))
        .clicked()
}

impl Drop for App {
    fn drop(&mut self) {
        self.cancellation.cancel();
        self.openrouter_cancel.store(true, Ordering::Release);
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
        if self.colab.is_starting() {
            self.colab.cancel_start();
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.cancellation.cancel();
        self.openrouter_cancel.store(true, Ordering::Release);
        self.pending_create_after_local_llm = false;
        self.pending_create_after_colab = false;
        if self.local_llm.busy_pulling {
            self.local_llm.cancel_pull();
        }
        if self.colab.is_starting() {
            self.colab.cancel_start();
        }
        if let Some(mut workspace) = self.workspace.take() {
            workspace.on_exit(gl);
            drop(workspace);
        }
        ai_personas::local_llm::runtime::stop_if_owned_by_pid(std::process::id());
        let _ = ai_personas::colab_cli::runtime::stop_if_owned_by_pid(std::process::id());
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.signal_close.swap(false, Ordering::AcqRel) {
            self.cancellation.cancel();
            self.openrouter_cancel.store(true, Ordering::Release);
            self.pending_create_after_local_llm = false;
            self.pending_create_after_colab = false;
            if self.local_llm.busy_pulling {
                self.local_llm.cancel_pull();
            }
            if self.colab.is_starting() {
                self.colab.cancel_start();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.drain(ctx);
        if let Some(reader) = &self.library_read {
            match reader.try_recv() {
                Ok(saved) => { self.saved = saved; self.library_read = None; }
                Err(mpsc::TryRecvError::Disconnected) => self.library_read = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(workspace) = &mut self.workspace {
            workspace.update(ctx, frame);
            if let Some(next_root) = workspace.switch_workspace.take() {
                workspace.on_exit(self.gl.as_deref());
                self.workspace = None;
                self.open(ctx, next_root);
                return;
            }
            if workspace.show_library {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title("Persona Studio".into()));
                workspace.on_exit(self.gl.as_deref());
                self.workspace = None;
                self.library_read = Some(read_library(ctx));
                self.create_mode = false;
                self.was_create_mode = false;
                self.pending_create_after_local_llm = false;
                self.pending_create_after_colab = false;
                self.local_llm_needs_probe = true;
                self.local_llm.server_status = None;
                self.colab_needs_probe = true;
                self.error = None;
                self.codex_models_hint = None;
                self.library_dark = ctx.style().visuals.dark_mode;
                theme::apply(ctx, self.library_dark, ctx.zoom_factor());
            }
            return;
        }
        let _ = self.local_llm.poll(ctx);
        if (self.create_mode && self.provider_route == 5)
            || self.colab.is_busy()
            || self.pending_create_after_colab
        {
            let _ = self.colab.poll(ctx);
        }
        if self.pending_create_after_local_llm && !self.local_llm.busy_pulling {
            self.pending_create_after_local_llm = false;
            if !self.closing
                && self.create_mode
                && self.provider_route == 4
                && self.local_llm.error.is_none()
                && self.local_llm.is_selected_running()
            {
                self.create_now(ctx, false);
            }
        }
        if self.pending_create_after_colab && !self.colab.is_starting() {
            self.pending_create_after_colab = false;
            if !self.closing
                && self.create_mode
                && self.provider_route == 5
                && !self.colab.has_error()
                && self.colab.is_selected_running()
            {
                self.create_now(ctx, false);
            }
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (self.busy
                || self.local_llm.busy_pulling
                || self.colab.is_starting()
                || self.colab.is_stopping())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !self.closing {
                self.closing = true;
                self.pending_create_after_local_llm = false;
                self.pending_create_after_colab = false;
                self.cancellation.cancel();
                self.openrouter_cancel.store(true, Ordering::Release);
                if self.local_llm.busy_pulling {
                    self.local_llm.cancel_pull();
                }
                if self.colab.is_starting() {
                    self.colab.cancel_start();
                }
            }
        }
        if self.closing
            && !self.busy
            && !self.local_llm.busy_pulling
            && !self.colab.is_starting()
            && !self.colab.is_stopping()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.llm_tracker.poll(false, self.show_global_tracker) {
            ctx.request_repaint();
        }
        let _timing = super::timings::frame(ctx, frame);
        self.library(ctx);
        if self.was_create_mode && !self.create_mode {
            self.was_create_mode = false;
            self.pending_create_after_local_llm = false;
            self.pending_create_after_colab = false;
            if self.local_llm.busy_pulling {
                self.local_llm.cancel_pull();
            }
            if self.colab.is_starting() {
                self.colab.cancel_start();
            }
        }
    }
}

impl App {
    fn connection_status(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui);
        let mut dismiss_error = false;
        if let Some(error) = &self.error {
            let err_fill = p.wash(theme::CORAL);
            let err_ink = p.ink_on(theme::CORAL, err_fill);
            egui::Frame::new()
                .fill(err_fill)
                .stroke(egui::Stroke::new(1.0_f32, p.border_for(theme::CORAL)))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::ghost_btn(ui, "Dismiss").clicked() {
                                dismiss_error = true;
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error.as_str())
                                                .size(13.5_f32)
                                                .color(err_ink),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        });
                    });
                });
            ui.add_space(8.0_f32);
        }
        if dismiss_error {
            self.error = None;
        }
        let login_url = ["url", "auth_url", "verification_url"]
            .into_iter()
            .find_map(|key| self.login_event[key].as_str())
            .filter(|url| url.starts_with("https://"))
            .map(str::to_owned);
        let login_code = self.login_event["user_code"]
            .as_str()
            .or(self.login_event["code"].as_str())
            .map(str::to_owned);
        if self.closing || self.busy || login_url.is_some() || login_code.is_some() {
            egui::Frame::new()
                .fill(p.panel)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if self.closing {
                        let msg = if self.local_llm.busy_pulling {
                            "Closing… cancelling active Local LLM download / startup…"
                        } else if self.colab.is_starting() {
                            "Closing… cancelling active Google Colab provisioning…"
                        } else if self.colab.is_stopping() {
                            "Closing… waiting for Google Colab VM release to finish…"
                        } else if self.cancellable {
                            "Closing… cancelling active connection…"
                        } else {
                            "Closing… waiting for current workspace operation to finish safely…"
                        };
                        ui.horizontal_wrapped(|ui| {
                            design::inline_calm_spinner(ui, 14.0_f32, p.ink(theme::ACCENT));
                            ui.label(RichText::new(msg).strong().color(p.ink(theme::ACCENT)));
                        });
                    } else if self.busy {
                        ui.horizontal_wrapped(|ui| {
                            design::inline_calm_spinner(ui, 14.0_f32, p.accent);
                            ui.label(RichText::new("Working…").strong().color(p.text));
                            if self.cancellable && ui.button("Cancel connection").clicked() {
                                self.cancellation.cancel();
                                self.openrouter_cancel.store(true, Ordering::Release);
                                if self.local_llm.busy_pulling {
                                    self.local_llm.cancel_pull();
                                }
                                if self.colab.is_starting() {
                                    self.colab.cancel_start();
                                }
                            }
                        });
                    }
                    if let Some(url) = &login_url {
                        ui.hyperlink_to("Open sign-in", url.as_str());
                    }
                    if let Some(code) = &login_code {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                            ui.label(RichText::new("Code:").size(13.0_f32).color(p.muted));
                            ui.label(
                                RichText::new(code.as_str())
                                    .monospace()
                                    .strong()
                                    .size(14.0_f32)
                                    .color(p.ink(p.accent)),
                            );
                            let copy_id = ui.id().with(("device-code-copy", code.as_str()));
                            let now = ui.input(|i| i.time);
                            let copied_at = ui.ctx().data(|d| d.get_temp::<f64>(copy_id));
                            let just_copied =
                                copied_at.is_some_and(|t| now >= t && (now - t) < 1.5_f64);
                            if just_copied {
                                ui.ctx().request_repaint_after(
                                    std::time::Duration::from_millis(250),
                                );
                            }
                            if ui
                                .small_button(if just_copied { "Copied" } else { "Copy code" })
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text("Copy device sign-in code to clipboard")
                                .clicked()
                            {
                                ui.ctx().copy_text(code.clone());
                                ui.ctx().data_mut(|d| d.insert_temp(copy_id, now));
                            }
                        });
                    }
                });
            ui.add_space(8.0_f32);
        }
    }
}
