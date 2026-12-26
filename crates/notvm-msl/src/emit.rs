//! One instruction at a time, into statements.
//!
//! Every result is a variable declared at the top of its function and assigned where the
//! instruction stands, so no value is ever out of reach of a later block. A pointer is a real Metal
//! pointer: into thread memory with the pointee's type, into a buffer as a pointer to bytes beside
//! the [`Shape`] of what is there. So no statement grows with the code before it.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

use crate::layout::{DescriptorKind, DESCRIPTOR_SIZE};
use crate::parse::{Global, Inst, Module, Type};
use crate::support;
use crate::types::{Parts, Shape, Space, Types};
use crate::{Error, Layout};

/// A variable that stands for something in a descriptor set, or for the push constants.
#[derive(Clone, Debug)]
pub(crate) struct Resource {
    /// The type of one element: a block's structure, an image, a sampler.
    pub element: u32,
    /// The array's length, when the variable is an array of descriptors.
    pub count: Option<u32>,
    pub kind: ResourceKind,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ResourceKind {
    Push,
    Buffer {
        set_at: u32,
        offset: u32,
        /// Where the root holds the first dynamic offset.
        dynamic: Option<u32>,
        space: Space,
    },
    Image {
        set_at: u32,
        offset: u32,
        kind: DescriptorKind,
    },
}

#[derive(Clone, Debug)]
enum Pointer {
    /// Into thread or threadgroup memory.
    Plain { ty: u32, space: Space, expr: String },
    /// Into a buffer. `length` reads the bytes of the whole buffer, at a block's structure.
    Block { shape: Shape, space: Space, expr: String, length: Option<String> },
    /// A descriptor, or an array of them, not yet read.
    Resource { var: u32, element: Option<String> },
}

/// An image, a sampler or both, as the expressions that read them.
#[derive(Clone, Debug, Default)]
struct Handles {
    image: Option<(String, u32)>,
    sampler: Option<String>,
}

/// What the whole module needs while its functions are written.
pub(crate) struct Writer<'m, 'a> {
    pub m: &'m Module<'a>,
    pub layout: &'m Layout,
    pub types: Types,
    pub support: BTreeSet<&'static str>,
    pub resources: HashMap<u32, Resource>,
    pub compute: bool,
    pub fragment: bool,
}

/// What one function needs.
#[derive(Default)]
pub(crate) struct Body {
    pub declarations: String,
    pub code: String,
    /// The types of the values defined in the function.
    pub values: HashMap<u32, u32>,
    pointers: HashMap<u32, Pointer>,
    handles: HashMap<u32, Handles>,
    /// The `return` that leaves the function without a value of its own.
    pub give_up: &'static str,
}

impl Body {
    pub fn new(give_up: &'static str) -> Self {
        Self { give_up, ..Self::default() }
    }

    pub fn line(&mut self, line: impl AsRef<str>) {
        self.code.push_str(line.as_ref());
        self.code.push('\n');
    }
}

/// A constant offset in a block. Arrays with no length may nest, so it has no bound of its own.
fn further(offset: u64, by: u64) -> Result<u64, Error> {
    offset.checked_add(by).ok_or(Error::Limit("an offset in a block"))
}

fn missing(what: &'static str) -> Error {
    Error::Malformed { word: 0, what }
}

/// Instructions that define no result of their own.
pub(crate) fn has_result(op: u16) -> bool {
    !matches!(op, 62 | 63 | 99 | 224 | 225 | 228)
}

impl<'m, 'a> Writer<'m, 'a> {
    /// The type of a value: a constant's or a result's.
    pub fn type_of(&self, body: &Body, id: u32) -> Result<u32, Error> {
        if let Some(c) = self.m.constants.get(&id) {
            return Ok(c.ty);
        }
        body.values.get(&id).copied().ok_or(missing("a value that is not defined"))
    }

    /// An expression for a value.
    pub fn value(&mut self, body: &Body, id: u32) -> Result<String, Error> {
        if let Some(c) = self.m.constants.get(&id) {
            let (ty, value) = (c.ty, c.value);
            let Some(v) = value else { return Ok(format!("g.c{id}")) };
            return Ok(match self.m.ty(ty)? {
                Type::Bool => (v != 0).to_string(),
                Type::Int { signed: false } => format!("{v}u"),
                Type::Int { signed: true } if v < 1 << 31 => format!("int({v})"),
                Type::Int { signed: true } => format!("as_type<int>({v}u)"),
                Type::Float => format!("as_type<float>({v:#010x}u)"),
                _ => return Err(missing("a scalar constant of no scalar type")),
            });
        }
        if !body.values.contains_key(&id) {
            return Err(missing("a value that is not defined"));
        }
        Ok(format!("v{id}"))
    }

    /// The type behind a value's id.
    fn value_type(&self, body: &Body, id: u32) -> Result<&'m Type, Error> {
        let m = self.m;
        m.ty(self.type_of(body, id)?)
    }

    /// The number of components of a scalar or vector type.
    fn width(&self, ty: u32) -> Result<u32, Error> {
        Ok(match self.m.ty(ty)? {
            Type::Vector { n, .. } => *n,
            _ => 1,
        })
    }

