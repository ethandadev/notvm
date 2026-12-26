//! The entry point: what goes into it and comes out of it, around the functions of the module.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use crate::emit::{has_result, Body, Resource, ResourceKind, Writer};
use crate::layout::DescriptorKind;
use crate::parse::{Module, Type};
use crate::types::{Space, Types};
use crate::{cfg, Error, Layout};

/// The largest shader taken, in words: 4 MB.
pub const MAX_WORDS: usize = 1 << 20;
/// How deep types and control flow may nest.
pub const MAX_DEPTH: usize = 64;

/// The function's name in every source.
const ENTRY: &str = "nv_entry";
/// Metal's vertex attributes and the values between the stages.
const MAX_LOCATION: u32 = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Vertex,
    Fragment,
    Compute,
}

#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub stage: Stage,
    /// The entry point's name in the SPIR-V.
    pub entry: &'a str,
    pub layout: &'a Layout,
    /// `SpecId` and the constant's 32 bits. A boolean is 0 or 1. Ids the shader lacks are ignored.
    pub specialization: &'a [(u32, u32)],
}

/// A translated shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msl {
    /// A whole source file. The same input always gives the same text: it is a key of the cache.
    pub source: String,
    /// The function's name in `source`. Never `main`, which Metal does not allow.
    pub entry: String,
    /// Bit `n` is set when the shader reads descriptor set `n`.
    pub sets: u32,
    /// Whether it reads push constants.
    pub push: bool,
    /// The size of a workgroup, for a compute shader; otherwise 1, 1, 1.
    pub workgroup: [u32; 3],
}

fn missing(what: &'static str) -> Error {
    Error::Malformed { word: 0, what }
}

/// What the functions that the entry point reaches use.
#[derive(Default)]
struct Usage {
    /// The functions, each after the ones it calls.
    functions: Vec<u32>,
    globals: BTreeSet<u32>,
    /// Global variables written to, and the member of a block where only one is.
    written: HashSet<(u32, Option<u32>)>,
}

fn visit(
    module: &Module<'_>,
    id: u32,
    usage: &mut Usage,
    path: &mut Vec<u32>,
    done: &mut HashSet<u32>,
) -> Result<(), Error> {
    if done.contains(&id) {
        return Ok(());
    }
    if path.contains(&id) {
        return Err(Error::Unsupported("recursion".into()));
    }
    if path.len() >= MAX_DEPTH {
        return Err(Error::Limit("calls that nest"));
    }
    let function = module.functions.get(&id).ok_or(missing("a call of no function"))?;
    path.push(id);
    // Which global variable a pointer of this function points into.
    let mut roots: HashMap<u32, (u32, Option<u32>)> = HashMap::new();
    for inst in function.blocks.iter().flat_map(|b| &b.body) {
        let mut used = |pointer: u32| {
            if module.globals.contains_key(&pointer) {
                usage.globals.insert(pointer);
            }
        };
        let root = |roots: &HashMap<u32, (u32, Option<u32>)>, pointer: u32| {
            roots.get(&pointer).copied().or_else(|| module.globals.contains_key(&pointer).then_some((pointer, None)))
        };
        match inst.op {
            61 | 68 => used(inst.arg(2)?),
            83 => {
                used(inst.arg(2)?);
                if let Some(found) = root(&roots, inst.arg(2)?) {
                    roots.insert(inst.arg(1)?, found);
                }
            }
            62 => {
                used(inst.arg(0)?);
                usage.written.extend(root(&roots, inst.arg(0)?));
            }
            63 => {
                used(inst.arg(0)?);
                used(inst.arg(1)?);
                usage.written.extend(root(&roots, inst.arg(0)?));
            }
            65 | 66 => {
                let (result, base) = (inst.arg(1)?, inst.arg(2)?);
                used(base);
                if let Some((var, member)) = root(&roots, base) {
                    let first = inst.args.get(3).and_then(|i| module.constants.get(i)).and_then(|c| c.value);
                    let block =
                        module.globals.get(&var).is_some_and(|g| matches!(module.ty(g.ty), Ok(Type::Struct { .. })));
                    let member = member.or(if var == base && block { first } else { None });
                    roots.insert(result, (var, member));
                }
            }
            57 => {
                for &argument in inst.rest(3)? {
                    used(argument);
                    // What a function is given it may write.
                    usage.written.extend(root(&roots, argument));
                }
                visit(module, inst.arg(2)?, usage, path, done)?;
            }
            _ => {}
        }
    }
    path.pop();
    done.insert(id);
    usage.functions.push(id);
    Ok(())
}

