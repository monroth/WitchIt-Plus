// The launcher's state and what it does: reading sources, knowing what is installed, proposing
// a set of versions for a change and installing it in the background.
use crate::config::{Config, Preset};
use crate::install::{self, Progress};
use crate::mods::{self, Index};
use crate::resolve::{self, Catalog, Change, Problem};
use crate::game;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// The base of Witch It+: with it the game has Witch It+ (the libraries come with the mods that need them).
const BASE_MOD: &str = "core";

#[derive(PartialEq, Clone, Copy)]
pub enum Page { Home, Mods, Presets, Versions, Sources, Settings }

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum ModsTab { All, Gameplay, Creative, Utility, Installed }

/// A mod's state, installed or chosen: not installed, a version (a local build too), or a track
/// ("latest" or "nightly") and the version it means.
#[derive(Clone, PartialEq, Debug)]
pub enum Choice { None, Version(String), Track(String, String) }

impl Choice {
    /// The version it installs.
    pub fn version(&self) -> Option<&String> {
        match self { Choice::Version(v) | Choice::Track(_, v) => Some(v), Choice::None => None }
    }
    pub fn track(&self) -> Option<&String> {
        match self { Choice::Track(t, _) => Some(t), _ => None }
    }
}

/// What the player asked for: the versions they chose, the tracks those mods follow from then on and
/// a preset's settings. It takes effect whole once its set is in the game - or not at all (Cancel).
#[derive(Clone, Default)]
pub struct Request {
    pub title: String,
    /// key -> version, or None to remove.
    pub fixed: BTreeMap<String, Option<String>>,
    /// key -> the track it follows, or None (it stays on its version).
    pub tracks: BTreeMap<String, Option<String>>,
    pub settings: BTreeMap<String, String>,
}

/// A set of versions waiting for the player's yes, and the request it answers.
pub struct Proposal {
    pub request: Request,
    pub set: BTreeMap<String, String>,
    pub changes: Vec<Change>,
}

/// How a background job ended.
pub enum Outcome {
    /// A proposal's set is in the game: its request takes effect.
    Installed(Request),
    /// The game's files changed otherwise (a repair, removing every mod).
    Changed(String),
    /// Done, nothing in the game changed.
    Told(String),
}

pub enum Job {
    Step(String),
    Done(Result<Outcome, String>),
}

/// Preset entries that follow a track instead of naming a version.
pub const TRACKS: [&str; 2] = ["latest", "nightly"];

/// What the watcher (a thread of its own) sees: whether the game runs, and where the game's record
/// says its set came from ("host@time": the game's updater installed a host's set).
#[derive(Clone, PartialEq)]
struct Seen { running: bool, origin: Option<String> }

pub struct App {
    pub config: Config,
    /// The launcher's folder: its settings and the library.
    home: PathBuf,
    pub installs: Vec<game::Install>,
    pub chosen: usize,
    pub indexes: BTreeMap<String, Result<Index, String>>,
    loading: Option<mpsc::Receiver<(String, Result<Index, String>)>>,
    /// Mods' icons read with their sources' indexes ("owner/repo:id" -> image), made textures as they come.
    pub(crate) icons_rx: Option<mpsc::Receiver<(String, eframe::egui::ColorImage)>>,
    pub icons: BTreeMap<String, eframe::egui::TextureHandle>,
    /// Installed: "owner/repo:id" (or "local:<folder>") -> version, the game's record.
    pub installed: BTreeMap<String, String>,
    /// The player's choices not applied yet, one per mod.
    pub pending: BTreeMap<String, Choice>,
    pub proposal: Option<Proposal>,
    pub problems: Option<Vec<Problem>>,
    job: Option<mpsc::Receiver<Job>>,
    pub job_text: Option<String>,
    /// The library as last read.
    pub library: Vec<crate::registry::Entry>,
    /// The library's mods that moved to another source: old key -> new key (registry::moved).
    pub moved: BTreeMap<String, String>,
    pub new_build: String,
    /// A newer launcher (version, sha256), once the default source is read.
    pub launcher_update: Option<(String, String)>,
    launcher_checked: bool,
    launcher_versions: Option<mpsc::Receiver<Result<crate::update::Versions, String>>>,
    /// The newer launcher being downloaded off the window's thread (TODO 376: in the window's thread the window froze for
    /// seconds and "Updating…" never showed): its installed file, or why not.
    launcher_download: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    /// Sources a request needs that the player does not have (a dependency's), waiting for a yes.
    pub missing_sources: Option<(Vec<String>, Request)>,
    retry: Option<Request>,
    /// A registry version the player asked to delete, waiting for a yes.
    pub deleting: Option<crate::registry::Entry>,
    /// Versions a bulk delete would take, waiting for a yes (some cannot be downloaded again).
    pub deleting_many: Option<Vec<crate::registry::Entry>>,
    pub page: Page,
    pub mods_tab: ModsTab,
    pub selected_mod: Option<String>,
    pub filters_open: bool,
    pub save_preset_open: bool,
    pub import_preset_open: bool,
    pub show_change_folder: bool,
    pub search: String,
    pub who: Option<crate::pages::Who>,
    pub new_source: String,
    pub new_token: String,
    pub token_for: Option<String>,
    pub new_preset: String,
    pub manual_path: String,
    /// A preset code or file path the player pasted to import.
    pub import_text: String,
    /// Removing every mod, waiting for a yes.
    pub uninstalling: bool,
    /// A preset whose mods come from sources the player does not have: (preset, those sources),
    /// waiting for a yes to add them.
    pub trusting: Option<(Preset, Vec<String>)>,
    pub status: String,
    /// Release notes of versions shown in proposals or the mod inspector: (key, version) -> text (None: being read).
    pub notes: BTreeMap<(String, String), Option<String>>,
    notes_tx: mpsc::Sender<((String, String), String)>,
    notes_rx: mpsc::Receiver<((String, String), String)>,
    /// A preset to switch to once the sources are read (after adding its sources).
    pub after_fetch: Option<Preset>,
    pub running: bool,
    /// The game's record the watcher reads, and what it sees.
    watched: Arc<Mutex<Option<PathBuf>>>,
    seen: mpsc::Receiver<Seen>,
}

struct Sender(mpsc::Sender<Job>);
impl Progress for Sender {
    fn step(&self, text: &str) { let _ = self.0.send(Job::Step(text.to_string())); }
}

/// Every 2 s, off the window's thread: whether the game runs and the origin of its record's set,
/// told when either changes. It ends with the window.
fn watch(watched: Arc<Mutex<Option<PathBuf>>>) -> mpsc::Receiver<Seen> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            let ledger = watched.lock().map(|p| p.clone()).unwrap_or_default();
            let origin = ledger.and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| Some(format!("{}@{}", v["origin"]["host"].as_str()?, v["origin"]["at"].as_i64()?)));
            let seen = Seen { running: game::running(), origin };
            if last.as_ref() != Some(&seen) {
                if tx.send(seen.clone()).is_err() { return }
                last = Some(seen);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    rx
}

impl App {
    pub fn new() -> App {
        let home = crate::config::dir();
        let (config, told) = Config::load(&home);
        let mut installs = game::find();
        if let Some(path) = &config.game {
            if let Some(manual) = game::manual(path) { installs.insert(0, manual) }
        }
        let mut app = App::with(config, home, installs);
        if let Some(told) = told { app.status = told }
        app.fetch();
        app
    }

