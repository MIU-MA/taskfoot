//! Explicitly saved manual baselines never touch a real user state directory.
#[path = "support/junction.rs"]
mod junction;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use taskfoot::{contracts::DirectoryId, disk};
use uuid::Uuid;

struct Case {
    home: PathBuf,
    input: PathBuf,
    id: DirectoryId,
}
impl Case {
    fn new() -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        disk::directory_id(&target).unwrap();
        let home = target.join(format!("baseline-{}", Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let id = disk::directory_id(&home).unwrap();
        let input = home.join("试验 synthetic-secret");
        fs::create_dir(&input).unwrap();
        Self { home, input, id }
    }
    fn file(&self, name: &str, n: u64) -> PathBuf {
        let path = self.input.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(&path).unwrap().set_len(n).unwrap();
        path
    }
    fn call(&self, action: &str, root: &Path, args: &[&str], code: i32) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_taskfoot"))
            .args([action, "--root"])
            .arg(root)
            .args(args)
            .arg("--json")
            .env("LOCALAPPDATA", &self.home)
            .output()
            .unwrap();
        let raw = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{raw} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        for bad in [
            "synthetic-secret",
            "file_id",
            ":\\",
            "metadata_stamp",
            "../",
        ] {
            assert!(!raw.contains(bad) && !String::from_utf8_lossy(&out.stderr).contains(bad));
        }
        serde_json::from_str(&raw).unwrap()
    }
    fn save(&self, top: &str, code: i32) -> String {
        let v = self.call("baseline", &self.input, &["--top", top], code);
        assert_eq!(v["complete"], code == 0);
        let id = v["baseline_id"].as_str().unwrap();
        Uuid::parse_str(id).unwrap();
        assert!(!self.home.join("TaskFoot/runs").exists());
        id.to_owned()
    }
    fn saved(&self, id: &str) -> PathBuf {
        self.home
            .join("TaskFoot/baselines")
            .join(id)
            .join("baseline.json")
    }
    fn compare(&self, id: &str, code: i32) -> Value {
        self.call("changes", &self.input, &["--since", id], code)
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        if disk::directory_id(&self.home).ok() == Some(self.id) {
            fs::remove_dir_all(&self.home).unwrap();
        }
    }
}
#[test]
fn lookup_uses_directory_identity_and_refuses_a_silent_fallback() {
    let c = Case::new();
    let list = |code: i32| c.call("baselines", &c.input, &["--top", "1"], code);
    assert_eq!(list(0)["found"], 0);
    assert_eq!(c.compare("latest", 3)["error"], "baseline_missing");
    assert!(!c.home.join("TaskFoot").exists());
    c.file("first", 55);
    let first = c.save("1", 0);
    let other = c.home.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("unrelated"), [1; 12]).unwrap();
    c.call("baseline", &other, &[], 0);
    assert_eq!(list(0)["found"], 1);
    c.file("second", 97);
    let current = c.call("baseline", &c.input, &["--by-allocated", "--top", "2"], 0);
    let id = current["baseline_id"].as_str().unwrap();
    let newest = list(0);
    assert_eq!(newest["found"], 2);
    assert_eq!(newest["items"].as_array().unwrap().len(), 1);
    assert_eq!(newest["items"][0]["baseline_id"], id);
    assert_eq!(newest["items"][0]["space_order"], "allocated_bytes");
    assert!(!newest.to_string().contains("second"));
    let latest = c.compare("latest", 0);
    assert_eq!(latest["baseline_id"], id);
    assert_eq!(latest["decrease_bytes"], 0);
    assert_eq!(latest["allocated_decrease_bytes"], 0);
    assert_eq!(latest["items"][0]["allocated_decrease_bytes"], 0);
    assert_eq!(c.compare(&first, 0)["decrease_bytes"], -97);
    fs::write(c.saved(id), b"invalid synthetic-secret").unwrap();
    assert_eq!(list(4)["invalid"], 1);
    assert_eq!(c.compare("latest", 4)["error"], "baseline_list_incomplete");
    assert_eq!(c.compare(&first, 0)["decrease_bytes"], -97);
    fs::rename(&c.input, c.home.join("old")).unwrap();
    fs::create_dir(&c.input).unwrap();
    assert_eq!(list(4)["found"], 0);
    assert_eq!(c.compare(&first, 4)["comparable"], false);
}
#[test]
fn old_baselines_keep_logical_results_without_making_up_allocation() {
    let c = Case::new();
    c.file("small", 17);
    let id = c.save("1", 0);
    let path = c.saved(&id);
    let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for name in ["by_allocated", "allocated_bytes"] {
        raw.as_object_mut().unwrap().remove(name);
    }
    raw["rows"][0]
        .as_object_mut()
        .unwrap()
        .remove("allocated_bytes");
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    let compared = c.compare("latest", 0);
    assert!(compared["before_allocated_bytes"].is_null());
    assert!(compared["allocated_decrease_bytes"].is_null());
    assert!(compared["items"][0]["allocated_decrease_bytes"].is_null());
    assert_eq!(compared["decrease_bytes"], 0);
    assert_eq!(compared["space_order"], "logical_bytes");
}

