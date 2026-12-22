//! Only synthetic directories under target, real CLI processes and Git repositories.
#[path = "support/junction.rs"]
mod junction;
#[path = "../examples/support/offline.rs"]
mod offline;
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
        self.hook_env(system, ev, session, turn, code, &json!({}))
    }
    fn hook_env(
        &self,
        system: &str,
        ev: &str,
        session: &str,
        turn: &str,
        code: i32,
        env: &Value,
    ) -> Value {
        let mut process = self
            .cmd()
            .envs(
                env.as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k, v.as_str().unwrap())),
            )
            .args(if system == "bound" {
                vec!["hook", "orca", "--bound"]
            } else {
                vec!["hook", system]
            })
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
    let before = c.json(&["audit", &id], 0);
    assert_eq!(before["work"]["current_bytes"], 7);
    assert_eq!(before["temp"]["current_bytes"], 132);
    assert_eq!(before["held_bytes"], 0);
    let area_size = before["logical_bytes"].as_u64().unwrap();
    assert_eq!(area_size, before["records_bytes"].as_u64().unwrap() + 139);
    let all = c.json(&["audit", "--top", "1"], 0);
    assert_eq!(all["logical_bytes"], area_size);
    assert_eq!(all["items"][0]["run_id"], id);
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
    let during = c.json(&["audit", &id], 0);
    assert_eq!(during["logical_bytes"], area_size);
    assert_eq!(during["held_locations"], 1);
    assert_eq!(during["held_bytes"], 103);
    assert_eq!(during["temp"]["decrease_bytes"], 103);
    assert_eq!(during["temp"]["current_bytes"], 29);
    assert_eq!(during["work"]["current_bytes"], 7);
    assert!(!during.to_string().contains(code));
    assert_eq!(c.json(&["plan", &id], 0)["items"][0]["state"], "isolated");
    assert!(home.join("work/outputs/result.txt").exists());
    assert!(home.join("tmp/test/node_modules/lib.js").exists());
    fs::create_dir(&cache).unwrap();
    c.json(&["restore", &id, "--confirm", code], 4);
    fs::rename(&cache, home.join("replacement")).unwrap();
    c.json(&["restore", &id, "--confirm", code], 0);
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
    // This test left its empty replacement alongside the registration. It
    // must not be presented as a known part of the controlled layout.
    let with_extra = c.json(&["audit", &id], 4);
    assert_eq!(with_extra["unclassified_bytes"], 0);
    assert!(
        with_extra["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("unknown_storage"))
    );
    fs::rename(
        home.join("replacement"),
        c.local.join("retained-replacement"),
    )
    .unwrap();
    let after = c.json(&["audit", &id], 0);
    assert_eq!(after["logical_bytes"], area_size);
    assert_eq!(after["held_bytes"], 0);
    assert_eq!(after["temp"]["decrease_bytes"], 0);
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
fn new_credentials_and_backups_stop_isolation_without_preventing_recovery() {
    let c = Case::new();
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let code = plan["items"][0]["confirmation"].as_str().unwrap();
    let dir = c.home(&id).join("tmp/test/node_modules");
    let picked = dir.join(".vite/deps");
    let secret = dir.join(".npmrc");
    fs::write(&secret, SENTINEL).unwrap();
    let result = c.json(&["quarantine", &id, "--confirm", code], 4);
    assert_eq!(result["items"][0]["state"], "sensitive_present");
    assert!(result["items"][0]["confirmation"].is_null());
    assert!(picked.is_dir());
    fs::rename(&secret, c.local.join("saved")).unwrap();
    c.json(&["quarantine", &id, "--confirm", code], 0);
    let backup = dir.join("settings.bak");
    fs::write(&backup, SENTINEL).unwrap();
    c.json(&["restore", &id, "--confirm", code], 0);
    assert!(picked.is_dir());
    assert_eq!(fs::read_to_string(&backup).unwrap(), SENTINEL);
    assert_eq!(
        c.json(&["plan", &id], 4)["items"][0]["state"],
        "sensitive_present"
    );
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
}

#[test]
fn nested_sensitive_markers_override_broad_parent_protection_on_confirmation() {
    let c = Case::new();
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let code = plan["items"][0]["confirmation"].as_str().unwrap();
    let tmp = c.home(&id).join("tmp");
    let cache = tmp.join("test/node_modules/.vite/deps/chunk-1.js");
    let files = [
        ("src/keys/auth.pem", "credentials"),
        ("outputs/旧备份.zip", "backup"),
        ("src/config/.env.local", "environment"),
        ("outputs/dev/state.db", "database"),
        ("src/test/volumes/metadata.bin", "docker_data"),
        ("outputs/guest.avhdx", "virtual_disk"),
        ("outputs/packages/p/.docker/config.json", "credentials"),
        ("src/project/.yarnrc.yml", "credentials"),
    ];
    for (i, (name, reason)) in files.into_iter().enumerate() {
        let marker = tmp.join(name);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, SENTINEL).unwrap();
        let nested = c.json(&["scan", "--root", tmp.to_str().unwrap(), "--space"], 0);
        assert_eq!(
            nested["stats"]["protected_by_reason"][reason],
            SENTINEL.len(),
            "{name}"
        );
        let denied = c.json(&["plan", &id], 4);
        assert_eq!(denied["items"][0]["state"], "sensitive_present");
        assert!(denied["items"][0]["confirmation"].is_null());
        let denied = c.json(&["quarantine", &id, "--confirm", code], 4);
        assert_eq!(denied["items"][0]["state"], "sensitive_present");
        assert_eq!(fs::read_to_string(&marker).unwrap(), SENTINEL);
        assert_eq!(cache.metadata().unwrap().len(), 101);
        fs::rename(&marker, c.local.join(format!("marker-{i}"))).unwrap();
    }
    assert_eq!(c.json(&["plan", &id], 0)["items"][0]["confirmation"], code);
    assert_eq!(c.json(&["vault"], 0)["items"], json!([]));
}

