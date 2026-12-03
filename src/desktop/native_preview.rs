//! Compatible native renderers. Inputs are staged; only derived previews are written.
//! No shell, macros, generated programs, provider calls, or automatic installations.
use super::{drawing_layers::Register, loader, Body, Decoded, Source};
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{Read, Seek, SeekFrom},
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const JOB_TIMEOUT: Duration = Duration::from_secs(45);
const KICAD9_PPA_BIN: &str = "/home/dev/.local/opt/iris-kicad9-ppa/usr/bin/kicad-cli";
const KICAD9_DEPS_LIB: &str = "/home/dev/.local/share/iris-kicad9-deps/usr/lib/x86_64-linux-gnu";

#[derive(Clone, Copy)]
enum Kind {
    Pdf,
    Html,
    Font,
    StillImage,
    Office,
    Board,
    Schematic,
    Video,
    Audio,
    Dxf,
    Cad,
    Scad,
    Hdf5,
    Blender,
    Gerber,
    Dwg,
}

pub(super) struct Route {
    pub label: &'static str,
    pub extensions: &'static [&'static str],
    kind: Kind,
    tools: &'static [&'static str],
    python_modules: &'static [&'static str],
}

// Extend this registry and the matching preparation/page renderer together.
// A registered extension is not a promise that its optional renderer is installed.
pub(super) const ROUTES: &[Route] = &[
    Route {
        label: "Font specimen",
        extensions: &["ttf", "otf", "ttc", "otc", "woff", "woff2"],
        kind: Kind::Font,
        tools: &["python3"],
        python_modules: &["PIL"],
    },
    Route {
        label: "Still image · FFmpeg",
        extensions: &["avif", "heic", "heif", "jxl", "exr", "psd", "jp2", "j2k", "pcx"],
        kind: Kind::StillImage,
        tools: &["ffmpeg"],
        python_modules: &[],
    },
    Route {
        label: "HTML pages",
        extensions: &["html", "htm", "xhtml"],
        kind: Kind::Html,
        tools: &["pdfinfo", "pdftoppm"],
        python_modules: &[],
    },
    Route {
        label: "PDF pages · Poppler",
        extensions: &["pdf"],
        kind: Kind::Pdf,
        tools: &["pdfinfo", "pdftoppm"],
        python_modules: &[],
    },
    Route {
        label: "Office pages · LibreOffice + Poppler",
        extensions: &["doc", "docx", "odt", "rtf", "ppt", "pptx", "odp"],
        kind: Kind::Office,
        tools: &["soffice", "pdfinfo", "pdftoppm"],
        python_modules: &[],
    },
    Route {
        label: "PCB layers · KiCad CLI 9+",
        extensions: &["kicad_pcb"],
        kind: Kind::Board,
        tools: &["kicad-cli"],
        python_modules: &[],
    },
    Route {
        label: "Schematic sheets · KiCad CLI 9+",
        extensions: &["kicad_sch"],
        kind: Kind::Schematic,
        tools: &["kicad-cli"],
        python_modules: &[],
    },
    Route {
        label: "DXF drawing · ezdxf",
        extensions: &["dxf"],
        kind: Kind::Dxf,
        tools: &["python3"],
        python_modules: &["ezdxf"],
    },
    Route {
        label: "STEP / IGES / FreeCAD · Open CASCADE",
        extensions: &["step", "stp", "iges", "igs", "fcstd"],
        kind: Kind::Cad,
        tools: &["python3"],
        python_modules: &["OCP"],
    },
    Route {
        label: "OpenSCAD model · OpenSCAD",
        extensions: &["scad"],
        kind: Kind::Scad,
        tools: &["openscad"],
        python_modules: &[],
    },
    Route {
        label: "HDF5 datasets · h5py",
        extensions: &["h5", "hdf5", "hdf"],
        kind: Kind::Hdf5,
        tools: &["python3"],
        python_modules: &["h5py"],
    },
    Route {
        label: "Blender scene · background GLB export",
        extensions: &["blend"],
        kind: Kind::Blender,
        tools: &["blender"],
        python_modules: &[],
    },
    Route {
        label: "Gerber / Excellon layer · Gerbonara / gerbv",
        extensions: &[
            "gbr", "ger", "gerber", "gtl", "gbl", "gts", "gbs", "gto", "gbo", "gtp", "gbp", "gko",
            "gml", "gm1", "drl", "xln", "exc",
        ],
        kind: Kind::Gerber,
        tools: &["python3"],
        python_modules: &["gerbonara"],
    },
    Route {
        label: "DWG drawing · LibreDWG + ezdxf",
        extensions: &["dwg"],
        kind: Kind::Dwg,
        tools: &["dwg2dxf", "python3"],
        python_modules: &["ezdxf"],
    },
    Route {
        label: "Video frame inspection · FFmpeg",
        extensions: &[
            "mp4", "mov", "webm", "avi", "mkv", "m4v", "mpeg", "mpg", "ogv", "vob", "wmv", "flv",
        ],
        kind: Kind::Video,
        tools: &["ffprobe", "ffmpeg"],
        python_modules: &[],
    },
    Route {
        label: "Audio waveform · FFmpeg",
        extensions: &[
            "wav", "mp3", "ogg", "oga", "opus", "flac", "m4a", "aac", "aif", "aiff", "wma", "ac3",
        ],
        kind: Kind::Audio,
        tools: &["ffmpeg"],
        python_modules: &[],
    },
];