#[test]
fn allocation_baseline_uses_the_same_order_when_a_large_sparse_entry_exists() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
    let c = Case::new();
    let p = c.file("sparse.bin", 0);
    let file = fs::File::options().write(true).open(p).unwrap();
    let mut used = 0;
    // SAFETY: sole owner of this disposable fixture file and return buffer.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut used,
                std::ptr::null_mut(),
            )
        },
        0
    );
    file.set_len(128 << 20).unwrap();
    drop(file);
    let normal = c.file("ordinary.bin", 1 << 20);
    let v = c.call("baseline", &c.input, &["--by-allocated", "--top", "1"], 0);
    assert_eq!(v["items"][0]["path"], "ordinary.bin");
    let before = c.compare("latest", 0);
    assert_eq!(before["space_order"], "allocated_bytes");
    assert_eq!(before["entered_top"], json!([]));
    fs::rename(normal, c.home.join("moved")).unwrap();
    let after = c.compare("latest", 0);
    assert_eq!(after["decrease_bytes"], 1 << 20);
    assert_eq!(after["allocated_decrease_bytes"], 1 << 20);
    assert!(after["items"][0]["allocated_decrease_bytes"].is_null());
    assert_eq!(after["entered_top"][0]["path"], "sparse.bin");
}

#[test]
fn follows_original_rows_even_after_they_drop_out_of_top_or_become_empty() {
    let c = Case::new();
    let f = c.file("旧 目录/child/synthetic-secret.log", 100);
    c.file("small.tmp", 9);
    let id = c.save("1", 0);
    let raw = fs::read_to_string(c.saved(&id)).unwrap();
    assert!(!raw.contains("synthetic-secret") && !raw.contains(":\\"));
    let same = c.compare(&id, 0);
    assert_eq!(same["items"][0]["state"], "same_metadata");
    assert_eq!(same["decrease_bytes"], 0);
    fs::rename(f, c.home.join("outside.log")).unwrap();
    let small = c.compare(&id, 0);
    assert_eq!(small["items"][0]["path"], "旧 目录");
    assert_eq!(small["items"][0]["after_bytes"], 0);
    assert_eq!(small["items"][0]["decrease_bytes"], 100);
    assert_eq!(small["entered_top"][0]["path"], "small.tmp");
    assert_eq!(small["decrease_bytes"], 100);
    c.file("旧 目录/big", 108);
    let grown = c.compare(&id, 0);
    assert_eq!(grown["decrease_bytes"], -8);
    assert_eq!(grown["items"][0]["decrease_bytes"], -8);
    assert_eq!(fs::read_to_string(c.saved(&id)).unwrap(), raw);
}
#[test]
fn rename_name_reuse_replacement_and_missing_are_distinct() {
    let c = Case::new();
    c.file("a/x", 100);
    c.file("b/x", 80);
    c.file("c.txt", 2);
    let id = c.save("3", 0);
    fs::rename(c.input.join("a"), c.input.join("renamed")).unwrap();
    fs::rename(c.input.join("b"), c.home.join("elsewhere")).unwrap();
    fs::rename(c.input.join("c.txt"), c.home.join("elsewhere.txt")).unwrap();
    c.file("a/y", 6);
    c.file("b/y", 80);
    let d = c.compare(&id, 0);
    let rows = d["items"].as_array().unwrap();
    assert_eq!(rows[0]["state"], "renamed");
    assert_eq!(rows[0]["current_path"], "renamed");
    assert_eq!(rows[0]["original_name_reused"], true);
    assert_eq!(rows[1]["state"], "replaced");
    assert_eq!(rows[2]["state"], "not_seen");
    assert!(rows.iter().all(|r| r["decrease_bytes"].is_null()));
    assert_eq!(d["decrease_bytes"], -4);
    assert_eq!(d["entered_top"].as_array().unwrap().len(), 2);
}
#[test]
fn wrong_missing_and_replaced_roots_never_count_as_freed() {
    let c = Case::new();
    c.file("original", 1234);
    let id = c.save("5", 0);
    fs::rename(&c.input, c.home.join("renamed")).unwrap();
    for i in 0..2 {
        if i == 1 {
            fs::create_dir(&c.input).unwrap();
        }
        let d = c.compare(&id, 4);
        assert_eq!(d["comparable"], false);
        assert_eq!(d["before_bytes"], 1234);
        assert!(d["after_bytes"].is_null() && d["decrease_bytes"].is_null());
        assert_eq!(d["warnings"], json!(["identity_changed"]));
    }
    let from_new_path = c.call("changes", &c.home.join("renamed"), &["--since", &id], 0);
    assert_eq!(from_new_path["decrease_bytes"], 0);
}
#[test]
fn partial_scan_never_reports_a_delta_and_shared_files_are_not_attributed() {
    let c = Case::new();
    let f = c.file("dir/f", 9);
    c.file("other", 1);
    fs::hard_link(&f, c.input.join("dir/copy")).unwrap();
    let complete = c.save("2", 0);
    assert_eq!(c.compare(&complete, 0)["items"][0]["state"], "shared");
    let link = c.input.join("link");
    fs::create_dir(&link).unwrap();
    let outside = c.home.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("synthetic-secret"), [0; 100]).unwrap();
    junction::link(&c.home, &link, &outside);
    let v = c.compare(&complete, 4);
    assert_eq!(v["after_bytes"], 10);
    assert!(v["decrease_bytes"].is_null());
    assert!(v["items"][1]["decrease_bytes"].is_null());
    assert_eq!(v["items"][1]["same_observed_metadata"], true);
    let partial = c.save("2", 4);
    fs::remove_dir(&link).unwrap();
    let v = c.compare(&partial, 4);
    assert_eq!(v["after_complete"], true);
    assert_eq!(v["before_complete"], false);
    assert!(v["decrease_bytes"].is_null());
}
#[test]
fn catches_same_size_replacement_even_with_original_time() {
    let c = Case::new();
    let p = c.file("first/data", 123);
    let time = p.metadata().unwrap().modified().unwrap();
    let id = c.save("1", 0);
    fs::rename(&p, c.home.join("old")).unwrap();
    let file = fs::File::create_new(&p).unwrap();
    file.set_len(123).unwrap();
    file.set_modified(time).unwrap();
    drop(file);
    let v = c.compare(&id, 0);
    assert_eq!(v["items"][0]["state"], "changed");
    assert_eq!(v["items"][0]["same_observed_metadata"], false);
    assert_eq!(v["decrease_bytes"], 0);
}

