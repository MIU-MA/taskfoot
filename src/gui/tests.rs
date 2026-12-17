//! Desktop worker regressions use the real scanner. No global environment
//! changes, shell/clipboard access, or paths supplied by the caller.
use super::{details, model::*, view::*};
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use taskfoot::{
    contracts::DirectoryId,
    disk::{self, Progress},
};
use uuid::Uuid;

#[test]
fn input_and_time_display_do_not_silently_change_the_requested_directory() {
    assert!(input_path(r"D:\samples\folder ").is_none());
    assert!(input_path("D:\\samples\\folder\n").is_none());
    assert_eq!(moment(Some("bad time")), "未知");
    let a = moment(Some("2026-12-16T08:00:00Z"));
    assert_ne!(a, "未知");
    assert_eq!(a, moment(Some("2026-12-16T16:00:00+08:00")));
}

#[test]
fn hiding_the_root_changes_presentation_only() {
    let t = Tree::new();
    let f = t.file("safe-example.log", 128);
    let mut m = t.model();
    refresh(&mut m, t.path());
    let absolute = t.path().display().to_string();
    for action in [Action::Changes, Action::Coverage, Action::Details] {
        m.masked = false;
        assert!(
            details::message(&m, action)
                .unwrap()
                .1
                .starts_with(&absolute)
        );
        m.masked = true;
        let text = details::message(&m, action).unwrap().1;
        assert!(!text.contains(&absolute) && text.contains("已隐藏路径"));
        assert_eq!(details::copy(&m).as_deref(), f.to_str());
    }
}

#[test]
fn no_sharing_conflict_does_not_override_other_risks() {
    let mut p = disk::safety::LocationProbe::default();
    assert!(caution(&p).is_some());
    p.checked_paths = 1;
    assert_eq!(caution(&p), None);
    for k in [
        "named_stream",
        "special_attributes",
        "shared_file",
        "identity_changed",
        "permission_denied",
    ] {
        p.warnings.clear();
        p.warnings.insert(k);
        assert!(caution(&p).is_some());
    }
}

struct Tree {
    base: PathBuf,
    id: DirectoryId,
}
impl Tree {
    fn new() -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&target).unwrap();
        disk::directory_id(&target).unwrap();
        let base = target.join(format!("gui-{}", Uuid::new_v4()));
        fs::create_dir(&base).unwrap();
        let id = disk::directory_id(&base).unwrap();
        Self { base, id }
    }
    fn path(&self) -> PathBuf {
        self.base.join("临时 目录")
    }
    fn file(&self, name: &str, len: u64) -> PathBuf {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        disk::directory_id(path.parent().unwrap()).unwrap();
        fs::File::create_new(&path).unwrap().set_len(len).unwrap();
        path
    }
    fn model(&self) -> Model {
        let mut m = Model::default();
        let task = Running::begin(Request::Scan(self.path(), false, None), || {}).unwrap();
        m.done(task.rx.recv().unwrap().unwrap());
        m
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        if disk::directory_id(&self.base).ok() == Some(self.id) {
            fs::remove_dir_all(&self.base).unwrap();
        }
    }
}

#[test]
fn scan_keeps_manual_evidence_and_filters_without_recounting() {
    let tree = Tree::new();
    const M: u64 = 1024 * 1024;
    tree.file("app/node_modules/dep/src/lib.js", 8 * M);
    tree.file("app/readme.txt", M);
    tree.file("release.zip", 64 * M);
    tree.file("app/test.sqlite", 128);
    let mut m = tree.model();
    assert_eq!(
        details::copy(&m),
        Some(tree.path().join("release.zip").display().to_string())
    );
    let text = details::message(&m, Action::Details).unwrap().1;
    assert!(text.contains("唯一") && text.contains("归属"));
    let s = m.snapshot.as_mut().unwrap();
    assert_eq!(
        (
            s.data.scan.logical_bytes,
            s.data.scan.review_bytes,
            s.data.scan.other_bytes,
            s.data.scan.protected_bytes
        ),
        (73 * M + 128, 72 * M, M, 128)
    );
    s.filter(Filter::Review);
    assert_eq!(s.indices.len(), 2);
    s.filter(Filter::Protected);
    assert_eq!(s.indices.len(), 1);
    assert_eq!(
        details::copy(&m),
        Some(tree.path().join("app").display().to_string())
    );
    let text = details::message(&m, Action::Details).unwrap().1;
    assert!(text.contains("数据库") && text.contains("未见冲突不能证明"));
    assert!(m.plan.is_none());
}

