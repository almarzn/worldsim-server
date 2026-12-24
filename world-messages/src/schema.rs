//! Checks on Protobuf schemas, for the `world` messages and for the bodies that modules declare.

use std::{collections::BTreeSet, error::Error, fmt};

use prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorSet};

/// A schema that the checks can read.
#[derive(Clone, Debug, PartialEq)]
pub struct Schema(FileDescriptorSet);

impl Schema {
    /// Refuses a file that is not proto3. In proto2, a default, a required field or an extension can break a reader too.
    pub fn new(files: FileDescriptorSet) -> Result<Self, NotProto3> {
        match files.file.iter().find(|file| file.syntax() != "proto3") {
            Some(file) => Err(NotProto3(file.name().to_owned())),
            None => Ok(Self(files)),
        }
    }
}

/// The name of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotProto3(pub String);

impl fmt::Display for NotProto3 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not proto3. Start it with `syntax = \"proto3\";`.",
            self.0
        )
    }
}

impl Error for NotProto3 {}

/// Something of a released schema that the new one lost or changed. A new type of event is the way out (rule 15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Break {
    /// `package.Message#field_number`, `package.Enum#value_number`, or the name of a message or an enum.
    pub path: String,
    pub released: String,
    /// `None` when it is gone.
    pub current: Option<String>,
}

impl fmt::Display for Break {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { path, released, .. } = self;
        match &self.current {
            Some(current) => write!(f, "`{path}` was `{released}` and is now `{current}`. ")?,
            None => write!(f, "`{path}`, `{released}`, is gone. ")?,
        }
        f.write_str("Rule 15: a released message can only gain fields. Declare a new type instead.")
    }
}

/// Every way `current` would break a reader of `released`.
pub fn breaks(released: &Schema, current: &Schema) -> Vec<Break> {
    let current = outline(current);
    outline(released)
        .into_iter()
        .filter(|part| !current.contains(part))
        .map(|(path, released)| Break {
            current: current
                .iter()
                .find(|(other, _)| *other == path)
                .map(|(_, current)| current.clone()),
            path,
            released,
        })
        .collect()
}

/// The fields that would tell a module how the world is split (rule 6), as `package.Message.field`. A field counts when
/// its name or its type contains "zone", so a time zone needs another name.
pub fn zone_fields(schema: &Schema) -> Vec<String> {
    let names_a_zone = |name: &str| name.to_ascii_lowercase().contains("zone");
    let mut found = Vec::new();
    walk(schema, |path, item| {
        if let Item::Message(message) = item {
            found.extend(
                message
                    .field
                    .iter()
                    .filter(|field| names_a_zone(field.name()) || names_a_zone(field.type_name()))
                    .map(|field| format!("{path}.{}", field.name())),
            );
        }
    });
    found
}

/// The path of each message, field, enum and value, with what it is. Two names of one enum value share a path.
fn outline(schema: &Schema) -> BTreeSet<(String, String)> {
    let mut outline = BTreeSet::new();
    walk(schema, |path, item| match item {
        Item::Message(message) => {
            outline.insert((path.to_owned(), "message".to_owned()));
            for field in &message.field {
                let oneof = field
                    .oneof_index
                    .and_then(|index| message.oneof_decl.get(usize::try_from(index).ok()?))
                    .map_or("", |oneof| oneof.name());
                outline.insert((
                    format!("{path}#{}", field.number()),
                    [
                        field.label().as_str_name(),
                        field.r#type().as_str_name(),
                        field.type_name(),
                        oneof,
                        field.name(),
                    ]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
                ));
            }
        }
        Item::Enum(declaration) => {
            outline.insert((path.to_owned(), "enum".to_owned()));
            for value in &declaration.value {
                outline.insert((
                    format!("{path}#{}", value.number()),
                    value.name().to_owned(),
                ));
            }
        }
    });
    outline
}

enum Item<'a> {
    Message(&'a DescriptorProto),
    Enum(&'a EnumDescriptorProto),
}

/// Visits every message and enum, nested ones included, with its full name.
fn walk(Schema(schema): &Schema, mut visit: impl FnMut(&str, Item<'_>)) {
    for file in &schema.file {
        let package = file.package();
        for declaration in &file.enum_type {
            visit(&join(package, declaration.name()), Item::Enum(declaration));
        }
        let mut messages: Vec<(String, &DescriptorProto)> = file
            .message_type
            .iter()
            .map(|message| (join(package, message.name()), message))
            .collect();
        while let Some((path, message)) = messages.pop() {
            for declaration in &message.enum_type {
                visit(&join(&path, declaration.name()), Item::Enum(declaration));
            }
            messages.extend(
                message
                    .nested_type
                    .iter()
                    .map(|nested| (join(&path, nested.name()), nested)),
            );
            visit(&path, Item::Message(message));
        }
    }
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}.{name}")
    }
}
