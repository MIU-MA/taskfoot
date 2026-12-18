#![cfg(windows)]
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use taskfoot::{
    contracts::DirectoryId,
    disk::{self, Progress, lockers, selection},
};
use uuid::Uuid;
struct Fixture(PathBuf, DirectoryId);
impl Fixture {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        disk::directory_id(&root).unwrap();
        let path = root.join(format!("workbench-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let id = disk::directory_id(&path).unwrap();
        Self(path, id)
    }
    fn file(&self, name: &str, n: usize) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(&path)
            .unwrap()
            .set_len(n as u64)
            .unwrap();
        path
    }
    fn view(&self) -> disk::Inventory {
        disk::interactive(&self.0, &Progress::default()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if disk::directory_id(&self.0).ok() == Some(self.1) {
            fs::remove_dir_all(&self.0).unwrap()
        }
    }
}

#[test]
fn restart_manager_identifies_lock_holder_and_releases_session() {
    let dir = Fixture::new();
    let file = dir.file("锁 定/work.tmp", 1200);
    let v = dir.view();
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(file)
        .unwrap();
    let busy = lockers::inspect(&dir.0, &v, 0, &Progress::default()).unwrap();
    assert_eq!(busy.busy, 1, "{busy:?}");
    assert_eq!(busy.files, ["锁 定/work.tmp"]);
    assert!(
        busy.apps
            .iter()
            .any(|app| app.pid == std::process::id() && !app.name.is_empty()),
        "{busy:?}"
    );
    drop(guard);
    let quiet = lockers::inspect(&dir.0, &v, 0, &Progress::default()).unwrap();
    assert_eq!(quiet.busy, 0);
    assert!(quiet.apps.is_empty() && quiet.exact);
}
#[test]
fn metadata_only_ecosystems_rankings_and_locks_share_one_scan() {
    let tree = Fixture::new();
    for (name, n) in [
        ("rust/target/deps/x.bin", 2048),
        ("front/node_modules/pkg/file.js", 17),
        ("front/node_modules/a/test.db", 25),
        (".venv/Scripts/x", 15),
        ("pkg/__pycache__/code.cpython-313.pyc", 28),
        ("branch/.git", 4),
        ("branch/index.rs", 5),
        ("credentials.json", 4096),
    ] {
        tree.file(name, n);
    }
    let duplicate = tree.file("a", 5200);
    fs::hard_link(&duplicate, tree.0.join("b")).unwrap();
    for i in 1..=70 {
        tree.file(&format!("test/{i}.txt"), i);
    }
    let v = tree.view();
    let e = &v.insights.ecosystems;
    assert!(v.scan.complete);
    for (kind, n) in [
        ("rust", 2048),
        ("node", 42),
        ("venv", 15),
        ("pycache", 28),
        ("worktrees", 9),
    ] {
        assert_eq!(e[kind].logical, n, "{kind}")
    }
    assert_eq!(e["node"].protected, 25);
    let list = &v.insights.by_size;
    assert_eq!(list.len(), 50);
    assert_eq!(list[0].logical_bytes, 2048);
    assert_eq!(list[1].logical_bytes, 70);
    assert!(list.iter().all(|f| f.logical_bytes <= 2048));
    for row in &v.space {
        assert_eq!(row.parts.iter().sum::<u64>(), row.allocated_bytes.unwrap());
        assert!(selection::restriction(row).is_some());
    }
    assert!(selection::ranked(&tree.0, &v, &list[0]).is_ok());
    fs::rename(tree.0.join("rust"), tree.0.join("original")).unwrap();
    tree.file("rust/target/deps/x.bin", 2048);
    assert!(selection::ranked(&tree.0, &v, &list[0]).is_err());
    let saved = v.space.iter().position(|row| row.path == "rust").unwrap();
    assert!(selection::selected(&tree.0, &v, saved).is_err());
}

#[test]
fn project_and_user_files_cannot_be_recycled_by_a_manual_scan() {
    let tree = Fixture::new();
    tree.file("notes.txt", 1);
    tree.file("app/.env", 3);
    tree.file("tmp/keep.db", 4);
    tree.file("tmp/one.tmp", 4);
    tree.file("plain.log", 9);
    tree.file("Cargo.toml", 5);
    let v = tree.view();
    assert!(selection::scope_block(&tree.0).is_some());
    for i in 0..v.space.len() {
        assert!(selection::for_recycle(&tree.0, &v, i, &Progress::default()).is_err())
    }
    assert_eq!(fs::metadata(tree.0.join("plain.log")).unwrap().len(), 9);
}

#[test]
fn historical_folder_does_not_accept_a_replacement_with_the_same_name() {
    let tree = Fixture::new();
    let first = tree.0.join("tmp");
    fs::create_dir(&first).unwrap();
    let id = disk::directory_id(&first).unwrap();
    let pinned = selection::directory(&first, id).unwrap();
    assert_eq!(pinned.path(), first);
    drop(pinned);
    fs::rename(&first, tree.0.join("renamed")).unwrap();
    assert!(selection::directory(&first, id).is_err());
    fs::create_dir(&first).unwrap();
    assert!(selection::directory(&first, id).is_err());
}

#[test]
fn database_wal_files_and_manifests_are_not_disposable_logs() {
    let t = Fixture::new();
    let mut expected = 0u64;
    for (path, len) in [
        ("plain/000123.LOG", 5),
        ("roll/user.wal.log", 8),
        ("database/user.db.log", 3),
        ("IndexedDB/app.log", 7),
        ("web/foo.indexeddb.leveldb/session.tmp", 11),
        ("leveldb/data.tmp", 2),
        ("db/CURRENT", 1),
        ("db/MANIFEST-000002", 2),
        ("db/archive/copy.log", 41),
        ("embedded/node_modules/pkg/CURRENT", 1),
        ("embedded/node_modules/pkg/LOCK", 1),
        ("embedded/node_modules/pkg/build.tmp", 100),
        ("other/000006.ldb", 17),
        ("binary/state.sst", 4),
    ] {
        expected += len as u64;
        t.file(path, len);
    }
    let visible = t.file("ordinary/build.log", 26);
    let v = t.view();
    assert!(v.scan.complete);
    assert_eq!(v.scan.protected_bytes, expected);
    assert_eq!(v.scan.logical_bytes, expected + 26);
    assert_eq!(v.scan.review_bytes, 0);
    assert_eq!(v.insights.by_size.len(), 1);
    assert_eq!(v.insights.by_size[0].path, "ordinary/build.log");
    for row in &v.space {
        assert_eq!(
            selection::restriction(row).is_some(),
            row.path != "ordinary",
            "{}",
            row.path
        );
    }
    assert_eq!(fs::metadata(visible).unwrap().len(), 26);
}
