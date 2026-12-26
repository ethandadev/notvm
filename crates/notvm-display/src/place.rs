//! Where a machine's window was, on each monitor it has been on, kept beside its disk as `<disk>.window`. A machine
//! with several monitors has a window for each, and each window its own places.
//!
//! A size is kept with the guest screen the machine was started with (`--screen`), and holds only for that: after
//! another is chosen, the window opens at it.
//!
//! All sizes are in points, which mean the same on screens of any density, and a place is counted from its monitor's
//! own corner, so that monitors can be arranged anew. The sandboxed process does not write the file: it hands each
//! line to whoever [`keep_in`] was given.

use crate::view::Zoom;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The smallest a window opens, in points.
const LEAST: (f64, f64) = (320.0, 200.0);
/// The most monitors kept for one window.
const MOST: usize = 8;
/// The most windows a machine has.
const WINDOWS: usize = 16;
/// The most of the file that is read.
const MOST_BYTES: u64 = 16 << 10;
/// Before the number of a window after the first, which an engine from before leaves out.
const WINDOW: &str = "monitor ";
/// The line that says the keys that release the mouse have been told.
const TOLD: &str = "told";
/// Before the guest screen that the place on the line above was kept under.
const SCREEN: &str = "screen ";

/// A monitor as it is now: its name and size, and where its corner is among the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The pixels to a point.
    pub scale: f64,
    /// Which it is of the monitors with its name and size, from the left and then the top: see [`tell_apart`].
    pub nth: usize,
}

impl Monitor {
    /// What tells it from other monitors.
    fn key(&self) -> String {
        let model = self.model();
        match self.nth {
            0 => model,
            n => format!("{model} #{}", n + 1),
        }
    }

    /// Its name and size, which two of a kind share.
    fn model(&self) -> String {
        format!("{} ({}x{})", self.name, self.width.round(), self.height.round())
    }
}

/// Number the monitors that cannot be told apart by name and size: the name macOS gives is the model's.
pub fn tell_apart(monitors: &mut [Monitor]) {
    let all: Vec<(String, f64, f64)> = monitors.iter().map(|m| (m.model(), m.x, m.y)).collect();
    for monitor in monitors {
        let (model, x, y) = (monitor.model(), monitor.x, monitor.y);
        monitor.nth = all.iter().filter(|(other, ox, oy)| *other == model && (*ox, *oy) < (x, y)).count();
    }
}

/// The window on one monitor: its corner counted from the monitor's, and the size inside its frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub zoom: Zoom,
    /// Which of the machine's monitors the window shows, from 0.
    window: usize,
    monitor: String,
    screen: Option<(u32, u32)>,
}

impl Place {
    /// The place of a window whose frame's corner is at `corner`, on `monitor`.
    pub fn of(window: usize, monitor: &Monitor, corner: (f64, f64), size: (f64, f64), zoom: Zoom) -> Place {
        Place {
            window,
            x: (corner.0 - monitor.x).round(),
            y: (corner.1 - monitor.y).round(),
            width: size.0.round(),
            height: size.1.round(),
            zoom,
            monitor: monitor.key(),
            screen: None,
        }
    }

    /// The line that says the guest screen the machine was started with, to be taken after the place's own.
    pub fn screen_line((width, height): (u32, u32)) -> String {
        format!("{SCREEN}{width}x{height}")
    }

    pub fn line(&self) -> String {
        let Place { x, y, width, height, zoom, window, monitor, .. } = self;
        let which = if *window == 0 { String::new() } else { format!("{WINDOW}{window} ") };
        format!("{which}{x} {y} {width} {height} {} {monitor}", zoom.number())
    }

    fn parse(line: &str) -> Option<Place> {
        let (window, line) = match line.strip_prefix(WINDOW) {
            Some(rest) => {
                let (number, rest) = rest.split_once(' ')?;
                (number.parse().ok().filter(|n| (1..WINDOWS).contains(n))?, rest)
            }
            None => (0, line),
        };
        let mut parts = line.splitn(6, ' ');
        let mut number = || parts.next()?.parse::<f64>().ok().filter(|n| n.abs() <= 100_000.0);
        let (x, y, width, height) = (number()?, number()?, number()?, number()?);
        let zoom = Zoom::from_number(parts.next()?.parse().ok()?)?;
        let monitor = parts.next()?;
        let named = !monitor.is_empty() && monitor.len() <= 100 && !monitor.chars().any(char::is_control);
        let place = || Place { x, y, width, height, zoom, window, monitor: monitor.into(), screen: None };
        (width >= 1.0 && height >= 1.0 && named).then(place)
    }
}

