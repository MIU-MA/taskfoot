//! One active worker per window. Results never race navigation. Preview
//! records are scoped to their current page, and discarded after a decision.
use super::{
    details,
    draw::wide,
    model::*,
    shell,
    window::{JOB, NOTICE, Window},
};
use std::{path::PathBuf, sync::mpsc::TryRecvError};
use taskfoot::desktop::{Manage, Source};
use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};

impl Window {
    pub fn notice(&self, text: &str, bad: bool) {
        self.model.borrow_mut().notice = Some((text.to_owned(), bad));
        unsafe {
            SetTimer(self.hwnd, NOTICE, if bad { 7200 } else { 3600 }, None);
        }
        self.redraw();
    }
    fn dismiss(&self) {
        unsafe {
            KillTimer(self.hwnd, NOTICE);
        }
        self.model.borrow_mut().notice = None;
    }
    fn info(&self, title: &str, text: &str) {
        if self.modal.replace(true) {
            return;
        }
        super::dialog::show(self.hwnd, title, text, self.theme.get());
        self.modal.set(false);
    }
    fn choose(&self, title: &str) -> Option<PathBuf> {
        if self.modal.replace(true) {
            return None;
        }
        let picked = shell::folder(self.hwnd, title);
        self.modal.set(false);
        match picked {
            Ok(value) => value,
            Err(err) => {
                self.notice(&err, true);
                None
            }
        }
    }
    fn start(&self, request: Request) {
        if self.model.borrow().running.is_some() {
            return;
        }
        // Reserve polling before starting any worker, including a change.
        if unsafe { SetTimer(self.hwnd, JOB, 200, None) } == 0 {
            self.notice("无法启动进度监视，本次操作未开始。", true);
            return;
        }
        let owner = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        match Running::begin(request, move || {
            // A wakeup carries no application state or authority. If it is
            // dropped or the queue is full, the progress timer still polls.
            unsafe {
                PostThreadMessageW(owner, super::window::FINISHED, 0, 0);
            }
        }) {
            Ok(job) => {
                let quiet = job.quiet && self.model.borrow().live().is_some();
                self.model.borrow_mut().running = Some(job);
                if !quiet {
                    self.changed();
                }
            }
            Err(_) => {
                unsafe {
                    KillTimer(self.hwnd, JOB);
                }
                self.notice("无法启动工作线程，请稍后再试。", true)
            }
        }
    }
    pub fn poll(&self) {
        let (result, cancelled, changing, quiet) = {
            let m = self.model.borrow();
            let Some(job) = &m.running else { return };
            let result = match job.rx.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => {
                    self.redraw_progress();
                    return;
                }
                Err(_) => Err("工作线程意外中断。请刷新后核实状态。".into()),
            };
            (
                result,
                job.progress.cancelled(),
                job.changing,
                job.quiet && m.live().is_some(),
            )
        };
        unsafe {
            KillTimer(self.hwnd, JOB);
        }
        self.model.borrow_mut().running = None;
        if self.closing.get() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
            return;
        }
        if cancelled {
            self.changed();
            self.notice("操作已停止，未采用本次结果。", false);
            return;
        }
        match result {
            Ok(value) => {
                let changed = matches!(value, ResultData::Changed(_));
                let title = if matches!(value, ResultData::Bill(_)) {
                    "历史任务账单"
                } else {
                    "复测结果"
                };
                if let ResultData::Scanned(s) = &value
                    && self.path().as_deref().and_then(input_path).as_ref() != Some(&s.path)
                {
                    self.changed();
                    self.notice("目录路径已变化，已丢弃本次结果。", true);
                    return;
                }
                let message = self.model.borrow_mut().done(value);
                if quiet && self.model.borrow().live().is_some() {
                    self.live_timer();
                    self.redraw();
                    return;
                }
                if changed {
                    self.model.borrow_mut().snapshot = None;
                    self.model.borrow_mut().timeline = None;
                    self.model.borrow_mut().requested = None;
                    self.model.borrow_mut().focused = None;
                    self.model.borrow_mut().resources = None;
                    self.start(Request::Vault);
                    return;
                }
                self.changed();
                if self.model.borrow().notice.is_some() {
                    unsafe {
                        SetTimer(self.hwnd, NOTICE, 4400, None);
                    }
                }
                if let Some(message) = message {
                    self.info(title, &message)
                }
            }
            Err(error) => {
                if quiet {
                    self.model.borrow_mut().resources = None;
                }
                self.changed();
                if error.contains('\n') || error.chars().count() > 38 {
                    self.info("未完成本次操作", &error);
                } else {
                    self.notice(&error, true)
                }
                if changing {
                    self.model.borrow_mut().snapshot = None;
                    self.start(Request::Vault);
                }
            }
        }
    }
    fn scan(&self) {
        let Some(path) = self.path().as_deref().and_then(input_path) else {
            self.notice("请填写本地目录的完整路径，例如 D:\\work\\sample。", true);
            return;
        };
        let request = self.model.borrow_mut().scan_request(path);
        self.start(request);
    }
    pub fn open_history(&self, id: Option<uuid::Uuid>) {
        self.model.borrow_mut().requested = id;
        self.model.borrow_mut().commands_only = false;
        self.page(Page::History);
    }
    pub fn selection_changed(&self) {
        let request = self.model.borrow_mut().selection_request();
        if let Some(request) = request {
            self.start(request)
        } else {
            self.changed()
        }
    }
    pub fn live_tick(&self) {
        if self.closing.get() || self.modal.get() || self.ui.borrow().down.is_some() {
            return;
        }
        let id = {
            let m = self.model.borrow();
            if m.running.is_some() {
                return;
            }
            m.live()
        };
        if let Some(id) = id {
            self.start(Request::Resource(id, false))
        }
    }
    fn page(&self, page: Page) {
        {
            let mut m = self.model.borrow_mut();
            m.page = page;
            m.plan = None;
            if !matches!(page, Page::History | Page::Plan) {
                m.requested = None;
                m.focused = None;
                m.resources = None;
                m.timeline = None;
            }
            if page == Page::Vault {
                m.vault = None;
            }
        }
        match page {
            Page::History => {
                let job = self.model.borrow_mut().history_request();
                self.start(job)
            }
            Page::Vault => self.start(Request::Vault),
            _ => self.changed(),
        }
    }
    fn plan(&self) {
        let m = self.model.borrow();
        match m.page {
            Page::History => {
                let Some(t) = m.selected_task() else {
                    return;
                };
                if t.source != Source::Command || t.recoverable_count == 0 || !t.holds.is_empty() {
                    return;
                }
                let id = t.run_id;
                drop(m);
                if let Some(workspace) =
                    self.choose("选择启动任务时的可信目录。核实目录身份后将检查 Git 状态。")
                {
                    self.start(Request::Plan {
                        id,
                        workspace: Some(workspace),
                        held: None,
                    });
                }
            }
            Page::Vault => {
                let Some((id, Some(item))) = m
                    .vault
                    .as_ref()
                    .and_then(|v| v.entries.get(m.vault_cursor.selected))
                else {
                    return;
                };
                let request = Request::Plan {
                    id: *id,
                    workspace: None,
                    held: Some(item.path.clone()),
                };
                drop(m);
                self.start(request);
            }
            _ => {}
        }
    }
    fn apply(&self) {
        let m = self.model.borrow();
        let Some(plan) = m.plan.as_ref().filter(|_| m.page == Page::Plan) else {
            return;
        };
        let Some(item) = plan.items.get(m.plan_cursor.selected) else {
            return;
        };
        let Some(token) = item.confirmation.clone() else {
            return;
        };
        let (verb, request, note) = match item.state {
            "eligible" if plan.from == Page::History && plan.workspace.is_some() => (
                "隔离这处缓存",
                Manage::Hold(token),
                "请确认缓存可重建，且没有程序正在使用。将移至同卷隔离区，可恢复，不会释放磁盘空间。",
            ),
            "isolated" => (
                "恢复这处缓存",
                Manage::Restore(token),
                "将移回原任务的临时目录。若原位置已被占用，将拒绝覆盖。",
            ),
            _ => return,
        };
        let body = format!(
            "确定要{verb}吗？\n\n任务  {}\n原位置  tmp\\{}\n大小  {}\n\n{note}\n只处理选中的这一项，执行前再次核验。",
            plan.id,
            item.path.replace('/', "\\"),
            size(item.bytes)
        );
        let request = Request::Change {
            id: plan.id,
            workspace: plan.workspace.clone(),
            request,
        };
        drop(m);
        if self.modal.replace(true) {
            return;
        }
        let yes = unsafe {
            MessageBoxW(
                self.hwnd,
                wide(&body).as_ptr(),
                w!("TaskFoot · 确认操作"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
            ) == IDYES
        };
        self.modal.set(false);
        if !yes {
            return;
        }
        let mut m = self.model.borrow_mut();
        m.plan = None;
        m.page = Page::Vault;
        m.vault = None;
        drop(m);
        self.start(request)
    }
    pub fn act(&self, action: Action) {
        if self.modal.get() {
            return;
        }
        if self.model.borrow().running.is_some() {
            if action == Action::Stop {
                if let Some(job) = self
                    .model
                    .borrow()
                    .running
                    .as_ref()
                    .filter(|job| job.interruptible)
                {
                    job.progress.cancel();
                }
                self.changed();
            }
            return;
        }
        self.dismiss();
        let page = self.model.borrow().page;
        match action {
            Action::Page(Page::History) | Action::AllTasks => self.open_history(None),
            Action::HelpLink => self.page(Page::Guide),
            Action::Page(dest) => self.page(dest),
            Action::Theme(theme) => {
                self.theme.set(theme);
                theme.caption(self.hwnd);
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                        self.edit,
                        std::ptr::null(),
                        1,
                    );
                }
                self.redraw();
            }
            Action::MaskPath if page == Page::Scan => {
                let mut state = self.model.borrow_mut();
                state.masked = !state.masked;
                drop(state);
                self.changed();
            }
            Action::Pick => {
                if let Some(path) = self.choose("选择要只读扫描的本机目录") {
                    if page != Page::Scan {
                        self.page(Page::Scan);
                    }
                    if let Some(value) = path.to_str() {
                        self.set_path(value);
                    }
                }
            }
            Action::Temp => {
                self.set_path(&self.temp);
                if self.temp.is_empty() {
                    self.notice("未设置 TEMP，请手动选择目录。", true)
                }
            }
            Action::Scan if page == Page::Scan => self.scan(),
            Action::Order if page == Page::Scan => {
                let mut m = self.model.borrow_mut();
                if let Some(s) = m.snapshot.as_mut() {
                    s.toggle_order();
                    m.allocated = s.allocated;
                }
                drop(m);
                self.changed();
            }
            Action::Reverse if page == Page::Scan => {
                let mut m = self.model.borrow_mut();
                if let Some(s) = m.snapshot.as_mut() {
                    s.reverse();
                    m.ascending = s.ascending;
                }
                drop(m);
                self.changed();
            }
            Action::Filter(filter) if page == Page::Scan => {
                if let Some(s) = self.model.borrow_mut().snapshot.as_mut() {
                    s.filter(filter)
                }
                self.changed();
            }
            Action::Row(n) => {
                let visible = self.ui.borrow().visible;
                let mut m = self.model.borrow_mut();
                if page == Page::Scan
                    && let Some(s) = m.snapshot.as_mut()
                {
                    s.toggle_row(n, visible);
                } else {
                    m.select(n, visible);
                }
                drop(m);
                self.selection_changed();
            }
            Action::Up | Action::Down => {
                let visible = self.ui.borrow().visible.max(1);
                self.model
                    .borrow_mut()
                    .page_by(action == Action::Down, visible);
                self.selection_changed();
            }
            Action::Copy => {
                let text = details::copy(&self.model.borrow());
                if let Some(text) = text {
                    if shell::clipboard(self.hwnd, &text) {
                        self.notice(
                            if page == Page::Scan {
                                "已复制所选位置的完整路径。"
                            } else {
                                "已复制任务编号。"
                            },
                            false,
                        )
                    } else {
                        self.notice("剪贴板暂时不可用，请稍后再试。", true)
                    }
                }
            }
            Action::Check if page == Page::Scan => {
                let m = self.model.borrow();
                let Some(s) = &m.snapshot else { return };
                let Some(i) = s.current() else { return };
                let request = Request::Inspect(s.path.clone(), s.data.clone(), i);
                drop(m);
                self.start(request)
            }
            Action::CommandFilter if page == Page::History => {
                let mut m = self.model.borrow_mut();
                m.commands_only = !m.commands_only;
                drop(m);
                self.page(Page::History)
            }
            Action::MemoryMetric
            | Action::DiskMetric
            | Action::NextProcess
            | Action::GroupMetric
                if page == Page::History =>
            {
                let mut m = self.model.borrow_mut();
                match action {
                    Action::MemoryMetric => m.working_set = !m.working_set,
                    Action::GroupMetric => m.group_memory = !m.group_memory,
                    Action::DiskMetric => m.allocation = !m.allocation,
                    _ => m.next_process(),
                }
            }
            Action::ResourceDetails if page == Page::History => {
                let report = self
                    .model
                    .borrow()
                    .evidence()
                    .map(taskfoot::desktop::render_resources);
                if let Some(report) = report {
                    self.info("资源采样明细", &report)
                }
            }
            Action::Remeasure if page == Page::History => {
                let id = self.model.borrow().selected_task().map(|row| row.run_id);
                if let Some(id) = id {
                    self.start(Request::Resource(id, true))
                }
            }
            Action::Details if page == Page::History => {
                let m = self.model.borrow();
                let Some(t) = m.selected_task() else {
                    return;
                };
                let id = t.run_id;
                drop(m);
                self.start(Request::Bill(id));
            }
            Action::Details | Action::Coverage | Action::Changes => {
                let message = details::message(&self.model.borrow(), action);
                if let Some((title, body)) = message {
                    self.info(title, &body)
                }
            }
            Action::Verify if page == Page::History => {
                let m = self.model.borrow();
                let Some(t) = m.selected_task().filter(|t| t.source == Source::Command) else {
                    return;
                };
                let id = t.run_id;
                drop(m);
                self.start(Request::Verify(id));
            }
            Action::Plan => self.plan(),
            Action::Apply => self.apply(),
            Action::Back => {
                let from = self
                    .model
                    .borrow()
                    .plan
                    .as_ref()
                    .map_or(Page::History, |p| p.from);
                self.page(from)
            }
            Action::Refresh => match page {
                Page::History | Page::Vault => self.page(page),
                Page::Scan => self.scan(),
                Page::Plan => self.act(Action::Back),
                _ => {}
            },
            _ => {}
        }
        self.redraw();
    }
}
