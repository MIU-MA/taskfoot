//! One UI thread owns the window and all Win32 objects. The user-data pointer
//! is installed after construction and removed on WM_NCDESTROY. Callbacks
//! share &Window. Drop all RefCell guards before any operation that can pump
//! messages, including focus changes, modal dialogs, and SetWindowTextW.
use super::{
    draw::{self, Canvas, Face, Fonts, Imaging, dip, px, wide},
    model::{Action, Entry, Model, Page},
    shell::{self, Apartment},
    view::{Controls, Layout, MIN_H, MIN_W, View},
};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSELEAVE},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{
                DefSubclassProc, DragAcceptFiles, HDROP, RemoveWindowSubclass, SetWindowSubclass,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
pub const JOB: usize = 11;
pub const FINISHED: u32 = WM_APP + 7;
pub const NOTICE: usize = 12;
const LIVE: usize = 13;
pub struct Window {
    pub hwnd: HWND,
    pub edit: HWND,
    dpi: Cell<u32>,
    fonts: RefCell<Fonts>,
    pub model: RefCell<Model>,
    pub ui: RefCell<Controls>,
    pub closing: Cell<bool>,
    pub modal: Cell<bool>,
    pub temp: String,
    pub theme: Cell<draw::Theme>,
    wheel: Cell<i32>,
}

fn outer(width: i32, height: i32, dpi: u32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: px(width, dpi),
        bottom: px(height, dpi),
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi);
    }
    (r.right - r.left, r.bottom - r.top)
}
pub fn run() -> Result<(), &'static str> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (entry, theme) = Entry::startup(&args).ok_or(
        "可先加 --light 或 --dark，再传本地目录完整路径、--scan、--history 或 --trace 加完整任务编号。",
    )?;
    // SAFETY: main thread before creating any HWND. COM and GDI+ guards
    // remain alive until after the last window and its fonts are gone.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _com = Apartment::enter().ok_or("无法初始化 Windows 目录选择器。")?;
    let _imaging = Imaging::start().ok_or("无法初始化图形界面。")?;
    // SAFETY: class and edit use static class names. HWNDs are accessed
    // exclusively by this message loop. No state is passed through lpParam.
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, std::ptr::with_exposed_provenance(1)),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: w!("TaskFootDesktop"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err("无法注册桌面窗口。");
        }
        let dpi = GetDpiForSystem();
        let mut area = RECT::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) == 0 {
            area.right = GetSystemMetrics(SM_CXSCREEN);
            area.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        let (width, height) = if matches!(entry, Entry::Bill(_)) {
            outer(820, 610, dpi)
        } else {
            outer(936, 704, dpi)
        };
        let width = width.min(area.right - area.left);
        let height = height.min(area.bottom - area.top);
        let left = area.left + (area.right - area.left - width) / 2;
        let top = area.top + (area.bottom - area.top - height) / 2;
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            w!("TaskFoot"),
            STYLE,
            left,
            top,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("无法创建桌面窗口。");
        }
        let dpi = GetDpiForWindow(hwnd);
        let temp = std::env::var("TEMP").unwrap_or_default();
        let initial = match &entry {
            Entry::Inventory(Some(path)) => path,
            _ => &temp,
        };
        let edit = CreateWindowExW(
            0,
            w!("EDIT"),
            wide(initial).as_ptr(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            hwnd,
            null_mut(),
            instance,
            null(),
        );
        if edit.is_null() {
            DestroyWindow(hwnd);
            return Err("无法创建目录输入栏。");
        }
        let state = Box::new(Window {
            hwnd,
            edit,
            dpi: Cell::new(dpi),
            fonts: RefCell::new(Fonts::new(dpi)),
            model: RefCell::new(Model {
                allocated: true,
                ..Default::default()
            }),
            ui: RefCell::new(Controls::default()),
            closing: Cell::new(false),
            modal: Cell::new(false),
            temp,
            theme: Cell::new(theme),
            wheel: Cell::new(0),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*state as *const Window) as isize);
        SendMessageW(
            edit,
            EM_SETCUEBANNER,
            1,
            w!("粘贴本地目录的完整路径").addr() as isize,
        );
        SendMessageW(edit, EM_SETLIMITTEXT, 32767, 0);
        SetWindowSubclass(edit, Some(path_edit), 1, 0);
        theme.caption(hwnd);
        state.font(dpi);
        DragAcceptFiles(hwnd, 1);
        match entry {
            Entry::Inventory(_) => state.changed(),
            Entry::History => state.open_history(None),
            Entry::Bill(id) => state.open_history(Some(id)),
        }
        ShowWindow(hwnd, SW_SHOWDEFAULT);
        UpdateWindow(hwnd);
        let mut msg = MSG::default();
        let ok = loop {
            let result = GetMessageW(&mut msg, null_mut(), 0, 0);
            if result <= 0 {
                break result == 0;
            }
            if msg.hwnd.is_null() && msg.message == FINISHED {
                state.poll();
                continue;
            }
            if msg.message == WM_KEYDOWN
                && (msg.hwnd == hwnd || msg.hwnd == edit)
                && state.key(
                    msg.hwnd == edit,
                    msg.wParam as u16,
                    msg.lParam & (1 << 30) != 0,
                )
            {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        };
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        if !ok {
            return Err("窗口消息处理失败。");
        }
        Ok(())
    }
}

