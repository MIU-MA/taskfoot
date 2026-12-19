//! Public CLI acceptance checks. The shared helper uses directory identity
//! only for fixture management. All assertions exercise the CLI.
#[path = "../src/runner/test_support.rs"]
mod support;

use serde_json::{Value, json};
use std::{
    env, fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
use taskfoot::{contracts::DirectoryId, disk::directory_id};
use uuid::Uuid;

const MIB: u64 = 1 << 20;
const BIN: &str = env!("CARGO_BIN_EXE_taskfoot");
const ENV_MARK: &str = "fake-only-env-3579";
const ARG_MARK: &str = "fake-only-arg-2468";

fn checked_path(id: Uuid) -> PathBuf {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut path = project.to_owned();
    for name in ["target", &id.to_string(), "tmp"] {
        path.push(name);
        let m = path.symlink_metadata().unwrap();
        assert!(m.is_dir() && m.file_attributes() & 0x400 == 0);
    }
    assert_eq!(
        path.canonicalize().unwrap(),
        project
            .canonicalize()
            .unwrap()
            .join("target")
            .join(id.to_string())
            .join("tmp")
    );
    path
}

struct Case {
    id: Uuid,
    dir: PathBuf,
    _fixture: support::Fixture,
}

impl Drop for Case {
    fn drop(&mut self) {
        // Keep the original path check. The guard also checks the UUID
        // directory's file identity before performing the teardown.
        if !thread::panicking() {
            let root = checked_path(self.id);
            assert_eq!(root, self.dir);
        }
    }
}

fn clean(bytes: &[u8]) -> &str {
    let text = std::str::from_utf8(bytes).unwrap();
    assert!(!text.contains(ENV_MARK) && !text.contains(ARG_MARK));
    text
}

fn output(out: Output, code: i32) -> Output {
    clean(&out.stdout);
    let err = clean(&out.stderr);
    assert_eq!(out.status.code(), Some(code), "{err}");
    out
}

fn run_id(out: &Output) -> String {
    clean(&out.stderr)
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap()
        .to_string()
}

fn file(path: &Path, size: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create_new(path).unwrap().set_len(size).unwrap();
}

impl Case {
    fn new() -> Self {
        let id = Uuid::new_v4();
        let fixture = support::temp(id);
        let dir = fixture.to_path_buf();
        assert_eq!(dir, checked_path(id));
        Self {
            id,
            dir,
            _fixture: fixture,
        }
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.current_dir(&self.dir)
            .env_remove("TASKFOOT_RUN_ID")
            .env("LOCALAPPDATA", &self.dir)
            .env("TEMP", &self.dir)
            .env("TMP", &self.dir)
            .env("E2E_TOKEN", ENV_MARK)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn probe(&self) -> Command {
        let mut cmd = self.cli();
        cmd.args(["run", "--label", "review-75", "--"])
            .arg(support::probe());
        cmd
    }

    fn invoke(&self, args: &[&str], code: i32) -> Output {
        output(self.cli().args(args).output().unwrap(), code)
    }

    fn json(&self, args: &[&str], code: i32) -> Value {
        let out = output(self.cli().args(args).arg("--json").output().unwrap(), code);
        let text = clean(&out.stdout);
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["schema_version"], 1);
        assert!(!text.contains(&self.id.to_string()) && !text.contains("file_id"));
        v
    }

    fn home(&self, id: &str) -> PathBuf {
        self.dir
            .join("TaskFoot/runs")
            .join(Uuid::parse_str(id).unwrap().to_string())
    }
}

#[test]
fn a01_a09_threshold_history_and_identity() {
    let c = Case::new();
    let out = output(
        c.probe()
            .args([
                "--file",
                "副本 空格/node_modules/pkg",
                "8388608",
                "--file",
                "demo.tar.gz",
                "67108864",
                "--file",
                "other",
                "1048576",
            ])
            .output()
            .unwrap(),
        0,
    );
    assert!(out.stdout.is_empty());
    let id = run_id(&out);
    let home = c.home(&id);
    let tmp = home.join("tmp");
    let original = fs::read(home.join("report.json")).unwrap();
    let r = c.json(&["show", &id], 0);
    assert_eq!(r["run_id"], id);
    assert_eq!(r["status"], "complete");
    let s = &r["scan"];
    assert_eq!(s["scope"], "run_temp");
    assert_eq!(s["complete"], true);
    assert_eq!(s["logical_bytes"], 73 * MIB);
    assert_eq!(s["review_bytes"], 72 * MIB);
    assert_eq!(s["other_bytes"], MIB);
    assert_eq!(s["protected_bytes"], 0);
    let findings = s["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    assert_eq!(findings[0]["kind"], "archive");
    assert_eq!(findings[0]["bytes"], 64 * MIB);
    assert_eq!(findings[1]["path"], "副本 空格/node_modules");
    assert_eq!(findings[1]["bytes"], 8 * MIB);
    let manual = c.json(&["scan", "--root", tmp.to_str().unwrap(), "--top", "1"], 0);
    assert_eq!(manual["attribution"], "unknown");
    assert_eq!(manual["scope"], "manual_root");
    assert_eq!(manual["findings"].as_array().unwrap().len(), 1);
    assert_eq!(manual["review_bytes"], s["review_bytes"]);

    let moved = c.dir.join("moved.tar.gz");
    fs::rename(tmp.join("demo.tar.gz"), &moved).unwrap();
    assert_eq!(moved.metadata().unwrap().len(), 64 * MIB);
    let v = c.json(&["verify", &id], 0);
    assert_eq!(v["comparable"], true);
    assert_eq!(v["before_bytes"], 73 * MIB);
    assert_eq!(v["after_bytes"], 9 * MIB);
    assert_eq!(v["decrease_bytes"], 64 * MIB);
    let human = c.invoke(&["verify", &id], 0);
    assert!(clean(&human.stdout).contains("目录留存减少 64 MiB"));
    assert!(clean(&human.stdout).contains("无法推断物理空间释放量"));
    let alias = c.invoke(&["recheck", &id], 0);
    assert!(clean(&alias.stdout).contains("处理建议"));
    fs::rename(&tmp, c.dir.join("original")).unwrap();
    for replace in [false, true] {
        if replace {
            fs::create_dir(&tmp).unwrap();
        }
        let v = c.json(&["verify", &id], 4);
        assert_eq!(v["comparable"], false);
        assert_eq!(v.get("decrease_bytes"), Some(&Value::Null));
        assert!(
            v["warnings"]
                .as_array()
                .unwrap()
                .contains(&json!("identity_changed"))
        );
    }
    assert_eq!(c.json(&["show", &id], 0), r);
    assert_eq!(fs::read(home.join("report.json")).unwrap(), original);
}

#[test]
fn a02_shared_links_and_nested_packages() {
    let c = Case::new();
    let deps = c.dir.join("review-75/node_modules");
    file(&deps.join("shared"), 8 * MIB);
    fs::hard_link(deps.join("shared"), deps.join("alias")).unwrap();
    file(&deps.join("pkg/node_modules/deep/src/code.js"), MIB);
    let s = c.json(&["scan", "--root", "review-75"], 0);
    assert_eq!(s["attribution"], "unknown");
    assert_eq!(s["logical_bytes"], 9 * MIB);
    assert_eq!(s["protected_bytes"], 8 * MIB);
    assert_eq!(s["protections"][0]["reason"], "shared_file");
    assert_eq!(s["review_bytes"], MIB);
    assert_eq!(s["findings"].as_array().unwrap().len(), 1);
    assert_eq!(s["findings"][0]["path"], "node_modules");
    assert!(!c.dir.join("TaskFoot").exists());
}

#[test]
fn a03_protection_precedes_classification_and_links_are_skipped() {
    let c = Case::new();
    let tree = c.dir.join("old");
    let mut sentinels = vec![];
    for name in [
        ".git/config",
        "work/.git",
        "src/untracked.rs",
        "src/node_modules/x",
        "outputs/node_modules/report",
        "node_modules/p/.ENV.test",
        "node_modules/p/private.DB",
        "node_modules/p/cache.db-journal",
        "node_modules/p/main.SQLite3",
        "node_modules/p/main-wal",
        "node_modules/p/main-shm",
        "node_modules/p/disk.VHDX",
        "node_modules/p/.git/head",
        "node_modules/p/outputs/result",
        "pg/PG_VERSION",
        "pg/base/node_modules/data",
        "Docker/volumes/test/_data/node_modules/d",
        ".env",
    ] {
        let path = tree.join(name);
        file(&path, 0);
        fs::write(&path, b"sentinel").unwrap();
        let stamp = path.metadata().unwrap().modified().unwrap();
        sentinels.push((path, stamp));
    }
    file(&tree.join("node_modules/p/src/test.js"), 17);
    file(&tree.join("outputs/result.zip"), 64 * MIB);
    file(&c.dir.join("outside/escape.zip"), 64 * MIB);
    // Fixed, relative literals only. /D disables cmd AutoRun.
    let link = Command::new("cmd.exe")
        .current_dir(&c.dir)
        .args(["/D", "/C", "mklink", "/J", r"old\link", "outside"])
        .env("TEMP", &c.dir)
        .env("TMP", &c.dir)
        .output()
        .unwrap();
    assert!(link.status.success());
    let junction = tree.join("link");
    assert_eq!(
        junction.canonicalize().unwrap(),
        c.dir.join("outside").canonicalize().unwrap()
    );
    let s = c.json(&["scan", "--root", "old"], 4);
    assert_eq!(
        c.json(&["scan", "--root", r"old\link"], 2)["error"],
        "invalid_root"
    );
    fs::remove_dir(junction).unwrap();
    assert!(c.dir.join("outside/escape.zip").is_file());
    assert_eq!(s["complete"], false);
    assert_eq!(s["skipped_entries"], 1);
    for warning in ["project_detected", "reparse_skipped"] {
        assert!(s["warnings"].as_array().unwrap().contains(&json!(warning)));
    }
    let protected = 64 * MIB + sentinels.len() as u64 * 8;
    assert_eq!(s["protected_bytes"], protected);
    assert_eq!(s["logical_bytes"], protected + 17);
    assert_eq!(s["review_bytes"], 17);
    assert_eq!(s["findings"].as_array().unwrap().len(), 1);
    assert_eq!(s["findings"][0]["path"], "node_modules");
    assert_eq!(
        c.json(&["scan", "--root", "old/outputs"], 0)["review_bytes"],
        0
    );
    for (path, stamp) in sentinels {
        assert_eq!(path.metadata().unwrap().modified().unwrap(), stamp);
        assert_eq!(fs::read(path).unwrap(), b"sentinel");
    }
}

#[test]
fn a04_concurrent_same_label_same_filename() {
    let c = Case::new();
    let launch = |bytes| {
        c.probe()
            .args(["--file", "same.bin", bytes, "--sleep-ms", "500"])
            .spawn()
            .unwrap()
    };
    let mut a = launch("3145728");
    let b = launch("7340032");
    let overlap = a.try_wait().unwrap().is_none();
    let left = run_id(&output(a.wait_with_output().unwrap(), 0));
    let right = run_id(&output(b.wait_with_output().unwrap(), 0));
    assert!(overlap);
    assert_ne!(left, right);
    assert_ne!(
        c.home(&left).join("tmp").canonicalize().unwrap(),
        c.home(&right).join("tmp").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_dir(c.dir.join("TaskFoot/runs")).unwrap().count(),
        2
    );
    for (id, size) in [(left, 3 * MIB), (right, 7 * MIB)] {
        let report = c.json(&["show", &id], 0);
        assert_eq!(report["run_id"], id);
        assert_eq!(report["label"], "review-75");
        assert_eq!(report["scan"]["logical_bytes"], size);
        assert_eq!(
            fs::metadata(c.home(&id).join("tmp/same.bin"))
                .unwrap()
                .len(),
            size
        );
    }
}

#[test]
fn a05_outside_writes() {
    // Re-enter only this test as a child. Even deliberately ignored TEMP
    // writes must be contained in the case's fresh worktree directory.
    if let Ok(raw) = env::var("T5_CASE_ID") {
        let cwd = checked_path(Uuid::parse_str(&raw).unwrap());
        assert_eq!(env::current_dir().unwrap(), cwd);
        let mode = env::var("T5_MODE").unwrap();
        assert!(matches!(mode.as_str(), "mixed" | "outside"));
        file(&cwd.join(&mode), 9 * MIB);
        if mode == "mixed" {
            let id = Uuid::parse_str(&env::var("TASKFOOT_RUN_ID").unwrap()).unwrap();
            let tmp = cwd.join("TaskFoot/runs").join(id.to_string()).join("tmp");
            assert_eq!(PathBuf::from(env::var_os("TEMP").unwrap()), tmp);
            assert_eq!(PathBuf::from(env::var_os("TMP").unwrap()), tmp);
            assert_eq!(
                tmp.canonicalize().unwrap(),
                cwd.canonicalize()
                    .unwrap()
                    .join("TaskFoot/runs")
                    .join(id.to_string())
                    .join("tmp")
            );
            file(&tmp.join("inside"), 1);
        }
        return;
    }
    let c = Case::new();
    for (mode, bytes) in [("mixed", 1), ("outside", 0)] {
        let out = output(
            c.cli()
                .args(["run", "--"])
                .arg(env::current_exe().unwrap())
                .args(["--exact", "a05_outside_writes"])
                .env("T5_CASE_ID", c.id.to_string())
                .env("T5_MODE", mode)
                .output()
                .unwrap(),
            0,
        );
        assert_eq!(c.dir.join(mode).metadata().unwrap().len(), 9 * MIB);
        let text = clean(&out.stderr);
        assert!(text.contains("不含目录外写入") && text.contains("无法证明写入者"));
        assert!(!text.contains("没有任何磁盘写入"));
        let r = c.json(&["show", &run_id(&out)], 0);
        assert_eq!(r["scan"]["scope"], "run_temp");
        assert_eq!(r["scan"]["logical_bytes"], bytes);
    }
}

#[test]
fn a06_exit_seven_with_self_exiting_child() {
    let c = Case::new();
    let out = output(
        c.probe()
            .args(["--count", "--child-ms", "8000", "--signal", "--exit", "7"])
            .output()
            .unwrap(),
        7,
    );
    let id = run_id(&out);
    let r = c.json(&["show", &id], 0);
    let p = &r["process"];
    assert_eq!(p["exit_code"], 7);
    assert_eq!(p["coverage"], "job");
    assert!(p["observed_after_ms"].as_u64().unwrap() < 2000);
    assert!(p["cpu_ms"].is_u64() && p["peak_commit_bytes"].as_u64().unwrap() > 0);
    assert_eq!(p["remaining"].as_array().unwrap().len(), 1);
    assert_eq!(p["remaining"][0]["name"], "合成 probe.exe");
    assert!(
        r["holds"]
            .as_array()
            .unwrap()
            .contains(&json!("live_descendant"))
    );
    assert!(clean(&out.stderr).contains("暂缓处理"));
    let tmp = c.home(&id).join("tmp");
    assert_eq!(
        fs::read_to_string(tmp.join("launches.txt")).unwrap(),
        format!("{id}\n")
    );
    let marker = tmp.join("child-finished");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !marker.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    assert!(marker.is_file());
    assert_eq!(c.json(&["show", &id], 0), r);
}

#[test]
fn a07_synthetic_partial_history_display_only() {
    // No CLI injection hook. This exercises the public reader and display,
    // not the association failure itself (covered by runner::tests).
    let c = Case::new();
    let out = output(
        c.probe().args(["--count", "--exit", "7"]).output().unwrap(),
        7,
    );
    let id = run_id(&out);
    let mut history = c.json(&["show", &id], 0);
    history["status"] = json!("partial");
    history["holds"] = json!(["unknown_processes"]);
    history["process"] = json!({
        "coverage":"unavailable", "exit_code":7, "remaining":null, "cpu_ms":null,
        "peak_commit_bytes":null, "observed_after_ms":null, "warnings":["job_unavailable"]
    });
    let home = c.home(&id);
    fs::rename(home.join("report.json"), c.dir.join("original.json")).unwrap();
    fs::write(
        home.join("report.json"),
        serde_json::to_vec(&history).unwrap(),
    )
    .unwrap();
    assert_eq!(c.json(&["show", &id], 0), history);
    let shown = c.invoke(&["show", &id], 0);
    let text = clean(&shown.stdout);
    assert!(text.contains("当时仍运行 未知") && text.contains("暂缓处理"));
    assert!(!text.contains("仍运行 0") && !text.contains("无残留"));
}

#[test]
fn a08_partial_then_interrupted_history() {
    let c = Case::new();
    let deep = format!("{}data", "d/".repeat(256));
    let out = output(
        c.probe()
            .args(["--file", "visible", "31", "--file", &deep, "99"])
            .output()
            .unwrap(),
        0,
    );
    let id = run_id(&out);
    let r = c.json(&["show", &id], 0);
    assert_eq!(r["status"], "partial");
    assert_eq!(r["scan"]["complete"], false);
    assert_eq!(r["scan"]["logical_bytes"], 31);
    assert!(
        r["scan"]["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("scan_limit"))
    );
    assert!(
        r["holds"]
            .as_array()
            .unwrap()
            .contains(&json!("incomplete_scan"))
    );
    assert!(clean(&out.stderr).contains("下界"));
    assert_eq!(
        c.json(&["verify", &id], 4).get("decrease_bytes"),
        Some(&Value::Null)
    );
    let home = c.home(&id);
    fs::rename(home.join("report.json"), c.dir.join("saved.json")).unwrap();
    let interrupted = c.json(&["show", &id], 0);
    assert_eq!(interrupted["status"], "interrupted");
    assert_eq!(interrupted.get("scan"), Some(&Value::Null));
    assert!(clean(&c.invoke(&["show", &id], 0).stdout).contains("中断"));
    let v = c.json(&["verify", &id], 4);
    assert_eq!(v.get("decrease_bytes"), Some(&Value::Null));
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("interrupted"))
    );
    assert!(!home.join("report.json").exists());
}

#[test]
fn a10_arguments_and_secrets() {
    let c = Case::new();
    let out = output(
        c.probe()
            .args(["--file", "中文 空格/文件", "123", "--check-argv"])
            .arg(&c.dir)
            .args([
                "",
                "中文 空格",
                "a\tb",
                "a\"b",
                "x\\\"y",
                "尾部 \\",
                "&|<>%",
            ])
            .output()
            .unwrap(),
        0,
    );
    let id = run_id(&out);
    let home = c.home(&id);
    assert_eq!(
        fs::metadata(home.join("tmp/中文 空格/文件")).unwrap().len(),
        123
    );
    let out = output(
        c.cli()
            .args(["run", "--", BIN, "--help", ARG_MARK])
            .output()
            .unwrap(),
        0,
    );
    let secret_id = run_id(&out);
    for run in [&secret_id, &id] {
        for name in ["started.json", "report.json"] {
            let data = fs::read(c.home(run).join(name)).unwrap();
            assert!(!clean(&data).contains(&c.id.to_string()));
        }
        for action in ["show", "verify"] {
            c.invoke(&[action, run], 0);
            c.json(&[action, run], 0);
        }
    }
    for action in ["show", "verify"] {
        for forged in [
            format!("../{id}"),
            format!(r"{id}\..\{ARG_MARK}"),
            ARG_MARK.to_owned(),
        ] {
            assert_eq!(c.json(&[action, &forged], 2)["error"], "invalid_arguments");
        }
        assert_eq!(
            c.json(&[action, &Uuid::new_v4().to_string()], 3)["error"],
            "invalid_history"
        );
    }
    output(
        c.cli()
            .args(["run", "--"])
            .arg(c.dir.join(format!("{ARG_MARK}.exe")))
            .output()
            .unwrap(),
        2,
    );
}
