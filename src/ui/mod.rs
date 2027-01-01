mod packages_page;
mod repositories_page;
mod styling;
mod uninstall_dialog;
mod window;

pub use window::build_window;

use crate::models::PackageManager;
use gtk4 as gtk;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn show_toast(
    overlay: &adw::ToastOverlay,
    active_toast: &Rc<RefCell<Option<adw::Toast>>>,
    toast: adw::Toast,
) {
    // Release the borrow before dismissing: dismiss() can emit signals that touch `active_toast`.
    let previous = active_toast.borrow_mut().replace(toast.clone());
    if let Some(prev) = previous {
        prev.dismiss();
    }
    overlay.add_toast(toast);
}

pub(crate) fn pm_display_info(manager: &PackageManager) -> (&'static str, &'static str) {
    match manager {
        PackageManager::Dnf => ("DNF", "pm-dnf"),
        PackageManager::Flatpak => ("Flatpak", "pm-flatpak"),
        PackageManager::Cargo => ("Cargo", "pm-cargo"),
    }
}

pub fn resolve_icon_name(pkg_icon: Option<&str>) -> Option<String> {
    if gtk::is_initialized_main_thread()
        && let Some(display) = gtk::gdk::Display::default()
    {
        let theme = gtk::IconTheme::for_display(&display);

        if let Some(icon) = pkg_icon {
            if theme.has_icon(icon) {
                return Some(icon.to_string());
            }
            let sym = format!("{}-symbolic", icon);
            if theme.has_icon(&sym) {
                return Some(sym);
            }
        }
    }
    None
}

pub fn configure_icon_theme(theme: &gtk::IconTheme) {
    theme.add_search_path("/var/lib/flatpak/exports/share/icons");
    if let Some(home) = std::env::var_os("HOME") {
        let mut p = std::path::PathBuf::from(home);
        p.push(".local/share/flatpak/exports/share/icons");
        if let Some(s) = p.to_str() {
            theme.add_search_path(s);
        }
    }
    theme.add_search_path("data");
    theme.add_search_path("assets");
}

pub fn format_name_and_version(name: &str, version: &str) -> String {
    format!("{} v{}", name, version.strip_prefix('v').unwrap_or(version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::AppState;
    use adw::prelude::*;

    #[test]
    fn test_resolve_icon_name_none() {
        assert_eq!(resolve_icon_name(None), None);
    }

    #[test]
    fn test_format_name_and_version() {
        assert_eq!(format_name_and_version("ripgrep", "v14.1.0"), "ripgrep v14.1.0");
        assert_eq!(format_name_and_version("firefox", "134.0"), "firefox v134.0");
    }

    #[test]
    fn test_configure_icon_theme() {
        crate::test_util::run_gtk_test(|| {
            if let Some(display) = gtk::gdk::Display::default() {
                let theme = gtk::IconTheme::for_display(&display);
                configure_icon_theme(&theme);
                assert!(resolve_icon_name(Some("com.github.Bubblegum")).is_some());
            }
        });
    }

    #[test]
    fn test_gtk_ui_components_if_available() {
        crate::test_util::run_gtk_test(|| {
            let state = AppState::with_backends(vec![]);
            let toast_overlay = adw::ToastOverlay::new();
            let active_toast = Rc::new(RefCell::new(None));
            let search_entry = gtk::SearchEntry::new();

            let _ = styling::inject_color_css_if_needed("flathub");
            let _ = styling::inject_color_css_if_needed("flathub");
            let _ = styling::inject_color_css_if_needed("fedora");

            let _ = resolve_icon_name(Some("system-search"));
            let _ = resolve_icon_name(Some("nonexistent-icon-xyz"));

            let refresh_btn = gtk::Button::new();
            let packages_page = packages_page::build_packages_page(
                state.clone(),
                &search_entry,
                &toast_overlay,
                Rc::clone(&active_toast),
                &refresh_btn,
            );
            assert!(packages_page.is::<gtk::Widget>());

            let repos_page = repositories_page::build_repositories_page(state, &toast_overlay, active_toast);
            assert!(repos_page.is::<gtk::Widget>());
        });
    }
}
