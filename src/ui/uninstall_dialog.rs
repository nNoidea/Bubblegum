use crate::app_state::AppState;
use crate::backends::BackendError;
use crate::models::Package;
use crate::ui::{format_name_and_version, pm_display_info, show_toast};
use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

const LOG_END_MARK: &str = "log-end";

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

fn append_log_line(text_buffer: &gtk::TextBuffer, text_view: &gtk::TextView, end_mark: &gtk::TextMark, line: &str) {
    let mut end_iter = text_buffer.end_iter();
    text_buffer.insert(&mut end_iter, &format!("{line}\n"));
    text_buffer.move_mark(end_mark, &text_buffer.end_iter());
    text_view.scroll_to_mark(end_mark, 0.0, true, 0.0, 1.0);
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

    let (pm_text, pm_class) = pm_display_info(&pkg.manager);
    let pm_label = gtk::Label::builder()
        .label(pm_text)
        .css_classes(vec!["pm-label".to_string(), pm_class.to_string()])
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
    let end_mark = text_buffer.create_mark(Some(LOG_END_MARK), &text_buffer.end_iter(), false);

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
        #[weak]
        end_mark,
        async move {
            while let Some(line) = receiver.recv().await {
                append_log_line(&text_buffer, &text_view, &end_mark, &line);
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
            text_buffer.insert(&mut end_iter, &format!("\n[Error]: {err}\n"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PackageManager;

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
    fn test_append_log_line_reuses_single_mark() {
        crate::test_util::run_gtk_test(|| {
            let text_view = gtk::TextView::new();
            let text_buffer = text_view.buffer();
            let end_mark = text_buffer.create_mark(Some(LOG_END_MARK), &text_buffer.end_iter(), false);
            let initial_marks = text_buffer.end_iter().marks().len();

            for i in 0..20 {
                append_log_line(&text_buffer, &text_view, &end_mark, &format!("line {i}"));
            }

            assert_eq!(text_buffer.end_iter().marks().len(), initial_marks);
            let (start, end) = text_buffer.bounds();
            let text = text_buffer.text(&start, &end, false);
            assert!(text.contains("line 0\n"));
            assert!(text.contains("line 19\n"));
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
}
