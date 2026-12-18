//! Compiled only for the isolated native UI smoke test. Live process names
//! never reach the image encoder. It only sees the fixed example below.
use super::*;
use crate::{monitor::Reading, preview};
use std::{
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
};
use tao::event_loop::EventLoopProxy;
use windows_sys::Win32::Graphics::{
    Gdi::*,
    GdiPlus::{
        GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GdiplusShutdown,
        GdiplusStartup, GdiplusStartupInput,
    },
};

type Test<T = ()> = Result<T, &'static str>;

pub(super) struct Check {
    pub(super) stage: u8,
    proxy: EventLoopProxy<Notice>,
    checks: Vec<&'static str>,
}
impl Check {
    pub(super) fn new(timeout: EventLoopProxy<Notice>) -> Self {
        let proxy = timeout.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(35));
            let _ = timeout.send_event(Notice::TestDeadline);
        });
        Self {
            stage: 0,
            checks: vec![],
            proxy,
        }
    }
    pub(super) fn advance(&mut self, home: &mut Home, flow: &mut ControlFlow) -> bool {
        let result = self.inspect(home);
        if matches!(result, Ok(false)) {
            return false;
        }
        let errors = result.err().into_iter().collect::<Vec<_>>();
        preview::finish(&json!({"checks":self.checks,"errors":errors,"stage":self.stage}));
        *flow = ControlFlow::Exit;
        true
    }
    fn inspect(&mut self, home: &mut Home) -> Test<bool> {
        if home.ui.failure.is_some() {
            return Err("Unexpected error on the native page");
        }
        if home.ui.reading.is_some() {
            return Ok(false);
        }
        match self.stage {
            0 => {
                if home.ui.live.recent.len() < 2 {
                    return Ok(false);
                }
                self.checks.push("two live system samples");
                let root = preview::test_folder().ok_or("native test root")?;
                let dir = std::env::temp_dir();
                if dir.canonicalize().ok() != Some(root.join("scratch"))
                    || taskfoot::disk::directory_id(&dir).is_err()
                {
                    return Err("scratch location");
                }
                click(home, Action::Pause)?;
                if home.sampling() {
                    return Err("motion while paused");
                }
                self.checks.push("pause");
                let mut sample = example(home.window);
                frame(&mut sample, 990, 704, 1.5, "home")?;
                sample.dark = true;
                frame(&mut sample, 800, 560, 1., "home-small")?;
                sample.page = Page::Help;
                frame(&mut sample, 800, 560, 1.25, "home-help")?;
                sample.page = Page::Overview;
                if sample.open(Full::Launch)["entry"] != "launch"
                    || sample.open(Full::Search)["entry"] != "palette"
                {
                    return Err("wrong command shortcut");
                }
                self.checks.extend([
                    "home 150%",
                    "small dark 100%",
                    "guide 125%",
                    "launch and search links",
                ]);
                if sample.live.apps.is_empty() || sample.live.wave("Orca").count() != 31 {
                    return Err("60 s window");
                }
                home.ui.live = sample.live;
                home.ui.live.paused = true;
                home.window.request_redraw();
            }
            1 => {
                click(home, Action::Filter(model::Filter::Ai))?;
            }
            2 => {
                if home.ui.row_count != 2 {
                    return Err("AI filter should show only two groups");
                }
                self.checks.push("native AI filter");
                click(home, Action::Group("Orca".to_string()))?;
                if home.ui.live.children().len() != 3 {
                    return Err("Drill-down count");
                }
                self.checks.push("member list");
            }
            3 => {
                click(home, Action::Back)?;
                home.action(Action::Help);
            }
            4 => {
                if home.ui.page != Page::Help {
                    return Err("guide");
                }
                click(home, Action::Temp)?;
            }
            5 => {
                let f = home.ui.folder.as_ref().ok_or("no inventory")?;
                if !f
                    .items
                    .space
                    .iter()
                    .any(|row| row.path == "test.db" && row.protected_bytes() > 0)
                    || f.items.entries_seen < 11
                {
                    return Err("temp scan or protection missing");
                }
                let pos = f
                    .items
                    .space
                    .iter()
                    .position(|r| r.path == "build")
                    .ok_or("missing folder")?;
                if home.ui.open(Full::Current)["page"] != "disk" {
                    return Err("wrong drill-down destination");
                }
                self.checks.extend([
                    "guide button",
                    "synthetic temp",
                    "protected file",
                    "disk view link",
                ]);
                click(home, Action::Child(pos))?;
            }
            6 => {
                if home.ui.trail.len() != 1
                    || !home
                        .ui
                        .folder
                        .as_ref()
                        .is_some_and(|d| d.place.0.ends_with("build"))
                {
                    return Err("wrong child");
                }
                self.checks.push("open pinned child");
                click(home, Action::Back)?;
            }
            7 => {
                if !home.ui.trail.is_empty()
                    || home
                        .ui
                        .folder
                        .as_ref()
                        .is_none_or(|d| d.place.0 != std::env::temp_dir())
                {
                    return Err("return to parent");
                }
                self.checks.push("return to pinned parent");
                home.action(Action::History);
            }
            8 => {
                if !home.ui.loaded
                    || !home.ui.tasks.is_empty()
                    || home.ui.open(Full::Current)["mode"] != "activity"
                {
                    return Err("empty history or timeline shortcut");
                }
                self.checks.push("empty local history and timeline");
                click(home, Action::Home)?;
            }
            _ => {
                click(home, Action::Pause)?;
                if !home.sampling() {
                    return Err("resume");
                }
                self.checks.push("resume without web engine");
                return Ok(true);
            }
        }
        self.stage += 1;
        let _ = self.proxy.send_event(Notice::TestPaint);
        Ok(false)
    }
}

