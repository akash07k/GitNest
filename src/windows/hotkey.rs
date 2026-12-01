//! Owned global-hotkey registration and delivery.

use std::{
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
};

use ::windows::{
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
                RegisterHotKey, UnregisterHotKey,
            },
            WindowsAndMessaging::{
                GetForegroundWindow, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW,
                PostThreadMessageW, WM_HOTKEY, WM_QUIT,
            },
        },
    },
    core::Error,
};
use anyhow::{Context, Result, bail, ensure};

const HOTKEY_ID: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Chord {
    modifiers: HOT_KEY_MODIFIERS,
    key: u32,
}

fn chord(text: &str) -> Result<Chord> {
    gitnest::config::validate_hotkey(text)?;
    let mut modifiers = HOT_KEY_MODIFIERS::default();
    let mut key = None;
    for part in text.split('+').map(str::trim) {
        let part = part.to_ascii_uppercase();
        let modifier = match part.as_str() {
            "CTRL" | "CONTROL" => Some(MOD_CONTROL),
            "ALT" => Some(MOD_ALT),
            "SHIFT" => Some(MOD_SHIFT),
            "WIN" => Some(MOD_WIN),
            _ => None,
        };
        if let Some(modifier) = modifier {
            ensure!(
                !modifiers.contains(modifier),
                "duplicate hotkey modifier: {part}"
            );
            modifiers |= modifier;
        } else {
            ensure!(
                key.is_none(),
                "hotkey must contain exactly one ordinary key"
            );
            let code = if part.len() == 1 && part.as_bytes()[0].is_ascii_alphanumeric() {
                u32::from(part.as_bytes()[0])
            } else if let Some(number) = part.strip_prefix('F') {
                let number: u32 = number.parse().context("invalid function key")?;
                ensure!(
                    (1..=24).contains(&number) && number != 12,
                    "use F1-F24 except reserved F12"
                );
                0x70 + number - 1
            } else {
                bail!("use modifiers plus A-Z, 0-9, or F1-F24 (except F12)");
            };
            key = Some(code);
        }
    }
    ensure!(
        modifiers != HOT_KEY_MODIFIERS::default(),
        "a global hotkey needs at least one modifier"
    );
    Ok(Chord {
        modifiers: modifiers | MOD_NOREPEAT,
        key: key.context("hotkey needs an ordinary key")?,
    })
}

pub(crate) fn validate(text: &str) -> Result<()> {
    chord(text).map(|_| ())
}

pub(crate) struct Hotkey {
    id: u32,
    thread: Option<JoinHandle<()>>,
    events: Receiver<isize>,
    chord: Chord,
}

impl Hotkey {
    pub(crate) fn register(text: &str) -> Result<Self> {
        let chord = chord(text)?;
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (event_tx, events) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("gitnest-hotkey".into())
            .spawn(move || {
                let mut message = MSG::default();
                // SAFETY: The output structure is live and the call initializes this thread's queue.
                let _ = unsafe {
                    PeekMessageW(std::ptr::from_mut(&mut message), None, 0, 0, PM_NOREMOVE)
                };
                // SAFETY: The call has no pointer or ownership requirements.
                let id = unsafe { GetCurrentThreadId() };
                // SAFETY: The hotkey is registered on this thread, which owns a message queue.
                let registration =
                    unsafe { RegisterHotKey(None, HOTKEY_ID, chord.modifiers, chord.key) };
                if let Err(error) = registration {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
                if ready_tx.send(Ok(id)).is_ok() {
                    loop {
                        // SAFETY: message is live and only this thread reads its queue.
                        let result =
                            unsafe { GetMessageW(std::ptr::from_mut(&mut message), None, 0, 0) };
                        if result.0 <= 0 {
                            if result.0 < 0 {
                                log::error!("hotkey message loop failed: {}", Error::from_thread());
                            }
                            break;
                        }
                        if message.message == WM_HOTKEY {
                            // SAFETY: Reading the foreground window does not dereference its handle.
                            let foreground = unsafe { GetForegroundWindow() };
                            let Ok(address) = isize::try_from(foreground.0.addr()) else {
                                log::error!("foreground window address does not fit isize");
                                break;
                            };
                            if event_tx.send(address).is_err() {
                                break;
                            }
                        }
                    }
                }
                // SAFETY: This is the registering thread and the hotkey is uniquely owned here.
                if let Err(error) = unsafe { UnregisterHotKey(None, HOTKEY_ID) } {
                    log::error!("unregistering the hotkey failed: {error}");
                }
            })?;
        match ready_rx
            .recv()
            .context("hotkey thread stopped before registration")?
        {
            Ok(id) => Ok(Self {
                id,
                thread: Some(thread),
                events,
                chord,
            }),
            Err(error) => {
                thread
                    .join()
                    .map_err(|_| anyhow::anyhow!("hotkey thread panicked"))?;
                Err(error)
                    .with_context(|| format!("registering {text}; another application may hold it"))
            }
        }
    }

    pub(crate) fn matches(&self, text: &str) -> bool {
        chord(text).is_ok_and(|chord| chord == self.chord)
    }

    pub(crate) fn activated(&self) -> Option<isize> {
        self.events.try_iter().last()
    }

    pub(crate) fn close(mut self) -> Result<()> {
        self.stop()?;
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| anyhow::anyhow!("hotkey thread panicked"))?;
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            return Ok(());
        }
        // SAFETY: The ID came from this owned thread after its message queue was initialized.
        unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) }
            .context("stopping the hotkey listener")
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        if self.thread.is_some()
            && let Err(error) = self.stop()
        {
            log::error!("{error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_and_aliases() {
        assert_eq!(
            chord("Ctrl+Alt+G").expect("valid chord"),
            chord("alt+control+g").expect("valid aliases")
        );
        for invalid in [
            "G",
            "Ctrl",
            "Ctrl+Ctrl+G",
            "Alt+F12",
            "Ctrl+F25",
            "Ctrl+G+H",
            "Ctrl+\0",
        ] {
            assert!(chord(invalid).is_err(), "{invalid:?} must be rejected");
        }
        assert!(chord("Ctrl+Shift+F24").is_ok());
    }

    #[test]
    fn delivery_preserves_latest_foreground_snapshot() {
        let (sender, events) = mpsc::channel();
        let hotkey = Hotkey {
            id: 0,
            thread: None,
            events,
            chord: chord("Ctrl+Alt+X").expect("test chord is valid"),
        };
        sender.send(123).expect("receiver is alive");
        sender.send(456).expect("receiver is alive");
        assert_eq!(hotkey.activated(), Some(456));
        assert_eq!(hotkey.activated(), None);
    }

    #[test]
    #[ignore = "requires an available global hotkey in a Windows session"]
    fn registration_releases_ownership() {
        let text = "Ctrl+Alt+Shift+F24";
        let first = Hotkey::register(text).expect("test hotkey must be available");
        // SAFETY: The test owns this listener and initialized message queue.
        unsafe { PostThreadMessageW(first.id, WM_HOTKEY, WPARAM(1), LPARAM(0)) }
            .expect("the owned listener must accept a hotkey message");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while first.activated().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "hotkey activation must reach the GUI channel"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            Hotkey::register(text).is_err(),
            "the same chord must not have two owners"
        );
        first.close().expect("the owner must unregister its hotkey");
        let second = Hotkey::register(text).expect("closing must release the chord");
        second.close().expect("the replacement owner must close");
    }
}
