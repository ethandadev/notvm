//! SPIR-V's words into the module's parts. Nothing is trusted: every id is checked where it is
//! defined, and every read of an operand can fail.

use std::collections::{HashMap, HashSet};

use crate::names::{capability_name, op_name};
use crate::Error;

pub(crate) const MAGIC: u32 = 0x0723_0203;

/// A decoration and its operands.
type Decoration<'a> = (u32, &'a [u32]);

/// One instruction: its opcode, the word it starts at and its operands.
#[derive(Clone, Copy)]
pub(crate) struct Inst<'a> {
    pub op: u16,
    pub at: usize,
    pub args: &'a [u32],
}

impl<'a> Inst<'a> {
    pub fn bad(&self, what: &'static str) -> Error {
        Error::Malformed { word: self.at, what }
    }

    pub fn arg(&self, n: usize) -> Result<u32, Error> {
        self.args.get(n).copied().ok_or_else(|| self.bad("too few operands"))
    }

    pub fn rest(&self, n: usize) -> Result<&'a [u32], Error> {
        self.args.get(n..).ok_or_else(|| self.bad("too few operands"))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Type {
    Void,
    Bool,
    Int { signed: bool },
    Float,
    Vector { elem: u32, n: u32 },
    Matrix { column: u32, cols: u32 },
    Image { sampled_type: u32, dim: u32, depth: bool, arrayed: bool, multisampled: bool, sampled: u32 },
    Sampler,
    SampledImage { image: u32 },
    Array { elem: u32, len: u32 },
    RuntimeArray { elem: u32 },
    Struct { members: Vec<u32> },
    Pointer { class: u32, pointee: u32 },
    Function,
}

pub(crate) struct TypeInfo {
    pub ty: Type,
    /// How deep it nests.
    depth: usize,
    /// About how many bytes a value takes.
    pub size: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Constant<'a> {
    pub ty: u32,
    /// The defining instruction.
    pub inst: Inst<'a>,
    /// The value of a scalar that is known while translating.
    pub value: Option<u32>,
}

#[derive(Clone, Copy)]
pub(crate) struct Global {
    /// The pointee.
    pub ty: u32,
    pub class: u32,
    pub init: Option<u32>,
}

pub(crate) struct Block<'a> {
    pub label: u32,
    pub body: Vec<Inst<'a>>,
    pub merge: Option<Inst<'a>>,
    pub end: Inst<'a>,
}

pub(crate) struct Function<'a> {
    pub ret: u32,
    pub params: Vec<(u32, u32)>,
    pub blocks: Vec<Block<'a>>,
    pub index: HashMap<u32, usize>,
}

pub(crate) struct EntryPoint {
    pub model: u32,
    pub function: u32,
    pub name: Vec<u8>,
    /// The global variables it lists.
    pub interface: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct Module<'a> {
    pub entries: Vec<EntryPoint>,
    pub modes: Vec<Inst<'a>>,
    decorations: HashMap<u32, Vec<Decoration<'a>>>,
    members: HashMap<(u32, u32), Vec<Decoration<'a>>>,
    pub types: HashMap<u32, TypeInfo>,
    pub constants: HashMap<u32, Constant<'a>>,
    /// In the order of the module, which is the order they depend on each other.
    pub constant_order: Vec<u32>,
    pub globals: HashMap<u32, Global>,
    pub functions: HashMap<u32, Function<'a>>,
    pub glsl: HashSet<u32>,
    /// The sets whose instructions have no effect: `SPV_KHR_non_semantic_info`.
    non_semantic: HashSet<u32>,
    pub has_kill: bool,
    /// Whether it asks about not-a-number or infinity, or names one.
    pub special_floats: bool,
    /// Whether an operation may not be joined with another: `NoContraction`, GLSL's `precise`.
    pub no_contraction: bool,
    defined: HashSet<u32>,
    bound: u32,
    specialization: HashMap<u32, u32>,
}

