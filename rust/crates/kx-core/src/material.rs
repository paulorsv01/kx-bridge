//! Filament material names: normalization, polymer families and the combined
//! RFID strings third-party tags carry (docs/rewrite/jobs.md §4).

/// Families a normalized name can start with. Longer names come first so
/// `PETG` is not read as `PET` and `PCTG` is not read as `PC`.
const FAMILIES: [&str; 13] =
    ["PETG", "PCTG", "HIPS", "BVOH", "PLA", "ABS", "ASA", "TPU", "PVA", "PPA", "PET", "PA", "PC"];

/// `PLA-Silk`, `silk pla` and `PLASILK` are all `PLA SILK`.
pub fn normalize(material: &str) -> String {
    let name = material.trim().to_uppercase().replace(['-', '_'], " ");
    let alias = match name.as_str() {
        "PLAPLUS" | "PLA PLUS" => "PLA+",
        "SILK PLA" | "PLASILK" => "PLA SILK",
        "MATTE PLA" | "PLAMATTE" => "PLA MATTE",
        "TPE" => "TPU",
        "PETG PLUS" => "PETG+",
        "PA6" | "PA12" | "PA66" => "PA",
        _ => return name,
    };
    alias.to_owned()
}

/// The base polymer: `PLA Matte` is `PLA`. An unknown material is its own family.
pub fn family(material: &str) -> String {
    let name = normalize(material);
    FAMILIES.iter().find(|f| name.starts_with(**f)).map_or(name, |f| (*f).to_owned())
}

/// A combined tag such as `GEEETECH PLA Bas` (upstream issue 101).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RfidMaterial {
    /// Spelled as in the profile library.
    pub vendor: String,
    pub family: String,
    /// The truncated variant (`bas` for Basic), lower case.
    pub variant: Vec<String>,
}

/// Splits a combined tag. `None` when the first word is not a known vendor,
/// so plain types such as `PLA Silk` are left alone.
pub fn parse_rfid<'a>(raw: &str, mut vendors: impl Iterator<Item = &'a str>) -> Option<RfidMaterial> {
    let mut words = raw.split_whitespace();
    let first = words.next()?;
    let kind = words.next()?;
    let vendor = vendors.find(|v| v.eq_ignore_ascii_case(first))?;
    Some(RfidMaterial {
        vendor: vendor.to_owned(),
        family: family(kind),
        variant: words.map(str::to_lowercase).collect(),
    })
}

/// Typical nozzle and bed temperatures of a family. The printer does not
/// report them per slot, and OrcaSlicer's `lane_data` wants them.
pub fn typical_temperatures(family: &str) -> (u16, u16) {
    match family {
        "PETG" => (230, 70),
        "ABS" => (240, 100),
        "ASA" => (250, 100),
        "TPU" => (220, 50),
        "PA" => (260, 90),
        "PC" => (270, 110),
        "HIPS" => (220, 100),
        "PVA" => (200, 60),
        _ => (210, 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_share_their_family() {
        for (material, expected) in [
            ("PLA", "PLA"),
            ("pla-silk", "PLA"),
            ("PLA Matte", "PLA"),
            ("PLAPLUS", "PLA"),
            ("PETG HF", "PETG"),
            ("PET-CF", "PET"),
            ("PCTG", "PCTG"),
            ("PA6", "PA"),
            ("TPE", "TPU"),
            ("Wood", "WOOD"),
        ] {
            assert_eq!(family(material), expected, "{material}");
        }
        assert_eq!(normalize("Silk PLA"), normalize("PLA-Silk"));
    }

    /// Upstream issue 101: the vendor prefix hid the polymer.
    #[test]
    fn rfid_tags_split_into_vendor_family_and_variant() {
        let vendors = ["Generic", "Geeetech"];
        let tag = parse_rfid("GEEETECH PLA Bas", vendors.into_iter()).unwrap();
        assert_eq!((tag.vendor.as_str(), tag.family.as_str()), ("Geeetech", "PLA"));
        assert_eq!(tag.variant, ["bas"]);
        assert_eq!(parse_rfid("PLA Silk", vendors.into_iter()), None);
        assert_eq!(parse_rfid("PLA", vendors.into_iter()), None);
    }
}
