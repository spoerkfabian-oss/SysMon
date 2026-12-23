//! The system's own window for choosing a folder.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

/// Opens the window on its own thread. The answer is `None` if the user chose nothing.
pub(crate) fn open(ctx: egui::Context) -> Receiver<Option<PathBuf>> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let dialog = rfd::FileDialog::new().set_title("Ordner zum Scannen wählen");
        // Nobody listens any more if the program was closed.
        let _ = sender.send(dialog.pick_folder());
        ctx.request_repaint();
    });
    receiver
}
