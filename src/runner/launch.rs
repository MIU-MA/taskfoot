use crate::contracts::RunSpec;
use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        },
        Threading::{
            CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
        },
    },
};

const QUOTE: u16 = b'"' as u16;
const SLASH: u16 = b'\\' as u16;

fn command_line(spec: &RunSpec) -> io::Result<Vec<u16>> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let exe = &spec.exe;
    // CreateProcess can route batch files through cmd. Only accept direct
    // programs and require an explicit interpreter for scripts.
    let name = Path::new(exe)
        .file_name()
        .ok_or_else(invalid)?
        .to_string_lossy();
    let lower = name.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    if lower.is_empty()
        || lower.ends_with(".bat")
        || lower.ends_with(".cmd")
        || exe.encode_wide().any(|c| c == QUOTE)
    {
        return Err(invalid());
    }
    let mut line = vec![QUOTE];
    line.extend(exe.encode_wide());
    line.push(QUOTE);
    for arg in &spec.args {
        line.push(b' ' as u16);
        append_argument(&mut line, arg);
    }
    if line.contains(&0) || line.len() >= 32_767 {
        return Err(invalid());
    }
    line.push(0);
    Ok(line)
}

// Windows CRT argv rules. Backslashes are literal except before a quote,
// including the closing quote that delimits an argument with whitespace.
fn append_argument(line: &mut Vec<u16>, arg: &OsStr) {
    let quote = arg.is_empty() || arg.encode_wide().any(|c| c == 32 || c == 9);
    if quote {
        line.push(QUOTE);
    }
    let mut slashes = 0;
    for ch in arg.encode_wide() {
        if ch == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes + 1));
        }
        line.push(ch);
        slashes = if ch == SLASH { slashes + 1 } else { 0 };
    }
    if quote {
        line.extend(std::iter::repeat_n(SLASH, slashes));
        line.push(QUOTE);
    }
}

fn environment(spec: &RunSpec, temp: &Path, cargo_target: super::Target<'_>) -> Vec<u16> {
    let mut updates: Vec<(&str, OsString)> = vec![
        ("TEMP", temp.into()),
        ("TMP", temp.into()),
        ("TASKFOOT_RUN_ID", spec.run_id.to_string().into()),
        ("TASKFOOT_WORK_DIR", temp.with_file_name("work").into()),
    ];
    if let super::Target::Reuse(path, _) = cargo_target {
        updates.push(("CARGO_TARGET_DIR", path.into()));
    } else if matches!(cargo_target, super::Target::Isolated) {
        updates.push((
            "CARGO_TARGET_DIR",
            temp.with_file_name("work").join("cargo-target").into(),
        ));
    }
    let mut vars: Vec<_> = env::vars_os()
        .filter(|(key, _)| !updates.iter().any(|(k, _)| key.eq_ignore_ascii_case(k)))
        .collect();
    vars.extend(
        updates
            .into_iter()
            .map(|(k, value)| (OsString::from(k), value)),
    );
    vars.sort_by_cached_key(|(key, _)| {
        key.to_string_lossy()
            .to_uppercase()
            .encode_utf16()
            .collect::<Vec<_>>()
    });
    let mut block = Vec::new();
    for (key, value) in vars {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

// Only the duplicated standard handles may cross the process boundary.
// Never toggle inheritance flags on the parent's own handles.
fn duplicate_std(id: STD_HANDLE, owned: &mut Vec<OwnedHandle>) -> io::Result<HANDLE> {
    let source = unsafe { GetStdHandle(id) };
    if source.is_null() || source == INVALID_HANDLE_VALUE {
        return Ok(null_mut());
    }
    let this = unsafe { GetCurrentProcess() };
    let mut copy = null_mut();
    if unsafe { DuplicateHandle(this, source, this, &mut copy, 0, 1, DUPLICATE_SAME_ACCESS) } == 0 {
        return Err(io::Error::last_os_error());
    }
    owned.push(unsafe { OwnedHandle::from_raw_handle(copy) });
    Ok(copy)
}

struct Attributes(Vec<usize>);

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful initialization.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

pub(super) fn suspended(
    spec: &RunSpec,
    temp: &Path,
    cargo_target: super::Target<'_>,
) -> io::Result<(OwnedHandle, OwnedHandle, Instant)> {
    let mut line = command_line(spec)?;
    let _guard =
        crate::disk::prepare_launch(temp, matches!(cargo_target, super::Target::Isolated))?;
    let _cache = if let super::Target::Reuse(path, id) = cargo_target {
        Some(crate::disk::selection::directory(path, id).map_err(|_| io::ErrorKind::InvalidInput)?)
    } else {
        None
    };
    let block = environment(spec, temp, cargo_target);
    let mut stdio = Vec::with_capacity(3);
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = duplicate_std(STD_INPUT_HANDLE, &mut stdio)?;
    startup.StartupInfo.hStdOutput = duplicate_std(STD_OUTPUT_HANDLE, &mut stdio)?;
    startup.StartupInfo.hStdError = duplicate_std(STD_ERROR_HANDLE, &mut stdio)?;
    let handles: Vec<_> = stdio.iter().map(AsRawHandle::as_raw_handle).collect();
    let _attributes;
    if !handles.is_empty() {
        // SAFETY: size query first, then a pointer-aligned backing allocation.
        // Both it and the handle array outlive CreateProcess and list deletion.
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut bytes) } == 0 {
            return Err(io::Error::last_os_error());
        }
        _attributes = Attributes(storage);
        startup.lpAttributeList = list;
        if unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles.as_slice()),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }

    let mut info = PROCESS_INFORMATION::default();
    let started = Instant::now();
    // SAFETY: writable NUL-terminated command line, double-NUL environment,
    // valid STARTUPINFOEXW and inherited working directory. The quoted first
    // token selects the program using Windows executable search rules.
    if unsafe {
        CreateProcessW(
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            (!handles.is_empty()).into(),
            CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
            block.as_ptr().cast(),
            null(),
            (&raw const startup).cast(),
            &mut info,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful creation transfers ownership of both handles.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
            started,
        )
    })
}
