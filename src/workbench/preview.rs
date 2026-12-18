//! Feature-gated, in-process smoke test. No debugging port, user files,
//! external site, automation plug-in or screenshot support in production.
use super::{Notice, ResultData};
use serde_json::{Value, json};
use std::{fs, io::Write, path::PathBuf};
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
    if !here.starts_with(&root)
        || !here.file_name()?.to_str()?.starts_with("ui-check-")
        || local != here.join("state")
    {
        return None;
    }
    Some(here)
}
pub fn finish(data: &Value) {
    if let Some(dir) = test_folder()
        && let Ok(mut file) = fs::File::create_new(dir.join("check.json"))
    {
        let _ = file.write_all(data.to_string().as_bytes());
    }
}
pub fn capture(
    web: &WebView,
    id: u32,
    what: &Value,
    proxy: EventLoopProxy<Notice>,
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
            let _ = proxy.send_event(Notice::Return(id, result));
            Ok(())
        }));
        web.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &done,
        )
    }
}
