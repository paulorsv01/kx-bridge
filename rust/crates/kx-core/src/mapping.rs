//! Which slot prints which paint (docs/rewrite/jobs.md §4), and the
//! positional `ams_box_mapping` the printer takes (protocol.md §8.4).

use std::collections::BTreeMap;

use kx_types::{
    ColorHex, FilamentSlot, MaterialRequest, Paint, SlotMapping, SlotMappingEntry, SlotMappingStatus, SlotResolution,
    SlotStatus, Timestamp,
};
use palette::color_difference::Ciede2000;
use palette::{IntoColor, Lab, Srgb};

use crate::material;
use crate::ports::AmsBoxMapping;

/// A colour this close to the request is "that colour".
const MAX_DELTA_E: f64 = 20.0;
/// The runner-up must be at least this much further away.
const MIN_LEAD: f64 = 10.0;

/// CIEDE2000 distance between two sRGB colours.
pub fn delta_e(a: ColorHex, b: ColorHex) -> f64 {
    let lab = |c: ColorHex| -> Lab<palette::white_point::D65, f64> {
        let [r, g, b] = c.rgb();
        Srgb::new(r, g, b).into_format::<f64>().into_linear().into_color()
    };
    lab(a).difference(lab(b))
}

/// Resolves requests by material and colour. A request without a
/// `paint_index` is for paint 0.
pub fn resolve(requests: &[MaterialRequest], slots: &[FilamentSlot], observed_at: Option<Timestamp>) -> SlotMapping {
    let entries = requests.iter().map(|request| resolve_one(request, slots)).collect();
    from_entries(entries, observed_at)
}

/// Resolves an OrcaSlicer upload: used paint N prints from slot N. The user
/// already chose the slot in Orca, so only the material family is checked.
pub fn resolve_positional(paints: &[Paint], slots: &[FilamentSlot], observed_at: Option<Timestamp>) -> SlotMapping {
    let entries = paints
        .iter()
        .filter(|p| p.used)
        .map(|paint| {
            let slot = slots
                .iter()
                .find(|s| u32::from(s.index) == paint.paint_index)
                .filter(|s| fits(s, paint.material.as_deref()))
                .map(|s| s.index);
            SlotMappingEntry {
                paint_index: paint.paint_index,
                requested: request_for(paint),
                slot_index: slot,
                resolution: slot.map(|_| SlotResolution::Positional),
                delta_e: None,
                candidates: slot.into_iter().collect(),
            }
        })
        .collect();
    from_entries(entries, observed_at)
}

/// The request a paint declared in a file stands for.
pub fn request_for(paint: &Paint) -> MaterialRequest {
    MaterialRequest {
        paint_index: Some(paint.paint_index),
        material: paint.material.clone().unwrap_or_else(|| "PLA".to_owned()),
        color: paint.color,
        slot_index: None,
    }
}

/// The slot is loaded with `material`'s family (any family when unknown).
pub fn fits(slot: &FilamentSlot, material: Option<&str>) -> bool {
    slot.status == SlotStatus::Loaded
        && material.is_none_or(|m| slot.material_family.as_deref() == Some(material::family(m).as_str()))
}

fn from_entries(entries: Vec<SlotMappingEntry>, observed_at: Option<Timestamp>) -> SlotMapping {
    let status = if entries.iter().all(|e| e.slot_index.is_some()) {
        SlotMappingStatus::Resolved
    } else if entries.iter().any(|e| e.slot_index.is_none() && !is_ambiguous(e)) {
        SlotMappingStatus::Unsatisfiable
    } else {
        SlotMappingStatus::Ambiguous
    };
    SlotMapping { status, entries, resolved_against: observed_at }
}

/// Unresolved with something that fits. A colour that is not loaded lists its
/// closest slot too, but at a distance nobody would call that colour.
fn is_ambiguous(entry: &SlotMappingEntry) -> bool {
    !entry.candidates.is_empty()
        && entry.delta_e.is_none_or(|d| d <= MAX_DELTA_E)
        && entry.requested.slot_index.is_none()
}