impl Window {
    fn layout(&self) -> Layout {
        let mut a = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut a);
        }
        Layout::new(dip(a.right, self.dpi.get()), dip(a.bottom, self.dpi.get()))
    }
    fn font(&self, dpi: u32) {
        let mut next = Fonts::new(dpi);
        let font = next.get(14, Face::Ui);
        unsafe {
            SendMessageW(self.edit, WM_SETFONT, font as usize, 0);
        }
        self.fonts.replace(next);
    }
    pub fn redraw(&self) {
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    pub fn redraw_progress(&self) {
        if unsafe { IsIconic(self.hwnd) } != 0 {
            return;
        }
        let l = self.layout();
        let center = l.top + (l.bottom - l.top) / 2 - 15;
        let r = draw::r(l.x + l.w / 2 - 210, center - 115, 420, 256).pixels(self.dpi.get());
        unsafe {
            InvalidateRect(self.hwnd, &r, 0);
        }
    }
    fn path_visible(&self) -> bool {
        let m = self.model.borrow();
        m.page == Page::Scan && m.running.is_none() && !m.masked
    }
    fn position(&self) {
        let visible = self.path_visible();
        let area = self.layout().edit().pixels(self.dpi.get());
        unsafe {
            if !visible && GetFocus() == self.edit {
                SetFocus(self.hwnd);
            }
            SetWindowPos(
                self.edit,
                null_mut(),
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | if visible {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            );
        }
    }
    // Only a visible, selected provisional record uses a refresh timer.
    // Completed tasks and minimized windows do no background work.
    pub fn live_timer(&self) {
        unsafe {
            KillTimer(self.hwnd, LIVE);
            if !self.closing.get()
                && IsIconic(self.hwnd) == 0
                && let Ok(m) = self.model.try_borrow()
                && m.live().is_some()
                && m.running.is_none()
            {
                SetTimer(self.hwnd, LIVE, 2000, None);
            }
        }
    }
    pub fn changed(&self) {
        let title = {
            let m = self.model.borrow();
            if let Some(job) = &m.running {
                if self.closing.get() {
                    "正在关闭"
                } else if job.progress.cancelled() {
                    "正在停止"
                } else {
                    job.title
                }
            } else {
                match m.page {
                    Page::Scan if m.snapshot.is_some() => "扫描结果",
                    Page::Scan => "空间盘点",
                    Page::History if m.live().is_some() => "追踪中",
                    Page::History if m.requested.is_some() => "任务账单",
                    Page::History => "任务追踪",
                    Page::Vault => "隔离区",
                    Page::Guide => "使用帮助",
                    Page::Plan => "缓存复核",
                }
            }
        };
        {
            let mut ui = self.ui.borrow_mut();
            ui.down = None;
            ui.hover = None;
            ui.focus = None;
            ui.mouse = None;
            ui.plots.clear();
            ui.hits.clear();
        }
        unsafe {
            SetWindowTextW(self.hwnd, wide(&format!("TaskFoot · {title}")).as_ptr());
        }
        self.position();
        self.live_timer();
        self.redraw();
    }
    pub fn path(&self) -> Option<String> {
        unsafe {
            let len = GetWindowTextLengthW(self.edit);
            if !(1..=32767).contains(&len) {
                return None;
            }
            let mut buf = vec![0; len as usize + 1];
            let n = GetWindowTextW(self.edit, buf.as_mut_ptr(), len + 1);
            (n == len)
                .then(|| String::from_utf16(&buf[..n as usize]).ok())
                .flatten()
        }
    }
    pub fn set_path(&self, value: &str) {
        if value.encode_utf16().count() > 32767 || value.contains('\0') {
            return self.notice("目录路径过长或无效。", true);
        }
        self.model.borrow_mut().snapshot = None;
        self.model.borrow_mut().masked = false;
        unsafe {
            SetWindowTextW(self.edit, wide(value).as_ptr());
        }
        self.changed();
    }
    pub fn focus_edit(&self, all: bool) {
        if self.model.borrow().masked {
            self.model.borrow_mut().masked = false;
            self.changed();
        }
        if !self.path_visible() {
            return;
        }
        self.ui.borrow_mut().focus = None;
        unsafe {
            SetFocus(self.edit);
            if all {
                SendMessageW(self.edit, EM_SETSEL, 0, -1);
            }
        }
        self.redraw();
    }
    fn paint(&self, dc: HDC, dirty: Option<RECT>) {
        let mut a = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut a);
        }
        if a.right == 0 || a.bottom == 0 || dc.is_null() {
            return;
        }
        let layout = self.layout();
        {
            let (Ok(mut m), Ok(mut ui), Ok(mut fonts)) = (
                self.model.try_borrow_mut(),
                self.ui.try_borrow_mut(),
                self.fonts.try_borrow_mut(),
            ) else {
                return;
            };
            let before = ui.visible;
            if let Some((n, _)) = m.cursor() {
                let selected = n.selected;
                if before > 0 {
                    m.select(selected, before);
                }
            }
            Canvas::paint(
                dc,
                dirty.unwrap_or(a),
                &mut fonts,
                self.theme.get(),
                |canvas| {
                    View {
                        canvas,
                        ui: &mut ui,
                        layout,
                    }
                    .render(&m)
                },
            );
            if ui.visible > 0
                && before != ui.visible
                && let Some((n, _)) = m.cursor()
            {
                let first = n.first;
                let selected = n.selected;
                m.select(selected, ui.visible);
                if first != m.cursor().unwrap().0.first {
                    self.redraw();
                }
            }
        }
        if dirty.is_none() && self.path_visible() {
            let region = layout.edit().pixels(self.dpi.get());
            unsafe {
                let saved = SaveDC(dc);
                if saved != 0 {
                    IntersectClipRect(dc, region.left, region.top, region.right, region.bottom);
                    OffsetViewportOrgEx(dc, region.left, region.top, null_mut());
                    SendMessageW(
                        self.edit,
                        WM_PRINTCLIENT,
                        dc as usize,
                        (PRF_CLIENT | PRF_ERASEBKGND) as isize,
                    );
                    RestoreDC(dc, saved);
                }
            }
        }
    }
    fn point(&self, l: LPARAM) -> (i32, i32) {
        let d = self.dpi.get();
        (dip(l as i16 as i32, d), dip((l >> 16) as i16 as i32, d))
    }
    fn hit(&self, l: LPARAM) -> Option<Action> {
        let (x, y) = self.point(l);
        self.ui.borrow().at(x, y)
    }
    fn hover(&self, next: Option<Action>, pos: Option<(i32, i32)>) {
        let mut ui = self.ui.borrow_mut();
        let dpi = self.dpi.get();
        if ui.hover != next {
            for hit in &ui.hits {
                if ui.hover == Some(hit.action) || next == Some(hit.action) {
                    let dirty = hit.area.inset(-3).pixels(dpi);
                    unsafe {
                        InvalidateRect(self.hwnd, &dirty, 0);
                    }
                }
            }
            ui.hover = next;
        }
        let prev = ui.mouse;
        if prev != pos {
            for &plot in &ui.plots {
                let was = prev.is_some_and(|(x, y)| plot.contains(x, y));
                let now = pos.is_some_and(|(x, y)| plot.contains(x, y));
                if was || now {
                    let dirty = plot.inset(-4).pixels(dpi);
                    unsafe {
                        InvalidateRect(self.hwnd, &dirty, 0);
                    }
                }
            }
            ui.mouse = pos;
        }
    }
    fn tab(&self, reverse: bool, editing: bool) {
        let mut order = Vec::new();
        let focus = self.ui.borrow().focus;
        for h in &self.ui.borrow().hits {
            if h.action == Action::MaskPath && self.path_visible() {
                order.push(None);
            }
            if !order.contains(&Some(h.action)) {
                order.push(Some(h.action));
            }
        }
        if order.is_empty() {
            return;
        }
        if reverse {
            order.reverse();
        }
        let index = if editing || focus.is_some() {
            order
                .iter()
                .position(|a| *a == focus)
                .map_or(0, |i| (i + 1) % order.len())
        } else {
            0
        };
        if let Some(key) = order[index] {
            unsafe {
                SetFocus(self.hwnd);
            }
            self.ui.borrow_mut().focus = Some(key);
            self.redraw();
        } else {
            self.focus_edit(true)
        }
    }
    fn key(&self, editing: bool, key: u16, repeated: bool) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
        if self.modal.get() {
            return false;
        }
        if key == VK_TAB {
            self.tab(unsafe { GetKeyState(VK_SHIFT as i32) < 0 }, editing);
            return true;
        }
        let m = self.model.borrow();
        let page = m.page;
        let focus = self.ui.borrow().focus;
        let busy = m.running.is_some();
        drop(m);
        if repeated && (matches!(key, VK_RETURN | VK_F5 | VK_ESCAPE) || key == VK_SPACE && !editing)
        {
            return true;
        }
        if busy {
            if key == VK_ESCAPE || key == VK_RETURN && focus == Some(Action::Stop) {
                self.act(Action::Stop)
            }
            return true;
        }
        let action = match key {
            VK_L if ctrl => {
                if page != Page::Scan {
                    self.act(Action::Page(Page::Scan));
                }
                self.focus_edit(true);
                return true;
            }
            VK_O if ctrl => Action::Pick,
            VK_D if ctrl => {
                if !repeated {
                    self.act(Action::Theme(self.theme.get().other()));
                }
                return true;
            }
            VK_H if ctrl && page == Page::Scan => {
                if !repeated {
                    self.act(Action::MaskPath);
                }
                return true;
            }
            VK_A if ctrl && editing => {
                self.focus_edit(true);
                return true;
            }
            VK_1 if ctrl => Action::Page(Page::History),
            VK_2 if ctrl => Action::Page(Page::Scan),
            VK_3 if ctrl => Action::Page(Page::Vault),
            VK_F1 => Action::Page(Page::Guide),
            VK_F5 => Action::Refresh,
            VK_RETURN if editing => Action::Scan,
            VK_ESCAPE if page == Page::Plan => Action::Back,
            VK_ESCAPE => {
                self.ui.borrow_mut().focus = None;
                unsafe {
                    SetFocus(self.hwnd);
                }
                self.redraw();
                return true;
            }
            _ if editing => return false,
            VK_C if ctrl => Action::Copy,
            VK_SPACE if focus.is_some() => focus.unwrap(),
            VK_SPACE if page == Page::Scan && !repeated => {
                let Some(index) = self
                    .model
                    .borrow()
                    .snapshot
                    .as_ref()
                    .map(|s| s.cursor.selected)
                else {
                    return true;
                };
                Action::Row(index)
            }
            VK_RETURN => focus.unwrap_or(
                if page == Page::Scan && self.model.borrow().snapshot.is_none() {
                    Action::Scan
                } else {
                    Action::Details
                },
            ),
            VK_PRIOR => Action::Up,
            VK_NEXT => Action::Down,
            VK_UP | VK_DOWN | VK_HOME | VK_END => {
                let amount = match key {
                    VK_UP => -1,
                    VK_DOWN => 1,
                    VK_HOME => isize::MIN,
                    _ => isize::MAX,
                };
                self.advance(amount);
                return true;
            }
            _ => return false,
        };
        self.act(action);
        true
    }
    pub fn advance(&self, delta: isize) {
        let mut m = self.model.borrow_mut();
        let visible = self.ui.borrow().visible.max(1);
        if let Some((n, _)) = m.cursor() {
            let next = n.selected.saturating_add_signed(delta);
            m.select(next, visible);
            if m.page == Page::Scan
                && let Some(s) = &mut m.snapshot
            {
                s.expanded = true;
            }
            self.ui.borrow_mut().focus = None;
            if m.page == Page::History {
                drop(m);
                self.selection_changed();
            } else {
                self.redraw()
            }
        }
    }
}

