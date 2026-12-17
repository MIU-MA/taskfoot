//! Run real, offline Cargo builds in one small synthetic crate. The two
//! default builds share target; every --cargo-target build gets a fresh one.
#[path = "support/offline.rs"]
mod offline;
use offline::Toolchain;
use serde_json::Value;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk,
};
use uuid::Uuid;

struct Fixture {
    root: PathBuf,
    identity: DirectoryId,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if disk::directory_id(&self.root).ok() != Some(self.identity)
            || fs::remove_dir_all(&self.root).is_err()
        {
            eprintln!("合成构建夹具保留在 {}", self.root.display());
        }
    }
}
fn run(
    tools: &Toolchain,
    bin: &Path,
    dir: &Path,
    case: &str,
    action: &str,
    isolated: bool,
) -> io::Result<()> {
    let workspace = dir.join("project");
    let original = workspace.join("target");
    let state = dir.join(case);
    fs::create_dir(&state)?;
    let mut cmd = Command::new(bin);
    tools.configure(&mut cmd, &state)?;
    cmd.current_dir(&workspace)
        .env("LOCALAPPDATA", &state)
        .env("TEMP", &state)
        .env("TMP", &state)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .args(["run", "--label", case]);
    if isolated {
        cmd.arg("--cargo-target");
    }
    cmd.arg("--")
        .arg(env!("CARGO"))
        .args([action, "--offline", "--quiet", "-j", "2"]);
    let start = Instant::now();
    let out = cmd.output()?;
    let wall = start.elapsed().as_millis();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut runs = fs::read_dir(state.join("TaskFoot/runs"))?;
    let home = runs.next().unwrap()?.path();
    assert!(runs.next().is_none());
    let bill: Value = serde_json::from_slice(&fs::read(home.join("bill.json"))?)?;
    let tmp = bill["temp"]["logical_bytes"].as_u64().unwrap();
    let work = bill["work"]["logical_bytes"].as_u64().unwrap();
    assert_eq!(bill["work"]["complete"], true);
    assert_eq!(bill["cargo_target"], isolated);
    assert_eq!(bill["recoverable_count"], 0);
    assert_eq!(bill["exit_code"], 0);
    if isolated {
        assert!(work > 0 && home.join("work/cargo-target/debug").is_dir());
    } else {
        assert_eq!(work, 0);
        assert!(original.join("debug").is_dir());
    }
    if action == "test" {
        assert!(tmp >= 4096);
    }
    let external = disk::scan(&original, Budget::default())?;
    assert!(external.complete);
    let mib = |bytes: &Value| {
        bytes
            .as_u64()
            .map(|v| format!("{:.2}", v as f64 / 1048576.))
            .unwrap_or_else(|| "unknown".into())
    };
    let mem = &bill["tool_memory"];
    println!(
        "{case},{wall},{},{},{},{},{},{tmp},{work},{}",
        bill["elapsed_ms"],
        mib(&mem["peak_working_set_bytes"]),
        mib(&mem["peak_commit_bytes"]),
        mib(&bill["peak_commit_bytes"]),
        bill["remaining"],
        external.logical_bytes
    );
    Ok(())
}
fn main() -> io::Result<()> {
    let tools = Toolchain::current(false)?;
    let bin = env::current_exe()?
        .parent()
        .unwrap()
        .with_file_name("taskfoot.exe");
    assert!(bin.is_file(), "build the matching taskfoot.exe first");
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    disk::directory_id(&target)?;
    let root = target.join(format!("build-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let _fixture = Fixture {
        root: root.clone(),
        identity: disk::directory_id(&root)?,
    };
    let project = root.join("project");
    fs::create_dir(&project)?;
    fs::create_dir(project.join("src"))?;
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='taskfoot_sample'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(
        project.join("src/lib.rs"),
        r#"pub fn sum(input:&[u64])->u64 { input.iter().sum() }
#[test]
fn process_batch() {
    let series:Vec<_>=(0..512).collect();
    assert_eq!(sum(&series),130816);
    let tmp=std::env::temp_dir();
    assert_eq!(tmp.file_name().unwrap(),"tmp");
    assert_eq!(tmp.parent().unwrap().file_name().unwrap(),std::env::var_os("TASKFOOT_RUN_ID").unwrap());
    std::fs::File::create_new(tmp.join("batch.bin")).unwrap().set_len(4096).unwrap();
}
"#,
    )?;
    println!(
        "case,wall_ms,root_ms,tool_peak_ws_MiB,tool_peak_commit_MiB,job_peak_commit_MiB,remaining,tmp_bytes,work_bytes,project_target_bytes"
    );
    for (label, action, isolated) in [
        ("build-1", "build", false),
        ("build-warm", "build", false),
        ("build-isolated-1", "build", true),
        ("build-isolated-2", "build", true),
        ("test-isolated", "test", true),
    ] {
        run(&tools, &bin, &root, label, action, isolated)?;
    }
    Ok(())
}