/// Inner copper / plane Gerber layer extensions (`g1`, `g2`, `gp1`, `gl2`, …).
fn is_inner_copper(extension: &str) -> bool {
    let rest = extension
        .strip_prefix("gp")
        .or_else(|| extension.strip_prefix("gl"))
        .or_else(|| extension.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn route(extension: &str) -> Option<&'static Route> {
    ROUTES.iter().find(|route| {
        route.extensions.contains(&extension)
            || (matches!(route.kind, Kind::Gerber) && is_inner_copper(extension))
    })
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(super) fn executable(name: &str) -> Option<PathBuf> {
    let office_names = ["soffice", "libreoffice"];
    let single_name = [name];
    let candidates: &[&str] = if name == "soffice" {
        &office_names
    } else {
        &single_name
    };
    if let Some(path_env) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&path_env) {
            // Never discover an executable in the generated file's working directory.
            if !folder.is_absolute() {
                continue;
            }
            for candidate in candidates {
                let path = folder.join(candidate);
                if is_executable_file(&path) {
                    return std::fs::canonicalize(path).ok();
                }
            }
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    if name == "kicad-cli" {
        let mut fallbacks = vec![PathBuf::from(KICAD9_PPA_BIN)];
        if let Some(h) = &home {
            let ppa = h.join(".local/opt/iris-kicad9-ppa/usr/bin/kicad-cli");
            if !fallbacks.contains(&ppa) {
                fallbacks.push(ppa);
            }
            fallbacks.push(h.join(".local/bin/kicad-cli"));
        }
        fallbacks.push(PathBuf::from("/usr/bin/kicad-cli"));
        for path in fallbacks {
            if is_executable_file(&path) {
                return std::fs::canonicalize(path).ok();
            }
        }
    } else if name == "openscad" {
        let mut fallbacks = Vec::new();
        if let Some(h) = &home {
            fallbacks.push(h.join(".local/bin/openscad"));
        }
        fallbacks.push(PathBuf::from("/usr/bin/openscad"));
        for path in fallbacks {
            if is_executable_file(&path) {
                return std::fs::canonicalize(path).ok();
            }
        }
    }
    None
}

fn kicad9_ppa_ld_library_path(exe: &Path) -> Option<OsString> {
    if !exe.to_string_lossy().contains("iris-kicad9-ppa") {
        return None;
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    let deps = PathBuf::from(KICAD9_DEPS_LIB);
    if deps.is_dir() {
        dirs.push(deps);
    }
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        let home_deps = home.join(".local/share/iris-kicad9-deps/usr/lib/x86_64-linux-gnu");
        if home_deps.is_dir() && !dirs.contains(&home_deps) {
            dirs.push(home_deps);
        }
    }
    if let Some(ppa_lib) = exe
        .parent()
        .and_then(Path::parent)
        .map(|usr| usr.join("lib/x86_64-linux-gnu"))
    {
        if ppa_lib.is_dir() && !dirs.contains(&ppa_lib) {
            dirs.push(ppa_lib);
        }
    }
    if dirs.is_empty() {
        Some(OsString::from(KICAD9_DEPS_LIB))
    } else {
        std::env::join_paths(dirs).ok()
    }
}

#[cfg(target_os = "linux")]
fn deny_network(command: &mut Command) {
    // Match src/pdf_preview.rs: deny outbound/new sockets in preview subprocesses.
    let ins = |code: u16, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let ld = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    let eq = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    let ret = (libc::BPF_RET | libc::BPF_K) as u16;
    let filter = [
        ins(ld, 0, 0, 0),
        ins(eq, 1, 0, libc::SYS_socket as u32),
        ins(eq, 0, 1, libc::SYS_connect as u32),
        ins(ret, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
        ins(ret, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    // SAFETY: only prctl and errno inspection run in the forked child. The BPF
    // program and its pointer remain valid until the kernel copies the filter.
    unsafe {
        command.pre_exec(move || {
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_ptr().cast_mut(),
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &program,
                    0,
                    0,
                ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn python_module_available(module: &str) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(&true) = guard.get(module) {
            return true;
        }
    }
    let Some(python) = executable("python3") else {
        return false;
    };
    let mut cmd = Command::new(python);
    cmd.args([
        "-E",
        "-c",
        "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec(sys.argv[1]) is not None else 1)",
        module,
    ])
    .env_clear()
    .env("LC_ALL", "C")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .process_group(0);
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    #[cfg(target_os = "linux")]
    deny_network(&mut cmd);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(15));
            }
            _ => {
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                break false;
            }
        }
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(module.to_owned(), ok);
    }
    ok
}

impl Route {
    pub fn availability(&self) -> Result<(), String> {
        if matches!(self.kind, Kind::Gerber) {
            if executable("gerbv").is_some()
                || (executable("python3").is_some() && python_module_available("gerbonara"))
            {
                return Ok(());
            }
            return Err(
                "Missing Gerber renderer: install gerbv or Python package gerbonara and reload the preview."
                    .into(),
            );
        }
        let missing: Vec<_> = self
            .tools
            .iter()
            .filter(|name| executable(name).is_none())
            .copied()
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "Missing renderer: {}. Install it on this computer and reload the preview.",
                missing.join(", ")
            ));
        }
        let missing_py: Vec<_> = self
            .python_modules
            .iter()
            .filter(|module| !python_module_available(module))
            .copied()
            .collect();
        if !missing_py.is_empty() {
            return Err(format!(
                "Missing Python package(s) for python3: {}. Install them and reload the preview.",
                missing_py.join(", ")
            ));
        }
        Ok(())
    }
}

