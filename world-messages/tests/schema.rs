//! Rule 6: no zone in a `world` message. Rule 15: a released schema only gains fields. Rule 16: no rank in an
//! intention.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

use prost_types::FileDescriptorSet;
use worldsim_world_messages::schema::{breaks, zone_fields};

const SCHEMA: &str = "worldsim/world/v1/world.proto";

fn compile(root: &Path) -> FileDescriptorSet {
    protox::compile([SCHEMA], [root]).unwrap()
}

fn current() -> FileDescriptorSet {
    compile(&Path::new(env!("CARGO_MANIFEST_DIR")).join("proto"))
}

/// The schema with one piece of its text replaced.
fn changed(from: &str, to: &str) -> FileDescriptorSet {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("proto")
        .join(SCHEMA);
    let text = fs::read_to_string(source).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{from}");
    let mut hasher = DefaultHasher::new();
    (from, to).hash(&mut hasher);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{:x}", hasher.finish()));
    let copy = root.join(SCHEMA);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(copy, text.replace(from, to)).unwrap();
    compile(&root)
}

/// `released/` holds the schema of the last release. There is none before the first one: at each release, copy `proto/`
/// there.
#[test]
fn the_schema_keeps_what_was_released() {
    let released = Path::new(env!("CARGO_MANIFEST_DIR")).join("released");
    if released.exists() {
        assert_eq!(breaks(&compile(&released), &current()), []);
    }
}

#[test]
fn a_schema_can_gain_a_field_a_message_and_a_value() {
    for (from, to) in [
        ("bytes body = 3;", "bytes body = 3; uint64 later = 4;"),
        ("message Position {", "message Later {} message Position {"),
        (
            "ENDING_EXPIRED = 3;",
            "ENDING_EXPIRED = 3; ENDING_LATER = 4;",
        ),
    ] {
        assert_eq!(breaks(&current(), &changed(from, to)), [], "{to}");
    }
}

#[test]
fn a_schema_cannot_lose_or_change_anything() {
    let package = "worldsim.world.v1";
    for (from, to, path) in [
        ("bytes body = 3;", "", "Event#3"),
        ("bytes body = 3;", "reserved 3;", "Event#3"),
        ("bytes body = 3;", "bytes body = 4;", "Event#3"),
        ("bytes body = 3;", "string body = 3;", "Event#3"),
        ("bytes body = 3;", "bytes content = 3;", "Event#3"),
        ("bytes body = 3;", "repeated bytes body = 3;", "Event#3"),
        ("bytes body = 3;", "Outcome body = 3;", "Event#3"),
        (
            "optional uint64 character = 6;",
            "uint64 character = 6;",
            "Intention#6",
        ),
        ("ENDING_EXPIRED = 3;", "", "Ending#3"),
        ("ENDING_EXPIRED = 3;", "ENDING_LATE = 3;", "Ending#3"),
    ] {
        let found: Vec<String> = breaks(&current(), &changed(from, to))
            .into_iter()
            .map(|broken| broken.path)
            .collect();
        assert_eq!(found, [format!("{package}.{path}")], "{to}");
    }
    let found = breaks(
        &current(),
        &changed("message Outcome {", "message Result {"),
    );
    assert!(
        found
            .iter()
            .any(|broken| broken.path == format!("{package}.Outcome") && broken.current.is_none())
    );
}

#[test]
fn no_message_names_a_zone() {
    assert_eq!(zone_fields(&current()), [""; 0]);
    for field in ["zone", "zone_id", "from_zone", "zones"] {
        let leaky = changed(
            "bytes body = 3;",
            &format!("bytes body = 3; uint32 {field} = 4;"),
        );
        assert_eq!(
            zone_fields(&leaky),
            [format!("worldsim.world.v1.Event.{field}")]
        );
    }
}

#[test]
fn an_intention_has_no_rank() {
    let schema = current();
    let intention = schema.file[0]
        .message_type
        .iter()
        .find(|message| message.name() == "Intention")
        .unwrap();
    for field in &intention.field {
        for word in ["priority", "rank", "weight", "urgency"] {
            assert!(!field.name().contains(word), "{}", field.name());
        }
    }
}
