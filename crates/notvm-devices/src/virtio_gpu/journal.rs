//! What a guest's OpenGL contexts hold inside virglrenderer, kept as the commands that would make it again. The
//! renderer cannot be asked for its state, and a suspended machine must get it back: the objects that still exist,
//! and the newest of each thing that has been set. Drawing is not kept; its results are in the resources.

use notvm_core::state::{damaged, Reader, Writer};
use std::collections::{BTreeMap, BTreeSet};

const CREATE_OBJECT: u32 = 1;
const BIND_OBJECT: u32 = 2;
const DESTROY_OBJECT: u32 = 3;
const SET_VIEWPORT: u32 = 4;
const SET_FRAMEBUFFER: u32 = 5;
const SET_VERTEX_BUFFERS: u32 = 6;
const SET_SAMPLER_VIEWS: u32 = 10;
const SET_INDEX_BUFFER: u32 = 11;
const SET_CONSTANT_BUFFER: u32 = 12;
const SET_SCISSOR: u32 = 15;
const BIND_SAMPLER_STATES: u32 = 18;
const BEGIN_QUERY: u32 = 19;
const END_QUERY: u32 = 20;
const SET_UNIFORM_BUFFER: u32 = 27;
const SET_SUB_CTX: u32 = 28;
const CREATE_SUB_CTX: u32 = 29;
const DESTROY_SUB_CTX: u32 = 30;
const BIND_SHADER: u32 = 31;
const SET_SHADER_BUFFERS: u32 = 34;
const SET_SHADER_IMAGES: u32 = 35;
const SET_ATOMIC_BUFFERS: u32 = 40;
const SET_TWEAKS: u32 = 46;

/// Kinds of object that are made over a resource, whose number is their second argument.
const SHADER: u32 = 4;
const SAMPLER_VIEW: u32 = 6;
const QUERY: u32 = 9;
const SURFACE: u32 = 8;
const STREAMOUT_TARGET: u32 = 10;
const MSAA_SURFACE: u32 = 11;

/// The most all the journals together may hold, in words, so that a guest cannot use up the Mac's memory through them.
pub(super) const MOST_WORDS: usize = 64 << 20;

/// What keeping a command costs besides its own words, in words: the entry it is in and the memory's own notes. A
/// guest's shortest command is two words, and each would else take many times that of the Mac's memory.
const ENTRY_WORDS: usize = 32;

/// What keeping the number of an attached resource costs, in words.
const ATTACHED_WORDS: usize = 8;

/// The most sub-contexts a journal may hold. The renderer lets a guest have far fewer, but takes a change to one that
/// does not exist without a word, and an entry costs many times the words of the command that makes it.
const MOST_SUBS: usize = 1024;

/// The most settings a sub-context may hold, and the most objects one of them may name. A driver has a few hundred
/// settings at the most, and names far fewer objects in each. Destroying an object looks through all of them, which a
/// guest must not be able to make as slow as it likes.
const MOST_SETTINGS: usize = 1024;
const MOST_NAMED: usize = 256;

/// Which setting a command replaces: the command, and what else tells settings of its kind apart.
type Key = (u32, u32, u32);

#[derive(Default, Debug, PartialEq)]
struct Object {
    seq: u64,
    /// One command, or for a long shader the several it came in.
    commands: Vec<Vec<u32>>,
    /// Destroyed by the guest, but something set still uses it.
    dead: bool,
}

#[derive(Default, Debug, PartialEq)]
struct Sub {
    objects: BTreeMap<u32, Object>,
    state: BTreeMap<Key, (u64, Vec<u32>)>,
}

/// The resource an object is made over, if it is of a kind that is.
fn resource_of(object: &Object) -> Option<u32> {
    let first = object.commands.first()?;
    let at = match (first[0] >> 8) & 0xff {
        SAMPLER_VIEW | SURFACE | STREAMOUT_TARGET | MSAA_SURFACE => 2,
        QUERY => 4,
        _ => return None,
    };
    Some(first.get(at).copied().unwrap_or(0))
}

