use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSFontWeightMedium,
    NSGraphicsContext, NSImage, NSImageSymbolConfiguration, NSImageSymbolScale,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use tauri::http::{Response, StatusCode};

const POINT_SIZE: f64 = 15.0;
const CANVAS: f64 = 28.0;
const PIXELS_PER_POINT: f64 = 3.0;

pub fn respond(name: &str) -> Response<Vec<u8>> {
    let response = Response::builder().header("Access-Control-Allow-Origin", "*");
    match render(name) {
        Some(png) => response
            .status(StatusCode::OK)
            .header("Content-Type", "image/png")
            .header("Cache-Control", "max-age=86400")
            .body(png),
        None => response.status(StatusCode::NOT_FOUND).body(Vec::new()),
    }
    .unwrap()
}

fn render(name: &str) -> Option<Vec<u8>> {
    // SAFETY: AppKit sets this constant when it loads and never changes it.
    let weight = unsafe { NSFontWeightMedium };
    let config = NSImageSymbolConfiguration::configurationWithPointSize_weight_scale(
        POINT_SIZE,
        weight,
        NSImageSymbolScale::Medium,
    );
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    )?
    .imageWithSymbolConfiguration(&config)?;
    let bitmap = blank_bitmap()?;
    let size = image.size();
    let origin = NSPoint::new((CANVAS - size.width) / 2.0, (CANVAS - size.height) / 2.0);

    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    image.drawInRect(NSRect::new(origin, size));
    NSGraphicsContext::restoreGraphicsState_class();

    let properties = NSDictionary::<NSString, AnyObject>::new();
    // SAFETY: `properties` is an empty dictionary, which PNG output accepts.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }?;
    Some(png.to_vec())
}

fn blank_bitmap() -> Option<Retained<NSBitmapImageRep>> {
    let pixels = (CANVAS * PIXELS_PER_POINT) as isize;
    // SAFETY: null planes make AppKit allocate the pixels itself, and the sizes describe 8-bit RGBA.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pixels,
            pixels,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    bitmap.setSize(NSSize::new(CANVAS, CANVAS));
    Some(bitmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_exists_and_fits() {
        let source = include_str!("../../src/icons.ts");
        let names: Vec<_> = source
            .split("symbol(\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert!(names.len() > 20);
        for name in names {
            let png = render(name).unwrap_or_else(|| panic!("{name} is missing"));
            let image = image::load_from_memory(&png).unwrap().to_rgba8();
            let edge = image.width() - 1;
            assert!(image.pixels().any(|p| p[3] > 0), "{name} is blank");
            assert!(
                image
                    .enumerate_pixels()
                    .all(|(x, y, p)| p[3] == 0 || (x > 0 && y > 0 && x < edge && y < edge)),
                "{name} is clipped"
            );
        }
    }

    #[test]
    fn unknown_names_are_not_found() {
        assert_eq!(respond("no.such.symbol").status(), StatusCode::NOT_FOUND);
    }
}
