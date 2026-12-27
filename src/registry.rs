// The library: every version of every mod, one archive each, in the launcher's own folder
// (config dir/library/<owner>~<repo>/<id>/<version>.zip), never the game's. Local builds are
// kept there too, each a version of its mod (build): its manifest names the mod, its content the
// version. Presets name versions; the game folder holds a copy of one set (never links: what is
// written there must not change the registry).
use crate::install::{self, Game};
use crate::resolve::{self, Catalog, Offer};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Entry {
    /// "owner/repo:id", or "local:<folder>" for a mod no source has.
    pub key: String,
    pub version: String,
    pub path: PathBuf,
    pub bytes: u64,
}

pub fn root(game: &Game) -> PathBuf { game.library.clone() }

/// Every archive in the registry: by mod, then releases and nightlies in time, then local builds by
/// their dates.
pub fn list(game: &Game) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(sources) = std::fs::read_dir(root(game)) else { return out };
    for source in sources.flatten() {
        let name = source.file_name().to_string_lossy().replace('~', "/");
        let Ok(mods) = std::fs::read_dir(source.path()) else { continue };
        for m in mods.flatten() {
            let id = m.file_name().to_string_lossy().into_owned();
            let Ok(versions) = std::fs::read_dir(m.path()) else { continue };
            for v in versions.flatten() {
                let file = v.file_name().to_string_lossy().into_owned();
                let Some(version) = file.strip_suffix(".zip") else { continue };
                let bytes = v.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(Entry { key: format!("{name}:{id}"), version: version.to_string(), path: v.path(), bytes });
            }
        }
    }
    let when = |e: &Entry| resolve::chronology(&e.version).map(|c| (0, c))
        .or_else(|| resolve::build_of(&e.version).map(|(date, _)| (1, (resolve::base(&e.version).unwrap_or_default(), date))))
        .unwrap_or((2, ([0; 3], 0)));
    out.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| when(a).cmp(&when(b))).then_with(|| a.version.cmp(&b.version)));
    out
}

pub fn path(game: &Game, key: &str, version: &str) -> PathBuf {
    let (source, id) = resolve::split(key);
    root(game).join(source.replace('/', "~")).join(id).join(format!("{version}.zip"))
}

pub fn has(game: &Game, key: &str, version: &str) -> bool { path(game, key, version).is_file() }

/// A local build: a mod folder - with the other folders and files its mod owns - as a version of its
/// mod. The manifest names the mod ("source:mod", else "local:<folder>") and the release; the content
/// is the build: "0.6.0-dev.<date>+<hash>", the hash of its files (the player's settings files do not
/// count) and the date that content first came here (user 22.11, TODO 173: dated in the name, like a
/// nightly). The same content keeps its name at every look - an install writing its files anew changes
/// nothing - because the name is taken from the library or the game's record, never from file times.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub key: String,
    pub version: String,
    /// Path relative to the game's Win64 -> where it is now.
    pub files: BTreeMap<String, PathBuf>,
}