/// One OpenGL context of the guest's.
#[derive(Default, Debug, PartialEq)]
pub struct Context {
    pub name: Vec<u8>,
    pub attached: BTreeSet<u32>,
    subs: BTreeMap<u32, Sub>,
    current: u32,
    seq: u64,
    words: usize,
    /// It outgrew what is kept, so it cannot be made again.
    pub lost: bool,
}

/// The setting `command` makes, if it is one that stays.
fn key(command: &[u32]) -> Option<Key> {
    let cmd = command[0] & 0xff;
    let arg = |i: usize| command.get(i).copied().unwrap_or(0);
    Some(match cmd {
        BIND_OBJECT => (cmd, (command[0] >> 8) & 0xff, 0),
        BIND_SHADER => (cmd, arg(2), 0),
        SET_VIEWPORT | SET_SCISSOR | SET_TWEAKS | SET_ATOMIC_BUFFERS => (cmd, arg(1), 0),
        SET_SAMPLER_VIEWS | BIND_SAMPLER_STATES | SET_CONSTANT_BUFFER | SET_UNIFORM_BUFFER | SET_SHADER_BUFFERS
        | SET_SHADER_IMAGES => (cmd, arg(1), arg(2)),
        // Framebuffer, vertex and index buffers, blend colour, stencil, clip, sample mask, stream output and such.
        SET_FRAMEBUFFER | SET_VERTEX_BUFFERS | SET_INDEX_BUFFER | 13 | 14 | 22..=26 | 32 | 33 | 38 => (cmd, 0, 0),
        BEGIN_QUERY => (cmd, arg(1), 0),
        _ => return None,
    })
}

/// Where in `command` the numbers of resources are.
fn resource_slots(command: &[u32]) -> impl Iterator<Item = usize> {
    let (first, step) = match command[0] & 0xff {
        SET_VERTEX_BUFFERS => (3, 3),
        SET_INDEX_BUFFER => (1, usize::MAX),
        SET_UNIFORM_BUFFER => (5, usize::MAX),
        SET_SHADER_BUFFERS => (5, 3),
        SET_SHADER_IMAGES => (7, 5),
        SET_ATOMIC_BUFFERS => (4, 3),
        _ => (usize::MAX, usize::MAX),
    };
    let length = command.len();
    std::iter::successors(Some(first), move |&at| at.checked_add(step)).take_while(move |&at| at < length)
}

/// Where in `command` the numbers of objects are.
fn object_slots(command: &[u32]) -> std::ops::Range<usize> {
    let length = command.len();
    let range = match command[0] & 0xff {
        BIND_OBJECT | BIND_SHADER => 1..2,
        SET_FRAMEBUFFER => 2..length,
        SET_SAMPLER_VIEWS | BIND_SAMPLER_STATES => 3..length,
        // Stream output targets, and the query a condition or a measurement is about.
        25 => 2..length,
        BEGIN_QUERY | 26 => 1..2,
        _ => 0..0,
    };
    range.start.min(length)..range.end.min(length)
}

impl Context {
    pub fn new(name: &[u8]) -> Context {
        Context { name: name.to_vec(), ..Context::default() }
    }

    /// What this context keeps, in words. `room` below is the most it may, given what the others keep.
    pub fn held(&self) -> usize {
        self.words + self.attached.len() * ATTACHED_WORDS
    }

    /// Note that `resource` is attached to this context.
    pub fn attach(&mut self, resource: u32, room: usize) {
        if !self.lost && self.attached.insert(resource) && self.held() > room {
            self.lose();
        }
    }

    /// Stop keeping this context: it cannot be made again.
    fn lose(&mut self) {
        self.lost = true;
        self.subs.clear();
        self.attached.clear();
        self.words = 0;
    }

