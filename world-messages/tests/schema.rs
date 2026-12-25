//! Rule 6: no zone in a `world` message. Rule 15: a released schema only gains fields. Rule 16: no rank in an
//! intention.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use prost_types::FileDescriptorSet;
use worldsim_world_messages::schema::{Break, NotProto3, Schema, breaks, zone_fields};

const SCHEMA: &str = "worldsim/world/v1/world.proto";

fn files(root: &Path) -> FileDescriptorSet {
    protox::compile([SCHEMA], [root]).unwrap()
}

fn compile(root: &Path) -> Schema {
    Schema::new(files(root)).unwrap()
}

fn current_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("proto")
}

fn current() -> Schema {
    compile(&current_root())
}

/// The schema with one piece of its text replaced.
fn changed(from: &str, to: &str) -> Schema {
    let text = fs::read_to_string(current_root().join(SCHEMA)).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{from}");
    compile(&folder_with(&text.replace(from, to)))
}

fn folder_with(text: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{:x}", hasher.finish()));
    let copy = root.join(SCHEMA);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(copy, text).unwrap();
    root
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
fn an_enum_keeps_every_name_of_a_value() {
    let with = |values: &str| {
        let text = format!("syntax = \"proto3\"; enum E {{ {values} }}");
        compile(&folder_with(&text))
    };
    let released = with("option allow_alias = true; Z = 0; A = 1; B = 1;");
    for (kept, gone) in [("A", "B"), ("B", "A")] {
        assert_eq!(
            breaks(&released, &with(&format!("Z = 0; {kept} = 1;"))),
            [Break {
                path: "E#1".to_owned(),
                released: gone.to_owned(),
                current: Some(kept.to_owned()),
            }]
        );
    }
    let gained = with("option allow_alias = true; Z = 0; A = 1; B = 1; C = 1;");
    assert_eq!(breaks(&released, &gained), []);
}

/// A change of default, a new required field or a lost extension breaks a reader, and only proto2 has them.
#[test]
fn only_proto3_is_checked() {
    for syntax in ["", "syntax = \"proto2\";"] {
        let text = format!("{syntax} message A {{ optional uint32 x = 1 [default = 5]; }}");
        assert_eq!(
            Schema::new(files(&folder_with(&text))),
            Err(NotProto3(SCHEMA.to_owned()))
        );
    }
}

#[test]
fn no_message_names_a_zone() {
    assert_eq!(zone_fields(&current()), [""; 0]);
    let leaks = |field_type: &str, field: &str| {
        zone_fields(&changed(
            "message Outcome {",
            &format!("message ZoneId {{}} message Outcome {{ {field_type} {field} = 4;"),
        ))
    };
    for field in [
        "zone",
        "zone_id",
        "from_zone",
        "zones",
        "zoneId",
        "fromZone",
        "subzone",
        "ZONE",
    ] {
        assert_eq!(
            leaks("uint32", field),
            [format!("worldsim.world.v1.Outcome.{field}")]
        );
    }
    assert_eq!(
        leaks("ZoneId", "owner"),
        ["worldsim.world.v1.Outcome.owner"]
    );
    assert_eq!(
        leaks("map<uint32, ZoneId>", "owners"),
        ["worldsim.world.v1.Outcome.OwnersEntry.value"]
    );
}

#[test]
fn an_intention_has_no_rank() {
    let schema = files(&current_root());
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
