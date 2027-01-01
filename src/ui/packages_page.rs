use crate::app_state::AppState;
use crate::models::Package;
use crate::ui::styling::inject_color_css_if_needed;
use crate::ui::uninstall_dialog::{
    build_affected_packages_widget, format_uninstall_confirmation_body_for_impact, open_uninstall_log_dialog,
};
use crate::ui::{pm_display_info, show_toast};
use adw::prelude::*;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

thread_local! {
    static FUZZY_MATCHER: SkimMatcherV2 = SkimMatcherV2::default();
}

struct CardWidgets {
    card: gtk::Box,
    icon_img: gtk::Image,
    name_label: gtk::Label,
    pm_label: gtk::Label,
    source_label: gtk::Label,
    dep_label: gtk::Label,
    version_label: gtk::Label,
}

fn build_package_card_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let cards: Rc<RefCell<HashMap<usize, CardWidgets>>> = Rc::new(RefCell::new(HashMap::new()));

    let cards_setup = Rc::clone(&cards);
    factory.connect_setup(move |_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };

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
        list_item.set_child(Some(&card));

        cards_setup.borrow_mut().insert(
            list_item.as_ptr() as usize,
            CardWidgets {
                card,
                icon_img,
                name_label,
                pm_label,
                source_label,
                dep_label,
                version_label,
            },
        );
    });

    let cards_bind = Rc::clone(&cards);
    factory.connect_bind(move |_, list_item| {
        let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(item) = list_item.item() else {
            return;
        };
        let Some(boxed) = item.downcast_ref::<glib::BoxedAnyObject>() else {
            return;
        };
        let cards_map = cards_bind.borrow();
        let Some(widgets) = cards_map.get(&(list_item.as_ptr() as usize)) else {
            return;
        };
        let pkg = boxed.borrow::<Package>();

        widgets.name_label.set_text(&pkg.name);

        if let Some(name) = pkg.icon.as_deref() {
            widgets.icon_img.set_icon_name(Some(name));
            widgets.icon_img.set_visible(true);
        } else {
            widgets.icon_img.set_visible(false);
        }

        let (pm_text, pm_class) = pm_display_info(&pkg.manager);
        widgets.pm_label.set_text(pm_text);

        widgets.card.remove_css_class("pm-dnf");
        widgets.card.remove_css_class("pm-flatpak");
        widgets.card.remove_css_class("pm-cargo");
        widgets.card.add_css_class(pm_class);

        let source_text = pkg.source.as_deref().unwrap_or("Unknown");
        widgets.source_label.set_text(source_text);

        let class_name = inject_color_css_if_needed(source_text);
        widgets.source_label.set_css_classes(&["source-label", &class_name]);

        if pkg.is_dependency {
            widgets.dep_label.set_text("Dependency");
            widgets.dep_label.remove_css_class("user-badge");
            widgets.dep_label.add_css_class("dep-badge");
        } else {
            widgets.dep_label.set_text("User");
            widgets.dep_label.remove_css_class("dep-badge");
            widgets.dep_label.add_css_class("user-badge");
        }
        widgets.dep_label.set_visible(true);

        widgets.version_label.set_text(&pkg.version);
    });

    factory.connect_teardown(move |_, list_item| {
        if let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() {
            cards.borrow_mut().remove(&(list_item.as_ptr() as usize));
        }
    });

    factory
}

pub(crate) fn build_packages_page(
    state: AppState,
    search_entry: &gtk::SearchEntry,
    toast_overlay: &adw::ToastOverlay,
    active_toast: Rc<RefCell<Option<adw::Toast>>>,
    refresh_btn: &gtk::Button,
) -> gtk::Widget {
    let factory = build_package_card_factory();

    let search_query = Rc::new(RefCell::new(String::new()));
    let filter = gtk::CustomFilter::new({
        let search_query = Rc::clone(&search_query);
        move |item| {
            let query = search_query.borrow();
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

    let search_timeout: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    search_entry.connect_search_changed({
        let search_query = Rc::clone(&search_query);
        let search_timeout = Rc::clone(&search_timeout);
        move |entry| {
            let text = entry.text().to_string();
            if let Some(source_id) = search_timeout.borrow_mut().take() {
                source_id.remove();
            }
            let search_query = Rc::clone(&search_query);
            let filter = filter.clone();
            let search_timeout_inner = Rc::clone(&search_timeout);
            *search_timeout.borrow_mut() = Some(glib::timeout_add_local(
                std::time::Duration::from_millis(150),
                move || {
                    search_query.borrow_mut().clone_from(&text);
                    filter.changed(gtk::FilterChange::Different);
                    *search_timeout_inner.borrow_mut() = None;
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

    let revealer = build_detail_island(state, &selection_model, toast_overlay, active_toast, refresh_btn);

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

fn build_detail_island(
    state: AppState,
    selection_model: &gtk::SingleSelection,
    toast_overlay: &adw::ToastOverlay,
    active_toast: Rc<RefCell<Option<adw::Toast>>>,
    refresh_btn: &gtk::Button,
) -> gtk::Revealer {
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

    let source_btn = gtk::Button::builder()
        .child(&d_source_label)
        .css_classes(["flat", "copy-btn", "source-label"].to_vec())
        .halign(gtk::Align::Start)
        .build();
    source_btn.set_cursor_from_name(Some("pointer"));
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
        #[weak]
        source_btn,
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

                if let Some(name) = pkg.icon.as_deref() {
                    d_icon_img.set_icon_name(Some(name));
                    d_icon_img.set_visible(true);
                } else {
                    d_icon_img.set_visible(false);
                }

                d_name.set_text(&pkg.name);

                let (pm_text, pm_class) = pm_display_info(&pkg.manager);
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
                let class_name = inject_color_css_if_needed(source_text);
                source_btn.set_css_classes(&["flat", "copy-btn", "source-label", &class_name]);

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
                    d_size.set_text(&format!("Size: {sz}"));
                    d_size.set_visible(true);
                    show_size_date = true;
                } else {
                    d_size.set_visible(false);
                }

                if let Some(dt) = &pkg.install_date {
                    d_date.set_text(&format!("Installed: {dt}"));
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

    revealer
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
    fn test_packages_page_renders_and_binds_package_cards() {
        crate::test_util::run_gtk_test(|| {
            let state = AppState::with_backends(vec![]);
            let pkg = Package {
                id: "org.mozilla.firefox/x86_64/stable".to_string(),
                name: "Firefox".to_string(),
                manager: PackageManager::Flatpak,
                version: "134.0".to_string(),
                source: Some("flathub".to_string()),
                icon: Some("org.mozilla.firefox".to_string()),
                description: Some("Web Browser".to_string()),
                size: Some("120 MB".to_string()),
                install_date: Some("Jan 1, 2026".to_string()),
                is_dependency: false,
                arch: Some("x86_64".to_string()),
                branch: Some("stable".to_string()),
                scope: Some("system".to_string()),
            };
            state.packages.append(&glib::BoxedAnyObject::new(pkg));

            let toast_overlay = adw::ToastOverlay::new();
            let active_toast = Rc::new(RefCell::new(None));
            let search_entry = gtk::SearchEntry::new();
            let refresh_btn = gtk::Button::new();
            let page = build_packages_page(state, &search_entry, &toast_overlay, active_toast, &refresh_btn);

            let window = gtk::Window::builder().default_width(800).default_height(600).build();
            window.set_child(Some(&page));
            window.present();

            let ctx = glib::MainContext::default();
            for _ in 0..10 {
                if !ctx.iteration(false) {
                    break;
                }
            }
            window.close();
        });
    }
}
