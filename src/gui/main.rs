#![windows_subsystem = "windows"]

mod actions;
mod advice;
mod art;
mod details;
mod dialog;
mod draw;
mod model;
mod ranking;
mod records;
mod resources;
mod shell;
#[cfg(test)]
mod tests;
mod view;
mod window;

fn main() -> std::process::ExitCode {
    if let Err(message) = window::run() {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                draw::wide(message).as_ptr(),
                windows_sys::core::w!("TaskFoot"),
                16,
            );
        }
        std::process::ExitCode::from(2)
    } else {
        std::process::ExitCode::SUCCESS
    }
}
