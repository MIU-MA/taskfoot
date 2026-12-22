//! One task in an isolated, fresh profile for the interactive sample and bench.
use std::{
    env, fs, io,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use taskfoot::{contracts::DirectoryId, desktop::Trend, disk::directory_id};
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

struct Lab {
    cli: PathBuf,
    probe: PathBuf,
    cwd: PathBuf,
    root: PathBuf,
    project: PathBuf,
    parent: DirectoryId,
    id: DirectoryId,
    workspace: DirectoryId,
}

impl Lab {
    fn new(gui: &Path) -> io::Result<Self> {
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
        Ok(Self {
            cli,
            probe,
            cwd,
            root,
            project,
            parent,
            id,
            workspace,
        })
    }

    // A wrapped task now writes its first growth reading during registration.
    // Reserve the fresh state directory before launching even the first probe.
    fn reserve_profile(&self) -> io::Result<crate::browser_data::Profile> {
        self.verify_roots()?;
        fs::create_dir(self.root.join("TaskFoot"))?;
        crate::browser_data::Profile::new(&self.root)
    }

    fn verify_roots(&self) -> io::Result<()> {
        check(
            directory_id(&self.root)? == self.id
                && directory_id(&self.cwd)? == self.parent
                && directory_id(&self.project)? == self.workspace
                && fs::read_dir(&self.project)?.next().is_none(),
            "合成目录变化，保留本轮样例",
        )
    }

    // A user can start a new task from the demo window. Validate every path
    // and the complete directory shape before removing any named fixture.
    fn finish(&self, cases: &[(Uuid, u64)]) -> io::Result<()> {
        self.verify_roots()?;
        let total = cases.iter().map(|(_, size)| size).sum::<u64>();
        let data = taskfoot::disk::inventory(&self.root, taskfoot::contracts::Budget::default())?;
        let state = self.root.join("TaskFoot");
        let runs = state.join("runs");
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for (id, expected) in cases {
            let run = runs.join(id.to_string());
            let fixture = run.join("tmp/node_modules/fixture.bin");
            let done = run.join("tmp/sample-finished");
            let tmp = run.join("tmp");
            for dir in [&run, &tmp, &run.join("work"), &tmp.join("node_modules")] {
                directory_id(dir)?;
            }
            check(
                fs::symlink_metadata(&fixture)?.len() == *expected
                    && fs::symlink_metadata(&done)?.len() == 0,
                "样本长度已变化，保留本轮样例",
            )?;
            files.extend(
                [
                    "started.json",
                    "context.json",
                    "bill.json",
                    "report.json",
                    "trace.json",
                ]
                .map(|f| run.join(f)),
            );
            files.extend([fixture, done]);
            dirs.extend([tmp.join("node_modules"), tmp, run.join("work"), run]);
        }
        dirs.extend([runs, state, self.project.clone(), self.root.clone()]);
        let expected = files.len() + dirs.len() - 1;
        check(
            data.root_id == self.id
                && data.scan.complete
                && data.stats.entries_seen == expected
                && (total..total + (1 << 20)).contains(&data.scan.logical_bytes),
            "合成目录变化，保留本轮样例",
        )?;
        let mut count = 0;
        for dir in &dirs {
            directory_id(dir)?;
            for entry in fs::read_dir(dir)? {
                check(
                    !entry?.file_type()?.is_symlink(),
                    "测试目录含链接，保留本轮样例",
                )?;
                count += 1;
            }
        }
        check(count == expected, "测试目录多出其他文件，保留本轮样例")?;
        for path in &files {
            let meta = fs::symlink_metadata(path)?;
            check(
                meta.is_file() && meta.file_attributes() & 0x400 == 0,
                "测试文件变化，保留本轮样例",
            )?;
        }
        self.verify_roots()?;
        for file in files {
            fs::remove_file(file)?;
        }
        for dir in dirs {
            fs::remove_dir(dir)?;
        }
        println!("已核对并移除本轮合成样本。");
        Ok(())
    }
}

pub(super) fn run(
    gui: &Path,
    visit: impl FnOnce(&Path, &Path, Uuid, &Child) -> io::Result<()>,
) -> io::Result<()> {
    let lab = Lab::new(gui)?;
    let profile = lab.reserve_profile()?;
    let Lab {
        root,
        project,
        cli,
        probe,
        ..
    } = &lab;
    let mut wrapper = command(cli, root, project)
        .args([
            "run",
            "--brief",
            "--watch",
            "12",
            "--label",
            "review-api",
            "--",
        ])
        .arg(probe)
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
    let observed = match registered {
        Some(run) => visit(root, project, run, &wrapper),
        None => Err(io::Error::other("启动时未取得样例编号")),
    };
    let status = wrapper.wait()?;
    check(status.success(), "样例未正常结束")?;
    observed?;
    profile.finish()?;
    let (run_id, len) = inspect(cli, root, project)?;
    check(
        registered.is_some_and(|id| id.to_string() == run_id),
        "窗口和启动记录的任务编号不符",
    )?;
    println!("增长、退出、磁盘与自动刷新核验通过。采样记录 {len} 字节。");
    lab.finish(&[(registered.ok_or(io::ErrorKind::InvalidData)?, 16 << 20)])
}

struct Pattern {
    name: &'static str,
    label: &'static str,
    watch: u16,
    trend: Trend,
    end_mib: u64,
}

impl Pattern {
    fn new(
        name: &'static str,
        label: &'static str,
        watch: u16,
        trend: Trend,
        end_mib: u64,
    ) -> Self {
        Self {
            name,
            label,
            watch,
            trend,
            end_mib,
        }
    }
    fn run(&self, lab: &Lab) -> io::Result<Uuid> {
        let result = command(&lab.cli, &lab.root, &lab.project)
            .args([
                "run",
                "--brief",
                "--watch",
                &self.watch.to_string(),
                "--label",
                self.label,
                "--",
            ])
            .arg(&lab.probe)
            .args(["--resource-case", self.name])
            .output()?;
        check(result.status.success(), "合成命令未正常结束")?;
        String::from_utf8_lossy(&result.stderr)
            .split_whitespace()
            .find_map(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| io::Error::other("未取得合成任务编号"))
    }
    fn verify(&self, lab: &Lab, id: Uuid) -> io::Result<()> {
        let report = command(&lab.cli, &lab.root, &lab.project)
            .args(["trace", &id.to_string(), "--now", "--json"])
            .output()?;
        check(report.status.success(), "合成任务采样不完整")?;
        let v: serde_json::Value = serde_json::from_slice(&report.stdout)?;
        let a = &v["summary"];
        let signal = a["signals"]
            .as_array()
            .and_then(|s| s.iter().find(|r| r["name"] == "taskfoot_probe.exe"))
            .ok_or_else(|| io::Error::other("无法确认探针进程"))?;
        let mib = |n: &str| {
            signal[n]
                .as_u64()
                .map(|n| n as f64 / 1048576.)
                .ok_or(io::ErrorKind::InvalidData)
        };
        println!(
            "{}    私有提交 {:.2} → {:.2} → {:.2} MiB    末次文件 {} MiB    {}",
            self.label,
            mib("first_bytes")?,
            mib("max_bytes")?,
            mib("last_bytes")?,
            v["current"]["logical_bytes"]
                .as_u64()
                .ok_or(io::ErrorKind::InvalidData)?
                >> 20,
            signal["trend"].as_str().unwrap_or("未知")
        );
        let high = if self.name == "scratch" {
            12
        } else {
            self.end_mib
        };
        check(
            v["trace"]["provisional"] == false
                && v["remaining_at_grace"].as_u64().is_some_and(|n| n > 0)
                && signal["trend"] == serde_json::to_value(self.trend)?
                && signal["present_at_end"] == false
                && a["last_process_count"] == 0
                && a["max_sampled_logical_bytes"] == (high << 20)
                && v["current"]["logical_bytes"] == (self.end_mib << 20),
            "信号或文件大小与设定不同，保留本轮样例",
        )
    }
}

pub(super) fn timeline(
    gui: &Path,
    long: bool,
    visit: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let lab = Lab::new(gui)?;
    let profile = lab.reserve_profile()?;
    let cases = if long {
        println!("四个合成命令将同时运行约 4 分钟，观察每轮回落后的低点。");
        [
            Pattern::new("trickle", "缓慢分配", 230, Trend::SlowRise, 8),
            Pattern::new("pulse", "周期分配与回收", 230, Trend::Declined, 8),
            Pattern::new("staircase", "分批保留", 96, Trend::RisingFloor, 8),
            Pattern::new("cycles", "周期回落", 96, Trend::Declined, 8),
        ]
    } else {
        println!("四个合成命令将同时运行约 18 秒。前后两次快照之间还可能有增长和回落。");
        [
            Pattern::new("growth", "构建 · 持续写入", 12, Trend::Growing, 16),
            Pattern::new("plateau", "预热 · 保留缓存", 18, Trend::HighPlateau, 8),
            Pattern::new("recover", "测试 · 释放缓存", 18, Trend::Declined, 8),
            Pattern::new("scratch", "打包 · 短期写入", 12, Trend::Stable, 1),
        ]
    };
    let results = std::thread::scope(|s| {
        let tasks = cases.each_ref().map(|case| s.spawn(|| case.run(&lab)));
        tasks.map(|job| {
            job.join()
                .unwrap_or_else(|_| Err(io::Error::other("样本工作线程中断")))
        })
    });
    println!("读数依次为进程首个、最高、最后一个有效样本。");
    let mut runs = vec![];
    for (case, id) in cases.iter().zip(results) {
        let id = id?;
        check(!runs.iter().any(|(used, _)| *used == id), "任务编号重复")?;
        case.verify(&lab, id)?;
        runs.push((id, case.end_mib << 20));
    }
    lab.verify_roots()?;
    let tasks = lab.root.join("TaskFoot/runs");
    let before = taskfoot::disk::inventory_with_space(
        &tasks,
        taskfoot::contracts::Budget::default(),
        cases.len(),
    )?;
    check(
        before.scan.complete && before.space.len() == cases.len(),
        "无法核对演示任务目录",
    )?;
    visit(&lab.root, &lab.project)?;
    profile.finish()?;
    for index in 0..before.space.len() {
        let checkup = taskfoot::disk::safety::probe_location(
            &tasks,
            &before,
            index,
            &taskfoot::disk::Progress::default(),
        );
        check(
            checkup.warnings.is_empty() && checkup.busy_files == 0,
            "演示期间文件已被改动或仍被占用，保留本轮样例",
        )?;
    }
    lab.finish(&runs)
}
