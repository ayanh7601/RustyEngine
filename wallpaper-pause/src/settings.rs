use serde::Deserialize;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Algorithm {
    Foreground,
    AllProcess,
    #[default]
    Grid,
    Off,
    /// Old name for Game Mode, replaced on load.
    Direct3d,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// Lowercase executable name.
    pub app: String,
    /// `false` means this app's windows never cause a pause.
    pub pause: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pause_algorithm: Algorithm,
    pub game_mode: bool,
    pub game_mode_borderless: bool,
    pub games: Vec<String>,
    pub battery_pause: bool,
    pub battery_saver_pause: bool,
    pub remote_desktop_pause: bool,
    pub resume_delay_ms: u32,
    pub poll_interval_ms: u32,
    /// Not a pause setting, but the video host reads it from the same file.
    pub hardware_acceleration: bool,
    #[serde(skip)]
    pub rules: Vec<Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pause_algorithm: Algorithm::Grid,
            game_mode: false,
            game_mode_borderless: true,
            games: Vec::new(),
            battery_pause: true,
            battery_saver_pause: false,
            remote_desktop_pause: false,
            resume_delay_ms: 500,
            poll_interval_ms: 250,
            hardware_acceleration: true,
            rules: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct RulesFile {
    #[serde(default)]
    rules: Vec<RuleEntry>,
}

#[derive(Deserialize)]
struct RuleEntry {
    path: String,
    rule: String,
}

fn parse<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    toml::from_str(&text).map_err(|error| format!("could not parse {}: {error}", path.display()))
}

impl Settings {
    pub fn load(config: Option<&Path>, rules: Option<&Path>) -> Result<Self, String> {
        let mut settings: Self = match config {
            Some(path) => parse(path)?,
            None => Self::default(),
        };
        if settings.pause_algorithm == Algorithm::Direct3d {
            settings.pause_algorithm = Algorithm::Grid;
            settings.game_mode = true;
        }
        settings.poll_interval_ms = settings.poll_interval_ms.clamp(50, 10_000);
        if let Some(path) = rules {
            let file: RulesFile = parse(path)?;
            settings.rules = file
                .rules
                .into_iter()
                .filter_map(|entry| {
                    let app = entry.path.rsplit(['\\', '/']).next()?.to_lowercase();
                    let pause = match entry.rule.as_str() {
                        "pause" => true,
                        "ignore" => false,
                        _ => return None,
                    };
                    Some(Rule { app, pause })
                })
                .collect();
        }
        Ok(settings)
    }
}
