use super::{HashMap, Member, Memory, Serialize, Trace};

const MIB: u64 = 1024 * 1024;
const MIN_STEP: u64 = 256 * 1024;
const MIN_RISE: u64 = 8 * MIB;
// Allow for timer jitter across four two-second intervals.
const MIN_SPAN_MS: u64 = 7800;
const MIN_STEPS: usize = 4;
const FLOOR_GROUPS: usize = 4;
const GROUP_SIZE: usize = 3;
const FLOOR_SPAN_MS: u64 = 60_000;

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
}

#[derive(Clone, Debug, Serialize)]
pub struct FloorRise {
    pub span_ms: u64,
    pub minima_bytes: [u64; FLOOR_GROUPS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trend {
    Growing,
    RisingFloor,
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
    pub growth_before_exit: bool,
    pub observed_logical_delta_bytes: Option<i128>,
    pub observed_allocated_delta_bytes: Option<i128>,
    pub post_logical_delta_bytes: Option<i128>,
    pub post_allocated_delta_bytes: Option<i128>,
    pub signals: Vec<Signal>,
}

pub(super) fn delta(a: Option<u64>, b: Option<u64>) -> Option<i128> {
    Some(i128::from(b?) - i128::from(a?))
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
    }
    // A second, deliberately separate indication for cyclic workloads. Read
    // only a continuous suffix of this process's series. A single rising peak
    // or a growing group of independent workers cannot raise all four floors.
    fn floor_rise(&self, t: &Trace) -> Option<FloorRise> {
        const LENGTH: usize = FLOOR_GROUPS * GROUP_SIZE;
        if self.n < LENGTH {
            return None;
        }
        let end = self.last_index + 1;
        let suffix = &t.points[end - LENGTH..end];
        let span_ms = self.last_ms - t.time(&suffix[0]);
        if span_ms < FLOOR_SPAN_MS {
            return None;
        }
        let mut minima_bytes = [u64::MAX; FLOOR_GROUPS];
        for (i, p) in suffix.iter().enumerate() {
            let item = p
                .memory
                .as_ref()?
                .processes
                .iter()
                .find(|m| m.instance == self.member.instance)?;
            let low = &mut minima_bytes[i / GROUP_SIZE];
            *low = (*low).min(item.private_bytes);
        }
        (minima_bytes
            .windows(2)
            .all(|g| g[1].saturating_sub(g[0]) >= MIB)
            && minima_bytes[FLOOR_GROUPS - 1].saturating_sub(minima_bytes[0]) >= MIN_RISE)
            .then_some(FloorRise {
                span_ms,
                minima_bytes,
            })
    }
    fn finish(self, t: &Trace, known: bool) -> Signal {
        let m = self.member;
        let span_ms = self.last_ms - self.first_ms;
        let growth = m.private_bytes - self.low;
        let duration = self.last_ms - self.since;
        let floor_rise = self.floor_rise(t);
        let trend = if self.rise >= MIN_STEPS && duration >= MIN_SPAN_MS && growth >= MIN_RISE {
            Trend::Growing
        } else if floor_rise.is_some() {
            Trend::RisingFloor
        } else if self.n < 2 || span_ms < 1000 {
            Trend::Insufficient
        } else if self.max.saturating_sub(m.private_bytes) >= MIB && m.private_bytes <= self.first {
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
            present_at_end: known.then_some(self.last_index + 1 == t.points.len()),
        }
    }
}

impl Trace {
    fn time(&self, p: &super::Point) -> u64 {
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
                !matches!(s.trend, Trend::Growing | Trend::RisingFloor),
                std::cmp::Reverse(s.growth_bytes),
                std::cmp::Reverse(s.last_bytes),
                s.instance,
            )
        });
        let growing_at_end = signals
            .iter()
            .filter(|s| s.trend == Trend::Growing && s.present_at_end == Some(true))
            .count();
        let rising_floor_at_end = signals
            .iter()
            .filter(|s| s.trend == Trend::RisingFloor && s.present_at_end == Some(true))
            .count();
        let growth_before_exit = signals.iter().any(|p| {
            matches!(p.trend, Trend::Growing | Trend::RisingFloor)
                && p.present_at_end == Some(false)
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
            growing_at_end,
            rising_floor_at_end,
            growth_before_exit,
            signals,
            observed_logical_delta_bytes: change(&self.points, |d| d.logical_bytes),
            observed_allocated_delta_bytes: change(&self.points, |d| d.allocated_bytes),
            post_logical_delta_bytes: change(post, |d| d.logical_bytes),
            post_allocated_delta_bytes: change(post, |d| d.allocated_bytes),
        }
    }
}