/// The descriptors and push constants behind the variables that are used.
fn resources(
    module: &Module<'_>,
    layout: &Layout,
    usage: &Usage,
    msl: &mut Msl,
) -> Result<HashMap<u32, Resource>, Error> {
    let mut out = HashMap::new();
    for &id in &usage.globals {
        let Some(global) = module.globals.get(&id) else { continue };
        if !matches!(global.class, 0 | 2 | 9 | 12) {
            continue;
        }
        if global.class == 9 {
            if layout.push_size() == 0 {
                return Err(Error::Layout("the shader reads push constants and the layout has none"));
            }
            msl.push = true;
            out.insert(id, Resource { element: global.ty, count: None, kind: ResourceKind::Push });
            continue;
        }
        let (element, count) = match *module.ty(global.ty)? {
            Type::Array { elem, len } => (elem, Some(len)),
            Type::RuntimeArray { .. } => return Err(Error::Unsupported("RuntimeDescriptorArray".into())),
            _ => (global.ty, None),
        };
        let set = module.number(id, 34).ok_or(missing("a resource with no DescriptorSet"))?;
        let binding = module.number(id, 33).ok_or(missing("a resource with no Binding"))?;
        let wrong = Error::Descriptor { set, binding };
        let set_layout = layout.sets().get(set as usize).ok_or_else(|| wrong.clone())?;
        let found = set_layout.binding(binding).ok_or_else(|| wrong.clone())?;
        if count.unwrap_or(1) > found.count {
            return Err(wrong);
        }
        let (set_at, offset) = match (layout.set_offset(set), set_layout.offset(binding, 0)) {
            (Some(set_at), Some(offset)) => (set_at, offset),
            _ => return Err(wrong),
        };
        use DescriptorKind as K;
        let kind = if global.class == 0 {
            let fits = match *module.ty(element)? {
                Type::SampledImage { .. } => found.kind == K::CombinedImageSampler,
                Type::Sampler => matches!(found.kind, K::Sampler | K::CombinedImageSampler),
                Type::Image { sampled: 2, .. } => found.kind == K::StorageImage,
                Type::Image { .. } => matches!(found.kind, K::SampledImage | K::CombinedImageSampler),
                _ => return Err(Error::Unsupported("a UniformConstant of this type".into())),
            };
            if !fits {
                return Err(wrong);
            }
            ResourceKind::Image { set_at, offset, kind: found.kind }
        } else {
            let storage = global.class == 12 || module.decoration(element, 3).is_some();
            let fits = match found.kind {
                K::UniformBuffer | K::UniformBufferDynamic => !storage,
                K::StorageBuffer | K::StorageBufferDynamic => storage,
                _ => false,
            };
            if !fits || !matches!(module.ty(element)?, Type::Struct { .. }) {
                return Err(wrong);
            }
            let dynamic = found
                .kind
                .is_dynamic()
                .then(|| Some(layout.dynamic_offset(set)? + set_layout.dynamic_index(binding, 0)? * 4))
                .flatten();
            let space = if storage { Space::Device } else { Space::Constant };
            ResourceKind::Buffer { set_at, offset, dynamic, space }
        };
        msl.sets |= 1 << set;
        out.insert(id, Resource { element, count, kind });
    }
    Ok(out)
}

