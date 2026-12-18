//! System tray: icon with an amber dot while actions wait for approval, tooltip with the
//! count, and a small menu (open, pause / resume, quit; "update available" while a new
//! release waits for the user).

use std::sync::Mutex;

use flusso_core::models::Language;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

const MENU_OPEN: &str = "tray-open";
const MENU_PAUSE: &str = "tray-pause";
const MENU_QUIT: &str = "tray-quit";
const MENU_UPDATE: &str = "tray-update";

// Icons embedded per OS (copied from assets/tray). Windows: `light` glyphs are meant for a
// light taskbar, `dark` for a dark one. macOS: template images recoloured by the system.
#[cfg(windows)]
mod icons {
    pub const LIGHT_BAR: &[u8] = include_bytes!("../icons/tray/tray-light-32.png");
    pub const LIGHT_BAR_PENDING: &[u8] = include_bytes!("../icons/tray/tray-light-pending-32.png");
    pub const DARK_BAR: &[u8] = include_bytes!("../icons/tray/tray-dark-32.png");
    pub const DARK_BAR_PENDING: &[u8] = include_bytes!("../icons/tray/tray-dark-pending-32.png");
}
#[cfg(target_os = "macos")]
mod icons {
    pub const TEMPLATE: &[u8] = include_bytes!("../icons/tray/trayTemplate@2x.png");
    pub const TEMPLATE_PENDING: &[u8] = include_bytes!("../icons/tray/trayPendingTemplate@2x.png");
}
#[cfg(all(not(windows), not(target_os = "macos")))]
mod icons {
    pub const LIGHT_BAR: &[u8] = include_bytes!("../icons/tray/tray-light-48.png");
    pub const LIGHT_BAR_PENDING: &[u8] = include_bytes!("../icons/tray/tray-light-pending-48.png");
    pub const DARK_BAR: &[u8] = include_bytes!("../icons/tray/tray-dark-48.png");
    pub const DARK_BAR_PENDING: &[u8] = include_bytes!("../icons/tray/tray-dark-pending-48.png");
}

/// What the tray currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct View {
    pending: u64,
    paused: bool,
    language: Language,
}

pub struct Tray {
    icon: TrayIcon<Wry>,
    menu: Menu<Wry>,
    /// "Aggiornamento disponibile…", in the menu only while a release is announced.
    update: MenuItem<Wry>,
    /// Version announced by the update entry (`None` = entry not in the menu).
    update_version: Mutex<Option<String>>,
    open: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    view: Mutex<View>,
    /// Bar brightness the current glyph was picked for (re-checked on every update: Windows
    /// raises no window event when only the taskbar theme changes).
    bar_light: Mutex<bool>,
}

/// Whether the glyph for a light bar is needed (macOS uses template images: always `false`).
fn bar_light_now(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        bar_is_light(app)
    }
}

/// Whether the system bar (Windows taskbar) is light. Unknown -> dark (Windows 11 default).
#[cfg(windows)]
fn bar_is_light(_app: &AppHandle) -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
        .map(|v| v == 1)
        .unwrap_or(false)
}

/// Linux panels are dark in the common desktops (GNOME, most KDE themes) whatever the
/// application theme is, so the light glyph is the safe default.
#[cfg(all(not(windows), not(target_os = "macos")))]
fn bar_is_light(_app: &AppHandle) -> bool {
    false
}

fn icon_image(app: &AppHandle, pending: bool) -> Option<Image<'static>> {
    #[cfg(target_os = "macos")]
    let bytes = {
        let _ = app;
        if pending { icons::TEMPLATE_PENDING } else { icons::TEMPLATE }
    };
    #[cfg(not(target_os = "macos"))]
    let bytes = match (bar_is_light(app), pending) {
        (true, false) => icons::LIGHT_BAR,
        (true, true) => icons::LIGHT_BAR_PENDING,
        (false, false) => icons::DARK_BAR,
        (false, true) => icons::DARK_BAR_PENDING,
    };
    match Image::from_bytes(bytes) {
        Ok(img) => Some(img.to_owned()),
        Err(e) => {
            tracing::warn!(error = %e, "cannot decode the tray icon");
            None
        }
    }
}

