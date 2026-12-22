//! Prevention is scoped to the exact working directory, never a project file.
//! Only the private pool registry stores the selected parent path. Run records
//! carry opaque keys and identities, never a reusable path from the command.
use crate::{
    contracts::{Budget, DirectoryId, safe_display},
    disk::{
        self,
        selection::{self, Pinned},
    },
    store::{self, StateDir},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Component, Path, PathBuf, Prefix},
    time::Duration,
};
use uuid::Uuid;

const BAD: &str = "防护记录无法核验。请检查本机 TaskFoot 存储，未启动程序";
const CHANGED: &str =
    "存储位置不可用或身份已变化。请恢复原位置或为这个工作目录另选位置，未回退到默认盘";
const LOCATION: &str = "请选择已存在的本地 NTFS 文件夹，避开盘根、链接、工作目录和 TaskFoot 状态区";
const BUSY: &str = "正在更新防护设置，请稍后重试";
const MAX_GIB: u64 = 1_048_576;
pub(crate) const LOW: &str = "存储盘可用空间低于启动门槛，程序未启动";
pub(crate) type Result<T> = std::result::Result<T, String>;

#[derive(Default, Debug, Clone)]
pub(crate) struct Options {
    pub storage: Option<PathBuf>,
    pub min_free_gib: Option<u64>,
    pub reuse_cargo: bool,
}
impl Options {
    pub fn active(&self) -> bool {
        self.storage.is_some() || self.reuse_cargo || self.min_free_gib.is_some()
    }
    pub fn parse_field(
        &mut self,
        flag: &str,
        args: &mut impl Iterator<Item = std::ffi::OsString>,
    ) -> Option<()> {
        match flag {
            "--storage" if self.storage.is_none() => {
                let value = args.next()?;
                if value.is_empty() || value.to_str()?.starts_with("--") {
                    return None;
                }
                self.storage = Some(PathBuf::from(value));
            }
            "--min-free-gib" if self.min_free_gib.is_none() => {
                let value = args.next()?.into_string().ok()?;
                if !value.bytes().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                self.min_free_gib = Some(value.parse::<u64>().ok().filter(|v| *v <= MAX_GIB)?);
            }
            "--reuse-cargo" if !self.reuse_cargo => self.reuse_cargo = true,
            _ => return None,
        }
        Some(())
    }
}

#[derive(Debug)]
pub(crate) enum Action {
    Status,
    Set(Options),
    Off,
}
pub fn parse(args: Vec<std::ffi::OsString>) -> Option<Action> {
    let mut args = args.into_iter();
    match args
        .next()
        .as_deref()
        .map(|s| s.to_str())
        .unwrap_or(Some("status"))?
    {
        "status" if args.next().is_none() => Some(Action::Status),
        "off" if args.next().is_none() => Some(Action::Off),
        "set" => {
            let mut o = Options::default();
            while let Some(flag) = args.next() {
                o.parse_field(flag.to_str()?, &mut args)?;
            }
            o.active().then_some(Action::Set(o))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Location {
    pub pool: Uuid,
    pub home: DirectoryId,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub location: Option<Location>,
    pub drive: char,
    pub min_free_gib: u64,
    pub free_before_bytes: u64,
    pub reuse_cargo: bool,
    pub cache_before_bytes: Option<u64>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pool {
    version: u8,
    workspace: DirectoryId,
    parent: PathBuf,
    parent_id: DirectoryId,
    root_id: DirectoryId,
    cache_id: DirectoryId,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    version: u8,
    workspace: DirectoryId,
    enabled: bool,
    pool: Option<Uuid>,
    min_free_gib: u64,
    reuse_cargo: bool,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn key(parts: &[DirectoryId]) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"TaskFoot storage v1");
    for id in parts {
        hash.update(id.volume.to_le_bytes());
        hash.update(id.file_id);
    }
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    Uuid::from_bytes(bytes)
}
fn policy_name(workspace: DirectoryId) -> String {
    format!("project-{}.json", key(&[workspace]))
}
fn pool_name(id: Uuid) -> String {
    format!("pool-{id}.json")
}

fn local() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| BAD.into())
}
fn drive(path: &Path) -> Option<char> {
    if !path.is_absolute() {
        return None;
    }
    if let Some(Component::Prefix(p)) = path.components().next()
        && let Prefix::Disk(letter) = p.kind()
    {
        return Some(letter.to_ascii_uppercase() as char);
    }
    None
}
fn valid_path(path: &Path) -> bool {
    drive(path).is_some()
        && path.to_str().is_some_and(safe_display)
        && path.components().all(|c| match c {
            Component::Prefix(_) | Component::RootDir => true,
            Component::Normal(v) => v.to_str().is_some_and(disk::valid_location),
            _ => false,
        })
}
fn check_space(letter: char, volume: u64) -> Result<u64> {
    let (_, _, free) = crate::space::fixed_free(letter as u8)
        .filter(|(_, serial, _)| *serial == volume)
        .ok_or(CHANGED)?;
    Ok(free)
}
fn threshold(letter: char, free: u64, minimum: u64) -> Result<()> {
    if free < minimum.saturating_mul(1 << 30) {
        Err(format!(
            "{LOW}。{letter} 盘可用 {}，要求至少 {minimum} GiB",
            crate::report::size(free)
        ))
    } else {
        Ok(())
    }
}
fn optional<T: serde::de::DeserializeOwned>(d: &StateDir, name: &str) -> io::Result<Option<T>> {
    match d.read_limited(name, 64 * 1024) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn saved(workspace: DirectoryId) -> Result<Option<Policy>> {
    let dir = match StateDir::guard(false) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BAD.into()),
    };
    let item = optional::<Policy>(&dir, &policy_name(workspace)).map_err(|_| BAD)?;
    if let Some(p) = &item
        && (p.version != 1
            || p.workspace != workspace
            || p.min_free_gib > MAX_GIB
            || p.reuse_cargo && p.pool.is_none()
            || !p.enabled && (p.pool.is_some() || p.min_free_gib != 0))
    {
        return Err(BAD.into());
    }
    Ok(item.filter(|p| p.enabled))
}

