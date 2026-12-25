//! What the tags of OpenStreetMap mean here.

/// What a closed outline stands for.
#[derive(Clone, Copy)]
pub(super) enum Outline {
    Building { bottom: f64, top: f64 },
    Water,
}

/// The tags of one element.
pub(super) struct Tags<'a>(pub Vec<(&'a str, &'a str)>);

impl<'a> Tags<'a> {
    pub(super) fn get(&self, key: &str) -> Option<&'a str> {
        let (_, value) = self.0.iter().find(|(name, _)| *name == key)?;
        Some(*value)
    }

    pub(super) fn has(&self, key: &str, values: &[&str]) -> bool {
        self.get(key).is_some_and(|value| values.contains(&value))
    }

    /// A length, such as `12`, `12.5` or `12 m`. Contributors write 0 for one they do not know.
    pub(super) fn meters(&self, key: &str) -> Option<f64> {
        let value = self.get(key)?.trim_end_matches('m').trim_end();
        value
            .parse()
            .ok()
            .filter(|&meters| 0.0 < meters && meters < 1_000.0)
    }

    pub(super) fn outline(&self) -> Option<Outline> {
        if self.get("building").is_some_and(|value| value != "no") {
            return self.building();
        }
        let water = self.has("natural", &["water", "bay"])
            || self.has("waterway", &["riverbank"])
            || self.has("landuse", &["salt_pond", "reservoir"]);
        let covered = self.has("tunnel", &["yes", "culvert"]);
        (water && !covered).then_some(Outline::Water)
    }

    fn building(&self) -> Option<Outline> {
        const FLOOR: f64 = 3.0;
        /// Deep enough that the nearest way out of a building is never down.
        const FOUNDATIONS: f64 = -10.0;
        if self.has("location", &["underground"]) {
            return None;
        }
        let floors = |key| self.meters(key).map(|floors| floors * FLOOR);
        let open_below = self.has("building", &["roof", "carport"]);
        let bottom = self
            .meters("min_height")
            .or_else(|| floors("building:min_level"))
            .or(open_below.then_some(2.5))
            .unwrap_or(FOUNDATIONS);
        let top = self
            .meters("height")
            .or_else(|| floors("building:levels"))
            .unwrap_or(2.0 * FLOOR)
            .max(bottom.max(0.0) + 0.5);
        Some(Outline::Building { bottom, top })
    }

    pub(super) fn bridge_width(&self) -> Option<f64> {
        const LANE: f64 = 3.5;
        let highway = self.get("highway")?;
        self.get("bridge").filter(|&value| value != "no")?;
        let usual = match highway {
            "footway" | "path" | "cycleway" | "steps" | "pedestrian" | "bridleway" => 3.0,
            "service" | "track" => 4.0,
            "motorway" | "trunk" => 3.0 * LANE,
            _ => 2.0 * LANE,
        };
        Some(self.meters("width").unwrap_or(usual))
    }

    /// Whether one can go through a wall at this point.
    pub(super) fn is_opening(&self) -> bool {
        self.has("barrier", &["gate", "lift_gate", "swing_gate", "entrance"])
            || self.get("entrance").is_some()
    }
}