/// The screen a [`Place::screen_line`] says.
fn parse_screen(line: &str) -> Option<(u32, u32)> {
    let (width, height) = line.strip_prefix(SCREEN)?.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// What the file holds, the monitor last used first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub told: bool,
    places: Vec<Place>,
}

impl Kept {
    /// What can be made of `text`; a line that says nothing is left out.
    pub fn parse(text: &str) -> Kept {
        let mut places: Vec<Place> = Vec::new();
        for line in text.lines() {
            if let Some(screen) = parse_screen(line) {
                if let Some(place) = places.last_mut() {
                    place.screen = Some(screen);
                }
            } else if let Some(place) = Place::parse(line) {
                places.push(place);
            }
        }
        cap(&mut places);
        Kept { told: text.lines().any(|l| l == TOLD), places }
    }

    pub fn text(&self) -> String {
        let told = self.told.then(|| TOLD.to_string());
        let places = self.places.iter().flat_map(|p| [Some(p.line()), p.screen.map(Place::screen_line)]);
        told.into_iter().chain(places.flatten()).map(|l| l + "\n").collect()
    }

    /// Take in one line, as the window's process sends it. False if it says nothing.
    pub fn take(&mut self, line: &str) -> bool {
        if line == TOLD {
            self.told = true;
            return true;
        }
        if let Some(screen) = parse_screen(line) {
            let Some(last) = self.places.first_mut() else { return false };
            last.screen = Some(screen);
            return true;
        }
        let Some(place) = Place::parse(line) else { return false };
        self.places.retain(|p| (p.window, &p.monitor) != (place.window, &place.monitor));
        self.places.insert(0, place);
        cap(&mut self.places);
        true
    }

    /// Where to open the window of the machine's monitor `window`, given the monitors there are: on the one last used that is still there, and wholly on it. Of
    /// two of a kind, the one that is left stands for the one that is gone.
    /// `bar` is the height of the window's title bar, and `screen` the guest screen the machine is started with: a size
    /// kept under another gives way to that one. `None` if none of the monitors has been used.
    pub fn open<'a>(
        &self,
        window: usize,
        monitors: &'a [Monitor],
        bar: f64,
        screen: (u32, u32),
    ) -> Option<(&'a Monitor, Place)> {
        self.places.iter().filter(|place| place.window == window).find_map(|place| {
            let monitor = monitors.iter().find(|m| m.key() == place.monitor).or_else(|| {
                monitors
                    .iter()
                    .find(|m| place.monitor.strip_prefix(&m.model()).is_some_and(|rest| rest.starts_with(" #")))
            })?;
            let mut place = place.clone();
            if place.screen != Some(screen) {
                place.width = f64::from(screen.0) / monitor.scale;
                place.height = f64::from(screen.1) / monitor.scale;
            }
            Some((monitor, within(place, monitor, bar)))
        })
    }
}

/// The newest [`MOST`] places of each window.
fn cap(places: &mut Vec<Place>) {
    let mut kept = [0; WINDOWS];
    places.retain(|p| {
        kept[p.window] += 1;
        kept[p.window] <= MOST
    });
}

/// Where the first window is: which of the Mac's monitors it is on, its corner and its size.
pub type First = (usize, (f64, f64), (f64, f64));

/// Where the window of the machine's monitor `nth` first opens, when nowhere is kept for it: on a monitor of the
/// Mac's of its own if there is one, after the first window's, and in its middle; on the only one, to the right of the
/// first window as far as there is room, and otherwise a step down and right of it, so that each can be taken hold of.
/// `first` is counted among `monitors`. Says which monitor, the corner,
/// and whether the window has that monitor to itself, as full screen needs.
pub fn beside(monitors: &[Monitor], first: First, nth: usize, size: (f64, f64)) -> (usize, (f64, f64), bool) {
    let (on, corner, first_size) = first;
    if nth < monitors.len() {
        let other = (on + nth) % monitors.len();
        let m = &monitors[other];
        let middle = |from: f64, room: f64, size: f64| from + ((room - size) / 2.0).max(0.0).round();
        return (other, (middle(m.x, m.width, size.0), middle(m.y, m.height, size.1)), true);
    }
    let m = &monitors[on];
    let right = corner.0 + first_size.0 * nth as f64;
    let step = 40.0 * nth as f64;
    let at = if right + size.0 <= m.x + m.width {
        (right, corner.1)
    } else {
        // Still on the monitor, however many there are.
        let within = |at: f64, from: f64, room: f64, size: f64| at.min(from + (room - size).max(0.0));
        (within(corner.0 + step, m.x, m.width, size.0), within(corner.1 + step, m.y, m.height, size.1))
    };
    (on, at, false)
}

