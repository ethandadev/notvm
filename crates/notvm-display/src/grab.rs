//! When the Mac's pointer is held for a guest with a tablet, as a game that looks around by the mouse needs it.
//!
//! Such a game hides the guest's pointer and takes only relative motion, which a tablet does not give. The host cannot
//! be told of this, so it goes by what it sees. A hidden pointer alone says little: video players hide it after a
//! pause and desktops while one types, and both show it again as soon as it moves. So the mouse is held only when
//! all of this is so:
//!
//! - the guest has shown a pointer of its own drawing (a hardware cursor) and now shows none,
//! - the user clicked while it was hidden, or just before it was,
//! - and the Mac's pointer has then moved over the picture, far enough and long enough, with the guest still showing
//!   none.
//!
//! It is let go of when the guest shows a pointer, or its screen goes, and by [`Grab::release`], after which only
//! another click can lead to it being held again.
//!
//! When it was the guest that let go, by showing its pointer, it has a game open, with menus and an inventory that
//! are closed with a key. For a while after that, a pointer it hides needs no click, and much less motion. This ends
//! when the user asks for the mouse back ([`Grab::give_back`]), when the screen goes, and after [`KNOWN`] without
//! the mouse being held. A pointer shown right after the mouse was taken was no game's, and ends it too.

use std::time::{Duration, Instant};

/// A click this long before the pointer was hidden is taken to be what hid it, as a game's "resume" button does.
const CLICK_BEFORE: Duration = Duration::from_secs(1);
/// How long the Mac's pointer has to go on moving: far longer than a guest takes to show its pointer again.
const LONG: Duration = Duration::from_millis(500);
/// A pause this long, and the motion starts over.
const PAUSE: Duration = Duration::from_millis(250);
/// And how far it has to move, in the window's pixels.
const FAR: f64 = 60.0;
/// The same two for a guest known to have a game open. Compositors show a pointer they hid themselves within a few
/// milliseconds of its moving, and programs that hid it mostly within 150, so this leaves those alone; one slower
/// than this gets the Mac's pointer back as soon as it shows its own.
const SOON: Duration = Duration::from_millis(250);
const NEAR: f64 = 20.0;
/// How long a game is remembered after the mouse was last held for it.
const KNOWN: Duration = Duration::from_secs(5 * 60);
/// A guest that shows its pointer this soon after the mouse was taken was only slow to.
const NOT_A_GAME: Duration = Duration::from_secs(1);

/// What the guest shows of a pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pointer {
    Shown,
    Hidden,
    /// Its driver shows nothing at all: the machine is starting, or its screens are off.
    NoScreen,
}

#[derive(Default)]
pub struct Grab {
    /// The guest has shown a pointer.
    seen: bool,
    hidden_since: Option<Instant>,
    clicked: Option<Instant>,
    /// There has been a click that goes with the pointer being hidden.
    armed: bool,
    /// Motion under way: when it began, when it was last heard of, and how far it has come.
    moving: Option<(Instant, Instant, f64)>,
    held: bool,
    taken: Option<Instant>,
    /// When the mouse was last held for a game.
    game: Option<Instant>,
    /// The user has asked for the mouse back from a game.
    given_back: bool,
}

impl Grab {
    pub fn held(&self) -> bool {
        self.held
    }

    /// Whether the user has the mouse back from a game that still hides the guest's pointer.
    pub fn given_back(&self) -> bool {
        self.given_back && self.hidden_since.is_some()
    }

    fn knows_a_game(&self, now: Instant) -> bool {
        self.game.is_some_and(|at| now.duration_since(at) <= KNOWN)
    }

    /// What the guest shows now. True if that lets go of the mouse.
    pub fn guest(&mut self, pointer: Pointer, now: Instant) -> bool {
        let held = self.held;
        match pointer {
            Pointer::Shown => {
                let game = match self.taken.filter(|_| held) {
                    Some(taken) => (now.duration_since(taken) >= NOT_A_GAME).then_some(now),
                    None => self.game,
                };
                *self = Grab { seen: true, clicked: self.clicked, game, ..Grab::default() };
                held
            }
            Pointer::NoScreen => {
                *self = Grab::default();
                held
            }
            Pointer::Hidden => {
                if self.seen && self.hidden_since.is_none() {
                    self.hidden_since = Some(now);
                    self.armed =
                        self.knows_a_game(now) || self.clicked.is_some_and(|at| now.duration_since(at) <= CLICK_BEFORE);
                }
                false
            }
        }
    }

