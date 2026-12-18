//! One task in an isolated, fresh profile for the interactive sample and bench.
use std::{
    env, fs, io,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
};
use taskfoot::{desktop::Trend, disk::directory_id};
use uuid::Uuid;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn check(ok: bool, error: &'static str) -> io::Result<()> {
    ok.then_some(()).ok_or_else(|| io::Error::other(error))
}
pub(super) fn command(cli: &Path, root: &Path, project: &Path) -> Command {
    let mut cmd = Command::new(cli);
    cmd.current_dir(project)
        .env("LOCALAPPDATA", root)
        .env("WEBVIEW2_USER_DATA_FOLDER", root.join("TaskFoot/WebView"))
        .env("TEMP", project)
        .env("TMP", project)
        .env("GIT_CEILING_DIRECTORIES", root)
        .env_remove("TASKFOOT_RUN_ID")
        .env_remove("TASKFOOT_WORK_DIR")
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn inspect(cli: &Path, root: &Path, project: &Path) -> io::Result<(String, u64)> {
    let list = command(cli, root, project)
        .args(["history", "--json"])
        .output()?;
    check(list.status.success(), "合成历史读取失败")?;
    let history: serde_json::Value = serde_json::from_slice(&list.stdout)?;
    check(
        history["rows"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1),
        "合成历史数量不符",
    )?;
    let id = history["rows"][0]["run_id"]
        .as_str()
        .ok_or(io::ErrorKind::InvalidData)?;
    let id = Uuid::parse_str(id).map_err(io::Error::other)?.to_string();
    let result = command(cli, root, project)
        .args(["trace", &id, "--now", "--json"])
        .output()?;
    check(result.status.success(), "最终采样不完整")?;
    let v: serde_json::Value = serde_json::from_slice(&result.stdout)?;
    check(
        v["trace"]["provisional"] == false
            && v["remaining_at_grace"] == 1
            && v["summary"]["signals"][0]["trend"] == serde_json::to_value(Trend::Growing)?
            && v["summary"]["last_process_count"] == 0
            && v["summary"]["post_logical_delta_bytes"] == 8 << 20
            && v["current"]["logical_bytes"] == 16 << 20,
        "合成增长或退出观测不符",
    )?;
    let len = fs::metadata(root.join("TaskFoot/runs").join(&id).join("trace.json"))?.len();
    Ok((id, len))
}

pub(super) fn run(
    gui: &Path,
    visit: impl FnOnce(&Path, &Path, Uuid, &Child) -> io::Result<()>,
) -> io::Result<()> {
    let cli = gui.with_file_name("taskfoot.exe");
    let mut probe = gui.with_file_name("taskfoot_probe.exe");
    if !probe.exists() {
        probe = gui.with_file_name("examples").join("taskfoot_probe.exe")
    }
    for file in [&cli, &probe, gui] {
        directory_id(file.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        let meta = fs::symlink_metadata(file)?;
        check(
            meta.is_file() && meta.file_attributes() & 0x400 == 0,
            "请将同版本的程序放在一起",
        )?
    }
    let cwd = env::current_dir()?;
    let parent = directory_id(&cwd)?;
    let root = cwd.join(format!("taskfoot-trace-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let id = directory_id(&root)?;
    let project = root.join("sample");
    fs::create_dir(&project)?;
    let workspace = directory_id(&project)?;
    println!("合成资源测试目录 {}", root.display());
    let mut wrapper = command(&cli, &root, &project)
        .args([
            "run",
            "--brief",
            "--watch",
            "12",
            "--label",
            "review-api",
            "--",
        ])
        .arg(&probe)
        .args(["--resource-case", "growth"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    // Open immediately after registration, before the first memory point.
    // The selected task must keep refreshing without a manual F5.
    let mut header = String::new();
    let mut errors = io::BufReader::new(wrapper.stderr.take().unwrap());
    io::BufRead::read_line(&mut errors, &mut header)?;
    let registered = header
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok());
    let profile = crate::browser_data::Profile::new(&root)?;
    let observed = match registered {
        Some(run) => visit(&root, &project, run, &wrapper),
        None => Err(io::Error::other("启动时未取得样例编号")),
    };
    let status = wrapper.wait()?;
    check(status.success(), "样例未正常结束")?;
    observed?;
    profile.finish()?;
    let (run_id, len) = inspect(&cli, &root, &project)?;
    check(
        registered.is_some_and(|id| id.to_string() == run_id),
        "窗口和启动记录的任务编号不符",
    )?;
    println!("增长、退出、磁盘与自动刷新核验通过。采样记录 {len} 字节。");
    let data = taskfoot::disk::inventory(&root, taskfoot::contracts::Budget::default())?;
    check(
        directory_id(&root)? == id
            && directory_id(&cwd)? == parent
            && directory_id(&project)? == workspace
            && data.root_id == id
            && data.scan.complete
            && data.stats.entries_seen <= 20
            && (16 << 20..17 << 20).contains(&data.scan.logical_bytes)
            && fs::read_dir(&project)?.next().is_none(),
        "合成目录变化，保留本轮样例",
    )?;
    let run = root.join("TaskFoot/runs").join(run_id);
    let files = [
        "started.json",
        "context.json",
        "bill.json",
        "report.json",
        "trace.json",
        "tmp/node_modules/fixture.bin",
        "tmp/sample-finished",
    ];
    let dirs = [
        run.join("tmp/node_modules"),
        run.join("tmp"),
        run.join("work"),
        run.clone(),
        root.join("TaskFoot/runs"),
        root.join("TaskFoot"),
        project,
        root.clone(),
    ];
    // Only the named, known fixture files. No recursive deletion. Unrelated
    // data or redirection causes us to leave the tree in place.
    let mut count = 0;
    for dir in &dirs {
        directory_id(dir)?;
        for file in fs::read_dir(dir)? {
            check(
                !file?.file_type()?.is_symlink(),
                "测试目录含链接，保留本轮样例",
            )?;
            count += 1;
        }
    }
    check(
        count == files.len() + dirs.len() - 1,
        "测试目录多出其他文件，保留本轮样例",
    )?;
    for name in files {
        let meta = fs::symlink_metadata(run.join(name))?;
        check(
            meta.is_file() && meta.file_attributes() & 0x400 == 0,
            "测试文件变化，保留本轮样例",
        )?;
    }
    check(
        directory_id(&root)? == id && directory_id(&cwd)? == parent,
        "合成目录变化",
    )?;
    for name in files {
        fs::remove_file(run.join(name))?;
    }
    for dir in dirs {
        fs::remove_dir(dir)?;
    }
    Ok(())
}
