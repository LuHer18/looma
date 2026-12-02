//! macOS: put a capture on the clipboard as a *promise*, so we learn when
//! someone pastes it.
//!
//! The pasteboard only holds the type names (PNG, TIFF). When an app pastes,
//! AppKit asks our provider for the bytes; that call is the "it was pasted"
//! signal the preview card uses to close itself. No permission is needed.
//!
//! A promise dies with the process that made it, so before the card exits,
//! `settle` writes the data for real if nobody has pasted it yet.
//!
//! Clipboard managers (Raycast, Maccy, …) read new clipboard contents at
//! once, which would look like a paste. The promise is therefore marked with
//! the nspasteboard.org `TransientType`, which they skip. When the card
//! exits, `settle` writes the real data without the marker, so the capture
//! still lands in their history.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBitmapImageRep, NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider,
    NSPasteboardType, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSData, NSString};

struct Ivars {
    png: Retained<NSData>,
    pasted: Cell<bool>,
    on_paste: Box<dyn Fn()>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Provider has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Provider;

    unsafe impl NSObjectProtocol for Provider {}

    unsafe impl NSPasteboardItemDataProvider for Provider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide_data(
            &self,
            _pasteboard: Option<&NSPasteboard>,
            item: &NSPasteboardItem,
            _type: &NSPasteboardType,
        ) {
            // Fill in every type at once so the clipboard is complete even
            // after this process exits.
            let ivars = self.ivars();
            let (png, tiff) = encodings(&ivars.png);
            item.setData_forType(&png, unsafe { NSPasteboardTypePNG });
            if let Some(tiff) = tiff {
                item.setData_forType(&tiff, unsafe { NSPasteboardTypeTIFF });
            }
            if !ivars.pasted.replace(true) {
                (ivars.on_paste)();
            }
        }
    }
);

/// The PNG bytes and, if AppKit can convert them, a TIFF copy (older apps
/// only read TIFF).
fn encodings(png: &Retained<NSData>) -> (Retained<NSData>, Option<Retained<NSData>>) {
    let tiff = NSBitmapImageRep::imageRepWithData(png).and_then(|rep| rep.TIFFRepresentation());
    (png.clone(), tiff)
}

fn types() -> Retained<NSArray<NSPasteboardType>> {
    // SAFETY: AppKit's pasteboard type constants are immutable statics.
    unsafe { NSArray::from_slice(&[NSPasteboardTypePNG, NSPasteboardTypeTIFF]) }
}

/// nspasteboard.org marker: "do not record this in clipboard history".
const TRANSIENT: &str = "org.nspasteboard.TransientType";

/// A capture promised to the general pasteboard.
pub struct Promise {
    provider: Retained<Provider>,
    /// The pasteboard's change count right after we wrote the promise.
    change: isize,
}

/// Promise `png` on the clipboard; `on_paste` runs (on the main thread) the
/// first time an app pastes it.
pub fn promise_png(png: &[u8], on_paste: impl Fn() + 'static) -> Result<Promise, String> {
    let mtm = MainThreadMarker::new().ok_or("pasteboard: not on the main thread")?;
    let provider = Provider::alloc(mtm).set_ivars(Ivars {
        png: NSData::with_bytes(png),
        pasted: Cell::new(false),
        on_paste: Box::new(on_paste),
    });
    // SAFETY: NSObject's init on a freshly allocated subclass instance.
    let provider: Retained<Provider> = unsafe { msg_send![super(provider), init] };

    let item = NSPasteboardItem::new();
    if !item.setDataProvider_forTypes(ProtocolObject::from_ref(&*provider), &types()) {
        return Err("pasteboard: could not register the data provider".into());
    }
    // Ask clipboard managers not to read (and so "paste") the promise.
    item.setData_forType(&NSData::new(), &NSString::from_str(TRANSIENT));
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    let items = NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]);
    if !pb.writeObjects(&items) {
        return Err("pasteboard: could not write the capture".into());
    }
    Ok(Promise {
        provider,
        change: pb.changeCount(),
    })
}

impl Promise {
    /// Whether an app has pasted the capture.
    pub fn pasted(&self) -> bool {
        self.provider.ivars().pasted.get()
    }

    /// Before exiting: if the clipboard still holds our promise, replace it
    /// with the real data (without the transient marker) so it outlives this
    /// process and clipboard managers record it.
    pub fn settle(&self) {
        let pb = NSPasteboard::generalPasteboard();
        if pb.changeCount() != self.change {
            return;
        }
        let (png, tiff) = encodings(&self.provider.ivars().png);
        pb.clearContents();
        pb.setData_forType(Some(&png), unsafe { NSPasteboardTypePNG });
        if let Some(tiff) = tiff {
            pb.setData_forType(Some(&tiff), unsafe { NSPasteboardTypeTIFF });
        }
    }
}
