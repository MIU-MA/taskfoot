//! Black-box checks for the read-only grouped inventory.
#[path = "support/junction.rs"]
mod junction;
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
    fn review(&self, top: &str, expected: i32) -> Value {
        let out = Command::new(BIN)
            .args(["review", "--space", "--top", top, "--root"])
            .arg(&self.path)
            .arg("--json")
            .env("LOCALAPPDATA", &self.path)
            .output()
            .unwrap();
        let raw = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.code(), Some(expected), "{raw}");
        assert!(!self.path.join("TaskFoot").exists());
        for s in [
            "file_id",
            "metadata_stamp",
            "样本's",
            ":\\",
            "secret marker",
        ] {
            assert!(!raw.contains(s), "{s}");
        }
        let v: Value = serde_json::from_str(&raw).unwrap();
        if expected != 2 {
            assert_eq!(v["deletion"]["permanent_delete_supported"], false);
            assert!(v["deletion"]["safe_bytes"].is_null());
            assert_eq!(v["git"]["state"], "not_checked");
        }
        v
    }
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
fn one_wide_branch_preserves_global_budget_warnings_and_protection() {
    let c = Case::new();
    let first = c.file("wide/node_modules/p000/payload.bin", 512);
    for i in 1..160 {
        c.file(&format!("wide/node_modules/p{i:03}/src/a.js"), 7);
        if i % 10 == 0 {
            c.file(&format!("wide/node_modules/p{i:03}/cache.db"), 5);
        }
    }
    fs::hard_link(first, c.path.join("wide/node_modules/p159/copy")).unwrap();
    c.file("wide/node_modules/p123/PG_VERSION", 3);
    c.file("wide/node_modules/p123/side.bin", 11);
    let base = disk::scan(&c.path, Budget::default()).unwrap();
    assert!(base.complete);
    assert_eq!(base.review_bytes, 158 * 7);
    assert_eq!(base.protected_bytes, 512 + 15 * 5 + 7 + 3 + 11);
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    for _ in 0..5 {
        let full = disk::inventory_with_space(&c.path, Budget::default(), 1).unwrap();
        assert_eq!(
            serde_json::to_value(&full.scan).unwrap(),
            serde_json::to_value(&base).unwrap()
        );
        assert_eq!(full.space.len(), 1);
        assert_eq!(full.space[0].logical_bytes(), base.logical_bytes);
        assert_eq!(full.space[0].file_count, 177);
        assert_eq!(full.space[0].protected_by_reason["shared_file"], 512);
        assert_eq!(full.space[0].protected_by_reason["postgres_data"], 21);
        assert!(full.space[0].warnings.contains(&"shared_file"));
        assert!((1..=workers).contains(&full.stats.workers));
        let cut = disk::inventory_with_space(
            &c.path,
            Budget {
                max_entries: 227,
                ..Budget::default()
            },
            1,
        )
        .unwrap();
        assert!(!cut.scan.complete && cut.scan.balanced());
        assert_eq!(cut.stats.entries_seen, 227);
        assert!(cut.scan.warnings.iter().any(|s| s == "entry_limit"));
        assert!(cut.scan.review_bytes <= base.review_bytes);
    }
    let marker = c.file("wide/node_modules/PG_VERSION", 2);
    let protected = disk::inventory_with_space(&c.path, Budget::default(), 1).unwrap();
    assert!(protected.scan.complete);
    assert_eq!(protected.scan.review_bytes, 0);
    assert_eq!(protected.scan.protected_bytes, base.logical_bytes + 2);
    assert!(protected.scan.findings.is_empty());
    assert_eq!(marker.metadata().unwrap().len(), 2);
}

