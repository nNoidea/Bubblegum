use crate::app_state::{AppState, RefreshSummary};
use crate::backends::BackendError;
use crate::models::{Package, Repository};
use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use gtk::glib;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

fn lock_mutex<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn show_toast(overlay: &adw::ToastOverlay, active_toast: &Rc<RefCell<Option<adw::Toast>>>, toast: adw::Toast) {
    // Release the borrow before dismissing: dismiss() can emit signals that touch `active_toast`.
    let previous = active_toast.borrow_mut().replace(toast.clone());
    if let Some(prev) = previous {
        prev.dismiss();
    }
    overlay.add_toast(toast);
}

thread_local! {
    static INJECTED_COLORS: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::new(std::collections::HashSet::new());
    static GLOBAL_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
    static GLOBAL_CSS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static FUZZY_MATCHER: SkimMatcherV2 = SkimMatcherV2::default();
    static PROVIDER_ATTACHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn generate_color(seed: &str) -> (String, String) {
    if seed.to_lowercase() == "fedora" {
        return ("@accent_bg_color".to_string(), "@accent_fg_color".to_string());
    }

    let mut hasher = DefaultHasher::new();
    seed.hash(&mut hasher);
    let hash = hasher.finish();

    let h = (hash % 360) as f64;
    let s = 0.6 + ((hash / 360) % 20) as f64 / 100.0;
    let l = 0.4 + ((hash / 7200) % 20) as f64 / 100.0;

    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;

    let (r_, g_, b_) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    let r = ((r_ + m) * 255.0) as u8;
    let g = ((g_ + m) * 255.0) as u8;
    let b = ((b_ + m) * 255.0) as u8;

    let luminance = 0.299 * (r as f64) + 0.587 * (g as f64) + 0.114 * (b as f64);
    let fg_color = if luminance > 128.0 { "#000000" } else { "#ffffff" };

    (format!("#{:02x}{:02x}{:02x}", r, g, b), fg_color.to_string())
}

fn inject_color_css_if_needed(source_text: &str) -> String {
    let mut hasher = DefaultHasher::new();
    source_text.hash(&mut hasher);
    let class_name = format!("src-color-{:x}", hasher.finish());

    INJECTED_COLORS.with(|injected| {
        let mut injected = injected.borrow_mut();
        if !injected.contains(&class_name) {
            let (bg, fg) = generate_color(source_text);

            GLOBAL_CSS.with(|css| {
                let mut css_str = css.borrow_mut();
                css_str.push_str(&format!(
                    ".{} {{ background-color: {}; color: {}; }}\n",
                    class_name, bg, fg
                ));

                GLOBAL_PROVIDER.with(|provider| {
                    provider.load_from_data(&css_str);
                    PROVIDER_ATTACHED.with(|attached| {
                        if !attached.get()
                            && let Some(display) = gtk::gdk::Display::default()
                        {
                            gtk::style_context_add_provider_for_display(
                                &display,
                                provider,
                                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                            );
                            attached.set(true);
                        }
                    });
                });
            });

            injected.insert(class_name.clone());
        }
    });

    class_name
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

        // A refresh nobody asked for only speaks up when something went wrong.
        if let Some(summary) = state_clone.fetch_all().await
            && !summary.is_all_successful()
        {
            show_toast(
                &toast_overlay,
                &active_toast,
                adw::Toast::new(&refresh_toast_text(&summary)),
            );
        }

        // Wait a single frame to allow SingleSelection to populate, then reliably clear it.
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            search_entry_clone2.grab_focus();
            glib::ControlFlow::Break
        });
    });
}

pub fn format_uninstall_confirmation_body(pkg_name: &str, affected_packages: &[String]) -> String {
    if affected_packages.is_empty() {
        format!("Are you sure you want to uninstall {pkg_name}?")
    } else {
        format!(
            "Are you sure you want to uninstall {pkg_name}?\n\nThe following {} package(s) will also be deleted from your system:",
            affected_packages.len()
        )
    }
}

pub fn format_uninstall_confirmation_body_for_impact(
    pkg_name: &str,
    impact: &Result<Vec<String>, BackendError>,
) -> String {
    match impact {
        Ok(affected) => format_uninstall_confirmation_body(pkg_name, affected),
        Err(err) => format!(
            "Are you sure you want to uninstall {pkg_name}?\n\nWarning: Could not preview dependent packages ({err})."
        ),
    }
}

pub fn build_affected_packages_widget(
    affected: &[String],
    toast_overlay: Option<&adw::ToastOverlay>,
    active_toast: Option<&Rc<RefCell<Option<adw::Toast>>>>,
) -> Option<gtk::Widget> {
    if affected.is_empty() {
        return None;
    }

    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(vec!["boxed-list".to_string()])
        .valign(gtk::Align::Start)
        .build();

    for pkg_name in affected {
        let copy_icon = gtk::Image::builder()
            .icon_name("edit-copy-symbolic")
            .css_classes(vec!["dim-label".to_string()])
            .valign(gtk::Align::Center)
            .build();

        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(pkg_name))
            .activatable(true)
            .tooltip_text("Click to copy package name")
            .build();
        row.set_cursor_from_name(Some("pointer"));
        row.add_suffix(&copy_icon);

        let pkg_clone = pkg_name.clone();
        let copy_icon_clone = copy_icon;
        let overlay_clone = toast_overlay.cloned();
        let active_toast_clone = active_toast.map(Rc::clone);

        row.connect_activated(move |r| {
            r.clipboard().set_text(&pkg_clone);
            copy_icon_clone.set_icon_name(Some("object-select-symbolic"));
            let icon_back = copy_icon_clone.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                icon_back.set_icon_name(Some("edit-copy-symbolic"));
            });
            if let (Some(overlay), Some(active_toast)) = (&overlay_clone, &active_toast_clone) {
                show_toast(overlay, active_toast, adw::Toast::new("Copied to clipboard!"));
            }
        });

        list_box.append(&row);
    }

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .max_content_height(200)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .vexpand(false)
        .valign(gtk::Align::Start)
        .child(&list_box)
        .build();

    Some(scrolled.upcast())
}