fn workgroup(module: &Module<'_>, entry: u32) -> Result<[u32; 3], Error> {
    let value = |id: u32| {
        module.constants.get(&id).and_then(|c| c.value).ok_or(Error::Unsupported("this workgroup size".into()))
    };
    let mut size = [1u32; 3];
    for mode in &module.modes {
        if mode.arg(0)? != entry {
            continue;
        }
        match mode.arg(1)? {
            17 => size = [mode.arg(2)?, mode.arg(3)?, mode.arg(4)?],
            38 => size = [value(mode.arg(2)?)?, value(mode.arg(3)?)?, value(mode.arg(4)?)?],
            _ => {}
        }
    }
    // A constant decorated WorkgroupSize goes before the execution mode.
    for &id in &module.constant_order {
        if module.number(id, 11) == Some(25) {
            let inst = module.constants[&id].inst;
            size = [value(inst.arg(2)?)?, value(inst.arg(3)?)?, value(inst.arg(4)?)?];
        }
    }
    let total = size.iter().try_fold(1u32, |total, &n| total.checked_mul(n));
    if total.is_none_or(|total| total == 0 || total > 1024) {
        return Err(Error::Limit("the size of a workgroup"));
    }
    Ok(size)
}

/// One value at a location: its type and the way to it from the variable.
struct Place {
    location: u32,
    ty: u32,
    path: String,
    /// The interpolation's attribute.
    how: &'static str,
}

fn interpolation(flat: bool, linear: bool, centroid: bool, sample: bool) -> &'static str {
    match (flat, linear, centroid, sample) {
        (true, ..) => " [[flat]]",
        (_, true, true, _) => " [[centroid_no_perspective]]",
        (_, true, _, true) => " [[sample_no_perspective]]",
        (_, true, ..) => " [[center_no_perspective]]",
        (_, _, true, _) => " [[centroid_perspective]]",
        (_, _, _, true) => " [[sample_perspective]]",
        _ => "",
    }
}

/// Takes a user variable apart, one scalar or vector a location. Gives the next free location.
fn flatten(
    module: &Module<'_>,
    ty: u32,
    mut location: u32,
    path: &str,
    how: &'static str,
    out: &mut Vec<Place>,
) -> Result<u32, Error> {
    if location >= MAX_LOCATION {
        return Err(Error::Unsupported("a location beyond Metal's 31".into()));
    }
    match module.ty(ty)? {
        Type::Int { .. } | Type::Float | Type::Vector { .. } => {
            // Members with a Location of their own can return to the same places for ever.
            if out.len() >= MAX_LOCATION as usize {
                return Err(Error::Unsupported("two variables at one location".into()));
            }
            out.push(Place { location, ty, path: path.into(), how });
            Ok(location + 1)
        }
        &Type::Matrix { column, cols: len } | &Type::Array { elem: column, len } => {
            for i in 0..len {
                location = flatten(module, column, location, &format!("{path}[{i}]"), how, out)?;
            }
            Ok(location)
        }
        Type::Struct { members } => {
            // With no empty structure every type has a part that takes a place, so the limit above
            // ends every walk, however long an array is.
            if members.is_empty() {
                return Err(Error::Unsupported("an empty structure between stages".into()));
            }
            for (i, &member) in members.iter().enumerate() {
                let i = i as u32;
                location = module.member_number(ty, i, 30).unwrap_or(location);
                if module.member_decoration(ty, i, 31).is_some() {
                    return Err(Error::Unsupported("the Component decoration".into()));
                }
                let has = |d| module.member_decoration(ty, i, d).is_some();
                let own = interpolation(has(14), has(13), has(16), has(17));
                let how = if own.is_empty() { how } else { own };
                location = flatten(module, member, location, &format!("{path}.m{i}"), how, out)?;
            }
            Ok(location)
        }
        _ => Err(Error::Unsupported("this type between stages".into())),
    }
}

/// The entry function around the translated one.
#[derive(Default)]
struct Entry {
    /// Which way a written depth may move.
    depth: &'static str,
    inputs: BTreeMap<u32, String>,
    outputs: BTreeMap<(u32, u32), String>,
    builtin_outputs: Vec<String>,
    parameters: Vec<String>,
    before: String,
    after: String,
}

