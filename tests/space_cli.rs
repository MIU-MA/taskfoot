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
        self.local.join("TaskFoot/space/observations-v2.json")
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
fn cache<'a>(report: &'a Value, tool: &str) -> &'a Value {
    report["caches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["tool"] == tool)
        .unwrap_or_else(|| panic!("missing {tool}: {report}"))
}

#[test]
fn nested_cache_growth_survives_a_flat_app_total_and_read_only_retests() {
    let f = Fixture::new();
    let app = f.local.join("Studio");
    let nested = "motion/内部 project/node_modules/.cache/webpack";
    let webpack = app.join(nested);
    f.write(&webpack, "0.pack", 4);
    f.write(&app, "motion/内部 project/node_modules/.vite/deps/a.bin", 2);
    let old = f.write(&app, "runtime/out.bin", 8);
    let first = f.call(None, &["--discover"], 0);
    assert_eq!(first["coverage"]["cache_dirs"], 2);
    assert_eq!(cache(&first, "Webpack")["state"], "first_seen");
    assert!(cache(&first, "Webpack")["change_bytes"].is_null());
    let saved = fs::read(f.journal()).unwrap();
    let raw = std::str::from_utf8(&saved).unwrap();
    assert!(!raw.contains("内部 project") && !raw.contains("webpack"));
    fs::rename(old, f.base.join("other.bin")).unwrap();
    f.write(&webpack, "1.pack", 8);
    for _ in 0..2 {
        let report = f.call(None, &["--discover", "--read-only"], 0);
        assert_eq!(named(&report, "Studio")["change_bytes"], 0);
        assert_eq!(report["saved"], false);
        assert_eq!(fs::read(f.journal()).unwrap(), saved);
        assert!(report["summary"].as_str().unwrap().contains("Webpack"));
        let row = &report["caches"][0];
        assert_eq!(row["location"], "Studio");
        assert_eq!(row["tool"], "Webpack");
        assert_eq!(row["path"], nested);
        assert_eq!(row["state"], "grown");
        assert_eq!(row["previous_allocated_bytes"], 4 * MIB);
        assert_eq!(row["allocated_bytes"], 12 * MIB);
        assert_eq!(row["root_change_bytes"], 0);
        assert_eq!(row["change_bytes"], 8 * MIB);
        assert!(row.get("key").is_none());
        assert_eq!(cache(&report, "Vite")["change_bytes"], 0);
    }
    assert_eq!(
        cache(&f.call(None, &["--discover"], 0), "Webpack")["change_bytes"],
        8 * MIB
    );
    assert_eq!(
        cache(&f.call(None, &["--discover"], 0), "Webpack")["state"],
        "unchanged"
    );
}

#[test]
fn nested_tool_cache_wins_over_generic_container_and_keeps_a_retest_slot() {
    let f = Fixture::new();
    let relative = "Cache/projects/demo/node_modules/.cache/webpack";
    let owner = f.local.join("Studio");
    f.write(&owner, "Cache/other.bin", 6);
    f.write(&owner.join(relative), "0.pack", 2);
    let first = f.call(None, &["--discover"], 0);
    assert_eq!(first["coverage"]["cache_dirs"], 1);
    let row = cache(&first, "Webpack");
    assert_eq!(row["path"], relative);
    assert_eq!(row["allocated_bytes"], 2 * MIB);
    assert!(row["drive"].is_string());
    f.write(&owner.join(relative), "1.pack", 5);
    for app in 0..6 {
        f.write(&f.local, &format!("other-{app}/runtime.bin"), 1);
    }
    let next = f.call(None, &["--discover"], 0);
    assert_eq!(next["coverage"]["inspected"], 4);
    assert_eq!(cache(&next, "Webpack")["change_bytes"], 5 * MIB);
    assert_eq!(named(&next, "Studio")["allocated_bytes"], 13 * MIB);
}

