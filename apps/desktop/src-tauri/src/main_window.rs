//! The main window gets its place while it is hidden, before each show, and the
//! shell follows in memory what a person then does with it (ADR-0124,
//! SPEC-0014-R151 and R153). The geometry itself is in `window_placement`.

use crate::window_placement::{self, Area, Frame, Place, Remembered, Screen};
use crate::window_state::WindowStateFile;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

/// The window calls that placing and following need (faked in tests). Lengths
/// and positions are physical pixels.
pub(crate) trait PlacedWindow {
    /// An unknown visibility counts as visible, so that nothing is touched.
    fn is_visible(&self) -> bool;
    fn is_minimized(&self) -> bool;
    /// Outer position, inner size, and whether it is maximized.
    fn current(&self) -> Option<Place>;
    /// Physical pixels for one logical unit.
    fn scale(&self) -> f64;
    fn screens(&self) -> Vec<Screen>;
    /// Outer size minus inner size, logical.
    fn frame(&self) -> Frame;
    fn set_position(&self, x: i32, y: i32);
    /// Sets the inner size.
    fn set_size(&self, width: u32, height: u32);
    fn maximize(&self);
}

impl PlacedWindow for WebviewWindow {
    fn is_visible(&self) -> bool {
        WebviewWindow::is_visible(self).unwrap_or(true)
    }

    fn is_minimized(&self) -> bool {
        WebviewWindow::is_minimized(self).unwrap_or(false)
    }

    fn current(&self) -> Option<Place> {
        let position = self.outer_position().ok()?;
        let size = self.inner_size().ok()?;
        Some(Place {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
            maximized: self.is_maximized().ok()?,
        })
    }

    fn scale(&self) -> f64 {
        self.scale_factor().unwrap_or(1.0)
    }

    fn screens(&self) -> Vec<Screen> {
        let primary = self.primary_monitor().ok().flatten();
        self.available_monitors()
            .unwrap_or_default()
            .iter()
            .map(|monitor| {
                let work = monitor.work_area();
                Screen {
                    work_area: Area {
                        x: work.position.x,
                        y: work.position.y,
                        width: work.size.width,
                        height: work.size.height,
                    },
                    scale: monitor.scale_factor(),
                    main: primary.as_ref().is_some_and(|primary| {
                        primary.position() == monitor.position() && primary.size() == monitor.size()
                    }),
                }
            })
            .collect()
    }

    fn frame(&self) -> Frame {
        let (Ok(outer), Ok(inner)) = (self.outer_size(), self.inner_size()) else {
            return Frame {
                width: 0.0,
                height: 0.0,
            };
        };
        let scale = PlacedWindow::scale(self);
        Frame {
            width: f64::from(outer.width.saturating_sub(inner.width)) / scale,
            height: f64::from(outer.height.saturating_sub(inner.height)) / scale,
        }
    }

    fn set_position(&self, x: i32, y: i32) {
        let _ = WebviewWindow::set_position(self, PhysicalPosition::new(x, y));
    }

    fn set_size(&self, width: u32, height: u32) {
        let _ = WebviewWindow::set_size(self, PhysicalSize::new(width, height));
    }

    fn maximize(&self) {
        let _ = WebviewWindow::maximize(self);
    }
}

#[derive(Default)]
struct Inner {
    /// Where a person left the window.
    remembered: Option<Remembered>,
    /// What the window really had right after the shell placed it, as long as
    /// the person has not changed it.
    placed: Option<Place>,
    /// What the shell asked for then. On Linux the window takes it later, and
    /// `placed` still has the old rectangle.
    asked: Option<Place>,
    /// The shell asked to maximize the hidden window, and nobody has seen it
    /// yet: the system does it at the show, and until then nothing keeps the
    /// window fitted to the screens.
    maximize_waits: bool,
}

/// What [`MainWindow::follow`] is told about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// The position changed, and maybe more: Windows tells the new rectangle
    /// before `tao` knows that the window is now maximized. When the size
    /// changes too, a `Settled` follows.
    Moved,
    /// The size and the state are final.
    Settled,
}

impl Inner {
    /// The inner size that the window had until now, not maximized.
    fn size(&self, scale: f64) -> Option<(u32, u32)> {
        let pixels = |length: f64| (length * scale).round() as u32;
        self.placed
            .map(|placed| (placed.width, placed.height))
            .or_else(|| {
                self.remembered
                    .map(|kept| (pixels(kept.width), pixels(kept.height)))
            })
    }
}

