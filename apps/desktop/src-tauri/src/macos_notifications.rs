use crate::runtime::{self, DesktopNavigation};
use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, Bool, ProtocolObject},
};
use objc2_foundation::{
    NSBundle, NSDictionary, NSError, NSObject, NSObjectProtocol, NSString, NSUUID, ns_string,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationDismissActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::{cell::OnceCell, path::Path, ptr::NonNull, sync::Mutex, time::Duration};
use tokio::{
    sync::oneshot,
    time::{Instant, timeout_at},
};

const UNBUNDLED: &str = "This development build is not an .app bundle. Run the packaged Pivor.app to test macOS notifications";
const DENIED: &str =
    "Notification permission was denied. Allow Pivor in System Settings > Notifications";
const NOTIFICATION_TIMEOUT: Duration = Duration::from_secs(10);

struct NotificationCenter {
    center: Retained<UNUserNotificationCenter>,
    _delegate: Retained<NotificationDelegate>,
}

thread_local! {
    static NOTIFICATION_CENTER: OnceCell<Result<NotificationCenter, &'static str>> = const { OnceCell::new() };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "PivorNotificationDelegate"]
    #[ivars = tauri::AppHandle]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let options = UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound;
            completion.call((options,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            if let Some(navigation) = response_navigation(response) {
                let app = self.ivars();
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || runtime::navigate(&handle, navigation));
            }
            completion.call(());
        }
    }
);

fn response_navigation(response: &UNNotificationResponse) -> Option<DesktopNavigation> {
    if response
        .actionIdentifier()
        .isEqualToString(unsafe { UNNotificationDismissActionIdentifier })
    {
        return None;
    }
    let payload = response
        .notification()
        .request()
        .content()
        .userInfo()
        .objectForKey(ns_string!("navigation"))?
        .downcast::<NSString>()
        .ok()?;
    serde_json::from_str(&payload.to_string()).ok()
}

fn app_bundle_path(executable: &Path) -> Option<&Path> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.ends_with("MacOS")
        && contents.ends_with("Contents")
        && bundle
            .extension()
            .is_some_and(|extension| extension == "app"))
    .then_some(bundle)
}

fn is_app_bundle() -> bool {
    let Ok(executable) = std::env::current_exe().and_then(|path| path.canonicalize()) else {
        return false;
    };
    let Some(bundle_path) = app_bundle_path(&executable) else {
        return false;
    };
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some_and(|id| !id.is_empty())
        && bundle
            .bundleURL()
            .to_file_path()
            .and_then(|path| path.canonicalize().ok())
            .is_some_and(|path| path == bundle_path)
}

pub(crate) fn setup(app: &tauri::AppHandle) {
    NOTIFICATION_CENTER.with(|state| {
        state.get_or_init(|| {
            autoreleasepool(|_| {
                if !is_app_bundle() {
                    return Err(UNBUNDLED);
                }
                if AnyClass::get(c"UNUserNotificationCenter").is_none() {
                    return Err("This version of macOS does not support system notifications");
                }
                let center = UNUserNotificationCenter::currentNotificationCenter();
                let delegate = NotificationDelegate::alloc().set_ivars(app.clone());
                let delegate: Retained<NotificationDelegate> =
                    unsafe { msg_send![super(delegate), init] };
                center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                Ok(NotificationCenter {
                    center,
                    _delegate: delegate,
                })
            })
        });
    });
}

