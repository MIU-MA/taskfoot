//! Black-box observations on new, isolated NTFS fixtures. The test never
//! sends anything to the user's recycle bin or touches an installed profile.
#![cfg(windows)]
#[path = "support/junction.rs"]
mod junction;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use taskfoot::{contracts::DirectoryId, disk};
use uuid::Uuid;

const MIB: u64 = 1024 * 1024;
struct Fixture {
    base: PathBuf,
    id: DirectoryId,
    local: PathBuf,
    temp: PathBuf,
    input: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        disk::directory_id(&target).unwrap();
        let base = target.join(format!("space-private-{}", Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let id = disk::directory_id(&base).unwrap();
        let (local, temp, input) = (
            base.join("local"),
            base.join("temp"),
            base.join("自选 root"),
        );
        for dir in [&local, &temp, &input] {
            fs::create_dir(dir).unwrap()
        }
        Self {
            base,
            id,
            local,
            temp,
            input,
        }
    }
    fn cmd(&self) -> Command {
        let mut run = Command::new(env!("CARGO_BIN_EXE_taskfoot"));
        run.args(["space", "--json"])
            .env("LOCALAPPDATA", &self.local)
            .env("TEMP", &self.temp)
            .env("TMP", &self.temp)
            .current_dir(&self.base);
        run
    }
    fn call(&self, root: Option<&Path>, args: &[&str], code: i32) -> Value {
        let mut c = self.cmd();
        if let Some(r) = root {
            c.arg("--root").arg(r);
        }
        let out = c.args(args).output().unwrap();
        let raw = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{raw} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        for bad in ["space-private-", ":\\", "file_id", "serial", "自选 root"] {
            assert!(!raw.contains(bad), "{raw}");
        }
        serde_json::from_str(&raw).unwrap()
    }
    fn folder(&self) -> Value {
        self.call(Some(&self.input), &[], 0)
    }
    fn journal(&self) -> PathBuf {
        self.local.join("TaskFoot/space/observations.json")
    }
    fn write(&self, dir: &Path, name: &str, mb: u64) -> PathBuf {
        assert!(dir.starts_with(&self.base));
        let file = dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::File::create_new(&file)
            .unwrap()
            .set_len(mb * MIB)
            .unwrap();
        file
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if disk::directory_id(&self.base).ok() == Some(self.id) {
            fs::remove_dir_all(&self.base).unwrap();
        }
    }
}
fn named<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["locations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()
}
#[test]
fn volume_only_first_read_and_read_only_do_not_invent_history() {
    let f = Fixture::new();
    let first = f.call(None, &["--read-only"], 0);
    assert!(!f.local.join("TaskFoot").exists());
    assert_eq!(first["saved"], false);
    for d in first["drives"].as_array().unwrap() {
        assert!(d["free_change_bytes"].is_null() && d["recycle_change_bytes"].is_null());
        assert!(d["free_bytes"].is_u64() && d["total_bytes"].is_u64());
    }
    let point = f.call(None, &[], 0);
    let original = fs::read(f.journal()).unwrap();
    let second = f.call(None, &["--read-only"], 0);
    assert_eq!(second["previous_at_ms"], point["observed_at_ms"]);
    assert_eq!(second["saved"], false);
    assert_eq!(fs::read(f.journal()).unwrap(), original);
    assert!(second["locations"].as_array().unwrap().is_empty());
    for d in second["drives"].as_array().unwrap() {
        assert_eq!(
            d["free_change_bytes"].as_i64().unwrap(),
            d["free_bytes"].as_i64().unwrap() - d["previous_free_bytes"].as_i64().unwrap()
        );
    }
}
#[test]
fn growth_shrink_and_move_out_are_independent_of_drive_free_space() {
    let f = Fixture::new();
    f.write(&f.input, "base.bin", 3);
    let first = f.folder();
    assert_eq!(first["locations"][0]["allocated_bytes"], 3 * MIB);
    assert!(first["locations"][0]["change_bytes"].is_null());
    let file = f.write(&f.input, "demo extra.bin", 7);
    let later = f.call(Some(&f.input), &["--read-only"], 0);
    assert_eq!(later["locations"][0]["change_bytes"], 7 * MIB);
    assert_eq!(later["locations"][0]["state"], "grown");
    let spelled = f.input.join("");
    let again = f.call(Some(&spelled), &["--read-only"], 0);
    assert_eq!(again["previous_at_ms"], first["observed_at_ms"]);
    let save = f.folder();
    assert_eq!(save["previous_at_ms"], first["observed_at_ms"]);
    assert!(save["summary"].as_str().unwrap().contains("增加"));
    fs::rename(file, f.base.join("elsewhere.bin")).unwrap();
    let moved = f.folder();
    assert_eq!(moved["locations"][0]["change_bytes"], -7_340_032);
    let item = named(&moved, "demo extra.bin");
    assert_eq!(item["state"], "not_seen");
    assert!(item["change_bytes"].is_null() && item["allocated_bytes"].is_null());
    assert!(moved.get("freed_bytes").is_none());
    f.write(&f.input, "demo extra.bin", 7);
    let again = f.folder();
    assert_eq!(named(&again, "demo extra.bin")["state"], "reappeared");
    assert!(named(&again, "demo extra.bin")["change_bytes"].is_null());
}
#[test]
fn fresh_application_pip_cache_and_temp_are_separate_and_not_task_attributed() {
    let f = Fixture::new();
    f.write(&f.local, "pip/Cache/cache.bin", 2);
    f.write(&f.temp, "review-test/dist.bin", 3);
    let first = f.call(None, &["--discover"], 0);
    assert_eq!(named(&first, "pip 缓存")["allocated_bytes"], 2 * MIB);
    assert_eq!(named(&first, "review-test")["allocated_bytes"], 3 * MIB);
    f.write(&f.local, "new runtime/runtime/Lib/engine.bin", 5);
    f.write(&f.local, "pip/Cache/extra.bin", 1);
    let next = f.call(None, &["--discover"], 0);
    let app = named(&next, "new runtime");
    assert_eq!(app["allocated_bytes"], 5 * MIB);
    assert_eq!(app["state"], "first_seen");
    assert!(app["change_bytes"].is_null());
    assert_eq!(named(&next, "pip 缓存")["change_bytes"], MIB);
    assert_eq!(named(&next, "review-test")["change_bytes"], 0);
    f.write(&f.local, "new runtime/runtime/Lib/extra.bin", 4);
    let third = f.call(None, &["--discover"], 0);
    assert_eq!(third["locations"][0]["change_bytes"], 4 * MIB);
    assert_eq!(third["locations"][0]["name"], "new runtime");
    assert!(third["summary"].as_str().unwrap().contains("new runtime"));
    assert!(third.get("run_id").is_none());
}
#[test]
fn small_temporary_folders_cannot_bury_large_runtimes_on_first_open() {
    let f = Fixture::new();
    f.write(&f.local, "Docker/wsl/mock.vhdx", 6);
    for name in ["build", "archive", "logs"] {
        f.write(&f.temp, &format!("{name}/small.bin"), 1);
    }
    let report = f.call(None, &["--discover"], 0);
    let largest = &report["locations"][0];
    assert_eq!(largest["kind"], "docker");
    assert_eq!(largest["protected_bytes"], 6 * MIB);
    assert!(largest["running"].is_null());
    assert!(largest["advice"].as_str().unwrap().contains("保留"));
}
#[test]
fn top_list_is_not_a_directory_listing() {
    let f = Fixture::new();
    let path = f.write(&f.input, "kept/demo.bin", 1);
    f.folder();
    fs::rename(path, f.base.join("away.bin")).unwrap();
    for i in 0..140 {
        f.write(&f.input, &format!("{i}.bin"), 0);
    }
    let now = f.folder();
    assert_eq!(now["locations"][0]["change_bytes"], -1_048_576);
    assert!(
        now["locations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["state"] != "not_seen")
    );
    assert!(f.input.join("kept").is_dir());
}
#[test]
fn fixed_cache_missing_then_rebuilt_is_not_reported_as_growth() {
    let f = Fixture::new();
    f.write(&f.local, "pip/Cache/old.bin", 1);
    f.call(None, &["--discover"], 0);
    fs::rename(f.local.join("pip/Cache"), f.base.join("away")).unwrap();
    let moved = f.call(None, &["--discover"], 0);
    assert_eq!(named(&moved, "pip 缓存")["state"], "not_seen");
    f.write(&f.local, "pip/Cache/new.bin", 2);
    let recheck = f.call(None, &["--discover"], 0);
    let rebuilt = named(&recheck, "pip 缓存");
    assert_eq!(rebuilt["state"], "reappeared");
    assert!(rebuilt["change_bytes"].is_null());
    assert!(recheck["summary"].as_str().unwrap().contains("再次出现"));
}
#[test]
fn custom_history_is_bounded_and_does_not_displace_other_scopes() {
    let f = Fixture::new();
    f.call(None, &[], 0);
    f.call(None, &["--discover"], 0);
    for i in 0..10 {
        let extra = f.base.join(format!("selected-{i}"));
        fs::create_dir(&extra).unwrap();
        f.call(Some(&extra), &[], 0);
    }
    let raw = fs::read_to_string(f.journal()).unwrap();
    assert!(!raw.contains("selected-") && !raw.contains("space-private-"));
    let data: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(data["points"].as_array().unwrap().len(), 10);
    assert!(f.call(None, &["--read-only"], 0)["previous_at_ms"].is_number());
    assert!(f.call(None, &["--discover", "--read-only"], 0)["previous_at_ms"].is_number());
    assert!(
        f.call(Some(&f.base.join("selected-0")), &["--read-only"], 0)["previous_at_ms"].is_null()
    );
    assert!(
        f.call(Some(&f.base.join("selected-9")), &["--read-only"], 0)["previous_at_ms"].is_number()
    );
}
#[test]
fn changed_identity_and_missing_root_are_never_numeric() {
    let f = Fixture::new();
    f.write(&f.input, "cache/old.bin", 3);
    f.folder();
    fs::rename(&f.input, f.base.join("former")).unwrap();
    let state = fs::read(f.journal()).unwrap();
    f.call(Some(&f.input), &[], 4);
    assert_eq!(state, fs::read(f.journal()).unwrap());
    f.write(&f.input, "cache/new.bin", 1);
    let changed = f.call(Some(&f.input), &[], 4);
    assert_eq!(changed["locations"][0]["state"], "replaced");
    assert!(
        changed["locations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["change_bytes"].is_null())
    );
}
#[test]
fn shared_and_protected_content_is_not_counted_twice_or_authorized() {
    let f = Fixture::new();
    let path = f.write(&f.input, "a.bin", 8);
    fs::hard_link(path, f.input.join("b.bin")).unwrap();
    f.write(&f.input, "sessiondata.vhdx", 1);
    let report = f.folder();
    let row = &report["locations"][0];
    assert_eq!(row["allocated_bytes"], 9 * MIB);
    assert_eq!(row["shared"], true);
    assert_eq!(row["protected_bytes"], 9 * MIB);
    assert!(row["advice"].as_str().unwrap().contains("保留"));
    let again = f.folder();
    assert_eq!(again["locations"][0]["change_bytes"], 0);
    let shared = again["locations"]
        .as_array()
        .unwrap()
        .iter()
        .skip(1)
        .find(|r| r["shared"] == true)
        .unwrap();
    assert_eq!(shared["state"], "shared");
    assert!(shared["change_bytes"].is_null());
}
#[test]
fn reparse_and_one_incomplete_sample_do_not_contaminate_other_locations() {
    let f = Fixture::new();
    f.write(&f.local, "pip/Cache/good.bin", 2);
    f.write(&f.temp, "sample/base.bin", 1);
    f.call(None, &["--discover"], 0);
    let link = f.temp.join("sample/link");
    let outside = f.base.join("outside");
    fs::create_dir(&link).unwrap();
    fs::create_dir(&outside).unwrap();
    junction::link(&f.base, &link, &outside);
    f.write(&outside, "untouched.bin", 8);
    f.write(&f.local, "pip/Cache/new.bin", 3);
    let next = f.call(None, &["--discover"], 4);
    assert_eq!(named(&next, "pip 缓存")["change_bytes"], 3 * MIB);
    assert!(named(&next, "sample")["change_bytes"].is_null());
    assert_eq!(named(&next, "sample")["allocated_bytes"], MIB);
    assert_eq!(named(&next, "sample")["state"], "partial");
    f.call(Some(&link), &[], 4);
    assert_eq!(
        fs::metadata(outside.join("untouched.bin")).unwrap().len(),
        8 * MIB
    );
    fs::remove_dir(&link).unwrap();
}
#[test]
fn invalid_scope_and_invalid_history_are_not_overwritten() {
    let f = Fixture::new();
    for args in [
        &["--root"][..],
        &["--discover", "--root", "x"],
        &["--discover", "--discover"],
        &["--read-only", "--read-only"],
        &["--json"],
    ] {
        f.call(None, args, 2);
    }
    f.call(Some(&f.local), &[], 4);
    f.folder();
    let path = f.journal();
    fs::write(&path, b"{broken").unwrap();
    let out = f.call(Some(&f.input), &[], 4);
    assert_eq!(out["saved"], false);
    assert!(out["previous_at_ms"].is_null());
    assert_eq!(fs::read(&path).unwrap(), b"{broken");
}
