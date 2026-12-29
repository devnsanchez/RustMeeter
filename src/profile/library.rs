//! Named copies are independent of the live session. A name is never a path.
use super::{Profile, data_path};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const NAME_LIMIT: usize = 40;

pub fn path() -> PathBuf {
    data_path("Profils.json")
}

#[derive(Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    profiles: Vec<Profile>,
}

pub enum Edit<'a> {
    Create(&'a str, &'a Profile),
    Replace(&'a str, &'a Profile),
    Delete(&'a str),
}

fn checked_name(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > NAME_LIMIT || name.contains(char::is_control)
    {
        return Err(format!(
            "Choisis un nom de 1 à {NAME_LIMIT} caractères sur une seule ligne."
        ));
    }
    if matches!(trimmed.to_lowercase().as_str(), "patou" | "session") {
        return Err("Patou et Session sont réservés. Choisis un autre nom.".into());
    }
    Ok(trimmed)
}

impl Library {
    pub fn read(path: &Path) -> Result<Self, String> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("Lecture des profils impossible · {e}")),
        };
        let mut library: Self =
            serde_json::from_slice(&data).map_err(|e| format!("Profils.json illisible · {e}"))?;
        let mut seen = HashSet::new();
        for p in &library.profiles {
            p.validate()?;
            if checked_name(&p.name)? != p.name || !seen.insert(p.name.to_lowercase()) {
                return Err("Nom ambigu dans Profils.json. Vérifie le fichier.".into());
            }
        }
        library.sort();
        Ok(library)
    }

    fn sort(&mut self) {
        self.profiles.sort_by_cached_key(|p| p.name.to_lowercase());
    }

    pub fn names(&self) -> impl ExactSizeIterator<Item = &str> {
        self.profiles.iter().map(|p| p.name.as_str())
    }

    fn index(&self, name: &str) -> Option<usize> {
        let key = name.trim().to_lowercase();
        self.names().position(|s| s.to_lowercase() == key)
    }

    pub fn new_name<'a>(&self, name: &'a str) -> Result<&'a str, String> {
        let name = checked_name(name)?;
        if self.index(name).is_some() {
            return Err(
                "Ce profil existe déjà. Choisis un autre nom ou utilise « Remplacer ».".into(),
            );
        }
        Ok(name)
    }

    pub fn load(&self, name: &str) -> Result<Profile, String> {
        let i = self.index(name).ok_or("Profil introuvable.")?;
        Ok(self.profiles[i].clone().prepared())
    }

    // Recheck the file before acting on a list that may have been open for a while.
    // Neither a failed write nor a stale confirmation should modify the visible list.
    pub fn apply(&mut self, path: &Path, edit: Edit<'_>) -> Result<(), String> {
        let mut next = Self::read(path)?;
        if &next != self {
            return Err("La liste des profils a changé. Ferme puis rouvre Profils.".into());
        }
        let snapshot = |mix: &Profile, name: &str| -> Result<Profile, String> {
            mix.validate()?;
            let mut profile = mix.clone();
            profile.name = name.to_owned();
            profile.voice.enabled = false;
            Ok(profile)
        };
        match edit {
            Edit::Create(name, mix) => {
                let name = self.new_name(name)?;
                next.profiles.push(snapshot(mix, name)?);
                next.sort();
            }
            Edit::Replace(name, mix) => {
                let i = self.index(name).ok_or("Profil introuvable.")?;
                next.profiles[i] = snapshot(mix, &self.profiles[i].name)?;
            }
            Edit::Delete(name) => {
                let i = self.index(name).ok_or("Profil introuvable.")?;
                next.profiles.remove(i);
            }
        }
        next.write(path)
            .map_err(|e| format!("Profils non enregistrés · {e}"))?;
        *self = next;
        Ok(())
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        result
            .and_then(|_| fs::rename(&tmp, path))
            .inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            })
    }
}

#[cfg(test)]
#[path = "library/tests.rs"]
mod tests;
