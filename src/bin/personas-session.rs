//! Machine-readable Stage 1 boundary. Not an interactive onboarding wizard.
//! New commands have static errors; existing ai-personas/personas-auth stay intact.
use ai_personas::launch::session::{self, NeedRequest, SessionRequest, SessionRoute};
use ai_personas::launch::episode_selection;
use clap::{error::ErrorKind, Parser, Subcommand};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "personas-session",
    version,
    about = "Operator-only saved-launch inspection, keyed intake and single-use sessions"
)]
struct Cli {
    /// Runtime state directory for each operation. Relative paths and symlinks
    /// resolve to the actual directory.
    #[arg(long, global = true)]
    state_root: Option<PathBuf>,
    /// Required for every operation: operator attribution matching the runtime or bootstrap request.
    #[arg(long, global = true)]
    operator: Option<String>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Preview or atomically initialize an exact fresh launch; never repair/reset a Store.
    Bootstrap {
        file: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    /// No owner recovery, credential resolution, grants or inference. Metered reads.
    Inspect {
        #[arg(long)]
        after: Option<String>,
        #[arg(long, default_value_t = 8)]
        limit: usize,
    },
    /// Coherent desktop panels from a single read snapshot; no inference.
    DesktopSnapshot {
        #[arg(long)]
        work: Option<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        conversation: bool,
    },
    /// Read-only JSON-line requests; reuses decoding at an unchanged store epoch.
    DesktopSnapshotServer,
    /// Record a need once, without inference, under existing configured authority.
    Intake {
        #[arg(long)]
        id: String,
        #[arg(long)]
        require_acceptance: bool,
        need: String,
    },
    /// Open voluntary exploration or conversation without an assigned task.
    /// Records one activity per ID; starts no model call and never resumes a participant.
    OptionalActivity {
        #[arg(long)]
        id: String,
        /// Invite these existing personas; omit to invite the current cohort.
        #[arg(long = "persona")]
        personas: Vec<String>,
    },
    /// Run eligible participants and automatically admitted descendants without a call quota.
    ///
    /// A fresh session records a new identity and preserves participant Stop/Pause.
    /// A stopped or individually paused participant needs an explicit resume first.
    /// Repeating a recorded session ID returns its retained outcome without dispatching.
    Run {
        #[arg(long)]
        id: String,
        #[arg(long)]
        work: String,
        /// Retained command-line metadata; invoking run is the explicit action.
        #[arg(long)]
        authorize_run: bool,
        /// Exact launch reference previously inspected for this session.
        #[arg(long)]
        expected_launch: Option<PathBuf>,
        /// Exact existing intake grant {id, sha256}; enables no work opportunity by itself.
        #[arg(long)]
        intake_delegation: Option<PathBuf>,
        /// Explicit existing SIWC vault. No sign-in, refresh, export or fallback.
        #[arg(long)]
        vault: Option<PathBuf>,
        #[arg(long, requires = "vault", conflicts_with_all = ["codex_executable", "authorize_codex_auth_only"])]
        authorize_native: bool,
        /// Explicit trusted Codex executable; used only for auth-only app-server JSON-RPC.
        #[arg(long, requires_all = ["host_home", "codex_home"], conflicts_with_all = ["vault", "authorize_native"])]
        codex_executable: Option<PathBuf>,
        /// Explicit non-secret HOME for the selected auth-only process.
        #[arg(long, requires = "codex_executable", conflicts_with_all = ["vault", "authorize_native"])]
        host_home: Option<PathBuf>,
        /// Explicit existing Codex state directory; selecting it does not export its contents.
        #[arg(long, requires = "codex_executable", conflicts_with_all = ["vault", "authorize_native"])]
        codex_home: Option<PathBuf>,
        /// Historical command-line metadata. The selected Codex route requests auth status
        /// and may refresh credentials even when refreshToken=false.
        #[arg(long, requires_all = ["codex_executable", "host_home", "codex_home"], conflicts_with_all = ["vault", "authorize_native"])]
        authorize_codex_auth_only: bool,
    },
    /// Retained session metadata only. Unrecorded outcome never authorizes replay.
    SessionStatus {
        #[arg(long)]
        id: String,
    },
    /// Retained messages from a session's exact call range and requester scope. No inference.
    SessionMessages {
        #[arg(long)]
        id: String,
    },
    /// Current retained result in its requester scope; no cached output replay.
    Result {
        work: String,
        #[arg(long)]
        export_directory: Option<PathBuf>,
    },
    /// Current permitted shared questions, replies and conclusions; no inference.
    Questions { work: String },
    /// Retained requester and peer communication, and accepted responsibilities. No inference.
    Conversation { work: String },
    /// Inspect current and available delegation sources; no inference.
    IntakeSourceSnapshot { work: String },
    /// Select a source without changing scope, participation or continuation.
    SelectIntakeSource { file: PathBuf },
    /// Retained characteristic guidance and optional exact accepted-call evidence.
    Development {
        persona: String,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        invocation: Option<String>,
    },
    /// Deposit exact attributed requester feedback; replay creates no duplicate.
    Feedback { file: PathBuf },
    /// Inspect the current scope and exact references for an operator task amendment.
    AmendWorkSnapshot { work: String },
    /// Adopt an explicit keyed task amendment and request resumption. No inference.
    AmendWork { file: PathBuf },
    /// Reply to an exact shared question without inference or an explicit resume.
    AnswerQuestion { file: PathBuf },
    /// Permit one participant to reconsider existing work without accepting for them.
    ///
    /// The file contains the exact participant, work and inspected state references.
    /// A definitively rejected response or prelaunch rejection can be retired here;
    /// its failure is retained for the next decision. Unknown outcomes stay unresolved.
    /// This starts no inference and lifts no work-wide pause.
    /// Use a new run session afterward to consider eligible participants. Replaying an
    /// already applied resume request does not resume a participant again.
    ResumeParticipant { file: PathBuf },
    /// Apply a keyed pause or cancellation to current work, including during a live session.
    StopWork { file: PathBuf },
    /// Lift an inspected work-wide pause once; preserve individual stops and start no inference.
    ResumeWork { file: PathBuf },
    /// Record orphan uncertainty, release proven response-only local leases,
    /// and publish already-retained command results. No dispatch or resumption.
    RecoverWork { work: String },
}
fn snapshot_server(root: &std::path::Path, operator: &str) -> bool {
    use std::io::{BufRead, Write};
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Request {
        Snapshot { work: Option<String>, session: Option<String>, conversation: bool },
        Control { session: Option<String> },
    }
    let mut reader = match session::DesktopReader::open(root) {
        Ok(reader) => reader,
        Err(error) => return emit::<()>(Err(error)),
    };
    let mut stdout = std::io::stdout().lock();
    for line in std::io::stdin().lock().split(b'\n') {
        let result = (|| -> session::BoundaryResult<serde_json::Value> {
            let line = line.map_err(|_| session::BoundaryError::InvalidRequest)?;
            let request: Request = serde_json::from_slice(&line)
                .map_err(|_| session::BoundaryError::InvalidRequest)?;
            match request {
                Request::Snapshot { work, session, conversation } =>
                    reader.snapshot(operator, work.as_deref(), session.as_deref(), conversation),
                Request::Control { session } => reader.control(operator, session.as_deref()),
            }
        })();
        let output = match result {
            Ok(value) => serde_json::json!({"version":1,"ok":true,"result":value,"automatic_retry":false}),
            Err(code) => serde_json::json!({"version":1,"ok":false,"code":code,"automatic_retry":false}),
        };
        if serde_json::to_writer(&mut stdout, &output).is_err()
            || writeln!(&mut stdout).is_err() || stdout.flush().is_err() { return false; }
    }
    true
}

fn emit<T: Serialize>(result: session::BoundaryResult<T>) -> bool {
    match result {
        Ok(value) => {
            // A failed stdout write must not restart an operation. The caller
            // retains its input/session key and queries that key after restart.
            use std::io::Write;
            let output =
                serde_json::json!({"version":1,"ok":true,"result":value,"automatic_retry":false});
            let mut out = std::io::stdout().lock();
            serde_json::to_writer(&mut out, &output).is_ok() && writeln!(&mut out).is_ok()
        }
        Err(code) => {
            eprintln!(
                "{}",
                serde_json::json!({"version":1,"ok":false,"code":code,"automatic_retry":false})
            );
            false
        }
    }
}
#[tokio::main]
async fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            let _ = error.print();
            return;
        }
        Err(_) => {
            // Clap may echo arbitrary supplied values; never print them on error.
            emit::<()>(Err(session::BoundaryError::InvalidRequest));
            std::process::exit(2);
        }
    };
    let (Some(root), Some(operator)) = (cli.state_root, cli.operator) else {
        emit::<()>(Err(session::BoundaryError::InvalidRequest));
        std::process::exit(2);
    };
    let _signals = if matches!(&cli.command, Command::Run { .. }) {
        match ai_personas::process_control::install() {
            Ok(guard) => Some(guard),
            Err(_) => {
                emit::<()>(Err(session::BoundaryError::Unavailable));
                std::process::exit(1);
            }
        }
    } else {
        None
    };
    let ok = match cli.command {
        Command::Bootstrap {
            file,
            preview,
        } => {
            let result = (|| -> session::BoundaryResult<serde_json::Value> {
                let request: ai_personas::launch::bootstrap::Request =
                    ai_personas::runtime::read_json_file(&file, 262_144)?;
                if request.operator != operator {
                    return Err(session::BoundaryError::Unauthorized);
                }
                if preview {
                    Ok(ai_personas::launch::bootstrap::preview(&request)?)
                } else {
                    Ok(serde_json::to_value(
                        ai_personas::launch::bootstrap::apply(&root, &request)?,
                    )?)
                }
            })();
            emit(result)
        }
        Command::Inspect { after, limit } => {
            emit(session::inspect(&root, &operator, after.as_deref(), limit))
        }
        Command::Intake {
            id,
            need,
            require_acceptance,
        } => emit(session::intake(
            &root,
            &NeedRequest {
                id,
                operator,
                need,
                require_acceptance,
            },
        )),
        Command::OptionalActivity { id, personas } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            Ok(ai_personas::launch::open_optional_activity_at(&root,
                &ai_personas::launch::OptionalActivityOpen {
                    id,
                    operator,
                    participants: personas.into_iter().collect(),
                }, ai_personas::runtime::unix_now()?)?)
        })()),
        Command::Run {
            id,
            work,
            authorize_run: _,
            expected_launch,
            intake_delegation,
            vault,
            authorize_native: _,
            codex_executable,
            host_home,
            codex_home,
            authorize_codex_auth_only,
        } => {
            if codex_executable.is_some() != host_home.is_some()
                || codex_executable.is_some() != codex_home.is_some()
                || (vault.is_some() && codex_executable.is_some())
            {
                emit::<()>(Err(session::BoundaryError::InvalidRequest))
            } else {
                let route = match (vault, codex_executable, host_home, codex_home) {
                    (Some(vault), None, None, None) => SessionRoute::NativeSiwc { vault },
                    (None, Some(executable), Some(host_home), Some(codex_home)) => SessionRoute::CodexAuthOnly {
                        executable,
                        host_home,
                        codex_home,
                        authorize_codex_auth_only,
                    },
                    (None, None, None, None) => SessionRoute::SavedEnvironment,
                    _ => unreachable!("mutually exclusive CLI routes validated"),
                };
                let result = async {
                    let intake_delegation = intake_delegation
                        .as_ref()
                        .map(|file| {
                            ai_personas::runtime::read_json_file(file, 4096)
                                .map_err(|_| session::BoundaryError::InvalidRequest)
                        })
                        .transpose()?;
                    let request = SessionRequest {
                        id,
                        operator,
                        work,
                        route,
                        intake_delegation,
                    };
                    if let Some(file) = expected_launch {
                        let value: serde_json::Value =
                            ai_personas::runtime::read_json_file(&file, 4096)?;
                        if !value.is_object() {
                            return Err(session::BoundaryError::InvalidRequest);
                        }
                        let reference = serde_json::from_value(value)?;
                        session::run_session_with_launch(&root, &request, &reference).await
                    } else {
                        session::run_session(&root, &request).await
                    }
                }
                .await;
                emit(result)
            }
        }
        Command::SessionStatus { id } => emit(session::session_status(&root, &operator, &id)),
        Command::DesktopSnapshot { work, session: id, conversation } => emit(
            session::desktop_snapshot(&root, &operator, work.as_deref(), id.as_deref(), conversation)),
        Command::DesktopSnapshotServer => snapshot_server(&root, &operator),
        Command::SessionMessages { id } => emit(session::session_messages(&root, &operator, &id)),
        Command::Result { work, export_directory } => {
            if let Some(destination) = export_directory {
                emit(ai_personas::launch::export_result_at(&root, Some(&operator), &work, &destination)
                    .map_err(session::BoundaryError::from))
            } else { emit(session::result_view(&root, &operator, &work)) }
        },
        Command::Questions { work } => emit(session::questions_view(&root, &operator, &work)),
        Command::Conversation { work } => emit(ai_personas::launch::conversation(&root, &operator, &work)
            .map_err(session::BoundaryError::from)),
        Command::IntakeSourceSnapshot { work } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            Ok(episode_selection::snapshot_at(&root, &operator, &work)?)
        })()),
        Command::SelectIntakeSource { file } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            let request = ai_personas::runtime::read_json_file(&file, 0)?;
            Ok(episode_selection::select_at(&root, &operator, &request, ai_personas::runtime::unix_now()?)?)
        })()),
        Command::Development {
            persona,
            source,
            invocation,
        } => emit(session::development_view(
            &root,
            &operator,
            &persona,
            source.as_deref(),
            invocation.as_deref(),
        )),
        Command::Feedback { file } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            let input = ai_personas::runtime::read_json_file(&file, 65_536)?;
            session::submit_feedback(&root, &operator, &input)
        })()),
        Command::AmendWorkSnapshot { work } => emit(
            ai_personas::launch::task_amendment::snapshot(&root, &operator, &work).map_err(Into::into)
        ),
        Command::AmendWork { file } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            let input = ai_personas::runtime::read_json_file(&file, 262_144)?;
            Ok(ai_personas::launch::task_amendment::amend(&root, &operator, &input)?)
        })()),
        Command::AnswerQuestion { file } => {
            emit((|| -> session::BoundaryResult<serde_json::Value> {
                let input = ai_personas::runtime::read_json_file(&file, 65_536)?;
                session::submit_question_answer(&root, &operator, &input)
            })())
        }
        Command::ResumeParticipant { file } => {
            emit((|| -> session::BoundaryResult<serde_json::Value> {
                let value: serde_json::Value = ai_personas::runtime::read_json_file(&file, 16_384)?;
                for path in ["", "/expected_runtime", "/expected_launch"] {
                    if !value.pointer(path).is_some_and(serde_json::Value::is_object) {
                        return Err(session::BoundaryError::InvalidRequest);
                    }
                }
                let input = serde_json::from_value(value)?;
                session::resume_participant(&root, &operator, &input)
            })())
        }
        Command::StopWork { file } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            let input = ai_personas::runtime::read_json_file(&file, usize::MAX)?;
            session::stop_work(&root, &operator, &input)
        })()),
        Command::ResumeWork { file } => emit((|| -> session::BoundaryResult<serde_json::Value> {
            let input = ai_personas::runtime::read_json_file(&file, usize::MAX)?;
            session::resume_work(&root, &operator, &input)
        })()),
        Command::RecoverWork { work } => emit(session::recover_work(&root, &operator, &work)),
    };
    if !ok {
        std::process::exit(1);
    }
}
