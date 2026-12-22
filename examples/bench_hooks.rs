//! Measure individual TaskFoot hook processes on a synthetic, offline Git repo.
//! Excludes Orca, Codex, PowerShell and Git subprocess memory. The timer includes
//! TaskFoot process startup, stdin, any synchronous Git checks and publication.
//! --growth adds a large synthetic TEMP and bounded cache workloads. Set
//! TASKFOOT_GROWTH=0 in a child environment for the same test without sampling.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};
use taskfoot::{contracts::DirectoryId, disk::directory_id};
use uuid::Uuid;
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::WaitForSingleObject,
    },
};

struct Fixture {
    root: PathBuf,
    local: PathBuf,
    temp: PathBuf,
    identity: DirectoryId,
    bin: PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if directory_id(&self.root).ok() != Some(self.identity)
            || fs::remove_dir_all(&self.root).is_err()
        {
            eprintln!("合成测试目录已保留，请核对 {}", self.root.display());
        }
    }
}
impl Fixture {
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.bin);
        cmd.current_dir(self.root.join("project"))
            .env("LOCALAPPDATA", &self.local)
            .env("USERPROFILE", &self.root)
            .env("APPDATA", self.root.join("AppData/Roaming"))
            .env("TEMP", &self.temp)
            .env("TMP", &self.temp)
            .env_remove("TASKFOOT_RUN_ID")
            .env_remove("TASKFOOT_WORK_DIR")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }
    fn invoke(&self, host: &str, event: &str, id: Uuid, trial: u32) -> io::Result<()> {
        let mut cmd = self.command();
        cmd.args(["hook", host]).stdin(Stdio::piped());
        if host == "orca" {
            cmd.arg("--bound");
        }
        let input = serde_json::to_vec(
            &json!({"hook_event_name":event,"cwd":self.root.join("project"),
            "session_id":id,"turn_id":id,"outcome":"success"}),
        )?;
        let started = Instant::now();
        let mut child = cmd.spawn()?;
        child.stdin.take().unwrap().write_all(&input)?;
        let (mut ws, mut commit) = (0, 0);
        loop {
            let mut mem = PROCESS_MEMORY_COUNTERS::default();
            // SAFETY: We sample only our just-created child, keeping its
            // process handle alive until the wait below.
            let ok = unsafe {
                GetProcessMemoryInfo(
                    child.as_raw_handle(),
                    &mut mem,
                    size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            };
            if ok != 0 {
                ws = ws.max(mem.PeakWorkingSetSize);
                commit = commit.max(mem.PeakPagefileUsage);
            }
            match unsafe { WaitForSingleObject(child.as_raw_handle(), 1) } {
                WAIT_TIMEOUT => (),
                WAIT_OBJECT_0 => break,
                _ => return Err(io::Error::last_os_error()),
            }
        }
        assert!(child.wait()?.success());
        let wall = started.elapsed().as_secs_f64() * 1000.0;
        assert!(ws != 0 && commit != 0, "memory measurement unavailable");
        println!(
            "{host},{event},{trial},{wall:.2},{:.3},{:.3}",
            ws as f64 / 1048576.,
            commit as f64 / 1048576.
        );
        Ok(())
    }
    fn latest(&self, host: &str) -> io::Result<Value> {
        let output = self
            .command()
            .args(["connect", "status", "--json"])
            .stdout(Stdio::piped())
            .output()?;
        assert!(output.status.success());
        Ok(serde_json::from_slice::<Value>(&output.stdout)?[host]["latest"].take())
    }

    fn seed(&self) -> io::Result<()> {
        let sessions = self.root.join(".codex/sessions");
        fs::create_dir_all(&sessions)?;
        for i in 0..1600 {
            fs::File::create_new(sessions.join(format!("sample-{i}.jsonl")))?;
        }
        for i in 0..17000 {
            fs::create_dir(self.temp.join(format!("entry-{i:05}")))?;
        }
        for path in [
            self.local.join("Docker/wsl"),
            self.local.join("npm-cache"),
            self.temp.join("node-compile-cache"),
            self.temp.join("DockerDesktopUpdates"),
            self.temp.join("review-15"),
            self.temp.join("sample-deps-9"),
            self.temp.join("test-build-1"),
        ] {
            fs::create_dir_all(&path)?;
            fs::File::create_new(path.join("data.bin"))?.set_len(2 << 20)?;
        }
        Ok(())
    }
    fn verify_growth(&self) -> io::Result<()> {
        let file = self
            .local
            .join("TaskFoot/space")
            .join(taskfoot::space::GROWTH_FILE);
        if env::var_os("TASKFOOT_GROWTH").is_some_and(|v| v == "0") {
            assert!(!file.try_exists()?);
            return Ok(());
        }
        let bytes = fs::read(&file)?;
        let journal: Value = serde_json::from_slice(&bytes)?;
        let samples = journal["samples"].as_array().unwrap();
        assert_eq!(samples.len(), 24);
        let output = self
            .command()
            .args(["space", "--today", "--json"])
            .stdout(Stdio::piped())
            .output()?;
        assert!(output.status.success());
        let data: Value = serde_json::from_slice(&output.stdout)?;
        let today = &data["today"];
        let limited = samples.iter().filter(|s| s["limited"] == true).count();
        if today["observations"] == 24 && limited == 0 {
            let sessions = today["locations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["area"] == "codex")
                .unwrap();
            assert_eq!(sessions["change_bytes"], 12 << 20);
            assert_eq!(today["copies"].as_array().unwrap().len(), 3);
        }
        assert_eq!(fs::read(file)?, bytes);
        eprintln!(
            "{} samples, {limited} limited, {} bytes in journal",
            samples.len(),
            bytes.len()
        );
        Ok(())
    }
}
fn main() -> io::Result<()> {
    let heavy = match env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [flag] if flag == "--growth" => true,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bench_hooks [--growth]",
            ));
        }
    };
    let bin = env::current_exe()?
        .parent()
        .unwrap()
        .with_file_name("taskfoot.exe");
    assert!(bin.is_file(), "build the matching TaskFoot CLI first");
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    directory_id(&target)?;
    let root = target.join(format!("hooks-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    // Keep state separate from the protected home, even for the small run.
    let local = root.join("AppData/Local");
    let temp = local.join("Temp");
    let f = Fixture {
        identity: directory_id(&root)?,
        local,
        temp,
        root,
        bin,
    };
    fs::create_dir_all(&f.temp)?;
    if heavy {
        f.seed()?;
    }
    let work = f.root.join("project");
    fs::create_dir(&work)?;
    assert!(
        Command::new("git.exe")
            .current_dir(&work)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .args(["init", "-q", "--template="])
            .status()?
            .success()
    );
    assert!(f.command().args(["connect", "setup"]).status()?.success());
    println!("host,event,trial,wall_ms,peak_working_set_MiB,peak_commit_MiB");
    for trial in 1..=6 {
        for (host, start, stop) in [
            ("orca", "start", "done"),
            ("codex", "UserPromptSubmit", "Stop"),
        ] {
            let id = Uuid::new_v4();
            f.invoke(host, start, id, trial)?;
            let event = f.latest(host)?;
            assert_eq!(event["outcome"], "unfinished");
            let run = Uuid::parse_str(event["run_id"].as_str().unwrap()).unwrap();
            let tmp = f
                .local
                .join("TaskFoot/runs")
                .join(run.to_string())
                .join("tmp");
            directory_id(&tmp)?;
            let count = if trial == 6 { 1024 } else { 1 };
            for index in 0..count {
                fs::File::create_new(tmp.join(format!("{index}.bin")))?.set_len(512)?;
            }
            if heavy {
                fs::File::create_new(
                    f.root
                        .join(".codex/sessions")
                        .join(format!("turn-{host}-{trial}")),
                )?
                .set_len(1 << 20)?;
            }
            f.invoke(host, stop, id, trial)?;
            let bill = f.latest(host)?;
            assert_eq!(bill["run_id"], event["run_id"]);
            assert_eq!(bill["temp_bytes"], count * 512);
            assert_eq!(bill["complete"], true);
        }
    }
    if heavy {
        f.verify_growth()?;
    }
    Ok(())
}
