//! Nobody goes faster than their entity can.

use worldsim_core::Wish;

#[test]
fn a_wish_is_never_longer_than_one() {
    let numbers = [
        0.0,
        -0.0,
        0.3,
        -0.7,
        1.0,
        -1.0,
        5.0,
        1e-30,
        1e20,
        f32::MAX,
        f32::MIN,
    ];
    for east in numbers {
        for north in numbers {
            let wish = Wish::new(east, north);
            let length = wish.map(|wish| wish.east().hypot(wish.north()));
            assert!(
                length.is_some_and(|length| length <= 1.0 + 1e-6),
                "{east} {north} gives {length:?}"
            );
        }
    }
}

#[test]
fn a_long_wish_keeps_its_direction() {
    assert_eq!(Wish::new(0.0, -9.0), Wish::new(0.0, -1.0));
    let wish = Wish::new(30.0, 40.0);
    assert!(wish.is_some_and(|w| (w.east() - 0.6).abs() < 1e-6 && (w.north() - 0.8).abs() < 1e-6));
}

#[test]
fn a_short_wish_stays_as_it_is() {
    let wish = Wish::new(0.25, -0.5);
    assert_eq!(wish.map(|w| (w.east(), w.north())), Some((0.25, -0.5)));
}

#[test]
fn a_wish_that_is_not_a_number_is_refused() {
    for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(Wish::new(odd, 0.0), None);
        assert_eq!(Wish::new(0.0, odd), None);
    }
}