pub fn build_copy_output_button(copy_icon: &gtk::Image) -> gtk::Button {
    let copy_btn_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .build();
    let copy_btn_label = gtk::Label::new(Some("Copy Output"));
    copy_btn_box.append(&copy_btn_label);
    copy_btn_box.append(copy_icon);

    let copy_btn = gtk::Button::builder()
        .child(&copy_btn_box)
        .tooltip_text("Copy output to clipboard")
        .build();
    copy_btn.set_cursor_from_name(Some("pointer"));
    copy_btn
}

pub fn open_uninstall_log_dialog(
    parent: &gtk::Window,
    state: AppState,
    pkg: Package,
    refresh_btn: Option<&gtk::Button>,
) {
    let dialog = adw::Dialog::builder()
        .title("Uninstalling")
        .content_width(680)
        .content_height(500)
        .build();

    let dialog_toast_overlay = adw::ToastOverlay::new();
    let dialog_active_toast: Rc<RefCell<Option<adw::Toast>>> = Rc::new(RefCell::new(None));
    let toolbar_view = adw::ToolbarView::new();

    let header_bar = adw::HeaderBar::new();
    let window_title = adw::WindowTitle::builder().title("Uninstalling").build();
    header_bar.set_title_widget(Some(&window_title));
    toolbar_view.add_top_bar(&header_bar);

    let content_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(14)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let status_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(10)
        .valign(gtk::Align::Center)
        .build();

    let pm_label = gtk::Label::builder()
        .label(pkg.manager.to_string())
        .css_classes(vec![
            "pm-label".to_string(),
            match pkg.manager {
                crate::models::PackageManager::Dnf => "pm-dnf".to_string(),
                crate::models::PackageManager::Flatpak => "pm-flatpak".to_string(),
                crate::models::PackageManager::Cargo => "pm-cargo".to_string(),
            },
        ])
        .build();

    let pkg_info_label = gtk::Label::builder()
        .label(format_name_and_version(&pkg.name, &pkg.version))
        .css_classes(vec!["title-4".to_string()])
        .halign(gtk::Align::Start)
        .hexpand(true)
        .build();

    status_box.append(&pm_label);
    status_box.append(&pkg_info_label);
    content_box.append(&status_box);

    let text_view = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(12)
        .right_margin(12)
        .top_margin(12)
        .bottom_margin(12)
        .build();

    let text_buffer = text_view.buffer();

    let scrolled_window = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .min_content_height(280)
        .child(&text_view)
        .css_classes(vec!["log-terminal".to_string()])
        .build();

    content_box.append(&scrolled_window);

    let action_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .halign(gtk::Align::End)
        .build();

    let copy_icon = gtk::Image::builder().icon_name("edit-copy-symbolic").build();
    let copy_btn = build_copy_output_button(&copy_icon);

    let ok_spinner = gtk::Spinner::builder().spinning(true).build();
    let ok_label = gtk::Label::new(Some("Deleting…"));
    let ok_content = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    ok_content.append(&ok_spinner);
    ok_content.append(&ok_label);

    let ok_btn = gtk::Button::builder()
        .child(&ok_content)
        .css_classes(vec!["suggested-action".to_string(), "pill".to_string()])
        .sensitive(false)
        .build();
    ok_btn.set_cursor_from_name(Some("pointer"));

    action_box.append(&copy_btn);
    action_box.append(&ok_btn);
    content_box.append(&action_box);

    toolbar_view.set_content(Some(&content_box));
    dialog_toast_overlay.set_child(Some(&toolbar_view));
    dialog.set_child(Some(&dialog_toast_overlay));

    let dialog_overlay_clone = dialog_toast_overlay;
    let dialog_active_toast_clone = Rc::clone(&dialog_active_toast);
    let copy_icon_clone = copy_icon;
    copy_btn.connect_clicked(glib::clone!(
        #[weak]
        text_buffer,
        move |btn| {
            let (start, end) = text_buffer.bounds();
            let text = text_buffer.text(&start, &end, false);
            btn.clipboard().set_text(text.as_str());
            copy_icon_clone.set_icon_name(Some("object-select-symbolic"));
            let icon_back = copy_icon_clone.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
                icon_back.set_icon_name(Some("edit-copy-symbolic"));
            });
            show_toast(
                &dialog_overlay_clone,
                &dialog_active_toast_clone,
                adw::Toast::new("Copied output to clipboard!"),
            );
        }
    ));

    let refresh_btn_clone = refresh_btn.cloned();

    ok_btn.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<String>();

    glib::spawn_future_local(glib::clone!(
        #[weak]
        text_buffer,
        #[weak]
        text_view,
        async move {
            while let Some(line) = receiver.recv().await {
                let mut end_iter = text_buffer.end_iter();
                text_buffer.insert(&mut end_iter, &format!("{}\n", line));
                let mark = text_buffer.create_mark(None, &text_buffer.end_iter(), false);
                text_view.scroll_to_mark(&mark, 0.0, true, 0.0, 1.0);
            }
        }
    ));

    dialog.present(Some(parent));

    let state_exec = state;
    let dialog_weak = dialog.downgrade();

    glib::spawn_future_local(async move {
        let result = state_exec
            .uninstall_with_logs(&pkg, move |line| {
                sender.send(line).ok();
            })
            .await;

        ok_spinner.set_spinning(false);
        ok_spinner.set_visible(false);
        ok_label.set_text("OK");
        ok_btn.set_sensitive(true);

        let title = if result.is_ok() {
            "Uninstalled"
        } else {
            "Uninstall Failed"
        };
        window_title.set_title(title);
        if let Some(dialog) = dialog_weak.upgrade() {
            dialog.set_title(title);
        }

        if let Err(err) = result {
            let mut end_iter = text_buffer.end_iter();
            text_buffer.insert(&mut end_iter, &format!("\n[Error]: {}\n", err));
        }

        // Refresh only once the uninstall has finished, even if the dialog was closed early.
        // A refresh that is already running may have read the package list too early.
        if !state_exec.queue_refresh()
            && let Some(btn) = &refresh_btn_clone
        {
            btn.emit_clicked();
        }
    });
}

