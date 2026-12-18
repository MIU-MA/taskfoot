//! Bounded queues keep scans and disk I/O off of the platform event loop.
//! Nothing passed back by the page can identify a mutable item by path.
use super::{Call, Notice, ResultData, platform};
use platform::{Browse, Progress};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use tao::event_loop::EventLoopProxy;
use taskfoot::contracts::{parse_id, safe_display};
use uuid::Uuid;

pub const CHANGED: &str = "项目已变化或无法核对，请刷新后再试";
const BAD: &str = "请求不完整，请重新选择";
type Job = (Call, Arc<Progress>);
type Busy = Arc<Mutex<HashMap<u32, Arc<Progress>>>>;

pub struct Lane {
    tx: mpsc::SyncSender<Job>,
    active: Busy,
}

impl Lane {
    pub fn start(proxy: EventLoopProxy<Notice>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Job>(3);
        let active = Busy::default();
        let running = active.clone();
        thread::spawn(move || {
            let mut service = Service::default();
            while let Ok((call, progress)) = rx.recv() {
                let id = call.id;
                let value = if progress.cancelled() {
                    Err("已取消".into())
                } else {
                    service.handle(call, &progress, &proxy)
                };
                running.lock().unwrap().remove(&id);
                if proxy.send_event(Notice::Return(id, value)).is_err() {
                    break;
                }
            }
        });
        Self { tx, active }
    }
    pub fn send(&self, call: Call) -> bool {
        // Register before queueing. Cancel must also reach a request waiting
        // behind a scan, even before the worker has received it.
        let id = call.id;
        let mut active = self.active.lock().unwrap();
        if active.contains_key(&id) {
            return false;
        }
        let progress = Arc::new(Progress::default());
        active.insert(id, progress.clone());
        if self.tx.try_send((call, progress)).is_err() {
            active.remove(&id);
            return false;
        }
        true
    }
    pub fn control(&self, id: u64, cancel: bool) -> Option<usize> {
        let b = self.active.lock().ok()?;
        let p = b.get(&u32::try_from(id).ok()?)?;
        if cancel {
            p.cancel()
        }
        Some(p.entries())
    }
}

pub fn string<'a>(data: &'a Value, key: &str) -> Result<&'a str, String> {
    data[key]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() < 32768 && safe_display(v))
        .ok_or_else(|| BAD.to_string())
}

pub fn run_id(data: &Value) -> Result<Uuid, String> {
    parse_id(std::ffi::OsStr::new(string(data, "run")?)).ok_or_else(|| BAD.into())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Batch,
    Recycle(String),
    Cache {
        op: String,
        run: Uuid,
        token: String,
        workspace: Option<PathBuf>,
    },
}

#[derive(Debug)]
struct Pending {
    key: Uuid,
    since: Instant,
    action: Action,
    review: Value,
}

impl Pending {
    fn take(slot: &mut Option<Self>, data: &Value) -> Result<Self, String> {
        let item = slot.take().ok_or(CHANGED)?;
        if data["approved"] != true
            || item.since.elapsed() > Duration::from_secs(90)
            || data["ticket"] != item.key.to_string()
        {
            return Err("确认已失效，请重新检查".into());
        }
        Ok(item)
    }
}

