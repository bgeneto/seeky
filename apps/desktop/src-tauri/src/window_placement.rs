//! Where the main window opens: a pure function of what the shell remembers, the screens, and
//! the window frame. It calls no window API, so every case is tested without a window.

/// The inner size of the first opening, logical. The same numbers as `tauri.conf.json`.
pub(crate) const DEFAULT_WIDTH: f64 = 1280.0;
/// See [`DEFAULT_WIDTH`].
pub(crate) const DEFAULT_HEIGHT: f64 = 860.0;
/// The smallest inner size, logical. The same numbers as `tauri.conf.json`.
pub(crate) const MIN_WIDTH: f64 = 1000.0;
/// See [`MIN_WIDTH`].
pub(crate) const MIN_HEIGHT: f64 = 680.0;
/// The first opening leaves some of the desktop in sight, on each axis.
const FIRST_OPENING_SHARE: f64 = 0.85;
/// No real size or frame comes near this; it keeps the arithmetic finite on a broken one.
const HUGE: f64 = 100_000.0;

/// What the shell remembers of the main window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Remembered {
    /// Inner width, logical.
    pub width: f64,
    /// Inner height, logical.
    pub height: f64,
    /// Left edge of the outer rectangle, physical desktop pixels.
    pub x: i32,
    /// Top edge of the outer rectangle, physical desktop pixels.
    pub y: i32,
    /// Whether the window was maximized; the rest is then its restored place.
    pub maximized: bool,
}

/// A rectangle of the desktop, in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Area {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// One monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    /// The monitor without the taskbar.
    pub work_area: Area,
    /// Physical pixels for one logical unit.
    pub scale: f64,
    /// Whether this is the main screen of the desktop.
    pub main: bool,
}

/// Outer size minus inner size, logical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    /// The left and right borders together.
    pub width: f64,
    /// The title bar and the bottom border together.
    pub height: f64,
}

/// Where to put the window: outer top-left and inner size, physical.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Place {
    /// Left edge of the outer rectangle.
    pub x: i32,
    /// Top edge of the outer rectangle.
    pub y: i32,
    /// Inner width.
    pub width: u32,
    /// Inner height.
    pub height: u32,
    /// Whether to maximize after placing.
    pub maximized: bool,
}

/// The place of the main window, or `None` without a screen: then leave the window alone.
pub(crate) fn place(
    remembered: Option<&Remembered>,
    screens: &[Screen],
    frame: Frame,
) -> Option<Place> {
    let main = screens
        .iter()
        .find(|screen| screen.main)
        .or_else(|| screens.first())?;
    let main = Fit::new(main, frame);
    let Some(kept) = remembered.and_then(usable) else {
        return Some(main.first_opening());
    };
    let place = match holder(&kept, screens, frame) {
        Some(fit) => fit.place(fit.pixels(kept.width, kept.height), Some((kept.x, kept.y))),
        None => main.place(main.pixels(kept.width, kept.height), None),
    };
    Some(Place {
        maximized: kept.maximized,
        ..place
    })
}

/// A maximized window can be sent to another screen, and then tells only the rectangle it
/// takes there. `shown` is that outer rectangle: the remembered place moves to the center of
/// the screen that holds its middle, unless it belongs there already. The size stays.
pub(crate) fn moved_to(
    kept: &Remembered,
    shown: Area,
    screens: &[Screen],
    frame: Frame,
) -> Remembered {
    let holds = |start: i32, length: u32, shown_start: i32, shown_length: u32| {
        let middle = i64::from(shown_start) + i64::from(shown_length / 2);
        let start = i64::from(start);
        (start..start + i64::from(length)).contains(&middle)
    };
    let there = screens.iter().find(|screen| {
        let area = screen.work_area;
        holds(area.x, area.width, shown.x, shown.width)
            && holds(area.y, area.height, shown.y, shown.height)
    });
    let (Some(there), Some(sized)) = (there, usable(kept)) else {
        return *kept;
    };
    if holder(&sized, screens, frame).is_some_and(|fit| fit.area == there.work_area) {
        return *kept;
    }
    let fit = Fit::new(there, frame);
    let centered = fit.place(fit.pixels(sized.width, sized.height), None);
    Remembered {
        x: centered.x,
        y: centered.y,
        ..*kept
    }
}

