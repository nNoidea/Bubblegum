use crate::models::{Package, Repository};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCache {
    pub packages: Vec<Package>,
    pub repositories: Vec<Repository>,
}

/// Resolve the Bubblegum cache directory following the XDG Base Directory Specification.
///
/// Relative or blank `XDG_CACHE_HOME` values are ignored per XDG spec, falling back
/// to `<HOME>/.cache/bubblegum` and finally `.bubblegum`.
pub fn resolve_cache_dir(xdg_cache: Option<&str>, home: Option<&str>) -> PathBuf {
    if let Some(xdg_cache) = xdg_cache.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = Path::new(xdg_cache);
        if candidate.is_absolute() {
            return candidate.join("bubblegum");
        }
    }
    if let Some(home) = home.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join(".cache").join("bubblegum");
    }
    PathBuf::from(".bubblegum")
}

pub fn default_cache_dir() -> PathBuf {
    let xdg = std::env::var("XDG_CACHE_HOME").ok();
    let home = std::env::var("HOME").ok();
    resolve_cache_dir(xdg.as_deref(), home.as_deref())
}

pub fn default_cache_path() -> PathBuf {
    default_cache_dir().join("cache.json")
}

pub fn load_cache_from_path(path: &Path) -> Option<AppCache> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str::<AppCache>(&content).ok()
}

pub fn save_cache_to_path(path: &Path, cache: &AppCache) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_string(cache).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("cache.json");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    if let Err(err) = fs::write(&tmp_path, data) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

pub fn load_cache() -> Option<AppCache> {
    load_cache_from_path(&default_cache_path())
}

pub fn save_cache(cache: &AppCache) -> Result<(), std::io::Error> {
    save_cache_to_path(&default_cache_path(), cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PackageManager;
    use crate::test_util::TestTempDir;

    fn sample_cache() -> AppCache {
        AppCache {
            packages: vec![Package {
                id: "test.app".to_string(),
                name: "Test App".to_string(),
                manager: PackageManager::Flatpak,
                version: "1.0.0".to_string(),
                source: Some("flathub".to_string()),
                icon: Some("test-icon".to_string()),
                description: Some("Description".to_string()),
                size: Some("10 MB".to_string()),
                install_date: None,
                is_dependency: false,
                arch: Some("x86_64".to_string()),
                branch: Some("stable".to_string()),
                scope: Some("user".to_string()),
            }],
            repositories: vec![Repository {
                id: "flathub".to_string(),
                name: "Flathub".to_string(),
                manager: PackageManager::Flatpak,
                enabled: true,
                url: Some("https://dl.flathub.org/repo/".to_string()),
                file_path: None,
                added_date: None,
            }],
        }
    }

    #[test]
    fn test_save_and_load_cache_roundtrip() {
        let temp_dir = TestTempDir::new("cache_roundtrip");
        let cache_path = temp_dir.join("sub").join("cache.json");

        let cache = sample_cache();
        assert!(save_cache_to_path(&cache_path, &cache).is_ok());

        let loaded = load_cache_from_path(&cache_path);
        assert_eq!(loaded, Some(cache));

        // Verify no leftover temp files remain after atomic rename
        let entries: Vec<_> = fs::read_dir(temp_dir.join("sub"))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name(), "cache.json");
    }

    #[test]
    fn test_save_cache_atomic_overwrite() {
        let temp_dir = TestTempDir::new("cache_overwrite");
        let cache_path = temp_dir.join("cache.json");

        let initial = sample_cache();
        save_cache_to_path(&cache_path, &initial).unwrap();

        let updated = AppCache::default();
        save_cache_to_path(&cache_path, &updated).unwrap();

        assert_eq!(load_cache_from_path(&cache_path), Some(updated));
    }

    #[test]
    fn test_load_cache_non_existent() {
        let temp_dir = TestTempDir::new("cache_non_existent");
        let dummy = temp_dir.join("missing").join("cache.json");
        assert_eq!(load_cache_from_path(&dummy), None);
    }

    #[test]
    fn test_load_cache_malformed_json() {
        let temp_dir = TestTempDir::new("cache_malformed");
        let cache_path = temp_dir.join("cache.json");
        fs::write(&cache_path, "{ not valid json").unwrap();

        assert_eq!(load_cache_from_path(&cache_path), None);
    }

    #[test]
    fn test_default_cache_paths() {
        let p = default_cache_path();
        assert!(p.ends_with("cache.json"));
        assert!(p.to_string_lossy().contains("bubblegum"));

        let dir = default_cache_dir();
        assert!(dir.ends_with("bubblegum"));
    }

    #[test]
    fn test_resolve_cache_dir_variants() {
        assert_eq!(
            resolve_cache_dir(Some("/custom/cache"), Some("/home/tester")),
            PathBuf::from("/custom/cache/bubblegum")
        );
        // Blank or relative XDG_CACHE_HOME must be ignored per XDG spec
        assert_eq!(
            resolve_cache_dir(Some("   "), Some("/home/tester")),
            PathBuf::from("/home/tester/.cache/bubblegum")
        );
        assert_eq!(
            resolve_cache_dir(Some("relative/cache"), Some("/home/tester")),
            PathBuf::from("/home/tester/.cache/bubblegum")
        );
        assert_eq!(
            resolve_cache_dir(None, Some("/home/tester")),
            PathBuf::from("/home/tester/.cache/bubblegum")
        );
        assert_eq!(resolve_cache_dir(None, Some("  ")), PathBuf::from(".bubblegum"));
        assert_eq!(resolve_cache_dir(None, None), PathBuf::from(".bubblegum"));
    }
}
