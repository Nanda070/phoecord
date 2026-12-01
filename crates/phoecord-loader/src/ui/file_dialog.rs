//! Windows' open and save dialogs for the pages of PhoeCord's settings section (task 2.3.24):
//! the same dialog 2.3.3's install picks a package with. `comdlg32` is loaded from `System32` at
//! the first use only: the loader sideloads as a system DLL and must not add imports. Both calls
//! block until the user answers, so call them on a thread of PhoeCord's, never the client's UI
//! thread.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};

type FileDialogFn = unsafe extern "system" fn(*mut OPENFILENAMEW) -> i32;

/// What a dialog offers: a name and its patterns, such as `("CSS theme", "*.css")`.
pub type Kind<'a> = (&'a str, &'a str);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The existing file the user picks, `None` on cancel.
pub fn open(title: &str, kind: Kind<'_>) -> Option<PathBuf> {
    show(
        "GetOpenFileNameW\0",
        title,
        kind,
        "",
        None,
        OFN_FILEMUSTEXIST,
    )
}

/// Where the user wants a new file, offering `name`; `extension` (without the dot) is added to a
/// name typed without one. Windows asks before an existing file is picked. `None` on cancel.
pub fn save(title: &str, kind: Kind<'_>, name: &str, extension: &str) -> Option<PathBuf> {
    show(
        "GetSaveFileNameW\0",
        title,
        kind,
        name,
        Some(extension),
        OFN_OVERWRITEPROMPT,
    )
}

fn show(
    function: &'static str,
    title: &str,
    (kind, patterns): Kind<'_>,
    name: &str,
    extension: Option<&str>,
    flags: u32,
) -> Option<PathBuf> {
    let library = wide("comdlg32.dll");
    // SAFETY: both strings are NUL-terminated; the library is taken from `System32` only and
    // stays loaded.
    let address = unsafe {
        let module = LoadLibraryExW(
            library.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return None;
        }
        GetProcAddress(module, function.as_ptr())?
    };
    // SAFETY: `GetOpenFileNameW` and `GetSaveFileNameW` both have this signature.
    let dialog: FileDialogFn = unsafe { std::mem::transmute(address) };
    let title = wide(title);
    // Pairs of a name and its patterns, each NUL-terminated, then one more NUL.
    let filter = wide(&format!("{kind}\0{patterns}\0"));
    let extension = extension.map(wide);
    let mut file = vec![0u16; 32 * 1024];
    for (to, from) in file.iter_mut().zip(name.encode_utf16().take(255)) {
        *to = from;
    }
    // SAFETY: this thread is PhoeCord's own; the dialog's shell parts want an apartment. A
    // failure only means one was set already.
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    // SAFETY: an all-zero `OPENFILENAMEW` is its empty form.
    let mut ask: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ask.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ask.lpstrTitle = title.as_ptr();
    ask.lpstrFilter = filter.as_ptr();
    ask.lpstrFile = file.as_mut_ptr();
    ask.nMaxFile = file.len() as u32;
    if let Some(e) = &extension {
        ask.lpstrDefExt = e.as_ptr();
    }
    ask.Flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | flags;
    // SAFETY: every pointer in `ask` is to a buffer that outlives the call, of the length
    // given.
    if unsafe { dialog(&mut ask) } == 0 {
        return None;
    }
    let len = file.iter().position(|c| *c == 0)?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(&file[..len])))
}
