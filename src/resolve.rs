// Versions, the conditions mods put on each other, and choosing a set of versions that holds
// together.
// - The version grammar is one, shared with Core (modpack.lua P.version), and both are tested
//   against the same cases (candidate/runtime-source/Core/tests/versions.txt):
//   "N.N.N" a release, ordered by its numbers; "N.N.N-nightly.<stamp>" a nightly, ordered by its
//   stamp below its release; "N.N.N-dev.<yyyymmddhhmm>+<8 hex>" a local build (registry.rs): dated
//   like a nightly (user 22.11, TODO 173) by when its content first came into the library, and that
//   content's hash - the build is its hash (the same content dated otherwise on another machine is
//   the same build); counted as its release number. A number has 1-9 digits, a nightly's stamp 1-18,
//   a build's date 12, the whole at most 40 characters. Any other version (an alpha) is listed and
//   chosen only by hand, never by a track; the game never publishes one.
// - A condition is terms separated by spaces, all of which must hold: "0.5.1" (exactly),
//   "0.5.*" / "0.*" (those numbers), ">=0.4", "<=0.6.*". An alpha or a nightly meets only a term
//   naming it, a nightly term is met by its own release or a newer one, and an empty condition by
//   any version (a local build's needs: its manifest names only the mods).
// - A mod is named "owner/repo:id"; in a mod's needs a bare id means its own source. A mod no
//   source has is "local:<folder>". A local build is a version of its mod, like any other.
use crate::mods::{Index, Mod};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub type Release = [u64; 3];

/// What a version is, by the grammar.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Release(Release),
    Nightly(Release, u64),
    /// Its release, date and content hash.
    Dev(Release, u64, String),
}