/// The shell's memory of the main window.
///
/// The lock is never held across a window call: the system can deliver a move
/// or size event from inside one, and its handler takes the same lock.
#[derive(Default)]
pub(crate) struct MainWindow(Mutex<Inner>);

impl MainWindow {
    /// Starts with what the last run wrote down.
    pub(crate) fn new(remembered: Option<Remembered>) -> Self {
        Self(Mutex::new(Inner {
            remembered,
            ..Inner::default()
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives a hidden window its place for the screens of this moment. A
    /// visible or minimized window, and one already in its place, is not
    /// touched. Call on the main thread: from another one the system queues the
    /// changes.
    pub(crate) fn place(&self, window: &impl PlacedWindow) {
        // A minimized window has no size or position of its own to compare.
        if window.is_visible() || window.is_minimized() {
            return;
        }
        let (remembered, maximize_waits) = {
            let inner = self.lock();
            (inner.remembered, inner.maximize_waits)
        };
        let Some(mut reached) = window.current() else {
            return;
        };
        // Closed to the tray maximized: the system keeps it fitted.
        if reached.maximized && !maximize_waits && remembered.is_some_and(|kept| kept.maximized) {
            return;
        }
        let screens = window.screens();
        let Some(wanted) = window_placement::place(remembered.as_ref(), &screens, window.frame())
        else {
            return;
        };
        // Position first: a move to a screen with another scale changes the
        // size, and that change can move the window, hence the second pass.
        for _ in 0..2 {
            if (reached.x, reached.y) != (wanted.x, wanted.y) {
                window.set_position(wanted.x, wanted.y);
                let Some(now) = window.current() else {
                    return;
                };
                reached = now;
            }
            if (reached.width, reached.height) != (wanted.width, wanted.height) {
                window.set_size(wanted.width, wanted.height);
                let Some(now) = window.current() else {
                    return;
                };
                reached = now;
            }
            if (reached.x, reached.y, reached.width, reached.height)
                == (wanted.x, wanted.y, wanted.width, wanted.height)
            {
                break;
            }
        }
        if wanted.maximized && !reached.maximized {
            window.maximize();
        }
        let mut inner = self.lock();
        inner.maximize_waits = wanted.maximized;
        inner.placed = Some(Place {
            maximized: false,
            ..reached
        });
        inner.asked = Some(Place {
            maximized: false,
            ..wanted
        });
    }

    /// Takes note of a move or a change of size. Only what a person can see is
    /// remembered, and not the place that the shell itself set.
    pub(crate) fn follow(&self, window: &impl PlacedWindow, change: Change) {
        if !window.is_visible() {
            return;
        }
        self.lock().maximize_waits = false;
        if window.is_minimized() {
            return;
        }
        let Some(now) = window.current() else {
            return;
        };
        let scale = window.scale();
        // A maximized window can be sent to another screen: its outer
        // rectangle there names that screen.
        let shown = now.maximized.then(|| {
            let frame = window.frame();
            // `as` saturates, which is the wanted end of an absurd frame.
            let outer =
                |inner: u32, border: f64| inner.saturating_add((border * scale).round() as u32);
            let area = Area {
                x: now.x,
                y: now.y,
                width: outer(now.width, frame.width),
                height: outer(now.height, frame.height),
            };
            (area, window.screens(), frame)
        });
        let of = |place: Place, maximized: bool| Remembered {
            width: f64::from(place.width) / scale,
            height: f64::from(place.height) / scale,
            x: place.x,
            y: place.y,
            maximized,
        };
        let mut inner = self.lock();
        if let Some((area, screens, frame)) = shown {
            // It keeps the size it restores to.
            let restored = inner
                .remembered
                .or_else(|| inner.placed.map(|placed| of(placed, true)));
            inner.remembered = restored.map(|kept| Remembered {
                maximized: true,
                ..window_placement::moved_to(&kept, area, &screens, frame)
            });
        } else if inner.placed == Some(now) || inner.asked == Some(now) {
            // Events of a hidden window can arrive after its show.
            inner.placed = Some(now);
            if let Some(kept) = &mut inner.remembered {
                kept.maximized = false;
            }
        } else if change == Change::Settled || inner.size(scale) == Some((now.width, now.height)) {
            inner.remembered = Some(of(now, false));
            // Moved back there by a person, it is followed too.
            inner.placed = None;
            inner.asked = None;
        }
    }

    /// What to write down.
    pub(crate) fn remembered(&self) -> Option<Remembered> {
        self.lock().remembered
    }

    /// SPEC-0014-R154: writes where a person left the window, if that changed.
    /// The file asks under its own lock, so the newest state wins.
    pub(crate) fn save(&self, file: &WindowStateFile) {
        file.store(|| self.remembered());
    }
}

/// [`MainWindow::save`] with what the app manages. It reads and writes a file:
/// keep it off the main thread, except on the way out.
pub(crate) fn save_main(app: &AppHandle) {
    if let (Some(main), Some(file)) = (
        app.try_state::<MainWindow>(),
        app.try_state::<WindowStateFile>(),
    ) {
        main.save(&file);
    }
}

/// [`MainWindow::follow`] from the event loop, which hands out a plain window.
pub(crate) fn follow_main(app: &AppHandle, change: Change) {
    if let (Some(main), Some(window)) = (
        app.try_state::<MainWindow>(),
        app.get_webview_window("main"),
    ) {
        main.follow(&window, change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::{RestoreWindow, place_and_restore};
    use crate::window_state::tests::TempDir;
    use std::cell::{Cell, RefCell};

    const LARGE: Area = Area {
        x: 0,
        y: 0,
        width: 3840,
        height: 2100,
    };
    const SMALL: Area = Area {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    /// Where the window is created: not where the shell wants it.
    const CREATED: Place = Place {
        x: 10,
        y: 10,
        width: 3000,
        height: 2000,
        maximized: false,
    };

    /// The first opening on [`LARGE`] at 150%.
    const FIRST: Place = Place {
        x: 948,
        y: 375,
        width: 1920,
        height: 1290,
        maximized: false,
    };

    /// A window that behaves as the Windows one of `tao`: a maximize wish of a
    /// hidden window is reported at once, and takes its rectangle at the show.
    struct Fake {
        visible: Cell<bool>,
        minimized: Cell<bool>,
        maximized: Cell<bool>,
        /// The restored place.
        normal: Cell<Place>,
        screens: RefCell<Vec<Screen>>,
        /// The screen the window is on.
        on: Cell<usize>,
        /// The next move changes the size, and the next change of size moves.
        rescales: Cell<bool>,
        renudges: Cell<bool>,
        /// As on Linux: the window takes what it is asked for later.
        answers_later: Cell<bool>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Fake {
        fn hidden(normal: Place) -> Self {
            Self {
                visible: Cell::new(false),
                minimized: Cell::new(false),
                maximized: Cell::new(false),
                normal: Cell::new(normal),
                screens: RefCell::new(vec![Screen {
                    work_area: LARGE,
                    scale: 1.5,
                    main: true,
                }]),
                on: Cell::new(0),
                rescales: Cell::new(false),
                renudges: Cell::new(false),
                answers_later: Cell::new(false),
                calls: RefCell::new(Vec::new()),
            }
        }

        fn screen(&self) -> Screen {
            self.screens.borrow()[self.on.get()]
        }

        fn set_work_area(&self, area: Area) {
            self.screens.borrow_mut()[0].work_area = area;
        }

        fn call(&self, name: &'static str) {
            self.calls.borrow_mut().push(name);
        }

        fn taken_calls(&self) -> Vec<&'static str> {
            self.calls.take()
        }

        /// A person moves or sizes the window.
        fn person_puts(&self, x: i32, y: i32, width: u32, height: u32) {
            self.maximized.set(false);
            self.normal.set(Place {
                x,
                y,
                width,
                height,
                maximized: false,
            });
        }

        fn close_to_tray(&self) {
            self.visible.set(false);
        }
    }

    impl PlacedWindow for Fake {
        fn is_visible(&self) -> bool {
            self.visible.get()
        }

        fn is_minimized(&self) -> bool {
            self.minimized.get()
        }

        fn current(&self) -> Option<Place> {
            let area = self.screen().work_area;
            Some(if self.minimized.get() {
                Place {
                    x: -32_000,
                    y: -32_000,
                    width: 0,
                    height: 0,
                    maximized: self.maximized.get(),
                }
            } else if self.maximized.get() && self.visible.get() {
                Place {
                    x: area.x - 12,
                    y: area.y - 12,
                    width: area.width,
                    height: area.height - 45,
                    maximized: true,
                }
            } else {
                Place {
                    maximized: self.maximized.get(),
                    ..self.normal.get()
                }
            })
        }

        fn scale(&self) -> f64 {
            self.screen().scale
        }

        fn screens(&self) -> Vec<Screen> {
            self.screens.borrow().clone()
        }

        fn frame(&self) -> Frame {
            Frame {
                width: 16.0,
                height: 40.0,
            }
        }

        fn set_position(&self, x: i32, y: i32) {
            self.call("set_position");
            if self.answers_later.get() {
                return;
            }
            self.maximized.set(false);
            let mut normal = Place {
                x,
                y,
                ..self.normal.get()
            };
            if self.rescales.replace(false) {
                normal.width = normal.width * 3 / 2;
                normal.height = normal.height * 3 / 2;
                self.renudges.set(true);
            }
            self.normal.set(normal);
        }

        fn set_size(&self, width: u32, height: u32) {
            self.call("set_size");
            if self.answers_later.get() {
                return;
            }
            self.maximized.set(false);
            let mut normal = Place {
                width,
                height,
                ..self.normal.get()
            };
            if self.renudges.replace(false) {
                normal.x += 7;
            }
            self.normal.set(normal);
        }

        fn maximize(&self) {
            self.call("maximize");
            self.maximized.set(true);
        }
    }

    impl RestoreWindow for Fake {
        fn unminimize(&self) {
            self.call("unminimize");
            self.minimized.set(false);
        }

        fn show(&self) {
            self.call("show");
            self.visible.set(true);
        }

        fn set_focus(&self) {
            self.call("set_focus");
        }
    }

    fn size(width: f64, height: f64, x: i32, y: i32, maximized: bool) -> Option<Remembered> {
        Some(Remembered {
            width,
            height,
            x,
            y,
            maximized,
        })
    }

    // SPEC-0014-R151
    #[test]
    fn the_window_is_placed_before_it_is_shown() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        assert_eq!(
            window.taken_calls(),
            [
                "set_position",
                "set_size",
                "unminimize",
                "show",
                "set_focus"
            ]
        );
        assert_eq!(window.normal.get(), FIRST);

        let main = MainWindow::default();
        main.lock().remembered = size(1200.0, 800.0, 100, 90, true);
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        assert_eq!(
            window.taken_calls(),
            [
                "set_position",
                "set_size",
                "maximize",
                "unminimize",
                "show",
                "set_focus"
            ]
        );
        // What "restore" goes back to.
        assert_eq!(
            window.normal.get(),
            Place {
                x: 100,
                y: 90,
                width: 1800,
                height: 1200,
                maximized: false
            }
        );
    }

    // SPEC-0014-R151
    #[test]
    fn a_window_in_its_place_is_not_touched() {
        let main = MainWindow::default();
        let window = Fake::hidden(FIRST);
        main.place(&window);
        main.place(&window);
        assert_eq!(window.taken_calls(), [""; 0]);
    }

    // SPEC-0014-R151
    #[test]
    fn a_visible_window_is_never_moved() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        window.visible.set(true);
        main.place(&window);
        assert_eq!(window.taken_calls(), [""; 0]);
        assert_eq!(window.normal.get(), CREATED);
    }

    // SPEC-0014-R151
    #[test]
    fn a_window_closed_while_minimized_is_shown_before_it_is_restored() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        window.minimized.set(true);
        main.place(&window);
        assert_eq!(window.taken_calls(), [""; 0]);
        place_and_restore(&main, &window);
        assert_eq!(window.taken_calls(), ["show", "unminimize", "set_focus"]);

        // A minimized window that is visible keeps the usual order.
        window.minimized.set(true);
        place_and_restore(&main, &window);
        assert_eq!(window.taken_calls(), ["unminimize", "show", "set_focus"]);
    }

    #[test]
    fn a_move_that_changes_the_scale_gets_a_second_pass() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        window.rescales.set(true);
        main.place(&window);
        assert_eq!(
            window.taken_calls(),
            ["set_position", "set_size", "set_position"]
        );
        assert_eq!(window.normal.get(), FIRST);
    }

    // SPEC-0014-R153
    #[test]
    fn a_maximized_window_keeps_its_normal_size() {
        // Nothing remembered: the place of the shell is what it restores to.
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        window.maximized.set(true);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1280.0, 860.0, 948, 375, true));

        // A size of the person's own survives maximizing.
        window.person_puts(100, 90, 1800, 1200);
        main.follow(&window, Change::Settled);
        window.maximized.set(true);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1200.0, 800.0, 100, 90, true));

