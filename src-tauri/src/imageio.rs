use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFMutableData, CFNumber, CFString, CFType,
};
use objc2_core_graphics::CGImage;
use objc2_image_io::{
    kCGImageDestinationLossyCompressionQuality, kCGImagePropertyHasAlpha,
    kCGImagePropertyOrientation, kCGImagePropertyPixelHeight, kCGImagePropertyPixelWidth,
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    kCGImageSourceThumbnailMaxPixelSize, CGImageDestination, CGImageSource,
};

pub fn thumbnail(bytes: &[u8], width: u32, height: u32, quality: u8) -> Option<Vec<u8>> {
    objc2::rc::autoreleasepool(|_| render(bytes, width, height, quality))
}

fn render(bytes: &[u8], width: u32, height: u32, quality: u8) -> Option<Vec<u8>> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: `data` is a live CFData and no options are passed.
    let source = unsafe { CGImageSource::with_data(&data, None) }?;
    let (longest, see_through) = shape(&source, width, height)?;
    let longest = CFNumber::new_i64(longest);
    let yes = CFBoolean::new(true);
    let options = CFDictionary::<CFString, CFType>::from_slices(
        // SAFETY: ImageIO sets its key constants when the framework loads and never changes them.
        unsafe {
            &[
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        },
        &[yes, yes, &longest],
    );
    // SAFETY: `options` maps CFString keys to the CFBoolean and CFNumber values these keys take.
    let image = unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }?;
    encode(&image, see_through, quality)
}

fn shape(source: &CGImageSource, width: u32, height: u32) -> Option<(i64, bool)> {
    // SAFETY: no options are passed, and a source without an image gives None.
    let properties = unsafe { source.properties_at_index(0, None) }?;
    // SAFETY: ImageIO keys its property dictionaries by CFString, and each value is downcast before use.
    let properties = unsafe { properties.cast_unchecked::<CFString, CFType>() };
    let number = |key: &CFString| properties.get(key)?.downcast_ref::<CFNumber>()?.as_i64();
    // SAFETY: ImageIO sets its key constants when the framework loads and never changes them.
    let alpha = unsafe { kCGImagePropertyHasAlpha };
    let see_through = properties
        .get(alpha)
        .and_then(|value| Some(value.downcast_ref::<CFBoolean>()?.as_bool()))
        .unwrap_or(false);
    // SAFETY: ImageIO sets its key constants when the framework loads and never changes them.
    let (w, h) = unsafe {
        (
            number(kCGImagePropertyPixelWidth)?,
            number(kCGImagePropertyPixelHeight)?,
        )
    };
    // SAFETY: ImageIO sets its key constants when the framework loads and never changes them.
    let orientation = unsafe { number(kCGImagePropertyOrientation) };
    let turned = matches!(orientation, Some(5..=8));
    let longest = fit(if turned { (h, w) } else { (w, h) }, width, height)?;
    Some((longest, see_through))
}

fn fit((w, h): (i64, i64), width: u32, height: u32) -> Option<i64> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let scale = (f64::from(width) / w as f64)
        .min(f64::from(height) / h as f64)
        .min(1.0);
    Some(((w.max(h) as f64 * scale).round() as i64).max(1))
}

fn encode(image: &CGImage, see_through: bool, quality: u8) -> Option<Vec<u8>> {
    let kind = if see_through {
        "public.png"
    } else {
        "public.jpeg"
    };
    let data = CFMutableData::new(None, 0)?;
    let kind = CFString::from_static_str(kind);
    // SAFETY: `data` is a live CFMutableData and `kind` names a type ImageIO can write.
    let target = unsafe { CGImageDestination::with_data(&data, &kind, 1, None) }?;
    let quality = CFNumber::new_f64(f64::from(quality) / 100.0);
    // SAFETY: ImageIO sets its key constants when the framework loads and never changes them.
    let key = unsafe { kCGImageDestinationLossyCompressionQuality };
    let properties = CFDictionary::<CFString, CFType>::from_slices(&[key], &[&quality]);
    // SAFETY: `image` and `properties` live through the call, and the quality key takes a CFNumber.
    unsafe { target.add_image(image, Some(properties.as_opaque())) };
    // SAFETY: the destination has received the one image it was created for.
    unsafe { target.finalize() }.then(|| data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heic(width: u32, height: u32) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("looky-heic-{}-{width}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, heic) = (dir.join("in.png"), dir.join("out.heic"));
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]))
            .save(&png)
            .unwrap();
        let converted = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&png)
            .arg("--out")
            .arg(&heic)
            .output()
            .unwrap();
        assert!(converted.status.success());
        let bytes = std::fs::read(&heic).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        bytes
    }

    #[test]
    fn a_heic_photo_becomes_a_jpeg_that_fits_the_box() {
        let size = |bytes: Vec<u8>| {
            let thumb = thumbnail(&bytes, 960, 480, 82).unwrap();
            let decoded = image::load_from_memory(&thumb).unwrap();
            (
                image::guess_format(&thumb).unwrap(),
                decoded.width(),
                decoded.height(),
            )
        };

        assert_eq!(size(heic(2000, 1500)), (image::ImageFormat::Jpeg, 640, 480));
        assert_eq!(size(heic(1500, 2000)), (image::ImageFormat::Jpeg, 360, 480));
        assert!(thumbnail(b"not a picture", 960, 480, 82).is_none());
    }

    #[test]
    fn the_longest_side_keeps_the_picture_inside_the_box() {
        assert_eq!(fit((4032, 3024), 960, 480), Some(640));
        assert_eq!(fit((3024, 4032), 960, 480), Some(480));
        assert_eq!(fit((6000, 1000), 960, 480), Some(960));
        assert_eq!(fit((200, 100), 960, 480), Some(200));
        assert_eq!(fit((0, 100), 960, 480), None);
    }
}
