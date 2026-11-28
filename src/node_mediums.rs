//! The medium groups of a node (ADR 0110 sections 2, 3, 4 and 8).
//!
//! A primary reads its groups from `NODE_MEDIUMS`, `MEDIUM_ADMISSION_<GROUP>`
//! and `VERIFIER_CHAIN_<GROUP>`. It keeps the group set in the table
//! `node_medium_groups`. A community node reads the set of its primary and
//! keeps it in the same table. The map from a medium to a group is in
//! `stophammer_parser::medium_group` (ADR 0110 section 1.5).

use std::collections::HashMap;

use rusqlite::{Connection, params};
use stophammer_parser::medium_group::{
    Admission, MediumGroup, NodeMedium, node_mediums_or_default,
};

use crate::db::DbError;
use crate::verify::ChainSpec;

const ADMISSION_PREFIX: &str = "MEDIUM_ADMISSION_";
const CHAIN_PREFIX: &str = "VERIFIER_CHAIN_";

/// The settings of one group on a primary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSettings {
    /// The group.
    pub group: MediumGroup,
    /// The admission rule of the group (ADR 0110 section 3).
    pub admission: Admission,
    /// The chain text of the group (ADR 0110 section 4.4), with the names in
    /// run order and joined by commas.
    ///
    /// The group `music` has no text here. Its chain is `VERIFIER_CHAIN`.
    pub chain: Option<String>,
}

/// The ordered group set of a primary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeMediums {
    /// The groups, in the sequence of `NODE_MEDIUMS`.
    pub groups: Vec<GroupSettings>,
}

impl NodeMediums {
    /// Reads the groups from the process environment.
    ///
    /// # Errors
    ///
    /// Returns a message that names the section of ADR 0110 that the value
    /// breaks. See [`Self::from_vars`].
    pub fn from_env() -> Result<Self, String> {
        let vars: HashMap<String, String> = std::env::vars().collect();
        Self::from_vars(&vars)
    }

    /// Reads the groups from a set of variables.
    ///
    /// # Errors
    ///
    /// Returns a message that names the section of ADR 0110 that the value
    /// breaks:
    /// - Section 2.1: `NODE_MEDIUMS` names an unknown group, names a group
    ///   twice or names no group.
    /// - Section 3.1: an admission value is not `open` or `list`.
    /// - Section 4.4: `NODE_MEDIUMS` holds `podcast` and `VERIFIER_CHAIN_PODCAST`
    ///   is not set.
    /// - Section 4.6: `VERIFIER_CHAIN_MUSIC` is set, a variable names a group
    ///   that the node does not hold or that does not exist, or a chain names
    ///   an unknown verifier.
    pub fn from_vars(vars: &HashMap<String, String>) -> Result<Self, String> {
        let held = parse_node_mediums(vars.get("NODE_MEDIUMS").map(String::as_str))?;

        // Sort the names so that the first error is the same at each start.
        let mut names: Vec<&String> = vars.keys().collect();
        names.sort();
        for name in names {
            let suffix = name
                .strip_prefix(ADMISSION_PREFIX)
                .or_else(|| name.strip_prefix(CHAIN_PREFIX));
            let Some(suffix) = suffix.filter(|suffix| !suffix.is_empty()) else {
                continue;
            };
            let Some(group) = MediumGroup::from_name(&suffix.to_ascii_lowercase()) else {
                return Err(format!(
                    "ADR 0110 §4.6: the variable {name} names the group '{}'. \
                     That group does not exist. Remove the variable.",
                    suffix.to_ascii_lowercase()
                ));
            };
            if !held.contains(&group) {
                return Err(format!(
                    "ADR 0110 §4.6: the variable {name} names the group '{}'. \
                     NODE_MEDIUMS does not hold that group. Add the group to \
                     NODE_MEDIUMS or remove the variable.",
                    group.name()
                ));
            }
        }
        if vars.contains_key("VERIFIER_CHAIN_MUSIC") {
            return Err("ADR 0110 §4.6: VERIFIER_CHAIN_MUSIC is not a variable. \
                 The chain of the group music is VERIFIER_CHAIN."
                .to_string());
        }

        let mut groups = Vec::with_capacity(held.len());
        for group in held {
            let upper = group.name().to_ascii_uppercase();
            let admission_name = format!("{ADMISSION_PREFIX}{upper}");
            let admission = match vars.get(&admission_name).map(|value| value.trim()) {
                None | Some("") => Admission::Open,
                Some(value) => match Admission::parse(value) {
                    Admission::Other(other) => {
                        return Err(format!(
                            "ADR 0110 §3.1: {admission_name} is '{other}'. \
                             The value must be open or list."
                        ));
                    }
                    known => known,
                },
            };
            let chain_name = format!("{CHAIN_PREFIX}{upper}");
            let chain_text = vars
                .get(&chain_name)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty());
            let chain = if group == MediumGroup::Music {
                None
            } else if let Some(text) = chain_text {
                let spec = ChainSpec::parse_checked(text)
                    .map_err(|err| format!("{err} ({chain_name})"))?;
                Some(spec.names.join(","))
            } else if group == MediumGroup::Podcast {
                return Err(format!(
                    "ADR 0110 §4.4: NODE_MEDIUMS holds podcast and {chain_name} is not set. \
                     The record of the group gives its default chain, and ADR 0109 is \
                     not accepted. Set {chain_name}."
                ));
            } else {
                None
            };
            groups.push(GroupSettings {
                group,
                admission,
                chain,
            });
        }
        Ok(Self { groups })
    }

    /// The set in the form of `/node/info` (ADR 0110 section 8.1).
    #[must_use]
    pub fn to_node_mediums(&self) -> Vec<NodeMedium> {
        self.groups
            .iter()
            .map(|settings| NodeMedium {
                group: settings.group.name().to_owned(),
                admission: settings.admission.clone(),
            })
            .collect()
    }
}

