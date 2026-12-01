//! A UIA notification source hosted on a native, noninteractive label.

use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ::windows::{
    Win32::{
        Foundation::{E_NOTIMPL, HWND, LPARAM, LRESULT, WPARAM},
        System::Variant::VARIANT,
        UI::{
            Accessibility::{
                IRawElementProviderSimple, IRawElementProviderSimple_Impl, NotificationKind_Other,
                NotificationProcessing, NotificationProcessing_All,
                NotificationProcessing_CurrentThenMostRecent, NotificationProcessing_ImportantAll,
                ProviderOptions, ProviderOptions_ServerSideProvider,
                ProviderOptions_UseComThreading, UIA_ControlTypePropertyId, UIA_PATTERN_ID,
                UIA_PROPERTY_ID, UIA_TextControlTypeId, UiaHostProviderFromHwnd,
                UiaRaiseNotificationEvent, UiaReturnRawElementProvider, UiaRootObjectId,
            },
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{WM_GETOBJECT, WM_NCDESTROY},
        },
    },
    core::{BSTR, IUnknown, implement},
};
use anyhow::{Context, Result, ensure};

const SUBCLASS: usize = 0x474e_5541;

#[expect(
    clippy::inline_always,
    clippy::ref_as_ptr,
    reason = "the windows COM implementation macro generates these methods"
)]
mod provider {
    use std::{ffi::c_void, sync::atomic::Ordering};

    use super::{
        Arc, AtomicBool, E_NOTIMPL, HWND, IRawElementProviderSimple,
        IRawElementProviderSimple_Impl, IUnknown, ProviderOptions,
        ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
        UIA_ControlTypePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_TextControlTypeId,
        UiaHostProviderFromHwnd, VARIANT, implement,
    };

    #[implement(IRawElementProviderSimple)]
    pub(super) struct Provider {
        pub(super) hwnd: usize,
        pub(super) alive: Arc<AtomicBool>,
    }

    impl IRawElementProviderSimple_Impl for Provider_Impl {
        fn ProviderOptions(&self) -> ::windows::core::Result<ProviderOptions> {
            self.ensure_alive()?;
            Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
        }

        fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> ::windows::core::Result<IUnknown> {
            self.ensure_alive()?;
            Err(E_NOTIMPL.into())
        }

        fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> ::windows::core::Result<VARIANT> {
            self.ensure_alive()?;
            // A simple provider otherwise changes the hosted static label's role to Pane.
            Ok(if property == UIA_ControlTypePropertyId {
                VARIANT::from(UIA_TextControlTypeId.0)
            } else {
                VARIANT::default()
            })
        }

        fn HostRawElementProvider(&self) -> ::windows::core::Result<IRawElementProviderSimple> {
            self.ensure_alive()?;
            // SAFETY: hwnd belongs to the provider's host until alive becomes false.
            unsafe {
                UiaHostProviderFromHwnd(HWND(std::ptr::with_exposed_provenance_mut::<c_void>(
                    self.hwnd,
                )))
            }
        }
    }

    impl Provider_Impl {
        fn ensure_alive(&self) -> ::windows::core::Result<()> {
            if !self.alive.load(Ordering::Acquire) {
                return Err(::windows::core::HRESULT(
                    ::windows::Win32::UI::Accessibility::UIA_E_ELEMENTNOTAVAILABLE.cast_signed(),
                )
                .into());
            }
            Ok(())
        }
    }
}
use provider::Provider;

struct State {
    provider: IRawElementProviderSimple,
    alive: Arc<AtomicBool>,
}

#[derive(Clone, Copy)]
pub(crate) enum Priority {
    Ordered,
    Latest,
    Important,
}

impl Priority {
    fn processing(self) -> NotificationProcessing {
        match self {
            Self::Ordered => NotificationProcessing_All,
            Self::Latest => NotificationProcessing_CurrentThenMostRecent,
            Self::Important => NotificationProcessing_ImportantAll,
        }
    }
}

pub(crate) struct Announcer {
    hwnd: HWND,
    state: Rc<State>,
}

impl Announcer {
    pub(crate) fn new(hwnd: HWND) -> Result<Self> {
        ensure!(!hwnd.0.is_null(), "UIA announcement label has no window");
        let alive = Arc::new(AtomicBool::new(true));
        let provider: IRawElementProviderSimple = Provider {
            hwnd: hwnd.0.expose_provenance(),
            alive: Arc::clone(&alive),
        }
        .into();
        let state = Rc::new(State { provider, alive });
        let callback_state = Rc::into_raw(Rc::clone(&state));
        // SAFETY: This label is owned by the UI thread, and callback_state remains
        // allocated until the subclass is removed or receives WM_NCDESTROY.
        if !unsafe {
            SetWindowSubclass(
                hwnd,
                Some(subclass),
                SUBCLASS,
                callback_state.expose_provenance(),
            )
        }
        .as_bool()
        {
            // SAFETY: The failed subclass registration did not take ownership.
            unsafe { drop(Rc::from_raw(callback_state)) };
            anyhow::bail!("installing the UIA announcement provider failed");
        }
        Ok(Self { hwnd, state })
    }