#[test]
fn cancelled_work_does_not_become_an_empty_success() {
    let t = Tree::new();
    t.file("x/a.log", 7);
    let m = t.model();
    let s = m.snapshot.unwrap();
    let p = Progress::default();
    p.cancel();
    let result = Request::Scan(t.path(), true, None).execute(&p);
    assert!(matches!(result,Err(e) if e.contains("取消")));
    let res = Request::Inspect(t.path(), s.data, 0).execute(&p).unwrap();
    assert!(
        matches!(res,ResultData::Checked(0,v) if !v.complete() && v.warnings.contains("interrupted"))
    );
}

#[test]
fn inspect_distinguishes_open_objects_and_replaced_directories() {
    let t = Tree::new();
    let f = t.file("build/chunk.js", 7);
    let mut m = t.model();
    let data = m.snapshot.as_ref().unwrap().data.clone();
    let inspect = || {
        Request::Inspect(t.path(), data.clone(), 0)
            .execute(&Progress::default())
            .unwrap()
    };
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(f)
        .unwrap();
    m.done(inspect());
    assert!(
        details::message(&m, Action::Details)
            .unwrap()
            .1
            .contains("发现 1 条共享冲突")
    );
    drop(held);
    m.done(inspect());
    assert!(
        m.snapshot.as_ref().unwrap().probes[0]
            .as_ref()
            .is_some_and(|v| v.complete() && v.busy_files == 0)
    );
    fs::rename(t.path(), t.base.join("moved")).unwrap();
    t.file("build/chunk.js", 7);
    assert!(
        matches!(inspect(),ResultData::Checked(0,v) if !v.complete() && v.warnings.contains("identity_changed"))
    );
}

#[test]
fn ranking_discloses_bounded_filter_and_preserves_grand_total() {
    let tree = Tree::new();
    for i in 0..150 {
        tree.file(&format!("test-{i}.log"), 100);
    }
    let m = tree.model();
    let s = m.snapshot.as_ref().unwrap();
    assert!(s.limited() && s.coverage().contains("150 个位置"));
    assert_eq!(s.indices.len(), TOP);
    assert_eq!(s.data.scan.logical_bytes, 15000);
    assert_eq!(s.data.scan.other_bytes, 15000);
}

#[test]
fn small_window_still_has_room_for_edit_and_controls() {
    for w in [MIN_W, 939, 940, 1049, 1050, 1120, 2200] {
        let l = Layout::new(w, MIN_H);
        assert!(l.edit().w >= 300);
        let (a, b) = l.split(l.top + 181, (l.w * 37 / 100).clamp(286, 405));
        assert!(a.w >= 378 && b.w >= 286 && b.h >= 296);
    }
}

fn refresh(m: &mut Model, path: PathBuf) {
    let request = m.scan_request(path);
    let value = request.execute(&Progress::default()).unwrap();
    m.done(value);
}

#[test]
fn instant_sort_keeps_the_observation_and_does_not_reopen_files() {
    let t = Tree::new();
    t.file("foo/file", 3000);
    t.file("bar/file", 9999);
    let mut m = t.model();
    let s = m.snapshot.as_mut().unwrap();
    let data = s.data.clone();
    fs::rename(t.path(), t.base.join("moved")).unwrap();
    s.toggle_order();
    s.toggle_order();
    assert!(std::sync::Arc::ptr_eq(&data, &s.data));
    assert_eq!(s.data.scan.logical_bytes, 12999);
    assert_eq!(s.current(), Some(0));
    assert!(s.difference.is_none());
}