fn click(home: &mut Home, action: Action) -> Test {
    let [x, y, w, h] = home
        .ui
        .hits
        .iter()
        .find(|h| h.1 == action)
        .ok_or("missing button")?
        .0;
    if home.ui.at((x + w / 2., y + h / 2.)).as_ref() != Some(&action) {
        return Err("wrong hit area");
    }
    if home.action(action).is_some() {
        return Err("unexpected workspace");
    }
    Ok(())
}

fn example(window: &Window) -> State {
    let mut state = State::new(&json!({"theme":"light"}), window);
    let now = Instant::now();
    for step in 0..=30usize {
        let mut rows = vec![];
        for (i, (label, group, n, base, load)) in [
            ("Orca", "ai", 3, 1875, 4.3),
            ("Code", "editor", 5, 1290, 2.5),
            ("node", "node", 4, 825, 6.8),
            ("Codex", "ai", 2, 508, 0.6),
            ("rustc", "rust", 2, 421, 8.2),
            ("python", "python", 1, 276, 1.5),
            ("cargo", "rust", 1, 119, 0.2),
            ("git", "tools", 1, 51, 0.1),
        ]
        .into_iter()
        .enumerate()
        {
            let bytes = |k: usize| {
                let wobble = (k as f32 * 0.5 + i as f32).sin() * 0.031
                    + ((k * 7 + i * 31) % 15) as f32 * 0.001;
                let trend = match i {
                    0 | 2 => 0.004,
                    1 => -0.002,
                    _ => 0.,
                };
                ((base as f32 * 1048576.) * (1. + wobble + k as f32 * trend) / n as f32) as u64
            };
            for j in 0..n {
                rows.push(Reading {
                    name: format!("{label}.exe"),
                    group,
                    pid: 1230 + i as u32 * 100 + j,
                    parent: None,
                    started: 100,
                    bytes: bytes(step),
                    cpu: Some(load / n as f32),
                    delta: step
                        .checked_sub(1)
                        .map(|s| i128::from(bytes(step)) - i128::from(bytes(s))),
                });
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.bytes));
        let s = Snapshot {
            skipped: 0,
            count: rows.len(),
            sum: rows.iter().map(|r| r.bytes as u128).sum(),
            rows,
            total: 16 << 30,
            used: (9460 + 17 * step as u64 + (89. * (step as f32 * 0.8).sin() + 89.) as u64) << 20,
            cpu: Some(26. + ((step * 73) % 19) as f32 / 1.9),
            cores: 16,
        };
        state
            .live
            .sample(s, now - Duration::from_secs((30 - step) as u64 * 2));
    }
    state
}

fn frame(state: &mut State, w: u32, h: u32, scale: f32, name: &str) -> Test {
    let width = (w as f32 * scale) as u32;
    let height = (h as f32 * scale) as u32;
    let dir = preview::test_folder().ok_or("image folder")?;
    let file = dir.join(format!("{name}.png"));
    if file.try_exists().unwrap_or(true) {
        return Err("image already present");
    }
    let path = file
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut canvas = Canvas::offscreen().map_err(|_| "cannot create test render target")?;
    // SAFETY: a fresh compatible bitmap is selected only into the memory DC.
    // Nothing is copied from the screen. Undo selection before PNG encoding.
    let saved = unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err("no display context");
        }
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width as i32, height as i32);
        ReleaseDC(null_mut(), screen);
        let mut ok = false;
        if !dc.is_null() && !bitmap.is_null() {
            let old = SelectObject(dc, bitmap);
            let rendered = canvas.frame(
                windows::Win32::Graphics::Gdi::HDC(dc),
                width,
                height,
                scale,
                |c, w, h| view::draw(c, state, w, h),
            );
            drop(canvas);
            SelectObject(dc, old);
            if rendered.is_ok() {
                let mut token = 0;
                let init = GdiplusStartupInput {
                    GdiplusVersion: 1,
                    ..Default::default()
                };
                if GdiplusStartup(&mut token, &init, null_mut()) == 0 {
                    let mut image = null_mut();
                    let png =
                        windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
                    if GdipCreateBitmapFromHBITMAP(bitmap, null_mut(), &mut image) == 0 {
                        ok = GdipSaveImageToFile(image.cast(), path.as_ptr(), &png, null()) == 0;
                        GdipDisposeImage(image.cast());
                    }
                    GdiplusShutdown(token)
                }
            }
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        ok
    };
    if !saved {
        return Err("drawing or PNG encoding failed");
    }
    for Hit([x, y, a, b], act) in &state.hits {
        if *x < 0.
            || *y < 0.
            || x + a > w as f32 + 0.5
            || y + b > h as f32 + 0.5
            || state.at((x + a / 2., y + b / 2.)).as_ref() != Some(act)
        {
            return Err("overlapping or clipped action");
        }
    }
    Ok(())
}
