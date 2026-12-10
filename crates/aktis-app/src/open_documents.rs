//! Projects opened from Finder (M23 task 4, ADR 0047).
//!
//! Double-clicking a `.aktis` package sends Aktis Apple's "open documents" event, which
//! winit doesn't pass on. On macOS, [`install`] (called from `main` before the event loop
//! starts) waits for `NSApplicationWillFinishLaunchingNotification`, the point where AppKit
//! has installed its own handlers, and then puts a handler of ours in place of AppKit's.
//! The handler queues the packages' paths and wakes the UI; the app opens them with
//! [`take`]. Winit's application delegate is left alone. Other systems queue nothing.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Paths from "open documents" events that the app hasn't opened yet.
static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The UI's context, woken when a path arrives.
static CONTEXT: OnceLock<egui::Context> = OnceLock::new();

/// Gives the handler the UI's context, so an event repaints (and so opens) at once.
pub fn set_context(ctx: &egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
}

/// Whether paths are waiting: at start-up, a launch by double-click.
pub fn has_pending() -> bool {
    PENDING.lock().is_ok_and(|p| !p.is_empty())
}

/// The waiting paths, oldest first; the queue is then empty.
pub fn take() -> Vec<PathBuf> {
    PENDING
        .lock()
        .map(|mut p| std::mem::take(&mut *p))
        .unwrap_or_default()
}

/// Queues `paths` and wakes the UI. Only the macOS handler (and tests) call it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn push(paths: impl IntoIterator<Item = PathBuf>) {
    if let Ok(mut pending) = PENDING.lock() {
        pending.extend(paths);
    }
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

/// Starts listening for "open documents" events. Call once, on the main thread, before
/// the event loop runs; does nothing on other systems.
pub fn install() {
    #[cfg(target_os = "macos")]
    macos::install();
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter,
        ns_string,
    };

    /// `kCoreEventClass` (`'aevt'`).
    const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
    /// `kAEOpenDocuments` (`'odoc'`).
    const AE_OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
    /// `keyDirectObject` (`'----'`): the event's list of files.
    const KEY_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        // SAFETY: `NSObject` has no subclassing requirements, and `Handler` has no ivars
        // and no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AktisOpenDocumentsHandler"]
        struct Handler;

        impl Handler {
            /// `NSApplicationWillFinishLaunchingNotification`: AppKit's own Apple-event
            /// handlers are in place, so ours replaces its "open documents" one.
            #[unsafe(method(willFinishLaunching:))]
            fn will_finish_launching(&self, _note: &NSNotification) {
                let manager = NSAppleEventManager::sharedAppleEventManager();
                // SAFETY: `self` lives for the rest of the process (`install` leaks it),
                // and `handleOpenDocuments:withReplyEvent:` below has the signature the
                // Apple-event manager calls. The class and event ID are `FourCharCode`s
                // (`u32`).
                let _: () = unsafe {
                    msg_send![
                        &manager,
                        setEventHandler: self,
                        andSelector: sel!(handleOpenDocuments:withReplyEvent:),
                        forEventClass: CORE_EVENT_CLASS,
                        andEventID: AE_OPEN_DOCUMENTS,
                    ]
                };
            }

            /// "Open documents": queues each file URL's path.
            #[unsafe(method(handleOpenDocuments:withReplyEvent:))]
            fn handle_open_documents(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                // SAFETY: `paramDescriptorForKeyword:` takes an `AEKeyword` (`u32`) and
                // returns an autoreleased descriptor or nil.
                let list: Option<Retained<NSAppleEventDescriptor>> =
                    unsafe { msg_send![event, paramDescriptorForKeyword: KEY_DIRECT_OBJECT] };
                let Some(list) = list else {
                    return;
                };
                // Descriptor lists count from 1.
                let paths: Vec<std::path::PathBuf> = (1..=list.numberOfItems())
                    .filter_map(|i| list.descriptorAtIndex(i))
                    .filter_map(|d| d.fileURLValue())
                    .filter_map(|url| url.path())
                    .map(|p| p.to_string().into())
                    .collect();
                log::info!("Finder asked to open {} item(s)", paths.len());
                super::push(paths);
            }
        }
    );

    pub(super) fn install() {
        let Some(mtm) = MainThreadMarker::new() else {
            log::warn!("open documents: not on the main thread; Finder opening is off");
            return;
        };
        // SAFETY: `NSObject`'s `init` is the designated initialiser of a class with no
        // ivars.
        let handler: Retained<Handler> = unsafe { msg_send![mtm.alloc::<Handler>(), init] };
        let center = NSNotificationCenter::defaultCenter();
        // The notification's name is its constant's value; spelling it saves linking
        // AppKit's symbol through another crate.
        let name = ns_string!("NSApplicationWillFinishLaunchingNotification");
        // SAFETY: `handler` implements `willFinishLaunching:` taking one `NSNotification`
        // and is leaked below, so it outlives the observation.
        unsafe {
            center.addObserver_selector_name_object(
                &handler,
                sel!(willFinishLaunching:),
                Some(name),
                None,
            );
        }
        // Neither the notification centre nor the Apple-event manager keeps the handler
        // alive, and both use it for the rest of the process.
        std::mem::forget(handler);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_paths_are_taken_once_in_order() {
        take();
        push([PathBuf::from("/a/One.aktis"), PathBuf::from("/b/Two.aktis")]);
        assert!(has_pending());
        assert_eq!(
            take(),
            [PathBuf::from("/a/One.aktis"), PathBuf::from("/b/Two.aktis")]
        );
        assert!(!has_pending());
        assert!(take().is_empty());
    }
}
