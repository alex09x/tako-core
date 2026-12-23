// tako-core — remote terminal sessions
// Copyright (c) 2026 Alexander Panasenko
// Contact: alex@prod.codes
// Author: https://prod.codes/about/
// Project: https://github.com/alex09x/tako-core
// SPDX-License-Identifier: MIT

use super::*;
use serde_json::json;

fn shape(columns: u8, changes: usize) -> Shape {
    let size = [24, 0, columns, 0, 0, 0, 0, 0];
    Shape { size, changes }
}

/// A viewer of a session of 80 columns, with a time of its own: nothing here
/// waits.
struct Viewer {
    fit: Fit,
    out: Vec<u8>,
    start: Instant,
    time: u64,
}

impl Viewer {
    fn new() -> Self {
        let mut viewer = Self {
            fit: Fit::default(),
            out: Vec::new(),
            start: Instant::now(),
            time: 0,
        };
        viewer.aim(80);
        viewer
    }

    /// One whose terminal had the grid and may have changed since.
    fn fitting() -> Self {
        let mut viewer = Self::new();
        assert_eq!(viewer.step(shape(80, 0)), Ok(true));
        viewer.aim(80);
        viewer
    }

    fn now(&self) -> Instant {
        self.start + Duration::from_millis(self.time)
    }

    fn aim(&mut self, columns: u8) {
        let shown = json!({"rows":24,"columns":columns});
        self.fit.aim(&shown, self.now());
    }

    fn step(&mut self, shape: Shape) -> Result<bool> {
        let now = self.now();
        self.fit.step(&mut self.out, shape, now)
    }

    /// Looks every 20 ms at the terminal, which `look` makes from the time and
    /// from how often it was asked, until it has the grid.
    fn wait(&mut self, mut look: impl FnMut(u64, usize) -> Shape) -> Result<()> {
        while !self.step(look(self.time, self.asked()))? {
            self.time += 20;
            assert!(self.time < 60_000, "this never ends");
        }
        Ok(())
    }

    /// How often it has asked for its size. It has written nothing else.
    fn asked(&self) -> usize {
        let text = std::str::from_utf8(&self.out).unwrap();
        let sizes: Vec<_> = text.split_terminator('t').collect();
        let own = ["\x1b[8;24;80", "\x1b[8;24;90"];
        assert!(sizes.iter().all(|size| own.contains(size)), "{text:?}");
        sizes.len()
    }
}

#[test]
fn a_terminal_that_fits_is_asked_for_nothing() {
    let mut viewer = Viewer::new();
    assert_eq!(viewer.step(shape(80, 3)), Ok(true));
    assert_eq!(viewer.asked(), 0);
    let lost = |now| viewer.fit.lost(now);
    assert!(!lost(shape(80, 3)));
    assert!(lost(shape(79, 4)));
    assert!(lost(shape(80, 5)), "it was smaller for a moment");
    assert!(lost(shape(79, 3)), "nobody was told of the change");
}

#[test]
fn a_session_of_unknown_size_fits_everywhere() {
    for shown in [json!({}), json!({"rows":0,"columns":80})] {
        let mut viewer = Viewer::new();
        viewer.fit.aim(&shown, viewer.now());
        assert_eq!(viewer.step(shape(70, 0)), Ok(true));
        assert!(!viewer.fit.lost(shape(60, 1)));
        assert_eq!(viewer.asked(), 0);
    }
}

/// Somebody moves the edge of the window, past the right size too, for longer
/// than a terminal has to answer. Then the terminal takes its time.
#[test]
fn a_moving_window_is_left_alone() {
    let mut viewer = Viewer::fitting();
    let look = |time: u64, asked| {
        assert_eq!(asked > 0, time > 2100, "at {time} ms");
        match time {
            0..=2000 => shape(60 + (time / 80) as u8, 1 + time as usize / 80),
            2001..3000 => shape(85, 26),
            _ => shape(80, 27),
        }
    };
    viewer.wait(look).unwrap();
    assert_eq!((viewer.time, viewer.asked()), (3100, 1));
    assert!(!viewer.fit.lost(shape(80, 27)));
}

/// A step only looks. Whoever calls it can do something else in between, such
/// as leave.
#[test]
fn a_window_that_never_rests_is_never_asked() {
    let mut viewer = Viewer::fitting();
    for change in 1..10_000 {
        viewer.time += 50;
        // Every other time it has the right grid.
        let columns = if change % 2 == 0 { 70 } else { 80 };
        assert_eq!(viewer.step(shape(columns, change)), Ok(false));
    }
    assert_eq!(viewer.asked(), 0);
}

/// It has the right grid but goes on changing, as the size of its cells does
/// while it still adapts to the new grid.
#[test]
fn a_terminal_is_ready_after_its_last_change() {
    let mut viewer = Viewer::fitting();
    let look = |time: u64, _| shape(80, 1 + time.min(400) as usize / 80);
    viewer.wait(look).unwrap();
    assert_eq!((viewer.time, viewer.asked()), (500, 0));
    assert!(!viewer.fit.lost(shape(80, 6)));
}

#[test]
fn a_terminal_that_never_takes_the_size_is_an_error() {
    let mut viewer = Viewer::new();
    let refused = viewer.wait(|_, _| shape(70, 0)).unwrap_err();
    assert!(refused.contains("the session is 80x24 and this terminal 70x24"));
    assert_eq!((viewer.time, viewer.asked()), (1000, 1));
}

/// The session changes again before the terminal has done what it was asked.
#[test]
fn another_grid_is_asked_for_at_once() {
    let mut viewer = Viewer::new();
    assert_eq!(viewer.step(shape(70, 0)), Ok(false));
    viewer.time = 900;
    viewer.aim(90);
    let look = |time, _| match time {
        ..1800 => shape(70, 0),
        _ => shape(90, 1),
    };
    viewer.wait(look).unwrap();
    assert_eq!((viewer.time, viewer.asked()), (1900, 2));
}

/// A window manager gives each window a place of its own, for example.
#[test]
fn a_size_that_is_always_taken_back_is_an_error() {
    let mut viewer = Viewer::new();
    let (mut seen, mut changes) = (0, 0);
    let look = |_, asked| {
        // For one look it has the size it was asked for.
        let columns = if asked > seen { 80 } else { 70 };
        if columns == 80 || changes % 2 == 1 {
            changes += 1;
        }
        seen = asked;
        shape(columns, changes)
    };
    assert!(viewer.wait(look).is_err());
    assert_eq!(viewer.asked(), TRIES);
}

#[test]
fn another_grid_or_some_time_allows_new_tries() {
    for (columns, later, asked) in [(80, 999, 0), (80, 1000, 1), (90, 0, 1)] {
        let mut viewer = Viewer::new();
        viewer.fit.tries = TRIES;
        assert_eq!(viewer.step(shape(80, 0)), Ok(true));
        viewer.time += later;
        viewer.aim(columns);
        let look = |_, asked| match asked {
            0 => shape(70, 1),
            _ => shape(columns, 2),
        };
        let fits = viewer.wait(look).is_ok();
        let told = format!("{columns} columns, {later} ms later");
        assert_eq!((viewer.asked(), fits), (asked, asked == 1), "{told}");
    }
}
