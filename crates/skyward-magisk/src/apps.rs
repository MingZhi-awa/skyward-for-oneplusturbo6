//! The applications the data partition holds: the folders of `/data/app`,
//! and what each one's `base.apk` says it is. The system's package manager
//! is not running in the recovery, so the name, version and size of an
//! application are read from its own manifest, and its data from the
//! folders Android keeps it in.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Where the system keeps the folders of the applications it installed.
pub const APPS: &str = "/data/app";

/// Where an application's own files are, by the name one user's are in.
pub const DATA: &str = "/data/data";

/// Where every user's files are, by number; user 0 is the phone's owner.
pub const USER: &str = "/data/user";

/// An application's device-encrypted files, which it has before the data
/// partition opens for the owner.
pub const USER_DE: &str = "/data/user_de";

/// The media partition's folders for applications, reachable by them only
/// through the system.
pub const MEDIA: &str = "/data/media/0/Android";

/// One application, as its folder and its apk describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The name the system knows it by, from its manifest or else from the
    /// name of its folder.
    pub package: String,
    /// What it calls itself under the system's own name for it, in the
    /// language of the apk's first choice, or the name it is known by.
    pub label: String,
    pub version: Option<String>,
    pub version_code: Option<u64>,
    /// The folder of [`APPS`] the apk is in.
    pub dir: PathBuf,
    pub apk: PathBuf,
    /// What the folder holds, its libraries and its splits included.
    pub size: u64,
}

/// The folders of the data partition an application's files are kept in,
/// so that a page needs no opinion of where they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    pub apps: PathBuf,
    pub data: PathBuf,
    pub user: PathBuf,
    pub user_de: PathBuf,
    pub media: PathBuf,
}

impl Places {
    /// The folders of the phone this is running on.
    pub fn phone() -> Self {
        Places {
            apps: PathBuf::from(APPS),
            data: PathBuf::from(DATA),
            user: PathBuf::from(USER),
            user_de: PathBuf::from(USER_DE),
            media: PathBuf::from(MEDIA),
        }
    }
}

/// The applications in `places`, by name.
pub fn scan(places: &Places) -> Result<Vec<App>> {
    let mut apps = Vec::new();
    let batches = match fs::read_dir(&places.apps) {
        Ok(batches) => batches,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(apps),
        Err(e) => return Err(e).with_context(|| format!("read {}", places.apps.display())),
    };
    for batch in batches {
        let batch = batch.with_context(|| format!("read {}", places.apps.display()))?;
        for dir in dirs(&batch.path())? {
            let Some(app) = read_dir_app(&dir)? else {
                continue;
            };
            apps.push(app);
        }
    }
    apps.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()).then_with(|| a.package.cmp(&b.package)));
    Ok(apps)
}

/// The folders `dir` holds, `dir` itself if it holds the apk of an
/// application, which the batches of older systems do.
fn dirs(dir: &Path) -> Result<Vec<PathBuf>> {
    if dir.join("base.apk").is_file() {
        return Ok(vec![dir.to_owned()]);
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(Vec::new()),
    };
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("read {}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() && path.join("base.apk").is_file() {
            dirs.push(path);
        }
    }
    Ok(dirs)
}

/// The application the folder `dir` holds, `dir`'s name standing for the
/// package where the manifest cannot be read.
fn read_dir_app(dir: &Path) -> Result<Option<App>> {
    let apk = dir.join("base.apk");
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };
    // A folder is named for its package and a hash of the install, the
    // hash after a dash; a package never holds one.
    let from_name = name.rsplit_once('-').map(|(package, _)| package).unwrap_or(name);
    let manifest = fs::read(&apk).ok().and_then(|bytes| axml::manifest(&bytes).ok()).unwrap_or_default();
    let package = manifest.package.clone().unwrap_or_else(|| from_name.to_owned());
    let label = match manifest.label {
        Some(axml::Value::Text(text)) => text,
        Some(axml::Value::Resource(id)) => fs::read(&apk)
            .ok()
            .and_then(|bytes| arsc::string(&bytes, id))
            .unwrap_or_else(|| package.clone()),
        None => package.clone(),
    };
    Ok(Some(App {
        package,
        label,
        version: manifest.version_name,
        version_code: manifest.version_code,
        dir: dir.to_owned(),
        apk,
        size: crate::modules::folder_size(dir)?,
    }))
}

