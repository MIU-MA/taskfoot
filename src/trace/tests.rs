use super::*;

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
