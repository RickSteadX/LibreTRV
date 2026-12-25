//! A class's animation set (`models/<set>.gsf`, a Granny file of stored sections): which
//! animation files a state of its state machine plays.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{GrannyError, GrannyFile, Kind, Object, Ref};

/// How deep the state machine is walked (the install's deepest is under 20).
const MAX_DEPTH: usize = 48;
/// How many nodes are visited at most (the largest set has under 2,000).
const MAX_NODES: usize = 20_000;

/// One animation-source node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The names of the nodes above it, from the root, and its own last.
    pub path: Vec<String>,
    /// The install path of its file (`models/<name>.gr2`).
    pub file: String,
}

/// An animation set with its sources and its nodes by name, so that finding a state does not walk
/// the state machine again.
#[derive(Debug)]
pub struct AnimationSet {
    file: GrannyFile,
    /// Its animation sources ([`sources`]).
    pub sources: Vec<Source>,
    /// Its nodes by ASCII-lowercased name.
    nodes: HashMap<String, Named>,
    /// What stopped the walk over the nodes, when it did not reach them all.
    cut: Option<GrannyError>,
}

/// The type and place of the first node of a name, in tree order.
#[derive(Debug)]
struct Named {
    first: (Ref, Ref),
    /// The first whose parent is the `Ability` state machine.
    ability: Option<(Ref, Ref)>,
}

impl AnimationSet {
    /// Reads the set in `file`.
    pub fn read(file: GrannyFile) -> Result<Self, GrannyError> {
        let sources = sources(&file)?;
        let mut nodes = HashMap::new();
        let machine = file
            .root_object()
            .expect("StateMachine", Kind::VariantReference)?
            .as_variant()?
            .ok_or(GrannyError::Missing("StateMachine"))?;
        let cut = index(&machine, "", 0, &mut nodes, &mut 0).err();
        Ok(Self {
            file,
            sources,
            nodes,
            cut,
        })
    }

    /// What the state `state` plays ([`state_files`]).
    #[must_use]
    pub fn files(&self, state: &str) -> Vec<(String, String)> {
        state_files(&self.sources, state)
    }

    /// The node of the state `state` in the set's state machine: under `Ability`, else anywhere
    /// (as [`state_files`] finds it); `None` when the set lacks it.
    fn state(&self, state: &str) -> Result<Option<Object<'_>>, GrannyError> {
        let named = self.nodes.get(&state.to_ascii_lowercase());
        let at = match (named.and_then(|named| named.ability), &self.cut) {
            (Some(at), _) => Some(at),
            (None, Some(cut)) => return Err(cut.clone()),
            (None, None) => named.map(|named| named.first),
        };
        Ok(at.map(|(ty, at)| self.file.object(ty, at)))
    }
}

/// Every animation-source node of a `.gsf`, in tree order.
pub fn sources(file: &GrannyFile) -> Result<Vec<Source>, GrannyError> {
    let root = file.root_object();
    let set = root
        .expect("AnimationSets", Kind::ArrayOfReferences)?
        .as_array()?
        .into_iter()
        .next()
        .ok_or(GrannyError::Missing("AnimationSets"))?;
    let specs = set
        .expect("AnimationSpecs", Kind::ReferenceToArray)?
        .as_array()?;
    let mut files = Vec::with_capacity(specs.len());
    for spec in specs {
        // A spec may have no source (neon_ninja.gsf); a node using it is an error.
        let file = match spec
            .expect("SourceReference", Kind::Reference)?
            .as_reference()?
        {
            Some(source) => {
                let name = source.string("SourceFilename")?;
                let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
                Some(format!("models/{base}"))
            }
            None => None,
        };
        files.push(file);
    }
    let machine = root
        .expect("StateMachine", Kind::VariantReference)?
        .as_variant()?
        .ok_or(GrannyError::Missing("StateMachine"))?;
    let mut out = Vec::new();
    let mut visited = 0usize;
    walk(&machine, &mut Vec::new(), &files, &mut out, &mut visited)?;
    Ok(out)
}

