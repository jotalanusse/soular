use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufReader, Read, Seek};
use std::ops::ControlFlow;
use std::path::Path;

use soular_demo::{Demo, DemoError};

use crate::source;
use crate::{
    AnalysisError, EntityInstance, GameTick, GameVersion, HeroStates, LobbyPlayerSlot, MatchClock,
    MatchEvent, MatchId, MatchTeam, Observation, Player, PlayerCounters, PlayerIdentity,
    PlayerNetWorth, ReplayMap, RosterPlayer, SpatialDetail, TeamNetWorth, WorldObjectives,
    WorldPosition,
};

/// A reusable selection of observations and histories to collect in one forward scan.
///
/// Mix metric kinds by converting them to [`Metric`]. A plan with no metrics can still request features such as the transcript.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_analysis::{Metric, PlayerMetric, ReplayPlan};
///
/// let plan = ReplayPlan::new([Metric::Roster, PlayerMetric::Deaths.into()]);
/// let replay = plan.open("match.dem")?;
/// let deaths = replay.player_series(PlayerMetric::Deaths).ok_or("missing deaths")?;
/// for row in replay.roster().ok_or("missing roster")? {
///     let count: u64 = deaths.iter()
///         .filter(|death| death.subject == row.player)
///         .map(|death| u64::from(death.amount))
///         .sum();
///     println!("slot {} lost {count} lives", row.player.lobby_player_slot);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct ReplayPlan {
    pub(super) metrics: BTreeSet<Metric>,
    pub(super) spatial: Option<SpatialDetail>,
    pub(super) features: BTreeSet<ReplayFeature>,
    pub(super) bridge_buff_sites: Option<Vec<WorldPosition>>,
}

impl ReplayPlan {
    /// Selects each distinct metric once. Scanning without any metric or feature fails with [`AnalysisError::EmptyPlan`].
    pub fn new(metrics: impl IntoIterator<Item = impl Into<Metric>>) -> Self {
        Self {
            metrics: metrics.into_iter().map(Into::into).collect(),
            spatial: None,
            features: BTreeSet::new(),
            bridge_buff_sites: None,
        }
    }

    /// Builds an in-memory [`ReplayMap`] for repeated position queries. Choose [`SpatialDetail::Core`] to omit troopers.
    #[must_use]
    pub fn with_spatial(mut self, detail: SpatialDetail) -> Self {
        self.spatial = Some(detail);
        self
    }

    /// Tracks pauses and the time origin for converting replay ticks to seconds.
    #[must_use]
    pub fn with_match_clock(mut self) -> Self {
        self.features.insert(ReplayFeature::MatchClock);
        self
    }

    /// Reads Valve's UTC start time after victory, separately from gameplay observations.
    /// The time is absent when the recording lacks matching post-match metadata.
    #[must_use]
    pub fn with_match_start_time(mut self) -> Self {
        self.features.insert(ReplayFeature::MatchStartTime);
        self
    }

    /// Collects private controller identities and name observations by lobby slot.
    /// Also requests the roster. Ordinary roster scans retain just the display name.
    #[must_use]
    pub fn with_player_identities(mut self) -> Self {
        self.metrics.insert(Metric::Roster);
        self.features.insert(ReplayFeature::PlayerIdentities);
        self
    }

    /// Collects starting lanes, pawn vitals and the controller’s published life state.
    /// Pair with [`Self::with_match_clock`] to display a spectator countdown.
    #[must_use]
    pub fn with_hero_states(mut self) -> Self {
        self.features.insert(ReplayFeature::HeroStates);
        self
    }

    /// Collects hero states and signature ability cooldowns. Use [`MatchClock::game_time_at`] to evaluate a cooldown deadline.
    #[must_use]
    pub fn with_ability_cooldowns(mut self) -> Self {
        self.features.insert(ReplayFeature::AbilityCooldowns);
        self.with_hero_states()
    }

