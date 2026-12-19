use super::*;

#[test]
fn truncated_home_listing_is_not_evidence_of_directory_replacement() {
    use std::{fs, time::Duration};

    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    disk::directory_id(&target).unwrap();
    let root = target.join(Uuid::new_v4().to_string());
    let paths = [root.clone(), root.join("tmp"), root.join("work")];
    let ids = paths.each_ref().map(|path| {
        fs::create_dir(path).unwrap();
        disk::directory_id(path).unwrap()
    });
    let expired = Budget {
        max_duration: Duration::ZERO,
        ..Budget::default()
    };
    let limited = Budget {
        max_entries: 1,
        ..Budget::default()
    };
    let full = disk_sample(&root, ids, Budget::default(), None, None);
    let timeout = disk_sample(&root, ids, expired, None, None);
    let partial = disk_sample(&root, ids, limited, None, None);
    let wrong_binding = [ids[0], ids[2], ids[1]];
    let changed = disk_sample(&root, wrong_binding, expired, None, None);
    for (path, id) in paths.iter().zip(ids).rev() {
        assert_eq!(disk::directory_id(path).unwrap(), id);
        fs::remove_dir(path).unwrap();
    }

    assert_eq!(full.logical_bytes, Some(0));
    for (reading, reason) in [(timeout, "time_limit"), (partial, "entry_limit")] {
        assert_eq!(reading.logical_bytes, None);
        assert_eq!(reading.allocated_bytes, None);
        assert!(reading.warnings.iter().any(|w| w == reason), "{reading:?}");
        assert!(reading.warnings.iter().any(|w| w == "scan_limit"));
        assert!(!reading.warnings.iter().any(|w| w == "identity_changed"));
    }
    assert_eq!(changed.logical_bytes, None);
    assert_eq!(changed.warnings, ["identity_changed"]);
}

const M: u64 = 1 << 20;
pub(super) fn trace(readings: &[u64]) -> Trace {
    Trace {
        schema_version: 1,
        provisional: false,
        run_id: Uuid::new_v4(),
        root_elapsed_ms: 50,
        watch_seconds: 60,
        coarsened: false,
        sampler_failed: false,
        points: readings
            .iter()
            .enumerate()
            .map(|(i, &m)| Point {
                after_exit: true,
                gap_before: false,
                offset_ms: (i as u64 + 1) * 2000,
                memory: Some(Memory::new(
                    1,
                    vec![Member {
                        instance: 1,
                        pid: 900,
                        name: Some("test.exe".into()),
                        private_bytes: m * M,
                        working_set_bytes: (32 + i as u64) * M,
                    }],
                )),
                disk: Disk {
                    logical_bytes: Some(m * M),
                    allocated_bytes: Some(0),
                    temp_bytes: Some(m * M),
                    work_bytes: Some(0),
                    ..Default::default()
                },
            })
            .collect(),
    }
}

#[test]
fn growth_requires_a_sustained_per_instance_rise_not_a_peak() {
    let a = trace(&[32, 34, 36, 38, 40]);
    assert!(a.valid() && a.complete());
    let s = a.summary();
    assert_eq!(s.growing_at_end, 1);
    assert_eq!(s.signals[0].growth_bytes, Some(8 * M));
    assert_eq!(s.signals[0].growth_span_ms, Some(8000));
    assert_eq!(s.post_logical_delta_bytes, Some(8 * M as i128));
    assert_eq!(s.post_allocated_delta_bytes, Some(0));
    for ns in [
        &[16][..],
        &[16, 160, 16, 16, 16],
        &[32, 36, 40, 44],
        &[32, 33, 34, 35, 36],
        &[16, 20, 22, 28, 28],
        &[32, 36, 40, 44, 48, 16],
        &[32, 32, 32, 32, 32],
    ] {
        assert_eq!(trace(ns).summary().growing_at_end, 0, "{ns:?}");
    }
    let mut fast = trace(&[1, 3, 5, 7, 9]);
    fast.points.last_mut().unwrap().offset_ms = 9500;
    assert_eq!(fast.summary().growing_at_end, 0);
}

