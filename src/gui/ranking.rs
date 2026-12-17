use super::{
    advice::{self, advice},
    art::Icon,
    draw::{Face::*, *},
    model::*,
    view::{View, moment},
};
use taskfoot::disk::SpaceRow;

fn rank_bytes(row: &SpaceRow, allocated: bool) -> Option<u64> {
    if allocated {
        row.allocated_bytes
    } else {
        Some(row.logical_bytes())
    }
}

/// Space for the selected row's explanation is reserved before paging.
/// This keeps the footer and row actions out of each other's hit areas.
pub struct Rows {
    pub start: usize,
    pub end: usize,
    pub capacity: usize,
    pub row_height: i32,
    pub detail: i32,
}
impl Rows {
    pub fn new(a: Rect, s: &Snapshot) -> Self {
        let detail = if !s.expanded || s.indices.is_empty() {
            0
        } else if a.h < 365 {
            72
        } else {
            78
        };
        let available = (a.h - 42 - 38 - detail).max(1);
        let capacity = (available / if a.h < 405 { 40 } else { 44 }).max(1) as usize;
        let row_height = (available / capacity as i32).clamp(35, 53);
        let total = s.indices.len();
        let start = s.cursor.start(total, capacity);
        Self {
            start,
            end: (start + capacity).min(total),
            capacity,
            row_height,
            detail,
        }
    }
}
impl View<'_> {
    fn tabs(&mut self, a: Rect, s: &Snapshot) {
        let c = &mut self.canvas;
        let pad = 14;
        let compare = s.difference.as_ref().is_some_and(|d| d.reason.is_none());
        let mut x = a.x + pad;
        for (i, (label, f)) in [
            ("全部", Filter::All),
            ("待复核", Filter::Review),
            ("含保护项", Filter::Protected),
            ("变化", Filter::Changed),
        ]
        .into_iter()
        .take(if compare { 4 } else { 3 })
        .enumerate()
        {
            let selected = f == s.filter;
            let n = s.counts[i];
            let tag = if n < 10 {
                22
            } else if n < 100 {
                28
            } else {
                34
            };
            let len = label.chars().count() as i32 * 14 + 4;
            let w = len + tag + 8;
            let rect = r(x, a.y + 1, w, 40);
            let hot = self.ui.active(rect, Action::Filter(f));
            let fg = if selected {
                INK
            } else if hot {
                TEAL
            } else {
                DIM
            };
            c.text(
                r(x, a.y + 2, len, 36),
                label,
                13,
                if selected { Bold } else { Ui },
                fg,
            );
            let badge = r(x + len + 2, a.y + 10, tag, 20);
            c.panel_alpha(
                badge,
                6,
                if selected { MINT } else { WELL },
                255,
                if selected { Some((TEAL, 75)) } else { None },
            );
            c.center(
                badge,
                n.to_string(),
                11,
                Number,
                if selected { TEAL } else { DIM },
            );
            if selected {
                c.panel(rect.at(0, 38, w - 2, 3), 1, TEAL, None);
            }
            x += w + if a.w >= 805 { 18 } else { 12 };
        }
        let box_area = r(a.end() - pad - 214, a.y + 6, 176, 30);
        c.panel(box_area, 8, WELL, Some(LINE));
        for (i, key) in ["文件长度", "NTFS 分配"].into_iter().enumerate() {
            let chosen = s.allocated == (i == 1);
            let slot = box_area.at(3 + i as i32 * 84, 3, if i == 0 { 82 } else { 86 }, 24);
            let hot = !chosen && self.ui.active(slot, Action::Order);
            if chosen {
                c.panel(slot, 6, PAPER, Some(EDGE));
            } else if hot {
                c.panel(slot, 6, HOVER, None);
            }
            c.center(
                slot,
                key,
                12,
                if chosen { Bold } else { Ui },
                if chosen {
                    TEAL
                } else if hot {
                    INK
                } else {
                    DIM
                },
            );
        }
        let arrow = r(a.end() - pad - 30, a.y + 6, 30, 30);
        let hot = self.ui.active(arrow, Action::Reverse);
        c.panel_alpha(
            arrow,
            7,
            if hot { TINT } else { WELL },
            255,
            Some((if hot { TEAL } else { LINE }, if hot { 130 } else { 255 })),
        );
        c.icon(
            Icon::Sort(s.ascending),
            arrow,
            if hot { TEAL } else { TEXT },
        );
        c.line(a.x, a.y + 42, a.end(), a.y + 42, LINE);
    }

    pub fn ranked(&mut self, a: Rect, s: &Snapshot) {
        self.canvas.card(a);
        self.tabs(a, s);
        let rows = Rows::new(a, s);
        let total = s.indices.len();
        self.ui.visible = rows.capacity;
        if total == 0 {
            let message = if s.data.space.is_empty() {
                if s.data.scan.complete {
                    "未发现可列出的非空位置"
                } else {
                    "已观察范围内没有结果，部分位置未能读取"
                }
            } else if s.limited() {
                "前 128 项内没有匹配的位置"
            } else {
                "没有匹配的位置"
            };
            self.canvas
                .center(a.at(0, 44, a.w, a.h - 82), message, 14, Ui, DIM);
        }
        let max = s
            .indices
            .iter()
            .filter_map(|&i| rank_bytes(&s.data.space[i], s.allocated))
            .max()
            .unwrap_or(0)
            .max(1);
        let pad = 8;
        let mut y = a.y + 43;
        for slot in rows.start..rows.end {
            let selected = slot == s.cursor.selected;
            let extra = if selected { rows.detail } else { 0 };
            let area = r(a.x + pad, y + 1, a.w - pad * 2, rows.row_height - 1);
            let hot = self.ui.active(area, Action::Row(slot));
            if selected {
                self.canvas.panel_alpha(
                    area.at(0, 0, area.w, area.h + extra - 2),
                    8,
                    WELL,
                    255,
                    Some((TEAL, 68)),
                );
                self.canvas
                    .panel(area.at(0, 6, 3, area.h + extra - 14), 2, TEAL, None);
            } else if hot {
                self.canvas
                    .panel(area.at(0, 0, area.w, area.h - 1), 8, HOVER, None);
            }
            self.scan_row(area, s, slot, max, selected);
            if extra > 0 {
                self.evidence(r(area.x, area.bottom(), area.w, extra), s, s.indices[slot]);
            }
            y += rows.row_height + extra;
            if slot + 1 < rows.end {
                self.canvas
                    .line(a.x + 14, y - 1, a.end() - 14, y - 1, FAINT);
            }
        }
        self.canvas
            .line(a.x, a.bottom() - 38, a.end(), a.bottom() - 38, LINE);
        self.pager(a, s, &rows);
    }
    fn scan_row(&mut self, a: Rect, s: &Snapshot, slot: usize, max: u64, selected: bool) {
        let i = s.indices[slot];
        let row = &s.data.space[i];
        let probe = s.probes[i].as_ref();
        let c = &mut self.canvas;
        let action_w = (a.w * 29 / 100).clamp(224, 310);
        let edge = a.w - action_w;
        let value_x = edge - 126;
        let bar_w = (a.w / 6).clamp(84, 250);
        let bar_x = value_x - bar_w;
        let icon = advice::shape(row);
        let title = a.at(43, 0, bar_x - 56, a.h);
        c.icon(
            icon,
            a.at(10, 0, 24, a.h),
            if selected { TEAL } else { SUB },
        );
        let delta = s.change(i).and_then(|v| v.short.as_deref());
        let delta_color = |text: &str| {
            if text.starts_with("减少") {
                TEAL
            } else if text.starts_with("增加") || text.contains("替换") {
                AMBER
            } else {
                DIM
            }
        };
        let room = if delta.is_some() { 148 } else { 76 };
        if title.w >= room + 165 {
            c.filename(
                title.at(0, 0, title.w - room - 8, a.h),
                &row.path,
                if selected { Bold } else { Ui },
            );
            let note = delta
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} 个文件", count(row.file_count as usize)));
            c.right(
                title.at(title.w - room, 0, room - 2, a.h),
                note,
                12,
                Ui,
                delta.map_or(DIM, delta_color),
            );
        } else if let Some(changed) = delta {
            c.filename(title.at(0, 1, title.w, a.h / 2), &row.path, Ui);
            c.text(
                title.at(0, a.h / 2, title.w, a.h / 2 - 1),
                changed,
                12,
                Ui,
                delta_color(changed),
            );
        } else {
            c.filename(title, &row.path, if selected { Bold } else { Ui });
        }
        let bytes = rank_bytes(row, s.allocated);
        let bar = a.at(bar_x, (a.h - 6) / 2, bar_w, 6);
        c.panel(bar, 3, FAINT, None);
        if let Some(bytes) = bytes.filter(|v| *v > 0) {
            let width = ((bytes as f64 / max as f64 * bar.w as f64).round() as i32).clamp(3, bar.w);
            c.parts(
                bar.at(0, 0, width, bar.h),
                [row.review_bytes(), row.protected_bytes(), row.other_bytes()],
            );
        }
        c.right(
            a.at(value_x + 4, 0, 102, a.h),
            amount(bytes),
            14,
            Number,
            INK,
        );
        let (tip, icon, tone) = advice(row, probe);
        let pill_bg = if tone == AMBER {
            SAND
        } else if tone == TEAL {
            TINT
        } else {
            PAPER
        };
        let pill = a.at(edge, (a.h - 26) / 2, action_w - 34, 26);
        c.panel_alpha(
            pill,
            7,
            pill_bg,
            255,
            Some((
                if tone == DIM { LINE } else { tone },
                if tone == DIM { 220 } else { 64 },
            )),
        );
        c.icon(icon, pill.at(4, 0, 22, 26), tone);
        c.text(pill.at(28, 0, pill.w - 32, 26), tip, 12, Ui, tone);
        c.icon(
            if selected && s.expanded {
                Icon::Up
            } else {
                Icon::Down
            },
            a.at(a.w - 30, 0, 24, a.h),
            if selected { TEAL } else { DIM },
        );
    }

    fn evidence(&mut self, a: Rect, s: &Snapshot, index: usize) {
        let row = &s.data.space[index];
        let p = s.probes[index].as_ref();
        let x = a.x + 43;
        let rhs = a.end() - 285;
        let w = rhs - x - 10;
        let c = &mut self.canvas;
        let text = advice::breakdown(row);
        c.text(r(x, a.y, w, 23), text, 13, Ui, TEXT);
        let alert = p.is_some_and(|q| q.busy_files > 0 || caution(q).is_some());
        let hint = advice::hint(row, p);
        let key = advice::example(&s.data, row);
        if let Some(file) = key.filter(|_| !alert && p.is_none()) {
            c.text(r(x, a.y + 23, w, 21), file, 12, Ui, DIM);
            c.text(r(x, a.y + 46, w, 22), hint, 13, Ui, TEXT);
        } else {
            c.wrap(
                r(x, a.y + 26, w, a.h - 28),
                hint,
                13,
                if alert { AMBER } else { DIM },
            );
        }
        let bottom = a.bottom() - 44;
        if a.h >= 70 {
            let changed = moment(row.modified_at.as_deref());
            c.right(
                r(rhs, a.y, a.end() - rhs - 15, 23),
                if a.w >= 850 {
                    format!("最近修改   {changed}")
                } else {
                    format!("{} 个文件   ·   {changed}", count(row.file_count as usize))
                },
                12,
                Ui,
                DIM,
            );
        }
        self.link(r(rhs, bottom, 78, 33), Action::Details, "完整依据");
        self.button(
            r(rhs + 81, bottom, 91, 33),
            Action::Copy,
            "复制路径",
            Some(Icon::Copy),
            false,
        );
        self.button(
            r(rhs + 178, bottom, 94, 33),
            Action::Check,
            if p.is_some() {
                "重新检查"
            } else {
                "检查占用"
            },
            None,
            false,
        );
    }

    fn pager(&mut self, a: Rect, s: &Snapshot, rows: &Rows) {
        let mut note = if s.indices.is_empty() {
            "0 处".to_owned()
        } else {
            format!("{}–{}  /  {} 处", rows.start + 1, rows.end, s.indices.len())
        };
        if s.limited() {
            note.push_str("   ·   仅含该口径前 128 处");
        }
        if s.allocated && s.data.stats.allocation.is_none_or(|a| a.unknown_files > 0) {
            note.push_str("   ·   有文件分配量未知");
        }
        let line = a.bottom() - 37;
        self.canvas
            .text(r(a.x + 14, line, a.w - 234, 36), note, 12, Ui, DIM);
        if s.indices.len() <= rows.capacity {
            return;
        }
        for (n, act, label, ok) in [
            (0, Action::Up, "上一页", rows.start > 0),
            (1, Action::Down, "下一页", rows.end < s.indices.len()),
        ] {
            let b = r(a.end() - 144 + n * 68, line + 4, 62, 28);
            let hot = ok && self.ui.active(b, act);
            self.canvas.panel_alpha(
                b,
                6,
                if hot { TINT } else { WELL },
                255,
                Some((if hot { TEAL } else { LINE }, if hot { 130 } else { 255 })),
            );
            self.canvas.center(
                b,
                label,
                12,
                Ui,
                if !ok {
                    FILL
                } else if hot {
                    TEAL
                } else {
                    INK
                },
            );
        }
    }
}
