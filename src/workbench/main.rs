#![cfg_attr(windows, windows_subsystem = "windows")]
//! A local-only application. No file://, HTTP listener, injected command or shell.
mod basket;
#[cfg(windows)]
mod home;
mod monitor;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(unix)]
mod portable;
#[cfg(all(windows, feature = "workbench-check"))]
mod preview;
mod service;
#[cfg(windows)]
mod standby;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod wakeup;
#[cfg(unix)]
use portable as platform;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{borrow::Cow, ffi::OsString, path::PathBuf, sync::mpsc, thread};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
use taskfoot::contracts::{VERSION, parse_id};
use wry::{
    DragDropEvent, WebContext, WebView, WebViewBuilder,
    http::{Request, Response},
};

type ResultData = Result<Value, String>;
const ENTRY: &str = "taskfoot://localhost/";
const TITLE: &str = "TaskFoot";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; connect-src 'none'; base-uri 'none'; frame-src 'none'; frame-ancestors 'none'; form-action 'none'";

fn allowed(url: &str) -> bool {
    url == ENTRY
        || url == "taskfoot://localhost"
        || (cfg!(windows)
            && matches!(
                url,
                "http://taskfoot.localhost/" | "http://taskfoot.localhost"
            ))
}
fn resource(request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let route = request.uri().path();
    let valid = request.method() == "GET"
        && request.uri().host() == Some("localhost")
        && request.uri().query().is_none();
    let data: Option<(&str, &str)> = match (valid, route) {
        (true, "/" | "") => Some(("text/html", include_str!("ui/index.html"))),
        (true, "/pages.css") => Some(("text/css", include_str!("ui/pages.css"))),
        (true, "/base.css") => Some(("text/css", include_str!("ui/base.css"))),
        (true, "/core.js") => Some(("text/javascript", include_str!("ui/core.js"))),
        (true, "/charts.js") => Some(("text/javascript", include_str!("ui/charts.js"))),
        (true, "/live.js") => Some(("text/javascript", include_str!("ui/live.js"))),
        (true, "/balance.js") => Some(("text/javascript", include_str!("ui/balance.js"))),
        (true, "/balance.css") => Some(("text/css", include_str!("ui/balance.css"))),
        (true, "/space.js") => Some(("text/javascript", include_str!("ui/space.js"))),
        (true, "/review.js") => Some(("text/javascript", include_str!("ui/review.js"))),
        (true, "/review.css") => Some(("text/css", include_str!("ui/review.css"))),
        (true, "/disk.js") => Some(("text/javascript", include_str!("ui/disk.js"))),
        (true, "/history.js") => Some(("text/javascript", include_str!("ui/history.js"))),
        (true, "/tools.css") => Some(("text/css", include_str!("ui/tools.css"))),
        (true, "/timeline.js") => Some(("text/javascript", include_str!("ui/timeline.js"))),
        (true, "/palette.js") => Some(("text/javascript", include_str!("ui/palette.js"))),
        (true, "/mini.js") => Some(("text/javascript", include_str!("ui/mini.js"))),
        (true, "/guide.css") => Some(("text/css", include_str!("ui/guide.css"))),
        (true, "/guide.js") => Some(("text/javascript", include_str!("ui/guide.js"))),
        (true, "/app.js") => Some(("text/javascript", include_str!("ui/app.js"))),
        _ => None,
    };
    let (mime, body) = data.unwrap_or(("text/plain", "Not found"));
    Response::builder()
        .status(if data.is_some() { 200 } else { 404 })
        .header("Content-Type", format!("{mime}; charset=utf-8"))
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(body.as_bytes()))
        .expect("constant headers")
}

fn startup_folder(p: &std::ffi::OsStr) -> Option<&str> {
    let raw = p.to_str()?;
    let raw = raw
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(raw);
    let path = std::path::Path::new(raw);
    if !path.is_absolute()
        || !taskfoot::contracts::safe_display(raw)
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    #[cfg(windows)]
    if raw.ends_with([' ', '.'])
        || raw.contains('"')
        || !matches!(path.components().next(),Some(std::path::Component::Prefix(pre)) if matches!(pre.kind(),std::path::Prefix::Disk(_)))
    {
        return None;
    }
    Some(raw)
}