    /// The launcher with these settings, its folder (settings and library) and games.
    fn with(config: Config, home: PathBuf, installs: Vec<game::Install>) -> App {
        let watched = Arc::new(Mutex::new(None));
        let (notes_tx, notes_rx) = mpsc::channel();
        let mut app = App {
            config, home, installs, chosen: 0, indexes: BTreeMap::new(), loading: None, icons_rx: None, icons: BTreeMap::new(),
            installed: BTreeMap::new(), pending: BTreeMap::new(),
            proposal: None, problems: None, job: None, job_text: None, missing_sources: None, retry: None, deleting: None, deleting_many: None,
            library: Vec::new(), moved: BTreeMap::new(), new_build: String::new(), launcher_update: None, launcher_checked: false, launcher_versions: None, launcher_download: None,
            page: Page::Home, mods_tab: ModsTab::All, selected_mod: None, filters_open: false,
            save_preset_open: false, import_preset_open: false, show_change_folder: false,
            search: String::new(), who: None, new_source: String::new(), new_token: String::new(),
            token_for: None, new_preset: String::new(), manual_path: String::new(), import_text: String::new(),
            uninstalling: false, trusting: None, status: String::new(), after_fetch: None, notes: BTreeMap::new(), notes_tx, notes_rx,
            running: false, seen: watch(watched.clone()), watched,
        };
        app.read_installed();
        app
    }

    /// A host's set the game's updater installed (the game's record says where it came from): kept
    /// as a preset of its own (never over another), once, when the player keeps hosts' sets.
    pub fn take_host_set(&mut self) {
        let Some(game) = self.game() else { return };
        let ledger = game.ledger();
        let (Some(host), Some(at)) = (ledger["origin"]["host"].as_str(), ledger["origin"]["at"].as_i64()) else { return };
        let seen = format!("{host}@{at}");
        if self.config.host_seen == seen { return }
        self.config.host_seen = seen;
        let mods: BTreeMap<String, String> = ledger["mods"].as_object().into_iter().flatten()
            .filter(|(_, m)| m["source"] != "local")
            .filter_map(|(key, m)| Some((key.clone(), m["version"].as_str()?.to_string()))).collect();
        if self.config.save_host_presets && !mods.is_empty() {
            let name = if host.is_empty() { "Host's set".to_string() } else { host.to_string() };
            if self.config.add_preset(Preset { name: name.clone(), host: host.to_string(), mods, settings: BTreeMap::new() }) {
                self.status = format!("Kept the mods of {name} as a preset.");
            }
        }
        self.save();
    }

    pub fn install(&self) -> Option<&game::Install> { self.installs.get(self.chosen) }

    pub fn game(&self) -> Option<install::Game> {
        self.install().map(|i| install::Game { root: i.win64.clone(), library: self.home.join("library") })
    }

    pub fn save(&mut self) {
        if let Err(e) = self.config.save(&self.home) { self.status = format!("Settings not saved: {e}") }
    }

