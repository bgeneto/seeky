//! macOS file clipboard (`NSPasteboard` with an `NSURL` file reference).

use std::path::Path;

use objc2::rc::autoreleasepool;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSString, NSURL};

pub(super) fn copy_file(path: &Path) -> Result<(), String> {
    let path_str = path
        .to_str()
        .ok_or_else(|| "file path is not valid UTF-8".to_string())?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let item = ProtocolObject::<dyn NSPasteboardWriting>::from_retained(url);
        let objects = NSArray::from_retained_slice(&[item]);
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        if pasteboard.writeObjects(&objects) {
            Ok(())
        } else {
            Err("failed to write file URL to macOS pasteboard".to_string())
        }
    })
}
