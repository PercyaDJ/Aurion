//! Aurion Studio, on the photographer's computer (Windows or Linux): cleans
//! the RAW files of a night, then sends them to the NAS where labo-photo
//! finds them. A page in the browser, served to this computer only.

pub mod job;
pub mod nas;
pub mod nights;
pub mod picture;
pub mod server;
pub mod volumes;

use std::path::{Path, PathBuf};

/// What is kept from one time to the next.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder of the NAS that holds the years.
    pub nas: Option<PathBuf>,
    /// 0 to 100.
    pub force: u8,
    /// Lens of the HQ Camera, whose photos do not say it (mm).
    pub focal_mm: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { nas: None, force: 85, focal_mm: 2.7 }
    }
}

impl Settings {
    pub fn load(file: &Path) -> Self {
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        let part = file.with_extension("part");
        std::fs::write(&part, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(part, file)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.force > 100 || !(1.0..=400.0).contains(&self.focal_mm) {
            return Err("Réglage hors limites.".into());
        }
        Ok(())
    }
}

/// Folders of the user on this computer.
#[derive(Debug, Clone)]
pub struct Home {
    pub settings: PathBuf,
    /// Clean photos waiting for the NAS, or kept here when there is none.
    pub results: PathBuf,
}

impl Home {
    pub fn of_user() -> Self {
        let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("USERPROFILE").or_else(|| var("HOME")).unwrap_or_else(std::env::temp_dir);
        let config = var("APPDATA").or_else(|| var("XDG_CONFIG_HOME")).unwrap_or_else(|| home.join(".config"));
        let pictures = ["Images", "Pictures"].iter().map(|d| home.join(d)).find(|d| d.is_dir()).unwrap_or_else(|| home.clone());
        Self { settings: config.join("Aurion Studio/reglages.json"), results: pictures.join("Aurion Studio") }
    }
}