fn digits(text: &str, most: usize) -> Option<u64> {
    (!text.is_empty() && text.len() <= most && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

pub fn parse(v: &str) -> Option<Parsed> {
    if v.len() > 40 { return None }
    let (base, rest) = v.split_once('-').map_or((v, None), |(b, r)| (b, Some(r)));
    let mut parts = base.split('.');
    let r = [digits(parts.next()?, 9)?, digits(parts.next()?, 9)?, digits(parts.next()?, 9)?];
    if parts.next().is_some() { return None }
    let Some(rest) = rest else { return Some(Parsed::Release(r)) };
    if let Some(stamp) = rest.strip_prefix("nightly.") { return Some(Parsed::Nightly(r, digits(stamp, 18)?)) }
    let (date, hash) = rest.strip_prefix("dev.")?.split_once('+')?;
    let date = (date.len() == 12).then(|| digits(date, 12)).flatten()?;
    (hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then(|| Parsed::Dev(r, date, hash.to_string()))
}

pub fn release(v: &str) -> Option<Release> {
    match parse(v)? { Parsed::Release(r) => Some(r), _ => None }
}

pub fn nightly(v: &str) -> Option<(Release, u64)> {
    match parse(v)? { Parsed::Nightly(r, s) => Some((r, s)), _ => None }
}

/// Is it a local build ("0.6.0-dev.<date>+<hash>")?
pub fn dev(v: &str) -> bool { matches!(parse(v), Some(Parsed::Dev(..))) }

/// A local build's date and content hash.
pub fn build_of(v: &str) -> Option<(u64, String)> {
    match parse(v)? { Parsed::Dev(_, date, hash) => Some((date, hash)), _ => None }
}

/// The release a version is of ("0.6.0" of a nightly or a local build of 0.6.0).
pub fn base(v: &str) -> Option<Release> {
    match parse(v)? { Parsed::Release(r) | Parsed::Nightly(r, _) | Parsed::Dev(r, ..) => Some(r) }
}

/// The number a version counts as in conditions: a release's, or a local build's release.
fn number(v: &str) -> Option<Release> {
    if nightly(v).is_some() { None } else { base(v) }
}

/// The newest nightly of a mod.
pub fn newest_nightly(m: &Mod) -> Option<&str> {
    m.versions.keys().filter_map(|v| nightly(v).map(|n| (n, v.as_str()))).max().map(|(_, v)| v)
}

/// Where a source's version stands in time: a release after the nightlies that led to it.
pub fn chronology(v: &str) -> Option<(Release, u64)> {
    release(v).map(|r| (r, u64::MAX)).or_else(|| nightly(v))
}

/// What following a track means now: "latest" the newest release, "nightly" the newest of the
/// nightlies and releases.
pub fn track(m: &Mod, track: &str) -> Option<String> {
    let newest = |include_nightlies: bool| m.versions.keys()
        .filter(|v| include_nightlies || release(v).is_some())
        .filter_map(|v| chronology(v).map(|c| (c, v.clone())))
        .max().map(|(_, v)| v);
    match track { "latest" => newest(false), "nightly" => newest(true), _ => None }
}

/// A version pattern: up to three numbers, "*" for any.
fn pattern(text: &str) -> Option<Vec<Option<u64>>> {
    let parts: Vec<Option<u64>> = text.split('.')
        .map(|part| if part == "*" { Some(None) } else { digits(part, 9).map(Some) })
        .collect::<Option<_>>()?;
    (1..=3).contains(&parts.len()).then_some(parts)
}

/// How a release compares with a pattern: Less below all it covers, Equal covered, Greater above.
fn against(r: Release, p: &[Option<u64>]) -> Ordering {
    for (i, want) in p.iter().enumerate() {
        match want {
            None => return Ordering::Equal,
            Some(want) if r[i] != *want => return r[i].cmp(want),
            _ => {}
        }
    }
    Ordering::Equal
}

/// Does a version meet a condition? An unreadable condition is never met.
pub fn meets(version: &str, condition: &str) -> bool {
    condition.split_whitespace().all(|term| term_holds(version, term))
}

fn term_holds(version: &str, term: &str) -> bool {
    if let Some((op, rest)) = term.strip_prefix(">=").map(|r| (">=", r))
        .or_else(|| term.strip_prefix("<=").map(|r| ("<=", r))) {
        let (Some(r), Some(p)) = (number(version), pattern(rest)) else { return false };
        let side = against(r, &p);
        return if op == ">=" { side != Ordering::Less } else { side != Ordering::Greater };
    }
    if term == version { return true }
    // (a nightly term is met by its own release or a newer one)
    if let (Some((base, _)), Some(r)) = (nightly(term), number(version)) {
        return r >= base;
    }
    let (Some(r), Some(p)) = (number(version), pattern(term)) else { return false };
    against(r, &p) == Ordering::Equal
}

/// "owner/repo:id" from a need written in a mod of `source`.
pub fn need_key(need: &str, source: &str) -> String {
    if need.contains(':') { need.to_string() } else { format!("{source}:{need}") }
}

pub fn split(key: &str) -> (&str, &str) {
    key.split_once(':').unwrap_or(("", key))
}

/// All sources' indexes together.
pub struct Catalog<'a> {
    pub indexes: &'a BTreeMap<String, Index>,
}

impl<'a> Catalog<'a> {
    pub fn get(&self, key: &str) -> Option<&'a Mod> {
        let (source, id) = split(key);
        self.indexes.get(source)?.mods.get(id)
    }
    /// The mod a source lists with this folder (its first).
    pub fn by_folder(&self, folder: &str) -> Option<String> {
        self.indexes.iter().flat_map(|(source, index)| index.mods.iter().map(move |(id, m)| (source, id, m)))
            .find(|(_, _, m)| m.folders.first().is_some_and(|f| f.eq_ignore_ascii_case(folder)))
            .map(|(source, id, _)| format!("{source}:{id}"))
    }
    /// What a version of a mod needs: key -> condition.
    pub fn needs(&self, key: &str, version: &str) -> Vec<(String, String)> {
        let (source, _) = split(key);
        self.get(key)
            .and_then(|m| m.versions.get(version))
            .map(|v| v.needs.iter().map(|(n, c)| (need_key(n, source), c.clone())).collect())
            .unwrap_or_default()
    }
}

/// What only the library has: key -> version -> what it needs (key -> condition, "" for any).
pub type Builds = BTreeMap<String, BTreeMap<String, Vec<(String, String)>>>;

/// Every version that can be had: the sources' and those only the library has (registry::offer
/// puts it together, for the app and its tests alike).
pub struct Offer<'a> {
    pub catalog: Catalog<'a>,
    pub builds: Builds,
}

impl Offer<'_> {
    pub fn has(&self, key: &str, version: &str) -> bool {
        self.builds.get(key).is_some_and(|b| b.contains_key(version))
            || self.catalog.get(key).is_some_and(|m| m.versions.contains_key(version))
    }
    pub fn needs(&self, key: &str, version: &str) -> Vec<(String, String)> {
        match self.builds.get(key).and_then(|b| b.get(version)) {
            Some(needs) => needs.clone(),
            None => self.catalog.needs(key, version),
        }
    }
}

/// A problem of a set: `key`'s version does not hold with what it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub key: String,
    pub needs: Option<String>,
    pub text: String,
}