#[test]
fn cache_comparisons_are_scoped_to_the_exact_directory_and_spelling() {
    let f = Fixture::new();
    f.write(&f.input, "a/.CACHE/WEBPACK/a.pack", 1);
    f.write(&f.input, "b/.cache/webpack/b.pack", 3);
    f.write(&f.input, "b/.cache/babel-loader/demo", 2);
    f.write(&f.input, "c/.next/cache/images/x.bin", 4);
    f.write(&f.input, "d/packs/webpack/not-a-cache.bin", 1);
    let first = f.folder();
    assert_eq!(first["coverage"]["cache_dirs"], 4);
    assert_eq!(cache(&first, "Next.js")["allocated_bytes"], 4 * MIB);
    assert_eq!(cache(&first, "Babel")["allocated_bytes"], 2 * MIB);
    let added = f.write(&f.input, "a/.CACHE/WEBPACK/extra.pack", 5);
    f.write(&f.input, "new/.pytest_cache/q.bin", 7);
    let second = f.folder();
    assert_eq!(second["caches"][0]["path"], "a/.CACHE/WEBPACK");
    assert_eq!(second["caches"][0]["change_bytes"], 5 * MIB);
    assert_eq!(cache(&second, "pytest")["state"], "first_seen");
    assert!(cache(&second, "pytest")["change_bytes"].is_null());
    fs::rename(added, f.base.join("moved.pack")).unwrap();
    let third = f.folder();
    assert_eq!(third["caches"][0]["change_bytes"], -5_242_880);
    let direct = f.call(Some(&f.input.join("a/.CACHE/WEBPACK")), &[], 0);
    assert_eq!(cache(&direct, "Webpack")["path"], ".");
    assert!(cache(&direct, "Webpack")["change_bytes"].is_null());
    let parent = f.call(Some(&f.input.join("b/.cache")), &[], 0);
    assert_eq!(parent["coverage"]["cache_dirs"], 2);
    assert_eq!(cache(&parent, "Webpack")["path"], "webpack");
}

#[test]
fn cache_status_rejects_shared_protected_replaced_and_partial_observations() {
    let f = Fixture::new();
    let link_source = f.write(&f.input, "pkg/.cache/webpack/a.pack", 3);
    f.write(&f.input, "pkg/node_modules/.vite/deps/ok.bin", 1);
    f.write(&f.input, "pkg/.parcel-cache/a.bin", 1);
    f.write(&f.input, ".git/.cache/webpack/secret.bin", 1);
    assert_eq!(f.folder()["coverage"]["cache_dirs"], 3);
    fs::hard_link(&link_source, f.base.join("other.pack")).unwrap();
    f.write(&f.input, "pkg/node_modules/.vite/deps/test.sqlite", 2);
    fs::rename(f.input.join("pkg/.parcel-cache"), f.base.join("old-parcel")).unwrap();
    f.write(&f.input, "pkg/.parcel-cache/a.bin", 4);
    let changed = f.call(Some(&f.input), &[], 4);
    for (tool, state) in [
        ("Webpack", "shared"),
        ("Vite", "protected"),
        ("Parcel", "replaced"),
    ] {
        let r = cache(&changed, tool);
        assert_eq!(r["state"], state);
        assert!(r["change_bytes"].is_null() && r["previous_allocated_bytes"].is_null());
        assert!(r.get("can_delete").is_none());
    }
    let link = f.input.join("pkg/.parcel-cache/link");
    let outside = f.base.join("elsewhere");
    fs::create_dir(&link).unwrap();
    f.write(&outside, ".cache/webpack/other.pack", 9);
    junction::link(&f.base, &link, &outside);
    let incomplete = f.call(Some(&f.input), &[], 4);
    assert_eq!(incomplete["coverage"]["cache_dirs"], 3);
    assert!(
        incomplete["caches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["state"] == "partial"
                && c["change_bytes"].is_null()
                && c["allocated_bytes"].is_null())
    );
    fs::remove_dir(&link).unwrap();
    let next = f.folder();
    assert!(cache(&next, "Parcel")["change_bytes"].is_null());
}

