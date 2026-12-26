//! SPIR-V's structured control flow into Metal's.
//!
//! Every block is written once, so the text grows with the module and the walk ends. A loop is a
//! `for` around its body, which is a `do` that runs once: `break` there goes on to the continue
//! construct. A switch is a `do` that runs once around one `if` a case, so that a case falls
//! through by naming the next. A branch further out than the nearest `do` or `for` puts the block
//! it is for into `go` and breaks, level by level, until it is there.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use crate::emit::{Body, Writer};
use crate::parse::{Block, Function, Type};
use crate::Error;

enum Scope {
    /// The body of a loop.
    Loop {
        merge: u32,
        next: u32,
    },
    Continue {
        merge: u32,
    },
    /// A switch, the number of each case's block, and the variable that holds the one to run.
    Switch {
        merge: u32,
        cases: HashMap<u32, u32>,
        which: String,
    },
}

impl Scope {
    /// The block that a plain `break` reaches.
    fn breaks_to(&self) -> u32 {
        match *self {
            Self::Loop { next, .. } => next,
            Self::Continue { merge } | Self::Switch { merge, .. } => merge,
        }
    }

    fn reaches(&self, target: u32) -> bool {
        match *self {
            Self::Loop { merge, next } => target == merge || target == next,
            Self::Continue { merge } | Self::Switch { merge, .. } => target == merge,
        }
    }
}

struct Walk<'f, 'a, 'w, 'm> {
    writer: &'w mut Writer<'m, 'a>,
    function: &'f Function<'a>,
    body: &'w mut Body,
    /// For each edge, what its target's phis take from it.
    phis: HashMap<(u32, u32), Vec<(u32, u32)>>,
    written: HashSet<u32>,
    scopes: Vec<Scope>,
    /// How many branches went further out than the nearest scope.
    far: usize,
    /// How much looking for fall-through may still be done.
    budget: usize,
}

fn missing(what: &'static str) -> Error {
    Error::Malformed { word: 0, what }
}

/// The blocks that a block's end may go to.
fn successors(block: &Block<'_>) -> Vec<u32> {
    let args = block.end.args;
    match block.end.op {
        249 => args.first().copied().into_iter().collect(),
        250 => args.iter().skip(1).take(2).copied().collect(),
        251 => args.iter().skip(1).step_by(2).copied().collect(),
        _ => Vec::new(),
    }
}

/// Writes the whole of a function's body.
pub(crate) fn write<'a>(writer: &mut Writer<'_, 'a>, function: &Function<'a>, body: &mut Body) -> Result<(), Error> {
    let mut phis: HashMap<(u32, u32), Vec<(u32, u32)>> = HashMap::new();
    for block in &function.blocks {
        for inst in block.body.iter().filter(|i| i.op == 245) {
            let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
            writer.declare(body, ty, &format!("v{id}"))?;
            for pair in inst.rest(2)?.as_chunks::<2>().0 {
                phis.entry((pair[1], block.label)).or_default().push((id, pair[0]));
            }
        }
    }
    let first = function.blocks.first().ok_or(missing("a function with no body"))?.label;
    let budget = function.blocks.len() * 16 + 64;
    let mut walk = Walk { writer, function, body, phis, written: HashSet::new(), scopes: Vec::new(), far: 0, budget };
    walk.chain(first, None, 0)
}

impl<'f, 'a> Walk<'f, 'a, '_, '_> {
    fn block(&self, label: u32) -> Result<&'f Block<'a>, Error> {
        let at = *self.function.index.get(&label).ok_or(missing("a branch to no block of this function"))?;
        Ok(&self.function.blocks[at])
    }

    fn line(&mut self, line: impl AsRef<str>) {
        self.body.line(line);
    }