#[derive(Default)]
struct Service {
    browse: Option<Arc<Browse>>,
    basket: super::basket::Basket,
    revision: String,
    stale: bool,
    pending: Option<Pending>,
    workspaces: HashMap<Uuid, PathBuf>,
}
impl Service {
    fn handle(&mut self, call: Call, p: &Progress, proxy: &EventLoopProxy<Notice>) -> ResultData {
        let Call { op, data, .. } = call;
        match op.as_str() {
            "places" => platform::places(),
            "scan" | "drill" => {
                self.pending = None;
                let (browse, mut value) = match op.as_str() {
                    "drill" => self.current()?.drill(string(&data, "key")?, p)?,
                    #[cfg(windows)]
                    "scan" if data.get("run").is_some() => {
                        Browse::registered(run_id(&data)?, string(&data, "dir")?, p)?
                    }
                    _ => Browse::scan(std::path::Path::new(string(&data, "root")?), p)?,
                };
                if p.cancelled() {
                    return Err("已停止扫描".into());
                }
                // We still rescan every entry. Reuse an exact displayed projection
                // only on an explicit refresh of the matching view, never a drill.
                if op == "scan"
                    && data["revision"] == self.revision
                    && let Some(old) = self.browse.as_ref()
                {
                    if !self.stale && old.equivalent(&browse) {
                        return Ok(json!({"unchanged":true,"elapsed":value["elapsed"]}));
                    }
                    #[cfg(windows)]
                    {
                        value["difference"] = old.compare(&browse);
                    }
                }
                #[cfg(windows)]
                browse.restore_marks(&self.basket, &mut value);
                self.stale = false;
                self.revision = Uuid::new_v4().to_string();
                value["revision"] = json!(self.revision);
                value["basket"] = self.basket.snapshot();
                self.browse = Some(Arc::new(browse));
                Ok(value)
            }
            "probe" => self.current()?.probe(string(&data, "key")?, p),
            "mark" => {
                if self.stale {
                    return Err(CHANGED.into());
                }
                self.pending = None;
                self.basket
                    .select(self.browse.as_ref().ok_or(CHANGED)?, string(&data, "key")?)
            }
            "unmark" => {
                self.pending = None;
                Ok(self.basket.remove(string(&data, "key")?))
            }
            "empty_basket" => {
                self.pending = None;
                self.basket.clear();
                Ok(json!([]))
            }
            "reveal" => {
                self.current()?.reveal(string(&data, "key")?)?;
                Ok(Value::Null)
            }
            "launch" => {
                let (id, cwd) = launch(&data, proxy)?;
                if self.workspaces.len() >= 128 {
                    self.workspaces.clear();
                }
                self.workspaces.insert(id, cwd);
                Ok(json!(id))
            }
            "history" | "trace" | "verify" | "vault" | "plan" => {
                let workspace = self.workspace(&data);
                platform::history(&op, &data, p, workspace.as_deref())
            }
            "prepare" => {
                self.pending = None;
                let action = match string(&data, "kind")? {
                    "batch" => Action::Batch,
                    "recycle" => Action::Recycle(string(&data, "key")?.to_owned()),
                    op @ ("hold" | "restore" | "discard") => Action::Cache {
                        op: op.to_owned(),
                        run: run_id(&data)?,
                        token: string(&data, "token")?.to_owned(),
                        workspace: self.workspace(&data),
                    },
                    _ => return Err(BAD.into()),
                };
                let review = self.apply(&action, p, false)?;
                let key = Uuid::new_v4();
                let result = json!({"ticket":key,"review":review});
                self.pending = Some(Pending {
                    key,
                    action,
                    since: Instant::now(),
                    review,
                });
                Ok(result)
            }
            "confirm" => {
                let item = Pending::take(&mut self.pending, &data)?;
                if self.apply(&item.action, p, false)? != item.review {
                    return Err(CHANGED.into());
                }
                if item.action == Action::Batch {
                    let receipt = self.basket.apply(&item.review, p)?;
                    self.stale = true;
                    return Ok(receipt);
                }
                let result = self.apply(&item.action, p, true)?;
                if matches!(item.action, Action::Recycle(_)) {
                    self.stale = true;
                }
                Ok(result)
            }
            "dismiss" => {
                self.pending = None;
                Ok(Value::Null)
            }
            _ => Err("不支持的请求".into()),
        }
    }
    fn workspace(&self, data: &Value) -> Option<PathBuf> {
        if let Ok(ws) = string(data, "cwd") {
            return Some(ws.into());
        }
        self.workspaces
            .get(&run_id(data).ok()?)
            .cloned()
            .or_else(|| std::env::current_dir().ok())
    }
    fn current(&self) -> Result<&Browse, String> {
        if self.stale {
            return Err(CHANGED.into());
        }
        self.browse.as_deref().ok_or_else(|| CHANGED.into())
    }
    fn apply(&self, action: &Action, p: &Progress, commit: bool) -> ResultData {
        match action {
            Action::Batch => self.basket.preview(p),
            Action::Recycle(key) => self.current()?.recycle(key, p, commit),
            Action::Cache {
                op,
                run,
                token,
                workspace,
            } => platform::manage(op, *run, token, workspace.as_deref(), commit),
        }
    }
}

