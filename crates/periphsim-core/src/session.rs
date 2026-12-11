//! Loading profiles and sessions (a list of devices) from disk.
//!
//! A file is either a single profile, or a session:
//! ```toml
//! [[device]]
//! file = "scale.toml"        # relative to the session file
//! autostart = true
//!
//! [[device]]
//! text = '''
//! name = "inline device"
//! ...
//! '''
//! ```

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Profile};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SessionFile {
    #[serde(default)]
    pub device: Vec<SessionEntry>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub autostart: bool,
}

/// One device ready to be added to an engine.
#[derive(Debug, Clone)]
pub struct LoadedDevice {
    /// Original TOML text (comments preserved) for editing.
    pub text: String,
    pub profile: Profile,
    pub autostart: bool,
    pub path: Option<PathBuf>,
}

/// Loads a profile or a session file.
pub fn load(path: &Path) -> Result<Vec<LoadedDevice>, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
    let at = |e: Error| Error::new(format!("{}: {e}", path.display()));
    let doc: toml::Table = text.parse().map_err(|e| at(Error::new(format!("{e}"))))?;
    if !doc.contains_key("device") {
        let profile = Profile::load(path)?;
        return Ok(vec![LoadedDevice { text, profile, autostart: true, path: Some(path.to_path_buf()) }]);
    }
    let session: SessionFile = toml::from_str(&text).map_err(|e| at(Error::new(format!("{e}"))))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    for (i, entry) in session.device.into_iter().enumerate() {
        let dev = match (entry.file, entry.text) {
            (Some(f), None) => {
                let p = base.join(f);
                let profile = Profile::load(&p)?;
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                LoadedDevice { text, profile, autostart: entry.autostart, path: Some(p) }
            }
            (None, Some(text)) => {
                let mut profile = Profile::from_toml(&text).map_err(|e| at(Error::new(format!("device[{i}]: {e}"))))?;
                profile.base_dir = Some(base.to_path_buf());
                LoadedDevice { text, profile, autostart: entry.autostart, path: None }
            }
            _ => return Err(at(Error::new(format!("device[{i}]: set exactly one of `file` or `text`")))),
        };
        out.push(dev);
    }
    Ok(out)
}

/// Writes a session that embeds every device's TOML text.
pub fn save(path: &Path, devices: &[(String, bool)]) -> Result<(), Error> {
    let session = SessionFile {
        device: devices
            .iter()
            .map(|(text, autostart)| SessionEntry { file: None, text: Some(text.clone()), autostart: *autostart })
            .collect(),
    };
    let body = toml::to_string(&session).map_err(|e| Error::new(e.to_string()))?;
    let out = format!("# periphsim session: one [[device]] per simulated peripheral.\n\n{body}");
    std::fs::write(path, out).map_err(|e| Error::new(format!("{}: {e}", path.display())))
}