impl Entry {
    fn builtin_input(
        &mut self,
        writer: &mut Writer<'_, '_>,
        id: u32,
        ty: u32,
        builtin: u32,
        stage: Stage,
    ) -> Result<(), Error> {
        let (metal, attribute) = match (stage, builtin) {
            (Stage::Vertex, 42) => ("uint", "vertex_id"),
            (Stage::Vertex, 43) => ("uint", "instance_id"),
            (Stage::Vertex, 4424) => ("uint", "base_vertex"),
            (Stage::Vertex, 4425) => ("uint", "base_instance"),
            (Stage::Fragment, 15) => ("float4", "position"),
            (Stage::Fragment, 16) => ("float2", "point_coord"),
            (Stage::Fragment, 17) => ("bool", "front_facing"),
            (Stage::Compute, 24) => ("uint3", "threadgroups_per_grid"),
            (Stage::Compute, 26) => ("uint3", "threadgroup_position_in_grid"),
            (Stage::Compute, 27) => ("uint3", "thread_position_in_threadgroup"),
            (Stage::Compute, 28) => ("uint3", "thread_position_in_grid"),
            (Stage::Compute, 29) => ("uint", "thread_index_in_threadgroup"),
            _ => return Err(Error::Unsupported(format!("BuiltIn {builtin} as an input"))),
        };
        let want = writer.types.name(writer.m, ty)?;
        self.parameters.push(format!("{metal} b{id} [[{attribute}]]"));
        let value = if want == metal { format!("b{id}") } else { format!("as_type<{want}>(b{id})") };
        let _ = writeln!(self.before, "    g.v{id} = {value};");
        Ok(())
    }

    fn builtin_output(
        &mut self,
        module: &Module<'_>,
        builtin: u32,
        ty: u32,
        from: &str,
        written: bool,
        stage: Stage,
    ) -> Result<(), Error> {
        // Declared but never written: it must not appear.
        if !written {
            return Ok(());
        }
        match (stage, builtin) {
            (Stage::Vertex, 0) => {
                let _ = writeln!(self.after, "    out.position = {from};");
            }
            (Stage::Vertex, 1) => {
                self.builtin_outputs.push("float point_size [[point_size]];".into());
                let _ = writeln!(self.after, "    out.point_size = {from};");
            }
            (Stage::Vertex, 3) => {
                let &Type::Array { len, .. } = module.ty(ty)? else { return Err(missing("ClipDistance")) };
                if len > 8 {
                    return Err(Error::Limit("clip distances"));
                }
                self.builtin_outputs.push(format!("float clip [[clip_distance]] [{len}];"));
                let _ = writeln!(self.after, "    for (uint i = 0; i < {len}u; i++) out.clip[i] = {from}[i];");
            }
            (Stage::Fragment, 22) => {
                self.builtin_outputs.push(format!("float depth [[depth({})]];", self.depth));
                let _ = writeln!(self.after, "    out.depth = {from};");
            }
            _ => return Err(Error::Unsupported(format!("BuiltIn {builtin} as an output"))),
        }
        Ok(())
    }
}

