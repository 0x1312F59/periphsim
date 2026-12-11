//! Built-in device profiles (the files in `profiles/`, embedded in the binary).

pub struct Preset {
    pub id: &'static str,
    pub toml: &'static str,
}

macro_rules! preset {
    ($id:literal) => {
        Preset { id: $id, toml: include_str!(concat!("../../../profiles/", $id, ".toml")) }
    };
}

pub const ALL: &[Preset] = &[
    preset!("rfid-uhf-tcp-client"),
    preset!("rfid-uhf-tcp-server"),
    preset!("scale-continuous"),
    preset!("scale-on-request"),
    preset!("barcode-tcp"),
    preset!("gps-nmea"),
    preset!("modbus-rtu-sensor"),
];

pub fn get(id: &str) -> Option<&'static Preset> {
    ALL.iter().find(|p| p.id == id)
}

impl Preset {
    pub fn profile(&self) -> crate::Profile {
        crate::Profile::from_toml(self.toml).expect("built-in preset is valid")
    }

    /// First comment line of the file, used as a one-line description.
    pub fn title(&self) -> &'static str {
        self.toml.lines().next().and_then(|l| l.strip_prefix("# ")).unwrap_or(self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn presets_load_and_render() {
        for p in ALL {
            let profile = crate::Profile::from_toml(p.toml).unwrap_or_else(|e| panic!("{}: {e}", p.id));
            let mut r = crate::Renderer::new(&profile).unwrap().with_seed(1);
            for name in profile.frames.keys() {
                let (bytes, _) =
                    r.render(name, &HashMap::new(), &HashMap::new()).unwrap_or_else(|e| panic!("{}: {e}", p.id));
                assert!(!bytes.is_empty());
            }
        }
    }
}
