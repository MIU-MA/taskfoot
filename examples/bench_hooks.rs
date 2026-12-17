//! Measure individual TaskFoot hook processes on a synthetic, offline Git repo.
//! Excludes Orca, Codex, PowerShell and Git subprocess memory. The timer includes
//! TaskFoot process startup, stdin, any synchronous Git checks and publication.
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
            .env("LOCALAPPDATA", &self.root)
            .env("TEMP", &self.root)
            .env("TMP", &self.root)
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
}
fn main() -> io::Result<()> {
    let bin = env::current_exe()?
        .parent()
        .unwrap()
        .with_file_name("taskfoot.exe");
    assert!(bin.is_file(), "build the matching TaskFoot CLI first");
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    directory_id(&target)?;
    let root = target.join(format!("hooks-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let f = Fixture {
        identity: directory_id(&root)?,
        root,
        bin,
    };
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
                .root
                .join("TaskFoot/runs")
                .join(run.to_string())
                .join("tmp");
            directory_id(&tmp)?;
            let count = if trial == 6 { 1024 } else { 1 };
            for index in 0..count {
                fs::File::create_new(tmp.join(format!("{index}.bin")))?.set_len(512)?;
            }
            f.invoke(host, stop, id, trial)?;
            let bill = f.latest(host)?;
            assert_eq!(bill["run_id"], event["run_id"]);
            assert_eq!(bill["temp_bytes"], count * 512);
            assert_eq!(bill["complete"], true);
        }
    }
    Ok(())
}