    /// The assignments that the edge from `from` to `to` makes, all at once.
    fn copies(&mut self, from: u32, to: u32) -> Result<(), Error> {
        let Some(list) = self.phis.get(&(from, to)) else { return Ok(()) };
        let list = list.clone();
        if let [(phi, value)] = list[..] {
            let value = self.writer.value(self.body, value)?;
            self.line(format!("v{phi} = {value};"));
            return Ok(());
        }
        let mut reads = String::from("{ ");
        let mut writes = String::new();
        for (i, &(phi, value)) in list.iter().enumerate() {
            let ty = self.writer.type_of(self.body, phi)?;
            let ty = self.writer.types.name(self.writer.m, ty)?;
            let value = self.writer.value(self.body, value)?;
            let _ = write!(reads, "{ty} t{i} = {value}; ");
            let _ = write!(writes, "v{phi} = t{i}; ");
        }
        self.line(format!("{reads}{writes}}}"));
        Ok(())
    }

    /// Whether a branch to `target` leaves the construct that `stop` ends.
    fn leaves(&self, target: u32, stop: Option<u32>) -> bool {
        if stop == Some(target) || self.scopes.iter().any(|s| s.reaches(target)) {
            return true;
        }
        matches!(self.scopes.last(), Some(Scope::Switch { cases, .. }) if cases.contains_key(&target))
    }

    /// Takes the edge from `from` to `target`. Gives the block to go on with, when it is one of the
    /// construct that is being written.
    fn take(&mut self, from: u32, target: u32, stop: Option<u32>) -> Result<Option<u32>, Error> {
        self.copies(from, target)?;
        if stop == Some(target) {
            return Ok(None);
        }
        if let Some(Scope::Switch { cases, which, .. }) = self.scopes.last() {
            if let Some(&case) = cases.get(&target) {
                let line = format!("{which} = {case}u;");
                self.line(line);
                return Ok(None);
            }
        }
        if let Some(innermost) = self.scopes.last() {
            if innermost.breaks_to() == target {
                self.line("break;");
                return Ok(None);
            }
        }
        if self.scopes.iter().any(|s| s.reaches(target)) {
            self.far += 1;
            self.line(format!("go = {target}u; break;"));
            return Ok(None);
        }
        Ok(Some(target))
    }

    /// Writes blocks from `label` until the construct ends.
    fn chain(&mut self, mut label: u32, stop: Option<u32>, depth: usize) -> Result<(), Error> {
        if depth > crate::MAX_DEPTH {
            return Err(Error::Limit("control flow that nests"));
        }
        loop {
            let block = self.block(label)?;
            if !self.written.insert(label) {
                return Err(missing("a block reached from two constructs"));
            }
            let next = match block.merge {
                Some(merge) if merge.op == 246 => self.loop_at(block, merge.arg(0)?, merge.arg(1)?, stop, depth)?,
                merge => {
                    self.instructions(block)?;
                    self.end(block, merge.map(|m| m.arg(0)).transpose()?, stop, depth)?
                }
            };
            match next {
                Some(next) => label = next,
                None => return Ok(()),
            }
        }
    }

    fn instructions(&mut self, block: &'f Block<'a>) -> Result<(), Error> {
        for inst in block.body.iter().filter(|i| i.op != 245) {
            self.writer.instruction(self.body, inst)?;
        }
        Ok(())
    }

    /// After a construct with the merge block `merge`: the block to go on with.
    fn after(&mut self, merge: u32, stop: Option<u32>) -> Option<u32> {
        (!self.leaves(merge, stop)).then_some(merge)
    }

    /// Passes on a branch that goes further out than the construct just closed.
    fn pass_on(&mut self) {
        if let Some(outer) = self.scopes.last() {
            let here = outer.breaks_to();
            self.line(format!("if (go != 0u) {{ if (go == {here}u) go = 0u; break; }}"));
        }
    }

    fn loop_at(
        &mut self,
        header: &'f Block<'a>,
        merge: u32,
        next: u32,
        stop: Option<u32>,
        depth: usize,
    ) -> Result<Option<u32>, Error> {
        if !matches!(header.end.op, 249 | 250) {
            return Err(missing("a loop header that does not branch"));
        }
        let far = self.far;
        self.line("for (;;) {");
        self.instructions(header)?;
        self.line("do {");
        self.scopes.push(Scope::Loop { merge, next });
        if let Some(body) = self.end(header, None, None, depth)? {
            self.chain(body, None, depth + 1)?;
        }
        self.scopes.pop();
        self.line("} while (false);");
        if self.far > far {
            self.line("if (go != 0u) break;");
        }
        if next != header.label {
            self.scopes.push(Scope::Continue { merge });
            self.chain(next, Some(header.label), depth + 1)?;
            self.scopes.pop();
        }
        self.line("}");
        if self.far > far {
            self.line(format!("if (go == {merge}u) go = 0u;"));
            self.pass_on();
        }
        Ok(self.after(merge, stop))
    }

