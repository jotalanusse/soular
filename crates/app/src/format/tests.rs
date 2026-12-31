use super::*;

#[test]
fn scaled_counts_round_at_the_display_step_and_keep_grouping() {
    for (value, step, expected) in [
        (0, 10, "0"),
        (-4, 10, "0"),
        (5, 10, "0.01"),
        (-55, 10, "-0.06"),
        (1_200, 10, "1.2"),
        (999_995, 10, "1,000"),
        (1_300_003, 10, "1,300"),
        (1_300_015, 10, "1,300.02"),
        (2_399_499, 1_000, "2,399"),
        (2_399_500, 1_000, "2,400"),
        (-2_399_500, 1_000, "-2,400"),
        (i64::MIN, 1_000, "-9,223,372,036,854,776"),
    ] {
        assert_eq!(
            ScaledCount {
                value,
                scale: 1_000,
                step
            }
            .to_string(),
            expected
        );
    }
}

#[test]
fn counts_group_thousands() {
    for (value, expected) in [
        (0, "0"),
        (1, "1"),
        (999, "999"),
        (1_000, "1,000"),
        (999_949, "999,949"),
        (999_950, "999,950"),
        (1_000_000, "1,000,000"),
        (1_000_000_000, "1,000,000,000"),
        (1_000_000_000_000, "1,000,000,000,000"),
        (u64::MAX, "18,446,744,073,709,551,615"),
    ] {
        assert_eq!(Count(value).to_string(), expected);
    }
}

#[test]
fn compact_values_choose_their_suffix_after_rounding() {
    for (value, decimals, expected) in [
        (0, 1, "0"),
        (1, 1, "1"),
        (999, 1, "999"),
        (1_000, 1, "1k"),
        (39_456, 0, "39k"),
        (39_456, 1, "39.5k"),
        (39_456, 2, "39.46k"),
        (39_405, 6, "39.41k"),
        (999_949, 1, "999.9k"),
        (999_950, 1, "1M"),
        (999_950, 2, "999.95k"),
        (1_000_000, 1, "1M"),
        (2_051_000, 2, "2.05M"),
        (1_000_000_000, 1, "1B"),
        (1_000_000_000_000, 1, "1T"),
        (-15_250, 1, "-15.3k"),
        (-999, 1, "-999"),
        (i64::MAX, 1, "9223372T"),
        (i64::MIN, 1, "-9223372T"),
    ] {
        assert_eq!(
            Compact { value, decimals }.to_string(),
            expected,
            "{value} at {decimals}"
        );
    }
}

#[test]
fn byte_sizes_switch_unit_after_rounding() {
    for (size_bytes, decimals, expected) in [
        (0, 1, "0 B"),
        (1_023, 1, "1023 B"),
        (1_024, 1, "1.0 KiB"),
        (1_536, 2, "1.50 KiB"),
        (1_536, 3, "1.50 KiB"),
        (12 * MIB + MIB / 4, 1, "12.3 MiB"),
        (1_073_699_881, 1, "1.0 GiB"),
        (32 << 30, 1, "32.0 GiB"),
        (1 << 40, 1, "1.0 TiB"),
        (u64::MAX, 1, "16.0 EiB"),
    ] {
        assert_eq!(
            Bytes {
                size_bytes,
                decimals
            }
            .to_string(),
            expected,
            "{size_bytes} at {decimals}"
        );
    }
}

#[test]
fn measurements_keep_their_decimals_and_show_missing_when_not_finite() {
    for (percent, decimals, expected) in [
        (8.333, 1, "8.3%"),
        (8.333, 4, "8.33%"),
        (130. / 120. * 100., 0, "108%"),
        (300., 0, "300%"),
        (-0.04, 1, "0.0%"),
        (f64::NAN, 1, MISSING),
        (f64::INFINITY, 1, MISSING),
    ] {
        assert_eq!(Percent { percent, decimals }.to_string(), expected);
    }
    assert_eq!(Milliseconds(12.46).to_string(), "12.5 ms");
    assert_eq!(Hertz(59.951).to_string(), "59.95 Hz");
    assert_eq!(FramesPerSecond(60.).to_string(), "60.0 FPS");
    assert_eq!(FramesPerSecond(f64::NAN).to_string(), MISSING);
    assert_eq!(Seconds(3).to_string(), "3 s");
}

#[test]
fn clocks_show_minutes_and_seconds() {
    for (seconds, expected) in [
        (0, "0:00"),
        (59, "0:59"),
        (60, "1:00"),
        (245, "4:05"),
        (3_599, "59:59"),
        (3_600, "60:00"),
        (3_854, "64:14"),
    ] {
        assert_eq!(Clock(seconds).to_string(), expected);
    }
}

#[test]
fn decimals_drop_trailing_zeros_and_the_sign_of_zero() {
    for (value, expected) in [
        (0., "0"),
        (3., "3"),
        (1.5, "1.5"),
        (20.5, "20.5"),
        (20.25, "20.25"),
        (1_234.567, "1234.57"),
        (-0.004, "0"),
        (-0.006, "-0.01"),
        (f64::NAN, MISSING),
    ] {
        assert_eq!(Decimal { value, decimals: 2 }.to_string(), expected);
    }
}

#[test]
fn a_missing_value_shows_the_placeholder() {
    assert_eq!(OrMissing(Some(Count(1_000))).to_string(), "1,000");
    assert_eq!(OrMissing::<Count>(None).to_string(), MISSING);
}

#[test]
fn distances_switch_units_at_one_kilometer_without_trailing_zeroes() {
    for (meters, expected) in [
        (0., "0 m"),
        (12.345, "12.35 m"),
        (999.99, "999.99 m"),
        (1_000., "1 km"),
        (1_250., "1.25 km"),
        (15_672., "15.67 km"),
    ] {
        assert_eq!(Distance(meters).to_string(), expected);
    }
}