/// `place`, made small enough for `monitor` and moved so that none of it is off it.
fn within(mut place: Place, monitor: &Monitor, bar: f64) -> Place {
    // Not so small either that it cannot be seen or taken hold of.
    place.width = place.width.max(LEAST.0).min(monitor.width);
    place.height = place.height.max(LEAST.1).min(monitor.height - bar).max(1.0);
    place.x = place.x.min(monitor.width - place.width).max(0.0);
    place.y = place.y.min(monitor.height - place.height - bar).max(0.0);
    place
}

/// The file beside `disk`.
pub fn file_of(disk: &Path) -> PathBuf {
    let mut name = disk.as_os_str().to_owned();
    name.push(".window");
    name.into()
}

/// What `file` holds: nothing if it is not there or cannot be read.
pub fn read(file: &Path) -> Kept {
    let mut bytes = Vec::new();
    match fs::File::open(file).and_then(|f| f.take(MOST_BYTES).read_to_end(&mut bytes)) {
        Ok(_) => Kept::parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => Kept::default(),
    }
}

/// Take `line` into `file`, which is replaced by a rename: a link in its place is not written through.
pub fn write(file: &Path, line: &str) -> io::Result<()> {
    let mut kept = read(file);
    if !kept.take(line) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut part = file.as_os_str().to_owned();
    part.push(format!(".{}.tmp", std::process::id()));
    let part = PathBuf::from(part);
    let _ = fs::remove_file(&part);
    let mut new = fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
    io::Write::write_all(&mut new, kept.text().as_bytes())?;
    fs::rename(&part, file)
}

/// Where the window's place is read from, and who writes it.
pub(crate) struct Keeper {
    pub file: PathBuf,
    pub tell: Box<dyn Fn(&str) + Send>,
}

static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);

/// Have the window that [`crate::run`] opens next go where `file` says, and hand `tell` each line to be taken into
/// it, with [`write`].
pub fn keep_in(file: PathBuf, tell: impl Fn(&str) + Send + 'static) {
    *KEEPER.lock().unwrap() = Some(Keeper { file, tell: Box::new(tell) });
}