/// The folders an application's data is in, across the users the phone
/// has: its own files, its device-encrypted ones, and what it was given on
/// the media partition.
pub fn data_folders(places: &Places, app: &App) -> Vec<PathBuf> {
    let package = app.package.as_str();
    let mut folders = vec![places.data.join(package)];
    for user in users(&places.user) {
        folders.push(user.join(package));
    }
    for user in users(&places.user_de) {
        folders.push(user.join(package));
    }
    folders.push(places.media.join("data").join(package));
    folders.push(places.media.join("media").join(package));
    folders.push(places.media.join("obb").join(package));
    folders
}

/// What the application holds of its own, over every user, in bytes.
pub fn data_size(places: &Places, app: &App) -> u64 {
    data_folders(places, app).iter().map(|folder| crate::modules::folder_size(folder).unwrap_or(0)).sum()
}

/// The folders of the users `dir` holds.
fn users(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut users: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())))
        .collect();
    users.sort();
    users
}

/// Take an application away: its apk and what was built from it, and its
/// data over every user. What the system wrote of it in its own records is
/// left for the system to find gone at the next start, as it finds an apk
/// taken from the folder it installed it in.
pub fn uninstall(places: &Places, app: &App) -> Result<()> {
    remove(&app.dir)?;
    clear_data(places, app)
}

/// Take an application's data away and leave its apk: the state it was in
/// as it was installed, as the system's own "clear data" does.
pub fn clear_data(places: &Places, app: &App) -> Result<()> {
    for folder in data_folders(places, app) {
        remove(&folder)?;
    }
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            fs::remove_dir_all(path).with_context(|| format!("take {} away", path.display()))
        }
        Ok(_) => fs::remove_file(path).with_context(|| format!("take {} away", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("take {} away", path.display())),
    }
}

/// An apk's `AndroidManifest.xml`, as the binary XML Android builds from
/// it says of the application: the package, its version, and the name it
/// calls itself by.
pub mod axml {
    use anyhow::{bail, Context, Result};

