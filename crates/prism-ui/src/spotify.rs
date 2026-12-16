//! The Spotify desktop app, read and steered through its main window: the
//! title is "Artist - Track" while it plays and "Spotify …" while it is paused,
//! and the window takes the media `WM_APPCOMMAND`s. No account, no Web API.

use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, PostMessageW,
        WM_APPCOMMAND,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Closed,
    Paused,
    Playing { artist: String, track: String },
}

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Previous,
    PlayPause,
    Next,
}

pub(crate) fn state() -> State {
    main_window().map_or(State::Closed, |(_, title)| parse(&title))
}

pub(crate) fn send(command: Command) {
    // APPCOMMAND_MEDIA_PREVIOUSTRACK, _PLAY_PAUSE, _NEXTTRACK.
    let code: isize = match command {
        Command::Previous => 12,
        Command::PlayPause => 14,
        Command::Next => 11,
    };
    if let Some((hwnd, _)) = main_window() {
        unsafe { PostMessageW(hwnd, WM_APPCOMMAND, hwnd as usize, code << 16) };
    }
}

fn parse(title: &str) -> State {
    if title == "Spotify" || title.starts_with("Spotify ") {
        return State::Paused;
    }
    match title.split_once(" - ") {
        Some((artist, track)) => State::Playing { artist: artist.into(), track: track.into() },
        None => State::Playing { artist: String::new(), track: title.into() },
    }
}

/// Spotify's titled CEF window (class `Chrome_WidgetWin_0`, `_1` in newer builds) in a `Spotify.exe`.
fn main_window() -> Option<(HWND, String)> {
    unsafe extern "system" fn visit(hwnd: HWND, found: LPARAM) -> i32 {
        let found = unsafe { &mut *(found as *mut Option<(HWND, String)>) };
        let mut class = [0u16; 32];
        let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
        if !String::from_utf16_lossy(&class[..len.max(0) as usize]).starts_with("Chrome_WidgetWin_") {
            return 1;
        }
        let mut title = [0u16; 512];
        let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        if len <= 0 || !is_spotify(hwnd) {
            return 1;
        }
        *found = Some((hwnd, String::from_utf16_lossy(&title[..len as usize])));
        0
    }
    let mut found = None;
    unsafe { EnumWindows(Some(visit), &mut found as *mut _ as LPARAM) };
    found
}

fn is_spotify(hwnd: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    let mut path = [0u16; 512];
    let mut len = path.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) } != 0;
    unsafe { CloseHandle(process) };
    ok && String::from_utf16_lossy(&path[..len as usize]).to_lowercase().ends_with("\\spotify.exe")
}

#[test]
fn titles_tell_playing_from_paused() {
    assert_eq!(parse("Spotify Premium"), State::Paused);
    assert_eq!(parse("Spotify"), State::Paused);
    assert_eq!(
        parse("Daft Punk - One More Time - Radio Edit"),
        State::Playing { artist: "Daft Punk".into(), track: "One More Time - Radio Edit".into() }
    );
    assert_eq!(parse("Подкаст"), State::Playing { artist: String::new(), track: "Подкаст".into() });
}