    pub(crate) fn announce(&self, message: &str, activity: &str, priority: Priority) -> Result<()> {
        ensure!(
            self.state.alive.load(Ordering::Acquire),
            "UIA announcement window was destroyed"
        );
        let text = BSTR::from(message);
        let activity = BSTR::from(activity);
        // SAFETY: The provider and both strings remain alive throughout the call.
        unsafe {
            UiaRaiseNotificationEvent(
                &self.state.provider,
                NotificationKind_Other,
                priority.processing(),
                &text,
                &activity,
            )
        }
        .context("raising a UIA notification")
    }

    pub(crate) fn close(&self) -> Result<()> {
        if self.state.alive.swap(false, Ordering::AcqRel) {
            // SAFETY: This is the owning UI thread; the subclass holds one Rc reference.
            let removed = unsafe { RemoveWindowSubclass(self.hwnd, Some(subclass), SUBCLASS) };
            ensure!(
                removed.as_bool(),
                "removing the UIA announcement provider failed"
            );
            // SAFETY: Successful removal transfers the subclass reference back to us.
            unsafe { drop(Rc::from_raw(Rc::as_ptr(&self.state))) };
            // SAFETY: Clear UIA's raised-event map; retained providers reject further calls.
            unsafe {
                UiaReturnRawElementProvider(
                    self.hwnd,
                    WPARAM(0),
                    LPARAM(0),
                    None::<&IRawElementProviderSimple>,
                )
            };
        }
        Ok(())
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            log::error!("{error:#}");
        }
    }
}

