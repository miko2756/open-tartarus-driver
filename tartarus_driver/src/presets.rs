// Named presets for the settings app.
//
// Each preset is a full ConfigPayload saved as presets/<name>.json next to
// config.toml. config.toml stays the one file the driver actually runs on:
// "activating" a preset just validates it and writes it to config.toml (the
// driver hot-reloads it within about a second). presets/active.txt remembers
// which preset that was, so the settings app can show it in its dropdown.

use crate::config::ConfigPayload;
use crate::config::DriverConfig;
use std::path::PathBuf;

const ACTIVE_FILE: &str = "active.txt";
const FIRST_PRESET: &str = "Default";
const MAX_NAME_CHARS: usize = 60;

fn dir() -> PathBuf {
    crate::app_root().join("presets")
}

/// Trims the name and rejects anything that can't be a Windows file name.
pub fn clean_name(name: &str) -> Result<String, String> {
    let n = name.trim().trim_end_matches('.').trim();
    if n.is_empty() {
        return Err("The preset needs a name.".into());
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Err(format!("Preset names can be at most {MAX_NAME_CHARS} characters."));
    }
    if n.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) {
        return Err("Preset names can't contain \\ / : * ? \" < > |".into());
    }
    let upper = n.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if reserved.contains(&stem) {
        return Err("That name is reserved by Windows. Pick another one.".into());
    }
    Ok(n.to_string())
}

fn path_for(name: &str) -> Result<PathBuf, String> {
    Ok(dir().join(format!("{}.json", clean_name(name)?)))
}

fn read_active() -> Option<String> {
    let s = std::fs::read_to_string(dir().join(ACTIVE_FILE)).ok()?;
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn write_active(name: &str) -> Result<(), String> {
    std::fs::write(dir().join(ACTIVE_FILE), name).map_err(|e| format!("Couldn't save the active preset: {e}"))
}

fn names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
                p.file_stem().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

fn write_preset(name: &str, payload: &ConfigPayload) -> Result<(), String> {
    payload.validate()?;
    std::fs::create_dir_all(dir()).map_err(|e| format!("Couldn't create the presets folder: {e}"))?;
    let json = serde_json::to_string_pretty(payload).map_err(|e| e.to_string())?;
    std::fs::write(path_for(name)?, json).map_err(|e| format!("Couldn't save the preset: {e}"))
}

/// The preset list, creating a "Default" preset from the current
/// config.toml the first time, so there's always at least one.
pub fn list() -> Result<serde_json::Value, String> {
    let mut all = names();
    if all.is_empty() {
        let cfg: DriverConfig = crate::config::load();
        write_preset(FIRST_PRESET, &ConfigPayload::from_driver_config(&cfg))?;
        write_active(FIRST_PRESET)?;
        all = names();
    }
    let active = read_active().filter(|a| all.iter().any(|n| n.eq_ignore_ascii_case(a)));
    Ok(serde_json::json!({ "active": active, "presets": all }))
}

pub fn get(name: &str) -> Result<ConfigPayload, String> {
    let text = std::fs::read_to_string(path_for(name)?).map_err(|_| format!("There's no preset called \"{name}\"."))?;
    serde_json::from_str(&text).map_err(|e| format!("The preset file is damaged: {e}"))
}

/// Saves a preset; if `activate`, also makes it the running config.
pub fn save(name: &str, payload: &ConfigPayload, activate: bool) -> Result<(), String> {
    let name = clean_name(name)?;
    write_preset(&name, payload)?;
    if activate {
        payload.validate_and_save()?;
        write_active(&name)?;
    }
    Ok(())
}

pub fn delete(name: &str) -> Result<(), String> {
    if names().len() <= 1 {
        return Err("You can't delete the last preset.".into());
    }
    std::fs::remove_file(path_for(name)?).map_err(|e| format!("Couldn't delete the preset: {e}"))
}

pub fn rename(from: &str, to: &str) -> Result<(), String> {
    let to = clean_name(to)?;
    let src = path_for(from)?;
    let dst = path_for(&to)?;
    let same_file = from.trim().eq_ignore_ascii_case(&to);
    if dst.exists() && !same_file {
        return Err(format!("There's already a preset called \"{to}\"."));
    }
    std::fs::rename(&src, &dst).map_err(|e| format!("Couldn't rename the preset: {e}"))?;
    if read_active().is_some_and(|a| a.eq_ignore_ascii_case(from.trim())) {
        write_active(&to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clean_name;

    #[test]
    fn names_are_checked() {
        assert_eq!(clean_name("  Drawing  ").unwrap(), "Drawing");
        assert!(clean_name("").is_err());
        assert!(clean_name("a/b").is_err());
        assert!(clean_name("con").is_err());
        assert!(clean_name(&"x".repeat(61)).is_err());
        assert_eq!(clean_name("Game 2.").unwrap(), "Game 2");
    }
}
