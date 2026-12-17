//! Native scrollable, selectable text for long paths and evidence. A modal
//! dialog gives Escape/Tab behaviour and keeps the initiating page stable.
use super::{
    draw::{self, Face, Fonts, px, wide},
    shell,
};
use std::ptr::null;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, EM_SETMARGINS, EM_SETSEL, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const TEXT_ID: i32 = 101;
const TIP_ID: i32 = 102;
const COPY_ID: i32 = 103;
struct Init<'a> {
    owner: HWND,
    title: &'a str,
    lines: &'a str,
    font: HFONT,
    theme: draw::Theme,
}
#[repr(C, align(4))]
struct Template {
    header: DLGTEMPLATE,
    empty_menu_class_title: [u16; 3],
}

pub fn show(owner: HWND, title: &str, text: &str, theme: draw::Theme) {
    let mut fonts = Fonts::new(unsafe { GetDpiForWindow(owner) });
    let init = Init {
        owner,
        title,
        lines: text,
        font: fonts.get(14, Face::Ui),
        theme,
    };
    let template = Template {
        header: DLGTEMPLATE {
            style: WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | DS_MODALFRAME as u32,
            cx: 270,
            cy: 220,
            ..Default::default()
        },
        empty_menu_class_title: [0; 3],
    };
    // SAFETY: the DWORD-aligned in-memory template contains no variable
    // controls or font block. init and its font outlive this synchronous call.
    unsafe {
        let status = DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            &template.header,
            owner,
            Some(dialog),
            &init as *const _ as isize,
        );
        if status <= 0 {
            MessageBoxW(
                owner,
                w!("详情窗口无法打开，请重试。"),
                w!("TaskFoot"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}
fn place(hwnd: HWND) {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let mut area = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut area);
    }
    let p = |n| px(n, dpi);
    let pad = p(18);
    let w = area.right;
    let h = area.bottom;
    for (id, x, y, width, height) in [
        (TEXT_ID, pad, pad, w - 2 * pad, h - pad - p(66)),
        (TIP_ID, pad, h - p(52), w - 2 * pad - p(222), p(34)),
        (COPY_ID, w - pad - p(206), h - p(52), p(98), p(34)),
        (IDOK, w - pad - p(100), h - p(52), p(100), p(34)),
    ] {
        unsafe {
            let child = GetDlgItem(hwnd, id);
            if !child.is_null() {
                MoveWindow(child, x, y, width.max(0), height.max(0), 1);
            }
        }
    }
}
unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    // SAFETY: WM_INITDIALOG receives our stack-borrowed Init only while
    // DialogBoxIndirectParamW is executing. Each child is owned by the dialog.
    unsafe {
        match msg {
            WM_INITDIALOG => {
                let init = &*(l as *const Init<'_>);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
                init.theme.caption(hwnd);
                SetWindowTextW(hwnd, wide(&format!("TaskFoot · {}", init.title)).as_ptr());
                let dpi = GetDpiForWindow(init.owner);
                let mut a = RECT::default();
                GetWindowRect(init.owner, &mut a);
                let width = px(680, dpi).min(a.right - a.left - px(26, dpi));
                let height = px(610, dpi).min(a.bottom - a.top - px(26, dpi));
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    a.left + (a.right - a.left - width) / 2,
                    a.top + (a.bottom - a.top - height) / 2,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let content = wide(&init.lines.replace("\r\n", "\n").replace('\n', "\r\n"));
                for (id, class, text, style) in [
                    (
                        TEXT_ID,
                        w!("EDIT"),
                        content.as_ptr(),
                        WS_TABSTOP
                            | WS_VSCROLL
                            | WS_BORDER
                            | (ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32,
                    ),
                    (
                        TIP_ID,
                        w!("STATIC"),
                        w!("只读  ·  支持选中复制或点击右侧一键复制"),
                        0x00000200,
                    ),
                    (
                        COPY_ID,
                        w!("BUTTON"),
                        w!("复制全部"),
                        WS_TABSTOP | BS_OWNERDRAW as u32,
                    ),
                    (
                        IDOK,
                        w!("BUTTON"),
                        w!("关闭"),
                        WS_TABSTOP | BS_OWNERDRAW as u32,
                    ),
                ] {
                    let child = CreateWindowExW(
                        0,
                        class,
                        text,
                        WS_CHILD | WS_VISIBLE | style,
                        0,
                        0,
                        0,
                        0,
                        hwnd,
                        id as HMENU,
                        GetModuleHandleW(null()),
                        null(),
                    );
                    if child.is_null() {
                        EndDialog(hwnd, 0);
                        return 1;
                    }
                    SendMessageW(child, WM_SETFONT, init.font as usize, 0);
                }
                place(hwnd);
                let text = GetDlgItem(hwnd, TEXT_ID);
                let margin = px(14, dpi) as isize;
                SendMessageW(
                    text,
                    EM_SETMARGINS,
                    (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                    margin | (margin << 16),
                );
                SetFocus(text);
                SendMessageW(text, EM_SETSEL, 0, 0);
                0
            }
            WM_SIZE => {
                place(hwnd);
                1
            }
            WM_DRAWITEM => {
                let Some(init) =
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Init<'_>).as_ref()
                else {
                    return 0;
                };
                let dis = &*(l as *const DRAWITEMSTRUCT);
                let theme = init.theme;
                let primary = dis.CtlID as i32 == IDOK;
                let pressed = dis.itemState & ODS_SELECTED != 0;
                let focused = dis.itemState & ODS_FOCUS != 0;
                let bg = if primary {
                    if pressed { draw::SEA } else { draw::TEAL }
                } else if pressed {
                    draw::TINT
                } else {
                    draw::WELL
                };
                let fg = if primary { draw::ON_TEAL } else { draw::TEXT };
                let border = if primary || focused {
                    draw::TEAL
                } else {
                    draw::EDGE
                };
                let saved = SaveDC(dis.hDC);
                let dpi = GetDpiForWindow(hwnd);
                let radius = px(7, dpi);
                let brush = CreateSolidBrush(bg.bgr(theme));
                let pen = CreatePen(PS_SOLID, 1, border.bgr(theme));
                let back = CreateSolidBrush(draw::BACK.bgr(theme));
                FillRect(dis.hDC, &dis.rcItem, back);
                SelectObject(dis.hDC, brush);
                SelectObject(dis.hDC, pen);
                RoundRect(
                    dis.hDC,
                    dis.rcItem.left,
                    dis.rcItem.top,
                    dis.rcItem.right,
                    dis.rcItem.bottom,
                    radius,
                    radius,
                );
                let label = if primary {
                    w!("关闭")
                } else {
                    w!("复制全部")
                };
                SetBkMode(dis.hDC, TRANSPARENT as i32);
                SetTextColor(dis.hDC, fg.bgr(theme));
                SelectObject(dis.hDC, init.font);
                let mut rc = dis.rcItem;
                DrawTextW(
                    dis.hDC,
                    label,
                    -1,
                    &mut rc,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                RestoreDC(dis.hDC, saved);
                DeleteObject(brush);
                DeleteObject(pen);
                DeleteObject(back);
                1
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORDLG => {
                let theme = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Init<'_>)
                    .as_ref()
                    .map_or(draw::Theme::Dark, |i| i.theme);
                let body = msg == WM_CTLCOLORSTATIC && l as HWND == GetDlgItem(hwnd, TEXT_ID);
                draw::control_colors(
                    w as HDC,
                    theme,
                    if body { draw::PAPER } else { draw::BACK },
                    if body { draw::TEXT } else { draw::DIM },
                ) as isize
            }
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd);
                (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                    x: px(420, dpi),
                    y: px(255, dpi),
                };
                1
            }
            WM_COMMAND if w as u16 as i32 == COPY_ID => {
                if let Some(init) =
                    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Init<'_>).as_ref()
                {
                    let tip = GetDlgItem(hwnd, TIP_ID);
                    if shell::clipboard(hwnd, init.lines) {
                        SetWindowTextW(tip, w!("已复制全部内容到剪贴板"));
                    } else {
                        SetWindowTextW(tip, w!("剪贴板暂时不可用，请选中后按 Ctrl + C"));
                    }
                }
                1
            }
            WM_COMMAND if matches!(w as u16 as i32, IDOK | IDCANCEL) => {
                EndDialog(hwnd, 1);
                1
            }
            WM_CLOSE => {
                EndDialog(hwnd, 1);
                1
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                0
            }
            _ => 0,
        }
    }
}