#[test]
fn allocation_order_matches_an_independent_ntfs_query_and_deduplicates_sparse_links() {
    use std::{
        io::{Seek, SeekFrom, Write},
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Storage::FileSystem::GetCompressedFileSizeW,
        System::{
            IO::DeviceIoControl,
            Ioctl::{FSCTL_SET_COMPRESSION, FSCTL_SET_SPARSE},
        },
    };
    fn flag(f: &fs::File, op: u32, input: Option<u16>) {
        let mut used = 0;
        // SAFETY: the test owns the new file and both buffers. Only toggle
        // sparse/compressed storage on this individual synthetic object.
        let done = unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                op,
                input
                    .as_ref()
                    .map_or(std::ptr::null(), |v| std::ptr::from_ref(v).cast()),
                if input.is_some() { 2 } else { 0 },
                std::ptr::null_mut(),
                0,
                &mut used,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(done, 0, "{}", std::io::Error::last_os_error());
    }
    fn reference(path: &Path) -> u64 {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut high = 0;
        // SAFETY: null terminated private fixture path and writable high word.
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        assert_ne!(low, u32::MAX);
        u64::from(low) + (u64::from(high) << 32)
    }
    let c = Case::new();
    let sparse = c.path.join("sparse.zip");
    let mut f = fs::File::create_new(&sparse).unwrap();
    flag(&f, FSCTL_SET_SPARSE, None);
    f.seek(SeekFrom::Start(512 * MIB - 16)).unwrap();
    f.write_all(&[1; 16]).unwrap();
    f.sync_all().unwrap();
    drop(f);
    let zip = c.path.join("compressed.log");
    let mut f = fs::File::create_new(&zip).unwrap();
    flag(&f, FSCTL_SET_COMPRESSION, Some(1));
    for _ in 0..128 {
        f.write_all(&[7; 65536]).unwrap();
    }
    f.sync_all().unwrap();
    drop(f);
    let normal = c.file("solid.data", 2 * MIB);
    let data = [reference(&sparse), reference(&zip), reference(&normal)];
    println!("synthetic logical=[512,8,2] MiB allocation={data:?}");
    assert!(data[0] < MIB && data[1] < 2 * MIB && data[2] >= 2 * MIB);
    let logical = c.json(&["--space"], 0);
    assert_eq!(logical["space"][0]["path"], "sparse.zip");
    let flags = ["--space", "--by-allocated"];
    let ranked = c.json(&flags, 0);
    assert_eq!(ranked["stats"]["space_order"], "allocated_bytes");
    assert_eq!(ranked["stats"]["allocation"]["sparse_files"], 1);
    assert_eq!(ranked["stats"]["allocation"]["compressed_files"], 1);
    assert_eq!(ranked["space"][0]["path"], "solid.data");
    assert_eq!(ranked["stats"]["allocated_bytes"], data.iter().sum::<u64>());
    assert_eq!(ranked["logical_bytes"], 522 * MIB);
    assert_eq!(ranked["review_bytes"], 512 * MIB);
    for (idx, name) in ["sparse.zip", "compressed.log", "solid.data"]
        .iter()
        .enumerate()
    {
        let row = ranked["space"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["path"] == *name)
            .unwrap();
        assert_eq!(row["allocated_bytes"], data[idx]);
    }
    let review = Command::new(BIN)
        .args([
            "review",
            "--space",
            "--by-allocated",
            "--top",
            "1",
            "--json",
            "--root",
        ])
        .arg(&c.path)
        .env("LOCALAPPDATA", &c.path)
        .output()
        .unwrap();
    assert_eq!(review.status.code(), Some(4));
    let report: Value = serde_json::from_slice(&review.stdout).unwrap();
    assert_eq!(report["checks"]["items"][0]["path"], "solid.data");
    assert_eq!(report["checks"]["items"][0]["allocated_bytes"], data[2]);
    assert!(report["deletion"]["safe_bytes"].is_null());
    fs::hard_link(&sparse, c.path.join("copy.zip")).unwrap();
    let shared = c.json(&["--space", "--by-allocated", "--top", "1"], 0);
    assert_eq!(shared["stats"]["allocated_bytes"], data.iter().sum::<u64>());
    assert_eq!(shared["stats"]["allocation"]["sparse_files"], 1);
    assert_eq!(shared["protected_bytes"], 512 * MIB);
    assert_eq!(shared["review_bytes"], 0);
    let summary = c.json(&["--space", "--top", "0"], 0);
    assert_eq!(
        summary["stats"]["allocation"],
        shared["stats"]["allocation"]
    );
}

