//! Native picker, Unicode clipboard and directory drop. Only called on the
//! UI thread. The application never tells the shell to open a scanned item.
use super::draw::wide;
use std::{
    ffi::c_void,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HWND},
        System::{Com::*, DataExchange::*, Memory::*},
        UI::Shell::*,
    },
    core::GUID,
};

pub struct Apartment;
impl Apartment {
    pub fn enter() -> Option<Self> {
        (unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        } >= 0)
            .then_some(())
            .map(|_| Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

// windows-sys exposes the shell GUIDs but not COM interface methods. Keep
// the IFileOpenDialog and IShellItem prefixes in SDK ShObjIdl_core.h order.
type Object = *mut c_void;
#[repr(C)]
struct Unknown {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(Object) -> u32,
}
#[repr(C)]
struct DialogVt {
    unknown: Unknown,
    show: unsafe extern "system" fn(Object, HWND) -> i32,
    types_and_advice: [usize; 5],
    set_options: unsafe extern "system" fn(Object, u32) -> i32,
    get_options: unsafe extern "system" fn(Object, *mut u32) -> i32,
    folder_and_name: [usize; 6],
    set_title: unsafe extern "system" fn(Object, *const u16) -> i32,
    labels: [usize; 2],
    get_result: unsafe extern "system" fn(Object, *mut Object) -> i32,
}
#[repr(C)]
struct ItemVt {
    unknown: Unknown,
    binding_and_parent: [usize; 2],
    display_name: unsafe extern "system" fn(Object, SIGDN, *mut *mut u16) -> i32,
}
struct ComPtr(Object);
impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: constructed only from a successful COM call with one owned reference.
        unsafe {
            let v = *self.0.cast::<*const Unknown>();
            ((*v).release)(self.0);
        }
    }
}

pub fn folder(owner: HWND, title: &str) -> Result<Option<PathBuf>, String> {
    const OPEN: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);
    let unavailable = "系统目录选择器不可用，请在路径栏粘贴本地目录。";
    // SAFETY: caller initialized an STA. Both interface pointers and the
    // task-allocated name are released on all successful acquisition paths.
    unsafe {
        let mut ptr = null_mut();
        if CoCreateInstance(
            &FileOpenDialog,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &OPEN,
            &mut ptr,
        ) < 0
            || ptr.is_null()
        {
            return Err(unavailable.into());
        }
        let dialog = ComPtr(ptr);
        let v = &**dialog.0.cast::<*const DialogVt>();
        let mut options = 0;
        if (v.get_options)(ptr, &mut options) < 0
            || (v.set_options)(
                ptr,
                options
                    | FOS_PICKFOLDERS
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT
                    | FOS_NODEREFERENCELINKS,
            ) < 0
            || (v.set_title)(ptr, wide(title).as_ptr()) < 0
        {
            return Err(unavailable.into());
        }
        let result = (v.show)(ptr, owner);
        if result as u32 == 0x800704c7 {
            return Ok(None);
        }
        let mut selection = null_mut();
        if result < 0 || (v.get_result)(ptr, &mut selection) < 0 || selection.is_null() {
            return Err(unavailable.into());
        }
        let item = ComPtr(selection);
        let shell = &**item.0.cast::<*const ItemVt>();
        let mut text = null_mut();
        if (shell.display_name)(item.0, SIGDN_FILESYSPATH, &mut text) < 0 || text.is_null() {
            return Err(unavailable.into());
        }
        let mut len = 0;
        while len < 32768 && *text.add(len) != 0 {
            len += 1;
        }
        let value = String::from_utf16(std::slice::from_raw_parts(text, len));
        CoTaskMemFree(text.cast());
        if len == 32768 {
            return Err("路径过长，请选择其他目录。".into());
        }
        Ok(Some(value.map_err(|_| "路径无法安全显示。")?.into()))
    }
}

pub fn clipboard(hwnd: HWND, text: &str) -> bool {
    let data = wide(text);
    // SAFETY: the buffer stays valid until unlocked and ownership transfers
    // only after SetClipboardData succeeds. Never overwrite it on a busy clipboard.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if mem.is_null() {
            return false;
        }
        let dest = GlobalLock(mem).cast::<u16>();
        if dest.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest, data.len());
        GlobalUnlock(mem);
        let mut sent = false;
        if OpenClipboard(hwnd) != 0 {
            const UNICODE: u32 = 13;
            sent = EmptyClipboard() != 0 && !SetClipboardData(UNICODE, mem).is_null();
            CloseClipboard();
        }
        if !sent {
            GlobalFree(mem);
        }
        sent
    }
}
pub fn dropped(drop: HDROP) -> Option<String> {
    // SAFETY: this is the HDROP handed to the receiver of WM_DROPFILES.
    unsafe {
        let mut value = None;
        if DragQueryFileW(drop, u32::MAX, null_mut(), 0) == 1 {
            let len = DragQueryFileW(drop, 0, null_mut(), 0);
            if (1..32768).contains(&len) {
                let mut buf = vec![0; len as usize + 1];
                if DragQueryFileW(drop, 0, buf.as_mut_ptr(), len + 1) == len {
                    value = String::from_utf16(&buf[..len as usize]).ok()
                }
            }
        }
        DragFinish(drop);
        value
    }
}
