use crate::backends::{Backend, BackendData, BackendError, get_all_backends};
use crate::models::{Package, PackageManager, Repository};

use gtk4::gio;
use gtk4::gio::prelude::{ListModelExt, ListModelExtManual};
use gtk4::glib;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::task;

fn lock_mutex<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct AtomicFlagGuard(Arc<AtomicBool>);

impl Drop for AtomicFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStatus {
    Idle,
    Loading,
    Loaded { package_count: usize, repo_count: usize },
    Unavailable { reason: String },
    Failed { error: String },
}

#[derive(Debug, Clone)]
pub struct RefreshSummary {
    pub total_packages: usize,
    pub total_repositories: usize,
    pub statuses: HashMap<PackageManager, BackendStatus>,
}

impl RefreshSummary {
    /// Returns `true` when every configured backend either loaded or is simply unavailable
    /// on this system (i.e. zero backends failed).
    pub fn is_all_successful(&self) -> bool {
        !self.statuses.is_empty()
            && self
                .statuses
                .values()
                .all(|s| matches!(s, BackendStatus::Loaded { .. } | BackendStatus::Unavailable { .. }))
    }

    pub fn has_loaded_backend(&self) -> bool {
        self.statuses
            .values()
            .any(|s| matches!(s, BackendStatus::Loaded { .. }))
    }

    pub fn failures_summary(&self) -> String {
        let mut failed = Vec::new();
        for (pm, status) in &self.statuses {
            if let BackendStatus::Failed { error } = status {
                failed.push(format!("{pm} failed ({error})"));
            }
        }
        failed.sort();
        failed.join("; ")
    }
}

fn failure_text(err: &BackendError) -> String {
    match err {
        BackendError::CommandFailed {
            program,
            status,
            stderr,
        } if stderr.trim().is_empty() => format!("{program} exited with {status}"),
        BackendError::CommandFailed {
            program,
            status,
            stderr,
        } => format!("{program} exited with {status}: {}", stderr.trim()),
        other => other.to_string(),
    }
}

