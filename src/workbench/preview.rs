//! Feature-gated, in-process smoke test. No debugging port, user files,
//! external site, automation plug-in or screenshot support in production.
#[path = "../../examples/support/browser_data.rs"]
mod browser_data;
#[path = "../../examples/support/test_desktop.rs"]
mod test_desktop;

use super::{Notice, ResultData};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};
use tao::event_loop::EventLoopProxy;
use webview2_com::{
    CapturePreviewCompletedHandler,
    Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
};
use windows::{Win32::UI::Shell::SHCreateStreamOnFileEx, core::HSTRING};
use wry::{WebView, WebViewExtWindows};

pub fn test_folder() -> Option<PathBuf> {
    let here = std::env::current_dir().ok()?.canonicalize().ok()?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .canonicalize()
        .ok()?;
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .canonicalize()
        .ok()?;
    let token = here.file_name()?.to_str()?.strip_prefix("ui-check-")?;
    if here.parent()? != root
        || uuid::Uuid::parse_str(token).ok()?.simple().to_string() != token
        || local != here.join("state")
    {
        return None;
    }
    Some(here)
}
// Keep the controller outside the tao event loop. The child runs on a
// separate non-input desktop, except for the test that needs Explorer.
pub fn exercise(suite: &str, keep: bool) -> io::Result<()> {
    use taskfoot::disk::directory_id;
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::*};
    if !matches!(
        suite,
        "history"
            | "live"
            | "vault"
            | "perf"
            | "disk"
            | "cart"
            | "tray"
            | "home"
            | "starter"
            | "worktrees"
    ) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let cwd = env::current_dir()?;
    let id = directory_id(&cwd)?;
    let state = cwd.join("state");
    let state_id = directory_id(&state)?;
    let home = state.join("TaskFoot");
    if test_folder().is_none()
        || env::var_os("WEBVIEW2_USER_DATA_FOLDER").map(PathBuf::from) != Some(home.join("WebView"))
        || cwd.join("check.json").try_exists()?
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    fs::create_dir(&home)?;
    let profile = (suite != "home")
        .then(|| browser_data::Profile::new(&state))
        .transpose()?;
    let args = format!("taskfoot-gui.exe --internal-check-ui {suite}");
    let (child, _) = test_desktop::launch(
        &env::current_exe()?,
        args.as_ref(),
        &cwd,
        None,
        suite != "tray",
    )?;
    let mut code = 0;
    // SAFETY: the child owns its process handle for the entire wait.
    unsafe {
        if WaitForSingleObject(child.process, 78000) != WAIT_OBJECT_0
            || GetExitCodeProcess(child.process, &mut code) == 0
            || code != 0
        {
            return Err(io::Error::other("GUI check process failed or timed out"));
        }
    }
    child.wait_empty()?;
    drop(child);
    if directory_id(&cwd)? != id || directory_id(&state)? != state_id {
        return Err(io::Error::other("GUI check folder changed"));
    }
    let result: Value = serde_json::from_slice(&fs::read(cwd.join("check.json"))?)?;
    if !keep
        && result.get("failure").is_none()
        && result["errors"].as_array().is_some_and(Vec::is_empty)
        && result["checks"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    {
        if let Some(profile) = profile {
            profile.finish()?;
        } else if home.join("WebView").try_exists()? {
            return Err(io::Error::other("unexpected WebView profile"));
        }
    }
    Ok(())
}

pub fn finish(data: &Value) {
    if let Some(dir) = test_folder()
        && let Ok(mut file) = fs::File::create_new(dir.join("check.json"))
    {
        let _ = file.write_all(data.to_string().as_bytes());
    }
}

// A real sharing conflict introduced *after* preview, confined to the one
// synthetic cart created by check-workbench.ps1. No file data is read.
pub fn late_lock() -> Option<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    let dir = test_folder()?;
    let name = dir.file_name()?.to_str()?;
    uuid::Uuid::parse_str(name.strip_prefix("ui-check-")?).ok()?;
    let temp = std::env::temp_dir();
    if temp.file_name()? != std::ffi::OsStr::new(&format!("taskfoot-cart-{name}")) {
        return None;
    }
    let id = taskfoot::disk::directory_id(&temp).ok()?;
    let parent = taskfoot::disk::selection::directory(&temp, id).ok()?;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(parent.path().join("scratch.tmp"))
        .ok()
}
pub fn capture(
    web: &WebView,
    id: u32,
    what: &Value,
    proxy: EventLoopProxy<Notice>,
    session: uuid::Uuid,
) -> windows::core::Result<()> {
    let name = what
        .as_str()
        .filter(|n| {
            !n.is_empty()
                && n.len() < 40
                && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        .ok_or_else(windows::core::Error::empty)?;
    let path = test_folder()
        .ok_or_else(windows::core::Error::empty)?
        .join(format!("{name}.png"));
    if path.try_exists().unwrap_or(true) {
        return Err(windows::core::Error::empty());
    }
    // SAFETY: this test only writes new files in its own verified target folder.
    unsafe {
        let stream =
            SHCreateStreamOnFileEx(&HSTRING::from(path.as_os_str()), 1 | 16, 0x80, true, None)?;
        let done = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
            let result: ResultData = hr.map(|_| json!(true)).map_err(|_| "预览失败".into());
            let _ = proxy.send_event(Notice::Return(session, id, result));
            Ok(())
        }));
        web.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &done,
        )
    }
}
