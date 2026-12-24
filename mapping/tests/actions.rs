//! What the loader accepts and what it refuses. The names here are neutral (rule 1).

use std::{path::Path, time::Duration};

use worldsim_mapping::{ActionSheet, Offset, Phase};

const SHEET: &str = r#"
version = 3

[[interaction.take.phase]]
movement = "side"
give_up_after = 5

[[interaction.take.phase]]
action = "second"

[[interaction.take.phase]]
action = "first"

[action.second]
duration = 1.8
ends_at = [1.2, -0.5]
moments = { start = 0, middle = 0.6, end = 1.8 }

[action.first]
duration = 2
ends_at = [0, 0]
"#;

fn parse(text: &str) -> Result<ActionSheet, String> {
    ActionSheet::parse(Path::new("sheet.toml"), text).map_err(|error| error.to_string())
}

/// The mistakes of a sheet made of a version and `body`, without the file name.
/// None if the sheet is accepted.
fn mistakes(body: &str) -> Vec<String> {
    parse(&format!("version = 1\n{body}"))
        .err()
        .iter()
        .flat_map(|error| error.lines())
        .map(|line| line.strip_prefix("sheet.toml: ").unwrap_or(line).to_owned())
        .collect()
}

#[test]
fn a_valid_sheet_gives_back_what_it_says() {
    let sheet = parse(SHEET).expect("valid");
    assert_eq!(sheet.version().get(), 3);

    let first = sheet.action_id("first").expect("declared");
    let second = sheet.action_id("second").expect("declared");
    assert!(first < second, "IDs follow the names, not the file order");
    assert_eq!(sheet.action_id("third"), None);

    let action = sheet.action(second);
    assert_eq!(action.duration(), Duration::from_millis(1800));
    assert_eq!(action.ends_at(), Offset { x: 1.2, y: -0.5 });
    assert_eq!(action.moment("start"), Some(Duration::ZERO));
    assert_eq!(action.moment("middle"), Some(Duration::from_millis(600)));
    assert_eq!(action.moment("end"), Some(Duration::from_millis(1800)));
    assert_eq!(action.moment("never"), None);
    assert_eq!(sheet.action(first).duration(), Duration::from_secs(2));

    let interaction = sheet.interaction("take").expect("declared");
    assert_eq!(
        interaction.phases(),
        [
            Phase::Movement {
                to: "side".to_owned(),
                give_up_after: Duration::from_secs(5),
            },
            Phase::Action(second),
            Phase::Action(first),
        ]
    );
}

#[test]
fn an_unknown_field_is_refused_at_every_level() {
    let body = r#"
looks = 1
[action.a]
duration = 1.0
ends_at = [0.0, 0.0]
speed = 2
[interaction.i]
cost = 1
[[interaction.i.phase]]
movement = "side"
give_up_after = 1.0
speed = 2
[[interaction.i.phase]]
action = "a"
give_up_after = 1.0
"#;
    assert_eq!(
        mistakes(body),
        [
            "top level: unknown field `looks`: remove it, the fields here are `version`, `action` and `interaction`",
            "action.a: unknown field `speed`: remove it, the fields here are `duration`, `ends_at` and `moments`",
            "interaction.i: unknown field `cost`: remove it, the fields here are `phase`",
            "interaction.i.phase 1: unknown field `speed`: remove it, the fields here are `movement` and `give_up_after`",
            "interaction.i.phase 2: unknown field `give_up_after`: remove it, the fields here are `action`",
        ]
    );
}

#[test]
fn a_length_of_time_must_be_finite_and_above_zero() {
    for value in ["0", "0.0", "1e-12", "-1.5", "inf", "nan", "1e300"] {
        let action = format!("[action.a]\nduration = {value}\nends_at = [0, 0]");
        let phase = format!("[[interaction.i.phase]]\nmovement = \"m\"\ngive_up_after = {value}");
        for (body, entry, key) in [
            (action, "action.a", "duration"),
            (phase, "interaction.i.phase 1", "give_up_after"),
        ] {
            let found = mistakes(&body);
            let [only] = found.as_slice() else {
                panic!("{value}: {found:?}");
            };
            assert!(
                only.starts_with(&format!("{entry}: `{key}` is "))
                    && only.ends_with(": write a number of seconds above zero"),
                "{value}: {only}"
            );
        }
    }
}

