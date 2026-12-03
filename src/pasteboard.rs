//! macOS: put a capture on the clipboard as a *promise*, so we learn when
//! someone pastes it.
//!
//! The pasteboard only holds the type names (PNG, TIFF). When an app pastes,
//! AppKit asks our provider for the bytes; that call is the "it was pasted"
//! signal the preview card uses to close itself. No permission is needed.
//!
//! Some apps read the clipboard in the background (Claude Code in a terminal
//! does, to show an "image in clipboard" hint), which also asks for the
//! bytes. A request only counts as a paste when it follows a paste shortcut:
//! Cmd or Ctrl is held, or within the last second a key went down *and* a
//! modifier changed (terminals such as Claude Code in Ghostty paste images
//! with Ctrl+V and read the clipboard a moment later, after Ctrl may be
//! released; plain typing changes no modifier). After a
//! background read the data is cached by the pasteboard server, so the
//! promise is written again a little later (a few times at most) to still
//! catch the real paste.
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
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSPasteboard, NSPasteboardItem,
    NSPasteboardItemDataProvider, NSPasteboardType, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSData, NSString};

struct Ivars {
    png: Retained<NSData>,
    pasted: Cell<bool>,
    /// When a background read (no paste key press) consumed the promise.
    read_at: Cell<Option<Instant>>,
    on_request: Box<dyn Fn()>,
    since: Instant,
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
            r#type: &NSPasteboardType,
        ) {
            // Fill in every type at once so the clipboard is complete even
            // after this process exits.
            let ivars = self.ivars();
            let front = objc2_app_kit::NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .and_then(|a| a.localizedName())
                .map(|n| n.to_string())
                .unwrap_or_default();
            let cmd = is_paste_gesture();
            eprintln!(
                "looma preview: clipboard data requested ({}) after {} ms; frontmost: {front}; {}",
                r#type,
                ivars.since.elapsed().as_millis(),
                if cmd {
                    "after a key press: paste"
                } else {
                    "no key press: background read"
                }
            );
            let (png, tiff) = encodings(&ivars.png);
            item.setData_forType(&png, unsafe { NSPasteboardTypePNG });
            if let Some(tiff) = tiff {
                item.setData_forType(&tiff, unsafe { NSPasteboardTypeTIFF });
            }
            if cmd {
                ivars.pasted.set(true);
            } else if ivars.read_at.get().is_none() {
                ivars.read_at.set(Some(Instant::now()));
            }
            (ivars.on_request)();
        }
    }
);

/// How recent a key press must be for a clipboard read to count as a paste.
const PASTE_KEY_WINDOW: f64 = 1.0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
}

/// Whether the user is pasting right now: Cmd or Ctrl held, or within
/// `PASTE_KEY_WINDOW` both a key press and a modifier change (a just-released
/// Ctrl+V). Needs no permission.
fn is_paste_gesture() -> bool {
    const COMBINED_SESSION_STATE: i32 = 0;
    const KEY_DOWN: u32 = 10;
    const FLAGS_CHANGED: u32 = 12;
    let mods = NSEvent::modifierFlags_class();
    if mods.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control) {
        return true;
    }
    // SAFETY: plain queries of the window server's input timing.
    let since = |ty| unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ty) };
    since(KEY_DOWN) < PASTE_KEY_WINDOW && since(FLAGS_CHANGED) < PASTE_KEY_WINDOW
}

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

/// How long after a background read the promise is written again.
const RENEW_DELAY: Duration = Duration::from_millis(1000);
/// At most this many re-promises (apps that re-read on every change would
/// otherwise loop forever).
const MAX_RENEWALS: u32 = 3;

/// A capture promised to the general pasteboard.
pub struct Promise {
    provider: Retained<Provider>,
    /// The pasteboard's change count right after we wrote the promise.
    change: isize,
    renewals: u32,
}

/// Promise `png` on the clipboard; `on_request` runs (on the main thread)
/// whenever an app asks for the data.
pub fn promise_png(png: &[u8], on_request: impl Fn() + 'static) -> Result<Promise, String> {
    let mtm = MainThreadMarker::new().ok_or("pasteboard: not on the main thread")?;
    let provider = Provider::alloc(mtm).set_ivars(Ivars {
        png: NSData::with_bytes(png),
        pasted: Cell::new(false),
        read_at: Cell::new(None),
        since: Instant::now(),
        on_request: Box::new(on_request),
    });
    // SAFETY: NSObject's init on a freshly allocated subclass instance.
    let provider: Retained<Provider> = unsafe { msg_send![super(provider), init] };
    let change = write_promise(&provider)?;
    Ok(Promise {
        provider,
        change,
        renewals: 0,
    })
}

/// Put a fresh promise backed by `provider` on the clipboard; returns the new
/// change count.
fn write_promise(provider: &Provider) -> Result<isize, String> {
    let item = NSPasteboardItem::new();
    if !item.setDataProvider_forTypes(ProtocolObject::from_ref(provider), &types()) {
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
    Ok(pb.changeCount())
}

impl Promise {
    /// Whether an app has pasted the capture.
    pub fn pasted(&self) -> bool {
        self.provider.ivars().pasted.get()
    }

    /// Re-promise after a background read once `RENEW_DELAY` has passed.
    /// Returns how long to wait before calling again, if a renewal is pending.
    pub fn poll(&mut self) -> Option<Duration> {
        let ivars = self.provider.ivars();
        let read_at = ivars.read_at.get()?;
        let ours = NSPasteboard::generalPasteboard().changeCount() == self.change;
        if self.pasted() || !ours || self.renewals >= MAX_RENEWALS {
            ivars.read_at.set(None);
            return None;
        }
        let due = read_at + RENEW_DELAY;
        let now = Instant::now();
        if now < due {
            return Some(due - now);
        }
        ivars.read_at.set(None);
        match write_promise(&self.provider) {
            Ok(change) => {
                self.change = change;
                self.renewals += 1;
            }
            Err(e) => eprintln!("looma preview: {e}"),
        }
        None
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