        // Closed to the tray and opened again.
        window.close_to_tray();
        window.taken_calls();
        place_and_restore(&main, &window);
        assert_eq!(window.taken_calls(), ["unminimize", "show", "set_focus"]);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1200.0, 800.0, 100, 90, true));

        // Restored by the person.
        window.maximized.set(false);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1200.0, 800.0, 100, 90, false));

        // A new window with that memory is maximized once, and only once.
        main.lock().remembered = size(1200.0, 800.0, 100, 90, true);
        let window = Fake::hidden(CREATED);
        main.place(&window);
        main.place(&window);
        assert_eq!(
            window.taken_calls(),
            ["set_position", "set_size", "maximize"]
        );
    }

    // SPEC-0014-R153
    #[test]
    fn a_move_in_the_middle_of_maximizing_is_not_a_place() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        for before in [
            size(1280.0, 860.0, 948, 375, true),
            size(1200.0, 800.0, 100, 90, true),
        ] {
            // Windows tells the maximized rectangle before the new state.
            let normal = window.normal.get();
            window.person_puts(-12, -12, 3840, 2055);
            main.follow(&window, Change::Moved);
            window.normal.set(normal);
            window.maximized.set(true);
            main.follow(&window, Change::Settled);
            assert_eq!(main.remembered(), before);

            // A move alone is followed at once.
            window.person_puts(90, 80, normal.width, normal.height);
            main.follow(&window, Change::Settled);
            window.person_puts(100, 90, normal.width, normal.height);
            main.follow(&window, Change::Moved);
            assert_eq!(
                main.remembered().map(|kept| (kept.x, kept.y)),
                Some((100, 90))
            );

            window.person_puts(100, 90, 1800, 1200);
            main.follow(&window, Change::Settled);
        }
    }

    // SPEC-0014-R151
    #[test]
    fn a_window_that_waits_to_be_maximized_follows_the_screens() {
        let main = MainWindow::default();
        main.lock().remembered = size(2000.0, 1200.0, 100, 90, true);
        let window = Fake::hidden(CREATED);
        main.place(&window);
        window.taken_calls();

        // The screen changes after the sign-in, before anybody opens it.
        window.set_work_area(SMALL);
        place_and_restore(&main, &window);
        assert_eq!(
            window.taken_calls(),
            [
                "set_position",
                "set_size",
                "maximize",
                "unminimize",
                "show",
                "set_focus"
            ]
        );
        assert!(window.normal.get().width <= SMALL.width);

        // Seen maximized and closed so: the system keeps it fitted.
        main.follow(&window, Change::Settled);
        window.close_to_tray();
        window.set_work_area(LARGE);
        main.place(&window);
        assert_eq!(window.taken_calls(), [""; 0]);
    }

    // SPEC-0014-R153
    #[test]
    fn a_window_maximized_on_another_monitor_opens_there() {
        let second = Screen {
            work_area: Area {
                x: 3840,
                y: 0,
                width: 1920,
                height: 1040,
            },
            scale: 1.0,
            main: false,
        };
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        window.screens.borrow_mut().push(second);
        place_and_restore(&main, &window);
        window.person_puts(100, 90, 1800, 1200);
        main.follow(&window, Change::Settled);
        window.maximized.set(true);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1200.0, 800.0, 100, 90, true));

        // Sent to the other screen while maximized.
        window.on.set(1);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), size(1200.0, 800.0, 4192, 100, true));

        // The next start.
        let window = Fake::hidden(CREATED);
        window.screens.borrow_mut().push(second);
        main.place(&window);
        assert_eq!(
            window.taken_calls(),
            ["set_position", "set_size", "maximize"]
        );
        assert_eq!((window.normal.get().x, window.normal.get().y), (4192, 100));
    }

    // SPEC-0014-R153
    #[test]
    fn a_minimized_or_hidden_window_is_not_remembered() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        main.follow(&window, Change::Settled);
        window.visible.set(true);
        window.minimized.set(true);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), None);
    }

    // SPEC-0014-R153
    #[test]
    fn a_place_made_smaller_does_not_replace_the_remembered_one() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        window.person_puts(100, 90, 3000, 1800);
        main.follow(&window, Change::Settled);
        let large = size(2000.0, 1200.0, 100, 90, false);
        assert_eq!(main.remembered(), large);

        window.close_to_tray();
        window.set_work_area(SMALL);
        place_and_restore(&main, &window);
        assert_ne!(window.normal.get().width, 3000);
        // The `Moved` and `Resized` of the placing arrive after the show.
        main.follow(&window, Change::Settled);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), large);

        window.close_to_tray();
        window.set_work_area(LARGE);
        place_and_restore(&main, &window);
        assert_eq!(
            (window.normal.get().width, window.normal.get().height),
            (3000, 1800)
        );

        // A person who moves it back to where the shell had put it is followed.
        let shell = window.normal.get();
        window.person_puts(500, 90, shell.width, shell.height);
        main.follow(&window, Change::Settled);
        window.person_puts(shell.x, shell.y, shell.width, shell.height);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), large);
    }

    // SPEC-0014-R153
    #[test]
    fn a_window_that_answers_later_does_not_replace_the_remembered_one() {
        let large = size(2000.0, 1200.0, 100, 90, false);
        let main = MainWindow::new(large);
        let window = Fake::hidden(CREATED);
        window.set_work_area(SMALL);
        window.answers_later.set(true);
        place_and_restore(&main, &window);
        assert_eq!(window.normal.get(), CREATED);

        // After the show it takes the smaller place that the shell asked for.
        let asked = main.lock().asked.expect("asked for a place");
        assert!(asked.width <= SMALL.width);
        window.normal.set(asked);
        main.follow(&window, Change::Moved);
        main.follow(&window, Change::Settled);
        assert_eq!(main.remembered(), large);

        // A person moves it.
        window.person_puts(asked.x + 5, asked.y, asked.width, asked.height);
        main.follow(&window, Change::Moved);
        assert_eq!(main.remembered().map(|kept| kept.x), Some(asked.x + 5));
    }

    #[test]
    fn a_window_resized_and_closed_opens_the_same() {
        let main = MainWindow::default();
        let window = Fake::hidden(CREATED);
        place_and_restore(&main, &window);
        window.person_puts(200, 150, 2100, 1500);
        main.follow(&window, Change::Settled);
        let left = window.normal.get();

        window.close_to_tray();
        window.taken_calls();
        place_and_restore(&main, &window);
        assert_eq!(window.taken_calls(), ["unminimize", "show", "set_focus"]);
        assert_eq!(window.normal.get(), left);

        // Something sized it while nobody saw it.
        window.close_to_tray();
        window.normal.set(CREATED);
        place_and_restore(&main, &window);
        assert_eq!(window.normal.get(), left);
    }

    // SPEC-0014-R153
    #[test]
    fn a_window_state_from_the_file_places_the_window() {
        let dir = TempDir::new("placed");
        WindowStateFile::new(dir.0.clone()).store(|| size(1200.0, 800.0, 100, 90, true));

        // The next run.
        let main = MainWindow::new(WindowStateFile::new(dir.0.clone()).load());
        let window = Fake::hidden(CREATED);
        main.place(&window);
        assert_eq!(
            window.taken_calls(),
            ["set_position", "set_size", "maximize"]
        );
        assert_eq!(
            window.normal.get(),
            Place {
                x: 100,
                y: 90,
                width: 1800,
                height: 1200,
                maximized: false
            }
        );
        assert!(window.maximized.get());
    }

    #[test]
    fn the_window_sizes_are_those_of_the_configuration() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let window = &config["app"]["windows"][0];
        let sizes = [
            ("width", window_placement::DEFAULT_WIDTH),
            ("height", window_placement::DEFAULT_HEIGHT),
            ("minWidth", window_placement::MIN_WIDTH),
            ("minHeight", window_placement::MIN_HEIGHT),
        ];
        for (key, value) in sizes {
            assert_eq!(window[key].as_f64(), Some(value), "{key}");
        }
    }
}