/// The remembered state with a size a window can have, or `None` if its size means nothing.
fn usable(kept: &Remembered) -> Option<Remembered> {
    let means_something = |length: f64| length.is_finite() && length > 0.0;
    (means_something(kept.width) && means_something(kept.height)).then(|| Remembered {
        width: kept.width.clamp(MIN_WIDTH, HUGE),
        height: kept.height.clamp(MIN_HEIGHT, HUGE),
        ..*kept
    })
}

/// The screen the remembered window belongs to, or `None` if no work area shows any of it.
fn holder(kept: &Remembered, screens: &[Screen], frame: Frame) -> Option<Fit> {
    let fits = screens.iter().map(|screen| Fit::new(screen, frame));
    // A screen too small for the window got it at its corner. It stays there, although a
    // neighbour may then show more of it, or the next opening would move it again.
    let cornered = fits
        .clone()
        .find(|fit| !fit.holds_minimum() && (kept.x, kept.y) == (fit.area.x, fit.area.y));
    cornered.or_else(|| {
        fits.map(|fit| (fit.share(kept), fit))
            .filter(|(share, _)| *share > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, fit)| fit)
    })
}

/// One screen with the frame in its pixels. All lengths are whole numbers of pixels, so that
/// placing a placed window again cannot move it by a rounding error.
#[derive(Clone, Copy)]
struct Fit {
    area: Area,
    scale: f64,
    frame_width: f64,
    frame_height: f64,
    /// The invisible resize border of Windows: it may hang off the left, right, and bottom.
    border: f64,
}

impl Fit {
    fn new(screen: &Screen, frame: Frame) -> Self {
        let scale = if screen.scale.is_finite() && screen.scale > 0.0 {
            screen.scale.clamp(0.25, 16.0)
        } else {
            1.0
        };
        let length = |logical: f64| {
            if logical.is_finite() {
                logical.clamp(0.0, HUGE)
            } else {
                0.0
            }
        };
        Self {
            area: screen.work_area,
            scale,
            frame_width: (length(frame.width) * scale).round(),
            frame_height: (length(frame.height) * scale).round(),
            border: (length(frame.width) * scale / 2.0).round(),
        }
    }

    /// A logical size in the pixels of this screen.
    fn pixels(&self, width: f64, height: f64) -> (f64, f64) {
        ((width * self.scale).round(), (height * self.scale).round())
    }

    /// The largest inner size whose outer rectangle stays in the work area and its borders.
    fn largest(&self) -> (f64, f64) {
        (
            f64::from(self.area.width) + 2.0 * self.border - self.frame_width,
            f64::from(self.area.height) + self.border - self.frame_height,
        )
    }

    fn holds_minimum(&self) -> bool {
        let (least, most) = (self.pixels(MIN_WIDTH, MIN_HEIGHT), self.largest());
        least.0 <= most.0 && least.1 <= most.1
    }

    /// The share of the window that this work area shows, at the size this screen's scale gives
    /// it. A share, not an area: a neighbour with a larger scale makes a larger window, and
    /// would otherwise take a window that lies wholly on this screen.
    fn share(&self, kept: &Remembered) -> f64 {
        let (width, height) = self.pixels(kept.width, kept.height);
        let shown = |start: i32, length: f64, area_start: i32, area_length: u32| {
            let (start, area_start) = (f64::from(start), f64::from(area_start));
            let end = (start + length).min(area_start + f64::from(area_length));
            (end - start.max(area_start)).max(0.0) / length
        };
        shown(
            kept.x,
            width + self.frame_width,
            self.area.x,
            self.area.width,
        ) * shown(
            kept.y,
            height + self.frame_height,
            self.area.y,
            self.area.height,
        )
    }