impl Pool {
    fn id(&self) -> Uuid {
        key(&[self.workspace, self.parent_id])
    }
    fn root(&self) -> PathBuf {
        self.parent.join(format!("TaskFoot-{}", self.id().simple()))
    }
    fn cache(&self) -> PathBuf {
        self.root().join("cargo")
    }
    fn valid(&self, id: Uuid) -> bool {
        self.version == 1
            && self.id() == id
            && valid_path(&self.parent)
            && self.root_id.volume == self.parent_id.volume
            && self.cache_id.volume == self.root_id.volume
    }
    fn read(id: Uuid) -> io::Result<Self> {
        let dir = StateDir::guard(false)?;
        let p: Self = dir.read_limited(&pool_name(id), 64 * 1024)?;
        if !p.valid(id) {
            return Err(invalid());
        }
        Ok(p)
    }
    fn pin(&self) -> Result<Pinned> {
        let _parent = selection::directory(&self.parent, self.parent_id).map_err(|_| CHANGED)?;
        selection::directory(&self.root(), self.root_id).map_err(|_| CHANGED.into())
    }
    fn open(id: Uuid, cwd: &Path, workspace: DirectoryId) -> Result<Self> {
        let p = Self::read(id).map_err(|_| BAD)?;
        if p.workspace != workspace {
            return Err(BAD.into());
        }
        let _guard = p.pin()?;
        validate_parent(&p.parent, cwd)?;
        Ok(p)
    }
}

fn validate_parent(path: &Path, cwd: &Path) -> Result<DirectoryId> {
    if !valid_path(path) || !disk::disjoint(path, cwd).unwrap_or(false) {
        return Err(LOCATION.into());
    }
    let id = disk::outside_state(path, &local()?).map_err(|_| LOCATION)?;
    check_space(drive(path).ok_or(LOCATION)?, id.volume)?;
    Ok(id)
}