#[test]
fn metadata_only_export_does_not_infer_sharing_or_include_sample_names() {
    use std::os::windows::fs::OpenOptionsExt;
    let c = Case::new();
    let dest = Case::new();
    let held = c.file("A & B/open-during-export.log", 1024);
    fs::write(
        c.path.join("A & B/open-during-export.log:demo"),
        "secret marker",
    )
    .unwrap();
    c.file("A & B/other.zip", 65 * MIB);
    c.file("A & B/.env.local", 128);
    c.file("second/node_modules/x", 77);
    let _busy = fs::File::options()
        .write(true)
        .share_mode(0)
        .open(held)
        .unwrap();
    let page = dest.path.join("meta.html");
    let out = page.to_str().unwrap();
    let scan = c.json(&["--space", "--by-allocated", "--out", out], 0);
    assert_eq!(scan["written"], true);
    assert_eq!(scan["complete"], true);
    assert_eq!(scan["logical_bytes"], 65 * MIB + 1229);
    assert!(scan.get("checks").is_none());
    assert!(scan.get("deletion").is_none());
    let html = fs::read_to_string(&page).unwrap();
    for bad in [
        "open-during-export.log",
        "secret marker",
        ".env.local",
        "file_id",
        "样本's",
        "innerHTML",
        "fetch(",
        r":\",
    ] {
        assert!(!html.contains(bad), "{bad}");
    }
    for good in [
        "未检查文件占用",
        r"A \u0026 B",
        "connect-src 'none'",
        "script-src 'nonce-",
    ] {
        assert!(html.contains(good), "{good}");
    }
    let data: Value = serde_json::from_str(
        html.split_once(r#"id="data">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0,
    )
    .unwrap();
    assert_eq!(data["probed"], false);
    assert_eq!(data["items"].as_array().unwrap().len(), 2);
    for item in data["items"].as_array().unwrap() {
        for key in [
            "checked",
            "busy",
            "sharing",
            "busy_bytes",
            "examples",
            "checked_all",
        ] {
            assert!(item.get(key).is_none());
        }
    }
    assert_eq!(
        c.json(&["--space", "--out", out], 3)["error"],
        "output_unavailable"
    );
    assert_eq!(fs::read_to_string(&page).unwrap(), html);
    assert!(c.json(&["--space"], 0).get("written").is_none());
    let secondary = dest.path.join("partial.html");
    let partial = c.json(
        &[
            "--out",
            secondary.to_str().unwrap(),
            "--space",
            "--max-entries",
            "1",
        ],
        4,
    );
    assert_eq!(partial["complete"], false);
    assert_eq!(partial["written"], true);
    assert!(
        fs::read_to_string(&secondary)
            .unwrap()
            .contains(r#""scan_complete":false"#)
    );
    let overlap = c.path.join("inside.html");
    assert_eq!(
        c.json(&["--out", overlap.to_str().unwrap(), "--space"], 3)["error"],
        "output_unavailable"
    );
    assert!(!overlap.exists());
    assert!(!dest.path.join("TaskFoot").exists());
    let review = c.review("2", 0);
    assert_eq!(review["checks"]["busy_files"], 1);
    assert_eq!(
        review["checks"]["items"][0]["probe"]["busy_examples"][0],
        "A & B/open-during-export.log"
    );
}

#[test]
fn offline_review_exports_only_a_new_html_outside_the_measured_scope() {
    let c = Case::new();
    let destination = Case::new();
    c.file("A & B's 项目/node_modules/module.bin", 7);
    c.file("A & B's 项目/only.zip", 64 * MIB);
    c.file("A & B's 项目/private.pem", 3);
    let call = |out: &Path, expected: i32| {
        let output = Command::new(BIN)
            .args(["review", "--space", "--json", "--root"])
            .arg(&c.path)
            .arg("--out")
            .arg(out)
            .env("LOCALAPPDATA", &destination.path)
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(expected), "{value}");
        assert!(!value.to_string().contains("样本's"));
        value
    };
    let dest = destination.path.join("新 报告.HTML");
    let v = call(&dest, 0);
    assert_eq!(v["written"], true);
    let row = &v["checks"]["items"][0];
    assert_eq!(row["archive_bytes"], 64 * MIB);
    assert_eq!(row["dependency_bytes"], 7);
    assert_eq!(row["probe_complete"], true);
    let page = fs::read_to_string(&dest).unwrap();
    for ok in [
        r"A \u0026 B's 项目",
        "script-src 'nonce-",
        "connect-src 'none'",
        "textContent",
        "可安全删除量未知",
    ] {
        assert!(page.contains(ok), "{ok}");
    }
    for bad in [
        "__TASKFOOT_VERSION__",
        "__TASKFOOT_JSON__",
        "__TASKFOOT_NONCE__",
        "样本's",
        ":\\",
        "file_id",
        "private.pem",
        "innerHTML",
        "fetch(",
        "<script src",
    ] {
        assert!(!page.contains(bad), "{bad}");
    }
    assert_eq!(call(&dest, 3)["error"], "output_unavailable");
    assert_eq!(fs::read_to_string(&dest).unwrap(), page);
    for invalid in [
        c.path.join("self.html"),
        c.path.join("A & B's 项目/sub.html"),
        destination.path.join("output.exe"),
    ] {
        call(&invalid, 3);
        assert!(!invalid.exists());
    }
    let j = destination.path.join("junction");
    fs::create_dir(&j).unwrap();
    let adjacent = destination.path.join("sibling");
    fs::create_dir(&adjacent).unwrap();
    junction::link(&destination.path, &j, &adjacent);
    call(&j.join("bad.html"), 3);
    fs::remove_dir(&j).unwrap();
    assert!(!adjacent.join("bad.html").exists());
    assert!(!destination.path.join("TaskFoot").exists());
}

#[test]
fn credentials_and_backups_are_protected_even_inside_dependencies() {
    let c = Case::new();
    let creds = [
        ".npmrc",
        ".netrc",
        "id_rsa",
        "id_ed25519",
        "id_ed25519_sk",
        "id_ecdsa_sk",
        ".docker/config.json",
        ".yarnrc",
        ".yarnrc.yml",
        "NuGet.Config",
        ".ssh/data",
        "Secrets/settings.json",
        "keys/auth.PFX",
        "a.pem",
        "p.key",
        "c.kdbx",
        "store.jks",
        "credentials.json",
    ];
    let backups = [
        "dump.sql",
        "dump.sql.gz",
        "settings.bak",
        "backups/deep/chunk.js",
        "prod-backup.zip",
        "旧备份.tar.gz",
    ];
    let data = ["base.mdb", "model.mdf", "a.duckdb", "cache.db3"];
    let disks = ["test.vhd", "test.vmdk", "test.vdi", "test.qcow2"];
    for p in creds.iter().chain(&backups).chain(&data).chain(&disks) {
        c.file(&format!("a/node_modules/p/{p}"), 10);
    }
    c.file("a/node_modules/p/src/ok.js", 11);
    c.file("a/node_modules/p/package-lock.json", 1);
    c.file("a/run.ps1", 17);
    c.file("a/Cargo.lock", 20);
    c.file("b/offsite-backup.zip", 64 * MIB);
    c.file("c/.ssh/tools/node_modules/hidden.mjs", 32);
    let v = c.json(&["--space"], 0);
    assert_eq!(v["review_bytes"], 12);
    let protected = &v["stats"]["protected_by_reason"];
    assert_eq!(protected["credentials"], creds.len() * 10 + 32);
    assert_eq!(protected["backup"], (backups.len() as u64) * 10 + 64 * MIB);
    assert_eq!(protected["database"], data.len() * 10);
    assert_eq!(protected["virtual_disk"], disks.len() * 10);
    assert_eq!(protected["source"], 37);
    assert_eq!(v["other_bytes"], 0);
    let r = c.review("3", 0);
    for row in r["checks"]["items"].as_array().unwrap() {
        assert_eq!(row["status"], "hold");
        assert_eq!(row["next_step"], "preserve_protected");
    }
}

#[test]
fn broad_parent_protection_preserves_specific_risks_without_counting_twice() {
    let c = Case::new();
    for parent in ["src", "outputs"] {
        let folder = format!("batch-{parent}");
        c.file(&format!("{folder}/node_modules/p/lib.js"), 300);
        c.file(&format!("{folder}/{parent}/secret/.env"), 1);
        c.file(&format!("{folder}/{parent}/.git/config"), 2);
        c.file(&format!("{folder}/{parent}/node_modules/plain.js"), 3);
        c.file(&format!("{folder}/{parent}/node_modules/auth.pem"), 4);
        c.file(&format!("{folder}/{parent}/archive.zip"), 64 * MIB);
    }
    c.file("batch-env/installer.msi", 100);
    c.file("batch-env/src/.env.local", 1);
    let v = c.json(&["--space"], 0);
    let p = &v["stats"]["protected_by_reason"];
    assert_eq!(p["environment"], 3);
    assert_eq!(p["git"], 4);
    assert_eq!(p["credentials"], 8);
    assert_eq!(p["source"], 64 * MIB + 3);
    assert_eq!(p["outputs"], 64 * MIB + 3);
    assert_eq!(v["logical_bytes"], 128 * MIB + 721);
    assert_eq!(v["protected_bytes"], 128 * MIB + 21);
    assert_eq!(v["review_bytes"], 600);
    for r in c.review("3", 0)["checks"]["items"].as_array().unwrap() {
        assert_eq!(r["next_step"], "preserve_protected");
    }
}

#[test]
fn directional_controls_do_not_reach_the_table_or_json() {
    let c = Case::new();
    for ch in ['\u{202e}', '\u{2066}', '\u{200b}', '\u{2028}'] {
        c.file(&format!("bad/node_modules/hide{ch}gpj.exe"), 4);
    }
    c.file("普通 文件/项目/安全.txt", 3);
    let raw = c.invoke(&["--space", "--details", "--json"], 4);
    let v: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["complete"], false);
    assert_eq!(v["stats"]["skipped_by_reason"]["invalid_name"], 4);
    assert_eq!(v["logical_bytes"], 3);
    assert!(!raw.contains("gpj.exe"));
    let text = c.invoke(&["--space", "--details"], 4);
    assert!(!text.contains("gpj.exe"));
    assert!(text.contains("普通 文件"));
}

