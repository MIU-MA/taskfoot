use super::model::Filter;
use super::{
    Action, Canvas, Full, Hit, Page, State,
    model::{display, size},
    paint::{Align::*, Box2, Color},
};
use taskfoot::contracts::VERSION;

#[derive(Clone, Copy)]
struct Palette {
    bg: Color,
    paper: Color,
    line: Color,
    text: Color,
    muted: Color,
    accent: Color,
    soft: Color,
    hover: Color,
    blue: Color,
    amber: Color,
    button: Color,
    on_button: Color,
}
fn colors(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: 0x131619,
            paper: 0x1c2024,
            line: 0x30363c,
            text: 0xf1f5f8,
            muted: 0xa4b0bd,
            accent: 0x6fe0c6,
            soft: 0x203e38,
            hover: 0x292f35,
            blue: 0x84b9ff,
            amber: 0xffc277,
            button: 0x71dfc6,
            on_button: 0x10352c,
        }
    } else {
        Palette {
            bg: 0xf6f8fa,
            paper: 0xffffff,
            line: 0xe1e6ec,
            text: 0x152134,
            muted: 0x5a697c,
            accent: 0x087c68,
            soft: 0xe1f3ed,
            hover: 0xecf2f7,
            blue: 0x346ec1,
            amber: 0xa85410,
            button: 0x067b68,
            on_button: 0xffffff,
        }
    }
}

fn percent(v: Option<f32>) -> String {
    v.map_or_else(|| "—".into(), |n| format!("{n:.1}%"))
}
fn delta(d: Option<i128>) -> String {
    match d {
        None => "—".into(),
        Some(0) => "不变".into(),
        Some(n) => format!(
            "{} {}",
            if n < 0 { "−" } else { "+" },
            size(n.unsigned_abs() as u64)
        ),
    }
}