fn current<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == name)
        .unwrap()
}

#[test]
fn current_top_compares_only_matching_locations_and_never_authorizes_removal() {
    let c = Case::new();
    c.file("steady/data", 60_000);
    c.file("growing/data", 40_000);
    c.file("before-name/data", 30_000);
    c.file("reused/data", 20_000);
    c.file("present-but-small/data", 10);
    let args = ["--space", "--since", "latest"];
    assert_eq!(
        c.call("review", &c.input, &args, 3)["error"],
        "baseline_missing"
    );
    let id = c.save("4", 0);
    let saved = fs::read(c.saved(&id)).unwrap();
    c.file("growing/more", 131_072);
    fs::rename(c.input.join("before-name"), c.input.join("renamed")).unwrap();
    fs::rename(c.input.join("reused"), c.home.join("elsewhere")).unwrap();
    c.file("reused/data", 20_000);
    let output = c.home.join("inspect.html");
    let v = c.call(
        "review",
        &c.input,
        &[
            "--since",
            "latest",
            "--space",
            "--by-allocated",
            "--out",
            output.to_str().unwrap(),
        ],
        0,
    );
    assert_eq!(v["baseline"]["baseline_id"], id);
    assert_eq!(v["baseline"]["space_order"], "logical_bytes");
    assert_eq!(v["stats"]["space_order"], "allocated_bytes");
    assert!(v["deletion"]["safe_bytes"].is_null());
    assert_eq!(v["deletion"]["permanent_delete_supported"], false);
    assert_eq!(v["baseline"]["complete"], true);
    assert!(!v.to_string().contains("before-name"));
    let same = current(&v, "steady");
    assert_eq!(same["status"], "not_proven");
    assert_eq!(same["history"]["state"], "same_metadata");
    assert_eq!(same["history"]["decrease_bytes"], 0);
    let growth = current(&v, "growing");
    assert_eq!(growth["history"]["decrease_bytes"], -131_072);
    assert_eq!(growth["history"]["state"], "changed");
    assert!(
        growth["history"]["allocated_decrease_bytes"]
            .as_i64()
            .unwrap()
            < 0
    );
    assert!(
        growth["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("changed_since_baseline"))
    );
    for (path, state) in [
        ("reused", "replaced"),
        ("renamed", "renamed"),
        ("present-but-small", "not_in_baseline"),
    ] {
        let row = current(&v, path);
        assert_eq!(row["history"]["state"], state);
        assert!(row["history"]["decrease_bytes"].is_null());
        assert!(row["history"]["allocated_decrease_bytes"].is_null());
    }
    let html = fs::read_to_string(output).unwrap();
    assert!(
        html.contains("基线对照") && html.contains("可能早已存在") && html.contains("文件增加")
    );
    for bad in [
        "before-name",
        "file_id",
        "metadata_stamp",
        "synthetic-secret",
        &id,
    ] {
        assert!(!html.contains(bad));
    }
    let v = c.call(
        "review",
        &c.input,
        &["--since", &id, "--space", "--top", "1"],
        4,
    );
    assert_eq!(v["checks"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        current(&v, "growing")["history"]["decrease_bytes"],
        -131_072
    );
    let none = c.call("review", &c.input, &["--space"], 0);
    assert!(current(&none, "growing").get("history").is_none());
    assert_eq!(fs::read(c.saved(&id)).unwrap(), saved);
}

#[test]
fn review_refuses_wrong_roots_and_corrupt_baselines_before_export() {
    let c = Case::new();
    c.file("dir/file", 9);
    let id = c.save("2", 0);
    let output = c.home.join("unexpected.html");
    let args = ["--space", "--since", &id, "--out", output.to_str().unwrap()];
    fs::rename(&c.input, c.home.join("original")).unwrap();
    fs::create_dir(&c.input).unwrap();
    c.file("dir/file", 9);
    assert_eq!(
        c.call("review", &c.input, &args, 4)["error"],
        "identity_changed"
    );
    fs::write(c.saved(&id), "broken").unwrap();
    assert_eq!(
        c.call("review", &c.input, &args, 3)["error"],
        "invalid_baseline"
    );
    assert_eq!(
        c.call("review", &c.input, &["--space", "--since", "latest"], 4)["error"],
        "baseline_list_incomplete"
    );
    assert!(!output.exists());
}

#[test]
fn partial_baselines_and_shared_files_give_no_numeric_delta_in_review() {
    let c = Case::new();
    let f = c.file("dir/file", 9);
    fs::hard_link(f, c.input.join("dir/copy")).unwrap();
    c.file("other/new", 17);
    let full = c.save("2", 0);
    let link = c.input.join("link");
    let outside = c.home.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(&link).unwrap();
    junction::link(&c.home, &link, &outside);
    let incomplete = c.save("2", 4);
    let args = ["--space", "--since", &full];
    let r = c.call("review", &c.input, &args, 4);
    assert!(current(&r, "other")["history"]["decrease_bytes"].is_null());
    fs::remove_dir(&link).unwrap();
    c.file("other/extra", 42);
    let r = c.call("review", &c.input, &["--space", "--since", &incomplete], 4);
    assert_eq!(r["baseline"]["complete"], false);
    assert_eq!(r["complete"], false);
    assert!(
        r["deletion"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("incomplete_baseline"))
    );
    assert_eq!(current(&r, "other")["history"]["state"], "changed");
    assert!(current(&r, "other")["history"]["decrease_bytes"].is_null());
    assert!(current(&r, "other")["history"]["allocated_decrease_bytes"].is_null());
    let r = c.call("review", &c.input, &args, 0);
    assert_eq!(current(&r, "dir")["history"]["state"], "shared");
    assert!(current(&r, "dir")["history"]["decrease_bytes"].is_null());
    assert_eq!(current(&r, "other")["history"]["decrease_bytes"], -42);
}

#[test]
fn explicit_baselines_reject_state_overlap_and_corrupt_or_aliased_history() {
    let c = Case::new();
    assert_eq!(c.call("baseline", &c.home, &[], 2)["error"], "invalid_root");
    assert!(!c.home.join("TaskFoot").exists());
    c.file("a", 1);
    let id = c.save("1", 0);
    assert_eq!(
        c.call("baseline", &c.home.join("TaskFoot/baselines"), &[], 2)["error"],
        "invalid_root"
    );
    let p = c.saved(&id);
    let mut s: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    s["rows"][0]["name"] = json!("../synthetic-secret");
    fs::write(&p, serde_json::to_vec(&s).unwrap()).unwrap();
    assert_eq!(c.compare(&id, 3)["error"], "invalid_baseline");
    let id = c.save("1", 0);
    fs::hard_link(c.saved(&id), c.home.join("shadow")).unwrap();
    assert_eq!(c.compare(&id, 3)["error"], "invalid_baseline");
    let id = c.save("1", 0);
    fs::File::create(c.saved(&id))
        .unwrap()
        .set_len(524289)
        .unwrap();
    assert_eq!(c.compare(&id, 3)["error"], "invalid_baseline");
}