/// The build in a mod folder (in the game's ue4ss/Mods, or anywhere for one made elsewhere).
pub fn build(game: &Game, dir: &Path) -> Result<Build, String> {
    let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("Not a folder")?;
    let text = std::fs::read_to_string(dir.join("manifest.lua")).map_err(|_| format!("{}: no manifest.lua (not a mod folder)", dir.display()))?;
    let key = crate::mods::manifest_key(&text, &folder);
    let id = resolve::split(&key).1.to_string();
    let mut folders = crate::mods::manifest_list(&text, "folders");
    if !folders.iter().any(|f| f.eq_ignore_ascii_case(&folder)) { folders.insert(0, folder.clone()) }
    let mods = dir.parent().ok_or("Not a folder")?;
    let mut files = BTreeMap::new();
    for f in &folders { collect(&mods.join(f), &format!("ue4ss/Mods/{f}"), true, &mut files) }
    // (in a game - <Win64>/ue4ss/Mods - the files its mod owns outside the mods' folders too: Core's loader)
    let in_game = mods.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Mods"))
        && mods.parent().and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("ue4ss"));
    if let Some(win64) = mods.parent().and_then(Path::parent).filter(|_| in_game) {
        collect(win64, "", false, &mut files);
        collect(&win64.join("ue4ss"), "ue4ss", false, &mut files);
        collect(&win64.join("ue4ss").join("ue4ss_sdk_backends"), "ue4ss/ue4ss_sdk_backends", true, &mut files);
    }
    files.retain(|rel, _| install::allowed(rel, &id, &folders));
    if files.is_empty() { return Err(format!("{folder}: no files")) }
    let mut hasher = install::Hasher::default();
    for (rel, path) in files.iter().filter(|(rel, _)| !install::seed(rel)) {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        hasher.add(rel, &bytes);
    }
    // (the release it is of: a built nightly's manifest carries its whole version - TODO 349 - so a folder
    // copied from one is a local build of that nightly's release)
    let release = crate::mods::manifest_field(&text, "version").and_then(|v| resolve::base(&v)).unwrap_or([0, 0, 0]);
    let base = format!("{}.{}.{}", release[0], release[1], release[2]);
    let hash = hasher.hex()[..8].to_string();
    // (its name when this content came before: in the library, or in the game's record)
    let recorded = game.ledger()["mods"][&key]["version"].as_str().map(str::to_string);
    let known = list(game).into_iter().filter(|e| e.key == key).map(|e| e.version).chain(recorded)
        .find(|v| resolve::build_of(v).is_some_and(|(_, h)| h == hash) && resolve::base(v) == Some(release));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let version = known.unwrap_or_else(|| format!("{base}-dev.{}+{hash}", stamp(now)));
    Ok(Build { key, version, files })
}

/// A time as yyyymmddhhmm, UTC (a nightly's stamp).
fn stamp(secs: u64) -> String {
    let (days, rest) = ((secs / 86400) as i64, secs % 86400);
    // (the civil date of a day number: Howard Hinnant's days_from_civil, inverted)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}{:02}{:02}", rest / 3600, rest % 3600 / 60)
}

/// Keep a build in the library, once (the same version is the same files).
pub fn keep(game: &Game, build: &Build) -> Result<(), String> {
    let target = path(game, &build.key, &build.version);
    if target.is_file() { return Ok(()) }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    for (rel, path) in &build.files {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        zip.start_file(rel.as_str(), options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    install::write_atomic(&target, &zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// The files of a folder, as `prefix/<path>` (`deep`: its subfolders too).
fn collect(dir: &Path, prefix: &str, deep: bool, out: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        if path.is_dir() { if deep { collect(&path, &rel, true, out) } continue }
        // (files renamed aside or half written are not the mod)
        if name.contains(".replaced-") || name.ends_with(".witchit-new") { continue }
        out.insert(rel, path);
    }
}

/// A version's own folder (that of the manifest naming its mod; an early release's names none: its first)
/// and the mods its manifest needs, read from its archive.
fn manifest_of(entry: &Entry) -> Option<(String, Vec<String>)> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&entry.path).ok()?).ok()?;
    let names: Vec<String> = zip.file_names().map(str::to_string).collect();
    let mut manifests: Vec<(bool, String, Vec<String>)> = names.iter().filter_map(|name| {
        let folder = name.strip_prefix("ue4ss/Mods/")?.strip_suffix("/manifest.lua")?;
        let mut text = String::new();
        zip.by_name(name).ok()?.read_to_string(&mut text).ok()?;
        Some((crate::mods::manifest_key(&text, folder) != entry.key, folder.to_string(), crate::mods::manifest_list(&text, "needs")))
    }).collect();
    manifests.sort();
    manifests.into_iter().next().map(|(_, folder, needs)| (folder, needs))
}

