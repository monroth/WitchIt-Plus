// The mods: what the sources offer (their witchit-mods.json) and what is installed (the
// updater's ledger and each mod folder's manifest.lua).
use eframe::egui;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The base (Core, UI Kit and the other libraries every mod needs): always a source, it cannot be removed.
pub const BASE_SOURCE: &str = "monroth/WitchIt-Core";
/// The Witch It+ mods: a source from the start.
pub const MODPACK_SOURCE: &str = "monroth/WitchIt-Modpack";
/// Anium's mods (Creative Tools, Imposturous, Switch links): a source from the start too; its owner may keep it private.
pub const ANIUM_SOURCE: &str = "Anium58/Witchit-modpack";

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Version {
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub needs: BTreeMap<String, String>,
    #[serde(default)]
    pub folders: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Mod {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Every player in a match needs the host's version.
    #[serde(default)]
    pub sync: bool,
    #[serde(default)]
    pub folders: Vec<String>,
    /// Its icon: a PNG in its source's repository, "icons/<id>.png", empty when it has none. (User 12-11:
    /// the picture is the source's, not the mod's - shown without downloading the mod.)
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub versions: BTreeMap<String, Version>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Index {
    #[serde(default)]
    pub mods: BTreeMap<String, Mod>,
}

#[cfg(windows)]
fn agent() -> ureq::Agent {
    let tls = native_tls::TlsConnector::new().expect("system TLS");
    ureq::AgentBuilder::new().tls_connector(std::sync::Arc::new(tls)).build()
}
#[cfg(not(windows))]
fn agent() -> ureq::Agent { ureq::AgentBuilder::new().build() }

/// A file of a source's default branch. A public source's is read as a plain file; with a token
/// (a private source) through GitHub's API, the only place the token is sent.
pub fn file(source: &str, path: &str, token: Option<&str>, cap: u64) -> Result<Vec<u8>, String> {
    let response = match token {
        None => agent().get(&format!("https://raw.githubusercontent.com/{source}/HEAD/{path}")).call(),
        Some(token) => agent().get(&format!("https://api.github.com/repos/{source}/contents/{path}"))
            .set("Authorization", &format!("Bearer {token}"))
            .set("Accept", "application/vnd.github.raw")
            .set("X-GitHub-Api-Version", "2022-11-28")
            .call(),
    }.map_err(|e| format!("{source}: {e}"))?;
    read_capped(response, cap).map_err(|e| format!("{source} {path}: {e}"))
}

/// A source's index.
pub fn fetch(source: &str, token: Option<&str>) -> Result<Index, String> {
    let body = file(source, "witchit-mods.json", token, 64 * 1024 * 1024)?;
    serde_json::from_slice(&body).map_err(|e| format!("{source}: the index cannot be read: {e}"))
}

/// A mod's icon from its source, as an image (None: it has none, or it cannot be read or is no PNG).
pub fn icon(source: &str, m: &Mod, token: Option<&str>) -> Option<egui::ColorImage> {
    // (only a PNG under icons/ of the source: the index cannot point anywhere else in the repository)
    let path = m.icon.strip_prefix("icons/").filter(|n| n.ends_with(".png") && !n.contains('/') && !n.contains(".."))?;
    let bytes = file(source, &format!("icons/{path}"), token, 1024 * 1024).ok()?;
    decode_icon(&bytes)
}

/// A PNG as a 128 x 128 image (shown at 56 points: sharp on a doubled screen too).
pub fn decode_icon(bytes: &[u8]) -> Option<egui::ColorImage> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?
        .resize_to_fill(128, 128, image::imageops::FilterType::Lanczos3).into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], image.as_raw()))
}

/// A file of a public repository's default branch.
pub fn raw(source: &str, file: &str) -> Result<String, String> {
    agent().get(&format!("https://raw.githubusercontent.com/{source}/HEAD/{file}")).call()
        .map_err(|e| format!("{source}: {e}"))?
        .into_string().map_err(|e| format!("{source}: {e}"))
}

