//! Bounded queues keep scans and disk I/O off of the platform event loop.
//! Nothing passed back by the page can identify a mutable item by path.
use super::{Call, Notice, ResultData, platform};
use platform::{Browse, Progress};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::LazyCell,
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

// An unchanged read still goes to the store. Keep no report cache in the
// worker and avoid sending the WebView another potentially large trace.
// This stamp is for presentation only, never for an action on a file.
fn snapshot(mut result: Value, seen: &Value) -> ResultData {
    let Some(object) = result.as_object_mut() else {
        return Err(BAD.into());
    };
    object.remove("generated_at");
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, &result).map_err(|_| BAD)?;
    let stamp = format!("{:x}", hash.finalize());
    if seen.as_str() == Some(&stamp) {
        return Ok(Value::Null);
    }
    result["revision"] = Value::String(stamp);
    Ok(result)
}

#[test]
fn snapshot_suppresses_only_unchanged_history_or_trace() {
    let first = json!({"generated_at":"earlier","rows":[{"elapsed_ms":12}],"invalid":0});
    let stamp = snapshot(first, &Value::Null).unwrap()["revision"].clone();
    let mut later = json!({"generated_at":"later","rows":[{"elapsed_ms":12}],"invalid":0});
    assert!(snapshot(later.clone(), &stamp).unwrap().is_null());
    later["invalid"] = json!(1);
    assert!(!snapshot(later.clone(), &stamp).unwrap().is_null());
    later["invalid"] = json!(0);
    later["rows"][0]["elapsed_ms"] = json!(11);
    assert_ne!(snapshot(later, &stamp).unwrap()["revision"], stamp);
    let current = json!({"row":{"run_id":"demo"},"resources":{"current":{"logical_bytes":18}}});
    let mut old = current.clone();
    old["resources"]["current"] = Value::Null;
    let seen = snapshot(old, &Value::Null).unwrap()["revision"].clone();
    assert_ne!(snapshot(current, &seen).unwrap()["revision"], seen);
}

type Sender = mpsc::SyncSender<Job>;
pub struct Lane {
    tx: LazyCell<Sender, Box<dyn FnOnce() -> Sender>>,
    active: Busy,
}

impl Lane {
    pub fn new(proxy: EventLoopProxy<Notice>, session: Uuid) -> Self {
        let active = Busy::default();
        let running = active.clone();
        Self {
            tx: LazyCell::new(Box::new(move || Self::start(running, proxy, session))),
            active,
        }
    }

