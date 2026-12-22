use super::Input;
use crate::{database::sqlite, types::project::ProjectStep};
use rusqlite::{Connection, Result};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

impl Input {
    /// A blank name keeps the one already entered, if any.
    pub fn submit_name(&mut self) {
        if let Some(name) = self.take_input() {
            self.project.name = Some(name);
        }
    }

    /// A project without a name takes the directory's last folder as its name.
    pub fn submit_directory(&mut self) {
        if self.project.name.is_none() {
            self.project.name = Path::new(&self.input)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
        }
        if let Some(directory) = self.take_input() {
            self.project.directory = Some(directory);
        }
    }

    pub fn submit_project(&mut self, conn: &Connection) -> Result<String> {
        let id = sqlite::insert_project(conn, &self.project)?;
        self.project_step = ProjectStep::Name;
        self.project = Default::default();
        Ok(id)
    }

    /// Checks the directory exists and replaces it with its absolute path, so the
    /// saved project doesn't depend on where Trail was started (`.`, `~/...`).
    pub fn validate_path(&mut self) -> io::Result<()> {
        let directory = self.project.directory.as_deref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Please enter a directory.")
        })?;

        let abs_path = dunce::canonicalize(expand_home(directory)?)?;
        let attr = fs::metadata(&abs_path)?;

        if !attr.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The selected path is not a directory.",
            ));
        }

        self.project.directory = Some(abs_path.to_string_lossy().into_owned());
        Ok(())
    }

    /// Whether another project already uses this name, ignoring case.
    pub fn name_taken(&self, conn: &Connection) -> Result<bool> {
        let Some(name) = self.project.name.as_deref() else {
            return Ok(false);
        };
        Ok(sqlite::get_projects(conn)?
            .iter()
            .any(|project| project.name.eq_ignore_ascii_case(name)))
    }
}

/// Replaces a leading `~` or `~/` with the home directory.
pub(super) fn expand_home(directory: &str) -> io::Result<PathBuf> {
    if directory != "~" && !directory.starts_with("~/") {
        return Ok(PathBuf::from(directory));
    }
    let home = env::home_dir().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Could not determine your home directory.",
        )
    })?;
    Ok(if directory == "~" {
        home
    } else {
        home.join(&directory[2..])
    })
}
