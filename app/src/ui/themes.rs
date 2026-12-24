//! The color themes: `theme.json` is the base, `themes.json` what each
//! theme changes of it, light and dark.

use std::sync::OnceLock;

use nsh_base::Theme;
use serde_json::{Map, Value};

/// A theme to choose in the settings.
pub struct Choice {
    pub id: String,
    /// Its name, in the source language.
    pub name: String,
    pub theme: Theme,
}

/// Every theme, the app's own first.
pub fn all() -> &'static [Choice] {
    static ALL: OnceLock<Vec<Choice>> = OnceLock::new();
    ALL.get_or_init(|| {
        let base: Value =
            serde_json::from_str(include_str!("../../theme.json")).unwrap_or_default();
        let list: Vec<Value> =
            serde_json::from_str(include_str!("../../themes.json")).unwrap_or_default();
        list.iter()
            .filter_map(|t| {
                let mut json = base.clone();
                for mode in ["light", "dark"] {
                    let to: &mut Map<_, _> = json["cssVars"][mode].as_object_mut()?;
                    to.extend(t[mode].as_object()?.clone());
                }
                Some(Choice {
                    id: t["id"].as_str()?.to_owned(),
                    name: t["name"].as_str()?.to_owned(),
                    theme: Theme::from_json(&json.to_string()).ok()?,
                })
            })
            .collect()
    })
}

/// The theme `id`; the app's own for one it does not know.
pub fn of(id: &str) -> Option<&'static Choice> {
    all().iter().find(|t| t.id == id).or_else(|| all().first())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(hex: &str) -> f64 {
        let part = |i: usize| {
            let v = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    /// Text reads (4.5 : 1) on what it stands on, in every theme and mode.
    #[test]
    fn every_theme_reads() {
        let base: Value = serde_json::from_str(include_str!("../../theme.json")).unwrap();
        let list: Vec<Value> = serde_json::from_str(include_str!("../../themes.json")).unwrap();
        assert_eq!(list.len(), all().len());
        let mut bad = Vec::new();
        for t in &list {
            for mode in ["light", "dark"] {
                let color = |name: &str| {
                    let v = t[mode].get(name).unwrap_or(&base["cssVars"][mode][name]);
                    light(v.as_str().unwrap())
                };
                let inks: Vec<_> = crate::tables::COLORS
                    .iter()
                    .map(|c| (format!("ink-{}", c.0), format!("tint-{}", c.0)))
                    .collect();
                let painted = inks
                    .iter()
                    .flat_map(|(i, t)| [(i.as_str(), "background"), ("foreground", t.as_str())]);
                for (text, on) in [
                    ("foreground", "background"),
                    ("foreground", "sidebar-accent"),
                    ("muted-foreground", "background"),
                    ("muted-foreground", "sidebar"),
                    ("muted-foreground", "popover"),
                    ("muted-foreground", "accent"),
                    ("primary", "background"),
                    ("primary-foreground", "primary"),
                    ("accent-surface-foreground", "accent-surface"),
                    ("destructive", "background"),
                ]
                .into_iter()
                .chain(painted)
                {
                    let (a, b) = (color(text), color(on));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    if ratio < 4.5 {
                        bad.push(format!("{} {mode}: {text} on {on} {ratio:.2}", t["id"]));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