/// Problems of a chosen set (key -> version).
pub fn check(offer: &Offer, chosen: &BTreeMap<String, String>) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (key, version) in chosen {
        if !offer.has(key, version) {
            let text = if offer.catalog.get(key).is_none() && !offer.builds.contains_key(key) { "neither its source nor your library has it".to_string() }
                else { format!("version {version} is neither in its source nor in your library") };
            problems.push(Problem { key: key.clone(), needs: None, text });
            continue;
        }
        for (need, condition) in offer.needs(key, version) {
            let id = split(&need).1;
            match chosen.get(&need) {
                None => problems.push(Problem { key: key.clone(), needs: Some(need.clone()),
                    text: format!("needs {id} {condition}").trim_end().to_string() }),
                Some(have) if !meets(have, &condition) => problems.push(Problem { key: key.clone(), needs: Some(need.clone()),
                    text: format!("needs {id} {condition}, chosen {have}") }),
                _ => {}
            }
        }
    }
    problems
}

/// One change a proposal makes, with why.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub why: String,
}

/// How many placements a search may try before it gives up (and says so, not "no set holds").
const STEPS: usize = 200_000;
pub const TOO_MANY: &str = "too many combinations to try: choose the versions of more mods yourself";

/// A set that holds together around the player's own choices (`fixed`: key -> version, or None
/// for "remove"), starting from `current`. Every version of every mod involved is tried (a search
/// with backtracking): the fixed choices stay, every installed mod stays and keeps its version
/// where it can, a mod that has to move takes the newest release that works, else the newest
/// nightly, and what the set needs and does not have is added the same way. A local build is
/// never chosen for the player: it stays while it fits and gives way to its source's versions.
/// Returns the set and its changes, or the problems of the choices as they are when no set holds.
pub fn propose(offer: &Offer, current: &BTreeMap<String, String>, fixed: &BTreeMap<String, Option<String>>)
               -> Result<(BTreeMap<String, String>, Vec<Change>), Vec<Problem>> {
    let mut search = Search { offer, current, fixed, steps: 0 };
    let wanted: Vec<String> = current.keys().filter(|k| !fixed.contains_key(*k)).cloned().collect();
    let mut set = BTreeMap::new();
    if search.place(&mut set, &wanted).is_err() {
        if search.steps > STEPS { return Err(vec![Problem { key: String::new(), needs: None, text: TOO_MANY.into() }]) }
        let mut tried = current.clone();
        for (key, version) in fixed {
            match version { Some(v) => { tried.insert(key.clone(), v.clone()); } None => { tried.remove(key); } }
        }
        let problems = check(offer, &tried);
        return Err(if problems.is_empty() { vec![Problem { key: String::new(), needs: None,
            text: "no set of versions holds these choices together".into() }] } else { problems });
    }
    let mut changes = Vec::new();
    let keys: BTreeSet<&String> = current.keys().chain(set.keys()).collect();
    for key in keys {
        let (from, to) = (current.get(key), set.get(key));
        if from == to { continue }
        let why = if fixed.contains_key(key) { "your choice".to_string() } else {
            // (a mod of the set that needs it: one the player chose, else one that moved, else any)
            let mut needed: Vec<(bool, bool, String)> = set.iter()
                .flat_map(|(k, v)| offer.needs(k, v).into_iter().filter(|(n, _)| n == key)
                    .map(|(_, c)| (!fixed.contains_key(k), current.get(k) == set.get(k), format!("{} needs {c}", split(k).1).trim_end().to_string())).collect::<Vec<_>>())
                .collect();
            needed.sort();
            needed.into_iter().next().map(|(_, _, text)| text).unwrap_or_else(|| "works with the new versions".into())
        };
        changes.push(Change { key: key.clone(), from: from.cloned(), to: to.cloned(), why });
    }
    Ok((set, changes))
}

struct Search<'a, 'c> {
    offer: &'a Offer<'c>,
    current: &'a BTreeMap<String, String>,
    fixed: &'a BTreeMap<String, Option<String>>,
    steps: usize,
}

/// The placed mods a failure comes from: going back over a mod not among them changes nothing.
type Conflict = BTreeSet<String>;

impl Search<'_, '_> {
    /// The versions a mod may take, the most wanted first.
    fn versions(&self, key: &str) -> Vec<String> {
        if let Some(choice) = self.fixed.get(key) { return choice.iter().cloned().collect() }
        let current = self.current.get(key).filter(|v| self.offer.has(key, v));
        let mut others: Vec<(bool, (Release, u64), String)> = self.offer.catalog.get(key).into_iter()
            .flat_map(|m| m.versions.keys())
            .filter(|v| Some(*v) != current)
            .filter_map(|v| chronology(v).map(|c| (release(v).is_some(), c, v.clone())))
            .collect();
        others.sort_by(|a, b| b.cmp(a));
        current.cloned().into_iter().chain(others.into_iter().map(|(_, _, v)| v)).collect()
    }