#[test]
fn rust_incremental_needs_a_matching_session_and_cannot_authorize_removal() {
    let c = Case::new();
    let rel = "debug/incremental/demo-0123456789abc/s-0123456789-abcdefg-0123456789abcdefghijklmno";
    for name in [
        "dep-graph.bin",
        "query-cache.bin",
        "work-products.bin",
        "main.o",
        "demo.pre-lto.bc",
    ] {
        c.file(&format!("{rel}/{name}"), 82);
    }
    c.file(&format!("{rel}/unrelated.bin"), 11);
    c.file(&format!("{rel}/save.key"), 10);
    c.file("unrelated/dep-graph.bin", 20);
    c.file("unrelated/main.o", 30);
    c.file("unrelated/demo-0123456789abc/s-bad/query-cache.bin", 40);
    let v = c.json(&["--space"], 0);
    assert_eq!(v["stats"]["other_types"][0]["kind"], "rust_incremental");
    assert_eq!(v["stats"]["other_types"][0]["bytes"], 410);
    assert_eq!(v["review_bytes"], 0);
    assert_eq!(v["protected_bytes"], 10);
    assert_eq!(v["other_bytes"], 511);
    let r = c.review("2", 0);
    assert_eq!(r["checks"]["items"][0]["next_step"], "preserve_protected");
    let plain = Case::new();
    plain.file(&format!("{rel}/query-cache.bin"), 42);
    let r = plain.review("1", 0);
    assert_eq!(r["checks"]["items"][0]["next_step"], "check_incremental");
    assert_eq!(r["checks"]["items"][0]["status"], "not_proven");
    assert!(r["deletion"]["safe_bytes"].is_null());
}

