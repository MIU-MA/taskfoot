//! Unix workbench: portable observations only. Do not synthesize Job Object
//! attribution, NTFS receipts or Windows process-private memory values.
mod folders;
use super::{
    ResultData,
    service::{CHANGED, run_id},
};
pub use folders::Browse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};
use taskfoot::contracts::safe_display;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;
const READ_ONLY: &str = "此系统暂时仅支持查看和定位，未启用 Windows 占用及隔离检查";
const INVALID: &str = "无法核对本机任务记录";

#[derive(Default)]
pub struct Progress {
    seen: AtomicUsize,
    stop: AtomicBool,
}
impl Progress {
    pub fn entries(&self) -> usize {
        self.seen.load(Relaxed)
    }
    fn count(&self) {
        self.seen.fetch_add(1, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn cancel(&self) {
        self.stop.store(true, Relaxed)
    }
}
pub fn safe_workspace(p: &Path) -> bool {
    folders::valid(p)
}
pub fn split(line: &str) -> Result<Vec<OsString>, String> {
    let args = shlex::split(line)
        .filter(|a| a.first().is_some_and(|s| !s.is_empty()))
        .ok_or("请检查程序名、引号和参数")?;
    Ok(args.into_iter().map(OsString::from).collect())
}
pub fn places() -> ResultData {
    let home = std::env::home_dir().ok_or(INVALID)?;
    let local = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".local/share")
    };
    Ok(
        json!({"temp":std::env::temp_dir().canonicalize().ok(),"profile":home,"local":local,"downloads":home.join("Downloads")}),
    )
}
pub fn reveal(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let result = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "linux")]
    let result = Command::new("/usr/bin/xdg-open")
        .arg(path.parent().ok_or(CHANGED)?)
        .spawn();
    let mut child = result.map_err(|_| "无法打开文件管理器")?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Deserialize, Serialize)]
struct Sample {
    offset_ms: u64,
    after_exit: bool,
    rss: Option<u64>,
    temp: Option<(u64, u64)>,
    work: Option<(u64, u64)>,
}
impl Sample {
    fn disk(&self) -> Value {
        let sums = self.temp.zip(self.work);
        json!({"logical_bytes":sums.and_then(|(t,w)|t.0.checked_add(w.0)),"allocated_bytes":sums.and_then(|(t,w)|t.1.checked_add(w.1)),
            "temp_bytes":self.temp.map(|v|v.0),"work_bytes":self.work.map(|v|v.0)})
    }
}
#[derive(Serialize, Deserialize)]
struct Entry {
    version: u32,
    id: Uuid,
    label: String,
    start: String,
    time: Option<u64>,
    status: String,
    code: Option<i32>,
    temp: (u64, u64),
    work: (u64, u64),
    points: Vec<Sample>,
}