fn startup(args: &[OsString]) -> Option<Value> {
    let (theme, args) = match args {
        [flag, tail @ ..] if flag == "--dark" => ("dark", tail),
        [flag, tail @ ..] if flag == "--light" => ("light", tail),
        _ => ("auto", args),
    };
    let mut state = json!({"theme":theme,"page":"live","version":VERSION,"platform":std::env::consts::OS,"cwd":std::env::current_dir().ok()});
    #[cfg(all(windows, feature = "software-render-test"))]
    {
        state["softwareTest"] = json!(true);
    }
    match args {
        [] => {}
        [flag] if flag == "--full" => {}
        #[cfg(windows)]
        [flag] if flag == "--lite" => state["lite"] = json!(true),
        [f] if f == "--scan" => state["page"] = json!("disk"),
        [f] if f == "--history" => state["page"] = json!("history"),
        [f] if f == "--timeline" => {
            state["page"] = json!("history");
            state["mode"] = json!("activity");
        }
        [f, id] if f == "--trace" || f == "--bill" => {
            state["page"] = json!("history");
            state["run"] = json!(parse_id(id)?);
            state["bill"] = json!(f == "--bill");
        }
        #[cfg(windows)]
        [flag, p] if flag == "--lite" => {
            state["page"] = json!("disk");
            state["path"] = json!(startup_folder(p)?);
            state["lite"] = json!(true);
        }
        [p] => {
            state["page"] = json!("disk");
            state["path"] = json!(startup_folder(p)?);
        }
        _ => return None,
    }
    Some(state)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    id: u32,
    op: String,
    #[serde(default)]
    data: Value,
}
enum Notice {
    #[cfg(windows)]
    Tray(tray::Action),
    #[cfg(windows)]
    Wake,
    #[cfg(windows)]
    ViewFailed(uuid::Uuid),
    #[cfg(windows)]
    GraphicsFailed(uuid::Uuid),
    #[cfg(all(windows, feature = "workbench-check"))]
    TrayProbe(u32),
    #[cfg(all(windows, feature = "workbench-check"))]
    TestDeadline,
    #[cfg(all(windows, feature = "workbench-check"))]
    TestPaint,
    #[cfg(windows)]
    Home(Box<home::Mail>),
    Invoke(uuid::Uuid, Call),
    Return(uuid::Uuid, String),
    Drop(uuid::Uuid, PathBuf),
    Finished(uuid::Uuid, Option<i32>),
}

fn post(web: &WebView, payload: Value) {
    deliver(web, &payload.to_string());
}

fn deliver(web: &WebView, payload: &str) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use wry::WebViewExtWindows;
        // SAFETY: webview and HSTRING remain valid for this synchronous COM call
        // on the UI apartment. Data is posted as JSON, not compiled as JavaScript.
        let body = HSTRING::from(payload);
        let _ = unsafe { web.webview().PostWebMessageAsJson(&body) };
    }
    #[cfg(not(windows))]
    {
        let literal = serde_json::to_string(payload).expect("serialize string");
        let _ = web.evaluate_script(&format!("window.taskfootEvent?.(JSON.parse({literal}))"));
    }
}

#[cfg(test)]
mod tests;

// Serialize a typed reading or an existing report once, on its sending
// thread. The window queue only holds the final JSON, not a cloned tree.
fn reply<T: Serialize>(id: u32, data: Result<T, String>) -> String {
    #[derive(Serialize)]
    struct Success<T> {
        id: u32,
        value: T,
    }
    data.and_then(|value| {
        serde_json::to_string(&Success { id, value }).map_err(|_| "无法整理本次读数".to_owned())
    })
    .unwrap_or_else(|error| json!({"id":id,"error":error}).to_string())
}

fn respond(web: &WebView, id: u32, data: ResultData) {
    deliver(web, &reply(id, data));
}
enum Sample {
    Reset,
    Peek(u32),
    Live(u32, usize),
}

fn live_worker(proxy: EventLoopProxy<Notice>, session: uuid::Uuid) -> mpsc::SyncSender<Sample> {
    let (tx, rx) = mpsc::sync_channel(2);
    thread::spawn(move || {
        let mut m = monitor::Monitor::default();
        while let Ok(msg) = rx.recv() {
            let (id, result) = match msg {
                Sample::Reset => {
                    m.reset();
                    continue;
                }
                Sample::Peek(id) => (id, monitor::Monitor::default().sample(2048)),
                Sample::Live(id, count) => (id, m.sample(count)),
            };
            if proxy
                .send_event(Notice::Return(session, reply(id, result)))
                .is_err()
            {
                break;
            }
        }
    });
    tx
}

