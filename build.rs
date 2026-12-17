//! Desktop-only resources in the MSVC .res format. No build dependencies,
//! external resource tools, network, icon files or runtime theme installers.
use std::{env, fs, path::PathBuf};

fn word(b: &mut Vec<u8>, v: u16) {
    b.extend(v.to_le_bytes());
}
fn dword(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_le_bytes());
}
fn align(b: &mut Vec<u8>) {
    b.resize(b.len().next_multiple_of(4), 0);
}
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    dword(out, data.len() as u32);
    dword(out, 32);
    for n in [0xffff, kind, 0xffff, id] {
        word(out, n);
    }
    dword(out, 0);
    word(out, if kind == 0 { 0 } else { 0x30 }); // moveable, pure
    word(out, 0);
    dword(out, 0);
    dword(out, 0);
    out.extend(data);
    align(out);
}

fn mark(x: f64, y: f64) -> Option<[u32; 3]> {
    let dx = (x - 17.).abs();
    let dy = (y - 17.).abs();
    let r = (dx - 7.).max(0.).powi(2) + (dy - 7.).max(0.).powi(2);
    if r > 100. {
        return None;
    }
    if dx * 6. / 11. + (y - 13.).abs() <= 6. {
        return Some([132, 234, 207]);
    }
    if dx <= 11. {
        let line = y + dx * 0.5;
        if (21.9..24.2).contains(&line) {
            return Some([106, 218, 191]);
        }
        if (26.9..29.2).contains(&line) {
            return Some([73, 189, 165]);
        }
    }
    Some([24, 36, 43])
}
fn icon(side: usize) -> Vec<u8> {
    // Bottom-up, straight-alpha BGRA pixels followed by a 1-bit AND mask.
    let mut bmp = vec![];
    let stride = side.div_ceil(32) * 4;
    let mut mask = vec![0u8; stride * side];
    for v in [
        40,
        side as u32,
        (side * 2) as u32,
        0x0020_0001,
        0,
        (side * side * 4) as u32,
        0,
        0,
        0,
        0,
    ] {
        dword(&mut bmp, v);
    }
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0u32; 3];
            let mut n = 0;
            for j in 0..4 {
                for i in 0..4 {
                    let s = 34. / (4 * side) as f64;
                    if let Some(c) = mark(
                        ((x * 4 + i) as f64 + 0.5) * s,
                        34. - ((y * 4 + j) as f64 + 0.5) * s,
                    ) {
                        for k in 0..3 {
                            sum[k] += c[k];
                        }
                        n += 1;
                    }
                }
            }
            if n == 0 {
                mask[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
            for channel in sum.into_iter().rev() {
                bmp.push((channel / n.max(1)) as u8);
            }
            bmp.push(((n * 255 + 8) / 16) as u8);
        }
    }
    bmp.extend(mask);
    bmp
}

fn unicode(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
// Each resource node records its byte size, value length and type. Text
// lengths are UTF-16 code units including the final NUL.
fn node(name: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    word(&mut b, (value.len() / if text { 2 } else { 1 }) as u16);
    word(&mut b, u16::from(text));
    b.extend(unicode(name));
    align(&mut b);
    b.extend(value);
    for child in children {
        align(&mut b);
        b.extend(child);
    }
    let size = u16::try_from(b.len()).expect("bounded VERSIONINFO");
    b[..2].copy_from_slice(&size.to_le_bytes());
    b
}
fn version() -> Vec<u8> {
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u32>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u32>().unwrap();
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u32>().unwrap();
    let (hi, lo) = ((major << 16) | minor, patch << 16);
    let mut fixed = Vec::new();
    for n in [
        0xfeef04bd, 0x10000, hi, lo, hi, lo, 0x3f, 0, 0x40004, 1, 0, 0, 0,
    ] {
        dword(&mut fixed, n);
    }
    let short = format!("{major}.{minor}{patch}");
    let fields = [
        ("FileDescription", "TaskFoot · 开发资源盘点"),
        ("FileVersion", env!("CARGO_PKG_VERSION")),
        ("InternalName", "taskfoot-gui"),
        ("OriginalFilename", "taskfoot-gui.exe"),
        ("ProductName", "TaskFoot"),
        ("ProductVersion", &short),
    ]
    .map(|(k, v)| node(k, true, &unicode(v), &[]));
    let names = node(
        "StringFileInfo",
        true,
        &[],
        &[node("080404B0", true, &[], &fields)],
    );
    let language = node(
        "VarFileInfo",
        true,
        &[],
        &[node("Translation", false, &[4, 8, 0xb0, 4], &[])],
    );
    node("VS_VERSION_INFO", false, &fixed, &[names, language])
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/gui/app.manifest");
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }
    let dst = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("taskfoot-gui.res");
    let mut out = vec![];
    resource(&mut out, 0, 0, &[]);
    let sizes = [16, 20, 24, 32, 40, 48, 64, 96];
    let mut group = vec![];
    for n in [0, 1, sizes.len() as u16] {
        word(&mut group, n);
    }
    for (i, size) in sizes.into_iter().enumerate() {
        let id = (i + 1) as u16;
        let data = icon(size);
        resource(&mut out, 3, id, &data);
        group.extend([size as u8, size as u8, 0, 0]);
        word(&mut group, 1);
        word(&mut group, 32);
        dword(&mut group, data.len() as u32);
        word(&mut group, id);
    }
    resource(&mut out, 14, 1, &group);
    resource(&mut out, 16, 1, &version());
    resource(&mut out, 24, 1, include_bytes!("src/gui/app.manifest"));
    fs::write(&dst, out).expect("write .res in Cargo build output");
    println!("cargo:rustc-link-arg-bin=taskfoot-gui={}", dst.display());
}
