//! Descriptions for files outside the protected and review groups. These
//! hints never grant a receipt, change a byte total or require a data read.
use super::{File, Group, Index, rules};
use serde::Serialize;
use std::{cmp::Reverse, collections::BinaryHeap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    ExtensionPackage,
    SetupProgram,
    Program,
    Library,
    Installer,
    Symbols,
    BuildObject,
    RustIncremental,
    Archive,
    Log,
    Dump,
    Media,
    Document,
    Font,
    Web,
    Map,
    Structured,
    Download,
    TempSuffix,
    GenericData,
    Extensionless,
    Unknown,
}

// A generic *.bin or *.o is insufficient evidence. Restrict this hint to
// observed rustc session layouts, even when the selected root is incremental/.
fn incremental_layout(parent: &str, name: &str) -> bool {
    if !matches!(
        name,
        "dep-graph.bin" | "query-cache.bin" | "work-products.bin"
    ) && !name.ends_with(".o")
        && !name.ends_with(".pre-lto.bc")
    {
        return false;
    }
    let mut path = parent.rsplit('/');
    let Some(session) = path.next().and_then(|s| s.strip_prefix("s-")) else {
        return false;
    };
    let valid = |s: &str, n: usize| {
        s.len() == n
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    };
    let mut fields = session.split('-');
    for n in [10, 7, 25] {
        if !fields.next().is_some_and(|s| valid(s, n)) {
            return false;
        }
    }
    fields.next().is_none()
        && path
            .next()
            .and_then(|p| p.rsplit_once('-'))
            .is_some_and(|(name, id)| !name.is_empty() && valid(id, 13))
}

impl Hint {
    pub(super) fn infer(parent: &str, name: &str) -> Self {
        use Hint::*;
        if incremental_layout(parent, name) {
            return RustIncremental;
        }
        let Some((_, ext)) = name.rsplit_once('.') else {
            return Extensionless;
        };
        match ext {
            "vsix" => ExtensionPackage,
            "exe"
                if ["setup", "installer", "update"]
                    .iter()
                    .any(|word| name.contains(word)) =>
            {
                SetupProgram
            }
            "exe" | "com" | "scr" => Program,
            "dll" | "node" | "ocx" | "so" | "dylib" | "sys" | "pyd" => Library,
            "msi" | "msp" | "msix" | "msixbundle" | "appx" | "appxbundle" | "cab" => Installer,
            "pdb" | "ipdb" | "dwo" | "dbg" | "sym" => Symbols,
            "obj" | "o" | "rlib" | "rmeta" | "lib" | "a" | "ilk" | "exp" | "pch" | "iobj"
            | "bc" | "res" | "class" => BuildObject,
            "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" | "xz" | "bz2" | "zst" | "jar"
            | "nupkg" | "whl" | "asar" | "pack" => Archive,
            "log" | "etl" | "trace" | "blg" | "evtx" => Log,
            "dmp" | "mdmp" | "hdmp" | "dump" | "heapsnapshot" | "hprof" => Dump,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "svg"
            | "avif" | "heic" | "wav" | "flac" | "mp3" | "m4a" | "mp4" | "mov" | "webm" | "mkv"
            | "avi" => Media,
            "doc" | "docx" | "ppt" | "pptx" | "xls" | "xlsx" | "pdf" | "odt" | "txt" | "md"
            | "rtf" | "csv" => Document,
            "ttf" | "otf" | "woff" | "woff2" => Font,
            "html" | "htm" | "css" | "wasm" | "pak" => Web,
            "map" => Map,
            "json" | "xml" | "toml" | "yaml" | "yml" | "ini" | "config" | "jsonl" => Structured,
            "part" | "partial" | "crdownload" | "download" => Download,
            "tmp" | "temp" | "cache" => TempSuffix,
            "bin" | "dat" | "data" | "blob" => GenericData,
            _ => Unknown,
        }
    }
    pub fn label(self) -> &'static str {
        use Hint::*;
        match self {
            ExtensionPackage => "VSIX 扩展包",
            SetupProgram => "疑似安装或更新程序",
            Program => "可执行文件",
            Library => "库或驱动模块",
            Installer => "安装包或组件包",
            Symbols => "调试符号",
            BuildObject => "编译中间文件或库",
            RustIncremental => "疑似 Rust 增量编译文件",
            Archive => "压缩包或封装文件",
            Log => "日志或跟踪记录",
            Dump => "转储或内存快照",
            Media => "图片或音视频",
            Document => "文档或文本",
            Font => "字体",
            Web => "网页或资源包",
            Map => "映射文件",
            Structured => "结构化数据或配置",
            Download => "下载中间文件后缀",
            TempSuffix => "临时或缓存后缀",
            GenericData => "通用数据后缀",
            Extensionless => "无扩展名",
            Unknown => "未识别后缀",
        }
    }
    pub fn ambiguous(self) -> bool {
        matches!(
            self,
            Self::GenericData | Self::TempSuffix | Self::Extensionless | Self::Unknown
        )
    }
}

