use worldsim_core::ai::{
    Consideration, Curve, FactId, FactTable, Facts, NameError, Score, Utility,
};

struct Values(Vec<(FactId, f32)>);

impl Facts for Values {
    fn number(&self, fact: FactId) -> f32 {
        self.0.iter().find(|(f, _)| *f == fact).map_or(0.0, |v| v.1)
    }
}

fn two_facts() -> (FactId, FactId) {
    let mut table = FactTable::new();
    (table.declare("a").unwrap(), table.declare("b").unwrap())
}

fn linear(fact: FactId) -> Consideration {
    Consideration::new(fact, 0.0, 1.0, Curve::Linear)
}

#[test]
fn a_duplicate_name_is_an_error() {
    let mut table = FactTable::new();
    let first = table.declare("a").unwrap();
    assert_eq!(table.declare("a"), Err(NameError::Duplicate("a".into())));
    assert_eq!(table.get("a"), Some(first));
    assert_eq!(table.name(first), Some("a"));
}

#[test]
fn a_score_stays_between_0_and_1_and_is_never_nan() {
    for (input, expected) in [
        (-3.0, 0.0),
        (0.25, 0.25),
        (7.0, 1.0),
        (f32::NAN, 0.0),
        (f32::INFINITY, 0.0),
        (f32::NEG_INFINITY, 0.0),
    ] {
        assert_eq!(Score::new(input).get(), expected, "input {input}");
    }
}

#[test]
fn a_consideration_maps_its_range_and_bends_it() {
    let (a, _) = two_facts();
    let score = |from, to, curve, value| {
        Consideration::new(a, from, to, curve)
            .score(&Values(vec![(a, value)]))
            .get()
    };
    assert_eq!(score(10.0, 30.0, Curve::Linear, 15.0), 0.25);
    assert_eq!(score(30.0, 10.0, Curve::Linear, 15.0), 0.75);
    assert_eq!(score(0.0, 1.0, Curve::Squared, 0.5), 0.25);
    assert_eq!(score(0.0, 1.0, Curve::SquareRoot, 0.25), 0.5);
    assert_eq!(score(0.0, 1.0, Curve::Smooth, 0.25), 0.15625);
    assert_eq!(score(0.0, 1.0, Curve::Linear, f32::INFINITY), 0.0);
    assert_eq!(score(1.0, 0.0, Curve::Linear, f32::NAN), 0.0);
    assert_eq!(score(2.0, 2.0, Curve::Linear, 2.0), 0.0);
}

#[test]
fn a_utility_is_the_weight_times_the_geometric_mean() {
    let (a, b) = two_facts();
    let facts = Values(vec![(a, 0.25), (b, 1.0)]);
    let utility = |considerations| Utility::new(Score::new(0.8), considerations).score(&facts);

    assert_eq!(utility(vec![]).get(), 0.8);
    assert_eq!(utility(vec![linear(a)]).get(), 0.2);
    assert_eq!(utility(vec![linear(a), linear(a)]).get(), 0.2);
    assert_eq!(utility(vec![linear(a), linear(b)]).get(), 0.4);
}

#[test]
fn a_consideration_at_0_is_a_veto() {
    let (a, b) = two_facts();
    let facts = Values(vec![(a, 1.0), (b, 0.0)]);
    let utility = Utility::new(Score::ONE, vec![linear(a), linear(b)]);
    assert_eq!(utility.score(&facts), Score::ZERO);
}

#[test]
fn best_takes_the_highest_and_ties_go_to_the_first() {
    let (a, _) = two_facts();
    let utility = Utility::new(Score::ONE, vec![linear(a)]);
    let options =
        |values: &[f32]| -> Vec<Values> { values.iter().map(|v| Values(vec![(a, *v)])).collect() };
    assert_eq!(
        utility.best(&options(&[0.2, 0.7, 0.7])),
        Some((1, Score::new(0.7)))
    );
    assert_eq!(utility.best(&options(&[0.0, 0.0])), None);
    assert_eq!(utility.best(&options(&[])), None);
}
