#[path = "support/junction.rs"]
mod junction;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use taskfoot::{
    contracts::*,
    disk::{directory_id, scan},
};
use uuid::Uuid;

const MIB: u64 = 1 << 20;

// Track only names this test created. Never enumerate or recursively delete a
// path during cleanup. A directory junction is unlinked with remove_dir.
struct Tree {
    base: PathBuf,
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Tree {
    fn new() -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        assert!(!target.symlink_metadata().unwrap().file_type().is_symlink());
        directory_id(&target).unwrap();
        let base = target.join(Uuid::new_v4().to_string());
        fs::create_dir(&base).unwrap();
        let mut tree = Self {
            base,
            files: vec![],
            dirs: vec![],
        };
        tree.dir("中文 样本");
        tree
    }
    fn root(&self) -> PathBuf {
        self.base.join("中文 样本")
    }
    fn dir(&mut self, path: &str) -> PathBuf {
        let path = self.base.join(path);
        fs::create_dir(&path).unwrap();
        self.dirs.push(path.clone());
        path
    }
    fn file(&mut self, name: &str, size: u64) -> PathBuf {
        let file = self.root().join(name);
        assert!(file.starts_with(&self.base));
        let mut missing = vec![];
        for dir in file.ancestors().skip(1) {
            if dir.exists() {
                break;
            }
            missing.push(dir);
        }
        for dir in missing.into_iter().rev() {
            fs::create_dir(dir).unwrap();
            self.dirs.push(dir.to_owned());
        }
        File::create_new(&file).unwrap().set_len(size).unwrap();
        self.files.push(file.clone());
        file
    }
    fn scan(&self) -> ScanResult {
        let s = scan(&self.root(), Budget::default()).unwrap();
        assert!(s.balanced());
        s
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        for file in self.files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        let _ = fs::remove_dir(&self.base);
    }
}

#[test]
fn stable_identity_distinguishes_replacement() {
    let mut t = Tree::new();
    let root = t.root();
    let id = directory_id(&root).unwrap();
    assert_eq!(id, directory_id(&root).unwrap());
    let moved = t.base.join("moved");
    fs::rename(&root, &moved).unwrap();
    t.dirs.push(moved.clone());
    fs::create_dir(&root).unwrap();
    assert_eq!(id, directory_id(&moved).unwrap());
    assert_ne!(id, directory_id(&root).unwrap());
}

#[test]
fn a01_threshold_and_relative_paths() {
    let mut t = Tree::new();
    t.file("目录 空格/node_modules/index.js", 8 * MIB);
    t.file("大包.ZIP", 64 * MIB);
    t.file("other", MIB);
    let s = t.scan();
    println!("{}", serde_json::to_string(&s).unwrap());
    assert!(s.complete);
    assert_eq!(s.scope, Scope::ManualRoot);
    assert_eq!(
        (s.logical_bytes, s.review_bytes, s.other_bytes),
        (73 * MIB, 72 * MIB, MIB)
    );
    assert_eq!(s.findings.len(), 2);
    assert_eq!(s.findings[0].path, "大包.ZIP");
    assert_eq!(s.findings[0].kind, Kind::Archive);
    assert_eq!(s.findings[1].path, "目录 空格/node_modules");
    assert!(
        s.findings
            .iter()
            .all(|f| f.modified_at.as_ref().unwrap().ends_with('Z'))
    );
}

#[test]
fn a02_links_and_nested_dependencies() {
    let mut t = Tree::new();
    let first = t.file("node_modules/a/shared", 8 * MIB);
    let second = t.root().join("node_modules/both");
    fs::hard_link(first, &second).unwrap();
    t.files.push(second);
    let outer = t.file("node_modules/a/outside", 3);
    let outside = t.base.join("external");
    fs::hard_link(outer, &outside).unwrap();
    t.files.push(outside);
    t.file("node_modules/a/node_modules/b/src/lib.rs", 5 * MIB);
    t.file("node_modules/a/dep.TGZ", 64 * MIB);
    let s = t.scan();
    println!("{}", serde_json::to_string(&s).unwrap());
    assert!(s.complete);
    assert_eq!(s.protected_bytes, 8 * MIB + 3);
    assert!(s.protections.iter().all(|p| p.reason == "shared_file"));
    assert_eq!(s.logical_bytes, 77 * MIB + 3);
    assert_eq!(s.findings.len(), 1);
    let f = &s.findings[0];
    assert_eq!(f.bytes, 69 * MIB);
    assert_eq!(f.kind, Kind::Dependency);
    assert_eq!(f.path, "node_modules");
}

