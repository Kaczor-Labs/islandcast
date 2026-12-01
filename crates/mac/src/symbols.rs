//! SF Symbols drawn to images, so the views can show them without touching AppKit.

use objc2_app_kit::{
    NSColor, NSFontWeight, NSFontWeightBold, NSFontWeightMedium, NSFontWeightRegular,
    NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration,
};
use objc2_foundation::{NSArray, NSSize, NSString};

use crate::applications::image_png;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolWeight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

/// One symbol drawn in one colour.
#[derive(Clone, Debug)]
pub struct SymbolImage {
    pub png: Vec<u8>,
    /// The size to show it at, in points.
    pub width: f64,
    pub height: f64,
}

/// Draws the SF Symbol `name` at `point_size` in `rgba` (each 0–1), `scale` pixels per point.
/// `None` when this macOS has no symbol of that name.
pub fn symbol_image(
    name: &str,
    point_size: f64,
    weight: SymbolWeight,
    rgba: [f64; 4],
    scale: f64,
) -> Option<SymbolImage> {
    let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    )?;
    // SAFETY: reading AppKit constants.
    let weight: NSFontWeight = unsafe {
        match weight {
            SymbolWeight::Regular => NSFontWeightRegular,
            SymbolWeight::Medium => NSFontWeightMedium,
            SymbolWeight::Semibold => NSFontWeightSemibold,
            SymbolWeight::Bold => NSFontWeightBold,
        }
    };
    let [red, green, blue, alpha] = rgba;
    let color = NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha);
    let configuration =
        NSImageSymbolConfiguration::configurationWithPointSize_weight(point_size, weight)
            .configurationByApplyingConfiguration(
                &NSImageSymbolConfiguration::configurationWithPaletteColors(
                    &NSArray::from_retained_slice(&[color]),
                ),
            );
    let symbol = symbol.imageWithSymbolConfiguration(&configuration)?;
    let size = symbol.size();
    let png = image_png(
        &symbol,
        NSSize::new(size.width * scale, size.height * scale),
    )?;
    Some(SymbolImage {
        png,
        width: size.width,
        height: size.height,
    })
}