fn build_packages_page(
    state: AppState,
    search_entry: &gtk::SearchEntry,
    toast_overlay: &adw::ToastOverlay,
    active_toast: Rc<RefCell<Option<adw::Toast>>>,
    refresh_btn: &gtk::Button,
) -> gtk::Widget {
    let factory = gtk::SignalListItemFactory::new();

    factory.connect_setup(move |_, list_item| {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.set_cursor_from_name(Some("pointer"));
        card.set_margin_start(3);
        card.set_margin_end(3);
        card.set_margin_top(3);
        card.set_margin_bottom(3);
        card.set_width_request(180);
        card.set_height_request(96);
        card.set_hexpand(true);

        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
        box_.set_margin_start(8);
        box_.set_margin_end(8);
        box_.set_margin_top(8);
        box_.set_margin_bottom(8);

        let icon_img = gtk::Image::builder().pixel_size(24).build();

        let name_label = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .lines(1)
            .css_classes(["title-4"].to_vec())
            .build();

        let header_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header_box.set_halign(gtk::Align::Start);
        header_box.append(&icon_img);
        header_box.append(&name_label);

        let badges_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        badges_box.set_halign(gtk::Align::Start);

        let pm_label = gtk::Label::builder().css_classes(["pm-label"].to_vec()).build();

        let source_label = gtk::Label::builder()
            .css_classes(["source-label"].to_vec())
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .lines(1)
            .max_width_chars(15)
            .build();

        badges_box.append(&pm_label);
        badges_box.append(&source_label);

        let dep_label = gtk::Label::builder()
            .css_classes(["dep-badge"].to_vec())
            .label("Dependency")
            .build();
        badges_box.append(&dep_label);

        let version_label = gtk::Label::builder()
            .halign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .lines(1)
            .css_classes(["dim-label"].to_vec())
            .build();

        box_.append(&header_box);
        box_.append(&badges_box);
        box_.append(&version_label);

        card.append(&box_);

        if let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() {
            list_item.set_child(Some(&card));
        }
    });

    factory.connect_bind(move |_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(card) = list_item.child().and_then(|c| c.downcast::<gtk::Box>().ok()) else {
            return;
        };
        let Some(box_) = card.first_child().and_then(|c| c.downcast::<gtk::Box>().ok()) else {
            return;
        };

        let Some(header_box) = box_.first_child().and_then(|c| c.downcast::<gtk::Box>().ok()) else {
            return;
        };
        let Some(badges_box) = header_box.next_sibling().and_then(|c| c.downcast::<gtk::Box>().ok()) else {
            return;
        };

        let Some(icon_img) = header_box.first_child().and_then(|c| c.downcast::<gtk::Image>().ok()) else {
            return;
        };
        let Some(name_label) = icon_img.next_sibling().and_then(|c| c.downcast::<gtk::Label>().ok()) else {
            return;
        };
        let Some(version_label) = badges_box.next_sibling().and_then(|c| c.downcast::<gtk::Label>().ok()) else {
            return;
        };

        let Some(pm_label) = badges_box.first_child().and_then(|c| c.downcast::<gtk::Label>().ok()) else {
            return;
        };
        let Some(source_label) = pm_label.next_sibling().and_then(|c| c.downcast::<gtk::Label>().ok()) else {
            return;
        };
        let Some(dep_label) = source_label
            .next_sibling()
            .and_then(|c| c.downcast::<gtk::Label>().ok())
        else {
            return;
        };

        let Some(item) = list_item.item() else {
            return;
        };
        let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
            return;
        };
        let pkg = boxed.borrow::<Package>();

        name_label.set_text(&pkg.name);

        let icon_name = pkg.icon.as_deref();
        if let Some(name) = &icon_name {
            icon_img.set_icon_name(Some(name));
            icon_img.set_visible(true);
        } else {
            icon_img.set_visible(false);
        }

        let (pm_text, pm_class) = match pkg.manager {
            crate::models::PackageManager::Dnf => ("DNF", "pm-dnf"),
            crate::models::PackageManager::Flatpak => ("Flatpak", "pm-flatpak"),
            crate::models::PackageManager::Cargo => ("Cargo", "pm-cargo"),
        };
        pm_label.set_text(pm_text);

        card.remove_css_class("pm-dnf");
        card.remove_css_class("pm-flatpak");
        card.remove_css_class("pm-cargo");
        card.add_css_class(pm_class);

        let source_text = pkg.source.as_deref().unwrap_or("Unknown");
        source_label.set_text(source_text);

        let class_name = inject_color_css_if_needed(source_text);
        source_label.set_css_classes(&["source-label", &class_name]);

        if pkg.is_dependency {
            dep_label.set_text("Dependency");
            dep_label.remove_css_class("user-badge");
            dep_label.add_css_class("dep-badge");
        } else {
            dep_label.set_text("User");
            dep_label.remove_css_class("dep-badge");
            dep_label.add_css_class("user-badge");
        }
        dep_label.set_visible(true);

        version_label.set_text(&pkg.version);
    });

    let search_query = Arc::new(Mutex::new(String::new()));
    let filter = gtk::CustomFilter::new({
        let search_query = Arc::clone(&search_query);
        move |item| {
            let query = lock_mutex(&search_query);
            let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
                return false;
            };
            let pkg = boxed.borrow::<Package>();
            package_matches_query(&pkg, &query)
        }
    });

    let filter_model = gtk::FilterListModel::new(Some(state.packages.clone()), Some(filter.clone()));
    let selection_model = gtk::SingleSelection::builder()
        .model(&filter_model)
        .autoselect(false)
        .can_unselect(true)
        .build();

    let search_timeout = Arc::new(Mutex::new(None::<glib::SourceId>));
    search_entry.connect_search_changed({
        let search_query = Arc::clone(&search_query);
        let search_timeout = Arc::clone(&search_timeout);
        move |entry| {
            let text = entry.text().to_string();
            let mut timeout = lock_mutex(&search_timeout);
            if let Some(source_id) = timeout.take() {
                source_id.remove();
            }
            let search_query = Arc::clone(&search_query);
            let filter = filter.clone();
            let search_timeout_inner = Arc::clone(&search_timeout);
            *timeout = Some(glib::timeout_add_local(
                std::time::Duration::from_millis(150),
                move || {
                    lock_mutex(&search_query).clone_from(&text);
                    filter.changed(gtk::FilterChange::Different);
                    *lock_mutex(&search_timeout_inner) = None;
                    glib::ControlFlow::Break
                },
            ));
        }
    });

    let grid_view = gtk::GridView::builder()
        .model(&selection_model)
        .factory(&factory)
        .max_columns(12)
        .min_columns(1)
        .vscroll_policy(gtk::ScrollablePolicy::Natural)
        .enable_rubberband(false)
        .css_classes(["packages-grid"].to_vec())
        .build();

    let key_ctrl = gtk::EventControllerKey::new();
    let grid_weak = grid_view.downgrade();
    let sel_model_for_key = selection_model.clone();
    key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
        let grid_view = match grid_weak.upgrade() {
            Some(view) => view,
            None => return glib::Propagation::Proceed,
        };
        use gtk::gdk::Key;
        if keyval == Key::Down || keyval == Key::Right {
            if let Some(first_child) = grid_view.first_child() {
                first_child.grab_focus();
            } else {
                grid_view.grab_focus();
            }
            sel_model_for_key.set_selected(0);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    search_entry.add_controller(key_ctrl);

    let search_focus_ctrl = gtk::EventControllerFocus::new();
    search_focus_ctrl.connect_enter(glib::clone!(
        #[weak]
        selection_model,
        move |_| {
            selection_model.set_autoselect(false);
            selection_model.set_selected(gtk::INVALID_LIST_POSITION);
        }
    ));
    search_entry.add_controller(search_focus_ctrl);

    let grid_focus_ctrl = gtk::EventControllerFocus::new();
    grid_focus_ctrl.connect_enter(glib::clone!(
        #[weak]
        selection_model,
        move |_| {
            selection_model.set_autoselect(true);
        }
    ));
    grid_view.add_controller(grid_focus_ctrl);

    let scrolled_window = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&grid_view)
        .vexpand(true)
        .build();

    let vadj = scrolled_window.vadjustment();
    vadj.set_step_increment(104.0); // Exact height of one card + margin

    let revealer = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideUp)
        .valign(gtk::Align::End)
        .halign(gtk::Align::Center)
        .build();

    let detail_box = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    detail_box.add_css_class("detail-panel");
    detail_box.set_margin_start(24);
    detail_box.set_margin_end(24);
    detail_box.set_margin_top(12);
    detail_box.set_margin_bottom(36);

    let detail_labels_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let d_name = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .css_classes(["title-4"].to_vec())
        .build();
    let d_badges_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    d_badges_box.set_halign(gtk::Align::Start);
    let d_pm_label = gtk::Label::builder().css_classes(["pm-label"].to_vec()).build();
    let d_source_label = gtk::Label::builder().build();
    let d_source_provider = gtk::CssProvider::new();

    let source_btn = gtk::Button::builder()
        .child(&d_source_label)
        .css_classes(["flat", "copy-btn"].to_vec())
        .halign(gtk::Align::Start)
        .build();
    source_btn.set_cursor_from_name(Some("pointer"));
    source_btn
        .style_context()
        .add_provider(&d_source_provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    source_btn.connect_clicked(glib::clone!(
        #[weak]
        d_source_label,
        #[weak]
        toast_overlay,
        #[strong]
        active_toast,
        move |b| {
            let clipboard = b.clipboard();
            clipboard.set_text(&d_source_label.text());
            show_toast(&toast_overlay, &active_toast, adw::Toast::new("Copied to clipboard!"));
        }
    ));

    let d_dep_label = gtk::Label::builder()
        .css_classes(["dep-badge"].to_vec())
        .label("Dependency")
        .build();
    d_badges_box.append(&d_pm_label);
    d_badges_box.append(&source_btn);
    d_badges_box.append(&d_dep_label);

    let d_version = gtk::Label::builder().halign(gtk::Align::Start).build();

    let d_name_btn = gtk::Button::builder()
        .child(&d_name)
        .css_classes(["flat", "copy-btn"].to_vec())
        .halign(gtk::Align::Start)
        .margin_bottom(4)
        .build();
    d_name_btn.set_cursor_from_name(Some("pointer"));
    d_name_btn.connect_clicked(glib::clone!(
        #[weak]
        d_name,
        #[weak]
        toast_overlay,
        #[strong]
        active_toast,
        move |b| {
            let clipboard = b.clipboard();
            clipboard.set_text(&d_name.text());
            show_toast(&toast_overlay, &active_toast, adw::Toast::new("Copied to clipboard!"));
        }
    ));

    let version_btn = gtk::Button::builder()
        .child(&d_version)
        .css_classes(["flat", "copy-btn"].to_vec())
        .halign(gtk::Align::Start)
        .build();
    version_btn.set_cursor_from_name(Some("pointer"));
    version_btn.connect_clicked(glib::clone!(
        #[weak]
        d_version,
        #[weak]
        toast_overlay,
        #[strong]
        active_toast,
        move |b| {
            let clipboard = b.clipboard();
            clipboard.set_text(&d_version.text());
            show_toast(&toast_overlay, &active_toast, adw::Toast::new("Copied to clipboard!"));
        }
    ));

    detail_labels_box.append(&d_name_btn);
    detail_labels_box.append(&d_badges_box);
    detail_labels_box.append(&version_btn);

    let d_description = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .wrap(true)
        .selectable(true)
        .margin_start(8)
        .build();

    let d_size_date_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    d_size_date_box.set_margin_start(8);
    let d_size = gtk::Label::builder().halign(gtk::Align::Start).build();
    let d_date = gtk::Label::builder().halign(gtk::Align::Start).build();
    d_size_date_box.append(&d_size);
    d_size_date_box.append(&d_date);

    detail_labels_box.append(&d_description);
    detail_labels_box.append(&d_size_date_box);

    let uninstall_btn = gtk::Button::builder()
        .label("Uninstall")
        .css_classes(["destructive-action"].to_vec())
        .valign(gtk::Align::Center)
        .build();
    uninstall_btn.set_cursor_from_name(Some("pointer"));

    let d_icon_img = gtk::Image::builder().pixel_size(48).build();

    detail_box.append(&d_icon_img);
    detail_box.append(&detail_labels_box);
    detail_box.append(&uninstall_btn);
    revealer.set_child(Some(&detail_box));

    selection_model.connect_selected_item_notify(glib::clone!(
        #[weak]
        revealer,
        #[weak]
        detail_box,
        #[weak]
        d_name,
        #[weak]
        d_pm_label,
        #[weak]
        d_source_label,
        #[strong]
        d_source_provider,
        #[weak]
        d_version,
        #[weak]
        d_icon_img,
        #[weak]
        d_description,
        #[weak]
        d_size,
        #[weak]
        d_date,
        #[weak]
        d_size_date_box,
        #[weak]
        d_dep_label,
        move |model| {
            if let Some(item) = model.selected_item() {
                let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
                    revealer.set_reveal_child(false);
                    return;
                };
                let pkg = boxed.borrow::<Package>();

                let icon_name = pkg.icon.as_deref();
                if let Some(name) = &icon_name {
                    d_icon_img.set_icon_name(Some(name));
                    d_icon_img.set_visible(true);
                } else {
                    d_icon_img.set_visible(false);
                }

                d_name.set_text(&pkg.name);

                let (pm_text, pm_class) = match pkg.manager {
                    crate::models::PackageManager::Dnf => ("DNF", "pm-dnf"),
                    crate::models::PackageManager::Flatpak => ("Flatpak", "pm-flatpak"),
                    crate::models::PackageManager::Cargo => ("Cargo", "pm-cargo"),
                };
                d_pm_label.set_text(pm_text);
                detail_box.remove_css_class("pm-dnf");
                detail_box.remove_css_class("pm-flatpak");
                detail_box.remove_css_class("pm-cargo");
                d_pm_label.remove_css_class("pm-dnf");
                d_pm_label.remove_css_class("pm-flatpak");
                d_pm_label.remove_css_class("pm-cargo");
                d_pm_label.add_css_class(pm_class);

                let source_text = pkg.source.as_deref().unwrap_or("Unknown");
                d_source_label.set_text(source_text);
                let (bg, fg) = crate::ui::generate_color(source_text);
                d_source_provider.load_from_data(&format!(
                    "* {{ background-color: {}; color: {}; }} *:hover {{ background-color: mix({}, black, 0.2); }}",
                    bg, fg, bg
                ));

                d_version.set_text(&pkg.version);
                if pkg.is_dependency {
                    d_dep_label.set_text("Dependency");
                    d_dep_label.remove_css_class("user-badge");
                    d_dep_label.add_css_class("dep-badge");
                } else {
                    d_dep_label.set_text("User");
                    d_dep_label.remove_css_class("dep-badge");
                    d_dep_label.add_css_class("user-badge");
                }
                d_dep_label.set_visible(true);

                if let Some(desc) = &pkg.description {
                    d_description.set_text(desc);
                    d_description.set_visible(true);
                } else {
                    d_description.set_visible(false);
                }

                let mut show_size_date = false;
                if let Some(sz) = &pkg.size {
                    d_size.set_text(&format!("Size: {}", sz));
                    d_size.set_visible(true);
                    show_size_date = true;
                } else {
                    d_size.set_visible(false);
                }

                if let Some(dt) = &pkg.install_date {
                    d_date.set_text(&format!("Installed: {}", dt));
                    d_date.set_visible(true);
                    show_size_date = true;
                } else {
                    d_date.set_visible(false);
                }
                d_size_date_box.set_visible(show_size_date);

                revealer.set_reveal_child(true);
            } else {
                revealer.set_reveal_child(false);
            }
        }
    ));

    let state_for_uninstall = state;
    let overlay_for_uninstall = toast_overlay.clone();
    let refresh_btn_for_uninstall = refresh_btn.clone();

    uninstall_btn.connect_clicked(glib::clone!(
        #[weak]
        selection_model,
        #[weak]
        uninstall_btn,
        #[weak]
        revealer,
        #[strong]
        active_toast,
        move |_| {
            if state_for_uninstall.is_operating() {
                return;
            }
            if let Some(item) = selection_model.selected_item() {
                let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
                    return;
                };
                let pkg = boxed.borrow::<Package>().clone();

                let Some(window) = uninstall_btn.root().and_then(|r| r.downcast::<gtk::Window>().ok()) else {
                    return;
                };

                let state_clone = state_for_uninstall.clone();
                let overlay_clone = overlay_for_uninstall.clone();
                let active_toast_clone = Rc::clone(&active_toast);

                uninstall_btn.set_sensitive(false);

                let refresh_btn_for_dialog = refresh_btn_for_uninstall.clone();
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    uninstall_btn,
                    #[weak]
                    window,
                    #[weak]
                    revealer,
                    #[weak]
                    selection_model,
                    async move {
                        let impact_res = state_clone.check_uninstall_impact(&pkg).await;

                        uninstall_btn.set_sensitive(true);

                        let body = format_uninstall_confirmation_body_for_impact(&pkg.name, &impact_res);
                        let mut dialog_builder =
                            adw::AlertDialog::builder().heading("Uninstall Application").body(&body);

                        let affected = impact_res.unwrap_or_default();
                        let extra_widget =
                            build_affected_packages_widget(&affected, Some(&overlay_clone), Some(&active_toast_clone));
                        if let Some(extra) = &extra_widget {
                            dialog_builder = dialog_builder.extra_child(extra);
                        }

                        let dialog = dialog_builder.build();

                        dialog.add_response("cancel", "Cancel");
                        dialog.add_response("uninstall", "Uninstall");
                        dialog.set_response_appearance("uninstall", adw::ResponseAppearance::Destructive);
                        dialog.set_default_response(Some("cancel"));
                        dialog.set_close_response("cancel");

                        let state_for_dialog = state_clone.clone();
                        let pkg_for_dialog = pkg.clone();

                        dialog.choose(
                            Some(&window),
                            None::<&gtk::gio::Cancellable>,
                            glib::clone!(
                                #[weak]
                                window,
                                #[weak]
                                revealer,
                                #[weak]
                                selection_model,
                                move |choice| {
                                    if choice == "uninstall" {
                                        revealer.set_reveal_child(false);
                                        selection_model.unselect_all();
                                        open_uninstall_log_dialog(
                                            &window,
                                            state_for_dialog,
                                            pkg_for_dialog,
                                            Some(&refresh_btn_for_dialog),
                                        );
                                    }
                                }
                            ),
                        );
                    }
                ));
            }
        }
    ));

    let overlay = gtk::Overlay::builder().child(&scrolled_window).build();
    overlay.add_overlay(&revealer);

    // Keep toasts clear of the floating detail island: while the island is
    // revealed, toasts get extra bottom margin (see `.detail-visible` CSS).
    let island_toast_overlay = toast_overlay.clone();
    revealer.connect_reveal_child_notify(move |r| {
        if r.reveals_child() {
            island_toast_overlay.add_css_class("detail-visible");
        } else {
            island_toast_overlay.remove_css_class("detail-visible");
        }
    });

    // Dismiss the island when leaving the page so a stale class can't lift
    // toasts on other tabs; the notify handler above clears the class.
    overlay.connect_unmap(glib::clone!(
        #[weak]
        revealer,
        move |_| revealer.set_reveal_child(false)
    ));

    overlay.upcast()
}

