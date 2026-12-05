use std::cell::RefCell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;

pub const OBSIDIAN_CSS: &str = include_str!("../../../design/gtk/obsidian-gtk.css");

/// Separate 3-line reset loaded at priority 801 so user GTK4 CSS (`gtk-4.0/gtk.css`) in Glassy mode
/// never blurs the outer 798x507 envelope. Parse errors are ignored for GTK 4.14 compatibility.
pub const BACKDROP_RESET_CSS: &str =
    "window.ic-envelope, window.ic-settings {\n  backdrop-filter: none;\n}\n";

pub const PROVIDER_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finish {
    #[default]
    Graphite,
    Liquid,
    Noir,
}

impl Finish {
    pub const ALL: [Self; 3] = [Self::Graphite, Self::Liquid, Self::Noir];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Graphite => "graphite",
            Self::Liquid => "liquid",
            Self::Noir => "noir",
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Graphite => "obsidian-graphite",
            Self::Liquid => "obsidian-liquid",
            Self::Noir => "obsidian-noir",
        }
    }
}

pub fn apply_finish_class(widget: &impl IsA<gtk4::Widget>, finish: Finish) {
    for candidate in Finish::ALL {
        widget.remove_css_class(candidate.css_class());
    }
    widget.add_css_class(finish.css_class());
}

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

pub fn build_backdrop_reset_provider() -> gtk4::CssProvider {
    let provider = gtk4::CssProvider::new();
    // Ignore parse errors on GTK 4.14 which does not recognize backdrop-filter.
    provider.connect_parsing_error(|_, _, _| {});
    provider.load_from_string(BACKDROP_RESET_CSS);
    provider
}

pub fn install_styles(display: &gdk::Display) -> Result<(), Vec<String>> {
    let (obsidian, errors) = build_obsidian_provider();
    let reset = build_backdrop_reset_provider();
    gtk4::style_context_add_provider_for_display(display, &obsidian, PROVIDER_PRIORITY);
    gtk4::style_context_add_provider_for_display(display, &reset, PROVIDER_PRIORITY);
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
    fn obsidian_gtk_css_loads_without_parsing_errors() {
        if gtk4::init().is_err() {
            // Skip only if no Wayland/X11 display is reachable in an isolated headless environment
            // where gtk::CssProvider cannot initialize. On CI (weston) and live sessions this runs.
            let provider = gtk4::CssProvider::new();
            let errors: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            let errors_cb = errors.clone();
            provider.connect_parsing_error(move |_, section, error| {
                errors_cb.borrow_mut().push(format!(
                    "{}: {}",
                    section.start_location().lines() + 1,
                    error
                ));
            });
            provider.load_from_string(OBSIDIAN_CSS);
            assert!(
                errors.borrow().is_empty(),
                "CSS parse errors: {:?}",
                errors.borrow()
            );
            return;
        }
        let (_provider, errors) = build_obsidian_provider();
        assert!(
            errors.is_empty(),
            "obsidian-gtk.css parse errors: {errors:?}"
        );
        assert_eq!(PROVIDER_PRIORITY, 801);
        let _reset = build_backdrop_reset_provider();
    }
}
