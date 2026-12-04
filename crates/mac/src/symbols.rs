//! SF Symbols drawn to images, so the views can show them without touching AppKit.

use std::cell::Cell;

use block2::{RcBlock, StackBlock};
use islandcast_core::{IconStyle, Rgba};
use objc2::AllocAnyThread;
use objc2::runtime::Bool;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSBitmapImageRep, NSColor, NSColorSpace,
    NSCompositingOperation, NSFontWeight, NSFontWeightBold, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSGradient, NSImage, NSImageSymbolConfiguration,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSUserDefaults, ns_string};

use crate::applications::{cg_image_png, image_png};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolWeight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

/// How a symbol is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SymbolStyle {
    /// In the app's appearance, at the symbol's own size.
    Plain,
    /// As a tile's glyph: in the light appearance, which keeps an `.inverse` symbol filled, and
    /// cut to its ink, so it can be scaled to fit as a resizable SwiftUI symbol is.
    Tile,
}

/// One symbol drawn in one colour.
#[derive(Clone, Debug)]
pub struct SymbolImage {
    pub png: Vec<u8>,
    /// The size to show it at, in points.
    pub width: f64,
    pub height: f64,
}

/// Draws the SF Symbol `name` at `point_size` in a vertical gradient from `top` to `bottom`
/// (red, green, blue and alpha, each 0–1), `scale` pixels per point. `None` when this macOS has
/// no symbol of that name.
pub fn symbol_image(
    name: &str,
    point_size: f64,
    weight: SymbolWeight,
    [top, bottom]: [[f64; 4]; 2],
    scale: f64,
    style: SymbolStyle,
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
    let color = |[red, green, blue, alpha]: [f64; 4]| {
        NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha)
    };
    let ink = NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &color(top),
        &color(bottom),
    )?;
    let tinted = NSImage::imageWithSize_flipped_drawingHandler(
        size,
        false,
        &RcBlock::new(move |rect: NSRect| {
            // The ink everywhere, then only where the symbol covers, scaled by its coverage.
            ink.drawInRect_angle(rect, -90.0);
            symbol.drawInRect_fromRect_operation_fraction(
                rect,
                NSRect::ZERO,
                NSCompositingOperation::DestinationIn,
                1.0,
            );
            Bool::YES
        }),
    );
    let pixels = NSSize::new(size.width * scale, size.height * scale);
    if style == SymbolStyle::Tile {
        return tile_glyph(&tinted, pixels, scale);
    }
    Some(SymbolImage {
        png: image_png(&tinted, pixels)?,
        width: size.width,
        height: size.height,
    })
}

fn tile_glyph(image: &NSImage, pixels: NSSize, scale: f64) -> Option<SymbolImage> {
    // SAFETY: reading an AppKit constant.
    let light = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua })?;
    let drawn = Cell::new(None);
    light.performAsCurrentDrawingAppearance(&StackBlock::new(|| {
        let mut rect = NSRect::new(NSPoint::ZERO, pixels);
        // SAFETY: AppKit can read or adjust the live proposed rectangle. No hints are passed.
        drawn.set(unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) });
    }));
    let drawn = drawn.into_inner()?;
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &drawn);
    let (wide, high) = (bitmap.pixelsWide(), bitmap.pixelsHigh());
    let mut ink: Option<(isize, isize, isize, isize)> = None;
    for y in 0..high {
        for x in 0..wide {
            let covered = bitmap
                .colorAtX_y(x, y)
                .is_some_and(|color| color.alphaComponent() > 0.0);
            if covered {
                ink = Some(ink.map_or((x, y, x, y), |(left, top, right, bottom)| {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }));
            }
        }
    }
    let (left, top, right, bottom) = ink?;
    let (width, height) = ((right - left + 1) as f64, (bottom - top + 1) as f64);
    let rect = CGRect::new(
        CGPoint::new(left as f64, top as f64),
        CGSize::new(width, height),
    );
    let cut = CGImage::with_image_in_rect(Some(&drawn), rect)?;
    Some(SymbolImage {
        png: cg_image_png(&cut)?,
        width: width / scale,
        height: height / scale,
    })
}

/// The icon style System Settings › Appearance sets for every app icon.
pub fn icon_style() -> IconStyle {
    let defaults = NSUserDefaults::standardUserDefaults();
    let read = |key: &NSString| defaults.stringForKey(key).map(|value| value.to_string());
    let theme = read(ns_string!("AppleIconAppearanceTheme"));
    let tint = read(ns_string!("AppleIconAppearanceTintColor"));
    let custom = read(ns_string!("AppleIconAppearanceCustomTintColor"));
    IconStyle::from_defaults(
        theme.as_deref(),
        tint.as_deref(),
        custom.as_deref(),
        accent_color(),
    )
}

fn accent_color() -> Rgba {
    let accent = NSColor::controlAccentColor();
    let Some(srgb) = accent.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else {
        return [0, 122, 255, 255];
    };
    let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        channel(srgb.redComponent()),
        channel(srgb.greenComponent()),
        channel(srgb.blueComponent()),
        channel(srgb.alphaComponent()),
    ]
}
