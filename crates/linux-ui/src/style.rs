#[cfg(all(target_os = "linux", feature = "gtk"))]
use std::cell::RefCell;
#[cfg(all(target_os = "linux", feature = "gtk"))]
use std::rc::Rc;

#[cfg(all(target_os = "linux", feature = "gtk"))]
use gtk4::gdk;
#[cfg(all(target_os = "linux", feature = "gtk"))]
use gtk4::prelude::*;

pub const OBSIDIAN_CSS: &str = include_str!("../../../design/gtk/obsidian-gtk.css");

/// Loaded at priority 801 as its own provider: resets `backdrop-filter` on the outer envelope so user
/// GTK4 CSS never blurs it, and blurs only tinted glass so GTK 4.24+ sends a non-empty
/// `ext_background_effect_manager_v1` region. GTK 4.14 rejects the property; parse errors are ignored.
pub const BACKDROP_CSS: &str = "window.ic-envelope, window.ic-settings {
  backdrop-filter: none;
}
window.ic-envelope .bar-tint, window.ic-envelope .pane-tint {
  backdrop-filter: blur(20px);
}
";

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub const PROVIDER_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;

pub use crate::settings_store::Finish;

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn apply_finish_class(widget: &impl IsA<gtk4::Widget>, finish: Finish) {
    for candidate in Finish::ALL {
        widget.remove_css_class(candidate.css_class());
    }
    widget.add_css_class(finish.css_class());
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn build_obsidian_provider() -> (gtk4::CssProvider, Vec<String>) {
    let provider = gtk4::CssProvider::new();
    let errors: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let errors_cb = errors.clone();
    provider.connect_parsing_error(move |_provider, section, error| {
        errors_cb.borrow_mut().push(format!(
            "{}:{}: {}",
            section.start_location().lines() + 1,
            section.start_location().line_chars() + 1,
            error
        ));
    });
    provider.load_from_string(OBSIDIAN_CSS);
    let collected = errors.borrow().clone();
    (provider, collected)
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn build_backdrop_provider() -> gtk4::CssProvider {
    let provider = gtk4::CssProvider::new();
    // Ignore parse errors on GTK 4.14 which does not recognize backdrop-filter.
    provider.connect_parsing_error(|_, _, _| {});
    provider.load_from_string(BACKDROP_CSS);
    provider
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub fn install_styles(display: &gdk::Display) -> Result<(), Vec<String>> {
    let (obsidian, errors) = build_obsidian_provider();
    let backdrop = build_backdrop_provider();
    gtk4::style_context_add_provider_for_display(display, &obsidian, PROVIDER_PRIORITY);
    gtk4::style_context_add_provider_for_display(display, &backdrop, PROVIDER_PRIORITY);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_css_blurs_only_tinted_glass() {
        assert!(
            BACKDROP_CSS
                .contains("window.ic-envelope, window.ic-settings {\n  backdrop-filter: none;\n}")
        );
        assert!(BACKDROP_CSS.contains(
            "window.ic-envelope .bar-tint, window.ic-envelope .pane-tint {\n  backdrop-filter: blur(20px);\n}"
        ));
        assert!(!BACKDROP_CSS.contains(".bar-solid") && !BACKDROP_CSS.contains(".pane-solid"));
        assert!(!OBSIDIAN_CSS.contains("backdrop-filter"));
    }

    #[cfg(all(target_os = "linux", feature = "gtk"))]
    #[gtk4::test]
    fn obsidian_gtk_css_loads_without_parsing_errors() {
        let (_provider, errors) = build_obsidian_provider();
        assert!(
            errors.is_empty(),
            "obsidian-gtk.css parse errors: {errors:?}"
        );
        assert_eq!(PROVIDER_PRIORITY, 801);
        let _backdrop = build_backdrop_provider();
    }
}
