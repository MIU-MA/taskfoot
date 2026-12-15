//! Only synthetic directories under target, real CLI processes and Git repositories.
#[path = "support/junction.rs"]
mod junction;
#[path = "../src/runner/test_support.rs"]
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};
use taskfoot::{contracts::DirectoryId, disk::directory_id};
use uuid::Uuid;

const BIN: &str = env!("CARGO_BIN_EXE_taskfoot");
const SENTINEL: &str = "PRIVATE_INPUT_MUST_NOT_LEAK_42";
struct Case {
    local: support::Fixture,
    project: PathBuf,
}
impl Case {
    fn new() -> Self {
        let local = support::temp(Uuid::new_v4());
        let project = local.join("合成 workspace");
        fs::create_dir(&project).unwrap();
        Self { local, project }
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.current_dir(&self.project)
            .env("LOCALAPPDATA", &self.local)
            .env("TEMP", &self.local)
            .env("TMP", &self.local);
        cmd
    }
    fn assert(&self, out: Output, code: i32) -> Output {
        let err = String::from_utf8_lossy(&out.stderr);
        let raw = String::from_utf8_lossy(&out.stdout);
        assert!(!raw.contains(SENTINEL) && !err.contains(SENTINEL));
        assert_eq!(out.status.code(), Some(code), "{raw} {err}");
        out
    }
    fn call(&self, args: &[&str], code: i32) -> Output {
        self.assert(self.cmd().args(args).output().unwrap(), code)
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        let out = self.assert(self.cmd().args(args).arg("--json").output().unwrap(), code);
        let raw = std::str::from_utf8(&out.stdout).unwrap();
        assert!(
            !raw.contains("合成 workspace")
                && !raw.contains("file_id")
                && !raw.contains("workspace_secret")
        );
        serde_json::from_str(raw).unwrap()
    }
    fn run(&self, exit: &str) -> String {
        let out = self.call(
            &[
                "run",
                "--label",
                "Review <a> & '安全'",
                "--",
                support::probe().to_str().unwrap(),
                "--file",
                "test/node_modules/.vite/deps/_metadata.json",
                "2",
                "--file",
                "test/node_modules/.vite/deps/chunk-1.js",
                "101",
                "--file",
                "test/node_modules/lib.js",
                "10",
                "--file",
                "test/package-lock.json",
                "13",
                "--file",
                "test/package.json",
                "6",
                "--work-file",
                "outputs/result.txt",
                "7",
                "--exit",
                exit,
            ],
            exit.parse().unwrap(),
        );
        String::from_utf8(out.stderr)
            .unwrap()
            .split_whitespace()
            .find_map(|x| Uuid::parse_str(x).ok())
            .unwrap()
            .to_string()
    }
    fn home(&self, id: &str) -> PathBuf {
        self.local.join("TaskFoot/runs").join(id)
    }
    fn git(&self, args: &[&str]) {
        let output = Command::new("git.exe")
            .current_dir(&self.project)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args([
                "-c",
                "core.hooksPath=NUL",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        )
    }
    fn hook(&self, system: &str, ev: &str, session: &str, turn: &str, code: i32) -> Value {
        let mut process = self
            .cmd()
            .args(["hook", system])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let msg = json!({"cwd":self.project,"session_id":session,"turn_id":turn,"hook_event_name":ev,"prompt":SENTINEL,"last_assistant_message":SENTINEL,"transcript_path":SENTINEL,"outcome":"success"});
        process
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&msg).unwrap())
            .unwrap();
        let out = self.assert(process.wait_with_output().unwrap(), code);
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

#[test]
fn confirm_is_per_cache_preview_rechecks_and_restores_without_overwrite() {
    let c = Case::new();
    let id = c.run("0");
    let home = c.home(&id);
    let old = fs::read(home.join("report.json")).unwrap();
    let bill = c.json(&["bill", &id], 0);
    let history = c.json(&["history"], 0);
    assert_eq!(history["rows"][0]["run_id"], id);
    let exported = c.json(&["dashboard", "--out", "audit.html"], 0);
    assert_eq!(exported["rows"], 1);
    let html = fs::read_to_string(c.project.join("audit.html")).unwrap();
    assert!(html.contains(&format!("v{}", taskfoot::contracts::VERSION)));
    assert!(html.contains(r"Review \u003ca\u003e \u0026") && !html.contains("Review <a>"));
    assert!(!html.contains("file_id") && !html.contains("test/node_modules"));
    c.json(&["dashboard", "--out", "audit.html"], 3);
    assert_eq!(
        fs::read_to_string(c.project.join("audit.html")).unwrap(),
        html
    );
    assert_eq!(bill["temp"]["logical_bytes"], 132);
    assert_eq!(bill["work"]["logical_bytes"], 7);
    assert_eq!(bill["work"]["protected_bytes"], 7);
    assert_eq!(bill["checks"]["items"][0]["lockfile"], "package-lock.json");
    assert_eq!(bill["recoverable_count"], 1, "{bill}");
    let preview = c.json(&["plan", &id], 0);
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
    let code = preview["items"][0]["confirmation"].as_str().unwrap();
    let cache = home.join("tmp/test/node_modules/.vite/deps");
    let path = cache.join("chunk-1.js");
    assert!(path.exists());
    c.json(&["quarantine", &id], 2);
    c.json(
        &["quarantine", &id, "--confirm", "aaaaaaaaaaaaaaaaaaaaaaaa"],
        4,
    );
    let lock = fs::File::open(&path).unwrap();
    let result = c.json(&["quarantine", &id, "--confirm", code], 4);
    assert_eq!(result["items"][0]["state"], "in_use");
    drop(lock);
    let sibling = fs::File::open(home.join("tmp/test/node_modules/lib.js")).unwrap();
    let result = c.json(&["quarantine", &id, "--confirm", code], 4);
    assert_eq!(result["items"][0]["state"], "in_use");
    drop(sibling);
    assert!(path.exists());
    let held = c.json(&["quarantine", &id, "--confirm", code], 0);
    assert_eq!(held["released_bytes"], 0);
    assert_eq!(held["items"][0]["state"], "isolated");
    let vault = c.json(&["vault"], 0);
    assert_eq!(vault["items"][0]["state"], "directory_matched");
    assert_eq!(vault["items"][0]["recorded_bytes"], 103);
    assert_eq!(vault["items"][0]["run_id"], id);
    assert_eq!(vault["released_bytes"], 0);
    assert!(!cache.exists());
    assert_eq!(c.json(&["verify", &id], 0)["decrease_bytes"], 103);
    assert_eq!(c.json(&["plan", &id], 0)["items"][0]["state"], "isolated");
    assert!(home.join("work/outputs/result.txt").exists());
    assert!(home.join("tmp/test/node_modules/lib.js").exists());
    fs::create_dir(&cache).unwrap();
    c.json(&["restore", &id, "--confirm", code], 4);
    fs::rename(&cache, home.join("replacement")).unwrap();
    c.json(&["restore", &id, "--confirm", code], 0);
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
    assert_eq!(path.metadata().unwrap().len(), 101);
    assert_eq!(c.json(&["verify", &id], 0)["decrease_bytes"], 0);
    assert_eq!(old, fs::read(home.join("report.json")).unwrap());
    fs::write(&path, b"changed").unwrap();
    c.json(&["quarantine", &id, "--confirm", code], 4);
    assert_eq!(fs::read(path).unwrap(), b"changed");
    let mut forged = bill;
    forged["checks"]["items"][0]["path"] = json!(format!("../../{SENTINEL}"));
    fs::write(home.join("bill.json"), serde_json::to_vec(&forged).unwrap()).unwrap();
    c.json(&["bill", &id], 3);
    c.json(&["plan", &id], 4);
    assert_eq!(c.json(&["history"], 4)["invalid"], 1);
}

#[test]
fn replacing_a_parent_with_a_junction_after_preview_never_moves_either_tree() {
    let c = Case::new();
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let code = plan["items"][0]["confirmation"].as_str().unwrap();
    let parent = c.home(&id).join("tmp/test/node_modules/.vite");
    let saved = c.local.join("kept");
    let outside = c.local.join("outside");
    fs::create_dir_all(outside.join("deps")).unwrap();
    fs::write(outside.join("deps/chunk-1.js"), SENTINEL).unwrap();
    fs::rename(&parent, &saved).unwrap();
    fs::create_dir(&parent).unwrap();
    junction::link(&c.local, &parent, &outside);
    let result = c.json(&["quarantine", &id, "--confirm", code], 4);
    fs::remove_dir(&parent).unwrap(); // only the synthetic link
    assert_eq!(result["items"][0]["state"], "review_changed");
    assert!(result["items"][0]["confirmation"].is_null());
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
    assert_eq!(
        fs::read_to_string(outside.join("deps/chunk-1.js")).unwrap(),
        SENTINEL
    );
    assert_eq!(saved.join("deps/chunk-1.js").metadata().unwrap().len(), 101);
}

#[test]
fn a_new_ntfs_stream_after_preview_explains_why_the_confirmation_is_refused() {
    let c = Case::new();
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let code = plan["items"][0]["confirmation"].as_str().unwrap();
    let dir = c.home(&id).join("tmp/test/node_modules/.vite/deps");
    let ads = dir.join("chunk-1.js:fixture");
    fs::write(&ads, SENTINEL).unwrap();
    let result = c.json(&["quarantine", &id, "--confirm", code], 4);
    assert_eq!(result["items"][0]["state"], "named_stream");
    assert!(result["items"][0]["confirmation"].is_null());
    assert_eq!(result["released_bytes"], 0);
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
    assert_eq!(fs::read_to_string(ads).unwrap(), SENTINEL);
    assert_eq!(dir.join("chunk-1.js").metadata().unwrap().len(), 101);
}

#[test]
fn state_publication_and_cache_roundtrip_work_beyond_max_path() {
    use std::os::windows::ffi::OsStrExt;
    let c = Case::new();
    let local = c
        .local
        .join("合成深目录".repeat(25))
        .join("long path ".repeat(10).trim());
    fs::create_dir_all(&local).unwrap();
    assert!(local.as_os_str().encode_wide().count() > 260);
    let call = |args: &[&str]| {
        c.assert(
            c.cmd()
                .env("LOCALAPPDATA", &local)
                .args(args)
                .output()
                .unwrap(),
            0,
        )
    };
    let out = call(&[
        "run",
        "--",
        support::probe().to_str().unwrap(),
        "--file",
        "node_modules/.vite/deps/_metadata.json",
        "2",
        "--file",
        "node_modules/.vite/deps/a.js",
        "17",
    ]);
    let id = String::from_utf8(out.stderr)
        .unwrap()
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap()
        .to_string();
    let plan: Value = serde_json::from_slice(&call(&["plan", &id, "--json"]).stdout).unwrap();
    let token = plan["items"][0]["confirmation"].as_str().unwrap();
    call(&["quarantine", &id, "--confirm", token]);
    call(&["restore", &id, "--confirm", token]);
    call(&["show", &id]);
    call(&["bill", &id]);
    call(&["verify", &id]);
    let home = local.join("TaskFoot/runs").join(id);
    assert_eq!(
        fs::metadata(home.join("tmp/node_modules/.vite/deps/a.js"))
            .unwrap()
            .len(),
        17
    );
    assert!(
        !fs::read_dir(home).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );
}

#[test]
fn vault_keeps_unknown_or_replaced_locations_unverified() {
    let c = Case::new();
    let id = codex_id(&c.hook("codex", "UserPromptSubmit", "session", "one", 0));
    let path = c.home(&id).join("held-112233445566112233445566");
    fs::create_dir(&path).unwrap();
    fs::write(path.join(SENTINEL), b"synthetic").unwrap();
    let v = c.json(&["vault"], 4);
    assert_eq!(v["unverified"], 1);
    assert!(v["items"][0]["recorded_bytes"].is_null());
    assert_eq!(v["items"][0]["state"], "unverified");
    assert!(path.join(SENTINEL).exists());
}

#[test]
fn review_does_not_borrow_locks_from_unrelated_ancestors() {
    let c = Case::new();
    let empty = c.json(&["review", "--root", "."], 0);
    assert_eq!(empty["deletion"]["status"], "not_proven");
    assert!(empty["deletion"]["safe_bytes"].is_null());
    let nested = c.project.join("child");
    let deps = nested.join("node_modules");
    fs::create_dir_all(&deps).unwrap();
    fs::write(c.project.join("package.json"), b"{}").unwrap();
    fs::write(c.project.join("package-lock.json"), b"{}").unwrap();
    fs::write(nested.join("package.json"), b"{}").unwrap();
    fs::write(deps.join("module.js"), b"entry").unwrap();
    let check = || c.json(&["review", "--root", "."], 0);
    let v = check();
    assert!(v["checks"]["items"][0]["lockfile"].is_null());
    assert_eq!(v["checks"]["items"][0]["basis"], "manifest_only");
    fs::write(nested.join("package-lock.json"), b"{}").unwrap();
    let v = check();
    assert_eq!(v["checks"]["items"][0]["basis"], "manifest_and_lock");
    // Even with a local lock, the project itself must be retained.
    assert_eq!(v["deletion"]["status"], "hold");
    assert_eq!(v["deletion"]["scope"], "whole_root");
    assert!(
        v["deletion"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("protected_present"))
    );
    assert!(
        v["deletion"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("project_detected"))
    );
    assert!(v["deletion"]["safe_bytes"].is_null());
    assert_eq!(v["deletion"]["permanent_delete_supported"], false);
    let lock = fs::File::open(deps.join("module.js")).unwrap();
    let busy = check();
    assert_eq!(busy["checks"]["items"][0]["sharing"], "in_use");
    assert_eq!(busy["deletion"]["status"], "hold");
    drop(lock);
    assert_eq!(fs::read(deps.join("module.js")).unwrap(), b"entry");
}

#[test]
fn git_dirty_unknown_and_changed_after_plan_block_isolation() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    fs::write(c.project.join("workspace_secret"), b"first").unwrap();
    c.git(&["add", "workspace_secret"]);
    c.git(&["commit", "-m", "initial", "-q"]);
    let read = || c.json(&["review", "--root", "."], 0);
    assert_eq!(read()["git"]["state"], "clean");
    let id = c.run("0");
    let p = c.json(&["plan", &id], 0);
    let t = p["items"][0]["confirmation"].as_str().unwrap();
    fs::write(c.project.join("workspace_secret"), b"changed now").unwrap();
    fs::write(c.project.join(SENTINEL), b"other").unwrap();
    let dirty = read();
    assert_eq!(dirty["git"]["state"], "dirty");
    assert_eq!(dirty["git"]["unstaged"], 1);
    assert_eq!(dirty["git"]["untracked"], 1);
    c.git(&["add", "workspace_secret"]);
    assert_eq!(read()["git"]["staged"], 1);
    assert_eq!(
        c.json(&["quarantine", &id, "--confirm", t], 4)["items"][0]["state"],
        "git_dirty"
    );
    c.git(&["config", "filter.demo.clean", "do-not-execute"]);
    assert_eq!(
        c.json(&["review", "--root", "."], 4)["git"]["state"],
        "unknown"
    );
    assert!(
        c.home(&id)
            .join("tmp/test/node_modules/.vite/deps")
            .exists()
    );
}

