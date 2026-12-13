//! The modules the phone's root keeps in `/data/adb/modules`: what each
//! one's `module.prop` says of it, and the empty files beside that prop
//! which decide what the next start does with the module.
//!
//! The recovery reads and changes them as files. Nothing of the root
//! solution runs here, so a module is enabled while the file that would
//! keep it from starting is not there, and taken away when the file that
//! asks for it is: the files are the whole of what the next start reads.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Where the root solution keeps its modules.
pub const MODULES: &str = "/data/adb/modules";

/// Where a module whose update was installed waits for the next start to
/// take the place of the one in [`MODULES`].
pub const UPDATES: &str = "/data/adb/modules_update";

/// Beside a module's prop: while it is there the module does not start.
const DISABLE: &str = "disable";

/// Beside a module's prop: while it is there the module is taken away at
/// the next start, the system it made its changes to already changed.
const REMOVE: &str = "remove";

/// Beside a module's prop: the module runs, but its files are not mounted
/// over the system's.
const SKIP_MOUNT: &str = "skip_mount";

/// Beside a module's prop: the module starts before the others.
const EARLY: &str = "early";

/// One folder of [`MODULES`], as its prop describes it and as the files
/// beside the prop leave it for the next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    /// The name of the folder, which is the module's name for the root
    /// solution.
    pub id: String,
    /// What the module calls itself, or the folder's name where the prop
    /// names nothing.
    pub name: String,
    pub version: Option<String>,
    pub version_code: Option<u32>,
    pub author: Option<String>,
    pub description: Option<String>,
    /// The module starts at the next start.
    pub enabled: bool,
    /// The module is taken away at the next start.
    pub removed: bool,
    /// The module runs, but its files are not mounted over the system's.
    pub skip_mount: bool,
    /// The module starts before the others.
    pub early: bool,
    /// What the module's folder holds, the files it asks to be taken away
    /// with it included.
    pub size: u64,
    /// There is an update of the module waiting in [`UPDATES`].
    pub update: bool,
}

impl Module {
    /// Whether the next start leaves the module running: it starts, and it
    /// is not taken away after.
    pub fn active(&self) -> bool {
        self.enabled && !self.removed
    }
}

/// The modules under `root`, by name. A folder without a prop is a module
/// all the same, one that names nothing of itself; `root` that is not
/// there holds none.
pub fn scan(root: &Path) -> Result<Vec<Module>> {
    scan_with(root, None)
}

/// The modules under `root`, and whether each waits for an update in
/// `updates`, which is [`UPDATES`] unless another folder is named.
pub fn scan_with(root: &Path, updates: Option<&Path>) -> Result<Vec<Module>> {
    let updates = updates.unwrap_or(Path::new(UPDATES));
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("read {}", root.display())),
    };
    let mut modules = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("read {}", root.display()))?;
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let prop = read_prop(&dir.join("module.prop"));
        modules.push(Module {
            id: id.clone(),
            name: prop.name.unwrap_or_else(|| id.clone()),
            version: prop.version.clone(),
            version_code: prop.version_code,
            author: prop.author,
            description: prop.description,
            enabled: !dir.join(DISABLE).exists(),
            removed: dir.join(REMOVE).exists(),
            skip_mount: dir.join(SKIP_MOUNT).exists(),
            early: dir.join(EARLY).exists(),
            size: size(&dir)?,
            update: updates.join(&id).is_dir(),
        });
    }
    modules.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    Ok(modules)
}

/// What a module's prop says of it. Every field but the name may be
/// missing: a prop written for an older root solution names some, and a
/// folder with no prop at all names none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prop {
    pub name: Option<String>,
    pub version: Option<String>,
    pub version_code: Option<u32>,
    pub author: Option<String>,
    pub description: Option<String>,
}