fn read_capped(response: ureq::Response, cap: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    response.into_reader().take(cap + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > cap { return Err("too large".into()) }
    Ok(bytes)
}

/// A release asset of a source (a private one through the API, with its token).
pub fn download(source: &str, tag: &str, asset: &str, token: Option<&str>, cap: u64) -> Result<Vec<u8>, String> {
    let fail = |e: String| format!("{source} {tag}/{asset}: {e}");
    let Some(token) = token else {
        let url = format!("https://github.com/{source}/releases/download/{tag}/{asset}");
        return read_capped(agent().get(&url).call().map_err(|e| fail(e.to_string()))?, cap).map_err(fail);
    };
    let api = |url: &str, accept: &str| agent().get(url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", accept)
        .set("X-GitHub-Api-Version", "2022-11-28")
        .call();
    let release: serde_json::Value = api(&format!("https://api.github.com/repos/{source}/releases/tags/{tag}"), "application/vnd.github+json")
        .map_err(|e| fail(e.to_string()))?.into_string().map_err(|e| fail(e.to_string()))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| fail(e.to_string())))?;
    let id = release["assets"].as_array().into_iter().flatten()
        .find(|a| a["name"] == asset).and_then(|a| a["id"].as_u64())
        .ok_or_else(|| fail("no such asset".into()))?;
    let response = api(&format!("https://api.github.com/repos/{source}/releases/assets/{id}"), "application/octet-stream")
        .map_err(|e| fail(e.to_string()))?;
    read_capped(response, cap).map_err(fail)
}

/// A release's notes (its text on GitHub), empty when it has none.
pub fn release_notes(source: &str, tag: &str, token: Option<&str>) -> Result<String, String> {
    let mut request = agent().get(&format!("https://api.github.com/repos/{source}/releases/tags/{tag}"))
        .set("Accept", "application/vnd.github+json").set("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token { request = request.set("Authorization", &format!("Bearer {token}")) }
    let text = request.call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(value["body"].as_str().unwrap_or("").trim().to_string())
}

/// What follows `key=` in a manifest.lua (the key as a whole word: `mod=` is not `mode=`'s end).
fn manifest_value<'t>(text: &'t str, key: &str) -> Option<&'t str> {
    let pattern = format!("{key}=");
    text.match_indices(&pattern)
        .find(|(at, _)| text[..*at].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_'))
        .map(|(at, _)| &text[at + pattern.len()..])
}

/// The strings of a manifest.lua's list field (`needs={'A','B'}`).
pub fn manifest_list(text: &str, key: &str) -> Vec<String> {
    let Some(list) = manifest_value(text, key).and_then(|r| r.strip_prefix('{')).and_then(|r| r.split_once('}')).map(|(l, _)| l) else { return Vec::new() };
    list.split(',').map(|s| s.trim().trim_matches(|c| c == '\'' || c == '"').to_string()).filter(|s| !s.is_empty()).collect()
}

/// A plain string field of a manifest.lua (`key='value'`).
pub fn manifest_field(text: &str, key: &str) -> Option<String> {
    let rest = manifest_value(text, key)?;
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let end = rest[1..].find(quote)?;
    Some(rest[1..1 + end].to_string())
}

/// The mod a mod folder's manifest names: "source:mod", else (no source names it) "local:<folder>".
pub fn manifest_key(text: &str, folder: &str) -> String {
    match (manifest_field(text, "source"), manifest_field(text, "mod")) {
        (Some(source), Some(id)) => format!("{source}:{id}"),
        _ => format!("local:{folder}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest() {
        let text = "return {id='Pause',version='0.1.0',\n enabled=true}";
        assert_eq!(manifest_field(text, "version").as_deref(), Some("0.1.0"));
        assert_eq!(manifest_field(text, "id").as_deref(), Some("Pause"));
        assert_eq!(manifest_list("return {id='A',needs={'EffectKit', \"MapKit\"},x=1}", "needs"), vec!["EffectKit", "MapKit"]);
        assert!(manifest_list(text, "needs").is_empty());
        assert_eq!(manifest_key("return {id='FillAPotPlus',mode='x',mod='fillapot-plus',source='me/mods'}", "FillAPotPlus"), "me/mods:fillapot-plus");
        assert_eq!(manifest_key("return {id='AutoHost',version='0.2.0'}", "AutoHost"), "local:AutoHost");
        assert_eq!(manifest_key("return {id='ExampleMod',mod='example-mod'}", "ExampleMod"), "local:ExampleMod", "a mod without a source is local");
    }

    #[test]
    fn icons() {
        // (any PNG becomes 128 x 128; anything else, or a path outside icons/, is no icon)
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(100, 50, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let icon = decode_icon(&png).expect("a PNG");
        assert_eq!(icon.size, [128, 128]);
        assert_eq!(icon.pixels[0], egui::Color32::from_rgb(255, 0, 0));
        assert!(decode_icon(b"not a png").is_none());
        for path in ["", "../witchit-mods.json", "icons/../x.png", "icons/a/b.png", "icons/x.jpg", "x.png"] {
            assert!(super::icon("nobody/none", &Mod { icon: path.into(), ..Default::default() }, None).is_none(), "{path}");
        }
        let index: Index = serde_json::from_str(r#"{"mods":{"a":{"icon":"icons/a.png"},"b":{}}}"#).unwrap();
        assert_eq!(index.mods["a"].icon, "icons/a.png");
        assert_eq!(index.mods["b"].icon, "");
    }
}
