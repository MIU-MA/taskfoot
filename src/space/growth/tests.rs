use super::*;
const MB: u64 = 1 << 20;
fn id(i: u8) -> DirectoryId {
    DirectoryId {
        volume: 1,
        file_id: [i; 16],
    }
}
fn row(area: Area, i: u8, mb: u64) -> Reading {
    Reading {
        area,
        id: id(i),
        drive: 'C',
        name: area.temporary().then(|| fingerprint("review-42")),
        bytes: mb * MB,
        logical: mb * MB,
        complete: true,
        shared: false,
        protected: false,
    }
}
fn point(n: i64) -> Sample {
    let time = 1_730_000_000_000 + n * 1000;
    Sample {
        time,
        day: local_day(time),
        phase: Phase::Refresh,
        run_id: None,
        source: None,
        drive: 'C',
        serial: 1,
        free: 400 * MB,
        temp: Some(id(9)),
        rows: vec![row(Area::Codex, 1, 4), row(Area::Review, 2, 8)],
        limited: false,
    }
}
fn report(time: i64) -> Report {
    Report {
        schema_version: 1,
        scope: "today",
        summary: String::new(),
        observed_at_ms: time,
        previous_at_ms: None,
        elapsed_ms: 0,
        saved: false,
        complete: true,
        drives: vec![],
        locations: vec![],
        caches: vec![],
        recycled: None,
        warnings: vec![],
        coverage: folders::Coverage::default(),
        today: None,
        copy_bin: vec![],
        bin_complete: true,
    }
}
#[test]
fn copy_families_require_distinct_tokens() {
    for s in ["review118-af17", "review-5", "sample-review21a-4"] {
        assert_eq!(family(s), Some(Area::Review))
    }
    for s in [
        "preview",
        "reviewer",
        "rebuild",
        "interview",
        "dependenciescache",
        "node_modules_old",
    ] {
        assert_eq!(family(s), None)
    }
    assert_eq!(family("cargo-build-0123"), Some(Area::Build));
    assert_eq!(family("qd-deps-b20"), Some(Area::Dependencies));
}

#[test]
fn retention_keeps_first_point_today_and_newest_events_even_out_of_order() {
    let mut b = Book {
        schema_version: GROWTH_VERSION,
        home: id(3),
        samples: vec![],
        trimmed_day: None,
    };
    let mut a = point(0);
    a.phase = Phase::Start;
    a.run_id = Some(Uuid::new_v4());
    a.source = Some(Source::Command);
    assert!(a.valid());
    assert!(b.append(a.clone()));
    assert!(!b.append(a.clone()));
    for n in (1..=120).rev() {
        assert!(b.append(point(n)));
    }
    assert_eq!(b.samples.len(), LIMIT);
    assert_eq!(b.samples[0].time, a.time);
    assert_eq!(b.samples.last().unwrap().time, point(120).time);
    assert_eq!(b.trimmed_day.as_ref(), Some(&a.day));
    assert!(serde_json::to_vec(&b).unwrap().len() < MAX_BYTES);
    let next = point(8 * 86400);
    b.append(next.clone());
    assert_eq!(b.samples.len(), 1);
    let t = build(
        &[&a, &next],
        &report(next.time),
        b.trimmed_day.as_deref(),
        false,
    );
    assert_eq!(t.observations, 1);
    assert!(!t.trimmed && t.free_change_bytes.is_none());
    assert!(t.locations[0].change_bytes.is_none());
}