    /// What the game has: its record, after every mod folder no source's record holds is taken as a
    /// local build - kept in the library and recorded as a version of its mod. A folder changed since
    /// is a new version; the same files are the same version (an install writing them anew too).
    pub fn read_installed(&mut self) {
        if let Ok(mut watched) = self.watched.lock() { *watched = self.game().map(|g| g.ledger_path()) }
        self.installed.clear();
        let Some(game) = self.game() else { return };
        let ledger = game.ledger();
        let records = ledger["mods"].as_object().cloned().unwrap_or_default();
        // (each folder's manifest -> the record holding it)
        let held: BTreeMap<String, (&String, &serde_json::Value)> = records.iter()
            .flat_map(|(key, record)| record["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str())
                .filter_map(|f| f.strip_prefix("ue4ss/Mods/")?.strip_suffix("/manifest.lua"))
                .map(move |folder| (folder.to_ascii_lowercase(), (key, record))))
            .collect();
        let mods = game.root.join("ue4ss").join("Mods");
        for entry in std::fs::read_dir(&mods).into_iter().flatten().flatten() {
            let folder = entry.file_name().to_string_lossy().into_owned();
            if !entry.path().join("manifest.lua").is_file() || crate::pages::runtime_folder(&folder) { continue }
            let record = held.get(&folder.to_ascii_lowercase());
            if record.is_some_and(|(_, r)| r["source"] != "local") { continue }
            let build = match crate::registry::build(&game, &entry.path()) { Ok(build) => build, Err(e) => { self.status = e; continue } };
            if record.is_some_and(|(key, r)| **key == build.key && r["version"] == build.version.as_str()) { continue }
            if let Err(e) = crate::registry::keep(&game, &build).and_then(|_| install::record_local(&game, &build)) { self.status = e }
        }
        if let Some(mods) = game.ledger()["mods"].as_object() {
            for (key, record) in mods {
                if let Some(v) = record["version"].as_str() { self.installed.insert(key.clone(), v.to_string()); }
            }
        }
        self.library = self.registry();
        self.settle();
    }

    /// Once the sources are read (TODO 434): an installed mod none of them lists is kept in the library - it cannot
    /// be downloaded again - and a mod that moved to another source is followed there.
    fn settle(&mut self) {
        let Some(game) = self.game().filter(|_| self.sources_read()) else { return };
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        for (key, version) in self.installed.iter().filter(|(k, _)| catalog.get(k).is_none()) {
            if let Err(e) = crate::registry::keep_installed(&game, key, version) { self.status = e }
        }
        self.library = self.registry();
        self.moved = crate::registry::moved(&game, &catalog);
        if self.config.follow(&self.moved, |key, v| TRACKS.contains(&v) || catalog.get(key).is_some_and(|m| m.versions.contains_key(v))) { self.save() }
    }

    /// The version a mod that moved to `new` takes there in place of `have`: its track's now, else the same one,
    /// else the newest.
    fn version_there(&self, catalog: &Catalog, new: &str, have: &str) -> Option<String> {
        let m = catalog.get(new)?;
        self.config.tracks.get(new).and_then(|t| resolve::track(m, t))
            .or_else(|| m.versions.contains_key(have).then(|| have.to_string()))
            .or_else(|| self.default_install_choice(m)?.version().cloned())
    }

    /// Add a build from a folder to the library (not installed).
    pub fn add_build(&mut self) {
        let Some(game) = self.game() else { return };
        match crate::registry::build(&game, std::path::Path::new(self.new_build.trim())).and_then(|b| crate::registry::keep(&game, &b).map(|_| b)) {
            Ok(b) => { self.status = format!("Added {} {} to the library.", resolve::split(&b.key).1, b.version); self.new_build.clear() }
            Err(e) => self.status = e,
        }
        self.library = self.registry();
    }

    /// Read every source's index in the background, then its mods' icons.
    pub fn fetch(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (icons_tx, icons_rx) = mpsc::channel();
        for source in self.config.sources.clone() {
            let (tx, icons_tx) = (tx.clone(), icons_tx.clone());
            let token = self.config.token(&source.name);
            std::thread::spawn(move || {
                let result = mods::fetch(&source.name, token.as_deref());
                let index = result.as_ref().ok().cloned();
                let _ = tx.send((source.name.clone(), result));
                for (id, m) in index.iter().flat_map(|i| &i.mods) {
                    if let Some(image) = mods::icon(&source.name, m, token.as_deref()) {
                        let _ = icons_tx.send((format!("{}:{id}", source.name), image));
                    }
                }
            });
        }
        self.indexes.clear();
        self.loading = Some(rx);
        self.icons_rx = Some(icons_rx);
    }

    pub fn ready_indexes(&self) -> BTreeMap<String, Index> {
        self.indexes.iter().filter_map(|(s, i)| i.as_ref().ok().map(|i| (s.clone(), i.clone()))).collect()
    }

    pub fn sources_read(&self) -> bool { self.indexes.len() >= self.config.sources.len() }

    /// The mods no source lists: the installed ones, and the library's local builds (once the sources are read).
    pub fn local_keys(&self) -> Vec<String> {
        if !self.sources_read() { return Vec::new() }
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let mut out: Vec<String> = self.installed.iter().map(|(k, v)| (k, v))
            .chain(self.library.iter().map(|e| (&e.key, &e.version)))
            .filter(|(k, v)| (resolve::dev(v) || self.installed.get(*k) == Some(*v)) && catalog.get(k).is_none())
            .map(|(k, _)| k.clone()).collect();
        out.sort();
        out.dedup();
        out
    }

    /// Why no source has this mod.
    pub fn unlisted(&self, key: &str) -> String {
        let source = resolve::split(key).0;
        if let Some(new) = self.moved.get(key) { format!("moved to {}", resolve::split(new).0) }
        else if !self.config.sources.iter().any(|s| s.name == source) { format!("source {source} is not added (Sources)") }
        else if !matches!(self.indexes.get(source), Some(Ok(_))) { format!("source {source} could not be read (check token)") }
        else { format!("removed from {source}") }
    }

    /// Propose a set for a request; it waits in `proposal` for a yes (or `problems`). A request that
    /// installs nothing (only tracks or settings change) takes effect at once.
    pub fn propose(&mut self, mut request: Request) {
        let Some(game) = self.game() else { return };
        let indexes = self.ready_indexes();
        let offer = crate::registry::offer(&game, Catalog { indexes: &indexes });
        // (an installed mod that moved to another source comes from there with any change - two mods never share a
        // folder; a local build of it only gives way to the player's choice of it there)
        for (old, new) in &self.moved {
            let Some(have) = self.installed.get(old).filter(|_| !request.fixed.contains_key(old)) else { continue };
            if resolve::dev(have) && !request.fixed.contains_key(new) { continue }
            let Some(version) = self.version_there(&offer.catalog, new, have) else { continue };
            request.fixed.insert(old.clone(), None);
            request.fixed.entry(new.clone()).or_insert(Some(version));
        }
        match resolve::propose(&offer, &self.installed, &request.fixed) {
            Ok((_, changes)) if changes.is_empty() => {
                let title = request.title.clone();
                self.status = self.take_effect(request).unwrap_or_else(|| format!("{title}: nothing to install."));
            }
            Ok((set, mut changes)) => {
                // (a mod that moved is one row)
                for (old, new) in &self.moved {
                    let Some(from) = changes.iter().find(|c| &c.key == old && c.to.is_none()).and_then(|c| c.from.clone()) else { continue };
                    let Some(there) = changes.iter_mut().find(|c| &c.key == new && c.from.is_none()) else { continue };
                    (there.from, there.why) = (Some(from), format!("moved to {}", resolve::split(new).0));
                    changes.retain(|c| &c.key != old);
                }
                self.read_notes(&changes);
                self.proposal = Some(Proposal { request, set, changes })
            }
            Err(problems) => {
                let mut sources: Vec<String> = problems.iter().filter_map(|p| p.needs.as_ref())
                    .map(|n| resolve::split(n).0.to_string())
                    .filter(|s| s != "local" && !self.config.sources.iter().any(|x| &x.name == s)).collect();
                sources.sort(); sources.dedup();
                if sources.is_empty() { self.problems = Some(problems) }
                else { self.missing_sources = Some((sources, request)) }
            }
        }
    }

    /// A request's tracks and settings take effect (its set is in the game). Tells what failed.
    fn take_effect(&mut self, request: Request) -> Option<String> {
        for (key, track) in request.tracks {
            match track { Some(t) => { self.config.tracks.insert(key, t); } None => { self.config.tracks.remove(&key); } }
        }
        self.save();
        self.write_settings(&request.settings).err().map(|e| format!("Settings not restored: {e}"))
    }

    /// The player's choices on the Mods page, as one request.
    pub fn apply_choices(&mut self) {
        let fixed = self.pending.iter().map(|(k, c)| (k.clone(), c.version().cloned())).collect();
        let tracks = self.pending.iter().map(|(k, c)| (k.clone(), c.track().cloned()))
            .filter(|(k, t)| t.as_ref() != self.config.tracks.get(k)).collect();
        self.propose(Request { title: "Apply your changes".into(), fixed, tracks, ..Request::default() });
    }

    /// What a mod is now.
    pub fn installed_choice(&self, key: &str) -> Choice {
        match (self.installed.get(key), self.config.tracks.get(key)) {
            (None, _) => Choice::None,
            (Some(v), Some(t)) if !resolve::dev(v) => Choice::Track(t.clone(), v.clone()),
            (Some(v), _) => Choice::Version(v.clone()),
        }
    }

    /// What the player chose for a mod (what it is, when nothing).
    pub fn chosen(&self, key: &str) -> Choice {
        self.pending.get(key).cloned().unwrap_or_else(|| self.installed_choice(key))
    }

    pub fn choose(&mut self, key: &str, choice: Choice) {
        if choice == self.installed_choice(key) { self.pending.remove(key); } else { self.pending.insert(key.to_string(), choice); }
    }

    /// Add the sources a request needs (the player said yes) and propose it again once they are read.
    pub fn add_missing_sources(&mut self) {
        let Some((sources, request)) = self.missing_sources.take() else { return };
        for name in sources { self.config.sources.push(crate::config::Source { name, token: None }) }
        self.save();
        self.fetch();
        self.retry = Some(request);
    }

    /// Mods following a track whose track has moved on, and mods that moved to another source: key -> the version
    /// it means now (a local build stays: it was put in by hand).
    pub fn updates(&self) -> BTreeMap<String, String> {
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        self.installed.iter().filter(|(_, have)| !resolve::dev(have)).filter_map(|(key, have)| {
            let track = self.config.tracks.get(key)?;
            let m = catalog.get(key)?;
            let now = resolve::track(m, track)?;
            let newer = match (resolve::chronology(have), resolve::chronology(&now)) {
                (Some(a), Some(b)) => b > a,
                _ => true,
            };
            newer.then(|| (key.clone(), now))
        }).chain(self.moved.iter().filter_map(|(old, new)| {
            let have = self.installed.get(old).filter(|v| !resolve::dev(v))?;
            Some((new.clone(), self.version_there(&catalog, new, have)?))
        })).collect()
    }

    /// Lazily read the release notes for one (key, version) in the background.
    pub fn fetch_note_for(&mut self, key: &str, version: &str) {
        let (source, id) = resolve::split(key);
        if source == "local" || resolve::dev(version) || self.notes.contains_key(&(key.to_string(), version.to_string())) { return }
        self.notes.insert((key.to_string(), version.to_string()), None);
        let (k, v, source, tag, token) = (key.to_string(), version.to_string(), source.to_string(), format!("{id}-v{version}"), self.config.token(source));
        let tx = self.notes_tx.clone();
        std::thread::spawn(move || {
            let text = mods::release_notes(&source, &tag, token.as_deref()).unwrap_or_default();
            let _ = tx.send(((k, v), text));
        });
    }

    /// Read the release notes of the versions these changes install (in the background).
    fn read_notes(&mut self, changes: &[Change]) {
        for c in changes {
            let Some(to) = &c.to else { continue };
            self.fetch_note_for(&c.key, to);
        }
    }

    /// Mods that failed in the game's last start since the last change, and the version each had
    /// before it: key -> (name, failing version, earlier version).
    pub fn failed_since_change(&self) -> Vec<(String, String, String, String)> {
        let Some(game) = self.game() else { return Vec::new() };
        let Some(started) = std::fs::read_to_string(game.home().join("started.json")).ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return Vec::new() };
        if started["at"].as_u64().unwrap_or(0) < self.config.changed_at { return Vec::new() }
        let ledger = game.ledger();
        let mut out = Vec::new();
        for folder in started["failed"].as_object().into_iter().flat_map(|m| m.keys()) {
            let manifest = format!("ue4ss/Mods/{folder}/manifest.lua");
            let Some((key, record)) = ledger["mods"].as_object().into_iter().flatten()
                .find(|(_, r)| r["files"].as_array().into_iter().flatten().any(|f| f.as_str() == Some(manifest.as_str()))) else { continue };
            let (Some(now), Some(before)) = (record["version"].as_str(), self.config.previous.get(key)) else { continue };
            if now != before { out.push((key.clone(), folder.clone(), now.to_string(), before.clone())) }
        }
        out
    }

