//! The bodies survive the trip, and one that makes no sense is refused.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use worldsim_world_messages::{
    CharacterId, Errand, Invalid, Position, Report, Sighting, Timestamp,
};

fn sighting() -> Sighting {
    Sighting {
        kind: 1,
        stance: 2,
        look: u16::MAX,
        position: Position::new(1.5, -2.0, 0.5).unwrap(),
        heading: -3.0,
        seen_at: Timestamp(1_798_000_000_000),
    }
}

#[test]
fn a_report_survives_the_trip() {
    for sighting in [None, Some(sighting())] {
        let report = Report {
            character: CharacterId(1 << 52),
            sighting,
        };
        assert_eq!(Report::decode(&report.encode()), Ok(report));
    }
}

#[test]
fn an_errand_survives_the_trip() {
    let errand = Errand {
        sighting: sighting(),
        radius: 30.0,
    };
    assert_eq!(Errand::decode(&errand.encode()), Ok(errand));
}

#[test]
fn a_body_that_makes_no_sense_is_refused() {
    let errand = |radius, heading| Errand {
        sighting: Sighting {
            heading,
            ..sighting()
        },
        radius,
    };
    for (body, field) in [
        (errand(f32::NAN, 0.0), "radius"),
        (errand(-1.0, 0.0), "radius"),
        (errand(1.0, f32::INFINITY), "heading"),
    ] {
        assert_eq!(Errand::decode(&body.encode()), Err(Invalid::Number(field)));
    }
    assert_eq!(Errand::decode(&[]), Err(Invalid::Missing("sighting")));
    // A look of 65,536: field 3, in a sighting, in field 2 of a report.
    let too_large = [0x12, 0x04, 0x18, 0x80, 0x80, 0x04];
    assert_eq!(Report::decode(&too_large), Err(Invalid::Number("look")));
}