fn resolve_one(request: &MaterialRequest, slots: &[FilamentSlot]) -> SlotMappingEntry {
    let mut entry = SlotMappingEntry {
        paint_index: request.paint_index.unwrap_or(0),
        requested: request.clone(),
        slot_index: None,
        resolution: None,
        delta_e: None,
        candidates: Vec::new(),
    };
    let family: Vec<&FilamentSlot> = slots.iter().filter(|s| fits(s, Some(&request.material))).collect();

    if let Some(wanted) = request.slot_index {
        entry.candidates = family.iter().map(|s| s.index).collect();
        if let Some(slot) = family.iter().find(|s| s.index == wanted) {
            entry.slot_index = Some(wanted);
            entry.resolution = Some(SlotResolution::Explicit);
            entry.delta_e = request.color.zip(slot.color).map(|(a, b)| delta_e(a, b));
        }
        return entry;
    }

    // A named variant ("PLA Matte") prefers its exact match; the rest of the
    // family stays as a fallback.
    let wanted = material::normalize(&request.material);
    let names_variant = wanted != material::family(&request.material);
    let (exact, other): (Vec<_>, Vec<_>) = family
        .into_iter()
        .partition(|s| names_variant && s.material.as_deref().is_some_and(|m| material::normalize(m) == wanted));
    let groups = if exact.is_empty() { vec![other] } else { vec![exact, other] };

    let mut first_miss = None;
    for (rank, group) in groups.iter().enumerate() {
        let mut ranked: Vec<(u8, Option<f64>)> = group
            .iter()
            .map(|s| (s.index, request.color.map(|c| s.color.map_or(f64::INFINITY, |slot| delta_e(c, slot)))))
            .collect();
        ranked.sort_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0)));
        entry.candidates.extend(ranked.iter().map(|(index, _)| *index));
        let Some(&(best, distance)) = ranked.first() else { continue };
        let clear_winner = match (distance, ranked.get(1)) {
            (None, None) => Some(SlotResolution::OnlyMatch),
            (None, Some(_)) => None,
            (Some(d), _) if d > MAX_DELTA_E => {
                first_miss = first_miss.or(Some(d).filter(|d| d.is_finite()));
                // The variant is loaded in another colour; another variant may fit.
                if rank + 1 < groups.len() {
                    continue;
                }
                None
            }
            (Some(d), Some((_, second))) if second.unwrap_or(0.0) < d + MIN_LEAD => None,
            (Some(_), _) => Some(SlotResolution::BestColor),
        };
        entry.delta_e = distance.filter(|d| d.is_finite());
        if clear_winner.is_some() {
            entry.slot_index = Some(best);
            entry.resolution = clear_winner;
        }
        for lower in &groups[rank + 1..] {
            entry.candidates.extend(lower.iter().map(|s| s.index));
        }
        return entry;
    }
    entry.delta_e = entry.delta_e.or(first_miss);
    entry
}

/// The positional list of protocol.md §8.4 rules 3-6: entry N is tool TN, up
/// to the highest used one. A tool the G-code skips points at a loaded slot,
/// because the printer refuses an entry with an empty tray even for a tool it
/// never calls.
pub fn ams_box_mapping(assigned: &BTreeMap<u32, u8>, paints: &[Paint], slots: &[FilamentSlot]) -> Vec<AmsBoxMapping> {
    let Some((&last, &fallback)) = assigned.last_key_value() else { return Vec::new() };
    (0..=last)
        .filter_map(|paint_index| {
            let slot_index = assigned.get(&paint_index).copied().unwrap_or(fallback);
            let slot = slots.iter().find(|s| s.index == slot_index)?;
            let paint_color = paints
                .iter()
                .find(|p| p.paint_index == paint_index && assigned.contains_key(&paint_index))
                .and_then(|p| p.color);
            Some(AmsBoxMapping {
                paint_index,
                ams_index: u32::from(slot_index),
                paint_color: rgba(paint_color),
                ams_color: rgba(slot.color),
                material_type: slot.material.clone().unwrap_or_else(|| "PLA".to_owned()),
            })
        })
        .collect()
}

fn rgba(color: Option<ColorHex>) -> [u8; 4] {
    let [r, g, b] = color.map_or([255; 3], ColorHex::rgb);
    [r, g, b, 255]
}

#[cfg(test)]
pub(crate) mod tests {
    use kx_types::SlotActivity;
    use pretty_assertions::assert_eq;

    use super::*;

    pub(crate) fn slot(index: u8, material: &str, color: &str) -> FilamentSlot {
        FilamentSlot {
            index,
            status: SlotStatus::Loaded,
            raw_status: Some(5),
            material: Some(material.to_owned()),
            material_family: Some(material::family(material)),
            color: Some(ColorHex::parse(color).unwrap()),
            sku: None,
            remaining_percent: None,
            spool_weight_g: None,
            profile: None,
            activity: SlotActivity::Idle,
            is_active: false,
        }
    }

    fn live() -> Vec<FilamentSlot> {
        ["#75787B", "#FF7F32", "#9EA6B4", "#212721"]
            .iter()
            .enumerate()
            .map(|(i, color)| slot(i as u8, "PLA", color))
            .collect()
    }

    fn ask(material: &str, color: Option<&str>) -> MaterialRequest {
        MaterialRequest {
            paint_index: None,
            material: material.to_owned(),
            color: color.map(|c| ColorHex::parse(c).unwrap()),
            slot_index: None,
        }
    }

    fn one(request: &MaterialRequest, slots: &[FilamentSlot]) -> (SlotMappingStatus, SlotMappingEntry) {
        let mut mapping = resolve(std::slice::from_ref(request), slots, None);
        (mapping.status, mapping.entries.remove(0))
    }