    /// Back to the versions the failing mods had before the last change.
    pub fn go_back(&mut self) {
        let fixed = self.failed_since_change().into_iter().map(|(key, _, _, before)| (key, Some(before))).collect();
        self.propose(Request { title: "Go back to the earlier versions".into(), fixed, ..Request::default() });
    }

    /// The game's notice of updates waiting in the launcher (it shows them in its Mods screen).
    fn tell_game(&self) {
        let Some(game) = self.game() else { return };
        if !game.home().is_dir() { return }
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let names: Vec<String> = self.updates().keys().map(|k| catalog.get(k).filter(|m| !m.name.is_empty())
            .map(|m| m.name.clone()).unwrap_or_else(|| resolve::split(k).1.to_string())).collect();
        let _ = install::write_atomic(&game.home().join("launcher.json"), serde_json::json!({"updates": names}).to_string().as_bytes());
    }

    fn base_key() -> String { format!("{}:{}", mods::BASE_SOURCE, BASE_MOD) }

    /// The base is not in this game: the first install. (Only Core: an older set has no UI Kit - live 11-21,
    /// the old release installed read "Witch It+ is not in this game yet".) A local build of Core is Core.
    pub fn needs_first_install(&self) -> bool {
        !self.installed.contains_key(&App::base_key()) && self.install().is_some()
    }

    pub fn first_install(&mut self) {
        let indexes = self.ready_indexes();
        let key = App::base_key();
        let Some(version) = indexes.get(mods::BASE_SOURCE).and_then(|i| i.mods.get(BASE_MOD)).and_then(|x| resolve::track(x, "latest")) else {
            self.status = "The Witch It+ source is not read yet (or offline): try again in a moment.".into();
            return;
        };
        self.propose(Request { title: "Install Witch It+".into(), fixed: BTreeMap::from([(key.clone(), Some(version))]),
            tracks: BTreeMap::from([(key, Some("latest".into()))]), ..Request::default() });
    }

    pub fn update_all(&mut self) {
        let fixed = self.updates().into_iter().map(|(k, v)| (k, Some(v))).collect();
        self.propose(Request { title: "Update mods".into(), fixed, ..Request::default() });
    }

    /// Default choice when clicking "+ Install" on a mod: Latest release by default, falling back to
    /// Latest nightly only when the mod has no stable release yet.
    pub fn default_install_choice(&self, m: &mods::Mod) -> Option<Choice> {
        if let Some(v) = resolve::track(m, "latest") {
            return Some(Choice::Track("latest".into(), v));
        }
        resolve::track(m, "nightly").map(|v| Choice::Track("nightly".into(), v))
    }

    /// What switching every installed mod to a track ("latest" or "nightly") fixes: each installed mod
    /// a source has (its local builds too - user 12-11) with the track's version now, None when it has none on
    /// it. ("nightly" is the newest of the nightlies and releases: a release newer than every nightly is it.)
    /// Libraries only follow the track (they come with what needs them) - unless only libraries are
    /// in (Core alone): then they are what switches.
    fn track_targets(&self, track: &str) -> (BTreeMap<String, Option<String>>, Vec<String>) {
        let indexes = self.ready_indexes();
        let catalog = Catalog { indexes: &indexes };
        let is_lib = |m: &mods::Mod| m.tags.iter().any(|t| t == "library" || t == "technical");
        let mut mods = BTreeMap::new();
        let mut libs = BTreeMap::new();
        for key in self.installed.keys() {
            let Some(m) = catalog.get(key) else { continue };
            let target = resolve::track(m, track);
            if is_lib(m) { libs.insert(key.clone(), target); } else { mods.insert(key.clone(), target); }
        }
        if mods.is_empty() { (libs, Vec::new()) } else { (mods, libs.into_keys().collect()) }
    }

    /// Would switching to a track change anything: an installed mod not on the track's version, where
    /// the track has one (user 12-11: a mod without a release - or nightly - is no reason for the button).
    pub fn track_switch_needed(&self, track: &str) -> bool {
        if !self.sources_read() { return false }
        self.track_targets(track).0.iter()
            .any(|(key, target)| target.as_ref().is_some_and(|v| self.installed.get(key) != Some(v)))
    }

    /// Switch every installed mod to "latest" (the newest releases) or "nightly"; the mods follow that
    /// track from then on. The installed mods are fixed, the solver picks the libraries for them.
    pub fn switch_all_track(&mut self, track: &str) {
        if !self.sources_read() {
            self.status = "Reading sources… try again in a moment.".into();
            return;
        }
        let (targets, libs) = self.track_targets(track);
        let mut fixed = BTreeMap::new();
        let mut tracks: BTreeMap<String, Option<String>> = libs.into_iter().map(|k| (k, Some(track.to_string()))).collect();
        let mut no_version = Vec::new();
        for (key, target) in targets {
            match target {
                Some(v) => { fixed.insert(key.clone(), Some(v)); tracks.insert(key, Some(track.to_string())); }
                None => no_version.push(resolve::split(&key).1.to_string()),
            }
        }
        if fixed.is_empty() {
            self.status = if no_version.is_empty() {
                "No mods from sources installed to switch.".into()
            } else {
                format!("No {track} version available for: {}.", no_version.join(", "))
            };
            return;
        }
        let label = if track == "nightly" { "Switch all mods to latest nightly" } else { "Switch all mods to latest release" };
        if !no_version.is_empty() {
            self.status = format!("Skipped (no {track} version): {}.", no_version.join(", "));
        }
        self.propose(Request { title: label.into(), fixed, tracks, ..Request::default() });
    }

    /// Which saved preset matches the currently installed mod set (if any).
    pub fn active_preset(&self) -> Option<&Preset> {
        if self.installed.is_empty() { return None }
        self.config.presets.iter().find(|p| {
            if p.mods.len() != self.installed.len() { return false }
            p.mods.iter().all(|(k, v)| {
                let Some(have) = self.installed.get(k) else { return false };
                if TRACKS.contains(&v.as_str()) {
                    self.preset_version(k, v).as_deref() == Some(have.as_str())
                        || self.config.tracks.get(k).map(String::as_str) == Some(v.as_str())
                } else {
                    have == v
                }
            })
        })
    }