#[test]
fn linked_worktrees_are_checked_and_unknown_git_indirection_is_refused() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    fs::write(c.project.join("tracked"), b"first").unwrap();
    c.git(&["add", "tracked"]);
    c.git(&["commit", "-m", "initial", "-q"]);
    c.git(&["worktree", "add", "-q", "--detach", "linked tree", "HEAD"]);
    let read = |code| c.json(&["review", "--root", "linked tree"], code);
    assert_eq!(read(0)["git"]["state"], "clean");
    let linked = c.project.join("linked tree");
    fs::write(linked.join("tracked"), b"second").unwrap();
    assert_eq!(read(0)["git"]["unstaged"], 1);
    fs::write(linked.join(".git"), b"gitdir: ../.git\n").unwrap();
    assert_eq!(read(4)["git"]["state"], "unknown");
}

#[test]
fn cargo_target_is_opt_in_measured_in_work_and_never_eligible() {
    let c = Case::new();
    c.call(
        &["run", "--label", "--cargo-target", "--", BIN, "--version"],
        2,
    );
    assert!(!c.local.join("TaskFoot").exists());
    c.call(
        &["run", "--cargo-target", "--cargo-target", "--", "cargo.exe"],
        2,
    );
    fs::write(
        c.project.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::create_dir(c.project.join("src")).unwrap();
    fs::write(
        c.project.join("src/lib.rs"),
        b"pub fn add(a:u32,b:u32)->u32{a+b}",
    )
    .unwrap();
    let inherited = c.local.join("inherited");
    let build = |redirect: bool| {
        let mut cmd = c.cmd();
        cmd.env("CARGO_TARGET_DIR", &inherited).arg("run");
        if redirect {
            cmd.arg("--cargo-target");
        }
        let out = c.assert(
            cmd.args([
                "--label",
                "compile",
                "--",
                env!("CARGO"),
                "build",
                "--offline",
                "-q",
            ])
            .output()
            .unwrap(),
            0,
        );
        String::from_utf8(out.stderr)
            .unwrap()
            .split_whitespace()
            .find_map(|s| Uuid::parse_str(s).ok())
            .unwrap()
            .to_string()
    };
    let id = build(true);
    let bill = c.json(&["bill", &id], 0);
    assert_eq!(bill["cargo_target"], true);
    assert!(bill["work"]["logical_bytes"].as_u64().unwrap() > 0);
    for key in ["peak_working_set_bytes", "peak_commit_bytes"] {
        assert!(bill["tool_memory"][key].as_u64().unwrap() > 0);
    }
    assert!(
        c.home(&id)
            .join("work/cargo-target/debug/libfixture.rlib")
            .is_file()
    );
    assert!(!c.project.join("target").exists());
    assert!(!inherited.exists());
    assert_eq!(bill["recoverable_count"], 0);
    let plain = build(false);
    assert!(inherited.join("debug/libfixture.rlib").is_file());
    let bill = c.json(&["bill", &plain], 0);
    assert_eq!(bill["cargo_target"], false);
    assert_eq!(bill["work"]["logical_bytes"], 0);
}

#[test]
fn failed_job_retains_exit_and_is_never_eligible() {
    let c = Case::new();
    let id = c.run("7");
    let bill = c.json(&["bill", &id], 0);
    assert_eq!(bill["exit_code"], 7);
    assert_eq!(bill["recoverable_count"], 0);
    assert_eq!(bill["outcome"], "failed");
    let refused = c.json(&["plan", &id], 4);
    assert!(
        refused["holds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "task_not_successful")
    );
    assert_eq!(refused["released_bytes"], 0);
    c.json(&["restore", "../bad", "--confirm", "1234"], 2);
}

#[test]
fn report_only_history_preserves_usage_without_inventing_a_work_folder_or_receipts() {
    let c = Case::new();
    let id = c.run("0");
    let home = c.home(&id);
    // Recreate a pre-ledger record by setting aside only this fixture's sidecars.
    for name in ["context.json", "bill.json", "receipts.json", "work"] {
        fs::rename(home.join(name), c.local.join(name)).unwrap();
    }
    let old = c.json(&["history"], 0);
    let row = &old["rows"][0];
    assert_eq!(row["scope"], "legacy_report");
    assert_eq!(row["temp"]["logical_bytes"], 132);
    assert!(row["work"].is_null());
    assert_eq!(row["recoverable_count"], 0);
    assert_eq!(c.json(&["show", &id], 0)["process"]["exit_code"], 0);
    assert_eq!(c.json(&["verify", &id], 0)["decrease_bytes"], 0);
    assert_eq!(c.json(&["bill", &id], 4)["outcome"], "legacy_report");
    c.json(&["plan", &id], 4);
}

fn codex_id(v: &Value) -> String {
    let msg = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    msg.split(|c: char| !c.is_ascii_hexdigit() && c != '-')
        .find_map(|piece| Uuid::parse_str(piece).ok())
        .unwrap()
        .to_string()
}

#[test]
fn codex_replays_and_interrupts_are_private_and_idempotent() {
    let c = Case::new();
    let submit = || c.hook("codex", "UserPromptSubmit", SENTINEL, "turn A", 0);
    let id = codex_id(&submit());
    assert_eq!(codex_id(&submit()), id);
    let other = codex_id(&c.hook("codex", "UserPromptSubmit", SENTINEL, "turn B", 0));
    assert_ne!(id, other);
    fs::write(c.home(&id).join("tmp/item"), b"hello").unwrap();
    fs::write(c.home(&id).join("work/work"), b"two").unwrap();
    let end = c.hook("codex", "Stop", SENTINEL, "turn A", 0);
    assert!(end["systemMessage"].as_str().unwrap().contains(&id));
    assert_eq!(c.hook("codex", "Stop", SENTINEL, "turn A", 0), json!({}));
    c.hook("codex", "Interrupt", SENTINEL, "turn B", 0);
    c.hook("codex", "Stop", SENTINEL, "turn B", 0);
    let a = c.json(&["show", &id], 0);
    let b = c.json(&["bill", &other], 0);
    assert_eq!(a["temp"]["logical_bytes"], 5);
    assert_eq!(a["work"]["logical_bytes"], 3);
    assert!(a["remaining"].is_null());
    assert!(a["tool_memory"].is_null() && a["cargo_target"] == false);
    assert_eq!(b["outcome"], "interrupted");
    assert!(b["temp"].is_null() && b["cpu_ms"].is_null());
    c.json(&["plan", &id], 4);
    c.json(&["verify", &id], 4);
    for name in ["started.json", "bill.json", "context.json"] {
        let data = fs::read_to_string(c.home(&id).join(name)).unwrap();
        assert!(
            !data.contains(SENTINEL)
                && !data.contains("turn A")
                && !data.contains("合成 workspace")
        );
    }
    let mut forged = a;
    forged["tool_memory"] = json!({"peak_working_set_bytes": 1, "peak_commit_bytes": 1});
    fs::write(
        c.home(&id).join("bill.json"),
        serde_json::to_vec(&forged).unwrap(),
    )
    .unwrap();
    c.json(&["bill", &id], 3);
}

#[test]
fn orca_turns_use_one_bound_snapshot_and_cannot_quarantine() {
    let c = Case::new();
    let a = c.hook("orca", "start", "launch1", "launch1", 0);
    let b = c.hook("orca", "start", "launch2", "launch2", 0);
    assert_ne!(a["env"]["TEMP"], b["env"]["TEMP"]);
    let home = PathBuf::from(a["env"]["TEMP"].as_str().unwrap());
    fs::write(home.join("data"), b"12345").unwrap();
    c.hook("orca", "done", "launch1", "launch1", 0);
    let id = a["run_id"].as_str().unwrap();
    let first = c.json(&["bill", id], 0);
    assert_eq!(first["temp"]["logical_bytes"], 5);
    assert_eq!(first["scope"], "session_snapshot");
    c.hook("orca", "done", "nonexistent", "fake", 4);
    let turn = c.hook("orca", "start", "launch1", "next", 0);
    assert!(turn.get("env").is_none());
    fs::write(home.join("data"), b"1234567").unwrap();
    c.hook("orca", "done", "launch1", "next", 0);
    let next = turn["run_id"].as_str().unwrap();
    assert_eq!(c.json(&["bill", next], 0)["temp"]["logical_bytes"], 7);
    assert_eq!(c.json(&["bill", id], 0)["temp"]["logical_bytes"], 5);
    c.json(&["plan", next], 4);
}

#[test]
fn codex_configuration_is_previewed_and_never_overwritten() {
    let c = Case::new();
    let preview = c.call(&["connect", "codex"], 0);
    let v: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(v["hooks"]["Interrupt"][0]["hooks"][0]["timeout"], 3);
    assert!(!c.project.join(".codex").exists());
    c.call(&["connect", "codex", "--install"], 0);
    let cfg = c.project.join(".codex/hooks.json");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&cfg).unwrap()).unwrap(),
        v
    );
    fs::write(&cfg, b"keep").unwrap();
    c.call(&["connect", "codex", "--install"], 3);
    assert_eq!(fs::read(cfg).unwrap(), b"keep");
}

#[test]
fn history_distinguishes_empty_limited_corrupt_and_unfinished() {
    let c = Case::new();
    assert_eq!(c.json(&["history"], 0)["found"], 0);
    c.json(&["history", "--limit", "0"], 2);
    c.json(&["history", "--limit", "501"], 2);
    c.json(&["dashboard", "--out", "../escape.html"], 3);
    c.json(&["dashboard", "--out", "file.html:stream.html"], 3);
    let a = codex_id(&c.hook("codex", "UserPromptSubmit", "session", "A", 0));
    let b = codex_id(&c.hook("codex", "UserPromptSubmit", "session", "B", 0));
    let history = c.json(&["history", "--limit", "1"], 0);
    assert_eq!(history["truncated"], true);
    assert_eq!(history["found"], 2);
    assert_eq!(history["rows"][0]["outcome"], "unfinished");
    assert!(history["rows"][0]["temp"].is_null());
    fs::write(c.home(&a).join("started.json"), b"corrupt").unwrap();
    let history = c.json(&["history"], 4);
    assert_eq!(history["invalid"], 1);
    assert_eq!(history["rows"][0]["run_id"], b);
}