fn walk(
    node: &Object<'_>,
    path: &mut Vec<String>,
    files: &[Option<String>],
    out: &mut Vec<Source>,
    visited: &mut usize,
) -> Result<(), GrannyError> {
    *visited += 1;
    if *visited > MAX_NODES || path.len() > MAX_DEPTH {
        return Err(GrannyError::Limit("state machine size"));
    }
    let name = match node.field("nodeToken")? {
        Some(token) => match token.as_reference()? {
            Some(token) => token.string("Name")?.to_owned(),
            None => String::new(),
        },
        None => String::new(),
    };
    path.push(name);
    if let Some(source) = node.field("anim_sourceToken")?
        && let Some(source) = source.as_reference()?
        && let Some(slot) = source
            .expect("AnimationSlot", Kind::Reference)?
            .as_reference()?
    {
        let index = usize::try_from(slot.int("SlotIndex")?)
            .map_err(|_| GrannyError::Type("negative animation slot"))?;
        let file = files
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(GrannyError::Type("animation slot without a source file"))?;
        out.push(Source {
            path: path.clone(),
            file: file.clone(),
        });
    }
    if let Some(container) = node.field("containerToken")?
        && let Some(container) = container.as_reference()?
    {
        for child in container
            .expect("ChildTokens", Kind::ReferenceToArray)?
            .as_array()?
        {
            if let Some(child) = child
                .expect("Variant", Kind::VariantReference)?
                .as_variant()?
            {
                walk(&child, path, files, out, visited)?;
            }
        }
    }
    path.pop();
    Ok(())
}

/// What the state `state` plays, per animation-source node under the first node named `state`
/// whose parent is the `Ability` state machine. Every ability state of the install's class sets
/// is there. Else it looks under any node named `state`. For each such node it gives the name of
/// the node right under the state and the file, in variant name order. That name is its variant:
/// the knight's `melee_swing` and `melee_swing_1`, or the state's own name when the source hangs
/// on it directly.
#[must_use]
pub fn state_files(sources: &[Source], state: &str) -> Vec<(String, String)> {
    let under = |ability_only: bool| -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = Vec::new();
        for source in sources {
            let at = source.path.windows(2).position(|w| {
                w[1].eq_ignore_ascii_case(state) && (!ability_only || w[0] == "Ability")
            });
            let Some(at) = at else { continue };
            // path[at + 1] is the state; the variant is the node under it, unless that is the
            // source itself.
            let variant = match source.path.get(at + 2) {
                Some(v) if at + 3 < source.path.len() => v.clone(),
                _ => source.path[at + 1].clone(),
            };
            let entry = (variant, source.file.clone());
            if !found.contains(&entry) {
                found.push(entry);
            }
        }
        found.sort();
        found
    };
    let found = under(true);
    if found.is_empty() {
        under(false)
    } else {
        found
    }
}

/// How a state's variants follow each other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StateCycle {
    /// The variant it starts at when entered anew.
    pub start: String,
    /// Each variant's next: the one a new request of the state goes on to.
    pub next: BTreeMap<String, String>,
    /// The variants whose animation's end leaves the state (for `idle`); a variant not here
    /// plays on, looping, until the next request.
    pub exit_on_end: BTreeSet<String>,
}

