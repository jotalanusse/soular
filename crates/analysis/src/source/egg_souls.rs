use soular_demo::entities::{Entities, EntityView, FieldKey, Schema};
use soular_demo::ids::ClassId;
use soular_schemas::{Family, shared::family};

use crate::{AnalysisError, MatchTeam, Team};

pub(super) struct EggSouls {
    class: ClassId,
    team: FieldKey,
    amount: FieldKey,
}

impl EggSouls {
    pub(super) const CLASS: &'static str = family::CCitadel_Item_SixGeeseALaying::NAME;

    pub(super) fn bind(schema: &Schema) -> Result<Option<Self>, AnalysisError> {
        let Some(class) = schema.class_by_name(Self::CLASS) else {
            return Ok(None);
        };
        let field = |field_name| {
            schema.field_key(Self::CLASS, field_name).map_err(|source| {
                AnalysisError::MissingField {
                    class_name: Self::CLASS,
                    field_name,
                    source,
                }
            })
        };
        Ok(Some(Self {
            class: class.class_id,
            team: field("m_iTeamNum")?,
            amount: field("m_nEggSouls")?,
        }))
    }

    pub(super) fn by_team(&self, entities: &Entities) -> [i64; 2] {
        let mut amounts = [0; 2];
        for item in entities
            .entities_by_class(self.class)
            .filter(EntityView::is_visible)
        {
            let Some(team) = item
                .value(&self.team)
                .and_then(|value| value.as_unsigned())
                .and_then(|value| u32::try_from(value).ok())
                .and_then(|team| MatchTeam::from_team(Team(team)))
            else {
                continue;
            };
            if let Some(amount) = item.value(&self.amount).and_then(|value| value.as_signed()) {
                amounts[team.index()] += amount;
            }
        }
        amounts
    }
}
