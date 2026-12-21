//! A bounded last observation per scope. Old names are display/comparison
//! values only. No state record is ever used to open a user's path.
use super::*;
use crate::store::StateDir;
use sha2::{Digest, Sha256};

const FILE: &str = "observations.json";
const MAX: usize = 2 * 1024 * 1024;
const FOLDERS: usize = 8;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema_version: u8,
    home: DirectoryId,
    points: Vec<Point>,
}

pub(super) fn key(scope: &Scope) -> io::Result<String> {
    if let Scope::Folder(root) = scope {
        let mut sha = Sha256::new();
        let absolute = std::path::absolute(root)?;
        let name = absolute
            .to_str()
            .ok_or(io::ErrorKind::InvalidInput)?
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase();
        // A spelling match only finds a previous reading. The object ID
        // must still match, including on a case-sensitive NTFS directory.
        for unit in name.encode_utf16() {
            sha.update(unit.to_le_bytes());
        }
        return Ok(format!("{:x}", sha.finalize()));
    }
    Ok(scope.name().to_owned())
}

fn load(dir: &StateDir) -> io::Result<Journal> {
    let home = disk::directory_id(&dir.path)?;
    let data: Journal = match dir.read_limited(FILE, MAX) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Journal {
                schema_version: 1,
                home,
                points: vec![],
            });
        }
        Err(e) => return Err(e),
    };
    let mut keys = HashSet::new();
    if data.schema_version != 1
        || data.home != home
        || data.points.len() > FOLDERS + 2
        || data
            .points
            .iter()
            .any(|p| !keys.insert(&p.key) || !valid(p))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}

fn valid(p: &Point) -> bool {
    let mut drives = HashSet::new();
    let mut locations = HashSet::new();
    (matches!(p.key.as_str(), "drives" | "discover")
        || p.key.len() == 64 && p.key.as_bytes().iter().all(u8::is_ascii_hexdigit))
        && p.time > 0
        && p.time <= now_ms()
        && p.drives.len() <= 26
        && !p.drives.is_empty()
        && p.drives
            .iter()
            .all(|v| v.letter.is_ascii_uppercase() && drives.insert(v.letter) && v.free <= v.total)
        && p.local_ids.len() <= 4096
        && p.folders.len() <= 40
        && p.folders.iter().all(|r| {
            disk::valid_location(&r.name)
                && r.name != "."
                && r.name != ".."
                && r.id.file_id != [0; 16]
                && locations.insert((r.kind, &r.name))
        })
}

pub(super) fn previous(key: &str) -> io::Result<Option<Point>> {
    match StateDir::space(false) {
        Ok(dir) => Ok(load(&dir)?.points.into_iter().find(|p| p.key == key)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn record(point: Point, expected: Option<Uuid>) -> io::Result<()> {
    if !valid(&point) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let dir = StateDir::space(true)?;
    let _guard = dir.lock_space()?;
    let mut data = load(&dir)?;
    if data
        .points
        .iter()
        .find(|s| s.key == point.key)
        .map(|s| s.revision)
        != expected
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    data.points.retain(|p| p.key != point.key);
    data.points.push(point);
    if data.points.iter().filter(|p| p.key.len() == 64).count() > FOLDERS
        && let Some(i) = data.points.iter().position(|p| p.key.len() == 64)
    {
        data.points.remove(i);
    }
    let bytes = serde_json::to_vec(&data)?;
    if bytes.len() > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    dir.publish_bytes(FILE, &bytes, true)
}
