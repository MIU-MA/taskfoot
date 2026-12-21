//! Cache attribution within one pinned NTFS walk. Names are hints for a
//! diagnostic, never an input to classification or recycling. Each frame
//! owns at most one slot. There is no extra table of file names or IDs.
use super::{FILE_ATTRIBUTE_DIRECTORY, Frame, Group, Scan};
use crate::contracts::DirectoryId;

const MAX_SLOTS: usize = 512;
const MAX_PATH_BYTES: usize = 1536;

#[derive(Default)]
pub(crate) struct Catalog {
    pub rows: Vec<Sample>,
    pub omitted: usize,
    bytecode: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Slot {
    index: u16,
    fallback: bool,
}

pub(crate) struct Sample {
    pub tool: &'static str,
    pub path: String,
    pub id: DirectoryId,
    pub parent: Option<DirectoryId>,
    pub allocated: Option<u64>,
    pub shared: bool,
    pub protected: bool,
    shadowed: bool,
}

fn tool(name: &str) -> Option<&'static str> {
    Some(match name {
        "webpack" => "Webpack",
        "babel-loader" | "babel" => "Babel",
        "swc" => "SWC",
        "vite" => "Vite",
        "esbuild" => "esbuild",
        "rollup" => "Rollup",
        "prisma" => "Prisma",
        "terser-webpack-plugin" => "Terser",
        "turbo" => "Turborepo",
        "parcel" => "Parcel",
        "pip" => "pip",
        _ => return None,
    })
}

fn recognize(parent: &str, name: &str, frame: &Frame) -> Option<&'static str> {
    if matches!(frame.group, Group::Protected(..)) {
        return None;
    }
    if (parent.eq_ignore_ascii_case(".cache") || parent.eq_ignore_ascii_case("cache"))
        && let Some(label) = tool(name)
    {
        return Some(label);
    }
    Some(match name {
        ".cache" | "cache" => {
            // Decide with the already enumerated children, before assigning
            // any bytes. Never show both .cache and .cache/webpack as growth.
            if frame.entries.as_slice().iter().any(|e| {
                e.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
                    && tool(&e.name.to_ascii_lowercase()).is_some()
            }) {
                return None;
            }
            if parent.eq_ignore_ascii_case(".next") {
                "Next.js"
            } else if parent.eq_ignore_ascii_case(".turbo") {
                "Turborepo"
            } else if parent.eq_ignore_ascii_case("pip") {
                "pip"
            } else {
                "通用"
            }
        }
        ".vite" if parent.eq_ignore_ascii_case("node_modules") => "Vite",
        ".parcel-cache" => "Parcel",
        "_cacache" => "npm",
        "__pycache__" => "Python 字节码",
        ".pytest_cache" => "pytest",
        ".ruff_cache" => "Ruff",
        ".mypy_cache" => "mypy",
        "gpucache" | "code cache" => "浏览器",
        _ => return None,
    })
}

impl Scan<'_> {
    pub(super) fn cache_slot(
        &self,
        parent: &str,
        name: &str,
        frame: &Frame,
        parent_id: Option<DirectoryId>,
        inherited: Option<Slot>,
    ) -> Option<Slot> {
        if inherited.is_some_and(|s| !s.fallback) {
            return inherited;
        }
        let Some(tool) = recognize(parent, name, frame) else {
            return inherited;
        };
        let fallback = tool == "通用";
        if fallback && inherited.is_some() {
            return inherited;
        }
        let mut index = self.files.lock().expect("identity table poisoned");
        let catalog = &mut index.caches;
        // A Python environment can contain thousands of tiny bytecode
        // folders. Leave room for other tools independent of reader order.
        let bytecode = name == "__pycache__";
        if catalog.rows.len() >= MAX_SLOTS
            || frame.path.len() > MAX_PATH_BYTES
            || bytecode && catalog.bytecode >= MAX_SLOTS / 4
        {
            catalog.omitted += 1;
            return inherited;
        }
        // A folder such as Cache/<project>/node_modules/.cache/webpack
        // has a more useful explanation than its outer Cache. Suppress
        // the outer row entirely, never report a changing subset of it.
        if let Some(outer) = inherited {
            catalog.rows[outer.index as usize].shadowed = true;
        }
        catalog.bytecode += usize::from(bytecode);
        let index = catalog.rows.len() as u16;
        catalog.rows.push(Sample {
            tool,
            path: frame.path.clone(),
            id: frame.dir.id,
            parent: parent_id,
            allocated: Some(0),
            protected: false,
            shared: false,
            shadowed: false,
        });
        Some(Slot { index, fallback })
    }
}

impl Catalog {
    pub(super) fn finish(mut self) -> Self {
        self.rows.retain(|row| !row.shadowed);
        self
    }

    pub(super) fn shared(&mut self, slot: Slot) {
        let row = &mut self.rows[slot.index as usize];
        row.shared = true;
        row.allocated = None;
    }

    // Called only for the first observation of a file ID. Multiple links
    // make ownership across cache boundaries ambiguous even on first sight.
    pub(super) fn file(&mut self, slot: Slot, allocation: i64, links: u32, protected: bool) {
        if links != 1 {
            self.shared(slot);
            return;
        }
        let row = &mut self.rows[slot.index as usize];
        row.protected |= protected;
        row.allocated = row
            .allocated
            .and_then(|n| n.checked_add(u64::try_from(allocation).ok()?));
    }
}
