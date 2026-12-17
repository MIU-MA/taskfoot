use super::{
    Directories, DirectoryTrend, HashMap, Member, Memory, Serialize, Trace, Usage, storage,
};

const MIB: u64 = 1024 * 1024;
const MIN_STEP: u64 = 256 * 1024;
const MIN_RISE: u64 = 8 * MIB;
// Allow for timer jitter across four two-second intervals.
const MIN_SPAN_MS: u64 = 7800;
const MIN_STEPS: usize = 4;
const FLOOR_GROUPS: usize = 4;
const GROUP_SIZE: usize = 3;
const FLOOR_SPAN_MS: u64 = 60_000;
const SLOW_GROUP_SIZE: usize = 4;
const SLOW_SPAN_MS: u64 = 120_000;
const SLOW_STEP: u64 = MIB / 2;
const SLOW_RISE: u64 = 3 * MIB;
const PLATEAU_SAMPLES: usize = 3;
const PLATEAU_MS: u64 = 5800;

#[derive(Debug, Serialize)]
pub struct GrowthRule {
    pub consecutive_steps: usize,
    pub min_step_bytes: u64,
    pub min_growth_bytes: u64,
    pub min_duration_ms: u64,
    pub floor_groups: usize,
    pub samples_per_group: usize,
    pub min_floor_step_bytes: u64,
    pub min_floor_duration_ms: u64,
    pub slow_samples_per_group: usize,
    pub min_slow_step_bytes: u64,
    pub min_slow_growth_bytes: u64,
    pub min_slow_duration_ms: u64,
    pub plateau_followup_samples: usize,
    pub min_plateau_duration_ms: u64,
    pub plateau_range_below_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct FloorRise {
    pub span_ms: u64,
    pub minima_bytes: [u64; FLOOR_GROUPS],
}

#[derive(Clone, Debug, Serialize)]
pub struct SlowRise {
    pub span_ms: u64,
    pub minima_bytes: [u64; FLOOR_GROUPS],
    pub medians_bytes: [u64; FLOOR_GROUPS],
}

/// Latest consecutive growth in this uninterrupted instance. Times use
/// the run's clock, including when the rise straddles the root's exit.
#[derive(Clone, Debug, Serialize)]
pub struct Rise {
    pub from_ms: u64,
    pub to_ms: u64,
    pub from_bytes: u64,
    pub to_bytes: u64,
    pub after_samples: usize,
    pub low_since_bytes: u64,
    pub high_since_bytes: u64,
}

impl Rise {
    fn plateau(&self, now: u64) -> bool {
        self.after_samples >= PLATEAU_SAMPLES
            && now - self.to_ms >= PLATEAU_MS
            && self.high_since_bytes - self.low_since_bytes < MIB
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trend {
    Growing,
    RisingFloor,
    SlowRise,
    HighPlateau,
    Declined,
    Stable,
    Variable,
    Insufficient,
}
impl Trend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Growing => "持续增长，建议排查",
            Self::RisingFloor => "低位抬升，建议排查",
            Self::SlowRise => "缓慢抬升，建议复查",
            Self::HighPlateau => "增长后高位趋稳",
            Self::Declined => "已回落",
            Self::Stable => "相对稳定",
            Self::Variable => "有波动",
            Self::Insufficient => "样本不足",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Signal {
    pub instance: u32,
    pub pid: u32,
    pub name: Option<String>,
    pub trend: Trend,
    pub samples: usize,
    pub span_ms: u64,
    pub first_bytes: u64,
    pub last_bytes: u64,
    pub max_bytes: u64,
    pub growth_bytes: Option<u64>,
    pub growth_span_ms: Option<u64>,
    pub floor_rise: Option<FloorRise>,
    pub slow_rise: Option<SlowRise>,
    pub recent_rise: Option<Rise>,
    /// None if the final membership is not known. This is a historical flag.
    pub present_at_end: Option<bool>,
}

impl Signal {
    pub fn label(&self) -> &'static str {
        match (self.trend, self.present_at_end) {
            (Trend::Growing, Some(false)) => "离开前曾持续增长",
            (Trend::Growing, None) => "曾持续增长",
            (Trend::RisingFloor, Some(false)) => "离开前低位抬升",
            (Trend::RisingFloor, None) => "曾出现低位抬升",
            (Trend::SlowRise, Some(false)) => "离开前缓慢抬升",
            (Trend::SlowRise, None) => "曾出现缓慢抬升",
            (Trend::HighPlateau, Some(false)) => "离开前高位趋稳",
            (Trend::HighPlateau, None) => "曾在高位趋稳",
            _ => self.trend.label(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub growth_rule: GrowthRule,
    pub samples: usize,
    pub post_samples: usize,
    pub last_after_ms: Option<u64>,
    pub last_process_count: Option<usize>,
    pub last_private_bytes: Option<u64>,
    pub last_working_set_sum_bytes: Option<u64>,
    pub max_sampled_process_count: Option<usize>,
    pub max_sampled_private_bytes: Option<u64>,
    pub max_sampled_working_set_sum_bytes: Option<u64>,
    pub max_sampled_logical_bytes: Option<u64>,
    pub max_sampled_allocated_bytes: Option<u64>,
    pub growing_at_end: usize,
    pub rising_floor_at_end: usize,
    pub slow_rise_at_end: usize,
    pub high_plateau_at_end: usize,
    pub growth_before_exit: bool,
    pub observed_logical_delta_bytes: Option<i128>,
    pub observed_allocated_delta_bytes: Option<i128>,
    pub post_logical_delta_bytes: Option<i128>,
    pub post_allocated_delta_bytes: Option<i128>,
    pub observed_directory_delta: Option<Directories<Usage<i128>>>,
    pub post_directory_delta: Option<Directories<Usage<i128>>>,
    pub directory_trends: Option<Directories<DirectoryTrend>>,
    pub signals: Vec<Signal>,
}

pub(super) fn delta(a: Option<u64>, b: Option<u64>) -> Option<i128> {
    Some(i128::from(b?) - i128::from(a?))
}

fn rising(values: &[u64; FLOOR_GROUPS], step: u64, total: u64) -> bool {
    values.windows(2).all(|v| v[1].saturating_sub(v[0]) >= step)
        && values[FLOOR_GROUPS - 1].saturating_sub(values[0]) >= total
}

struct Series<'a> {
    member: &'a Member,
    first: u64,
    first_ms: u64,
    last_ms: u64,
    last_index: usize,
    min: u64,
    max: u64,
    n: usize,
    rise: usize,
    low: u64,
    since: u64,
    recent_rise: Option<Rise>,
}

impl<'a> Series<'a> {
    fn new(m: &'a Member, i: usize, ms: u64) -> Self {
        let v = m.private_bytes;
        Self {
            member: m,
            first: v,
            first_ms: ms,
            last_ms: ms,
            last_index: i,
            min: v,
            max: v,
            n: 1,
            rise: 0,
            low: v,
            since: ms,
            recent_rise: None,
        }
    }
    fn append(&mut self, m: &'a Member, i: usize, ms: u64) {
        if self.last_index + 1 != i {
            *self = Self::new(m, i, ms);
            return;
        }
        self.n += 1;
        self.min = self.min.min(m.private_bytes);
        self.max = self.max.max(m.private_bytes);
        if m.private_bytes.saturating_sub(self.member.private_bytes) >= MIN_STEP {
            self.rise += 1;
        } else {
            self.rise = 0;
            self.low = m.private_bytes;
            self.since = ms;
        }
        self.member = m;
        self.last_ms = ms;
        self.last_index = i;
        if self.rise >= MIN_STEPS
            && ms - self.since >= MIN_SPAN_MS
            && m.private_bytes - self.low >= MIN_RISE
        {
            self.recent_rise = Some(Rise {
                from_ms: self.since,
                to_ms: ms,
                from_bytes: self.low,
                to_bytes: m.private_bytes,
                after_samples: 0,
                low_since_bytes: m.private_bytes,
                high_since_bytes: m.private_bytes,
            });
        } else if let Some(rise) = &mut self.recent_rise {
            rise.after_samples += 1;
            rise.low_since_bytes = rise.low_since_bytes.min(m.private_bytes);
            rise.high_since_bytes = rise.high_since_bytes.max(m.private_bytes);
        }
    }
    // Only a continuous suffix of this instance can be evidence. Recycled
    // PIDs, incomplete membership and thinned samples reset the Series.
    fn window<const N: usize>(&self, t: &Trace, minimum_ms: u64) -> Option<([u64; N], u64)> {
        if self.n < N {
            return None;
        }
        let end = self.last_index + 1;
        let suffix = &t.points[end - N..end];
        let span = self.last_ms - t.time(&suffix[0]);
        if span < minimum_ms
            || suffix
                .windows(2)
                .any(|pair| t.time(&pair[1]) - t.time(&pair[0]) > span / 4)
        {
            return None;
        }
        let mut values = [0; N];
        for (slot, p) in values.iter_mut().zip(suffix) {
            *slot = p
                .memory
                .as_ref()?
                .processes
                .iter()
                .find(|m| m.instance == self.member.instance)?
                .private_bytes;
        }
        Some((values, span))
    }

    fn floor_rise(&self, t: &Trace) -> Option<FloorRise> {
        let (values, span_ms) = self.window::<{ FLOOR_GROUPS * GROUP_SIZE }>(t, FLOOR_SPAN_MS)?;
        let groups = values.as_chunks::<GROUP_SIZE>().0;
        let minima_bytes = std::array::from_fn(|i| *groups[i].iter().min().unwrap());
        rising(&minima_bytes, MIB, MIN_RISE).then_some(FloorRise {
            span_ms,
            minima_bytes,
        })
    }

    fn slow_rise(&self, t: &Trace) -> Option<SlowRise> {
        let (values, span_ms) =
            self.window::<{ FLOOR_GROUPS * SLOW_GROUP_SIZE }>(t, SLOW_SPAN_MS)?;
        let mut minima_bytes = [0; FLOOR_GROUPS];
        let mut medians_bytes = [0; FLOOR_GROUPS];
        for (i, mut group) in values
            .as_chunks::<SLOW_GROUP_SIZE>()
            .0
            .iter()
            .copied()
            .enumerate()
        {
            group.sort_unstable();
            minima_bytes[i] = group[0];
            medians_bytes[i] = group[1].midpoint(group[2]);
        }
        (rising(&minima_bytes, SLOW_STEP, SLOW_RISE)
            && rising(&medians_bytes, SLOW_STEP, SLOW_RISE))
        .then_some(SlowRise {
            span_ms,
            minima_bytes,
            medians_bytes,
        })
    }
    fn finish(self, t: &Trace, known: bool) -> Signal {
        let m = self.member;
        let span_ms = self.last_ms - self.first_ms;
        let growth = m.private_bytes - self.low;
        let duration = self.last_ms - self.since;
        let floor_rise = self.floor_rise(t);
        let growing = self
            .recent_rise
            .as_ref()
            .is_some_and(|r| r.after_samples == 0);
        let slow_rise = if growing || floor_rise.is_some() {
            None
        } else {
            self.slow_rise(t)
        };
        let trend = if growing {
            Trend::Growing
        } else if self
            .recent_rise
            .as_ref()
            .is_some_and(|r| r.plateau(self.last_ms))
        {
            Trend::HighPlateau
        } else if floor_rise.is_some() {
            Trend::RisingFloor
        } else if slow_rise.is_some() {
            Trend::SlowRise
        } else if self.n < 2 || span_ms < 1000 {
            Trend::Insufficient
        } else if self.max.saturating_sub(m.private_bytes) >= MIB
            && (m.private_bytes <= self.first
                || self
                    .recent_rise
                    .as_ref()
                    .is_some_and(|r| m.private_bytes.saturating_sub(r.from_bytes) < MIB))
        {
            Trend::Declined
        } else if self.n >= 3 && span_ms >= 3500 && self.max - self.min < MIB {
            Trend::Stable
        } else if self.max - self.min < MIB {
            Trend::Insufficient
        } else {
            Trend::Variable
        };
        Signal {
            instance: m.instance,
            pid: m.pid,
            name: m.name.clone(),
            trend,
            samples: self.n,
            span_ms,
            first_bytes: self.first,
            last_bytes: m.private_bytes,
            max_bytes: self.max,
            growth_bytes: (trend == Trend::Growing).then_some(growth),
            growth_span_ms: (trend == Trend::Growing).then_some(duration),
            floor_rise,
            slow_rise,
            recent_rise: self.recent_rise,
            present_at_end: known.then_some(self.last_index + 1 == t.points.len()),
        }
    }
}

impl Trace {
    pub(super) fn time(&self, p: &super::Point) -> u64 {
        if p.after_exit {
            self.root_elapsed_ms.saturating_add(p.offset_ms)
        } else {
            p.offset_ms
        }
    }
    pub fn summary(&self) -> Summary {
        let last = self.points.last().expect("validated trace");
        let last_memory = last.memory.as_ref();
        let known = last_memory.is_some_and(Memory::complete);
        let mut series = HashMap::new();
        for (i, p) in self.points.iter().enumerate() {
            let Some(mem) = p.memory.as_ref().filter(|m| m.complete()) else {
                continue;
            };
            let ms = self.time(p);
            for m in &mem.processes {
                series
                    .entry(m.instance)
                    .and_modify(|s: &mut Series<'_>| {
                        if p.gap_before {
                            *s = Series::new(m, i, ms)
                        } else {
                            s.append(m, i, ms)
                        }
                    })
                    .or_insert_with(|| Series::new(m, i, ms));
            }
        }
        let mut signals: Vec<_> = series
            .into_values()
            .map(|s| s.finish(self, known))
            .collect();
        signals.sort_unstable_by_key(|s| {
            (
                s.present_at_end != Some(true),
                match s.trend {
                    Trend::Growing | Trend::RisingFloor | Trend::SlowRise => 0,
                    Trend::HighPlateau => 1,
                    _ => 2,
                },
                std::cmp::Reverse(s.growth_bytes),
                std::cmp::Reverse(s.last_bytes),
                s.instance,
            )
        });
        let at_end = |trend| {
            signals
                .iter()
                .filter(|s| s.trend == trend && s.present_at_end == Some(true))
                .count()
        };
        let growth_before_exit = signals.iter().any(|p| {
            matches!(
                p.trend,
                Trend::Growing | Trend::RisingFloor | Trend::SlowRise | Trend::HighPlateau
            ) && p.present_at_end == Some(false)
        });
        let start = self.points.partition_point(|p| !p.after_exit);
        let post = &self.points[start..];
        let change = |points: &[super::Point], get: fn(&super::Disk) -> Option<u64>| {
            if points.len() < 2
                || !points
                    .iter()
                    .all(|p| get(&p.disk).is_some() && !p.gap_before)
            {
                return None;
            }
            delta(get(&points[0].disk), get(&last.disk))
        };
        let memory = || self.points.iter().filter_map(|p| p.memory.as_ref());
        Summary {
            growth_rule: GrowthRule {
                consecutive_steps: MIN_STEPS,
                min_step_bytes: MIN_STEP,
                min_growth_bytes: MIN_RISE,
                min_duration_ms: MIN_SPAN_MS,
                floor_groups: FLOOR_GROUPS,
                samples_per_group: GROUP_SIZE,
                min_floor_step_bytes: MIB,
                min_floor_duration_ms: FLOOR_SPAN_MS,
                slow_samples_per_group: SLOW_GROUP_SIZE,
                min_slow_step_bytes: SLOW_STEP,
                min_slow_growth_bytes: SLOW_RISE,
                min_slow_duration_ms: SLOW_SPAN_MS,
                plateau_followup_samples: PLATEAU_SAMPLES,
                min_plateau_duration_ms: PLATEAU_MS,
                plateau_range_below_bytes: MIB,
            },
            samples: self.points.len(),
            post_samples: post.len(),
            last_after_ms: last.after_exit.then_some(last.offset_ms),
            last_process_count: last_memory.map(|m| m.process_count),
            last_private_bytes: last_memory.and_then(|m| m.private_bytes),
            last_working_set_sum_bytes: last_memory.and_then(|m| m.working_set_sum_bytes),
            max_sampled_process_count: memory().map(|m| m.process_count).max(),
            max_sampled_private_bytes: memory().filter_map(|m| m.private_bytes).max(),
            max_sampled_working_set_sum_bytes: memory()
                .filter_map(|m| m.working_set_sum_bytes)
                .max(),
            max_sampled_logical_bytes: self
                .points
                .iter()
                .filter_map(|p| p.disk.logical_bytes)
                .max(),
            max_sampled_allocated_bytes: self
                .points
                .iter()
                .filter_map(|p| p.disk.allocated_bytes)
                .max(),
            growing_at_end: at_end(Trend::Growing),
            rising_floor_at_end: at_end(Trend::RisingFloor),
            slow_rise_at_end: at_end(Trend::SlowRise),
            high_plateau_at_end: at_end(Trend::HighPlateau),
            growth_before_exit,
            signals,
            observed_logical_delta_bytes: change(&self.points, |d| d.logical_bytes),
            observed_allocated_delta_bytes: change(&self.points, |d| d.allocated_bytes),
            post_logical_delta_bytes: change(post, |d| d.logical_bytes),
            post_allocated_delta_bytes: change(post, |d| d.allocated_bytes),
            observed_directory_delta: storage::changes(&self.points),
            post_directory_delta: storage::changes(post),
            directory_trends: self.directory_trends(),
        }
    }
}
