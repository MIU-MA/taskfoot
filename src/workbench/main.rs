#![cfg_attr(windows, windows_subsystem = "windows")]
//! A local-only application. No file://, HTTP listener, injected command or shell.
mod basket;
mod monitor;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(unix)]
mod portable;
#[cfg(all(windows, feature = "workbench-check"))]
mod preview;
mod service;
#[cfg(unix)]
use portable as platform;

use serde::Deserialize;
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
        (true, "/space.js") => Some(("text/javascript", include_str!("ui/space.js"))),
        (true, "/disk.js") => Some(("text/javascript", include_str!("ui/disk.js"))),
        (true, "/history.js") => Some(("text/javascript", include_str!("ui/history.js"))),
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

fn startup(args: &[OsString]) -> Option<Value> {
    let (theme, args) = match args {
        [flag, tail @ ..] if flag == "--dark" => ("dark", tail),
        [flag, tail @ ..] if flag == "--light" => ("light", tail),
        _ => ("auto", args),
    };
    let mut state = json!({"theme":theme,"page":"live","version":VERSION,"platform":std::env::consts::OS,"cwd":std::env::current_dir().ok()});
    match args {
        [] => {}
        [f] if f == "--scan" => state["page"] = json!("disk"),
        [f] if f == "--history" => state["page"] = json!("history"),
        [f, id] if f == "--trace" || f == "--bill" => {
            state["page"] = json!("history");
            state["run"] = json!(parse_id(id)?);
            state["bill"] = json!(f == "--bill");
        }
        [p] => {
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
            state["page"] = json!("disk");
            state["path"] = json!(raw);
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
    Invoke(Call),
    Return(u32, ResultData),
    Drop(PathBuf),
    Finished(uuid::Uuid, Option<i32>),
}

fn post(web: &WebView, payload: Value) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use wry::WebViewExtWindows;
        // SAFETY: webview and HSTRING remain valid for this synchronous COM call
        // on the UI apartment. Data is posted as JSON, not compiled as JavaScript.
        let body = HSTRING::from(payload.to_string());
        let _ = unsafe { web.webview().PostWebMessageAsJson(&body) };
    }
    #[cfg(not(windows))]
    {
        let literal = serde_json::to_string(&payload.to_string()).expect("serialize string");
        let _ = web.evaluate_script(&format!("window.taskfootEvent?.(JSON.parse({literal}))"));
    }
}

#[cfg(test)]
mod tests;

fn respond(web: &WebView, id: u32, data: ResultData) {
    post(
        web,
        match data {
            Ok(v) => json!({"id":id,"value":v}),
            Err(e) => json!({"id":id,"error":e}),
        },
    );
}
fn live_worker(proxy: EventLoopProxy<Notice>) -> mpsc::SyncSender<Option<u32>> {
    let (tx, rx) = mpsc::sync_channel(2);
    thread::spawn(move || {
        let mut m = monitor::Monitor::default();
        while let Ok(msg) = rx.recv() {
            if let Some(id) = msg {
                if proxy.send_event(Notice::Return(id, m.read())).is_err() {
                    break;
                }
            } else {
                m.reset();
            }
        }
    });
    tx
}

fn title(window: &Window, key: &str) {
    let text = match key {
        "live" => "实时总览",
        "disk" => "空间盘点",
        "scanning" => "正在扫描目录",
        "results" => "扫描结果",
        "history" => "任务追踪",
        "running" => "追踪中",
        "vault" => "隔离与恢复",
        _ => return,
    };
    window.set_title(&format!("{TITLE} · {text}"));
}

