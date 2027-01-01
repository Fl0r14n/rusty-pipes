//! The light and dark colours of the desktop windows.

use eframe::egui;
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::config;

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowTheme {
    /// Changes with the system
    #[default]
    System,
    Light,
    Dark,
}

impl From<WindowTheme> for egui::ThemePreference {
    fn from(theme: WindowTheme) -> Self {
        match theme {
            WindowTheme::System => Self::System,
            WindowTheme::Light => Self::Light,
            WindowTheme::Dark => Self::Dark,
        }
    }
}

/// Gives a new window the saved theme.
pub fn use_saved_theme(ctx: &egui::Context) {
    let theme = config::load_settings().map_or_else(|_| WindowTheme::default(), |s| s.theme);
    ctx.set_theme(theme);
    #[cfg(target_os = "linux")]
    portal::follow_system(ctx);
}

/// Draws the button with the choice of themes.
pub fn draw_theme_button(ui: &mut egui::Ui) {
    let mut preference = ui.ctx().options(|options| options.theme_preference);
    let icon = if ui.visuals().dark_mode {
        "🌙"
    } else {
        "☀"
    };
    let button = ui.menu_button(icon, |ui| {
        for (theme, name) in [
            (WindowTheme::System, t!("web.theme_system")),
            (WindowTheme::Light, t!("web.theme_light")),
            (WindowTheme::Dark, t!("web.theme_dark")),
        ] {
            if ui
                .radio_value(&mut preference, theme.into(), name)
                .clicked()
            {
                ui.ctx().set_theme(theme);
                config::change_settings_later(move |settings| settings.theme = theme);
                ui.close();
            }
        }
    });
    button.response.on_hover_text(t!("web.theme_title"));
}

/// egui doesn't know the theme of the system on Linux, the desktop portal does.
#[cfg(target_os = "linux")]
mod portal {
    use eframe::egui;
    use std::sync::{Mutex, Once};
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedValue, Value},
    };

    const NAMESPACE: &str = "org.freedesktop.appearance";
    const KEY: &str = "color-scheme";

    struct Followed {
        window: Option<egui::Context>,
        theme: Option<egui::Theme>,
    }

    static FOLLOWED: Mutex<Followed> = Mutex::new(Followed {
        window: None,
        theme: None,
    });

    impl Followed {
        fn apply(&self) {
            if let (Some(ctx), Some(theme)) = (&self.window, self.theme) {
                ctx.options_mut(|options| options.fallback_theme = theme);
                ctx.request_repaint();
            }
        }
    }

    pub fn follow_system(ctx: &egui::Context) {
        let mut followed = FOLLOWED.lock().unwrap();
        followed.window = Some(ctx.clone());
        followed.apply();
        drop(followed);

        static WATCHER: Once = Once::new();
        WATCHER.call_once(|| {
            // The portal may have to start first, which the window doesn't wait for
            std::thread::spawn(|| {
                if let Err(e) = watch() {
                    log::info!("The theme of the system is unknown: {}", e);
                }
            });
        });
    }

    fn watch() -> zbus::Result<()> {
        let connection = Connection::session()?;
        let settings = Proxy::new(
            &connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        let changes = settings.receive_signal("SettingChanged")?;
        // Older portals only have "Read", which packs the value twice
        let current: OwnedValue = settings
            .call("ReadOne", &(NAMESPACE, KEY))
            .or_else(|_| settings.call("Read", &(NAMESPACE, KEY)))?;
        use_scheme(&current);
        for change in changes {
            let body = change.body();
            let (namespace, key, value): (&str, &str, Value) = body.deserialize()?;
            if (namespace, key) == (NAMESPACE, KEY) {
                use_scheme(&value);
            }
        }
        Ok(())
    }

    fn use_scheme(value: &Value) {
        if let Some(theme) = to_theme(value) {
            let mut followed = FOLLOWED.lock().unwrap();
            followed.theme = Some(theme);
            followed.apply();
        }
    }

    pub(super) fn to_theme(value: &Value) -> Option<egui::Theme> {
        match value {
            Value::Value(inner) => to_theme(inner),
            Value::U32(1) => Some(egui::Theme::Dark),
            // 2 is light, 0 no preference, which browsers show as light too
            Value::U32(_) => Some(egui::Theme::Light),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn the_scheme_of_the_portal_becomes_a_theme() {
        use super::portal::to_theme;
        use eframe::egui::Theme;
        use zbus::zvariant::Value;

        assert_eq!(to_theme(&Value::U32(1)), Some(Theme::Dark));
        assert_eq!(to_theme(&Value::U32(2)), Some(Theme::Light));
        assert_eq!(to_theme(&Value::U32(0)), Some(Theme::Light));
        let packed = Value::Value(Box::new(Value::U32(1)));
        assert_eq!(to_theme(&packed), Some(Theme::Dark));
        assert_eq!(to_theme(&Value::from("dark")), None);
    }
}