enum DerivedKind {
    Svg,
    Mesh,
    Json,
    Image,
}
enum Pages {
    Derived(PathBuf, DerivedKind),
    Pdf(PathBuf, usize),
    Svg(Vec<PathBuf>),
    Board(PathBuf),
    Video(PathBuf, f64),
    Audio(PathBuf),
}

pub(super) struct Document {
    directory: tempfile::TempDir,
    pages: Pages,
    pub kind: &'static str,
    pub media: bool,
    pub labels: Vec<String>,
    pub summary: String,
    pub diagnostics: String,
    pub layers: Option<Register>,
    pub white_background: bool,
}

impl Document {
    pub fn pdf_count(&self) -> Option<usize> {
        match self.pages {
            Pages::Pdf(_, count) => Some(count),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Cancellation {
    cancelled: AtomicBool,
    process: Mutex<Option<Child>>,
}

impl Cancellation {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let mut process = self
            .process
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        Self::stop(&mut process);
    }

    fn stop(process: &mut Option<Child>) {
        if let Some(mut child) = process.take() {
            // Retain the unreaped child while signalling its owned process group.
            // The mutex also prevents a concurrent spawn or reap from reusing its ID.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
        }
    }
}

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(|value| OsString::from(*value)).collect()
}
fn cancelled(cancel: &Cancellation) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err("Preview request cancelled.".into())
    } else {
        Ok(())
    }
}