fn launch(data: &Value, proxy: &EventLoopProxy<Notice>) -> Result<(Uuid, PathBuf), String> {
    let command = string(data, "command")?.trim();
    let argv = platform::split(command)?;
    let label = data["label"].as_str().unwrap_or("").trim();
    if label.len() > 256
        || !safe_display(label)
        || label.starts_with("--")
        || label.contains(['\\', '/', ':'])
    {
        return Err("请用简短的任务名，去掉斜杠和冒号".into());
    }
    let seconds = data["watch"]
        .as_u64()
        .filter(|s| (2..=3600).contains(s))
        .ok_or("观察时长应在 2 到 3600 秒之间")?;
    let cwd = PathBuf::from(string(data, "cwd")?);
    if !cwd.is_absolute() || !platform::safe_workspace(&cwd) {
        return Err("请选择可访问的本地工作目录，避开系统目录、主目录和链接".into());
    }
    let id = Uuid::new_v4();
    let mut command = Command::new(std::env::current_exe().map_err(|_| "无法定位应用程序")?);
    command
        .arg("--internal-run")
        .arg(id.to_string())
        .args(["run", "--brief", "--watch"])
        .arg(seconds.to_string());
    if !label.is_empty() {
        command.args(["--label", label]);
    }
    command
        .arg("--")
        .args(argv)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "无法启动追踪器，请检查工作目录及权限")?;
    let ui = proxy.clone();
    thread::spawn(move || {
        let status = child.wait().ok().and_then(|s| s.code());
        let _ = ui.send_event(Notice::Finished(id, status));
    });
    Ok((id, cwd))
}

#[test]
fn confirmation_is_expiring_bound_to_the_prepared_item_and_consumed_on_failure() {
    let key = Uuid::new_v4();
    let fresh = || {
        Some(Pending {
            key,
            since: Instant::now(),
            action: Action::Recycle("original".into()),
            review: json!({}),
        })
    };
    let mut slot = fresh();
    let data = json!({"ticket":key,"approved":true,"key":"replacement"});
    assert_eq!(
        Pending::take(&mut slot, &data).unwrap().action,
        Action::Recycle("original".into())
    );
    assert!(Pending::take(&mut slot, &data).is_err());
    for invalid in [
        json!({"ticket":key}),
        json!({"ticket":"123","approved":true}),
    ] {
        let mut slot = fresh();
        assert!(Pending::take(&mut slot, &invalid).is_err() && slot.is_none());
    }
    let mut slot = fresh();
    slot.as_mut().unwrap().since -= Duration::from_secs(91);
    assert!(Pending::take(&mut slot, &data).is_err());
}

#[test]
fn cancellation_reaches_the_queue_without_overwriting_an_active_id() {
    let (tx, rx) = mpsc::sync_channel(1);
    let lane = Lane {
        tx,
        active: Busy::default(),
    };
    let request = |id| Call {
        id,
        op: "scan".into(),
        data: json!({}),
    };
    assert!(lane.send(request(1)));
    assert!(!lane.send(request(1)));
    assert!(!lane.send(request(2)));
    assert!(lane.control(2, true).is_none());
    assert!(lane.control(1 + (1u64 << 32), true).is_none());
    assert_eq!(lane.control(1, true), Some(0));
    assert!(rx.try_recv().unwrap().1.cancelled());
}
