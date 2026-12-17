//! The scene and hit targets are produced together from one layout in DIPs.
use super::{
    art::Icon,
    draw::{Face::*, *},
    model::*,
};
use std::time::Instant;
use taskfoot::contracts::VERSION;

pub const MIN_W: i32 = 728;
pub const MIN_H: i32 = 560;
#[derive(Clone, Copy)]
pub struct Layout {
    pub height: i32,
    pub x: i32,
    pub w: i32,
    pub top: i32,
    pub bottom: i32,
}
impl Layout {
    pub fn new(width: i32, height: i32) -> Self {
        let margin = if width >= 860 { 24 } else { 16 };
        let w = (width - 2 * margin).min(1400);
        Self {
            height,
            x: (width - w) / 2,
            w,
            top: if height >= 640 { 71 } else { 57 },
            bottom: height - 26,
        }
    }
    fn path_box(self) -> Rect {
        r(self.x, self.top, self.w - 230, 40)
    }
    pub fn edit(self) -> Rect {
        let a = self.path_box();
        a.at(38, 9, a.w - 140, 23)
    }
    pub fn split(self, y: i32, detail_w: i32) -> (Rect, Rect) {
        let h = self.bottom - y;
        (
            r(self.x, y, self.w - detail_w - 16, h),
            r(self.x + self.w - detail_w, y, detail_w, h),
        )
    }
    fn compact(self) -> bool {
        self.height < 640
    }
    pub fn scan_body(self) -> Rect {
        let y = self.top + if self.compact() { 124 } else { 141 };
        r(self.x, y, self.w, self.bottom - y)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub area: Rect,
    pub action: Action,
}
#[derive(Default)]
pub struct Controls {
    pub hover: Option<Action>,
    pub focus: Option<Action>,
    pub down: Option<Action>,
    pub editing: bool,
    pub mouse: Option<(i32, i32)>,
    pub plots: Vec<Rect>,
    pub hits: Vec<Hit>,
    pub visible: usize,
}
impl Controls {
    pub fn at(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.area.contains(x, y))
            .map(|h| h.action)
    }
    pub fn active(&mut self, a: Rect, action: Action) -> bool {
        self.hits.push(Hit { area: a, action });
        self.hover == Some(action) || self.focus == Some(action)
    }
}