    fn first_opening(&self) -> Place {
        let (width, height) = self.pixels(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        let room = |area: u32, frame: f64| (f64::from(area) * FIRST_OPENING_SHARE - frame).round();
        let wanted = (
            width.min(room(self.area.width, self.frame_width)),
            height.min(room(self.area.height, self.frame_height)),
        );
        self.place(wanted, None)
    }

    /// Puts an inner size of `wanted` pixels at `corner`, or in the center, and keeps it in
    /// reach. The result is not maximized.
    fn place(&self, wanted: (f64, f64), corner: Option<(i32, i32)>) -> Place {
        let (least, most) = (self.pixels(MIN_WIDTH, MIN_HEIGHT), self.largest());
        let width = wanted.0.min(most.0).max(least.0);
        let height = wanted.1.min(most.1).max(least.1);
        let (left, top) = (f64::from(self.area.x), f64::from(self.area.y));
        let (x, y) = if self.holds_minimum() {
            let (outer_width, outer_height) =
                (width + self.frame_width, height + self.frame_height);
            let (area_width, area_height) =
                (f64::from(self.area.width), f64::from(self.area.height));
            let (x, y) = match corner {
                Some((x, y)) => (f64::from(x), f64::from(y)),
                None => (
                    (left + (area_width - outer_width) / 2.0).round(),
                    (top + (area_height - outer_height) / 2.0).round(),
                ),
            };
            (
                x.clamp(
                    left - self.border,
                    left + area_width + self.border - outer_width,
                ),
                y.clamp(top, top + area_height + self.border - outer_height),
            )
        } else {
            // The window cannot fit: the corner keeps the title bar in reach.
            (left, top)
        };
        // `as` saturates, which is the wanted end of an absurd desktop.
        Place {
            x: x as i32,
            y: y as i32,
            width: width as u32,
            height: height as u32,
            maximized: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame of a Windows 11 window, rounded to even pixels at 150%.
    const FRAME: Frame = Frame {
        width: 16.0,
        height: 40.0,
    };

    fn screen(x: i32, width: u32, height: u32, scale: f64, main: bool) -> Screen {
        Screen {
            work_area: Area {
                x,
                y: 0,
                width,
                height,
            },
            scale,
            main,
        }
    }

    fn kept(width: f64, height: f64, x: i32, y: i32) -> Remembered {
        Remembered {
            width,
            height,
            x,
            y,
            maximized: false,
        }
    }

    fn at(x: i32, y: i32, width: u32, height: u32) -> Place {
        Place {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    /// What the shell would remember of a window that sits at `placed`.
    fn remembered_from(placed: Place, scale: f64) -> Remembered {
        Remembered {
            width: f64::from(placed.width) / scale,
            height: f64::from(placed.height) / scale,
            x: placed.x,
            y: placed.y,
            maximized: placed.maximized,
        }
    }

    #[test]
    fn the_first_opening_is_the_default_size_in_the_center() {
        // 1280 x 860 at 150% is 1920 x 1290; the outer size is 1944 x 1350.
        let large = [screen(0, 3840, 2100, 1.5, true)];
        assert_eq!(place(None, &large, FRAME), Some(at(948, 375, 1920, 1290)));
        // 85% of 1040 is 884, so the inner height is 884 - 40 = 844, not 860.
        let full_hd = [screen(0, 1920, 1040, 1.0, true)];
        assert_eq!(place(None, &full_hd, FRAME), Some(at(312, 78, 1280, 844)));
        // The main screen, not the first one.
        let two = [
            screen(-1920, 1920, 1040, 1.0, false),
            screen(0, 3840, 2100, 1.5, true),
        ];
        assert_eq!(place(None, &two, FRAME), Some(at(948, 375, 1920, 1290)));
        assert_eq!(place(None, &[], FRAME), None);
    }

    #[test]
    fn the_first_opening_leaves_room_on_a_small_screen() {
        // Width: 85% of 1366 is 1161, less the frame 1145. Height: 579, raised to 680.
        let small = [screen(0, 1366, 728, 1.0, true)];
        assert_eq!(place(None, &small, FRAME), Some(at(103, 4, 1145, 680)));
        // At 125% the minimum is 1250 x 850 and the screen is too low: the corner.
        let too_small = [screen(0, 1366, 728, 1.25, true)];
        assert_eq!(place(None, &too_small, FRAME), Some(at(0, 0, 1250, 850)));
    }

    /// splitmix64: a fixed seed, no crate.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (z ^ (z >> 31)) % limit
        }

        fn between(&mut self, low: i32, high: i32) -> i32 {
            low + self.below((high - low) as u64 + 1) as i32
        }
    }

    /// Whether `placed` is a good place on `screen`, 1 px of rounding allowed.
    fn in_reach(placed: Place, screen: &Screen, frame: Frame) -> bool {
        let (area, scale) = (screen.work_area, screen.scale);
        let border = frame.width * scale / 2.0;
        let (left, top) = (f64::from(area.x), f64::from(area.y));
        let right = left + f64::from(area.width) + border;
        let bottom = top + f64::from(area.height) + border;
        let (x, y) = (f64::from(placed.x), f64::from(placed.y));
        let outer_width = f64::from(placed.width) + frame.width * scale;
        let outer_height = f64::from(placed.height) + frame.height * scale;
        let large_enough = f64::from(placed.width) >= MIN_WIDTH * scale - 1.0
            && f64::from(placed.height) >= MIN_HEIGHT * scale - 1.0;
        let too_small = MIN_WIDTH * scale > f64::from(area.width) - 1.0
            || (MIN_HEIGHT + frame.height) * scale > f64::from(area.height) + border - 1.0;
        let inside = x >= left - border - 1.0
            && y >= top - 1.0
            && x + outer_width <= right + 1.0
            && y + outer_height <= bottom + 1.0;
        let at_corner = placed.x == area.x && placed.y == area.y;
        large_enough && (inside || (too_small && at_corner))
    }

    #[test]
    fn a_place_is_always_inside_one_work_area() {
        const SCALES: [f64; 6] = [1.0, 1.25, 1.5, 1.75, 2.0, 3.0];
        let mut random = Random(0x5EE4_2026);
        for case in 0..50_000 {
            let count = 1 + random.below(3);
            let main = random.below(count);
            let mut left = random.between(-8000, 2000);
            let screens: Vec<Screen> = (0..count)
                .map(|index| {
                    let width = random.between(800, 7680) as u32;
                    let screen = Screen {
                        work_area: Area {
                            x: left,
                            y: random.between(-600, 600),
                            width,
                            height: random.between(500, 4320) as u32,
                        },
                        scale: SCALES[random.below(6) as usize],
                        main: index == main,
                    };
                    left += width as i32;
                    screen
                })
                .collect();
            let frame = Frame {
                width: f64::from(random.between(0, 20)),
                height: f64::from(random.between(0, 48)),
            };
            let near = screens[random.below(count) as usize].work_area;
            let (x, y) = match random.below(10) {
                0 => (
                    random.between(-90_000, 90_000),
                    random.between(-90_000, 90_000),
                ),
                1 => (i32::MIN, i32::MAX),
                2 => (near.x, near.y),
                _ => (
                    near.x + random.between(-3000, near.width as i32),
                    near.y + random.between(-2000, near.height as i32),
                ),
            };
            let state = Remembered {
                width: f64::from(random.between(1, 40_000)) / 4.0,
                height: f64::from(random.between(1, 24_000)) / 4.0,
                x,
                y,
                maximized: random.below(2) == 0,
            };
            let state = (random.below(8) != 0).then_some(state);

            let placed = place(state.as_ref(), &screens, frame).expect("there is a screen");

            let holder = screens.iter().find(|s| in_reach(placed, s, frame));
            let Some(holder) = holder else {
                panic!("case {case}: {state:?} on {screens:?} {frame:?} gave {placed:?}");
            };
            assert_eq!(placed.maximized, state.is_some_and(|s| s.maximized));
            let again = remembered_from(placed, holder.scale);
            assert_eq!(
                place(Some(&again), &screens, frame),
                Some(placed),
                "case {case}: {state:?} on {screens:?} {frame:?}"
            );
        }
    }

    #[test]
    fn a_change_of_scale_keeps_the_logical_size() {
        let low = [screen(0, 3840, 2100, 1.0, true)];
        let high = [screen(0, 3840, 2100, 1.5, true)];
        let state = kept(1200.0, 800.0, 100, 90);
        let before = place(Some(&state), &low, FRAME).unwrap();
        assert_eq!(before, at(100, 90, 1200, 800));
        let raised = place(Some(&remembered_from(before, 1.0)), &high, FRAME).unwrap();
        assert_eq!(raised, at(100, 90, 1800, 1200));
        let back = place(Some(&remembered_from(raised, 1.5)), &low, FRAME).unwrap();
        assert_eq!(back, before);
    }

    #[test]
    fn a_missing_monitor_sends_the_window_to_the_main_screen() {
        let screens = [
            screen(-1920, 1920, 1040, 1.0, false),
            screen(0, 1920, 1040, 1.0, true),
        ];
        let state = Remembered {
            maximized: true,
            ..kept(1200.0, 800.0, 4000, 200)
        };
        // Outer 1216 x 840 in the center of 1920 x 1040.
        let expected = Place {
            maximized: true,
            ..at(352, 100, 1200, 800)
        };
        assert_eq!(place(Some(&state), &screens, FRAME), Some(expected));
    }

    #[test]
    fn a_window_snapped_to_an_edge_comes_back_there() {
        // The border is 12 px at 150%: outer 1944 x 2112 around an inner 1920 x 2052.
        let large = [screen(0, 3840, 2100, 1.5, true)];
        for x in [-12, 1908] {
            let state = kept(1280.0, 1368.0, x, 0);
            assert_eq!(
                place(Some(&state), &large, FRAME),
                Some(at(x, 0, 1920, 2052))
            );
        }
        // A neighbour at 300% would make the window large enough to cover more pixels there
        // than it has at home. It still belongs to the screen that shows most of it.
        let mixed = [
            screen(0, 3840, 2100, 1.0, true),
            screen(3840, 3840, 2100, 3.0, false),
        ];
        let state = kept(1920.0, 2068.0, 1912, 0);
        assert_eq!(
            place(Some(&state), &mixed, FRAME),
            Some(at(1912, 0, 1920, 2068))
        );
    }

    // SPEC-0014-R153
    #[test]
    fn a_window_maximized_on_another_monitor_opens_there() {
        let screens = [
            screen(0, 3840, 2100, 1.5, true),
            screen(3840, 1920, 1040, 1.0, false),
        ];
        let state = Remembered {
            maximized: true,
            ..kept(1200.0, 800.0, 100, 90)
        };
        // The maximized rectangle on the second screen, its border outside.
        let shown = Area {
            x: 3832,
            y: -8,
            width: 1936,
            height: 1056,
        };
        // Outer 1216 x 840 in the center of 1920 x 1040.
        let moved = moved_to(&state, shown, &screens, FRAME);
        assert_eq!(
            moved,
            Remembered {
                x: 4192,
                y: 100,
                ..state
            }
        );
        let expected = Place {
            maximized: true,
            ..at(4192, 100, 1200, 800)
        };
        assert_eq!(place(Some(&moved), &screens, FRAME), Some(expected));

        // Already there, wherever on that screen: it stays.
        let there = Remembered { x: 3900, ..moved };
        assert_eq!(moved_to(&there, shown, &screens, FRAME), there);
        // No screen under the rectangle: unchanged.
        let nowhere = Area { x: -9000, ..shown };
        assert_eq!(moved_to(&state, nowhere, &screens, FRAME), state);
    }

    #[test]
    fn absurd_numbers_give_a_place_without_a_panic() {
        let lengths = [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.0,
            0.0,
            1e-300,
            1e308,
        ];
        let areas = [(0, 0), (1920, 1040), (u32::MAX, u32::MAX)];
        let corners = [i32::MIN, 0, i32::MAX];
        for value in lengths {
            for (width, height) in areas {
                for corner in corners {
                    let screens = [Screen {
                        work_area: Area {
                            x: corner,
                            y: corner,
                            width,
                            height,
                        },
                        scale: value,
                        main: false,
                    }];
                    let frame = Frame {
                        width: value,
                        height: value,
                    };
                    for x in corners {
                        let state = kept(value, value, x, x);
                        assert!(place(Some(&state), &screens, frame).is_some());
                        let state = kept(1200.0, 800.0, x, x);
                        assert!(place(Some(&state), &screens, frame).is_some());
                    }
                    assert!(place(None, &screens, frame).is_some());
                }
            }
        }
        // A scale that means nothing is 100%, and a size that means nothing is no memory.
        let good = [screen(0, 1920, 1040, 1.0, true)];
        for scale in [0.0, f64::NAN] {
            let broken = [screen(0, 1920, 1040, scale, true)];
            assert_eq!(place(None, &broken, FRAME), place(None, &good, FRAME));
        }
        let state = Remembered {
            maximized: true,
            ..kept(f64::NAN, 800.0, 5, 5)
        };
        assert_eq!(place(Some(&state), &good, FRAME), place(None, &good, FRAME));
    }
}
