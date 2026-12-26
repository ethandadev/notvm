//! Types in Metal's words, and the bytes of blocks.
//!
//! A value that a shader holds has the Metal type of its SPIR-V type. A block in a buffer has no
//! Metal type at all: it is reached by address, and every member is read and written at its
//! `Offset`, every array element at its `ArrayStride`, every column or row at its `MatrixStride`.
//! Vectors are read as packed ones, so no rule of Metal's about alignment moves anything.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use crate::parse::{Module, Type};
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Space {
    Thread,
    Threadgroup,
    Constant,
    Device,
}

impl Space {
    pub fn word(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Threadgroup => "threadgroup",
            Self::Constant => "constant",
            Self::Device => "device",
        }
    }
}

/// Where the parts of a value in a block are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shape {
    pub ty: u32,
    /// The stride of the matrices inside, and which way they lie.
    pub matrix_stride: u32,
    pub row_major: bool,
    /// The bytes between a vector's components: 4, or the matrix's stride for a column of a
    /// row-major one.
    pub step: u32,
}

impl Shape {
    pub fn of(ty: u32) -> Self {
        Self { ty, matrix_stride: 0, row_major: false, step: 4 }
    }
}

/// What a shape is made of, one level down.
pub(crate) enum Parts {
    Scalar,
    /// `n` components, `step` bytes apart.
    Vector {
        elem: u32,
        n: u32,
    },
    /// Columns: each one's offset, and its shape.
    Matrix {
        column: Shape,
        cols: u32,
        between: u32,
    },
    Array {
        elem: Shape,
        len: Option<u32>,
        stride: u32,
    },
    Struct {
        members: Vec<(u32, Shape)>,
    },
}

/// The types written so far, and the functions that read and write blocks.
#[derive(Default)]
pub(crate) struct Types {
    pub source: String,
    /// The bytes `source` may reach.
    pub most: usize,
    named: HashSet<u32>,
    helpers: HashMap<(Shape, Space, bool), String>,
    conversions: HashMap<(u32, u32), String>,
}

fn missing(what: &'static str) -> Error {
    Error::Malformed { word: 0, what }
}

impl Types {
    /// The Metal name of a type of values, declaring it first where that is needed.
    pub fn name(&mut self, module: &Module<'_>, id: u32) -> Result<String, Error> {
        Ok(match module.ty(id)? {
            Type::Void => "void".into(),
            Type::Bool => "bool".into(),
            Type::Int { signed: true } => "int".into(),
            Type::Int { signed: false } => "uint".into(),
            Type::Float => "float".into(),
            &Type::Vector { elem, n } => format!("{}{n}", self.name(module, elem)?),
            &Type::Matrix { column, cols } => {
                let &Type::Vector { n, .. } = module.ty(column)? else { return Err(missing("a matrix")) };
                format!("float{cols}x{n}")
            }
            &Type::Array { elem, len } => {
                if !self.named.contains(&id) {
                    let elem = self.name(module, elem)?;
                    let _ = writeln!(self.source, "typedef array<{elem}, {len}> a{id};");
                    self.named.insert(id);
                }
                format!("a{id}")
            }
            Type::Struct { members } => {
                if !self.named.contains(&id) {
                    let mut fields = String::new();
                    for (i, &member) in members.iter().enumerate() {
                        let member = self.name(module, member)?;
                        let _ = write!(fields, " {member} m{i};");
                    }
                    let _ = writeln!(self.source, "struct s{id} {{{fields} }};");
                    self.named.insert(id);
                }
                format!("s{id}")
            }
            Type::RuntimeArray { .. } => return Err(Error::Unsupported("a whole runtime array".into())),
            Type::Image { .. } | Type::Sampler | Type::SampledImage { .. } => {
                return Err(Error::Unsupported("an image or sampler held as a value".into()))
            }
            Type::Pointer { .. } => return Err(Error::Unsupported("VariablePointers".into())),
            Type::Function => return Err(missing("a function type as a value")),
        })
    }

