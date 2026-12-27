//! System tray icon, context menu, and close-to-tray lifecycle.
//!
//! Closing the main window always hides it to the system tray so real-time
//! file watching and background indexing keep running. Left-clicking the tray
//! icon restores the window; right-clicking opens the context menu (Open,
//! Add folder, Settings, Pause/Resume indexing, Exit).

use crate::main_window::{self, Change, MainWindow, PlacedWindow};
use crate::window_geometry::{self, FirstShow, Geometry, Point};
use anyhow::Context;
use seeky_engine::{Engine, GovernorMode, IndexerEvent};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

/// Tauri event emitted when the user picks "Settings" from the tray menu.
pub(crate) const TRAY_OPEN_SETTINGS_EVENT: &str = "tray-open-settings";

/// Tauri event emitted when the user picks "Add folder…" from the tray menu
/// (SPEC-0014-R155). The window owns the folder dialog.
pub(crate) const TRAY_ADD_FOLDER_EVENT: &str = "tray-add-folder";

/// The tray icon id the shell registers.
pub(crate) const TRAY_ID: &str = "seeky-tray";

pub(crate) const MENU_OPEN_ID: &str = "tray_open";
pub(crate) const MENU_ADD_FOLDER_ID: &str = "tray_add_folder";
pub(crate) const MENU_SETTINGS_ID: &str = "tray_settings";
pub(crate) const MENU_TOGGLE_PAUSE_ID: &str = "tray_toggle_pause";
pub(crate) const MENU_EXIT_ID: &str = "tray_exit";

/// Parsed tray menu action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrayAction {
    Open,
    AddFolder,
    Settings,
    TogglePause,
    Exit,
}

impl TrayAction {
    #[must_use]
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            MENU_OPEN_ID => Some(Self::Open),
            MENU_ADD_FOLDER_ID => Some(Self::AddFolder),
            MENU_SETTINGS_ID => Some(Self::Settings),
            MENU_TOGGLE_PAUSE_ID => Some(Self::TogglePause),
            MENU_EXIT_ID => Some(Self::Exit),
            _ => None,
        }
    }
}

/// Localized labels for the native tray menu (en / pt).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TrayLabels {
    pub open: &'static str,
    pub add_folder: &'static str,
    pub settings: &'static str,
    pub pause: &'static str,
    pub resume: &'static str,
    pub exit: &'static str,
}

#[must_use]
pub(crate) fn tray_labels(portuguese: bool) -> TrayLabels {
    if portuguese {
        TrayLabels {
            open: "Abrir Seeky",
            add_folder: "Adicionar pasta…",
            settings: "Configurações",
            pause: "Pausar indexação",
            resume: "Retomar indexação",
            exit: "Sair",
        }
    } else {
        TrayLabels {
            open: "Open Seeky",
            add_folder: "Add folder…",
            settings: "Settings",
            pause: "Pause indexing",
            resume: "Resume indexing",
            exit: "Exit",
        }
    }
}

/// Only until the window says its language (R156).
fn is_portuguese_env() -> bool {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim().to_ascii_lowercase();
            if !trimmed.is_empty() {
                return trimmed.starts_with("pt");
            }
        }
    }
    false
}

/// The three window operations required to bring a hidden or minimized main
/// window back to the foreground (faked in tests).
pub(crate) trait RestoreWindow {
    fn unminimize(&self);
    fn show(&self);
    fn set_focus(&self);
}

impl RestoreWindow for tauri::WebviewWindow {
    fn unminimize(&self) {
        let _ = tauri::WebviewWindow::unminimize(self);
    }

    fn show(&self) {
        let _ = tauri::WebviewWindow::show(self);
    }

    fn set_focus(&self) {
        let _ = tauri::WebviewWindow::set_focus(self);
    }
}

fn restore_and_focus(window: &impl RestoreWindow) {
    window.unminimize();
    window.show();
    window.set_focus();
}

/// SPEC-0014-R151: the window gets its place first, then it is shown.
pub(crate) fn place_and_restore(main: &MainWindow, window: &(impl PlacedWindow + RestoreWindow)) {
    // Closed while minimized: restoring it while hidden would show it and hide
    // it again. It is shown minimized, and the system restores it to its place.
    if !PlacedWindow::is_visible(window) && window.is_minimized() {
        window.show();
        window.unminimize();
        window.set_focus();
        return;
    }
    main.place(window);
    restore_and_focus(window);
}