/// The cycle of the state `state` (as [`state_files`] finds it: under `Ability`, else anywhere),
/// `None` when it is no state machine of variants (a single animation).
pub fn state_cycle(set: &AnimationSet, state: &str) -> Result<Option<StateCycle>, GrannyError> {
    let Some(node) = set.state(state)? else {
        return Ok(None);
    };
    let Some(machine) = node.field("state_machineToken")? else {
        return Ok(None);
    };
    let Some(machine) = machine.as_reference()? else {
        return Ok(None);
    };
    let children = children(&node)?;
    let start = usize::try_from(machine.int("StartState")?)
        .ok()
        .and_then(|index| children.get(index))
        .and_then(|child| name_of(child).transpose())
        .transpose()?
        .ok_or(GrannyError::Type(
            "a state machine's start state out of range",
        ))?;
    let mut cycle = StateCycle {
        start,
        ..StateCycle::default()
    };
    let mut names = Vec::with_capacity(children.len());
    for child in &children {
        let Some(name) = name_of(child)? else {
            continue;
        };
        for (kind, transition) in transitions(child)? {
            let token = transition
                .expect("transitionToken", Kind::Reference)?
                .as_reference()?
                .ok_or(GrannyError::Missing("transitionToken"))?;
            if kind == "ContextUID_tr_onrequest"
                && token.string("Name")?.eq_ignore_ascii_case(state)
            {
                let end = token
                    .expect("EndNode", Kind::VariantReference)?
                    .as_variant()?
                    .map(|end| name_of(&end))
                    .transpose()?
                    .flatten()
                    .ok_or(GrannyError::Missing("EndNode"))?;
                cycle.next.insert(name.clone(), end);
            }
        }
        names.push(name);
    }
    for (kind, transition) in transitions(&node)? {
        if kind != "ContextUID_tr_onsubloop" {
            continue;
        }
        let sub = transition
            .expect("tr_onsubloopToken", Kind::Reference)?
            .as_reference()?
            .ok_or(GrannyError::Missing("tr_onsubloopToken"))?
            .expect("Subnode", Kind::VariantReference)?
            .as_variant()?;
        match sub {
            Some(sub) => {
                if let Some(name) = name_of(&sub)? {
                    cycle.exit_on_end.insert(name);
                }
            }
            // No subnode: the end of any.
            None => cycle.exit_on_end.extend(names.iter().cloned()),
        }
    }
    Ok(Some(cycle))
}

/// The variants of the state `state` (found as [`state_cycle`] finds it) that play at the attack
/// speed. Those are the ones whose blend graph routes its pose through a `Time shift` whose
/// `TimeScale` is the graph's own `Attack Rate` input. In the sets, the swings' graphs do. The
/// knight's `melee_slam` takes its pose straight from its animation and plays at speed 1, as the
/// real client showed.
pub fn scaled_variants(set: &AnimationSet, state: &str) -> Result<BTreeSet<String>, GrannyError> {
    let Some(node) = set.state(state)? else {
        return Ok(BTreeSet::new());
    };
    let variants = if node.field("state_machineToken")?.is_some() {
        children(&node)?
    } else {
        vec![node]
    };
    let mut scaled = BTreeSet::new();
    for variant in variants {
        let Some(name) = name_of(&variant)? else {
            continue;
        };
        let inputs = edges(&variant)?;
        let rate = inputs.iter().position(|(edge, _, _)| edge == "Attack Rate");
        let Some(rate) = rate else { continue };
        for child in children(&variant)? {
            let timeshift = child
                .fields()?
                .first()
                .is_some_and(|field| field.member.name == "ContextUID_timeshift");
            if !timeshift {
                continue;
            }
            let fed = edges(&child)?.into_iter().any(|(edge, other, at)| {
                edge == "TimeScale"
                    && other.as_deref() == Some(name.as_str())
                    && usize::try_from(at).ok() == Some(rate)
            });
            if fed {
                scaled.insert(name.clone());
            }
        }
    }
    Ok(scaled)
}

/// The node the state `state` (found as [`state_cycle`] finds it) goes on to when its animation
/// ends. That's its `tr_onloop`'s end node, as the chloromancer bulb's `spin_begin` goes to
/// `spin_cycle`. `None` when it has none, and so loops.
pub fn on_loop(set: &AnimationSet, state: &str) -> Result<Option<String>, GrannyError> {
    match set.state(state)? {
        Some(node) => looped(&node),
        None => Ok(None),
    }
}