#[test]
fn sensitive_original_task_never_creates_a_receipt_and_labels_cannot_spoof_names() {
    let c = Case::new();
    c.call(
        &["run", "--label", "a\u{202e}exe", "--", BIN, "--version"],
        2,
    );
    assert!(!c.local.join("TaskFoot").exists());
    let out = c.call(
        &[
            "run",
            "--",
            support::probe().to_str().unwrap(),
            "--file",
            "node_modules/.vite/deps/_metadata.json",
            "2",
            "--file",
            "node_modules/.vite/deps/a.js",
            "10",
            "--file",
            "node_modules/p/key.pem",
            "1",
        ],
        0,
    );
    let id = String::from_utf8(out.stderr)
        .unwrap()
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap()
        .to_string();
    let bill = c.json(&["bill", &id], 0);
    assert_eq!(bill["recoverable_count"], 0);
    assert!(
        bill["holds"]
            .as_array()
            .unwrap()
            .contains(&json!("sensitive_present"))
    );
    assert!(!c.home(&id).join("receipts.json").exists());
    let refused = c.json(&["plan", &id], 4);
    assert_eq!(refused["error"], "not_managed");
    assert_eq!(refused["holds"], json!(["sensitive_present"]));
    assert_eq!(refused["items"], json!([]));
    assert_eq!(refused["released_bytes"], 0);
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
fn review_of_node_modules_keeps_nested_protections_without_a_false_identity_change() {
    let c = Case::new();
    let pkg = c.project.join("node_modules/pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("index.js"), b"entry").unwrap();
    fs::write(pkg.join(".env.example"), b"keep").unwrap();
    fs::write(pkg.join("test.db"), b"database").unwrap();
    let v = c.json(&["review", "--root", "node_modules"], 0);
    assert_eq!(v["complete"], true);
    assert_eq!(v["scan"]["review_bytes"], 5);
    assert_eq!(v["scan"]["protected_bytes"], 12);
    let row = &v["checks"]["items"][0];
    assert_eq!(row["path"], ".");
    assert_eq!(row["sharing"], "no_conflict_observed");
    assert_eq!(v["deletion"]["status"], "hold");
    assert!(
        v["deletion"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("protected_present"))
    );
    assert!(v["deletion"]["safe_bytes"].is_null());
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
fn git_in_a_filtered_orca_environment_can_still_detect_edits_without_path_lookup() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    let file = c.project.join("workspace_secret");
    fs::write(&file, b"before").unwrap();
    c.git(&["add", "workspace_secret"]);
    c.git(&["commit", "-qm", "initial"]);
    let review = || {
        let out = c
            .cmd()
            .env_remove("ProgramW6432")
            .env_remove("ProgramFiles")
            .env("PATH", &c.local)
            .args(["review", "--root", ".", "--json"])
            .output()
            .unwrap();
        let stdout = c.assert(out, 0).stdout;
        serde_json::from_slice::<Value>(&stdout).unwrap()
    };
    assert_eq!(review()["git"]["state"], "clean");
    fs::write(&file, b"after").unwrap();
    let dirty = review();
    assert_eq!(dirty["git"]["state"], "dirty");
    assert_eq!(dirty["deletion"]["status"], "hold");
}

#[test]
fn git_broken_nested_marker_never_inherits_a_parent_status() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    fs::create_dir_all(c.project.join("nested/.git")).unwrap();
    let row = c.json(&["review", "--root", "nested"], 4);
    assert_eq!(row["git"]["state"], "unknown");
    assert_eq!(row["complete"], false);
    assert_eq!(row["deletion"]["status"], "hold");
    assert!(row["deletion"]["safe_bytes"].is_null());
    c.git(&["config", "include.path", "local-fixture.inc"]);
    let parent = c.json(&["review", "--root", "."], 4);
    assert_eq!(parent["git"]["limitation"], "custom_configuration");
}

#[test]
fn git_skipped_index_entries_block_a_previously_eligible_cache() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    let file = c.project.join("workspace_secret");
    fs::write(&file, b"first").unwrap();
    c.git(&["add", "workspace_secret"]);
    c.git(&["commit", "-qm", "initial"]);
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let token = plan["items"][0]["confirmation"].as_str().unwrap();
    for flag in ["assume-unchanged", "skip-worktree"] {
        c.git(&["update-index", &format!("--{flag}"), "workspace_secret"]);
        fs::write(&file, b"modified and not visible in ordinary status").unwrap();
        let review = c.json(&["review", "--root", "."], 4);
        assert_eq!(review["git"]["state"], "unknown");
        assert_eq!(review["git"]["limitation"], "index_exclusions");
        let denied = c.json(&["quarantine", &id, "--confirm", token], 4);
        assert_eq!(denied["items"][0]["state"], "git_index_exclusions");
        assert!(denied["items"][0]["confirmation"].is_null());
        assert!(
            c.home(&id)
                .join("tmp/test/node_modules/.vite/deps")
                .is_dir()
        );
        c.git(&["update-index", &format!("--no-{flag}"), "workspace_secret"]);
        assert_eq!(
            c.json(&["review", "--root", "."], 0)["git"]["state"],
            "dirty"
        );
        fs::write(&file, b"first").unwrap();
    }
    assert_eq!(c.json(&["plan", &id], 0)["items"][0]["confirmation"], token);
}