/// The app's one way out, shared by the tray's Exit and the event loop's exit.
#[derive(Clone, Default)]
pub(crate) struct AppExit {
    leaving: Arc<AtomicBool>,
    closed: Arc<Mutex<bool>>,
}

impl AppExit {
    /// Whether the user already chose Exit.
    pub(crate) fn is_leaving(&self) -> bool {
        self.leaving.load(Ordering::SeqCst)
    }

    /// Run `close` unless it ran before. A second caller waits for the first,
    /// so the process never ends in the middle of a shutdown.
    pub(crate) fn close_once(&self, close: impl FnOnce()) {
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if !*closed {
            close();
            *closed = true;
        }
    }

    /// Take the app off the screen now, then `close` it and `leave` on another
    /// thread. The caller is the thread that serves the window and the tray, and
    /// closing waits for the write in progress, which can take seconds.
    fn start(
        &self,
        hide: impl FnOnce(),
        close: impl FnOnce() + Send + 'static,
        leave: impl FnOnce() + Send + 'static,
    ) {
        if self.leaving.swap(true, Ordering::SeqCst) {
            return;
        }
        hide();
        let exit = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            exit.close_once(close);
            leave();
        });
    }
}

/// What both ways out run, once.
pub(crate) fn close_app(app: &AppHandle) {
    close_in_order(|| main_window::save_main(app), || close_engine(app));
}

/// SPEC-0014-R154: the window's place is written first, because the engine's
/// shutdown can take seconds.
fn close_in_order(save_window: impl FnOnce(), shut_down: impl FnOnce()) {
    save_window();
    shut_down();
}

/// Close the engine, then let the queued log lines reach the file
/// (SPEC-0017 §5).
fn close_engine(app: &AppHandle) {
    if let Some(engine) = app.try_state::<Engine>() {
        let _ = engine.inner().clone().shutdown();
    }
    crate::logging::flush(std::time::Duration::from_secs(2));
}

fn exit_from_tray(app: &AppHandle) {
    let (closing, leaving) = (app.clone(), app.clone());
    app.state::<AppExit>().start(
        || {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.hide();
            }
            if let Some(tray) = app.tray_by_id(TRAY_ID) {
                let _ = tray.set_visible(false);
            }
        },
        move || close_app(&closing),
        move || leaving.exit(0),
    );
}

/// Place, show, unminimize, and focus the main window, unless the app is on its
/// way out: the shortcut and a second launch still reach a closing app.
///
/// All of it runs on the main thread (at once when already there): from another
/// thread the system queues changes of size, and the show could overtake them.
pub(crate) fn show_and_focus_main(app: &AppHandle) {
    let shell = app.clone();
    let _ = app.run_on_main_thread(move || show_main_here(&shell));
}

fn show_main_here(app: &AppHandle) {
    if app.state::<AppExit>().is_leaving() {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        // Only a hidden window has its first show still to come.
        let first_show = !window.is_visible().unwrap_or(true) && claim_first_show(app);
        if first_show {
            window_geometry::record_webview_window(Point::BeforeFirstShow, &window);
        }
        match app.try_state::<MainWindow>() {
            Some(main) => place_and_restore(&main, &window),
            None => restore_and_focus(&window),
        }
        if first_show {
            window_geometry::record_webview_window(Point::AfterFirstShow, &window);
        }
    }
}

/// Whether the caller is the one that records the first show of this run.
pub(crate) fn claim_first_show(app: &AppHandle) -> bool {
    app.try_state::<FirstShow>()
        .is_some_and(|first_show| first_show.claim())
}

/// A language of the UI catalogs, as the window sends it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TrayLocale {
    En,
    Pt,
}

/// What the text of the menu depends on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TrayText {
    pub locale: TrayLocale,
    pub mode: GovernorMode,
}

impl TrayText {
    /// Take the mode from `event`. The window, the tray, and the engine itself
    /// can all change it, so the text follows the engine and not the click.
    pub(crate) fn follow(&mut self, event: &IndexerEvent) -> bool {
        let IndexerEvent::ModeChanged { status, .. } = event else {
            return false;
        };
        self.mode = status.mode;
        true
    }

    fn labels(self) -> TrayLabels {
        tray_labels(self.locale == TrayLocale::Pt)
    }

