//! Black-box checks for the read-only grouped inventory.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, UNIX_EPOCH},
};
use taskfoot::{
    contracts::{Budget, DirectoryId, ScanResult},
    disk,
};
use uuid::Uuid;

const BIN: &str = env!("CARGO_BIN_EXE_taskfoot");
const MIB: u64 = 1 << 20;
struct Case {
    path: PathBuf,
    id: DirectoryId,
}
impl Case {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        disk::directory_id(&base).unwrap();
        let path = base.join(format!("样本's $day {}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let id = disk::directory_id(&path).unwrap();
        Self { path, id }
    }
    fn file(&self, name: &str, bytes: u64) -> PathBuf {
        let path = self.path.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(&path).unwrap().set_len(bytes).unwrap();
        path
    }
    fn invoke(&self, args: &[&str], code: i32) -> String {
        let out = Command::new(BIN)
            .args(["scan", "--root"])
            .arg(&self.path)
            .args(args)
            .env("LOCALAPPDATA", &self.path)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!self.path.join("TaskFoot").exists());
        let raw = String::from_utf8(out.stdout).unwrap();
        if args.contains(&"--json") {
            assert!(!raw.contains("file_id") && !raw.contains("样本's") && !raw.contains(":\\"));
        }
        raw
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        let mut with = args.to_vec();
        with.push("--json");
        serde_json::from_str(&self.invoke(&with, code)).unwrap()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        if disk::directory_id(&self.path).is_ok_and(|id| id == self.id) {
            fs::remove_dir_all(&self.path).unwrap();
        }
    }
}

