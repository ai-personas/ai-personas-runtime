//! Native foreground UI. The existing Rust helpers own all runtime operations.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[path = "../desktop/mod.rs"]
mod desktop;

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
    // Cap Mesa llvmpipe software-GL rasterizer threads unless explicitly overridden.
    // Hardware OpenGL drivers ignore LP_NUM_THREADS, whereas Mesa llvmpipe (including
    // inside CUDA-GPU Docker/X11/Xvfb containers) otherwise spawns 16-32 CPU threads.
    if std::env::var_os("LP_NUM_THREADS").is_none() {
        std::env::set_var("LP_NUM_THREADS", "2");
    }
    desktop::run()
}