    pub fn apply_preset(&mut self, preset: &Preset) {
        if self.running && !preset.settings.is_empty() { self.status = "Close the game first: its mods' settings change too.".into(); return }
        // (mods from sources the player does not have: they are added only on a yes)
        let mut unknown: Vec<String> = preset.mods.keys().map(|k| resolve::split(k).0.to_string())
            .filter(|s| s != "local" && !self.config.sources.iter().any(|x| &x.name == s)).collect();
        unknown.dedup();
        if !unknown.is_empty() { self.trusting = Some((preset.clone(), unknown)); return }
        if !self.sources_read() { self.status = "Reading the sources… try again in a moment.".into(); return }
        // (a preset names a version, or a track - "latest" or "nightly" - that means its newest version now and
        // that the mod follows from then on)
        let mut request = Request { title: format!("Switch to “{}”", preset.name), settings: preset.settings.clone(), ..Request::default() };
        for (key, v) in &preset.mods {
            let Some(version) = self.preset_version(key, v) else { self.status = format!("No {v} version of {} in its source.", resolve::split(key).1); return };
            request.tracks.insert(key.clone(), TRACKS.contains(&v.as_str()).then(|| v.clone()));
            request.fixed.insert(key.clone(), Some(version));
        }
        for key in self.installed.keys() { request.fixed.entry(key.clone()).or_insert(None); }
        self.propose(request);
    }

    /// Add the sources a preset needs (the player said yes), then switch to it once they are read.
    pub fn trust_and_apply(&mut self) {
        let Some((preset, sources)) = self.trusting.take() else { return };
        for name in sources { self.config.sources.push(crate::config::Source { name, token: None }) }
        self.save();
        self.fetch();
        self.after_fetch = Some(preset);
    }

    /// Import a preset from a code or a file.
    pub fn import_preset(&mut self) {
        match crate::care::read_preset(&self.import_text) {
            Ok(mut preset) => {
                preset.host.clear();
                let name = preset.name.clone();
                if self.config.add_preset(preset) { self.save(); self.status = format!("Added the preset “{name}”."); self.import_text.clear() }
                else { self.status = "You have a preset with these mods already.".into() }
            }
            Err(e) => self.status = e,
        }
    }

    /// Check every installed mod's files against its version's archive and put back what differs.
    pub fn check_and_repair(&mut self) {
        let Some(game) = self.game() else { return };
        let indexes = self.ready_indexes();
        let installed = self.installed.clone();
        let tokens: BTreeMap<String, Option<String>> = self.config.sources.iter().map(|s| (s.name.clone(), self.config.token(&s.name))).collect();
        self.run_job("Checking the mods' files…", move |progress| {
            let wanted = install::wanted(&game, &indexes, &installed)?;
            for w in &wanted { install::fetch(&game, w, tokens.get(&w.source).cloned().flatten().as_deref(), progress)?; }
            progress.step("Comparing the files…");
            let bad = crate::care::check(&game, &wanted)?;
            if bad.is_empty() { return Ok(Outcome::Told("Every mod's files are as their versions have them.".into())) }
            let fixed = crate::care::repair(&game, &wanted, &bad)?;
            Ok(Outcome::Changed(format!("Repaired {fixed} file{} that differed from their versions.", if fixed == 1 { "" } else { "s" })))
        });
    }

    /// Remove every mod and the modpack itself: the plain game again (the mods' saved settings stay).
    pub fn uninstall_all(&mut self) {
        let Some(game) = self.game() else { return };
        self.run_job("Removing every mod…", move |progress| {
            install::apply(&game, &[], progress)?;
            Ok(Outcome::Changed("Removed: the game is plain Witch It again. (Your mods' settings stay, for a later install.)".into()))
        });
    }

    /// Close the game (it may take seconds: a job).
    pub fn close_game(&mut self) {
        self.run_job("Closing the game…", |_| { game::close(); Ok(Outcome::Told("Witch It was closed.".into())) });
    }

    /// A zip for a bug report, shown in its folder.
    pub fn bug_report(&mut self) {
        match crate::care::report(self.game().as_ref(), &self.config) {
            Ok(path) => { self.status = format!("Saved {}: send it with what you saw.", path.display()); crate::care::reveal(&path) }
            Err(e) => self.status = format!("No report: {e}"),
        }
    }

    /// Run work in the background with progress in the status line.
    fn run_job(&mut self, start: &str, work: impl FnOnce(&dyn Progress) -> Result<Outcome, String> + Send + 'static) {
        if self.busy() { return }
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.job_text = Some(start.into());
        std::thread::spawn(move || {
            let progress = Sender(tx.clone());
            let _ = tx.send(Job::Done(work(&progress)));
        });
    }

    pub fn save_preset(&mut self, name: &str) {
        let mods = self.installed.iter().map(|(k, v)| (k.clone(), self.config.tracks.get(k).filter(|_| !resolve::dev(v)).cloned().unwrap_or_else(|| v.clone()))).collect();
        let preset = Preset { name: name.to_string(), host: String::new(), mods, settings: self.read_settings() };
        if self.config.add_preset(preset) { self.save() } else { self.status = "A preset with these mods exists already.".into() }
    }

    /// Install the proposal's set in the background; its request takes effect when it is in.
    pub fn accept(&mut self) {
        let Some(Proposal { request, set, .. }) = self.proposal.take() else { return };
        let Some(game) = self.game() else { return };
        self.config.previous = self.installed.clone();
        self.config.changed_at = now();
        self.save();
        let indexes = self.ready_indexes();
        let tokens: BTreeMap<String, Option<String>> = self.config.sources.iter().map(|s| (s.name.clone(), self.config.token(&s.name))).collect();
        self.pending.clear();
        self.run_job("Starting…", move |progress| {
            let wanted = install::wanted(&game, &indexes, &set)?;
            for w in &wanted { install::fetch(&game, w, tokens.get(&w.source).cloned().flatten().as_deref(), progress)?; }
            install::apply(&game, &wanted, progress)?;
            Ok(Outcome::Installed(request))
        });
    }

    pub fn busy(&self) -> bool { self.job.is_some() }