    /// What a manifest names, before a resource is looked up: a string
    /// written in it, or the number of one the apk's resources hold.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Value {
        Text(String),
        Resource(u32),
    }

    /// What a manifest says of an application.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct Manifest {
        pub package: Option<String>,
        pub version_name: Option<String>,
        pub version_code: Option<u64>,
        pub label: Option<Value>,
    }

    const STRING_POOL: u16 = 0x0001;
    const START_ELEMENT: u16 = 0x0102;
    const END_ELEMENT: u16 = 0x0103;
    const UTF8_FLAG: u32 = 0x100;
    const TYPE_STRING: u8 = 0x03;
    const TYPE_REFERENCE: u8 = 0x01;
    const TYPE_INT_DEC: u8 = 0x10;

    pub(super) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
        bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    pub(super) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
        bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The strings of the pool whose chunk starts at `at`, in order.
    pub(super) fn strings(bytes: &[u8], at: usize) -> Result<Vec<String>> {
        let header = u16_at(bytes, at + 2).context("pool header")? as usize;
        let count = u32_at(bytes, at + 8).context("pool count")? as usize;
        let flags = u32_at(bytes, at + 16).context("pool flags")?;
        let strings_at = u32_at(bytes, at + 20).context("pool strings")? as usize;
        let utf8 = flags & UTF8_FLAG != 0;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let offset = u32_at(bytes, at + header + i * 4).context("pool offset")? as usize;
            let mut at = at + strings_at + offset;
            let len = if utf8 {
                let (_, next) = len8(bytes, at)?;
                at = next;
                let (bytes_len, next) = len8(bytes, at)?;
                at = next;
                bytes_len
            } else {
                let (chars, next) = len16(bytes, at)?;
                at = next;
                chars * 2
            };
            let text = bytes.get(at..at + len).with_context(|| format!("string {i} of the pool"))?;
            if utf8 {
                out.push(String::from_utf8_lossy(text).into_owned());
            } else {
                let units: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                out.push(String::from_utf16_lossy(&units));
            }
        }
        Ok(out)
    }

    /// A length in UTF-8's pool encoding: one byte, or two where the first
    /// has the high bit set.
    fn len8(bytes: &[u8], at: usize) -> Result<(usize, usize)> {
        let first = *bytes.get(at).context("length")?;
        if first & 0x80 != 0 {
            let second = *bytes.get(at + 1).context("length")?;
            Ok(((((first & 0x7f) as usize) << 8) | second as usize, at + 2))
        } else {
            Ok((first as usize, at + 1))
        }
    }

    /// A length in UTF-16's pool encoding: one unit, or two where the
    /// first has the high bit set.
    fn len16(bytes: &[u8], at: usize) -> Result<(usize, usize)> {
        let first = u16_at(bytes, at).context("length")?;
        if first & 0x8000 != 0 {
            let second = u16_at(bytes, at + 2).context("length")?;
            Ok(((((first & 0x7fff) as usize) << 16) | second as usize, at + 4))
        } else {
            Ok((first as usize, at + 2))
        }
    }

    /// One attribute of an element: its name and what it holds.
    struct Attr<'a> {
        name: &'a str,
        raw: u32,
        kind: u8,
        data: u32,
    }

    impl Attr<'_> {
        fn value(&self, pool: &[String]) -> Option<Value> {
            match self.kind {
                TYPE_STRING => pool.get(self.data as usize).cloned().map(Value::Text),
                TYPE_REFERENCE => Some(Value::Resource(self.data)),
                _ => None,
            }
        }

        fn int(&self) -> Option<u64> {
            match self.kind {
                TYPE_INT_DEC => Some(self.data as u64),
                _ => None,
            }
        }

        fn text(&self, pool: &[String]) -> Option<String> {
            if self.kind == TYPE_STRING {
                return pool.get(self.data as usize).cloned();
            }
            if self.raw != u32::MAX {
                return pool.get(self.raw as usize).cloned();
            }
            None
        }
    }

    /// The manifest `bytes` hold. Only the attributes the pages show are
    /// read; the rest of the document is walked over.
    pub fn manifest(bytes: &[u8]) -> Result<Manifest> {
        if u16_at(bytes, 0) != Some(0x0003) {
            bail!("the file is not binary XML");
        }
        let mut pool: Vec<String> = Vec::new();
        let mut out = Manifest::default();
        let mut in_manifest = false;
        let mut at = u16_at(bytes, 2).context("header")? as usize;
        let size = u32_at(bytes, 4).context("header size")? as usize;
        while at + 8 <= size.min(bytes.len()) {
            let kind = u16_at(bytes, at).context("chunk")?;
            let len = u32_at(bytes, at + 4).context("chunk size")? as usize;
            if len < 8 || at + len > bytes.len() {
                break;
            }
            match kind {
                STRING_POOL => pool = strings(bytes, at)?,
                START_ELEMENT => {
                    let name = u32_at(bytes, at + 20).context("element name")? as usize;
                    let name = pool.get(name).map(String::as_str).unwrap_or("");
                    let attrs = attrs(bytes, at, &pool)?;
                    if name == "manifest" {
                        in_manifest = true;
                        for attr in &attrs {
                            match attr.name {
                                "package" => out.package = attr.text(&pool),
                                "versionName" => out.version_name = attr.text(&pool),
                                "versionCode" => out.version_code = attr.int(),
                                _ => {}
                            }
                        }
                    } else if name == "application" && in_manifest {
                        for attr in &attrs {
                            if attr.name == "label" {
                                out.label = attr.value(&pool);
                            }
                        }
                        break;
                    }
                }
                END_ELEMENT => {
                    let name = u32_at(bytes, at + 20).context("element name")? as usize;
                    if pool.get(name).map(String::as_str) == Some("manifest") {
                        in_manifest = false;
                    }
                }
                _ => {}
            }
            at += len;
        }
        Ok(out)
    }

    fn attrs<'a>(bytes: &'a [u8], at: usize, pool: &'a [String]) -> Result<Vec<Attr<'a>>> {
        let header = u16_at(bytes, at + 2).context("element header")? as usize;
        let start = u16_at(bytes, at + 24).context("attribute start")? as usize;
        let size = u16_at(bytes, at + 26).context("attribute size")? as usize;
        let count = u16_at(bytes, at + 28).context("attribute count")? as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let a = at + header + start + i * size;
            let name = u32_at(bytes, a + 4).context("attribute name")? as usize;
            let raw = u32_at(bytes, a + 8).context("attribute raw")?;
            let kind = *bytes.get(a + 15).context("attribute type")?;
            let data = u32_at(bytes, a + 16).context("attribute value")?;
            out.push(Attr { name: pool.get(name).map(String::as_str).unwrap_or(""), raw, kind, data });
        }
        Ok(out)
    }
}