fn enroll(path: &Path, cwd: &Path, workspace: DirectoryId) -> Result<Pool> {
    let parent_id = validate_parent(path, cwd)?;
    let parent = selection::directory(path, parent_id).map_err(|_| LOCATION)?;
    let id = key(&[workspace, parent_id]);
    let d = StateDir::guard(true).map_err(|_| BAD)?;
    let lookup = || optional::<Pool>(&d, &pool_name(id)).map_err(|_| BAD);
    if lookup()?.is_some() {
        return Pool::open(id, cwd, workspace);
    }
    let _writer = crate::space::write_lock(&d).map_err(|_| BUSY)?;
    if lookup()?.is_some() {
        return Pool::open(id, cwd, workspace);
    }
    // The local registration is create-only. Never adopt a pre-existing
    // cache, even an empty one with the expected name.
    let root = parent.path().join(format!("TaskFoot-{}", id.simple()));
    fs::create_dir(&root).map_err(|_| "无法新建独立存储区，请选择另一处可写的普通目录")?;
    let root_id = disk::directory_id(&root).map_err(|_| CHANGED)?;
    let _pin = selection::directory(&root, root_id).map_err(|_| CHANGED)?;
    let cargo = root.join("cargo");
    fs::create_dir(&cargo).map_err(|_| CHANGED)?;
    let cache_id = disk::directory_id(&cargo).map_err(|_| CHANGED)?;
    let pool = Pool {
        version: 1,
        workspace,
        parent: parent.path().into(),
        parent_id,
        root_id,
        cache_id,
    };
    d.publish(&pool_name(id), &pool).map_err(|_| BAD)?;
    Ok(pool)
}

pub(crate) fn data_path(place: &Location, id: Uuid) -> io::Result<PathBuf> {
    let p = Pool::read(place.pool)?;
    if p.root_id.volume != place.home.volume {
        return Err(invalid());
    }
    // Never open this path purely to read an old bill. All operating paths
    // validate the volume and ID again, including the directory chain.
    Ok(p.root().join(id.to_string()))
}

/// Validate both the registry root and the run folder. A moved original
/// child reinserted under a replacement parent must not pass verification.
pub(crate) fn pin_location(place: &Location, id: Uuid) -> io::Result<Pinned> {
    let p = Pool::read(place.pool)?;
    let root = p.pin().map_err(|_| invalid())?;
    selection::directory(&root.path().join(id.to_string()), place.home).map_err(|_| invalid())
}

pub(crate) struct Plan {
    pool: Option<Pool>,
    pub drive: char,
    volume: u64,
    pub minimum: u64,
    pub reuse: bool,
    pub free: u64,
}

fn measure_cache(p: &Pool) -> Option<u64> {
    let path = p.cache();
    let _held = selection::directory(&path, p.cache_id).ok()?;
    let data = disk::scan(
        &path,
        Budget {
            max_entries: 24_000,
            max_duration: Duration::from_millis(350),
        },
    )
    .ok()?;
    (data.complete && disk::directory_id(&path).ok() == Some(p.cache_id))
        .then_some(data.logical_bytes)
}

impl Plan {
    fn resolve(
        cwd: &Path,
        options: &Options,
        prior: Option<Policy>,
        workspace: DirectoryId,
        check: bool,
    ) -> Result<Self> {
        let minimum = options
            .min_free_gib
            .unwrap_or(0)
            .max(prior.as_ref().map_or(0, |p| p.min_free_gib));
        if minimum > MAX_GIB {
            return Err("空间门槛超出范围".into());
        }
        let reuse = options.reuse_cargo || prior.as_ref().is_some_and(|p| p.reuse_cargo);
        let requested = options.storage.as_deref();
        if let Some(path) = requested {
            let id = validate_parent(path, cwd)?;
            if check {
                let letter = drive(path).ok_or(LOCATION)?;
                threshold(letter, check_space(letter, id.volume)?, minimum)?;
            }
        }
        let pool = if let Some(path) = requested {
            Some(enroll(path, cwd, workspace)?)
        } else if let Some(id) = prior.and_then(|p| p.pool) {
            Some(Pool::open(id, cwd, workspace)?)
        } else {
            None
        };
        if reuse && pool.is_none() {
            return Err("复用 Cargo 缓存前，请用 --storage 指定项目外的本地存储目录".into());
        }
        let (letter, volume) = match &pool {
            Some(p) => {
                if reuse {
                    selection::directory(&p.cache(), p.cache_id).map_err(|_| CHANGED)?;
                }
                (drive(&p.parent).ok_or(CHANGED)?, p.root_id.volume)
            }
            None => {
                let base = local()?;
                (
                    drive(&base).ok_or(LOCATION)?,
                    disk::directory_id(&base).map_err(|_| LOCATION)?.volume,
                )
            }
        };
        let free = check_space(letter, volume)?;
        if check {
            threshold(letter, free, minimum)?
        }
        Ok(Self {
            pool,
            drive: letter,
            volume,
            minimum,
            reuse,
            free,
        })
    }
    pub fn create(&self, id: Uuid) -> io::Result<(Binding, Option<Pinned>)> {
        let mut cache_before_bytes = None;
        let (location, pinned) = if let Some(p) = &self.pool {
            let parent = p.pin().map_err(|_| invalid())?;
            let path = parent.path().join(id.to_string());
            fs::create_dir(&path)?;
            let home = disk::directory_id(&path)?;
            let pinned = selection::directory(&path, home).map_err(|_| invalid())?;
            if self.reuse {
                cache_before_bytes = measure_cache(p);
            }
            (Some(Location { pool: p.id(), home }), Some(pinned))
        } else {
            (None, None)
        };
        Ok((
            Binding {
                location,
                drive: self.drive,
                min_free_gib: self.minimum,
                free_before_bytes: self.free,
                reuse_cargo: self.reuse,
                cache_before_bytes,
            },
            pinned,
        ))
    }
    pub(crate) fn cache(&self) -> Option<(PathBuf, DirectoryId)> {
        self.pool
            .as_ref()
            .filter(|_| self.reuse)
            .map(|p| (p.cache(), p.cache_id))
    }
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(p) = &self.pool {
            let _root = p.pin()?;
            if self.reuse {
                selection::directory(&p.cache(), p.cache_id).map_err(|_| CHANGED)?;
            }
        }
        threshold(
            self.drive,
            check_space(self.drive, self.volume)?,
            self.minimum,
        )
    }
    pub(crate) fn preview(&self) -> String {
        format!(
            "{} 盘可用 {} · 启动至少 {} GiB · {}{}",
            self.drive,
            crate::report::size(self.free),
            self.minimum,
            if self.pool.is_some() {
                "使用指定存储区"
            } else {
                "默认存储区"
            },
            if self.reuse {
                " · Cargo 同项目复用"
            } else {
                ""
            }
        )
    }
}

