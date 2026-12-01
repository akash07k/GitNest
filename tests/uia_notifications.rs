#![cfg(windows)]

use std::{ffi::c_void, io::Write, sync::mpsc, time::Duration};

use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation5, IUIAutomationCacheRequest, IUIAutomationElement,
            IUIAutomationNotificationEventHandler, IUIAutomationNotificationEventHandler_Impl,
            NotificationKind, NotificationProcessing, TreeScope_Subtree,
        },
    },
    core::{BSTR, Ref, implement},
};

#[expect(
    clippy::inline_always,
    clippy::ref_as_ptr,
    reason = "the windows COM implementation macro generates these methods"
)]
mod handler {
    use super::*;

    #[implement(IUIAutomationNotificationEventHandler)]
    pub(super) struct Notifications(pub(super) mpsc::Sender<(String, String)>);

    impl IUIAutomationNotificationEventHandler_Impl for Notifications_Impl {
        fn HandleNotificationEvent(
            &self,
            _: Ref<'_, IUIAutomationElement>,
            _: NotificationKind,
            _: NotificationProcessing,
            text: &BSTR,
            activity: &BSTR,
        ) -> windows::core::Result<()> {
            let _ = self.0.send((text.to_string(), activity.to_string()));
            Ok(())
        }
    }
}
use handler::Notifications;

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The guard is dropped on the thread that initialized COM.
        unsafe { CoUninitialize() };
    }
}

#[test]
#[ignore = "requires a running isolated GitNest window and a coordinated desktop test"]
fn receives_notification_from_gitnest() -> Result<()> {
    let handle: usize = std::env::var("GITNEST_UIA_TEST_HWND")
        .context("GITNEST_UIA_TEST_HWND is required")?
        .parse()
        .context("invalid test window handle")?;
    // SAFETY: This test thread owns its COM apartment until the guard is dropped.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _apartment = Apartment;
    // SAFETY: COM is initialized and the target HWND is provided by the test harness.
    let automation: IUIAutomation5 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)? };
    // SAFETY: The harness supplies the address of a live test window.
    let window = unsafe {
        automation.ElementFromHandle(HWND(std::ptr::with_exposed_provenance_mut::<c_void>(
            handle,
        )))?
    };
    let (sender, receiver) = mpsc::channel();
    let handler: IUIAutomationNotificationEventHandler = Notifications(sender).into();
    // SAFETY: The UIA client, element, and callback remain alive until removal below.
    unsafe {
        automation.AddNotificationEventHandler(
            &window,
            TreeScope_Subtree,
            None::<&IUIAutomationCacheRequest>,
            &handler,
        )?;
    }
    println!("GITNEST_UIA_READY");
    std::io::stdout().flush()?;
    let expected_activity =
        std::env::var("GITNEST_UIA_TEST_ACTIVITY").unwrap_or_else(|_| "gitnest.search".into());
    let expected_text = std::env::var("GITNEST_UIA_TEST_TEXT")
        .unwrap_or_else(|_| "0 of 0 repositories shown.".into());
    let expect_none = std::env::var("GITNEST_UIA_TEST_EXPECT_NONE").as_deref() == Ok("1");
    let timeout = std::env::var("GITNEST_UIA_TEST_TIMEOUT_SECONDS")
        .unwrap_or_else(|_| "30".into())
        .parse::<u64>()
        .context("invalid UIA listener timeout")?;
    let started = std::time::Instant::now();
    let result = loop {
        let remaining = Duration::from_secs(timeout).saturating_sub(started.elapsed());
        match receiver.recv_timeout(remaining) {
            Ok((text, activity))
                if activity == expected_activity && text.starts_with(&expected_text) =>
            {
                break if expect_none {
                    Err(anyhow::anyhow!("unexpected UIA notification: {text}"))
                } else {
                    Ok(())
                };
            }
            Ok((text, activity)) => {
                println!("UIA {activity}: {text}");
                std::io::stdout().flush()?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) if expect_none => break Ok(()),
            Err(error) => break Err(error).context("expected UIA notification was not received"),
        }
    };
    // SAFETY: The same live client, element, and handler registered the subscription.
    unsafe { automation.RemoveNotificationEventHandler(&window, &handler)? };
    result?;
    Ok(())
}
