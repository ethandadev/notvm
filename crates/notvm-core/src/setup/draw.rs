//! Drawing the setup screen: a grid of 80 by 30 character cells, blue and grey like the setup programs of old PCs,
//! turned into pixels with the font of [`super::font`]. The look is our own: no name, logo or wording of a firmware
//! maker is in it.

use super::font::{glyph, CELL_H, CELL_W};
use super::{Kind, Mode, Page, Screen};

pub const COLS: usize = 80;
pub const ROWS: usize = 30;

pub const BLUE: u32 = 0x0000aa;
pub const GREY: u32 = 0xaaaaaa;
pub const DARK_GREY: u32 = 0x555555;
pub const WHITE: u32 = 0xffffff;
pub const BLACK: u32 = 0x000000;
pub const CYAN: u32 = 0x00aaaa;
pub const YELLOW: u32 = 0xffff55;
pub const RED: u32 = 0xaa0000;
pub const GREEN: u32 = 0x55ff55;

const H: char = '\u{2500}';
const V: char = '\u{2502}';
const TL: char = '\u{250c}';
const TR: char = '\u{2510}';
const BL: char = '\u{2514}';
const BR: char = '\u{2518}';
const TEE_L: char = '\u{251c}';
const TEE_R: char = '\u{2524}';
const FULL: char = '\u{2588}';
const SHADE: char = '\u{2591}';

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
}

/// The screen as characters.
pub struct Grid {
    cells: Vec<Cell>,
}

impl Grid {
    pub fn new(bg: u32) -> Grid {
        Grid { cells: vec![Cell { ch: ' ', fg: GREY, bg }; COLS * ROWS] }
    }

    pub fn cell(&self, col: usize, row: usize) -> Cell {
        self.cells[row * COLS + col]
    }

    fn put_char(&mut self, col: usize, row: usize, ch: char, fg: u32, bg: u32) {
        if col < COLS && row < ROWS {
            self.cells[row * COLS + col] = Cell { ch, fg, bg };
        }
    }

    /// Write `text` from a place, cut off at the edge of the screen.
    pub fn text(&mut self, col: usize, row: usize, text: &str, fg: u32, bg: u32) {
        for (i, ch) in text.chars().enumerate() {
            self.put_char(col + i, row, ch, fg, bg);
        }
    }

    /// Write `text` in the middle of the columns `from` to `to` (the last one included).
    pub fn centered(&mut self, from: usize, to: usize, row: usize, text: &str, fg: u32, bg: u32) {
        let width = to + 1 - from;
        let len = text.chars().count().min(width);
        self.text(from + (width - len) / 2, row, text, fg, bg);
    }

    pub fn fill(&mut self, col: usize, row: usize, width: usize, height: usize, bg: u32) {
        for r in row..row + height {
            for c in col..col + width {
                self.put_char(c, r, ' ', GREY, bg);
            }
        }
    }

    /// A frame with its corners at the given cells (included).
    pub fn frame(&mut self, left: usize, top: usize, right: usize, bottom: usize, fg: u32, bg: u32) {
        for c in left + 1..right {
            self.put_char(c, top, H, fg, bg);
            self.put_char(c, bottom, H, fg, bg);
        }
        for r in top + 1..bottom {
            self.put_char(left, r, V, fg, bg);
            self.put_char(right, r, V, fg, bg);
        }
        self.put_char(left, top, TL, fg, bg);
        self.put_char(right, top, TR, fg, bg);
        self.put_char(left, bottom, BL, fg, bg);
        self.put_char(right, bottom, BR, fg, bg);
    }

    /// The characters of each row, for tests and for seeing what a page says.
    pub fn lines(&self) -> Vec<String> {
        (0..ROWS).map(|r| (0..COLS).map(|c| self.cell(c, r).ch).collect::<String>().trim_end().to_string()).collect()
    }
}

/// A cell's dots: six columns (the highest bit on the left) in eight rows.
fn dots(ch: char) -> [u8; CELL_H] {
    // A line runs through the third column and the fourth row, where the glyphs have their middle.
    const COLUMN: u8 = 0b001000;
    const ROW: u8 = 0b111111;
    let mut out = [0u8; CELL_H];
    match ch {
        FULL => out = [ROW; CELL_H],
        SHADE => {
            for (i, row) in out.iter_mut().enumerate() {
                *row = if i % 2 == 0 { 0b101010 } else { 0b010101 };
            }
        }
        H | TL | TR | BL | BR | V | TEE_L | TEE_R => {
            let (left, right, up, down) = match ch {
                H => (true, true, false, false),
                V => (false, false, true, true),
                TL => (false, true, false, true),
                TR => (true, false, false, true),
                BL => (false, true, true, false),
                BR => (true, false, true, false),
                TEE_L => (false, true, true, true),
                _ => (true, false, true, true),
            };
            if up {
                out[..=3].iter_mut().for_each(|r| *r |= COLUMN);
            }
            if down {
                out[3..].iter_mut().for_each(|r| *r |= COLUMN);
            }
            if left {
                out[3] |= 0b111000;
            }
            if right {
                out[3] |= 0b001111;
            }
        }
        _ => {
            for (i, row) in glyph(ch).iter().enumerate() {
                out[i] = row << 1;
            }
        }
    }
    out
}

