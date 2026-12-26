//! macOS notifications: what an agent finished or asks, when the user isn't
//! looking. The page decides when; a click on one opens its tab.

use std::sync::OnceLock;

use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, class, define_class, msg_send};
use objc2_foundation::{NSBundle, NSString};
use tauri::{AppHandle, Emitter, Manager};

use crate::Res;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsInMirrorSet(display: u32) -> u32;
}

/// While the screen is mirrored macOS keeps notifications quiet: they go to
/// the Notification Center with no banner and no sound.
fn mirrored() -> bool {
    // SAFETY: both only read the state of the displays.
    unsafe { CGDisplayIsInMirrorSet(CGMainDisplayID()) != 0 }
}

/// So it is not missed then: a sound of our own, and the Dock's icon jumps.
fn insist(sound: bool) {
    let Some(app) = APP.get() else { return };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window("main") {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
        if sound {
            unsafe {
                let s: Option<Retained<AnyObject>> = msg_send![class!(NSSound), soundNamed: &*NSString::from_str("Glass")];
                if let Some(s) = s {
                    let _: Bool = msg_send![&s, play];
                }
            }
        }
    });
}

// UNAuthorizationOptions and UNNotificationPresentationOptions.
const ASK: usize = 1 << 1 | 1 << 2; // sound, alert
const SHOW: usize = 1 << 1 | 1 << 3 | 1 << 4; // sound, list, banner

static APP: OnceLock<AppHandle> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "DeckNotifications"]
    struct Delegate;

    impl Delegate {
        /// Also with Deck in front: it is about a tab that is not shown.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(&self, _center: &AnyObject, _n: &AnyObject, done: &Block<dyn Fn(usize)>) {
            done.call((SHOW,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _center: &AnyObject, response: &AnyObject, done: &Block<dyn Fn()>) {
            let id: Retained<NSString> = unsafe {
                let n: Retained<AnyObject> = msg_send![response, notification];
                let r: Retained<AnyObject> = msg_send![&n, request];
                msg_send![&r, identifier]
            };
            if let Some(app) = APP.get() {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                let _ = app.emit("notification-open", id.to_string());
            }
            done.call(());
        }
    }
);

/// None out of an app bundle (`cargo run`, tests): macOS would abort.
fn center() -> Option<Retained<AnyObject>> {
    let bundle = NSBundle::mainBundle();
    if bundle.bundleIdentifier().is_none() || !bundle.bundlePath().to_string().ends_with(".app") {
        return None;
    }
    Some(unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] })
}

/// Clicks on old notifications can arrive as soon as the app opens.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(center) = center() else { return };
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    unsafe {
        let _: () = msg_send![&center, setDelegate: &*delegate];
    }
    // The center doesn't keep it: it lives as long as the app.
    std::mem::forget(delegate);
}

/// "allowed", "mirrored" (allowed, but quiet for now), "denied", "unknown" (not asked yet) or "unavailable".
#[tauri::command]
pub async fn notify_status() -> &'static str {
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let Some(center) = center() else { return "unavailable" };
        let got = RcBlock::new(move |settings: *mut AnyObject| {
            let status: isize = unsafe { msg_send![settings, authorizationStatus] };
            let _ = tx.send(status);
        });
        unsafe {
            let _: () = msg_send![&center, getNotificationSettingsWithCompletionHandler: &*got];
        }
    }
    let wait = move || rx.recv_timeout(std::time::Duration::from_secs(3)).ok();
    match tauri::async_runtime::spawn_blocking(wait).await.ok().flatten() {
        Some(0) => "unknown",
        Some(1) => "denied",
        Some(_) if mirrored() => "mirrored",
        Some(_) => "allowed",
        None => "unavailable",
    }
}

/// A notification to show at once.
fn request(id: &str, title: &str, body: &str, sound: bool) -> Retained<AnyObject> {
    unsafe {
        let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
        let _: () = msg_send![&content, setTitle: &*NSString::from_str(title)];
        let _: () = msg_send![&content, setBody: &*NSString::from_str(body)];
        if sound {
            let s: Retained<AnyObject> = msg_send![class!(UNNotificationSound), defaultSound];
            let _: () = msg_send![&content, setSound: &*s];
        }
        let none: *const AnyObject = std::ptr::null();
        msg_send![class!(UNNotificationRequest), requestWithIdentifier: &*NSString::from_str(id), content: &*content, trigger: none]
    }
}

/// Show one about tab `id` (a newer one takes its place). The first time,
/// macOS asks the user for permission.
#[tauri::command]
pub fn notify_show(id: String, title: String, body: String, sound: bool) -> Res<()> {
    let Some(center) = center() else { return Err("notifications need the installed app".into()) };
    let show = RcBlock::new(move |ok: Bool, _error: *mut AnyObject| {
        if !ok.as_bool() {
            return;
        }
        if mirrored() {
            insist(sound);
        }
        let Some(center) = self::center() else { return };
        let request = request(&id, &title, &body, sound);
        let no_block: *const Block<dyn Fn(*mut AnyObject)> = std::ptr::null();
        unsafe {
            let _: () = msg_send![&center, addNotificationRequest: &*request, withCompletionHandler: no_block];
        }
    });
    unsafe {
        let _: () = msg_send![&center, requestAuthorizationWithOptions: ASK, completionHandler: &*show];
    }
    Ok(())
}

/// macOS's own settings for notifications, to allow them again.
#[tauri::command]
pub fn notify_settings() -> Res<()> {
    let url = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.zclut.deck";
    std::process::Command::new("open").arg(url).spawn().map(|_| ()).map_err(crate::err)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Out of an app nothing is called, as macOS would abort.
    #[test]
    fn needs_a_bundle() {
        assert!(center().is_none());
        assert_eq!(tauri::async_runtime::block_on(notify_status()), "unavailable");
        assert!(notify_show("a".into(), "b".into(), "c".into(), true).is_err());
    }

    /// Run by hand with the test binary inside an .app: every call but the
    /// ones the user would see.
    #[test]
    #[ignore]
    fn in_a_bundle() {
        let center = center().unwrap();
        let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
        let _: () = unsafe { msg_send![&center, setDelegate: &*delegate] };
        let r = request("tab", "Title", "Body", true);
        let id: Retained<NSString> = unsafe { msg_send![&r, identifier] };
        assert_eq!(id.to_string(), "tab");
        println!("status: {}", tauri::async_runtime::block_on(notify_status()));
    }
}