#[test]
fn a03_project_safety_and_pg_marker_order() {
    let mut t = Tree::new();
    let mut protected = vec![];
    for path in [
        ".git/config",
        "work/.git",
        ".ENV.local",
        "src/node_modules/code.js",
        "local.rs",
        "outputs/node_modules/doc",
        "node_modules/a/.env",
        "node_modules/a/cache.db",
        "node_modules/a/data.DB-journal",
        "node_modules/a/foo.SQLite3",
        "node_modules/a/tmp-wal",
        "node_modules/a/tmp-shm",
        "node_modules/a/disk.VHDX",
        "pg/aaa/node_modules/a",
        "pg/PG_VERSION",
        "Docker/volumes/node_modules/v",
        "Docker/wsl/node_modules/blob",
        "node_modules/a/.git/objects/1",
    ] {
        let f = t.file(path, 0);
        fs::write(&f, b"sentinel").unwrap();
        protected.push((f.clone(), f.metadata().unwrap().modified().unwrap()));
    }
    t.file("node_modules/a/src/main.rs", 7);
    t.file("outputs/winner.tar.gz", 64 * MIB);
    t.file("pg/earlier.zip", 64 * MIB);
    let s = t.scan();
    assert!(s.complete);
    assert!(s.warnings.iter().any(|w| w == "project_detected"));
    assert_eq!(s.findings.len(), 1);
    assert_eq!(s.review_bytes, 7);
    assert_eq!(s.protected_bytes, protected.len() as u64 * 8 + 128 * MIB);
    for (f, modified) in protected {
        assert_eq!(fs::read(&f).unwrap(), b"sentinel");
        assert_eq!(f.metadata().unwrap().modified().unwrap(), modified);
    }
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("sentinel") && !json.contains(".ENV.local"));
    assert!(!json.contains("中文 样本"));
    let sub = scan(&t.root().join("outputs/node_modules"), Budget::default()).unwrap();
    assert_eq!(sub.review_bytes, 0);
    assert_eq!(sub.protected_bytes, 8);
}

#[test]
fn metadata_works_with_exclusive_data_handle() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut t = Tree::new();
    let path = t.file("node_modules/blob", 4321);
    let _exclusive = File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert!(File::open(&path).is_err());
    let s = t.scan();
    assert!(s.complete);
    assert_eq!(s.review_bytes, 4321);
}

#[test]
fn a08_metadata_access_denied_is_partial() {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{Authorization::*, DACL_SECURITY_INFORMATION, SetFileSecurityW},
    };
    let mut t = Tree::new();
    let file = t.file("node_modules/blocked", 123);
    t.file("node_modules/ok", 7);
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // Deny FILE_READ_ATTRIBUTES and SYNCHRONIZE on this new file. Its owner
    // can still unlink it. No inherited directory ACL or global policy changes.
    let sddl: Vec<u16> = "D:(D;;0x100080;;;WD)(A;;FA;;;OW)\0"
        .encode_utf16()
        .collect();
    let mut descriptor = ptr::null_mut();
    unsafe {
        assert_ne!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut()
            ),
            0
        );
        let ok = SetFileSecurityW(name.as_ptr(), DACL_SECURITY_INFORMATION, descriptor);
        LocalFree(descriptor);
        assert_ne!(ok, 0);
    }
    let s = t.scan();
    println!("{}", serde_json::to_string(&s).unwrap());
    assert!(!s.complete);
    assert_eq!((s.skipped_entries, s.logical_bytes), (1, 7));
    assert!(s.warnings.iter().any(|w| w == "permission_denied"));
    // The grouped CLI must keep the readable candidate and annotate the
    // affected group, even when the inaccessible entry has no file identity.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_taskfoot"))
        .args(["scan", "--deep", "--json", "--root"])
        .arg(t.root())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["stats"]["skipped_by_reason"]["permission_denied"], 1);
    assert_eq!(json["review_groups"][0]["review_bytes"], 7);
    assert_eq!(json["review_groups"][0]["skipped_entries"], 1);
    assert_eq!(
        json["review_groups"][0]["warnings"],
        serde_json::json!(["permission_denied"])
    );
}