/// # Safety
/// `data` must be the live reference retained when this subclass was installed.
unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: The subclass owns a retained Rc; this additional reference protects
    // the state if dispatch re-enters and removes the subclass.
    let data = std::ptr::with_exposed_provenance::<State>(data);
    // SAFETY: data is the retained Rc pointer supplied at subclass installation.
    unsafe { Rc::increment_strong_count(data) };
    // SAFETY: incrementing above grants this temporary guard its own retained reference.
    let state = unsafe { Rc::from_raw(data) };
    if message == WM_GETOBJECT
        && isize::try_from(UiaRootObjectId).is_ok_and(|root| lparam.0 == root)
        && state.alive.load(Ordering::Acquire)
    {
        // SAFETY: The live provider is owned by state and hwnd is the host window.
        return unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &state.provider) };
    }
    if message == WM_NCDESTROY {
        state.alive.store(false, Ordering::Release);
        // SAFETY: This final message clears UIA state while the host window is live.
        unsafe {
            UiaReturnRawElementProvider(
                hwnd,
                WPARAM(0),
                LPARAM(0),
                None::<&IRawElementProviderSimple>,
            );
        }
        // SAFETY: This is the installed subclass and the host is in its destruction message.
        let removed = unsafe { RemoveWindowSubclass(hwnd, Some(subclass), SUBCLASS) };
        if !removed.as_bool() {
            log::error!("removing the destroyed UIA notification subclass failed");
        }
        // SAFETY: The final destroy message releases the subclass's retained Rc reference.
        unsafe { drop(Rc::from_raw(data)) };
    }
    // SAFETY: Forward unhandled messages along the native subclass chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::{
                Accessibility::{
                    CUIAutomation8, IUIAutomation5, IUIAutomationCacheRequest,
                    IUIAutomationElement, IUIAutomationNotificationEventHandler,
                    IUIAutomationNotificationEventHandler_Impl, NotificationKind,
                    TreeScope_Element, UIA_E_ELEMENTNOTAVAILABLE, UIA_InvokePatternId,
                    UIA_NamePropertyId,
                },
                WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
                    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD,
                },
            },
        },
        core::{Ref, w},
    };
    use std::{ffi::c_void, sync::mpsc, thread, time::Duration, time::Instant};

    #[expect(
        clippy::inline_always,
        clippy::ref_as_ptr,
        reason = "the windows COM implementation macro generates these methods"
    )]
    mod sink {
        use super::{
            BSTR, IUIAutomationElement, IUIAutomationNotificationEventHandler,
            IUIAutomationNotificationEventHandler_Impl, NotificationKind, NotificationProcessing,
            Ref, implement, mpsc,
        };

        #[implement(IUIAutomationNotificationEventHandler)]
        pub(super) struct Sink(pub(super) mpsc::Sender<(String, String, NotificationProcessing)>);

        impl IUIAutomationNotificationEventHandler_Impl for Sink_Impl {
            fn HandleNotificationEvent(
                &self,
                _: Ref<'_, IUIAutomationElement>,
                _: NotificationKind,
                processing: NotificationProcessing,
                message: &BSTR,
                activity: &BSTR,
            ) -> ::windows::core::Result<()> {
                let _ = self
                    .0
                    .send((message.to_string(), activity.to_string(), processing));
                Ok(())
            }
        }
    }
    use sink::Sink;

    struct Apartment;

    impl Apartment {
        fn init() -> Result<Self> {
            // SAFETY: Each test thread initializes and later releases its own COM apartment.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
            Ok(Self)
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: The guard is dropped on the thread that initialized COM.
            unsafe { CoUninitialize() };
        }
    }

    fn wait_with_messages<T>(receiver: &mpsc::Receiver<T>) -> Result<T> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match receiver.try_recv() {
                Ok(value) => return Ok(value),
                Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("UIA test thread stopped"),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            ensure!(Instant::now() < deadline, "UIA test timed out");
            let mut message = MSG::default();
            loop {
                // SAFETY: message is live; only this test thread drains its queue.
                let available = unsafe {
                    PeekMessageW(std::ptr::from_mut(&mut message), None, 0, 0, PM_REMOVE)
                };
                if !available.as_bool() {
                    break;
                }
                // SAFETY: message came from PeekMessageW and remains valid for translation.
                let _ = unsafe { TranslateMessage(std::ptr::from_ref(&message)) };
                // SAFETY: message came from PeekMessageW and remains valid for dispatch.
                unsafe { DispatchMessageW(std::ptr::from_ref(&message)) };
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn assert_unavailable(provider: &IRawElementProviderSimple) {
        let expected = Some(::windows::core::HRESULT(
            UIA_E_ELEMENTNOTAVAILABLE.cast_signed(),
        ));
        // SAFETY: The caller retains the provider through the COM call.
        let options = unsafe { provider.ProviderOptions() };
        assert_eq!(options.err().map(|error| error.code()), expected);
        // SAFETY: The caller retains the provider through the COM call.
        let pattern = unsafe { provider.GetPatternProvider(UIA_InvokePatternId) };
        assert_eq!(pattern.err().map(|error| error.code()), expected);
        // SAFETY: The caller retains the provider through the COM call.
        let property = unsafe { provider.GetPropertyValue(UIA_NamePropertyId) };
        assert_eq!(property.err().map(|error| error.code()), expected);
        // SAFETY: The caller retains the provider through the COM call.
        let host = unsafe { provider.HostRawElementProvider() };
        assert_eq!(host.err().map(|error| error.code()), expected);
    }

    #[test]
    #[ignore = "requires Windows UI Automation and native hidden windows"]
    fn hidden_provider_delivers_events_and_invalidates() -> Result<()> {
        let _apartment = Apartment::init()?;
        // SAFETY: The hidden parent is created and destroyed by this test thread.
        let parent = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("GitNest UIA test"),
                WINDOW_STYLE::default(),
                0,
                0,
                100,
                30,
                None,
                None,
                None,
                None,
            )?
        };
        // SAFETY: The hidden child is owned by the live parent and this test thread.
        let child = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Notifications"),
                WS_CHILD,
                0,
                0,
                100,
                20,
                Some(parent),
                None,
                None,
                None,
            )
        } {
            Ok(child) => child,
            Err(error) => {
                // SAFETY: parent is still owned by this test thread.
                unsafe { DestroyWindow(parent)? };
                return Err(error.into());
            }
        };
        let result = (|| -> Result<()> {
            // SAFETY: This comparison control is hidden and owned by the test's parent window.
            let baseline = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("Notifications"),
                    WS_CHILD,
                    0,
                    0,
                    100,
                    20,
                    Some(parent),
                    None,
                    None,
                    None,
                )?
            };
            let announcer = Announcer::new(child)?;
            let (ready_tx, ready_rx) = mpsc::channel();
            let (event_tx, event_rx) = mpsc::channel();
            let (stop_tx, stop_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let handle = child.0.expose_provenance();
            let baseline_handle = baseline.0.expose_provenance();
            let listener = thread::spawn(move || {
                let result = (|| -> Result<()> {
                    let _apartment = Apartment::init()?;
                    // SAFETY: COM is initialized and the hidden HWND remains alive until stop.
                    let automation: IUIAutomation5 =
                        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)? };
                    // SAFETY: The hidden host remains alive until the test signals completion.
                    let element = unsafe {
                        automation.ElementFromHandle(HWND(
                            std::ptr::with_exposed_provenance_mut::<c_void>(handle),
                        ))?
                    };
                    // SAFETY: The baseline host is owned by the same live parent window.
                    let baseline = unsafe {
                        automation.ElementFromHandle(HWND(
                            std::ptr::with_exposed_provenance_mut::<c_void>(baseline_handle),
                        ))?
                    };
                    // SAFETY: The client holds the element throughout both property reads.
                    let name = unsafe { element.CurrentName()? };
                    // SAFETY: The client holds the element throughout the property read.
                    let control_type = unsafe { element.CurrentControlType()? };
                    // SAFETY: The client holds the comparison element through these reads.
                    let baseline_name = unsafe { baseline.CurrentName()? };
                    // SAFETY: The client holds the comparison element through the property read.
                    let baseline_type = unsafe { baseline.CurrentControlType()? };
                    ensure!(name == baseline_name, "host label changed");
                    ensure!(
                        control_type == baseline_type,
                        "host role changed from {baseline_type:?} to {control_type:?}"
                    );
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let is_control = unsafe { element.CurrentIsControlElement()? };
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let baseline_is_control = unsafe { baseline.CurrentIsControlElement()? };
                    ensure!(
                        is_control == baseline_is_control,
                        "host control-tree membership changed"
                    );
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let is_content = unsafe { element.CurrentIsContentElement()? };
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let baseline_is_content = unsafe { baseline.CurrentIsContentElement()? };
                    ensure!(
                        is_content == baseline_is_content,
                        "host content-tree membership changed"
                    );
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let is_focusable = unsafe { element.CurrentIsKeyboardFocusable()? };
                    // SAFETY: Both UIA elements remain alive for this comparison.
                    let baseline_is_focusable = unsafe { baseline.CurrentIsKeyboardFocusable()? };
                    ensure!(
                        is_focusable == baseline_is_focusable,
                        "host focusability changed"
                    );
                    let sink: IUIAutomationNotificationEventHandler = Sink(event_tx).into();
                    // SAFETY: All registered interfaces remain alive until removal.
                    unsafe {
                        automation.AddNotificationEventHandler(
                            &element,
                            TreeScope_Element,
                            None::<&IUIAutomationCacheRequest>,
                            &sink,
                        )?;
                    }
                    ready_tx.send(())?;
                    stop_rx.recv_timeout(Duration::from_secs(10))?;
                    // SAFETY: Remove the exact handler registered on this element.
                    unsafe { automation.RemoveNotificationEventHandler(&element, &sink)? };
                    Ok(())
                })();
                let _ = done_tx.send(result.map_err(|error| format!("{error:#}")));
            });
            let result = (|| -> Result<()> {
                wait_with_messages(&ready_rx)?;
                for (message, activity, priority, processing) in [
                    (
                        "Search complete.",
                        "gitnest.search",
                        Priority::Latest,
                        NotificationProcessing_CurrentThenMostRecent,
                    ),
                    (
                        "Repository updated.",
                        "gitnest.sync",
                        Priority::Ordered,
                        NotificationProcessing_All,
                    ),
                    (
                        "Synchronization failed.",
                        "gitnest.error",
                        Priority::Important,
                        NotificationProcessing_ImportantAll,
                    ),
                ] {
                    announcer.announce(message, activity, priority)?;
                    let received = wait_with_messages(&event_rx)?;
                    assert_eq!(
                        received,
                        (message.to_owned(), activity.to_owned(), processing)
                    );
                }
                announcer.close()?;
                assert_unavailable(&announcer.state.provider);
                Ok(())
            })();
            let _ = stop_tx.send(());
            let finished =
                wait_with_messages(&done_rx).and_then(|result| result.map_err(anyhow::Error::msg));
            listener
                .join()
                .map_err(|_| anyhow::anyhow!("UIA listener panicked"))?;
            finished?;
            result?;
            assert!(!announcer.state.alive.load(Ordering::Acquire));
            let destroyed = Announcer::new(child)?;
            // SAFETY: The test thread owns this hidden child.
            unsafe { DestroyWindow(child)? };
            assert_unavailable(&destroyed.state.provider);
            Ok(())
        })();
        // SAFETY: Destroying the parent also destroys its still-owned hidden child.
        unsafe { DestroyWindow(parent)? };
        result
    }
}