/// On machines that have never opted in the fast path creates no state.
pub(crate) fn prepare(cwd: &Path, options: &Options, isolated: bool) -> Result<Option<Plan>> {
    let workspace = match disk::directory_id(cwd) {
        Ok(id) => id,
        Err(_)
            if !options.active()
                && matches!(StateDir::guard(false), Err(e) if e.kind()==io::ErrorKind::NotFound) =>
        {
            return Ok(None);
        }
        Err(_) => return Err("无法核对当前工作目录的防护设置".into()),
    };
    let mut prior = saved(workspace)?;
    if isolated && let Some(p) = &mut prior {
        p.reuse_cargo = false;
    }
    if prior.is_none() && !options.active() {
        return Ok(None);
    }
    Plan::resolve(cwd, options, prior, workspace, true).map(Some)
}

fn response(plan: Option<&Plan>, local_view: bool) -> Value {
    let Some(p) = plan else {
        return json!({"schema_version":1,"enabled":false,"allowed":true,"reuse_cargo":false,"min_free_gib":0,"summary":"使用默认临时目录，未设置启动门槛"});
    };
    let result = threshold(p.drive, p.free, p.minimum);
    let mut v = json!({"schema_version":1,"enabled":true,"allowed":result.is_ok(),"drive":p.drive,
        "free_bytes":p.free,"min_free_gib":p.minimum,"reuse_cargo":p.reuse,"relocated":p.pool.is_some(),
        "summary":result.err().unwrap_or_else(||p.preview())});
    if local_view && let Some(pool) = &p.pool {
        v["storage"] = json!(pool.parent);
        v["area"] = json!(pool.root());
    }
    v
}