fn state(create: bool) -> io::Result<PathBuf> {
    let home = std::env::home_dir().ok_or(io::ErrorKind::NotFound)?;
    let path = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/TaskFoot/runs")
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/state"))
            .join("taskfoot/runs")
    };
    // SAFETY: geteuid has no preconditions.
    let m = folders::directory(&path, create)?.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path)
}
fn load(id: Uuid) -> io::Result<Entry> {
    let dir = state(false)?.join(id.to_string());
    folders::directory(&dir, false)?;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("desktop.json"))?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.len() > 256 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let entry: Entry = serde_json::from_reader(f.take(256 * 1024))?;
    if entry.version != 1
        || entry.id != id
        || !safe_display(&entry.label)
        || entry.points.len() > 128
        || !matches!(entry.status.as_str(), "succeeded" | "failed" | "unfinished")
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(entry)
}
impl Entry {
    fn row(&self) -> Value {
        let last = self.points.last();
        let bytes = |info: Option<(u64, u64)>| {
            info.map(|(n, _)| json!({"logical_bytes":n,"complete":true}))
        };
        json!({"run_id":self.id,"source":"command","label":self.label,"started_at":self.start,"outcome":self.status,
            "elapsed_ms":self.time,"exit_code":self.code,"remaining":null,"temp":bytes(last.and_then(|p|p.temp)),"work":bytes(last.and_then(|p|p.work))})
    }
    fn read(&self, dir: &Path, offset_ms: u64, after_exit: bool, rss: Option<u64>) -> Sample {
        Sample {
            offset_ms,
            after_exit,
            rss,
            temp: Browse::measure(&dir.join("tmp"), self.temp),
            work: Browse::measure(&dir.join("work"), self.work),
        }
    }
    fn publish(&self, dir: &Path) -> io::Result<()> {
        folders::directory(dir, false)?;
        let tmp = dir.join(format!("{}.part", Uuid::new_v4()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.sync_all()?;
        fs::rename(tmp, dir.join("desktop.json"))
    }
    fn push(&mut self, sample: Sample) {
        if self.points.len() == 128 {
            self.points.remove(1);
        }
        self.points.push(sample);
    }
}
fn run(id: Uuid, args: Vec<OsString>) -> io::Result<i32> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let args = args.as_slice();
    if id.get_version_num() != 4
        || args.len() < 6
        || args[0] != "run"
        || args[1] != "--brief"
        || args[2] != "--watch"
    {
        return Err(invalid());
    }
    let watch = args[3]
        .to_str()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|v| (2..=3600).contains(v))
        .ok_or_else(invalid)?;
    let (label, argv) = match &args[4..] {
        [a, value, b, cmd @ ..] if a == "--label" && b == "--" => {
            (value.to_str().ok_or_else(invalid)?, cmd)
        }
        [a, cmd @ ..] if a == "--" => ("未命名", cmd),
        _ => return Err(invalid()),
    };
    if label.len() > 256
        || !safe_display(label)
        || label.contains(['/', ':', '\\'])
        || argv.is_empty()
    {
        return Err(invalid());
    }
    let dir = state(true)?.join(id.to_string());
    fs::create_dir(&dir)?;
    let temp = dir.join("tmp");
    let work = dir.join("work");
    fs::create_dir(&temp)?;
    fs::create_dir(&work)?;
    let mut entry = Entry {
        version: 1,
        id,
        start: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(io::Error::other)?,
        label: label.to_owned(),
        status: "unfinished".into(),
        time: None,
        code: None,
        temp: folders::stamp(&temp)?,
        work: folders::stamp(&work)?,
        points: vec![],
    };
    entry.publish(&dir)?;
    let start = Instant::now();
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .env("TASKFOOT_RUN_ID", id.to_string())
        .env("TASKFOOT_WORK_DIR", &work)
        .spawn()?;
    let mut sys = sysinfo::System::new().ok();
    let pid = sysinfo::Pid::from_u32(child.id());
    let mut next = Duration::ZERO;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= next {
            let rss = sys.as_mut().and_then(|s| {
                s.refresh_processes_specifics(
                    sysinfo::ProcessesToUpdate::Some(&[pid]),
                    true,
                    sysinfo::ProcessRefreshKind::nothing()
                        .with_memory()
                        .without_tasks(),
                );
                s.process(pid).map(|p| p.memory())
            });
            let sample = entry.read(&dir, start.elapsed().as_millis() as u64, false, rss);
            entry.push(sample);
            let _ = entry.publish(&dir);
            next = start.elapsed() + Duration::from_secs(2);
        }
        thread::sleep(Duration::from_millis(80));
    };
    entry.time = Some(start.elapsed().as_millis() as u64);
    entry.code = status.code();
    let exit = Instant::now();
    let sample = entry.read(&dir, 0, true, None);
    entry.push(sample);
    thread::sleep(Duration::from_secs(watch).saturating_sub(exit.elapsed()));
    let sample = entry.read(&dir, exit.elapsed().as_millis() as u64, true, None);
    entry.push(sample);
    entry.status = if status.success() {
        "succeeded"
    } else {
        "failed"
    }
    .into();
    let _ = entry.publish(&dir);
    Ok(status.code().unwrap_or(1))
}
pub fn run_tracked(id: Uuid, args: Vec<OsString>) -> i32 {
    run(id, args).unwrap_or(2)
}
pub fn history(op: &str, data: &Value, _: &Progress, _: Option<&Path>) -> ResultData {
    if op == "vault" {
        return Ok(json!({"entries":[],"uncertain":0}));
    }
    if op == "history" {
        let mut selected = std::collections::BTreeMap::new();
        let mut found = 0;
        let mut truncated = false;
        let mut invalid = 0;
        match state(false) {
            Ok(path) => {
                for e in fs::read_dir(path)
                    .map_err(|_| INVALID)?
                    .take(4097)
                    .enumerate()
                {
                    if e.0 == 4096 {
                        truncated = true;
                        break;
                    }
                    let Ok(e) = e.1 else {
                        invalid += 1;
                        continue;
                    };
                    let Some(id) = taskfoot::contracts::parse_id(&e.file_name()) else {
                        continue;
                    };
                    match load(id) {
                        Ok(r) => {
                            found += 1;
                            selected.insert((r.start.clone(), id), r);
                            if selected.len() > 128 {
                                selected.pop_first();
                            }
                        }
                        Err(_) => invalid += 1,
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(INVALID.into()),
        }
        let rows: Vec<_> = selected.values().rev().map(Entry::row).collect();
        let mut report =
            json!({"rows":rows, "found":found, "invalid":invalid,"truncated":truncated||found>128});
        if data["activity"] == true {
            let mut series = std::collections::BTreeMap::new();
            for r in selected.values() {
                let points: Vec<_> = r
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let time = if p.after_exit {
                            r.time.unwrap_or_default().saturating_add(p.offset_ms)
                        } else {
                            p.offset_ms
                        };
                        let bytes = p.temp.zip(p.work).and_then(|(t, w)| t.0.checked_add(w.0));
                        (time, p.rss, bytes, i == 1 && r.points.len() == 128)
                    })
                    .collect();
                series.insert(r.id, points);
            }
            report["series"] = json!(series);
        }
        return Ok(report);
    }
    let id = run_id(data)?;
    let entry = load(id).map_err(|_| INVALID)?;
    if op != "trace" {
        return Err(READ_ONLY.into());
    }
    let dir = state(false).map_err(|_| INVALID)?.join(id.to_string());
    let current = (data["now"] == true).then(|| entry.read(&dir, 0, true, None).disk());
    let points:Vec<_>=entry.points.iter().enumerate().map(|(i,p)|json!({
        "offset_ms":p.offset_ms,"after_exit":p.after_exit,"gap_before":i==1&&entry.points.len()==128,
        "memory":{"rss":p.rss},"disk":p.disk()})).collect();
    Ok(
        json!({"row":entry.row(),"holds":[],"notes":["只采样根进程的驻留内存，子进程状态未知。"],
        "resources":{"trace":{"root_elapsed_ms":entry.time,"points":points},"current":current,
            "summary":{"max_rss":entry.points.iter().filter_map(|p|p.rss).max(),"signals":[]}}}),
    )
}
pub fn reveal_dir(path: &Path) -> Result<(), String> {
    reveal(path)
}
pub fn worktrees(
    _: &Path,
    _: &Progress,
) -> Result<(Value, std::collections::HashMap<String, PathBuf>), String> {
    Err("Git 工作树体检当前仅支持 Windows 本地工作区".into())
}
pub fn manage(_: &str, _: Uuid, _: &str, _: Option<&Path>, _: bool) -> ResultData {
    Err(READ_ONLY.into())
}
