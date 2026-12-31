#[cfg(test)]
mod tests;

use std::f32::consts::FRAC_1_SQRT_2;
use std::time::Duration;

use gpui_kit::{Bounds, Pixels, Point, point, px};
use soular_analysis::GameTick;

const ANCHOR_HALF_LIFE: Duration = Duration::from_millis(50);
const CONTACT_TO_ANCHOR_STIFFNESS: f32 = 0.60;
const MAX_SHRINK: f32 = 0.25;
const SETTLE_STEPS: usize = 48;
const SETTLE_TOLERANCE: Pixels = px(1. / 1024.);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::replay) enum PlacementMode {
    Fixed,
    Playback { start: GameTick },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bubble {
    pub(super) center: Point<Pixels>,
    pub(super) scale: f32,
}

pub(super) struct SpringStep<'a> {
    pub(super) offsets: &'a [Option<Point<Pixels>>],
    pub(super) elapsed: Duration,
}

#[derive(Clone, Copy)]
struct Contact {
    first: usize,
    second: usize,
    delta: Point<Pixels>,
    distance: Pixels,
}

impl Contact {
    fn push(self, depth: Pixels) -> Point<Pixels> {
        if self.distance > Pixels::ZERO {
            return self.delta * (depth / self.distance);
        }
        match (self.first + self.second) % 4 {
            0 => point(px(0.), depth),
            1 => point(depth, px(0.)),
            2 => point(depth, depth) * FRAC_1_SQRT_2,
            _ => point(depth, -depth) * FRAC_1_SQRT_2,
        }
    }
}

struct SpringForce {
    displacement: Point<Pixels>,
    stiffness_bound: f32,
}

pub(super) fn place(
    anchors: &[Point<Pixels>],
    terrain: Bounds<Pixels>,
    radius: Pixels,
    spring: Option<SpringStep<'_>>,
) -> Option<(Vec<Bubble>, f32)> {
    let span = terrain.size.width.min(terrain.size.height);
    if span <= Pixels::ZERO {
        return None;
    }
    let scale = (span / (radius * 2.)).min(1.);
    let region = terrain.inset(radius * scale);
    let clamp = |center: Point<Pixels>| center.clamp(&region.origin, &region.bottom_right());
    let targets: Vec<_> = anchors.iter().copied().map(clamp).collect();
    let mut bubbles: Vec<_> = anchors
        .iter()
        .enumerate()
        .map(|(index, &anchor)| {
            let offset = spring
                .as_ref()
                .and_then(|step| step.offsets[index])
                .unwrap_or_default();
            Bubble {
                center: clamp(anchor + offset),
                scale,
            }
        })
        .collect();
    let half_lives = spring.map(|step| step.elapsed.as_secs_f32() / ANCHOR_HALF_LIFE.as_secs_f32());
    let steps = if half_lives.is_some() {
        1
    } else {
        SETTLE_STEPS
    };
    let mut contacts = Vec::new();
    let mut forces = Vec::with_capacity(bubbles.len());
    for _ in 0..steps {
        contacts.clear();
        size_bubbles(&mut bubbles, scale, radius, |contact| {
            contacts.push(contact);
        });
        forces.clear();
        forces.extend(
            targets
                .iter()
                .zip(&bubbles)
                .map(|(&anchor, bubble)| SpringForce {
                    displacement: anchor - bubble.center,
                    stiffness_bound: 1.,
                }),
        );
        for contact in &contacts {
            let (first, second) = (contact.first, contact.second);
            let depth = radius * (bubbles[first].scale + bubbles[second].scale) - contact.distance;
            if depth > Pixels::ZERO {
                let push = contact.push(depth * CONTACT_TO_ANCHOR_STIFFNESS);
                forces[first].displacement += push;
                forces[second].displacement -= push;
                forces[first].stiffness_bound += 2.0 * CONTACT_TO_ANCHOR_STIFFNESS;
                forces[second].stiffness_bound += 2.0 * CONTACT_TO_ANCHOR_STIFFNESS;
            }
        }
        let mut max_travel = Pixels::ZERO;
        for (bubble, force) in bubbles.iter_mut().zip(&forces) {
            let stiffness = force.stiffness_bound;
            let response = half_lives.map_or(1., |half_lives| {
                -(-std::f32::consts::LN_2 * half_lives * stiffness).exp_m1()
            });
            let next = clamp(bubble.center + force.displacement * (response / stiffness));
            let travel = next - bubble.center;
            max_travel = max_travel.max(travel.x.abs()).max(travel.y.abs());
            bubble.center = next;
        }
        if max_travel == Pixels::ZERO {
            return Some((bubbles, scale));
        }
        if max_travel <= SETTLE_TOLERANCE {
            break;
        }
    }
    size_bubbles(&mut bubbles, scale, radius, |_| {});
    Some((bubbles, scale))
}

pub(super) fn resize(bubbles: &mut [Bubble], full_scale: f32, radius: Pixels) {
    size_bubbles(bubbles, full_scale, radius, |_| {});
}

fn size_bubbles(
    bubbles: &mut [Bubble],
    scale: f32,
    radius: Pixels,
    mut contact: impl FnMut(Contact),
) {
    let diameter = f32::from(radius * (2. * scale));
    let minimum = scale * (1. - MAX_SHRINK);
    for bubble in &mut *bubbles {
        bubble.scale = scale;
    }
    for first in 0..bubbles.len() {
        for second in first + 1..bubbles.len() {
            let delta = bubbles[first].center - bubbles[second].center;
            let (x, y) = (f32::from(delta.x), f32::from(delta.y));
            let squared = x * x + y * y;
            if squared < diameter * diameter {
                let distance = squared.sqrt();
                let shrink = scale * MAX_SHRINK * (1. - distance / diameter);
                bubbles[first].scale = (bubbles[first].scale - shrink).max(minimum);
                bubbles[second].scale = (bubbles[second].scale - shrink).max(minimum);
                contact(Contact {
                    first,
                    second,
                    delta,
                    distance: px(distance),
                });
            }
        }
    }
}