/// The mod folders an archive writes (ue4ss/Mods/<folder>/...).
pub fn folders_of(path: &Path) -> Result<Vec<String>, String> {
    let zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = zip.file_names().filter_map(|n| n.strip_prefix("ue4ss/Mods/")?.split_once('/').map(|(f, _)| f.to_string())).collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// Every version that can be had: the sources' and those only the library has - local builds, and the
/// versions of a mod no source lists (TODO 434: one taken out of its source held up every change) - with
/// what their manifests need (a needed folder is the mod a source lists with it, else the library's: the
/// installed one before others).
pub fn offer<'a>(game: &Game, catalog: Catalog<'a>) -> Offer<'a> {
    let mut read: Vec<(Entry, String, Vec<String>)> = list(game).into_iter()
        .filter(|e| resolve::dev(&e.version) || catalog.get(&e.key).is_none())
        .filter_map(|e| manifest_of(&e).map(|(folder, needs)| (e, folder, needs))).collect();
    let ledger = game.ledger();
    read.sort_by_key(|(e, ..)| ledger["mods"][&e.key]["version"] == e.version.as_str());
    let local: BTreeMap<String, String> = read.iter().map(|(e, folder, _)| (folder.to_ascii_lowercase(), e.key.clone())).collect();
    let key_of = |folder: &str| catalog.by_folder(folder).or_else(|| local.get(&folder.to_ascii_lowercase()).cloned())
        .unwrap_or_else(|| format!("local:{folder}"));
    let mut builds = resolve::Builds::new();
    for (e, _, needs) in &read {
        builds.entry(e.key.clone()).or_default().insert(e.version.clone(), needs.iter().map(|n| (key_of(n), String::new())).collect());
    }
    Offer { catalog, builds }
}