pub fn sort_packages(packages: &mut [Package]) {
    packages.sort_by(|a, b| {
        a.is_dependency
            .cmp(&b.is_dependency)
            .then(b.icon.is_some().cmp(&a.icon.is_some()))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

#[derive(Clone)]
pub struct AppState {
    pub packages: gio::ListStore,
    pub repositories: gio::ListStore,
    pub backend_statuses: Arc<Mutex<HashMap<PackageManager, BackendStatus>>>,
    pub is_refreshing: Arc<AtomicBool>,
    pub is_operating: Arc<AtomicBool>,
    refresh_again: Arc<AtomicBool>,
    refresh_generation: Arc<AtomicU64>,
    backends: Vec<Arc<dyn Backend>>,
    cached_snapshot: Arc<Mutex<Option<crate::cache::AppCache>>>,
    custom_cache_path: Arc<Mutex<Option<std::path::PathBuf>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self::with_backends(get_all_backends())
    }

    pub fn with_backends(backends: Vec<Arc<dyn Backend>>) -> Self {
        let mut initial_statuses = HashMap::new();
        for b in &backends {
            initial_statuses.insert(b.manager(), BackendStatus::Idle);
        }

        Self {
            packages: gio::ListStore::new::<glib::BoxedAnyObject>(),
            repositories: gio::ListStore::new::<glib::BoxedAnyObject>(),
            backend_statuses: Arc::new(Mutex::new(initial_statuses)),
            is_refreshing: Arc::new(AtomicBool::new(false)),
            is_operating: Arc::new(AtomicBool::new(false)),
            refresh_again: Arc::new(AtomicBool::new(false)),
            refresh_generation: Arc::new(AtomicU64::new(0)),
            backends,
            cached_snapshot: Arc::new(Mutex::new(None)),
            custom_cache_path: Arc::new(Mutex::new(None)),
        }
    }

    #[cfg(test)]
    pub fn set_custom_cache_path(&self, path: Option<std::path::PathBuf>) {
        *lock_mutex(&self.custom_cache_path) = path;
    }

    #[cfg(test)]
    pub fn load_from_cache_path(&self, path: &std::path::Path) -> bool {
        if let Some(cache) = crate::cache::load_cache_from_path(path) {
            let glib_pkgs: Vec<glib::BoxedAnyObject> =
                cache.packages.iter().cloned().map(glib::BoxedAnyObject::new).collect();
            self.packages.splice(0, self.packages.n_items(), &glib_pkgs);

            let glib_repos: Vec<glib::BoxedAnyObject> = cache
                .repositories
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect();
            self.repositories.splice(0, self.repositories.n_items(), &glib_repos);

            let mut counts: HashMap<PackageManager, (usize, usize)> = HashMap::new();
            for pkg in &cache.packages {
                counts.entry(pkg.manager.clone()).or_insert((0, 0)).0 += 1;
            }
            for repo in &cache.repositories {
                counts.entry(repo.manager.clone()).or_insert((0, 0)).1 += 1;
            }

            {
                let mut statuses = lock_mutex(&self.backend_statuses);
                for b in &self.backends {
                    let mgr = b.manager();
                    let (p_cnt, r_cnt) = counts.get(&mgr).copied().unwrap_or((0, 0));
                    statuses.insert(
                        mgr,
                        BackendStatus::Loaded {
                            package_count: p_cnt,
                            repo_count: r_cnt,
                        },
                    );
                }
            }

            *lock_mutex(&self.cached_snapshot) = Some(cache);
            true
        } else {
            false
        }
    }

    fn is_cache_stream_stale(&self, start_gen: u64) -> bool {
        self.is_refreshing.load(Ordering::SeqCst) || self.refresh_generation.load(Ordering::SeqCst) != start_gen
    }

    pub async fn stream_cache_realtime(&self) {
        let start_gen = self.refresh_generation.load(Ordering::SeqCst);
        if self.is_cache_stream_stale(start_gen) {
            return;
        }

        let custom_path = lock_mutex(&self.custom_cache_path).clone();
        let cache = task::spawn_blocking(move || {
            if let Some(ref path) = custom_path {
                crate::cache::load_cache_from_path(path)
            } else {
                crate::cache::load_cache()
            }
        })
        .await
        .ok()
        .flatten();

        if let Some(c) = cache
            && !self.is_cache_stream_stale(start_gen)
        {
            self.stream_cache_data_with_generation(c, start_gen).await;
        }
    }

    #[cfg(test)]
    pub async fn stream_cache_data(&self, cache: crate::cache::AppCache) {
        let start_gen = self.refresh_generation.load(Ordering::SeqCst);
        self.stream_cache_data_with_generation(cache, start_gen).await;
    }

    async fn stream_cache_data_with_generation(&self, cache: crate::cache::AppCache, start_gen: u64) {
        if self.is_cache_stream_stale(start_gen) {
            return;
        }

        let glib_repos: Vec<glib::BoxedAnyObject> = cache
            .repositories
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.repositories.splice(0, self.repositories.n_items(), &glib_repos);

        let mut counts: HashMap<PackageManager, (usize, usize)> = HashMap::new();
        for pkg in &cache.packages {
            counts.entry(pkg.manager.clone()).or_insert((0, 0)).0 += 1;
        }
        for repo in &cache.repositories {
            counts.entry(repo.manager.clone()).or_insert((0, 0)).1 += 1;
        }

        {
            let mut statuses = lock_mutex(&self.backend_statuses);
            for b in &self.backends {
                let mgr = b.manager();
                let (p_cnt, r_cnt) = counts.get(&mgr).copied().unwrap_or((0, 0));
                statuses.insert(
                    mgr,
                    BackendStatus::Loaded {
                        package_count: p_cnt,
                        repo_count: r_cnt,
                    },
                );
            }
        }

        let total = cache.packages.len();
        if total == 0 {
            if !self.is_cache_stream_stale(start_gen) {
                *lock_mutex(&self.cached_snapshot) = Some(cache);
            }
            return;
        }

        let first_batch_size = 25.min(total);
        let first_chunk: Vec<glib::BoxedAnyObject> = cache.packages[..first_batch_size]
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.packages.splice(0, self.packages.n_items(), &first_chunk);

        let mut current_idx = first_batch_size;
        while current_idx < total {
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;

            if self.is_cache_stream_stale(start_gen) {
                return;
            }

            let next_idx = (current_idx + 50).min(total);
            let chunk: Vec<glib::BoxedAnyObject> = cache.packages[current_idx..next_idx]
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect();
            let current_len = self.packages.n_items();
            self.packages.splice(current_len, 0, &chunk);
            current_idx = next_idx;
        }

        if !self.is_cache_stream_stale(start_gen) {
            *lock_mutex(&self.cached_snapshot) = Some(cache);
        }
    }

    pub fn is_refreshing(&self) -> bool {
        self.is_refreshing.load(Ordering::SeqCst)
    }

    pub fn is_operating(&self) -> bool {
        self.is_operating.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn get_statuses(&self) -> HashMap<PackageManager, BackendStatus> {
        lock_mutex(&self.backend_statuses).clone()
    }

    /// Ask the running refresh to start over when it finishes, because what it already read may be
    /// out of date. Returns `false` when no refresh is running; the caller then starts one.
    pub fn queue_refresh(&self) -> bool {
        let running = self.is_refreshing();
        if running {
            self.refresh_again.store(true, Ordering::SeqCst);
        }
        running
    }

    fn listed_packages(&self, manager: &PackageManager) -> Vec<Package> {
        self.packages
            .iter::<glib::BoxedAnyObject>()
            .filter_map(Result::ok)
            .map(|obj| obj.borrow::<Package>().clone())
            .filter(|p| p.manager == *manager)
            .collect()
    }

    fn listed_repositories(&self, manager: &PackageManager) -> Vec<Repository> {
        self.repositories
            .iter::<glib::BoxedAnyObject>()
            .filter_map(Result::ok)
            .map(|obj| obj.borrow::<Repository>().clone())
            .filter(|r| r.manager == *manager)
            .collect()
    }

    pub async fn fetch_all(&self) -> Option<RefreshSummary> {
        if self.is_refreshing.swap(true, Ordering::SeqCst) {
            // Already refreshing, prevent overlapping refresh
            return None;
        }

        // Advance generation immediately so any in-flight startup cache stream aborts.
        self.refresh_generation.fetch_add(1, Ordering::SeqCst);
        let _guard = AtomicFlagGuard(Arc::clone(&self.is_refreshing));

        loop {
            self.refresh_again.store(false, Ordering::SeqCst);
            let summary = self.fetch_once().await;
            if !self.refresh_again.load(Ordering::SeqCst) {
                return Some(summary);
            }
        }
    }

    async fn fetch_once(&self) -> RefreshSummary {
        // Mark backends as loading
        {
            let mut statuses = lock_mutex(&self.backend_statuses);
            for b in &self.backends {
                statuses.insert(b.manager(), BackendStatus::Loading);
            }
        }

        let mut tasks = Vec::new();
        for backend in &self.backends {
            let b = Arc::clone(backend);
            tasks.push((backend.manager(), task::spawn_blocking(move || b.refresh())));
        }

        let mut all_pkgs = Vec::new();
        let mut all_repos = Vec::new();
        let mut new_statuses = HashMap::new();

        for (mgr, t) in tasks {
            let res = t.await.unwrap_or_else(|e| {
                Err(BackendError::Io {
                    detail: format!("backend task failed: {e}"),
                })
            });
            let status = match res {
                Ok(BackendData {
                    mut packages,
                    mut repositories,
                }) => {
                    let status = BackendStatus::Loaded {
                        package_count: packages.len(),
                        repo_count: repositories.len(),
                    };
                    for p in &mut packages {
                        p.icon = crate::ui::resolve_icon_name(p.icon.as_deref());
                    }
                    all_pkgs.append(&mut packages);
                    all_repos.append(&mut repositories);
                    status
                }
                Err(BackendError::Unavailable { program }) => BackendStatus::Unavailable {
                    reason: format!("{program} not found"),
                },
                Err(err) => {
                    // A failed refresh says nothing about what is installed: keep what is listed.
                    all_pkgs.append(&mut self.listed_packages(&mgr));
                    all_repos.append(&mut self.listed_repositories(&mgr));
                    BackendStatus::Failed {
                        error: failure_text(&err),
                    }
                }
            };
            new_statuses.insert(mgr, status);
        }

        sort_packages(&mut all_pkgs);

        let total_pkgs = all_pkgs.len();
        let total_repos = all_repos.len();

        {
            let mut statuses = lock_mutex(&self.backend_statuses);
            (*statuses).clone_from(&new_statuses);
        }

        let is_identical = {
            let snap = lock_mutex(&self.cached_snapshot);
            if let Some(ref cached) = *snap {
                cached.packages == all_pkgs && cached.repositories == all_repos
            } else {
                false
            }
        };

        if !is_identical {
            let glib_pkgs: Vec<glib::BoxedAnyObject> =
                all_pkgs.iter().cloned().map(glib::BoxedAnyObject::new).collect();
            self.packages.splice(0, self.packages.n_items(), &glib_pkgs);

            let glib_repos: Vec<glib::BoxedAnyObject> =
                all_repos.iter().cloned().map(glib::BoxedAnyObject::new).collect();
            self.repositories.splice(0, self.repositories.n_items(), &glib_repos);

            *lock_mutex(&self.cached_snapshot) = Some(crate::cache::AppCache {
                packages: all_pkgs.clone(),
                repositories: all_repos.clone(),
            });
        }

        let summary = RefreshSummary {
            total_packages: total_pkgs,
            total_repositories: total_repos,
            statuses: new_statuses,
        };

        if summary.is_all_successful() && summary.has_loaded_backend() {
            let cache_to_save = crate::cache::AppCache {
                packages: all_pkgs,
                repositories: all_repos,
            };
            let custom_path = lock_mutex(&self.custom_cache_path).clone();
            let _ = task::spawn_blocking(move || {
                if let Some(path) = custom_path {
                    let _ = crate::cache::save_cache_to_path(&path, &cache_to_save);
                } else {
                    let _ = crate::cache::save_cache(&cache_to_save);
                }
            })
            .await;
        }

        summary
    }

    pub async fn check_uninstall_impact(&self, package: &Package) -> Result<Vec<String>, BackendError> {
        let backend = self
            .backends
            .iter()
            .find(|b| b.manager() == package.manager)
            .map(Arc::clone);

        if let Some(backend) = backend {
            let pkg_clone = package.clone();
            task::spawn_blocking(move || backend.check_uninstall_impact(&pkg_clone))
                .await
                .unwrap_or_else(|e| {
                    Err(BackendError::Io {
                        detail: format!("Task execution error: {e}"),
                    })
                })
        } else {
            Ok(Vec::new())
        }
    }

    pub async fn uninstall_with_logs<F>(&self, package: &Package, on_line: F) -> Result<(), BackendError>
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        if self.is_operating.swap(true, Ordering::SeqCst) {
            return Err(BackendError::Io {
                detail: "Another package operation is currently in progress".to_string(),
            });
        }

        let guard = AtomicFlagGuard(Arc::clone(&self.is_operating));

        let backend = self
            .backends
            .iter()
            .find(|b| b.manager() == package.manager)
            .map(Arc::clone);

        if let Some(backend) = backend {
            let pkg_clone = package.clone();
            task::spawn_blocking(move || {
                let _guard = guard;
                backend.uninstall_with_logs(&pkg_clone, &|line| {
                    on_line(line.to_string());
                })
            })
            .await
            .unwrap_or_else(|e| {
                Err(BackendError::Io {
                    detail: format!("Task execution error: {e}"),
                })
            })
        } else {
            drop(guard);
            Err(BackendError::Unavailable {
                program: format!("{}", package.manager),
            })
        }
    }

    #[cfg(test)]
    pub async fn uninstall(&self, package: &Package) -> Result<(), BackendError> {
        self.uninstall_with_logs(package, |_| {}).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TestTempDir;
    use gtk4::glib::object::Cast;

    struct MockBackend {
        manager: PackageManager,
        refresh_result: Mutex<Option<Result<BackendData, BackendError>>>,
        uninstall_result: Mutex<Option<Result<(), BackendError>>>,
        uninstalled_packages: Mutex<Vec<Package>>,
        impact_result: Mutex<Option<Result<Vec<String>, BackendError>>>,
        log_messages: Mutex<Vec<String>>,
    }

    impl MockBackend {
        fn new(manager: PackageManager, refresh_result: Result<BackendData, BackendError>) -> Self {
            Self {
                manager,
                refresh_result: Mutex::new(Some(refresh_result)),
                uninstall_result: Mutex::new(Some(Ok(()))),
                uninstalled_packages: Mutex::new(Vec::new()),
                impact_result: Mutex::new(None),
                log_messages: Mutex::new(Vec::new()),
            }
        }

        fn set_uninstall_result(&self, res: Result<(), BackendError>) {
            *self.uninstall_result.lock().unwrap() = Some(res);
        }

        fn set_impact_result(&self, res: Result<Vec<String>, BackendError>) {
            *self.impact_result.lock().unwrap() = Some(res);
        }

        fn set_log_messages(&self, msgs: Vec<String>) {
            *self.log_messages.lock().unwrap() = msgs;
        }
    }

    impl Backend for MockBackend {
        fn manager(&self) -> PackageManager {
            self.manager.clone()
        }

        fn refresh(&self) -> Result<BackendData, BackendError> {
            self.refresh_result
                .lock()
                .unwrap()
                .clone()
                .expect("refresh_result must be set")
        }

        fn check_uninstall_impact(&self, _package: &Package) -> Result<Vec<String>, BackendError> {
            if let Some(res) = self.impact_result.lock().unwrap().clone() {
                res
            } else {
                Ok(Vec::new())
            }
        }

        fn uninstall(&self, package: &Package) -> Result<(), BackendError> {
            self.uninstalled_packages.lock().unwrap().push(package.clone());
            self.uninstall_result.lock().unwrap().as_ref().unwrap().clone()
        }

        fn uninstall_with_logs(
            &self,
            package: &Package,
            on_line: &(dyn Fn(&str) + Send + Sync),
        ) -> Result<(), BackendError> {
            for line in self.log_messages.lock().unwrap().iter() {
                on_line(line);
            }
            self.uninstall(package)
        }
    }

    fn make_test_package(name: &str, is_dependency: bool, icon: Option<&str>) -> Package {
        Package {
            id: name.to_string(),
            name: name.to_string(),
            manager: PackageManager::Dnf,
            version: "1.0".to_string(),
            source: None,
            icon: icon.map(str::to_string),
            description: None,
            size: None,
            install_date: None,
            is_dependency,
            arch: None,
            branch: None,
            scope: None,
        }
    }

    #[test]
    fn test_sort_packages() {
        let mut pkgs = vec![
            make_test_package("zebra", false, None),
            make_test_package("dep_alpha", true, Some("icon")),
            make_test_package("Alpha", false, Some("icon")),
            make_test_package("beta", false, None),
            make_test_package("apple", false, Some("icon")),
        ];

        sort_packages(&mut pkgs);

        assert_eq!(pkgs[0].name, "Alpha");
        assert_eq!(pkgs[1].name, "apple");
        assert_eq!(pkgs[2].name, "beta");
        assert_eq!(pkgs[3].name, "zebra");
        assert_eq!(pkgs[4].name, "dep_alpha");
    }

    #[test]
    fn test_app_state_creation() {
        let state = AppState::new();
        assert_eq!(state.packages.n_items(), 0);
        assert_eq!(state.repositories.n_items(), 0);
        assert!(!state.is_refreshing());
        assert!(!state.is_operating());

        let cloned = state.clone();
        assert_eq!(cloned.packages.n_items(), state.packages.n_items());
    }

    #[test]
    fn test_app_state_fetch_all_with_partial_results() {
        let temp_dir = TestTempDir::new("partial_results");
        let cache_file = temp_dir.join("cache.json");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let pkg1 = make_test_package("pkg-flatpak", false, None);
            let b_flatpak = Arc::new(MockBackend::new(
                PackageManager::Flatpak,
                Ok(BackendData {
                    packages: vec![pkg1],
                    repositories: vec![],
                }),
            ));

            let b_dnf = Arc::new(MockBackend::new(
                PackageManager::Dnf,
                Err(BackendError::CommandFailed {
                    program: "dnf".to_string(),
                    status: 1,
                    stderr: "network timeout".to_string(),
                }),
            ));

            let b_cargo = Arc::new(MockBackend::new(
                PackageManager::Cargo,
                Err(BackendError::Unavailable {
                    program: "cargo".to_string(),
                }),
            ));

            let state = AppState::with_backends(vec![b_flatpak, b_dnf, b_cargo]);
            state.set_custom_cache_path(Some(cache_file.clone()));

            let summary = state.fetch_all().await.expect("Should return summary");
            assert!(!summary.is_all_successful());
            assert!(summary.failures_summary().contains("DNF failed"));
            assert!(!summary.failures_summary().contains("Cargo unavailable"));

            // Partial results preserved: Flatpak package was loaded even though DNF failed.
            assert_eq!(state.packages.n_items(), 1);
            assert_eq!(summary.total_packages, 1);
            assert!(!cache_file.exists());

            let statuses = state.get_statuses();
            assert_eq!(
                statuses.get(&PackageManager::Flatpak),
                Some(&BackendStatus::Loaded {
                    package_count: 1,
                    repo_count: 0
                })
            );
            assert!(matches!(
                statuses.get(&PackageManager::Dnf),
                Some(BackendStatus::Failed { .. })
            ));
            assert!(matches!(
                statuses.get(&PackageManager::Cargo),
                Some(BackendStatus::Unavailable { .. })
            ));
        });
    }

    /// Backend whose refresh runs a closure, told how many times it was called before.
    struct ScriptedBackend<F> {
        manager: PackageManager,
        calls: std::sync::atomic::AtomicUsize,
        refresh: F,
    }

    impl<F> ScriptedBackend<F>
    where
        F: Fn(usize) -> Result<BackendData, BackendError> + Send + Sync,
    {
        fn new(manager: PackageManager, refresh: F) -> Arc<Self> {
            Arc::new(Self {
                manager,
                calls: std::sync::atomic::AtomicUsize::new(0),
                refresh,
            })
        }
    }

    impl<F> Backend for ScriptedBackend<F>
    where
        F: Fn(usize) -> Result<BackendData, BackendError> + Send + Sync,
    {
        fn manager(&self) -> PackageManager {
            self.manager.clone()
        }

        fn refresh(&self) -> Result<BackendData, BackendError> {
            (self.refresh)(self.calls.fetch_add(1, Ordering::SeqCst))
        }

        fn uninstall(&self, _package: &Package) -> Result<(), BackendError> {
            Ok(())
        }
    }

    fn only_package(name: &str) -> BackendData {
        BackendData {
            packages: vec![make_test_package(name, false, None)],
            repositories: vec![],
        }
    }

    fn listed_names(state: &AppState) -> Vec<String> {
        let packages = state.listed_packages(&PackageManager::Dnf);
        packages.into_iter().map(|p| p.name).collect()
    }

    #[tokio::test]
    async fn test_panicking_backend_is_reported_and_never_cached() {
        let temp_dir = TestTempDir::new("panicking_backend");
        let cache_file = temp_dir.join("cache.json");
        let state = AppState::with_backends(vec![
            ScriptedBackend::new(PackageManager::Dnf, |_| panic!("boom")),
            ScriptedBackend::new(PackageManager::Cargo, |_| Ok(BackendData::default())),
        ]);
        state.set_custom_cache_path(Some(cache_file.clone()));

        let summary = state.fetch_all().await.unwrap();
        assert!(!summary.is_all_successful());
        assert!(summary.failures_summary().contains("DNF failed"));
        assert!(!cache_file.exists(), "a partial list must not be cached as complete");
    }

    #[tokio::test]
    async fn test_failed_refresh_keeps_listed_packages() {
        let temp_dir = TestTempDir::new("failed_refresh_keeps");
        let state = AppState::with_backends(vec![ScriptedBackend::new(PackageManager::Dnf, |call| {
            if call == 0 {
                Ok(only_package("kept"))
            } else {
                Err(BackendError::Io {
                    detail: "locked".to_string(),
                })
            }
        })]);
        state.set_custom_cache_path(Some(temp_dir.join("cache.json")));

        state.fetch_all().await.unwrap();
        let summary = state.fetch_all().await.unwrap();
        assert!(!summary.is_all_successful());
        assert_eq!(listed_names(&state), ["kept"]);
    }

    #[tokio::test]
    async fn test_refresh_queued_during_refresh_runs_again() {
        let temp_dir = TestTempDir::new("queued_refresh");
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let gates = Mutex::new(Some((started_tx, finish_rx)));
        let state = AppState::with_backends(vec![ScriptedBackend::new(PackageManager::Dnf, move |call| {
            if let Some((started, finish)) = gates.lock().unwrap().take() {
                started.send(()).unwrap();
                finish.recv().unwrap();
            }
            Ok(only_package(if call == 0 { "stale" } else { "fresh" }))
        })]);
        state.set_custom_cache_path(Some(temp_dir.join("cache.json")));
        assert!(!state.queue_refresh(), "nothing to queue behind");

        let uninstall_finishes = async {
            started_rx.await.unwrap();
            assert!(state.queue_refresh());
            finish_tx.send(()).unwrap();
        };
        let (summary, ()) = tokio::join!(state.fetch_all(), uninstall_finishes);
        assert!(summary.is_some());
        assert_eq!(listed_names(&state), ["fresh"]);
        assert!(!state.is_refreshing());
    }

    #[test]
    fn test_unavailable_backend_is_not_treated_as_error_and_persists_cache() {
        let temp_dir = TestTempDir::new("unavailable_ok");
        let cache_file = temp_dir.join("cache.json");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let pkg = make_test_package("pkg-flatpak", false, None);
            let b_flatpak = Arc::new(MockBackend::new(
                PackageManager::Flatpak,
                Ok(BackendData {
                    packages: vec![pkg],
                    repositories: vec![],
                }),
            ));
            let b_dnf = Arc::new(MockBackend::new(
                PackageManager::Dnf,
                Err(BackendError::Unavailable {
                    program: "dnf".to_string(),
                }),
            ));

            let state = AppState::with_backends(vec![b_flatpak, b_dnf]);
            state.set_custom_cache_path(Some(cache_file.clone()));

            let summary = state.fetch_all().await.expect("summary");
            assert!(summary.is_all_successful());
            assert!(summary.failures_summary().is_empty());
            assert!(cache_file.exists());
        });
    }

    #[test]
    fn test_app_state_prevent_overlapping_refresh() {
        let state = AppState::with_backends(vec![]);
        state.is_refreshing.store(true, Ordering::SeqCst);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let res = state.fetch_all().await;
            assert!(res.is_none());
        });
    }

    #[test]
    fn test_app_state_uninstall_routing_and_guards() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let b_dnf = Arc::new(MockBackend::new(PackageManager::Dnf, Ok(BackendData::default())));
            let state = AppState::with_backends(vec![Arc::clone(&b_dnf) as Arc<dyn Backend>]);

            let pkg = make_test_package("my-app", false, None);

            // Success uninstall
            assert!(state.uninstall(&pkg).await.is_ok());
            assert!(!state.is_operating());
            assert_eq!(b_dnf.uninstalled_packages.lock().unwrap().len(), 1);

            // Failure uninstall clears busy guard
            b_dnf.set_uninstall_result(Err(BackendError::CommandFailed {
                program: "pkexec".to_string(),
                status: 1,
                stderr: "auth failed".to_string(),
            }));
            let err = state.uninstall(&pkg).await.unwrap_err();
            assert!(!state.is_operating());
            match err {
                BackendError::CommandFailed { stderr, .. } => {
                    assert_eq!(stderr, "auth failed");
                }
                _ => panic!("Expected CommandFailed error"),
            }

            // Concurrent operation guard
            state.is_operating.store(true, Ordering::SeqCst);
            let concurrent_err = state.uninstall(&pkg).await.unwrap_err();
            assert!(matches!(concurrent_err, BackendError::Io { .. }));
        });
    }

    #[test]
    fn test_app_state_check_uninstall_impact_and_uninstall_with_logs() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let b_dnf = Arc::new(MockBackend::new(PackageManager::Dnf, Ok(BackendData::default())));
            b_dnf.set_impact_result(Ok(vec!["dep1".to_string(), "dep2".to_string()]));
            b_dnf.set_log_messages(vec!["step 1".to_string(), "step 2".to_string()]);

            let state = AppState::with_backends(vec![b_dnf]);
            let pkg = make_test_package("my-app", false, None);

            // Impact check
            let impact = state.check_uninstall_impact(&pkg).await.unwrap();
            assert_eq!(impact, vec!["dep1".to_string(), "dep2".to_string()]);

            // Streaming uninstall
            let logs = Arc::new(Mutex::new(Vec::new()));
            let logs_clone = Arc::clone(&logs);
            assert!(
                state
                    .uninstall_with_logs(&pkg, move |line| {
                        logs_clone.lock().unwrap().push(line);
                    })
                    .await
                    .is_ok()
            );

            assert_eq!(*logs.lock().unwrap(), vec!["step 1".to_string(), "step 2".to_string()]);

            // Missing backend error clears busy flag
            let flatpak_pkg = Package {
                manager: PackageManager::Flatpak,
                ..pkg.clone()
            };
            assert!(state.uninstall_with_logs(&flatpak_pkg, |_| {}).await.is_err());
            assert!(!state.is_operating());
            assert_eq!(
                state.check_uninstall_impact(&flatpak_pkg).await.unwrap(),
                Vec::<String>::new()
            );
        });
    }

    #[test]
    fn test_app_state_load_from_cache_path_success() {
        let temp_dir = TestTempDir::new("appstate_cache");
        let cache_path = temp_dir.join("cache.json");

        let pkg = make_test_package("cached-app", false, Some("cached-icon"));
        let repo = Repository {
            id: "cached-repo".to_string(),
            name: "Cached Repo".to_string(),
            manager: PackageManager::Dnf,
            enabled: true,
            url: Some("https://example.com/repo".to_string()),
            file_path: None,
            added_date: None,
        };
        let cache = crate::cache::AppCache {
            packages: vec![pkg],
            repositories: vec![repo],
        };
        crate::cache::save_cache_to_path(&cache_path, &cache).unwrap();

        let b_dnf = Arc::new(MockBackend::new(PackageManager::Dnf, Ok(BackendData::default())));
        let state = AppState::with_backends(vec![b_dnf]);

        assert!(state.load_from_cache_path(&cache_path));
        assert_eq!(state.packages.n_items(), 1);
        assert_eq!(state.repositories.n_items(), 1);

        let statuses = state.get_statuses();
        assert_eq!(
            statuses.get(&PackageManager::Dnf),
            Some(&BackendStatus::Loaded {
                package_count: 1,
                repo_count: 1,
            })
        );
    }

    #[test]
    fn test_app_state_load_from_cache_path_non_existent() {
        let temp_dir = TestTempDir::new("appstate_missing_cache");
        let non_existent = temp_dir.join("missing.json");
        let state = AppState::with_backends(vec![]);
        assert!(!state.load_from_cache_path(&non_existent));
        assert_eq!(state.packages.n_items(), 0);
    }

    #[test]
    fn test_app_state_load_initial_cache_and_stream_remaining() {
        let temp_dir = TestTempDir::new("stream_cache");
        let cache_file = temp_dir.join("cache.json");

        let mut pkgs = Vec::new();
        for i in 0..120 {
            pkgs.push(make_test_package(&format!("pkg-{i}"), false, None));
        }
        let cache = crate::cache::AppCache {
            packages: pkgs,
            repositories: vec![],
        };
        crate::cache::save_cache_to_path(&cache_file, &cache).unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let state = AppState::with_backends(vec![]);
            state.set_custom_cache_path(Some(cache_file.clone()));

            state.stream_cache_realtime().await;
            assert_eq!(state.packages.n_items(), 120);

            // Small cache (<= 25)
            let small_cache = crate::cache::AppCache {
                packages: vec![make_test_package("small-pkg", false, None)],
                repositories: vec![],
            };
            let state_small = AppState::with_backends(vec![]);
            state_small.stream_cache_data(small_cache).await;
            assert_eq!(state_small.packages.n_items(), 1);

            // Empty cache
            let empty_cache = crate::cache::AppCache::default();
            let state_empty = AppState::with_backends(vec![]);
            state_empty.stream_cache_data(empty_cache).await;
            assert_eq!(state_empty.packages.n_items(), 0);
        });
    }

    #[test]
    fn test_stream_cache_aborts_when_refresh_starts() {
        let temp_dir = TestTempDir::new("stream_race");
        let cache_file = temp_dir.join("cache.json");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let fresh_pkg = make_test_package("fresh-pkg", false, None);
            let b_dnf = Arc::new(MockBackend::new(
                PackageManager::Dnf,
                Ok(BackendData {
                    packages: vec![fresh_pkg],
                    repositories: vec![],
                }),
            ));
            let state = AppState::with_backends(vec![b_dnf]);
            state.set_custom_cache_path(Some(cache_file));

            let stale_pkgs: Vec<Package> = (0..120)
                .map(|i| make_test_package(&format!("stale-{i}"), false, None))
                .collect();
            let stale_cache = crate::cache::AppCache {
                packages: stale_pkgs,
                repositories: vec![],
            };

            let state_stream = state.clone();
            let state_refresh = state.clone();

            let (_, summary) = tokio::join!(state_stream.stream_cache_data(stale_cache), async move {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                state_refresh.fetch_all().await
            });

            assert!(summary.is_some());
            // Stale stream must have aborted; only the fresh package should remain.
            assert_eq!(state.packages.n_items(), 1);
            let item = state.packages.item(0).unwrap();
            let boxed = item.downcast::<glib::BoxedAnyObject>().unwrap();
            let pkg = boxed.borrow::<Package>();
            assert_eq!(pkg.name, "fresh-pkg");
        });
    }

    #[test]
    fn test_app_state_fetch_all_persists_cache_and_skips_identical() {
        let temp_dir = TestTempDir::new("fetch_cache");
        let cache_file = temp_dir.join("cache.json");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let pkg = make_test_package("persisted-pkg", false, None);
            let b_dnf = Arc::new(MockBackend::new(
                PackageManager::Dnf,
                Ok(BackendData {
                    packages: vec![pkg],
                    repositories: vec![],
                }),
            ));
            let state = AppState::with_backends(vec![b_dnf]);
            state.set_custom_cache_path(Some(cache_file.clone()));

            // Initial fetch saves cache
            let summary = state.fetch_all().await;
            assert!(summary.is_some());
            assert!(cache_file.exists());

            let loaded_cache = crate::cache::load_cache_from_path(&cache_file);
            assert!(loaded_cache.is_some());
            assert_eq!(loaded_cache.unwrap().packages.len(), 1);

            // Fetch again: data is identical, should skip re-splicing
            let summary2 = state.fetch_all().await;
            assert!(summary2.is_some());
            assert_eq!(state.packages.n_items(), 1);
        });
    }

    #[test]
    fn test_app_state_fetch_all_does_not_persist_cache_when_all_unavailable() {
        let temp_dir = TestTempDir::new("fetch_all_unavail");
        let cache_file = temp_dir.join("cache.json");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let b_dnf = Arc::new(MockBackend::new(
                PackageManager::Dnf,
                Err(BackendError::Unavailable {
                    program: "dnf".to_string(),
                }),
            ));
            let state = AppState::with_backends(vec![b_dnf]);
            state.set_custom_cache_path(Some(cache_file.clone()));

            let summary = state.fetch_all().await.expect("summary");
            assert!(summary.is_all_successful());
            assert!(!summary.has_loaded_backend());
            assert!(!cache_file.exists());
        });
    }
}