    /// Scope item 33: the table of jobs.md §4 against the live slot colours.
    #[test]
    fn colours_resolve_as_the_contract_table_says() {
        for (color, distance, slot) in
            [("#000000", 10.9, Some(3)), ("#FFA500", 16.4, Some(1)), ("#808080", 3.9, Some(0)), ("#FFFFFF", 22.4, None)]
        {
            let (status, entry) = one(&ask("PLA", Some(color)), &live());
            assert_eq!(entry.slot_index, slot, "{color}");
            assert!((entry.delta_e.unwrap() - distance).abs() < 0.1, "{color}: {:?}", entry.delta_e);
            if slot.is_none() {
                assert_eq!(status, SlotMappingStatus::Unsatisfiable);
                assert_eq!(entry.candidates[0], 2, "the closest slot is offered first");
            } else {
                assert_eq!(entry.resolution, Some(SlotResolution::BestColor));
            }
        }
    }

    #[test]
    fn materials_without_a_colour_need_a_single_match() {
        let (status, entry) = one(&ask("PLA", None), &live());
        assert_eq!((status, entry.slot_index), (SlotMappingStatus::Ambiguous, None));
        assert_eq!(entry.candidates, [0, 1, 2, 3]);

        let mut slots = live();
        slots[1] = slot(1, "PETG", "#FF7F32");
        let (status, entry) = one(&ask("petg", None), &slots);
        assert_eq!((status, entry.resolution), (SlotMappingStatus::Resolved, Some(SlotResolution::OnlyMatch)));
        let (status, entry) = one(&ask("TPU", None), &slots);
        assert_eq!((status, entry.candidates), (SlotMappingStatus::Unsatisfiable, vec![]));
    }

    #[test]
    fn a_named_variant_wins_over_its_family() {
        let slots = [slot(0, "PLA", "#212721"), slot(1, "PLA Matte", "#202020"), slot(2, "PLA Matte", "#FFFFFF")];
        let (_, entry) = one(&ask("PLA Matte", Some("#212121")), &slots);
        assert_eq!(entry.slot_index, Some(1), "the same black in plain PLA does not make it ambiguous");
        assert_eq!(entry.candidates, [1, 2, 0]);
        let (_, entry) = one(&ask("PLA Silk", Some("#212121")), &slots[..1]);
        assert_eq!(entry.slot_index, Some(0), "the family is the fallback");
    }

    #[test]
    fn similar_colours_and_wrong_explicit_slots_stay_open() {
        let slots = [slot(0, "PLA", "#75787B"), slot(1, "PLA", "#7A7D80")];
        assert_eq!(one(&ask("PLA", Some("#787878")), &slots).0, SlotMappingStatus::Ambiguous);
        let explicit = |slot| MaterialRequest { slot_index: Some(slot), ..ask("PLA", None) };
        assert_eq!(one(&explicit(1), &slots).1.resolution, Some(SlotResolution::Explicit));
        assert_eq!(one(&explicit(3), &slots).0, SlotMappingStatus::Unsatisfiable);
    }

    fn paint(paint_index: u32, material: &str, used: bool) -> Paint {
        Paint { paint_index, material: Some(material.to_owned()), color: None, used, grams: None }
    }

    /// Scope item 37a: the slot was chosen in Orca, so two similar spools are
    /// no reason to refuse; an empty slot or another material is.
    #[test]
    fn orca_uploads_map_by_position() {
        let mut slots = vec![slot(0, "PLA", "#75787B"), slot(1, "PLA", "#7A7D80")];
        let paints = [paint(0, "PLA", false), paint(1, "PLA", true)];
        let mapping = resolve_positional(&paints, &slots, None);
        assert_eq!(mapping.status, SlotMappingStatus::Resolved);
        assert_eq!(mapping.entries.len(), 1);
        assert_eq!(mapping.entries[0].slot_index, Some(1));

        assert_eq!(
            resolve_positional(&[paint(1, "PETG", true)], &slots, None).status,
            SlotMappingStatus::Unsatisfiable
        );
        slots[1].status = SlotStatus::Empty;
        assert_eq!(resolve_positional(&paints, &slots, None).status, SlotMappingStatus::Unsatisfiable);
    }

    /// Scope item 37: printing T3 with slot 2 empty used to be refused by the
    /// printer because the gap pointed at the empty tray.
    #[test]
    fn gaps_point_at_a_loaded_slot_and_colours_are_live() {
        let mut slots = live();
        slots[2].status = SlotStatus::Empty;
        let paints = [Paint { color: Some(ColorHex::parse("#EFF0F1").unwrap()), ..paint(3, "PLA", true) }];
        let mapping = ams_box_mapping(&BTreeMap::from([(3, 3)]), &paints, &slots);
        assert_eq!(mapping.iter().map(|m| m.paint_index).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert!(mapping.iter().all(|m| m.ams_index == 3));
        assert_eq!(mapping[3].paint_color, [0xEF, 0xF0, 0xF1, 255]);
        assert_eq!(mapping[3].ams_color, [0x21, 0x27, 0x21, 255]);

        let assigned = ams_box_mapping(&BTreeMap::from([(0, 2), (1, 0)]), &[], &live());
        assert_eq!(assigned.iter().map(|m| m.ams_index).collect::<Vec<_>>(), [2, 0]);
    }
}