    fn component(&self, ty: u32) -> Result<&'m Type, Error> {
        let m = self.m;
        match m.ty(ty)? {
            Type::Vector { elem, .. } => m.ty(*elem),
            other => Ok(other),
        }
    }

    fn integer_name(&self, signed: bool, n: u32) -> String {
        let base = if signed { "int" } else { "uint" };
        if n == 1 {
            base.into()
        } else {
            format!("{base}{n}")
        }
    }

    /// A value read as signed or unsigned integers, whatever its type says.
    fn as_integer(&mut self, body: &Body, id: u32, signed: bool) -> Result<String, Error> {
        let ty = self.type_of(body, id)?;
        let value = self.value(body, id)?;
        Ok(match self.component(ty)? {
            Type::Int { signed: s } if *s == signed => value,
            Type::Int { .. } | Type::Float => {
                format!("as_type<{}>({value})", self.integer_name(signed, self.width(ty)?))
            }
            _ => return Err(missing("an integer operation on no integers")),
        })
    }

    /// An integer expression of `signed`ness, as a value of type `ty`.
    fn as_result(&mut self, ty: u32, signed: bool, expr: String) -> Result<String, Error> {
        Ok(match self.component(ty)? {
            Type::Int { signed: s } if *s == signed => expr,
            Type::Int { .. } => format!("as_type<{}>({expr})", self.types.name(self.m, ty)?),
            _ => return Err(missing("an integer result of another type")),
        })
    }

    fn helper(&mut self, name: &'static str) -> &'static str {
        self.support.insert(name);
        name
    }

    /// The expression of an operation without effects, for a result of type `ty`.
    pub fn expression(&mut self, body: &Body, op: u16, ty: u32, args: &[u32]) -> Result<String, Error> {
        let inst = Inst { op, at: 0, args };
        let n = self.width(ty).unwrap_or(1);
        let uint = self.integer_name(false, n);
        let int = self.integer_name(true, n);
        let a = |this: &mut Self, i: usize| this.value(body, inst.arg(i)?);
        let u = |this: &mut Self, i: usize| this.as_integer(body, inst.arg(i)?, false);
        let s = |this: &mut Self, i: usize| this.as_integer(body, inst.arg(i)?, true);
        Ok(match op {
            // Composites.
            80 => {
                let name = self.types.name(self.m, ty)?;
                let mut parts = Vec::with_capacity(args.len());
                for i in 0..args.len() {
                    parts.push(a(self, i)?);
                }
                match self.m.ty(ty)? {
                    Type::Vector { .. } | Type::Matrix { .. } => format!("{name}({})", parts.join(", ")),
                    _ => format!("{name}{{{}}}", parts.join(", ")),
                }
            }
            81 => {
                let base = a(self, 0)?;
                let path = self.path(self.type_of(body, inst.arg(0)?)?, inst.rest(1)?)?;
                format!("{base}{path}")
            }
            79 => {
                let (x, y) = (a(self, 0)?, a(self, 1)?);
                let first = self.width(self.type_of(body, inst.arg(0)?)?)?;
                let name = self.types.name(self.m, ty)?;
                let parts: Result<Vec<String>, Error> = inst
                    .rest(2)?
                    .iter()
                    .map(|&c| {
                        Ok(match c {
                            u32::MAX => "0".into(),
                            c if c < first => format!("{x}[{c}]"),
                            c if c - first < 4 => format!("{y}[{}]", c - first),
                            _ => return Err(missing("a shuffle beyond its vectors")),
                        })
                    })
                    .collect();
                format!("{name}({})", parts?.join(", "))
            }
            77 => {
                let count = self.width(self.type_of(body, inst.arg(0)?)?)?;
                format!("{}[min({}, {}u)]", a(self, 0)?, u(self, 1)?, count - 1)
            }
            83 => a(self, 0)?,
            400 => {
                let from = self.type_of(body, inst.arg(0)?)?;
                let value = a(self, 0)?;
                self.types.convert(self.m, ty, from, &value)?
            }
            84 => format!("transpose({})", a(self, 0)?),

            // Arithmetic. Integers are computed unsigned, where nothing overflows.
            126 => {
                let x = u(self, 0)?;
                self.as_result(ty, false, format!("({uint}(0u) - {x})"))?
            }
            127 => format!("(-{})", a(self, 0)?),
            128 | 130 | 132 | 197 | 198 | 199 => {
                let sign = match op {
                    128 => "+",
                    130 => "-",
                    132 => "*",
                    197 => "|",
                    198 => "^",
                    _ => "&",
                };
                let (x, y) = (u(self, 0)?, u(self, 1)?);
                self.as_result(ty, false, format!("({x} {sign} {y})"))?
            }
            129 | 131 | 133 | 136 | 142..=146 => {
                let sign = match op {
                    129 => "+",
                    131 => "-",
                    136 => "/",
                    _ => "*",
                };
                format!("({} {sign} {})", a(self, 0)?, a(self, 1)?)
            }
            134 | 137 => {
                let f = self.helper(if op == 134 { "nv_udiv" } else { "nv_umod" });
                let (x, y) = (u(self, 0)?, u(self, 1)?);
                self.as_result(ty, false, format!("{f}<{uint}>({x}, {y})"))?
            }
            135 | 138 | 139 => {
                let f = self.helper(match op {
                    135 => "nv_sdiv",
                    138 => "nv_srem",
                    _ => "nv_smod",
                });
                let (x, y) = (s(self, 0)?, s(self, 1)?);
                self.as_result(ty, true, format!("{f}<{int}>({x}, {y})"))?
            }
            140 => format!("fmod({}, {})", a(self, 0)?, a(self, 1)?),
            141 => {
                let f = self.helper("nv_fmod");
                format!("{f}({}, {})", a(self, 0)?, a(self, 1)?)
            }
            147 => {
                let name = self.types.name(self.m, ty)?;
                let &Type::Matrix { cols, .. } = self.m.ty(ty)? else { return Err(missing("an outer product")) };
                let (x, y) = (a(self, 0)?, a(self, 1)?);
                let all: Vec<String> = (0..cols).map(|c| format!("{x} * {y}[{c}]")).collect();
                format!("{name}({})", all.join(", "))
            }
            148 => format!("dot({}, {})", a(self, 0)?, a(self, 1)?),

            // Bits.
            194 | 196 => {
                let sign = if op == 194 { ">>" } else { "<<" };
                let (x, y) = (u(self, 0)?, u(self, 1)?);
                self.as_result(ty, false, format!("({x} {sign} ({y} & 31u))"))?
            }
            195 => {
                let (x, y) = (s(self, 0)?, u(self, 1)?);
                self.as_result(ty, true, format!("({x} >> ({y} & 31u))"))?
            }
            200 => {
                let x = u(self, 0)?;
                self.as_result(ty, false, format!("(~{x})"))?
            }
            201 => {
                let f = self.helper("nv_insert");
                let (x, y) = (u(self, 0)?, u(self, 1)?);
                let (offset, count) = (u(self, 2)?, u(self, 3)?);
                self.as_result(ty, false, format!("{f}({x}, {y}, {offset}, {count})"))?
            }
            202 | 203 => {
                let signed = op == 202;
                let f = self.helper("nv_extract");
                let x = self.as_integer(body, inst.arg(0)?, signed)?;
                let (offset, count) = (u(self, 1)?, u(self, 2)?);
                self.as_result(ty, signed, format!("{f}({x}, {offset}, {count})"))?
            }
            204 | 205 => {
                let f = if op == 204 { "reverse_bits" } else { "popcount" };
                let x = u(self, 0)?;
                let of = self.width(self.type_of(body, inst.arg(0)?)?)?;
                if of != n {
                    return Err(missing("a bit operation that changes the number of components"));
                }
                self.as_result(ty, false, format!("{f}({x})"))?
            }

            // Booleans and comparisons.
            154 => format!("any({})", a(self, 0)?),
            155 => format!("all({})", a(self, 0)?),
            156 => format!("isnan({})", a(self, 0)?),
            157 => format!("isinf({})", a(self, 0)?),
            164 => format!("({} == {})", a(self, 0)?, a(self, 1)?),
            165 => format!("({} != {})", a(self, 0)?, a(self, 1)?),
            166 => format!("({} || {})", a(self, 0)?, a(self, 1)?),
            167 => format!("({} && {})", a(self, 0)?, a(self, 1)?),
            168 => format!("(!{})", a(self, 0)?),
            169 => {
                let (c, x, y) = (a(self, 0)?, a(self, 1)?, a(self, 2)?);
                if matches!(self.value_type(body, inst.arg(0)?)?, Type::Vector { .. }) {
                    format!("select({y}, {x}, {c})")
                } else {
                    format!("({c} ? {x} : {y})")
                }
            }
            170..=179 => {
                let signed = matches!(op, 173 | 175 | 177 | 179);
                let sign = match op {
                    170 => "==",
                    171 => "!=",
                    172 | 173 => ">",
                    174 | 175 => ">=",
                    176 | 177 => "<",
                    _ => "<=",
                };
                let x = self.as_integer(body, inst.arg(0)?, signed)?;
                let y = self.as_integer(body, inst.arg(1)?, signed)?;
                format!("({x} {sign} {y})")
            }
            // Ordered ones are false when either is not a number, unordered ones true.
            180..=191 => {
                let (x, y) = (a(self, 0)?, a(self, 1)?);
                match op {
                    180 => format!("({x} == {y})"),
                    181 => format!("(!(({x} < {y}) || ({x} > {y})))"),
                    182 => format!("(({x} < {y}) || ({x} > {y}))"),
                    183 => format!("({x} != {y})"),
                    184 => format!("({x} < {y})"),
                    185 => format!("(!({x} >= {y}))"),
                    186 => format!("({x} > {y})"),
                    187 => format!("(!({x} <= {y}))"),
                    188 => format!("({x} <= {y})"),
                    189 => format!("(!({x} > {y}))"),
                    190 => format!("({x} >= {y})"),
                    _ => format!("(!({x} < {y}))"),
                }
            }

            // Conversions.
            109 => {
                let x = a(self, 0)?;
                self.as_result(ty, false, format!("{uint}({x})"))?
            }
            110 => {
                let x = a(self, 0)?;
                self.as_result(ty, true, format!("{int}({x})"))?
            }
            111 | 112 => {
                let x = self.as_integer(body, inst.arg(0)?, op == 111)?;
                format!("{}({x})", self.types.name(self.m, ty)?)
            }
            113..=115 => a(self, 0)?,
            124 => {
                let name = self.types.name(self.m, ty)?;
                let from = self.type_of(body, inst.arg(0)?)?;
                if self.width(from)? != n || matches!(self.component(ty)?, Type::Bool) {
                    return Err(Error::Unsupported("OpBitcast between sizes".into()));
                }
                format!("as_type<{name}>({})", a(self, 0)?)
            }

            // Derivatives.
            207..=215 => {
                if !self.fragment {
                    return Err(missing("a derivative outside a fragment shader"));
                }
                let f = match op {
                    207 | 210 | 213 => "dfdx",
                    208 | 211 | 214 => "dfdy",
                    _ => "fwidth",
                };
                format!("{f}({})", a(self, 0)?)
            }
            12 => self.glsl(body, ty, args)?,
            _ => return Err(Error::Unsupported(crate::names::op_name(op))),
        })
    }

    /// `OpExtInst` of `GLSL.std.450`: the set, the function, its operands.
    fn glsl(&mut self, body: &Body, ty: u32, args: &[u32]) -> Result<String, Error> {
        let inst = Inst { op: 12, at: 0, args };
        if !self.m.glsl.contains(&inst.arg(0)?) {
            return Err(Error::Unsupported("OpExtInst".into()));
        }
        let which = inst.arg(1)?;
        let n = self.width(ty).unwrap_or(1);
        let (uint, int) = (self.integer_name(false, n), self.integer_name(true, n));
        let a = |this: &mut Self, i: usize| this.value(body, inst.arg(i + 2)?);
        let u = |this: &mut Self, i: usize| this.as_integer(body, inst.arg(i + 2)?, false);
        let s = |this: &mut Self, i: usize| this.as_integer(body, inst.arg(i + 2)?, true);
        // Length and its kin take vectors only in Metal, so single numbers are written out.
        let scalar = match inst.args.get(2) {
            Some(&id) if matches!(which, 66 | 67 | 69..=72) => self.width(self.type_of(body, id)?)? == 1,
            _ => false,
        };
        let unary = match which {
            1 => "round",
            2 => "rint",
            3 => "trunc",
            4 => "fabs",
            6 => "sign",
            8 => "floor",
            9 => "ceil",
            10 => "fract",
            13 => "sin",
            14 => "cos",
            15 => "tan",
            16 => "asin",
            17 => "acos",
            18 => "atan",
            19 => "sinh",
            20 => "cosh",
            21 => "tanh",
            22 => "asinh",
            23 => "acosh",
            24 => "atanh",
            27 => "exp",
            28 => "log",
            29 => "exp2",
            30 => "log2",
            31 => "sqrt",
            32 => "rsqrt",
            33 => "determinant",
            _ => "",
        };
        if !unary.is_empty() {
            return Ok(format!("{unary}({})", a(self, 0)?));
        }
        let binary = match which {
            25 => "atan2",
            26 => "pow",
            37 | 79 => "fmin",
            40 | 80 => "fmax",
            48 => "step",
            53 => "ldexp",
            68 => "cross",
            _ => "",
        };
        if !binary.is_empty() {
            return Ok(format!("{binary}({}, {})", a(self, 0)?, a(self, 1)?));
        }
        if which == 70 && scalar {
            let (n, i, nref) = (a(self, 0)?, a(self, 1)?, a(self, 2)?);
            return Ok(format!("(({i} * {nref}) < 0.0f ? {n} : -{n})"));
        }
        if which == 72 && scalar {
            let f = self.helper("nv_refract");
            return Ok(format!("{f}({}, {}, {})", a(self, 0)?, a(self, 1)?, a(self, 2)?));
        }
        let ternary = match which {
            46 => "mix",
            49 => "smoothstep",
            50 => "fma",
            70 => "faceforward",
            72 => "refract",
            _ => "",
        };
        if !ternary.is_empty() {
            return Ok(format!("{ternary}({}, {}, {})", a(self, 0)?, a(self, 1)?, a(self, 2)?));
        }
        Ok(match which {
            5 => {
                let x = s(self, 0)?;
                self.as_result(ty, true, format!("{int}(abs({x}))"))?
            }
            7 => {
                let x = s(self, 0)?;
                self.as_result(ty, true, format!("clamp({x}, {int}(-1), {int}(1))"))?
            }
            11 => format!("({} * 0.0174532925f)", a(self, 0)?),
            12 => format!("({} * 57.2957795f)", a(self, 0)?),
            38 | 41 => {
                let f = if which == 38 { "min" } else { "max" };
                let (x, y) = (u(self, 0)?, u(self, 1)?);
                self.as_result(ty, false, format!("{f}({x}, {y})"))?
            }
            39 | 42 => {
                let f = if which == 39 { "min" } else { "max" };
                let (x, y) = (s(self, 0)?, s(self, 1)?);
                self.as_result(ty, true, format!("{f}({x}, {y})"))?
            }
            43 | 81 => format!("fmin(fmax({}, {}), {})", a(self, 0)?, a(self, 1)?, a(self, 2)?),
            44 => {
                let (x, y, z) = (u(self, 0)?, u(self, 1)?, u(self, 2)?);
                self.as_result(ty, false, format!("min(max({x}, {y}), {z})"))?
            }
            45 => {
                let (x, y, z) = (s(self, 0)?, s(self, 1)?, s(self, 2)?);
                self.as_result(ty, true, format!("min(max({x}, {y}), {z})"))?
            }
            66 if scalar => format!("fabs({})", a(self, 0)?),
            66 => format!("length({})", a(self, 0)?),
            67 if scalar => format!("fabs({} - {})", a(self, 0)?, a(self, 1)?),
            67 => format!("distance({}, {})", a(self, 0)?, a(self, 1)?),
            69 if scalar => format!("sign({})", a(self, 0)?),
            69 => format!("normalize({})", a(self, 0)?),
            71 if scalar => {
                let (i, nn) = (a(self, 0)?, a(self, 1)?);
                format!("({i} - 2.0f * {nn} * {i} * {nn})")
            }
            71 => format!("reflect({}, {})", a(self, 0)?, a(self, 1)?),
            73..=75 => {
                let f = self.helper(match which {
                    73 => "nv_find_lsb",
                    74 => "nv_find_smsb",
                    _ => "nv_find_umsb",
                });
                let x = self.as_integer(body, inst.arg(2)?, which == 74)?;
                self.as_result(ty, true, format!("{f}<{int}, {uint}>({x})"))?
            }
            _ => return Err(Error::Unsupported(format!("GLSL.std.450 {which}"))),
        })
    }

    /// The path of `OpCompositeExtract` and `OpCompositeInsert`.
    fn path(&mut self, mut ty: u32, indices: &[u32]) -> Result<String, Error> {
        let mut path = String::new();
        if indices.len() > crate::MAX_DEPTH {
            return Err(Error::Limit("indices"));
        }
        for &i in indices {
            let (next, bound) = match self.m.ty(ty)? {
                Type::Struct { members } => {
                    let &member = members.get(i as usize).ok_or(missing("no such member"))?;
                    let _ = write!(path, ".m{i}");
                    ty = member;
                    continue;
                }
                &Type::Array { elem, len } => (elem, len),
                &Type::Matrix { column, cols } => (column, cols),
                &Type::Vector { elem, n } => (elem, n),
                _ => return Err(missing("an index into no composite")),
            };
            if i >= bound {
                return Err(missing("an index beyond its composite"));
            }
            let _ = write!(path, "[{i}]");
            ty = next;
        }
        Ok(path)
    }

    /// The pointer behind an id: a variable's, or a result's.
    fn pointer(&mut self, body: &Body, id: u32) -> Result<Pointer, Error> {
        if let Some(p) = body.pointers.get(&id) {
            return Ok(p.clone());
        }
        let &Global { ty, class, .. } = self.m.globals.get(&id).ok_or(missing("a pointer that is not defined"))?;
        Ok(match class {
            1 | 3 | 6 => Pointer::Plain { ty, space: Space::Thread, expr: format!("(&g.v{id})") },
            4 => Pointer::Plain { ty, space: Space::Threadgroup, expr: format!("g.v{id}") },
            0 | 2 | 9 | 12 => Pointer::Resource { var: id, element: None },
            _ => return Err(Error::Unsupported(format!("storage class {class}"))),
        })
    }

    /// The expression of a set's address.
    fn set(set_at: u32) -> String {
        format!("reinterpret_cast<constant uchar*>(*reinterpret_cast<constant ulong*>(g.root + {set_at}))")
    }

    /// The block behind a buffer's descriptor, or behind the push constants.
    fn block(&mut self, var: u32, element: Option<&str>) -> Result<Pointer, Error> {
        let resource = self.resources.get(&var).ok_or(missing("no such resource"))?.clone();
        let shape = Shape::of(resource.element);
        Ok(match resource.kind {
            ResourceKind::Push => Pointer::Block {
                shape,
                space: Space::Constant,
                expr: format!("(g.root + {})", self.layout.push_offset()),
                length: None,
            },
            ResourceKind::Buffer { set_at, offset, dynamic, space } => {
                if resource.count.is_some() && element.is_none() {
                    return Err(Error::Unsupported("a whole array of descriptors".into()));
                }
                let index = element.map(|e| format!(" + {e} * {DESCRIPTOR_SIZE}u")).unwrap_or_default();
                let descriptor = format!("{} + {offset}{index}", Self::set(set_at));
                let mut address = format!("*reinterpret_cast<constant ulong*>({descriptor})");
                if let Some(at) = dynamic {
                    let index = element.map(|e| format!(" + {e} * 4u")).unwrap_or_default();
                    let _ = write!(address, " + ulong(*reinterpret_cast<constant uint*>(g.root + {at}{index}))");
                }
                Pointer::Block {
                    shape,
                    space,
                    expr: format!("reinterpret_cast<{} uchar*>({address})", space.word()),
                    length: Some(format!("*reinterpret_cast<constant ulong*>({descriptor} + 8)")),
                }
            }
            ResourceKind::Image { .. } => return Err(missing("an image used as a buffer")),
        })
    }

    /// The image or sampler behind a descriptor.
    fn handles(&mut self, var: u32, element: Option<&str>) -> Result<Handles, Error> {
        let resource = self.resources.get(&var).ok_or(missing("no such resource"))?.clone();
        let ResourceKind::Image { set_at, offset, kind } = resource.kind else {
            return Err(missing("a buffer used as an image"));
        };
        if resource.count.is_some() && element.is_none() {
            return Err(Error::Unsupported("a whole array of descriptors".into()));
        }
        let index = element.map(|e| format!(" + {e} * {DESCRIPTOR_SIZE}u")).unwrap_or_default();
        let at = format!("{} + {offset}{index}", Self::set(set_at));
        let image_type = match *self.m.ty(resource.element)? {
            Type::SampledImage { image } => Some(image),
            Type::Image { .. } => Some(resource.element),
            _ => None,
        };
        let image = match image_type {
            Some(ty) => {
                let name = self.image_name(ty)?;
                Some((format!("(*reinterpret_cast<constant {name}*>({at}))"), ty))
            }
            None => None,
        };
        let sampler = matches!(kind, DescriptorKind::Sampler | DescriptorKind::CombinedImageSampler)
            .then(|| format!("(*reinterpret_cast<constant sampler*>({at} + 8))"));
        Ok(Handles { image, sampler })
    }

    fn image_name(&mut self, ty: u32) -> Result<String, Error> {
        let &Type::Image { sampled_type, dim, depth, arrayed, multisampled, sampled } = self.m.ty(ty)? else {
            return Err(missing("not an image"));
        };
        if depth {
            return Err(Error::Unsupported("a depth image".into()));
        }
        if multisampled {
            return Err(Error::Unsupported("a multisampled image".into()));
        }
        if sampled == 2 {
            return Err(Error::Unsupported("a storage image".into()));
        }
        let element = self.types.name(self.m, sampled_type)?;
        let kind = match (dim, arrayed) {
            (1, false) => "texture2d",
            (1, true) => "texture2d_array",
            (2, false) => "texture3d",
            (3, false) => "texturecube",
            (3, true) => "texturecube_array",
            (0, _) => return Err(Error::Unsupported("Sampled1D".into())),
            (5, _) => return Err(Error::Unsupported("SampledBuffer".into())),
            _ => return Err(Error::Unsupported("an image of this shape".into())),
        };
        Ok(format!("{kind}<{element}>"))
    }

    /// A parameter that is a pointer into thread memory.
    pub fn parameter(&mut self, body: &mut Body, id: u32, pointee: u32) -> Result<String, Error> {
        let ty = self.types.name(self.m, pointee)?;
        let name = format!("p{id}");
        body.pointers.insert(id, Pointer::Plain { ty: pointee, space: Space::Thread, expr: name.clone() });
        Ok(format!("thread {ty}* {name}"))
    }

    /// Declares a variable of a function, `name`.
    pub fn declare(&mut self, body: &mut Body, ty: u32, name: &str) -> Result<(), Error> {
        if self.m.types.get(&ty).is_some_and(|t| t.size > 1 << 20) {
            return Err(Error::Limit("the size of a variable"));
        }
        let ty = self.types.name(self.m, ty)?;
        let _ = writeln!(body.declarations, "    {ty} {name} = {{}};");
        Ok(())
    }

    /// Takes a pointer as a result, giving it a variable of its own.
    fn keep(&mut self, body: &mut Body, id: u32, pointer: Pointer) -> Result<(), Error> {
        let name = format!("p{id}");
        let kept = match pointer {
            Pointer::Plain { ty, space, expr } => {
                let ty_name = self.types.name(self.m, ty)?;
                let _ = writeln!(body.declarations, "    {} {ty_name}* {name} = nullptr;", space.word());
                body.line(format!("{name} = {expr};"));
                Pointer::Plain { ty, space, expr: name }
            }
            Pointer::Block { shape, space, expr, length } => {
                let _ = writeln!(body.declarations, "    {} uchar* {name} = nullptr;", space.word());
                body.line(format!("{name} = {expr};"));
                Pointer::Block { shape, space, expr: name, length }
            }
            other => other,
        };
        body.pointers.insert(id, kept);
        Ok(())
    }

    /// An index as it stands in an address: a number, or a value of the shader.
    fn index(&mut self, body: &Body, id: u32) -> Result<(Option<u32>, String), Error> {
        let constant = self.m.constants.get(&id).and_then(|c| c.value);
        if !matches!(self.value_type(body, id)?, Type::Int { .. }) {
            return Err(missing("an index that is no integer"));
        }
        Ok((constant, self.value(body, id)?))
    }

    fn access_chain(&mut self, body: &mut Body, id: u32, base: u32, mut indices: &[u32]) -> Result<(), Error> {
        if indices.len() > crate::MAX_DEPTH {
            return Err(Error::Limit("indices"));
        }
        let mut pointer = self.pointer(body, base)?;
        if let Pointer::Resource { var, ref element } = pointer {
            let mut element = element.clone();
            let resource = self.resources.get(&var).ok_or(missing("no such resource"))?.clone();
            if let (Some(count), None, Some((&first, rest))) = (resource.count, &element, indices.split_first()) {
                let (_, value) = self.index(body, first)?;
                element = Some(format!("min(uint({value}), {}u)", count - 1));
                indices = rest;
            }
            pointer = match resource.kind {
                ResourceKind::Image { .. } if indices.is_empty() => Pointer::Resource { var, element },
                ResourceKind::Image { .. } => return Err(missing("an index into an image")),
                _ => self.block(var, element.as_deref())?,
            };
        }
        match pointer {
            Pointer::Plain { mut ty, space, expr } => {
                let mut place = format!("(*{expr})");
                let mut component = None;
                for &i in indices {
                    if component.is_some() {
                        return Err(missing("an index into a scalar"));
                    }
                    let (constant, value) = self.index(body, i)?;
                    match self.m.ty(ty)? {
                        Type::Struct { members } => {
                            let i = constant.ok_or(missing("a member chosen at run time"))?;
                            ty = *members.get(i as usize).ok_or(missing("no such member"))?;
                            let _ = write!(place, ".m{i}");
                        }
                        &Type::Array { elem: next, len: bound } | &Type::Matrix { column: next, cols: bound } => {
                            // Outside its array an index would reach other variables.
                            match constant {
                                Some(i) if i < bound => {
                                    let _ = write!(place, "[{i}]");
                                }
                                _ => {
                                    let _ = write!(place, "[min(uint({value}), {}u)]", bound - 1);
                                }
                            }
                            ty = next;
                        }
                        &Type::Vector { elem, n } => {
                            component = Some(format!("min(uint({value}), {}u)", n - 1));
                            ty = elem;
                        }
                        _ => return Err(missing("an index into no composite")),
                    }
                }
                let expr = match component {
                    // Metal gives no address of a vector's component, but it has one.
                    Some(i) => {
                        let ty = self.types.name(self.m, ty)?;
                        format!("reinterpret_cast<{} {ty}*>(&{place}) + {i}", space.word())
                    }
                    None => format!("&{place}"),
                };
                self.keep(body, id, Pointer::Plain { ty, space, expr })
            }
            Pointer::Block { mut shape, space, expr, mut length } => {
                let mut at = expr;
                let mut fixed = 0u64;
                let mut moving = String::new();
                for &i in indices {
                    let (constant, value) = self.index(body, i)?;
                    // One member is asked for, not the parts of all of them.
                    if let Type::Struct { .. } = self.m.ty(shape.ty)? {
                        let i = constant.ok_or(missing("a member chosen at run time"))?;
                        let (offset, member) = Types::member(self.m, shape.ty, i)?;
                        fixed = further(fixed, u64::from(offset))?;
                        shape = member;
                        length = None;
                        continue;
                    }
                    let (stride, next, len) = match Types::parts(self.m, shape)? {
                        Parts::Struct { .. } => return Err(missing("no such member")),
                        Parts::Array { elem, len, stride } => (stride, elem, len),
                        Parts::Matrix { column, cols, between } => (between, column, Some(cols)),
                        Parts::Vector { elem, n } => (shape.step, Shape::of(elem), Some(n)),
                        Parts::Scalar => return Err(missing("an index into a scalar")),
                    };
                    match constant {
                        Some(i) if len.is_none_or(|len| i < len) => {
                            fixed = further(fixed, u64::from(i) * u64::from(stride))?;
                        }
                        _ => {
                            let value = match len {
                                Some(len) => format!("min(uint({value}), {}u)", len - 1),
                                None => value,
                            };
                            let _ = write!(moving, " + long({value}) * {stride}");
                        }
                    }
                    shape = next;
                    length = None;
                }
                if fixed > 0 {
                    let _ = write!(at, " + {fixed}ul");
                }
                at.push_str(&moving);
                self.keep(body, id, Pointer::Block { shape, space, expr: at, length })
            }
            resource @ Pointer::Resource { .. } => {
                body.pointers.insert(id, resource);
                Ok(())
            }
        }
    }

    /// Reads through a pointer into an expression of the pointee.
    fn read(&mut self, body: &Body, pointer: u32) -> Result<String, Error> {
        Ok(match self.pointer(body, pointer)? {
            Pointer::Plain { expr, .. } => format!("(*{expr})"),
            Pointer::Block { shape, space, expr, .. } => self.types.load(self.m, shape, space, &expr)?,
            Pointer::Resource { var, element } => {
                let Pointer::Block { shape, space, expr, .. } = self.block(var, element.as_deref())? else {
                    return Err(missing("no block"));
                };
                self.types.load(self.m, shape, space, &expr)?
            }
        })
    }

    fn write_through(&mut self, body: &mut Body, pointer: u32, value: &str) -> Result<(), Error> {
        let line = match self.pointer(body, pointer)? {
            Pointer::Plain { expr, .. } => format!("*{expr} = {value};"),
            Pointer::Block { shape, space, expr, .. } => self.types.store(self.m, shape, space, &expr, value)?,
            Pointer::Resource { var, element } => {
                let Pointer::Block { shape, space, expr, .. } = self.block(var, element.as_deref())? else {
                    return Err(missing("no block"));
                };
                self.types.store(self.m, shape, space, &expr, value)?
            }
        };
        body.line(line);
        Ok(())
    }

    /// Declares the result of an instruction and assigns it.
    fn assign(&mut self, body: &mut Body, id: u32, ty: u32, expr: &str) -> Result<(), Error> {
        self.declare(body, ty, &format!("v{id}"))?;
        body.line(format!("v{id} = {expr};"));
        Ok(())
    }

    fn sample(&mut self, body: &mut Body, inst: &Inst<'_>) -> Result<(), Error> {
        let (ty, id, image, coordinate) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?, inst.arg(3)?);
        let handles = body.handles.get(&image).ok_or(missing("no sampled image"))?.clone();
        let (Some((texture, image_ty)), Some(sampler)) = (handles.image, handles.sampler) else {
            return Err(missing("sampling without an image and a sampler"));
        };
        let &Type::Image { dim, arrayed, .. } = self.m.ty(image_ty)? else { return Err(missing("not an image")) };
        let have = self.width(self.type_of(body, coordinate)?)?;
        let value = self.value(body, coordinate)?;
        let need = if dim == 1 { 2 } else { 3 };
        if have < need + u32::from(arrayed) {
            return Err(missing("too few coordinates"));
        }
        let mut call = if have == need {
            format!("{texture}.sample({sampler}, {value}")
        } else {
            format!("{texture}.sample({sampler}, {value}.{}", if need == 2 { "xy" } else { "xyz" })
        };
        if arrayed {
            let _ = write!(call, ", uint(max(rint({value}[{need}]), 0.0f))");
        }
        let mask = inst.args.get(4).copied().unwrap_or(0);
        if mask & !0x7 != 0 {
            return Err(Error::Unsupported("image operands (offsets, sample or minimum level)".into()));
        }
        let mut next = 5;
        if mask & 1 != 0 {
            let bias = self.value(body, inst.arg(next)?)?;
            next += 1;
            let _ = write!(call, ", bias({bias})");
        }
        if mask & 2 != 0 {
            let lod = self.value(body, inst.arg(next)?)?;
            next += 1;
            let _ = write!(call, ", level({lod})");
        }
        if mask & 4 != 0 {
            let (dx, dy) = (self.value(body, inst.arg(next)?)?, self.value(body, inst.arg(next + 1)?)?);
            let gradient = match dim {
                1 => "gradient2d",
                2 => "gradient3d",
                _ => "gradientcube",
            };
            let _ = write!(call, ", {gradient}({dx}, {dy})");
        }
        if inst.op == 87 && !self.fragment {
            return Err(missing("an implicit level outside a fragment shader"));
        }
        call.push(')');
        self.assign(body, id, ty, &call)
    }

    fn call(&mut self, body: &mut Body, inst: &Inst<'_>) -> Result<(), Error> {
        let (ty, id, function) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?);
        let callee = self.m.functions.get(&function).ok_or(missing("a call of no function"))?;
        let args = inst.rest(3)?;
        if args.len() != callee.params.len() {
            return Err(inst.bad("a call with the wrong number of arguments"));
        }
        let mut call = format!("f{function}(g");
        for (&arg, &(_, param)) in args.iter().zip(&callee.params) {
            let text = match self.m.ty(param)? {
                Type::Pointer { .. } => match self.pointer(body, arg)? {
                    Pointer::Plain { expr, space: Space::Thread, .. } => expr,
                    _ => return Err(Error::Unsupported("VariablePointers (a pointer argument)".into())),
                },
                _ => self.value(body, arg)?,
            };
            let _ = write!(call, ", {text}");
        }
        call.push(')');
        if matches!(self.m.ty(ty)?, Type::Void) {
            body.line(format!("{call};"));
        } else {
            self.assign(body, id, ty, &call)?;
        }
        if self.m.has_kill && self.fragment {
            body.line(format!("if (g.killed) {}", body.give_up));
        }
        Ok(())
    }

    pub fn instruction(&mut self, body: &mut Body, inst: &Inst<'a>) -> Result<(), Error> {
        match inst.op {
            // Variables of the function.
            59 => {
                let (ptr, id) = (inst.arg(0)?, inst.arg(1)?);
                let &Type::Pointer { pointee, .. } = self.m.ty(ptr)? else { return Err(inst.bad("no pointer type")) };
                self.declare(body, pointee, &format!("l{id}"))?;
                if let Some(&init) = inst.args.get(3) {
                    let value = self.value(body, init)?;
                    body.line(format!("l{id} = {value};"));
                }
                body.pointers
                    .insert(id, Pointer::Plain { ty: pointee, space: Space::Thread, expr: format!("(&l{id})") });
                Ok(())
            }
            61 => {
                let (ty, id, pointer) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?);
                match self.m.ty(ty)? {
                    Type::Image { .. } | Type::Sampler | Type::SampledImage { .. } => {
                        let Pointer::Resource { var, element } = self.pointer(body, pointer)? else {
                            return Err(inst.bad("an image that is no descriptor"));
                        };
                        let handles = self.handles(var, element.as_deref())?;
                        body.handles.insert(id, handles);
                        Ok(())
                    }
                    _ => {
                        let value = self.read(body, pointer)?;
                        self.assign(body, id, ty, &value)
                    }
                }
            }
            62 => {
                let value = self.value(body, inst.arg(1)?)?;
                self.write_through(body, inst.arg(0)?, &value)
            }
            63 => {
                let value = self.read(body, inst.arg(1)?)?;
                self.write_through(body, inst.arg(0)?, &value)
            }
            65 | 66 => self.access_chain(body, inst.arg(1)?, inst.arg(2)?, inst.rest(3)?),
            68 => {
                let (ty, id, of, member) = (inst.arg(0)?, inst.arg(1)?, inst.arg(2)?, inst.arg(3)?);
                let pointer = match self.pointer(body, of)? {
                    Pointer::Resource { var, element } => self.block(var, element.as_deref())?,
                    other => other,
                };
                let Pointer::Block { shape, length: Some(length), .. } = pointer else {
                    return Err(inst.bad("the length of an array that is in no storage buffer"));
                };
                let (offset, array) = Types::member(self.m, shape.ty, member)?;
                let Parts::Array { stride, len: None, .. } = Types::parts(self.m, array)? else {
                    return Err(inst.bad("the length of no runtime array"));
                };
                if stride == 0 {
                    return Err(inst.bad("an ArrayStride of zero"));
                }
                let bytes = format!("max({length}, ulong({offset})) - {offset}ul");
                self.assign(body, id, ty, &format!("uint(({bytes}) / {stride}ul)"))
            }
            // A copy of a pointer is the pointer.
            83 if matches!(self.m.ty(inst.arg(0)?)?, Type::Pointer { .. }) => {
                let pointer = self.pointer(body, inst.arg(2)?)?;
                body.pointers.insert(inst.arg(1)?, pointer);
                Ok(())
            }
            82 => {
                let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
                let object = self.value(body, inst.arg(2)?)?;
                let composite = self.value(body, inst.arg(3)?)?;
                let path = self.path(ty, inst.rest(4)?)?;
                self.assign(body, id, ty, &composite)?;
                body.line(format!("v{id}{path} = {object};"));
                Ok(())
            }
            78 => {
                let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
                let vector = self.value(body, inst.arg(2)?)?;
                let component = self.value(body, inst.arg(3)?)?;
                let index = self.as_integer(body, inst.arg(4)?, false)?;
                let last = self.width(ty)? - 1;
                self.assign(body, id, ty, &vector)?;
                body.line(format!("v{id}[min({index}, {last}u)] = {component};"));
                Ok(())
            }
            86 => {
                let id = inst.arg(1)?;
                let image = body.handles.get(&inst.arg(2)?).ok_or(inst.bad("no image"))?.image.clone();
                let sampler = body.handles.get(&inst.arg(3)?).ok_or(inst.bad("no sampler"))?.sampler.clone();
                body.handles.insert(id, Handles { image, sampler });
                Ok(())
            }
            100 => {
                let id = inst.arg(1)?;
                let image = body.handles.get(&inst.arg(2)?).ok_or(inst.bad("no image"))?.image.clone();
                body.handles.insert(id, Handles { image, sampler: None });
                Ok(())
            }
            87 | 88 => self.sample(body, inst),
            57 => self.call(body, inst),
            224 => {
                if !self.compute {
                    return Err(Error::Unsupported("OpControlBarrier outside a compute shader".into()));
                }
                body.line("threadgroup_barrier(mem_flags::mem_threadgroup | mem_flags::mem_device);");
                Ok(())
            }
            5380 => {
                if !self.fragment {
                    return Err(inst.bad("a demotion outside a fragment shader"));
                }
                body.line("discard_fragment();");
                Ok(())
            }
            1 => {
                let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
                self.declare(body, ty, &format!("v{id}"))
            }
            op => {
                if !has_result(op) {
                    return Err(Error::Unsupported(crate::names::op_name(op)));
                }
                let (ty, id) = (inst.arg(0)?, inst.arg(1)?);
                let expr = self.expression(body, op, ty, inst.rest(2)?)?;
                self.assign(body, id, ty, &expr)
            }
        }
    }

    /// The support functions that are used.
    pub fn support_source(&self) -> String {
        self.support.iter().map(|name| support::source(name)).collect()
    }
}