struct Frame<'a> {
    c: &'a mut Canvas,
    p: Palette,
    x: f32,
    r: f32,
    w: f32,
    h: f32,
    short: bool,
    hits: Vec<Hit>,
    hover: Option<Action>,
    focus: Option<Action>,
    count: usize,
    per: usize,
    start: usize,
}
impl Frame<'_> {
    fn hit(&mut self, area: Box2, action: Action) -> bool {
        let over = self.hover.as_ref() == Some(&action);
        self.hits.push(Hit(area, action));
        over
    }
    fn pill(&mut self, b: Box2, label: &str, action: Action, main: bool) {
        let p = self.p;
        let hot = self.hit(b, action);
        self.c.fill(
            b,
            8.,
            if main {
                if hot { p.accent } else { p.button }
            } else if hot {
                p.soft
            } else {
                p.paper
            },
        );
        if !main {
            self.c
                .border(b, 8., if hot { p.accent } else { p.line }, 1.)
        }
        self.c.text(
            b,
            label,
            13,
            true,
            if main {
                p.on_button
            } else if hot {
                p.accent
            } else {
                p.text
            },
            Center,
        );
    }
    fn link(&mut self, b: Box2, label: &str, act: Action) {
        let p = self.p;
        let hot = self.hit(b, act);
        if hot {
            self.c.fill(b, 7., p.soft)
        }
        self.c.text(b, label, 13, true, p.accent, Center);
    }
    fn logo(&mut self, x: f32, y: f32) {
        for (dy, span, dx) in [(0., 25., 0.), (8., 16., 4.), (16., 8., 4.)] {
            self.c.fill([x + dx, y + dy, span, 5.7], 2.2, self.p.accent);
        }
        self.c.text(
            [x + 34., y - 7., 111., 34.],
            "TaskFoot",
            21,
            true,
            self.p.text,
            Left,
        );
    }
    fn header(&mut self, ui: &State) {
        let (x, r, p) = (self.x, self.r, self.p);
        self.c.fill([0., 0., x + r, 58.], 0., p.paper);
        self.c.fill([0., 57.5, x + r, 0.8], 0., p.line);
        self.logo(x, 18.);
        if ui.page != Page::Overview {
            self.link([x + 145., 12., 98., 34.], "← 轻量首页", Action::Home);
        } else {
            let paused = ui.live.paused;
            let b = [x + 148., 13., 118., 32.];
            let hot = self.hit(b, Action::Pause);
            self.c.fill(b, 16., if paused { p.bg } else { p.soft });
            let accent = if paused { p.muted } else { p.accent };
            self.c.dot(x + 163., 29., 3.4, accent);
            let label = if paused {
                "继续采样  ▶"
            } else if hot {
                "暂停采样"
            } else {
                "每 2 秒刷新"
            };
            if !paused {
                for x in [x + 245., x + 250.] {
                    self.c.fill([x, 24., 2.2, 10.], 0.8, accent);
                }
            }
            self.c
                .text([x + 174., 12., 88., 33.], label, 12, true, accent, Left);
        }
        self.link(
            [r - 289., 12., 74., 34.],
            if ui.dark { "浅色" } else { "深色" },
            Action::Theme,
        );
        self.link([r - 211., 12., 82., 34.], "使用帮助", Action::Help);
        self.pill(
            [r - 117., 12., 117., 34.],
            "完整工作台  ↗",
            Action::Open(Full::Current),
            false,
        );
    }
    fn arrow(&self, x: f32, y: f32, c: Color) {
        self.c.line((x, y - 4.), (x + 4., y), c, 1.5);
        self.c.line((x + 4., y), (x, y + 4.), c, 1.5);
    }
    fn chart(&self, b: Box2, values: impl Iterator<Item = f32>, color: Color) {
        let [x, y, w, h] = b;
        let points: Vec<_> = values.collect();
        if points.len() < 2 {
            self.c.fill([x, y + h / 2., w, 1.], 0., self.p.line);
            if !points.is_empty() {
                self.c.dot(x + w - 1., y + h / 2., 2., color)
            }
            return;
        }
        let hi = points.iter().copied().fold(0., f32::max);
        let lo = points.iter().copied().fold(f32::INFINITY, f32::min);
        // A small fluctuation should not fill a whole chart.
        let span = (hi - lo).max(hi * 0.07).max(1.);
        let mid = (hi + lo) * 0.5;
        let point = |i: usize| {
            (
                x + w * (1. - (points.len() - 1 - i) as f32 / 30.),
                y + h * (0.5 - (points[i] - mid) / span),
            )
        };
        self.c.fill(
            [x, y + h * 0.5, (point(0).0 - x).max(0.), 0.9],
            0.,
            self.p.line,
        );
        for i in 1..points.len() {
            self.c.line(point(i - 1), point(i), color, 1.7);
        }
        let (a, b) = point(points.len() - 1);
        self.c.dot(a, b, 2.2, color);
    }
    fn metrics(&mut self, ui: &State) -> f32 {
        let p = self.p;
        let ht = if self.short { 83. } else { 108. };
        let y = if self.short { 69. } else { 78. };
        let col = self.w / 3.;
        self.c.fill([self.x, y, self.w, ht], 14., p.paper);
        self.c.border([self.x, y, self.w, ht], 14., p.line, 1.);
        let t = ui.live.totals.as_ref();
        let used = t.map(|v| size(v.used)).unwrap_or_else(|| "—".into());
        let cpu = percent(t.and_then(|v| v.cpu));
        let dev = t.map(|v| size(v.sum as u64)).unwrap_or_else(|| "—".into());
        for (i, (label, number, foot)) in [
            ("系统内存", used, t.map(|v| format!("共 {}", size(v.total)))),
            (
                "系统 CPU",
                cpu,
                t.map(|v| format!("{} 个逻辑处理器", v.cores)),
            ),
            (
                "开发工具和浏览器",
                dev,
                t.map(|v| {
                    if v.skipped == 0 {
                        format!("已读 {} 个进程", v.count)
                    } else {
                        format!("已读 {} 个进程 · 跳过 {} 个", v.count, v.skipped)
                    }
                }),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let x = self.x + col * i as f32;
            if i > 0 {
                self.c.fill([x, y + 18., 1., ht - 36.], 0., p.line)
            }
            let left = x + 20.;
            self.c.text(
                [left, y + if self.short { 8. } else { 13. }, col - 22., 20.],
                label,
                13,
                false,
                p.muted,
                Left,
            );
            self.c.text(
                [left, y + if self.short { 26. } else { 33. }, col - 34., 34.],
                &number,
                if self.short || col < 277. { 22 } else { 26 },
                true,
                p.text,
                Left,
            );
            self.c.text(
                [left, y + ht - 30., col - 22., 23.],
                foot.as_deref().unwrap_or("正在采样…"),
                12,
                false,
                p.muted,
                Left,
            );
            let chart_width = (col - 168.).clamp(42., 78.);
            let b = [
                x + col - chart_width - 22.,
                y + ht / 2. - 13.,
                chart_width,
                26.,
            ];
            if i == 0 {
                self.chart(b, ui.live.recent.iter().copied(), p.accent)
            } else if i == 1 {
                self.chart(b, ui.live.cpu.iter().copied(), p.blue)
            } else if let Some(t) = t
                && t.total > 0
            {
                let ratio = (t.sum as f32 / t.total as f32).min(1.);
                self.c.fill([b[0], b[1] + 12., b[2], 5.], 2.5, p.line);
                self.c
                    .fill([b[0], b[1] + 12., b[2] * ratio, 5.], 2.5, p.accent);
            }
        }
        y + ht
    }
    fn icon(&self, k: usize, x: f32, y: f32, c: Color) {
        let path = |pts: &[(f32, f32)]| {
            for p in pts.windows(2) {
                self.c
                    .line((x + p[0].0, y + p[0].1), (x + p[1].0, y + p[1].1), c, 1.65);
            }
        };
        match k {
            0 => {
                self.c.border([x + 1., y + 1., 15., 15.], 7.5, c, 1.8);
                path(&[(14., 14.), (20., 20.)]);
            }
            1 => path(&[
                (1., 6.),
                (1., 3.),
                (8., 3.),
                (10., 6.),
                (20., 6.),
                (20., 18.),
                (1., 18.),
                (1., 6.),
                (20., 6.),
            ]),
            2 => {
                self.c.border([x, y + 2., 21., 17.], 4., c, 1.7);
                path(&[(5., 7.), (8., 10.5), (5., 14.)]);
                path(&[(11., 14.), (16., 14.)])
            }
            _ => {
                self.c.border([x + 2., y + 1., 16., 19.], 3., c, 1.7);
                for i in [6., 10., 14.] {
                    path(&[(6., i), (14., i)])
                }
            }
        }
    }
    fn actions(&mut self, y: f32) {
        let p = self.p;
        let gap = 12.;
        let span = (self.w - 3. * gap) / 4.;
        let h = if self.short { 53. } else { 68. };
        for (i, (name, sub, act)) in [
            ("盘点临时文件", "只读查看 TEMP", Action::Temp),
            ("选择文件夹", "也可以直接拖入", Action::Choose),
            ("追踪一次任务", "记录内存与文件", Action::Open(Full::Launch)),
            ("最近任务", "回看任务账单", Action::History),
        ]
        .into_iter()
        .enumerate()
        {
            let x = self.x + i as f32 * (span + gap);
            let area = [x, y, span, h];
            let over = self.hit(area, act);
            let solid = i == 2;
            let accent = if solid {
                p.on_button
            } else if i == 3 {
                p.blue
            } else {
                p.accent
            };
            self.c.fill(
                area,
                11.,
                if solid {
                    if over { p.accent } else { p.button }
                } else if over {
                    p.soft
                } else {
                    p.paper
                },
            );
            if !solid {
                self.c
                    .border(area, 11., if over { p.accent } else { p.line }, 1.)
            }
            self.icon(i, x + 16., y + h / 2. - 10., accent);
            self.c.text(
                [x + 49., y + h / 2. - 22., span - 55., 24.],
                name,
                15,
                true,
                if solid { p.on_button } else { p.text },
                Left,
            );
            self.c.text(
                [x + 49., y + h / 2. + 2., span - 55., 20.],
                sub,
                12,
                false,
                if solid { p.on_button } else { p.muted },
                Left,
            );
        }
    }
    fn row_layout(&mut self, ui: &State, top: f32, n: usize) -> (usize, usize, f32) {
        let height = (self.h - 56. - top).max(1.);
        let rows = (height / if self.short { 37. } else { 45. })
            .floor()
            .max(1.) as usize;
        let start = (ui.offset / rows * rows).min(n.saturating_sub(1) / rows * rows);
        self.per = rows;
        self.count = n;
        self.start = start;
        (
            start,
            (start + rows).min(n),
            (height / rows as f32).min(58.),
        )
    }
    fn footer(&mut self, ui: &State) {
        let p = self.p;
        let y = self.h - 45.;
        let b = [self.x, y, 154., 32.];
        let over = self.hit(b, Action::Tray);
        self.c.fill(
            [self.x, y + 8., 30., 16.],
            8.,
            if ui.tray { p.accent } else { p.muted },
        );
        self.c.dot(
            self.x + if ui.tray { 22. } else { 8. },
            y + 16.,
            5.,
            p.paper,
        );
        self.c.text(
            [self.x + 40., y, 115., 32.],
            "最小化到托盘",
            12,
            false,
            if over { p.accent } else { p.muted },
            Left,
        );
        if self.count > self.per {
            let text = format!(
                "{}–{} / {}",
                self.start + 1,
                (self.start + self.per).min(self.count),
                self.count
            );
            let x = (self.x + self.r) / 2.;
            if self.start > 0 {
                self.link([x - 118., y, 60., 32.], "上一页", Action::Page(-1));
            }
            if self.start + self.per < self.count {
                self.link([x + 58., y, 60., 32.], "下一页", Action::Page(1));
            }
            self.c
                .text([x - 56., y, 112., 32.], &text, 12, false, p.muted, Center);
        }
        self.c.text(
            [self.r - 220., y, 220., 32.],
            &if ui.page == Page::Overview {
                if ui.live.paused {
                    "已暂停，显示上次读数".into()
                } else if ui
                    .live
                    .totals
                    .as_ref()
                    .is_some_and(|t| t.count > t.rows.len())
                {
                    "限内存最高的 2048 个进程".into()
                } else if ui.live.filter == Filter::Rising {
                    "上涨是线索，不能证明泄漏".into()
                } else {
                    "驻留内存可能重复计算共享页".into()
                }
            } else {
                format!("轻量模式    ·    v{VERSION}")
            },
            12,
            false,
            p.muted,
            Right,
        );
    }

    fn empty(&mut self, y: f32, headline: &str, sub: &str) {
        let p = self.p;
        let top = y + ((self.h - y - 50.) * 0.27).max(12.);
        self.c.text(
            [self.x, top, self.w, 32.],
            headline,
            18,
            true,
            p.text,
            Center,
        );
        self.c.text(
            [self.x, top + 34., self.w, 27.],
            sub,
            13,
            false,
            p.muted,
            Center,
        );
    }
    fn overview(&mut self, ui: &State) {
        let p = self.p;
        let (x, r) = (self.x, self.r);
        let metric_bottom = self.metrics(ui);
        self.actions(metric_bottom + if self.short { 10. } else { 14. });
        let y = metric_bottom + if self.short { 72. } else { 99. };
        let live = &ui.live;
        enum Row<'a> {
            Process(&'a crate::monitor::Reading),
            App(&'a super::model::App),
        }
        let expanded = live.picked.is_some();
        let rows: Vec<Row<'_>> = if expanded {
            live.children().into_iter().map(Row::Process).collect()
        } else {
            live.apps
                .iter()
                .filter(|a| live.filter.accepts(a))
                .map(Row::App)
                .collect()
        };
        let n = rows.len();
        if let Some(name) = &live.picked {
            self.link([x, y, 90., 32.], "← 返回排行", Action::Back);
            self.c.text(
                [x + 102., y, self.w - 330., 32.],
                &format!("{} · {n} 个进程", display(name)),
                16,
                true,
                p.text,
                Left,
            );
        } else {
            self.c
                .text([x, y, 118., 32.], "内存与 CPU", 17, true, p.text, Left);
            let mut left = x + 116.;
            for (filter, label, w) in [
                (Filter::All, "全部", 52.),
                (Filter::Ai, "AI 助手", 72.),
                (Filter::Dev, "开发工具", 84.),
                (Filter::Web, "浏览器", 72.),
                (Filter::Rising, "近期上涨", 86.),
            ] {
                let active = live.filter == filter;
                let area = [left, y + 1., w, 30.];
                let hot = self.hit(area, Action::Filter(filter));
                if active || hot {
                    self.c.fill(area, 8., if active { p.soft } else { p.hover })
                }
                self.c.text(
                    area,
                    label,
                    13,
                    active,
                    if active { p.accent } else { p.muted },
                    Center,
                );
                left += w + 4.;
            }
        }
        self.link(
            [r - 132., y, 132., 32.],
            "搜索与进程树  ↗",
            Action::Open(Full::Live),
        );
        let y = y + if self.short { 36. } else { 41. };
        let head = if self.short { 29. } else { 34. };
        let name = x + 20.;
        let trend = x + self.w * 0.36;
        let cpu = x + self.w * 0.53;
        let mem = x + self.w * 0.66;
        let diff = r - 164.;
        let top = y + head;
        let (start, end, h) = self.row_layout(ui, top, n);
        self.c.fill([x, y, self.w, self.h - y - 53.], 12., p.paper);
        self.c
            .border([x, y, self.w, self.h - y - 53.], 12., p.line, 1.);
        self.c.text(
            [name, y, 200., head],
            if expanded {
                "进程编号"
            } else {
                "应用 · 点击看进程"
            },
            12,
            false,
            p.muted,
            Left,
        );
        if !expanded {
            self.c.text(
                [trend - 72., y, 50., head],
                "进程数",
                12,
                false,
                p.muted,
                Right,
            );
        }
        self.c.text(
            [trend, y, 112., head],
            if expanded { "类型" } else { "近 60 秒" },
            12,
            false,
            p.muted,
            Left,
        );
        for (is_cpu, left, w, label) in [(true, cpu, 76., "CPU"), (false, mem, 96., "驻留内存")]
        {
            let sort = live.cpu_first == is_cpu;
            let b = [left, y + 2., w, head - 4.];
            let hot = self.hit(b, Action::Sort(is_cpu));
            if hot {
                self.c.fill(b, 6., p.soft)
            }
            self.c.text(
                b,
                &format!("{label}{}", if sort { "  ↓" } else { "" }),
                12,
                sort,
                if sort || hot { p.accent } else { p.muted },
                Right,
            );
        }
        self.c
            .text([diff, y, 120., head], "本次变化", 12, false, p.muted, Right);
        if n == 0 {
            let (a, b) = if expanded {
                (
                    "此应用已退出或不在采样范围内",
                    "返回全部应用可查看其余进程。",
                )
            } else if live.totals.is_none() {
                ("正在读取本机资源", "不会收集命令行或环境变量。")
            } else if live.filter == Filter::Rising {
                (
                    "暂未发现连续上涨的应用",
                    "同组进程观察至少 16 秒，净增至少 8 MiB，且最近 5 次读数连续上涨。",
                )
            } else if live.filter != Filter::All {
                (
                    "这类应用暂时没有读数",
                    "点「全部」查看其他开发工具和浏览器。",
                )
            } else {
                (
                    "没有找到匹配的进程",
                    "仅列出常见开发工具、AI 助手和浏览器。",
                )
            };
            self.empty(top, a, b);
        }
        for (i, item) in rows.iter().enumerate().take(end).skip(start) {
            let y = top + h * (i - start) as f32;
            self.c.fill([x + 15., y, self.w - 30., 0.8], 0., p.line);
            let (bytes, change, load) = match item {
                Row::Process(row) => {
                    self.c.text(
                        [name, y, trend - name - 12., h],
                        &format!("PID  {}", row.pid),
                        14,
                        true,
                        p.text,
                        Left,
                    );
                    let group = match row.group {
                        "ai" => "AI 助手",
                        "web" => "浏览器",
                        "node" => "Node.js",
                        "editor" => "编辑器",
                        "python" => "Python",
                        "rust" => "Rust",
                        _ => "开发工具",
                    };
                    self.c
                        .text([trend, y, 128., h], group, 13, false, p.muted, Left);
                    (row.bytes, row.delta, row.cpu)
                }
                Row::App(row) => {
                    let area = [x + 5., y + 1., self.w - 10., h - 1.];
                    let hot = self.hit(area, Action::Group(row.name.clone()));
                    if hot {
                        self.c.fill(area, 7., p.hover)
                    }
                    let color = if row.rising {
                        p.amber
                    } else if i % 3 == 1 {
                        p.blue
                    } else {
                        p.accent
                    };
                    self.c.fill(
                        [name, y + h * 0.5 - 12., 24., 24.],
                        7.,
                        if hot { p.paper } else { p.bg },
                    );
                    let char = display(&row.name)
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_ascii_uppercase();
                    self.c.text(
                        [name, y, 24., h],
                        &char.to_string(),
                        13,
                        true,
                        color,
                        Center,
                    );
                    self.c.text(
                        [name + 36., y, trend - name - 94., h],
                        display(&row.name),
                        14,
                        true,
                        p.text,
                        Left,
                    );
                    self.c.text(
                        [trend - 60., y, 38., h],
                        &row.members.len().to_string(),
                        12,
                        false,
                        p.muted,
                        Right,
                    );
                    self.chart(
                        [trend, y + h / 2. - 8., (cpu - trend - 6.).min(124.), 16.],
                        live.wave(&row.name),
                        color,
                    );
                    self.arrow(r - 25., y + h * 0.5, p.muted);
                    (row.bytes, row.change, row.cpu)
                }
            };
            self.c
                .text([cpu, y, 76., h], &percent(load), 14, false, p.text, Right);
            self.c
                .text([mem, y, 96., h], &size(bytes), 14, true, p.text, Right);
            let tone = match change {
                Some(v) if v > 0 => p.amber,
                Some(v) if v < 0 => p.accent,
                _ => p.muted,
            };
            self.c
                .text([diff, y, 120., h], &delta(change), 13, false, tone, Right);
        }
    }
    fn compact(&mut self, ui: &State) {
        let p = self.p;
        let (x, r) = (20., self.x + self.r - 20.);
        self.c.clear(p.paper);
        self.c.dot(x + 4., 25., 3., p.accent);
        self.c
            .text([x + 16., 8., 152., 34.], "设备概况", 16, true, p.text, Left);
        self.link([r - 56., 10., 56., 30.], "收起", Action::Park);
        let t = ui.live.totals.as_ref();
        let used = t.map_or_else(|| "—".into(), |v| size(v.used));
        for (i, (name, val)) in [
            ("系统内存", used),
            ("系统 CPU", percent(t.and_then(|v| v.cpu))),
        ]
        .iter()
        .enumerate()
        {
            let a = x + ((r - x) / 2. + 6.) * i as f32;
            self.c
                .text([a, 49., 135., 22.], name, 12, false, p.muted, Left);
            self.c
                .text([a, 70., 142., 30.], val, 21, true, p.text, Left);
        }
        self.c.fill([x, 111., r - x, 1.], 0., p.line);
        self.c.text(
            [x, 118., 171., 23.],
            "开发工具和浏览器",
            12,
            false,
            p.muted,
            Left,
        );
        self.c.text(
            [r - 105., 118., 105., 23.],
            "驻留内存",
            12,
            false,
            p.muted,
            Right,
        );
        if let Some(t) = t {
            for (i, row) in t.rows.iter().take(3).enumerate() {
                let y = 145. + 29. * i as f32;
                self.c.text(
                    [x, y, r - x - 100., 29.],
                    &format!(
                        "{}   ·   {}",
                        display(super::model::app_name(&row.name)),
                        row.pid
                    ),
                    13,
                    false,
                    p.text,
                    Left,
                );
                self.c.text(
                    [r - 100., y, 100., 29.],
                    &size(row.bytes),
                    13,
                    true,
                    p.text,
                    Right,
                );
            }
        }
        self.pill(
            [x, self.h - 56., r - x, 36.],
            "回到轻量首页",
            Action::Expand,
            false,
        );
    }

    fn disk(&mut self, ui: &State) {
        let (x, r, p) = (self.x, self.r, self.p);
        let y = 78.;
        self.c
            .text([x, y, 245., 36.], "磁盘占用", 22, true, p.text, Left);
        if let Some(job) = &ui.busy {
            self.pill([r - 108., y, 108., 34.], "停止盘点", Action::Back, false);
            let path = job.folder.to_string_lossy();
            self.c.text(
                [x, y + 66., self.w, 34.],
                display(&path),
                14,
                false,
                p.muted,
                Left,
            );
            self.empty(
                200.,
                &format!("已查看 {} 项", job.progress.entries()),
                "正在只读统计磁盘分配量，遇到链接会跳过。",
            );
            return;
        }
        self.pill([r - 250., y, 110., 34.], "临时目录", Action::Temp, false);
        self.pill([r - 128., y, 128., 34.], "选择文件夹", Action::Choose, true);
        let Some(f) = &ui.folder else {
            self.empty(
                148.,
                "选择一个文件夹",
                "可以拖入本机文件夹，或点右上角的「临时目录」。",
            );
            return;
        };
        let view = &f.items;
        let bytes = view.allocated_bytes;
        let present = bytes.map_or_else(|| "部分未知".into(), size);
        let status = if !view.complete {
            let has = |key: &str| view.warnings.iter().any(|w| w == key);
            let reason = if has("scan_limit") {
                "达到扫描上限"
            } else if has("depth_limit") {
                "目录过深"
            } else if has("identity_changed") || has("entry_changed") {
                "扫描时发生变化"
            } else if has("permission_denied") {
                "权限不足"
            } else if has("reparse_skipped") {
                "跳过链接"
            } else if has("allocation_unavailable") {
                "占用量不完整"
            } else if has("placeholder_skipped") || has("offline_skipped") {
                "跳过离线内容"
            } else {
                "部分内容不可读"
            };
            if view.skipped_entries == 0 {
                format!("部分结果 · {reason}")
            } else {
                format!("部分结果 · {reason} · 跳过 {} 项", view.skipped_entries)
            }
        } else {
            "盘点完成".to_owned()
        };
        let path = f.place.0.to_string_lossy();
        let mut left = x;
        if !ui.trail.is_empty() {
            self.link([x, 124., 92., 32.], "← 返回上级", Action::Back);
            left += 100.;
        }
        self.c.text(
            [left, 124., r - left - 86., 32.],
            display(&path),
            13,
            false,
            p.muted,
            Left,
        );
        self.link([r - 78., 124., 78., 32.], "重新盘点", Action::Refresh);
        self.c.fill([x, 168., self.w, 68.], 12., p.paper);
        self.c.border([x, 168., self.w, 68.], 12., p.line, 1.);
        self.c
            .text([x + 18., 174., 200., 30.], &present, 20, true, p.text, Left);
        self.c.text(
            [x + 18., 203., 222., 25.],
            &format!("已读 {} 项", view.entries_seen),
            12,
            false,
            p.muted,
            Left,
        );
        let info = if view.location_count > view.space.len() {
            format!("{status} · 显示前 {} 处", view.space.len())
        } else {
            status
        };
        self.c.text(
            [x + 220., 175., self.w - 435., 28.],
            &info,
            14,
            true,
            if view.complete { p.accent } else { p.amber },
            Left,
        );
        self.c.text(
            [x + 220., 201., self.w - 435., 25.],
            "只读结果，点击文件夹下钻，定位可查看原件。",
            12,
            false,
            p.muted,
            Left,
        );
        self.pill(
            [r - 188., 184., 169., 36.],
            "看分布与检查占用  ↗",
            Action::Open(Full::Current),
            false,
        );
        let y = 252.;
        let start = x + 18.;
        let marker = x + self.w * 0.48;
        let right = r - 140.;
        let head = 32.;
        self.c.fill([x, y, self.w, self.h - y - 53.], 12., p.paper);
        self.c
            .border([x, y, self.w, self.h - y - 53.], 12., p.line, 1.);
        self.c.text(
            [start, y, 180., head],
            "文件或文件夹",
            12,
            false,
            p.muted,
            Left,
        );
        self.c.text(
            [marker, y, 145., head],
            "类型与保护",
            12,
            false,
            p.muted,
            Left,
        );
        self.c.text(
            [right - 110., y, 148., head],
            "磁盘占用  ↓",
            12,
            false,
            p.muted,
            Right,
        );
        let (a, b, h) = self.row_layout(ui, y + head, view.space.len());
        if view.space.is_empty() {
            self.empty(
                y + head,
                "未发现可排行的内容",
                "空文件夹、零字节项目和跳过的项目可能不会列出。",
            )
        }
        for pos in a..b {
            let index = pos;
            let item = &view.space[index];
            let row = y + head + (pos - a) as f32 * h;
            let dir = item.kind == "directory";
            let hit = [x + 4., row + 1., self.w - 95., h - 1.];
            let hot = dir && self.hit(hit, Action::Child(index));
            self.c.fill([start, row, self.w - 36., 0.8], 0., p.line);
            if hot {
                self.c.fill(hit, 7., p.hover)
            }
            if let Some(total) = bytes
                && total > 0
                && let Some(n) = item.allocated_bytes
            {
                self.c.fill(
                    [
                        start,
                        row + h - 3.,
                        (marker - start - 20.) * (n as f32 / total as f32).min(1.),
                        2.,
                    ],
                    1.,
                    p.accent,
                );
            }
            let tag = if item.protected_bytes() > 0 || !item.protected_by_reason.is_empty() {
                "含保护项"
            } else if !item.warnings.is_empty() {
                "信息不全"
            } else if item.dependency_bytes > 0 {
                "含依赖"
            } else if item.archive_bytes > 0 {
                "归档 · 先确认"
            } else if dir {
                "文件夹"
            } else {
                "文件"
            };
            self.icon(
                if dir { 1 } else { 3 },
                start,
                row + h / 2. - 10.,
                if dir { p.accent } else { p.muted },
            );
            self.c.text(
                [start + 34., row, marker - start - 57., h],
                display(&item.path),
                14,
                dir,
                p.text,
                Left,
            );
            if dir {
                self.arrow(marker - 19., row + h * 0.5, p.muted)
            }
            self.c.text(
                [marker, row, 128., h],
                tag,
                13,
                false,
                if tag == "含保护项" || tag == "信息不全" {
                    p.amber
                } else {
                    p.muted
                },
                Left,
            );
            self.c.text(
                [right - 110., row, 148., h],
                &item.allocated_bytes.map_or_else(|| "未知".into(), size),
                14,
                true,
                p.text,
                Right,
            );
            self.link(
                [r - 82., row + 4., 67., h - 8.],
                "定位  ↗",
                Action::Reveal(index),
            );
        }
    }
    fn history(&mut self, ui: &State) {
        let (x, r, p) = (self.x, self.r, self.p);
        self.c
            .text([x, 74., 220., 39.], "最近任务", 22, true, p.text, Left);
        self.link([r - 300., 75., 84., 35.], "刷新", Action::Refresh);
        self.pill(
            [r - 201., 75., 90., 35.],
            "时间轴  ↗",
            Action::Open(Full::Bills),
            false,
        );
        self.pill(
            [r - 100., 75., 100., 35.],
            "追踪命令",
            Action::Open(Full::Launch),
            true,
        );
        if ui.reading.is_some() {
            self.empty(140., "正在读取任务账单", "仅核对这台电脑上的记录。");
            return;
        }
        if ui.tasks.is_empty() {
            self.empty(
                125.,
                if ui.loaded {
                    "还没有任务账单"
                } else {
                    "未能读取本机账单"
                },
                "想找已有文件，直接盘点目录。想看内存变化，从追踪一条命令开始。",
            );
            self.pill(
                [x + self.w / 2. - 154., self.h * 0.6, 144., 40.],
                "盘点临时文件",
                Action::Temp,
                false,
            );
            self.pill(
                [x + self.w / 2. + 10., self.h * 0.6, 144., 40.],
                "追踪一次任务",
                Action::Open(Full::Launch),
                true,
            );
            return;
        }
        self.c.text(
            [x, 117., self.w, 26.],
            "点击一行查看过程和复测结果。文件大小来自任务目录的历史快照。",
            13,
            false,
            p.muted,
            Left,
        );
        let y = 160.;
        let a = x + self.w * 0.37;
        let b = x + self.w * 0.60;
        self.c.fill([x, y, self.w, self.h - y - 53.], 12., p.paper);
        self.c
            .border([x, y, self.w, self.h - y - 53.], 12., p.line, 1.);
        self.c
            .text([x + 16., y, 182., 34.], "任务", 12, false, p.muted, Left);
        self.c.text(
            [a, y, 160., 34.],
            "开始时间 · 本机",
            12,
            false,
            p.muted,
            Left,
        );
        self.c
            .text([b, y, 120., 34.], "上次观察", 12, false, p.muted, Left);
        self.c.text(
            [r - 172., y, 130., 34.],
            "文件大小",
            12,
            false,
            p.muted,
            Right,
        );
        let (start, end, h) = self.row_layout(ui, y + 34., ui.tasks.len());
        for i in start..end {
            let item = &ui.tasks[i];
            let y = y + 34. + (i - start) as f32 * h;
            self.c.fill([x + 15., y, self.w - 30., 0.8], 0., p.line);
            let area = [x + 5., y + 1., self.w - 10., h - 1.];
            if self.hit(area, Action::Open(Full::Task(item.id))) {
                self.c.fill(area, 7., p.hover)
            }
            let label = if item.label.is_empty() {
                item.source
            } else {
                &item.label
            };
            self.c.text(
                [x + 16., y, a - x - 28., h],
                display(label),
                14,
                true,
                p.text,
                Left,
            );
            self.c
                .text([a, y, b - a - 6., h], &item.when, 13, false, p.muted, Left);
            self.c.text(
                [b, y, r - b - 156., h],
                item.status,
                13,
                false,
                p.text,
                Left,
            );
            let qty = item.bytes.map_or_else(
                || "—".into(),
                |s| {
                    if item.partial {
                        format!("{} · 部分", size(s))
                    } else {
                        size(s)
                    }
                },
            );
            self.c
                .text([r - 168., y, 126., h], &qty, 13, true, p.text, Right);
            self.arrow(r - 25., y + h / 2., p.muted);
        }
    }

    fn guide(&mut self) {
        let (x, r, p) = (self.x, self.r, self.p);
        self.c.text(
            [x, 76., self.w, 38.],
            "你想查什么？",
            23,
            true,
            p.text,
            Left,
        );
        self.c.text(
            [x, 116., self.w, 25.],
            "已有的文件可以直接看。需要把资源变化对应到某次任务时，再启动追踪。",
            14,
            false,
            p.muted,
            Left,
        );
        let h = ((self.h - 228.) / 3.).min(126.);
        for (i, (name, copy, label, act)) in [
            (
                "哪个程序占内存？",
                "先看应用排行，再点进程组看编号和 CPU。一次上涨不能证明内存泄漏。",
                "看实时排行",
                Action::Home,
            ),
            (
                "磁盘空间去了哪里？",
                "点右侧按钮查看临时目录，或把文件夹拖入窗口。首页不会改动文件。",
                "盘点临时文件",
                Action::Temp,
            ),
            (
                "这次构建留下了什么？",
                "点击「填入示例」体验内存变化，或选择你信任的程序。结束后查看账单。",
                "追踪一次任务",
                Action::Open(Full::Launch),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 154. + h * i as f32;
            self.c.fill([x, y, self.w, h - 10.], 12., p.paper);
            self.c.border([x, y, self.w, h - 10.], 12., p.line, 1.);
            self.c.text(
                [x + 18., y + h / 2. - 31., self.w - 212., 24.],
                name,
                16,
                true,
                p.text,
                Left,
            );
            self.c.text(
                [x + 18., y + h / 2. - 3., self.w - 204., 25.],
                copy,
                13,
                false,
                p.muted,
                Left,
            );
            self.pill([r - 150., y + h / 2. - 22., 128., 34.], label, act, false);
        }
        self.c.text(
            [x, 154. + 3. * h, self.w, 25.],
            "F6 切换工作台    ·    Ctrl + K 快速查找    ·    Ctrl + O 选择文件夹    ·    Esc 返回",
            12,
            false,
            p.muted,
            Left,
        );
    }
}

pub(super) fn draw(c: &mut Canvas, ui: &mut State, width: f32, height: f32) {
    let x = ((width - 1160.) * 0.5).max(24.);
    let mut f = Frame {
        c,
        p: colors(ui.dark),
        x,
        r: width - x,
        w: width - 2. * x,
        h: height,
        short: height < 650.,
        hits: vec![],
        hover: ui.hover.clone(),
        focus: ui.focus.clone(),
        count: 0,
        per: 1,
        start: 0,
    };
    f.c.clear(f.p.bg);
    if ui.compact {
        f.compact(ui)
    } else {
        f.header(ui);
        match ui.page {
            Page::Overview => f.overview(ui),
            Page::Disk => f.disk(ui),
            Page::History => f.history(ui),
            Page::Help => f.guide(),
        }
        f.footer(ui);
        if let Some(error) = &ui.failure {
            let area = [x, height - 92., f.w, 38.];
            f.hit(area, Action::Dismiss);
            f.c.fill(area, 8., f.p.text);
            f.c.text(
                [f.r - 36., height - 92., 32., 38.],
                "×",
                18,
                false,
                f.p.paper,
                Center,
            );
            f.c.text(area, error, 13, true, f.p.paper, Center);
        }
    }
    if let Some(active) = f.hits.iter().find(|h| Some(&h.1) == f.focus.as_ref()) {
        f.c.border(active.0, 7., f.p.accent, 2.);
    }
    ui.hits = f.hits;
    ui.row_count = f.count;
    ui.page_len = f.per;
    ui.offset = f.start;
}