/// The prop at `path`, read as `key=value` lines. A line without `=` and a
/// line starting with `#` say nothing.
fn read_prop(path: &Path) -> Prop {
    let Ok(text) = fs::read_to_string(path) else {
        return Prop::default();
    };
    let mut prop = Prop::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "name" => prop.name = Some(value.to_owned()),
            "version" => prop.version = Some(value.to_owned()),
            "versionCode" => prop.version_code = value.parse().ok(),
            "author" => prop.author = Some(value.to_owned()),
            "description" => prop.description = Some(value.to_owned()),
            _ => {}
        }
    }
    prop
}

/// What `dir` holds, the files in its folders by folder. Symbolic links
/// are counted as the links they are, not as what they point to, so that a
/// module linking into the system costs no more than the link.
fn size(dir: &Path) -> Result<u64> {
    let mut total = 0;
    let entries = fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("read {}", dir.display()))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).with_context(|| format!("read {}", path.display()))?;
        let kind = meta.file_type();
        if kind.is_dir() {
            total += size(&path)?;
        } else {
            total += meta.len();
        }
    }
    Ok(total)
}

/// The folder of module `id`, which is the folder's own name and may not
/// reach out of `root`.
fn folder(root: &Path, id: &str) -> Result<PathBuf> {
    let reaches_out = id.is_empty()
        || id == "."
        || id == ".."
        || id.starts_with('.')
        || id.contains('/')
        || id.contains('\0');
    anyhow::ensure!(!reaches_out, "{id:?} is not a module's name");
    let dir = root.join(id);
    anyhow::ensure!(dir.is_dir(), "{} is not there", dir.display());
    Ok(dir)
}

/// Put a module in the next start's way or take it out of it: the file
/// beside its prop that keeps it from starting is made or taken away.
/// Nothing of the module itself changes.
pub fn set_enabled(root: &Path, id: &str, enabled: bool) -> Result<()> {
    let dir = folder(root, id)?;
    let marker = dir.join(DISABLE);
    if enabled {
        remove(&marker)?;
    } else {
        mark(&marker)?;
    }
    Ok(())
}

/// Ask the next start to take a module away, or take the ask back. The
/// module goes on running until that start; taking the mark away leaves it
/// as it was.
pub fn set_removed(root: &Path, id: &str, removed: bool) -> Result<()> {
    let dir = folder(root, id)?;
    let marker = dir.join(REMOVE);
    if removed {
        mark(&marker)?;
    } else {
        remove(&marker)?;
    }
    Ok(())
}

/// Take a module away now: its folder and all it holds. The next start
/// finds nothing of it, and whatever it mounted over the system goes with
/// the system's own files, which it never changed.
pub fn delete(root: &Path, id: &str) -> Result<()> {
    let dir = folder(root, id)?;
    fs::remove_dir_all(&dir).with_context(|| format!("take {} away", dir.display()))
}

fn mark(path: &Path) -> Result<()> {
    fs::write(path, b"").with_context(|| format!("write {}", path.display()))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("take {} away", path.display())),
    }
}

