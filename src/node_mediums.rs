//! The medium groups of a node (ADR 0110 sections 2, 3, 4 and 8).
//!
//! A primary reads its groups from `NODE_MEDIUMS`, `MEDIUM_ADMISSION_<GROUP>`
//! and `VERIFIER_CHAIN_<GROUP>`. It keeps the group set in the table
//! `node_medium_groups`. A community node reads the set of its primary and
//! keeps it in the same table. The map from a medium to a group is in
//! `stophammer_parser::medium_group` (ADR 0110 section 1.5).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{Connection, params};
use stophammer_parser::medium_group::{
    Admission, MediumGroup, NodeMedium, node_mediums_or_default,
};

use crate::db::DbError;
use crate::verify::{ChainSpec, VerifierChain, build_chain};

const ADMISSION_PREFIX: &str = "MEDIUM_ADMISSION_";
const CHAIN_PREFIX: &str = "VERIFIER_CHAIN_";

/// Body and item limits for one medium group (ADR 0110 section 4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestLimits {
    /// Maximum JSON body size in bytes.
    pub body_bytes: usize,
    /// Maximum track count.
    pub items: usize,
}

/// Ingest limits for each group. The podcast row supports long feeds (ADR 0112 section 1).
pub const GROUP_INGEST_LIMITS: [(MediumGroup, IngestLimits); 2] = [
    (
        MediumGroup::Music,
        IngestLimits {
            body_bytes: 2 * 1024 * 1024,
            items: 500,
        },
    ),
    (
        MediumGroup::Podcast,
        IngestLimits {
            body_bytes: 16 * 1024 * 1024,
            items: 5_000,
        },
    ),
];

/// Gives the ingest limits of `group`.
#[must_use]
pub fn ingest_limits(group: MediumGroup) -> IngestLimits {
    let index = match group {
        MediumGroup::Music => 0,
        MediumGroup::Podcast => 1,
    };
    GROUP_INGEST_LIMITS[index].1
}

/// The groups held by a node and the chains for groups other than music.
#[derive(Debug)]
pub struct NodeGroups {
    held: HashSet<MediumGroup>,
    admissions: HashMap<MediumGroup, Admission>,
    chains: HashMap<MediumGroup, Arc<VerifierChain>>,
    publisher_chain: Arc<VerifierChain>,
}

impl Default for NodeGroups {
    /// A node that holds `music` only, as with no `NODE_MEDIUMS`. This value
    /// does not read the environment.
    fn default() -> Self {
        Self {
            held: HashSet::from([MediumGroup::Music]),
            admissions: HashMap::from([(MediumGroup::Music, Admission::Open)]),
            chains: HashMap::new(),
            publisher_chain: Arc::new(build_chain(
                &ChainSpec {
                    names: vec!["feed_guid".into()],
                },
                "unused-publisher-chain-token".into(),
            )),
        }
    }
}

impl NodeGroups {
    /// Returns `true` when the node holds `group` and its admission needs a
    /// URL on the admission list (ADR 0110 section 3.3).
    ///
    /// This is the only match on the admission value. A subsequent record
    /// that adds a value changes this function only.
    #[must_use]
    pub fn needs_admission_list(&self, group: MediumGroup) -> bool {
        match self.admissions.get(&group) {
            Some(Admission::List) => true,
            Some(Admission::Open | Admission::Other(_)) | None => false,
        }
    }

    /// Builds the held group set and its non-music chains from startup settings.
    #[must_use]
    pub fn from_settings(settings: &NodeMediums, crawl_token: &str) -> Self {
        let mut result = Self {
            held: settings.groups.iter().map(|item| item.group).collect(),
            admissions: settings
                .groups
                .iter()
                .map(|item| (item.group, item.admission.clone()))
                .collect(),
            chains: HashMap::new(),
            publisher_chain: Arc::new(build_chain(
                &ChainSpec::parse_checked(
                    settings.publisher_chain.as_deref().unwrap_or("feed_guid"),
                )
                .unwrap_or(ChainSpec {
                    names: vec!["feed_guid".into()],
                }),
                crawl_token.to_owned(),
            )),
        };
        for item in &settings.groups {
            if item.group != MediumGroup::Music {
                // `NodeMediums::from_vars` refuses a group other than `music`
                // with no chain or with an unknown verifier (sections 4.4
                // and 4.6), so this text is always set and valid.
                let text = item.chain.as_deref().unwrap_or_default();
                let spec = ChainSpec::parse_checked(text).unwrap_or(ChainSpec { names: vec![] });
                result.chains.insert(
                    item.group,
                    Arc::new(build_chain(&spec, crawl_token.to_owned())),
                );
            }
        }
        result
    }