#[test]
fn refresh_compares_identity_before_totals_and_never_claims_disk_release() {
    let t = Tree::new();
    let old = t.file("docs/archive.zip", 64 << 20);
    t.file("docs/source.txt", 1);
    t.file("bin/test.log", 17);
    let mut m = t.model();
    fs::rename(old, t.base.join("archive.zip")).unwrap();
    refresh(&mut m, t.path());
    let text = details::message(&m, Action::Changes).unwrap().1;
    assert!(text.contains("减少 64 MiB") && text.contains("不能证明磁盘已释放"));
    let s = m.snapshot.as_mut().unwrap();
    s.filter(Filter::Changed);
    assert_eq!(s.indices.len(), 1);
    assert_eq!(s.data.space[s.current().unwrap()].path, "docs");
    t.file("docs/new.txt", 100);
    refresh(&mut m, t.path());
    assert_eq!(
        m.snapshot
            .as_ref()
            .unwrap()
            .difference
            .as_ref()
            .unwrap()
            .total,
        Some(-100)
    );
    fs::rename(t.path().join("docs"), t.base.join("old-docs")).unwrap();
    t.file("docs/new.txt", 100);
    refresh(&mut m, t.path());
    let s = m.snapshot.as_ref().unwrap();
    let index = s.data.space.iter().position(|r| r.path == "docs").unwrap();
    let line = s.change(index).unwrap();
    assert_eq!(line.short.as_deref(), Some("同名已替换"));
    assert!(!line.detail.contains("减少"));
    fs::rename(t.path(), t.base.join("different")).unwrap();
    t.file("bin/test.log", 17);
    refresh(&mut m, t.path());
    let d = m.snapshot.as_ref().unwrap().difference.as_ref().unwrap();
    assert!(d.reason.is_some() && d.total.is_none() && d.rows.is_empty());
}

#[test]
fn aggregate_omissions_and_shared_objects_are_never_exact_location_savings() {
    let t = Tree::new();
    let source = t.file("dependency/node_modules/a/file", 4096);
    fs::hard_link(source, t.path().join("dependency/node_modules/a/link")).unwrap();
    let mut m = t.model();
    t.file("dependency/side", 160);
    refresh(&mut m, t.path());
    let s = m.snapshot.as_mut().unwrap();
    let line = s.change(0).unwrap();
    assert!(line.detail.contains("共享") && !line.changed);
    std::sync::Arc::get_mut(&mut s.data).unwrap().scan.complete = false;
    refresh(&mut m, t.path());
    let d = m.snapshot.as_ref().unwrap().difference.as_ref().unwrap();
    assert!(d.total.is_none() && d.allocated.is_none() && d.reason.unwrap().contains("不完整"));
}

#[test]
fn startup_intent_is_explicit_and_has_no_latest_fallback() {
    let read = |items: &[&str]| Entry::parse(&items.iter().map(Into::into).collect::<Vec<_>>());
    let id = Uuid::new_v4();
    assert_eq!(read(&[]), Some(Entry::History));
    assert_eq!(read(&["--scan"]), Some(Entry::Inventory(None)));
    assert_eq!(read(&["--trace", &id.to_string()]), Some(Entry::Bill(id)));
    assert_eq!(read(&["--history"]), Some(Entry::History));
    assert_eq!(read(&["--bill", &id.to_string()]), Some(Entry::Bill(id)));
    assert_eq!(
        read(&[r"D:\路径 A"]),
        Some(Entry::Inventory(Some(r"D:\路径 A".into())))
    );
    for args in [
        vec!["--bill"],
        vec!["--bill", "latest"],
        vec!["--bill", "../abc"],
        vec!["--trace", "../abc"],
        vec!["--scan", "--history"],
        vec!["--history", "--bill"],
        vec!["--fake"],
        vec![r"D:\one", r"D:\two"],
    ] {
        assert_eq!(read(&args), None);
    }
    let mut m = Model {
        page: Page::History,
        requested: Some(id),
        ..Default::default()
    };
    assert!(matches!(m.history_request(),Request::Focus(i) if id==i));
    assert!(m.selected_task().is_none() && details::copy(&m).is_none());
    m.requested = None;
    assert!(matches!(m.history_request(), Request::Timeline));
}