#[test]
fn other_file_hints_never_upgrade_a_file_or_double_count_its_contents() {
    let c = Case::new();
    let dll = c.file("new/嵌套 A/sample.DLL", 55);
    c.file("new/embedded.dll", 35);
    c.file("new/message.dat", 19);
    c.file("new/public.pdb", 4);
    c.file("new/library.zip", 30);
    c.file("new/node_modules/private.dll", 300);
    c.file("new/token.sqlite3", 500);
    let shared = c.file("new/linked.exe", 200);
    fs::hard_link(shared, c.path.join("also.bin")).unwrap();
    c.file("outputs/unique.zip", 80 * MIB);
    c.file("root.zip", 64 * MIB);
    let age = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::options()
        .write(true)
        .open(&dll)
        .unwrap()
        .set_modified(age)
        .unwrap();
    let default = c.json(&[], 0);
    let v = c.json(&["--space", "--top", "2"], 0);
    assert_eq!(v["review_bytes"], 64 * MIB + 300);
    assert_eq!(v["other_bytes"], 143);
    assert_eq!(v["protected_bytes"], 80 * MIB + 700);
    for key in [
        "logical_bytes",
        "review_bytes",
        "protected_bytes",
        "other_bytes",
    ] {
        assert_eq!(default[key], v[key])
    }
    assert!(default.get("other_files").is_none());
    assert!(default["stats"].get("other_types").is_none());
    assert_eq!(v["other_files"][0]["kind"], "library");
    assert_eq!(v["other_files"][0]["path"], "new/嵌套 A/sample.DLL");
    assert_eq!(v["other_files"][0]["modified_at"], "2023-11-14T22:13:20Z");
    assert_eq!(v["other_files"][1]["bytes"], 35);
    let totals = &v["stats"]["other_types"];
    assert_eq!(totals[0]["bytes"], 90);
    assert_eq!(totals[0]["files"], 2);
    assert_eq!(totals[0]["largest_bytes"], 55);
    assert_eq!(
        totals
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["bytes"].as_u64().unwrap())
            .sum::<u64>(),
        143
    );
    let full = c.json(&["--space"], 0);
    let new = full["space"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == "new")
        .unwrap();
    assert_eq!(&new["other_types"], totals);
    assert_eq!(
        c.json(&["--space", "--top", "0"], 0)["stats"]["other_types"],
        *totals
    );
    assert!(
        c.invoke(&["--space", "--details"], 0)
            .contains("new/嵌套 A/sample.DLL")
    );
    assert_eq!(fs::metadata(dll).unwrap().modified().unwrap(), age);
}

