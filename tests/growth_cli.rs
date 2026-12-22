//! No real prompts, agents, package caches or changes to the recycle bin.
#![cfg(windows)]
#[path = "../src/runner/test_support.rs"]
mod support;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use taskfoot::{contracts::DirectoryId, disk::directory_id};
use uuid::Uuid;

const MIB: u64 = 1 << 20;
const PRIVATE: &str = "UNPUBLISHED-SYNTHETIC-FIELD";
struct Case {
    user: support::Fixture,
    local: PathBuf,
    temp: PathBuf,
    cwd: PathBuf,
    account: PathBuf,
}
impl Case {
    fn new() -> Self {
        let user = support::temp(Uuid::new_v4());
        let local = user.join("AppData/Local");
        let temp = local.join("Temp");
        let cwd = user.join("项目 workspace");
        let account = user.join(".codex/sessions");
        for d in [&temp, &cwd, &account] {
            fs::create_dir_all(d).unwrap();
        }
        Self {
            user,
            local,
            temp,
            cwd,
            account,
        }
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_taskfoot"));
        cmd.current_dir(&self.cwd)
            .env("USERPROFILE", &self.user)
            .env("APPDATA", self.user.join("AppData/Roaming"))
            .env("LOCALAPPDATA", &self.local)
            .env("TMP", &self.temp)
            .env("TEMP", &self.temp)
            .env_remove("TASKFOOT_RUN_ID")
            .env_remove("TASKFOOT_WORK_DIR")
            .env_remove("TASKFOOT_GROWTH");
        cmd
    }
    fn write(&self, file: &Path, mb: u64) {
        assert!(file.starts_with(&*self.user));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::File::create_new(file)
            .unwrap()
            .set_len(mb * MIB)
            .unwrap()
    }
    fn book(&self) -> PathBuf {
        self.local.join("TaskFoot/space/growth-v1.json")
    }
    fn read(&self) -> Vec<u8> {
        fs::read(self.book()).unwrap()
    }
    fn space(&self, args: &[&str], code: i32) -> Value {
        let output = self
            .cmd()
            .args(["space", "--json"])
            .args(args)
            .output()
            .unwrap();
        let raw = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(code), "{raw}");
        if args.contains(&"--today") {
            for word in [PRIVATE, "file_id", "serial", ":\\", "项目 workspace"] {
                assert!(!raw.contains(word));
            }
        }
        serde_json::from_str(&raw).unwrap()
    }
    fn today(&self) -> Value {
        let r = self.space(&["--today"], 0);
        assert_eq!(r["scope"], "today");
        assert_eq!(r["saved"], false);
        r["today"].clone()
    }
    fn hook(&self, host: &str, kind: &str, id: &str) -> Value {
        let mut child = self
            .cmd()
            .args(["hook", host])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let msg = json!({"cwd":self.cwd,"session_id":id,"turn_id":id,"prompt":PRIVATE,"last_assistant_message":PRIVATE,"hook_event_name":kind,"outcome":"success"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&msg).unwrap())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}: {}",
            kind,
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}
fn by_area<'a>(data: &'a Value, field: &str, area: &str) -> &'a Value {
    data[field]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["area"] == area)
        .unwrap_or_else(|| panic!("missing {area} in {data}"))
}

#[test]
fn today_does_not_require_or_create_drive_history_and_discover_previews_do_not_advance_it() {
    let f = Case::new();
    let empty = f.today();
    assert_eq!(empty["observations"], 0);
    assert!(empty["free_change_bytes"].is_null());
    assert!(!f.local.join("TaskFoot").exists());
    f.write(&f.account.join("day-1"), 1);
    let first = f.space(&["--discover"], 0);
    assert_eq!(first["today"]["observations"], 1);
    assert_eq!(
        by_area(&first["today"], "locations", "codex")["state"],
        "first_seen"
    );
    let before = f.read();
    f.write(&f.account.join("day-2"), 4);
    let preview = f.space(&["--discover", "--read-only"], 0);
    assert_eq!(preview["today"]["preview"], true);
    assert_eq!(
        by_area(&preview["today"], "locations", "codex")["change_bytes"],
        4 * MIB
    );
    assert_eq!(f.today()["observations"], 1);
    assert_eq!(before, f.read());
    for args in [
        ["--today", "--discover"],
        ["--today", "--today"],
        ["--today", "--read-only"],
    ] {
        assert_eq!(
            f.cmd()
                .arg("space")
                .args(args)
                .output()
                .unwrap()
                .status
                .code(),
            Some(2)
        );
    }
    assert_eq!(before, f.read());
}