/// The strings of an apk's resources, which a manifest points into by
/// number once it is built: `resources.arsc`, as Android lays it out.
pub mod arsc {
    use super::axml::{strings, u16_at, u32_at};

    const TABLE: u16 = 0x0002;
    const STRING_POOL: u16 = 0x0001;
    const PACKAGE: u16 = 0x0200;
    const TYPE: u16 = 0x0201;
    const TYPE_STRING: u8 = 0x03;
    const NO_ENTRY: u32 = 0xffff_ffff;

    /// The string the resource `id` names in the apk `bytes`, at the first
    /// configuration of it the table holds, which is the one without
    /// qualifiers: what the apk calls itself by where nothing else is asked
    /// for.
    pub fn string(bytes: &[u8], id: u32) -> Option<String> {
        if u16_at(bytes, 0)? != TABLE {
            return None;
        }
        let size = u32_at(bytes, 4)? as usize;
        let mut at = u16_at(bytes, 2)? as usize;
        let mut pool: Vec<String> = Vec::new();
        while at + 8 <= size.min(bytes.len()) {
            let kind = u16_at(bytes, at)?;
            let len = u32_at(bytes, at + 4)? as usize;
            if len < 8 || at + len > bytes.len() {
                break;
            }
            match kind {
                STRING_POOL => pool = strings(bytes, at).unwrap_or_default(),
                PACKAGE => {
                    if let Some(text) = in_package(bytes, at, len, &pool, id) {
                        return Some(text);
                    }
                }
                _ => {}
            }
            at += len;
        }
        None
    }

    /// Whether this package holds the resource, and the string it names.
    fn in_package(bytes: &[u8], at: usize, len: usize, pool: &[String], id: u32) -> Option<String> {
        if u32_at(bytes, at + 8)? != (id >> 24) & 0xff {
            return None;
        }
        let header = u16_at(bytes, at + 2)? as usize;
        let end = at + len;
        let mut at = at + header;
        while at + 8 <= end {
            let kind = u16_at(bytes, at)?;
            let len = u32_at(bytes, at + 4)? as usize;
            if len < 8 || at + len > end {
                break;
            }
            if kind == TYPE {
                if let Some(text) = in_type(bytes, at, len, pool, id) {
                    return Some(text);
                }
            }
            at += len;
        }
        None
    }