struct Labels {
    open: &'static str,
    pause: &'static str,
    resume: &'static str,
    quit: &'static str,
    update: &'static str,
}

fn labels(lang: Language) -> Labels {
    match lang {
        Language::It => Labels {
            open: "Apri FlussoMCP",
            pause: "Pausa",
            resume: "Riprendi",
            quit: "Esci",
            update: "Aggiornamento disponibile…",
        },
        Language::En => Labels {
            open: "Open FlussoMCP",
            pause: "Pause",
            resume: "Resume",
            quit: "Quit",
            update: "Update available…",
        },
    }
}

fn tooltip(view: &View) -> String {
    let status = match (view.language, view.pending) {
        (Language::It, 0) => "nessuna azione in attesa".to_owned(),
        (Language::It, 1) => "1 azione in attesa".to_owned(),
        (Language::It, n) => format!("{n} azioni in attesa"),
        (Language::En, 0) => "no pending actions".to_owned(),
        (Language::En, 1) => "1 pending action".to_owned(),
        (Language::En, n) => format!("{n} pending actions"),
    };
    let paused = match (view.paused, view.language) {
        (true, Language::It) => " (in pausa)",
        (true, Language::En) => " (paused)",
        (false, _) => "",
    };
    format!("FlussoMCP: {status}{paused}")
}

/// Shows, un-minimizes and focuses the main window.
pub fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Brings the window forward and asks the UI to show the update dialog.
pub fn open_update_dialog(app: &AppHandle) {
    show_main_window(app);
    if let Err(e) = app.emit(crate::updater::UPDATE_OPEN_EVENT, ()) {
        tracing::debug!(error = %e, "cannot emit update-open");
    }
}

