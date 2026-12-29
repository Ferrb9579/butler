//! The computer's own file and folder choosers.
//!
//! A window that is being rebuilt cannot reach its own dialogs (IG-012), so
//! they are asked for once the build is over.

use incular::{
    platform::{FileDialogError, FileDialogOptions},
    runtime::{BuildContext, FileDialogService},
};
use std::path::PathBuf;

pub fn ask<T, F>(
    cx: &BuildContext,
    open: impl FnOnce(FileDialogService) -> F + 'static,
    done: impl FnOnce(Result<T, FileDialogError>) + 'static,
) where
    T: Send + 'static,
    F: Future<Output = Result<T, FileDialogError>> + Send + 'static,
{
    cx.spawn_into(async {}, move |_, runtime| {
        let Some(window) = runtime.window_handle() else {
            return;
        };
        runtime
            .spawner()
            .spawn_into(open(window.file_dialogs()), move |chosen, _| {
                if let Ok(chosen) = chosen {
                    done(chosen);
                }
            });
    });
}

/// One folder; `None` when the user cancels.
pub fn folder(
    cx: &BuildContext,
    title: &str,
    start: Option<PathBuf>,
    done: impl FnOnce(Result<Option<PathBuf>, FileDialogError>) + 'static,
) {
    let mut options = FileDialogOptions::new().title(title);
    if let Some(start) = start {
        options = options.suggested_directory(start);
    }
    ask(
        cx,
        move |dialogs| async move { dialogs.select_folder(options).await },
        done,
    );
}