    /// The Pause/Resume item names what a click does now.
    pub(crate) fn toggle_pause(self) -> &'static str {
        let labels = self.labels();
        if self.mode == GovernorMode::Paused {
            labels.resume
        } else {
            labels.pause
        }
    }
}

/// The menu items, kept so their text can follow the language and the mode.
struct TrayMenu {
    text: Mutex<TrayText>,
    open: MenuItem<tauri::Wry>,
    add_folder: MenuItem<tauri::Wry>,
    settings: MenuItem<tauri::Wry>,
    toggle_pause: MenuItem<tauri::Wry>,
    exit: MenuItem<tauri::Wry>,
}

impl TrayMenu {
    fn text(&self) -> MutexGuard<'_, TrayText> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn relabel(&self) {
        let text = *self.text();
        let labels = text.labels();
        for (item, label) in [
            (&self.open, labels.open),
            (&self.add_folder, labels.add_folder),
            (&self.settings, labels.settings),
            (&self.toggle_pause, text.toggle_pause()),
            (&self.exit, labels.exit),
        ] {
            let _ = item.set_text(label);
        }
    }
}

/// Change what the menu text depends on, then write the menu if `change` says
/// so. The writing is queued on the main thread and reads the newest text
/// there, so two changes at once cannot leave an older one on the screen.
fn update_text(app: &AppHandle, change: impl FnOnce(&mut TrayText) -> bool) {
    let Some(menu) = app.try_state::<TrayMenu>() else {
        return;
    };
    let changed = change(&mut menu.text());
    if changed {
        let shell = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(menu) = shell.try_state::<TrayMenu>() {
                menu.relabel();
            }
        });
    }
}

/// ADR-0095: the tray is created before the engine opens, so its Pause/Resume
/// label starts from the default. Re-read the persisted governor once the
/// engine is managed instead of leaving a paused app labelled "Pause".
pub(crate) fn refresh_pause_label(app: &AppHandle) {
    if let Some(engine) = app.try_state::<Engine>() {
        let mode = engine.index_control().mode().mode;
        update_text(app, |text| {
            text.mode = mode;
            true
        });
    }
}

/// Keep the tray's Pause/Resume label in step with the engine.
pub(crate) fn follow_index_event(app: &AppHandle, event: &IndexerEvent) {
    update_text(app, |text| text.follow(event));
}

/// SPEC-0014-R156: the window owns the language, so it tells the tray.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri command extractor
pub(crate) fn set_tray_locale(app: AppHandle, locale: TrayLocale) {
    update_text(&app, |text| {
        let changed = text.locale != locale;
        text.locale = locale;
        changed
    });
}

/// SPEC-0014-R154: writes the window's place, off the main thread.
fn save_window_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || main_window::save_main(&app));
}

/// Mandatory close-to-tray handler: closing the main window hides it instead of
/// exiting so real-time file monitoring continues uninterrupted.
pub(crate) fn handle_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    // SPEC-0014-R153: what a person does with the window is remembered.
    match event {
        WindowEvent::Moved(_) => main_window::follow_main(window.app_handle(), Change::Moved),
        WindowEvent::Resized(_) | WindowEvent::CloseRequested { .. } => {
            main_window::follow_main(window.app_handle(), Change::Settled);
        }
        _ => {}
    }
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = window.hide();
            save_window_in_background(window.app_handle());
        }
        WindowEvent::Focused(false) => save_window_in_background(window.app_handle()),
        // Something sizes a window that nobody sees: worth a record.
        WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Resized(_)
            if !window.is_visible().unwrap_or(true) =>
        {
            window_geometry::record(Point::ChangedWhileHidden, &Geometry::read(window));
        }
        _ => {}
    }
}

