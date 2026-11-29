//! User appearance is presentation state, independent of document snapshots and undo.
//! The browser resolves the system preference; all native controls use ThemeVariant.

use crate::{design, dispatch, widgets::*};
use ferroui_base::styling::ThemeVariant;
use ferroui_view::prelude::*;
use serde::Serialize;
use serde_json::json;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AppearancePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearancePreference {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "system" => Ok(Self::System),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err("Appearance must be system, light, or dark."),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceState {
    pub preference: AppearancePreference,
    pub effective: ColorScheme,
    pub system_dark: bool,
}

impl AppearanceState {
    pub fn resolve(preference: AppearancePreference, system_dark: bool) -> Self {
        let dark = match preference {
            AppearancePreference::System => system_dark,
            AppearancePreference::Light => false,
            AppearancePreference::Dark => true,
        };
        Self {
            preference,
            effective: if dark {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            },
            system_dark,
        }
    }

    pub fn theme_variant(self) -> ThemeVariant {
        match self.effective {
            ColorScheme::Light => ThemeVariant::light(),
            ColorScheme::Dark => ThemeVariant::dark(),
        }
    }
}

ferroui_base::ferro_thread_local! {
    static APPEARANCE: Cell<AppearanceState> = const { Cell::new(AppearanceState {
        preference: AppearancePreference::System,
        effective: ColorScheme::Light,
        system_dark: false,
    }) };
}

pub fn snapshot() -> AppearanceState {
    APPEARANCE.with(Cell::get)
}

/// Safe before Application initialization. The app reads this value for its first frame.
pub fn set(preference: &str, system_dark: bool) -> Result<AppearanceState, &'static str> {
    let state = AppearanceState::resolve(AppearancePreference::parse(preference)?, system_dark);
    let changed = APPEARANCE.with(|slot| slot.replace(state) != state);
    if changed {
        crate::REVISION.with(|slot| {
            if let Some(signal) = slot.get() {
                signal.update(|value| *value = value.wrapping_add(1));
            }
        });
    }
    Ok(state)
}

pub(crate) fn settings(name: &str) -> Element {
    let state = snapshot();
    rsx! {StackPanel{spacing:6.0,max_width:design::FORM_FIELD_MAX_WIDTH,
        {select_field(
            "Appearance", name.to_string(),
            &[("system", "Use system setting"), ("light", "Light"), ("dark", "Dark")],
            state.preference.as_str(),
            |value|dispatch(json!({"type":"appearance","value":value})),
        )}
        {caption(if state.preference == AppearancePreference::System {
            match state.effective {
                ColorScheme::Light => "Follows your device. Currently using light mode.",
                ColorScheme::Dark => "Follows your device. Currently using dark mode.",
            }
        } else {
            "Your workspace appearance is saved on this device."
        })}
    }}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_is_live_and_explicit_choices_override_device_theme() {
        for (preference, system_dark, expected) in [
            (AppearancePreference::System, false, ColorScheme::Light),
            (AppearancePreference::System, true, ColorScheme::Dark),
            (AppearancePreference::Light, false, ColorScheme::Light),
            (AppearancePreference::Light, true, ColorScheme::Light),
            (AppearancePreference::Dark, false, ColorScheme::Dark),
            (AppearancePreference::Dark, true, ColorScheme::Dark),
        ] {
            assert_eq!(
                AppearanceState::resolve(preference, system_dark).effective,
                expected
            );
        }
    }

    #[test]
    fn exported_state_uses_the_browser_contract_and_rejects_unknown_preferences() {
        let state = AppearanceState::resolve(AppearancePreference::System, true);
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            json!({
                "preference":"system", "effective":"dark", "systemDark":true,
            })
        );
        assert!(AppearancePreference::parse("auto").is_err());
        for name in ["system", "light", "dark"] {
            assert_eq!(AppearancePreference::parse(name).unwrap().as_str(), name);
        }
    }
}