pub struct View<'a> {
    pub canvas: &'a mut Canvas,
    pub ui: &'a mut Controls,
    pub layout: Layout,
}
impl View<'_> {
    pub fn button(&mut self, a: Rect, key: Action, label: &str, icon: Option<Icon>, primary: bool) {
        let hot = self.ui.active(a, key);
        let down = self.ui.down == Some(key);
        let bg = if primary {
            if down {
                SEA
            } else if hot {
                DEEP
            } else {
                TEAL
            }
        } else if down {
            TINT
        } else if hot {
            HOVER
        } else {
            PAPER
        };
        let fg = if primary {
            ON_TEAL
        } else if hot {
            TEAL
        } else {
            TEXT
        };
        self.canvas.panel(
            a,
            8,
            bg,
            if primary {
                None
            } else {
                Some(if hot { TEAL } else { EDGE })
            },
        );
        if primary && !down {
            self.canvas.fill_alpha(
                a.at(8, 1, a.w - 16, 1),
                INK,
                if self.canvas.theme == Theme::Dark {
                    45
                } else {
                    55
                },
            );
        }
        let font = if a.h < 34 { 13 } else { 14 };
        let est = label
            .chars()
            .map(|c| if c.is_ascii() { font / 2 + 1 } else { font })
            .sum::<i32>();
        if let Some(icon) = icon
            && a.w >= est + 37
        {
            let left = (a.w - est - 27) / 2;
            self.canvas.icon(icon, a.at(left, 0, 24, a.h), fg);
            self.canvas.center(
                a.at(24, 0, a.w - 22, a.h),
                label,
                font,
                if primary { Bold } else { Ui },
                fg,
            );
        } else {
            self.canvas
                .center(a, label, font, if primary { Bold } else { Ui }, fg);
        }
    }
    pub fn link(&mut self, a: Rect, key: Action, label: &str) {
        let hot = self.ui.active(a, key);
        if hot {
            self.canvas.panel_alpha(a, 7, TINT, 255, Some((TEAL, 64)));
        }
        self.canvas
            .center(a, label, 13, Ui, if hot { DEEP } else { TEAL });
    }
    pub fn chip(&mut self, a: Rect, key: Action, label: &str, icon: Option<Icon>) {
        let hot = self.ui.active(a, key);
        let down = self.ui.down == Some(key);
        let bg = if down {
            MINT
        } else if hot {
            TINT
        } else {
            WELL
        };
        let fg = if hot || down { TEAL } else { TEXT };
        let border = if hot || down {
            Some((TEAL, 120))
        } else {
            Some((LINE, 255))
        };
        self.canvas.panel_alpha(a, 7, bg, 255, border);
        if let Some(icon) = icon
            && a.w >= 72
        {
            self.canvas.icon(icon, a.at(6, 0, 22, a.h), fg);
            self.canvas
                .text(a.at(30, 0, a.w - 36, a.h), label, 12, Ui, fg);
        } else {
            self.canvas.center(a, label, 12, Ui, fg);
        }
    }
    pub fn tag(&mut self, a: Rect, label: &str, bg: Color, fg: Color) {
        self.canvas.panel_alpha(a, 6, bg, 255, Some((fg, 58)));
        self.canvas.center(a, label, 12, Ui, fg);
    }
    pub fn render(&mut self, m: &Model) {
        self.ui.hits.clear();
        self.ui.plots.clear();
        self.ui.visible = 0;
        self.header(m);
        if let Some(job) = &m.running
            && (!job.quiet || m.live().is_none())
        {
            self.busy(job);
        } else {
            match m.page {
                Page::Scan => self.scan(m),
                Page::Guide => self.guide(),
                _ => self.records(m),
            }
        }
        self.footer(m);
        if let Some(id) = self.ui.focus
            && let Some(hit) = self.ui.hits.iter().find(|p| p.action == id)
        {
            self.canvas
                .panel_alpha(hit.area.inset(-2), 9, TEAL, 0, Some((TEAL, 195)));
        }
    }
    fn header(&mut self, m: &Model) {
        let l = self.layout;
        let busy = m.running.is_some();
        let active = if m.page == Page::Plan {
            m.plan.as_ref().map_or(Page::History, |p| p.from)
        } else {
            m.page
        };
        let h = l.top - if l.compact() { 9 } else { 14 };
        let full_w = l.x * 2 + l.w;
        let c = &mut self.canvas;
        c.fill(r(0, 0, full_w, h), PAPER);
        c.line(0, h - 1, full_w, h - 1, LINE);
        c.brand(l.x, h / 2 - 13);
        c.text(r(l.x + 34, 0, 95, h), "TaskFoot", 19, Brand, INK);
        let end = l.x + l.w;
        c.line(l.x + 123, h / 2 - 10, l.x + 123, h / 2 + 10, LINE);
        for (i, (page, icon, name)) in [
            (Page::History, Icon::Log, "任务追踪"),
            (Page::Scan, Icon::Scan, "空间盘点"),
            (Page::Vault, Icon::Box, "隔离区"),
        ]
        .into_iter()
        .enumerate()
        {
            let chosen = page == active;
            let cell = r(
                l.x + 137 + i as i32 * 102,
                (h - 34) / 2,
                if i == 2 { 84 } else { 98 },
                34,
            );
            let hot = !busy && self.ui.active(cell, Action::Page(page));
            if chosen {
                c.panel_alpha(cell, 8, TINT, 255, Some((TEAL, 52)));
            } else if hot {
                c.panel(cell, 8, HOVER, None);
            }
            let color = if chosen {
                TEAL
            } else if hot {
                INK
            } else {
                DIM
            };
            c.icon(icon, cell.at(6, 0, 24, 34), color);
            c.text(
                cell.at(34, 0, cell.w - 38, 34),
                name,
                14,
                if chosen { Bold } else { Ui },
                color,
            );
        }
        if !busy && m.page == Page::Scan {
            let slot = r(end - 234, (h - 30) / 2, 110, 30);
            if let Some(s) = &m.snapshot {
                let ok = s.data.scan.complete;
                let fg = if ok { TEAL } else { AMBER };
                let bg = if ok { TINT } else { SAND };
                let hot = self.ui.active(slot, Action::Coverage);
                c.panel_alpha(
                    slot,
                    8,
                    bg,
                    if hot || !ok { 255 } else { 190 },
                    Some((fg, if hot { 130 } else { 55 })),
                );
                c.icon(
                    if ok { Icon::Done } else { Icon::Warn },
                    slot.at(4, 0, 24, 30),
                    fg,
                );
                c.text(
                    slot.at(30, 0, 56, 30),
                    if ok { "扫描完整" } else { "部分结果" },
                    13,
                    Ui,
                    if ok { INK } else { fg },
                );
                c.icon(Icon::Chevron, slot.at(84, 0, 22, 30), fg);
            } else {
                c.panel_alpha(slot, 8, TINT, 150, Some((TEAL, 40)));
                c.icon(Icon::Shield, slot.at(12, 0, 24, 30), TEAL);
                c.text(slot.at(40, 0, 62, 30), "只读扫描", 13, Ui, DIM);
            }
        }
        let help = r(end - 114, (h - 32) / 2, 32, 32);
        let help_hot = !busy && self.ui.active(help, Action::Page(Page::Guide));
        if help_hot || active == Page::Guide {
            c.panel_alpha(help, 8, TINT, 255, Some((TEAL, 75)));
        }
        c.icon(
            Icon::Help,
            help,
            if active == Page::Guide || help_hot {
                TEAL
            } else {
                DIM
            },
        );
        let tone = r(end - 70, (h - 34) / 2, 70, 34);
        c.panel(tone, 10, WELL, Some(LINE));
        for (i, theme, icon) in [(0, Theme::Light, Icon::Sun), (1, Theme::Dark, Icon::Moon)] {
            let area = tone.at(3 + i * 32, 3, 32, 28);
            let hot = !busy && self.ui.active(area, Action::Theme(theme));
            let chosen = c.theme == theme;
            if chosen {
                c.panel(area, 7, PAPER, Some(EDGE));
            } else if hot {
                c.panel(area, 7, HOVER, None);
            }
            c.icon(icon, area, if chosen { TEAL } else { DIM });
        }
    }

    fn footer(&mut self, m: &Model) {
        let l = self.layout;
        let bar = r(l.x, l.bottom, l.w, l.height - l.bottom);
        let c = &mut self.canvas;
        if let Some((note, bad)) = &m.notice {
            c.icon(
                if *bad { Icon::Warn } else { Icon::Done },
                bar.at(0, 0, 24, bar.h),
                if *bad { AMBER } else { TEAL },
            );
            c.text(
                bar.at(29, 0, bar.w - 29, bar.h),
                note,
                13,
                Ui,
                if *bad { AMBER } else { TEAL },
            );
            return;
        }
        if m.running.is_none()
            && m.page == Page::Scan
            && let Some(s) = &m.snapshot
        {
            let d = &s.data;
            let ok = d.scan.complete;
            let msg = if ok {
                "待复核量不代表可释放空间"
            } else {
                "扫描有遗漏，大小仅为已知下限，请保留"
            };
            c.icon(
                if ok { Icon::Info } else { Icon::Warn },
                bar.at(0, 0, 24, bar.h),
                if ok { SUB } else { AMBER },
            );
            c.text(
                bar.at(28, 0, 260, bar.h),
                msg,
                12,
                Ui,
                if ok { DIM } else { AMBER },
            );
            c.right(
                bar.at(292, 0, l.w - 292, bar.h),
                format!(
                    "{} 项    ·    {}    ·    跳过 {} 项",
                    count(d.stats.entries_seen),
                    duration(d.stats.elapsed_ms),
                    count(d.scan.skipped_entries as usize)
                ),
                12,
                Ui,
                DIM,
            );
        } else {
            c.text(
                bar.at(0, 0, l.w - 106, bar.h),
                match m.page {
                    Page::Scan => "只读盘点    ·    不写入扫描历史",
                    Page::History => "本机记录    ·    进程为历史快照    ·    仅计登记目录",
                    Page::Vault | Page::Plan => "同卷隔离可恢复    ·    不释放磁盘空间",
                    Page::Guide => "F1  帮助     ·     Ctrl + D  切换主题",
                },
                12,
                Ui,
                DIM,
            );
            c.right(
                bar.at(l.w - 100, 0, 100, bar.h),
                format!("v{VERSION}"),
                12,
                Number,
                SUB,
            );
        }
    }
    fn busy(&mut self, job: &Running) {
        let l = self.layout;
        let a = r(l.x, l.top, l.w, l.bottom - l.top);
        self.canvas.card(a);
        let cx = a.x + a.w / 2;
        let cy = a.y + a.h / 2 - 15;
        let elapsed = Instant::now().duration_since(job.start).as_secs_f32();
        let circle = r(cx - 30, cy - 102, 60, 60);
        self.canvas
            .ellipse_alpha(r(cx - 42, cy - 114, 84, 84), TEAL, 16);
        self.canvas.arc(circle, 0., 360., 5., TINT);
        self.canvas
            .arc(circle, (elapsed * 205.) % 360., 115., 5., TEAL);
        let stop = job.progress.cancelled();
        self.canvas.center(
            r(a.x, cy - 16, a.w, 35),
            if stop {
                "正在停止，等待当前文件操作结束"
            } else {
                job.title
            },
            19,
            Bold,
            INK,
        );
        let msg = if job.interruptible {
            format!(
                "已查看 {} 项    ·    已用时 {:.1} 秒",
                count(job.progress.entries()),
                elapsed
            )
        } else {
            format!("已用时 {elapsed:.1} 秒")
        };
        self.canvas
            .center(r(a.x, cy + 29, a.w, 25), msg, 14, Ui, DIM);
        if job.interruptible && !stop {
            self.button(
                r(cx - 58, cy + 84, 116, 38),
                Action::Stop,
                "停止",
                Some(Icon::Stop),
                false,
            );
        }
    }
    fn scan(&mut self, m: &Model) {
        let l = self.layout;
        let a = l.path_box();
        self.canvas
            .panel(a, 8, PAPER, Some(if self.ui.editing { TEAL } else { EDGE }));
        self.canvas.icon(Icon::Folder, a.at(10, 0, 24, 40), DIM);
        let eye = a.at(a.w - 102, 6, 30, 30);
        let hot = self.ui.active(eye, Action::MaskPath);
        if m.masked {
            self.canvas.text(
                a.at(38, 0, a.w - 140, 40),
                "已隐藏路径    ·    Ctrl + H 显示",
                13,
                Ui,
                DIM,
            );
        }
        if hot {
            self.canvas.panel(eye, 6, TINT, None);
        }
        self.canvas.icon(
            if m.masked { Icon::Hidden } else { Icon::Eye },
            eye,
            if hot || m.masked { TEAL } else { SUB },
        );
        self.canvas
            .line(a.end() - 67, a.y + 11, a.end() - 67, a.y + 31, LINE);
        self.link(a.at(a.w - 62, 6, 56, 30), Action::Temp, "TEMP");
        self.button(
            r(a.end() + 9, a.y, 102, 40),
            Action::Pick,
            "选择目录",
            Some(Icon::Folder),
            false,
        );
        self.button(
            r(l.x + l.w - 110, a.y, 110, 40),
            Action::Scan,
            if m.snapshot.is_some() {
                "重新扫描"
            } else {
                "开始扫描"
            },
            Some(if m.snapshot.is_some() {
                Icon::Restart
            } else {
                Icon::Search
            }),
            true,
        );
        let Some(s) = m.snapshot.as_deref() else {
            return self.empty_scan(l.top + 54);
        };
        self.summary(s);
        self.ranked(l.scan_body(), s);
    }

    fn empty_scan(&mut self, top: i32) {
        let l = self.layout;
        let a = r(l.x, top, l.w, l.bottom - top - 4);
        let c = &mut self.canvas;
        let x = a.x + a.w / 2;
        let y = a.y + a.h / 2;
        c.panel(a, 12, PAPER, Some(LINE));
        c.illustration(x, y - 72);
        c.center(
            r(a.x, y + 15, a.w, 36),
            "选择目录，查看空间占用",
            21,
            Bold,
            INK,
        );
        c.center(
            r(a.x, y + 60, a.w, 27),
            "按 F5 盘点上方目录，也可拖入其他目录。只读文件信息。",
            14,
            Ui,
            DIM,
        );
        let pos = y + 116;
        for (left, key, w, caption) in [
            (x - 180, "Ctrl + L", 64, "编辑路径"),
            (x - 38, "Ctrl + O", 66, "选目录"),
            (x + 98, "F5", 36, "扫描"),
        ] {
            c.panel(r(left, pos + 1, w, 26), 6, LINE, None);
            c.panel(r(left, pos, w, 25), 6, WELL, Some(EDGE));
            c.center(r(left, pos, w, 25), key, 11, Mono, INK);
            c.text(r(left + w + 8, pos, 62, 25), caption, 12, Ui, DIM);
        }
    }
    fn summary(&mut self, s: &Snapshot) {
        let l = self.layout;
        let c = &mut self.canvas;
        let a = &s.data.scan;
        let compact = l.compact();
        let card = r(
            l.x,
            l.top + if compact { 46 } else { 49 },
            l.w,
            if compact { 71 } else { 83 },
        );
        c.card(card);
        let pad = 16;
        let top = card.y + if compact { 6 } else { 10 };
        let end = card.end() - pad;
        let y = top + if compact { 35 } else { 41 };
        let label = if a.complete {
            size(a.logical_bytes)
        } else {
            format!("≥ {}", size(a.logical_bytes))
        };
        let occupied = (label.chars().count() as i32 * 15 + 14).clamp(112, 197);
        c.text(
            r(card.x + pad, top, occupied, 36),
            label,
            if compact { 23 } else { 26 },
            Number,
            INK,
        );
        c.text(
            r(card.x + pad + occupied - 6, top + 4, 62, 30),
            "文件长度",
            12,
            Ui,
            DIM,
        );
        let mut right = end;
        if let Some(change) = &s.difference {
            let slot = r(end - 188, top + 2, 188, 30);
            right = slot.x - 14;
            let hot = self.ui.active(slot, Action::Changes);
            let unknown = change.reason.is_some();
            let col = if unknown { AMBER } else { TEAL };
            let summary = if unknown {
                "无法比较".to_string()
            } else {
                super::details::delta(change.total)
            };
            c.panel_alpha(
                slot,
                8,
                if unknown {
                    SAND
                } else if hot {
                    MINT
                } else {
                    TINT
                },
                255,
                Some((col, if hot { 140 } else { 65 })),
            );
            c.center(
                slot.at(0, 0, 168, 30),
                format!("较上次  {summary}"),
                12,
                Ui,
                col,
            );
            c.icon(Icon::Chevron, slot.at(162, 0, 24, 30), col);
        }
        let bar_start = card.x + pad + occupied + 58;
        let region = r(bar_start, top + 14, right - bar_start, 9);
        c.panel(region, 4, FAINT, None);
        c.parts(region, [a.review_bytes, a.protected_bytes, a.other_bytes]);
        let inner_w = card.w - pad * 2;
        let step = (inner_w / 4).min(230);
        for (i, (name, n, color)) in [
            ("待复核", a.review_bytes, SEA),
            ("受保护", a.protected_bytes, GOLD),
            ("未分类", a.other_bytes, FILL),
        ]
        .into_iter()
        .enumerate()
        {
            let x = card.x + pad + i as i32 * step;
            c.ellipse(r(x, y + 9, 8, 8), color);
            c.text(r(x + 14, y, 45, 25), name, 12, Ui, DIM);
            c.text(r(x + 60, y, step - 64, 25), size(n), 13, Number, INK);
        }
        let x = card.x + pad + step * 3;
        c.right(
            r(x, y, end - x, 25),
            format!("NTFS 分配  {}", amount(s.data.stats.allocated_bytes)),
            12,
            Ui,
            DIM,
        );
    }
    pub fn rows(&mut self, a: Rect, offset: i32, total: usize, n: &Cursor) -> Vec<(usize, Rect)> {
        self.canvas.card(a);
        let capacity = a.h - offset - 43;
        let row = if capacity >= 270 { 56 } else { 49 };
        let visible = (capacity / row).max(1) as usize;
        self.ui.visible = visible;
        let height = (capacity / visible as i32).clamp(45, 64);
        let start = n.start(total, visible);
        let end = (start + visible).min(total);
        self.canvas.line(
            a.x + 17,
            a.bottom() - 42,
            a.end() - 17,
            a.bottom() - 42,
            LINE,
        );
        let footer = if total == 0 {
            "0 项".to_owned()
        } else {
            format!("{}–{}  /  {} 项", start + 1, end, count(total))
        };
        self.canvas.text(
            r(a.x + 18, a.bottom() - 40, a.w - 110, 36),
            footer,
            12,
            Ui,
            DIM,
        );
        for (i, action, icon, ok) in [
            (0, Action::Up, Icon::Back, start > 0),
            (1, Action::Down, Icon::Chevron, end < total),
        ] {
            let b = r(a.end() - 81 + i * 35, a.bottom() - 35, 29, 28);
            let hot = ok && self.ui.active(b, action);
            self.canvas.panel(b, 6, if hot { TINT } else { BACK }, None);
            self.canvas.icon(icon, b, if ok { TEXT } else { FILL });
        }
        (start..end)
            .map(|i| {
                (
                    i,
                    a.at(
                        7,
                        offset + (i - start) as i32 * height,
                        a.w - 14,
                        height - 2,
                    ),
                )
            })
            .collect()
    }
}
pub fn moment(utc: Option<&str>) -> String {
    use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx,
    };
    let Some(date) = utc
        .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
        .and_then(|t| t.checked_to_offset(UtcOffset::UTC))
    else {
        return "未知".into();
    };
    if !(1601..=9999).contains(&date.year()) {
        return "未知".into();
    }
    let value = SYSTEMTIME {
        wYear: date.year() as u16,
        wMonth: date.month() as u16,
        wDay: date.day() as u16,
        wHour: date.hour() as u16,
        wMinute: date.minute() as u16,
        wSecond: date.second() as u16,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: a null zone requests the system's dynamic time zone. Keep an
    // explicit UTC fallback for dates for which Windows cannot convert.
    let (t, zone) = if unsafe {
        SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &value, &mut local)
    } != 0
    {
        (local, "本地")
    } else {
        (value, "UTC")
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02} {zone}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    )
}