/// Build and attach the system tray icon and context menu.
pub(crate) fn setup_tray(app: &AppHandle) -> anyhow::Result<()> {
    let text = TrayText {
        locale: if is_portuguese_env() {
            TrayLocale::Pt
        } else {
            TrayLocale::En
        },
        // ADR-0095: there is no engine yet; `refresh_pause_label` corrects the
        // label of a paused app when it is ready.
        mode: GovernorMode::Default,
    };
    let labels = text.labels();

    let open_item = MenuItem::with_id(app, MENU_OPEN_ID, labels.open, true, None::<&str>)
        .context("build tray Open menu item")?;
    let add_folder_item = MenuItem::with_id(
        app,
        MENU_ADD_FOLDER_ID,
        labels.add_folder,
        true,
        None::<&str>,
    )
    .context("build tray Add folder menu item")?;
    let settings_item =
        MenuItem::with_id(app, MENU_SETTINGS_ID, labels.settings, true, None::<&str>)
            .context("build tray Settings menu item")?;
    let toggle_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_PAUSE_ID,
        text.toggle_pause(),
        true,
        None::<&str>,
    )
    .context("build tray Pause/Resume menu item")?;
    let separator = PredefinedMenuItem::separator(app).context("build tray separator")?;
    let exit_item = MenuItem::with_id(app, MENU_EXIT_ID, labels.exit, true, None::<&str>)
        .context("build tray Exit menu item")?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &add_folder_item,
            &settings_item,
            &toggle_item,
            &separator,
            &exit_item,
        ],
    )
    .context("build tray context menu")?;
    app.manage(TrayMenu {
        text: Mutex::new(text),
        open: open_item,
        add_folder: add_folder_item,
        settings: settings_item,
        toggle_pause: toggle_item,
        exit: exit_item,
    });

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Seeky")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(
            move |app, event| match TrayAction::from_id(event.id.as_ref()) {
                Some(TrayAction::Open) => show_and_focus_main(app),
                Some(TrayAction::AddFolder) => {
                    show_and_focus_main(app);
                    let _ = app.emit(TRAY_ADD_FOLDER_EVENT, ());
                }
                Some(TrayAction::Settings) => {
                    show_and_focus_main(app);
                    let _ = app.emit(TRAY_OPEN_SETTINGS_EVENT, ());
                }
                Some(TrayAction::TogglePause) => {
                    if let Some(engine) = app.try_state::<Engine>() {
                        let engine = engine.inner().clone();
                        tauri::async_runtime::spawn(async move {
                            // The label follows the engine's event.
                            let _ = crate::run_settings_change(
                                crate::SettingsLane::Mode,
                                "tray_toggle_pause",
                                move || {
                                    let currently_paused =
                                        engine.index_control().mode().mode == GovernorMode::Paused;
                                    let next = if currently_paused {
                                        GovernorMode::Default
                                    } else {
                                        GovernorMode::Paused
                                    };
                                    engine
                                        .index_control()
                                        .set_mode(next)
                                        .map_err(|error| error.to_string())
                                },
                            )
                            .await;
                        });
                    }
                }
                Some(TrayAction::Exit) => exit_from_tray(app),
                None => {}
            },
        )
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_and_focus_main(tray.app_handle());
            }
        });

    builder = builder.icon(tauri::include_image!("icons/32x32.png"));

    builder.build(app).context("create system tray icon")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_actions_parse_all_declared_menu_ids() {
        assert_eq!(TrayAction::from_id(MENU_OPEN_ID), Some(TrayAction::Open));
        assert_eq!(
            TrayAction::from_id(MENU_ADD_FOLDER_ID),
            Some(TrayAction::AddFolder)
        );
        assert_eq!(
            TrayAction::from_id(MENU_SETTINGS_ID),
            Some(TrayAction::Settings)
        );
        assert_eq!(
            TrayAction::from_id(MENU_TOGGLE_PAUSE_ID),
            Some(TrayAction::TogglePause)
        );
        assert_eq!(TrayAction::from_id(MENU_EXIT_ID), Some(TrayAction::Exit));
        assert_eq!(TrayAction::from_id("unknown"), None);
    }

    #[test]
    fn tray_labels_differ_between_english_and_portuguese() {
        let en = tray_labels(false);
        let pt = tray_labels(true);
        assert_ne!(en.open, pt.open);
        assert_ne!(en.add_folder, pt.add_folder);
        assert_ne!(en.settings, pt.settings);
        assert_ne!(en.pause, pt.pause);
        assert_ne!(en.resume, pt.resume);
        assert_ne!(en.exit, pt.exit);
    }

    /// SPEC-0014-R156: the names the window sends are those of its catalogs.
    #[test]
    fn tray_locale_takes_the_names_of_the_catalogs() {
        let parse = serde_json::from_str::<TrayLocale>;
        assert_eq!(parse("\"en\"").ok(), Some(TrayLocale::En));
        assert_eq!(parse("\"pt\"").ok(), Some(TrayLocale::Pt));
        assert!(parse("\"system\"").is_err());
    }

    /// SPEC-0014-R156: a new language keeps the mode, and the other way round.
    #[test]
    fn pause_label_follows_the_language_and_the_mode() {
        let mut text = TrayText {
            locale: TrayLocale::En,
            mode: GovernorMode::Paused,
        };
        assert_eq!(text.toggle_pause(), "Resume indexing");
        text.locale = TrayLocale::Pt;
        assert_eq!(text.toggle_pause(), "Retomar indexação");
        text.mode = GovernorMode::Default;
        assert_eq!(text.toggle_pause(), "Pausar indexação");
    }

    #[test]
    fn exit_leaves_the_screen_at_once_and_closes_on_another_thread() {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        use std::time::Duration;

        let exit = AppExit::default();
        let (events, seen) = channel();
        let (finish_closing, closing) = channel::<()>();
        let (hidden, closed, left) = (events.clone(), events.clone(), events.clone());

        // `close` cannot end before this thread says so: if `start` ran it here,
        // the test would never get past this call.
        exit.start(
            move || hidden.send("hidden").unwrap(),
            move || {
                closing.recv().unwrap();
                closed.send("closed").unwrap();
            },
            move || left.send("left").unwrap(),
        );
        assert!(exit.is_leaving());
        assert_eq!(seen.recv().unwrap(), "hidden");
        assert_eq!(seen.try_recv().ok(), None, "it is still closing");

        // A second Exit does nothing.
        let again = events.clone();
        exit.start(
            move || again.send("hidden again").unwrap(),
            || panic!("closed twice"),
            || panic!("left twice"),
        );

        finish_closing.send(()).unwrap();
        assert_eq!(seen.recv().unwrap(), "closed");
        assert_eq!(seen.recv().unwrap(), "left");

        // The event loop's own exit finds the engine closed.
        exit.close_once(|| panic!("closed twice"));
        drop(events);
        assert_eq!(
            seen.recv_timeout(Duration::from_secs(5)),
            Err(RecvTimeoutError::Disconnected),
            "nothing else happened"
        );
    }

    // SPEC-0014-R154
    #[test]
    fn the_last_place_is_written_before_the_app_ends() {
        use crate::window_placement::Remembered;
        use crate::window_state::{WindowStateFile, tests::TempDir};
        use std::sync::mpsc::channel;

        const LAST: Remembered = Remembered {
            width: 1200.0,
            height: 800.0,
            x: 100,
            y: 90,
            maximized: false,
        };
        let dir = TempDir::new("exit");
        let data_dir = dir.0.clone();
        let on_disk = move || WindowStateFile::new(data_dir.clone()).load();
        let at_shutdown = on_disk.clone();
        let main = MainWindow::new(Some(LAST));
        let file = WindowStateFile::new(dir.0.clone());
        let exit = AppExit::default();
        let (events, seen) = channel();
        let shut = events.clone();

        exit.start(
            || {},
            move || {
                close_in_order(
                    || main.save(&file),
                    || shut.send(("shut down", at_shutdown())).unwrap(),
                );
            },
            move || events.send(("left", on_disk())).unwrap(),
        );
        assert_eq!(seen.recv().unwrap(), ("shut down", Some(LAST)));
        assert_eq!(seen.recv().unwrap(), ("left", Some(LAST)));

        // The event loop's own exit writes nothing more.
        exit.close_once(|| {
            close_in_order(|| panic!("written twice"), || panic!("shut down twice"));
        });
    }

    #[test]
    fn restore_and_focus_unminimizes_shows_then_focuses() {
        use std::cell::RefCell;

        struct RecordingWindow {
            calls: RefCell<Vec<&'static str>>,
        }

        impl RestoreWindow for RecordingWindow {
            fn unminimize(&self) {
                self.calls.borrow_mut().push("unminimize");
            }

            fn show(&self) {
                self.calls.borrow_mut().push("show");
            }

            fn set_focus(&self) {
                self.calls.borrow_mut().push("set_focus");
            }
        }

        let window = RecordingWindow {
            calls: RefCell::new(Vec::new()),
        };
        restore_and_focus(&window);
        assert_eq!(*window.calls.borrow(), ["unminimize", "show", "set_focus"]);
    }
}
