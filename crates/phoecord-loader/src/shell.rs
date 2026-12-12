//! Handing a link to Windows (the browser, or an app's scheme): what the profile's buttons and the
//! plugins' menu entries open, in the client (an in-process launch) and in `phoecord.exe` (the
//! proxy transport, through the `player` feature).

use crate::ui::clipboard::{copy_text, paste_text};

/// Sets what plugins' menu entries do outside the client: open links and apps, copy texts, save
/// files and play videos. Called by whichever process runs the plugins: the DLL on an in-process
/// launch, `phoecord launch` on the proxy transport.
pub fn register_outside() {
    // ViewIcons' menu entries open their picture in the browser, as the profile's buttons do.
    phoecord_plugins::view_icons::set_opener(open_url);
    // The 2.4.14 entries: links open in the browser, texts go to the clipboard.
    phoecord_plugins::outside::set_opener(open_url);
    phoecord_plugins::outside::set_copier(copy_text);
    // P.42: QuickMention's mention goes into the message box, when the client is in front.
    phoecord_plugins::outside::set_paster(paste_text);
    // P.54: OpenInApp's app links go through an opener of their own, so the shared one keeps to
    // `https`.
    phoecord_plugins::outside::set_app_opener(open_app_url);
    // P.49: DirectFileDownload saves attachments to the Downloads folder.
    phoecord_plugins::outside::set_downloader(crate::download::start);
    // 2.3.18: PictureInPicture plays a video in a window of PhoeCord's own.
    phoecord_plugins::outside::set_player(crate::video_window::open);
}

/// Whether `url` has no spaces or control characters.
fn plain(url: &str) -> bool {
    !url.chars().any(|c| c.is_control() || c == ' ')
}

/// Whether [`open_url`] opens `url`: an `https` link without spaces or control characters.
pub fn may_open(url: &str) -> bool {
    url.starts_with("https://") && plain(url)
}

/// Whether [`open_app_url`] opens `url`: an app's link of one of OpenInApp's schemes (P.54:
/// `spotify:`, `steam:`, `com.epicgames.launcher:`, `tidal:`, `itunes:`), without spaces or
/// control characters.
pub fn may_open_app(url: &str) -> bool {
    phoecord_plugins::open_in_app::APP_SCHEMES
        .iter()
        .any(|s| url.len() > s.len() && url[..s.len()].eq_ignore_ascii_case(s))
        && plain(url)
}

/// Opens `url` in the default browser: what [`may_open`] lets through only (a picture of
/// Discord's CDN, as ViewIcons gives them, a page). `false` when refused.
pub fn open_url(url: &str) -> bool {
    may_open(url) && shell_open(url)
}

/// Opens an app's link in its app (OpenInApp's opener only): what [`may_open_app`] lets through
/// only. `false` when refused.
pub fn open_app_url(url: &str) -> bool {
    may_open_app(url) && shell_open(url)
}

/// Hands `url` to the shell; `false` when it failed.
fn shell_open(url: &str) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, target) = (wide("open"), wide(url));
        // SAFETY: both strings are NUL-terminated and live through the call; no window owns it.
        let done = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        done as usize > 32
    }
    // Linux (3.4.4): the desktop's opener, `xdg-open`, which hands the link to the default
    // browser or app and returns at once.
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = url;
        false
    }
}
