//! Checks on Protobuf schemas, for the `world` messages and for the bodies that modules declare.

use std::{collections::BTreeMap, fmt};

use prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorSet};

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
pub fn breaks(released: &FileDescriptorSet, current: &FileDescriptorSet) -> Vec<Break> {
    let current = outline(current);
    outline(released)
        .into_iter()
        .filter_map(|(path, released)| {
            let current = current.get(&path);
            (current != Some(&released)).then(|| Break {
                path,
                released,
                current: current.cloned(),
            })
        })
        .collect()
}

/// The fields that would tell a module how the world is split (rule 6), as `package.Message.field`.
pub fn zone_fields(schema: &FileDescriptorSet) -> Vec<String> {
    let mut found = Vec::new();
    walk(schema, |path, item| {
        if let Item::Message(message) = item {
            found.extend(
                message
                    .field
                    .iter()
                    .filter(|field| field.name().split('_').any(|word| word.starts_with("zone")))
                    .map(|field| format!("{path}.{}", field.name())),
            );
        }
    });
    found
}

/// What each message, field, enum and value is, by its path.
fn outline(schema: &FileDescriptorSet) -> BTreeMap<String, String> {
    let mut outline = BTreeMap::new();
    walk(schema, |path, item| match item {
        Item::Message(message) => {
            outline.insert(path.to_owned(), "message".to_owned());
            for field in &message.field {
                let oneof = field
                    .oneof_index
                    .and_then(|index| message.oneof_decl.get(usize::try_from(index).ok()?))
                    .map_or("", |oneof| oneof.name());
                outline.insert(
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
                );
            }
        }
        Item::Enum(declaration) => {
            outline.insert(path.to_owned(), "enum".to_owned());
            for value in &declaration.value {
                outline.insert(
                    format!("{path}#{}", value.number()),
                    value.name().to_owned(),
                );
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
fn walk(schema: &FileDescriptorSet, mut visit: impl FnMut(&str, Item<'_>)) {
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