/// The whole number of pixels one dot is, and where the grid's top left corner is, for a picture this size.
pub fn scale_for(width: u32, height: u32) -> (u32, u32, u32) {
    let scale = (width / (COLS * CELL_W) as u32).min(height / (ROWS * CELL_H) as u32).max(1);
    let x = width.saturating_sub(scale * (COLS * CELL_W) as u32) / 2;
    let y = height.saturating_sub(scale * (ROWS * CELL_H) as u32) / 2;
    (scale, x, y)
}

/// Draw `grid` into `out`, one `0x00RRGGBB` word a pixel, `width` by `height`. What the grid does not cover is the
/// colour of the grid's corner.
pub fn render(grid: &Grid, out: &mut [u32], width: u32, height: u32) {
    assert_eq!(out.len(), width as usize * height as usize);
    out.fill(grid.cell(0, 1).bg);
    let (scale, x0, y0) = scale_for(width, height);
    let scale = scale as usize;
    let stride = width as usize;
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = grid.cell(col, row);
            let pattern = dots(cell.ch);
            let left = x0 as usize + col * CELL_W * scale;
            let top = y0 as usize + row * CELL_H * scale;
            for (dy, bits) in pattern.iter().enumerate() {
                for dx in 0..CELL_W {
                    let on = bits & (0b100000 >> dx) != 0;
                    let colour = if on { cell.fg } else { cell.bg };
                    for py in 0..scale {
                        let y = top + dy * scale + py;
                        let base = y * stride + left + dx * scale;
                        if y < height as usize && base + scale <= out.len() {
                            out[base..base + scale].fill(colour);
                        }
                    }
                }
            }
        }
    }
}

impl Screen {
    /// The picture as characters.
    pub fn grid(&self) -> Grid {
        match self.mode() {
            Mode::Splash => self.splash_grid(),
            Mode::NoBoot => self.no_boot_grid(),
            Mode::Setup => self.setup_grid(),
        }
    }

    /// The picture as pixels, `width` by `height`.
    pub fn draw(&self, out: &mut [u32], width: u32, height: u32) {
        render(&self.grid(), out, width, height);
    }

    fn title_bar(&self, grid: &mut Grid, text: &str) {
        grid.fill(0, 0, COLS, 1, GREY);
        grid.centered(0, COLS - 1, 0, text, BLACK, GREY);
    }

    fn splash_grid(&self) -> Grid {
        let mut grid = Grid::new(BLUE);
        // The name in big letters: every dot of the font is a cell.
        let name = "notvm";
        let width = name.chars().count() * 6 - 1;
        let left = (COLS - width) / 2;
        for (i, ch) in name.chars().enumerate() {
            for (r, bits) in glyph(ch).iter().enumerate() {
                for c in 0..5 {
                    if bits & (0b10000 >> c) != 0 {
                        grid.text(left + i * 6 + c, 7 + r, &FULL.to_string(), WHITE, BLUE);
                    }
                }
            }
        }
        grid.centered(0, COLS - 1, 16, "Press F2 or Delete to enter setup", WHITE, BLUE);
        let bar = 40;
        let done = (self.progress() * bar as f64) as usize;
        let left = (COLS - bar) / 2;
        for i in 0..bar {
            grid.text(
                left + i,
                19,
                &(if i < done { FULL } else { SHADE }).to_string(),
                if i < done { CYAN } else { DARK_GREY },
                BLUE,
            );
        }
        let facts = self.facts();
        grid.centered(
            0,
            COLS - 1,
            23,
            &format!(
                "{}   {} processors   {}",
                facts.model,
                self.settings().cpus,
                super::mem_text(self.settings().mem_mb)
            ),
            GREY,
            BLUE,
        );
        grid.centered(0, COLS - 1, 28, &facts.version, DARK_GREY, BLUE);
        grid
    }