    /// Once a frame: background results.
    pub fn tick(&mut self) {
        if let Some(rx) = &self.loading {
            let mut read = false;
            while let Ok((source, result)) = rx.try_recv() { self.indexes.insert(source, result); read = true }
            if read && self.sources_read() { self.settle(); self.tell_game() }
        }
        while let Ok((key, text)) = self.notes_rx.try_recv() { self.notes.insert(key, Some(text)); }
        if self.sources_read() {
            if let Some(preset) = self.after_fetch.take() { self.apply_preset(&preset) }
            if let Some(request) = self.retry.take() { self.propose(request) }
        }
        if !self.launcher_checked && self.config.launcher_updates != "never" {
            self.launcher_checked = true;
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || { let _ = tx.send(crate::update::fetch()); });
            self.launcher_versions = Some(rx);
        }
        if let Some(Ok(result)) = self.launcher_versions.as_ref().map(|rx| rx.try_recv()) {
            self.launcher_versions = None;
            // (no launcher.json yet, or offline: nothing to offer)
            self.launcher_update = result.ok().and_then(|v| crate::update::newer(&v));
            if self.config.launcher_updates == "auto" && self.launcher_update.is_some() && !self.busy() { self.update_launcher() }
        }
        if let Some(Ok(result)) = self.launcher_download.as_ref().map(|rx| rx.try_recv()) {
            self.launcher_download = None;
            match result {
                Ok(exe) => crate::update::restart(&exe),
                Err(e) => self.status = format!("The launcher was not updated: {e}"),
            }
        }
        if let Some(rx) = &self.job {
            let mut finished = None;
            while let Ok(message) = rx.try_recv() {
                match message {
                    Job::Step(text) => self.job_text = Some(text),
                    Job::Done(result) => finished = Some(result),
                }
            }
            if let Some(result) = finished {
                self.job = None;
                self.job_text = None;
                let restart = |text: String, running: bool| if running { format!("{text} Restart the game to use the changes.") } else { text };
                self.status = match result {
                    Ok(Outcome::Installed(request)) => {
                        let done = restart(format!("{}: done.", request.title), self.running);
                        self.take_effect(request).map_or(done.clone(), |e| format!("{done} {e}"))
                    }
                    Ok(Outcome::Changed(text)) => restart(text, self.running),
                    Ok(Outcome::Told(text)) => text,
                    Err(e) => format!("Not finished: {e}"),
                };
                self.read_installed();
            }
        }
        let mut origin_changed = false;
        while let Ok(seen) = self.seen.try_recv() { self.running = seen.running; origin_changed |= seen.origin.is_some() }
        if origin_changed { self.take_host_set() }
    }

    /// The mods' settings (each mod's settings.json and the shared hotkeys.json).
    pub fn read_settings(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Some(root) = self.install().and_then(game::saved_root) else { return out };
        if let Ok(text) = std::fs::read_to_string(root.join("hotkeys.json")) { out.insert("hotkeys.json".into(), text); }
        let Ok(entries) = std::fs::read_dir(&root) else { return out };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Ok(text) = std::fs::read_to_string(entry.path().join("settings.json")) { out.insert(format!("{name}/settings.json"), text); }
        }
        out
    }

    fn write_settings(&self, settings: &BTreeMap<String, String>) -> Result<(), String> {
        if settings.is_empty() { return Ok(()) }
        let root = self.install().and_then(game::saved_root).ok_or("the game's saved folder is not known")?;
        for (rel, text) in settings {
            if rel.contains("..") { continue }
            install::write_atomic(&root.join(rel), text.as_bytes())?;
        }
        Ok(())
    }

    /// Does a source still list this version?
    pub fn in_source(&self, key: &str, version: &str) -> bool {
        let (source, id) = resolve::split(key);
        self.indexes.get(source).and_then(|i| i.as_ref().ok()).is_some_and(|i| i.mods.get(id).is_some_and(|m| m.versions.contains_key(version)))
    }

    /// The version a preset's entry means: the version itself, or a track's newest version in the source (of a mod
    /// no source lists: in the library).
    pub fn preset_version(&self, key: &str, entry: &str) -> Option<String> {
        if !TRACKS.contains(&entry) { return Some(entry.to_string()) }
        let indexes = self.ready_indexes();
        match (Catalog { indexes: &indexes }).get(key) {
            Some(m) => resolve::track(m, entry),
            None => {
                let kept = self.library.iter().filter(|e| e.key == key).map(|e| (e.version.clone(), mods::Version::default())).collect();
                resolve::track(&mods::Mod { versions: kept, ..Default::default() }, entry)
            }
        }
    }

    /// Can a mod set's version be had: kept here, or still in its source?
    pub fn available(&self, key: &str, version: &str) -> bool {
        if TRACKS.contains(&version) { return self.preset_version(key, version).is_some() }
        self.game().is_some_and(|g| crate::registry::has(&g, key, version)) || self.in_source(key, version)
    }

    pub fn registry(&self) -> Vec<crate::registry::Entry> {
        self.game().map(|g| crate::registry::list(&g)).unwrap_or_default()
    }

    pub fn delete_version(&mut self, entry: &crate::registry::Entry) {
        match crate::registry::remove(entry) {
            Ok(()) => self.status = format!("Deleted {} {}.", resolve::split(&entry.key).1, entry.version),
            Err(e) => self.status = e,
        }
        self.library = self.registry();
    }

    /// Replace this launcher with the newer one and start it.
    pub fn update_launcher(&mut self) {
        if self.launcher_download.is_some() { return }
        let Some((version, sha)) = self.launcher_update.clone() else { return };
        self.status = format!("Updating the launcher to {version}…");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(crate::update::install(&version, &sha)); });
        self.launcher_download = Some(rx);
    }

    /// Is the newer launcher being downloaded now?
    pub fn updating_launcher(&self) -> bool { self.launcher_download.is_some() }

    /// Check for a newer launcher again (after its settings change).
    pub fn recheck_launcher(&mut self) { self.launcher_checked = false; self.launcher_update = None; }

    /// The game folder the player typed.
    pub fn use_manual_path(&mut self) {
        match game::manual(std::path::Path::new(self.manual_path.trim())) {
            Some(install) => {
                self.config.game = Some(install.win64.clone());
                self.installs.insert(0, install);
                self.chosen = 0;
                self.manual_path.clear();
                self.save();
                self.read_installed();
            }
            None => self.status = "No Witch It there: the folder should hold WitchIt/Binaries/Win64 with the game.".into(),
        }
    }

    pub fn add_source(&mut self) {
        let name = self.new_source.trim()
            .trim_start_matches("https://").trim_start_matches("github.com/").trim_end_matches('/').trim_end_matches(".git").to_string();
        let valid = name.split('/').count() == 2 && name.split('/').all(|p| !p.is_empty()
            && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)));
        if !valid { self.status = "A source is a GitHub repository: owner/repo.".into(); return }
        if self.config.sources.iter().any(|s| s.name == name) { self.status = "That source is in the list already.".into(); return }
        let token = self.new_token.trim();
        let token = (!token.is_empty()).then(|| crate::secret::seal(&name, token));
        self.config.sources.push(crate::config::Source { name, token });
        self.new_source.clear();
        self.new_token.clear();
        self.save();
        self.fetch();
    }

    pub fn set_token(&mut self, source: &str, token: &str) {
        if let Some(s) = self.config.sources.iter_mut().find(|s| s.name == source) {
            if let Some(old) = s.token.take() { crate::secret::forget(&old) }
            s.token = (!token.trim().is_empty()).then(|| crate::secret::seal(source, token.trim()));
        }
        self.save();
        self.fetch();
    }

    pub fn remove_source(&mut self, source: &str) {
        if let Some(stored) = self.config.sources.iter().find(|s| s.name == source).and_then(|s| s.token.clone()) { crate::secret::forget(&stored) }
        self.config.sources.retain(|s| s.name != source);
        self.save();
        self.fetch();
    }
}

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Quiet;
    impl Progress for Quiet { fn step(&self, _: &str) {} }

    /// A launcher with its own folder and a game holding mod A 1.0.0 of the source me/mods (which has A 1.1.0
    /// and B 1.0.0 too).
    fn launcher(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("witchit-plus-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = install::Game { root: dir.join("game"), library: dir.join("home").join("library") };
        std::fs::create_dir_all(game.home()).unwrap();
        let mut index = Index::default();
        for (id, folder, versions) in [("a", "A", &["1.0.0", "1.1.0"][..]), ("b", "B", &["1.0.0"][..])] {
            let mut m = crate::mods::Mod { folders: vec![folder.into()], ..Default::default() };
            for v in versions {
                let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                zip.start_file(format!("ue4ss/Mods/{folder}/manifest.lua"), zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(format!("return {{version='{v}',mod='{id}',source='me/mods'}}").as_bytes()).unwrap();
                let bytes = zip.finish().unwrap().into_inner();
                install::write_atomic(&crate::registry::path(&game, &format!("me/mods:{id}"), v), &bytes).unwrap();
                m.versions.insert(v.to_string(), crate::mods::Version { sha256: install::sha256_hex(&bytes), ..Default::default() });
            }
            index.mods.insert(id.to_string(), m);
        }
        let indexes: BTreeMap<String, Index> = [("me/mods".to_string(), index.clone())].into_iter().collect();
        let wanted = install::wanted(&game, &indexes, &[("me/mods:a".to_string(), "1.0.0".to_string())].into_iter().collect()).unwrap();
        install::apply(&game, &wanted, &Quiet).unwrap();
        let config = Config { sources: vec![crate::config::Source { name: "me/mods".into(), token: None }], ..Config::default() };
        let mut app = App::with(config, dir.join("home"), vec![game::Install { store: game::Store::Manual, win64: game.root.clone() }]);
        app.indexes.insert("me/mods".into(), Ok(index));
        (app, dir)
    }

    fn finish(app: &mut App) {
        for _ in 0..1000 {
            app.tick();
            if !app.busy() { return }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the job did not end");
    }

    #[test]
    fn a_cancelled_request_never_takes_effect() {
        // (review 22.11 A3: a preset chosen and cancelled had its tracks and settings applied by the next install)
        let (mut app, dir) = launcher("cancel");
        assert_eq!(app.installed.get("me/mods:a").map(String::as_str), Some("1.0.0"));
        let preset = Preset { name: "P".into(), mods: [("me/mods:a".to_string(), "latest".to_string())].into_iter().collect(), ..Default::default() };
        app.apply_preset(&preset);
        assert_eq!(app.proposal.as_ref().unwrap().request.tracks, [("me/mods:a".to_string(), Some("latest".to_string()))].into_iter().collect());
        app.proposal = None;   // (Cancel)
        // Another install (of another mod): only its own request takes effect.
        app.choose("me/mods:b", Choice::Version("1.0.0".into()));
        app.apply_choices();
        app.accept();
        finish(&mut app);
        assert_eq!(app.status, "Apply your changes: done.");
        assert_eq!(app.installed.get("me/mods:b").map(String::as_str), Some("1.0.0"));
        assert!(app.config.tracks.is_empty(), "the cancelled preset's track: {:?}", app.config.tracks);
        app.choose("me/mods:a", Choice::Version("1.1.0".into()));
        app.apply_choices();
        app.accept();
        finish(&mut app);
        assert_eq!(app.installed.get("me/mods:a").map(String::as_str), Some("1.1.0"));
        // A choice on the Mods page stays through an unrelated job, and takes effect with its own request.
        app.choose("me/mods:a", Choice::Track("latest".into(), "1.1.0".into()));
        app.check_and_repair();
        finish(&mut app);
        assert_eq!(app.status, "Every mod's files are as their versions have them.");
        assert!(app.config.tracks.is_empty() && app.pending.contains_key("me/mods:a"));
        app.apply_choices();
        assert_eq!(app.config.tracks.get("me/mods:a").map(String::as_str), Some("latest"), "nothing to install: it takes effect at once");
        // An accepted preset takes effect whole.
        app.pending.clear();
        app.config.tracks.clear();
        let preset = Preset { mods: [("me/mods:a".to_string(), "1.0.0".to_string())].into_iter().collect(), ..preset };
        app.config.tracks.insert("me/mods:a".into(), "latest".into());
        app.apply_preset(&preset);
        app.accept();
        finish(&mut app);
        assert_eq!(app.installed.get("me/mods:a").map(String::as_str), Some("1.0.0"));
        assert!(!app.installed.contains_key("me/mods:b"), "a preset is the whole set");
        assert!(app.config.tracks.is_empty(), "the preset names a version: the mod stays on it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mod_its_source_took_away_holds_nothing_up() {
        // (TODO 434: "its source does not list it" at every change, and the mod nowhere to be removed)
        let (mut app, dir) = launcher("unlisted");
        let game = app.game().unwrap();
        app.indexes.get_mut("me/mods").unwrap().as_mut().unwrap().mods.remove("a");
        // (installed by the game's own updater: the library never had it)
        for e in app.registry().iter().filter(|e| e.key == "me/mods:a") { crate::registry::remove(e).unwrap() }
        app.read_installed();
        assert_eq!(app.library.iter().filter(|e| e.key == "me/mods:a").map(|e| e.version.as_str()).collect::<Vec<_>>(), ["1.0.0"], "kept: no source gives it again");
        assert_eq!((app.local_keys(), app.unlisted("me/mods:a").as_str()), (vec!["me/mods:a".to_string()], "removed from me/mods"));
        assert!(app.moved.is_empty() && app.updates().is_empty());
        let change = |app: &mut App, key: &str, choice: Choice| {
            app.choose(key, choice);
            app.apply_choices();
            assert!(app.problems.is_none(), "{:?}", app.problems);
            app.accept();
            finish(app);
            assert_eq!(app.status, "Apply your changes: done.");
        };
        // Another mod comes, and it stays as it is; the check of the files knows it.
        change(&mut app, "me/mods:b", Choice::Version("1.0.0".into()));
        assert_eq!(app.installed.keys().collect::<Vec<_>>(), ["me/mods:a", "me/mods:b"]);
        app.check_and_repair();
        finish(&mut app);
        assert_eq!(app.status, "Every mod's files are as their versions have them.");
        // It can go, and come back from the library - by a preset following a track too.
        change(&mut app, "me/mods:a", Choice::None);
        assert!(!game.root.join("ue4ss/Mods/A").exists() && !app.installed.contains_key("me/mods:a"));
        change(&mut app, "me/mods:a", Choice::Version("1.0.0".into()));
        assert!(game.root.join("ue4ss/Mods/A/manifest.lua").is_file());
        assert!(app.available("me/mods:a", "latest") && !app.available("me/mods:a", "1.1.0"));
        // The same with its source removed from the list ("Installed mods stay").
        app.config.sources.clear();
        app.indexes.clear();
        app.read_installed();
        assert_eq!(app.unlisted("me/mods:a"), "source me/mods is not added (Sources)");
        change(&mut app, "me/mods:b", Choice::None);
        assert_eq!(app.installed.keys().collect::<Vec<_>>(), ["me/mods:a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mod_that_moved_comes_from_its_new_source() {
        // (27.12: Map sync and Main menu went from one source to another)
        let (mut app, dir) = launcher("moved");
        let game = app.game().unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("ue4ss/Mods/A/manifest.lua", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"return {version='1.0.0',mod='a2',source='you/mods'}").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        install::write_atomic(&crate::registry::path(&game, "you/mods:a2", "1.0.0"), &bytes).unwrap();
        let mut there = crate::mods::Mod { folders: vec!["A".into()], ..Default::default() };
        there.versions.insert("1.0.0".into(), crate::mods::Version { sha256: install::sha256_hex(&bytes), ..Default::default() });
        app.config.sources.push(crate::config::Source { name: "you/mods".into(), token: None });
        app.indexes.insert("you/mods".into(), Ok(Index { mods: [("a2".to_string(), there)].into_iter().collect() }));
        app.config.tracks.insert("me/mods:a".into(), "latest".into());
        let preset = |v: &str| Preset { name: v.into(), mods: [("me/mods:a".to_string(), v.to_string())].into_iter().collect(), ..Default::default() };
        app.config.presets = vec![preset("latest"), preset("1.0.0"), preset("1.1.0")];
        // Both sources list it: nothing moved.
        app.read_installed();
        assert!(app.moved.is_empty() && app.config.tracks.contains_key("me/mods:a"));
        app.indexes.get_mut("me/mods").unwrap().as_mut().unwrap().mods.remove("a");
        app.read_installed();
        assert_eq!(app.unlisted("me/mods:a"), "moved to you/mods");
        assert_eq!(app.config.tracks, [("you/mods:a2".to_string(), "latest".to_string())].into_iter().collect());
        assert_eq!(app.config.presets.iter().map(|p| p.mods.keys().next().unwrap().as_str()).collect::<Vec<_>>(),
            ["you/mods:a2", "you/mods:a2", "me/mods:a"], "a version only the library has stays what it was");
        assert_eq!(app.updates(), [("you/mods:a2".to_string(), "1.0.0".to_string())].into_iter().collect());
        // Any change brings it from there, told as one row.
        app.choose("me/mods:b", Choice::Version("1.0.0".into()));
        app.apply_choices();
        let rows: Vec<_> = app.proposal.as_ref().unwrap().changes.iter().map(|c| (c.key.as_str(), c.from.as_deref(), c.to.as_deref(), c.why.as_str())).collect();
        assert_eq!(rows, [("me/mods:b", None, Some("1.0.0"), "your choice"), ("you/mods:a2", Some("1.0.0"), Some("1.0.0"), "moved to you/mods")]);
        app.accept();
        finish(&mut app);
        assert_eq!(app.installed.keys().collect::<Vec<_>>(), ["me/mods:b", "you/mods:a2"]);
        assert!(std::fs::read_to_string(game.root.join("ue4ss/Mods/A/manifest.lua")).unwrap().contains("you/mods"), "its files are the new source's");
        assert!(app.updates().is_empty() && app.local_keys().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_local_build_in_the_game_is_one_version_of_its_mod() {
        // (review 22.11 A2: each look at a reinstalled build recorded it again, dated anew, and the library grew)
        let (mut app, dir) = launcher("local");
        let folder = dir.join("game/ue4ss/Mods/A");
        std::fs::write(folder.join("manifest.lua"), "return {version='1.1.0',mod='a',source='me/mods'}").unwrap();
        std::fs::write(folder.join("new.lua"), "x").unwrap();
        // (copied in by hand: the record of the source's version goes - the folder is no longer what it installed)
        let game = app.game().unwrap();
        let mut ledger = game.ledger();
        ledger["mods"]["me/mods:a"]["files"] = serde_json::json!([]);
        install::write_atomic(&game.ledger_path(), ledger.to_string().as_bytes()).unwrap();
        app.read_installed();
        let version = app.installed["me/mods:a"].clone();
        assert!(version.starts_with("1.1.0-dev.") && game.ledger()["mods"]["me/mods:a"]["source"] == "local", "{version}");
        let builds = |app: &App| app.library.iter().filter(|e| resolve::dev(&e.version)).count();
        assert_eq!(builds(&app), 1);
        // Installed again from the library (its files written anew), and looked at again: the same version.
        app.choose("me/mods:a", Choice::Version("1.0.0".into()));
        app.apply_choices();
        app.accept();
        finish(&mut app);
        app.choose("me/mods:a", Choice::Version(version.clone()));
        app.apply_choices();
        app.accept();
        finish(&mut app);
        app.read_installed();
        assert_eq!(app.installed["me/mods:a"], version);
        assert_eq!(builds(&app), 1, "one build, one version");
        assert_eq!(app.installed_choice("me/mods:a"), Choice::Version(version));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bulk_track_switch_and_who_classification() {
        let (mut app, dir) = launcher("bulk-track");
        // Add a nightly version to mod A and verify default_install_choice prefers latest release.
        let mut idx = app.indexes.get("me/mods").unwrap().as_ref().unwrap().clone();
        idx.mods.get_mut("a").unwrap().versions.insert(
            "1.2.0-nightly.202612020416".into(),
            crate::mods::Version::default(),
        );
        app.indexes.insert("me/mods".into(), Ok(idx.clone()));
        assert_eq!(
            app.default_install_choice(idx.mods.get("a").unwrap()),
            Some(Choice::Track("latest".into(), "1.1.0".into()))
        );

        // Bulk switch to nightly proposes 1.2.0-nightly and sets track = nightly.
        app.switch_all_track("nightly");
        let prop = app.proposal.as_ref().expect("nightly proposal");
        assert_eq!(prop.set.get("me/mods:a").map(String::as_str), Some("1.2.0-nightly.202612020416"));
        assert_eq!(prop.request.tracks.get("me/mods:a"), Some(&Some("nightly".into())));
        app.proposal = None;

        // Bulk switch to latest proposes 1.1.0 and sets track = latest.
        app.switch_all_track("latest");
        let prop = app.proposal.as_ref().expect("latest proposal");
        assert_eq!(prop.set.get("me/mods:a").map(String::as_str), Some("1.1.0"));
        assert_eq!(prop.request.tracks.get("me/mods:a"), Some(&Some("latest".into())));
        app.proposal = None;

        // The switch buttons show only when they change something (user 12-11).
        assert!(app.track_switch_needed("latest") && app.track_switch_needed("nightly"));   // (a 1.0.0)
        app.installed.insert("me/mods:a".into(), "1.1.0".into());
        assert!(!app.track_switch_needed("latest") && app.track_switch_needed("nightly"));
        app.installed.insert("me/mods:a".into(), "1.2.0-nightly.202612020416".into());
        assert!(app.track_switch_needed("latest") && !app.track_switch_needed("nightly"));
        // (a mod with no release is no reason for "latest release")
        idx.mods.get_mut("b").unwrap().versions = [("2.0.0-nightly.202612020416".to_string(), crate::mods::Version::default())].into_iter().collect();
        app.indexes.insert("me/mods".into(), Ok(idx.clone()));
        app.installed.insert("me/mods:a".into(), "1.1.0".into());
        app.installed.insert("me/mods:b".into(), "2.0.0-nightly.202612020416".into());
        assert!(!app.track_switch_needed("latest"));
        // (a local build is switched too - user 12-11)
        app.installed.insert("me/mods:a".into(), "1.1.0-dev.202612110837+abcdef12".into());
        assert!(app.track_switch_needed("latest"));
        // ("latest nightly" is a release newer than every nightly)
        idx.mods.get_mut("a").unwrap().versions.insert("1.2.0".into(), crate::mods::Version::default());
        app.indexes.insert("me/mods".into(), Ok(idx.clone()));
        app.installed.insert("me/mods:a".into(), "1.2.0".into());
        app.installed.remove("me/mods:b");
        assert!(!app.track_switch_needed("nightly") && !app.track_switch_needed("latest"));

        // Creative+host mods (Switch links, Editor tweaks) classify as Builder (Map makers only), not match Host.
        let switch_links = crate::mods::Mod { tags: vec!["creative".into(), "host".into()], sync: false, ..Default::default() };
        let pause_mod = crate::mods::Mod { tags: vec!["host".into(), "utility".into()], sync: false, ..Default::default() };
        let imp = crate::mods::Mod { tags: vec!["gameplay".into(), "host".into(), "client".into()], sync: true, ..Default::default() };
        assert_eq!(crate::pages::who(&switch_links), crate::pages::Who::Builder);
        assert_eq!(crate::pages::who(&pause_mod), crate::pages::Who::Host);
        assert_eq!(crate::pages::who(&imp), crate::pages::Who::Everyone);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
