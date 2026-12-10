//! Canonical non-blocking `rfd::FileDialog` wrappers for single-path and
//! multi-path native file/folder pickers.

use eframe::egui;
use std::{path::PathBuf, sync::mpsc};

fn spawn_dialog<T: Send + 'static>(
    thread_name: &'static str,
    ctx: &egui::Context,
    dialog: rfd::FileDialog,
    run: impl FnOnce(rfd::FileDialog) -> T + Send + 'static,
) -> Option<mpsc::Receiver<T>> {
    let (tx, rx) = mpsc::channel();
    let wake_ctx = ctx.clone();
    let origin_viewport = ctx.viewport_id();
    let spawned = std::thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let result = run(dialog);
            let _ = tx.send(result);
            wake_ctx.request_repaint();
            if origin_viewport != egui::ViewportId::ROOT {
                wake_ctx.request_repaint_of(origin_viewport);
                wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
    spawned.ok().map(|_| rx)
}

/// Non-blocking single-path `rfd::FileDialog` picker (pick file or pick folder)
/// tagged with `Tag` so one picker can serve multiple UI fields.
#[derive(Debug)]
pub struct AsyncFilePicker<Tag = ()> {
    pending: Option<(Tag, mpsc::Receiver<Option<PathBuf>>)>,
}

impl<Tag> Default for AsyncFilePicker<Tag> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Tag> AsyncFilePicker<Tag> {
    /// Creates an idle picker with no dialog open.
    pub fn new() -> Self {
        Self { pending: None }
    }

    /// Returns `true` while a native dialog is open in the background.
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Returns the tag of the currently open dialog, if any.
    pub fn pending_tag(&self) -> Option<&Tag> {
        self.pending.as_ref().map(|(tag, _)| tag)
    }

    /// Opens a native single-file picker on a named background thread.
    ///
    /// Returns `false` without launching if a picker is already busy or thread
    /// creation failed.
    pub fn pick_file(
        &mut self,
        tag: Tag,
        ctx: &egui::Context,
        configure: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog,
    ) -> bool {
        self.launch(tag, ctx, "studio-file", configure, rfd::FileDialog::pick_file)
    }

    /// Opens a native folder picker on a named background thread.
    ///
    /// Returns `false` without launching if a picker is already busy or thread
    /// creation failed.
    pub fn pick_folder(
        &mut self,
        tag: Tag,
        ctx: &egui::Context,
        configure: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog,
    ) -> bool {
        self.launch(
            tag,
            ctx,
            "studio-folder",
            configure,
            rfd::FileDialog::pick_folder,
        )
    }

    /// Polls for a completed dialog result without blocking.
    ///
    /// Returns `Some((tag, Some(path)))` when the user chose a path,
    /// `Some((tag, None))` when the user cancelled (or the worker disconnected),
    /// and `None` while still idle or waiting.
    pub fn poll(&mut self) -> Option<(Tag, Option<PathBuf>)> {
        let (_, rx) = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok(path) => {
                let (tag, _) = self.pending.take()?;
                Some((tag, path))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                let (tag, _) = self.pending.take()?;
                Some((tag, None))
            }
        }
    }

    fn launch(
        &mut self,
        tag: Tag,
        ctx: &egui::Context,
        thread_name: &'static str,
        configure: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog,
        run: fn(rfd::FileDialog) -> Option<PathBuf>,
    ) -> bool {
        if self.is_busy() {
            return false;
        }
        let dialog = configure(rfd::FileDialog::new());
        if let Some(rx) = spawn_dialog(thread_name, ctx, dialog, run) {
            self.pending = Some((tag, rx));
            true
        } else {
            false
        }
    }
}

/// Non-blocking multi-path `rfd::FileDialog` picker (pick multiple files)
/// tagged with `Tag`.
#[derive(Debug)]
pub struct AsyncMultiFilePicker<Tag = ()> {
    pending: Option<(Tag, mpsc::Receiver<Vec<PathBuf>>)>,
}

impl<Tag> Default for AsyncMultiFilePicker<Tag> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Tag> AsyncMultiFilePicker<Tag> {
    /// Creates an idle multi-path picker with no dialog open.
    pub fn new() -> Self {
        Self { pending: None }
    }

    /// Returns `true` while a native dialog is open in the background.
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Opens a native multi-file picker on a named background thread.
    ///
    /// Returns `false` without launching if a picker is already busy or thread
    /// creation failed.
    pub fn pick_files(
        &mut self,
        tag: Tag,
        ctx: &egui::Context,
        configure: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog,
    ) -> bool {
        self.launch(tag, ctx, "studio-files", configure, |d| {
            d.pick_files().unwrap_or_default()
        })
    }

    /// Polls for a completed dialog result without blocking.
    ///
    /// Returns `Some((tag, paths))` when completed (`paths` is empty if the
    /// user cancelled or the worker disconnected), and `None` while idle or
    /// still waiting.
    pub fn poll(&mut self) -> Option<(Tag, Vec<PathBuf>)> {
        let (_, rx) = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok(paths) => {
                let (tag, _) = self.pending.take()?;
                Some((tag, paths))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                let (tag, _) = self.pending.take()?;
                Some((tag, Vec::new()))
            }
        }
    }

    fn launch(
        &mut self,
        tag: Tag,
        ctx: &egui::Context,
        thread_name: &'static str,
        configure: impl FnOnce(rfd::FileDialog) -> rfd::FileDialog,
        run: fn(rfd::FileDialog) -> Vec<PathBuf>,
    ) -> bool {
        if self.is_busy() {
            return false;
        }
        let dialog = configure(rfd::FileDialog::new());
        if let Some(rx) = spawn_dialog(thread_name, ctx, dialog, run) {
            self.pending = Some((tag, rx));
            true
        } else {
            false
        }
    }
}