    fn no_boot_grid(&self) -> Grid {
        let mut grid = Grid::new(BLUE);
        self.title_bar(&mut grid, "notvm");
        grid.fill(9, 7, 62, 16, RED);
        grid.frame(9, 7, 70, 22, WHITE, RED);
        grid.centered(10, 69, 9, "No bootable device", WHITE, RED);
        let facts = self.facts();
        let disk = match &facts.disk {
            Some(name) => format!("The disk {name} has nothing a machine can start from."),
            None => "No disk is attached to this machine.".to_string(),
        };
        let lines = [
            disk,
            if facts.usb_images == 0 {
                "No USB or CD image is attached.".to_string()
            } else {
                format!("{} USB or CD image(s) attached, none that can be started.", facts.usb_images)
            },
            String::new(),
            "Attach an installer image (--usb-image file.iso) or a disk".to_string(),
            "that has a system on it (--disk file.img), and start again.".to_string(),
        ];
        for (i, line) in lines.iter().enumerate() {
            grid.centered(10, 69, 12 + i, line, WHITE, RED);
        }
        grid.centered(10, 69, 19, "F2 or Delete   Setup        Enter   Start anyway", YELLOW, RED);
        grid
    }

    fn setup_grid(&self) -> Grid {
        let mut grid = Grid::new(BLUE);
        self.title_bar(&mut grid, "notvm Setup Utility");
        // The pages.
        let mut col = 3;
        for page in Page::ALL {
            let title = format!(" {} ", page.title());
            let (fg, bg) = if page == self.page() { (BLACK, GREY) } else { (GREY, BLUE) };
            grid.text(col, 2, &title, fg, bg);
            col += title.len() + 2;
        }
        // The build's own short name only: the commit does not fit beside the page names.
        let build = self.facts().version.split(" (").next().unwrap_or_default().to_string();
        grid.text(COLS - 2 - build.len(), 2, &build, DARK_GREY, BLUE);
        grid.frame(0, 3, COLS - 1, 26, GREY, BLUE);
        // The rows, and the help beside them.
        grid.frame(2, 4, 52, 25, GREY, BLUE);
        grid.text(4, 4, &format!(" {} ", self.page().title()), WHITE, BLUE);
        grid.frame(54, 4, 77, 25, GREY, BLUE);
        grid.text(56, 4, " Item help ", WHITE, BLUE);
        let selectable: Vec<usize> =
            self.rows().iter().enumerate().filter(|(_, r)| r.kind != Kind::Info).map(|(i, _)| i).collect();
        let selected = selectable.get(self.selected()).copied();
        let rows = self.rows();
        // A page with many lines packs them; one with a few spreads them out.
        let step = if rows.len() > 9 { 1 } else { 2 };
        for (i, row) in rows.iter().enumerate() {
            let y = 6 + i * step;
            if y > 23 {
                break;
            }
            let chosen = Some(i) == selected;
            let (label_fg, value_fg, bg) = match (chosen, row.kind) {
                (true, _) => (BLACK, BLACK, CYAN),
                (false, Kind::Edit) => (GREY, YELLOW, BLUE),
                (false, Kind::Action) => (WHITE, WHITE, BLUE),
                (false, Kind::Info) => (GREY, WHITE, BLUE),
            };
            if chosen {
                grid.fill(4, y, 47, 1, CYAN);
            }
            grid.text(5, y, &row.label, label_fg, bg);
            let value: String = row.value.chars().take(22).collect();
            grid.text(5 + 24, y, &value, value_fg, bg);
        }
        // The help, wrapped.
        for (i, line) in wrap(&self.help(), 21).iter().take(16).enumerate() {
            grid.text(56, 6 + i, line, GREY, BLUE);
        }
        // The keys.
        grid.fill(0, 27, COLS, 3, BLUE);
        let keys = [
            ("Left Right", "Select page"),
            ("Up Down", "Select item"),
            ("+ - Enter", "Change value"),
            ("F9", "Defaults"),
            ("F10", "Save and restart"),
            ("Esc", "Exit"),
        ];
        for (i, (key, what)) in keys.iter().enumerate() {
            let col = 2 + (i % 3) * 26;
            let row = 27 + i / 3;
            grid.text(col, row, key, WHITE, BLUE);
            grid.text(col + key.len() + 1, row, what, GREY, BLUE);
        }
        let status = if self.status().is_empty() && self.changed() {
            if self.facts().can_save {
                format!("Changed: F10 keeps them in {} and restarts.", self.facts().kept_in)
            } else {
                "Changed, but there is no disk file to keep them beside.".to_string()
            }
        } else {
            self.status().to_string()
        };
        grid.text(2, 29, &status, YELLOW, BLUE);
        grid
    }
}

/// Break `text` into lines of at most `width` characters, at the spaces.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