#[test]
fn git_link_without_a_gitmodules_file_blocks_isolation_without_visiting_the_child() {
    let c = Case::new();
    c.git(&["init", "-q"]);
    c.git(&["commit", "--allow-empty", "-qm", "first"]);
    let id = c.run("0");
    let plan = c.json(&["plan", &id], 0);
    let token = plan["items"][0]["confirmation"].as_str().unwrap();
    // A local gitlink can exist without .gitmodules or a checked-out child.
    c.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000,1111111111111111111111111111111111111111,workspace_secret",
    ]);
    c.git(&["commit", "-qm", "gitlink"]);
    let review = c.json(&["review", "--root", "."], 4);
    assert_eq!(review["git"]["state"], "unknown");
    assert_eq!(review["git"]["limitation"], "submodules_unchecked");
    let held = c.json(&["quarantine", &id, "--confirm", token], 4);
    assert_eq!(held["items"][0]["state"], "git_submodules");
    assert!(held["items"][0]["confirmation"].is_null());
    assert!(
        c.home(&id)
            .join("tmp/test/node_modules/.vite/deps")
            .is_dir()
    );
    assert!(!c.project.join("workspace_secret").exists());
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
    let tools = offline::Toolchain::current(false).unwrap();
    let build = |redirect: bool| {
        let mut cmd = c.cmd();
        tools.configure(&mut cmd, &c.local).unwrap();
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
    let resources = c.json(&["trace", &id, "--now"], 4);
    assert_eq!(resources["current"]["logical_bytes"], 8);
    let ranked = c.json(&["trace", &id, "--now", "--top", "5"], 4);
    assert_eq!(ranked["current"], resources["current"]);
    assert_eq!(ranked["current"]["breakdown"]["temp"]["other_bytes"], 5);
    assert_eq!(ranked["current"]["breakdown"]["work"]["other_bytes"], 3);
    assert_eq!(ranked["file_ranking"]["files"].as_array().unwrap().len(), 2);
    assert!(ranked["trace"].is_null() && ranked["directory_delta"].is_null());
    assert!(resources.get("file_ranking").is_none());
    assert!(resources["trace"].is_null() && resources["remaining_at_grace"].is_null());
    assert!(resources["logical_delta_bytes"].is_null());
    assert!(
        resources["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("observer_only"))
    );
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
    let live = c.json(&["audit", next], 0);
    assert_eq!(live["storage_run_id"], id);
    assert_eq!(live["temp"]["current_bytes"], 7);
    assert!(live["temp"]["decrease_bytes"].is_null());
    let resources = c.json(&["trace", next, "--now"], 4);
    assert_eq!(resources["current"]["logical_bytes"], 7);
    assert_eq!(resources["source"], "orca");
    assert!(resources["trace"].is_null() && resources["logical_delta_bytes"].is_null());
    assert!(
        live["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("owner_snapshot"))
    );
    c.json(&["plan", next], 4);
}

#[test]
fn audit_counts_shared_links_only_once_and_detects_swapped_work() {
    let c = Case::new();
    assert_eq!(c.json(&["audit"], 0)["logical_bytes"], 0);
    assert!(!c.local.join("TaskFoot").exists());
    let id = c.run("0");
    let home = c.home(&id);
    let first = c.json(&["audit", &id], 0);
    let original = first["logical_bytes"].as_u64().unwrap();
    let source = home.join("work/outputs/preserved");
    fs::write(&source, [0; 165]).unwrap();
    let changed = c.json(&["audit", &id], 0);
    assert_eq!(changed["work"]["decrease_bytes"], -165);
    fs::hard_link(&source, home.join("tmp/extra")).unwrap();
    let shared = c.json(&["audit", &id], 0);
    assert_eq!(shared["logical_bytes"], original + 165);
    assert!(shared["work"]["decrease_bytes"].is_null());
    assert!(shared["temp"]["decrease_bytes"].is_null());
    assert!(
        shared["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("linked_storage"))
    );
    let value = c.json(&["audit"], 0);
    assert_eq!(value["items"][0]["shared"], true);
    let before = home.join("work");
    fs::rename(&before, c.local.join("old-work")).unwrap();
    fs::create_dir(&before).unwrap();
    let rejected = c.json(&["audit", &id], 4);
    assert!(rejected["work"].is_null());
    assert!(rejected["logical_bytes"].is_null());
    assert_eq!(rejected["warnings"], json!(["identity_changed"]));
}

#[test]
fn audit_refuses_unknown_or_emptied_vault_directories_and_hides_untrusted_names() {
    let c = Case::new();
    let id = c.run("0");
    let home = c.home(&id);
    let plan = c.json(&["plan", &id], 0);
    let code = plan["items"][0]["confirmation"].as_str().unwrap();
    c.json(&["quarantine", &id, "--confirm", code], 0);
    let held = home.join(format!("held-{code}"));
    for f in ["_metadata.json", "chunk-1.js"] {
        fs::rename(held.join(f), c.local.join(f)).unwrap();
    }
    let empty = c.json(&["audit", &id], 4);
    assert_eq!(empty["held_locations"], 1);
    assert_eq!(empty["held_bytes"], 0);
    assert!(
        empty["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("held_changed"))
    );
    assert!(empty["temp"]["decrease_bytes"].is_null());
    fs::rename(&held, c.local.join("old")).unwrap();
    fs::create_dir(&held).unwrap();
    fs::write(held.join(SENTINEL), [0; 103]).unwrap();
    let changed = c.json(&["audit", &id], 4);
    assert_eq!(changed["held_locations"], 0);
    assert_eq!(changed["unclassified_bytes"], 103);
    assert!(
        changed["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("unknown_storage"))
    );
    let rogue = home.parent().unwrap().join(SENTINEL);
    fs::create_dir(&rogue).unwrap();
    fs::write(rogue.join("data"), [0; 23]).unwrap();
    let global = c.json(&["audit"], 4);
    assert_eq!(global["items"][1]["run_id"], Value::Null);
    assert_eq!(global["items"][1]["logical_bytes"], 23);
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

#[test]
fn brief_mode_is_opt_in_and_links_only_the_persisted_bill() {
    let c = Case::new();
    let exe = support::probe();
    let exe = exe.to_str().unwrap();
    c.call(&["run", "--brief", "--brief", "--", exe], 2);
    assert!(!c.local.join("TaskFoot").exists());
    let out = c.call(
        &[
            "run",
            "--label",
            "bill-test",
            "--brief",
            "--",
            exe,
            "--file",
            "build/node_modules/demo/dep.js",
            "4096",
            "--work-file",
            "outputs/demo.txt",
            "11",
            "--exit",
            "7",
        ],
        7,
    );
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    let id = stderr
        .split_whitespace()
        .find_map(|s| Uuid::parse_str(s).ok())
        .unwrap()
        .to_string();
    for fragment in [
        "退出码 7",
        "临时 4 KiB",
        "工作 11 B",
        "暂缓隔离",
        "任务未成功结束",
        "仅计专用目录",
    ] {
        assert!(stderr.contains(fragment), "{stderr}");
    }
    assert!(stderr.contains(&format!("taskfoot-gui --bill {id}")));
    assert!(
        !stderr.contains("dep.js") && !stderr.contains(r":\") && !stderr.contains("合成 workspace")
    );
    assert!(stderr.lines().count() <= 8);
    let bill = c.json(&["bill", &id], 0);
    assert_eq!(bill["exit_code"], 7);
    assert_eq!(bill["temp"]["logical_bytes"], 4096);
    assert_eq!(bill["work"]["logical_bytes"], 11);
    assert_eq!(c.json(&["show", &id], 0)["scan"]["review_bytes"], 4096);
    assert_eq!(c.json(&["history"], 0)["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn connector_status_tracks_only_the_registered_directory_and_never_assumes_trust() {
    let c = Case::new();
    let status = || c.json(&["connect", "status"], 0);
    let initial = status();
    assert_eq!(initial["codex"]["configuration"], "missing");
    assert!(initial["codex"]["latest"].is_null());
    assert!(!c.local.join("TaskFoot").exists() && !c.project.join(".codex").exists());
    c.call(&["connect", "codex", "--install"], 0);
    assert_eq!(status()["codex"]["configuration"], "ready");
    let a = codex_id(&c.hook("codex", "UserPromptSubmit", "one", "A", 0));
    let open = status();
    assert_eq!(open["codex"]["latest"]["run_id"], a);
    assert_eq!(open["codex"]["latest"]["outcome"], "unfinished");
    fs::write(c.home(&a).join("tmp/fixture"), [1; 51]).unwrap();
    let previous = c.local.join("before");
    fs::rename(&c.project, &previous).unwrap();
    fs::create_dir(&c.project).unwrap();
    assert!(status()["codex"]["latest"].is_null());
    assert_eq!(c.hook("codex", "Stop", "one", "A", 0), json!({}));
    assert!(!c.home(&a).join("bill.json").exists());
    fs::rename(&c.project, c.local.join("replacement")).unwrap();
    fs::rename(previous, &c.project).unwrap();
    c.hook("codex", "Stop", "one", "A", 0);
    let finished = status();
    assert_eq!(finished["codex"]["latest"]["outcome"], "stopped");
    assert_eq!(finished["codex"]["latest"]["temp_bytes"], 51);
    assert_eq!(finished["codex"]["trust"], "unknown");
    assert_eq!(finished["orca"]["trust"], "unknown");
}

#[test]
fn codex_inside_verified_orca_session_is_not_counted_twice() {
    let c = Case::new();
    let orca = c.hook("orca", "start", "parent", "parent", 0);
    let env = &orca["env"];
    for ev in ["UserPromptSubmit", "Stop", "Interrupt"] {
        assert_eq!(c.hook_env("codex", ev, "session", "A", 0, env), json!({}));
    }
    assert_eq!(c.json(&["history"], 0)["found"], 1);
    let mut fake = env.clone();
    fake["TEMP"] = json!(c.project);
    let id = codex_id(&c.hook_env("codex", "UserPromptSubmit", "session", "B", 0, &fake));
    c.hook_env("codex", "Stop", "session", "B", 0, env);
    assert_eq!(c.json(&["bill", &id], 0)["outcome"], "stopped");
    c.hook("orca", "done", "parent", "parent", 0);
    assert_eq!(
        c.hook_env("codex", "UserPromptSubmit", "session", "C", 0, env),
        json!({})
    );
    assert_eq!(c.json(&["history"], 0)["found"], 2);
    let state = c.json(&["connect", "status"], 0);
    assert_eq!(state["orca"]["latest"]["run_id"], orca["run_id"]);
    assert_eq!(state["codex"]["latest"]["run_id"], id);
}

#[test]
fn paired_codex_terminal_ignores_startup_completion_and_settles_per_prompt() {
    let c = Case::new();
    c.call(&["connect", "setup"], 0);
    let outer = c.hook("bound", "codex_launch", "term", "term", 0);
    assert_eq!(outer["completion_trigger"], "codex_hooks");
    let id = outer["run_id"].as_str().unwrap();
    let path = c.home(id);
    let event = |name, turn| c.hook_env("codex", name, SENTINEL, turn, 0, &outer["env"]);
    let latest = || c.json(&["connect", "status"], 0)["orca"]["latest"].clone();
    assert_eq!(latest()["completion_trigger"], "codex_hooks");
    for _ in 0..2 {
        c.hook("bound", "done", "term", "term", 4);
        c.hook("bound", "start", "term", "spurious", 4);
    }
    // A stale Stop must never claim the first turn, nor can an unrelated session end it.
    assert_eq!(event("Stop", "missing"), json!({}));
    assert!(!path.join("codex-first.json").exists());
    for _ in 0..2 {
        assert_eq!(event("UserPromptSubmit", "first"), json!({}));
    }
    for name in ["UserPromptSubmit", "Stop", "Interrupt"] {
        let stray = c.hook_env("codex", name, "nested", "first", 0, &outer["env"]);
        assert_eq!(stray, json!({}));
    }
    assert_eq!(latest()["outcome"], "unfinished");
    assert!(!path.join("bill.json").exists());
    assert_eq!(c.json(&["history"], 0)["found"], 1);
    fs::write(path.join("tmp/blob"), vec![0u8; 1024 * 1024]).unwrap();
    fs::write(path.join("work/blob"), [0u8; 4096]).unwrap();
    assert!(
        event("Stop", "first")["systemMessage"]
            .as_str()
            .unwrap()
            .contains(id)
    );
    let original = c.json(&["bill", id], 0);
    assert_eq!(original["source"], "orca");
    assert_eq!(original["codex_turns"], true);
    assert_eq!(original["temp"]["logical_bytes"], 1024 * 1024);
    assert_eq!(original["work"]["logical_bytes"], 4096);
    assert_eq!(original["recoverable_count"], 0);
    assert!(original["remaining"].is_null());
    c.json(&["plan", id], 4);
    for name in ["UserPromptSubmit", "Stop", "Interrupt"] {
        assert_eq!(event(name, "first"), json!({}));
    }
    event("UserPromptSubmit", "second");
    let second = latest()["run_id"].as_str().unwrap().to_owned();
    assert_ne!(second, id);
    fs::write(path.join("tmp/blob"), [0u8; 31]).unwrap();
    event("Stop", "second");
    assert_eq!(latest()["temp_bytes"], 31);
    assert_eq!(c.json(&["audit", &second], 0)["storage_run_id"], id);
    event("UserPromptSubmit", "third");
    event("Interrupt", "third");
    event("Stop", "third");
    assert_eq!(latest()["outcome"], "interrupted");
    assert!(latest()["temp_bytes"].is_null());
    assert_eq!(c.json(&["bill", id], 0), original);
    assert_eq!(c.json(&["history"], 0)["found"], 3);
    for name in [
        "started.json",
        "context.json",
        "codex-first.json",
        "bill.json",
    ] {
        let data = fs::read_to_string(path.join(name)).unwrap();
        assert!(!data.contains(SENTINEL) && !data.contains("合成 workspace"));
    }
}

#[test]
fn paired_terminal_requires_valid_registration_and_matching_hook_definitions() {
    let c = Case::new();
    c.call(&["connect", "orca", "--prepare"], 0);
    let alone = c.hook("bound", "codex_launch", "raw", "raw", 0);
    assert!(alone.get("completion_trigger").is_none());
    c.hook("bound", "done", "raw", "raw", 0);
    let recent = || c.json(&["connect", "status"], 0)["orca"]["latest"].clone();
    assert_eq!(recent()["completion_trigger"], "terminal_status");
    c.call(&["connect", "setup"], 0);
    let launch = c.hook("bound", "codex_launch", "active", "active", 0);
    let dir = c.home(launch["run_id"].as_str().unwrap());
    let run = |name| c.hook_env("codex", name, "s", "one", 0, &launch["env"]);
    run("UserPromptSubmit");
    c.call(&["connect", "orca", "--disable"], 0);
    run("Stop");
    c.call(&["connect", "orca", "--prepare"], 0);
    run("Stop");
    assert_eq!(recent()["outcome"], "unfinished");
    assert!(!dir.join("bill.json").exists());
    assert_eq!(c.json(&["history"], 0)["found"], 2);
}

#[test]
fn paired_terminal_rejects_a_shared_or_unreadable_first_turn_binding() {
    let c = Case::new();
    c.call(&["connect", "setup"], 0);
    let launch = c.hook("bound", "codex_launch", "active", "active", 0);
    let dir = c.home(launch["run_id"].as_str().unwrap());
    let run = |name| c.hook_env("codex", name, SENTINEL, "one", 0, &launch["env"]);
    run("UserPromptSubmit");
    let claim = dir.join("codex-first.json");
    fs::hard_link(&claim, c.local.join("shared")).unwrap();
    assert_eq!(run("Stop"), json!({}));
    assert!(!dir.join("bill.json").exists());
    fs::rename(&claim, c.local.join("moved")).unwrap();
    fs::write(&claim, b"not JSON").unwrap();
    assert_eq!(run("Stop"), json!({}));
    assert!(!dir.join("bill.json").exists());
    assert_eq!(c.json(&["history"], 0)["found"], 1);
}

#[test]
fn codex_explicit_merge_is_idempotent_and_retains_the_original_bytes() {
    let c = Case::new();
    let d = c.project.join(".codex");
    fs::create_dir(&d).unwrap();
    let config = d.join("hooks.json");
    let third_party =
        json!({"hooks":[{"type":"command","command":SENTINEL,"timeout":7}],"matcher":"*"});
    let other = json!({"description":"existing","hooks":{"Stop":[third_party],"SessionStart":[third_party]}});
    let bytes = format!(" {}\r\n", other);
    fs::write(&config, &bytes).unwrap();
    let read = || serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    c.call(&["connect", "codex", "--install"], 3);
    assert_eq!(fs::read(&config).unwrap(), bytes.as_bytes());
    assert_eq!(
        c.json(&["connect", "status"], 0)["codex"]["configuration"],
        "other"
    );
    c.call(&["connect", "codex", "--merge"], 0);
    let updated = read();
    assert_eq!(updated["description"], other["description"]);
    assert_eq!(
        updated["hooks"]["SessionStart"],
        other["hooks"]["SessionStart"]
    );
    assert_eq!(updated["hooks"]["Stop"][0], third_party);
    assert_eq!(updated["hooks"]["Stop"].as_array().unwrap().len(), 2);
    let backup = d
        .read_dir()
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().unwrap() == "bak")
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), bytes.as_bytes());
    let applied = fs::read(&config).unwrap();
    for action in ["--install", "--merge"] {
        c.call(&["connect", "codex", action], 0);
        assert_eq!(fs::read(&config).unwrap(), applied);
    }
    assert_eq!(d.read_dir().unwrap().count(), 2);
    c.call(&["connect", "codex", "--disable"], 0);
    c.call(&["connect", "codex", "--disable"], 0);
    assert_eq!(read(), other);
    assert_eq!(d.read_dir().unwrap().count(), 3);
}

#[test]
fn connector_fails_closed_on_ambiguous_shared_and_reparse_configuration() {
    let c = Case::new();
    let d = c.project.join(".codex");
    fs::create_dir(&d).unwrap();
    let path = d.join("hooks.json");
    let current: Value = serde_json::from_slice(&c.call(&["connect", "codex"], 0).stdout).unwrap();
    let own = &current["hooks"]["Stop"][0];
    for original in [
        r#"{"hooks":{},"ho\u006fks":{}}"#.to_string(),
        r#"{"hooks":{"Stop":[{"hooks":[],"hooks":[]}]}}"#.to_string(),
        r#"{"hooks":{"Stop":4}}"#.to_string(),
        json!({"hooks":{"Stop":[own,own]}}).to_string(),
        json!({"hooks":{"Stop":[{"hooks":[{"command":"elsewhere/taskfoot.exe hook codex","type":"command"}]}]}}).to_string(),
    ] {
        fs::write(&path,&original).unwrap();
        for arg in ["--merge","--disable"] { c.call(&["connect","codex",arg],3); }
        c.json(&["connect","status"],4);
        assert_eq!(fs::read(&path).unwrap(),original.as_bytes());
    }
    fs::write(&path, b"{}").unwrap();
    fs::hard_link(&path, c.local.join("shared")).unwrap();
    c.call(&["connect", "codex", "--merge"], 3);
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    let outside = c.local.join("outside");
    fs::rename(&d, &outside).unwrap();
    fs::create_dir(&d).unwrap();
    junction::link(&c.local, &d, &outside);
    for arg in ["--merge", "--install", "--disable"] {
        c.call(&["connect", "codex", arg], 3);
    }
    assert_eq!(
        c.json(&["connect", "status"], 4)["codex"]["configuration"],
        "unsafe"
    );
    assert_eq!(outside.read_dir().unwrap().count(), 1);
    fs::remove_dir(d).unwrap(); // Remove the fixture junction itself before fixture teardown.
}

#[test]
fn codex_installer_uses_a_literal_for_powershell_paths_and_upgrades_legacy_quoting() {
    let c = Case::new();
    let tools = c.local.join("中文 (test) & team's tools");
    fs::create_dir(&tools).unwrap();
    let app = tools.join("taskfoot.exe");
    fs::copy(BIN, &app).unwrap();
    let execute = |args: &[&str]| {
        let result = Command::new(&app)
            .current_dir(&c.project)
            .env("LOCALAPPDATA", &c.local)
            .arg("connect")
            .arg("codex")
            .args(args)
            .output()
            .unwrap();
        c.assert(result, 0)
    };
    let preview: Value = serde_json::from_slice(&execute(&[]).stdout).unwrap();
    let mut old = preview.clone();
    for event in ["UserPromptSubmit", "Stop", "Interrupt"] {
        let current = &preview["hooks"][event][0]["hooks"][0]["command"];
        assert_eq!(
            current,
            &json!(format!(
                "& '{}' hook codex",
                app.display().to_string().replace('\'', "''")
            ))
        );
        old["hooks"][event][0]["hooks"][0]["command"] =
            json!(format!("\"{}\" hook codex", app.display()));
    }
    fs::create_dir(c.project.join(".codex")).unwrap();
    let file = c.project.join(".codex/hooks.json");
    fs::write(&file, old.to_string()).unwrap();
    execute(&["--merge"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
        preview
    );
}

#[test]
fn orca_preparation_is_idempotent_scoped_and_rejects_previous_registrations() {
    let c = Case::new();
    let prepare = || c.call(&["connect", "orca", "--prepare"], 0);
    let disable = || c.call(&["connect", "orca", "--disable"], 0);
    let state = |code| c.json(&["connect", "status"], code)["orca"].clone();
    let start = |key: &str, code| c.hook("bound", "start", key, key, code);
    let end = |key: &str, code| c.hook("bound", "done", key, key, code);
    assert_eq!(state(0)["configuration"], "missing");
    assert_eq!(start("unregistered", 0), json!({}));
    assert!(!c.local.join("TaskFoot").exists());
    let announcement = prepare();
    assert!(
        String::from_utf8(announcement.stdout)
            .unwrap()
            .contains("orca plugin inspect")
    );
    assert_eq!(state(0)["configuration"], "prepared");
    assert!(!c.project.join(".codex").exists());
    let home = c.local.join("TaskFoot");
    let pkg = home
        .join("plugins")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifest: Value =
        serde_json::from_slice(&fs::read(pkg.join("orca-plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(manifest["capabilities"].as_array().unwrap().len(), 3);
    assert!(manifest["contributes"].get("settings").is_none());
    assert!(
        !fs::read_to_string(pkg.join("worker.mjs"))
            .unwrap()
            .contains("合成 workspace")
    );
    let a = start("A", 0);
    prepare();
    assert_eq!(home.join("plugins").read_dir().unwrap().count(), 1);
    assert_eq!(end("A", 0)["run_id"], a["run_id"]);
    let b = start("B", 0);
    disable();
    disable();
    assert_eq!(state(0)["configuration"], "disabled");
    assert_eq!(start("off", 0), json!({}));
    assert_eq!(end("B", 0), json!({}));
    prepare();
    assert_eq!(end("B", 4), json!({}));
    assert!(
        !c.home(b["run_id"].as_str().unwrap())
            .join("bill.json")
            .exists()
    );
    let fresh = start("C", 0);
    assert_eq!(end("C", 0)["run_id"], fresh["run_id"]);
    assert_eq!(state(0)["latest"]["run_id"], fresh["run_id"]);
    let status = c.json(&["history"], 0);
    assert_eq!(status["found"], 3);
    fs::rename(&c.project, c.local.join("old")).unwrap();
    fs::create_dir(&c.project).unwrap();
    assert_eq!(state(4)["configuration"], "stale");
    assert!(state(4)["latest"].is_null());
    assert_eq!(start("replaced", 4), json!({}));
    assert_eq!(c.json(&["history"], 0)["found"], 3);
}
#[test]
fn orca_tampered_package_and_shared_registration_fail_closed() {
    let c = Case::new();
    c.call(&["connect", "orca", "--prepare"], 0);
    let file = |subdir: &str| {
        c.local
            .join("TaskFoot")
            .join(subdir)
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    let worker = file("plugins").join("worker.mjs");
    let original = fs::read(&worker).unwrap();
    fs::write(&worker, b"test changed").unwrap();
    c.call(&["connect", "orca", "--prepare"], 3);
    assert_eq!(fs::read(&worker).unwrap(), b"test changed");
    assert_eq!(
        c.json(&["connect", "status"], 4)["orca"]["configuration"],
        "unsafe"
    );
    assert_eq!(c.hook("bound", "start", "key", "key", 4), json!({}));
    fs::write(&worker, original).unwrap();
    let permission = file("connections");
    let data = fs::read(&permission).unwrap();
    fs::hard_link(&permission, c.local.join("shared.json")).unwrap();
    c.call(&["connect", "orca", "--disable"], 3);
    c.call(&["connect", "orca", "--prepare"], 3);
    assert_eq!(fs::read(permission).unwrap(), data);
    assert_eq!(c.hook("bound", "start", "key", "key", 4), json!({}));
    assert_eq!(c.json(&["history"], 0)["found"], 0);
}

#[test]
fn connect_setup_checks_both_before_arming_either_and_can_be_repeated() {
    let c = Case::new();
    c.call(&["connect", "setup", "--merge"], 2);
    c.call(&["connect", "setup", "--json"], 2);
    c.call(&["connect", "codex", "--install", "--disable"], 2);
    assert!(!c.project.join(".codex").exists() && !c.local.join("TaskFoot").exists());
    let dir = c.project.join(".codex");
    fs::create_dir(&dir).unwrap();
    let other=json!({"description":SENTINEL,"hooks":{"Stop":[{"hooks":[{"type":"command","command":"other.exe"}]}]}}).to_string();
    fs::write(dir.join("hooks.json"), &other).unwrap();
    c.call(&["connect", "setup"], 3);
    assert_eq!(fs::read_to_string(dir.join("hooks.json")).unwrap(), other);
    assert!(!c.local.join("TaskFoot").exists());
    c.call(&["connect", "codex", "--merge"], 0);
    c.call(&["connect", "setup"], 0);
    let first = c.json(&["connect", "status"], 0);
    assert_eq!(first["orca"]["configuration"], "prepared");
    assert_eq!(first["codex"]["configuration"], "ready");
    c.call(&["connect", "setup"], 0);
    assert_eq!(c.json(&["connect", "status"], 0), first);
    assert_eq!(dir.read_dir().unwrap().count(), 2);
    let fresh = Case::new();
    fresh.call(&["connect", "setup"], 0);
    assert!(fresh.project.join(".codex/hooks.json").is_file());
    assert_eq!(
        fresh.json(&["connect", "status"], 0)["orca"]["configuration"],
        "prepared"
    );
}

fn storage(c: &Case) -> PathBuf {
    let data = c.local.join("外部 private");
    fs::create_dir(&data).unwrap();
    let v = c.json(
        &[
            "guard",
            "set",
            "--storage",
            data.to_str().unwrap(),
            "--reuse-cargo",
        ],
        0,
    );
    assert_eq!(v["enabled"], true);
    assert_eq!(v["reuse_cargo"], true);
    assert!(!v.to_string().contains("外部 private"));
    let mut entries = fs::read_dir(data).unwrap();
    let p = entries.next().unwrap().unwrap().path();
    assert!(entries.next().is_none() && p.join("cargo").is_dir());
    p
}

#[test]
fn guard_preserves_space_floor_even_when_a_run_asks_for_less() {
    let c = Case::new();
    assert_eq!(c.json(&["guard"], 0)["enabled"], false);
    assert!(!c.local.join("TaskFoot/guard").exists());
    let path = c.local.join("empty");
    fs::create_dir(&path).unwrap();
    let probe = support::probe();
    let flags = ["--", probe.to_str().unwrap(), "--count"];
    let v = c.json(&["guard", "set", "--min-free-gib", "1048576"], 0);
    assert_eq!(v["allowed"], false);
    assert_eq!(c.json(&["guard", "status"], 4)["min_free_gib"], 1048576);
    for args in [
        vec!["run"],
        vec!["run", "--min-free-gib", "0"],
        vec!["run", "--storage", path.to_str().unwrap()],
    ] {
        let out = c.call(&[&args[..], &flags[..]].concat(), 4);
        assert!(String::from_utf8_lossy(&out.stderr).contains("门槛"));
    }
    assert_eq!(fs::read_dir(&c.project).unwrap().count(), 0);
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    assert!(!c.local.join("TaskFoot/runs").exists());
    assert_eq!(
        c.hook("orca", "start", "low", "low", 0)["guard_warning"],
        "low_space"
    );
    let codex = c.hook("codex", "UserPromptSubmit", "low", "start", 0);
    assert!(codex["systemMessage"].as_str().unwrap().contains("门槛"));
    assert!(!codex.to_string().contains("TASKFOOT_RUN_ID"));
    assert!(!c.local.join("TaskFoot/runs").exists());
    assert_eq!(c.json(&["guard", "off"], 0)["enabled"], false);
    c.call(&[&["run"][..], &flags[..]].concat(), 0);
    let one = c.json(&["history"], 0);
    assert_eq!(one["found"], 1);
    let launch = c
        .home(one["rows"][0]["run_id"].as_str().unwrap())
        .join("tmp/launches.txt");
    assert_eq!(fs::read_to_string(launch).unwrap().lines().count(), 1);
}

#[test]
fn guard_counts_same_project_cache_once_and_keeps_receipts_after_off() {
    let c = Case::new();
    let pool = storage(&c);
    fs::write(pool.join("cargo/shared.bin"), [8; 2048]).unwrap();
    let id = c.run("0");
    let b = c.json(&["bill", &id], 0);
    assert_eq!(
        b["closeout"],
        json!({"advice":"check_cache","cache_review_bytes":103,"protected_bytes":26})
    );
    let p = &b["prevention"];
    assert_eq!(p["cache_before_bytes"], 2048);
    assert_eq!(p["cache_after_bytes"], 2048);
    assert_eq!(p["relocated"], true);
    let tmp = pool.join(&id).join("tmp");
    assert!(
        tmp.join("test/node_modules/.vite/deps/chunk-1.js")
            .is_file()
    );
    assert!(!c.home(&id).join("tmp").exists());
    for name in ["started.json", "context.json", "report.json", "bill.json"] {
        let raw = fs::read_to_string(c.home(&id).join(name)).unwrap();
        assert!(!raw.contains("外部 private") && !raw.contains("合成 workspace"));
    }
    let id2 = c.run("7");
    let failed = c.json(&["bill", &id2], 0);
    assert_eq!(failed["exit_code"], 7);
    assert_eq!(failed["closeout"]["advice"], "keep");
    assert_eq!(failed["closeout"]["cache_review_bytes"], 0);
    let all = c.json(&["audit"], 0);
    assert_eq!(all["storage_pools"][0]["logical_bytes"], 2048 + 2 * 139);
    assert!(!all.to_string().contains("外部 private"));
    assert_eq!(c.json(&["audit", &id], 0)["records_included"], false);
    c.json(&["guard", "off"], 0);
    assert_eq!(c.json(&["bill", &id], 0), b);
    assert_eq!(c.json(&["verify", &id], 0)["comparable"], true);
    let preview = c.json(&["plan", &id], 0);
    let code = preview["items"][0]["confirmation"].as_str().unwrap();
    let held = c.json(&["quarantine", &id, "--confirm", code], 0);
    assert_eq!(held["released_bytes"], 0);
    assert_eq!(c.json(&["audit", &id], 0)["held_bytes"], 103);
    assert_eq!(c.json(&["vault"], 0)["items"][0]["run_id"], id);
    c.json(&["restore", &id, "--confirm", code], 0);
    assert_eq!(c.json(&["verify", &id], 0)["decrease_bytes"], 0);
    assert_eq!(
        fs::metadata(pool.join("cargo/shared.bin")).unwrap().len(),
        2048
    );
    assert_eq!(
        fs::metadata(pool.join(&id).join("work/outputs/result.txt"))
            .unwrap()
            .len(),
        7
    );
}

#[test]
fn guard_rejects_replaced_cache_and_parent_even_when_original_run_returns() {
    let c = Case::new();
    let pool = storage(&c);
    let id = c.run("0");
    let cache = pool.join("cargo");
    fs::rename(&cache, pool.join("old")).unwrap();
    fs::create_dir(&cache).unwrap();
    let probe = support::probe();
    let args = [
        "run",
        "--",
        probe.to_str().unwrap(),
        "--file",
        "should-not-run",
        "4",
    ];
    c.call(&args, 4);
    c.json(&["guard"], 4);
    assert_eq!(
        fs::read_dir(c.local.join("TaskFoot/runs")).unwrap().count(),
        1
    );
    let other = pool.with_file_name("previous");
    fs::rename(&pool, &other).unwrap();
    c.call(&args, 4);
    fs::create_dir(&pool).unwrap();
    fs::rename(other.join(&id), pool.join(&id)).unwrap();
    let rejected = c.json(&["verify", &id], 4);
    assert!(rejected["decrease_bytes"].is_null());
    assert_eq!(rejected["warnings"][0], "identity_changed");
    assert!(c.json(&["audit"], 4)["storage_pools"][0]["logical_bytes"].is_null());
    c.json(&["audit", &id], 4);
    c.json(&["show", &id], 0);
    c.json(&["bill", &id], 0);
}

#[test]
fn guard_hosts_share_only_the_explicit_project_cache_and_never_export_its_path() {
    let c = Case::new();
    let pool = storage(&c);
    let a = c.hook("orca", "start", "left", "left", 0);
    let b = c.hook("orca", "start", "right", "right", 0);
    for event in [&a, &b] {
        let env = &event["env"];
        let id = event["run_id"].as_str().unwrap();
        assert_eq!(env["CARGO_TARGET_DIR"], json!(pool.join("cargo")));
        assert_eq!(env["TEMP"], json!(pool.join(id).join("tmp")));
        assert_eq!(env["TASKFOOT_WORK_DIR"], json!(pool.join(id).join("work")));
    }
    assert_ne!(a["env"]["TEMP"], b["env"]["TEMP"]);
    let mut jobs = Vec::new();
    for (i, key) in ["left", "right"].iter().enumerate() {
        let id = [&a, &b][i]["run_id"].as_str().unwrap();
        fs::write(pool.join(id).join("tmp/test.bin"), vec![7u8; 3 + i * 4]).unwrap();
        c.hook("orca", "done", key, key, 0);
        let bill = c.json(&["bill", id], 0);
        assert_eq!(bill["temp"]["logical_bytes"], 3 + i * 4);
        assert_eq!(bill["closeout"]["advice"], "keep");
        assert!(!bill.to_string().contains("外部 private"));
        jobs.push(id);
    }
    let msg = c.hook("codex", "UserPromptSubmit", "mine", "turn", 0);
    let id = codex_id(&msg);
    assert!(!jobs.contains(&id.as_str()));
    let raw = msg.to_string();
    assert!(raw.contains("CARGO_TARGET_DIR") && raw.contains("TASKFOOT_WORK_DIR"));
    assert!(!raw.contains("外部 private") && !raw.contains("合成 workspace"));
    assert!(pool.join(&id).join("work").is_dir());
    c.hook("codex", "Stop", "mine", "turn", 0);
    assert_eq!(c.json(&["bill", &id], 0)["prevention"]["reuse_cargo"], true);
}

#[test]
fn guard_project_boundary_rules_corruption_and_single_run_do_not_change_settings() {
    let c = Case::new();
    let one = c.local.join("one use");
    fs::create_dir(&one).unwrap();
    let nested = c.project.join("nested");
    fs::create_dir(&nested).unwrap();
    for bad in [
        c.project.as_path(),
        nested.as_path(),
        &*c.local,
        std::path::Path::new("."),
    ] {
        c.json(&["guard", "set", "--storage", bad.to_str().unwrap()], 4);
    }
    c.json(&["guard", "set", "--reuse-cargo"], 4);
    for flags in [
        &["guard", "set", "--min-free-gib", "1.2"][..],
        &["guard", "set", "--min-free-gib", "-1"],
        &["guard", "set", "--min-free-gib", "1048577"],
        &["guard", "set", "--reuse-cargo", "--reuse-cargo"],
        &[
            "run",
            "--cargo-target",
            "--reuse-cargo",
            "--",
            BIN,
            "--version",
        ],
    ] {
        c.call(flags, 2);
    }
    let key = one.to_str().unwrap();
    c.call(
        &[
            "run",
            "--storage",
            key,
            "--reuse-cargo",
            "--",
            BIN,
            "--version",
        ],
        0,
    );
    assert!(!c.project.join("target").exists());
    assert_eq!(c.json(&["guard"], 0)["enabled"], false);
    c.json(&["guard", "set", "--storage", key, "--reuse-cargo"], 0);
    let sub = |args: &[&str]| {
        let out = c.assert(
            c.cmd()
                .current_dir(&nested)
                .args(args)
                .arg("--json")
                .output()
                .unwrap(),
            0,
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(sub(&["guard"])["enabled"], false);
    sub(&["guard", "set", "--storage", key, "--reuse-cargo"]);
    let dirs = fs::read_dir(&one)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(dirs.len(), 2);
    assert_ne!(
        directory_id(&dirs[0].join("cargo")).unwrap(),
        directory_id(&dirs[1].join("cargo")).unwrap()
    );
    let area = c.local.join("TaskFoot/guard");
    c.json(&["guard", "set", "--storage", area.to_str().unwrap()], 4);
    for entry in fs::read_dir(&area).unwrap().flatten() {
        if entry.file_name().to_str().unwrap().starts_with("project-") {
            fs::write(entry.path(), b"not json").unwrap();
        }
    }
    c.json(&["guard"], 4);
    c.call(&["run", "--", BIN, "--version"], 4);
    assert_eq!(c.json(&["history"], 0)["found"], 1);
}