    /// `value`, of type `from`, as the type `to` that is made the same way: `OpCopyLogical`.
    pub fn convert(&mut self, module: &Module<'_>, to: u32, from: u32, value: &str) -> Result<String, Error> {
        if to == from {
            return Ok(value.into());
        }
        if let Some(name) = self.conversions.get(&(to, from)) {
            return Ok(format!("{name}({value})"));
        }
        let (to_name, from_name) = (self.name(module, to)?, self.name(module, from)?);
        let body = match (module.ty(to)?, module.ty(from)?) {
            (Type::Struct { members: a }, Type::Struct { members: b }) if a.len() == b.len() => {
                let mut body = String::new();
                for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
                    let part = self.convert(module, a, b, &format!("v.m{i}"))?;
                    let _ = writeln!(body, "    r.m{i} = {part};");
                }
                body
            }
            (&Type::Array { elem: a, len }, &Type::Array { elem: b, len: other }) if len == other => {
                let part = self.convert(module, a, b, "v[i]")?;
                format!("    for (uint i = 0; i < {len}u; i++) {{ r[i] = {part}; }}\n")
            }
            _ => return Err(missing("a logical copy between unlike types")),
        };
        let name = format!("cv{}", self.conversions.len());
        let _ = writeln!(
            self.source,
            "static {to_name} {name}({from_name} v) {{\n    {to_name} r = {{}};\n{body}    return r;\n}}"
        );
        self.conversions.insert((to, from), name.clone());
        Ok(format!("{name}({value})"))
    }

    /// The parts of a value in a block.
    pub fn parts(module: &Module<'_>, shape: Shape) -> Result<Parts, Error> {
        Ok(match module.ty(shape.ty)? {
            Type::Bool | Type::Int { .. } | Type::Float => Parts::Scalar,
            &Type::Vector { elem, n } => Parts::Vector { elem, n },
            &Type::Matrix { column, cols } => {
                let &Type::Vector { n: rows, .. } = module.ty(column)? else { return Err(missing("a matrix")) };
                let stride = shape.matrix_stride;
                if stride == 0 || stride > 1 << 16 {
                    return Err(missing("a matrix in a block with no usable MatrixStride"));
                }
                let _ = rows;
                let (between, step) = if shape.row_major { (4, stride) } else { (stride, 4) };
                Parts::Matrix { column: Shape { step, ..Shape::of(column) }, cols, between }
            }
            &Type::Array { elem, len } => Self::array(module, shape, elem, Some(len))?,
            &Type::RuntimeArray { elem } => Self::array(module, shape, elem, None)?,
            Type::Struct { members } => {
                let mut parts = Vec::with_capacity(members.len());
                for i in 0..members.len() {
                    parts.push(Self::member(module, shape.ty, i as u32)?);
                }
                Parts::Struct { members: parts }
            }
            _ => return Err(Error::Unsupported("an opaque type in a block".into())),
        })
    }

    fn array(module: &Module<'_>, shape: Shape, elem: u32, len: Option<u32>) -> Result<Parts, Error> {
        let stride = module.number(shape.ty, 6).ok_or(missing("an array in a block with no ArrayStride"))?;
        if stride > 1 << 28 {
            return Err(Error::Limit("an array stride"));
        }
        Ok(Parts::Array { elem: Shape { ty: elem, step: 4, ..shape }, len, stride })
    }

    /// The offset and shape of one member of a block's structure.
    pub fn member(module: &Module<'_>, id: u32, i: u32) -> Result<(u32, Shape), Error> {
        let Type::Struct { members } = module.ty(id)? else { return Err(missing("not a structure")) };
        let &ty = members.get(i as usize).ok_or(missing("a structure has no such member"))?;
        let offset = module.member_number(id, i, 35).ok_or(missing("a member of a block with no Offset"))?;
        if offset > 1 << 28 {
            return Err(Error::Limit("a member offset"));
        }
        // Only a matrix, or an array of them, has a use for these. Keeping them for another type
        // would write its functions once for every value they take.
        let mut inner = ty;
        while let &(Type::Array { elem, .. } | Type::RuntimeArray { elem }) = module.ty(inner)? {
            inner = elem;
        }
        if !matches!(module.ty(inner)?, Type::Matrix { .. }) {
            return Ok((offset, Shape::of(ty)));
        }
        let shape = Shape {
            matrix_stride: module.member_number(id, i, 7).unwrap_or(0),
            row_major: module.member_decoration(id, i, 4).is_some(),
            ..Shape::of(ty)
        };
        Ok((offset, shape))
    }

    /// An expression that reads the value at `at`, a pointer to bytes.
    pub fn load(&mut self, module: &Module<'_>, shape: Shape, space: Space, at: &str) -> Result<String, Error> {
        let word = space.word();
        // The parts of a structure are only needed to write its function, once.
        if let Type::Struct { .. } = module.ty(shape.ty)? {
            return Ok(format!("{}({at})", self.helper(module, shape, space, false)?));
        }
        Ok(match Self::parts(module, shape)? {
            Parts::Scalar => {
                if matches!(module.ty(shape.ty)?, Type::Bool) {
                    format!("(*reinterpret_cast<{word} uint*>({at}) != 0u)")
                } else {
                    let ty = self.name(module, shape.ty)?;
                    format!("(*reinterpret_cast<{word} {ty}*>({at}))")
                }
            }
            Parts::Vector { elem, n } => {
                let elem = self.name(module, elem)?;
                if elem == "bool" {
                    return Err(missing("booleans in a block"));
                }
                if shape.step == 4 {
                    format!("{elem}{n}(*reinterpret_cast<{word} packed_{elem}{n}*>({at}))")
                } else {
                    let all: Vec<String> = (0..n)
                        .map(|i| {
                            format!(
                                "*reinterpret_cast<{word} {elem}*>({at} + {})",
                                u64::from(i) * u64::from(shape.step)
                            )
                        })
                        .collect();
                    format!("{elem}{n}({})", all.join(", "))
                }
            }
            _ => format!("{}({at})", self.helper(module, shape, space, false)?),
        })
    }

    /// Statements that write `value` at `at`.
    pub fn store(
        &mut self,
        module: &Module<'_>,
        shape: Shape,
        space: Space,
        at: &str,
        value: &str,
    ) -> Result<String, Error> {
        if space != Space::Device {
            return Err(missing("a store into constant memory"));
        }
        if let Type::Struct { .. } = module.ty(shape.ty)? {
            return Ok(format!("{}({at}, {value});", self.helper(module, shape, space, true)?));
        }
        Ok(match Self::parts(module, shape)? {
            Parts::Scalar => {
                if matches!(module.ty(shape.ty)?, Type::Bool) {
                    format!("*reinterpret_cast<device uint*>({at}) = uint({value});")
                } else {
                    let ty = self.name(module, shape.ty)?;
                    format!("*reinterpret_cast<device {ty}*>({at}) = {value};")
                }
            }
            Parts::Vector { elem, n } => {
                let elem = self.name(module, elem)?;
                if elem == "bool" {
                    return Err(missing("booleans in a block"));
                }
                if shape.step == 4 {
                    format!("*reinterpret_cast<device packed_{elem}{n}*>({at}) = packed_{elem}{n}({value});")
                } else {
                    let all: Vec<String> = (0..n)
                        .map(|i| {
                            let at = format!("{at} + {}", u64::from(i) * u64::from(shape.step));
                            format!("*reinterpret_cast<device {elem}*>({at}) = ({value})[{i}];")
                        })
                        .collect();
                    all.join(" ")
                }
            }
            _ => format!("{}({at}, {value});", self.helper(module, shape, space, true)?),
        })
    }

    /// The function that reads or writes a matrix, an array or a structure, made once.
    fn helper(&mut self, module: &Module<'_>, shape: Shape, space: Space, store: bool) -> Result<String, Error> {
        if let Some(name) = self.helpers.get(&(shape, space, store)) {
            return Ok(name.clone());
        }
        let ty = self.name(module, shape.ty)?;
        let word = space.word();
        let mut body = String::new();
        // Inner helpers are written while this body is built, so that they come before it.
        let mut part = |types: &mut Self, shape: Shape, at: String, value: &str| -> Result<(), Error> {
            if store {
                let line = types.store(module, shape, space, &at, value)?;
                let _ = writeln!(body, "    {line}");
            } else {
                let read = types.load(module, shape, space, &at)?;
                let _ = writeln!(body, "    {value} = {read};");
            }
            Ok(())
        };
        let value = if store { "v" } else { "r" };
        match Self::parts(module, shape)? {
            Parts::Matrix { column, cols, between } => {
                for c in 0..cols {
                    let at = format!("p + {}", u64::from(c) * u64::from(between));
                    part(self, column, at, &format!("{value}[{c}]"))?;
                }
            }
            Parts::Struct { members } => {
                for (i, (offset, member)) in members.into_iter().enumerate() {
                    part(self, member, format!("p + {offset}"), &format!("{value}.m{i}"))?;
                }
            }
            Parts::Array { elem, len: Some(len), stride } => {
                let mut inner = String::new();
                let at = format!("p + ulong(i) * {stride}");
                if store {
                    inner.push_str(&self.store(module, elem, space, &at, "v[i]")?);
                } else {
                    let read = self.load(module, elem, space, &at)?;
                    let _ = write!(inner, "r[i] = {read};");
                }
                let _ = writeln!(body, "    for (uint i = 0; i < {len}u; i++) {{ {inner} }}");
            }
            _ => return Err(Error::Unsupported("a whole runtime array".into())),
        }
        let name = format!("{}{}", if store { "st" } else { "ld" }, self.helpers.len());
        if store {
            let _ = writeln!(self.source, "static void {name}({word} uchar* p, {ty} v) {{\n{body}}}");
        } else {
            let _ = writeln!(
                self.source,
                "static {ty} {name}({word} uchar* p) {{\n    {ty} r = {{}};\n{body}    return r;\n}}"
            );
        }
        if self.source.len() > self.most {
            return Err(Error::Limit("the size of the output"));
        }
        self.helpers.insert((shape, space, store), name.clone());
        Ok(name)
    }
}