    fn in_type(bytes: &[u8], at: usize, len: usize, pool: &[String], id: u32) -> Option<String> {
        if *bytes.get(at + 8)? as u32 != (id >> 16) & 0xff {
            return None;
        }
        let entry_count = u32_at(bytes, at + 12)? as usize;
        let entries_at = u32_at(bytes, at + 16)? as usize;
        let header = u16_at(bytes, at + 2)? as usize;
        let index = (id & 0xffff) as usize;
        if index >= entry_count {
            return None;
        }
        let offset = u32_at(bytes, at + header + index * 4)?;
        if offset == NO_ENTRY || offset as usize + 16 > len {
            return None;
        }
        let entry = at + entries_at + offset as usize;
        let flags = u16_at(bytes, entry + 2)?;
        // A complex entry is a map of values, not the one value wanted.
        if flags & 0x0001 != 0 {
            return None;
        }
        // The value follows the entry's size, flags and key: its own size,
        // a byte kept for nothing, the type, and then what it holds.
        let kind = *bytes.get(entry + 11)?;
        let data = u32_at(bytes, entry + 12)?;
        if kind != TYPE_STRING {
            return None;
        }
        pool.get(data as usize).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A binary XML document holding one manifest with the given package,
    /// version and label.
    fn manifest_bytes(package: &str, version: &str, code: u32, label: &str) -> Vec<u8> {
        let strings = [
            "com.example.thing", "0.1", "Thing", "manifest", "application", "package", "versionName", "versionCode", "label",
        ];
        let mut pool = Vec::new();
        let mut offsets = Vec::new();
        for (i, s) in strings.iter().enumerate() {
            offsets.push(pool.len() as u32);
            let text = if i == 0 { package } else if i == 1 { version } else if i == 2 { label } else { s };
            pool.extend_from_slice(&(text.len() as u16).to_le_bytes());
            for c in text.encode_utf16() {
                pool.extend_from_slice(&c.to_le_bytes());
            }
            pool.extend_from_slice(&0u16.to_le_bytes());
        }
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&0x0001u16.to_le_bytes());
        chunk.extend_from_slice(&28u16.to_le_bytes());
        let total = 28 + offsets.len() * 4 + pool.len();
        chunk.extend_from_slice(&(total as u32).to_le_bytes());
        chunk.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&((28 + offsets.len() * 4) as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        for o in &offsets {
            chunk.extend_from_slice(&o.to_le_bytes());
        }
        chunk.extend_from_slice(&pool);

        fn element(name: u32, attrs: &[(u32, u32, u8, u32)]) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(&0x0102u16.to_le_bytes());
            out.extend_from_slice(&16u16.to_le_bytes());
            out.extend_from_slice(&((36 + attrs.len() * 20) as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&u32::MAX.to_le_bytes());
            out.extend_from_slice(&name.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0u8; 6]);
            for (name, raw, kind, data) in attrs {
                out.extend_from_slice(&u32::MAX.to_le_bytes());
                out.extend_from_slice(&name.to_le_bytes());
                out.extend_from_slice(&raw.to_le_bytes());
                out.extend_from_slice(&8u16.to_le_bytes());
                out.push(0);
                out.push(*kind);
                out.extend_from_slice(&data.to_le_bytes());
            }
            out
        }

        let mut xml = Vec::new();
        xml.extend_from_slice(&0x0003u16.to_le_bytes());
        xml.extend_from_slice(&8u16.to_le_bytes());
        xml.extend_from_slice(&((8 + chunk.len() + 100) as u32).to_le_bytes());
        xml.extend_from_slice(&chunk);
        xml.extend_from_slice(&element(3, &[(5, u32::MAX, 0x03, 0), (6, u32::MAX, 0x03, 1), (7, u32::MAX, 0x10, code)]));
        xml.extend_from_slice(&element(4, &[(8, 2, 0x03, 2)]));
        let size = xml.len() as u32;
        xml[4..8].copy_from_slice(&size.to_le_bytes());
        xml
    }

    #[test]
    fn a_manifest_names_the_application() {
        let bytes = manifest_bytes("com.example.thing", "1.2.3", 42, "Thing");
        let manifest = axml::manifest(&bytes).unwrap();
        assert_eq!(manifest.package.as_deref(), Some("com.example.thing"));
        assert_eq!(manifest.version_name.as_deref(), Some("1.2.3"));
        assert_eq!(manifest.version_code, Some(42));
        assert_eq!(manifest.label, Some(axml::Value::Text("Thing".to_owned())));
    }

    #[test]
    fn a_label_may_be_a_number_into_the_resources() {
        let mut bytes = manifest_bytes("com.example.thing", "1.2.3", 42, "Thing");
        // The label is the one attribute of the application element, and
        // its kind is the byte before its value.
        let at = bytes.len() - 20 + 15;
        bytes[at] = 0x01;
        bytes[at + 1..at + 5].copy_from_slice(&0x7f01_0000u32.to_le_bytes());
        let manifest = axml::manifest(&bytes).unwrap();
        assert_eq!(manifest.label, Some(axml::Value::Resource(0x7f01_0000)));
    }