/// What the state machine `state` (found as [`state_cycle`] finds it) plays when entered anew.
/// That is its `StartState`, then each one's `tr_onloop` end within it, until one comes again
/// or has none, which loops. In the Dreadnought's set, its `leap_prep_begin` starts at its own
/// `leap_prep_begin`, then `leap_prep_cycle`. Empty for a state that is no state machine.
pub fn entered(set: &AnimationSet, state: &str) -> Result<Vec<String>, GrannyError> {
    let Some(node) = set.state(state)? else {
        return Ok(Vec::new());
    };
    let machine = node
        .field("state_machineToken")?
        .map(|machine| machine.as_reference());
    let Some(machine) = machine.transpose()?.flatten() else {
        return Ok(Vec::new());
    };
    let children = children(&node)?;
    let names = (children.iter().map(name_of)).collect::<Result<Vec<_>, _>>()?;
    let start = usize::try_from(machine.int("StartState")?).ok();
    let mut at = start.filter(|&start| start < children.len());
    let mut played: Vec<String> = Vec::new();
    while let Some(index) = at.take() {
        let Some(name) = names[index].clone().filter(|name| !played.contains(name)) else {
            break;
        };
        played.push(name);
        let next = looped(&children[index])?;
        at = next.and_then(|next| names.iter().position(|name| name.as_ref() == Some(&next)));
    }
    Ok(played)
}

/// The node `node`'s `tr_onloop` goes on to ([`on_loop`]); `None` without one.
fn looped(node: &Object<'_>) -> Result<Option<String>, GrannyError> {
    let Some((_, transition)) = transitions(node)?
        .into_iter()
        .find(|(kind, _)| kind == "ContextUID_tr_onloop")
    else {
        return Ok(None);
    };
    let end = transition
        .expect("transitionToken", Kind::Reference)?
        .as_reference()?
        .ok_or(GrannyError::Missing("transitionToken"))?
        .expect("EndNode", Kind::VariantReference)?
        .as_variant()?
        .ok_or(GrannyError::Missing("EndNode"))?;
    name_of(&end)
}

/// The animation source whose text events the state `state` (found as [`state_cycle`] finds it)
/// hands on. That is the node its `Ability` output comes from, through the nodes between. In
/// the sets, the Spike Walker's `move_forward` shows its walk or its run by its `Aggro`, and
/// hands on its walk's events either way. `None` when that output reaches no source.
pub fn event_source(set: &AnimationSet, state: &str) -> Result<Option<String>, GrannyError> {
    let mut at = set.state(state)?;
    for _ in 0..MAX_DEPTH {
        let Some(node) = at.take() else { break };
        if node.field("anim_sourceToken")?.is_some() {
            return name_of(&node);
        }
        let token = node.field("nodeToken")?.map(|token| token.as_reference());
        let edges = token.transpose()?.flatten().map(|t| t.field("InputEdges"));
        let edges = edges.transpose()?.flatten().map(|edges| edges.as_array());
        for edge in edges.transpose()?.unwrap_or_default() {
            if edge.string("EdgeName")? == "Ability"
                && let Some(other) = edge.field("OtherNode")?
            {
                at = other.as_variant()?;
                break;
            }
        }
    }
    Ok(None)
}

/// Reads a node's input edges, each with its name, the node it comes from and the edge index in
/// that node.
fn edges(node: &Object<'_>) -> Result<Vec<(String, Option<String>, i32)>, GrannyError> {
    let Some(token) = node.field("nodeToken")? else {
        return Ok(Vec::new());
    };
    let Some(token) = token.as_reference()? else {
        return Ok(Vec::new());
    };
    let Some(list) = token.field("InputEdges")? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for edge in list.as_array()? {
        let other = match edge.field("OtherNode")? {
            Some(other) => match other.as_variant()? {
                Some(other) => name_of(&other)?,
                None => None,
            },
            None => None,
        };
        out.push((
            edge.string("EdgeName")?.to_owned(),
            other,
            edge.int("OtherNodeEdge")?,
        ));
    }
    Ok(out)
}