#[test]
fn a_growth_episode_can_settle_return_or_keep_rising_without_reusing_old_evidence() {
    let plateau = trace(&[16, 20, 24, 28, 32, 32, 32, 32]);
    let report = serde_json::to_value(plateau.summary()).unwrap();
    let s = &report["signals"][0];
    assert_eq!(s["trend"], "high_plateau");
    assert_eq!(report["growing_at_end"], 0);
    assert_eq!(report["high_plateau_at_end"], 1);
    assert_eq!(s["recent_rise"]["from_ms"], 2050);
    assert_eq!(s["recent_rise"]["to_ms"], 10050);
    assert_eq!(s["recent_rise"]["from_bytes"], 16 * M);
    assert_eq!(s["recent_rise"]["to_bytes"], 32 * M);
    assert_eq!(s["recent_rise"]["after_samples"], 3);
    let recovered = trace(&[16, 20, 24, 28, 32, 16, 16, 16]);
    let report = serde_json::to_value(recovered.summary()).unwrap();
    assert_eq!(report["signals"][0]["trend"], "declined");
    assert_eq!(report["signals"][0]["recent_rise"]["to_bytes"], 32 * M);
    assert_eq!(report["high_plateau_at_end"], 0);
    for readings in [
        &[16, 32, 32, 32, 32, 32, 32, 32][..],
        &[16, 20, 24, 28, 32, 32, 32],
        &[16, 20, 24, 28, 32, 16, 32, 32, 32],
        &[16, 20, 24, 28, 32, 30, 31, 32],
    ] {
        let report = serde_json::to_value(trace(readings).summary()).unwrap();
        assert_eq!(report["high_plateau_at_end"], 0, "{readings:?}");
    }
    let mut gap = plateau;
    gap.points[5].memory = None;
    let report = serde_json::to_value(gap.summary()).unwrap();
    assert!(report["signals"][0]["recent_rise"].is_null());
    assert_eq!(report["high_plateau_at_end"], 0);
}

#[test]
fn slow_growth_needs_both_rising_floors_and_typical_values_across_two_minutes() {
    let gradual = |values: &[u64]| {
        let mut t = trace(values);
        t.watch_seconds = 240;
        for (i, p) in t.points.iter_mut().enumerate() {
            p.offset_ms = 2000 + i as u64 * 10_000;
        }
        assert!(t.valid());
        t
    };
    let mut t = gradual(&[
        10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13,
    ]);
    let view = |t: &Trace| serde_json::to_value(t.summary()).unwrap();
    let a = view(&t);
    assert_eq!(a["slow_rise_at_end"], 1);
    assert_eq!(a["signals"][0]["trend"], "slow_rise");
    assert_eq!(a["signals"][0]["slow_rise"]["span_ms"], 150000);
    for key in ["minima_bytes", "medians_bytes"] {
        assert_eq!(
            a["signals"][0]["slow_rise"][key],
            serde_json::json!([10 * M, 11 * M, 12 * M, 13 * M])
        );
    }
    for values in [
        [
            10, 16, 16, 16, 11, 16, 16, 16, 12, 16, 16, 16, 13, 16, 16, 16,
        ],
        [
            10, 11, 11, 12, 10, 12, 12, 13, 10, 13, 13, 14, 10, 14, 14, 15,
        ],
        [
            10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 10,
        ],
    ] {
        assert_eq!(view(&gradual(&values))["slow_rise_at_end"], 0);
    }
    t.points[6].gap_before = true;
    t.coarsened = true;
    assert_eq!(view(&t)["slow_rise_at_end"], 0);
    t.points[6].gap_before = false;
    for p in &mut t.points {
        p.offset_ms = 2000 + (p.offset_ms - 2000) / 2;
    }
    assert_eq!(view(&t)["slow_rise_at_end"], 0);
    // A single long gap cannot turn a short burst into a slow trend.
    t.points[15].offset_ms += 100000;
    assert_eq!(view(&t)["slow_rise_at_end"], 0);
}