#[test]
fn theme_flags_can_prefix_only_one_valid_intent() {
    use super::draw::Theme;
    let read = |items: &[&str]| Entry::startup(&items.iter().map(Into::into).collect::<Vec<_>>());
    let id = Uuid::new_v4();
    assert_eq!(read(&[]), Some((Entry::History, Theme::Dark)));
    assert_eq!(read(&["--light"]), Some((Entry::History, Theme::Light)));
    assert_eq!(
        read(&["--light", "--history"]),
        Some((Entry::History, Theme::Light))
    );
    assert_eq!(
        read(&["--dark", "--bill", &id.to_string()]),
        Some((Entry::Bill(id), Theme::Dark))
    );
    assert_eq!(
        read(&["--light", r"D:\demo 中文"]),
        Some((Entry::Inventory(Some(r"D:\demo 中文".into())), Theme::Light))
    );
    for bad in [
        vec!["--light", "--dark"],
        vec!["--dark", "--history", "--light"],
        vec!["--light", "--bill", "latest"],
        vec!["--dark", "--bill", r"..\alias"],
        vec!["--light", "not-absolute"],
    ] {
        assert_eq!(read(&bad), None);
    }
}

#[test]
fn filters_overlap_by_location_and_never_recount_bytes() {
    let t = Tree::new();
    t.file("one/node_modules/x/a.js", 1024);
    t.file("one/src/main.rs", 16);
    t.file("two/note.txt", 128);
    t.file("three/test.sqlite", 512);
    let mut m = t.model();
    let s = m.snapshot.as_mut().unwrap();
    let data = s.data.clone();
    let order = s.indices.clone();
    assert_eq!(s.counts, [3, 1, 2, 0]);
    assert_eq!(s.data.space[s.current().unwrap()].path, "one");
    fs::rename(t.path(), t.base.join("moved")).unwrap();
    s.toggle_row(0, 4);
    assert!(!s.expanded);
    s.toggle_row(0, 4);
    assert!(s.expanded);
    s.toggle_row(1, 4);
    assert!(s.expanded && s.cursor.selected == 1);
    s.reverse();
    assert_eq!(s.indices, order.iter().copied().rev().collect::<Vec<_>>());
    assert_eq!(s.data.space[s.current().unwrap()].path, "two");
    s.filter(Filter::Protected);
    assert_eq!(s.counts, [3, 1, 2, 0]);
    assert_eq!(s.data.space[s.current().unwrap()].path, "three");
    s.filter(Filter::Review);
    assert_eq!(s.indices.len(), 1);
    assert_eq!(s.data.space[s.current().unwrap()].path, "one");
    assert!(std::sync::Arc::ptr_eq(&data, &s.data));
    assert_eq!(s.data.scan.logical_bytes, 1680);
    s.filter(Filter::Changed);
    s.toggle_row(0, 4);
    assert_eq!(s.current(), None);
    assert!(details::copy(&m).is_none());
}

#[test]
fn inline_evidence_distinguishes_dependencies_projects_and_database_risk() {
    use super::advice::{advice, example, hint};
    let t = Tree::new();
    t.file("proj/src/source.rs", 12);
    t.file("proj/nested/node_modules/dep/a.js", 4096);
    t.file("data/db.sqlite-wal", 8192);
    t.file("data/.env.test", 128);
    t.file("data/node_modules/dep/a.js", 1024);
    t.file("temp/video.mp4", 2048);
    t.file("zip/store.tgz", 64 << 20);
    let m = t.model();
    let d = &m.snapshot.as_ref().unwrap().data;
    let row = |name: &str| d.space.iter().find(|r| r.path == name).unwrap();
    assert!(advice(row("proj"), None).0.contains("保留项目"));
    assert!(hint(row("proj"), None).contains("重装"));
    let evidence = example(d, row("proj")).unwrap();
    assert!(evidence.contains("nested/node_modules") && evidence.contains("4 KiB"));
    assert!(!evidence.contains(&t.path().display().to_string()));
    assert!(advice(row("data"), None).0.contains("数据库"));
    assert!(example(d, row("data")).unwrap().contains("1 KiB"));
    assert!(advice(row("temp"), None).0.contains("媒体"));
    assert!(advice(row("zip"), None).0.contains("副本"));
    assert!(hint(row("zip"), None).contains("唯一"));
    let mut p = disk::safety::LocationProbe::default();
    p.busy_files = 1;
    p.checked_paths = 1;
    assert!(advice(row("zip"), Some(&p)).0.contains("暂缓"));
    p.warnings.insert("identity_changed");
    assert!(advice(row("zip"), Some(&p)).0.contains("重新扫描"));
    assert!(hint(row("zip"), Some(&p)).contains("重新扫描"));
    p.warnings.clear();
    p.busy_files = 0;
    assert!(advice(row("data"), Some(&p)).0.contains("数据库"));
    assert!(hint(row("data"), Some(&p)).contains("仍需核对"));
    p.warnings.insert("named_stream");
    assert!(advice(row("proj"), Some(&p)).0.contains("保留"));
}