    /// The placed mods `key` at `version` does not hold with (its needs, and theirs on it); empty: it fits.
    fn clash(&self, set: &BTreeMap<String, String>, key: &str, version: &str) -> Conflict {
        let mut out: Conflict = self.offer.needs(key, version).into_iter()
            .filter(|(need, c)| set.get(need).is_some_and(|have| !meets(have, c)))
            .map(|(need, _)| need).collect();
        out.extend(set.iter().filter(|(k, v)| self.offer.needs(k, v).iter().any(|(n, c)| n == key && !meets(version, c)))
            .map(|(k, _)| k.clone()));
        out
    }

    /// Places the player's choices, then every need of the placed mods, then the installed mods
    /// (`wanted`), trying versions in order. A failure tells which placed mods it comes from, and
    /// the search goes back straight to the latest of them (a mod with no fitting version does not
    /// make every unrelated mod before it try all its versions).
    fn place(&mut self, set: &mut BTreeMap<String, String>, wanted: &[String]) -> Result<(), Conflict> {
        self.steps += 1;
        // (an empty conflict: no going back helps - the search ends)
        if self.steps > STEPS { return Err(Conflict::new()) }
        let choice = self.fixed.iter().find(|(k, v)| v.is_some() && !set.contains_key(*k)).map(|(k, _)| (k.clone(), Conflict::new()));
        let missing = || set.iter().flat_map(|(k, v)| self.offer.needs(k, v)).map(|(need, _)| need)
            .find(|need| !set.contains_key(need))
            .map(|need| {
                let by: Conflict = set.iter().filter(|(k, v)| self.offer.needs(k, v).iter().any(|(n, _)| *n == need)).map(|(k, _)| k.clone()).collect();
                (need, by)
            });
        let next = choice.or_else(missing).or_else(|| wanted.iter().find(|k| !set.contains_key(*k)).map(|k| (k.clone(), Conflict::new())));
        let Some((key, mut conflict)) = next else { return Ok(()) };
        for version in self.versions(&key) {
            if !self.offer.has(&key, &version) { continue }
            let clash = self.clash(set, &key, &version);
            if !clash.is_empty() { conflict.extend(clash); continue }
            set.insert(key.clone(), version);
            match self.place(set, wanted) {
                Ok(()) => return Ok(()),
                Err(below) => {
                    set.remove(&key);
                    if !below.contains(&key) { return Err(below) }
                    conflict.extend(below.into_iter().filter(|k| *k != key));
                }
            }
        }
        Err(conflict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::Version;

    fn index(mods: &[(&str, &[(&str, &[(&str, &str)])])]) -> Index {
        let mut index = Index::default();
        for (id, versions) in mods {
            let mut m = Mod::default();
            for (v, needs) in *versions {
                let mut version = Version::default();
                for (n, c) in *needs { version.needs.insert(n.to_string(), c.to_string()); }
                m.versions.insert(v.to_string(), version);
            }
            index.mods.insert(id.to_string(), m);
        }
        index
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn offer<'a>(indexes: &'a BTreeMap<String, Index>, builds: &[(&str, &str, &[&str])]) -> Offer<'a> {
        let mut out = Builds::new();
        for (key, version, needs) in builds {
            out.entry(key.to_string()).or_default().insert(version.to_string(), needs.iter().map(|n| (n.to_string(), String::new())).collect());
        }
        Offer { catalog: Catalog { indexes }, builds: out }
    }

    /// How two versions compare, as Core's P.compare: in time (chronology), a local build as its release,
    /// two local builds of one release by their dates.
    fn compare(a: &str, b: &str) -> Ordering {
        let rank = |v: &str| chronology(v).or_else(|| dev(v).then(|| (base(v).unwrap(), u64::MAX))).unwrap();
        rank(a).cmp(&rank(b)).then_with(|| match (build_of(a), build_of(b)) { (Some((x, _)), Some((y, _))) => x.cmp(&y), _ => Ordering::Equal })
    }

    /// The version grammar's cases, shared with Core's Lua check (Core/tests/versions.lua reads the same file).
    #[test]
    fn grammar_shared_with_core() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../candidate/runtime-source/Core/tests/versions.txt");
        let text = std::fs::read_to_string(path).unwrap();
        let mut cases = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                ["kind", v, kind] => {
                    let got = match parse(v) { Some(Parsed::Release(_)) => "release", Some(Parsed::Nightly(..)) => "nightly", Some(Parsed::Dev(..)) => "dev", None => "none" };
                    assert_eq!(got, kind, "{line}");
                }
                ["order", a, op, b] => {
                    let want = match op { "<" => Ordering::Less, "=" => Ordering::Equal, ">" => Ordering::Greater, _ => panic!("{line}") };
                    assert_eq!(compare(a, b), want, "{line}");
                }
                ["same", a, b, same] => {
                    let got = a == b || matches!((parse(a), parse(b)), (Some(Parsed::Dev(x, _, h)), Some(Parsed::Dev(y, _, k))) if x == y && h == k);
                    assert_eq!(got, same == "yes", "{line}");
                }
                ["base", v, want] => assert_eq!(base(v).map(|r| format!("{}.{}.{}", r[0], r[1], r[2])).as_deref(), Some(want), "{line}"),
                _ => panic!("unknown case: {line}"),
            }
            cases += 1;
        }
        assert!(cases > 20, "{cases} cases");
    }

    #[test]
    fn conditions() {
        assert!(meets("0.5.1", "0.5.1"));
        assert!(meets("0.5.3", "0.5.*"));
        assert!(!meets("0.6.0", "0.5.*"));
        assert!(meets("0.6.9", ">=0.4 <=0.6.*"));
        assert!(!meets("0.7.0", ">=0.4 <=0.6.*"));
        assert!(!meets("0.3.9", ">=0.4"));
        assert!(meets("0.5.0-nightly.7", "0.5.0-nightly.7"));
        assert!(!meets("0.5.0-nightly.7", "0.5.*"));
        assert!(meets("0.5.0", "0.5.0-nightly.7"));
        assert!(!meets("0.4.9", "0.5.0-nightly.7"));
        assert!(!meets("0.5.0", ">=x"));
        assert!(!meets("0.5.0", "+0.5.0"), "a number is digits only (as in Core)");
        // A local build counts as its release; an empty condition (a manifest's need) takes any version.
        assert!(meets("0.5.1-dev.202611220000+ab12cd34", "0.5.*") && meets("0.5.0-dev.202611220000+ab12cd34", "0.5.0-nightly.7"));
        assert!(meets("0.5.0-nightly.7", "") && meets("1.0.0-alpha", ""));
    }

    #[test]
    fn tracks_and_time() {
        let mut m = Mod::default();
        for v in ["0.4.0", "0.5.0-nightly.1", "0.5.0", "0.5.1-nightly.7", "0.10.0-alpha"] { m.versions.insert(v.into(), Version::default()); }
        assert_eq!(track(&m, "latest").as_deref(), Some("0.5.0"));
        assert_eq!(track(&m, "nightly").as_deref(), Some("0.5.1-nightly.7"));
        assert!(chronology("0.5.0-nightly.1") < chronology("0.5.0"));
        assert!(chronology("0.5.0") < chronology("0.5.1-nightly.7"));
        m.versions.insert("0.5.1".into(), Version::default());
        assert_eq!(track(&m, "nightly").as_deref(), Some("0.5.1"));
    }

    #[test]
    fn proposes_needed_versions() {
        let mut indexes = BTreeMap::new();
        indexes.insert("me/mods".to_string(), index(&[
            ("core", &[("0.4.0", &[]), ("0.4.1", &[("uikit", "0.4.1")])]),
            ("uikit", &[("0.4.0", &[]), ("0.4.1", &[])]),
            ("fap", &[("0.5.0", &[("core", "0.4.0")]), ("0.5.1", &[("core", ">=0.4.1")])]),
            ("mrpp", &[("0.5.0", &[("core", "0.4.0")]), ("0.5.2", &[("core", "0.4.*")])]),
        ]));
        let offer = offer(&indexes, &[]);
        let current = map(&[("me/mods:core", "0.4.0"), ("me/mods:uikit", "0.4.0"), ("me/mods:fap", "0.5.0"), ("me/mods:mrpp", "0.5.0")]);
        let fixed = [("me/mods:fap".to_string(), Some("0.5.1".to_string()))].into_iter().collect();
        let (set, changes) = propose(&offer, &current, &fixed).unwrap();
        assert_eq!(set["me/mods:core"], "0.4.1");
        assert_eq!(set["me/mods:uikit"], "0.4.1");
        // Match Rules++ 0.5.0 wants Core 0.4.0 exactly: it moves to 0.5.2, which takes 0.4.*.
        assert_eq!(set["me/mods:mrpp"], "0.5.2");
        assert_eq!(changes.len(), 4);
    }

    #[test]
    fn everything_moves_up_with_the_choices() {
        // (live 11-21: the old release installed, Fill a Pot+ and Match Rules ++ chosen as nightlies -
        // the base and Editor tweaks have to move to nightlies too, several at once)
        const N: &str = "0.5.0-nightly.9";
        let mut indexes = BTreeMap::new();
        indexes.insert("me/core".to_string(), index(&[
            ("core", &[("0.3.3", &[]), ("0.4.0", &[]), (N, &[])]),
            ("uikit", &[("0.4.0", &[("core", "0.4.*")]), ("0.5.0-nightly.9", &[("core", N)])]),
            ("mapmarkers", &[("0.1.0", &[("core", "0.4.*"), ("uikit", "0.4.*")]), ("0.2.0-nightly.9", &[("core", N), ("uikit", "0.5.0-nightly.9")])]),
        ]));
        indexes.insert("me/mods".to_string(), index(&[
            ("et", &[("0.4.2", &[("me/core:core", "0.3.*")]), ("0.5.0", &[("me/core:core", "0.4.*")]), ("0.5.1-nightly.9", &[("me/core:core", N)])]),
            ("fap", &[("0.4.3", &[("me/core:core", "0.3.*")]), ("0.5.0", &[("me/core:core", "0.4.*"), ("me/core:mapmarkers", "0.1.*")]),
                      ("0.6.0-nightly.9", &[("me/core:core", N), ("me/core:mapmarkers", "0.2.0-nightly.9")])]),
            ("mr", &[("0.5.1", &[("me/core:core", "0.3.*")]), ("0.6.0-nightly.9", &[("me/core:core", N), ("me/core:uikit", "0.5.0-nightly.9")])]),
        ]));
        let offer = offer(&indexes, &[]);
        let current = map(&[("me/core:core", "0.3.3"), ("me/mods:et", "0.4.2"), ("me/mods:fap", "0.4.3"), ("me/mods:mr", "0.5.1")]);
        let fixed = [("me/mods:fap", "0.6.0-nightly.9"), ("me/mods:mr", "0.6.0-nightly.9")]
            .iter().map(|(k, v)| (k.to_string(), Some(v.to_string()))).collect();
        let (set, _) = propose(&offer, &current, &fixed).unwrap();
        assert_eq!(set["me/core:core"], N);
        assert_eq!(set["me/core:uikit"], "0.5.0-nightly.9");
        assert_eq!(set["me/core:mapmarkers"], "0.2.0-nightly.9");
        assert_eq!(set["me/mods:et"], "0.5.1-nightly.9");
        assert_eq!(set.len(), 6);
    }

    #[test]
    fn a_local_build_gives_way_to_its_source() {
        // (live 11-21: players had Core 0.3.2 copied in by hand and chose nightlies)
        let mut indexes = BTreeMap::new();
        indexes.insert("me/core".to_string(), index(&[("core", &[("0.3.3", &[]), ("0.5.0-nightly.9", &[])])]));
        indexes.insert("me/mods".to_string(), index(&[
            ("fap", &[("0.4.3", &[("me/core:core", "0.3.*")]), ("0.6.0-nightly.9", &[("me/core:core", "0.5.0-nightly.9")])]),
            ("old", &[("1.0.0", &[("me/core:core", "0.3.*")])]),
        ]));
        const BUILD: &str = "0.3.2-dev.202611220000+0000abcd";
        let offer = offer(&indexes, &[("me/core:core", BUILD, &[])]);
        // It stays while it fits (a build counts as its release: 0.3.*)...
        let current = map(&[("me/core:core", BUILD), ("me/mods:old", "1.0.0")]);
        let (set, changes) = propose(&offer, &current, &BTreeMap::new()).unwrap();
        assert_eq!(set, current);
        assert!(changes.is_empty());
        // ...and gives way to its source's version for the player's choice: one mod, one change.
        let fixed = [("me/mods:fap".to_string(), Some("0.6.0-nightly.9".to_string()))].into_iter().collect();
        let (set, changes) = propose(&offer, &map(&[("me/core:core", BUILD)]), &fixed).unwrap();
        assert_eq!(set.get("me/core:core").map(String::as_str), Some("0.5.0-nightly.9"));
        assert!(changes.iter().any(|c| c.key == "me/core:core" && c.from.as_deref() == Some(BUILD) && c.why == "fap needs 0.5.0-nightly.9"), "{changes:?}");
    }

    #[test]
    fn a_dev_build_chosen_under_a_local_mod_that_needs_it() {
        // (review 22.11 A4: Auto host needs Fill a Pot+; choosing a dev build of Fill a Pot+ said "no set holds")
        let mut indexes = BTreeMap::new();
        indexes.insert("me/mods".to_string(), index(&[("fap", &[("0.5.0", &[]), ("0.6.0", &[])])]));
        const DEV: &str = "0.6.0-dev.202611220000+ab12cd34";
        let offer = offer(&indexes, &[("me/mods:fap", DEV, &[]), ("local:AutoHost", "0.2.0-dev.202611220000+00000001", &["me/mods:fap"])]);
        let current = map(&[("local:AutoHost", "0.2.0-dev.202611220000+00000001"), ("me/mods:fap", "0.5.0")]);
        let fixed = [("me/mods:fap".to_string(), Some(DEV.to_string()))].into_iter().collect();
        let (set, changes) = propose(&offer, &current, &fixed).unwrap();
        assert_eq!(set, map(&[("local:AutoHost", "0.2.0-dev.202611220000+00000001"), ("me/mods:fap", DEV)]));
        assert_eq!(changes.len(), 1, "{changes:?}");
        // Taken out, it is out whole (one mod): Auto host says it needs it.
        let fixed = [("me/mods:fap".to_string(), None)].into_iter().collect();
        let problems = propose(&offer, &map(&[("local:AutoHost", "0.2.0-dev.202611220000+00000001"), ("me/mods:fap", DEV)]), &fixed).unwrap_err();
        assert_eq!(problems, vec![Problem { key: "local:AutoHost".into(), needs: Some("me/mods:fap".into()), text: "needs fap".into() }]);
    }

    #[test]
    fn a_local_build_keeps_what_it_needs() {
        // (live 11-21: EffectKit could be taken out under a local Fill a Pot+ that needs it)
        let mut indexes = BTreeMap::new();
        indexes.insert("me/mods".to_string(), index(&[("effectkit", &[("0.1.0", &[])])]));
        let offer = offer(&indexes, &[("me/mods:fap", "0.6.0-dev.202611220000+0000abcd", &["me/mods:effectkit"])]);
        let current = map(&[("me/mods:fap", "0.6.0-dev.202611220000+0000abcd"), ("me/mods:effectkit", "0.1.0")]);
        let fixed = [("me/mods:effectkit".to_string(), None)].into_iter().collect();
        let problems = propose(&offer, &current, &fixed).unwrap_err();
        assert!(problems.iter().any(|p| p.key == "me/mods:fap" && p.text == "needs effectkit"), "{problems:?}");
        // ...and a need it lacks is added.
        let (set, _) = propose(&offer, &map(&[("me/mods:fap", "0.6.0-dev.202611220000+0000abcd")]), &BTreeMap::new()).unwrap();
        assert_eq!(set.get("me/mods:effectkit").map(String::as_str), Some("0.1.0"));
    }

    #[test]
    fn a_local_mod_follows_the_choice() {
        let indexes = BTreeMap::new();
        let offer = offer(&indexes, &[("local:Mine", "1.0.0-dev.202611220000+0000000a", &[]), ("local:Mine", "1.1.0-dev.202611220000+0000000b", &[])]);
        let current = map(&[("local:Mine", "1.0.0-dev.202611220000+0000000a")]);
        let fixed = [("local:Mine".to_string(), Some("1.1.0-dev.202611220000+0000000b".to_string()))].into_iter().collect();
        let (set, _) = propose(&offer, &current, &fixed).unwrap();
        assert_eq!(set["local:Mine"], "1.1.0-dev.202611220000+0000000b", "another local version chosen");
        let fixed = [("local:Mine".to_string(), None)].into_iter().collect();
        let (set, _) = propose(&offer, &current, &fixed).unwrap();
        assert!(!set.contains_key("local:Mine"), "taken out");
    }

    #[test]
    fn a_local_build_in_a_failed_search_is_told_plainly() {
        // (review 22.11 finding 6: a failed search with a hand-copied Core said "its source does not list it")
        let mut indexes = BTreeMap::new();
        indexes.insert("me/core".to_string(), index(&[("core", &[("0.4.0", &[])])]));
        indexes.insert("me/mods".to_string(), index(&[("new", &[("1.0.0", &[("me/core:core", "0.5.*")])])]));
        let offer = offer(&indexes, &[("me/core:core", "0.4.1-dev.202611220000+0000abcd", &[])]);
        let fixed = [("me/mods:new".to_string(), Some("1.0.0".to_string()))].into_iter().collect();
        let problems = propose(&offer, &map(&[("me/core:core", "0.4.1-dev.202611220000+0000abcd")]), &fixed).unwrap_err();
        assert_eq!(problems.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), vec!["needs core 0.5.*, chosen 0.4.1-dev.202611220000+0000abcd"]);
    }

    #[test]
    fn a_mod_without_a_way_fails_fast() {
        // (review 22.11 finding 5: one mod with no fitting version made every unrelated mod before it try
        // all its versions, up to 200 000 steps, on the window's thread)
        let mut mods: Vec<(String, Vec<String>)> = (0..6).map(|i| (format!("m{i}"), (0..20).map(|v| format!("1.{v}.0")).collect())).collect();
        mods.push(("core".into(), vec!["1.0.0".into()]));
        let mut index = Index::default();
        for (id, versions) in &mods {
            let mut m = Mod::default();
            for v in versions { m.versions.insert(v.clone(), Version::default()); }
            index.mods.insert(id.clone(), m);
        }
        let mut wants = Version::default();
        wants.needs.insert("core".into(), "2.*".into());
        index.mods.insert("late".into(), Mod { versions: [("1.0.0".to_string(), wants)].into_iter().collect(), ..Mod::default() });
        let indexes: BTreeMap<String, Index> = [("me/mods".to_string(), index)].into_iter().collect();
        let offer = offer(&indexes, &[]);
        let mut current: BTreeMap<String, String> = mods.iter().map(|(id, v)| (format!("me/mods:{id}"), v[0].clone())).collect();
        current.insert("me/mods:late".into(), "1.0.0".into());
        let fixed = BTreeMap::new();
        let mut search = Search { offer: &offer, current: &current, fixed: &fixed, steps: 0 };
        let wanted: Vec<String> = current.keys().cloned().collect();
        assert!(search.place(&mut BTreeMap::new(), &wanted).is_err());
        assert!(search.steps < 50, "{} steps", search.steps);
        let problems = propose(&offer, &current, &fixed).unwrap_err();
        assert_eq!(problems[0].text, "needs core 2.*, chosen 1.0.0");
    }

    #[test]
    fn reports_what_cannot_hold() {
        let mut indexes = BTreeMap::new();
        indexes.insert("me/mods".to_string(), index(&[
            ("core", &[("0.4.0", &[]), ("0.5.0", &[])]),
            ("old", &[("1.0.0", &[("core", "0.4.*")])]),
            ("new", &[("1.0.0", &[("core", "0.5.*")])]),
        ]));
        let offer = offer(&indexes, &[]);
        let current = map(&[("me/mods:core", "0.4.0"), ("me/mods:old", "1.0.0")]);
        let fixed = [("me/mods:new".to_string(), Some("1.0.0".to_string()))].into_iter().collect();
        let problems = propose(&offer, &current, &fixed).unwrap_err();
        assert!(!problems.is_empty());
    }
}

