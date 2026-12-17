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
fn prisma_windows_engines_allow_only_exact_names_and_ordered_suffixes() {
    let tree = Tree::new();
    let revision = tree
        .tmp()
        .join("x/node_modules/.cache/prisma/master")
        .join("a".repeat(40));
    let engine = revision.join("windows");
    fs::create_dir_all(&engine).unwrap();
    let names = [
        "query-engine.exe",
        "query-engine.exe.gz",
        "schema-engine.exe",
        "schema-engine.exe.gz.sha256",
        "query_engine.dll.node",
        "libquery_engine.dll.node",
        "query_engine.dll.node.sha256",
        "prisma-fmt.exe",
        "migration-engine.exe",
    ];
    for name in names {
        fs::write(engine.join(name), b"stub").unwrap();
    }
    let (review, proofs) = tree.inspect();
    let seal = proofs
        .iter()
        .find(|s| s.kind == "prisma")
        .unwrap_or_else(|| panic!("{review:?}"));
    assert_eq!(seal.files, names.len());
    assert_eq!(seal.bytes, 4 * names.len() as u64);
    let tmp = disk::directory_id(&tree.tmp()).unwrap();
    let run = Uuid::new_v4();
    let hold = |action| safety::apply(&tree.0, tmp, run, seal, action);
    assert_eq!(hold(Intent::Hold), Ok("isolated"));
    assert_eq!(hold(Intent::Restore), Ok("restored"));
    for name in [
        "custom.exe",
        "custom.dll.node",
        "query-engine.dll",
        "query_engine.exe",
        "query-engine.exe.gz.gz",
        "schema-engine.exe.sha256.gz",
        "query-engine.exe.bak",
        "prisma-fmt.exe.exe",
        "query_engine.dll.node.exe",
    ] {
        let path = engine.join(name);
        fs::write(&path, b"keep").unwrap();
        assert_eq!(hold(Intent::Hold), Err("unexpected_entry"), "{name}");
        assert!(
            !tree.inspect().1.iter().any(|s| s.kind == "prisma"),
            "{name}"
        );
        fs::rename(path, tree.0.join(name)).unwrap();
    }
    let foreign = revision.join("linux-musl");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("schema-engine.exe"), b"keep").unwrap();
    assert_eq!(hold(Intent::Hold), Err("unexpected_entry"));
}

#[test]
fn prisma_windows_checksums_are_not_an_engine() {
    let tree = Tree::new();
    let engine = tree
        .tmp()
        .join("x/node_modules/.cache/prisma/master")
        .join("b".repeat(40))
        .join("windows");
    fs::create_dir_all(&engine).unwrap();
    fs::write(engine.join("query-engine.exe.gz.sha256"), b"hash").unwrap();
    let eligible = || tree.inspect().1.iter().any(|s| s.kind == "prisma");
    assert!(!eligible());
    fs::write(engine.join("query-engine.exe.gz"), b"compressed").unwrap();
    assert!(eligible());
}

#[test]
fn vite_companion_assets_require_a_bundle_and_never_override_protections() {
    let tree = Tree::new();
    for name in [
        "chunk-A.css",
        "chunk-A.css.map",
        "chunk-A.wasm",
        "chunk-A.cjs",
    ] {
        fs::write(tree.cache().join(name), b"asset").unwrap();
    }
    let (review, proofs) = tree.inspect();
    assert_eq!(proofs.len(), 1, "{review:?}");
    assert_eq!(proofs[0].files, 6);
    for name in [
        ".env.css",
        "data.sqlite.cjs",
        "main.db-wal.wasm",
        "custom.exe",
        "unique.wasm",
        "notes.cjs",
        "handmade.css",
    ] {
        let path = tree.cache().join(name);
        fs::write(&path, b"keep").unwrap();
        assert!(tree.inspect().1.is_empty(), "{name}");
        fs::rename(path, tree.0.join(name)).unwrap();
    }
    fs::create_dir(tree.cache().join("nested.css")).unwrap();
    assert!(tree.inspect().1.is_empty());
    fs::rename(tree.cache().join("nested.css"), tree.0.join("nested")).unwrap();
    fs::rename(tree.cache().join("chunk-A.js"), tree.0.join("bundle")).unwrap();
    assert!(tree.inspect().1.is_empty());
}

#[test]
fn a_protection_does_not_hide_a_real_size_change_in_the_dependency_tree() {
    let tree = Tree::new();
    let root = tree.tmp().join("x/node_modules");
    fs::write(root.join("keep.db"), b"keep").unwrap();
    for path in [&root, &tree.tmp()] {
        let scan = disk::scan(path, Budget::default()).unwrap();
        let changed = root.join("new.js");
        fs::write(&changed, b"new").unwrap();
        let (review, _) = safety::inspect(path, &scan, 10);
        assert_eq!(review.items[0].sharing, "identity_changed");
        fs::rename(changed, tree.0.join(Uuid::new_v4().to_string())).unwrap();
    }
}

#[test]
fn dependency_review_counts_only_protections_below_that_exact_directory() {
    let tree = Tree::new();
    let siblings = tree.tmp().join("x");
    for name in ["node_modules", "node_modules-old", "node_modules_extra"] {
        let pkg = siblings.join(name).join("pkg");
        fs::create_dir_all(&pkg).unwrap();
        fs::write(pkg.join("keep.db"), b"db").unwrap();
        fs::write(pkg.join(".env.local"), b"secret").unwrap();
    }
    fs::write(siblings.join("node_modules/keep.db"), b"db").unwrap();
    let (review, _) = tree.inspect();
    let item = &review.items[0];
    assert_eq!(item.path, "x/node_modules");
    assert_eq!(item.sharing, "no_conflict_observed");
    assert_eq!(item.bytes, Some(11));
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