    /// Collects each player's items and the slots unlocked by each team.
    #[must_use]
    pub fn with_inventories(mut self) -> Self {
        self.features.insert(ReplayFeature::Inventories);
        self
    }

    /// Collects hero damage, hero healing, objective damage and last hits at publication.
    /// Final controller updates retain their own ticks up to 16 ticks after victory.
    #[must_use]
    pub fn with_player_counters(mut self) -> Self {
        self.features.insert(ReplayFeature::PlayerCounters);
        self
    }

    /// Tracks open lane shops, structure losses and other world objectives at replay ticks.
    #[must_use]
    pub fn with_world_objectives(
        mut self,
        bridge_buff_sites: impl IntoIterator<Item = WorldPosition>,
    ) -> Self {
        self.bridge_buff_sites = Some(bridge_buff_sites.into_iter().collect());
        self
    }

    /// Collects timestamped hero deaths, bridge buffs, soul bags, Rejuvenator claims, and Rift wins.
    /// The transcript reads the world objectives, so this also asks for them, with no bridge buff
    /// sites unless [`Self::with_world_objectives`] gives them.
    #[must_use]
    pub fn with_transcript(mut self) -> Self {
        self.features.insert(ReplayFeature::Transcript);
        self.bridge_buff_sites.get_or_insert_with(Vec::new);
        self
    }

    /// Streams a raw demo or a Zstandard archive until the analysis finishes.
    /// Use [`Demo::open`] to verify the entire archive before analysis.
    pub fn open(&self, path: impl AsRef<Path>) -> Result<ReplayAnalysis, AnalysisError> {
        self.validate()?;
        source::read(input(path.as_ref())?, self)
    }

    /// Consumes uncompressed demo bytes through the end of the first non-test victory tick, and
    /// through the 16 ticks after it when the plan collects player counters.
    /// Requesting the match start time also reads headers up to the post-match message.
    pub fn read(&self, input: impl Read) -> Result<ReplayAnalysis, AnalysisError> {
        self.validate()?;
        source::read(input, self)
    }

    /// Scans a demo whose file metadata has already been loaded, reporting scan offsets
    /// and the match ID once it has been decoded. Returning `Break` cancels the scan.
    pub fn analyze_demo(
        &self,
        demo: Demo<impl Read + Seek>,
        progress: impl FnMut(ScanProgress) -> ControlFlow<()>,
    ) -> Result<ReplayAnalysis, AnalysisError> {
        self.validate()?;
        source::analyze_demo(demo, self, progress)
    }

    fn validate(&self) -> Result<(), AnalysisError> {
        if self.metrics.is_empty()
            && self.spatial.is_none()
            && self.features.is_empty()
            && self.bridge_buff_sites.is_none()
        {
            return Err(AnalysisError::EmptyPlan);
        }
        Ok(())
    }
}

/// One output to collect with [`ReplayPlan::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Metric {
    /// Increments attributed to players.
    Player(PlayerMetric),
    /// Occurrences attributed to objective entities.
    Objective(ObjectiveMetric),
    /// Each team's net worth in souls at live start and subsequent changes.
    TeamNetWorth,
    /// Each player's net worth in souls at live start and subsequent changes.
    PlayerNetWorth,
    /// Players, teams, heroes and display names. Account identities require [`ReplayPlan::with_player_identities`].
    Roster,
}

impl From<PlayerMetric> for Metric {
    fn from(metric: PlayerMetric) -> Self {
        Self::Player(metric)
    }
}

impl From<ObjectiveMetric> for Metric {
    fn from(metric: ObjectiveMetric) -> Self {
        Self::Objective(metric)
    }
}

