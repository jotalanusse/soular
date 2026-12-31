use soular_analysis::{HeroFrame, HeroLife, MapPlayer};

pub(super) fn is_alive(frame: Option<HeroFrame>, player: Option<&MapPlayer>) -> Option<bool> {
    frame
        .and_then(|frame| frame.pawn.map(|pawn| pawn.is_alive))
        .or_else(|| player.map(|pawn| pawn.is_alive))
        .or_else(|| frame.map(|frame| matches!(frame.life, HeroLife::Alive)))
}