/// Notes `node` and those under it in `nodes`; `above` is its parent's name.
fn index(
    node: &Object<'_>,
    above: &str,
    depth: usize,
    nodes: &mut HashMap<String, Named>,
    visited: &mut usize,
) -> Result<(), GrannyError> {
    *visited += 1;
    if *visited > MAX_NODES || depth > MAX_DEPTH {
        return Err(GrannyError::Limit("state machine size"));
    }
    let name = name_of(node)?.unwrap_or_default();
    let place = (node.ty, node.at);
    let named = nodes.entry(name.to_ascii_lowercase()).or_insert(Named {
        first: place,
        ability: None,
    });
    if above == "Ability" {
        named.ability.get_or_insert(place);
    }
    for child in children(node)? {
        index(&child, &name, depth + 1, nodes, visited)?;
    }
    Ok(())
}

/// A node's name (`nodeToken.Name`).
fn name_of(node: &Object<'_>) -> Result<Option<String>, GrannyError> {
    Ok(match node.field("nodeToken")? {
        Some(token) => match token.as_reference()? {
            Some(token) => Some(token.string("Name")?.to_owned()),
            None => None,
        },
        None => None,
    })
}

/// A node's children, in their container's order.
fn children<'a>(node: &Object<'a>) -> Result<Vec<Object<'a>>, GrannyError> {
    let Some(container) = node.field("containerToken")? else {
        return Ok(Vec::new());
    };
    let Some(container) = container.as_reference()? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for child in container
        .expect("ChildTokens", Kind::ReferenceToArray)?
        .as_array()?
    {
        if let Some(child) = child
            .expect("Variant", Kind::VariantReference)?
            .as_variant()?
        {
            out.push(child);
        }
    }
    Ok(out)
}

/// Reads a node's transitions, each with the tag of its type (the name of the type's first
/// member: `ContextUID_tr_onrequest`, `ContextUID_tr_onsubloop`...).
fn transitions<'a>(node: &Object<'a>) -> Result<Vec<(String, Object<'a>)>, GrannyError> {
    let Some(token) = node.field("nodeToken")? else {
        return Ok(Vec::new());
    };
    let Some(token) = token.as_reference()? else {
        return Ok(Vec::new());
    };
    let Some(list) = token.field("Transitions")? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in list.as_array()? {
        let Some(transition) = item
            .expect("Variant", Kind::VariantReference)?
            .as_variant()?
        else {
            continue;
        };
        let tag = transition
            .fields()?
            .first()
            .map_or("", |field| field.member.name)
            .to_owned();
        out.push((tag, transition));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(path: &[&str], file: &str) -> Source {
        Source {
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            file: file.to_owned(),
        }
    }

    #[test]
    fn state_plays_child_sources() {
        let sources = [
            source(
                &["Root", "Movement", "idle", "unarmed_idle"],
                "models/a@unarmed_idle.gr2",
            ),
            source(
                &["Root", "Ability", "melee_swing", "melee_swing", "s"],
                "models/a@swing.gr2",
            ),
            source(
                &["Root", "Ability", "melee_swing", "melee_swing_1", "s"],
                "models/a@swing_1.gr2",
            ),
            source(
                &["Root", "Ability", "melee_swing", "melee_swing_1", "t"],
                "models/a@swing_1.gr2",
            ),
            source(&["Root", "Other", "whirlwind", "w"], "models/a@spin.gr2"),
        ];
        let pair = |v: &str, f: &str| (v.to_owned(), f.to_owned());
        assert_eq!(
            state_files(&sources, "melee_swing"),
            [
                pair("melee_swing", "models/a@swing.gr2"),
                pair("melee_swing_1", "models/a@swing_1.gr2")
            ]
        );
        assert_eq!(
            state_files(&sources, "whirlwind"),
            [pair("whirlwind", "models/a@spin.gr2")]
        );
        assert!(state_files(&sources, "nothing").is_empty());
        // Whatever the case asked, each variant under its own name.
        assert_eq!(
            state_files(&sources, "MELEE_SWING"),
            state_files(&sources, "melee_swing")
        );
        assert_eq!(
            state_files(&sources, "WhirlWind"),
            [pair("whirlwind", "models/a@spin.gr2")]
        );
    }
}