fn build_repositories_page(
    state: AppState,
    toast_overlay: &adw::ToastOverlay,
    active_toast: Rc<RefCell<Option<adw::Toast>>>,
) -> gtk::Widget {
    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(vec!["boxed-list".to_string()])
        .build();

    let overlay_clone = toast_overlay.clone();

    list_box.bind_model(Some(&state.repositories), move |item| {
        let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
            return gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast::<gtk::Widget>();
        };
        let repo = boxed.borrow::<Repository>();

        let expander = adw::ExpanderRow::builder().title("").subtitle(&repo.id).build();
        expander.set_cursor_from_name(Some("pointer"));

        let prefix_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);

        let text_vbox = gtk::Box::new(gtk::Orientation::Vertical, 4);
        text_vbox.set_valign(gtk::Align::Center);

        let title_label = gtk::Label::builder()
            .label(&repo.name)
            .halign(gtk::Align::Start)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();

        let class_name = inject_color_css_if_needed(&repo.name);

        let title_btn = gtk::Button::builder()
            .child(&title_label)
            .css_classes(["flat", "source-label", "repo-page-label", &class_name].to_vec())
            .halign(gtk::Align::Start)
            .margin_top(12)
            .build();
        title_btn.set_cursor_from_name(Some("pointer"));

        let title_clone = repo.name.clone();
        let overlay_btn_clone_title = overlay_clone.clone();
        let active_toast_btn_clone_title = Rc::clone(&active_toast);
        title_btn.connect_clicked(move |btn| {
            btn.clipboard().set_text(&title_clone);
            show_toast(
                &overlay_btn_clone_title,
                &active_toast_btn_clone_title,
                adw::Toast::new("Copied to clipboard!"),
            );
        });

        text_vbox.append(&title_btn);

        let pm_label = gtk::Label::builder()
            .css_classes(["pm-label", "repo-page-label"].to_vec())
            .halign(gtk::Align::Start)
            .build();
        let (pm_text, pm_class) = match repo.manager {
            crate::models::PackageManager::Dnf => ("DNF", "pm-dnf"),
            crate::models::PackageManager::Flatpak => ("Flatpak", "pm-flatpak"),
            crate::models::PackageManager::Cargo => ("Cargo", "pm-cargo"),
        };
        pm_label.set_text(pm_text);
        pm_label.add_css_class(pm_class);

        text_vbox.append(&pm_label);

        prefix_box.append(&text_vbox);
        expander.add_prefix(&prefix_box);

        let switch = gtk::Switch::builder()
            .valign(gtk::Align::Center)
            .active(repo.enabled)
            .sensitive(false)
            .build();
        expander.add_suffix(&switch);

        if let Some(url) = &repo.url {
            let safe_url = glib::markup_escape_text(url);
            let url_row = adw::ActionRow::builder()
                .title("URL")
                .subtitle(safe_url)
                .activatable(true)
                .build();
            url_row.set_cursor_from_name(Some("pointer"));

            let url_clone = url.clone();
            let overlay_btn_clone = overlay_clone.clone();
            let active_toast_btn_clone = Rc::clone(&active_toast);
            url_row.connect_activated(move |row| {
                row.clipboard().set_text(&url_clone);
                show_toast(
                    &overlay_btn_clone,
                    &active_toast_btn_clone,
                    adw::Toast::new("Copied to clipboard!"),
                );
            });

            expander.add_row(&url_row);
        }

        if let Some(path) = &repo.file_path {
            let safe_path = glib::markup_escape_text(path);
            let path_row = adw::ActionRow::builder()
                .title("File Path")
                .subtitle(safe_path)
                .activatable(true)
                .build();
            path_row.set_cursor_from_name(Some("pointer"));

            let path_clone = path.clone();
            let overlay_btn_clone = overlay_clone.clone();
            let active_toast_btn_clone = Rc::clone(&active_toast);
            path_row.connect_activated(move |row| {
                row.clipboard().set_text(&path_clone);
                show_toast(
                    &overlay_btn_clone,
                    &active_toast_btn_clone,
                    adw::Toast::new("Copied to clipboard!"),
                );
            });

            expander.add_row(&path_row);
        }

        if let Some(date) = &repo.added_date {
            let safe_date = glib::markup_escape_text(&date.to_string());
            let date_row = adw::ActionRow::builder()
                .title("Added Date")
                .subtitle(safe_date)
                .build();
            expander.add_row(&date_row);
        }

        expander.upcast::<gtk::Widget>()
    });

    let pref_group = adw::PreferencesGroup::builder()
        .title("Configured Repositories")
        .description("View your configured package sources")
        .build();
    pref_group.add(&list_box);

    let pref_page = adw::PreferencesPage::builder().build();
    pref_page.add(&pref_group);

    pref_page.upcast()
}

