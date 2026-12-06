//! Native foreground UI. The existing Rust helpers own all runtime operations.
#[cfg(unix)]
#[path = "../desktop/mod.rs"]
mod desktop;

#[cfg(unix)]
fn main() -> eframe::Result {
    let mut args = std::env::args_os();
    let _ = args.next();
    if let (Some(arg), None) = (args.next(), args.next()) {
        if !std::io::IsTerminal::is_terminal(&std::io::stdin())
            && !std::path::Path::new(&arg).exists()
        {
            if arg.as_os_str() == std::ffi::OsStr::new("wasi-worker") {
                if let Err(error) = ai_personas::neural::commands::wasi_worker() {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return Ok(());
            }
            if arg.as_os_str() == std::ffi::OsStr::new("compute-worker") {
                if let Err(error) = ai_personas::neural::workspace::compute_worker() {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
                return Ok(());
            }
        }
    }
    // On CPU-only / software-GL hosts, keep Mesa llvmpipe from spawning 16-32
    // rasterizer threads that starve a local llama-server running on the same CPU.
    if std::env::var_os("LP_NUM_THREADS").is_none()
        && !ai_personas::local_llm::LocalHardwareProfile::detect_cached().has_gpu()
    {
        std::env::set_var("LP_NUM_THREADS", "2");
    }
    desktop::run()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Personas Desktop currently supports Linux and macOS.");
    std::process::exit(1);
}