#[test]
fn a08_budget_applies_to_entries_and_time() {
    use std::time::Duration;
    let mut t = Tree::new();
    for i in 0..6 {
        t.file(&format!("file-{i}"), 5);
    }
    let s = scan(
        &t.root(),
        Budget {
            max_entries: 3,
            ..Budget::default()
        },
    )
    .unwrap();
    assert!(s.balanced() && !s.complete);
    assert_eq!(s.logical_bytes, 15);
    assert!(s.warnings.iter().any(|w| w == "scan_limit"));
    assert!(s.warnings.iter().any(|w| w == "entry_limit"));
    let s = scan(
        &t.root(),
        Budget {
            max_duration: Duration::ZERO,
            ..Budget::default()
        },
    )
    .unwrap();
    assert!(s.balanced() && !s.complete);
    assert_eq!(s.logical_bytes, 0);
    assert!(s.warnings.iter().any(|w| w == "time_limit"));
    assert!(
        scan(
            &t.root(),
            Budget {
                max_entries: 6,
                ..Budget::default()
            }
        )
        .unwrap()
        .complete
    );
}

#[test]
fn rejects_ambiguous_roots_and_streams() {
    let mut t = Tree::new();
    let file = t.file("ordinary", 1);
    for root in [
        t.root().join(".."),
        t.root().join("ordinary:ads"),
        t.root().join("NUL.txt"),
        file,
        t.root().join("absent"),
        PathBuf::from(r"\\host.invalid\share\foo"),
        PathBuf::from(r"\\?\C:\device"),
        PathBuf::from(r"\\.\pipe\device"),
        PathBuf::from(r"D:relative"),
        PathBuf::new(),
    ] {
        assert!(directory_id(&root).is_err());
        assert!(scan(&root, Budget::default()).is_err());
    }
}

#[test]
fn junction_cannot_escape_or_be_a_root_ancestor() {
    let mut t = Tree::new();
    let outside = t.dir("outside");
    t.dir("outside/child");
    let sentinel = outside.join("child/archive.zip");
    File::create_new(&sentinel)
        .unwrap()
        .set_len(64 * MIB)
        .unwrap();
    t.files.push(sentinel);
    t.file("inside", 9);
    let junction = t.dir("中文 样本/link");
    junction::link(&t.base, &junction, &outside);
    let s = t.scan();
    println!("{}", serde_json::to_string(&s).unwrap());
    assert!(!s.complete);
    assert_eq!((s.skipped_entries, s.logical_bytes), (1, 9));
    assert_eq!(s.warnings, ["reparse_skipped"]);
    for p in [&junction, &junction.join("child")] {
        assert!(directory_id(p).is_err());
        assert!(scan(p, Budget::default()).is_err());
    }
}

#[test]
fn archive_suffix_threshold_and_nested_latest_time() {
    use std::time::{Duration, UNIX_EPOCH};
    let mut t = Tree::new();
    t.file("below.tar.gz", 64 * MIB - 1);
    t.file("false.tgz.tmp", 64 * MIB);
    for name in ["a.tar", "b.TAR.GZ", "c.tgz", "d.zip"] {
        t.file(name, 64 * MIB);
    }
    for (name, seconds) in [
        ("NODE_MODULES/a.js", 123),
        ("NODE_MODULES/node_modules/b.js", 321),
        ("NODE_MODULES/private.db", 456),
    ] {
        let f = t.file(name, 1);
        File::options()
            .write(true)
            .open(f)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }
    let s = t.scan();
    assert!(s.complete);
    assert_eq!(s.other_bytes, 128 * MIB - 1);
    assert_eq!(s.review_bytes, 256 * MIB + 2);
    assert_eq!(s.findings.len(), 5);
    let dependency = s.findings.last().unwrap();
    assert_eq!(dependency.path, "NODE_MODULES");
    assert_eq!(
        dependency.modified_at.as_deref(),
        Some("1970-01-01T00:05:21Z")
    );
}

#[test]
fn listing_spans_pages_and_truncation_does_not_expose_candidates() {
    let mut t = Tree::new();
    for i in 0..301 {
        t.file(&format!("node_modules/file-{i:03}"), 1);
    }
    let s = t.scan();
    assert!(s.complete);
    assert_eq!(s.review_bytes, 301);
    let s = scan(
        &t.root(),
        Budget {
            max_entries: 201,
            ..Budget::default()
        },
    )
    .unwrap();
    assert!(!s.complete && s.balanced());
    assert_eq!((s.logical_bytes, s.protected_bytes), (200, 200));
    assert_eq!(s.protections[0].reason, "incomplete_tree");
    assert!(s.findings.is_empty());
}

