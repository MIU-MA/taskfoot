//! Windows landing page. No WebView, browser profile or mutation API here.
mod drops;
#[cfg(feature = "workbench-check")]
mod inspection;
mod model;
mod paint;
mod view;
mod worker;

use super::{Notice, monitor::Snapshot, startup, tray};
use model::{Folder, Live, Place, Receipt};
use paint::{Box2, Canvas, contains};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tao::{
    event::{ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState},
    platform::run_return::EventLoopExtRunReturn,
    window::{CursorIcon, Window},
};
use taskfoot::{contracts::DirectoryId, disk::Progress};
use uuid::Uuid;
use worker::Job;

enum Reply {
    Process(Snapshot),
    Disk(Box<Folder>),
    Tasks(Vec<Receipt>),
    Drop(PathBuf),
}
pub(super) struct Mail {
    token: Uuid,
    result: Result<Reply, String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Overview,
    Disk,
    History,
    Help,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Full {
    Current,
    Live,
    Scan,
    Bills,
    Vault,
    Launch,
    Search,
    Task(Uuid),
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Open(Full),
    Pause,
    Group(String),
    Filter(model::Filter),
    Sort(bool),
    Home,
    Back,
    Refresh,
    Dismiss,
    History,
    Help,
    Temp,
    Choose,
    Child(usize),
    Reveal(usize),
    Page(i32),
    Theme,
    Tray,
    Expand,
    Park,
}
struct Hit(Box2, Action);
struct Capture {
    folder: PathBuf,
    trail: Vec<Place>,
    progress: Arc<Progress>,
}
struct State {
    page: Page,
    theme: String,
    dark: bool,
    compact: bool,
    tray: bool,
    live: Live,
    folder: Option<Box<Folder>>,
    trail: Vec<Place>,
    tasks: Vec<Receipt>,
    loaded: bool,
    busy: Option<Capture>,
    failure: Option<String>,
    reading: Option<Uuid>,
    offset: usize,
    page_len: usize,
    row_count: usize,
    hits: Vec<Hit>,
    hover: Option<Action>,
    focus: Option<Action>,
    pressed: Option<Action>,
}
impl State {
    fn new(boot: &Value, window: &Window) -> Self {
        let theme = boot["theme"].as_str().unwrap_or("auto").to_owned();
        let dark = if theme == "auto" {
            window.theme() == tao::window::Theme::Dark
        } else {
            theme == "dark"
        };
        Self {
            page: Page::Overview,
            theme,
            dark,
            compact: false,
            tray: false,
            live: Live::default(),
            folder: None,
            trail: vec![],
            tasks: vec![],
            loaded: false,
            busy: None,
            failure: (boot["web_error"] == true).then(|| {
                "未能打开完整工作台，请检查系统 WebView2。仍可在首页查看进程和文件。".into()
            }),
            reading: None,
            offset: 0,
            page_len: 1,
            row_count: 0,
            hits: vec![],
            hover: None,
            focus: None,
            pressed: None,
        }
    }
    fn at(&self, point: (f32, f32)) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|h| contains(h.0, point))
            .map(|h| h.1.clone())
    }
    fn step(&mut self, backwards: bool) {
        if self.hits.is_empty() {
            return;
        }
        let current = self
            .hits
            .iter()
            .position(|hit| Some(&hit.1) == self.focus.as_ref());
        let n = self.hits.len();
        let index = if backwards {
            (current.unwrap_or(0) + n - 1) % n
        } else {
            current.map_or(0, |i| (i + 1) % n)
        };
        self.focus = Some(self.hits[index].1.clone());
    }
    fn reset_view(&mut self) {
        self.offset = 0;
        self.hover = None;
        self.pressed = None;
        self.focus = None;
        self.failure = None;
        self.hits.clear();
    }
    fn stop_scan(&mut self) {
        if let Some(task) = self.busy.take() {
            task.progress.cancel();
        }
    }
    fn scrolling(&mut self, shift: i32) {
        let step = self.page_len.max(1);
        let end = self.row_count.saturating_sub(1) / step * step;
        self.offset = self
            .offset
            .saturating_add_signed(shift as isize * step as isize)
            .min(end);
        self.pressed = None;
        self.hover = None;
        self.focus = None;
    }
    fn open(&self, target: Full) -> Value {
        let mut v = startup(&[]).unwrap();
        v["lite"] = json!(false);
        v["legacyHome"] = json!(true);
        v["theme"] = json!(self.theme);
        v["tray"] = json!(self.tray);
        let target = if target == Full::Current {
            match self.page {
                Page::Disk => Full::Scan,
                Page::History => Full::Bills,
                _ => Full::Live,
            }
        } else {
            target
        };
        match target {
            Full::Scan => {
                v["page"] = json!("disk");
                if self.page == Page::Disk
                    && let Some(f) = &self.folder
                {
                    v["path"] = json!(f.place.0);
                }
            }
            Full::Bills => {
                v["page"] = json!("history");
                v["mode"] = json!("activity");
            }
            Full::Task(id) => {
                v["page"] = json!("history");
                v["run"] = json!(id);
            }
            Full::Vault => v["page"] = json!("vault"),
            Full::Launch => v["entry"] = json!("launch"),
            Full::Search => v["entry"] = json!("palette"),
            Full::Live | Full::Current => {}
        }
        v
    }
}
struct Home<'a> {
    ui: State,
    window: &'a Window,
    tx: mpsc::SyncSender<Job>,
    tray: tray::Tray,
    due: Instant,
    active: bool,
    sample: Option<Uuid>,
    drop_id: Uuid,
    wheel: f64,
}
impl Home<'_> {
    fn title(&self) {
        let name = match self.ui.page {
            _ if self.ui.compact => "资源概况",
            Page::Overview => "轻量首页",
            Page::Disk if self.ui.busy.is_some() => "正在只读盘点",
            Page::Disk if self.ui.folder.is_none() => "盘点未完成",
            Page::Disk => "轻量盘点",
            Page::History => "最近任务",
            Page::Help => "快速上手",
        };
        self.window.set_title(&format!("TaskFoot · {name}"))
    }
    fn pause(&mut self) {
        if !self.ui.live.paused {
            self.ui.live.gap();
        }
        self.sample = None;
        let _ = self.tx.try_send(Job::Reset);
    }
    fn sampling(&self) -> bool {
        self.active && (self.ui.compact || (self.ui.page == Page::Overview && !self.ui.live.paused))
    }
    fn tick(&mut self) -> Option<Instant> {
        let now = Instant::now();
        if !self.active {
            return None;
        }
        if self.sampling() && self.sample.is_none() {
            if now >= self.due {
                let token = Uuid::new_v4();
                if self.tx.try_send(Job::Sample(token)).is_ok() {
                    self.sample = Some(token)
                }
                self.due = now + Duration::from_secs(2);
            }
            return Some(self.due);
        }
        if self.ui.busy.is_some() && !self.ui.compact {
            if now >= self.due {
                self.window.request_redraw();
                self.due = now + Duration::from_millis(400);
            }
            return Some(self.due);
        }
        None
    }
    fn show(&mut self, page: Page) {
        self.ui.stop_scan();
        self.ui.reading = None;
        if self.ui.page == Page::Overview && page != Page::Overview {
            self.pause()
        }
        self.ui.page = page;
        self.ui.reset_view();
        self.ui.live.picked = None;
        self.due = Instant::now();
        self.title();
    }
    fn folder(&mut self, path: PathBuf, expected: Option<DirectoryId>, trail: Vec<Place>) {
        self.show(Page::Disk);
        if expected.is_none() {
            self.ui.folder = None;
            self.ui.trail.clear();
        }
        let p = Arc::new(Progress::default());
        let token = Uuid::new_v4();
        if self
            .tx
            .try_send(Job::Scan(token, path.clone(), expected, p.clone()))
            .is_err()
        {
            self.ui.failure = Some("上一次操作还在收尾，请稍后重试".into());
            return;
        }
        self.ui.busy = Some(Capture {
            folder: path,
            trail,
            progress: p,
        });
        self.ui.reading = Some(token);
        self.title();
    }
    fn history(&mut self) {
        self.show(Page::History);
        self.ui.tasks.clear();
        self.ui.loaded = false;
        let token = Uuid::new_v4();
        if self.tx.try_send(Job::Recent(token)).is_ok() {
            self.ui.reading = Some(token)
        } else {
            self.ui.failure = Some("请稍后再试".into());
        }
    }
    fn receive(&mut self, reply: Mail) {
        let Mail { token, result } = reply;
        if self.drop_id == token {
            if let Ok(Reply::Drop(path)) = result
                && !self.ui.compact
            {
                self.folder(path, None, vec![])
            }
        } else if self.sample == Some(token) {
            self.sample = None;
            if self.sampling() {
                match result {
                    Ok(Reply::Process(data)) => self.ui.live.sample(data, Instant::now()),
                    Err(e) => self.ui.failure = Some(e),
                    _ => {}
                }
            }
        } else if self.ui.reading == Some(token) {
            self.ui.reading = None;
            let pending = self.ui.busy.take();
            match result {
                Ok(Reply::Tasks(tasks)) => {
                    self.ui.tasks = tasks;
                    self.ui.loaded = true;
                }
                Ok(Reply::Disk(folder)) => {
                    if let Some(job) = pending {
                        self.ui.folder = Some(folder);
                        self.ui.trail = job.trail;
                    }
                }
                Err(e) => {
                    self.ui.failure = Some(e);
                    if pending.is_some() {
                        self.ui.folder = None;
                        self.ui.trail.clear();
                    }
                }
                _ => {}
            }
            self.title()
        } else {
            return;
        }
        if self.active {
            self.window.request_redraw()
        }
    }
    fn back(&mut self) {
        if self.ui.compact {
            self.activate(tray::Action::Full);
        } else if self.ui.busy.is_some() {
            self.ui.stop_scan();
            self.ui.reading = None;
            if self.ui.folder.is_none() {
                self.show(Page::Overview)
            } else {
                self.title()
            }
        } else if self.ui.page == Page::Disk && !self.ui.trail.is_empty() {
            let mut trail = self.ui.trail.clone();
            let Place(path, id) = trail.pop().unwrap();
            self.folder(path, Some(id), trail);
        } else {
            self.show(Page::Overview)
        }
    }
    fn refresh(&mut self) {
        match self.ui.page {
            Page::History => self.history(),
            Page::Disk => {
                if let Some(cur) = &self.ui.folder {
                    self.folder(
                        cur.place.0.clone(),
                        Some(cur.place.1),
                        self.ui.trail.clone(),
                    )
                }
            }
            Page::Overview => {
                if self.ui.live.paused {
                    self.ui.live.gap();
                }
                self.ui.live.paused = false;
                self.ui.failure = None;
                self.due = Instant::now();
            }
            Page::Help => {}
        }
    }
    fn activate(&mut self, how: tray::Action) {
        if self.tray.activate(self.window, how) {
            self.ui.compact = self.tray.compact();
            self.ui.tray = self.tray.enabled();
            self.active = true;
            self.pause();
            self.ui.reset_view();
            self.due = Instant::now();
            self.title();
            self.window.request_redraw()
        }
    }
    fn action(&mut self, act: Action) -> Option<Value> {
        self.ui.failure = None;
        match act {
            Action::Open(to) => {
                if self.ui.busy.is_some() {
                    self.ui.failure = Some("请等盘点完成，或先停止本次盘点".into());
                } else {
                    return Some(self.ui.open(to));
                }
            }
            Action::Pause => {
                self.ui.live.paused = !self.ui.live.paused;
                if self.ui.live.paused {
                    self.pause()
                } else {
                    self.ui.live.gap();
                    self.due = Instant::now()
                }
            }
            Action::Home => self.show(Page::Overview),
            Action::Back => self.back(),
            Action::Temp => self.folder(std::env::temp_dir(), None, vec![]),
            Action::Choose => {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_parent(self.window)
                    .set_title("选择要只读盘点的文件夹")
                    .pick_folder()
                {
                    self.folder(dir, None, vec![])
                }
            }
            Action::Child(i) => {
                if let Some(current) = &self.ui.folder
                    && let Some(Place(path, id)) = current.child(i)
                {
                    let mut trail = self.ui.trail.clone();
                    trail.push(current.place.clone());
                    self.folder(path, Some(id), trail);
                }
            }
            Action::Reveal(i) => {
                if let Some(current) = &self.ui.folder
                    && let Err(e) = current.reveal(i)
                {
                    self.ui.failure = Some(e);
                }
            }
            Action::History => self.history(),
            Action::Help => self.show(Page::Help),
            Action::Refresh => self.refresh(),
            Action::Dismiss => {}
            Action::Group(name) => {
                self.ui.live.picked = Some(name);
                self.ui.reset_view();
            }
            Action::Filter(filter) => {
                self.ui.live.filter = filter;
                self.ui.reset_view();
            }
            Action::Sort(cpu) => {
                self.ui.live.cpu_first = cpu;
                self.ui.live.sort();
                self.ui.reset_view();
            }
            Action::Page(by) => self.ui.scrolling(by),
            Action::Theme => {
                self.ui.dark = !self.ui.dark;
                self.ui.theme = if self.ui.dark { "dark" } else { "light" }.into();
                self.window.set_theme(Some(if self.ui.dark {
                    tao::window::Theme::Dark
                } else {
                    tao::window::Theme::Light
                }));
            }
            Action::Tray => match self.tray.set(self.window, !self.ui.tray) {
                Ok(v) => self.ui.tray = v,
                Err(msg) => self.ui.failure = Some(msg),
            },
            Action::Park => self.window.set_minimized(true),
            Action::Expand => self.activate(tray::Action::Full),
        }
        self.window.request_redraw();
        None
    }
    fn scroll(&mut self, delta: MouseScrollDelta) {
        if self.ui.compact || self.ui.row_count <= self.ui.page_len {
            return;
        }
        let step = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y) * 45.,
            MouseScrollDelta::PixelDelta(p) => p.y / self.window.scale_factor(),
            _ => return,
        };
        if self.wheel.signum() != step.signum() {
            self.wheel = 0.
        }
        self.wheel += step;
        if self.wheel.abs() >= 80. {
            let dir = if self.wheel < 0. { 1 } else { -1 };
            self.wheel = 0.;
            self.ui.scrolling(dir);
            self.window.request_redraw();
        }
    }
    fn key(&mut self, key: Key<'_>, mods: ModifiersState) -> Option<Action> {
        if key == Key::Tab {
            self.ui.step(mods.shift_key());
            self.window.request_redraw();
            return None;
        }
        if matches!(key, Key::Enter | Key::Space) {
            return self.ui.focus.clone();
        }
        if self.ui.compact {
            return (key == Key::Escape).then_some(Action::Park);
        }
        match key {
            Key::Escape | Key::BrowserBack => Some(Action::Back),
            Key::F1 => Some(Action::Help),
            Key::F5 if self.ui.busy.is_none() => Some(Action::Refresh),
            Key::F6 => Some(Action::Open(Full::Current)),
            Key::PageDown => Some(Action::Page(1)),
            Key::PageUp => Some(Action::Page(-1)),
            Key::Character(s) if mods.control_key() => match s.to_ascii_lowercase().as_str() {
                "o" => Some(Action::Choose),
                "1" => Some(Action::Home),
                "2" => Some(Action::Open(Full::Scan)),
                "3" => Some(Action::History),
                "4" => Some(Action::Open(Full::Vault)),
                "k" | "f" => Some(Action::Open(Full::Search)),
                _ => None,
            },
            _ => None,
        }
    }
}