/// A count obtained by summing [`Observation::amount`] in [`ReplayAnalysis::player_series`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlayerMetric {
    /// Hero deaths credited to the victim at the kill message tick.
    Deaths,
    /// Scoreboard credit at the controller counter's publication tick.
    Kills,
    /// Scoreboard credit at the controller counter's publication tick.
    Assists,
    /// Each golden statue buff awarded to the hero, including objective rewards.
    GoldenStatueBuffs,
    /// Enemy heroes hit with this player's light melee.
    LightMeleeHits,
    /// Enemy heroes hit with this player's heavy melee, including airborne heavy attacks.
    HeavyMeleeHits,
    /// Enemy light or heavy melee contacts stopped by this player's melee parry.
    MeleeParries,
    /// This player's light or heavy melee contacts parried by an enemy hero.
    TimesParried,
    /// Incoming light or heavy melee contacts from enemy heroes, landed or parried.
    IncomingMeleeAttacks,
}

/// An event recorded for each qualifying entity instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectiveMetric {
    /// One observation for each Mid Boss creation during live play.
    MidBossSpawns,
}

/// The first live tick and first non-test victory tick, both inclusive. The victory tick
/// stands for the state at its end, after every message of that tick. It is never before the
/// first tick: the scan fails with [`AnalysisError::TickRegression`] when a tick goes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchBounds {
    pub first_tick: GameTick,
    pub victory_tick: GameTick,
    pub winner: Option<MatchTeam>,
}

/// Progress reported during [`ReplayPlan::analyze_demo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    /// The reader's position in the uncompressed demo, in bytes.
    pub input_offset_bytes: u64,
    /// The match ID, or `None` before the scan finds it.
    pub match_id: Option<MatchId>,
}

/// The work performed by a scan, including headers of messages it skipped.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanStatistics {
    /// The number of message headers examined by the analysis loop.
    pub message_header_count: u64,
    /// The number of requested message bodies decoded by the analysis layer.
    pub decoded_message_count: u64,
    /// The number of entity classes selected for field decoding.
    pub entity_class_count: usize,
    /// End offset of the last packet read, including any requested counter publication window.
    pub input_offset_bytes: u64,
}

/// A finished scan. [`Self::into_parts`] hands its values over by value.
#[derive(Debug)]
pub struct ReplayAnalysis {
    pub(crate) parts: ReplayParts,
}

impl ReplayAnalysis {
    /// Moves all collected data out of the analysis without cloning the histories.
    pub fn into_parts(self) -> ReplayParts {
        self.parts
    }

    /// The game's version used to select message types and entity views.
    pub fn game_version(&self) -> GameVersion {
        self.parts.game_version
    }

    /// The recorded match identifier, or `None` when unavailable.
    pub fn match_id(&self) -> Option<MatchId> {
        self.parts.match_id
    }

    /// Valve's match start in Unix seconds, when requested and available.
    pub fn start_time(&self) -> Option<u32> {
        self.parts.start_time
    }

    /// The inclusive span of live play, even when later counter updates were collected.
    pub fn bounds(&self) -> MatchBounds {
        self.parts.bounds
    }

    /// The server interval in seconds, or `None` without a finite positive interval.
    pub fn tick_interval_seconds(&self) -> Option<f32> {
        self.parts.tick_interval_seconds
    }

    /// The amount of input examined and decoded by this plan.
    pub fn scan_statistics(&self) -> ScanStatistics {
        self.parts.scan_statistics
    }

    /// The pause-aware clock, or `None` without [`ReplayPlan::with_match_clock`].
    pub fn match_clock(&self) -> Option<&MatchClock> {
        self.parts.match_clock.as_ref()
    }

    /// Hero histories, or `None` unless the plan requested hero states or cooldowns.
    pub fn hero_states(&self) -> Option<&HeroStates> {
        self.parts.hero_states.as_ref()
    }

    /// Controller totals by publication tick, or `None` without [`ReplayPlan::with_player_counters`].
    pub fn player_counters(&self) -> Option<&PlayerCounters> {
        self.parts.player_counters.as_ref()
    }

    /// Objective histories, or `None` unless the plan requested world objectives or the transcript.
    pub fn world_objectives(&self) -> Option<&WorldObjectives> {
        self.parts.world_objectives.as_ref()
    }

