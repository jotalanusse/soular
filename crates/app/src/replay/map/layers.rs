use gpui_kit::component::select::SelectItem;
use gpui_kit::{AppContext as _, Context, Div, Entity, SharedString, Window};

use crate::picker::{self, Choices, Picker};
use crate::replay::dashboard::Dashboard;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MapLayer {
    Players,
    Trails,
    Presence,
    Troopers,
    Ziplines,
    TeamStructures,
    Patrons,
    MidBoss,
    BridgeBuffs,
    Camps,
    Sacrifices,
    Shops,
}

impl MapLayer {
    pub(in crate::replay) const fn index(self) -> usize {
        self as usize
    }
}

impl MapLayer {
    pub(crate) const ALL: [Self; 12] = [
        Self::Players,
        Self::Trails,
        Self::Presence,
        Self::Troopers,
        Self::Ziplines,
        Self::TeamStructures,
        Self::Patrons,
        Self::MidBoss,
        Self::BridgeBuffs,
        Self::Camps,
        Self::Sacrifices,
        Self::Shops,
    ];

    fn group(self) -> &'static str {
        match self {
            Self::Players | Self::Trails | Self::Presence => "Players",
            Self::Troopers | Self::Ziplines | Self::TeamStructures | Self::Patrons => {
                "Lanes and bases"
            }
            Self::MidBoss | Self::BridgeBuffs | Self::Camps | Self::Sacrifices => {
                "Neutral objectives"
            }
            Self::Shops => "Map locations",
        }
    }
}

impl SelectItem for MapLayer {
    type Value = Self;
    fn title(&self) -> SharedString {
        match self {
            Self::Players => "Players",
            Self::Trails => "Trails",
            Self::Presence => "Presence",
            Self::Troopers => "Lane troopers",
            Self::Ziplines => "Ziplines",
            Self::TeamStructures => "Team structures",
            Self::Patrons => "Patrons",
            Self::MidBoss => "Mid boss",
            Self::BridgeBuffs => "Bridge buffs",
            Self::Camps => "Camps",
            Self::Sacrifices => "Sinner's Sacrifices",
            Self::Shops => "Shops",
        }
        .into()
    }
    fn value(&self) -> &Self {
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MapLayers([bool; MapLayer::ALL.len()]);

impl MapLayers {
    pub(in crate::replay) fn picker(
        self,
        window: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> Entity<Picker<MapLayer>> {
        let selected = MapLayer::ALL
            .into_iter()
            .filter(|&layer| self.visible(layer))
            .collect::<Vec<_>>();
        cx.new(|cx| {
            Picker::new(
                "Layers",
                "Search layers",
                MapLayer::ALL.to_vec(),
                Choices::Multiple(gpui_kit::assets::IconName::Layers, selected),
                window,
                cx,
            )
            .grouped_by(MapLayer::group)
        })
    }

    pub(crate) fn from_selected(layers: &[MapLayer]) -> Self {
        let mut visible = [false; MapLayer::ALL.len()];
        for &layer in layers {
            visible[layer.index()] = true;
        }
        Self(visible)
    }

    pub(crate) fn visible(self, layer: MapLayer) -> bool {
        self.0[layer.index()]
    }
}

impl Default for MapLayers {
    fn default() -> Self {
        let mut visible = [true; MapLayer::ALL.len()];
        visible[MapLayer::Presence.index()] = false;
        Self(visible)
    }
}

pub(super) fn control(state: &Entity<Picker<MapLayer>>) -> Div {
    picker::field(
        "map-layers-trigger",
        state,
        crate::theme::size::PICKER_WIDTH,
    )
}