#[test]
fn codex_replay_and_orca_interleave_keep_one_pair_per_id_no_paths_or_prompts() {
    let f = Case::new();
    f.write(&f.account.join(PRIVATE), 2);
    f.write(
        &f.temp
            .join(format!("summer-review184-{PRIVATE}/source.dat")),
        7,
    );
    let a = f.hook("codex", "UserPromptSubmit", PRIVATE);
    assert_eq!(a, f.hook("codex", "UserPromptSubmit", PRIVATE));
    f.write(&f.account.join("more"), 3);
    let orca = f.hook("orca", "start", "synthetic-orca");
    f.write(&f.account.join("last"), 5);
    f.write(&f.temp.join("summer-review185/node_modules/lib"), 6);
    f.hook("codex", "Interrupt", PRIVATE);
    f.hook("codex", "Stop", PRIVATE);
    f.hook("orca", "done", "synthetic-orca");
    let day = f.today();
    let pair = &day["latest_pair"];
    assert_eq!(day["observations"], 4);
    assert_eq!(day["started"], 2);
    assert_eq!(day["finished"], 2);
    assert_eq!(pair["source"], "orca");
    assert_eq!(pair["run_id"], orca["run_id"]);
    assert_eq!(by_area(&day, "locations", "codex")["change_bytes"], 8 * MIB);
    assert_eq!(by_area(pair, "locations", "codex")["change_bytes"], 5 * MIB);
    assert_eq!(by_area(&day, "copies", "review")["seen_today"], 2);
    assert_eq!(
        by_area(&day, "copies", "review")["sampled_allocated_bytes"],
        13 * MIB
    );
    let raw = String::from_utf8(f.read()).unwrap();
    for secret in [
        PRIVATE,
        "summer-review",
        "synthetic-orca",
        "项目 workspace",
        ":\\",
    ] {
        assert!(!raw.contains(secret));
    }
    let out = f.cmd().args(["space", "--today"]).output().unwrap();
    let msg = String::from_utf8(out.stdout).unwrap();
    assert!(msg.contains("增加 8 MiB") && msg.contains("增加 5 MiB") && msg.contains("最近一轮"));
    assert!(!msg.contains(PRIVATE));
}

#[test]
fn disabled_and_broken_journals_do_not_change_command_exit_or_bill() {
    let f = Case::new();
    let probe = support::probe();
    let run = |mode: &str| {
        let output = f
            .cmd()
            .env("TASKFOOT_GROWTH", mode)
            .args(["run", "--brief", "--"])
            .arg(&probe)
            .args(["--file", "note.bin", "17", "--exit", "7"])
            .output()
            .unwrap();
        let text = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(7), "{text}");
        let id = text
            .split_whitespace()
            .find_map(|w| Uuid::parse_str(w).ok())
            .unwrap();
        let bill = f
            .cmd()
            .args(["bill", &id.to_string(), "--json"])
            .output()
            .unwrap();
        assert!(bill.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&bill.stdout).unwrap()["temp"]["logical_bytes"],
            17
        );
        id
    };
    run("0");
    assert!(!f.book().exists());
    let id = run("1");
    let day = f.today();
    assert_eq!(day["observations"], 2);
    assert_eq!(day["latest_pair"]["source"], "command");
    assert_eq!(day["latest_pair"]["run_id"], id.to_string());
    fs::write(f.book(), b"broken").unwrap();
    run("1");
    let read = f.space(&["--today"], 4);
    assert!(read.get("today").is_none());
    assert!(
        read["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("growth_unavailable"))
    );
    assert_eq!(f.read(), b"broken");
}

