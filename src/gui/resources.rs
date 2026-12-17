//! Task-first, native, single-pass resource view. No idle timer, web view or
//! process lookup. Missing points and intentionally thinned intervals are gaps.
use super::{
    art::Icon,
    draw::{Face::*, *},
    model::*,
    records::{elapsed, label, usage},
    view::{View, moment},
};
use taskfoot::desktop::{self, Outcome, Point, Resources, Row, Signal, Source, Trace, Trend};

fn short_stamp(row: &Row) -> String {
    let full = moment(Some(&row.started_at));
    let clock = if full.ends_with("本地") {
        full.get(5..16).unwrap_or(&full)
    } else {
        &full
    };
    format!("{}   ·   {clock}", desktop::source(row.source))
}
fn stamp(p: &Point) -> String {
    let sec = p.offset_ms as f64 / 1000.;
    let when = if p.after_exit { "退出" } else { "启动" };
    if sec < 60. {
        format!("{when} +{sec:.1}s")
    } else {
        format!(
            "{when} +{}:{:02}",
            p.offset_ms / 60000,
            p.offset_ms / 1000 % 60
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taskfoot::desktop::Disk;
    use uuid::Uuid;

    #[test]
    fn graph_preserves_elapsed_time_and_never_bridges_unknown_intervals() {
        let p = |ms, after_exit, gap_before, n| Point {
            after_exit,
            gap_before,
            offset_ms: ms,
            memory: None,
            disk: Disk {
                logical_bytes: n,
                ..Disk::default()
            },
        };
        let trace = Trace {
            schema_version: 1,
            provisional: false,
            run_id: Uuid::new_v4(),
            root_elapsed_ms: 3000,
            watch_seconds: 8,
            coarsened: true,
            sampler_failed: false,
            points: vec![
                p(1000, false, false, Some(10)),
                p(2000, false, false, Some(20)),
                p(2000, true, false, None),
                p(4000, true, false, Some(15)),
                p(8000, true, true, Some(5)),
            ],
        };
        let area = r(7, 15, 100, 40);
        assert_eq!(
            graph(area, &trace, Metric::Disk(false)),
            vec![vec![(7, 35), (17, 15)], vec![(67, 25)], vec![(107, 45)],]
        );
        assert!(graph(area, &trace, Metric::Disk(true)).is_empty());
        assert!(graph(area, &trace, Metric::Process(None, false)).is_empty());
    }
}
fn change(v: Option<i128>) -> String {
    match v {
        Some(0) => "无变化".into(),
        Some(x) if x > 0 => format!("+{}", size(x as u64)),
        Some(x) => format!("−{}", size(x.unsigned_abs() as u64)),
        None => "不可比较".into(),
    }
}

#[derive(Clone, Copy)]
enum Metric<'a> {
    Process(Option<&'a Signal>, bool),
    Group(bool),
    Disk(bool),
}
impl Metric<'_> {
    fn fields(self) -> (Action, Color, &'static str, &'static str) {
        match self {
            Self::Process(_, false) => (Action::MemoryMetric, TEAL, "私有提交", "工作集"),
            Self::Process(_, true) => (Action::MemoryMetric, TEAL, "工作集", "私有提交"),
            Self::Group(false) => (Action::MemoryMetric, TEAL, "私有提交合计", "工作集"),
            Self::Group(true) => (Action::MemoryMetric, TEAL, "工作集合计", "私有提交"),
            Self::Disk(false) => (Action::DiskMetric, LILAC, "目录文件", "NTFS 分配"),
            Self::Disk(true) => (Action::DiskMetric, LILAC, "NTFS 分配", "目录文件"),
        }
    }
    fn value(self, p: &Point) -> Option<u64> {
        match self {
            Self::Process(Some(s), ws) => {
                let mem = p
                    .memory
                    .as_ref()
                    .filter(|m| m.complete())?
                    .processes
                    .iter()
                    .find(|m| m.instance == s.instance)?;
                Some(if ws {
                    mem.working_set_bytes
                } else {
                    mem.private_bytes
                })
            }
            Self::Process(None, _) => None,
            Self::Group(false) => p.memory.as_ref()?.private_bytes,
            Self::Group(true) => p.memory.as_ref()?.working_set_sum_bytes,
            Self::Disk(false) => p.disk.logical_bytes,
            Self::Disk(true) => p.disk.allocated_bytes,
        }
    }
}
fn position(t: &Trace, p: &Point) -> u64 {
    if p.after_exit {
        t.root_elapsed_ms.saturating_add(p.offset_ms)
    } else {
        p.offset_ms
    }
}

fn graph(area: Rect, t: &Trace, metric: Metric<'_>) -> Vec<Vec<(i32, i32)>> {
    let Some(first) = t.points.first() else {
        return vec![];
    };
    let start = position(t, first);
    let span = position(t, t.points.last().unwrap()).saturating_sub(start);
    let ceiling = t
        .points
        .iter()
        .filter_map(|p| metric.value(p))
        .max()
        .unwrap_or(0)
        .max(1);
    let mut lines = Vec::new();
    let mut line = Vec::new();
    for p in &t.points {
        let value = metric.value(p);
        if (p.gap_before || value.is_none()) && !line.is_empty() {
            lines.push(std::mem::take(&mut line))
        }
        if let Some(v) = value {
            let x = if span == 0 {
                area.w / 2
            } else {
                ((position(t, p) - start) as f64 / span as f64 * area.w as f64).round() as i32
            };
            let y = (v as f64 / ceiling as f64 * area.h as f64).round() as i32;
            line.push((area.x + x, area.bottom() - y));
        }
    }
    if !line.is_empty() {
        lines.push(line)
    }
    lines
}

impl View<'_> {
    /// Shared horizontal timeline. Always a zero baseline, no smoothing, no
    /// interpolation beyond the last confirmed sample of the selected process.
    fn plot(&mut self, a: Rect, t: &Trace, metric: Metric<'_>) {
        let (key, fg, name, alt) = metric.fields();
        let tint = if matches!(metric, Metric::Disk(_)) {
            LAVENDER
        } else {
            TINT
        };
        let c = &mut self.canvas;
        c.card(a);
        self.ui.plots.push(a);
        let pad = 14;
        let switch = a.at(a.w - 94, 8, 84, 26);
        let hot = self.ui.active(switch, key);
        c.panel_alpha(
            switch,
            7,
            if hot { tint } else { WELL },
            255,
            Some((if hot { fg } else { LINE }, if hot { 140 } else { 255 })),
        );
        c.center(
            switch,
            format!("{alt} ⇄"),
            11,
            Ui,
            if hot { fg } else { DIM },
        );
        c.ellipse_alpha(a.at(pad - 2, 16, 11, 11), fg, 55);
        c.ellipse(a.at(pad, 18, 7, 7), fg);
        let label = if matches!(metric, Metric::Process(..)) && a.w >= 270 {
            format!("{name} · 最后读数")
        } else {
            name.to_owned()
        };
        c.text(
            a.at(pad + 14, 8, a.w - pad - 114, 26),
            label,
            13,
            Bold,
            TEXT,
        );
        let first = t.points.first().unwrap();
        let end = t.points.last().unwrap();
        let last = if matches!(metric, Metric::Process(..)) {
            t.points.iter().rfind(|p| metric.value(p).is_some())
        } else {
            Some(end)
        };
        let value = last.and_then(|p| metric.value(p));
        let area = a.at(pad + 2, 86, a.w - pad * 2 - 4, a.h - 114);
        let lines = graph(area, t, metric);
        if lines.is_empty() {
            c.text(a.at(pad, 35, a.w - pad * 2, 36), "—", 24, Number, DIM);
            let note = if matches!(metric, Metric::Group(..)) {
                "进程读数不完整，合计未知。"
            } else if matches!(metric, Metric::Process(..)) {
                if t.points
                    .iter()
                    .all(|p| p.memory.as_ref().is_some_and(|m| m.process_count == 0))
                {
                    "采样时作业已清空，只有峰值记录。"
                } else {
                    "未取得可核实的单进程读数。"
                }
            } else {
                "没有完整的目录读数，请复测磁盘。"
            };
            c.wrap(
                a.at(pad, area.y - a.y, a.w - pad * 2, area.h + 20),
                note,
                13,
                DIM,
            );
            return;
        }
        c.text(
            a.at(pad, 34, a.w - pad * 2 - 86, 36),
            amount(value),
            if a.w < 260 { 22 } else { 26 },
            Number,
            INK,
        );
        if a.w >= 260
            && let Some(p) = last
            && let Some(v) = value
        {
            let initial = t.points.iter().find_map(|p| metric.value(p));
            if let Some(v0) = initial
                && v != v0
                && !t.coarsened
                && lines.len() == 1
                && position(t, p) > position(t, first)
            {
                let text = change(Some(v as i128 - v0 as i128));
                let pw = (text.chars().count() as i32 * 8 + 16).clamp(56, 98);
                let pill = a.at(a.w - pad - pw, 41, pw, 22);
                c.panel_alpha(pill, 6, tint, 255, Some((fg, 85)));
                c.center(pill, text, 11, Number, fg);
            }
        }
        let ceiling = t
            .points
            .iter()
            .filter_map(|p| metric.value(p))
            .max()
            .unwrap_or(0)
            .max(1);
        c.dashed_line(area.x, area.y, area.end(), area.y, EDGE, 130);
        c.dashed_line(
            area.x,
            area.y + area.h / 2,
            area.end(),
            area.y + area.h / 2,
            EDGE,
            100,
        );
        c.line(area.x, area.bottom(), area.end(), area.bottom(), LINE);
        c.right(
            r(area.end() - 84, area.y - 21, 84, 14),
            size(ceiling),
            10,
            Number,
            SUB,
        );
        // Mark the root-exit boundary when samples span both before and after exit.
        let start_pos = position(t, first);
        let span = position(t, end).saturating_sub(start_pos);
        if span > 0
            && t.points.iter().any(|p| !p.after_exit)
            && t.points.iter().any(|p| p.after_exit)
            && t.root_elapsed_ms > start_pos
            && t.root_elapsed_ms < start_pos + span
        {
            let ex = area.x
                + ((t.root_elapsed_ms - start_pos) as f64 / span as f64 * area.w as f64).round()
                    as i32;
            c.dashed_line(ex, area.y, ex, area.bottom(), DIM, 110);
        }
        for line in &lines {
            if line.len() >= 2 {
                c.area_gradient(line, area.bottom(), area, fg);
                c.stroke(line, 2.2, fg);
            }
            for (i, &(x, y)) in line.iter().enumerate() {
                let final_point = i + 1 == line.len();
                if !final_point && i > 0 && t.points.len() > 14 {
                    continue;
                }
                if final_point {
                    c.ellipse_alpha(r(x - 8, y - 8, 16, 16), fg, 52);
                }
                let rad = if final_point { 4 } else { 3 };
                c.ellipse(r(x - rad - 1, y - rad - 1, rad * 2 + 2, rad * 2 + 2), PAPER);
                c.ellipse(r(x - rad, y - rad, rad * 2, rad * 2), fg);
            }
        }
        // Interactive hover inspection across sampled points.
        if let Some((mx, my)) = self.ui.mouse
            && area.inset(-8).contains(mx, my)
        {
            let nearest = t
                .points
                .iter()
                .filter_map(|p| {
                    let v = metric.value(p)?;
                    let x = area.x
                        + if span == 0 {
                            area.w / 2
                        } else {
                            ((position(t, p) - start_pos) as f64 / span as f64 * area.w as f64)
                                .round() as i32
                        };
                    let y =
                        area.bottom() - (v as f64 / ceiling as f64 * area.h as f64).round() as i32;
                    Some(((mx - x).abs(), x, y, v, p))
                })
                .min_by_key(|item| item.0);
            if let Some((dist, hx, hy, v, pt)) = nearest
                && dist <= 32
            {
                c.dashed_line(hx, area.y, hx, area.bottom(), fg, 150);
                c.ellipse_alpha(r(hx - 9, hy - 9, 18, 18), fg, 70);
                c.ellipse(r(hx - 5, hy - 5, 10, 10), PAPER);
                c.ellipse(r(hx - 3, hy - 3, 6, 6), fg);
                let tip = format!("{}  ·  {}", stamp(pt), size(v));
                let est: i32 = tip
                    .chars()
                    .map(|ch| if ch.is_ascii() { 6 } else { 11 })
                    .sum();
                let tw = (est + 24).clamp(108, a.w - 16);
                let tx = (hx - tw / 2).clamp(a.x + 8, a.end() - tw - 8);
                let ty = if hy - 32 >= area.y - 6 {
                    hy - 30
                } else {
                    (hy + 12).min(area.bottom() - 24)
                };
                let box_r = r(tx, ty, tw, 24);
                c.panel_alpha(box_r, 6, BACK, 240, Some((fg, 165)));
                c.center(box_r, tip, 11, Number, INK);
            }
        }
        if t.points.len() > 1 {
            c.text(
                a.at(pad, a.h - 25, a.w / 2 - pad, 20),
                stamp(first),
                11,
                Ui,
                SUB,
            );
            c.right(
                a.at(a.w / 2, a.h - 25, a.w / 2 - pad, 20),
                stamp(end),
                11,
                Ui,
                SUB,
            );
        } else {
            c.center(
                a.at(pad, a.h - 25, a.w - pad * 2, 20),
                format!("{}  ·  单次快照", stamp(end)),
                11,
                Ui,
                SUB,
            );
        }
    }

    fn task_list(&mut self, m: &Model, a: Rect) {
        let c = &mut self.canvas;
        c.card(a);
        let pad = 10;
        let inner = a.w - pad * 2;
        let seg = a.at(pad, 10, 112, 30);
        c.panel(seg, 8, WELL, Some(LINE));
        for (i, text, active) in [(0, "全部", !m.commands_only), (1, "命令", m.commands_only)] {
            let slot = seg.at(3 + i * 53, 3, 53, 24);
            let hot = !active && self.ui.active(slot, Action::CommandFilter);
            if active {
                c.panel(slot, 6, PAPER, Some(EDGE));
            } else if hot {
                c.panel(slot, 6, HOVER, None);
            }
            c.center(
                slot,
                text,
                12,
                if active { Bold } else { Ui },
                if active {
                    TEAL
                } else if hot {
                    INK
                } else {
                    DIM
                },
            );
        }
        let refresh = a.at(a.w - pad - 30, 10, 30, 30);
        let hot = self.ui.active(refresh, Action::Refresh);
        c.panel_alpha(
            refresh,
            7,
            if hot { TINT } else { WELL },
            255,
            Some((if hot { TEAL } else { LINE }, if hot { 130 } else { 255 })),
        );
        c.icon(Icon::Restart, refresh, if hot { TEAL } else { DIM });
        c.line(a.x + pad, a.y + 48, a.end() - pad, a.y + 48, LINE);
        let Some(data) = &m.timeline else { return };
        let n = data.rows.len();
        let capacity = a.h - 98;
        let visible = (capacity / 58).max(1) as usize;
        self.ui.visible = visible;
        let h = (capacity / visible as i32).min(64);
        let start = m.history_cursor.start(n, visible);
        let end = (start + visible).min(n);
        for i in start..end {
            let t = &data.rows[i];
            let cell = a.at(pad, 54 + (i - start) as i32 * h, inner, h - 4);
            let selected = i == m.history_cursor.selected;
            let hot = self.ui.active(cell, Action::Row(i));
            if selected {
                c.panel_alpha(cell, 8, TINT, 255, Some((TEAL, 72)));
                c.panel(cell.at(0, 8, 3, cell.h - 16), 2, TEAL, None);
            } else if hot {
                c.panel(cell, 8, HOVER, None);
            }
            let cy = cell.h / 2;
            let dot_color = match t.outcome {
                Outcome::Failed | Outcome::Interrupted => RED,
                _ if t
                    .resources
                    .as_ref()
                    .is_some_and(|s| s.growing_at_end + s.rising_floor_at_end > 0) =>
                {
                    AMBER
                }
                Outcome::Succeeded | Outcome::Stopped => TEAL,
                _ => AMBER,
            };
            c.ellipse(cell.at(10, cy - 12, 6, 6), dot_color);
            let duplicate = !t.label.trim().is_empty()
                && data
                    .rows
                    .iter()
                    .any(|r| r.run_id != t.run_id && r.label == t.label);
            let tag = if inner < 210 { 48 } else { 62 };
            if duplicate {
                let badge = cell.at(inner - tag - 8, cy - 20, tag, 18);
                c.panel(badge, 4, if selected { MINT } else { WELL }, None);
                c.center(
                    badge,
                    &t.run_id.to_string()[..if inner < 210 { 6 } else { 8 }],
                    10,
                    Mono,
                    if selected { TEAL } else { SUB },
                );
            }
            c.text(
                cell.at(
                    22,
                    cy - 21,
                    inner - if duplicate { tag + 34 } else { 30 },
                    22,
                ),
                label(t),
                13,
                if selected { Bold } else { Ui },
                if selected { INK } else { TEXT },
            );
            c.text(
                cell.at(22, cy + 2, inner - 30, 19),
                match &t.resources {
                    Some(v) => format!("{}  ·  {}", v.state(), amount(v.logical_bytes)),
                    None if selected && m.live().is_some() => "等待首次采样".into(),
                    None => short_stamp(t),
                },
                11,
                Ui,
                DIM,
            );
        }
        c.line(
            a.x + pad,
            a.bottom() - 42,
            a.end() - pad,
            a.bottom() - 42,
            LINE,
        );
        let footer = if data.invalid > 0 {
            format!("{} 条未核实", data.invalid)
        } else if n == 0 {
            "0 条记录".into()
        } else {
            format!(
                "{}–{} / {}{}",
                start + 1,
                end,
                n,
                if data.truncated { "+" } else { "" }
            )
        };
        c.text(
            a.at(pad + 2, a.h - 37, inner - 68, 30),
            footer,
            11,
            Number,
            if data.invalid > 0 { AMBER } else { SUB },
        );
        for (i, key, icon, ok) in [
            (0, Action::Up, Icon::Back, start > 0),
            (1, Action::Down, Icon::Chevron, end < n),
        ] {
            let cell = a.at(a.w - pad - 62 + 32 * i, a.h - 36, 28, 28);
            let hot = ok && self.ui.active(cell, key);
            c.panel_alpha(
                cell,
                6,
                if hot { TINT } else { WELL },
                255,
                Some((if hot { TEAL } else { LINE }, if hot { 130 } else { 255 })),
            );
            c.icon(icon, cell, if ok { TEXT } else { FILL });
        }
    }
    fn reading_line(&mut self, a: Rect, key: &str, text: impl Into<String>, color: Color) {
        self.canvas.text(a.at(0, 0, 74, a.h), key, 12, Ui, DIM);
        self.canvas
            .text(a.at(80, 0, a.w - 80, a.h), text, 13, Ui, color);
    }
    fn facts(&mut self, a: Rect, t: &Row, m: &Model) {
        let data = m.evidence();
        let trace = data.and_then(|v| v.trace.as_ref());
        let summary = data.and_then(|v| v.summary.as_ref());
        let signal = summary.and_then(|v| v.signals.get(m.process));
        let banner_h = 34;
        let card = r(a.x, a.y, a.w, (a.h - banner_h - 8).max(100));
        self.canvas.card(card);
        let pad = 16;
        let inner = r(card.x + pad, card.y + 6, card.w - pad * 2, card.h - 12);
        let line = (inner.h / 4).clamp(24, 42);
        let pos = |i: i32| inner.at(0, i * line, inner.w, line);
        for i in 1..4 {
            let y = inner.y + i * line;
            self.canvas.line(inner.x, y, inner.end(), y, FAINT);
        }

        if m.group_memory
            && let Some(s) = summary.filter(|s| s.signals.len() > 1)
        {
            let row = pos(0);
            self.reading_line(
                row.at(0, 0, row.w - 94, line),
                "作业合计",
                format!(
                    "最多同时 {} 个进程   ·   末次 {} 个",
                    s.max_sampled_process_count
                        .map_or("未知".into(), |v| v.to_string()),
                    s.last_process_count
                        .map_or("未知".into(), |v| v.to_string())
                ),
                INK,
            );
            self.link(
                row.at(row.w - 93, 0, 93, line),
                Action::GroupMetric,
                "看单进程",
            );
            let note = if m.working_set {
                format!(
                    "{}   ·   共享页可能重复计算",
                    amount(s.max_sampled_working_set_sum_bytes)
                )
            } else {
                format!(
                    "{}   ·   进程数量变化也会影响合计",
                    amount(s.max_sampled_private_bytes)
                )
            };
            self.reading_line(pos(1), "采样最高", note, TEXT);
        } else if let Some(s) = signal {
            let more = summary.unwrap().signals.len() > 1;
            let endpoint = match s.present_at_end {
                Some(true) => "末次仍在",
                Some(false) => "已离开作业",
                None => "末次未知",
            };
            let name = s.name.as_deref().unwrap_or("名称未知");
            let compact = more && a.w < 590;
            let note = if compact {
                format!("{name}   ·   PID {}", s.pid)
            } else {
                format!("{name}   ·   PID {}   ·   {endpoint}", s.pid)
            };
            let shown = pos(0);
            self.reading_line(
                r(shown.x, shown.y, shown.w - if more { 174 } else { 0 }, line),
                if compact { endpoint } else { "进程" },
                note,
                INK,
            );
            if more {
                self.link(
                    shown.at(shown.w - 173, 0, 68, line),
                    Action::GroupMetric,
                    "看合计",
                );
                self.link(
                    shown.at(shown.w - 100, 0, 100, line),
                    Action::NextProcess,
                    &format!("切换 {}/{}", m.process + 1, summary.unwrap().signals.len()),
                )
            }
            let change = if s.samples == 1 {
                format!("仅一次读数   ·   {}，无法判断走势", size(s.last_bytes))
            } else {
                format!(
                    "{}   ·   {} → {}   ·   {} 次",
                    s.label(),
                    size(s.first_bytes),
                    size(s.last_bytes),
                    s.samples
                )
            };
            self.reading_line(
                pos(1),
                "私有提交",
                change,
                if matches!(s.trend, Trend::Growing | Trend::RisingFloor)
                    && s.present_at_end == Some(true)
                {
                    AMBER
                } else {
                    TEXT
                },
            );
        } else {
            let memory = if t.source == Source::Command {
                format!(
                    "作业峰值提交 {}   ·   CPU {}",
                    amount(t.peak_commit_bytes),
                    elapsed(t.cpu_ms)
                )
            } else {
                "宿主只提供任务事件，未采集进程内存".into()
            };
            self.reading_line(pos(0), "内存", memory, TEXT);
            let note = if data.is_none() {
                "采样记录无法核实，请保留原目录。".into()
            } else if let Some(s) = summary {
                s.last_process_count.map_or_else(
                    || "未知，未取得可核实的读数".into(),
                    |n| format!("末次作业内 {n} 个   ·   缺少连续进程读数"),
                )
            } else {
                t.remaining.map_or_else(
                    || "归属未知，不按历史 PID 查询".into(),
                    |n| format!("退出约 2 秒后仍有 {n} 个   ·   未记录走势"),
                )
            };
            self.reading_line(pos(1), "进程", note, DIM);
        }

        let last = trace.and_then(|t| t.points.last()).map(|p| &p.disk);
        let current = data.and_then(|v| v.current.as_ref());
        let disk = if let Some(now) = current {
            if now.logical_bytes.is_none() {
                let reason = now
                    .warnings
                    .first()
                    .map_or("读数缺失", |w| desktop::resource_warning(w));
                format!("无法比较   ·   {reason}")
            } else {
                let diff = if m.allocation {
                    data.unwrap().allocated_delta_bytes
                } else {
                    data.unwrap().logical_delta_bytes
                };
                format!(
                    "文件 {}   ·   分配 {}   ·   {}",
                    amount(now.logical_bytes),
                    amount(now.allocated_bytes),
                    change(diff)
                )
            }
        } else if let Some(d) = last {
            let max = summary.and_then(|v| {
                if m.allocation {
                    v.max_sampled_allocated_bytes
                } else {
                    v.max_sampled_logical_bytes
                }
            });
            let value = if m.allocation {
                d.allocated_bytes
            } else {
                d.logical_bytes
            };
            if d.shared {
                format!("合并去重 {}   ·   存在共享硬链接", amount(d.logical_bytes))
            } else if max.zip(value).is_some_and(|(high, end)| high > end) {
                format!(
                    "临时 {}   ·   工作 {}   ·   {}采样最高 {}",
                    amount(d.temp_bytes),
                    amount(d.work_bytes),
                    if m.allocation { "分配" } else { "文件" },
                    amount(max)
                )
            } else {
                format!(
                    "临时 {}   ·   工作 {}   ·   分配 {}",
                    amount(d.temp_bytes),
                    amount(d.work_bytes),
                    amount(d.allocated_bytes)
                )
            }
        } else {
            match t.source {
                Source::Orca => "多轮可能共用目录，不能将各轮快照相加".into(),
                Source::Codex => "本轮建议目录，执行的命令可能未采用".into(),
                Source::Command => "命令专用目录，未计入目录外的写入".into(),
            }
        };
        let bad = current.or(last).is_some_and(|v| !v.complete());
        self.reading_line(
            pos(2),
            if current.is_some() {
                "磁盘复测"
            } else if last.is_some() {
                "末次磁盘"
            } else {
                "范围"
            },
            disk,
            if bad { AMBER } else { TEXT },
        );
        let info = if let Some(s) = summary {
            let n = |n: Option<usize>| n.map_or_else(|| "未知".into(), |n| n.to_string());
            if let Some(ms) = s.last_after_ms {
                format!(
                    "退出后 {:.1} 秒   ·   进程 {} → {}   ·   {} 个采样点",
                    ms as f64 / 1000.,
                    n(t.remaining),
                    n(s.last_process_count),
                    s.samples
                )
            } else {
                format!(
                    "启动后 {}   ·   进程 {}   ·   {} 个采样点",
                    elapsed(trace.map(|t| t.root_elapsed_ms)),
                    n(s.last_process_count),
                    s.samples
                )
            }
        } else if m.live().is_some() {
            "正在等待首个有效读数".into()
        } else {
            "用 taskfoot run --watch 12 -- <程序> 记录内存走势".into()
        };
        self.reading_line(
            pos(3),
            if summary.is_some() || m.live().is_some() {
                "观测"
            } else {
                "下次追踪"
            },
            info,
            TEXT,
        );

        let (note, warn) = if data.is_none() {
            ("采样记录缺失或损坏，保留现状。".into(), true)
        } else if summary.is_some_and(|s| s.growing_at_end > 0) {
            (
                "私有提交持续增长，建议复查。仅凭这组读数无法确认泄漏。".into(),
                true,
            )
        } else if summary.is_some_and(|s| s.rising_floor_at_end > 0) {
            (
                "分组最低值逐步抬升。请复查采样明细，单次观测无法确认泄漏。".into(),
                true,
            )
        } else if m.live().is_some() {
            ("正在采样，每 2 秒更新一次。请保留任务目录。".into(), false)
        } else if trace.is_some_and(|v| !v.complete()) {
            (
                "部分读数缺失。请查看采样明细，缺失值不计为零。".into(),
                true,
            )
        } else if t.source != Source::Command {
            ("仅有目录快照，无法判断这轮任务的内存变化。".into(), false)
        } else if t.remaining.is_some_and(|n| n > 0) {
            (
                "原始快照有存活进程，保留目录。进程状态仅代表采样时刻。".into(),
                true,
            )
        } else if let Some(reason) = t.reasons.first() {
            (format!("保留目录  ·  {reason}"), false)
        } else {
            ("目录大小不代表可释放空间。".into(), false)
        };
        let banner = r(a.x, a.bottom() - banner_h, a.w, banner_h);
        let (bg, fg, icon) = if warn {
            (SAND, AMBER, Icon::Warn)
        } else {
            (WELL, DIM, Icon::Info)
        };
        self.canvas.panel_alpha(
            banner,
            8,
            bg,
            255,
            Some((if warn { AMBER } else { LINE }, if warn { 80 } else { 255 })),
        );
        if warn {
            self.canvas
                .panel(banner.at(0, 6, 3, banner.h - 12), 2, AMBER, None);
        }
        self.canvas.icon(icon, banner.at(8, 0, 24, banner.h), fg);
        self.canvas.text(
            banner.at(36, 0, banner.w - 44, banner.h),
            note,
            12,
            Ui,
            if warn { fg } else { TEXT },
        );
    }

    fn snapshot_columns(&mut self, a: Rect, t: &Row) {
        let gap = 14;
        let width = (a.w - gap) / 2;
        let c = &mut self.canvas;
        for (i, (name, accent, v)) in [
            ("临时目录", TEAL, t.temp.as_ref()),
            ("工作目录", LILAC, t.work.as_ref()),
        ]
        .into_iter()
        .enumerate()
        {
            let card = a.at(i as i32 * (width + gap), 0, width, a.h);
            c.card(card);
            let col = card.inset(14);
            c.ellipse(col.at(0, 8, 7, 7), accent);
            c.text(col.at(14, 0, col.w - 14, 24), name, 13, Bold, TEXT);
            c.text(col.at(0, 26, col.w, 36), usage(v), 24, Number, INK);
            let y = (col.h / 2).max(70);
            if let Some(s) = v {
                c.panel(col.at(0, y, col.w, 6), 3, FAINT, None);
                c.parts(
                    col.at(0, y, col.w, 6),
                    [s.review_bytes, s.protected_bytes, s.other_bytes],
                );
                let next = ((col.h - y - 14) / 3).max(18);
                for (j, (title, n, color)) in [
                    ("待复核", s.review_bytes, SEA),
                    ("已保护", s.protected_bytes, GOLD),
                    ("未分类", s.other_bytes, FILL),
                ]
                .into_iter()
                .enumerate()
                {
                    let row = col.at(0, y + 12 + next * j as i32, col.w, next);
                    c.ellipse(row.at(0, next / 2 - 3, 6, 6), color);
                    c.text(row.at(14, 0, 68, next), title, 12, Ui, DIM);
                    c.right(row.at(84, 0, col.w - 84, next), size(n), 13, Number, TEXT);
                }
            } else {
                c.text(col.at(0, y, col.w, 28), "暂无可靠读数", 13, Ui, DIM)
            }
        }
    }

    fn resource_actions(&mut self, a: Rect, t: &Row, v: Option<&Resources>) {
        let y = a.y + (a.h - 30) / 2;
        let can_check =
            t.recoverable_count > 0 && t.holds.is_empty() && t.source == Source::Command;
        let tight = a.w < 530 && can_check && v.is_some();
        let gap = if tight { 6 } else { 8 };
        let lw = if tight { 70 } else { 88 };
        let icon = |ic: Icon| (!tight).then_some(ic);
        let mut x = a.x;
        self.chip(
            r(x, y, lw, 30),
            Action::Details,
            "完整账单",
            icon(Icon::Log),
        );
        x += lw + gap;
        if v.is_some() {
            self.chip(
                r(x, y, lw, 30),
                Action::ResourceDetails,
                "采样明细",
                icon(Icon::Info),
            );
            x += lw + gap;
        }
        self.chip(r(x, y, lw, 30), Action::Copy, "复制编号", icon(Icon::Copy));
        let mut right = a.end();
        if can_check {
            let bw = if tight { 84 } else { 96 };
            self.button(
                r(right - bw, y - 1, bw, 32),
                Action::Plan,
                "复核缓存",
                None,
                true,
            );
            right -= bw + gap;
        }
        if t.source == Source::Command {
            let vw = if tight { 96 } else { 110 };
            self.chip(
                r(right - vw, y, vw, 30),
                Action::Verify,
                "复测临时目录",
                icon(Icon::Restart),
            );
        }
    }

    fn task_body(&mut self, a: Rect, m: &Model, t: &Row) {
        let c = &mut self.canvas;
        c.text(a.at(0, 0, a.w - 118, 34), label(t), 21, Bold, INK);
        let (fg, bg) = match t.outcome {
            Outcome::Succeeded | Outcome::Stopped => (TEAL, TINT),
            Outcome::Failed => (RED, ROSE),
            _ => (AMBER, SAND),
        };
        let status = match t.exit_code {
            _ if m.live().is_some() => "正在采样".into(),
            Some(code) => format!("退出码 {code}"),
            None => desktop::outcome(t.outcome).to_owned(),
        };
        let pill_w = (status.chars().count() as i32 * 11 + 24).clamp(68, 108);
        let pill = a.at(0, 39, pill_w, 22);
        c.panel_alpha(pill, 6, bg, 255, Some((fg, 80)));
        c.ellipse(pill.at(8, 8, 6, 6), fg);
        c.text(pill.at(19, 0, pill_w - 22, 22), status, 11, Bold, fg);
        c.text(
            a.at(pill_w + 10, 38, a.w - pill_w - 14, 24),
            format!(
                "{}   ·   {}",
                short_stamp(t),
                if let Some(live) = m
                    .evidence()
                    .and_then(|v| v.trace.as_ref())
                    .filter(|t| t.provisional && t.points.last().is_some_and(|p| !p.after_exit))
                {
                    format!("已运行 {}", elapsed(Some(live.root_elapsed_ms)))
                } else if t.source == Source::Command {
                    format!("根命令 {}", elapsed(t.elapsed_ms))
                } else {
                    elapsed(t.elapsed_ms)
                }
            ),
            12,
            Ui,
            DIM,
        );
        self.button(
            a.at(a.w - 104, 1, 104, 33),
            Action::Remeasure,
            "复测磁盘",
            Some(Icon::Restart),
            false,
        );
        let wide = a.w >= 600;
        let gap = if wide { 16 } else { 12 };
        let half = (a.w - gap) / 2;
        let chart_height = (a.h * 38 / 100).clamp(166, 320);
        let top = if a.h < 500 { 71 } else { 82 };
        let panel = a.at(0, top, a.w, chart_height);
        if let Some(v) = m.evidence()
            && let (Some(t), Some(s)) = (&v.trace, &v.summary)
        {
            let left = panel.at(0, 0, half, chart_height);
            if s.signals.is_empty() && v.peak_commit_bytes.is_some() {
                self.canvas.card(left);
                let pad = 14;
                self.canvas
                    .ellipse_alpha(left.at(pad - 2, 16, 11, 11), TEAL, 55);
                self.canvas.ellipse(left.at(pad, 18, 7, 7), TEAL);
                self.canvas.text(
                    left.at(pad + 14, 8, half - pad * 2 - 14, 26),
                    "作业峰值提交",
                    13,
                    Bold,
                    TEXT,
                );
                self.canvas.text(
                    left.at(pad, 34, half - pad * 2, 38),
                    amount(v.peak_commit_bytes),
                    25,
                    Number,
                    INK,
                );
                let note = if s.last_process_count == Some(0) {
                    "采样时作业已清空。只有一次峰值，无法判断内存是否持续增长。"
                } else {
                    "单进程读数不足，无法判断内存走势。"
                };
                self.canvas.wrap(
                    left.at(pad, 84, half - pad * 2, chart_height - 96),
                    note,
                    13,
                    DIM,
                );
            } else {
                let metric = if m.group_memory && s.signals.len() > 1 {
                    Metric::Group(m.working_set)
                } else {
                    Metric::Process(s.signals.get(m.process), m.working_set)
                };
                self.plot(left, t, metric);
            }
            self.plot(
                panel.at(half + gap, 0, half, chart_height),
                t,
                Metric::Disk(m.allocation),
            );
        } else if m.live().is_some() {
            self.canvas.card(panel);
            self.canvas.center(
                panel.at(0, chart_height / 2 - 18, panel.w, 36),
                "等待内存与磁盘读数…",
                16,
                Ui,
                TEXT,
            );
        } else {
            self.snapshot_columns(panel, t)
        }
        let y = top + chart_height + if a.h < 500 { 10 } else { 14 };
        let actions = if a.h < 500 { 42 } else { 48 };
        self.facts(a.at(0, y, a.w, a.h - y - actions), t, m);
        self.resource_actions(a.at(0, a.h - actions, a.w, actions), t, m.evidence());
    }

    pub fn resources(&mut self, m: &Model) {
        let l = self.layout;
        let parent = r(l.x, l.top, l.w, l.bottom - l.top);
        let body = if m.requested.is_some() {
            self.link(parent.at(-5, 0, 100, 32), Action::AllTasks, "‹  全部任务");
            self.link(
                parent.at(parent.w - 75, 0, 75, 32),
                Action::Refresh,
                "刷新记录",
            );
            parent.at(0, 42, l.w, parent.h - 42)
        } else {
            let nav = (l.w * 26 / 100).clamp(196, 292);
            let gap = if l.w > 812 { 16 } else { 12 };
            self.task_list(m, parent.at(0, 0, nav, parent.h - 4));
            parent.at(nav + gap, 1, l.w - nav - gap, parent.h - 1)
        };
        if let Some(t) = m.selected_task() {
            return self.task_body(body, m, t);
        }
        self.canvas.card(body.at(0, 0, body.w, body.h - 4));
        let invalid = m.requested.is_some() || m.timeline.as_ref().is_none_or(|v| v.invalid > 0);
        let y = body.h / 2;
        self.canvas.center(
            body.at(0, y - 87, body.w, 36),
            if invalid {
                "任务记录无法核实"
            } else if m.commands_only {
                "最近没有用 run 启动的命令"
            } else {
                "追踪一次构建或测试"
            },
            20,
            Bold,
            INK,
        );
        let line = if invalid {
            "请核对任务编号和本机记录。未加载其他任务。"
        } else {
            "在终端运行以下示例，完成后刷新这里。"
        };
        self.canvas
            .center(body.at(0, y - 44, body.w, 27), line, 13, Ui, DIM);
        if let Some(id) = m.requested {
            let pill = body.at((body.w - 320) / 2, y - 4, 320, 34);
            self.canvas.panel(pill, 8, WELL, Some(LINE));
            self.canvas.center(pill, id.to_string(), 13, Mono, TEXT);
        } else if !invalid {
            let pill = body.at((body.w - 360) / 2, y - 4, 360, 34);
            self.canvas
                .panel_alpha(pill, 8, TINT, 255, Some((TEAL, 72)));
            self.canvas.center(
                pill,
                "taskfoot run --watch 12 -- cargo.exe test",
                13,
                Mono,
                TEAL,
            );
        }
        self.link(
            body.at((body.w - 108) / 2, y + 54, 108, 32),
            Action::HelpLink,
            "使用帮助",
        );
    }
}