#[test]
fn space_includes_unknown_and_protected_locations_without_changing_review() {
    let c = Case::new();
    c.file("largest/raw.bin", 300);
    c.file("largest/.env", 9);
    c.file("large-at-root.bin", 200);
    c.file("outputs/keep.txt", 100);
    c.file("smaller/node_modules/dep.js", 90);
    c.file("empty", 0);
    let v = c.json(&["--space"], 0);
    let rows = v["space"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["path"], "largest");
    assert_eq!(rows[0]["logical_bytes"], 309);
    assert_eq!(rows[0]["other_bytes"], 300);
    assert_eq!(rows[0]["protected_bytes"], 9);
    assert_eq!(rows[1]["kind"], "file");
    assert_eq!(rows[2]["protected_bytes"], 100);
    assert_eq!(rows[3]["review_bytes"], 90);
    for field in [
        "logical_bytes",
        "review_bytes",
        "protected_bytes",
        "other_bytes",
    ] {
        assert_eq!(
            rows.iter()
                .map(|row| row[field].as_u64().unwrap())
                .sum::<u64>(),
            v[field]
        );
    }
    let top = c.json(&["--space", "--top", "1"], 0);
    assert_eq!(top["space"].as_array().unwrap().len(), 1);
    assert_eq!(top["review_groups"][0]["path"], "smaller");
    assert_eq!(top["logical_bytes"], 699);
    assert!(
        top["stats"]["tool_memory"]["peak_working_set_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(c.json(&["--top", "1"], 0).get("space").is_none());
    assert!(c.json(&["--space", "--top", "0"], 0).get("space").is_none());
    assert!(c.invoke(&["--space"], 0).contains("留存排行"));
}

#[test]
fn rank_after_grouping_and_before_top_n() {
    let c = Case::new();
    for (name, mb, ms) in [("base", 38, 0), ("head", 36, 900), ("fix", 28, 300)] {
        let file = c.file(&format!("评审 工程/{name}/node_modules/lib.js"), mb * MIB);
        let stamp = UNIX_EPOCH + Duration::from_millis(1_700_000_000_000 + ms);
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    }
    c.file("评审 工程/base/.env.local", 100);
    c.file("评审 工程/base/node_modules/state.sqlite-wal", 300);
    c.file("评审 工程/src/result.tgz", 70 * MIB);
    c.file("solo.zip", 64 * MIB);
    c.file("other.txt", 19);
    let v = c.json(&["--top", "1"], 0);
    let stats = &v["stats"];
    assert_eq!(stats["finding_count"], 4);
    assert_eq!(stats["review_group_count"], 2);
    assert_eq!(stats["dependency_count"], 3);
    assert_eq!(stats["dependency_bytes"], 102 * MIB);
    assert_eq!(stats["archive_count"], 1);
    assert_eq!(stats["archive_bytes"], 64 * MIB);
    assert_eq!(v["review_bytes"], 166 * MIB);
    assert_eq!(v["findings"][0]["path"], "solo.zip");
    assert_eq!(v["review_groups"].as_array().unwrap().len(), 1);
    let row = &v["review_groups"][0];
    assert_eq!(row["path"], "评审 工程");
    assert_eq!(
        row["largest_finding"]["path"],
        "评审 工程/base/node_modules"
    );
    assert_eq!(row["largest_finding"]["bytes"], 38 * MIB);
    assert_eq!(row["modified_at"], "2023-11-14T22:13:20.9Z");
    assert_eq!(row["review_bytes"], 102 * MIB);
    assert_eq!(row["protected_bytes"], 70 * MIB + 400);
    assert_eq!(
        row["protected_by_reason"],
        json!({"database":300,"environment":100,"source":70*MIB})
    );
    assert_eq!(row["warnings"], json!(["project_detected"]));
    let text = c.invoke(&["--top", "1"], 0);
    assert!(
        text.contains("评审 工程")
            && text.contains("61.4%")
            && text.contains("数据库")
            && text.contains("环境配置")
    );
    assert!(!text.contains("solo.zip"));
    let detailed = c.invoke(&["--details", "--top", "1"], 0);
    assert!(
        detailed.contains("solo.zip")
            && detailed.contains("单项明细")
            && detailed.contains("保护明细")
    );
    let none = c.json(&["--top", "0"], 0);
    assert_eq!(none["review_groups"], json!([]));
    assert_eq!(none["findings"], json!([]));
    assert_eq!(none["review_bytes"], v["review_bytes"]);
    assert_eq!(none["stats"]["review_group_count"], 2);
    let summary = c.invoke(&["--top", "0", "--details"], 0);
    assert!(summary.contains("2 处复核位置 · 4 个复核项"));
    assert!(!summary.contains("评审 工程") && !summary.contains("solo.zip"));
}

#[test]
fn details_rank_protections_by_size_without_truncating_json_evidence() {
    let c = Case::new();
    c.file("a/.env", 4096);
    c.file("z/cache.sqlite", 1020 * 1024);
    let text = c.invoke(&["--top", "1", "--details"], 0);
    let detail = text.split_once("保护明细").unwrap().1;
    assert!(detail.contains("1020 KiB  z") && !detail.contains("环境配置"));
    let raw = c.json(&["--top", "1"], 0);
    assert_eq!(raw["protections"].as_array().unwrap().len(), 2);
    assert_eq!(raw["protections"][0]["path"], "a");
    assert_eq!(raw["protected_bytes"], MIB);
}

#[test]
fn shared_across_branches_is_counted_once_and_both_stay_flagged() {
    let c = Case::new();
    let link = c.file("alpha/node_modules/shared.bin", 8 * MIB);
    c.file("alpha/node_modules/lib.js", 10);
    c.file("beta/node_modules/lib.js", 10);
    fs::hard_link(&link, c.path.join("beta/node_modules/copy.bin")).unwrap();
    for _ in 0..8 {
        let v = c.json(&["--deep", "--space"], 0);
        assert_eq!(v["space"][0]["path"], "alpha");
        assert_eq!(v["space"][0]["logical_bytes"], 8 * MIB + 10);
        assert_eq!(v["space"][1]["logical_bytes"], 10);
        assert_eq!(v["logical_bytes"], 8 * MIB + 20);
        assert_eq!(v["review_bytes"], 20);
        assert_eq!(v["protected_bytes"], 8 * MIB);
        let groups = v["review_groups"].as_array().unwrap();
        assert_eq!(groups[0]["path"], "alpha");
        assert_eq!(groups[1]["path"], "beta");
        assert_eq!(groups[0]["protected_bytes"], 8 * MIB);
        assert_eq!(groups[1]["protected_bytes"], 0);
        assert!(
            groups
                .iter()
                .all(|g| g["warnings"] == json!(["shared_file"]))
        );
    }
}

#[test]
fn limits_are_global_and_retry_is_a_fresh_scan() {
    let c = Case::new();
    for i in 0..10 {
        for j in 0..30 {
            c.file(&format!("case-{i}/node_modules/pkg-{j}"), 1);
        }
    }
    let short = c.json(&["--deep", "--max-entries", "37", "--max-seconds", "5"], 4);
    assert_eq!(short["stats"]["entries_seen"], 37);
    assert_eq!(short["stats"]["max_entries"], 37);
    assert_eq!(short["stats"]["max_seconds"], 5);
    assert!(
        short["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("entry_limit"))
    );
    assert!(
        short["stats"]["skipped_by_reason"]["entry_limit"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(short["complete"], false);
    let hint = c.invoke(&["--max-entries", "37", "--top", "3", "--details"], 4);
    assert!(
        hint.contains("下界")
            && hint.contains("样本''s $day")
            && hint.contains("--deep --top 3 --details")
    );
    let full = c.json(&["--deep"], 0);
    assert_eq!(full["stats"]["max_entries"], 1_000_000);
    assert_eq!(full["stats"]["max_seconds"], 120);
    assert_eq!(full["stats"]["entries_seen"], 320);
    assert_eq!(full["logical_bytes"], 300);
    assert_eq!(full["review_bytes"], 300);
    assert_eq!(full["stats"]["review_group_count"], 10);
    let normal = c.json(&[], 0);
    assert_eq!(normal["stats"]["max_entries"], 200_000);
    assert_eq!(normal["stats"]["max_seconds"], 30);
    assert_eq!(normal["review_groups"], full["review_groups"]);
    let decoded: ScanResult = serde_json::from_value(normal).unwrap();
    assert!(decoded.balanced());
}

#[test]
fn archives_at_root_are_independent_and_nested_items_are_exclusive() {
    let c = Case::new();
    c.file("a.zip", 64 * MIB);
    c.file("B.tar.gz", 65 * MIB);
    c.file(".env", 87);
    c.file("delivery/demo.TGZ", 66 * MIB);
    c.file("delivery/node_modules/a.zip", 64 * MIB);
    c.file("delivery/outputs/unique.tar.gz", 80 * MIB);
    c.file("db/PG_VERSION", 1);
    c.file("db/nested/dump.tgz", 64 * MIB);
    let v = c.json(&["--deep"], 0);
    let rows = v["review_groups"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["path"], "delivery");
    assert_eq!(rows[0]["review_bytes"], 130 * MIB);
    assert_eq!(rows[0]["archive_bytes"], 66 * MIB);
    assert_eq!(rows[0]["dependency_bytes"], 64 * MIB);
    assert_eq!(rows[0]["protected_bytes"], 80 * MIB);
    for row in &rows[1..] {
        assert_eq!(row["kind"], "archive");
        assert_eq!(row["protected_bytes"], 0);
    }
    assert_eq!(v["review_bytes"], 259 * MIB);
    assert_eq!(v["protected_bytes"], 144 * MIB + 88);
    assert_eq!(
        v["stats"]["protected_by_reason"],
        json!({"environment":87,"outputs":80*MIB,"postgres_data":64*MIB+1})
    );
    assert_eq!(v["stats"]["archive_count"], 3);
    assert!(!v.to_string().contains(".env"));
}

#[test]
fn selected_dependency_root_has_one_group_and_all_its_protections() {
    let c = Case::new();
    c.file("node_modules/a/src/main.rs", 9);
    c.file("node_modules/a/node_modules/sub/db.sqlite", 20);
    c.file("node_modules/b/pkg.js", 10);
    let result = disk::inventory(&c.path.join("node_modules"), Budget::DEEP).unwrap();
    assert_eq!(result.review_groups.len(), 1);
    let row = &result.review_groups[0];
    assert_eq!(row.path, ".");
    assert_eq!(row.protected_bytes, 20);
    assert_eq!(row.dependency_bytes, 19);
    assert_eq!(row.protected_by_reason["database"], 20);
}

#[test]
fn budget_flags_fail_closed() {
    let c = Case::new();
    for args in [
        vec!["--deep", "--deep"],
        vec!["--max-entries", "0"],
        vec!["--max-entries", "1000001"],
        vec!["--max-seconds", "301"],
        vec!["--max-seconds", "0"],
        vec!["--max-seconds", "no"],
        vec!["--max-entries", "10", "--max-entries", "5"],
        vec!["--details", "--details"],
    ] {
        assert_eq!(c.json(&args, 2)["error"], "invalid_arguments");
    }
    let out = Command::new(BIN)
        .args(["scan", "--root", "--json", "foo"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"],
        "invalid_arguments"
    );
}

#[test]
fn partial_enumeration_never_turns_a_missing_marker_into_a_candidate() {
    let c = Case::new();
    for i in 0..20 {
        c.file(&format!("node_modules/item{i}"), 1024);
    }
    c.file("node_modules/PG_VERSION", 4);
    let small = c.json(&["--max-entries", "5"], 4);
    assert_eq!(small["review_bytes"], 0);
    assert_eq!(small["logical_bytes"], small["protected_bytes"]);
    let full = c.json(&["--deep"], 0);
    assert_eq!(full["review_groups"], json!([]));
    assert_eq!(full["protected_bytes"], 20 * 1024 + 4);
}