/// The size of a folder read as [`size`] reads it, for a page that has the
/// folder rather than the module.
pub fn folder_size(dir: &Path) -> Result<u64> {
    size(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(root: &Path, id: &str, prop: &str) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("module.prop"), prop).unwrap();
    }

    fn prop(name: &str) -> String {
        format!("id={name}\nname={name} module\nversion=v1.2.3\nversionCode=7\nauthor=someone\ndescription=does a thing\n")
    }

    #[test]
    fn a_folder_is_a_module_and_its_prop_names_it() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "alpha", &prop("alpha"));
        module(root.path(), "bare", "");
        let modules = scan(root.path()).unwrap();
        assert_eq!(modules.len(), 2);
        let alpha = modules.iter().find(|m| m.id == "alpha").unwrap();
        assert_eq!(alpha.name, "alpha module");
        assert_eq!(alpha.version.as_deref(), Some("v1.2.3"));
        assert_eq!(alpha.version_code, Some(7));
        assert_eq!(alpha.author.as_deref(), Some("someone"));
        assert_eq!(alpha.description.as_deref(), Some("does a thing"));
        assert!(alpha.active());
        let bare = modules.iter().find(|m| m.id == "bare").unwrap();
        assert_eq!(bare.name, "bare");
        assert_eq!(bare.version, None);
    }

    #[test]
    fn the_files_beside_the_prop_hold_the_next_starts_orders() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "off", &prop("off"));
        module(root.path(), "gone", &prop("gone"));
        module(root.path(), "early", &prop("early"));
        fs::write(root.path().join("off/disable"), b"").unwrap();
        fs::write(root.path().join("gone/remove"), b"").unwrap();
        fs::write(root.path().join("early/early"), b"").unwrap();
        fs::write(root.path().join("early/skip_mount"), b"").unwrap();
        let modules = scan(root.path()).unwrap();
        let by = |id: &str| modules.iter().find(|m| m.id == id).unwrap().clone();
        assert_eq!((by("off").enabled, by("off").active()), (false, false));
        assert_eq!((by("gone").enabled, by("gone").active()), (true, false));
        assert!(by("early").early && by("early").skip_mount);
        assert!(by("early").active());
    }

    #[test]
    fn a_module_takes_a_size_of_the_files_in_its_folders() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "sized", &prop("sized"));
        fs::create_dir_all(root.path().join("sized/system/bin")).unwrap();
        fs::write(root.path().join("sized/system/bin/tool"), vec![0u8; 1000]).unwrap();
        fs::write(root.path().join("sized/note"), vec![0u8; 24]).unwrap();
        let modules = scan(root.path()).unwrap();
        assert_eq!(modules[0].size, prop("sized").len() as u64 + 1024);
    }

    #[test]
    fn an_update_waits_in_the_folder_beside() {
        let root = tempfile::tempdir().unwrap();
        let updates = tempfile::tempdir().unwrap();
        module(root.path(), "kept", &prop("kept"));
        module(root.path(), "waiting", &prop("waiting"));
        fs::create_dir_all(updates.path().join("waiting")).unwrap();
        let modules = scan_with(root.path(), Some(updates.path())).unwrap();
        let by = |id: &str| modules.iter().find(|m| m.id == id).unwrap();
        assert!(by("waiting").update);
        assert!(!by("kept").update);
    }

    #[test]
    fn a_module_is_put_in_the_next_starts_way_and_taken_out_of_it() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "alpha", &prop("alpha"));
        let marker = root.path().join("alpha/disable");
        set_enabled(root.path(), "alpha", false).unwrap();
        assert!(marker.exists());
        assert!(!scan(root.path()).unwrap()[0].enabled);
        set_enabled(root.path(), "alpha", true).unwrap();
        assert!(!marker.exists());
        assert!(scan(root.path()).unwrap()[0].enabled);
    }

    #[test]
    fn taking_a_module_away_is_an_ask_until_it_is_done() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "alpha", &prop("alpha"));
        set_removed(root.path(), "alpha", true).unwrap();
        let alpha = scan(root.path()).unwrap().remove(0);
        assert!(alpha.removed && alpha.enabled && !alpha.active());
        set_removed(root.path(), "alpha", false).unwrap();
        assert!(scan(root.path()).unwrap()[0].active());
        delete(root.path(), "alpha").unwrap();
        assert!(scan(root.path()).unwrap().is_empty());
    }

    #[test]
    fn a_name_that_reaches_out_of_the_folder_is_refused() {
        let root = tempfile::tempdir().unwrap();
        module(root.path(), "alpha", &prop("alpha"));
        for id in ["", ".", "..", ".hidden", "a/b"] {
            assert!(set_enabled(root.path(), id, false).is_err(), "{id:?}");
            assert!(delete(root.path(), id).is_err(), "{id:?}");
        }
        assert!(set_enabled(root.path(), "missing", false).is_err());
    }

    #[test]
    fn a_folder_that_is_not_there_holds_no_modules() {
        let root = tempfile::tempdir().unwrap();
        let nowhere = root.path().join("nowhere");
        assert!(scan(&nowhere).unwrap().is_empty());
    }
}
