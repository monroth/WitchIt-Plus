// The launcher's own settings, sources and presets, in the user's config folder.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A GitHub repository that offers mods (its witchit-mods.json). A private one has a read-only
/// token, kept protected (see secret.rs).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// A set of mods and their exact versions ("owner/repo:id" -> version).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Preset {
    pub name: String,
    /// Where it came from: empty for the player's own, else the host's server name.
    #[serde(default)]
    pub host: String,
    pub mods: BTreeMap<String, String>,
    /// The mods' settings at saving: path under Saved/WitchItRuntime -> content.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub sources: Vec<Source>,
    /// The default sources this player has had: one added to the defaults later is added once on the next start
    /// (user 12-11: 0.1.0 had Core and Modpack only); one the player removed stays removed. (Absent in older
    /// settings: none known yet.)
    #[serde(default)]
    pub known_defaults: Vec<String>,
    /// The game folder the player picked (else the one found).
    pub game: Option<PathBuf>,
    /// Keep the mod sets of hosts the game joined as presets.
    pub save_host_presets: bool,
    /// The host's set last seen in the game's record ("host@time"), so each is kept once.
    pub host_seen: String,
    pub presets: Vec<Preset>,
    pub show_prerelease: bool,
    pub show_libraries: bool,
    /// Mods that follow a track ("latest" or "nightly") and are updated with it; others stay on
    /// the version chosen.
    pub tracks: BTreeMap<String, String>,
    /// Updates of the launcher (its releases only - user 12-11: nightlies are handed out by hand): "auto", "ask" or "never".
    pub launcher_updates: String,
    /// The set installed before the last change and when that change was made: a mod that fails
    /// in the game after it can go back.
    pub previous: BTreeMap<String, String>,
    pub changed_at: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            sources: DEFAULT_SOURCES.map(|name| Source { name: name.to_string(), token: None }).to_vec(),
            known_defaults: DEFAULT_SOURCES.map(String::from).to_vec(),
            game: None,
            save_host_presets: true,
            host_seen: String::new(),
            presets: Vec::new(),
            show_prerelease: false,
            show_libraries: false,
            tracks: BTreeMap::new(),
            launcher_updates: "ask".into(),
            previous: BTreeMap::new(),
            changed_at: 0,
        }
    }
}

/// The sources a new player starts with: the base, the Witch It+ mods and Anium's (private: usable with a token).
pub const DEFAULT_SOURCES: [&str; 3] = [crate::mods::BASE_SOURCE, crate::mods::MODPACK_SOURCE, crate::mods::ANIUM_SOURCE];

pub fn dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("witchit-plus")
}

impl Config {
    /// The settings, and what to tell when the file could not be read: it is then kept beside under
    /// another name (its presets and tokens are not lost to the next save) and the defaults are used.
    pub fn load(dir: &std::path::Path) -> (Config, Option<String>) {
        let path = dir.join("config.json");
        let read = std::fs::read_to_string(&path).map_err(|e| (e.kind() == std::io::ErrorKind::NotFound, e.to_string()))
            .and_then(|text| serde_json::from_str::<Config>(&text).map_err(|e| (false, e.to_string())));
        let (mut config, told) = match read {
            Ok(config) => (config, None),
            Err((true, _)) => (Config::default(), None),
            Err((false, why)) => {
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let aside = dir.join(format!("config.unreadable-{stamp}.json"));
                let told = match std::fs::rename(&path, &aside) {
                    Ok(()) => format!("Your settings could not be read ({why}): they are kept as {}, and the defaults are used.", aside.display()),
                    Err(e) => format!("Your settings could not be read ({why}) nor kept aside ({e}): the defaults are used."),
                };
                (Config::default(), Some(told))
            }
        };
        // (the base is always a source)
        if !config.sources.iter().any(|s| s.name == crate::mods::BASE_SOURCE) {
            config.sources.insert(0, Source { name: crate::mods::BASE_SOURCE.to_string(), token: None });
        }
        config.add_new_defaults();
        (config, told)
    }

    /// Into the launcher's folder (`dir()`; a test's own).
    pub fn save(&self, d: &std::path::Path) -> Result<(), String> {
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // (written beside and moved over: a crash never leaves half a file)
        let tmp = d.join("config.json.new");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        crate::secret::owner_only(&tmp);
        std::fs::rename(tmp, d.join("config.json")).map_err(|e| e.to_string())
    }