#[test]
fn review_of_locations_follows_space_and_reports_a_real_open_writer() {
    let c = Case::new();
    c.file("tools/extension.vsix", 451);
    c.file("tools/setup.msi", 221);
    c.file("tools/archive.cab", 50);
    let log = c.file("应用/logs/session.log", 326);
    c.file("应用/logs/another.log", 92);
    c.file("project/node_modules/lib.js", 124);
    c.file("project/.env.local", 27);
    c.file("unknown.bin", 35);
    let w = fs::File::options().append(true).open(&log).unwrap();
    let review = c.review("5", 0);
    let space = c.json(&["--space", "--top", "5"], 0);
    let rows = review["checks"]["items"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    for (r, base) in rows.iter().zip(space["space"].as_array().unwrap()) {
        assert_eq!(r["path"], base["path"]);
        assert_eq!(r["logical_bytes"], base["logical_bytes"]);
        assert!(matches!(r["status"].as_str(), Some("hold" | "not_proven")));
    }
    assert_eq!(rows[0]["next_step"], "use_installer");
    assert_eq!(
        rows[1]["probe"]["busy_examples"][0],
        "应用/logs/session.log"
    );
    assert_eq!(rows[1]["probe"]["checked_paths"], 2);
    assert_eq!(rows[1]["probe"]["busy_logical_bytes"], 326);
    assert_eq!(rows[1]["sharing"], "in_use");
    assert_eq!(rows[1]["status"], "hold");
    assert_eq!(rows[1]["next_step"], "wait_for_writer");
    assert_eq!(rows[2]["status"], "hold");
    assert_eq!(rows[3]["sharing"], "no_conflict_observed");
    assert_eq!(rows[3]["status"], "not_proven");
    drop(w);
    let again = c.review("2", 4);
    assert_eq!(again["checks"]["busy_files"], 0);
    assert_eq!(
        again["checks"]["items"][1]["next_step"],
        "check_log_retention"
    );
    assert_eq!(again["checks"]["truncated"], true);
    assert_eq!(fs::metadata(log).unwrap().len(), 326);
    c.review("0", 2);
}

#[test]
fn review_detects_same_length_replacements_at_all_levels() {
    let c = Case::new();
    let file = c.file("set/nested/payload.tmp", 99);
    let stamp = fs::metadata(&file).unwrap().modified().unwrap();
    let snapshot = disk::inventory_with_space(&c.path, Budget::DEEP, 1).unwrap();
    let check = || disk::safety::probe_locations(&c.path, &snapshot, 5);
    assert!(
        disk::safety::probe_locations(&c.path, &snapshot, 0)[0]
            .warnings
            .contains("probe_limit")
    );
    assert!(check()[0].complete());
    fs::rename(&file, c.path.join("saved")).unwrap();
    let f = fs::File::create_new(&file).unwrap();
    f.set_len(99).unwrap();
    f.set_modified(stamp).unwrap();
    drop(f);
    assert!(check()[0].warnings.contains("identity_changed"));
    fs::rename(c.path.join("set"), c.path.join("old")).unwrap();
    fs::create_dir(c.path.join("set")).unwrap();
    assert!(check()[0].warnings.contains("identity_changed"));
    let other = Case::new();
    assert!(
        disk::safety::probe_locations(&other.path, &snapshot, 5)[0]
            .warnings
            .contains("identity_changed")
    );
}

#[test]
fn an_open_writer_does_not_mask_same_length_replacement_of_a_sibling() {
    let c = Case::new();
    let hot = c.file("logs/open.log", 512);
    let other = c.file("logs/nested/other.log", 128);
    let original_time = other.metadata().unwrap().modified().unwrap();
    let initial = disk::inventory_with_space(&c.path, Budget::DEEP, 1).unwrap();
    let _open = fs::File::options().append(true).open(hot).unwrap();
    let inspect = || disk::safety::probe_locations(&c.path, &initial, 5).remove(0);
    let first = inspect();
    assert_eq!(first.busy_files, 1);
    assert!(first.complete());
    assert_eq!(first.busy_logical_bytes, Some(512));
    fs::rename(&other, c.path.join("saved")).unwrap();
    let new = fs::File::create_new(other).unwrap();
    new.set_len(128).unwrap();
    new.set_modified(original_time).unwrap();
    drop(new);
    let current = inspect();
    assert_eq!(current.busy_files, 1);
    assert_eq!(current.sharing(), "in_use");
    assert_eq!(current.busy_logical_bytes, None);
    assert!(current.warnings.contains("identity_changed"));
    assert!(!current.complete());
}

#[test]
fn conflict_size_is_unknown_for_links_and_rechecked_for_busy_root_files() {
    let c = Case::new();
    let f = c.file("active.log", 321);
    let writer = fs::File::options().write(true).open(&f).unwrap();
    let initial = disk::inventory_with_space(&c.path, Budget::DEEP, 1).unwrap();
    let inspect = || disk::safety::probe_locations(&c.path, &initial, 5).remove(0);
    let busy = inspect();
    assert_eq!(busy.checked_paths, 1);
    assert_eq!(busy.busy_logical_bytes, Some(321));
    writer.set_len(322).unwrap();
    let resized = inspect();
    assert_eq!(resized.busy_files, 1);
    assert_eq!(resized.busy_logical_bytes, None);
    assert!(resized.warnings.contains("identity_changed"));
    drop(writer);
    let first = c.file("alias/current.log", 700);
    fs::hard_link(&first, c.path.join("alias/second.log")).unwrap();
    let _open = fs::File::open(&first).unwrap();
    let v = c.review("2", 0);
    let row = &v["checks"]["items"][0];
    assert_eq!(row["path"], "alias");
    assert_eq!(row["logical_bytes"], 700);
    assert_eq!(row["probe"]["busy_files"], 2);
    assert!(row["probe"]["busy_logical_bytes"].is_null());
    assert!(
        row["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("shared_file"))
    );
}

#[test]
fn location_review_flags_named_streams_links_and_substituted_junctions() {
    let c = Case::new();
    let f = c.file("one/sub/first.log", 7);
    fs::write(c.path.join("one/sub/first.log:extra"), "secret marker").unwrap();
    fs::hard_link(&f, c.path.join("one/sub/second.log")).unwrap();
    let v = c.review("1", 0);
    let reasons = &v["checks"]["items"][0]["reasons"];
    for why in ["named_stream", "shared_file"] {
        assert!(reasons.as_array().unwrap().contains(&json!(why)), "{v}");
    }
    let before = disk::inventory_with_space(&c.path, Budget::DEEP, 1).unwrap();
    let original = c.path.join("one/sub");
    let moved = c.path.join("kept");
    fs::rename(&original, &moved).unwrap();
    fs::create_dir(&original).unwrap();
    junction::link(&c.path, &original, &moved);
    let result = disk::safety::probe_locations(&c.path, &before, 5);
    fs::remove_dir(&original).unwrap();
    assert!(result[0].warnings.contains("reparse_skipped"));
    assert_eq!(result[0].checked_paths, 0);
    assert_eq!(
        fs::read(moved.join("first.log:extra")).unwrap(),
        b"secret marker"
    );
}

#[test]
fn installation_and_log_names_are_only_hints_not_candidates() {
    let c = Case::new();
    c.file("batch/id.VSIX", 200);
    c.file("batch/install.msi", 35);
    c.file("batch/files.cab", 10);
    c.file("batch/setup-client.exe", 20);
    c.file("batch/build.log", 5);
    c.file("batch/raw.tmp", 3);
    c.file("batch/no-extension", 2);
    c.file("batch/.env.exe", 1);
    let v = c.json(&["--space", "--top", "1"], 0);
    assert_eq!(v["stats"]["other_hint_bytes"], 270);
    assert_eq!(v["other_bytes"], 275);
    assert_eq!(v["review_bytes"], 0);
    let loc = &v["space"][0];
    assert_eq!(loc["file_count"], 8);
    assert!(loc["modified_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(loc["protected_by_reason"]["environment"], 1);
    assert_eq!(loc["other_types"][0]["kind"], "extension_package");
    assert_eq!(loc["other_types"][1]["kind"], "installer");
    assert_eq!(loc["other_types"][2]["kind"], "setup_program");
    let summary = c.invoke(&["--space"], 0);
    assert!(
        summary.contains("VSIX") && summary.contains("环境配置") && summary.contains("全部保留")
    );
    assert!(!summary.contains(".env.exe"));
}

#[test]
fn other_path_samples_are_bounded_and_ties_are_stable() {
    let c = Case::new();
    for i in (0..156).rev() {
        c.file(&format!("dir-{i:03}/payload.tmp"), 27);
    }
    for _ in 0..3 {
        let result = c.json(&["--space", "--top", "200"], 0);
        let rows = result["other_files"].as_array().unwrap();
        assert_eq!(rows.len(), 128);
        assert_eq!(rows[0]["path"], "dir-000/payload.tmp");
        assert_eq!(rows[127]["path"], "dir-127/payload.tmp");
        assert_eq!(result["stats"]["other_types"][0]["files"], 156);
        assert_eq!(result["review_bytes"], 0);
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

#[test]
fn brief_scan_uses_the_same_totals_and_safety_hints_as_the_desktop() {
    let c = Case::new();
    c.file("项目 A/node_modules/dep/main.js", 12 * MIB);
    c.file("项目 A/src/index.rs", 1024);
    c.file("发布包/archive.zip", 64 * MIB);
    c.file("数据/db.sqlite-wal", 6 * MIB);
    c.file("跟踪/app.log", 3 * MIB);
    c.file("暂存/offline.png", 2 * MIB);
    c.file("extra.txt", 1024);
    let raw = c.invoke(&["--brief"], 0);
    assert!(raw.contains("归属未知") && raw.contains("待复核 76 MiB"));
    assert!(raw.contains("未检查占用") && raw.contains("复核量不等于可释放空间"));
    assert!(raw.contains("保留项目，复核依赖") && raw.contains("保留数据库"));
    assert!(!raw.contains("extra.txt") && !raw.contains("样本's") && !raw.contains(":\\"));
    let rows = taskfoot::disk::inventory_with_space(&c.path, Budget::default(), 5).unwrap();
    let lines = raw.lines().filter(|l| l.contains('「')).collect::<Vec<_>>();
    assert_eq!(lines.len(), 5);
    for (line, row) in lines.iter().zip(&rows.space) {
        assert!(line.contains(taskfoot::desktop::summary(row).label()));
        assert!(line.ends_with(&format!("「{}」", row.path)));
    }
    let by_disk = c.invoke(&["--top", "2", "--by-allocated", "--brief"], 0);
    assert!(by_disk.contains("NTFS 分配量") && by_disk.contains("前 2 处"));
    assert_eq!(by_disk.lines().filter(|l| l.contains('「')).count(), 2);
    let plain = c.invoke(&["--brief", "--space", "--top", "0"], 0);
    assert!(plain.contains("待复核 76 MiB") && !plain.contains('「'));
}

#[test]
fn short_text_is_read_only_preserves_partiality_and_rejects_mixed_output() {
    let c = Case::new();
    let long = format!("{}-样本.db", "X".repeat(156));
    c.file(&long, 16384);
    c.file("other/file", 2);
    let full = c.invoke(&["--brief"], 0);
    assert!(full.find("保留数据库").unwrap() < full.find(&long).unwrap());
    let partial = c.invoke(&["--brief", "--max-entries", "1"], 4);
    assert!(partial.contains("下界") && partial.contains("条目上限") && partial.contains("请保留"));
    assert!(!partial.contains("样本's"));
    assert_eq!(c.json(&["--brief"], 2)["error"], "invalid_arguments");
    let file = c.path.join("should-not-write.html");
    for bad in [
        vec!["--brief", "--details"],
        vec!["--space", "--brief", "--out", file.to_str().unwrap()],
        vec!["--brief", "--brief"],
        vec!["--brief", "--top", "129"],
    ] {
        assert!(c.invoke(&bad, 2).is_empty());
    }
    assert!(!file.exists());
    c.file("bad\u{202e}gnp.exe", 100);
    let partial = c.invoke(&["--brief"], 4);
    assert!(partial.contains("不完整") && !partial.contains("gnp.exe"));
}
