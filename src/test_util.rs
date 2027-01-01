//! Test-only helpers.

use gtk4::glib;
use std::sync::{OnceLock, mpsc};

type GtkTestJob = (
    Box<dyn FnOnce() + Send + 'static>,
    mpsc::Sender<std::thread::Result<()>>,
);

/// Runs `f` on one persistent GTK main thread.
///
/// The test harness runs each `#[test]` on its own thread, but GTK binds itself to the
/// thread that initialized it, so every GTK test is funneled through this single thread.
/// It refuses to run outside `scripts/headless.sh` (used by `make test` and CI), so tests
/// never open windows on, or write the clipboard of, the real desktop — and never skip silently.
pub fn run_gtk_test<F>(f: F)
where
    F: FnOnce() + Send + 'static,
{
    static GTK_RUNNER: OnceLock<Result<mpsc::Sender<GtkTestJob>, String>> = OnceLock::new();

    let runner = GTK_RUNNER.get_or_init(|| {
        if std::env::var_os("BUBBLEGUM_HEADLESS_TEST").is_none() {
            return Err("GTK tests must run on a headless display: use `make test` \
                        or `scripts/headless.sh cargo test`"
                .to_string());
        }
        let (tx, rx) = mpsc::channel::<GtkTestJob>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();
        let spawned = std::thread::Builder::new()
            .name("gtk-test-main".to_string())
            .spawn(move || {
                if let Err(err) = libadwaita::init() {
                    let _ = init_tx.send(Err(format!("failed to initialize GTK/Libadwaita: {err}")));
                    return;
                }
                let _ = init_tx.send(Ok(()));
                let main_ctx = glib::MainContext::default();
                while let Ok((job, reply_tx)) = rx.recv() {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    while main_ctx.pending() {
                        main_ctx.iteration(false);
                    }
                    let _ = reply_tx.send(result);
                }
            });
        if let Err(err) = spawned {
            return Err(format!("failed to spawn gtk-test-main: {err}"));
        }
        init_rx
            .recv()
            .map_err(|_| "gtk-test-main exited during init".to_string())??;
        Ok(tx)
    });

    let runner = match runner {
        Ok(tx) => tx,
        Err(err) => panic!("{err}"),
    };
    let (reply_tx, reply_rx) = mpsc::channel();
    if runner.send((Box::new(f), reply_tx)).is_err() {
        panic!("gtk-test-main thread is gone");
    }
    let Ok(result) = reply_rx.recv() else {
        panic!("gtk-test-main dropped the reply channel");
    };
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}