/// The native edit retains the exact input for accessibility and copying.
/// Only its unfocused paint uses a compact path, never the scan request.
unsafe extern "system" fn path_edit(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(path_edit), id);
            }
            WM_SETFOCUS | WM_KILLFOCUS | WM_SETTEXT => {
                let result = DefSubclassProc(hwnd, msg, w, l);
                InvalidateRect(hwnd, null(), 0);
                return result;
            }
            WM_PAINT | WM_PRINTCLIENT if GetFocus() != hwnd => {
                let len = GetWindowTextLengthW(hwnd);
                if (1..=32767).contains(&len) {
                    let mut text = vec![0; len as usize + 1];
                    if GetWindowTextW(hwnd, text.as_mut_ptr(), len + 1) == len {
                        let mut p = PAINTSTRUCT::default();
                        let dc = if msg == WM_PAINT {
                            BeginPaint(hwnd, &mut p)
                        } else {
                            w as HDC
                        };
                        let mut area = RECT::default();
                        GetClientRect(hwnd, &mut area);
                        let saved = SaveDC(dc);
                        if saved != 0 {
                            SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
                            let brush = SendMessageW(
                                GetParent(hwnd),
                                WM_CTLCOLOREDIT,
                                dc as WPARAM,
                                hwnd as LPARAM,
                            );
                            FillRect(dc, &area, brush as HBRUSH);
                            SetBkMode(dc, TRANSPARENT as i32);
                            DrawTextW(
                                dc,
                                text.as_ptr(),
                                len,
                                &mut area,
                                DT_SINGLELINE
                                    | DT_VCENTER
                                    | DT_NOPREFIX
                                    | DT_PATH_ELLIPSIS
                                    | DT_END_ELLIPSIS,
                            );
                            RestoreDC(dc, saved);
                        }
                        if msg == WM_PAINT {
                            EndPaint(hwnd, &p);
                        }
                        return 0;
                    }
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

// SAFETY: only registered on the class above. All messages during construction
// or after WM_NCDESTROY are delegated. The main loop holds the Box alive even
// if a callback synchronously destroys the window.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window;
        let Some(s) = ptr.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_GETMINMAXINFO => {
                let (x, y) = outer(MIN_W, MIN_H, s.dpi.get());
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x, y };
            }
            WM_DPICHANGED => {
                let dpi = w as u16 as u32;
                s.dpi.set(dpi);
                s.font(dpi);
                let a = *(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    a.left,
                    a.top,
                    a.right - a.left,
                    a.bottom - a.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                s.position();
                s.redraw();
            }
            WM_SIZE if w == SIZE_MINIMIZED as usize => {
                KillTimer(hwnd, LIVE);
            }
            WM_SIZE => {
                s.position();
                s.live_timer();
                s.redraw();
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut p);
                s.paint(dc, Some(p.rcPaint));
                EndPaint(hwnd, &p);
            }
            WM_PRINT if l as i32 & PRF_CLIENT != 0 && l as i32 & PRF_NONCLIENT == 0 => {
                s.paint(w as HDC, None)
            }
            WM_PRINTCLIENT => s.paint(w as HDC, None),
            WM_CTLCOLOREDIT if l as HWND == s.edit => {
                return draw::control_colors(w as HDC, s.theme.get(), draw::PAPER, draw::TEXT)
                    as isize;
            }
            WM_COMMAND if l as HWND == s.edit => match (w >> 16) as u32 {
                EN_CHANGE => {
                    let was = s.model.borrow_mut().snapshot.take().is_some();
                    if was {
                        s.changed();
                    }
                }
                EN_SETFOCUS | EN_KILLFOCUS => {
                    let mut ui = s.ui.borrow_mut();
                    ui.editing = (w >> 16) as u32 == EN_SETFOCUS;
                    if ui.editing {
                        ui.focus = None;
                    }
                    s.redraw();
                }
                _ => {}
            },
            WM_DROPFILES => {
                let path = shell::dropped(w as HDROP);
                if s.model.borrow().running.is_none() && !s.modal.get() {
                    if let Some(path) = path {
                        s.act(Action::Page(Page::Scan));
                        s.set_path(&path);
                    } else {
                        s.notice("请一次拖入一个本地目录。", true)
                    }
                }
            }
            WM_SETCURSOR if (l as u32 & 0xffff) == HTCLIENT => {
                let hand = s.ui.borrow().hover.is_some();
                SetCursor(LoadCursorW(
                    null_mut(),
                    if hand { IDC_HAND } else { IDC_ARROW },
                ));
                return 1;
            }
            WM_MOUSEMOVE => {
                let pos = s.point(l);
                let next = s.ui.borrow().at(pos.0, pos.1);
                s.hover(next, Some(pos));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
            }
            WM_MOUSELEAVE => s.hover(None, None),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let action = s.hit(l);
                if s.modal.get() {
                    return 0;
                }
                SetFocus(hwnd);
                s.ui.borrow_mut().focus = None;
                if let Some(action) = action {
                    SetCapture(hwnd);
                    s.ui.borrow_mut().down = Some(action);
                }
                s.redraw();
            }
            WM_LBUTTONUP => {
                let action = s.ui.borrow_mut().down.take();
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                s.redraw();
                if let Some(a) = action
                    && s.hit(l) == Some(a)
                {
                    s.act(a);
                }
            }
            WM_CAPTURECHANGED => {
                s.ui.borrow_mut().down = None;
                s.redraw();
            }
            WM_MOUSEWHEEL => {
                if s.model.borrow().running.is_none() {
                    let sum = s.wheel.get() + (w >> 16) as i16 as i32;
                    s.wheel.set(sum % 120);
                    if sum.abs() >= 120 {
                        s.advance(-(sum / 120) as isize);
                    }
                }
            }
            WM_TIMER if w == JOB => s.poll(),
            WM_TIMER if w == LIVE => {
                if IsIconic(hwnd) == 0 && IsWindowVisible(hwnd) != 0 {
                    s.live_tick()
                } else {
                    KillTimer(hwnd, LIVE);
                }
            }
            WM_SHOWWINDOW => {
                if w == 0 {
                    KillTimer(hwnd, LIVE);
                } else {
                    s.live_timer();
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_TIMER if w == NOTICE => {
                KillTimer(hwnd, NOTICE);
                s.model.borrow_mut().notice = None;
                s.redraw();
            }
            WM_CLOSE => {
                if !s.modal.get() {
                    let busy = s.model.borrow().running.is_some();
                    if busy {
                        s.closing.set(true);
                        s.act(Action::Stop);
                        s.changed();
                    } else {
                        DestroyWindow(hwnd);
                    }
                }
            }
            WM_DESTROY => {
                PostQuitMessage(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, msg, w, l);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        0
    }
}