    /// Take note of what a command stream the guest submitted leaves behind.
    pub fn record(&mut self, stream: &[u32], room: usize) {
        let mut at = 0;
        while at < stream.len() && !self.lost {
            let length = 1 + (stream[at] >> 16) as usize;
            let Some(command) = stream.get(at..at + length) else { break };
            self.note(command);
            if self.held() > room || self.subs.len() > MOST_SUBS {
                self.lose();
            }
            at += length;
        }
    }

    fn note(&mut self, command: &[u32]) {
        let (cmd, kind) = (command[0] & 0xff, (command[0] >> 8) & 0xff);
        let arg = command.get(1).copied().unwrap_or(0);
        self.seq += 1;
        match cmd {
            SET_SUB_CTX => self.current = arg,
            CREATE_SUB_CTX => {
                self.subs.entry(arg).or_default();
            }
            DESTROY_SUB_CTX => {
                self.words -= self.subs.remove(&arg).map_or(0, |sub| size(&sub));
            }
            CREATE_OBJECT => {
                // A long shader comes in several commands; all but the first say where in it they go.
                let continues = kind == SHADER && command.get(3).is_some_and(|&offset| offset & 1 << 31 != 0);
                let object = self.subs.entry(self.current).or_default().objects.entry(arg).or_default();
                if !continues {
                    self.words -= cost_of(&object.commands);
                    *object = Object { seq: self.seq, ..Object::default() };
                }
                let object = self.subs.entry(self.current).or_default().objects.entry(arg).or_default();
                object.commands.push(command.to_vec());
                self.words += cost(command);
            }
            DESTROY_OBJECT => {
                let sub = self.subs.entry(self.current).or_default();
                if let Some(object) = sub.objects.get_mut(&arg) {
                    if sub.state.values().any(|(_, c)| c[object_slots(c)].contains(&arg)) {
                        object.dead = true;
                    } else {
                        self.words -= cost_of(&object.commands);
                        sub.objects.remove(&arg);
                    }
                }
            }
            END_QUERY => {
                let sub = self.subs.entry(self.current).or_default();
                if let Some((_, old)) = sub.state.remove(&(BEGIN_QUERY, arg, 0)) {
                    self.words -= cost(&old);
                    self.words -= sweep(sub, &old);
                }
            }
            _ => {
                let Some(key) = key(command) else { return };
                let sub = self.subs.entry(self.current).or_default();
                let full = !sub.state.contains_key(&key) && sub.state.len() >= MOST_SETTINGS;
                if full || object_slots(command).len() > MOST_NAMED {
                    self.lose();
                    return;
                }
                let old = sub.state.insert(key, (self.seq, command.to_vec()));
                self.words += cost(command);
                if let Some((_, old)) = old {
                    self.words -= cost(&old);
                    self.words -= sweep(sub, &old);
                }
            }
        }
    }

    /// The guest has freed `resource`, and may use its number again for something else.
    pub fn forget(&mut self, resource: u32) {
        self.attached.remove(&resource);
        for sub in self.subs.values_mut() {
            sub.objects.retain(|_, o| {
                let keep = resource_of(o) != Some(resource);
                self.words -= if keep { 0 } else { cost_of(&o.commands) };
                keep
            });
            for (_, command) in sub.state.values_mut() {
                for at in resource_slots(command).collect::<Vec<_>>() {
                    if command[at] == resource {
                        command[at] = 0;
                    }
                }
            }
        }
    }