pub(crate) fn configure(cwd: &Path, action: Action, local_view: bool) -> Result<Value> {
    let workspace = disk::directory_id(cwd).map_err(|_| "请选择可读的本地工作目录")?;
    if matches!(action, Action::Status) {
        let policy = saved(workspace)?;
        return match policy {
            None => Ok(response(None, local_view)),
            Some(p) => Ok(response(
                Some(&Plan::resolve(
                    cwd,
                    &Options::default(),
                    Some(p),
                    workspace,
                    false,
                )?),
                local_view,
            )),
        };
    }
    let plan = match action {
        Action::Set(o) if o.active() => Some(Plan::resolve(cwd, &o, None, workspace, false)?),
        Action::Off => None,
        _ => return Err("请指定存储位置或启动门槛".to_owned()),
    };
    let policy = Policy {
        version: 1,
        workspace,
        enabled: plan.is_some(),
        pool: plan.as_ref().and_then(|p| p.pool.as_ref().map(Pool::id)),
        min_free_gib: plan.as_ref().map_or(0, |p| p.minimum),
        reuse_cargo: plan.as_ref().is_some_and(|p| p.reuse),
    };
    let state = StateDir::guard(true).map_err(|_| BAD)?;
    let _lock = crate::space::write_lock(&state).map_err(|_| BUSY)?;
    if disk::directory_id(cwd).ok() != Some(workspace) {
        return Err(BAD.into());
    }
    let name = policy_name(workspace);
    if let Some(old) = optional::<Policy>(&state, &name).map_err(|_| BAD)?
        && (old.workspace != workspace || old.version != 1)
    {
        return Err(BAD.into());
    }
    state
        .publish_bytes(&name, &serde_json::to_vec(&policy).map_err(|_| BAD)?, true)
        .map_err(|_| BAD)?;
    Ok(response(plan.as_ref(), local_view))
}

