//! SF Symbols drawn to images, so the views can show them without touching AppKit.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_app_kit::{
    NSColor, NSCompositingOperation, NSFontWeight, NSFontWeightBold, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSImage, NSImageSymbolConfiguration,
    NSRectFillUsingOperation,
};
use objc2_foundation::{NSRect, NSSize, NSString};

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
    // Monochrome, as SwiftUI draws a symbol by default: a part cut out of a filled shape, such as
    // the "i" of `info.circle.fill`, stays clear. A palette of one colour would fill it in.
    let configuration =
        NSImageSymbolConfiguration::configurationWithPointSize_weight(point_size, weight)
            .configurationByApplyingConfiguration(
                &NSImageSymbolConfiguration::configurationPreferringMonochrome(),
            );
    let symbol = symbol.imageWithSymbolConfiguration(&configuration)?;
    let size = symbol.size();
    let [red, green, blue, alpha] = rgba;
    let ink = NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.0);
    let tinted = NSImage::imageWithSize_flipped_drawingHandler(
        size,
        false,
        &RcBlock::new(move |rect: NSRect| {
            // The symbol's own coverage scaled by the colour's alpha, then every covered pixel
            // takes the colour.
            symbol.drawInRect_fromRect_operation_fraction(
                rect,
                NSRect::ZERO,
                NSCompositingOperation::SourceOver,
                alpha,
            );
            ink.set();
            NSRectFillUsingOperation(rect, NSCompositingOperation::SourceAtop);
            Bool::YES
        }),
    );
    let png = image_png(
        &tinted,
        NSSize::new(size.width * scale, size.height * scale),
    )?;
    Some(SymbolImage {
        png,
        width: size.width,
        height: size.height,
    })
}