    /// Builds the held group set of a community node from the stored set of
    /// its primary (ADR 0110 section 2.4). The node has no ingest, so it
    /// builds no chain. An empty set gives the default: `music` only.
    #[must_use]
    pub fn from_stored(stored: &[NodeMedium]) -> Self {
        if stored.is_empty() {
            return Self::default();
        }
        // A stored name that this build does not know is not a held group.
        let known: Vec<(MediumGroup, Admission)> = stored
            .iter()
            .filter_map(|item| {
                MediumGroup::from_name(&item.group).map(|group| (group, item.admission.clone()))
            })
            .collect();
        Self {
            held: known.iter().map(|(group, _)| *group).collect(),
            admissions: known.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Returns whether the node holds `group`.
    #[must_use]
    pub fn holds(&self, group: MediumGroup) -> bool {
        self.held.contains(&group)
    }

    /// Returns each held group, in the fixed order of [`MediumGroup::ALL`].
    #[must_use]
    pub fn held_groups(&self) -> Vec<MediumGroup> {
        MediumGroup::ALL
            .into_iter()
            .filter(|group| self.held.contains(group))
            .collect()
    }

    /// Returns the chain for `group`.
    #[must_use]
    pub fn chain(
        &self,
        group: MediumGroup,
        music: &Arc<VerifierChain>,
    ) -> Option<Arc<VerifierChain>> {
        if group == MediumGroup::Music {
            Some(Arc::clone(music))
        } else {
            self.chains.get(&group).map(Arc::clone)
        }
    }

    /// Returns the chain for publisher container feeds.
    #[must_use]
    pub fn publisher_chain(&self) -> Arc<VerifierChain> {
        Arc::clone(&self.publisher_chain)
    }

    /// Gives the largest request body size held by this node.
    #[must_use]
    pub fn max_body_bytes(&self) -> usize {
        self.held
            .iter()
            .map(|group| ingest_limits(*group).body_bytes)
            .max()
            .unwrap_or_else(|| ingest_limits(MediumGroup::Music).body_bytes)
    }
}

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
    /// The publisher container chain, with `feed_guid` as its default.
    pub publisher_chain: Option<String>,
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
        let settings = Self::from_vars(&vars)?;
        settings.check_music_podcast()?;
        Ok(settings)
    }

    /// Checks that an open group `podcast` runs `music_podcast` (ADR 0114
    /// §1.4). [`Self::from_env`] runs this check at start-up.
    /// [`Self::from_vars`] does not run it, so a test of a group mechanism
    /// can use a short chain.
    ///
    /// # Errors
    ///
    /// Returns the message of ADR 0114 §1.4 when the chain of an open group
    /// `podcast` does not name `music_podcast`.
    pub fn check_music_podcast(&self) -> Result<(), String> {
        let refused = self.groups.iter().any(|settings| {
            settings.group == MediumGroup::Podcast
                && settings.admission == Admission::Open
                && !settings
                    .chain
                    .as_deref()
                    .unwrap_or_default()
                    .split(',')
                    .any(|name| name.trim() == "music_podcast")
        });
        if refused {
            return Err(
                "ADR 0114 §1.4: the open group podcast needs music_podcast in \
                        VERIFIER_CHAIN_PODCAST. Add music_podcast to the chain."
                    .into(),
            );
        }
        Ok(())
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
                if name.as_str() == "VERIFIER_CHAIN_PUBLISHER" {
                    continue;
                }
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
        let publisher_chain = vars
            .get("VERIFIER_CHAIN_PUBLISHER")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(|text| {
                ChainSpec::parse_checked(text)
                    .map(|spec| spec.names.join(","))
                    .map_err(|err| format!("{err} (VERIFIER_CHAIN_PUBLISHER)"))
            })
            .transpose()?;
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
                Some("content_hash,feed_guid,podcast_support,music_podcast,enclosure_type".into())
            } else {
                None
            };
            groups.push(GroupSettings {
                group,
                admission,
                chain,
            });
        }
        Ok(Self {
            groups,
            publisher_chain,
        })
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