#[derive(Debug, Serialize)]
pub struct Breakdown {
    pub kind: Hint,
    pub bytes: u64,
    pub files: u64,
    pub largest_bytes: u64,
    pub modified_at: Option<String>,
    #[serde(skip)]
    latest: i64,
}

pub(super) fn add(rows: &mut Vec<Breakdown>, file: &File) {
    let row = if let Some(r) = rows.iter_mut().find(|r| r.kind == file.hint) {
        r
    } else {
        rows.push(Breakdown {
            kind: file.hint,
            bytes: 0,
            files: 0,
            largest_bytes: 0,
            modified_at: None,
            latest: file.modified,
        });
        rows.last_mut().unwrap()
    };
    row.bytes += file.bytes;
    row.files += 1;
    row.largest_bytes = row.largest_bytes.max(file.bytes);
    row.latest = row.latest.max(file.modified);
}

pub(super) fn finish(rows: &mut [Breakdown]) {
    rows.sort_unstable_by_key(|r| (Reverse(r.bytes), r.kind));
    for r in rows {
        r.modified_at = super::timestamp(r.latest)
    }
}

#[derive(Debug, Serialize)]
pub struct OtherFile {
    pub path: String,
    pub kind: Hint,
    pub bytes: u64,
    pub modified_at: Option<String>,
}

/// Only returned to the caller of a same-pass, opt-in remeasurement.
/// These names are never part of a stored trace or a manual inventory.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct RankedFile {
    #[serde(skip)]
    pub(super) id: [u8; 16],
    pub path: String,
    pub kind: &'static str,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub modified_at: Option<String>,
}

// Keep only the largest N relative names, never one name per file. Use
// lexical tie-breaking so interleaved scans give identical ordered results.
type Rank = (u64, u64);
type Candidate = (Reverse<Rank>, String, [u8; 16]);
#[derive(Default)]
pub(super) struct Candidates(BinaryHeap<Candidate>);
impl Candidates {
    pub fn consider(&mut self, limit: usize, rank: Rank, key: [u8; 16], parent: &str, name: &str) {
        if limit == 0 || rank == (0, 0) {
            return;
        }
        if self.0.len() == limit && self.0.peek().is_some_and(|(Reverse(n), ..)| rank < *n) {
            return;
        }
        let item = (Reverse(rank), rules::join(parent, name), key);
        if self.0.len() < limit {
            self.0.push(item);
        } else if let Some(mut last) = self.0.peek_mut()
            && item < *last
        {
            *last = item;
        }
    }
    pub fn ranked(self, index: &Index) -> Vec<RankedFile> {
        self.0
            .into_sorted_vec()
            .into_iter()
            .filter_map(|(_, path, id)| {
                let file = index.files.get(&id)?;
                // Recheck the final classification after identity deduplication.
                let kind = match index.classes.groups[file.group as usize] {
                    Group::Dependency(_) => "dependency",
                    Group::Archive(_) => "archive",
                    Group::Other => "other",
                    Group::Protected(..) => return None,
                };
                Some(RankedFile {
                    id,
                    path,
                    kind,
                    logical_bytes: file.bytes,
                    allocated_bytes: u64::try_from(file.allocation).ok()?,
                    modified_at: super::timestamp(file.modified),
                })
            })
            .collect()
    }

    pub fn collect(self, index: &Index) -> Vec<OtherFile> {
        self.0
            .into_sorted_vec()
            .into_iter()
            .filter_map(|(_, path, id)| {
                let file = index.files.get(&id)?;
                // A second observation of this same identity might have
                // reclassified it as protected since it entered the heap.
                matches!(index.classes.groups[file.group as usize], Group::Other).then(|| {
                    OtherFile {
                        path,
                        kind: file.hint,
                        bytes: file.bytes,
                        modified_at: super::timestamp(file.modified),
                    }
                })
            })
            .collect()
    }
}