// The player's set and presets against the published sources (network; run by hand:
// cargo test -- --ignored live_).
#[cfg(test)]
mod live {
    use super::*;
    fn indexes(names: impl Iterator<Item = String>) -> BTreeMap<String, Index> {
        names.map(|name| { let index = crate::mods::fetch(&name, std::env::var("SOURCE_TOKEN").ok().as_deref()).unwrap(); (name, index) }).collect()
    }
    // The player's installed set (GAME=<Win64 folder>, LIBRARY=<library folder>) and choices
    // (CHOOSE="key=version,...") against the published sources (SOURCES=a/b,c/d): the app's own input.
    #[test]
    #[ignore]
    fn live_choice() {
        let game = crate::install::Game { root: std::env::var("GAME").unwrap().into(), library: std::env::var("LIBRARY").unwrap().into() };
        let current: BTreeMap<String, String> = game.ledger()["mods"].as_object().unwrap().iter()
            .map(|(k, v)| (k.clone(), v["version"].as_str().unwrap().to_string())).collect();
        let indexes = indexes(std::env::var("SOURCES").unwrap().split(',').map(String::from));
        let offer = crate::registry::offer(&game, Catalog { indexes: &indexes });
        let fixed = std::env::var("CHOOSE").unwrap().split(',')
            .map(|c| { let (k, v) = c.split_once('=').unwrap(); (k.to_string(), Some(v.to_string())) }).collect();
        println!("installed {current:?}");
        match propose(&offer, &current, &fixed) {
            Ok((_, changes)) => for c in changes { println!("{}: {:?} -> {:?} ({})", c.key, c.from, c.to, c.why) },
            Err(problems) => println!("PROBLEMS {:?}", problems.iter().map(|p| format!("{} {}", p.key, p.text)).collect::<Vec<_>>()),
        }
    }
    #[test]
    #[ignore]
    fn live_presets() {
        let path = std::env::var("PRESETS").expect("PRESETS=<config.json>");
        let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let indexes = indexes(config["sources"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()));
        let offer = Offer { catalog: Catalog { indexes: &indexes }, builds: Builds::new() };
        for preset in config["presets"].as_array().unwrap() {
            let mut fixed = BTreeMap::new();
            let mut missing = Vec::new();
            for (key, v) in preset["mods"].as_object().unwrap() {
                let v = v.as_str().unwrap();
                if dev(v) || !indexes.contains_key(split(key).0) { missing.push(key.clone()); continue }
                let version = if crate::app::TRACKS.contains(&v) { offer.catalog.get(key).and_then(|m| track(m, v)) } else { Some(v.to_string()) };
                match version { Some(version) => { fixed.insert(key.clone(), Some(version)); } None => missing.push(format!("{key} {v}")) }
            }
            match propose(&offer, &BTreeMap::new(), &fixed) {
                Ok((set, _)) => println!("{}: OK {:?} (left out: {:?})", preset["name"], set, missing),
                Err(problems) => println!("{}: PROBLEMS {:?}", preset["name"], problems.iter().map(|p| p.text.clone()).collect::<Vec<_>>()),
            }
        }
    }
}
