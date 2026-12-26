//! What the tags of OpenStreetMap mean here.

/// What a closed outline stands for.
#[derive(Clone, Copy)]
pub(super) enum Outline {
    Building { bottom: f64, top: f64 },
    Water,
}

/// A street that cars take.
#[derive(Clone, Copy)]
pub(super) struct Street {
    pub direction: Direction,
    /// Meters per second.
    pub speed: f32,
}

/// Which way cars go along the nodes of a street.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Both,
    Forward,
    Backward,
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

    /// `None` for what cars do not take: footways, service ways, private streets and tunnels.
    pub(super) fn street(&self) -> Option<Street> {
        let highway = self.get("highway")?;
        // Kilometers per hour.
        let usual = match highway {
            "living_street" => 20.0,
            "residential" => 30.0,
            "primary" => 70.0,
            "trunk" => 90.0,
            "motorway" => 130.0,
            "unclassified" | "tertiary" | "secondary" | "motorway_link" | "trunk_link"
            | "primary_link" | "secondary_link" | "tertiary_link" => 50.0,
            _ => return None,
        };
        // The tag that is most about cars has the last word.
        let allowed = ["motorcar", "motor_vehicle", "vehicle", "access"]
            .into_iter()
            .find_map(|key| self.get(key));
        let tunnel = self.get("tunnel").is_some_and(|value| value != "no");
        if matches!(allowed, Some("private" | "no")) || tunnel || self.has("area", &["yes"]) {
            return None;
        }
        let one_way = matches!(highway, "motorway" | "motorway_link")
            || self.has("junction", &["roundabout", "circular"]);
        let direction = match self.get("oneway") {
            Some("yes" | "1" | "true") => Direction::Forward,
            Some("-1" | "reverse") => Direction::Backward,
            Some("no" | "0" | "false") => Direction::Both,
            _ if one_way => Direction::Forward,
            _ => Direction::Both,
        };
        Some(Street {
            direction,
            speed: self.limit().unwrap_or(usual) / 3.6,
        })
    }

    /// The speed limit in kilometers per hour, from `50`, `FR:50` or `30 mph`.
    fn limit(&self) -> Option<f32> {
        let value = self.get("maxspeed")?;
        let value = value.rsplit(':').next()?;
        let (number, unit) = match value.strip_suffix("mph") {
            Some(miles) => (miles, 1.609),
            None => (value, 1.0),
        };
        let limit = number.trim().parse::<f32>().ok()? * unit;
        (limit > 0.0 && limit <= 300.0).then_some(limit)
    }

    /// Whether one can go through a wall at this point.
    pub(super) fn is_opening(&self) -> bool {
        self.has("barrier", &["gate", "lift_gate", "swing_gate", "entrance"])
            || self.get("entrance").is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, Tags};

    fn kilometers_per_hour(tags: &[(&str, &str)]) -> Option<f32> {
        let street = Tags([&[("highway", "primary")], tags].concat()).street()?;
        Some((street.speed * 3.6).round())
    }

    #[test]
    fn a_street_shut_to_cars_is_left_out() {
        for key in ["access", "vehicle", "motor_vehicle", "motorcar"] {
            assert_eq!(kilometers_per_hour(&[(key, "no")]), None, "{key}");
            assert_eq!(kilometers_per_hour(&[(key, "private")]), None, "{key}");
        }
        let cars_only = [("access", "no"), ("motor_vehicle", "yes")];
        assert_eq!(kilometers_per_hour(&cars_only), Some(70.0));
        let no_cars = [("motor_vehicle", "yes"), ("motorcar", "no")];
        assert_eq!(kilometers_per_hour(&no_cars), None);
    }

    #[test]
    fn a_speed_limit_is_read_with_its_country_and_its_unit() {
        let limit = |value| kilometers_per_hour(&[("maxspeed", value)]);
        assert_eq!(limit("50"), Some(50.0));
        assert_eq!(limit("FR:50"), Some(50.0));
        assert_eq!(limit("20 mph"), Some(32.0));
        for unknown in ["signals", "FR:urban", "-5", "NaN"] {
            assert_eq!(limit(unknown), Some(70.0), "{unknown}");
        }
    }

    #[test]
    fn a_roundabout_goes_one_way() {
        let tags = Tags(vec![("highway", "primary"), ("junction", "roundabout")]);
        assert!(
            tags.street()
                .is_some_and(|street| street.direction == Direction::Forward)
        );
    }
}