pub(crate) fn keeper() -> Option<Keeper> {
    KEEPER.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (1920, 1200);

    fn monitor(name: &str, x: f64, y: f64, width: f64, height: f64) -> Monitor {
        Monitor { name: name.into(), x, y, width, height, scale: 2.0, nth: 0 }
    }

    /// A laptop's screen with a larger one to its left, whose corner is therefore negative.
    fn desk() -> [Monitor; 2] {
        [monitor("built in", 0.0, 0.0, 1512.0, 982.0), monitor("left", -2560.0, -200.0, 2560.0, 1440.0)]
    }

    fn kept(monitor: &Monitor, corner: (f64, f64), size: (f64, f64)) -> Kept {
        let mut kept = Kept::default();
        assert!(kept.take(&Place::of(0, monitor, corner, size, Zoom::Fit).line()));
        assert!(kept.take(&Place::screen_line(SIZE)));
        kept
    }

    #[test]
    fn a_window_left_of_the_main_screen_goes_back_there() {
        let desk = desk();
        let kept = kept(&desk[1], (-2000.0, 100.0), (1280.0, 800.0));
        let (on, place) = kept.open(0, &desk, 28.0, SIZE).unwrap();
        assert_eq!((on.x + place.x, on.y + place.y, place.width, place.height), (-2000.0, 100.0, 1280.0, 800.0));
        // And still there once the monitors have been arranged anew.
        let moved = [desk[0].clone(), monitor("left", 1512.0, 0.0, 2560.0, 1440.0)];
        let (on, place) = kept.open(0, &moved, 28.0, SIZE).unwrap();
        assert_eq!((on.x + place.x, on.y + place.y), (2072.0, 300.0));
    }

    #[test]
    fn a_window_goes_back_to_the_one_of_two_equal_monitors_it_was_on() {
        let mut two = [monitor("same", 2560.0, 0.0, 2560.0, 1440.0), monitor("same", 0.0, 0.0, 2560.0, 1440.0)];
        tell_apart(&mut two);
        assert_eq!((two[0].nth, two[1].nth), (1, 0));
        for on in &two {
            let kept = Kept::parse(&kept(on, (on.x + 140.0, 100.0), (800.0, 600.0)).text());
            assert_eq!(kept.open(0, &two, 28.0, SIZE).unwrap().0, on);
        }
    }

    #[test]
    fn the_one_of_two_equal_monitors_that_is_left_stands_for_the_other() {
        let mut two = [monitor("same", 0.0, 0.0, 2560.0, 1440.0), monitor("same", 2560.0, 0.0, 2560.0, 1440.0)];
        tell_apart(&mut two);
        for on in &two {
            let kept = kept(on, (on.x + 140.0, 100.0), (800.0, 600.0));
            // Whichever was unplugged, the one left is the first of its kind.
            let one = [monitor("same", 0.0, 0.0, 2560.0, 1440.0)];
            let (_, place) = kept.open(0, &one, 28.0, SIZE).unwrap();
            assert_eq!((place.x, place.y), (140.0, 100.0));
        }
    }

    #[test]
    fn another_screen_is_opened_at_its_own_size() {
        let desk = desk();
        let kept = kept(&desk[0], (10.0, 40.0), (600.0, 400.0));
        let at = |kept: &Kept, screen| {
            let (_, p) = kept.open(0, &desk, 28.0, screen).unwrap();
            (p.x, p.y, p.width, p.height)
        };
        assert_eq!(at(&kept, SIZE), (10.0, 40.0, 600.0, 400.0));
        assert_eq!(at(&kept, (1280, 800)), (10.0, 40.0, 640.0, 400.0));
        // Still wholly on its monitor when the new size is the larger.
        assert_eq!(at(&kept, (2560, 1600)), (10.0, 40.0, 1280.0, 800.0));
        // A file that does not say what it was kept under.
        let old = Kept::parse("10 40 600 400 0 built in (1512x982)\n");
        assert_eq!(at(&old, (1280, 800)), (10.0, 40.0, 640.0, 400.0));
    }

    #[test]
    fn a_monitor_that_is_gone_is_passed_over_for_one_used_before() {
        let desk = desk();
        let mut kept = kept(&desk[0], (10.0, 40.0), (800.0, 600.0));
        kept.take(&Place::of(0, &desk[1], (-2000.0, 100.0), (1920.0, 1200.0), Zoom::Double).line());
        kept.take(&Place::screen_line(SIZE));
        assert_eq!(kept.open(0, &desk, 28.0, SIZE).unwrap().0.name, "left");
        let (on, place) = kept.open(0, &desk[..1], 28.0, SIZE).unwrap();
        assert_eq!((on.name.as_str(), place.x, place.width), ("built in", 10.0, 800.0));
        assert_eq!(kept.open(0, &[monitor("projector", 0.0, 0.0, 1920.0, 1080.0)], 28.0, SIZE), None);
    }

    #[test]
    fn a_window_is_never_off_its_monitor() {
        let desk = desk();
        for (corner, size) in [((1400.0, 900.0), (800.0, 600.0)), ((-500.0, -500.0), (4000.0, 3000.0))] {
            let (on, p) = kept(&desk[0], corner, size).open(0, &desk, 28.0, SIZE).unwrap();
            assert!(p.x >= 0.0 && p.y >= 0.0, "{p:?}");
            assert!(p.x + p.width <= on.width && p.y + p.height + 28.0 <= on.height, "{p:?}");
        }
    }

    #[test]
    fn a_window_does_not_open_too_small_to_use() {
        let desk = desk();
        for (corner, size) in [((0.0, 0.0), (1.0, 1.0)), ((1500.0, 970.0), (5.0, 5.0))] {
            let (on, p) = kept(&desk[0], corner, size).open(0, &desk, 28.0, SIZE).unwrap();
            assert_eq!((p.width, p.height), LEAST);
            assert!(p.x + p.width <= on.width && p.y + p.height + 28.0 <= on.height, "{p:?}");
        }
    }

    #[test]
    fn a_monitor_has_one_place_and_only_so_many_are_kept() {
        let mut kept = Kept::default();
        for n in 0..20 {
            let m = monitor(&format!("m{n}"), 0.0, 0.0, 1000.0, 800.0);
            kept.take(&Place::of(0, &m, (0.0, 0.0), (500.0, 400.0), Zoom::Fit).line());
            kept.take(&Place::of(0, &m, (1.0, 1.0), (500.0, 400.0), Zoom::Actual).line());
            kept.take(&Place::screen_line(SIZE));
        }
        kept.take(TOLD);
        assert_eq!((kept.places.len(), kept.places[0].x), (MOST, 1.0));
        assert_eq!(Kept::parse(&kept.text()), kept);
    }

    #[test]
    fn a_line_that_says_nothing_is_not_taken() {
        for line in ["", "1 2 3", "1 2 0 5 0 m", "1 2 NaN 5 0 m", "1 2 3 4 7 m", "1 2 3 4 0 ", "1 2 3 4 0 a\tb"] {
            assert!(!Kept::default().take(line), "{line:?}");
        }
    }

    #[test]
    fn the_file_takes_one_line_at_a_time() {
        let dir = std::env::temp_dir().join(format!("notvm-window-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = file_of(&dir.join("disk.img"));
        write(&file, TOLD).unwrap();
        write(&file, "1 2 300 200 1 a monitor").unwrap();
        assert!(write(&file, "nonsense").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "told\n1 2 300 200 1 a monitor\n");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_window_of_a_machine_keeps_places_of_its_own() {
        let on = Monitor { name: "one".into(), x: 0.0, y: 0.0, width: 1600.0, height: 1000.0, scale: 2.0, nth: 0 };
        let monitors = [on.clone()];
        let mut kept = Kept::default();
        assert!(kept.take(&Place::of(0, &on, (10.0, 20.0), (800.0, 500.0), Zoom::Fit).line()));
        let second = Place::of(1, &on, (300.0, 40.0), (640.0, 400.0), Zoom::Actual).line();
        assert!(second.starts_with("monitor 1 ") && kept.take(&second));
        assert!(kept.take(&Place::screen_line((1280, 800))));
        let again = Kept::parse(&kept.text());
        assert_eq!(again, kept);
        let at = |window| again.open(window, &monitors, 28.0, (1280, 800)).map(|(_, p)| (p.x, p.y));
        assert_eq!((at(0), at(1), at(2)), (Some((10.0, 20.0)), Some((300.0, 40.0)), None));
        // Many places of one window do not push out another's.
        for n in 0..2 * MOST {
            let other = Monitor { name: format!("m{n}"), ..on.clone() };
            kept.take(&Place::of(1, &other, (0.0, 0.0), (640.0, 400.0), Zoom::Fit).line());
        }
        assert_eq!(kept.places.iter().filter(|p| p.window == 1).count(), MOST);
        assert!(kept.open(0, &monitors, 28.0, (1280, 800)).is_some());
        assert!(!kept.take("monitor 0 1 2 3 4 0 x") && !kept.take("monitor 99 1 2 3 4 0 x"));
    }

    #[test]
    fn a_window_with_no_place_kept_goes_to_a_monitor_of_its_own_or_beside_the_first() {
        let monitor = |x| Monitor { name: "m".into(), x, y: 0.0, width: 1600.0, height: 1000.0, scale: 2.0, nth: 0 };
        let two = [monitor(0.0), monitor(1600.0)];
        let first = (1, (1700.0, 100.0), (640.0, 400.0));
        assert_eq!(beside(&two, first, 1, (800.0, 500.0)), (0, (400.0, 250.0), true));
        // One monitor: to the right while there is room, then down and right.
        let one = [monitor(0.0)];
        let first = (0, (100.0, 100.0), (640.0, 400.0));
        assert_eq!(beside(&one, first, 1, (640.0, 400.0)), (0, (740.0, 100.0), false));
        assert_eq!(beside(&one, first, 3, (640.0, 400.0)), (0, (220.0, 220.0), false));
        assert_eq!(beside(&one, first, 1, (1600.0, 1000.0)).1, (0.0, 0.0));
    }
}