fn run(
    name: &str,
    arguments: &[OsString],
    folder: &Path,
    cancel: &Cancellation,
) -> Result<String, String> {
    cancelled(cancel)?;
    let exe = executable(name)
        .ok_or_else(|| format!("{name} is not installed or is unavailable on PATH."))?;
    let mut log = tempfile::tempfile().map_err(|e| e.to_string())?;
    let started = Instant::now();
    {
        let mut process = cancel
            .process
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Closing the viewer must not race a converter starting after cancellation.
        cancelled(cancel)?;
        let mut cmd = Command::new(&exe);
        cmd.args(arguments)
            .current_dir(folder)
            .env_clear()
            .env("TMPDIR", folder)
            .env("XDG_CACHE_HOME", folder)
            .env("XDG_CONFIG_HOME", folder)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log.try_clone().map_err(|e| e.to_string())?)
            .process_group(0);
        // For python3 -E, omit HOME so site.getusersitepackages() resolves user packages
        // (ezdxf, gerbonara, h5py, OCP, PIL) while keeping caches isolated in `folder`.
        if name == "python3" {
            cmd.env("MPLCONFIGDIR", folder);
        } else {
            cmd.env("HOME", folder);
        }
        if name == "openscad" {
            cmd.env("QT_QPA_PLATFORM", "offscreen")
                .env("XDG_RUNTIME_DIR", folder);
        }
        if name == "kicad-cli" {
            if let Some(ld_path) = kicad9_ppa_ld_library_path(&exe) {
                cmd.env("LD_LIBRARY_PATH", ld_path);
            }
        }
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        #[cfg(target_os = "linux")]
        deny_network(&mut cmd);
        *process = Some(
            cmd.spawn()
                .map_err(|e| format!("Could not start {name}: {e}"))?,
        );
    }
    let status = loop {
        {
            let mut process = cancel
                .process
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if cancel.is_cancelled() {
                Cancellation::stop(&mut process);
                return Err("Preview request cancelled.".into());
            }
            if started.elapsed() >= JOB_TIMEOUT {
                Cancellation::stop(&mut process);
                return Err(format!(
                    "{name} timed out after {} seconds and was terminated.",
                    JOB_TIMEOUT.as_secs()
                ));
            }
            let Some(child) = process.as_mut() else {
                return Err("Preview request cancelled.".into());
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    *process = None;
                    break status;
                }
                Ok(None) => {}
                Err(error) => {
                    Cancellation::stop(&mut process);
                    return Err(format!("Could not observe {name}: {error}"));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    log.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
    log.by_ref()
        .take(MAX_LOG_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let output = String::from_utf8_lossy(&bytes).into_owned();
    if !status.success() {
        return Err(format!("{name} failed ({status}).\n{output}"));
    }
    cancelled(cancel)?;
    Ok(output)
}

/// Run the bundled adapter, never a program from the ZIP. Members have numeric
/// filenames in staging; their original names are labels in the input manifest.
pub(in crate::desktop) fn cam_layers(folder: &Path, cancel: &Cancellation) -> Result<String, String> {
    let script = folder.join("cam_layers.py");
    std::fs::write(&script, include_str!("cam_layers.py")).map_err(|e| e.to_string())?;
    run("python3", &["-E".into(), script.into_os_string()], folder, cancel)
}

fn run_python(
    mode: &str,
    input: &Path,
    output: &Path,
    folder: &Path,
    cancel: &Cancellation,
) -> Result<String, String> {
    let script = folder.join("native_renderers.py");
    std::fs::write(&script, include_str!("native_renderers.py")).map_err(|e| e.to_string())?;
    // Use the trusted staged script directory, ignoring ambient PYTHONPATH.
    // Keep normal installed user packages available (h5py, OCP, ezdxf).
    // Selected artifacts live in a separate input directory, not on sys.path.
    let mut command = args(&["-E"]);
    command.extend([
        script.into_os_string(),
        mode.into(),
        input.as_os_str().into(),
        output.as_os_str().into(),
    ]);
    run("python3", &command, folder, cancel)
}

pub(super) fn archive(
    reader: &mut impl Read,
    format: super::ArchiveFormat,
    member: Option<(usize, &str)>,
    cancel: &Cancellation,
) -> Result<std::fs::File, String> {
    cancelled(cancel)?;
    let directory = tempfile::Builder::new()
        .prefix("personas-archive-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let folder = directory.path();
    let input = folder.join("archive");
    let output = folder.join("result");
    let script = folder.join("archive_reader.py");
    super::input::copy(
        reader,
        &mut std::fs::File::create(&input).map_err(|e| e.to_string())?,
        cancel,
    )?;
    std::fs::write(
        &script,
        if matches!(format, super::ArchiveFormat::System) {
            include_str!("system_archive.py")
        } else {
            include_str!("archive_reader.py")
        },
    )
    .map_err(|e| e.to_string())?;
    // Standard-library parser. Member paths are never used as filesystem destinations.
    let mut command = args(&["-I"]);
    command.extend([
        script.into_os_string(),
        input.into_os_string(),
        output.as_os_str().into(),
    ]);
    if let Some((index, name)) = member {
        command.extend([index.to_string().into(), name.into()]);
    }
    run("python3", &command, folder, cancel)?;
    cancelled(cancel)?;
    std::fs::File::open(output).map_err(|e| e.to_string())
}

fn pdf_pages(path: &Path, folder: &Path, cancel: &Cancellation) -> Result<(usize, String), String> {
    let output = run("pdfinfo", &[path.as_os_str().into()], folder, cancel)?;
    let pages = output
        .lines()
        .find_map(|line| line.strip_prefix("Pages:")?.trim().parse::<usize>().ok())
        .filter(|count| *count > 0)
        .ok_or("PDF page count was unavailable; no substitute page count was inferred.")?;
    Ok((pages, output))
}

pub(super) fn prepare(
    source: &Source,
    file: &mut std::fs::File,
    extension: &str,
    route: &Route,
    cancel: &Cancellation,
) -> Result<Arc<Document>, String> {
    route.availability()?;
    cancelled(cancel)?;
    let directory = tempfile::Builder::new()
        .prefix("personas-render-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let folder = directory.path();
    let input_dir = folder.join("input");
    std::fs::create_dir(&input_dir).map_err(|e| e.to_string())?;
    let name = source.name();
    let name = Path::new(&name)
        .file_name()
        .ok_or("The selected file has no filename.")?;
    let mut input = input_dir.join(name);
    // Preserve multi-dot stems (e.g. `board.v1`) by appending the detected extension
    // rather than clobbering the trailing segment with `set_extension`.
    let has_matching_ext = input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if !has_matching_ext && !extension.is_empty() {
        let mut staged_name = input.file_name().unwrap_or_default().to_os_string();
        staged_name.push(".");
        staged_name.push(extension);
        input.set_file_name(staged_name);
    }
    file.rewind().map_err(|e| e.to_string())?;
    super::input::copy(
        file,
        &mut std::fs::File::create(&input).map_err(|e| e.to_string())?,
        cancel,
    )?;
    cancelled(cancel)?;
    let mut diagnostics = String::new();
    let mut layers = None;
    let (pages, labels, summary) = match route.kind {
        Kind::Html => {
            let source_bytes = std::fs::read(&input).map_err(|e| e.to_string())?;
            let resources = super::formats::html_resources(source, &source_bytes)?;
            let printed = ai_personas::document_print::print_html_with_control(
                &source_bytes,
                &resources,
                || cancel.is_cancelled(),
            )?;
            let pdf = folder.join("document.pdf");
            std::fs::write(&pdf, printed.pdf).map_err(|e| e.to_string())?;
            let count = printed.pages as usize;
            if count == 0 {
                return Err("The printed document contains no pages.".into());
            }
            (Pages::Pdf(pdf, count), Vec::new(), "HTML print layout".into())
        }
        Kind::Pdf | Kind::Office => {
            let pdf = if matches!(route.kind, Kind::Office) {
                let profile = folder.join("office-profile");
                std::fs::create_dir_all(profile.join("user")).map_err(|e| e.to_string())?;
                // Document rendering uses an isolated profile, never a running user session.
                // These are LibreOffice's documented configuration properties, not a sandbox.
                std::fs::write(
                    profile.join("user/registrymodifications.xcu"),
                    br#"<?xml version="1.0"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry">
 <item oor:path="/org.openoffice.Office.Common/Security/Scripting">
  <prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop>
  <prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop>
  <prop oor:name="DisableActiveContent" oor:op="fuse"><value>true</value></prop>
  <prop oor:name="BlockUntrustedRefererLinks" oor:op="fuse"><value>true</value></prop>
 </item>
 <item oor:path="/org.openoffice.Office.Common/Load">
  <prop oor:name="UserDefinedSettings" oor:op="fuse"><value>false</value></prop>
 </item>
</oor:items>"#,
                )
                .map_err(|e| e.to_string())?;
                let profile_url = url::Url::from_directory_path(&profile)
                    .map_err(|_| "Invalid temporary profile path.")?;
                let mut command = args(&[
                    "--headless",
                    "--nologo",
                    "--nodefault",
                    "--nofirststartwizard",
                    "--convert-to",
                    "pdf",
                    "--outdir",
                ]);
                command.push(folder.as_os_str().into());
                command.push(format!("-env:UserInstallation={profile_url}").into());
                command.push(input.as_os_str().into());
                diagnostics.push_str(&run("soffice", &command, folder, cancel)?);
                let mut name = input
                    .file_stem()
                    .ok_or("Missing document name.")?
                    .to_os_string();
                name.push(".pdf");
                folder.join(name)
            } else {
                input.clone()
            };
            let (count, info) = pdf_pages(&pdf, folder, cancel)?;
            diagnostics.push_str(&info);
            let summary = if matches!(route.kind, Kind::Office) {
                "LibreOffice page rendering; layout depends on installed fonts. Spreadsheets use their print layout. The isolated conversion profile disables macros and active content and blocks untrusted document links. This is a derived preview, not an edit to the original."
            } else {
                "PDF pages rendered by Poppler. Interactive forms, embedded programs, and annotations are not executed."
            };
            (Pages::Pdf(pdf, count), Vec::new(), summary.to_owned())
        }
        Kind::Board => (
            Pages::Board(input),
            vec![
                "Front copper + silkscreen + outline".into(),
                "Back copper + silkscreen + outline (mirrored)".into(),
                "Board outline".into(),
            ],
            "KiCad PCB SVG rendering of the named layers. Inner copper, 3D component models, electrical checks, and fabrication validation are not included. Open a produced GLB/STL/OBJ separately for 3D geometry.".into(),
        ),
        Kind::Schematic => {
            let output = folder.join("sheets");
            std::fs::create_dir(&output).map_err(|e| e.to_string())?;
            let mut command = args(&["sch", "export", "svg", "--output"]);
            command.push(output.as_os_str().into());
            command.push(input.as_os_str().into());
            diagnostics.push_str(&run("kicad-cli", &command, folder, cancel)?);
            let mut files = std::fs::read_dir(&output)
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "svg"))
                .collect::<Vec<_>>();
            files.sort();
            if files.is_empty() {
                return Err(
                    "KiCad returned no SVG sheets. No schematic preview was inferred.".into(),
                );
            }
            let labels = files
                .iter()
                .map(|path| {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            (
                Pages::Svg(files),
                labels,
                "KiCad schematic SVG export. Only the selected file is staged; separate hierarchical sheets, libraries, or linked assets may be unavailable. Exported sheets do not establish electrical correctness or completeness.".into(),
            )
        }
        Kind::Video => {
            let mut command = args(&[
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ]);
            command.push(input.as_os_str().into());
            let output = run("ffprobe", &command, folder, cancel)?;
            let duration = output
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or("Video duration was unavailable. No frame timeline was inferred.")?;
            let labels = (0..8)
                .map(|i| format!("Frame near {:.2} s", duration * i as f64 / 8.0))
                .collect();
            (
                Pages::Video(input, duration),
                labels,
                format!("Video inspection: eight sampled timestamps across {duration:.2} seconds, rendered on demand. This is not playback and does not show every frame or play audio."),
            )
        }
        Kind::Font => {
            let out = folder.join("specimen.png");
            diagnostics.push_str(&run_python("font", &input, &out, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Image),
                vec!["Type specimen".into()],
                "Selected font · first face".into(),
            )
        }
        Kind::StillImage => {
            let out = folder.join("image.png");
            let mut command = args(&[
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-protocol_whitelist",
                "file,pipe",
                "-i",
            ]);
            command.push(input.as_os_str().into());
            command.extend(args(&[
                "-frames:v",
                "1",
                "-vf",
                "scale='min(4096,iw)':'min(4096,ih)':force_original_aspect_ratio=decrease",
                "-update",
                "1",
            ]));
            command.push(out.as_os_str().into());
            diagnostics.push_str(&run("ffmpeg", &command, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Image),
                vec!["Image".into()],
                "Decoded still image".into(),
            )
        }
        Kind::Dxf => {
            let out = folder.join("drawing.svg");
            diagnostics.push_str(&run_python("dxf", &input, &out, folder, cancel)?);
            layers = Some(match std::fs::File::open(out.with_extension("layers.json")) {
                Ok(file) => serde_json::from_reader(std::io::BufReader::new(file))
                    .unwrap_or_else(|e| Register::Unavailable { error: e.to_string() }),
                Err(e) => Register::Unavailable {
                    error: e.to_string(),
                },
            });
            (
                Pages::Derived(out, DerivedKind::Svg),
                vec!["Modelspace · SVG".into()],
                "DXF modelspace only; paper layouts, external references, proxy entities and CAD constraints are not represented.".into(),
            )
        }
        Kind::Cad => {
            let out = folder.join("geometry.stl");
            diagnostics.push_str(&run_python("cad", &input, &out, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Mesh),
                vec!["Tessellated geometry".into()],
                "STEP/IGES or stored FreeCAD BREP decoded by Open CASCADE and tessellated for review; PMI, colors, constraints, parametric history and assembly semantics are not preserved.".into(),
            )
        }
        Kind::Scad => {
            let out = folder.join("model.stl");
            let mut command = args(&["-o"]);
            command.push(out.as_os_str().into());
            command.push(input.as_os_str().into());
            diagnostics.push_str(&run("openscad", &command, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Mesh),
                vec!["OpenSCAD solid · STL".into()],
                "OpenSCAD CSG model compiled offscreen to STL mesh for 3D review; external include/use libraries outside this file are not staged.".into(),
            )
        }
        Kind::Hdf5 => {
            let out = folder.join("datasets.json");
            diagnostics.push_str(&run_python("hdf5", &input, &out, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Json),
                vec!["Dataset catalogue".into()],
                "HDF5 datasets and attributes retain all readable supported values. Links, unsupported values and read errors remain explicit.".into(),
            )
        }
        Kind::Blender => {
            let script = folder.join("blender_export.py");
            std::fs::write(&script, include_str!("blender_export.py"))
                .map_err(|e| e.to_string())?;
            let out = folder.join("scene.glb");
            let mut cmd = args(&[
                "--background",
                "--factory-startup",
                "--disable-autoexec",
                "--python-exit-code",
                "1",
            ]);
            cmd.push(input.as_os_str().into());
            cmd.extend(args(&["--python"]));
            cmd.push(script.as_os_str().into());
            cmd.extend(args(&["--", "--output"]));
            cmd.push(out.as_os_str().into());
            diagnostics.push_str(&run("blender", &cmd, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Mesh),
                vec!["Scene geometry · GLB".into()],
                "Blender scene exported with automatic execution disabled; preview is tessellated geometry, not a full render and may omit animation, materials, lighting and render settings.".into(),
            )
        }
        Kind::Gerber => {
            let out = folder.join("gerber.svg");
            let rendered_by_gerbv = if executable("gerbv").is_some() {
                let mut cmd = args(&["-x", "svg", "-o"]);
                cmd.push(out.as_os_str().into());
                cmd.push(input.as_os_str().into());
                match run("gerbv", &cmd, folder, cancel) {
                    Ok(output) => {
                        diagnostics.push_str(&output);
                        true
                    }
                    Err(error) => {
                        cancelled(cancel)?;
                        let _ = std::fs::remove_file(&out);
                        diagnostics.push_str(&error);
                        if !diagnostics.is_empty() && !diagnostics.ends_with('\n') {
                            diagnostics.push('\n');
                        }
                        false
                    }
                }
            } else {
                false
            };
            if !rendered_by_gerbv {
                match run_python("gerber", &input, &out, folder, cancel) {
                    Ok(output) => diagnostics.push_str(&output),
                    Err(error) => {
                        cancelled(cancel)?;
                        return Err(if diagnostics.is_empty() {
                            error
                        } else {
                            format!("{diagnostics}{error}")
                        });
                    }
                }
            }
            (
                Pages::Derived(out, DerivedKind::Svg),
                vec!["Selected layer · SVG".into()],
                "One selected Gerber or Excellon file rendered as a layer; not a complete stack composition or fabrication validation.".into(),
            )
        }
        Kind::Dwg => {
            let dxf = folder.join("converted.dxf");
            let mut cmd = args(&["-o"]);
            cmd.push(dxf.as_os_str().into());
            cmd.push(input.as_os_str().into());
            diagnostics.push_str(&run("dwg2dxf", &cmd, folder, cancel)?);
            let out = folder.join("drawing.svg");
            diagnostics.push_str(&run_python("converted-dxf", &dxf, &out, folder, cancel)?);
            (
                Pages::Derived(out, DerivedKind::Svg),
                vec!["Converted modelspace · SVG".into()],
                "DWG converted by LibreDWG then rendered as DXF modelspace; version/entity coverage depends on LibreDWG and may omit proxy objects and paper layouts.".into(),
            )
        }
        Kind::Audio => (
            Pages::Audio(input),
            vec!["Whole-file waveform".into()],
            "Audio waveform rendered by FFmpeg. Amplitude is a visual summary; this view does not play audio, transcribe speech, or assess audio quality.".into(),
        ),
    };
    Ok(Arc::new(Document {
        directory,
        media: matches!(route.kind, Kind::Audio | Kind::Video),
        kind: route.label.split(" · ").next().unwrap_or(route.label),
        pages,
        labels,
        summary,
        diagnostics,
        layers,
        white_background: !matches!(route.kind, Kind::Board),
    }))
}

pub(super) fn page(
    document: &Document,
    index: usize,
    cancel: &Cancellation,
) -> Result<Decoded, String> {
    cancelled(cancel)?;
    if index >= document.pdf_count().unwrap_or(document.labels.len()) {
        return Err("The requested preview page is unavailable.".into());
    }
    let folder = document.directory.path();
    let base = folder.join(format!("page-{index}"));
    let pending = folder.join(format!("pending-{index}"));
    let path = match &document.pages {
        Pages::Derived(path, _) => path.clone(),
        Pages::Svg(paths) => paths[index].clone(),
        Pages::Pdf(input, _) => {
            let path = base.with_extension("png");
            if !path.is_file() {
                let mut command = args(&[
                    "-f",
                    &(index + 1).to_string(),
                    "-l",
                    &(index + 1).to_string(),
                    "-singlefile",
                    "-scale-to",
                    "2400",
                    "-png",
                ]);
                command.extend([input.as_os_str().into(), pending.as_os_str().into()]);
                run("pdftoppm", &command, folder, cancel)?;
                std::fs::rename(pending.with_extension("png"), &path)
                    .map_err(|e| e.to_string())?;
            }
            path
        }
        Pages::Board(input) => {
            let path = base.with_extension("svg");
            if !path.is_file() {
                let layers = [
                    "F.Cu,F.SilkS,Edge.Cuts",
                    "B.Cu,B.SilkS,Edge.Cuts",
                    "Edge.Cuts",
                ][index];
                let mut command = args(&[
                    "pcb",
                    "export",
                    "svg",
                    "--mode-single",
                    "--page-size-mode",
                    "2",
                    "--exclude-drawing-sheet",
                    "--layers",
                    layers,
                    "--output",
                ]);
                command.push(pending.with_extension("svg").into_os_string());
                if index == 1 {
                    command.push("--mirror".into());
                }
                command.push(input.as_os_str().into());
                run("kicad-cli", &command, folder, cancel)?;
                std::fs::rename(pending.with_extension("svg"), &path)
                    .map_err(|e| e.to_string())?;
            }
            path
        }
        Pages::Video(input, duration) => {
            let path = base.with_extension("png");
            if !path.is_file() {
                let mut command = args(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-ss",
                    &(duration * index as f64 / 8.0).to_string(),
                    "-i",
                ]);
                command.push(input.as_os_str().into());
                command.extend(args(&[
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=1600:1000:force_original_aspect_ratio=decrease",
                    "-update",
                    "1",
                ]));
                command.push(pending.with_extension("png").into_os_string());
                run("ffmpeg", &command, folder, cancel)?;
                std::fs::rename(pending.with_extension("png"), &path)
                    .map_err(|e| e.to_string())?;
            }
            path
        }
        Pages::Audio(input) => {
            let path = base.with_extension("png");
            if !path.is_file() {
                let mut command = args(&[
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-i",
                ]);
                command.push(input.as_os_str().into());
                command.extend(args(&[
                    "-filter_complex",
                    "showwavespic=s=1600x400:colors=0x4a7cbe:split_channels=1",
                    "-frames:v",
                    "1",
                    "-update",
                    "1",
                ]));
                command.push(pending.with_extension("png").into_os_string());
                run("ffmpeg", &command, folder, cancel)?;
                std::fs::rename(pending.with_extension("png"), &path)
                    .map_err(|e| e.to_string())?;
            }
            path
        }
    };
    cancelled(cancel)?;
    let mut decoded = match &document.pages {
        Pages::Derived(_, DerivedKind::Svg) | Pages::Svg(_) | Pages::Board(_) => {
            loader::native_drawing(&Source::File(path), cancel)?
        }
        _ => loader::decode(&Source::File(path), cancel)?,
    };
    let supported = match (&document.pages, &decoded.body) {
        (Pages::Derived(_, DerivedKind::Mesh), Body::Mesh(_)) => true,
        (Pages::Derived(_, DerivedKind::Json), Body::Parameters(..)) => true,
        (_, Body::Image(..)) => true,
        _ => false,
    };
    if !supported {
        return Err("Compatible renderer returned an unsupported representation.".into());
    }
    decoded.note = match document.pdf_count() {
        Some(count) => format!("{} · Page {} of {count}", document.summary, index + 1),
        None => format!("{} · {}", document.summary, document.labels[index]),
    };
    Ok(decoded)
}