#[derive(Default)]
struct Input {
    mods: ModifiersState,
    pointer: Option<(f32, f32)>,
}
impl Input {
    fn event(&mut self, home: &mut Home, event: WindowEvent<'_>) -> Option<Action> {
        let window = home.window;
        match event {
            WindowEvent::ThemeChanged(theme) if home.ui.theme == "auto" => {
                home.ui.dark = theme == tao::window::Theme::Dark;
                window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(window.scale_factor());
                self.pointer = Some((p.x, p.y));
                let hover = home.ui.at((p.x, p.y));
                if hover != home.ui.hover {
                    window.set_cursor_icon(if hover.is_some() {
                        CursorIcon::Hand
                    } else {
                        CursorIcon::Default
                    });
                    home.ui.hover = hover;
                    window.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                home.ui.pressed = None;
                if home.ui.hover.take().is_some() {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                let hit = self.pointer.and_then(|p| home.ui.at(p));
                window.request_redraw();
                if state == ElementState::Pressed {
                    home.ui.focus = None;
                    home.ui.pressed = hit
                } else if hit == home.ui.pressed.take() {
                    return hit;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => home.scroll(delta),
            WindowEvent::ModifiersChanged(value) => self.mods = value,
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                return home.key(event.logical_key, self.mods);
            }
            _ => {}
        }
        None
    }
}
fn paint(home: &mut Home, canvas: &mut Option<Canvas>) -> windows::core::Result<()> {
    let dims = home.window.inner_size();
    if dims.width == 0 || dims.height == 0 {
        return Ok(());
    }
    if canvas.is_none() {
        *canvas = Some(Canvas::window(home.window)?);
    }
    canvas
        .as_mut()
        .unwrap()
        .paint(home.window, |c, w, h| view::draw(c, &mut home.ui, w, h))
}

pub(super) fn run(
    events: &mut EventLoop<Notice>,
    window: &Window,
    boot: &Value,
) -> windows::core::Result<Option<Value>> {
    let timer = super::wakeup::Wakeup::new(window, events.create_proxy())?;
    let mut canvas = Some(Canvas::window(window)?);
    let testing = boot["check"] == true;
    let mut home = Home {
        ui: State::new(boot, window),
        window,
        tx: worker::worker(events.create_proxy()),
        tray: tray::Tray::new(events.create_proxy(), testing),
        due: Instant::now(),
        active: !window.is_minimized(),
        sample: None,
        drop_id: Uuid::new_v4(),
        wheel: 0.,
    };
    if boot["tray"] == true {
        home.ui.tray = home.tray.set(window, true).unwrap_or(false)
    }
    let _drop = drops::Registration::new(window, events.create_proxy(), home.drop_id);
    let mut next = None;
    let mut failed = false;
    let mut input = Input::default();
    if let Some(path) = boot["path"].as_str() {
        home.folder(PathBuf::from(path), None, vec![]);
    }
    home.title();
    window.set_cursor_icon(CursorIcon::Default);
    window.request_redraw();
    #[cfg(feature = "workbench-check")]
    let mut inspector = testing.then(|| inspection::Check::new(events.create_proxy()));
    events.run_return(|event, _, flow| {
        let mut action = None;
        match event {
            #[cfg(feature = "workbench-check")]
            Event::UserEvent(Notice::TestPaint) if testing => window.request_redraw(),
            #[cfg(feature = "workbench-check")]
            Event::UserEvent(Notice::TestDeadline) if testing => {
                super::preview::finish(&json!({
                    "failure":"Native home check timed out",
                    "stage":inspector.as_ref().map(|s|s.stage),
                }));
                *flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(Notice::Home(msg)) => home.receive(*msg),
            Event::UserEvent(Notice::Tray(how)) if how != tray::Action::Minimize => {
                home.activate(how)
            }
            Event::UserEvent(Notice::Tray(tray::Action::Minimize))
            | Event::WindowEvent {
                event:
                    WindowEvent::Resized(_)
                    | WindowEvent::Focused(_)
                    | WindowEvent::ScaleFactorChanged { .. },
                ..
            } => {
                home.tray.park(window);
                let active = !window.is_minimized() && !home.tray.parked;
                if home.active != active {
                    home.active = active;
                    if active {
                        home.due = Instant::now();
                    } else {
                        home.pause();
                        canvas = None;
                        home.ui.pressed = None;
                        input = Input::default();
                    }
                }
                if active {
                    window.request_redraw();
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *flow = ControlFlow::Exit;
                return;
            }
            Event::WindowEvent { event, .. } => action = input.event(&mut home, event),
            Event::RedrawRequested(_) if home.active => {
                if paint(&mut home, &mut canvas).is_err() {
                    // A display or scale change can invalidate the render
                    // target. Retry once on a new surface, without a timer.
                    canvas = None;
                    if paint(&mut home, &mut canvas).is_err() {
                        failed = true;
                        *flow = ControlFlow::Exit;
                        return;
                    }
                }
                home.ui.hover = input.pointer.and_then(|p| home.ui.at(p));
                #[cfg(feature = "workbench-check")]
                if let Some(check) = &mut inspector
                    && check.advance(&mut home, flow)
                {
                    return;
                }
            }
            Event::LoopDestroyed => return,
            _ => {}
        }
        if let Some(act) = action
            && let Some(choice) = home.action(act)
        {
            next = Some(choice);
            *flow = ControlFlow::Exit;
            return;
        }
        *flow = ControlFlow::Wait;
        if !timer.schedule(home.tick()) {
            failed = true;
            *flow = ControlFlow::Exit;
        }
    });
    home.ui.stop_scan();
    home.tray.detach();
    if failed {
        return Err(windows::core::Error::empty());
    }
    Ok(next)
}