    /// The commands that bring a new context to where this one is, one by one. Whatever refers to a resource that
    /// `exists` does not know is left out or unset, as the renderer refuses the whole context otherwise.
    pub fn replay(&self, exists: impl Fn(u32) -> bool) -> Vec<Vec<u32>> {
        let header = |cmd: u32, id: u32| vec![cmd | 1 << 16, id];
        let mut commands = Vec::new();
        for &id in self.subs.keys().filter(|&&id| id != 0) {
            commands.push(header(CREATE_SUB_CTX, id));
        }
        for (&id, sub) in &self.subs {
            commands.push(header(SET_SUB_CTX, id));
            let mut objects: Vec<(&u32, &Object)> = sub.objects.iter().collect();
            objects.sort_by_key(|(_, o)| o.seq);
            let mut made = BTreeSet::new();
            for (&handle, object) in &objects {
                if object.commands.is_empty() || resource_of(object).is_some_and(|r| !exists(r)) {
                    continue;
                }
                made.insert(handle);
                commands.extend(object.commands.iter().cloned());
            }
            let mut state: Vec<&(u64, Vec<u32>)> = sub.state.values().collect();
            state.sort_by_key(|(seq, _)| *seq);
            for (_, command) in state {
                let mut command = command.clone();
                for at in resource_slots(&command).collect::<Vec<_>>() {
                    if command[at] != 0 && !exists(command[at]) {
                        command[at] = 0;
                    }
                }
                let slots = object_slots(&command);
                for word in &mut command[slots] {
                    if !made.contains(word) {
                        *word = 0;
                    }
                }
                commands.push(command);
            }
            for (&handle, _) in objects.iter().filter(|(h, o)| o.dead && made.contains(h)) {
                commands.push(header(DESTROY_OBJECT, handle));
            }
        }
        commands.push(header(SET_SUB_CTX, self.current));
        commands
    }

    pub fn save(&self, w: &mut Writer) {
        w.bytes(&self.name);
        w.u32(self.attached.len() as u32);
        self.attached.iter().for_each(|&r| w.u32(r));
        w.u32(self.current);
        w.u64(self.seq);
        w.u32(self.subs.len() as u32);
        let words = |w: &mut Writer, c: &[u32]| {
            w.u32(c.len() as u32);
            c.iter().for_each(|&v| w.u32(v));
        };
        for (&id, sub) in &self.subs {
            w.u32(id);
            w.u32(sub.objects.len() as u32);
            for (&handle, object) in &sub.objects {
                w.u32(handle);
                w.u64(object.seq);
                w.bool(object.dead);
                w.u32(object.commands.len() as u32);
                object.commands.iter().for_each(|c| words(w, c));
            }
            w.u32(sub.state.len() as u32);
            for (&(a, b, c), (seq, command)) in &sub.state {
                [a, b, c].iter().for_each(|&v| w.u32(v));
                w.u64(*seq);
                words(w, command);
            }
        }
    }

    pub fn restore(r: &mut Reader) -> Result<Context, String> {
        let mut context = Context::new(r.bytes()?);
        for _ in 0..r.u32()? {
            context.attached.insert(r.u32()?);
        }
        context.current = r.u32()?;
        context.seq = r.u64()?;
        let words = |r: &mut Reader| {
            let n = r.u32()?;
            let command = (0..n).map(|_| r.u32()).collect::<Result<Vec<_>, _>>()?;
            if command.is_empty() {
                return Err(damaged());
            }
            Ok(command)
        };
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let mut sub = Sub::default();
            for _ in 0..r.u32()? {
                let (handle, seq, dead) = (r.u32()?, r.u64()?, r.bool()?);
                let commands = (0..r.u32()?).map(|_| words(r)).collect::<Result<_, _>>()?;
                sub.objects.insert(handle, Object { seq, commands, dead });
            }
            for _ in 0..r.u32()? {
                let key = (r.u32()?, r.u32()?, r.u32()?);
                let seq = r.u64()?;
                sub.state.insert(key, (seq, words(r)?));
            }
            context.words += size(&sub);
            context.subs.insert(id, sub);
        }
        Ok(context)
    }
}

/// Forget the destroyed objects that `old` was the last setting to use; returns the words they cost.
fn sweep(sub: &mut Sub, old: &[u32]) -> usize {
    let dead = |handle: &u32| sub.objects.get(handle).is_some_and(|o| o.dead);
    let mut gone: BTreeSet<u32> = old[object_slots(old)].iter().copied().filter(dead).collect();
    if gone.is_empty() {
        return 0;
    }
    for (_, command) in sub.state.values() {
        command[object_slots(command)].iter().for_each(|handle| {
            gone.remove(handle);
        });
    }
    gone.iter().filter_map(|handle| sub.objects.remove(handle)).map(|o| cost_of(&o.commands)).sum()
}