    /// The end of a block. `merge` is that of its `OpSelectionMerge`.
    fn end(
        &mut self,
        block: &'f Block<'a>,
        merge: Option<u32>,
        stop: Option<u32>,
        depth: usize,
    ) -> Result<Option<u32>, Error> {
        let inst = block.end;
        let from = block.label;
        match inst.op {
            249 => self.take(from, inst.arg(0)?, stop),
            250 => {
                let condition = inst.arg(0)?;
                let condition = self.writer.value(self.body, condition)?;
                let (yes, no) = (inst.arg(1)?, inst.arg(2)?);
                if yes == no {
                    return self.take(from, yes, stop);
                }
                if let Some(merge) = merge {
                    self.line(format!("if ({condition}) {{"));
                    self.arm(from, yes, merge, depth)?;
                    self.line("} else {");
                    self.arm(from, no, merge, depth)?;
                    self.line("}");
                    return Ok(self.after(merge, stop));
                }
                // A conditional break or continue: one way leaves, the other goes on.
                let (leaves_yes, leaves_no) = (self.leaves(yes, stop), self.leaves(no, stop));
                if !leaves_yes && !leaves_no {
                    return Err(missing("a conditional branch with no merge block"));
                }
                if leaves_yes && !leaves_no && stop != Some(yes) {
                    self.line(format!("if ({condition}) {{"));
                    self.take(from, yes, stop)?;
                    self.line("}");
                    return self.take(from, no, stop);
                }
                if leaves_no && !leaves_yes && stop != Some(no) {
                    self.line(format!("if (!{condition}) {{"));
                    self.take(from, no, stop)?;
                    self.line("}");
                    return self.take(from, yes, stop);
                }
                self.line(format!("if ({condition}) {{"));
                if let Some(next) = self.take(from, yes, stop)? {
                    self.chain(next, stop, depth + 1)?;
                }
                self.line("} else {");
                if let Some(next) = self.take(from, no, stop)? {
                    self.chain(next, stop, depth + 1)?;
                }
                self.line("}");
                Ok(None)
            }
            251 => {
                let merge = merge.ok_or(missing("a switch with no merge block"))?;
                self.switch(block, merge, stop, depth)
            }
            252 | 4416 => {
                if !self.writer.fragment {
                    return Err(inst.bad("a kill outside a fragment shader"));
                }
                self.line("discard_fragment();");
                self.line("g.killed = true;");
                let give_up = self.body.give_up;
                self.line(give_up);
                Ok(None)
            }
            253 | 255 => {
                let give_up = self.body.give_up;
                self.line(give_up);
                Ok(None)
            }
            254 => {
                let value = self.writer.value(self.body, inst.arg(0)?)?;
                self.line(format!("return {value};"));
                Ok(None)
            }
            _ => Err(inst.bad("a block that does not end")),
        }
    }

    /// One side of an `if`.
    fn arm(&mut self, from: u32, target: u32, merge: u32, depth: usize) -> Result<(), Error> {
        if let Some(next) = self.take(from, target, Some(merge))? {
            self.chain(next, Some(merge), depth + 1)?;
        }
        Ok(())
    }