/// Fills the inputs of the entry point and gathers its outputs.
fn interface(
    writer: &mut Writer<'_, '_>,
    usage: &Usage,
    listed: &BTreeSet<u32>,
    stage: Stage,
    depth: &'static str,
) -> Result<Entry, Error> {
    let module = writer.m;
    let mut entry = Entry { depth, ..Entry::default() };
    for &id in listed {
        let Some(global) = module.globals.get(&id).copied() else { continue };
        if !matches!(global.class, 1 | 3) {
            continue;
        }
        let input = global.class == 1;
        if stage == Stage::Compute && !input {
            return Err(Error::Unsupported("an output of a compute shader".into()));
        }
        let used = usage.globals.contains(&id);
        // An initialiser is a write of the whole variable.
        let written = |member: Option<u32>| {
            global.init.is_some()
                || usage.written.contains(&(id, None))
                || match member {
                    Some(_) => usage.written.contains(&(id, member)),
                    None => usage.written.iter().any(|w| w.0 == id),
                }
        };
        if let Some(builtin) = module.number(id, 11) {
            if input {
                if used {
                    entry.builtin_input(writer, id, global.ty, builtin, stage)?;
                }
            } else {
                let from = format!("g.v{id}");
                entry.builtin_output(module, builtin, global.ty, &from, written(None), stage)?;
            }
            continue;
        }
        // A block of built-ins, such as gl_PerVertex.
        if let Type::Struct { members } = module.ty(global.ty)? {
            if module.member_number(global.ty, 0, 11).is_some() {
                if input && used {
                    return Err(Error::Unsupported("a block of built-ins as an input".into()));
                }
                for (i, &member) in members.iter().enumerate() {
                    let i = i as u32;
                    let Some(builtin) = module.member_number(global.ty, i, 11) else { continue };
                    if !input {
                        let from = format!("g.v{id}.m{i}");
                        entry.builtin_output(module, builtin, member, &from, written(Some(i)), stage)?;
                    }
                }
                continue;
            }
        }
        if module.decoration(id, 31).is_some() {
            return Err(Error::Unsupported("the Component decoration".into()));
        }
        // Inputs that are not read are left out, and outputs of a fragment that are not written.
        if (input && !used) || (!input && stage == Stage::Fragment && !written(None)) {
            continue;
        }
        let has = |d| module.decoration(id, d).is_some();
        let how = interpolation(has(14), has(13), has(16), has(17));
        let mut places = Vec::new();
        let start = module.number(id, 30);
        let first = match (start, module.ty(global.ty)?) {
            (Some(location), _) => location,
            (None, Type::Struct { .. }) if module.member_number(global.ty, 0, 30).is_some() => 0,
            _ => return Err(missing("a variable between stages with no Location")),
        };
        flatten(module, global.ty, first, "", how, &mut places)?;
        let index = module.number(id, 32).unwrap_or(0).min(1);
        for place in places {
            let ty = writer.types.name(module, place.ty)?;
            if ty.starts_with("bool") {
                return Err(missing("a boolean between stages"));
            }
            let Place { location, path, how, .. } = place;
            let integer = ty.starts_with("int") || ty.starts_with("uint");
            let taken = if input {
                let field = match stage {
                    Stage::Vertex => format!("{ty} l{location} [[attribute({location})]];"),
                    Stage::Fragment => {
                        let how = if integer { " [[flat]]" } else { how };
                        format!("{ty} l{location} [[user(locn{location})]]{how};")
                    }
                    Stage::Compute => return Err(missing("an input of a compute shader")),
                };
                let _ = writeln!(entry.before, "    g.v{id}{path} = in.l{location};");
                entry.inputs.insert(location, field).is_some()
            } else {
                let field = match stage {
                    Stage::Vertex => format!("{ty} l{location} [[user(locn{location})]];"),
                    _ if index == 0 => format!("{ty} l{location} [[color({location})]];"),
                    _ => format!("{ty} l{location}_1 [[color({location}), index(1)]];"),
                };
                let suffix = if index == 0 { "" } else { "_1" };
                let _ = writeln!(entry.after, "    out.l{location}{suffix} = g.v{id}{path};");
                entry.outputs.insert((location, index), field).is_some()
            };
            if taken {
                return Err(Error::Unsupported("two variables at one location".into()));
            }
        }
    }
    Ok(entry)
}

