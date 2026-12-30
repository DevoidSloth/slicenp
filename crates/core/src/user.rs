//! The user's own presets: a base preset plus the values that differ from it.

use crate::profiles::Raw;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Printer,
    Filament,
    Process,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Printer => "printer",
            Kind::Filament => "filament",
            Kind::Process => "process",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UserPreset {
    pub kind: Kind,
    pub name: String,
    /// Id of a built-in or pack preset. Never another user preset.
    pub base: String,
    pub values: Raw,
    /// Keys only G-code templates know.
    #[serde(default)]
    pub extra: Raw,
}
impl UserPreset {
    pub fn id(&self) -> String {
        format!("user/{}/{}", self.kind.name(), self.name)
    }
    fn same(&self, kind: Kind, name: &str) -> bool {
        // File systems on Windows and macOS ignore case.
        self.kind == kind && self.name.to_lowercase() == name.to_lowercase()
    }
}

pub fn check_name(n: &str) -> Result<String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 80 || n.chars().any(char::is_control) {
        return Err(Error::Config("Give the preset a name of 1 to 80 characters.".into()));
    }
    Ok(n.into())
}

/// All user presets, mirrored to one JSON file each when there is a folder.
#[derive(Default)]
pub struct Store {
    pub dir: Option<PathBuf>,
    list: Vec<UserPreset>,
}

impl Store {
    pub fn open(dir: PathBuf) -> (Store, Vec<String>) {
        let mut errors = vec![];
        let mut list: Vec<UserPreset> = vec![];
        for p in std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
            match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice::<UserPreset>(&b).map_err(|e| e.to_string())) {
                Ok(u) if !u.base.starts_with("user/") && !list.iter().any(|x| x.same(u.kind, &u.name)) => list.push(u),
                Ok(_) => errors.push(format!("{}: duplicate or circular preset", p.display())),
                Err(e) => errors.push(format!("{}: {e}", p.display())),
            }
        }
        list.sort_by_key(|u| u.name.to_lowercase());
        (Store { dir: Some(dir), list }, errors)
    }
    pub fn list(&self) -> &[UserPreset] {
        &self.list
    }
    pub fn get(&self, id: &str) -> Option<&UserPreset> {
        self.list.iter().find(|u| u.id() == id)
    }
    fn file(&self, u: &UserPreset) -> Option<PathBuf> {
        // Escaped, so that different names never share a file.
        let safe: String = u.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c.to_string() } else { format!("%{:x}", c as u32) }).collect();
        self.dir.as_ref().map(|d| d.join(format!("{}-{safe}.json", u.kind.name())))
    }
    pub fn put(&mut self, u: UserPreset, overwrite: bool) -> Result<()> {
        let old = self.list.iter().position(|x| x.same(u.kind, &u.name));
        if old.is_some() && !overwrite {
            return Err(Error::Config(format!("A {} preset named '{}' already exists.", u.kind.name(), u.name)));
        }
        if let Some(p) = self.file(&u) {
            let write = || -> std::io::Result<()> {
                std::fs::create_dir_all(p.parent().unwrap())?;
                // Never leave half a file behind.
                let t = p.with_extension("tmp");
                std::fs::write(&t, serde_json::to_vec_pretty(&u)?)?;
                std::fs::rename(&t, &p)
            };
            write().map_err(|e| Error::Config(format!("Cannot write {}: {e}", p.display())))?;
        }
        match old {
            Some(k) => self.list[k] = u,
            None => self.list.push(u),
        }
        self.list.sort_by_key(|u| u.name.to_lowercase());
        Ok(())
    }
    pub fn remove(&mut self, id: &str) -> Result<UserPreset> {
        let k = self.list.iter().position(|u| u.id() == id).ok_or_else(|| Error::Config(format!("There is no preset '{id}'.")))?;
        if let Some(p) = self.file(&self.list[k]).filter(|p| p.exists()) {
            std::fs::remove_file(&p).map_err(|e| Error::Config(format!("Cannot delete {}: {e}", p.display())))?;
        }
        Ok(self.list.remove(k))
    }
}

/// JSON files in a folder tree.
pub fn json_files(p: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if p.is_file() {
        out.push(p.into());
    } else if depth > 0 && out.len() < 5000 {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() || p.extension().is_some_and(|x| x == "json")).collect();
        v.sort();
        v.iter().for_each(|p| json_files(p, depth - 1, out));
    }
}

/// Folders where other slicers keep the user's presets.
pub fn other_slicers() -> Vec<(&'static str, PathBuf)> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
    };
    let Some(b) = base else { return vec![] };
    [("Bambu Studio", "BambuStudio"), ("OrcaSlicer", "OrcaSlicer")].into_iter().map(|(n, d)| (n, b.join(d).join("user"))).filter(|x| x.1.is_dir()).collect()
}

/// What kind of preset a Bambu Studio or OrcaSlicer file holds.
pub fn foreign_kind(m: &Raw) -> Option<Kind> {
    let has = |k: &str| m.contains_key(k);
    match m.get("type").and_then(Value::as_str) {
        Some("machine") => Some(Kind::Printer),
        Some("filament") => Some(Kind::Filament),
        Some("process") => Some(Kind::Process),
        Some(_) => None,
        None if has("filament_settings_id") => Some(Kind::Filament),
        None if has("print_settings_id") => Some(Kind::Process),
        None if has("printer_settings_id") => Some(Kind::Printer),
        None => None,
    }
}
