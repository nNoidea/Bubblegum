use crate::app_state::{AppState, RefreshSummary};
use crate::ui::packages_page::build_packages_page;
use crate::ui::repositories_page::build_repositories_page;
use crate::ui::{configure_icon_theme, show_toast};
use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

fn refresh_toast_text(summary: &RefreshSummary) -> String {
    if summary.is_all_successful() {
        format!(
            "Refreshed successfully ({} packages, {} repositories)",
            summary.total_packages, summary.total_repositories
        )
    } else {
        format!("Refresh issues: {}", summary.failures_summary())
    }
}

pub fn build_window(app: &adw::Application, state: AppState) {
    if let Some(display) = gtk::gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        configure_icon_theme(&theme);
    }

    let toast_overlay = adw::ToastOverlay::new();
    let active_toast: Rc<RefCell<Option<adw::Toast>>> = Rc::new(RefCell::new(None));

    let header_bar = adw::HeaderBar::new();

    let refresh_btn = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh_btn.set_tooltip_text(Some("Refresh Packages"));
    refresh_btn.set_cursor_from_name(Some("pointer"));

    let state_for_refresh = state.clone();
    let toast_overlay_refresh = toast_overlay.clone();
    let active_toast_refresh = Rc::clone(&active_toast);
    refresh_btn.connect_clicked(glib::clone!(
        #[weak]
        refresh_btn,
        move |_| {
            let state = state_for_refresh.clone();
            if state.is_refreshing() {
                return;
            }
            let overlay = toast_overlay_refresh.clone();
            let active_t = Rc::clone(&active_toast_refresh);
            refresh_btn.set_sensitive(false);
            let btn = refresh_btn;
            glib::spawn_future_local(async move {
                let summary_opt = state.fetch_all().await;
                btn.set_sensitive(true);
                if let Some(summary) = summary_opt {
                    show_toast(&overlay, &active_t, adw::Toast::new(&refresh_toast_text(&summary)));
                }
            });
        }
    ));
    header_bar.pack_start(&refresh_btn);

    let view_stack = adw::ViewStack::new();
    let view_switcher = adw::ViewSwitcher::builder()
        .stack(&view_stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    view_switcher.set_cursor_from_name(Some("pointer"));
    header_bar.set_title_widget(Some(&view_switcher));

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text("Search packages...")
        .build();
    search_entry.set_width_request(120);

    header_bar.pack_end(&search_entry);

    let packages_page = build_packages_page(
        state.clone(),
        &search_entry,
        &toast_overlay,
        Rc::clone(&active_toast),
        &refresh_btn,
    );
    let page = view_stack.add_titled(&packages_page, Some("packages"), "Packages");
    page.set_icon_name(Some("view-app-grid-symbolic"));

    let repositories_page = build_repositories_page(state.clone(), &toast_overlay, Rc::clone(&active_toast));
    let page = view_stack.add_titled(&repositories_page, Some("repositories"), "Repositories");
    page.set_icon_name(Some("folder-symbolic"));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header_bar);
    content.append(&view_stack);
    toast_overlay.set_child(Some(&content));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Bubblegum")
        .default_width(1000)
        .default_height(800)
        .content(&toast_overlay)
        .build();

    // Narrow layout: switch to an icon-only view switcher so the window
    // shrinks to ~360px.
    if let Ok(narrow_condition) = adw::BreakpointCondition::parse("max-width: 650px") {
        let narrow_breakpoint = adw::Breakpoint::new(narrow_condition);
        narrow_breakpoint.add_setter(
            &view_switcher,
            "policy",
            Some(&adw::ViewSwitcherPolicy::Narrow.to_value()),
        );
        window.add_breakpoint(narrow_breakpoint);
    }

    search_entry.connect_search_changed(glib::clone!(
        #[weak]
        view_stack,
        move |entry| {
            if !entry.text().is_empty()
                && let Some(visible_child) = view_stack.visible_child_name()
                && visible_child != "packages"
            {
                view_stack.set_visible_child_name("packages");
            }
        }
    ));

    search_entry.set_key_capture_widget(Some(&window.clone().upcast::<gtk::Widget>()));

    let key_capture = gtk::EventControllerKey::new();
    let search_entry_clone = search_entry.clone();
    key_capture.connect_key_pressed(move |_, keyval, _, state| {
        let is_ctrl = state.contains(gtk::gdk::ModifierType::CONTROL_MASK);
        let is_alt = state.contains(gtk::gdk::ModifierType::ALT_MASK);
        if !is_ctrl && !is_alt {
            if keyval == gtk::gdk::Key::BackSpace && !search_entry_clone.has_focus() {
                search_entry_clone.grab_focus();
            } else if let Some(c) = keyval.to_unicode()
                && !c.is_control()
                && !search_entry_clone.has_focus()
            {
                search_entry_clone.grab_focus();
            }
        }
        glib::Propagation::Proceed
    });
    window.add_controller(key_capture);

    window.present();
    search_entry.grab_focus();

    let search_entry_clone2 = search_entry;
    let state_clone = state;
    glib::spawn_future_local(async move {
        state_clone.stream_cache_realtime().await;

        if !state_clone.is_refreshing() {
            refresh_btn.set_sensitive(false);
            let summary = state_clone.fetch_all().await;
            refresh_btn.set_sensitive(true);
            // A refresh nobody asked for only speaks up when something went wrong.
            if let Some(summary) = summary
                && !summary.is_all_successful()
            {
                show_toast(
                    &toast_overlay,
                    &active_toast,
                    adw::Toast::new(&refresh_toast_text(&summary)),
                );
            }
        }

        // Wait a single frame to allow SingleSelection to populate, then reliably clear it.
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            search_entry_clone2.grab_focus();
            glib::ControlFlow::Break
        });
    });
}