async fn await_callback<T: Send + 'static>(
    app: &tauri::AppHandle,
    deadline: Instant,
    timeout_message: &'static str,
    start: impl FnOnce(&UNUserNotificationCenter, oneshot::Sender<Result<T, String>>) + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = oneshot::channel();
    app.run_on_main_thread(move || {
        if sender.is_closed() {
            return;
        }
        NOTIFICATION_CENTER.with(|state| match state.get() {
            Some(Ok(center)) => start(&center.center, sender),
            Some(Err(error)) => {
                let _ = sender.send(Err((*error).into()));
            }
            None => {
                let _ = sender.send(Err(
                    "The macOS Notification Center has not been initialized".into(),
                ));
            }
        });
    })
    .map_err(|error| format!("Could not access the macOS Notification Center: {error}"))?;
    timeout_at(deadline, receiver)
        .await
        .map_err(|_| timeout_message.to_owned())?
        .map_err(|_| "The macOS Notification Center did not return a result".to_owned())?
}

fn complete_once<T: Send>(
    sender: oneshot::Sender<Result<T, String>>,
) -> impl Fn(Result<T, String>) + Send + Sync {
    let sender = Mutex::new(Some(sender));
    move |result| {
        if let Ok(mut sender) = sender.lock()
            && let Some(sender) = sender.take()
        {
            let _ = sender.send(result);
        }
    }
}

async fn authorize(app: &tauri::AppHandle, deadline: Instant) -> Result<(), String> {
    let status = await_callback(
        app,
        deadline,
        "Timed out checking macOS notification permissions. Try again",
        |center, sender| {
            let complete = complete_once(sender);
            let callback = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                complete(Ok(unsafe { settings.as_ref() }.authorizationStatus()));
            });
            center.getNotificationSettingsWithCompletionHandler(&callback);
        },
    )
    .await?;
    match status {
        UNAuthorizationStatus::NotDetermined => {
            await_callback(
                app,
                deadline,
                "Allow notifications in the system prompt, then try again",
                |center, sender| {
                    let complete = complete_once(sender);
                    let callback = RcBlock::new(move |granted: Bool, error: *mut NSError| {
                        let result = if granted.as_bool() {
                            Ok(())
                        } else if let Some(error) = unsafe { error.as_ref() } {
                            Err(autoreleasepool(|_| {
                                format!(
                                    "Could not request notification permission: {}",
                                    error.localizedDescription()
                                )
                            }))
                        } else {
                            Err(DENIED.into())
                        };
                        complete(result);
                    });
                    center.requestAuthorizationWithOptions_completionHandler(
                        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                        &callback,
                    );
                },
            )
            .await
        }
        UNAuthorizationStatus::Denied => Err(DENIED.into()),
        UNAuthorizationStatus::Authorized
        | UNAuthorizationStatus::Provisional
        | UNAuthorizationStatus::Ephemeral => Ok(()),
        _ => Err("Unknown macOS notification authorization status".into()),
    }
}

pub(crate) async fn send(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    navigation: DesktopNavigation,
) -> Result<(), String> {
    let deadline = Instant::now() + NOTIFICATION_TIMEOUT;
    authorize(app, deadline).await?;
    let payload = serde_json::to_string(&navigation).map_err(|error| error.to_string())?;
    let title = title.to_owned();
    let body = body.to_owned();
    await_callback(
        app,
        deadline,
        "Timed out delivering the macOS notification. Try again",
        move |center, sender| {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&title));
            content.setBody(&NSString::from_str(&body));
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            let user_info = NSDictionary::from_slices(
                &[ns_string!("navigation")],
                &[&*NSString::from_str(&payload)],
            );
            unsafe { content.setUserInfo(user_info.cast_unchecked()) };
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSUUID::UUID().UUIDString(),
                &content,
                None,
            );
            let complete = complete_once(sender);
            let callback = RcBlock::new(move |error: *mut NSError| {
                let result = match unsafe { error.as_ref() } {
                    Some(error) => Err(autoreleasepool(|_| {
                        format!(
                            "Could not deliver the macOS notification: {}",
                            error.localizedDescription()
                        )
                    })),
                    None => Ok(()),
                };
                complete(result);
            });
            center.addNotificationRequest_withCompletionHandler(&request, Some(&callback));
        },
    )
    .await
}

#[cfg(test)]
mod tests;
