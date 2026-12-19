#![cfg(windows)]
// Only synthetic fixtures. No webview, real history or system recycle bin.
use std::{
    env, fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use taskfoot::disk::{
    self, Progress,
    review::{self, Product},
};
use uuid::Uuid;
#[path = "support/junction.rs"]
mod junction;

fn sandbox(name: &str, body: impl FnOnce(&Path)) {
    if let Some(key) = env::var_os("TASKFOOT_REVIEW_FIXTURE") {
        let id = Uuid::parse_str(key.to_str().unwrap()).unwrap();
        let base = env::temp_dir().join(format!("review-{id}"));
        disk::directory_id(&base).unwrap();
        assert_eq!(
            PathBuf::from(env::var_os("LOCALAPPDATA").unwrap()),
            base.join("state")
        );
        let root = base.join("sample");
        fs::create_dir(&root).unwrap();
        disk::directory_id(&root).unwrap();
        body(&root);
        return;
    }
    let dir = env::temp_dir();
    disk::directory_id(&dir).unwrap();
    let key = Uuid::new_v4();
    let base = dir.join(format!("review-{key}"));
    fs::create_dir(&base).unwrap();
    let identity = disk::directory_id(&base).unwrap();
    let state = base.join("state");
    fs::create_dir(&state).unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("TASKFOOT_REVIEW_FIXTURE", key.to_string())
        .env("LOCALAPPDATA", &state)
        .output()
        .unwrap();
    assert_eq!(disk::directory_id(&base).unwrap(), identity);
    fs::remove_dir_all(&base).unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn modules(base: &Path) -> PathBuf {
    let path = base.join("node_modules/pkg");
    fs::create_dir_all(&path).unwrap();
    fs::write(
        base.join("package.json"),
        br#"{"dependencies":{"pkg":"1.0.0"}}"#,
    )
    .unwrap();
    fs::write(base.join("package-lock.json"), br#"{"lockfileVersion":3}"#).unwrap();
    fs::write(
        path.join("package.json"),
        br#"{"name":"pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(path.join("index.js"), b"sample").unwrap();
    base.join("node_modules")
}
fn products(root: &Path) -> Vec<Product> {
    let p = Progress::default();
    let mut v = disk::interactive(root, &p).unwrap();
    v.insights.products.describe(root, v.root_id, &p);
    v.insights.products.items
}
fn assess(item: &Product, root: &Path, commit: bool) -> review::Assessment {
    item.assess(
        root,
        disk::directory_id(root).unwrap(),
        &Progress::default(),
        commit,
    )
    .unwrap()
}

#[test]
fn reversible_move_never_overwrites_new_install() {
    sandbox("reversible_move_never_overwrites_new_install", |root| {
        let project = root.join("任务 A");
        let deps = modules(&project);
        let id = disk::directory_id(&deps).unwrap();
        let p = Progress::default();
        let items = products(root);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        let preview = assess(item, root, false);
        assert_eq!(preview.block, None, "{preview:?}");
        assert_eq!(preview.holders.checked, 2);
        assert!(deps.exists() && review::held_items().0.is_empty());
        assert!(assess(item, root, true).isolated);
        assert!(!deps.exists() && project.join("package.json").is_file());
        let (items, n) = review::held_items();
        assert_eq!((items.len(), n), (1, 0));
        let entry = &items[0];
        assert_eq!(entry.origin.as_ref(), Some(&deps));
        let local = fs::read_to_string(entry.path.with_file_name("recovery.json")).unwrap();
        assert!(!local.contains("任务 A") && !local.contains("index.js"));
        let approved = review::manage_held(entry.id, true, None, &p).unwrap().seal;
        let restore = || review::manage_held(entry.id, true, Some(&approved), &p);
        assert!(review::manage_held(entry.id, false, Some(&approved), &p).is_err());
        fs::create_dir(&deps).unwrap();
        fs::write(deps.join("fresh"), b"keep").unwrap();
        assert!(restore().is_err());
        assert_eq!(fs::read(deps.join("fresh")).unwrap(), b"keep");
        fs::rename(&deps, project.join("new install")).unwrap();
        let moved = root.join("moved");
        fs::rename(&project, &moved).unwrap();
        fs::create_dir(&project).unwrap();
        assert!(restore().is_err());
        assert!(!deps.exists());
        fs::remove_dir(&project).unwrap();
        fs::rename(moved, &project).unwrap();
        assert!(review::manage_held(entry.id, false, None, &p).is_ok());
        restore().unwrap();
        assert_eq!(disk::directory_id(&deps).unwrap(), id);
        assert_eq!(fs::read(deps.join("pkg/index.js")).unwrap(), b"sample");
        assert!(review::held_items().0.is_empty() && restore().is_err());
    });
}

#[test]
fn another_process_can_find_the_original_location_of_a_scoped_package() {
    let test = "another_process_can_find_the_original_location_of_a_scoped_package";
    if let Ok(key) = env::var("TASKFOOT_REVIEW_READ_BACK") {
        let id = Uuid::parse_str(&key).unwrap();
        let base = env::temp_dir().join(format!("review-{id}"));
        assert_eq!(
            PathBuf::from(env::var_os("LOCALAPPDATA").unwrap()),
            base.join("state")
        );
        let (held, uncertain) = review::held_items();
        assert_eq!((held.len(), uncertain), (1, 0));
        let item = review::manage_held(held[0].id, true, None, &Progress::default()).unwrap();
        assert_eq!(item.origin, base.join("sample/任务 B/node_modules"));
        assert_eq!(item.count, 4);
        return;
    }
    sandbox(test, |root| {
        let project = root.join("任务 B");
        let deps = modules(&project);
        fs::create_dir(deps.join("@scope")).unwrap();
        fs::rename(deps.join("pkg"), deps.join("@scope/pkg")).unwrap();
        fs::create_dir(deps.join(".bin")).unwrap();
        fs::write(deps.join(".bin/pkg.cmd"), b"synthetic").unwrap();
        fs::write(deps.join(".package-lock.json"), b"{}").unwrap();
        assert!(assess(&products(root)[0], root, true).isolated);
        let result = Command::new(env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(
                "TASKFOOT_REVIEW_READ_BACK",
                env::var_os("TASKFOOT_REVIEW_FIXTURE").unwrap(),
            )
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!deps.exists());
        let held = review::held_items().0.pop().unwrap();
        let p = Progress::default();
        let seal = review::manage_held(held.id, true, None, &p).unwrap().seal;
        review::manage_held(held.id, true, Some(&seal), &p).unwrap();
        assert_eq!(
            fs::read(deps.join("@scope/pkg/index.js")).unwrap(),
            b"sample"
        );
    });
}

#[test]
fn busy_or_changed_items_cannot_be_moved() {
    sandbox("busy_or_changed_items_cannot_be_moved", |root| {
        let deps = modules(root);
        let file = deps.join("pkg/index.js");
        let items = products(root);
        let item = &items[0];
        let attempt = || {
            item.assess(
                root,
                disk::directory_id(root).unwrap(),
                &Progress::default(),
                true,
            )
        };
        assert_eq!(assess(item, root, false).block, None);
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let busy = assess(item, root, false);
        assert_eq!(busy.holders.busy, 1, "{busy:?}");
        assert!(busy.block.is_some() && attempt().is_err());
        drop(lock);
        fs::rename(file, deps.join("pkg/renamed.js")).unwrap();
        assert!(attempt().is_err());
        fs::write(root.join("package-lock.json"), b"changed").unwrap();
        assert!(attempt().is_err());
        assert!(deps.is_dir() && review::held_items().0.is_empty());
    });
}

fn denied(root: &Path, item: &Product) {
    let check = assess(item, root, false);
    assert!(check.block.is_some(), "{check:?}");
    assert!(
        item.assess(
            root,
            disk::directory_id(root).unwrap(),
            &Progress::default(),
            true
        )
        .is_err()
    );
    assert!(check.path.is_dir() && review::held_items().0.is_empty());
}
#[test]
fn ambiguous_metadata_and_protected_contents_always_stay() {
    sandbox(
        "ambiguous_metadata_and_protected_contents_always_stay",
        |root| {
            for (i, path) in [
                "pkg/.env.test",
                "pkg/example.db",
                "pkg/outputs/only.zip",
                "pkg/.git/config",
                "handwritten.txt",
                "unknown/app.js",
            ]
            .iter()
            .enumerate()
            {
                let file = modules(&root.join(i.to_string())).join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, b"do not move").unwrap();
            }
            let shared = modules(&root.join("shared"));
            fs::hard_link(shared.join("pkg/index.js"), root.join("alias")).unwrap();
            let mixed = root.join("mixed");
            modules(&mixed);
            fs::write(mixed.join("yarn.lock"), b"second").unwrap();
            let missing = root.join("no-lock");
            modules(&missing);
            fs::write(missing.join("package-lock.json"), b"").unwrap();
            let empty = root.join("empty-second");
            modules(&empty);
            fs::write(empty.join("yarn.lock"), b"").unwrap();
            let ambiguous = root.join("linked-lock");
            modules(&ambiguous);
            fs::hard_link(
                ambiguous.join("package.json"),
                ambiguous.join("pnpm-lock.yaml"),
            )
            .unwrap();
            let indirect = root.join("linked-git");
            modules(&indirect);
            fs::write(indirect.join(".git"), b"gitdir: ../other").unwrap();
            let linked = modules(&root.join("linked")).join("jump");
            fs::create_dir(&linked).unwrap();
            let outside = root.join("other");
            fs::create_dir(&outside).unwrap();
            junction::link(root, &linked, &outside);
            let items = products(root);
            assert_eq!(items.len(), 13);
            for product in &items {
                denied(root, product)
            }
            fs::remove_dir(linked).unwrap();
        },
    );
}

#[test]
fn held_dependencies_must_not_change_before_recovery_or_recycling() {
    sandbox(
        "held_dependencies_must_not_change_before_recovery_or_recycling",
        |root| {
            modules(root);
            let p = Progress::default();
            assert!(assess(&products(root)[0], root, true).isolated);
            let held = review::held_items().0.pop().unwrap();
            let restore_seal = review::manage_held(held.id, true, None, &p).unwrap().seal;
            let discard_seal = review::manage_held(held.id, false, None, &p).unwrap().seal;
            let receipt = held.path.with_file_name("recovery.json");
            let original = fs::read(&receipt).unwrap();
            let mut changed: serde_json::Value = serde_json::from_slice(&original).unwrap();
            changed["snapshot"]["files"] = 1.into();
            fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
            assert!(review::manage_held(held.id, true, Some(&restore_seal), &p).is_err());
            fs::write(&receipt, original).unwrap();
            fs::write(held.path.join("pkg/index.js"), b"changed").unwrap();
            for (restore, stamp) in [(true, restore_seal), (false, discard_seal)] {
                assert!(review::manage_held(held.id, restore, None, &p).is_err());
                assert!(review::manage_held(held.id, restore, Some(&stamp), &p).is_err());
            }
            assert!(held.path.exists() && !root.join("node_modules").exists());
        },
    );
}

#[test]
fn nested_locations_are_exact_and_irrelevant_partial_branches_do_not_authorize_anything() {
    sandbox(
        "nested_locations_are_exact_and_irrelevant_partial_branches_do_not_authorize_anything",
        |root| {
            let dir = root.join("build");
            let deps = modules(&dir);
            modules(&deps.join("pkg"));
            fs::create_dir(deps.join("pkg/src")).unwrap();
            fs::write(deps.join("pkg/src/helper.js"), b"third party").unwrap();
            let extra = root.join("other");
            let link = root.join("skip");
            fs::create_dir(&link).unwrap();
            fs::create_dir(&extra).unwrap();
            junction::link(root, &link, &extra);
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(dir.join("src/draft.js"), b"draft").unwrap();
            let p = Progress::default();
            let mut view = disk::interactive(root, &p).unwrap();
            assert!(!view.scan.complete);
            view.insights.products.describe(root, view.root_id, &p);
            assert_eq!(view.insights.products.items.len(), 1);
            let item = &view.insights.products.items[0];
            let result = assess(item, root, false);
            assert_eq!(result.block, None, "{result:?}");
            assert_eq!(result.count, 6);
            let expected: u64 = [
                "pkg/package.json",
                "pkg/package-lock.json",
                "pkg/index.js",
                "pkg/src/helper.js",
                "pkg/node_modules/pkg/package.json",
                "pkg/node_modules/pkg/index.js",
            ]
            .into_iter()
            .map(|name| fs::metadata(deps.join(name)).unwrap().len())
            .sum();
            assert_eq!(result.bytes, expected);
            assert_eq!(result.path, deps);
            p.cancel();
            assert!(item.assess(root, view.root_id, &p, true).is_err());
            fs::rename(&deps, dir.join("moved")).unwrap();
            modules(&dir);
            assert!(
                item.assess(root, view.root_id, &Progress::default(), true)
                    .is_err()
            );
            assert!(deps.is_dir() && dir.join("src/draft.js").is_file());
            fs::remove_dir(link).unwrap();
        },
    );
}

#[test]
fn bounded_review_includes_other_ecosystems_without_authorizing_whole_environments() {
    sandbox(
        "bounded_review_includes_other_ecosystems_without_authorizing_whole_environments",
        |root| {
            fs::create_dir(root.join("target")).unwrap();
            fs::create_dir(root.join(".venv")).unwrap();
            for path in [
                "Cargo.toml",
                "Cargo.lock",
                "target/result.exe",
                "pyproject.toml",
                "uv.lock",
                ".venv/pyvenv.cfg",
            ] {
                fs::write(root.join(path), b"sample").unwrap();
            }
            let items = products(root);
            let evidence = serde_json::to_string(&items).unwrap();
            assert_eq!(items.len(), 2);
            for name in ["Cargo.toml", "Cargo.lock", "pyproject.toml", "uv.lock"] {
                assert!(evidence.contains(name))
            }
            for item in &items {
                denied(root, item)
            }
            for i in 0..65 {
                modules(&root.join(format!("proj-{i}")));
            }
            let v = disk::interactive(root, &Progress::default()).unwrap();
            assert!(v.insights.products.truncated && v.scan.complete);
            assert_eq!(v.insights.products.items.len(), 64);
        },
    );
}

fn git(dir: &Path, args: &[&str]) {
    let exe = ["ProgramW6432", "ProgramFiles"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|s| PathBuf::from(s).join("Git/cmd/git.exe"))
        .find(|s| s.is_file())
        .unwrap();
    let mut command = Command::new(exe);
    for (k, _) in env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
            command.env_remove(k);
        }
    }
    let output = command
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=test@taskfoot.local",
            "-c",
            "core.hooksPath=NUL",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
}

#[test]
fn ignored_untracked_dependency_still_requires_clean_project() {
    sandbox(
        "ignored_untracked_dependency_still_requires_clean_project",
        |root| {
            modules(root);
            git(root, &["init", "--quiet"]);
            fs::write(root.join(".gitignore"), b"node_modules/\r\n").unwrap();
            git(root, &["add", "."]);
            git(root, &["commit", "-m", "sample"]);
            let item = products(root).pop().unwrap();
            let ready = assess(&item, root, false);
            assert_eq!(ready.block, None, "{ready:?}");
            assert!(ready.git.unwrap().contains("未跟踪"));
            let p = Progress::default();
            fs::rename(root.join(".git"), root.join("temporary-marker")).unwrap();
            assert!(
                item.assess(root, disk::directory_id(root).unwrap(), &p, true)
                    .is_err()
            );
            fs::rename(root.join("temporary-marker"), root.join(".git")).unwrap();
            assert!(assess(&item, root, true).isolated);
            let held = review::held_items().0.pop().unwrap();
            let seal = review::manage_held(held.id, true, None, &p).unwrap().seal;
            review::manage_held(held.id, true, Some(&seal), &p).unwrap();
            fs::write(root.join("new.rs"), b"local changes").unwrap();
            denied(root, &item);
            git(root, &["add", "-f", "node_modules/pkg/index.js", "new.rs"]);
            git(root, &["commit", "-m", "tracked"]);
            let checked = assess(&item, root, false);
            assert!(
                checked.block.is_some_and(|s| s.contains("正在跟踪")),
                "{checked:?}"
            );
            denied(root, &item);
        },
    );
}