#[test]
fn cache_upgrade_accepts_old_points_and_rejects_invalid_cache_history() {
    let f = Fixture::new();
    f.write(&f.local, "pip/Cache/data.bin", 3);
    f.call(None, &["--discover"], 0);
    let mut history: Value = serde_json::from_slice(&fs::read(f.journal()).unwrap()).unwrap();
    assert_eq!(history["schema_version"], 2);
    history["schema_version"] = Value::from(1);
    let memo = &mut history["points"][0]["folders"][0];
    assert!(memo.as_object_mut().unwrap().remove("caches").is_some());
    let legacy = f.journal().with_file_name("observations.json");
    let legacy_data = serde_json::to_vec(&history).unwrap();
    fs::rename(f.journal(), &legacy).unwrap();
    fs::write(&legacy, &legacy_data).unwrap();
    f.write(&f.local, "pip/Cache/more.bin", 2);
    let read = f.call(None, &["--discover", "--read-only"], 0);
    assert!(!f.journal().exists());
    assert_eq!(named(&read, "pip 缓存")["change_bytes"], 2 * MIB);
    let upgrade = f.call(None, &["--discover"], 0);
    assert_eq!(fs::read(&legacy).unwrap(), legacy_data);
    assert_eq!(named(&upgrade, "pip 缓存")["change_bytes"], 2 * MIB);
    assert_eq!(cache(&upgrade, "pip")["state"], "first_seen");
    assert!(cache(&upgrade, "pip")["change_bytes"].is_null());
    let mut history: Value = serde_json::from_slice(&fs::read(f.journal()).unwrap()).unwrap();
    history["points"][0]["folders"][0]["caches"][0]["key"] = Value::from("../not-a-digest");
    let invalid = serde_json::to_vec(&history).unwrap();
    fs::write(f.journal(), &invalid).unwrap();
    let outcome = f.call(None, &["--discover"], 4);
    assert_eq!(outcome["saved"], false);
    assert_eq!(fs::read(f.journal()).unwrap(), invalid);
    assert_eq!(fs::read(&legacy).unwrap(), legacy_data);
}

#[test]
fn cache_reveal_only_accepts_current_verified_directories() {
    use taskfoot::space::{Scope, observe};
    let f = Fixture::new();
    let nested = f.input.join("a/node_modules/.cache/webpack");
    f.write(&nested, "0.pack", 1);
    let mut targets = std::collections::HashMap::new();
    let read = || {
        observe(
            Scope::Folder(f.input.clone()),
            false,
            &disk::Progress::default(),
        )
        .unwrap()
    };
    let display = read().into_workbench(&mut targets);
    let key = Uuid::parse_str(cache(&display, "Webpack")["key"].as_str().unwrap()).unwrap();
    let locate = |p: &Path| {
        assert_eq!(p, nested);
        Ok(())
    };
    targets[&key].locate(locate).unwrap();
    fs::rename(&nested, f.base.join("former")).unwrap();
    fs::create_dir(&nested).unwrap();
    assert!(
        targets[&key]
            .locate::<()>(|_| panic!("opened replacement"))
            .is_err()
    );
    read().into_workbench(&mut targets);
    assert_eq!(targets.len(), 1);
    assert!(!targets.contains_key(&key));
}

#[test]
fn large_cache_catalog_is_bounded_and_comparable_across_retests() {
    let f = Fixture::new();
    for i in 0..72 {
        fs::create_dir_all(f.input.join(format!("package-{i}/__pycache__"))).unwrap();
    }
    f.write(&f.input, "z/node_modules/.cache/webpack/data.bin", 5);
    let first = f.folder();
    assert_eq!(first["coverage"]["cache_dirs"], 73);
    assert_eq!(first["coverage"]["cache_deferred"], 9);
    assert_eq!(first["caches"].as_array().unwrap().len(), 12);
    assert_eq!(cache(&f.folder(), "Webpack")["change_bytes"], 0);
    assert_eq!(cache(&f.folder(), "Webpack")["change_bytes"], 0);
    let history: Value = serde_json::from_slice(&fs::read(f.journal()).unwrap()).unwrap();
    assert_eq!(
        history["points"][0]["folders"][0]["caches"]
            .as_array()
            .unwrap()
            .len(),
        64
    );
    for i in 72..150 {
        fs::create_dir_all(f.input.join(format!("package-{i}/__pycache__"))).unwrap();
    }
    f.write(&f.input, "z/node_modules/.cache/webpack/new.bin", 1);
    let limited = f.call(Some(&f.input), &[], 4);
    assert_eq!(limited["coverage"]["cache_omitted"], 22);
    assert_eq!(cache(&limited, "Webpack")["change_bytes"], MIB);
    assert!(
        limited["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "cache_limit")
    );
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