fn shell(state: Value) -> Result<(), Box<dyn std::error::Error>> {
    let events = EventLoopBuilder::<Notice>::with_user_event().build();
    let builder = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1180., 786.))
        .with_min_inner_size(LogicalSize::new(800., 560.))
        .with_resizable(true);
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::WindowBuilderExtWindows;
        builder.with_drag_and_drop(false)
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
    let profile = Some(taskfoot::desktop::browser_profile()?);
    #[cfg(not(windows))]
    let profile = None;
    let mut context = WebContext::new(profile);
    let ipc = events.create_proxy();
    let dropper = events.create_proxy();
    let tx = live_worker(events.create_proxy());
    let actions = service::Lane::start(events.create_proxy());
    let books = service::Lane::start(events.create_proxy());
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
                let _ = ipc.send_event(Notice::Invoke(call));
            }
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event
                && let [path] = paths.as_slice()
            {
                let _ = dropper.send_event(Notice::Drop(path.clone()));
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
        builder
            .with_browser_accelerator_keys(false)
            .with_additional_browser_args(
                "--disable-background-networking --disable-sync --no-first-run",
            )
    };
    #[cfg(any(windows, target_os = "macos"))]
    let web = builder.build(&window)?;
    #[cfg(target_os = "linux")]
    let web = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().ok_or("window not available")?)?
    };
    #[cfg(all(windows, feature = "workbench-check"))]
    let inspector = events.create_proxy();
    let mut suspended = false;
    let mut live = state["page"] == "live";
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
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
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            Event::WindowEvent {
                event: WindowEvent::Resized(_) | WindowEvent::Focused(_),
                ..
            } => {
                let asleep = window.is_minimized();
                if asleep != suspended {
                    suspended = asleep;
                    if asleep {
                        let _ = tx.try_send(None);
                    }
                    if asleep {
                        post(&web, json!({"event":"suspend","value":true}));
                    }
                    #[cfg(windows)]
                    platform::idle(&web, asleep);
                    if !asleep {
                        post(&web, json!({"event":"suspend","value":false}));
                    }
                }
            }
            Event::UserEvent(Notice::Finished(id, code)) => post(
                &web,
                json!({"event":"finished","value":{"run":id,"code":code}}),
            ),
            Event::UserEvent(Notice::Drop(path)) => {
                post(&web, json!({"event":"drop","value":path}))
            }
            Event::UserEvent(Notice::Return(id, result)) => respond(&web, id, result),
            Event::UserEvent(Notice::Invoke(req)) => {
                let Call { id, op, data } = req;
                let result = match op.as_str() {
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "capture" if testing => {
                        if preview::capture(&web, id, &data, inspector.clone()).is_ok() {
                            return;
                        }
                        Err("无法保存预览".into())
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "finish" if testing => {
                        preview::finish(&data);
                        *flow = ControlFlow::Exit;
                        return;
                    }
                    #[cfg(all(windows, feature = "workbench-check"))]
                    "resize" if testing => {
                        window.set_inner_size(LogicalSize::new(820., 590.));
                        Ok(Value::Null)
                    }
                    "title" => {
                        let name = data.as_str().unwrap_or_default();
                        title(&window, name);
                        if live && name != "live" {
                            let _ = tx.try_send(None);
                        }
                        live = name == "live";
                        Ok(Value::Null)
                    }
                    "sample" => {
                        if suspended || !live || window.is_minimized() {
                            Ok(Value::Null)
                        } else if tx.try_send(Some(id)).is_ok() {
                            return;
                        } else {
                            Err("上一轮采样仍在进行".into())
                        }
                    }
                    "pick" => {
                        let dialog = rfd::FileDialog::new()
                            .set_parent(&window)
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
    });
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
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
        let mut state = startup(&[]).unwrap();
        state["check"] = json!(true);
        state["suite"] = json!(args.get(1).and_then(|s| s.to_str()).unwrap_or("live"));
        if let Err(error) = shell(state) {
            preview::finish(&json!({"failure":error.to_string()}))
        }
        return;
    }
    let Some(state) = startup(&args) else {
        eprintln!(
            "taskfoot-gui [--dark|--light] [--scan|--history|--trace <id>|--bill <id>|<path>]"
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