fn literal_string(words: &[u32]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    for (i, word) in words.iter().enumerate() {
        for byte in word.to_le_bytes() {
            if byte == 0 {
                return (out, i + 1);
            }
            out.push(byte);
        }
    }
    (out, words.len())
}

impl<'a> Module<'a> {
    pub fn ty(&self, id: u32) -> Result<&Type, Error> {
        self.types.get(&id).map(|t| &t.ty).ok_or(Error::Malformed { word: 0, what: "not a type" })
    }

    pub fn decoration(&self, id: u32, which: u32) -> Option<&'a [u32]> {
        self.decorations.get(&id)?.iter().find(|d| d.0 == which).map(|d| d.1)
    }

    /// A decoration's first number.
    pub fn number(&self, id: u32, which: u32) -> Option<u32> {
        self.decoration(id, which)?.first().copied()
    }

    pub fn member_decoration(&self, id: u32, member: u32, which: u32) -> Option<&'a [u32]> {
        self.members.get(&(id, member))?.iter().find(|d| d.0 == which).map(|d| d.1)
    }

    pub fn member_number(&self, id: u32, member: u32, which: u32) -> Option<u32> {
        self.member_decoration(id, member, which)?.first().copied()
    }

    fn define(&mut self, inst: &Inst<'a>, id: u32) -> Result<(), Error> {
        if id == 0 || id >= self.bound {
            return Err(inst.bad("an id outside the bound"));
        }
        if !self.defined.insert(id) {
            return Err(inst.bad("an id defined twice"));
        }
        Ok(())
    }

    fn add_type(&mut self, inst: &Inst<'a>) -> Result<(), Error> {
        let id = inst.arg(0)?;
        let inner = |m: &Self, child: u32| -> Result<(usize, u64), Error> {
            let info = m.types.get(&child).ok_or_else(|| inst.bad("a type made of no type"))?;
            Ok((info.depth, info.size))
        };
        let (ty, depth, size) = match inst.op {
            19 => (Type::Void, 0, 0),
            20 => (Type::Bool, 0, 1),
            21 | 22 => {
                let width = inst.arg(1)?;
                if width != 32 {
                    let kind = if inst.op == 21 { "Int" } else { "Float" };
                    return Err(Error::Unsupported(format!("{kind}{width}")));
                }
                match inst.op {
                    21 => (Type::Int { signed: inst.arg(2)? != 0 }, 0, 4),
                    _ => (Type::Float, 0, 4),
                }
            }
            23 => {
                let (elem, n) = (inst.arg(1)?, inst.arg(2)?);
                if !(2..=4).contains(&n) {
                    return Err(Error::Unsupported("Vector16".into()));
                }
                if !matches!(self.ty(elem)?, Type::Bool | Type::Int { .. } | Type::Float) {
                    return Err(inst.bad("a vector of no scalars"));
                }
                (Type::Vector { elem, n }, 1, 16)
            }
            24 => {
                let (column, cols) = (inst.arg(1)?, inst.arg(2)?);
                let float_column = match self.ty(column)? {
                    Type::Vector { elem, .. } => matches!(self.ty(*elem)?, Type::Float),
                    _ => false,
                };
                if !float_column || !(2..=4).contains(&cols) {
                    return Err(inst.bad("a matrix of no float columns"));
                }
                (Type::Matrix { column, cols }, 2, 64)
            }
            25 => {
                let ty = Type::Image {
                    sampled_type: inst.arg(1)?,
                    dim: inst.arg(2)?,
                    depth: inst.arg(3)? == 1,
                    arrayed: inst.arg(4)? != 0,
                    multisampled: inst.arg(5)? != 0,
                    sampled: inst.arg(6)?,
                };
                (ty, 1, 8)
            }
            26 => (Type::Sampler, 0, 8),
            27 => {
                let image = inst.arg(1)?;
                if !matches!(self.ty(image)?, Type::Image { .. }) {
                    return Err(inst.bad("a sampled image of no image"));
                }
                (Type::SampledImage { image }, 2, 16)
            }
            28 => {
                let (elem, len_id) = (inst.arg(1)?, inst.arg(2)?);
                let (depth, size) = inner(self, elem)?;
                let constant = self.constants.get(&len_id).ok_or_else(|| inst.bad("an array of no length"))?;
                let len =
                    constant.value.ok_or_else(|| Error::Unsupported("an array length from OpSpecConstantOp".into()))?;
                if len == 0 {
                    return Err(inst.bad("an empty array"));
                }
                (Type::Array { elem, len }, depth + 1, size.saturating_mul(u64::from(len)))
            }
            29 => {
                let elem = inst.arg(1)?;
                let (depth, _) = inner(self, elem)?;
                (Type::RuntimeArray { elem }, depth + 1, 0)
            }
            30 => {
                let members = inst.rest(1)?.to_vec();
                let (mut depth, mut size) = (0, 0u64);
                for &member in &members {
                    let (d, s) = inner(self, member)?;
                    depth = depth.max(d);
                    size = size.saturating_add(s);
                }
                (Type::Struct { members }, depth + 1, size)
            }
            32 => {
                let (class, pointee) = (inst.arg(1)?, inst.arg(2)?);
                let (depth, _) = inner(self, pointee)?;
                (Type::Pointer { class, pointee }, depth + 1, 8)
            }
            33 => (Type::Function, 0, 0),
            _ => return Err(Error::Unsupported(op_name(inst.op))),
        };
        if depth > crate::MAX_DEPTH {
            return Err(Error::Limit("types that nest"));
        }
        if size > 1 << 28 {
            return Err(Error::Limit("the size of a type"));
        }
        self.define(inst, id)?;
        self.types.insert(id, TypeInfo { ty, depth, size });
        Ok(())
    }

    fn add_constant(&mut self, inst: &Inst<'a>) -> Result<(), Error> {
        let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
        self.ty(ty)?;
        let spec = self.number(id, 1).and_then(|spec| self.specialization.get(&spec).copied());
        let value = match inst.op {
            41 => Some(1),
            42 => Some(0),
            48 => Some(spec.map_or(1, |v| u32::from(v != 0))),
            49 => Some(spec.map_or(0, |v| u32::from(v != 0))),
            43 => Some(inst.arg(2)?),
            50 => Some(spec.unwrap_or(inst.arg(2)?)),
            52 => self.fold(inst)?,
            _ => None,
        };
        if matches!(inst.op, 44 | 51) {
            for &part in inst.rest(2)? {
                if !self.constants.contains_key(&part) {
                    return Err(inst.bad("a constant made of no constant"));
                }
            }
        }
        if matches!(self.ty(ty)?, Type::Float) {
            self.special_floats |= value.is_some_and(|v| !f32::from_bits(v).is_finite());
        }
        self.define(inst, id)?;
        self.constants.insert(id, Constant { ty, inst: *inst, value });
        self.constant_order.push(id);
        Ok(())
    }

    /// The integer and boolean operations of `OpSpecConstantOp` that decide sizes.
    fn fold(&self, inst: &Inst<'a>) -> Result<Option<u32>, Error> {
        let value =
            |n: usize| -> Result<Option<u32>, Error> { Ok(self.constants.get(&inst.arg(n)?).and_then(|c| c.value)) };
        let op = inst.arg(2)?;
        if op == 169 {
            let Some(which) = value(3)? else { return Ok(None) };
            return value(if which != 0 { 4 } else { 5 });
        }
        let Some(a) = value(3)? else { return Ok(None) };
        match op {
            126 => return Ok(Some(a.wrapping_neg())),
            168 => return Ok(Some(u32::from(a == 0))),
            200 => return Ok(Some(!a)),
            _ => {}
        }
        if inst.args.len() < 5 {
            return Ok(None);
        }
        let Some(b) = value(4)? else { return Ok(None) };
        let (x, y) = (a as i32, b as i32);
        Ok(match op {
            128 => Some(a.wrapping_add(b)),
            130 => Some(a.wrapping_sub(b)),
            132 => Some(a.wrapping_mul(b)),
            134 => Some(a.checked_div(b).unwrap_or(0)),
            135 => Some(x.checked_div(y).unwrap_or(0) as u32),
            137 => Some(a.checked_rem(b).unwrap_or(0)),
            138 => Some(x.checked_rem(y).unwrap_or(0) as u32),
            164 => Some(u32::from((a != 0) == (b != 0))),
            165 => Some(u32::from((a != 0) != (b != 0))),
            166 => Some(u32::from(a != 0 || b != 0)),
            167 => Some(u32::from(a != 0 && b != 0)),
            170 => Some(u32::from(a == b)),
            171 => Some(u32::from(a != b)),
            172 => Some(u32::from(a > b)),
            173 => Some(u32::from(x > y)),
            174 => Some(u32::from(a >= b)),
            175 => Some(u32::from(x >= y)),
            176 => Some(u32::from(a < b)),
            177 => Some(u32::from(x < y)),
            178 => Some(u32::from(a <= b)),
            179 => Some(u32::from(x <= y)),
            194 => Some(a >> (b & 31)),
            195 => Some((x >> (b & 31)) as u32),
            196 => Some(a << (b & 31)),
            197 => Some(a | b),
            198 => Some(a ^ b),
            199 => Some(a & b),
            _ => None,
        })
    }

    pub fn parse(words: &'a [u32], specialization: &[(u32, u32)]) -> Result<Self, Error> {
        let bad = |word, what| Error::Malformed { word, what };
        if words.len() < 5 || words[0] != MAGIC {
            return Err(bad(0, "not SPIR-V"));
        }
        let mut module = Module { bound: words[3], ..Module::default() };
        if module.bound as usize > crate::MAX_WORDS {
            return Err(Error::Limit("ids"));
        }
        module.specialization = specialization.iter().copied().collect();

        let mut at = 5;
        let mut function: Option<(u32, Function<'a>)> = None;
        let mut block: Option<(u32, Vec<Inst<'a>>, Option<Inst<'a>>)> = None;
        while at < words.len() {
            let count = (words[at] >> 16) as usize;
            let op = words[at] as u16;
            if count == 0 || count > words.len() - at {
                return Err(bad(at, "an instruction of a wrong length"));
            }
            let inst = Inst { op, at, args: &words[at + 1..at + count] };
            at += count;
            // The tests for them, the comparisons that tell them apart, and GLSL.std.450's NMin to NClamp.
            module.special_floats |= matches!(op, 156 | 157 | 180..=183 | 185 | 187 | 189 | 191)
                || (op == 12 && inst.args.get(3).is_some_and(|n| (79..=81).contains(n)));
            match op {
                // Debug information, and what changes nothing here.
                0 | 2..=8 | 10 | 317 | 330 | 5632 | 5633 => {}
                _ if function.is_some() => match op {
                    55 => {
                        let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
                        module.define(&inst, id)?;
                        if let Some((_, f)) = function.as_mut() {
                            f.params.push((id, ty));
                        }
                    }
                    56 => {
                        if block.is_some() {
                            return Err(inst.bad("a block with no end"));
                        }
                        if let Some((id, f)) = function.take() {
                            module.functions.insert(id, f);
                        }
                    }
                    // Debug information, which may stand in any block.
                    12 if inst.args.get(2).is_some_and(|set| module.non_semantic.contains(set)) => {}
                    248 => {
                        let label = inst.arg(0)?;
                        module.define(&inst, label)?;
                        if block.replace((label, Vec::new(), None)).is_some() {
                            return Err(inst.bad("a block with no end"));
                        }
                    }
                    246 | 247 => match block.as_mut() {
                        Some(b) => b.2 = Some(inst),
                        None => return Err(inst.bad("outside a block")),
                    },
                    249..=255 | 4416 => {
                        module.has_kill |= matches!(op, 252 | 4416);
                        let Some((label, body, merge)) = block.take() else {
                            return Err(inst.bad("outside a block"));
                        };
                        if let Some((_, f)) = function.as_mut() {
                            f.index.insert(label, f.blocks.len());
                            f.blocks.push(Block { label, body, merge, end: inst });
                        }
                    }
                    19..=39 | 41..=54 => return Err(inst.bad("not allowed in a function")),
                    _ => match block.as_mut() {
                        Some(b) => b.1.push(inst),
                        None => return Err(inst.bad("outside a block")),
                    },
                },
                11 => {
                    let id = inst.arg(0)?;
                    module.define(&inst, id)?;
                    let (name, _) = literal_string(inst.rest(1)?);
                    if name == b"GLSL.std.450" {
                        module.glsl.insert(id);
                    } else if name.starts_with(b"NonSemantic.") {
                        module.non_semantic.insert(id);
                    } else {
                        return Err(Error::Unsupported("an extended instruction set".into()));
                    }
                }
                12 => {} // Only non-semantic information stands outside functions.
                14 => {
                    if inst.arg(0)? != 0 {
                        return Err(Error::Unsupported("PhysicalStorageBufferAddresses".into()));
                    }
                }
                15 => {
                    let (name, used) = literal_string(inst.rest(2)?);
                    let interface = inst.rest(2 + used)?.to_vec();
                    module.entries.push(EntryPoint { model: inst.arg(0)?, function: inst.arg(1)?, name, interface });
                }
                16 | 331 => module.modes.push(inst),
                17 => {
                    let cap = inst.arg(0)?;
                    // Matrix, Shader, the clip and cull distances, sampled 1D, image queries,
                    // derivative control, draw parameters, demotion.
                    if !matches!(cap, 0 | 1 | 32 | 33 | 43 | 50 | 51 | 4427 | 5379) {
                        return Err(Error::Unsupported(format!("capability {}", capability_name(cap))));
                    }
                }
                19..=33 => module.add_type(&inst)?,
                39 => return Err(Error::Unsupported("OpTypeForwardPointer".into())),
                41..=44 | 46 | 48..=52 => module.add_constant(&inst)?,
                1 => module.add_constant(&inst)?,
                54 => {
                    let (ret, id) = (inst.arg(0)?, inst.arg(1)?);
                    module.define(&inst, id)?;
                    function =
                        Some((id, Function { ret, params: Vec::new(), blocks: Vec::new(), index: HashMap::new() }));
                }
                59 => {
                    let (ptr, id, class) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?);
                    let Type::Pointer { pointee, .. } = *module.ty(ptr)? else {
                        return Err(inst.bad("a variable of no pointer type"));
                    };
                    let init = inst.args.get(3).copied();
                    if init.is_some_and(|i| !module.constants.contains_key(&i)) {
                        return Err(Error::Unsupported("a variable initialised by a variable".into()));
                    }
                    module.define(&inst, id)?;
                    module.globals.insert(id, Global { ty: pointee, class, init });
                }
                71 | 332 => {
                    let (id, which) = (inst.arg(0)?, inst.arg(1)?);
                    module.no_contraction |= which == 42;
                    module.decorations.entry(id).or_default().push((which, inst.rest(2)?));
                }
                72 => {
                    let (id, member, which) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?);
                    module.members.entry((id, member)).or_default().push((which, inst.rest(3)?));
                }
                _ => return Err(Error::Unsupported(op_name(op))),
            }
        }
        if function.is_some() {
            return Err(bad(words.len(), "a function with no end"));
        }
        Ok(module)
    }
}
