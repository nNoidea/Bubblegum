use crate::app_state::AppState;
use crate::models::Repository;
use crate::ui::styling::inject_color_css_if_needed;
use crate::ui::{pm_display_info, show_toast};
use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn build_repositories_page(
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
        let (pm_text, pm_class) = pm_display_info(&repo.manager);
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