#[test]
fn same_name_replacement_and_a_shared_file_cannot_report_growth() {
    let f = Case::new();
    f.write(&f.account.join("a"), 1);
    f.write(&f.local.join("npm-cache/a"), 2);
    f.hook("codex", "UserPromptSubmit", "one");
    fs::rename(&f.account, f.user.join("earlier")).unwrap();
    f.write(&f.account.join("b"), 5);
    fs::hard_link(f.local.join("npm-cache/a"), f.user.join("also")).unwrap();
    f.hook("codex", "Stop", "one");
    let day = f.today();
    for (area, state) in [("codex", "replaced"), ("npm", "shared")] {
        let entry = by_area(&day, "locations", area);
        assert_eq!(entry["state"], state, "{day}");
        assert!(entry["change_bytes"].is_null());
    }
    assert!(
        day["latest_pair"]["locations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn simultaneous_task_events_merge_without_lost_or_duplicate_rows() {
    let f = Case::new();
    simultaneous(&f);
    let day = f.today();
    assert_eq!(day["started"], 4);
    assert_eq!(day["finished"], 4);
    assert_eq!(day["observations"], 8);
    assert_eq!(day["latest_pair"]["source"], "codex");
}

fn simultaneous(f: &Case) {
    for event in ["UserPromptSubmit", "Stop"] {
        std::thread::scope(|s| {
            for i in 0..4 {
                let fixture = f;
                s.spawn(move || fixture.hook("codex", event, &format!("t-{i}")));
            }
        });
    }
}

#[test]
fn busy_near_capacity_book_keeps_all_four_pairs_and_the_daily_anchor() {
    let f = Case::new();
    for sub in [
        "npm-cache",
        "Docker/wsl",
        "Claude-3p",
        "pip/Cache",
        "Temp/DockerDesktopUpdates",
        "Temp/node-compile-cache",
        "Temp/vscode-stable-user-x64",
        "Temp/x-review-07",
        "Temp/build-19",
        "Temp/x-deps-02",
    ] {
        f.write(&f.local.join(sub).join("sample.bin"), 1);
    }
    f.space(&["--discover"], 0);
    let mut data: Value = serde_json::from_slice(&f.read()).unwrap();
    let anchor = data["samples"][0].clone();
    // Simulate repeated manual measurements before a burst of hooks.
    data["samples"] = Value::Array(vec![anchor.clone(); 96]);
    let bytes = serde_json::to_vec(&data).unwrap();
    assert!(bytes.len() > 160_000);
    fs::write(f.book(), bytes).unwrap();
    simultaneous(&f);
    let day = f.today();
    assert_eq!(day["observations"], 96);
    assert_eq!(day["started"], 4);
    assert_eq!(day["finished"], 4);
    assert_eq!(day["trimmed"], true);
    assert_eq!(
        serde_json::from_slice::<Value>(&f.read()).unwrap()["samples"][0],
        anchor
    );
    assert!(
        fs::read_dir(f.book().parent().unwrap()).unwrap().all(|e| e
            .unwrap()
            .path()
            .extension()
            .is_none_or(|s| s != "part"))
    );
}

#[test]
fn locked_book_warns_without_retrying_a_command_or_overwriting_history() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Case::new();
    f.space(&["--discover"], 0);
    let before = f.read();
    let _guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(f.book().with_file_name("write.lock"))
        .unwrap();
    let out = f
        .cmd()
        .args(["run", "--brief", "--"])
        .arg(support::probe())
        .args(["--count", "--exit", "7"])
        .output()
        .unwrap();
    let msg = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(7), "{msg}");
    assert_eq!(msg.matches("记录正被占用").count(), 2, "{msg}");
    let run = msg
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap();
    let home = f.local.join("TaskFoot/runs").join(run.to_string());
    assert_eq!(
        fs::read_to_string(home.join("tmp/launches.txt"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert!(home.join("bill.json").is_file());
    assert_eq!(f.read(), before);
}