#[test]
fn a_moment_outside_the_action_is_refused() {
    let body = "[action.a]\nduration = 1.5\nends_at = [0, 0]\n\
                moments = { early = -0.1, late = 1.6, never = nan }";
    assert_eq!(
        mistakes(body),
        [
            "action.a: `moments.early` is -0.1, outside the action: write a time from 0 to 1.5",
            "action.a: `moments.late` is 1.6, outside the action: write a time from 0 to 1.5",
            "action.a: `moments.never` is nan, outside the action: write a time from 0 to 1.5",
        ]
    );
}

#[test]
fn a_phase_must_name_a_known_action() {
    assert_eq!(
        mistakes("[[interaction.i.phase]]\naction = \"jump\""),
        [
            "interaction.i.phase 1: unknown action `jump`: add `[action.jump]` or name one that exists"
        ]
    );
}

#[test]
fn an_invalid_action_is_not_also_reported_as_unknown() {
    let body = "[action.a]\nduration = 0\nends_at = [0, 0]\n\
                [[interaction.i.phase]]\naction = \"a\"";
    assert_eq!(
        mistakes(body),
        ["action.a: `duration` is 0: write a number of seconds above zero"]
    );
}

#[test]
fn a_phase_is_one_kind_and_not_two() {
    let body = r#"
[[interaction.i.phase]]
movement = "side"
action = "a"
[[interaction.i.phase]]
give_up_after = 1.0
"#;
    assert_eq!(
        mistakes(body),
        [
            "interaction.i.phase 1: has both `movement` and `action`: split it into two phases",
            "interaction.i.phase 2: has neither `movement` nor `action`: give it one of them",
        ]
    );
}

#[test]
fn an_interaction_needs_a_phase() {
    for body in ["[interaction.i]", "[interaction.i]\nphase = []"] {
        assert_eq!(
            mistakes(body),
            ["interaction.i: has no phase: add at least one `[[interaction.i.phase]]`"],
            "{body}"
        );
    }
}

#[test]
fn a_missing_field_is_refused() {
    let body = "[action.a]\n[[interaction.i.phase]]\nmovement = \"side\"";
    assert_eq!(
        mistakes(body),
        [
            "action.a: `duration` is missing: add `duration = <seconds>`",
            "action.a: `ends_at` is missing: add `ends_at = [x, y]` in meters, `[0.0, 0.0]` if it ends where it starts",
            "interaction.i.phase 1: `give_up_after` is missing: add `give_up_after = <seconds>`",
        ]
    );
}

#[test]
fn a_value_of_the_wrong_shape_is_refused() {
    let body = r#"
[action]
a = 1
[action.b]
duration = "long"
ends_at = [1.0]
moments = 2
[action.c]
duration = 1.0
ends_at = [inf, 0.0]
[[interaction.i.phase]]
movement = 4
give_up_after = 1.0
"#;
    assert_eq!(
        mistakes(body),
        [
            "action.a: is not a table: write it as `[action.a…]`",
            "action.b: `duration` is \"long\": write a number",
            "action.b: `ends_at` is [1.0]: write two finite numbers of meters, `[x, y]`",
            "action.b: `moments` is not a table: write `{ name = seconds }`",
            "action.c: `ends_at` is [inf, 0.0]: write two finite numbers of meters, `[x, y]`",
            "interaction.i.phase 1: `movement` is 4: write a name between quotes",
        ]
    );
}

#[test]
fn the_version_is_required_and_above_zero() {
    assert_eq!(
        parse("").expect_err("no version"),
        "sheet.toml: top level: `version` is missing: add `version = 1` above the first table"
    );
    for value in ["0", "-1", "1.5", "\"2\""] {
        assert_eq!(
            parse(&format!("version = {value}")).expect_err("bad version"),
            format!("sheet.toml: top level: `version` is {value}: write a whole number, 1 or more")
        );
    }
}

#[test]
fn a_file_that_is_not_toml_or_cannot_be_read_is_named() {
    let syntax = parse("version = ").expect_err("not TOML");
    assert!(
        syntax.starts_with("sheet.toml: not valid TOML: "),
        "{syntax}"
    );
    assert!(syntax.contains("line 1"), "{syntax}");

    let missing = ActionSheet::load(Path::new("no/such/sheet.toml"))
        .expect_err("no file")
        .to_string();
    assert!(
        missing.starts_with("no/such/sheet.toml: cannot read the file: "),
        "{missing}"
    );
}
