//! Built-in device profiles (the files in `profiles/`, embedded in the binary).

pub struct Preset {
    pub id: &'static str,
    /// Short name for template lists.
    pub title: &'static str,
    pub toml: &'static str,
}

macro_rules! preset {
    ($id:literal, $title:literal) => {
        Preset { id: $id, title: $title, toml: include_str!(concat!("../../../profiles/", $id, ".toml")) }
    };
}

pub const ALL: &[Preset] = &[
    preset!("empty", "Empty device"),
    preset!("scale-continuous", "Weighing scale - continuous output (serial)"),
    preset!("scale-on-request", "Weighing scale - answers on request (serial)"),
    preset!("rfid-uhf-tcp-client", "RFID reader - sends tags to your server (TCP client)"),
    preset!("rfid-uhf-tcp-server", "RFID reader - your app connects to it (TCP server)"),
    preset!("barcode-tcp", "Barcode scanner (TCP server)"),
    preset!("modbus-rtu-sensor", "Modbus RTU sensor (serial)"),
    preset!("gps-nmea", "GPS receiver - NMEA sentences (UDP)"),
];

pub fn get(id: &str) -> Option<&'static Preset> {
    ALL.iter().find(|p| p.id == id)
}

impl Preset {
    pub fn profile(&self) -> crate::Profile {
        crate::Profile::from_toml(self.toml).expect("built-in preset is valid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The UI edits profiles as structs and saves them with `to_toml`: that must round-trip.
    #[test]
    fn presets_round_trip_through_toml() {
        for p in ALL {
            let profile = p.profile();
            let again = crate::Profile::from_toml(&profile.to_toml()).unwrap_or_else(|e| panic!("{}: {e}", p.id));
            assert_eq!(profile, again, "{}", p.id);
        }
    }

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
