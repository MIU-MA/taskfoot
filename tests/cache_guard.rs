use std::{
    fs,
    path::{Path, PathBuf},
};
use taskfoot::{
    contracts::{Budget, DirectoryId},
    disk::{
        self,
        safety::{self, Intent},
    },
};
use uuid::Uuid;

struct Tree(PathBuf, DirectoryId);
impl Tree {
    fn new() -> Self {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        disk::directory_id(&base).unwrap();
        let root = base.join(Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let tree = Self(root.clone(), disk::directory_id(&root).unwrap());
        fs::create_dir_all(tree.cache()).unwrap();
        fs::write(tree.cache().join("_metadata.json"), b"{}").unwrap();
        fs::write(tree.cache().join("chunk-A.js"), b"synthetic").unwrap();
        tree
    }
    fn cache(&self) -> PathBuf {
        self.0.join("tmp/x/node_modules/.vite/deps")
    }
    fn tmp(&self) -> PathBuf {
        self.0.join("tmp")
    }
    fn inspect(&self) -> (safety::Review, Vec<safety::Seal>) {
        let mut result = disk::scan(&self.tmp(), Budget::default()).unwrap();
        result.scope = taskfoot::contracts::Scope::RunTemp;
        safety::inspect(&self.tmp(), &result, 10)
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        if disk::directory_id(&self.0).is_ok_and(|id| id == self.1) {
            fs::remove_dir_all(&self.0).unwrap()
        }
    }
}

#[test]
fn atomic_roundtrip_refuses_busy_or_replaced_caches() {
    let tree = Tree::new();
    let (review, proofs) = tree.inspect();
    assert_eq!(proofs.len(), 1, "{review:?}");
    let seal = &proofs[0];
    let id = Uuid::new_v4();
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let apply = |intent| safety::apply(&tree.0, tmp, id, seal, intent);
    assert_eq!(apply(Intent::Preview), Ok("eligible"));
    let lock = fs::File::open(tree.cache().join("chunk-A.js")).unwrap();
    assert_eq!(apply(Intent::Hold), Err("in_use"));
    assert_eq!(tree.inspect().0.items[0].sharing, "in_use");
    drop(lock);
    assert_eq!(apply(Intent::Hold), Ok("isolated"));
    assert!(!tree.cache().exists());
    assert_eq!(apply(Intent::Preview), Ok("isolated"));
    fs::create_dir(tree.cache()).unwrap();
    assert!(apply(Intent::Restore).is_err());
    fs::rename(tree.cache(), tree.0.join("replaced")).unwrap();
    assert_eq!(apply(Intent::Restore), Ok("restored"));
    assert_eq!(
        fs::read(tree.cache().join("chunk-A.js")).unwrap(),
        b"synthetic"
    );
    fs::rename(tree.cache().join("chunk-A.js"), tree.0.join("original")).unwrap();
    fs::write(tree.cache().join("chunk-A.js"), b"synthetic").unwrap();
    assert_eq!(apply(Intent::Hold), Err("identity_changed"));
}

#[test]
fn new_ancestor_markers_including_empty_git_block_a_stored_receipt() {
    let tree = Tree::new();
    let seal = &tree.inspect().1[0];
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let run = Uuid::new_v4();
    let hold = || safety::apply(&tree.0, tmp, run, seal, Intent::Hold);
    fs::create_dir(tree.tmp().join("x/.git")).unwrap();
    assert_eq!(hold(), Err("review_changed"));
    let (review, fresh) = tree.inspect();
    assert!(
        fresh.is_empty(),
        "an empty repository marker must prevent a receipt"
    );
    assert!(
        review
            .items
            .iter()
            .any(|row| row.sharing == "review_changed")
    );
    fs::rename(tree.tmp().join("x/.git"), tree.0.join("hidden")).unwrap();
    fs::write(tree.tmp().join("PG_VERSION"), b"16").unwrap();
    assert_eq!(hold(), Err("review_changed"));
    assert!(tree.cache().exists());
}

#[test]
fn read_only_artifact_stays_put_and_cannot_issue_a_new_receipt() {
    let tree = Tree::new();
    let seal = &tree.inspect().1[0];
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let run = Uuid::new_v4();
    let file = tree.cache().join("chunk-A.js");
    let original = fs::metadata(&file).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&file, locked).unwrap();
    let result = safety::apply(&tree.0, tmp, run, seal, Intent::Hold);
    let (review, proofs) = tree.inspect();
    fs::set_permissions(&file, original).unwrap();
    assert_eq!(result, Err("special_attributes"));
    assert!(proofs.is_empty());
    assert!(
        review
            .items
            .iter()
            .any(|r| r.sharing == "special_attributes")
    );
    assert_eq!(fs::read(file).unwrap(), b"synthetic");
}