#[test]
fn recycled_pid_missing_members_and_removed_intervals_break_a_series() {
    let mut recycled = trace(&[16, 20, 24, 28, 32]);
    for p in &mut recycled.points[2..] {
        p.memory.as_mut().unwrap().processes[0].instance = 2
    }
    assert!(recycled.valid());
    let s = recycled.summary();
    assert_eq!(s.growing_at_end, 0);
    assert_eq!(s.signals.len(), 2);
    assert_eq!(s.signals[0].present_at_end, Some(true));
    assert_eq!(s.signals[1].present_at_end, Some(false));
    let mut gap = trace(&[16, 20, 24, 28, 32]);
    gap.coarsened = true;
    gap.points[2].gap_before = true;
    assert!(gap.valid());
    assert_eq!(gap.summary().growing_at_end, 0);
    let mut unavailable = trace(&[16, 20, 24, 28, 32]);
    unavailable.points[1].memory = None;
    assert!(unavailable.valid() && !unavailable.complete());
    assert_eq!(unavailable.summary().growing_at_end, 0);
    let mut partial = trace(&[16, 20, 24, 28, 32]);
    let members = partial.points[2].memory.take().unwrap().processes;
    partial.points[2].memory = Some(Memory::new(2, members));
    assert!(partial.valid() && !partial.complete());
    assert!(
        partial.points[2]
            .memory
            .as_ref()
            .unwrap()
            .private_bytes
            .is_none()
    );
    assert_eq!(partial.summary().growing_at_end, 0);
}

#[test]
fn working_set_or_group_growth_is_not_an_individual_leak() {
    let mut t = trace(&[16, 16, 16, 16, 16]);
    for (i, p) in t.points.iter_mut().enumerate() {
        let mut items = p.memory.take().unwrap().processes;
        for j in 0..i {
            items.push(Member {
                pid: 10 + j as u32,
                instance: 2 + j as u32,
                name: None,
                private_bytes: 8 * M,
                working_set_bytes: 16 * M,
            });
        }
        p.memory = Some(Memory::new(items.len(), items));
    }
    assert!(t.valid());
    assert_eq!(t.summary().last_private_bytes, Some(48 * M));
    assert_eq!(t.summary().max_sampled_process_count, Some(5));
    assert_eq!(t.summary().max_sampled_private_bytes, Some(48 * M));
    assert_eq!(t.summary().max_sampled_working_set_sum_bytes, Some(100 * M));
    assert_eq!(t.summary().growing_at_end, 0);
    assert_eq!(t.summary().signals[0].trend, Trend::Stable);
}

#[test]
fn empty_and_missing_end_are_distinct_and_do_not_keep_live_alerts() {
    let mut t = trace(&[12, 16, 20, 24, 28, 32]);
    t.points[5].memory = None;
    assert_eq!(t.summary().signals[0].present_at_end, None);
    assert_eq!(t.summary().last_private_bytes, None);
    assert_eq!(t.summary().growing_at_end, 0);
    t.points[5].memory = Some(Memory::new(0, Vec::new()));
    assert_eq!(t.summary().signals[0].present_at_end, Some(false));
    assert_eq!(t.summary().last_private_bytes, Some(0));
    assert_eq!(t.summary().max_sampled_private_bytes, Some(28 * M));
    assert_eq!(t.summary().signals[0].trend, Trend::Growing);
    assert_eq!(t.summary().growing_at_end, 0);
    t.points[1].disk = Disk::unknown("scan_limit");
    assert!(!t.complete());
    assert!(t.summary().post_logical_delta_bytes.is_none());
    assert_eq!(t.summary().post_allocated_delta_bytes, None);
}

