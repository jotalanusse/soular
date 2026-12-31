use super::*;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the fixtures use the same single-precision coordinates as the replay"
)]
fn point(meters: [f64; 3]) -> (Option<bool>, Option<WorldPosition>) {
    let [x_units, y_units, z_units] = meters.map(|value| (value / METERS_PER_WORLD_UNIT) as f32);
    (
        Some(true),
        Some(WorldPosition {
            x_units,
            y_units,
            z_units,
        }),
    )
}

#[test]
fn mean_radius_uses_the_three_dimensional_centroid_of_the_living_group() {
    let origin = point([0.0; 3]);
    let above = point([0.0, 0.0, 100.0]);
    let distant = point([30.0, 0.0, 0.0]);
    let coincident = [
        origin,
        origin,
        (Some(false), distant.1),
        (Some(false), None),
    ];
    assert_eq!(score(coincident.into_iter()), Some(100_000_000));
    for (pair, expected) in [
        ([origin, above], 50_000_000),
        (
            [point([-5.0, 2.0, 1.0]), point([15.0, 2.0, 1.0])],
            91_790_048,
        ),
        ([origin, point([0.0, 256.0, 0.0])], 19_623_234),
    ] {
        assert!(score(pair.into_iter()).is_some_and(|value| value.abs_diff(expected) <= 3));
    }
    let triangle = score([origin, origin, distant].into_iter());
    assert!(triangle.is_some_and(|value| value.abs_diff(87_896_164) <= 3));
}

#[test]
fn unknown_life_or_missing_live_coordinates_leave_a_gap_instead_of_biasing_the_group() {
    let origin = point([0.0; 3]);
    assert_eq!(score([origin, (Some(false), origin.1)].into_iter()), None);
    for invalid in [(None, origin.1), (Some(true), None), point([f64::NAN; 3])] {
        assert_eq!(score([origin, origin, invalid].into_iter()), None);
    }
}
