//! Register rules derived from alias register labels and relationship facts
//! (issue #52, TDD §5).
//!
//! All reads go through scope-checked store APIs: at `Reader(N)` or
//! `Translator(N)` scope, a relationship change revealed at chapter 31 never
//! appears in exports through chapter 30, and appears as a rule change at 31.

use crate::error::Result;
use crate::ids::{AliasId, EntityId, FactId};
use crate::model::{Confidence, FactObject};
use crate::position::Position;
use crate::scope::Scope;
use crate::store::Store;
use serde::{Deserialize, Serialize};

/// Predicates whose asserted facts carry register or address implications
/// between characters (or for an entity's social role/formality).
pub const RELATIONSHIP_REGISTER_PREDICATES: &[&str] = &[
    "relationship",
    "relationship_to",
    "address",
    "address_as",
    "register",
    "register_to",
    "honorific",
    "honourific",
    "status_to",
    "ally_of",
    "enemy_of",
    "rival_of",
    "superior_of",
    "subordinate_of",
    "kin_of",
    "spouse_of",
    "mentor_of",
    "student_of",
    "sworn_to",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterRule {
    pub entity: EntityId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addressee: Option<EntityId>,
    pub register: String,
    pub from: Position,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_fact: Option<FactId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_alias: Option<AliasId>,
}

fn is_register_predicate(predicate: &str) -> bool {
    let lower = predicate.trim().to_ascii_lowercase();
    RELATIONSHIP_REGISTER_PREDICATES.contains(&lower.as_str())
        || lower.starts_with("relationship")
        || lower.starts_with("register")
        || lower.starts_with("address")
        || lower.starts_with("honorific")
        || lower.starts_with("honourific")
}

/// Derive all register rules visible under `scope` from both explicit alias
/// registers and asserted relationship facts.
pub fn derive_register_rules(store: &Store, scope: &Scope) -> Result<Vec<RegisterRule>> {
    let mut rules = Vec::new();

    // 1. Explicit alias registers.
    for alias in store.aliases(scope, None)? {
        if let Some(reg) = alias
            .register
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            rules.push(RegisterRule {
                entity: alias.entity,
                addressee: None,
                register: format!("{}: {}", alias.name, reg),
                from: alias.known_from,
                until: alias.known_until,
                source_fact: None,
                source_alias: Some(alias.id),
            });
        }
    }

    // 2. Relationship / register facts visible under `scope`.
    for fact in store.facts(scope, None, None)? {
        if fact.confidence == Confidence::Proposed {
            continue;
        }
        if !is_register_predicate(&fact.predicate) {
            continue;
        }
        let (addressee, register) = match &fact.object {
            FactObject::Entity(target) => (Some(target.clone()), fact.predicate.clone()),
            FactObject::Literal(label) => {
                let trimmed = label.trim();
                if trimmed.is_empty() {
                    continue;
                }
                (None, format!("{}: {}", fact.predicate, trimmed))
            }
        };
        rules.push(RegisterRule {
            entity: fact.subject,
            addressee,
            register,
            from: fact.true_from,
            until: fact.true_until,
            source_fact: Some(fact.id),
            source_alias: None,
        });
    }

    rules.sort_by(|a, b| {
        (
            a.entity.as_str(),
            a.from.sort_key(),
            a.addressee.as_ref().map(|e| e.as_str()).unwrap_or(""),
            a.register.as_str(),
        )
            .cmp(&(
                b.entity.as_str(),
                b.from.sort_key(),
                b.addressee.as_ref().map(|e| e.as_str()).unwrap_or(""),
                b.register.as_str(),
            ))
    });
    Ok(rules)
}