fn title(window: &Window, key: &str) {
    let text = match key {
        "live" | "paused" => "实时总览",
        "mini" => "资源概况",
        "disk" => "空间盘点",
        "scanning" => "正在扫描目录",
        "results" => "扫描结果",
        "history" => "任务追踪",
        "activity" => "任务时间轴",
        "running" => "追踪中",
        "vault" => "隔离与恢复",
        _ => return,
    };
    window.set_title(&format!("{TITLE} · {text}"));
}

fn shell(state: Value) -> Result<(), Box<dyn std::error::Error>> {
    let events = EventLoopBuilder::<Notice>::with_user_event().build();
    #[cfg(windows)]
    let mut events = events;
    let lite = state["lite"] == true;
    let builder = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(if lite {
            LogicalSize::new(990., 704.)
        } else {
            LogicalSize::new(1180., 786.)
        })
        .with_min_inner_size(LogicalSize::new(800., 560.))
        .with_resizable(true);
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::WindowBuilderExtWindows;
        builder
            .with_drag_and_drop(false)
            .with_window_icon(tray::icon())
    };
    #[cfg(all(windows, feature = "workbench-check"))]
    let testing = state["check"] == true;
    #[cfg(all(windows, feature = "workbench-check"))]
    let builder = if testing {
        builder
            .with_position(tao::dpi::PhysicalPosition::new(-6000, -6000))
            .with_focused(false)
    } else {
        builder
    };
    let window = builder.build(&events)?;
    #[cfg(windows)]
    {
        let mut state = state;
        loop {
            if state["standby"] == true && !standby::wait_for_restore(&mut events, &window) {
                return Ok(());
            }
            if state["lite"] == true {
                match home::run(&mut events, &window, &state) {
                    Ok(Some(next)) => state = next,
                    Ok(None) => return Ok(()),
                    Err(_) if state["check"] == true => return Err("无法初始化轻量窗口".into()),
                    Err(_) => state["lite"] = json!(false),
                }
            }
            // Failure to start the workbench must leave the read-only
            // monitor usable. Do not replay a launch or a pending operation.
            let fallback = home_after_error(&state);
            let can_return = state["check"] != true && state["web_error"] != true;
            window.set_title("TaskFoot · 正在打开工作台");
            match workspace(&mut events, &window, state) {
                Ok(Some(next)) => state = next,
                Ok(None) => return Ok(()),
                Err(_) if can_return => state = fallback,
                Err(err) => return Err(err),
            }
        }
    }
    #[cfg(not(windows))]
    workspace(events, window, state)
}

#[cfg(windows)]
type WebResult = Result<Option<Value>, Box<dyn std::error::Error>>;
#[cfg(not(windows))]
type WebResult = Result<(), Box<dyn std::error::Error>>;

#[cfg(windows)]
fn home_after_error(state: &Value) -> Value {
    let mut home = startup(&["--lite".into()]).unwrap();
    home["theme"] = state["theme"].clone();
    home["tray"] = state["tray"].clone();
    home["web_error"] = json!(true);
    home
}

#[cfg(windows)]
fn web_bounds(window: &Window) -> wry::Rect {
    let s = window.inner_size();
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
        size: wry::dpi::PhysicalSize::new(s.width.max(1), s.height.max(1)).into(),
    }
}