#[test]
fn only_stable_directory_and_drive_identities_allow_deltas() {
    let a = point(0);
    let mut b = point(1);
    let mut c = point(2);
    c.rows[0].bytes = MB;
    c.free += 4 * MB;
    let make = |b: &Sample| build(&[&a, b, &c], &report(c.time), None, false);
    let t = make(&b);
    assert_eq!(t.free_change_bytes, Some(4 * MB as i128));
    assert_eq!(t.locations[0].change_bytes, Some(-3 * (MB as i128)));
    assert_eq!(t.copies[0].seen_today, 1);
    b.rows[0].id = id(42);
    b.serial = 32;
    let t = make(&b);
    assert!(t.free_change_bytes.is_none());
    assert_eq!(t.locations[0].state, "replaced");
    assert!(t.locations[0].change_bytes.is_none());
    let mut bad = point(5);
    bad.rows[0].complete = false;
    assert_eq!(changes(&[&a, &bad])[0].state, "partial");
    bad.rows.clear();
    let stale = changes(&[&a, &bad]);
    assert_eq!(stale[0].state, "not_sampled");
    assert!(stale[0].change_bytes.is_none());
    assert!(suggest(&stale, &[], &[], bad.time).is_empty());
}

#[test]
fn incomplete_or_ambiguous_evidence_never_links_a_bin_entry() {
    let a = point(0);
    let make = |name: &str| recycle::Item {
        directory: true,
        name: name.into(),
        logical_bytes: Some(8 * MB),
        deleted_at_ms: Some(a.time + 100),
        possible_match: false,
    };
    let checked = |items: Vec<recycle::Item>,
                   samples: &[&Sample],
                   partial: bool,
                   absent: bool,
                   parent: DirectoryId| {
        let mut b = recycle::Recycled {
            items,
            partial,
            ..Default::default()
        };
        let unseen = HashSet::from(["review-42".to_owned()]);
        let mut result = bin_groups(
            &mut b,
            'C',
            samples,
            absent.then_some((parent, &unseen)),
            a.time + 100,
        );
        result.remove(0)
    };
    let name = "review-42";
    let mut file = make(name);
    file.directory = false;
    let mut regular = recycle::Recycled {
        items: vec![file],
        ..Default::default()
    };
    assert!(bin_groups(&mut regular, 'C', &[&a], None, a.time).is_empty());
    let matched = checked(vec![make(name)], &[&a], false, true, id(9));
    assert_eq!(matched.possible_matches, 1);
    assert_eq!(matched.logical_bytes, Some(8 * MB));
    let mut ambiguous = vec![make(name), make("REVIEW-42")];
    ambiguous[1].logical_bytes = None;
    let no = checked(ambiguous, &[&a], false, true, id(9));
    assert_eq!(no.possible_matches, 0);
    assert_eq!(no.logical_bytes, None);
    for (partial, absent, root) in [(true, true, 9), (false, false, 9), (false, true, 8)] {
        assert_eq!(
            checked(vec![make(name)], &[&a], partial, absent, id(root)).possible_matches,
            0
        );
    }
    let mut newer = point(1);
    newer.rows[1].shared = true;
    let mut same = make(name);
    same.deleted_at_ms = Some(newer.time + 1);
    assert_eq!(
        checked(vec![same], &[&a, &newer], false, true, id(9)).possible_matches,
        0
    );
    for (size, ms) in [(7, 500), (8, -10), (8, 7 * DAY_MS + 1)] {
        let mut item = make(name);
        item.logical_bytes = Some(size * MB);
        item.deleted_at_ms = Some(a.time + ms);
        assert!(!plausible(&item, id(9), &[&a]));
    }
}

#[test]
fn ranked_advice_balances_growth_size_and_risk_without_extrapolation() {
    let mut start = point(1);
    start.rows = vec![
        row(Area::Docker, 1, 46_000),
        row(Area::Codex, 2, 3100),
        row(Area::DockerUpdate, 3, 590),
        row(Area::Npm, 4, 100),
    ];
    let drive = Drive {
        letter: 'C',
        serial: 1,
        total: 500_000 * MB,
        free: 3000 * MB,
        bin: Some(Bin {
            logical_bytes: 62 * MB,
            items: 5,
        }),
    };
    let drives = [drive.reading(None, b'C')];
    let rows = changes(&[&start]);
    let ranked = suggest(&rows, &[], &drives, start.time);
    assert_eq!(ranked.len(), 3);
    assert_eq!(ranked[0].area, Some(Area::Docker));
    assert_eq!(ranked[0].risk, "keep");
    assert_eq!(ranked[1].area, Some(Area::Codex));
    let mut end = start.clone();
    end.time += 300_000;
    end.rows[3].bytes += 64 * MB;
    let rows = changes(&[&start, &end]);
    let ranked = suggest(&rows, &[], &drives, end.time);
    assert_eq!(ranked[0].area, Some(Area::Npm));
    assert_eq!(ranked[0].change_bytes, Some(64 * MB as i128));
    assert_eq!(ranked.len(), 3);
}