#[test]
fn metadata_or_bundle_alone_never_enables_vite_isolation() {
    let tree = Tree::new();
    let bundle = tree.cache().join("chunk-A.js");
    fs::rename(&bundle, tree.0.join("bundle")).unwrap();
    assert!(tree.inspect().1.is_empty());
    fs::rename(tree.0.join("bundle"), &bundle).unwrap();
    fs::write(tree.cache().join("_metadata.json"), b"").unwrap();
    assert!(tree.inspect().1.is_empty());
    assert_eq!(fs::read(bundle).unwrap(), b"synthetic");
}

#[test]
fn prisma_requires_known_layout_and_an_engine() {
    let tree = Tree::new();
    let root = tree.tmp().join("x/node_modules/.cache/prisma");
    let engine = root.join("master").join("a".repeat(40)).join("windows");
    fs::create_dir_all(&engine).unwrap();
    fs::write(engine.join("query-engine.sha256"), b"hash").unwrap();
    assert_eq!(tree.inspect().1.len(), 1);
    fs::write(engine.join("query-engine"), b"engine").unwrap();
    let proofs = tree.inspect().1;
    let item = proofs.iter().find(|s| s.kind == "prisma").unwrap();
    assert_eq!(item.bytes, 10);
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let run = Uuid::new_v4();
    let attempt = |action| safety::apply(&tree.0, tmp, run, item, action);
    assert_eq!(attempt(Intent::Hold), Ok("isolated"));
    assert!(!root.exists());
    assert_eq!(attempt(Intent::Restore), Ok("restored"));
    assert_eq!(fs::read(engine.join("query-engine")).unwrap(), b"engine");
    fs::write(engine.join("notes.txt"), b"keep").unwrap();
    assert_eq!(attempt(Intent::Hold), Err("unexpected_entry"));
    assert_eq!(tree.inspect().1.len(), 1);
}

#[test]
fn named_ntfs_streams_on_files_and_directories_are_never_isolated() {
    for suffix in ["chunk-A.js:fixture", ":fixture"] {
        let tree = Tree::new();
        let stream = if suffix.starts_with(':') {
            let mut path = tree.cache().into_os_string();
            path.push(suffix);
            PathBuf::from(path)
        } else {
            tree.cache().join(suffix)
        };
        fs::write(&stream, b"private fixture").unwrap();
        let (review, proofs) = tree.inspect();
        assert!(
            proofs.is_empty(),
            "cache with a named stream must be retained"
        );
        assert!(
            review.items.iter().any(|row| row.sharing == "named_stream"),
            "{review:?}"
        );
        assert_eq!(fs::read(stream).unwrap(), b"private fixture");
    }
}

#[test]
fn a_named_stream_added_after_preview_invalidates_the_hold() {
    let tree = Tree::new();
    let seal = &tree.inspect().1[0];
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let run = Uuid::new_v4();
    let apply = |intent| safety::apply(&tree.0, tmp, run, seal, intent);
    assert_eq!(apply(Intent::Preview), Ok("eligible"));
    let path = tree.cache().join("chunk-A.js:fixture");
    fs::write(&path, b"changed").unwrap();
    assert_eq!(apply(Intent::Hold), Err("named_stream"));
    assert_eq!(fs::read(path).unwrap(), b"changed");
}

#[test]
fn hold_unknown_contents_and_shared_files() {
    let tree = Tree::new();
    for name in [".env.js", "notes.sqlite.js", "data.db-wal.js"] {
        fs::write(tree.cache().join(name), b"sensitive").unwrap();
        assert!(tree.inspect().1.is_empty());
        fs::rename(tree.cache().join(name), tree.0.join(name)).unwrap();
    }
    fs::write(tree.cache().join("local.sqlite"), b"db").unwrap();
    assert!(tree.inspect().1.is_empty());
    fs::rename(tree.cache().join("local.sqlite"), tree.0.join("source")).unwrap();
    fs::hard_link(tree.0.join("source"), tree.cache().join("copy.js")).unwrap();
    assert!(tree.inspect().1.is_empty());
    let (review, _) = tree.inspect();
    assert!(review.items.iter().any(|row| row.sharing == "shared_file"));
}