pub fn cli(action: Action, as_json: bool) -> i32 {
    let status = matches!(action, Action::Status);
    let result = std::env::current_dir()
        .map_err(|_| LOCATION.to_owned())
        .and_then(|cwd| configure(&cwd, action, !as_json));
    let v = match result {
        Ok(v) => v,
        Err(err) => return crate::failure(as_json, 4, "guard_unavailable", &err),
    };
    if as_json {
        println!("{v}")
    } else {
        println!("目录防护    {}", v["summary"].as_str().unwrap_or_default());
        if let Some(path) = v["area"].as_str() {
            println!("存储区      {path}")
        }
        if v["enabled"] == true {
            println!("作用范围    当前工作目录。门槛只检查启动时余量。已运行的命令不会被终止。");
        } else if !status {
            println!("原有文件与账单已保留。")
        }
    }
    if status && v["allowed"] == false {
        4
    } else {
        0
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Evidence {
    pub drive: char,
    pub min_free_gib: u64,
    pub relocated: bool,
    pub free_before_bytes: u64,
    pub free_after_bytes: Option<u64>,
    pub reuse_cargo: bool,
    pub cache_before_bytes: Option<u64>,
    pub cache_after_bytes: Option<u64>,
}

impl Binding {
    pub fn valid(&self, temp: DirectoryId) -> bool {
        self.drive.is_ascii_uppercase()
            && self.min_free_gib <= MAX_GIB
            && self.free_before_bytes >= self.min_free_gib.saturating_mul(1 << 30)
            && self
                .location
                .as_ref()
                .is_none_or(|l| l.home.volume == temp.volume && l.home.file_id != [0; 16])
            && (!self.reuse_cargo || self.location.is_some())
            && (self.reuse_cargo || self.cache_before_bytes.is_none())
    }
    pub fn cache(&self) -> io::Result<Option<PathBuf>> {
        if !self.reuse_cargo {
            return Ok(None);
        }
        let place = self.location.as_ref().ok_or_else(invalid)?;
        let p = Pool::read(place.pool)?;
        let _root = p.pin().map_err(|_| invalid())?;
        let _pin = selection::directory(&p.cache(), p.cache_id).map_err(|_| invalid())?;
        Ok(Some(p.cache()))
    }
    pub fn complete(&self, volume: u64) -> Evidence {
        let after = self
            .reuse_cargo
            .then(|| {
                let p = Pool::read(self.location.as_ref()?.pool).ok()?;
                let _root = p.pin().ok()?;
                measure_cache(&p)
            })
            .flatten();
        Evidence {
            drive: self.drive,
            min_free_gib: self.min_free_gib,
            relocated: self.location.is_some(),
            free_before_bytes: self.free_before_bytes,
            free_after_bytes: check_space(self.drive, volume).ok(),
            reuse_cargo: self.reuse_cargo,
            cache_before_bytes: self.cache_before_bytes,
            cache_after_bytes: after,
        }
    }
}
impl Evidence {
    pub fn valid(&self) -> bool {
        self.drive.is_ascii_uppercase()
            && self.min_free_gib <= MAX_GIB
            && if self.reuse_cargo {
                self.relocated
            } else {
                self.cache_before_bytes.is_none() && self.cache_after_bytes.is_none()
            }
    }
    pub fn describe(&self) -> String {
        let amount = |v: Option<u64>| {
            v.map(crate::report::size)
                .unwrap_or_else(|| "未量完".into())
        };
        let mut s = format!(
            "存储防护    {} 盘 · {} · 盘上可用 {} → {}",
            self.drive,
            if self.relocated {
                "指定存储区"
            } else {
                "默认存储区"
            },
            crate::report::size(self.free_before_bytes),
            amount(self.free_after_bytes)
        );
        if self
            .free_after_bytes
            .is_some_and(|n| n < self.min_free_gib.saturating_mul(1 << 30))
        {
            s.push_str(" · 已低于启动门槛，请先复核占用");
        }
        if self.reuse_cargo {
            s.push_str(&format!(
                "\n项目缓存    Cargo {} → {} · 共享保留，单独计量",
                amount(self.cache_before_bytes),
                amount(self.cache_after_bytes)
            ));
        }
        s
    }
}

/// Private, local root only. The only text injected by this hook is a fixed
/// script with two opaque UUIDs. Neither path text nor a label becomes code.
pub(crate) fn suggestion(h: &store::History) -> Option<String> {
    let b = h.start.guard.as_ref()?;
    let p = b.location.as_ref()?;
    let id = h.start.run_id;
    let pool = p.pool;
    let name = pool.simple();
    let cargo = if b.reuse_cargo {
        "; $env:CARGO_TARGET_DIR=Join-Path $tfBase 'cargo'"
    } else {
        ""
    };
    Some(format!(
        r#"TaskFoot 已登记本轮 {id}。本轮构建或测试可在对应 PowerShell 进程内使用已选存储区，保留原工作目录。$tfRoot=Get-Content -LiteralPath (Join-Path $env:LOCALAPPDATA 'TaskFoot\guard\pool-{pool}.json') -Raw -Encoding UTF8 | ConvertFrom-Json; $tfBase=Join-Path $tfRoot.parent 'TaskFoot-{name}'; $env:TASKFOOT_RUN_ID='{id}'; $env:TASKFOOT_WORK_DIR=Join-Path $tfBase '{id}\work'; $env:TEMP=$env:TMP=Join-Path $tfBase '{id}\tmp'{cargo}。保持项目配置不变。"#
    ))
}

/// Separate scopes, intentionally never added up: shared NTFS files can span
/// two registered pools or the metadata area. Only explicit audit runs this.
#[derive(Default, Serialize)]
pub(crate) struct Area {
    pub drive: Option<char>,
    pub logical_bytes: Option<u64>,
    pub complete: bool,
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

pub(crate) fn audit() -> (Vec<Area>, bool) {
    use std::time::Instant;
    let mut areas = Vec::new();
    let state = match StateDir::guard(false) {
        Ok(d) => d,
        Err(e) => return (areas, e.kind() == io::ErrorKind::NotFound),
    };
    let Ok(entries) = fs::read_dir(&state.path) else {
        return (areas, false);
    };
    let mut complete = true;
    let deadline = Instant::now() + Duration::from_secs(8);
    for (index, entry) in entries.enumerate() {
        let Ok(entry) = entry else {
            return (areas, false);
        };
        if index >= 4096 || Instant::now() >= deadline {
            return (areas, false);
        }
        let name = entry.file_name();
        let Some(raw) = name.to_str().and_then(|v| v.strip_prefix("pool-")) else {
            continue;
        };
        if areas.len() >= 32 {
            return (areas, false);
        }
        let read = || {
            let id = Uuid::parse_str(raw.strip_suffix(".json")?).ok()?;
            if name.to_str()? != pool_name(id) {
                return None;
            }
            let p = Pool::read(id).ok()?;
            let root = p.pin().ok()?;
            let duration = deadline.saturating_duration_since(Instant::now());
            let data = disk::scan(
                root.path(),
                Budget {
                    max_entries: 200_000,
                    max_duration: duration,
                },
            )
            .ok()?;
            Some(Area {
                drive: drive(&p.parent),
                logical_bytes: Some(data.logical_bytes),
                complete: data.complete,
                path: Some(p.root()),
            })
        };
        let area = read().unwrap_or_default();
        complete &= area.complete;
        areas.push(area);
    }
    areas.sort_by_key(|r| std::cmp::Reverse(r.logical_bytes));
    (areas, complete)
}
