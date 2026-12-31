use gpui_kit::size;

use soular_test_support::TestResult;

use super::*;

const RADIUS: Pixels = px(16.);

fn position(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn solve(anchors: &[Point<Pixels>], step: Option<SpringStep<'_>>) -> TestResult<Vec<Bubble>> {
    let viewport = Bounds::new(position(0., 0.), size(px(400.), px(400.)));
    let (bubbles, _) = place(anchors, viewport, RADIUS, step).ok_or("empty viewport")?;
    Ok(bubbles)
}

#[test]
fn overlap_shrinks_only_the_touching_bubbles_linearly_and_stops_at_a_quarter() {
    for (gap, scale) in [
        (32., 1.),
        (24., 0.9375),
        (16., 0.875),
        (8., 0.8125),
        (0., 0.75),
    ] {
        let mut bubbles = [0., gap, 100.].map(|x| Bubble {
            center: position(x, 0.),
            scale: 1.,
        });
        resize(&mut bubbles, 1., RADIUS);
        assert_eq!(bubbles.map(|bubble| bubble.scale), [scale, scale, 1.]);
    }
    let mut group = [Bubble {
        center: position(150., 150.),
        scale: 1.,
    }; 12];
    resize(&mut group, 1., RADIUS);
    assert_eq!(group.map(|bubble| bubble.scale), [0.75; 12]);
}

#[test]
fn stronger_contact_pushes_both_bubbles_equally_and_leaves_some_overlap() -> TestResult {
    let mut last_push = px(0.);
    for gap in [28., 16., 4.] {
        let anchors = [
            position(150., 120.),
            position(150. + gap, 120.),
            position(300., 120.),
        ];
        let bubbles = solve(&anchors, None)?;
        let push = (anchors[0] - bubbles[0].center).x;
        assert!(push > last_push);
        assert!((bubbles[1].center.x - anchors[1].x - push).abs() <= px(0.001));
        let remaining = RADIUS * (bubbles[0].scale + bubbles[1].scale)
            - (bubbles[1].center.x - bubbles[0].center.x);
        assert!(remaining > px(0.));
        assert!((remaining * CONTACT_TO_ANCHOR_STIFFNESS - push).abs() < px(0.01));
        assert_eq!(bubbles[2].center, anchors[2]);
        last_push = push;
    }
    Ok(())
}

#[test]
fn coincident_bubbles_remain_in_bounds_and_seeks_repeat_the_same_layout() -> TestResult {
    for anchor in [position(0., 0.), position(200., 200.), position(400., 400.)] {
        let anchors = [anchor; 12];
        let bubbles = solve(&anchors, None)?;
        assert_eq!(bubbles, solve(&anchors, None)?);
        assert!(
            bubbles
                .iter()
                .any(|bubble| bubble.center != bubbles[0].center)
        );
        for bubble in bubbles {
            let bounds = Bounds::new(position(0., 0.), size(px(400.), px(400.)))
                .inset(RADIUS * bubble.scale);
            assert!(bounds.contains(&bubble.center));
            assert!((0.75..=1.).contains(&bubble.scale));
        }
    }
    Ok(())
}

#[test]
fn crossing_bubbles_exchange_sides_and_release_their_offsets_after_contact() -> TestResult {
    let mut offsets = [None, None];
    let mut overlapped = false;
    for tick in 0..=100_u16 {
        let travel = 2. * f32::from(tick.min(40));
        let anchors = [position(80. + travel, 100.), position(160. - travel, 100.)];
        let bubbles = solve(
            &anchors,
            Some(SpringStep {
                offsets: &offsets,
                elapsed: Duration::from_secs_f64(1. / 64.),
            }),
        )?;
        let gap = (bubbles[0].center - bubbles[1].center).magnitude();
        overlapped |= gap < f64::from(RADIUS * (bubbles[0].scale + bubbles[1].scale));
        offsets = std::array::from_fn(|i| Some(bubbles[i].center - anchors[i]));
        if tick == 100 {
            assert!(bubbles[0].center.x > bubbles[1].center.x);
            for (bubble, anchor) in bubbles.iter().zip(anchors) {
                assert!((bubble.center - anchor).magnitude() < 0.01);
                assert_eq!(bubble.scale.to_bits(), 1_f32.to_bits());
            }
        }
    }
    assert!(overlapped);
    Ok(())
}
