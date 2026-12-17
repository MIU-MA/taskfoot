use super::{
    art::Icon,
    draw::{Face::*, *},
    model::*,
    view::View,
};
use taskfoot::desktop::{self, explain};
use uuid::Uuid;

pub fn elapsed(ms: Option<u64>) -> String {
    match ms {
        Some(n) if n < 1000 => format!("{n} ms"),
        Some(n) if n < 60_000 => format!("{:.2} 秒", n as f64 / 1000.),
        Some(n) => format!("{} 分 {} 秒", n / 60000, n / 1000 % 60),
        None => "未知".into(),
    }
}
pub fn usage(u: Option<&desktop::Usage>) -> String {
    match u {
        Some(d) if d.complete => size(d.logical_bytes),
        Some(d) => format!("至少 {}", size(d.logical_bytes)),
        None => "未知".into(),
    }
}
pub fn label(t: &desktop::Row) -> String {
    if t.label.trim().is_empty() {
        format!(
            "{} · {}",
            desktop::source(t.source),
            &t.run_id.to_string()[..8]
        )
    } else {
        t.label.clone()
    }
}
impl View<'_> {
    pub fn guide(&mut self) {
        let l = self.layout;
        let a = r(l.x, l.top, l.w, l.bottom - l.top);
        let width = (a.w - 18) / 2;
        let height = (a.h - 16) / 2;
        let cards = [
            (
                Icon::Scan,
                "盘点一个目录",
                "粘贴或拖入本机目录，按 F5 扫描。再按 F5 查看变化。眼睛按钮只遮住盘点根路径，文件名仍可见。",
                "Ctrl + L  编辑路径     Ctrl + H  隐藏路径",
                TEAL,
                TINT,
            ),
            (
                Icon::Shield,
                "核对风险",
                "按空格展开所选行。检查占用会短暂尝试独占打开文件。未见冲突、文件较旧或命中依赖规则都不能证明可以删除。",
                "Enter  查看详情     Esc  停止扫描或检查",
                TEAL,
                MINT,
            ),
            (
                Icon::Log,
                "跟踪一次任务",
                "用 run 包住命令，在任务追踪中查看内存和磁盘。加 --watch 12 观察退出后的进程，作业清空会提前结束。",
                "taskfoot run --watch 12 -- cargo.exe test",
                LILAC,
                LAVENDER,
            ),
            (
                Icon::Box,
                "隔离与恢复",
                "只处理有凭据的专用临时缓存。选择当时的可信启动目录，核对 Git 和占用后逐项确认。同卷隔离可恢复，不释放空间。",
                "不提供永久删除或结束进程",
                AMBER,
                SAND,
            ),
        ];
        for (i, (icon, title, body, note, fg, bg)) in cards.into_iter().enumerate() {
            let panel = a.at(
                (i as i32 % 2) * (width + 18),
                (i as i32 / 2) * (height + 16),
                width,
                height,
            );
            self.canvas.card(panel);
            let badge = panel.at(22, 22, 42, 42);
            self.canvas.panel_alpha(badge, 12, bg, 255, Some((fg, 70)));
            self.canvas.icon(icon, badge, fg);
            self.canvas
                .text(panel.at(78, 22, width - 95, 42), title, 17, Bold, INK);
            self.canvas
                .wrap(panel.at(24, 83, width - 48, height - 138), body, 14, TEXT);
            let pill = panel.at(22, height - 52, width - 44, 32);
            self.canvas.panel_alpha(pill, 8, bg, 180, Some((fg, 60)));
            self.canvas.text(
                pill.at(12, 0, pill.w - 24, 32),
                note,
                12,
                if i == 2 { Mono } else { Ui },
                fg,
            );
        }
    }
    pub fn records(&mut self, m: &Model) {
        if m.page == Page::History {
            return self.resources(m);
        }
        let l = self.layout;
        let plan = m.page == Page::Plan;
        let (header, empty, tip, icon) = match m.page {
            Page::Vault => {
                let count = m.vault.as_ref().map_or(0, |v| v.uncertain);
                (
                    format!("同卷隔离不释放空间  ·  大小取自原记录  ·  {count} 项未核实"),
                    "隔离区为空",
                    "只有经过确认的任务缓存才会出现在这里。",
                    Icon::Box,
                )
            }
            _ => (
                "仅复核本次任务的专用缓存。同卷隔离不释放空间。".into(),
                "没有可复核的缓存",
                "请保留原有内容。",
                Icon::Shield,
            ),
        };
        self.canvas
            .text(r(l.x, l.top, l.w - 115, 37), header, 13, Ui, DIM);
        self.button(
            r(l.x + l.w - 95, l.top, 95, 36),
            if plan { Action::Back } else { Action::Refresh },
            if plan { "返回" } else { "刷新" },
            Some(if plan { Icon::Back } else { Icon::Restart }),
            false,
        );
        let top = l.top + 54;
        let Some((n, total)) = m.cursor().filter(|(_, len)| *len > 0) else {
            let a = r(l.x, top, l.w, l.bottom - top);
            let middle = a.y + a.h / 2;
            self.canvas.card(a);
            let badge = r(a.x + a.w / 2 - 30, middle - 86, 60, 60);
            self.canvas.panel(badge, 17, TINT, None);
            self.canvas.icon(icon, badge, TEAL);
            let unknown = m.cursor().is_none()
                || m.vault
                    .as_ref()
                    .is_some_and(|v| m.page == Page::Vault && v.uncertain > 0)
                || m.timeline
                    .as_ref()
                    .is_some_and(|t| m.page == Page::History && t.invalid > 0);
            self.canvas.center(
                r(a.x, middle - 7, a.w, 36),
                if unknown {
                    "没有可核实的记录"
                } else {
                    empty
                },
                19,
                Bold,
                INK,
            );
            self.canvas.center(
                r(a.x, middle + 36, a.w, 28),
                if unknown {
                    "记录可能不完整，请保留现状并检查原始登记。"
                } else {
                    tip
                },
                14,
                Ui,
                DIM,
            );
            self.link(
                r(a.x + a.w / 2 - 51, middle + 84, 102, 32),
                Action::HelpLink,
                "查看使用帮助",
            );
            return;
        };
        let (a, details) = l.split(top, (l.w * 42 / 100).clamp(317, 450));
        let entries = self.rows(a, 57, total, n);
        self.canvas.text(
            a.at(19, 10, a.w - 38, 35),
            if plan {
                "待复核缓存"
            } else if m.page == Page::Vault {
                "隔离记录"
            } else {
                "最近任务"
            },
            16,
            Bold,
            INK,
        );
        self.canvas
            .line(a.x + 18, a.y + 50, a.end() - 18, a.y + 50, LINE);
        for (i, area) in entries {
            let selected = n.selected == i;
            let hot = self.ui.active(area, Action::Row(i));
            if selected {
                self.canvas
                    .panel_alpha(area, 8, TINT, 255, Some((TEAL, 72)));
                self.canvas
                    .panel(area.at(0, 8, 3, area.h - 16), 2, TEAL, None);
            } else if hot {
                self.canvas.panel(area, 8, HOVER, None);
            }
            let (name, stamp, badge) = match m.page {
                Page::Vault => {
                    let (id, item) = &m.vault.as_ref().unwrap().entries[i];
                    let summary = item
                        .as_ref()
                        .map_or_else(|| "身份未核实".into(), |s| s.path.clone());
                    (
                        summary,
                        format!("任务 {}", &id.to_string()[..8]),
                        if item.is_some() {
                            ("已隔离", TEAL, TINT)
                        } else {
                            ("保留", AMBER, SAND)
                        },
                    )
                }
                _ => {
                    let item = &m.plan.as_ref().unwrap().items[i];
                    let state = match item.state {
                        "eligible" => ("待确认", AMBER, SAND),
                        "isolated" => ("已隔离", TEAL, MINT),
                        _ => ("暂缓", DIM, FAINT),
                    };
                    (
                        item.path.clone(),
                        format!("{}  ·  {}", item.kind, size(item.bytes)),
                        state,
                    )
                }
            };
            let middle = area.y + area.h / 2;
            self.canvas.text(
                r(area.x + 13, middle - 22, area.w - 106, 24),
                name,
                14,
                if selected { Bold } else { Ui },
                if selected { DEEP } else { INK },
            );
            self.canvas.text(
                r(area.x + 13, middle + 2, area.w - 107, 19),
                stamp,
                12,
                Ui,
                DIM,
            );
            self.tag(
                r(area.end() - 79, middle - 12, 67, 24),
                badge.0,
                badge.2,
                badge.1,
            );
        }
        self.canvas.card(details);
        match m.page {
            Page::Vault => {
                let (id, s) = &m.vault.as_ref().unwrap().entries[n.selected];
                self.cache_detail(
                    details,
                    *id,
                    s.as_ref().map(|item| (&*item.path, item.bytes)),
                    if s.is_some() {
                        "已匹配隔离目录身份。恢复前仍会检查文件元数据与原位置，拒绝覆盖。"
                    } else {
                        "无法核实原凭据或位置，请保留。"
                    },
                    s.as_ref().map(|_| (Action::Plan, "复核恢复")),
                );
            }
            _ => {
                let plan = m.plan.as_ref().unwrap();
                let item = &plan.items[n.selected];
                let verb = if item.confirmation.is_some() {
                    match item.state {
                        "isolated" => Some((Action::Apply, "恢复到原位置")),
                        "eligible" if plan.from == Page::History => {
                            Some((Action::Apply, "隔离此缓存"))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                self.cache_detail(
                    details,
                    plan.id,
                    Some((&item.path, item.bytes)),
                    match item.state{
                        "eligible"=>"缓存布局和元数据核对通过。仍需确认可以重建，且无人使用。隔离不会释放空间。",
                        "isolated"=>"已核对隔离凭据。恢复时将再次检查原路径，拒绝覆盖同名文件或目录。",
                        state=>explain(state),
                    },
                    verb,
                );
            }
        }
    }
    fn task_id(&mut self, a: Rect, id: Uuid) {
        self.canvas
            .text(a.at(20, 14, a.w - 126, 30), "任务编号", 14, Bold, INK);
        self.chip(
            a.at(a.w - 108, 14, 88, 28),
            Action::Copy,
            "复制编号",
            Some(Icon::Copy),
        );
        let box_r = a.at(20, 48, a.w - 40, 28);
        self.canvas.panel(box_r, 6, WELL, Some(LINE));
        self.canvas.text(
            box_r.at(10, 0, box_r.w - 20, 28),
            id.to_string(),
            12,
            Mono,
            TEXT,
        );
        self.canvas
            .line(a.x + 19, a.y + 88, a.end() - 19, a.y + 88, LINE);
    }
    fn cache_detail(
        &mut self,
        a: Rect,
        id: Uuid,
        info: Option<(&str, u64)>,
        note: &str,
        action: Option<(Action, &str)>,
    ) {
        self.task_id(a, id);
        if let Some((name, n)) = info {
            self.canvas.text(
                a.at(20, 100, a.w - 40, 24),
                "临时目录内的原位置",
                12,
                Ui,
                DIM,
            );
            self.canvas.wrap(a.at(20, 128, a.w - 40, 62), name, 14, INK);
            self.canvas
                .text(a.at(20, 196, 110, 28), "原记录大小", 13, Ui, DIM);
            self.canvas
                .right(a.at(130, 196, a.w - 150, 28), size(n), 16, Number, INK);
        }
        let callout = a.at(18, 238, a.w - 36, 80);
        self.canvas
            .panel_alpha(callout, 9, WELL, 255, Some((LINE, 255)));
        self.canvas
            .panel(callout.at(0, 10, 3, callout.h - 20), 2, TEAL, None);
        self.canvas
            .wrap(callout.at(14, 10, callout.w - 24, 60), note, 13, TEXT);
        if let Some((key, label)) = action {
            self.button(a.at(18, a.h - 59, a.w - 36, 40), key, label, None, true);
        }
    }
}
