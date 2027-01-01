use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, mpsc};

type GtkTestJob = (
    Box<dyn FnOnce() + Send + 'static>,
    mpsc::Sender<std::thread::Result<()>>,
);

/// Execute a test closure on a dedicated, persistent GTK4 + Libadwaita main thread.
///
/// Rust's test harness spawns a fresh OS thread per `#[test]`, whereas GTK4
/// permanently binds its main thread to whichever OS thread initialized it first.
/// Running all GTK/Adwaita widget tests on this single persistent thread ensures
/// every UI test actually executes and is safe under parallel `cargo test`.
/// It refuses the real desktop, where tests would open windows and overwrite the clipboard.
pub fn run_gtk_test<F>(f: F)
where
    F: FnOnce() + Send + 'static,
{
    static GTK_RUNNER: OnceLock<mpsc::Sender<GtkTestJob>> = OnceLock::new();

    let runner_tx = GTK_RUNNER.get_or_init(|| {
        assert!(
            std::env::var_os("BUBBLEGUM_HEADLESS_TEST").is_some(),
            "GTK tests need a private display: run `make test` or `./scripts/headless.sh cargo test`"
        );
        let (tx, rx) = mpsc::channel::<GtkTestJob>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), String>>();

        std::thread::Builder::new()
            .name("gtk-test-main".to_string())
            .spawn(move || {
                if let Err(err) = adw::init() {
                    let _ = init_tx.send(Err(format!("Failed to initialize Libadwaita for tests: {err}")));
                    return;
                }
                if !gtk::is_initialized_main_thread() {
                    let _ = init_tx.send(Err("GTK initialized on another thread before gtk-test-main".to_string()));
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
            })
            .expect("Failed to spawn gtk-test-main thread");

        if let Err(err) = init_rx.recv().expect("gtk-test-main exited before reporting init") {
            panic!("{err}");
        }

        tx
    });

    let (reply_tx, reply_rx) = mpsc::channel();
    runner_tx
        .send((Box::new(f), reply_tx))
        .expect("gtk-test-main thread terminated unexpectedly");

    if let Err(panic_payload) = reply_rx.recv().expect("gtk-test-main dropped reply channel") {
        std::panic::resume_unwind(panic_payload);
    }
}

/// Shared RAII temporary directory for hermetic unit tests.
pub struct TestTempDir(PathBuf);

impl TestTempDir {
    pub fn new(prefix: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("bubblegum_test_{prefix}_{pid}_{id}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create test temp dir");
        Self(dir)
    }
}

impl Deref for TestTempDir {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