/// Reads `NODE_MEDIUMS`. An unset variable gives `[music]` (ADR 0110 section 2.1).
fn parse_node_mediums(value: Option<&str>) -> Result<Vec<MediumGroup>, String> {
    let Some(text) = value else {
        return Ok(vec![MediumGroup::Music]);
    };
    let mut held: Vec<MediumGroup> = Vec::new();
    for part in text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let Some(group) = MediumGroup::from_name(part) else {
            return Err(format!(
                "ADR 0110 §2.1: NODE_MEDIUMS names the unknown group '{part}'. \
                 The groups are: music, podcast."
            ));
        };
        if held.contains(&group) {
            return Err(format!(
                "ADR 0110 §2.1: NODE_MEDIUMS names the group '{part}' more than once."
            ));
        }
        held.push(group);
    }
    if held.is_empty() {
        return Err("ADR 0110 §2.1: NODE_MEDIUMS names no group. \
             Unset the variable to hold music only."
            .to_string());
    }
    Ok(held)
}

/// Reads the stored group set, in sequence. An empty table gives an empty list.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn read_stored(conn: &Connection) -> Result<Vec<NodeMedium>, DbError> {
    let mut stmt =
        conn.prepare("SELECT medium_group, admission FROM node_medium_groups ORDER BY position")?;
    let rows = stmt
        .query_map([], |row| {
            Ok(NodeMedium {
                group: row.get(0)?,
                admission: Admission::parse(&row.get::<_, String>(1)?),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Reads the stored group set for `/node/info`.
///
/// An empty table gives the default of ADR 0110 section 8.2.
///
/// # Errors
///
/// Returns [`DbError`] if the query fails.
pub fn read_for_node_info(conn: &Connection) -> Result<Vec<NodeMedium>, DbError> {
    let stored = read_stored(conn)?;
    Ok(node_mediums_or_default(
        (!stored.is_empty()).then_some(stored),
    ))
}

/// Replaces the stored group set.
///
/// # Errors
///
/// Returns [`DbError`] if a statement fails.
pub fn store(conn: &mut Connection, mediums: &[NodeMedium]) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM node_medium_groups", [])?;
    for (index, medium) in mediums.iter().enumerate() {
        let position = i64::try_from(index).unwrap_or(i64::MAX);
        tx.execute(
            "INSERT INTO node_medium_groups (position, medium_group, admission) \
             VALUES (?1, ?2, ?3)",
            params![position, medium.group, medium.admission.as_str()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Checks the new group set of a primary against the stored set, then stores it.
///
/// At the first start the table is empty and the new set is written. When the
/// new set removes a group that has a row in `feeds`, nothing changes and the
/// result is an error (ADR 0110 section 2.2).
///
/// # Errors
///
/// Returns a message that names ADR 0110 section 2.2, or the text of a
/// database error.
pub fn check_and_store(conn: &mut Connection, mediums: &NodeMediums) -> Result<(), String> {
    let new_set = mediums.to_node_mediums();
    let stored =
        read_stored(conn).map_err(|err| format!("cannot read the stored groups: {err}"))?;
    for old in &stored {
        if new_set.iter().any(|new| new.group == old.group) {
            continue;
        }
        let has_feed: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM feeds WHERE medium_group = ?1)",
                params![old.group],
                |row| row.get(0),
            )
            .map_err(|err| format!("cannot count the feeds of a group: {err}"))?;
        if has_feed {
            return Err(format!(
                "ADR 0110 §2.2: NODE_MEDIUMS no longer holds the group '{}', and the \
                 database has feeds of that group. Add the group to NODE_MEDIUMS again, \
                 or retire each feed of the group.",
                old.group
            ));
        }
    }
    store(conn, &new_set).map_err(|err| format!("cannot store the groups: {err}"))
}
