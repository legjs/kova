//! Standalone system dialogs for update notices and the changelog.
//!
//! The update flow deliberately does not draw a modal inside the CPUI
//! window: when a check finds a newer version (or finishes at all), the
//! result appears as a native NSAlert window of its own, on top of the app
//! and even when the main window is hidden in the menu bar. The changelog
//! viewer uses the same native alert with a scrollable text view.
//!
//! Only macOS gets the real dialogs; on other targets these functions are
//! no-ops so the library still builds and the offscreen tests keep working.

use crate::update_check::UpdateAlert;

/// Shows the outcome of an update check in a native dialog. For a newer
/// version, choosing the primary button opens its GitHub release page.
pub fn show_update_alert(alert: &UpdateAlert) {
    #[cfg(target_os = "macos")]
    imp::show_update_alert(alert);
    #[cfg(not(target_os = "macos"))]
    let _ = alert;
}

/// Shows a scrollable native dialog with plain text (the changelog).
pub fn show_scrollable_text(title: &str, text: &str, ok: &str) {
    #[cfg(target_os = "macos")]
    imp::show_scrollable_text(title, text, ok);
    #[cfg(not(target_os = "macos"))]
    let _ = (title, text, ok);
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::CString;

    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};

    use crate::update_check::UpdateAlert;

    /// `NSString` from a Rust string (autoreleased; used within the pool).
    fn ns_string(text: &str) -> *mut AnyObject {
        // A NUL cannot be represented in an NSString built this way; strip
        // any stray ones rather than panicking on user-visible text.
        let clean = text.replace('\0', "");
        let c = CString::new(clean).expect("no interior NUL");
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    fn rect(width: f64, height: f64) -> CGRect {
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height))
    }

    unsafe fn new_alert(title: &str, message: &str) -> *mut AnyObject {
        let raw: *mut AnyObject = msg_send![class!(NSAlert), alloc];
        let alert: *mut AnyObject = msg_send![raw, init];
        if alert.is_null() {
            return alert;
        }
        let () = msg_send![alert, setMessageText: ns_string(title)];
        let () = msg_send![alert, setInformativeText: ns_string(message)];
        // NSAlertStyleInformational = 1; the system decides colours.
        let () = msg_send![alert, setAlertStyle: 1isize];
        alert
    }

    unsafe fn add_button(alert: *mut AnyObject, title: &str) {
        let _: *mut AnyObject = msg_send![alert, addButtonWithTitle: ns_string(title)];
    }

    unsafe fn run_modal(alert: *mut AnyObject) -> isize {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let () = msg_send![app, activateIgnoringOtherApps: Bool::YES];
        msg_send![alert, runModal]
    }

    unsafe fn release(alert: *mut AnyObject) {
        let _: () = msg_send![alert, release];
    }

    unsafe fn open_url(url: &str) {
        let ns_url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: ns_string(url)];
        if ns_url.is_null() {
            return;
        }
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let _: Bool = msg_send![workspace, openURL: ns_url];
    }

    pub fn show_update_alert(alert: &UpdateAlert) {
        autoreleasepool(|_| unsafe {
            // A NUL cannot be represented in an NSString built this way;
            // sanitize in ns_string; here we pass the pieces through.
            let alert_obj = new_alert(&alert.title, &alert.message);
            if alert_obj.is_null() {
                return;
            }
            add_button(alert_obj, &alert.primary);
            if let Some(secondary) = &alert.secondary {
                add_button(alert_obj, secondary);
            }
            let response = run_modal(alert_obj);
            // NSAlertFirstButtonReturn = 1000.
            if response == 1000 {
                if let Some(url) = &alert.primary_url {
                    open_url(url);
                }
            }
            release(alert_obj);
        });
    }

    pub fn show_scrollable_text(title: &str, text: &str, ok: &str) {
        autoreleasepool(|_| unsafe {
            let alert = new_alert(title, "");
            if alert.is_null() {
                return;
            }
            // A scrollable text view as the alert's accessory: the
            // changelog can be longer than an alert's plain message area.
            let width = 540.0;
            let visible_height = 360.0;
            let lines = text.lines().count().max(1) as f64;
            let content_height = (lines * 18.0 + 28.0).max(visible_height);
            let text_view: *mut AnyObject = msg_send![class!(NSTextView), alloc];
            let text_view: *mut AnyObject =
                msg_send![text_view, initWithFrame: rect(width - 20.0, content_height)];
            if text_view.is_null() {
                release(alert);
                return;
            }
            let () = msg_send![text_view, setEditable: Bool::NO];
            let () = msg_send![text_view, setSelectable: Bool::YES];
            let () = msg_send![text_view, setHorizontallyResizable: Bool::NO];
            let () = msg_send![text_view, setVerticallyResizable: Bool::YES];
            let () = msg_send![text_view, setString: ns_string(text)];
            let font: *mut AnyObject = msg_send![class!(NSFont), systemFontOfSize: 12.0f64];
            if !font.is_null() {
                let () = msg_send![text_view, setFont: font];
            }
            let container: *mut AnyObject = msg_send![text_view, textContainer];
            if !container.is_null() {
                let () = msg_send![container, setWidthTracksTextView: Bool::YES];
            }
            let scroll: *mut AnyObject = msg_send![class!(NSScrollView), alloc];
            let scroll: *mut AnyObject =
                msg_send![scroll, initWithFrame: rect(width, visible_height)];
            if scroll.is_null() {
                let _: () = msg_send![text_view, release];
                release(alert);
                return;
            }
            let () = msg_send![scroll, setHasVerticalScroller: Bool::YES];
            let () = msg_send![scroll, setDocumentView: text_view];
            // The scroll view now retains the text view; drop our +1.
            let _: () = msg_send![text_view, release];
            let () = msg_send![alert, setAccessoryView: scroll];
            add_button(alert, ok);
            let _ = run_modal(alert);
            let _: () = msg_send![scroll, release];
            release(alert);
        });
    }
}
