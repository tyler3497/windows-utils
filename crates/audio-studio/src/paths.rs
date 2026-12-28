//! Audio Studio folders under `%APPDATA%\WindowsUtils\audio\`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::engine::{StudioError, StudioResult};

pub const LIBRARY_DB_FILE: &str = "audio-library.db";

/// Canonical Audio Studio directories.
#[derive(Debug, Clone)]
pub struct AudioPaths {
    pub root: PathBuf,
    pub originals: PathBuf,
    pub clips: PathBuf,
    pub imports: PathBuf,
    pub exports: PathBuf,
    pub library_db: PathBuf,
}

impl AudioPaths {
    pub fn new(root: impl AsRef<Path>) -> StudioResult<Self> {
        let root = root.as_ref().to_path_buf();
        let paths = Self {
            originals: root.join("originals"),
            clips: root.join("clips"),
            imports: root.join("imports"),
            exports: root.join("exports"),
            library_db: root.join(LIBRARY_DB_FILE),
            root,
        };
        paths.ensure()?;
        Ok(paths)
    }

    pub fn ensure(&self) -> StudioResult<()> {
        for dir in [
            &self.root,
            &self.originals,
            &self.clips,
            &self.imports,
            &self.exports,
        ] {
            fs::create_dir_all(dir).map_err(|err| {
                StudioError::Message(format!("could not create {}: {err}", dir.display()))
            })?;
        }
        Ok(())
    }
}