/// What keeping a command costs, in words.
fn cost(command: &[u32]) -> usize {
    command.len() + ENTRY_WORDS
}

fn cost_of(commands: &[Vec<u32>]) -> usize {
    commands.iter().map(|c| cost(c)).sum()
}

/// What a sub-context's entry costs, in words.
fn size(sub: &Sub) -> usize {
    let objects: usize = sub.objects.values().map(|o| cost_of(&o.commands)).sum();
    objects + sub.state.values().map(|(_, c)| cost(c)).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(cmd: u32, kind: u32, args: &[u32]) -> Vec<u32> {
        let mut c = vec![cmd | kind << 8 | (args.len() as u32) << 16];
        c.extend_from_slice(args);
        c
    }

    fn made(context: &Context, exists: impl Fn(u32) -> bool) -> Vec<(u32, Vec<u32>)> {
        context.replay(exists).into_iter().map(|c| (c[0] & 0xff, c[1..].to_vec())).collect()
    }

    #[test]
    fn only_what_is_still_there_is_made_again() {
        let mut context = Context::new(b"kwin");
        let stream: Vec<u32> = [
            command(CREATE_OBJECT, 1, &[10, 7]),
            command(CREATE_OBJECT, SURFACE, &[11, 5, 0]),
            command(CREATE_OBJECT, 1, &[12, 9]),
            command(SET_FRAMEBUFFER, 0, &[1, 0, 11]),
            command(8, 0, &[0, 3, 4]), // a draw
            command(SET_VIEWPORT, 0, &[0, 1]),
            command(SET_VIEWPORT, 0, &[0, 2]),
            command(DESTROY_OBJECT, 1, &[12]),
            // Destroyed while the framebuffer still shows into it.
            command(DESTROY_OBJECT, SURFACE, &[11]),
        ]
        .concat();
        context.record(&stream, MOST_WORDS);
        assert_eq!(
            made(&context, |r| r == 5),
            [
                (SET_SUB_CTX, vec![0]),
                (CREATE_OBJECT, vec![10, 7]),
                (CREATE_OBJECT, vec![11, 5, 0]),
                (SET_FRAMEBUFFER, vec![1, 0, 11]),
                (SET_VIEWPORT, vec![0, 2]),
                (DESTROY_OBJECT, vec![11]),
                (SET_SUB_CTX, vec![0]),
            ]
        );
        // Without its resource the surface cannot be made, and the framebuffer does without.
        assert_eq!(made(&context, |_| false)[2], (SET_FRAMEBUFFER, vec![1, 0, 0]));
        // A freed resource takes what was made over it along.
        context.forget(5);
        assert!(!made(&context, |_| true).iter().any(|(_, args)| args.first() == Some(&11)));
        // Once nothing shows into it, it is forgotten.
        context.record(&command(SET_FRAMEBUFFER, 0, &[0, 0]), MOST_WORDS);
        assert!(!made(&context, |_| true).iter().any(|(_, args)| args.first() == Some(&11)));
    }

    #[test]
    fn sub_contexts_long_shaders_and_a_save() {
        let mut context = Context::new(b"x");
        context.record(
            &[
                command(CREATE_SUB_CTX, 0, &[2]),
                command(SET_SUB_CTX, 0, &[2]),
                command(CREATE_OBJECT, SHADER, &[3, 0, 100]),
                command(CREATE_OBJECT, SHADER, &[3, 0, 1 << 31 | 50]),
                command(SET_VERTEX_BUFFERS, 0, &[16, 0, 8, 16, 0, 9]),
            ]
            .concat(),
            MOST_WORDS,
        );
        let replayed = made(&context, |r| r == 8);
        assert_eq!(replayed.iter().filter(|(c, _)| *c == CREATE_OBJECT).count(), 2);
        assert!(replayed.contains(&(SET_VERTEX_BUFFERS, vec![16, 0, 8, 16, 0, 0])));
        let mut w = Writer::default();
        context.save(&mut w);
        let back = Context::restore(&mut Reader::new(&w.0)).unwrap();
        assert_eq!(back, context);
    }

    /// The renderer takes a change to a sub-context there is none of, so the guest can name any number of them.
    #[test]
    fn sub_contexts_without_end_are_not_kept() {
        let mut context = Context::new(b"x");
        for id in 0..MOST_SUBS as u32 {
            context.record(&[command(SET_SUB_CTX, 0, &[id]), command(SET_TWEAKS, 0, &[0, 1])].concat(), MOST_WORDS);
        }
        assert!(!context.lost);
        context.record(&command(CREATE_SUB_CTX, 0, &[u32::MAX]), MOST_WORDS);
        assert!(context.lost && context.subs.is_empty());
    }

    #[test]
    fn a_context_is_held_to_the_room_the_others_leave_it() {
        let mut context = Context::new(b"x");
        let object = |handle| command(CREATE_OBJECT, 1, &[handle]);
        let room = 10 * (ENTRY_WORDS + 2);
        (0..10).for_each(|handle| context.record(&object(handle), room));
        assert!(!context.lost);
        assert_eq!(context.held(), room);
        context.record(&object(10), room);
        assert!(context.lost && context.held() == 0);

        let mut context = Context::new(b"x");
        (0..10).for_each(|resource| context.attach(resource, 10 * ATTACHED_WORDS));
        assert!(!context.lost);
        context.attach(10, 10 * ATTACHED_WORDS);
        assert!(context.lost && context.attached.is_empty());
    }

    #[test]
    fn a_destroyed_query_goes_when_its_measurement_ends() {
        let mut context = Context::new(b"x");
        context.record(
            &[
                command(CREATE_OBJECT, QUERY, &[7, 0, 0, 5]),
                command(BEGIN_QUERY, 0, &[7]),
                command(DESTROY_OBJECT, QUERY, &[7]),
                command(END_QUERY, 0, &[7]),
            ]
            .concat(),
            MOST_WORDS,
        );
        assert_eq!(context.held(), 0);
    }

    #[test]
    fn settings_without_end_are_not_kept() {
        let mut context = Context::new(b"x");
        let viewport = |slot| command(SET_VIEWPORT, 0, &[slot]);
        (0..MOST_SETTINGS as u32).for_each(|slot| context.record(&viewport(slot), MOST_WORDS));
        context.record(&viewport(0), MOST_WORDS);
        assert!(!context.lost);
        context.record(&viewport(u32::MAX), MOST_WORDS);
        assert!(context.lost);

        let mut context = Context::new(b"x");
        context.record(&command(SET_FRAMEBUFFER, 0, &[0; MOST_NAMED + 2]), MOST_WORDS);
        assert!(context.lost);
    }

    #[test]
    fn survives_anything_the_guest_submits() {
        use crate::fuzz::Rng;
        for seed in crate::fuzz::seeds("virtio-gpu journal", 5000) {
            let mut rng = Rng::new(seed);
            let mut context = Context::new(b"f");
            let mut stream = Vec::new();
            for _ in 0..64 {
                let args: Vec<u32> = (0..rng.below(8)).map(|_| rng.below(6) as u32).collect();
                let mut c = command(rng.below(48) as u32, rng.below(12) as u32, &args);
                // Now and then a length that runs off the end.
                if rng.below(20) == 0 {
                    c[0] |= 0xffff << 16;
                }
                stream.extend(c);
            }
            context.record(&stream, MOST_WORDS);
            context.replay(|r| r % 2 == 0);
        }
    }
}