    /// The order to write a switch's cases in: one that falls into another comes before it.
    fn order(&mut self, targets: &[u32], merge: u32) -> Result<Vec<u32>, Error> {
        let places: HashMap<u32, usize> = targets.iter().enumerate().map(|(i, &t)| (t, i)).collect();
        let mut into: Vec<Option<usize>> = vec![None; targets.len()];
        let mut seen = HashSet::new();
        for (i, &target) in targets.iter().enumerate() {
            if self.leaves(target, None) {
                continue;
            }
            let mut stack = vec![target];
            while let Some(label) = stack.pop() {
                if !seen.insert(label) {
                    continue;
                }
                self.budget = self.budget.checked_sub(1).ok_or(Error::Limit("switches in switches"))?;
                for next in successors(self.block(label)?) {
                    match places.get(&next) {
                        Some(&other) if other != i => into[i] = Some(other),
                        Some(_) => {}
                        None if next != merge && !self.leaves(next, None) => stack.push(next),
                        None => {}
                    }
                }
            }
        }
        let mut fallen = vec![false; targets.len()];
        for &other in into.iter().flatten() {
            fallen[other] = true;
        }
        let mut order = Vec::with_capacity(targets.len());
        let mut done = vec![false; targets.len()];
        for (start, &falls) in fallen.iter().enumerate() {
            let mut at = (!falls).then_some(start);
            while let Some(i) = at.filter(|&i| !done[i]) {
                done[i] = true;
                order.push(targets[i]);
                at = into[i];
            }
        }
        if order.len() != targets.len() {
            return Err(missing("switch cases that fall into each other"));
        }
        Ok(order)
    }

    fn switch(
        &mut self,
        block: &'f Block<'a>,
        merge: u32,
        stop: Option<u32>,
        depth: usize,
    ) -> Result<Option<u32>, Error> {
        let inst = block.end;
        let selector = inst.arg(0)?;
        let ty = self.writer.type_of(self.body, selector)?;
        if !matches!(self.writer.m.ty(ty)?, Type::Int { .. }) {
            return Err(inst.bad("a switch on no integer"));
        }
        let selector = self.writer.value(self.body, selector)?;
        let default = inst.arg(1)?;

        // The literals of each target, the targets in the order they first stand in.
        let mut targets = Vec::new();
        let mut literals: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut taken = HashSet::new();
        for pair in inst.rest(2)?.as_chunks::<2>().0 {
            if !taken.insert(pair[0]) {
                return Err(inst.bad("a case twice"));
            }
            let list = literals.entry(pair[1]).or_default();
            if list.is_empty() {
                targets.push(pair[1]);
            }
            list.push(pair[0]);
        }
        if !literals.contains_key(&default) {
            targets.push(default);
        }
        let inside: Vec<u32> = targets.iter().copied().filter(|&t| t != merge).collect();
        let order = self.order(&inside, merge)?;
        let numbers: HashMap<u32, u32> = order.iter().enumerate().map(|(i, &t)| (t, i as u32 + 1)).collect();

        let which = format!("w{}", block.label);
        let _ = writeln!(self.body.declarations, "    uint {which} = 0u;");
        self.line(format!("{which} = {}u;", numbers.get(&default).copied().unwrap_or(0)));
        self.line(format!("switch (uint({selector})) {{"));
        for &target in &targets {
            if let Some(list) = literals.get(&target) {
                for literal in list {
                    self.line(format!("case {literal}u:"));
                }
            }
            if target == default {
                self.line("default:");
            }
            self.line(format!("{which} = {}u;", numbers.get(&target).copied().unwrap_or(0)));
            self.copies(block.label, target)?;
            self.line("break;");
        }
        if !targets.contains(&default) {
            self.line("default: break;");
        }
        self.line("}");

        let far = self.far;
        self.line("do {");
        self.scopes.push(Scope::Switch { merge, cases: numbers, which: which.clone() });
        for (i, &target) in order.iter().enumerate() {
            self.line(format!("if ({which} == {}u) {{", i + 1));
            // A case that is itself a way out, such as a `continue`; its phis are already assigned.
            let outer = self.scopes[..self.scopes.len() - 1].iter().any(|s| s.reaches(target));
            if outer {
                self.far += 1;
                self.line(format!("go = {target}u; break;"));
            } else {
                self.chain(target, Some(merge), depth + 1)?;
            }
            self.line("}");
        }
        self.scopes.pop();
        self.line("} while (false);");
        if self.far > far {
            self.pass_on();
        }
        Ok(self.after(merge, stop))
    }
}
