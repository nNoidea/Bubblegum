use gtk4 as gtk;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

thread_local! {
    static INJECTED_COLORS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static GLOBAL_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
    static GLOBAL_CSS: RefCell<String> = const { RefCell::new(String::new()) };
    static PROVIDER_ATTACHED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn generate_color(seed: &str) -> (String, String) {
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

pub(crate) fn inject_color_css_if_needed(source_text: &str) -> String {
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
                    ".{class_name} {{ background-color: {bg}; color: {fg}; }}\n\
                     button.{class_name}:hover {{ background-color: mix({bg}, black, 0.2); }}\n"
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let seed = format!("seed-test-{i}");
            let (bg, fg) = generate_color(&seed);
            assert!(bg.starts_with('#'));
            assert_eq!(bg.len(), 7);
            assert!(fg == "#000000" || fg == "#ffffff");
        }
    }
}