#[test]
fn paging_partitions_the_ranking_even_with_an_expanded_row() {
    use super::ranking::Rows;
    let t = Tree::new();
    for n in 1..=19 {
        t.file(&format!("{n}.txt"), n * 42);
    }
    let mut m = t.model();
    for (width, height) in [
        (MIN_W, MIN_H),
        (730, 639),
        (940, 640),
        (936, 704),
        (1120, 812),
        (1560, 1200),
    ] {
        let area = Layout::new(width, height).scan_body();
        for expanded in [false, true] {
            let s = m.snapshot.as_mut().unwrap();
            s.cursor = Cursor::default();
            s.expanded = expanded;
            let mut covered = 0;
            loop {
                let r = Rows::new(area, s);
                assert_eq!(r.start, covered);
                assert!(r.start <= s.cursor.selected && s.cursor.selected < r.end);
                assert!((r.end - r.start) as i32 * r.row_height + r.detail + 80 <= area.h);
                assert!(r.detail == 0 && !expanded || r.detail >= 70 && expanded);
                covered = r.end;
                if covered == s.indices.len() {
                    break;
                }
                s.cursor.page(true, s.indices.len(), r.capacity);
                s.cursor
                    .select(s.cursor.selected, s.indices.len(), r.capacity);
            }
            assert_eq!(covered, 19);
            while s.cursor.first > 0 {
                let r = Rows::new(area, s);
                s.cursor.page(false, s.indices.len(), r.capacity);
                assert_eq!(Rows::new(area, s).end, r.start);
            }
            assert_eq!(s.cursor.selected, 0);
        }
    }
}

#[test]
fn reversing_large_lists_does_not_present_unobserved_tail_as_smallest() {
    let t = Tree::new();
    for n in 1..=TOP + 3 {
        t.file(&format!("case-{n}.log"), n as u64);
    }
    let mut m = t.model();
    let s = m.snapshot.as_mut().unwrap();
    let total = s.data.scan.logical_bytes;
    s.reverse();
    assert!(s.ascending && s.limited());
    assert_eq!(s.counts[0], TOP);
    assert_eq!(s.data.space[s.current().unwrap()].logical_bytes(), 4);
    m.ascending = true;
    refresh(&mut m, t.path());
    let s = m.snapshot.as_ref().unwrap();
    assert!(s.ascending && s.limited());
    assert_eq!(s.data.scan.logical_bytes, total);
    assert_eq!(s.data.space[s.current().unwrap()].logical_bytes(), 4);
    assert_eq!(s.counts[3], 0);
}

#[test]
fn name_shortening_preserves_extensions_and_valid_utf16() {
    use super::draw::fit_name;
    let fit = |name: &str, n: usize| {
        let value = fit_name(name, |text| text.len() <= n);
        assert_eq!(value.last(), Some(&0));
        String::from_utf16(&value[..value.len() - 1]).unwrap()
    };
    assert_eq!(fit("短名称.zip", 16), "短名称.zip");
    for tail in [".sqlite", ".tar.gz", ".jpg.exe"] {
        let name = format!("合成项目{}{}", "测试📦".repeat(25), tail);
        for size in 18..64 {
            let s = fit(&name, size);
            assert!(
                s.starts_with("合成") && s.ends_with(tail) && s.contains('…'),
                "{s}"
            );
            assert!(s.encode_utf16().count() <= size);
        }
    }
}