pub fn format_name_and_version(name: &str, version: &str) -> String {
    format!("{} v{}", name, version.strip_prefix('v').unwrap_or(version))
}

pub fn package_matches_query(pkg: &Package, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let search_text = format!(
        "{} {} {} {}",
        pkg.name,
        pkg.manager,
        pkg.version,
        pkg.source.as_deref().unwrap_or("")
    );
    FUZZY_MATCHER.with(|matcher| matcher.fuzzy_match(&search_text, q).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PackageManager;

    #[test]
    fn test_generate_color_fedora() {
        let (bg, fg) = generate_color("Fedora");
        assert_eq!(bg, "@accent_bg_color");
        assert_eq!(fg, "@accent_fg_color");

        let (bg2, fg2) = generate_color("fedora");
        assert_eq!(bg2, "@accent_bg_color");
        assert_eq!(fg2, "@accent_fg_color");
    }

    #[test]
    fn test_generate_color_arbitrary() {
        for i in 0..500 {
            let seed = format!("seed-test-{}", i);
            let (bg, fg) = generate_color(&seed);
            assert!(bg.starts_with('#'));
            assert_eq!(bg.len(), 7);
            assert!(fg == "#000000" || fg == "#ffffff");
        }
    }

    #[test]
    fn test_resolve_icon_name_none() {
        assert_eq!(resolve_icon_name(None), None);
    }

    #[test]
    fn test_package_matches_query() {
        let pkg = Package {
            id: "org.mozilla.firefox".to_string(),
            name: "Firefox".to_string(),
            manager: PackageManager::Flatpak,
            version: "134.0".to_string(),
            source: Some("flathub".to_string()),
            icon: Some("org.mozilla.firefox".to_string()),
            description: Some("Web Browser".to_string()),
            size: Some("120 MB".to_string()),
            install_date: None,
            is_dependency: false,
            arch: None,
            branch: None,
            scope: None,
        };

        // Empty query matches all
        assert!(package_matches_query(&pkg, ""));
        assert!(package_matches_query(&pkg, "   "));

        // Match by name
        assert!(package_matches_query(&pkg, "fire"));
        assert!(package_matches_query(&pkg, "Firefox"));

        // Match by manager
        assert!(package_matches_query(&pkg, "flat"));

        // Match by version
        assert!(package_matches_query(&pkg, "134"));

        // Match by source
        assert!(package_matches_query(&pkg, "flathub"));

        // Non-matching query
        assert!(!package_matches_query(&pkg, "nonexistentxyz12345"));
    }

    #[test]
    fn test_gtk_ui_components_if_available() {
        crate::test_util::run_gtk_test(|| {
            let state = AppState::with_backends(vec![]);
            let toast_overlay = adw::ToastOverlay::new();
            let active_toast = Rc::new(RefCell::new(None));
            let search_entry = gtk::SearchEntry::new();

            let _ = inject_color_css_if_needed("flathub");
            let _ = inject_color_css_if_needed("flathub");
            let _ = inject_color_css_if_needed("fedora");

            let _ = resolve_icon_name(Some("system-search"));
            let _ = resolve_icon_name(Some("nonexistent-icon-xyz"));

            let refresh_btn = gtk::Button::new();
            let packages_page = build_packages_page(
                state.clone(),
                &search_entry,
                &toast_overlay,
                Rc::clone(&active_toast),
                &refresh_btn,
            );
            assert!(packages_page.is::<gtk::Widget>());

            let repos_page = build_repositories_page(state, &toast_overlay, active_toast);
            assert!(repos_page.is::<gtk::Widget>());
        });
    }

    #[test]
    fn test_format_uninstall_confirmation_body() {
        let empty_deps = Vec::new();
        let body_empty = format_uninstall_confirmation_body("ripgrep", &empty_deps);
        assert_eq!(body_empty, "Are you sure you want to uninstall ripgrep?");

        let deps = vec!["dep1".to_string(), "dep2".to_string()];
        let body_deps = format_uninstall_confirmation_body("git", &deps);
        assert!(body_deps.contains("git"));
        assert!(body_deps.contains("2 package(s) will also be deleted"));

        let err_body = format_uninstall_confirmation_body_for_impact(
            "systemd",
            &Err(BackendError::CommandFailed {
                program: "dnf".to_string(),
                status: 1,
                stderr: "protected package".to_string(),
            }),
        );
        assert!(err_body.contains("Warning: Could not preview dependent packages"));
        assert!(err_body.contains("protected package"));
    }

    #[test]
    fn test_format_name_and_version() {
        assert_eq!(format_name_and_version("ripgrep", "v14.1.0"), "ripgrep v14.1.0");
        assert_eq!(format_name_and_version("firefox", "134.0"), "firefox v134.0");
    }

    #[test]
    fn test_build_affected_packages_widget_empty() {
        assert!(build_affected_packages_widget(&[], None, None).is_none());
    }

    #[test]
    fn test_build_affected_packages_widget_with_items() {
        crate::test_util::run_gtk_test(|| {
            let toast_overlay = adw::ToastOverlay::new();
            let active_toast = Rc::new(RefCell::new(None));
            let pkgs = vec!["pkg1".to_string(), "pkg2".to_string()];
            let widget = build_affected_packages_widget(&pkgs, Some(&toast_overlay), Some(&active_toast));
            assert!(widget.is_some());
            let widget = widget.unwrap();
            let scrolled = widget
                .downcast_ref::<gtk::ScrolledWindow>()
                .expect("widget should be ScrolledWindow");
            assert_ne!(scrolled.min_content_height(), 140);
            assert!(scrolled.propagates_natural_height());
            assert_eq!(scrolled.max_content_height(), 200);
            assert!(!scrolled.vexpands());

            // Activating a row moves the focus, which needs a window.
            let window = gtk::Window::new();
            window.set_child(Some(scrolled));

            let child = scrolled.child().expect("scrolled has child");
            let list_box_widget = if let Some(viewport) = child.downcast_ref::<gtk::Viewport>() {
                viewport.child().expect("viewport has child")
            } else {
                child
            };
            let list_box = list_box_widget
                .downcast_ref::<gtk::ListBox>()
                .expect("child is ListBox");
            let mut count = 0;
            let mut current = list_box.first_child();
            while let Some(row_widget) = current {
                count += 1;
                let action_row = row_widget
                    .downcast_ref::<adw::ActionRow>()
                    .expect("row should be an ActionRow");
                assert!(action_row.is_activatable());
                assert_eq!(action_row.tooltip_text().as_deref(), Some("Click to copy package name"));
                action_row.emit_activate();
                current = row_widget.next_sibling();
            }
            assert_eq!(count, 2);
        });
    }

    #[test]
    fn test_open_uninstall_log_dialog_components() {
        crate::test_util::run_gtk_test(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _enter = rt.enter();

            // Use an empty backend list so the test never spawns real system commands.
            let state = AppState::with_backends(vec![]);
            let parent = adw::Window::new();
            let refresh_btn = gtk::Button::new();
            let pkg = Package {
                id: "test-pkg".to_string(),
                name: "test-pkg".to_string(),
                manager: PackageManager::Dnf,
                version: "1.0".to_string(),
                source: None,
                icon: None,
                description: None,
                size: None,
                install_date: None,
                is_dependency: false,
                arch: None,
                branch: None,
                scope: None,
            };
            let refreshes = Rc::new(std::cell::Cell::new(0));
            let counter = Rc::clone(&refreshes);
            refresh_btn.connect_clicked(move |_| counter.set(counter.get() + 1));
            open_uninstall_log_dialog(parent.upcast_ref(), state, pkg, Some(&refresh_btn));
            let dialog = adw::prelude::AdwWindowExt::visible_dialog(&parent).expect("dialog is open");
            assert_eq!(dialog.title(), "Uninstalling");

            let context = glib::MainContext::default();
            while refreshes.get() == 0 {
                context.iteration(true);
            }
            assert_eq!(dialog.title(), "Uninstall Failed");
            assert_eq!(refreshes.get(), 1);
        });
    }

    #[test]
    fn test_build_copy_output_button() {
        crate::test_util::run_gtk_test(|| {
            let icon = gtk::Image::builder().icon_name("edit-copy-symbolic").build();
            let button = build_copy_output_button(&icon);
            let child = button.child().expect("button should have a child");
            let box_widget = child.downcast_ref::<gtk::Box>().expect("child should be a Box");
            assert_eq!(box_widget.orientation(), gtk::Orientation::Horizontal);
            assert_eq!(box_widget.spacing(), 6);

            let first_child = box_widget.first_child().expect("box should have children");
            let label = first_child.downcast_ref::<gtk::Label>().expect("first child is Label");
            assert_eq!(label.text().as_str(), "Copy Output");

            let second_child = first_child.next_sibling().expect("box should have second child");
            let img = second_child
                .downcast_ref::<gtk::Image>()
                .expect("second child is Image");
            assert_eq!(img.icon_name().as_deref(), Some("edit-copy-symbolic"));
        });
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
}