/// Keep an installed version in the library (its files as they are in the game) when it is not there.
pub fn keep_installed(game: &Game, key: &str, version: &str) -> Result<(), String> {
    let ledger = game.ledger();
    let files = ledger["mods"][key]["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str())
        .map(|f| (f.to_string(), install::placed(&game.root, f))).filter(|(_, path)| path.is_file()).collect();
    keep(game, &Build { key: key.to_string(), version: version.to_string(), files })
}

/// The mods of the library that moved to another source: their own is read and lists them no more, and another
/// lists a mod with their folder. Old key -> new key.
pub fn moved(game: &Game, catalog: &Catalog) -> BTreeMap<String, String> {
    list(game).iter()
        .filter(|e| catalog.indexes.contains_key(resolve::split(&e.key).0) && catalog.get(&e.key).is_none())
        .filter_map(|e| Some((e.key.clone(), catalog.by_folder(&manifest_of(e)?.0)?))).collect()
}

/// Which presets name each version: (key, version) -> preset names. A preset following a track
/// names the version the track means now (`means`).
pub fn users(presets: &[crate::config::Preset], means: impl Fn(&str, &str) -> Option<String>) -> BTreeMap<(String, String), Vec<String>> {
    let mut out: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for p in presets {
        for (key, entry) in &p.mods {
            let Some(version) = means(key, entry) else { continue };
            out.entry((key.clone(), version)).or_default().push(p.name.clone())
        }
    }
    out
}

pub fn remove(entry: &Entry) -> Result<(), String> {
    std::fs::remove_file(&entry.path).map_err(|e| e.to_string())?;
    // (folders left empty go too)
    let mut dir = entry.path.parent().map(Path::to_path_buf);
    for _ in 0..2 {
        let Some(d) = dir else { break };
        if std::fs::remove_dir(&d).is_err() { break }
        dir = d.parent().map(Path::to_path_buf);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_local_build_is_named_by_its_content() {
        // (review 22.11 A2: the version carried the newest file's time, so every install of a build - which
        // writes its files anew - made it a new version, and the library a copy)
        let dir = std::env::temp_dir().join(format!("witchit-plus-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = dir.join("ue4ss/Mods");
        write(&mods.join("Mine/manifest.lua"), "return {version='0.2.0',enabled=true}");
        write(&mods.join("Mine/sub/a.lua"), "x");
        write(&mods.join("Mine/mine.ini"), "volume=1");
        let game = Game { root: dir.clone(), library: dir.join("library") };
        let first = build(&game, &mods.join("Mine")).unwrap();
        assert_eq!(first.key, "local:Mine", "a mod no source names");
        let (date, hash) = resolve::build_of(&first.version).unwrap();
        assert!(first.version.starts_with("0.2.0-dev.") && date >= 202611220000, "dated now: {}", first.version);
        keep(&game, &first).unwrap();
        // Written anew (an install), and the player's settings changed: the same version, one archive.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&mods.join("Mine/sub/a.lua"), "x");
        write(&mods.join("Mine/mine.ini"), "volume=2");
        assert_eq!(build(&game, &mods.join("Mine")).unwrap().version, first.version);
        keep(&game, &build(&game, &mods.join("Mine")).unwrap()).unwrap();
        assert_eq!(list(&game).len(), 1);
        // Its code changed: another version, another hash.
        write(&mods.join("Mine/sub/a.lua"), "y");
        let second = build(&game, &mods.join("Mine")).unwrap();
        assert_ne!(resolve::build_of(&second.version).unwrap().1, hash);
        keep(&game, &second).unwrap();
        let entries = list(&game);
        assert_eq!(entries.len(), 2);
        assert!(resolve::build_of(&entries[0].version).unwrap().0 <= resolve::build_of(&entries[1].version).unwrap().0, "by their dates");
        // The library's copy gone, the game's record keeps the name.
        for e in &entries { remove(e).unwrap() }
        assert!(list(&game).is_empty());
        std::fs::create_dir_all(game.home()).unwrap();
        install::record_local(&game, &second).unwrap();
        assert_eq!(build(&game, &mods.join("Mine")).unwrap().version, second.version);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copied_nightly_is_a_local_build_of_its_release() {
        // (TODO 349: a nightly's manifest carries its whole version; a folder copied by hand is still a
        // version of the grammar, and the same content again is the same build)
        let dir = std::env::temp_dir().join(format!("witchit-plus-nightly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = dir.join("ue4ss/Mods");
        write(&mods.join("Imp/manifest.lua"), "return {version='0.41.1-nightly.202612020416',mod='imp',source='me/mods'}");
        write(&mods.join("Imp/a.lua"), "x");
        let game = Game { root: dir.clone(), library: dir.join("library") };
        let first = build(&game, &mods.join("Imp")).unwrap();
        assert!(first.version.starts_with("0.41.1-dev.") && resolve::dev(&first.version), "{}", first.version);
        keep(&game, &first).unwrap();
        assert_eq!(build(&game, &mods.join("Imp")).unwrap().version, first.version);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stamps() {
        assert_eq!(stamp(0), "197001010000");
        assert_eq!(stamp(1795300000), "202611212226");
        assert_eq!(stamp(951782400), "200002290000", "a leap day");
    }

    #[test]
    fn a_local_build_is_a_version_of_its_mod() {
        // A build of Core: its manifest names the mod, and the build holds every folder and file Core owns.
        let dir = std::env::temp_dir().join(format!("witchit-plus-core-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mods = dir.join("ue4ss/Mods");
        write(&mods.join("Core/manifest.lua"), "return {id='Core',version='0.5.0',mod='core',source='me/core',folders={'Core','WitchItRuntime'}}");
        write(&mods.join("WitchItRuntime/Scripts/a.lua"), "r");
        write(&mods.join("FillAPotPlus/manifest.lua"), "return {id='FillAPotPlus',version='0.6.0',needs={'Core'},mod='fap',source='me/mods'}");
        write(&dir.join("dwmapi.dll"), "loader");
        write(&dir.join("ue4ss/UE4SS.dll"), "ue4ss");
        let game = Game { root: dir.clone(), library: dir.join("library") };
        let core = build(&game, &mods.join("Core")).unwrap();
        assert_eq!(core.key, "me/core:core");
        assert_eq!(core.files.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["dwmapi.dll", "ue4ss/Mods/Core/manifest.lua", "ue4ss/Mods/WitchItRuntime/Scripts/a.lua", "ue4ss/UE4SS.dll"]);
        let fap = build(&game, &mods.join("FillAPotPlus")).unwrap();
        assert_eq!(fap.files.len(), 1, "another mod owns no loader");
        keep(&game, &core).unwrap();
        keep(&game, &fap).unwrap();
        assert_eq!(folders_of(&path(&game, &core.key, &core.version)).unwrap(), vec!["Core", "WitchItRuntime"]);
        // What the resolver gets: its needs by mod (Core: no source lists it here, a local build's).
        let indexes = BTreeMap::new();
        let offer = offer(&game, Catalog { indexes: &indexes });
        assert_eq!(offer.builds["me/mods:fap"][&fap.version], vec![("me/core:core".to_string(), String::new())]);
        assert!(offer.has("me/core:core", &core.version));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_following_a_track_use_its_version() {
        let preset = crate::config::Preset { name: "P".into(), mods: [("me/mods:a".to_string(), "latest".to_string())].into_iter().collect(), ..Default::default() };
        let users = users(&[preset], |_, entry| Some(if entry == "latest" { "1.2.0".into() } else { entry.into() }));
        assert_eq!(users.keys().collect::<Vec<_>>(), vec![&("me/mods:a".to_string(), "1.2.0".to_string())]);
    }
}