/// Translates one entry point.
///
/// The source follows [`crate::layout`]; [`crate::reference`] has the bench's shaders as they must
/// behave. In a vertex shader it negates the `y` of the position at the end, because Vulkan's clip
/// space points down and Metal's up; the driver leaves viewports and winding alone.
pub fn translate(words: &[u32], options: &Options<'_>) -> Result<Msl, Error> {
    if words.len() > MAX_WORDS {
        return Err(Error::Limit("words"));
    }
    let module = Module::parse(words, options.specialization)?;
    let stage = options.stage;
    let model = match stage {
        Stage::Vertex => 0,
        Stage::Fragment => 4,
        Stage::Compute => 5,
    };
    let point =
        module.entries.iter().find(|e| e.model == model && e.name == options.entry.as_bytes()).ok_or(Error::NoEntry)?;
    let main = point.function;

    let mut usage = Usage::default();
    visit(&module, main, &mut usage, &mut Vec::new(), &mut HashSet::new())?;

    let mut msl = Msl { source: String::new(), entry: ENTRY.into(), sets: 0, push: false, workgroup: [1; 3] };
    if stage == Stage::Compute {
        msl.workgroup = workgroup(&module, main)?;
    }
    let mut early = "";
    let mut depth = "any";
    for mode in &module.modes {
        if mode.arg(0)? != main {
            continue;
        }
        match mode.arg(1)? {
            6 => return Err(Error::Unsupported("PixelCenterInteger".into())),
            8 => return Err(Error::Unsupported("OriginLowerLeft".into())),
            9 => early = "[[early_fragment_tests]] ",
            11 => return Err(Error::Unsupported("Xfb".into())),
            14 => depth = "greater",
            15 => depth = "less",
            _ => {}
        }
    }

    let resources = resources(&module, options.layout, &usage, &mut msl)?;
    // No statement is longer than a few names, so this is far above what a real shader needs.
    let most = 1 << 16 | words.len().saturating_mul(192);
    let check = |length: usize| if length > most { Err(Error::Limit("the size of the output")) } else { Ok(()) };
    let mut writer = Writer {
        m: &module,
        layout: options.layout,
        types: Types::default(),
        support: BTreeSet::new(),
        resources,
        compute: stage == Stage::Compute,
        fragment: stage == Stage::Fragment,
    };
    writer.types.most = most;

    let mut globals = String::new();
    let mut start = String::new();
    if !writer.resources.is_empty() {
        globals.push_str("    constant uchar* root;\n");
        start.push_str("    g.root = root;\n");
    }
    if module.has_kill && writer.fragment {
        globals.push_str("    bool killed;\n");
    }

    // Constants that are no single number, and the operations on specialization constants.
    let nowhere = Body::default();
    for &id in &module.constant_order {
        let constant = module.constants[&id];
        if constant.value.is_some() {
            continue;
        }
        let ty = writer.types.name(&module, constant.ty)?;
        let value = match constant.inst.op {
            44 | 51 => writer.expression(&nowhere, 80, constant.ty, constant.inst.rest(2)?)?,
            52 => {
                let op = u16::try_from(constant.inst.arg(2)?).map_err(|_| constant.inst.bad("no opcode"))?;
                writer.expression(&nowhere, op, constant.ty, constant.inst.rest(3)?)?
            }
            _ => "{}".into(),
        };
        let _ = writeln!(globals, "    {ty} c{id};");
        let _ = writeln!(start, "    g.c{id} = {value};");
        check(start.len())?;
    }

    let mut kernel = String::new();
    let mut listed: BTreeSet<u32> = usage.globals.clone();
    // The entry point's interface: its outputs count even where no instruction names them.
    let outputs = point.interface.iter().filter(|id| module.globals.get(id).is_some_and(|g| g.class == 3));
    listed.extend(outputs);
    for &id in &listed {
        let Some(global) = module.globals.get(&id).copied() else { continue };
        let space = match global.class {
            1 | 3 | 6 => "",
            4 => "threadgroup ",
            _ => continue,
        };
        if module.types.get(&global.ty).is_some_and(|t| t.size > 1 << 20) {
            return Err(Error::Limit("the size of a variable"));
        }
        let ty = writer.types.name(&module, global.ty)?;
        if global.class == 4 {
            if stage != Stage::Compute || global.init.is_some() {
                return Err(Error::Unsupported("this Workgroup variable".into()));
            }
            let _ = writeln!(globals, "    {space}{ty}* v{id};");
            let _ = writeln!(kernel, "    threadgroup {ty} w{id};");
            let _ = writeln!(start, "    g.v{id} = &w{id};");
        } else {
            let _ = writeln!(globals, "    {ty} v{id};");
            if let Some(init) = global.init {
                let value = writer.value(&nowhere, init)?;
                let _ = writeln!(start, "    g.v{id} = {value};");
            }
        }
    }

    let mut functions = String::new();
    for &id in &usage.functions {
        let function = &module.functions[&id];
        let void = matches!(module.ty(function.ret)?, Type::Void);
        let ret = writer.types.name(&module, function.ret)?;
        let mut body = Body::new(if void { "return;" } else { "return {};" });
        for inst in function.blocks.iter().flat_map(|b| &b.body) {
            if !has_result(inst.op) || matches!(inst.op, 5380 | 317) {
                continue;
            }
            let (ty, result) = (inst.arg(0)?, inst.arg(1)?);
            let clash = module.constants.contains_key(&result)
                || module.globals.contains_key(&result)
                || module.types.contains_key(&result);
            if result >= MAX_WORDS as u32 || clash || body.values.insert(result, ty).is_some() {
                return Err(inst.bad("an id defined twice"));
            }
        }
        let mut signature = format!("static {ret} f{id}(thread Globals& g");
        for &(param, ty) in &function.params {
            let text = match *module.ty(ty)? {
                Type::Pointer { class: 7 | 6, pointee } => writer.parameter(&mut body, param, pointee)?,
                Type::Pointer { .. } => return Err(Error::Unsupported("VariablePointers (a pointer argument)".into())),
                _ => {
                    body.values.insert(param, ty);
                    format!("{} v{param}", writer.types.name(&module, ty)?)
                }
            };
            let _ = write!(signature, ", {text}");
        }
        cfg::write(&mut writer, function, &mut body)?;
        let go = if body.code.contains("go = ") { "    uint go = 0u;\n" } else { "" };
        let _ = write!(functions, "{signature}) {{\n{go}{}{}}}\n", body.declarations, body.code);
        check(functions.len() + writer.types.source.len())?;
    }

    let interface = interface(&mut writer, &usage, &listed, stage, depth)?;
    let mut source = String::from("#include <metal_stdlib>\n");
    // Metal's compiler takes it that there is neither not-a-number nor infinity, unless told so.
    let math = if module.special_floats { "safe" } else { "relaxed" };
    let _ = writeln!(source, "#pragma METAL fp math_mode({math})");
    // For the whole shader: Metal says this of a scope, not of one operation.
    if module.no_contraction {
        source.push_str("#pragma METAL fp contract(off)\n");
    }
    source.push_str("using namespace metal;\n\n");
    source.push_str(&writer.support_source());
    source.push_str(&writer.types.source);
    let _ = write!(source, "struct Globals {{\n{globals}}};\n{functions}");

    let mut parameters = Vec::new();
    if !interface.inputs.is_empty() {
        source.push_str("struct In {\n");
        for field in interface.inputs.values() {
            let _ = writeln!(source, "    {field}");
        }
        source.push_str("};\n");
        parameters.push("In in [[stage_in]]".to_string());
    }
    if !writer.resources.is_empty() {
        parameters.push("constant uchar* root [[buffer(0)]]".into());
    }
    parameters.extend(interface.parameters);

    let has_outputs = stage == Stage::Vertex || !interface.outputs.is_empty() || !interface.builtin_outputs.is_empty();
    if has_outputs {
        source.push_str("struct Out {\n");
        if stage == Stage::Vertex {
            source.push_str("    float4 position [[position]];\n");
        }
        for field in interface.outputs.values().chain(&interface.builtin_outputs) {
            let _ = writeln!(source, "    {field}");
        }
        source.push_str("};\n");
    }
    let kind = match stage {
        Stage::Vertex => "vertex",
        Stage::Fragment => "fragment",
        Stage::Compute => "kernel",
    };
    let returns = if has_outputs { "Out" } else { "void" };
    let _ = writeln!(source, "{early}{kind} {returns} {ENTRY}({}) {{", parameters.join(", "));
    source.push_str(&kernel);
    source.push_str("    Globals g = {};\n");
    source.push_str(&start);
    source.push_str(&interface.before);
    let _ = writeln!(source, "    f{main}(g);");
    if has_outputs {
        source.push_str("    Out out = {};\n");
        source.push_str(&interface.after);
        if stage == Stage::Vertex {
            // Vulkan's clip space points down, Metal's up.
            source.push_str("    out.position.y = -out.position.y;\n");
        }
        source.push_str("    return out;\n");
    }
    source.push_str("}\n");
    check(source.len())?;
    msl.source = source;
    Ok(msl)
}