    /// Default sources this player has not had yet are added (once: then they are known).
    fn add_new_defaults(&mut self) {
        for name in DEFAULT_SOURCES {
            if self.known_defaults.iter().any(|k| k == name) { continue }
            if !self.sources.iter().any(|s| s.name == name) { self.sources.push(Source { name: name.to_string(), token: None }) }
            self.known_defaults.push(name.to_string());
        }
    }

    pub fn token(&self, source: &str) -> Option<String> {
        self.sources.iter().find(|s| s.name == source)?.token.as_deref().and_then(crate::secret::open)
    }

    /// What the presets and the tracks say of a mod that moved to another source (old key -> new key) is said of
    /// it there, a preset's entry when the new source has it (`has`). Did anything change?
    pub fn follow(&mut self, moved: &BTreeMap<String, String>, has: impl Fn(&str, &str) -> bool) -> bool {
        let mut changed = false;
        for (old, new) in moved {
            if let Some(track) = self.tracks.remove(old) { self.tracks.entry(new.clone()).or_insert(track); changed = true }
            for preset in &mut self.presets {
                let Some(v) = preset.mods.get(old).filter(|v| has(new, v)).cloned() else { continue };
                preset.mods.remove(old);
                preset.mods.entry(new.clone()).or_insert(v);
                changed = true;
            }
        }
        changed
    }

    /// Keep a preset under its name, or "name (2)" … when another preset has the name already.
    /// A set kept already is not added again.
    pub fn add_preset(&mut self, mut preset: Preset) -> bool {
        if self.presets.iter().any(|p| p.mods == preset.mods && p.settings == preset.settings) { return false }
        let base = preset.name.clone();
        let mut n = 2;
        while self.presets.iter().any(|p| p.name == preset.name) {
            preset.name = format!("{base} ({n})");
            n += 1;
        }
        self.presets.push(preset);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreadable_settings_are_kept() {
        // (review 22.11: a file that did not parse became the defaults, and the next save wrote over its presets and tokens)
        let dir = std::env::temp_dir().join(format!("witchit-plus-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (config, told) = Config::load(&dir);
        assert!(told.is_none() && config.presets.is_empty(), "no file: the defaults, nothing to tell");
        let broken = r#"{"presets": [{"name": "Night", "mods": {}}], "sources": 5}"#;
        std::fs::write(dir.join("config.json"), broken).unwrap();
        let (config, told) = Config::load(&dir);
        assert!(told.is_some() && config.presets.is_empty());
        assert!(!dir.join("config.json").exists(), "the next save writes a new file");
        let kept: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
        assert_eq!(kept, vec![broken.to_string()], "the unreadable file is kept as it was");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_default_sources_come_once() {
        // (settings of 0.1.0: Core and Modpack, no record of defaults)
        let dir = std::env::temp_dir().join(format!("witchit-plus-defaults-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), r#"{"sources": [{"name": "monroth/WitchIt-Core"}, {"name": "monroth/WitchIt-Modpack"}, {"name": "someone/else"}]}"#).unwrap();
        let (mut config, _) = Config::load(&dir);
        let names = |c: &Config| c.sources.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&config), vec!["monroth/WitchIt-Core", "monroth/WitchIt-Modpack", "someone/else", crate::mods::ANIUM_SOURCE]);
        // (removed by the player: it stays removed)
        config.sources.retain(|s| s.name != crate::mods::ANIUM_SOURCE);
        config.save(&dir).unwrap();
        let (config, _) = Config::load(&dir);
        assert_eq!(names(&config), vec!["monroth/WitchIt-Core", "monroth/WitchIt-Modpack", "someone/else"]);
        // (a new player has them all, known)
        let (config, _) = Config::load(&dir.join("none"));
        assert_eq!(names(&config), DEFAULT_SOURCES.to_vec());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_sources_include_base_modpack_and_anium() {
        let names: Vec<String> = Config::default().sources.into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec![crate::mods::BASE_SOURCE, crate::mods::MODPACK_SOURCE, crate::mods::ANIUM_SOURCE]);
    }
}
