//! macOS file-type icons (SPEC-0014-R88, §4.18): `NSWorkspace
//! iconForContentType:` for the `UTType` of the extension, drawn at 64 × 64 px
//! into an `NSBitmapImageRep` through its own graphics context, so the lookup
//! never needs the main thread (D-0190 note 5), then encoded as PNG.
//!
//! Audited `unsafe` (R92, SPEC-0001 §5.3): only the bitmap allocation, the
//! colour-space static, and the PNG representation call are `unsafe` in the
//! bindings; objc2's `Retained` releases every object on drop.

use objc2::AllocAnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSCompositingOperation,
    NSDeviceRGBColorSpace, NSGraphicsContext, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use objc2_uniform_type_identifiers::UTType;

use super::{FileTypeIconProvider, MAX_ICON_EDGE};

pub(super) struct MacIcons;

impl FileTypeIconProvider for MacIcons {
    fn icon_png(&self, extension: &str) -> Option<Vec<u8>> {
        autoreleasepool(|_| icon_png(extension))
    }
}

/// SPEC-0014-R88 (`macos_icon_lookup_uses_the_content_type_only`): the only
/// input to the OS is the content type derived from the extension.
fn icon_png(extension: &str) -> Option<Vec<u8>> {
    let content_type = UTType::typeWithFilenameExtension(&NSString::from_str(extension))?;
    let image = NSWorkspace::sharedWorkspace().iconForContentType(&content_type);

    let edge = MAX_ICON_EDGE as isize;
    #[allow(unsafe_code)]
    // SAFETY: a null `planes` asks AppKit to allocate and own the pixel
    // buffer; the geometry (64 × 64, 8 bits per sample, 4 samples with alpha,
    // meshed, AppKit-computed row and pixel sizes) is a documented valid
    // combination. `NSDeviceRGBColorSpace` is an immutable AppKit constant.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            edge,
            edge,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;

    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
    let previous = NSGraphicsContext::currentContext();
    NSGraphicsContext::setCurrentContext(Some(&context));
    let side = f64::from(MAX_ICON_EDGE);
    image.drawInRect_fromRect_operation_fraction(
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side)),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)),
        NSCompositingOperation::SourceOver,
        1.0,
    );
    context.flushGraphics();
    NSGraphicsContext::setCurrentContext(previous.as_deref());

    let properties = NSDictionary::<NSBitmapImageRepPropertyKey, objc2::runtime::AnyObject>::new();
    #[allow(unsafe_code)]
    // SAFETY: an empty property dictionary is valid for every file type.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &properties)
    }?;
    Some(png.to_vec())
}