#[test]
fn unchanged_empty_root_and_relative_root() {
    let t = Tree::new();
    let s = t.scan();
    assert!(s.complete);
    assert_eq!(s.logical_bytes, 0);
    let relative = t
        .root()
        .strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap()
        .to_owned();
    assert_eq!(
        directory_id(&relative).unwrap(),
        directory_id(&t.root()).unwrap()
    );
}

#[test]
fn overview_keeps_allocations_protection_and_shared_identity_without_review_lists() {
    use taskfoot::disk::{Progress, interactive, overview};
    let mut tree = Tree::new();
    let first = tree.file("a/node_modules/pkg/file.js", 8 * MIB);
    tree.file("a/node_modules/pkg/nested/node_modules/pkg/lib.js", 33);
    tree.file("b/outputs/only.zip", 64 * MIB);
    tree.file("b/node_modules/pkg/test.db", 17);
    tree.file("b/node_modules/pkg/.env", 0);
    tree.file("b/archive.zip", 64 * MIB);
    tree.file("c/node_modules/alt.js", 7);
    tree.file("d/one.db", 14);
    tree.file("e/one.db", 10);
    let linked = tree.root().join("c/copy");
    fs::hard_link(first, &linked).unwrap();
    tree.files.push(linked);
    let root = tree.root();
    let full = interactive(&root, &Progress::default()).unwrap();
    let light = overview(&root, &Progress::default()).unwrap();
    assert!(light.complete);
    assert_eq!(light.root_id, full.root_id);
    assert_eq!(light.allocated_bytes, full.stats.allocated_bytes);
    assert_eq!(light.entries_seen, full.stats.entries_seen);
    assert_eq!(light.location_count, full.space.len());
    assert_eq!(light.space.len(), full.space.len());
    for (a, b) in light.space.iter().zip(&full.space) {
        assert_eq!((&a.path, a.identity), (&b.path, b.identity));
        assert_eq!(
            (a.logical_bytes(), a.allocated_bytes, a.file_count),
            (b.logical_bytes(), b.allocated_bytes, b.file_count)
        );
        assert_eq!(
            (a.dependency_bytes, a.archive_bytes, a.protected_bytes()),
            (b.dependency_bytes, b.archive_bytes, b.protected_bytes())
        );
        assert_eq!(a.protected_by_reason, b.protected_by_reason);
        assert_eq!(a.warnings, b.warnings);
        assert_eq!(a.metadata_stamp(), b.metadata_stamp());
    }
    assert_eq!(
        light
            .space
            .iter()
            .map(|row| row.dependency_bytes)
            .sum::<u64>(),
        40
    );
    assert_eq!(
        light.space.iter().map(|row| row.archive_bytes).sum::<u64>(),
        64 * MIB
    );
    assert_eq!(
        light
            .space
            .iter()
            .map(|row| row.protected_bytes())
            .sum::<u64>(),
        72 * MIB + 41
    );
}

#[test]
fn overview_caps_the_list_rechecks_the_item_and_honours_stop() {
    use taskfoot::disk::{Progress, overview};
    let mut t = Tree::new();
    for i in 0..147 {
        t.file(&format!("data-{i:03}.log"), 400 + i);
    }
    let root = t.root();
    let light = overview(&root, &Progress::default()).unwrap();
    assert!(light.complete);
    assert_eq!((light.location_count, light.space.len()), (147, 128));
    assert!(
        light
            .space
            .windows(2)
            .all(|pair| pair[0].allocated_bytes >= pair[1].allocated_bytes)
    );
    assert!(light.locate(&root, 128).is_err());
    let original = light.locate(&root, 0).unwrap().path().to_owned();
    let moved = root.join("preserved.dat");
    fs::rename(&original, &moved).unwrap();
    t.files.push(moved);
    File::create_new(original).unwrap();
    assert!(light.locate(&root, 0).is_err());
    let stop = Progress::default();
    stop.cancel();
    assert!(matches!(overview(&root,&stop),Err(e) if e.kind()==std::io::ErrorKind::Interrupted));
}