// Every WebView incarnation has a distinct request namespace. Late replies,
// posted commands and drag events from a dropped view have no authority here.
fn workspace(
    #[cfg(windows)] events: &mut tao::event_loop::EventLoop<Notice>,
    #[cfg(windows)] window: &Window,
    #[cfg(not(windows))] events: tao::event_loop::EventLoop<Notice>,
    #[cfg(not(windows))] window: Window,
    state: Value,
) -> WebResult {
    let session = uuid::Uuid::new_v4();
    #[cfg(all(windows, feature = "workbench-check"))]
    let testing = state["check"] == true;
    #[cfg(windows)]
    let profile = Some(taskfoot::desktop::browser_profile()?);
    #[cfg(not(windows))]
    let profile = None;
    let mut context = WebContext::new(profile);
    let ipc = events.create_proxy();
    let dropper = events.create_proxy();
    let tx = live_worker(events.create_proxy(), session);
    let actions = service::Lane::new(events.create_proxy(), session);
    let books = service::Lane::new(events.create_proxy(), session);
    let init = format!(
        "Object.defineProperty(window,'boot',{{value:JSON.parse({})}});",
        serde_json::to_string(&state.to_string())?
    );
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_initialization_script(&init)
        .with_custom_protocol("taskfoot".to_string(), |_, r| resource(r))
        .with_navigation_handler(|url| allowed(&url))
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_devtools(false)
        .with_incognito(true)
        .with_ipc_handler(move |req| {
            if allowed(&req.uri().to_string())
                && req.body().len() <= 65536
                && let Ok(call) = serde_json::from_str::<Call>(req.body())
            {
                let _ = ipc.send_event(Notice::Invoke(session, call));
            }
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event
                && let [path] = paths.as_slice()
            {
                let _ = dropper.send_event(Notice::Drop(session, path.clone()));
            }
            true
        })
        .with_url(ENTRY);
    #[cfg(all(windows, feature = "workbench-check"))]
    let builder = if testing {
        builder.with_initialization_script(include_str!("check.js"))
    } else {
        builder
    };
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        // Diagnostic builds only. Pass arguments to this WebView, never
        // through the environment inherited by tracked tasks.
        #[cfg(feature = "software-render-test")]
        let args = "--disable-background-networking --disable-sync --no-first-run --disable-gpu";
        #[cfg(not(feature = "software-render-test"))]
        let args = "--disable-background-networking --disable-sync --no-first-run";
        builder
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(args)
    };
    #[cfg(windows)]
    // Own the child window so dropping this view also destroys its HWND.
    // The parent continues to exist while the native screen is active.
    let web = builder
        .with_bounds(web_bounds(window))
        .build_as_child(window)?;
    #[cfg(all(windows, feature = "workbench-check"))]
    if testing && state["suite"] == "tray" {
        preview::offscreen_scale(&web, window.scale_factor())?;
    }
    #[cfg(target_os = "macos")]
    let web = builder.build(&window)?;
    #[cfg(target_os = "linux")]
    let web = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().ok_or("window not available")?)?
    };
    #[cfg(all(windows, feature = "workbench-check"))]
    let inspector = events.create_proxy();
    #[cfg(windows)]
    let display = events.create_proxy();
    #[cfg(windows)]
    let web = platform::watch_renderer(web, display.clone(), session)?;
    #[cfg(windows)]
    let mut graphics_pending = false;
    #[cfg(windows)]
    let mut tray = tray::Tray::new(
        events.create_proxy(),
        cfg!(feature = "workbench-check") && state["check"] == true,
    );
    #[cfg(all(windows, feature = "workbench-check"))]
    if testing {
        let timeout = display.clone();
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_secs(70));
            let _ = timeout.send_event(Notice::TestDeadline);
        });
    }
    #[cfg(all(windows, feature = "workbench-check"))]
    let mut late_lock = None;
    #[cfg(all(windows, feature = "workbench-check"))]
    let mut last_stage = Value::Null;
    #[cfg(windows)]
    if state["tray"] == true {
        let _ = tray.set(window, true);
    }
    #[cfg(windows)]
    window.set_title("TaskFoot · 正在载入页面");
    #[cfg(windows)]
    let mut opening = Some(std::time::Instant::now());
    #[cfg(windows)]
    let timer = wakeup::Wakeup::new(window, events.create_proxy())?;
    #[cfg(windows)]
    let mut gate = standby::Gate::default();
    let mut suspended = false;
    let mut live = state["page"] == "live";
    #[cfg(windows)]
    let mut next = None;
    #[cfg(windows)]
    let switch = &mut next;
    let handler = move |event: Event<'_, Notice>,
                        _: &tao::event_loop::EventLoopWindowTarget<Notice>,
                        flow: &mut ControlFlow| {
        #[cfg(not(windows))]
        let window = &window;
        *flow = ControlFlow::Wait;
        // Before the embedded page identifies itself there are no queued
        // user actions. A blank or crashed renderer must not strand the user.
        #[cfg(windows)]
        if let Some(started) = opening {
            let now = std::time::Instant::now();
            let due = started + std::time::Duration::from_secs(14);
            if window.is_minimized() || suspended {
                opening = Some(now);
            } else if now >= due && state["check"] != true {
                *switch = Some(home_after_error(&state));
                tray.detach();
                *flow = ControlFlow::Exit;
                return;
            } else if now < due && !timer.schedule(Some(due)) {
                *switch = Some(home_after_error(&state));
                *flow = ControlFlow::Exit;
                return;
            }
        }
        #[cfg(windows)]
        if suspended {
            let conflicting = match &event {
                Event::UserEvent(Notice::Invoke(key, call)) => {
                    *key == session && !matches!(call.op.as_str(), "standby" | "sample")
                }
                Event::UserEvent(Notice::Drop(key, _) | Notice::GraphicsFailed(key)) => {
                    *key == session
                }
                Event::UserEvent(Notice::Finished(..) | Notice::Tray(_)) => true,
                _ => false,
            };
            if conflicting {
                let waiting = gate.asked();
                gate.clear(&timer);
                if waiting {
                    platform::idle(&web, true);
                }
            }
            if matches!(&event, Event::UserEvent(Notice::Wake)) {
                match gate.poll(std::time::Instant::now()) {
                    standby::Decision::Release(theme)
                        if window.is_minimized()
                            && !tray.enabled()
                            && live
                            && !actions.busy()
                            && !books.busy() =>
                    {
                        let mut parked = standby::fresh(theme);
                        if state["legacyHome"] == true {
                            parked["legacyHome"] = json!(true);
                        }
                        *switch = Some(parked);
                        tray.detach();
                        *flow = ControlFlow::Exit;
                        return;
                    }
                    standby::Decision::Suspend => platform::idle(&web, true),
                    standby::Decision::Wait if !gate.schedule(&timer) => platform::idle(&web, true),
                    _ => {}
                }
            }
        }
        let visibility = matches!(
            &event,
            Event::WindowEvent {
                event: WindowEvent::Resized(_) | WindowEvent::Focused(_),
                ..
            }
        );
        #[cfg(windows)]
        let visibility = visibility
            || matches!(
                &event,
                Event::UserEvent(Notice::Tray(tray::Action::Minimize))
            );
        #[cfg(windows)]
        match &event {
            Event::WindowEvent {
                event: WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. },
                ..
            } if !window.is_minimized() => {
                let _ = web.set_bounds(web_bounds(window));
            }
            Event::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            } if !window.is_minimized() => {
                let _ = web.focus();
            }
            Event::WindowEvent {
                event: WindowEvent::Moved(_),
                ..
            } => {
                use wry::WebViewExtWindows;
                // SAFETY: both the controller and its host are alive on the UI thread.
                let _ = unsafe { web.controller().NotifyParentWindowPositionChanged() };
            }
            _ => {}
        }
        if visibility {
            #[cfg(windows)]
            tray.park(window);
            let asleep = window.is_minimized();
            #[cfg(windows)]
            let asleep = asleep || tray.parked;
            if asleep != suspended {
                suspended = asleep;
                if asleep {
                    let _ = tx.try_send(Sample::Reset);
                    #[cfg(windows)]
                    let offer = if window.is_minimized()
                        && !tray.enabled()
                        && live
                        && opening.is_none()
                        && !actions.busy()
                        && !books.busy()
                        && standby::Gate::can_ask(&state)
                    {
                        gate.offer(std::time::Instant::now())
                            .filter(|_| gate.schedule(&timer))
                    } else {
                        None
                    };
                    #[cfg(not(windows))]
                    let offer = None::<uuid::Uuid>;
                    post(&web, json!({"event":"suspend","value":true,"offer":offer}));
                    #[cfg(windows)]
                    if offer.is_some() {
                        // Let the visible document answer once before suspending
                        // scripts. A missing answer can never unload the view.
                        let _ = web.set_visible(false);
                    } else {
                        platform::idle(&web, true);
                    }
                } else {
                    #[cfg(windows)]
                    {
                        gate.clear(&timer);
                        platform::idle(&web, false);
                    }
                    post(&web, json!({"event":"suspend","value":false}));
                }
            }
        }
        match event {
            Event::WindowEvent {
                event:
                    WindowEvent::KeyboardInput {
                        event:
                            tao::event::KeyEvent {
                                logical_key: tao::keyboard::Key::F5,
                                state: tao::event::ElementState::Pressed,
                                ..
                            },
                        ..
                    },
                ..
            } => post(&web, json!({"event":"refresh"})),
            #[cfg(windows)]
            Event::WindowEvent {
                event:
                    WindowEvent::KeyboardInput {
                        event:
                            tao::event::KeyEvent {
                                logical_key: tao::keyboard::Key::F6,
                                state: tao::event::ElementState::Pressed,
                                repeat: false,
                                ..
                            },
                        ..
                    },
                ..
            } if state["legacyHome"] == true => post(&web, json!({"event":"light_home"})),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                #[cfg(windows)]
                tray.detach();
                *flow = ControlFlow::Exit;
            }
            #[cfg(windows)]
            Event::LoopDestroyed => tray.detach(),
            #[cfg(windows)]
            Event::UserEvent(Notice::Tray(how)) if how != tray::Action::Minimize => {
                if tray.activate(window, how) {
                    #[cfg(windows)]
                    if suspended {
                        platform::idle(&web, false);
                        suspended = false;
                    }
                    let small = tray.compact();
                    if small && !live {
                        let _ = tx.try_send(Sample::Reset);
                    }
                    post(
                        &web,
                        json!({"event":"compact","value":small,"enabled":tray.enabled()}),
                    );
                    post(&web, json!({"event":"suspend","value":false}));
                }
            }
            #[cfg(all(windows, feature = "workbench-check"))]
            Event::UserEvent(Notice::TestDeadline) if testing => {
                tray.detach();
                preview::finish(&json!({"failure":"UI check did not finish in 70 seconds",
                    "stage":last_stage,"suspended":suspended,"minimized":window.is_minimized()}));
                *flow = ControlFlow::Exit;
            }
            #[cfg(all(windows, feature = "workbench-check"))]
            Event::UserEvent(Notice::TrayProbe(id)) if testing => {
                let ready = suspended && tray.exercise(window);
                if !ready {
                    let _ = display.send_event(Notice::Tray(tray::Action::Full));
                }
                respond(&web, id, Ok(json!(ready)));
            }
            #[cfg(windows)]
            Event::UserEvent(Notice::GraphicsFailed(key)) if key == session => {
                // A new controller can hit the same fault on each restore.
                // If minimized, the pending offer was cancelled above. Keep
                // the opening timeout intact while the page is loading.
                if !gate.retain_after_fault() {
                    return;
                }
                if opening.is_some() {
                    graphics_pending = true;
                } else {
                    post(&web, json!({"event":"graphics_failed"}));
                }
            }
            #[cfg(windows)]
            Event::UserEvent(Notice::ViewFailed(key)) if key == session => {
                // Do not retry any operation, especially a launch or a move.
                // Already-started tasks record results outside the renderer.
                if tray.parked || tray.compact() {
                    tray.activate(window, tray::Action::Full);
                }
                let mut home = home_after_error(&state);
                home["tray"] = json!(tray.enabled());
                tray.detach();
                *switch = Some(home);
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(Notice::Finished(id, code)) => post(
                &web,
                json!({"event":"finished","value":{"run":id,"code":code}}),
            ),
            Event::UserEvent(Notice::Drop(key, path)) if key == session => {
                post(&web, json!({"event":"drop","value":path}))
            }
            Event::UserEvent(Notice::Return(key, result)) if key == session => {
                deliver(&web, &result)
            }
            Event::UserEvent(Notice::Invoke(key, req)) if key == session => {
                let Call { id, op, data } = req;
                let result = match op.as_str() {
                    #[cfg(windows)]
                    "standby" if id == 0 => {
                        if suspended && gate.answer(&data, std::time::Instant::now()) {
                            timer.schedule(None);
                            gate.schedule(&timer);
                            platform::idle(&web, true);
                        }
                        return;
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "test_graphics_fault" if testing && state["suite"] == "live" => {
                        let _ = display.send_event(Notice::GraphicsFailed(session));
                        Ok(Value::Null)
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "test_stage" if testing => {
                        last_stage = data;
                        return;
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "memory_probe" if testing && state["suite"] == "memory" => {
                        if preview::memory_probe(&web, id, &data, inspector.clone(), session)
                            .is_ok()
                        {
                            return;
                        }
                        Err("无法读取测试计数器".into())
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "capture" if testing => {
                        if preview::capture(&web, id, &data, inspector.clone(), session).is_ok() {
                            return;
                        }
                        Err("无法保存预览".into())
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "finish" if testing => {
                        tray.detach();
                        preview::finish(&data);
                        *flow = ControlFlow::Exit;
                        return;
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "test_lock" if testing => {
                        late_lock.take();
                        if data == true {
                            late_lock = preview::late_lock();
                        }
                        Ok(Value::Bool(late_lock.is_some()))
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "test_frame" if testing && state["suite"] == "tray" => {
                        let size = window.inner_size();
                        Ok(json!([size.width, size.height, window.scale_factor()]))
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "resize" if testing => {
                        window.set_inner_size(LogicalSize::new(820., 590.));
                        Ok(Value::Null)
                    }
                    #[cfg(windows)]
                    "home" if state["legacyHome"] == true && !tray.compact() && !suspended => {
                        if actions.busy() || books.busy() {
                            Err("当前操作还在进行，请稍后返回轻量首页".into())
                        } else {
                            let mut start = startup(&["--lite".into()]).unwrap();
                            if matches!(data.as_str(), Some("light" | "dark" | "auto")) {
                                start["theme"] = data;
                            }
                            start["tray"] = json!(tray.enabled());
                            *switch = Some(start);
                            tray.detach();
                            *flow = ControlFlow::Exit;
                            return;
                        }
                    }
                    #[cfg(windows)]
                    "tray" => {
                        if let Some(on) = data.as_bool() {
                            tray.set(window, on).map(Value::Bool)
                        } else {
                            Ok(Value::Bool(tray.enabled()))
                        }
                    }
                    #[cfg(windows)]
                    "expand" if tray.enabled() => {
                        let _ = display.send_event(Notice::Tray(tray::Action::Full));
                        Ok(Value::Null)
                    }
                    #[cfg(windows)]
                    "tuck" if tray.enabled() => {
                        window.set_minimized(true);
                        Ok(Value::Null)
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "test_park" if testing && tray.enabled() => {
                        let callback = display.clone();
                        window.set_minimized(true);
                        thread::spawn(move || {
                            thread::sleep(std::time::Duration::from_millis(800));
                            let _ = callback.send_event(Notice::TrayProbe(id));
                        });
                        return;
                    }
                    "title" => {
                        #[cfg(windows)]
                        {
                            opening = None;
                            timer.schedule(None);
                            if std::mem::take(&mut graphics_pending) {
                                post(&web, json!({"event":"graphics_failed"}));
                            }
                        }
                        let name = data.as_str().unwrap_or_default();
                        title(window, name);
                        if live && name != "live" {
                            let _ = tx.try_send(Sample::Reset);
                        }
                        live = name == "live" || name == "mini";
                        Ok(Value::Null)
                    }
                    #[cfg(windows)]
                    "mini_sample" if tray.compact() && !suspended && !window.is_minimized() => {
                        if tx.try_send(Sample::Live(id, 3)).is_ok() {
                            return;
                        }
                        Ok(Value::Null)
                    }
                    "mini_sample" => Ok(Value::Null),
                    "sample" | "peek" => {
                        let once = op == "peek";
                        if suspended || (!live && !once) || window.is_minimized() {
                            Ok(Value::Null)
                        } else if tx
                            .try_send(if once {
                                Sample::Peek(id)
                            } else {
                                Sample::Live(id, 2048)
                            })
                            .is_ok()
                        {
                            return;
                        } else {
                            Err("上一轮采样仍在进行".into())
                        }
                    }
                    #[cfg(windows)]
                    "pick_program" => {
                        let selected = rfd::FileDialog::new()
                            .set_parent(window)
                            .add_filter("应用程序", &["exe", "com"])
                            .set_title("选择要追踪的程序")
                            .pick_file();
                        match selected {
                            Some(path) => quoted_program(&path).map(Value::String),
                            None => Ok(Value::Null),
                        }
                    }
                    #[cfg(windows)]
                    "example" => std::env::current_exe()
                        .map_err(|_| "无法定位示例程序".to_string())
                        .and_then(|exe| quoted_program(&exe))
                        .map(|exe| json!(format!("{exe} --memory-example"))),
                    "pick" => {
                        let dialog = rfd::FileDialog::new()
                            .set_parent(window)
                            .set_title("选择文件夹");
                        let dialog = if data == "profile"
                            && let Some(home) = std::env::home_dir()
                        {
                            dialog.set_directory(home)
                        } else {
                            dialog
                        };
                        Ok(json!(dialog.pick_folder()))
                    }
                    "progress" | "cancel" => {
                        let job = data.as_u64().unwrap_or_default();
                        let stop = op == "cancel";
                        Ok(json!(
                            actions
                                .control(job, stop)
                                .or_else(|| books.control(job, stop))
                        ))
                    }
                    _ => {
                        let lane =
                            if matches!(op.as_str(), "history" | "trace" | "verify" | "vault") {
                                &books
                            } else {
                                &actions
                            };
                        if lane.send(Call { id, op, data }) {
                            return;
                        }
                        Err("正在处理其他请求，请稍后重试".into())
                    }
                };
                respond(&web, id, result)
            }
            _ => {}
        }
    };
    #[cfg(windows)]
    {
        use tao::platform::run_return::EventLoopExtRunReturn;
        events.run_return(handler);
        Ok(next)
    }
    #[cfg(not(windows))]
    events.run(handler)
}

#[cfg(windows)]
fn quoted_program(path: &std::path::Path) -> Result<String, String> {
    if path.is_absolute()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
        && let Some(name) = path.to_str()
        && !name.contains('"')
        && taskfoot::contracts::safe_display(name)
    {
        return Ok(format!("\"{name}\""));
    }
    Err("请选择路径有效的 .exe 或 .com 程序".into())
}

// The opt-in walkthrough runs as the tracked child. No shell, network,
// file access or other child processes. Touch the pages for a visible curve.
#[cfg(windows)]
fn memory_example() {
    use std::time::Duration;
    // The trace samples near seconds 1, 3, 5 and 7. Leave a
    // full interval for each plateau, including after releasing both.
    let wait = || thread::sleep(Duration::from_secs(2));
    let block = || std::hint::black_box(vec![0x5a_u8; 8 * 1024 * 1024]);
    wait();
    let first = block();
    wait();
    let second = block();
    wait();
    drop((first, second));
    wait();
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    if matches!(args.as_slice(),[flag] if flag=="--memory-example") {
        memory_example();
        return;
    }
    if args.first().is_some_and(|a| a == "--internal-run") {
        let Some(id) = args.get(1).and_then(|s| parse_id(s)) else {
            std::process::exit(2)
        };
        std::process::exit(platform::run_tracked(
            id,
            args.into_iter().skip(2).collect(),
        ));
    }
    if args.first().is_some_and(|a| a == "--version") {
        println!("TaskFoot {VERSION}");
        return;
    }
    #[cfg(all(windows, feature = "workbench-check"))]
    if args.first().is_some_and(|s| s == "--check-ui") && preview::test_folder().is_some() {
        let suite = args.get(1).and_then(|s| s.to_str()).unwrap_or("live");
        if let Err(error) = preview::exercise(suite, args.get(2).is_some_and(|s| s == "--keep")) {
            preview::finish(&json!({"failure":error.to_string()}));
            std::process::exit(3);
        }
        return;
    }
    #[cfg(all(windows, feature = "workbench-check"))]
    if args.first().is_some_and(|s| s == "--internal-check-ui") && preview::test_folder().is_some()
    {
        let mut state = startup(&[]).unwrap();
        state["check"] = json!(true);
        state["lite"] = json!(args.get(1).is_some_and(|s| s == "home"));
        state["suite"] = json!(args.get(1).and_then(|s| s.to_str()).unwrap_or("live"));
        if state["suite"] == "starter" {
            state["entry"] = json!("launch");
        }
        if let Err(error) = shell(state) {
            preview::finish(&json!({"failure":error.to_string()}))
        }
        return;
    }
    let Some(state) = startup(&args) else {
        eprintln!(
            "taskfoot-gui [--dark|--light] [--lite [<path>]|--full|--scan|--history|--timeline|--trace <id>|--bill <id>|<path>]"
        );
        std::process::exit(2)
    };
    if let Err(error) = shell(state) {
        eprintln!("TaskFoot: {error}");
        rfd::MessageDialog::new()
            .set_title(TITLE)
            .set_description(
                "无法打开桌面工作台。请检查系统 WebView 运行时与当前用户的应用数据目录。",
            )
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(2);
    }
}
