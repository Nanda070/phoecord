//! The Windows clipboard, for the texts plugins' menu entries copy (task 2.4.14: CopyUserURLs,
//! BetterRoleContext), and the paste into the client's message box (GifPaste; QuickMention,
//! P.42). `user32` is already imported by the loader; nothing is loaded for it.

/// Puts `text` on the clipboard as Unicode text. `false` when the clipboard is held by another
/// window or the copy failed; elsewhere than on Windows, always `false`.
pub fn copy_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        windows::copy(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

/// Puts `text` in the client's message box: on the clipboard, then Ctrl+V to the client after
/// [`SETTLE`], once a menu or picker that had the keyboard has closed. Only while a window of this
/// process is in front (the client, on an in-process launch): `false` otherwise, before anything
/// is copied, and when the copy failed. The text stays on the clipboard. Elsewhere than on
/// Windows, always `false`.
pub fn paste_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        windows::ours() && windows::copy(text) && windows::paste_later()
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

/// How long [`paste_text`] waits before Ctrl+V: a menu or the GIF picker has closed and given the
/// message box the keyboard back by then.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    const V: u16 = 0x56;

    /// Whether the window in front belongs to this process.
    pub fn ours() -> bool {
        let mut owner = 0;
        // SAFETY: both calls only read; `owner` outlives the second.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut owner);
            owner == GetCurrentProcessId()
        }
    }

    fn key(vk: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Ctrl+V after [`super::SETTLE`] on a thread of its own, only if a window of this process is
    /// still in front then. `true` once the thread is started.
    pub fn paste_later() -> bool {
        std::thread::Builder::new()
            .name("phoecord-paste".into())
            .spawn(|| {
                std::thread::sleep(super::SETTLE);
                if !ours() {
                    return;
                }
                let keys = [
                    key(VK_CONTROL, 0),
                    key(V, 0),
                    key(V, KEYEVENTF_KEYUP),
                    key(VK_CONTROL, KEYEVENTF_KEYUP),
                ];
                // SAFETY: four initialised keyboard inputs of the size given.
                unsafe {
                    SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32);
                }
            })
            .is_ok()
    }

    use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };

    /// `CF_UNICODETEXT`.
    const UNICODE_TEXT: u32 = 13;

    pub fn copy(text: &str) -> bool {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let bytes = wide.len() * 2;
        // SAFETY: the clipboard is opened without an owner window and closed on every path; the
        // block is allocated, filled within its `bytes` and unlocked before it is handed over, and
        // freed only when the clipboard did not take it.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return false;
            }
            let done = 'copy: {
                if EmptyClipboard() == 0 {
                    break 'copy false;
                }
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes);
                if block.is_null() {
                    break 'copy false;
                }
                let at = GlobalLock(block) as *mut u16;
                if at.is_null() {
                    GlobalFree(block);
                    break 'copy false;
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), at, wide.len());
                GlobalUnlock(block);
                if SetClipboardData(UNICODE_TEXT, block as HANDLE).is_null() {
                    GlobalFree(block);
                    break 'copy false;
                }
                true
            };
            CloseClipboard();
            done
        }
    }
}