#[test]
fn separate_directory_intervals_respect_gaps_and_different_allocation_peaks() {
    let mut t = trace(&[2, 7, 9, 9]);
    t.schema_version = TRACE_VERSION;
    t.root_elapsed_ms = 2500;
    t.points[0].after_exit = false;
    for (p, allocated) in t.points.iter_mut().zip([1, 2, 8, 4]) {
        let n = p.disk.logical_bytes.unwrap();
        p.disk.allocated_bytes = Some(allocated * M);
        p.disk.breakdown = Some(Directories {
            temp: Usage {
                logical_bytes: n,
                allocated_bytes: p.disk.allocated_bytes,
                file_count: 1,
                dependency_bytes: n,
                ..Default::default()
            },
            work: Usage {
                allocated_bytes: Some(0),
                ..Default::default()
            },
        });
    }
    assert!(t.valid());
    let s = t.summary();
    let observed = s.observed_directory_delta.unwrap();
    assert_eq!(observed.temp.logical_bytes, i128::from(7 * M));
    assert_eq!(observed.temp.allocated_bytes, Some(i128::from(3 * M)));
    assert_eq!(
        s.post_directory_delta.unwrap().temp.logical_bytes,
        i128::from(2 * M)
    );
    let dirs = s.directory_trends.unwrap();
    assert!(dirs.work.largest_file_growth.is_none());
    assert_eq!(dirs.temp.max_sampled_logical_bytes, 9 * M);
    assert_eq!(dirs.temp.max_sampled_allocated_bytes, Some(8 * M));
    let files = dirs.temp.largest_file_growth.unwrap();
    let allocation = dirs.temp.largest_allocation_growth.unwrap();
    assert_eq!((files.from_ms, files.to_ms), (2000, 6500));
    assert_eq!(files.change.dependency_bytes, i128::from(5 * M));
    assert_eq!((allocation.from_ms, allocation.to_ms), (6500, 8500));
    assert_eq!(allocation.change.allocated_bytes, Some(i128::from(6 * M)));
    t.points[1].disk.allocated_bytes = None;
    t.points[1]
        .disk
        .breakdown
        .as_mut()
        .unwrap()
        .temp
        .allocated_bytes = None;
    assert!(t.valid());
    let s = t.summary();
    let observed = s.observed_directory_delta.unwrap();
    assert_eq!(observed.temp.logical_bytes, i128::from(7 * M));
    assert_eq!(observed.temp.allocated_bytes, None);
    assert_eq!(observed.work.allocated_bytes, Some(0));
    assert!(
        s.directory_trends
            .unwrap()
            .temp
            .largest_allocation_growth
            .is_none()
    );
    t.coarsened = true;
    t.points[1].gap_before = true;
    assert!(t.valid());
    let s = t.summary();
    assert!(s.observed_directory_delta.is_none());
    assert_eq!(
        s.directory_trends
            .unwrap()
            .temp
            .largest_file_growth
            .unwrap()
            .from_ms,
        6500
    );
    t.points[1].disk = Disk::unknown("scan_limit");
    assert!(t.valid());
    let s = t.summary();
    assert!(
        s.directory_trends
            .unwrap()
            .temp
            .largest_file_growth
            .is_none()
    );
    assert!(s.observed_directory_delta.is_none() && s.post_directory_delta.is_none());
}

#[test]
fn reject_an_inconsistent_breakdown_without_guessing_the_composition_of_old_samples() {
    let mut t = trace(&[1, 2]);
    assert!(t.valid());
    assert!(t.summary().observed_directory_delta.is_none());
    t.schema_version = TRACE_VERSION;
    assert!(!t.valid());
    for p in &mut t.points {
        let n = p.disk.logical_bytes.unwrap();
        let empty = Usage {
            allocated_bytes: Some(0),
            ..Default::default()
        };
        p.disk.breakdown = Some(Directories {
            temp: Usage {
                logical_bytes: n,
                file_count: 1,
                other_bytes: n,
                ..empty
            },
            work: empty,
        });
    }
    assert!(t.valid());
    let original = t.points[0].disk.clone();
    let mut mutate = |edit: fn(&mut Directories<Usage<u64>>)| {
        let mut bad = original.clone();
        edit(bad.breakdown.as_mut().unwrap());
        t.points[0].disk = bad;
        assert!(!t.valid());
    };
    mutate(|d| d.temp.other_bytes = 0);
    mutate(|d| d.temp.logical_bytes = u64::MAX);
    mutate(|d| d.temp.protected_bytes = u64::MAX);
    mutate(|d| d.temp.file_count = 0);
    mutate(|d| d.temp.allocated_bytes = Some(1));
    mutate(|d| d.work.file_count = u64::MAX);
    mutate(|d| {
        d.temp.allocated_bytes = Some(u64::MAX);
        d.work.file_count = 1;
        d.work.allocated_bytes = Some(1);
    });
    t.points[0].disk = original;
    t.points[0].disk.shared = true;
    assert!(!t.valid());
    t.points[0].disk.shared = false;
    t.schema_version = 1;
    assert!(!t.valid());
}