    fn table_bytes(package: u32, type_id: u8, entry: u16, text: &str) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&(text.len() as u16).to_le_bytes());
        for c in text.encode_utf16() {
            data.extend_from_slice(&c.to_le_bytes());
        }
        data.extend_from_slice(&0u16.to_le_bytes());
        let mut strings = Vec::new();
        strings.extend_from_slice(&0x0001u16.to_le_bytes());
        strings.extend_from_slice(&28u16.to_le_bytes());
        strings.extend_from_slice(&((28 + 4 + data.len()) as u32).to_le_bytes());
        strings.extend_from_slice(&1u32.to_le_bytes());
        strings.extend_from_slice(&0u32.to_le_bytes());
        strings.extend_from_slice(&0u32.to_le_bytes());
        strings.extend_from_slice(&32u32.to_le_bytes());
        strings.extend_from_slice(&0u32.to_le_bytes());
        strings.extend_from_slice(&0u32.to_le_bytes());
        strings.extend_from_slice(&data);

        let header = 28;
        let entries_at = header + 4;
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&0x0201u16.to_le_bytes());
        chunk.extend_from_slice(&(header as u16).to_le_bytes());
        chunk.extend_from_slice(&((entries_at + 16) as u32).to_le_bytes());
        chunk.push(type_id);
        chunk.push(0);
        chunk.extend_from_slice(&0u16.to_le_bytes());
        chunk.extend_from_slice(&(entry as u32 + 1).to_le_bytes());
        chunk.extend_from_slice(&(entries_at as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        for _ in 0..entry {
            chunk.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
        }
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&8u16.to_le_bytes());
        chunk.extend_from_slice(&0u16.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&8u16.to_le_bytes());
        chunk.push(0);
        chunk.push(0x03);
        chunk.extend_from_slice(&0u32.to_le_bytes());

        let package_header = 288;
        let mut package_chunk = Vec::new();
        package_chunk.extend_from_slice(&0x0200u16.to_le_bytes());
        package_chunk.extend_from_slice(&(package_header as u16).to_le_bytes());
        package_chunk.extend_from_slice(&((package_header + chunk.len()) as u32).to_le_bytes());
        package_chunk.extend_from_slice(&package.to_le_bytes());
        package_chunk.resize(package_header, 0);
        package_chunk.extend_from_slice(&chunk);

        let mut table = Vec::new();
        table.extend_from_slice(&0x0002u16.to_le_bytes());
        table.extend_from_slice(&12u16.to_le_bytes());
        table.extend_from_slice(&((12 + strings.len() + package_chunk.len()) as u32).to_le_bytes());
        table.extend_from_slice(&1u32.to_le_bytes());
        table.extend_from_slice(&strings);
        table.extend_from_slice(&package_chunk);
        table
    }

    #[test]
    fn a_resource_number_names_the_string_it_holds() {
        let bytes = table_bytes(0x7f, 1, 0, "Thing");
        assert_eq!(arsc::string(&bytes, 0x7f01_0000).as_deref(), Some("Thing"));
        assert_eq!(arsc::string(&bytes, 0x7f01_0001), None);
        assert_eq!(arsc::string(&bytes, 0x7e01_0000), None);
    }

    fn places(root: &Path) -> Places {
        Places {
            apps: root.join("app"),
            data: root.join("data"),
            user: root.join("user"),
            user_de: root.join("user_de"),
            media: root.join("media"),
        }
    }

    fn installed(places: &Places, package: &str, label: &str) {
        let dir = places.apps.join("~~abc==").join(format!("{package}-xyz"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.apk"), manifest_bytes(package, "0.1", 1, label)).unwrap();
        fs::write(dir.join("lib.so"), vec![0u8; 128]).unwrap();
    }

    #[test]
    fn an_application_is_named_by_its_manifest_and_sized_by_its_folder() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        installed(&places, "com.example.thing", "Thing");
        let apps = scan(&places).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].package, "com.example.thing");
        assert_eq!(apps[0].label, "Thing");
        assert_eq!(apps[0].version.as_deref(), Some("0.1"));
        assert_eq!(apps[0].size, apps[0].apk.metadata().unwrap().len() + 128);
    }

    #[test]
    fn an_apk_that_cannot_be_read_is_named_by_its_folder() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        let dir = places.apps.join("~~abc==").join("com.example.broken-xyz");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.apk"), b"not an apk").unwrap();
        let apps = scan(&places).unwrap();
        assert_eq!(apps[0].package, "com.example.broken");
        assert_eq!(apps[0].label, "com.example.broken");
    }

    #[test]
    fn taking_an_application_away_takes_its_data_over_every_user() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        installed(&places, "com.example.thing", "Thing");
        let app = scan(&places).unwrap().remove(0);
        for folder in ["data", "user/0", "user_de/0", "media/data", "media/obb"] {
            let dir = root.path().join(folder).join("com.example.thing");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("file"), b"x").unwrap();
        }
        assert!(data_size(&places, &app) > 0);
        clear_data(&places, &app).unwrap();
        assert_eq!(data_size(&places, &app), 0);
        assert!(app.apk.exists());
        uninstall(&places, &app).unwrap();
        assert!(!app.dir.exists());
        assert!(scan(&places).unwrap().is_empty());
    }
}