impl Tray {
    pub fn build(app: &AppHandle, pending: u64, paused: bool, language: Language) -> tauri::Result<Self> {
        let view = View { pending, paused, language };
        let l = labels(language);
        let open = MenuItem::with_id(app, MENU_OPEN, l.open, true, None::<&str>)?;
        let pause = MenuItem::with_id(app, MENU_PAUSE, if paused { l.resume } else { l.pause }, true, None::<&str>)?;
        let quit = MenuItem::with_id(app, MENU_QUIT, l.quit, true, None::<&str>)?;
        let update = MenuItem::with_id(app, MENU_UPDATE, l.update, true, None::<&str>)?;
        let sep = PredefinedMenuItem::separator(app)?;
        let menu = Menu::with_items(app, &[&open, &pause, &sep, &quit])?;

        let mut builder = TrayIconBuilder::with_id("flusso-tray")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .tooltip(tooltip(&view))
            .on_menu_event(|app, event| match event.id().as_ref() {
                MENU_OPEN => show_main_window(app),
                MENU_PAUSE => crate::toggle_pause(app),
                MENU_QUIT => crate::quit(app),
                MENU_UPDATE => open_update_dialog(app),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } =
                    event
                {
                    show_main_window(tray.app_handle());
                }
            });
        if let Some(img) = icon_image(app, pending > 0) {
            builder = if cfg!(target_os = "macos") { builder.icon_templated(img) } else { builder.icon(img) };
        }
        let icon = builder.build(app)?;
        Ok(Self {
            icon,
            menu,
            update,
            update_version: Mutex::new(None),
            open,
            pause,
            quit,
            view: Mutex::new(view),
            bar_light: Mutex::new(bar_light_now(app)),
        })
    }

    fn update(&self, f: impl FnOnce(&mut View)) {
        let (before, after) = {
            let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
            let before = *v;
            f(&mut v);
            (before, *v)
        };
        if before == after {
            self.refresh_theme_if_changed();
            return;
        }
        self.apply(&before, &after, false);
    }

    fn apply(&self, before: &View, after: &View, force_icon: bool) {
        let app = self.icon.app_handle();
        let light = bar_light_now(app);
        let theme_changed = {
            let mut last = self.bar_light.lock().unwrap_or_else(|p| p.into_inner());
            std::mem::replace(&mut *last, light) != light
        };
        if (force_icon || theme_changed || (before.pending > 0) != (after.pending > 0))
            && let Some(img) = icon_image(app, after.pending > 0)
        {
            let r = if cfg!(target_os = "macos") {
                self.icon.set_icon_templated(Some(img))
            } else {
                self.icon.set_icon(Some(img))
            };
            if let Err(e) = r {
                tracing::debug!(error = %e, "cannot update the tray icon");
            }
        }
        if let Err(e) = self.icon.set_tooltip(Some(tooltip(after))) {
            tracing::debug!(error = %e, "cannot update the tray tooltip");
        }
        if before.language != after.language || before.paused != after.paused {
            let l = labels(after.language);
            let _ = self.open.set_text(l.open);
            let _ = self.quit.set_text(l.quit);
            let _ = self.pause.set_text(if after.paused { l.resume } else { l.pause });
            let _ = self.update.set_text(l.update);
        }
    }

    pub fn set_pending(&self, pending: u64) {
        self.update(|v| v.pending = pending);
    }

    pub fn set_paused(&self, paused: bool) {
        self.update(|v| v.paused = paused);
    }

    pub fn set_language(&self, language: Language) {
        self.update(|v| v.language = language);
    }

    /// Shows the "update available" entry at the top of the menu (`None` removes it).
    pub fn set_update(&self, version: Option<String>) {
        let mut current = self.update_version.lock().unwrap_or_else(|p| p.into_inner());
        if *current == version {
            return;
        }
        let r = match (current.is_some(), version.is_some()) {
            (false, true) => self.menu.insert(&self.update, 0),
            (true, false) => self.menu.remove(&self.update),
            _ => Ok(()),
        };
        if let Err(e) = r {
            tracing::debug!(error = %e, "cannot update the tray menu");
        }
        *current = version;
    }

    /// Re-picks the icon variant (the system theme may have changed).
    pub fn refresh_theme(&self) {
        let v = *self.view.lock().unwrap_or_else(|p| p.into_inner());
        self.apply(&v, &v, true);
    }

    /// Re-picks the icon only if the bar brightness differs from the one of the current glyph.
    pub fn refresh_theme_if_changed(&self) {
        let light = bar_light_now(self.icon.app_handle());
        if *self.bar_light.lock().unwrap_or_else(|p| p.into_inner()) != light {
            self.refresh_theme();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_texts() {
        let v = View { pending: 0, paused: false, language: Language::It };
        assert_eq!(tooltip(&v), "FlussoMCP: nessuna azione in attesa");
        let v = View { pending: 3, paused: true, language: Language::It };
        assert_eq!(tooltip(&v), "FlussoMCP: 3 azioni in attesa (in pausa)");
        let v = View { pending: 1, paused: false, language: Language::En };
        assert_eq!(tooltip(&v), "FlussoMCP: 1 pending action");
    }

    #[test]
    fn embedded_icons_decode() {
        #[cfg(target_os = "macos")]
        let all = [icons::TEMPLATE, icons::TEMPLATE_PENDING];
        #[cfg(not(target_os = "macos"))]
        let all = [icons::LIGHT_BAR, icons::LIGHT_BAR_PENDING, icons::DARK_BAR, icons::DARK_BAR_PENDING];
        for bytes in all {
            let img = Image::from_bytes(bytes).expect("valid png");
            assert!(img.width() >= 16 && img.height() >= 16);
        }
    }
}