#[test]
fn inconsistent_or_unsafe_saved_points_are_rejected() {
    let original = trace(&[12, 13, 14, 15, 16]);
    let mut t: Trace = serde_json::from_slice(&serde_json::to_vec(&original).unwrap()).unwrap();
    assert!(t.valid());
    t.points[0].memory.as_mut().unwrap().processes[0].name = Some("C:\\fake.exe".into());
    assert!(!t.valid());
    t.points[0] = original.points[0].clone();
    t.points[1].memory.as_mut().unwrap().processes[0].pid = 55;
    assert!(!t.valid());
    t.points[1] = original.points[1].clone();
    t.points[0].disk.logical_bytes = Some(1);
    assert!(!t.valid());
    t.points[0] = original.points[0].clone();
    t.points[1].offset_ms = t.points[0].offset_ms;
    assert!(!t.valid());
    t.points[1] = original.points[1].clone();
    t.points[4].offset_ms = u64::MAX;
    assert!(!t.valid());
}

#[test]
fn slower_cyclic_retention_requires_four_higher_minima_across_a_minute() {
    let cycles = |ns: &[u64]| {
        let mut t = trace(ns);
        t.watch_seconds = 120;
        for (i, p) in t.points.iter_mut().enumerate() {
            p.offset_ms = 2000 + 6000 * i as u64;
        }
        t
    };
    let base = || cycles(&[10, 24, 10, 13, 27, 13, 16, 30, 16, 19, 33, 19]);
    let mut t = base();
    assert!(t.valid());
    let s = t.summary();
    assert_eq!(s.growing_at_end, 0);
    assert_eq!(s.rising_floor_at_end, 1);
    assert_eq!(s.signals[0].trend, Trend::RisingFloor);
    let lows = s.signals[0].floor_rise.as_ref().unwrap();
    assert_eq!(lows.minima_bytes, [10 * M, 13 * M, 16 * M, 19 * M]);
    assert_eq!(lows.span_ms, 66000);
    t.points.push(Point {
        offset_ms: 74000,
        memory: Some(Memory::new(0, vec![])),
        ..t.points[0].clone()
    });
    assert!(t.valid());
    assert_eq!(t.summary().rising_floor_at_end, 0);
    assert_eq!(t.summary().signals[0].present_at_end, Some(false));
    assert_eq!(t.summary().signals[0].trend, Trend::RisingFloor);
    for ns in [
        [10, 24, 10, 10, 27, 10, 10, 30, 10, 10, 33, 10],
        [10, 24, 10, 13, 27, 13, 13, 30, 13, 19, 33, 19],
        [10, 24, 10, 11, 27, 11, 12, 30, 12, 13, 33, 13],
        [10, 24, 10, 13, 27, 13, 16, 30, 16, 19, 33, 9],
    ] {
        assert_eq!(cycles(&ns).summary().rising_floor_at_end, 0, "{ns:?}");
    }
    let mut gap = base();
    gap.coarsened = true;
    gap.points[5].gap_before = true;
    assert_eq!(gap.summary().rising_floor_at_end, 0);
    let mut missing = base();
    missing.points[3].memory = None;
    assert_eq!(missing.summary().rising_floor_at_end, 0);
    let mut fast = base();
    for p in &mut fast.points {
        p.offset_ms = p.offset_ms / 2 + 1000;
    }
    assert!(fast.valid());
    assert_eq!(fast.summary().rising_floor_at_end, 0);
    let first_spike = cycles(&[96, 10, 24, 10, 13, 27, 13, 16, 30, 16, 19, 33, 19]);
    assert_eq!(first_spike.summary().rising_floor_at_end, 1);
}