#[test]
fn pairing_cannot_combine_distinct_tasks_or_conflicting_origins() {
    let mut a = point(0);
    a.phase = Phase::Start;
    a.run_id = Some(Uuid::new_v4());
    a.source = Some(Source::Codex);
    let mut b = a.clone();
    b.phase = Phase::End;
    b.time += 5;
    b.source = Some(Source::Orca);
    assert!(interval(&[&a, &b]).is_none());
    b.source = a.source;
    b.run_id = Some(Uuid::new_v4());
    assert!(interval(&[&a, &b]).is_none());
    b.run_id = a.run_id;
    b.serial = 2;
    assert!(interval(&[&a, &b]).unwrap().free_change_bytes.is_none());
    b.rows[1].id = b.rows[0].id;
    assert!(!b.valid());
}

#[test]
fn first_use_can_surface_todays_bin_copies_without_claiming_disk_growth() {
    // Pick a local noon so the boundary checks work in any Windows time zone.
    let now = (0..48)
        .map(|hour| point(hour * 3600).time)
        .find(|t| local_time(*t).wHour == 12)
        .unwrap();
    let item = |when, bytes| recycle::Item {
        name: "review-42".into(),
        directory: true,
        deleted_at_ms: when,
        logical_bytes: bytes,
        possible_match: false,
    };
    let mut bin = recycle::Recycled {
        items: vec![
            item(Some(now), Some(700 * MB)),
            item(Some(now - 600_000), Some(650 * MB)),
            item(None, None),
            item(Some(now - DAY_MS), Some(500 * MB)),
            item(Some(now + 1), Some(10 * MB)),
        ],
        ..Default::default()
    };
    let mut r = report(now);
    r.copy_bin = bin_groups(&mut bin, 'C', &[], None, now);
    let drive = Drive {
        letter: 'C',
        serial: 1,
        total: 500_000 * MB,
        free: 3_000 * MB,
        bin: Some(Bin {
            items: 7,
            logical_bytes: 2_100 * MB,
        }),
    };
    r.drives = vec![drive.reading(None, b'C')];
    let t = build(&[], &r, None, false);
    assert_eq!(t.observations, 0);
    assert!(t.free_change_bytes.is_none() && t.latest_pair.is_none());
    let c = &t.copies[0];
    assert_eq!(c.recycled_items, 5);
    assert!(c.recycled_logical_bytes.is_none());
    assert_eq!(c.possible_matches, 0);
    let a = c.recycled_today.unwrap();
    assert_eq!(a.items, 2);
    assert_eq!(a.logical_bytes, Some(1350 * MB));
    assert_eq!((a.first_ms, a.last_ms), (now - 600_000, now));
    let mut sample = point(0);
    sample.rows = vec![row(Area::Docker, 1, 46_000)];
    let advice = suggest(&changes(&[&sample]), &t.copies, &r.drives, now);
    assert_eq!(advice[0].action, "bin");
    assert_eq!(advice[0].bytes, 2100 * MB);
    assert_eq!(advice[0].basis, "logical");
    assert!(advice[0].change_bytes.is_none());
    assert!(advice[0].note.contains("2 份"));
    assert!(t.headline().unwrap().contains("移入回收站仍占原盘"));
    bin.items[0].logical_bytes = None;
    bin.partial = true;
    let partial = bin_groups(&mut bin, 'C', &[], None, now);
    assert!(partial[0].partial);
    assert!(partial[0].today.unwrap().logical_bytes.is_none());
    assert!(
        bin_groups(&mut bin, 'C', &[], None, now + 2 * DAY_MS)[0]
            .today
            .is_none()
    );
}
