//! Sparkle 2 auto-update bridge.
//!
//! The app bundle embeds `Sparkle.framework`; this module loads it at runtime
//! (the Rust binary is not linked against it) and keeps a standard updater
//! controller alive for the process. Sparkle owns checking, downloading,
//! verifying EdDSA signatures, applying delta/full updates, and relaunching.
//!
//! If the framework is absent (a plain `cargo run` binary or a bundle built
//! without the release packaging step), every entry point returns an error and
//! the caller falls back to the lightweight release-page check.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static CONTROLLER: AtomicUsize = AtomicUsize::new(0);
static ATTEMPTED: AtomicBool = AtomicBool::new(false);

/// Whether Sparkle is loaded and its updater controller exists.
pub fn is_ready() -> bool {
    CONTROLLER.load(Ordering::Relaxed) != 0
}

/// Loads Sparkle and starts its updater once. Calling again returns whether
/// the previous attempt succeeded.
pub fn start() -> Result<(), String> {
    if is_ready() {
        return Ok(());
    }
    if ATTEMPTED.swap(true, Ordering::SeqCst) {
        return Err("Sparkle updater was not available at startup".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        imp::start()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Sparkle updates are macOS-only".to_string())
    }
}

/// Opens Sparkle's standard manual "check for updates" flow.
pub fn check_for_updates() -> Result<(), String> {
    start()?;
    #[cfg(target_os = "macos")]
    {
        imp::check_for_updates()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Sparkle updates are macOS-only".to_string())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, CString};

    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};

    use super::CONTROLLER;
    use std::sync::atomic::Ordering;

    fn ns_string(text: &str) -> *mut AnyObject {
        let clean = text.replace('\0', "");
        let c = CString::new(clean).expect("no interior NUL");
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    unsafe fn ns_string_text(value: *mut AnyObject) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let c: *const std::ffi::c_char = msg_send![value, UTF8String];
        if c.is_null() {
            return None;
        }
        Some(CStr::from_ptr(c).to_string_lossy().into_owned())
    }

    unsafe fn framework_path() -> Result<String, String> {
        let main: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        if main.is_null() {
            return Err("cannot locate the application bundle".to_string());
        }
        let path: *mut AnyObject = msg_send![main, bundlePath];
        let path = ns_string_text(path)
            .ok_or_else(|| "cannot read the application bundle path".to_string())?;
        let candidate = format!("{path}/Contents/Frameworks/Sparkle.framework");
        if std::path::Path::new(&candidate).is_dir() {
            Ok(candidate)
        } else {
            Err(format!("Sparkle.framework not found at {candidate}"))
        }
    }

    pub fn start() -> Result<(), String> {
        autoreleasepool(|_| unsafe {
            let framework = framework_path()?;
            let bundle: *mut AnyObject = msg_send![
                class!(NSBundle),
                bundleWithPath: ns_string(&framework)
            ];
            if bundle.is_null() {
                return Err(format!("cannot open Sparkle at {framework}"));
            }
            let _: Bool = msg_send![bundle, load];
            let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else {
                return Err("SPUStandardUpdaterController is not loaded".to_string());
            };
            let alloc: *mut AnyObject = msg_send![class, alloc];
            let controller: *mut AnyObject = msg_send![
                alloc,
                initWithStartingUpdater: Bool::YES,
                updaterDelegate: std::ptr::null_mut::<AnyObject>(),
                userDriverDelegate: std::ptr::null_mut::<AnyObject>()
            ];
            if controller.is_null() {
                return Err("Sparkle could not create its updater controller".to_string());
            }
            // The controller owns the updater and its user driver; keep it
            // alive for the process. Sparkle must remain on the main thread.
            CONTROLLER.store(controller as usize, Ordering::SeqCst);

            // `SUEnableAutomaticChecks`/`SUAutomaticallyUpdate` are in the
            // bundle's Info.plist. A background check here makes the first
            // launch prompt/update without waiting for a scheduled tick.
            let updater: *mut AnyObject = msg_send![controller, updater];
            if !updater.is_null() {
                let _: () = msg_send![updater, checkForUpdatesInBackground];
            }
            Ok(())
        })
    }

    pub fn check_for_updates() -> Result<(), String> {
        let pointer = CONTROLLER.load(Ordering::SeqCst);
        if pointer == 0 {
            return Err("Sparkle updater is not running".to_string());
        }
        autoreleasepool(|_| unsafe {
            let controller = pointer as *mut AnyObject;
            let _: () = msg_send![
                controller,
                checkForUpdates: std::ptr::null_mut::<AnyObject>()
            ];
        });
        Ok(())
    }
}
