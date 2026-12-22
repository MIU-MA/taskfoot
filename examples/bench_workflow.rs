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
    if env::args().nth(1).as_deref() == Some("--prevention") {
        return prevention(&tools, &bin, &root);
    }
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

// Four identical, dependency-free binaries. This is deliberately a test of
// repeated work in one project, not an estimate of how much an arbitrary
// machine will save. Count compilation using Cargo's fresh flag, not timing.
fn prevention(tools: &Toolchain, bin: &Path, root: &Path) -> io::Result<()> {
    println!(
        "mode,commands,compiled,first_ms,warm_median_ms,total_ms,target_bytes,own_peak_ws_bytes,own_peak_commit_bytes,registry_bytes"
    );
    for mode in ["native", "default", "isolated", "guard"] {
        let base = root.join(mode);
        let project = base.join("project");
        let state = base.join("state");
        let storage = base.join("storage");
        let local = state.join("TaskFoot");
        fs::create_dir(&base)?;
        for dir in [&project, &state, &storage] {
            fs::create_dir(dir)?;
        }
        fs::create_dir(project.join("src"))?;
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname='taskfoot_sample'\nversion='0.1.0'\nedition='2024'\n[workspace]\n",
        )?;
        fs::write(
            project.join("src/main.rs"),
            "fn main(){println!(\"synthetic\");}\n",
        )?;
        let command = |path: &Path| -> io::Result<Command> {
            let mut cmd = Command::new(path);
            tools.configure(&mut cmd, &state)?;
            cmd.current_dir(&project)
                .env("LOCALAPPDATA", &state)
                .env("TEMP", &state)
                .env("TMP", &state)
                .env("CARGO_HOME", state.join("cargo-home"))
                .env("GIT_CEILING_DIRECTORIES", &base)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "NUL");
            for var in [
                "TASKFOOT_RUN_ID",
                "TASKFOOT_WORK_DIR",
                "TASKFOOT_GROWTH",
                "CARGO_BUILD_TARGET_DIR",
                "CARGO_TARGET_DIR",
                "CARGO_BUILD_BUILD_DIR",
                "CARGO_ENCODED_RUSTFLAGS",
                "RUSTFLAGS",
            ] {
                cmd.env_remove(var);
            }
            Ok(cmd)
        };
        let mut target = project.join("target");
        if mode == "guard" {
            let saved = command(bin)?
                .args(["guard", "set", "--reuse-cargo", "--storage"])
                .arg(&storage)
                .output()?;
            assert!(
                saved.status.success(),
                "{}",
                String::from_utf8_lossy(&saved.stderr)
            );
            target = fs::read_dir(&storage)?
                .next()
                .unwrap()?
                .path()
                .join("cargo");
        }
        let cargo = Path::new(env!("CARGO"));
        let mut times = Vec::new();
        let (mut compiled, mut own_ws, mut own_commit, mut private, mut shared) = (0, 0, 0, 0, 0);
        let mut runs = std::collections::BTreeSet::new();
        for _ in 0..10 {
            let mut cmd = if mode == "native" {
                command(cargo)?
            } else {
                let mut cmd = command(bin)?;
                cmd.args(["run", "--brief", "--label", "repeat"]);
                if mode == "isolated" {
                    cmd.arg("--cargo-target");
                }
                cmd.arg("--").arg(cargo);
                cmd
            };
            cmd.args(["build", "--offline", "-j", "1", "--message-format=json"]);
            let start = Instant::now();
            let out = cmd.output()?;
            times.push(start.elapsed().as_millis());
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let messages = String::from_utf8(out.stdout).unwrap();
            let artifacts: Vec<_> = messages
                .lines()
                .map(serde_json::from_str::<Value>)
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|v| {
                    v["reason"] == "compiler-artifact" && v["target"]["name"] == "taskfoot_sample"
                })
                .collect();
            assert_eq!(artifacts.len(), 1);
            compiled += usize::from(!artifacts[0]["fresh"].as_bool().unwrap());
            if mode == "native" {
                continue;
            }
            let id = String::from_utf8_lossy(&out.stderr)
                .split_whitespace()
                .find_map(|v| Uuid::parse_str(v).ok())
                .unwrap();
            assert!(runs.insert(id));
            let dir = local.join("runs").join(id.to_string());
            let bill: Value = serde_json::from_slice(&fs::read(dir.join("bill.json"))?)?;
            let mem = &bill["tool_memory"];
            own_ws = own_ws.max(mem["peak_working_set_bytes"].as_u64().unwrap());
            own_commit = own_commit.max(mem["peak_commit_bytes"].as_u64().unwrap());
            assert_eq!(bill["exit_code"], 0);
            assert_eq!(bill["temp"]["logical_bytes"], 0);
            assert_eq!(bill["work"]["complete"], true);
            let work = bill["work"]["logical_bytes"].as_u64().unwrap();
            if mode == "isolated" {
                assert!(
                    work > 0
                        && dir
                            .join("work/cargo-target/debug/taskfoot_sample.exe")
                            .is_file()
                );
                private += work;
            } else {
                assert_eq!(work, 0);
            }
            if mode == "guard" {
                let g = &bill["prevention"];
                assert_eq!(g["cache_before_bytes"], shared);
                shared = g["cache_after_bytes"].as_u64().unwrap();
                assert!(
                    shared > 0 && !project.join("target").exists() && !dir.join("work").exists()
                );
            }
        }
        let scan = |d: &Path| -> io::Result<u64> {
            let r = disk::scan(d, Budget::default())?;
            assert!(r.complete);
            Ok(r.logical_bytes)
        };
        let bytes = if mode == "isolated" {
            private
        } else {
            scan(&target)?
        };
        if mode == "guard" {
            assert_eq!(bytes, shared);
        }
        let metadata = if mode == "native" {
            0
        } else {
            scan(&local)? - private
        };
        assert!(bytes > 0);
        assert_eq!(compiled, if mode == "isolated" { 10 } else { 1 });
        let total = times.iter().sum::<u128>();
        times[1..].sort_unstable();
        println!(
            "{mode},10,{compiled},{},{},{total},{bytes},{own_ws},{own_commit},{metadata}",
            times[0], times[5]
        );
    }
    Ok(())
}
