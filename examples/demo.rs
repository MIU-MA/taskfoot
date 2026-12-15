//! Standalone black-box demo. Copy demo.exe next to taskfoot.exe, or run with cargo.
use serde_json::Value;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
use taskfoot::disk::directory_id;
use uuid::Uuid;

const MIB: u64 = 1024 * 1024;
fn specimen(dir: &Path, n: u64, archive: bool) -> io::Result<()> {
    let deps = dir.join("node_modules");
    fs::create_dir(&deps)?;
    fs::File::create_new(deps.join("data.bin"))?.set_len(n * MIB)?;
    if archive {
        fs::File::create_new(dir.join("demo.tar.gz"))?.set_len(64 * MIB)?;
        fs::File::create_new(dir.join("other.bin"))?.set_len(MIB)?;
    }
    Ok(())
}
fn child(large: bool) -> io::Result<()> {
    let id = Uuid::parse_str(&env::var("TASKFOOT_RUN_ID").unwrap_or_default()).expect("需要包装器");
    let dir = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap())
        .join("TaskFoot/runs")
        .join(id.to_string())
        .join("tmp");
    for k in ["TEMP", "TMP"] {
        assert_eq!(PathBuf::from(env::var_os(k).unwrap()), dir)
    }
    directory_id(&dir)?;
    assert!(fs::read_dir(&dir)?.next().is_none());
    specimen(&dir, if large { 8 } else { 2 }, large)?;
    if !large {
        let cache = dir.join("node_modules/.vite/deps");
        fs::create_dir_all(&cache)?;
        fs::File::create_new(cache.join("_metadata.json"))?.set_len(32)?;
        fs::File::create_new(cache.join("chunk-A.js"))?.set_len(MIB - 32)?;
        let work = dir.with_file_name("work");
        assert_eq!(
            PathBuf::from(env::var_os("TASKFOOT_WORK_DIR").unwrap()),
            work
        );
        directory_id(&work)?;
        fs::create_dir(work.join("outputs"))?;
        fs::File::create_new(work.join("outputs/result.bin"))?.set_len(128 * 1024)?;
    }
    if large {
        // The demonstration intentionally leaves this short-lived process alive.
        #[allow(clippy::zombie_processes)]
        Command::new(env::current_exe()?)
            .arg("sleep")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    match env::args().nth(1).as_deref() {
        Some("sleep") => {
            thread::sleep(Duration::from_secs(8));
            return Ok(());
        }
        Some("large") => return child(true),
        Some("small") => return child(false),
        None => (),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    let me = env::current_exe()?;
    let mut bin = me.with_file_name("taskfoot.exe");
    if !bin.is_file() && me.parent().unwrap().ends_with("examples") {
        bin = me.parent().unwrap().with_file_name("taskfoot.exe");
    }
    assert!(bin.is_file(), "请先构建或将 taskfoot.exe 放在 demo.exe 旁");
    let cwd = env::current_dir()?;
    directory_id(&cwd)?;
    let root = cwd.join(format!("taskfoot-demo-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let original = directory_id(&root)?;
    let command = || {
        let mut c = Command::new(&bin);
        c.current_dir(&root)
            .env("LOCALAPPDATA", &root)
            .env("TEMP", &root)
            .env("TMP", &root);
        c
    };
    println!("1 / 3   盘点合成目录，按顶层目录合并依赖");
    let old = root.join("synthetic-temp");
    fs::create_dir(&old)?;
    let review = old.join("review-75");
    fs::create_dir(&review)?;
    for (name, mb) in [("base", 3), ("head", 5)] {
        let dir = review.join(name);
        fs::create_dir(&dir)?;
        specimen(&dir, mb, false)?;
    }
    fs::File::create_new(review.join(".env.demo"))?.set_len(4096)?;
    fs::File::create_new(review.join("head/node_modules/demo.sqlite"))?.set_len(MIB - 4096)?;
    fs::File::create_new(old.join("demo.tar.gz"))?.set_len(64 * MIB)?;
    assert!(
        command()
            .args(["scan", "--deep", "--details", "--root"])
            .arg(&old)
            .status()?
            .success()
    );

    println!("\n2 / 3   并行启动两个 review-75");
    let launch = |mode: &str| {
        command()
            .args(["run", "--label", "review-75", "--"])
            .arg(&me)
            .arg(mode)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
    };
    let a = launch("large")?;
    let b = launch("small")?;
    for process in [a, b] {
        let out = process.wait_with_output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let json = |action: &str, id: &str, code: i32| -> io::Result<Value> {
        let out = command().args([action, id, "--json"]).output()?;
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let mut large = None;
    let mut small = None;
    let mut totals = vec![];
    for run in fs::read_dir(root.join("TaskFoot/runs"))? {
        let run = run?.path();
        let id = Uuid::parse_str(run.file_name().unwrap().to_str().unwrap())
            .unwrap()
            .to_string();
        let r = json("show", &id, 0)?;
        let n = r["scan"]["logical_bytes"].as_u64().unwrap() / MIB;
        totals.push(n);
        let observed = r["process"]["remaining"]
            .as_array()
            .expect("未能读取 Job 进程快照");
        let action = if observed.is_empty() {
            "当时未见残留"
        } else {
            "观测到子进程，暂缓处理"
        };
        println!("review-75  {id}  {n} MiB  {action}");
        for item in observed {
            println!(
                "  {}  PID {}（历史快照）",
                item["name"].as_str().unwrap_or("名称未知"),
                item["pid"]
            );
        }
        if n == 73 {
            assert_eq!(r["scan"]["review_bytes"], 72 * MIB);
            assert!(
                r["holds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "live_descendant"),
                "未能观测到合成子进程"
            );
            large = Some((id, run.join("tmp")));
        } else {
            small = Some(id);
        }
    }
    totals.sort();
    assert_eq!(totals, [3, 73]);
    let (id, tmp) = large.unwrap();
    let identity = directory_id(&tmp)?;
    println!("\n3 / 3   仅在合成夹具中隔离和恢复，并验证替换目录会被拒绝");
    let small_id = small.unwrap();
    let bill = json("bill", &small_id, 0)?;
    assert_eq!(bill["work"]["protected_bytes"], 128 * 1024);
    assert_eq!(bill["temp"]["logical_bytes"], 3 * MIB);
    println!("小任务账单  临时 3 MiB · 工作成果 128 KiB · 单独计量");
    let plan = json("plan", &small_id, 0)?;
    let item = &plan["items"][0];
    assert_eq!(item["path"], "node_modules/.vite/deps");
    assert_eq!(item["bytes"], MIB);
    let token = item["confirmation"].as_str().unwrap();
    for (action, state, decrease) in [("quarantine", "isolated", MIB), ("restore", "restored", 0)] {
        let out = command()
            .args([action, &small_id, "--confirm", token, "--json"])
            .output()?;
        let result: Value = serde_json::from_slice(&out.stdout)?;
        assert!(out.status.success(), "{result}");
        assert_eq!(result["items"][0]["state"], state);
        assert_eq!(result["released_bytes"], 0);
        assert_eq!(json("verify", &small_id, 0)?["decrease_bytes"], decrease);
    }
    println!("小任务      隔离 1 MiB 缓存后恢复到原位置 · 释放 0 B");
    println!("大任务      等待合成子进程自行退出，再移出归档并替换目录。");
    thread::sleep(Duration::from_secs(7));
    assert_eq!(original, directory_id(&root)?);
    assert_eq!(identity, directory_id(&tmp)?);
    fs::rename(tmp.join("demo.tar.gz"), root.join("moved.tar.gz"))?;
    let reduced = json("verify", &id, 0)?;
    assert_eq!(reduced["decrease_bytes"], 64 * MIB);
    println!("目录留存减少 64 MiB，归档仍在同一卷。历史进程快照保持不变。");
    fs::rename(&tmp, root.join("original"))?;
    fs::create_dir(&tmp)?;
    let rejected = json("verify", &id, 4)?;
    assert!(rejected["decrease_bytes"].is_null());
    assert!(
        rejected["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "identity_changed")
    );
    println!("同名目录已替换，身份校验失败，无法比较。");
    assert_eq!(original, directory_id(&root)?);
    // Only the freshly created, identity-checked demonstration tree is removed.
    fs::remove_dir_all(root)?;
    println!("已移除本轮合成夹具。");
    Ok(())
}