    // A live-only session needs neither the scan nor the history thread.
    // Checking for pending work must not create either of them. Once used,
    // each queue keeps the same Service and ordering for this view.
    fn start(running: Busy, proxy: EventLoopProxy<Notice>, session: Uuid) -> Sender {
        let (tx, rx) = mpsc::sync_channel::<Job>(3);
        thread::spawn(move || {
            let mut service = Service::default();
            while let Ok((call, progress)) = rx.recv() {
                let id = call.id;
                let value = if progress.cancelled() {
                    Err("已取消".into())
                } else {
                    service.handle(call, &progress, &proxy)
                };
                let result = super::reply(id, value);
                running.lock().unwrap().remove(&id);
                if proxy.send_event(Notice::Return(session, result)).is_err() {
                    break;
                }
            }
        });
        tx
    }
    #[cfg(windows)]
    pub fn busy(&self) -> bool {
        !self.active.lock().is_ok_and(|active| active.is_empty())
    }
    pub fn send(&self, call: Call) -> bool {
        let tx = LazyCell::force(&self.tx);
        // Register before queueing. Cancel must also reach a request waiting
        // behind a scan, even before the worker has received it.
        let id = call.id;
        let mut active = self.active.lock().unwrap();
        if active.contains_key(&id) {
            return false;
        }
        let progress = Arc::new(Progress::default());
        active.insert(id, progress.clone());
        if tx.try_send((call, progress)).is_err() {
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
    #[cfg(windows)]
    Isolate(String),
    #[cfg(windows)]
    Held {
        id: Uuid,
        restore: bool,
    },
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
    #[cfg(windows)]
    cache_targets: HashMap<Uuid, taskfoot::space::CacheTarget>,
    browse: Option<Arc<Browse>>,
    basket: super::basket::Basket,
    revision: String,
    stale: bool,
    pending: Option<Pending>,
    workspaces: HashMap<Uuid, PathBuf>,
    worktree_paths: HashMap<String, PathBuf>,
}
impl Service {
    fn handle(&mut self, call: Call, p: &Progress, proxy: &EventLoopProxy<Notice>) -> ResultData {
        let Call { op, data, .. } = call;
        match op.as_str() {
            #[cfg(windows)]
            "space_observation" => {
                use taskfoot::space::{Scope, observe};
                let scope = match string(&data, "mode")? {
                    "drives" => Scope::Drives,
                    "discover" => Scope::Discover,
                    "folder" => Scope::Folder(string(&data, "root")?.into()),
                    _ => return Err(BAD.into()),
                };
                Ok(observe(scope, true, p)?.into_workbench(&mut self.cache_targets))
            }
            #[cfg(windows)]
            "reveal_cache" => {
                let key = parse_id(std::ffi::OsStr::new(string(&data, "key")?)).ok_or(BAD)?;
                let target = self.cache_targets.get(&key).ok_or(CHANGED)?;
                target.locate(platform::reveal)?;
                Ok(Value::Null)
            }
            #[cfg(windows)]
            "open_bin" => {
                platform::open_bin()?;
                Ok(Value::Null)
            }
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
            "worktrees" => {
                let target = if let Ok(root) = string(&data, "root") {
                    PathBuf::from(root)
                } else if let Some(b) = self.browse.as_deref() {
                    b.root().to_path_buf()
                } else {
                    std::env::current_dir().map_err(|_| BAD.to_owned())?
                };
                let (value, paths) = platform::worktrees(&target, p)?;
                if p.cancelled() {
                    return Err("已停止体检".into());
                }
                self.worktree_paths = paths;
                Ok(value)
            }
            "worktree_reveal" => {
                let path = self
                    .worktree_paths
                    .get(string(&data, "key")?)
                    .ok_or(CHANGED)?;
                platform::reveal_dir(path)?;
                Ok(Value::Null)
            }
            "worktree_scan" => {
                self.pending = None;
                let path = self
                    .worktree_paths
                    .get(string(&data, "key")?)
                    .cloned()
                    .ok_or(CHANGED)?;
                let (browse, mut value) = Browse::scan(&path, p)?;
                if p.cancelled() {
                    return Err("已停止扫描".into());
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
            #[cfg(windows)]
            "guard_status" | "guard_save" | "guard_off" => {
                let cwd = PathBuf::from(string(&data, "cwd")?);
                if !cwd.is_absolute() || !platform::safe_workspace(&cwd) {
                    return Err("请先选择可访问的本地工作目录".into());
                }
                let storage = match &data["storage"] {
                    Value::Null => None,
                    Value::String(path) if !path.is_empty() => Some(PathBuf::from(path)),
                    _ => return Err("请重新选择存储文件夹".into()),
                };
                taskfoot::desktop::storage_policy(
                    &cwd,
                    &op,
                    storage,
                    data["minimum"].as_u64(),
                    data["reuse"] == true,
                )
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
                let result = platform::history(&op, &data, p, workspace.as_deref())?;
                if matches!(op.as_str(), "history" | "trace") {
                    snapshot(result, &data["seen"])
                } else {
                    Ok(result)
                }
            }
            "prepare" => {
                self.pending = None;
                let action = match string(&data, "kind")? {
                    "batch" => Action::Batch,
                    #[cfg(windows)]
                    "isolate" => Action::Isolate(string(&data, "key")?.to_owned()),
                    #[cfg(windows)]
                    op @ ("restore_project" | "discard_project") => Action::Held {
                        id: parse_id(std::ffi::OsStr::new(string(&data, "recovery")?))
                            .ok_or(BAD)?,
                        restore: op == "restore_project",
                    },
                    "recycle" => Action::Recycle(string(&data, "key")?.to_owned()),
                    op @ ("hold" | "restore" | "discard") => Action::Cache {
                        op: op.to_owned(),
                        run: run_id(&data)?,
                        token: string(&data, "token")?.to_owned(),
                        workspace: self.workspace(&data),
                    },
                    _ => return Err(BAD.into()),
                };
                let review = self.apply(&action, p, None)?;
                if p.cancelled() {
                    return Err("已取消检查".into());
                }
                if !review["block"].is_null() {
                    return Ok(json!({"ticket":null,"review":review}));
                }
                let key = Uuid::new_v4();
                let mut result = json!({"ticket":key,"review":review});
                if let Some(public) = result["review"].as_object_mut() {
                    public.remove("seal");
                }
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
                // Product commits revalidate the complete bound snapshot and
                // sharing state on the actual move handle. Avoid a third walk.
                #[cfg(windows)]
                if matches!(item.action, Action::Isolate(_) | Action::Held { .. }) {
                    let answer = self.apply(&item.action, p, Some(&item.review))?;
                    self.stale = true;
                    return Ok(answer);
                }
                if self.apply(&item.action, p, None)? != item.review {
                    return Err(CHANGED.into());
                }
                if item.action == Action::Batch {
                    let receipt = self.basket.apply(&item.review, p)?;
                    self.stale = true;
                    return Ok(receipt);
                }
                let result = self.apply(&item.action, p, Some(&item.review))?;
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
    fn apply(&self, action: &Action, p: &Progress, approved: Option<&Value>) -> ResultData {
        let commit = approved.is_some();
        match action {
            Action::Batch => self.basket.preview(p),
            #[cfg(windows)]
            Action::Isolate(key) => self.current()?.assess(key, p, commit),
            #[cfg(windows)]
            Action::Held { id, restore } => {
                let seal = approved
                    .map(|review| review["seal"].as_str().ok_or(CHANGED))
                    .transpose()?;
                platform::manage_held(*id, *restore, p, seal)
            }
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
    #[cfg(windows)]
    taskfoot::desktop::check_storage(&cwd)?;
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
    let started = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = started.clone();
    let lane = Lane {
        tx: LazyCell::new(Box::new(move || {
            flag.set(true);
            tx
        })),
        active: Busy::default(),
    };
    #[cfg(windows)]
    assert!(!lane.busy());
    assert!(lane.control(123, true).is_none());
    assert!(!started.get());
    let request = |id| Call {
        id,
        op: "scan".into(),
        data: json!({}),
    };
    assert!(lane.send(request(1)));
    assert!(started.get());
    assert!(!lane.send(request(1)));
    assert!(!lane.send(request(2)));
    assert!(lane.control(2, true).is_none());
    assert!(lane.control(1 + (1u64 << 32), true).is_none());
    assert_eq!(lane.control(1, true), Some(0));
    assert!(rx.try_recv().unwrap().1.cancelled());
}