    /// A button of the mouse went down.
    pub fn click(&mut self, now: Instant) {
        self.clicked = Some(now);
        self.armed |= self.hidden_since.is_some();
    }

    /// The Mac's pointer moved this far over the picture. True if the mouse is now to be held.
    pub fn moved(&mut self, distance: f64, now: Instant) -> bool {
        if self.held || !self.armed || distance <= 0.0 {
            return false;
        }
        let (began, far) = match self.moving {
            Some((began, last, far)) if now.duration_since(last) <= PAUSE => (began, far + distance),
            _ => (now, distance),
        };
        self.moving = Some((began, now, far));
        let (long, enough) = if self.knows_a_game(now) { (SOON, NEAR) } else { (LONG, FAR) };
        self.held = now.duration_since(began) >= long && far >= enough;
        if self.held {
            (self.taken, self.given_back) = (Some(now), false);
        }
        self.held
    }

    /// Let go, if held, and forget the click: the user has gone elsewhere, or the machine stands still.
    pub fn release(&mut self, now: Instant) {
        if self.held && self.game.is_some() {
            self.game = Some(now);
        }
        (self.held, self.armed, self.clicked, self.moving) = (false, false, None, None);
    }

    /// The user has asked for the mouse back: the game is forgotten, and only a click leads to it being held again.
    pub fn give_back(&mut self, now: Instant) {
        self.release(now);
        (self.game, self.given_back) = (None, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Run {
        grab: Grab,
        now: Instant,
    }

    impl Run {
        /// A guest that has shown its pointer.
        fn new() -> Run {
            let mut run = Run { grab: Grab::default(), now: Instant::now() };
            run.shows(Pointer::Shown);
            run
        }

        fn wait(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn shows(&mut self, pointer: Pointer) -> bool {
            self.grab.guest(pointer, self.now)
        }

        fn click(&mut self) {
            self.grab.click(self.now);
        }

        /// The Mac's pointer moving steadily for `ms`. True if the mouse was taken.
        fn moves(&mut self, ms: u64) -> bool {
            (0..ms / 20).any(|_| {
                self.wait(20);
                self.grab.moved(8.0, self.now)
            })
        }
    }

    #[test]
    fn a_game_resumed_by_a_click_is_given_the_mouse_once_it_moves() {
        let mut run = Run::new();
        run.click();
        run.wait(50);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(400));
        assert!(run.moves(200));
        assert!(run.grab.held());
        // Its menu: the pointer is back, and the mouse is free.
        assert!(run.shows(Pointer::Shown));
        assert!(!run.grab.held());
    }

    #[test]
    fn a_click_while_the_pointer_is_hidden_counts() {
        let mut run = Run::new();
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
        run.click();
        assert!(run.moves(700));
    }

    #[test]
    fn a_pointer_hidden_without_a_click_is_left_alone() {
        // A video player, or typing: however long the Mac's pointer then moves.
        let mut run = Run::new();
        run.click();
        run.wait(3000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(5000));
    }

    #[test]
    fn a_pointer_that_comes_back_when_moved_is_never_held() {
        let mut run = Run::new();
        run.click();
        run.shows(Pointer::Hidden);
        assert!(!run.moves(300));
        run.shows(Pointer::Shown);
        assert!(!run.moves(2000));
        // And hidden again later, the old click does not count.
        run.wait(2000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
    }

    #[test]
    fn short_and_small_motions_are_not_enough() {
        let mut run = Run::new();
        run.shows(Pointer::Hidden);
        run.click();
        for _ in 0..10 {
            assert!(!run.moves(200), "twitches with pauses between them do not add up");
            run.wait(400);
        }
        for _ in 0..100 {
            run.wait(20);
            assert!(!run.grab.moved(0.1, run.now), "a finger resting on the trackpad");
        }
    }

    #[test]
    fn a_guest_that_never_shows_a_pointer_of_its_own_is_left_alone() {
        // Firmware, an installer, a text console, or a pointer drawn into the picture.
        let mut run = Run { grab: Grab::default(), now: Instant::now() };
        run.shows(Pointer::Hidden);
        run.click();
        assert!(!run.moves(2000));
        // A restart forgets the pointer shown before it.
        let mut run = Run::new();
        run.shows(Pointer::NoScreen);
        run.shows(Pointer::Hidden);
        run.click();
        assert!(!run.moves(2000));
    }

    #[test]
    fn a_screen_that_goes_lets_go() {
        let mut run = Run::new();
        run.shows(Pointer::Hidden);
        run.click();
        assert!(run.moves(700));
        assert!(run.shows(Pointer::NoScreen));
    }

    #[test]
    fn once_let_go_only_another_click_takes_the_mouse_again() {
        let mut run = Run::new();
        run.shows(Pointer::Hidden);
        run.click();
        assert!(run.moves(700));
        run.grab.release(run.now);
        assert!(!run.grab.held());
        assert!(!run.shows(Pointer::Hidden));
        assert!(!run.moves(3000));
        run.click();
        assert!(run.moves(700));
    }

    /// A game that has had the mouse for a while and now shows its menu.
    fn in_a_menu() -> Run {
        let mut run = Run::new();
        run.click();
        run.shows(Pointer::Hidden);
        assert!(run.moves(700));
        run.wait(5000);
        assert!(run.shows(Pointer::Shown));
        run.wait(3000);
        run
    }

    #[test]
    fn a_menu_closed_with_a_key_needs_no_click_and_little_motion() {
        let mut run = in_a_menu();
        run.shows(Pointer::Hidden);
        assert!(!run.moves(200));
        assert!(run.moves(300));
        // And again, for as long as the game goes on.
        run.wait(60_000);
        assert!(run.shows(Pointer::Shown));
        run.shows(Pointer::Hidden);
        assert!(run.moves(300));
    }

    #[test]
    fn a_video_player_after_a_game_cannot_take_the_mouse() {
        // Its pointer comes back once moved, here as late as 200 ms after: far slower than most do.
        let mut run = in_a_menu();
        for _ in 0..20 {
            run.wait(3000);
            run.shows(Pointer::Hidden);
            assert!(!run.moves(200));
            run.shows(Pointer::Shown);
            assert!(!run.moves(1000));
        }
    }

    #[test]
    fn a_pointer_shown_right_after_the_mouse_was_taken_was_no_game() {
        let mut run = in_a_menu();
        run.shows(Pointer::Hidden);
        assert!(run.moves(300));
        run.wait(200);
        assert!(run.shows(Pointer::Shown));
        run.wait(3000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
    }

    #[test]
    fn a_game_is_forgotten_after_five_minutes() {
        let mut run = in_a_menu();
        run.wait(5 * 60 * 1000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
    }

    #[test]
    fn a_game_is_remembered_across_going_elsewhere_but_not_across_a_restart() {
        let mut run = in_a_menu();
        run.grab.release(run.now);
        run.shows(Pointer::Hidden);
        assert!(run.moves(300));
        let mut run = in_a_menu();
        run.shows(Pointer::NoScreen);
        run.shows(Pointer::Shown);
        run.wait(3000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
    }

    #[test]
    fn a_mouse_given_back_takes_a_click_and_the_full_motion_again() {
        let mut run = in_a_menu();
        run.shows(Pointer::Hidden);
        assert!(run.moves(300));
        run.wait(5000);
        run.grab.give_back(run.now);
        assert!(run.grab.given_back());
        assert!(!run.moves(2000));
        run.click();
        assert!(!run.moves(400));
        assert!(run.moves(300));
        assert!(!run.grab.given_back());
        // Nor is the pointer's next hiding taken for the game's.
        run.grab.give_back(run.now);
        run.shows(Pointer::Shown);
        assert!(!run.grab.given_back());
        run.wait(3000);
        run.shows(Pointer::Hidden);
        assert!(!run.moves(2000));
    }
}