    /// Match events in tick order, or `None` without [`ReplayPlan::with_transcript`].
    pub fn transcript(&self) -> Option<&[MatchEvent]> {
        self.parts.transcript.as_deref()
    }

    /// Item and slot histories, or `None` without [`ReplayPlan::with_inventories`].
    pub fn inventories(&self) -> Option<&crate::Inventories> {
        self.parts.inventories.as_ref()
    }

    /// The map index, or `None` without [`ReplayPlan::with_spatial`].
    pub fn spatial(&self) -> Option<&ReplayMap> {
        self.parts.spatial.as_ref()
    }

    /// Increments for all players. An empty slice means no occurrences. `None` means the plan omitted this metric.
    pub fn player_series(&self, metric: PlayerMetric) -> Option<&[Observation<Player>]> {
        self.parts.player_series.get(&metric).map(Vec::as_slice)
    }

    /// Observations across objective instances, or `None` when the plan omitted this metric.
    pub fn objective_series(
        &self,
        metric: ObjectiveMetric,
    ) -> Option<&[Observation<EntityInstance>]> {
        self.parts.objective_series.get(&metric).map(Vec::as_slice)
    }

    /// The recorded team net worth totals at match start and subsequent changes, in tick order.
    pub fn team_net_worth(&self) -> Option<&[TeamNetWorth]> {
        self.parts.team_net_worth.as_deref()
    }

    /// The player net worth at match start and subsequent published changes.
    pub fn player_net_worth(&self) -> Option<&[PlayerNetWorth]> {
        self.parts.player_net_worth.as_deref()
    }

    /// Private identity histories by slot, or `None` without [`ReplayPlan::with_player_identities`].
    pub fn player_identities(&self) -> Option<&BTreeMap<LobbyPlayerSlot, PlayerIdentity>> {
        self.parts.player_identities.as_ref()
    }

    /// Roster entries in lobby slot order, or `None` unless the plan requested the roster or player identities.
    pub fn roster(&self) -> Option<&[RosterPlayer]> {
        self.parts.roster.as_deref()
    }
}

/// The values of a finished scan. A field the plan did not ask for is `None` or empty.
#[derive(Debug)]
pub struct ReplayParts {
    pub game_version: GameVersion,
    pub match_id: Option<MatchId>,
    /// UTC match start in Unix seconds.
    pub start_time: Option<u32>,
    pub bounds: MatchBounds,
    pub tick_interval_seconds: Option<f32>,
    pub scan_statistics: ScanStatistics,
    pub player_series: BTreeMap<PlayerMetric, Vec<Observation<Player>>>,
    pub objective_series: BTreeMap<ObjectiveMetric, Vec<Observation<EntityInstance>>>,
    pub team_net_worth: Option<Vec<TeamNetWorth>>,
    pub player_net_worth: Option<Vec<PlayerNetWorth>>,
    pub roster: Option<Vec<RosterPlayer>>,
    pub player_identities: Option<BTreeMap<LobbyPlayerSlot, PlayerIdentity>>,
    pub match_clock: Option<MatchClock>,
    pub inventories: Option<crate::Inventories>,
    pub hero_states: Option<HeroStates>,
    pub player_counters: Option<PlayerCounters>,
    pub world_objectives: Option<WorldObjectives>,
    pub transcript: Option<Vec<MatchEvent>>,
    pub spatial: Option<ReplayMap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ReplayFeature {
    PlayerIdentities,
    MatchClock,
    MatchStartTime,
    HeroStates,
    AbilityCooldowns,
    Inventories,
    PlayerCounters,
    Transcript,
}

pub(super) fn input(path: &Path) -> Result<impl Read, DemoError> {
    let reader = soular_replay_file::reader(path).map_err(|source| DemoError::DemoUnreadable {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(BufReader::with_capacity(1 << 20, reader))
}
