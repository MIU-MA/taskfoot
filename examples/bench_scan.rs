//! Reproduce a busy temporary directory without consulting the real TEMP.
//! First build the release CLI, then run this example with --release.
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Read},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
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

// Sample the exact child handle, with its output drained concurrently. This
// independent measurement works even with versions predating tool_memory.
fn measured(cmd: &mut Command) -> io::Result<(std::process::ExitStatus, Vec<u8>, usize, usize)> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut pipe = child.stdout.take().unwrap();
    let reader = thread::spawn(move || -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    let (mut ws, mut commit) = (0, 0);
    loop {
        // SAFETY: child owns the handle. Do not query unrelated processes.
        if unsafe {
            GetProcessMemoryInfo(
                child.as_raw_handle(),
                &mut mem,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        } != 0
        {
            ws = ws.max(mem.PeakWorkingSetSize);
            commit = commit.max(mem.PeakPagefileUsage);
        }
        match unsafe { WaitForSingleObject(child.as_raw_handle(), 1) } {
            WAIT_OBJECT_0 => break,
            WAIT_TIMEOUT => continue,
            _ => return Err(io::Error::last_os_error()),
        }
    }
    let status = child.wait()?;
    Ok((status, reader.join().expect("reader panicked")?, ws, commit))
}

const MIB: u64 = 1024 * 1024;

struct Fixture {
    root: PathBuf,
    id: DirectoryId,
    files: u64,
    entries: u64,
}
impl Fixture {
    /// One heavy top-level branch, representative of a copied workspace.
    fn nested(large: bool) -> io::Result<Self> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        directory_id(&target)?;
        let root = target.join(format!("scan-bench-{}", Uuid::new_v4()));
        fs::create_dir(&root)?;
        let packages = if large { 1280 } else { 400 };
        let files = packages * 256;
        let tree = Self {
            id: directory_id(&root)?,
            root,
            files,
            entries: files + packages + 6,
        };
        let project = tree.root.join("one-project");
        fs::create_dir(&project)?;
        let deps = project.join("node_modules");
        fs::create_dir(&deps)?;
        for package in 0..packages {
            let dir = deps.join(format!("package-{package}"));
            fs::create_dir(&dir)?;
            for file in 0..256 {
                fs::File::create_new(dir.join(format!("chunk-{file}.js")))?.set_len(128)?;
            }
        }
        fs::File::create_new(project.join("build.zip"))?.set_len(64 * MIB)?;
        fs::create_dir(project.join("outputs"))?;
        fs::File::create_new(project.join("outputs/only.tgz"))?.set_len(64 * MIB)?;
        fs::File::create_new(project.join("note"))?.set_len(4)?;
        Ok(tree)
    }
    fn new(large: bool) -> io::Result<Self> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        directory_id(&target)?;
        let root = target.join(format!("scan-bench-{}", Uuid::new_v4()));
        fs::create_dir(&root)?;
        let (projects, per_project, empty) = if large {
            (512, 400, 12_000)
        } else {
            (128, 128, 1000)
        };
        let tree = Self {
            id: directory_id(&root)?,
            root,
            files: projects * per_project,
            entries: projects * (per_project + 2) + empty + 4,
        };
        for i in 0..empty {
            fs::create_dir(tree.root.join(format!(".empty-{i:05}")))?;
        }
        for i in 0..projects {
            let dir = tree.root.join(format!("test-{i:04}"));
            fs::create_dir(&dir)?;
            let deps = dir.join("node_modules");
            fs::create_dir(&deps)?;
            for j in 0..per_project {
                fs::File::create_new(deps.join(format!("file-{j:03}.bin")))?.set_len(128)?;
            }
        }
        fs::File::create_new(tree.root.join("build.zip"))?.set_len(64 * MIB)?;
        fs::create_dir(tree.root.join("outputs"))?;
        fs::File::create_new(tree.root.join("outputs/only.tgz"))?.set_len(64 * MIB)?;
        fs::File::create_new(tree.root.join("note"))?.set_len(4)?;
        Ok(tree)
    }
    fn measure(&self, cli: &Path, label: &str, flags: &[&str], full: bool) -> io::Result<()> {
        let start = Instant::now();
        let (status, stdout, ws, commit) = measured(
            Command::new(cli)
                .args(["scan", "--root"])
                .arg(&self.root)
                .args(["--json", "--top", "1"])
                .args(flags)
                .env("LOCALAPPDATA", &self.root)
                .stdin(Stdio::null()),
        )?;
        let elapsed = start.elapsed().as_secs_f64() * 1000.;
        let result: Value = serde_json::from_slice(&stdout)?;
        assert_eq!(result["attribution"], "unknown");
        let stats = &result["stats"];
        let mib = |n| {
            if n == 0 {
                "unknown".to_owned()
            } else {
                format!("{:.2}", n as f64 / MIB as f64)
            }
        };
        println!(
            "{label}  wall_ms={elapsed:.2}  entries={}  workers={}  review_bytes={}  warnings={}  peak_ws_MiB={}  peak_commit_MiB={}",
            stats["entries_seen"],
            stats["workers"],
            result["review_bytes"],
            result["warnings"],
            mib(ws),
            mib(commit)
        );
        // A machine that finishes the whole tree within a second is also
        // correct. Still check every byte and entry when it does.
        if full || (label == "one-second" && status.success()) {
            assert_eq!(status.code(), Some(0));
            assert_eq!(result["complete"], true);
            assert_eq!(result["review_bytes"], self.files * 128 + 64 * MIB);
            assert_eq!(result["protected_bytes"], 64 * MIB);
            assert_eq!(result["other_bytes"], 4);
            assert_eq!(result["logical_bytes"], self.files * 128 + 128 * MIB + 4);
            if !stats.is_null() {
                assert_eq!(stats["entries_seen"], self.entries);
            }
            if label.starts_with("nested-") {
                assert_eq!(result["space"][0]["path"], "one-project");
                assert_eq!(result["space"][0]["logical_bytes"], result["logical_bytes"]);
                assert_eq!(result["space"][0]["review_bytes"], result["review_bytes"]);
                assert_eq!(result["review_groups"][0]["finding_count"], 2);
            }
        } else {
            assert_eq!(status.code(), Some(4));
            assert_eq!(result["complete"], false);
            let codes = result["warnings"].as_array().unwrap();
            assert!(codes.iter().any(|x| x == "scan_limit"));
            if label == "one-second" {
                assert!(codes.iter().any(|x| x == "time_limit"));
            } else {
                assert!(
                    codes
                        .iter()
                        .any(|x| x == "entry_limit" || x == "time_limit")
                );
            }
            assert!(
                stats["entries_seen"].as_u64().unwrap() <= stats["max_entries"].as_u64().unwrap()
            );
        }
        Ok(())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if !directory_id(&self.root).is_ok_and(|id| id == self.id)
            || fs::remove_dir_all(&self.root).is_err()
        {
            eprintln!("基准夹具未清理，请复核 target 下本轮 scan-bench 目录。");
        }
    }
}
fn main() -> io::Result<()> {
    let mut large = false;
    let mut nested = false;
    let mut baseline = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--large" {
            large = true
        } else if arg == "--nested" {
            nested = true
        } else if arg == "--baseline" {
            baseline = Some(PathBuf::from(
                args.next().expect("supply the baseline taskfoot.exe"),
            ))
        } else {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    let cli = env::current_exe()?
        .parent()
        .unwrap()
        .with_file_name("taskfoot.exe");
    assert!(
        cli.is_file(),
        "build taskfoot.exe in the same profile first"
    );
    if nested {
        let tree = Fixture::nested(large)?;
        println!("nested_synthetic_entries={}", tree.entries);
        for round in 1..=3 {
            let flags = ["--deep", "--space"];
            if let Some(old) = &baseline
                && round % 2 == 1
            {
                tree.measure(old, "nested-old", &flags, true)?;
            }
            tree.measure(&cli, "nested-current", &flags, true)?;
            if let Some(old) = &baseline
                && round % 2 == 0
            {
                tree.measure(old, "nested-old", &flags, true)?;
            }
        }
        return Ok(());
    }
    let tree = Fixture::new(large)?;
    println!("synthetic_entries={}", tree.entries);
    if large {
        tree.measure(&cli, "default", &[], false)?;
        tree.measure(&cli, "one-second", &["--max-seconds", "1", "--deep"], false)?;
        if let Some(old) = &baseline {
            tree.measure(old, "baseline-deep", &["--deep"], true)?;
        }
        tree.measure(&cli, "deep", &["--deep"], true)?;
        if let Some(old) = &baseline {
            tree.measure(&cli, "deep-repeat", &["--deep"], true)?;
            tree.measure(old, "baseline-repeat", &["--deep"], true)?;
        }
    } else {
        for round in 1..=3 {
            if let Some(old) = &baseline
                && round % 2 == 1
            {
                tree.measure(old, "baseline", &[], true)?;
            }
            tree.measure(&cli, "current", &[], true)?;
            if let Some(old) = &baseline
                && round % 2 == 0
            {
                tree.measure(old, "baseline", &[], true)?;
            }
        }
    }
    Ok(())
}
