#!/usr/bin/env python3
"""Writes the decoder's types from the published XML.

    python3 -I tools/venus-gen/venus-gen.py XMLDIR          # writes crates/notvm-venus/src/generated/
    python3 -I tools/venus-gen/venus-gen.py XMLDIR --check  # says whether what is committed is what it writes

XMLDIR holds vk.xml, VK_EXT_command_serialization.xml and VK_MESA_venus_protocol.xml (the `xmls`
folder of venus-protocol). Only the standard library is used, and `rustfmt` to format the output.

The wire layout follows venus-protocol's; the code here is our own. In short: a value of fewer than
four bytes takes four, a pointer is a word of eight bytes (0 or 1), an array has its length in front
as a word of eight bytes (0 when the pointer is null), arrays of bytes are padded to four, a chain
of structures writes every type from the outside in and then every body from the inside out, and of
a structure the guest wants filled it sends only the types, the array lengths, the handles and the
counts.
"""

import hashlib
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE.parent.parent / "crates" / "notvm-venus" / "src" / "generated"
SOURCES = ["vk.xml", "VK_EXT_command_serialization.xml", "VK_MESA_venus_protocol.xml"]

SCALARS = {
    "uint8_t": "u8",
    "uint16_t": "u16",
    "int32_t": "i32",
    "uint32_t": "u32",
    "int64_t": "i64",
    "uint64_t": "u64",
    "float": "f32",
    "double": "f64",
    "size_t": "u64",
    "char": "u8",
    "int": "i32",
}

# Written by hand in `codec.rs`: a tag and a member.
UNIONS = {"VkClearColorValue", "VkClearValue"}

KEYWORDS = {"type", "ref", "box", "match", "move", "loop", "in", "fn", "use", "mod"}


def wanted(element):
    api = element.get("api")
    return api is None or "vulkan" in api.split(",")


def snake(name):
    name = re.sub(r"^p{1,2}(?=[A-Z])", "", name)
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    name = name.lower()
    return "r#" + name if name in KEYWORDS else name


class Var:
    def __init__(self, element):
        self.type = element.findtext("type")
        self.name = element.findtext("name")
        text = []
        if element.text:
            text.append(element.text)
        for child in element:
            if child.tag != "comment":
                text.append(child.text or "")
            text.append(child.tail or "")
        text = "".join(text)
        self.pointers = text.count("*")
        self.const = (element.text or "").strip().startswith("const")
        self.dims = re.findall(r"\[\s*([A-Za-z0-9_]+)\s*\]", text)
        length = element.get("altlen") or element.get("len")
        self.lens = length.split(",") if length else []
        self.optional = (element.get("optional") or "").split(",")
        self.loose = element.get("noautovalidity") == "true"
        self.values = element.get("values")
        self.field = snake(self.name)


class Type:
    def __init__(self, name, category):
        self.name = name
        self.category = category
        self.members = []
        self.extends = []
        self.base = None
        self.parent = None


class Registry:
    def __init__(self, folder):
        self.types = {}
        self.aliases = {}
        self.commands = {}
        self.command_aliases = {}
        self.constants = {}
        self.stypes = {}
        self.command_numbers = {}
        self.provided = {}
        roots = [ET.parse(folder / name).getroot() for name in SOURCES]
        for root in roots:
            self.load_types(root)
            self.load_enums(root)
            self.load_commands(root)
            self.load_requirements(root)

    def load_types(self, root):
        for element in root.findall("types/type"):
            if not wanted(element):
                continue
            category = element.get("category")
            name = element.get("name") or element.findtext("name")
            if name is None:
                continue
            if element.get("alias"):
                self.aliases[name] = element.get("alias")
                continue
            kind = Type(name, category)
            if category in ("struct", "union"):
                kind.members = [Var(m) for m in element.findall("member") if wanted(m)]
                if element.get("structextends"):
                    kind.extends = element.get("structextends").split(",")
            elif category in ("basetype", "bitmask"):
                kind.base = element.findtext("type")
            elif category == "handle":
                kind.parent = element.get("parent")
            self.types[name] = kind

    def load_enums(self, root):
        for block in root.findall("enums"):
            name = block.get("name")
            if block.get("bitwidth") == "64" and name in self.types:
                self.types[name].base = "uint64_t"
            for value in block.findall("enum"):
                if name == "API Constants" or block.get("type") == "constants":
                    self.constants[value.get("name")] = value.get("value")
                elif name == "VkStructureType" and value.get("value"):
                    self.stypes[value.get("name")] = int(value.get("value"), 0)
                elif name == "VkCommandTypeEXT" and value.get("value"):
                    self.command_numbers[value.get("name")] = int(value.get("value"), 0)

    def load_commands(self, root):
        for element in root.findall("commands/command"):
            if not wanted(element):
                continue
            if element.get("alias"):
                self.command_aliases[element.get("name")] = element.get("alias")
                continue
            proto = element.find("proto")
            name = proto.findtext("name")
            params = [Var(p) for p in element.findall("param") if wanted(p)]
            self.commands[name] = (proto.findtext("type"), params)

    def load_requirements(self, root):
        groups = []
        for feature in root.findall("feature"):
            if wanted(feature) and float(feature.get("number")) <= 1.4:
                groups.append(("core", None, feature))
        for extension in root.findall("extensions/extension"):
            groups.append((extension.get("name"), extension.get("number"), extension))
        for group, number, element in groups:
            names = self.provided.setdefault(group, set())
            for require in element.findall("require"):
                if not wanted(require):
                    continue
                for item in require:
                    if item.tag == "type":
                        names.add(item.get("name"))
                    elif item.tag == "enum" and item.get("extends") == "VkStructureType":
                        if item.get("alias"):
                            continue
                        if item.get("value"):
                            value = int(item.get("value"), 0)
                        else:
                            ext = int(item.get("extnumber") or number)
                            value = 1_000_000_000 + (ext - 1) * 1000 + int(item.get("offset"))
                            if item.get("dir") == "-":
                                value = -value
                        self.stypes[item.get("name")] = value

    def resolve(self, name):
        while name in self.aliases:
            name = self.aliases[name]
        return name

    def type(self, name):
        return self.types.get(self.resolve(name))

    def category(self, name):
        kind = self.type(name)
        if kind is None:
            return None
        return kind.category

    def scalar(self, name):
        """The Rust type of a type that is a plain number, or None."""
        name = self.resolve(name)
        if name in SCALARS:
            return SCALARS[name]
        kind = self.types.get(name)
        if kind is None:
            return None
        if kind.category == "basetype":
            return self.scalar(kind.base) if kind.base else None
        if kind.category == "enum":
            return "u64" if kind.base == "uint64_t" else "i32"
        if kind.category == "bitmask":
            return "u64" if self.resolve(kind.base) == "VkFlags64" else "u32"
        return None

    def constant(self, name):
        value = self.constants.get(name, name)
        return int(value, 0)

    def stype_of(self, name):
        kind = self.type(name)
        for member in kind.members:
            if member.name == "sType" and member.values:
                return self.stypes.get(member.values)
        return None


class Generator:
    def __init__(self, registry, commands, extensions):
        self.reg = registry
        self.commands = commands
        allowed = set(registry.provided.get("core", ()))
        for extension in ["VK_MESA_venus_protocol", *extensions]:
            allowed |= registry.provided[extension]
        self.allowed = {registry.resolve(n) for n in allowed}
        self.structs = []
        self.chains = {}
        self.partial = set()
        self.collect()

    # What is reached.

    def serializable(self, name, seen=()):
        kind = self.reg.type(name)
        if kind is None:
            return self.reg.scalar(name) is not None
        if self.reg.scalar(name) is not None or kind.category == "handle" or kind.name in UNIONS:
            return True
        if kind.category != "struct":
            return False
        if kind.name in seen:
            return True
        for member in kind.members:
            if member.name in ("sType", "pNext"):
                continue
            if member.type == "void":
                if not member.lens:
                    return False
            elif not self.serializable(member.type, (*seen, kind.name)):
                return False
        return True

    def collect(self):
        todo = []
        outputs = []
        for name in self.commands:
            _, params = self.reg.commands[name]
            for param in params:
                if param.type == "VkAllocationCallbacks":
                    continue
                if self.reg.category(param.type) == "struct":
                    todo.append(self.reg.resolve(param.type))
                    if self.is_out(param):
                        outputs.append(self.reg.resolve(param.type))
        reached = set()
        while todo:
            name = todo.pop()
            if name in reached:
                continue
            reached.add(name)
            kind = self.reg.types[name]
            for member in kind.members:
                if member.name != "pNext" and self.reg.category(member.type) == "struct":
                    todo.append(self.reg.resolve(member.type))
            if self.reg.stype_of(name) is None:
                continue
            chain = [
                other
                for other, candidate in self.reg.types.items()
                if candidate.category == "struct"
                and name in [self.reg.resolve(e) for e in candidate.extends]
                and other in self.allowed
            ]
            for other in chain:
                if not self.serializable(other):
                    raise ValueError(f"{other} may be chained to {name} and cannot be written")
            self.chains[name] = chain
            todo.extend(chain)
        self.structs = [n for n in self.reg.types if n in reached]
        todo = outputs
        while todo:
            name = todo.pop()
            if name in self.partial:
                continue
            self.partial.add(name)
            for member in self.reg.types[name].members:
                if member.name != "pNext" and self.reg.category(member.type) == "struct":
                    todo.append(self.reg.resolve(member.type))
            todo.extend(self.chains.get(name, ()))

    def is_out(self, param):
        return param.pointers == 1 and not param.const

    def has_handles(self, name, seen=()):
        name = self.reg.resolve(name)
        kind = self.reg.types.get(name)
        if kind is None:
            return False
        if kind.category == "handle":
            return True
        if kind.category != "struct" or name in seen:
            return False
        seen = (*seen, name)
        if any(self.has_handles(m.type, seen) for m in kind.members if m.name != "pNext"):
            return True
        return any(self.has_handles(n, seen) for n in self.chains.get(name, ()))

    def handle_kind(self, name):
        return "Kind::" + self.reg.resolve(name)[2:]

    # Members of a structure.

    def element(self, type_name):
        scalar = self.reg.scalar(type_name)
        if scalar:
            return scalar
        if self.reg.category(type_name) == "handle":
            return "u64"
        return self.reg.resolve(type_name)

    def shape(self, var):
        """How a member or an input parameter is kept."""
        if var.type == "uint16_t" and (var.dims or var.pointers):
            raise ValueError(f"an array of uint16_t is packed on the wire, which is not written: {var.name}")
        if var.dims:
            assert len(var.dims) == 1, var.name
            return "fixed"
        if var.type == "void":
            assert var.lens and var.pointers == 1, var.name
            return "blob"
        if var.pointers == 2:
            assert var.type == "char", var.name
            return "strings"
        if var.pointers == 1:
            if var.lens == ["null-terminated"]:
                return "string"
            if var.lens and var.lens[0] != "1":
                return "blob" if self.element(var.type) == "u8" else "array"
            return "optional" if var.optional[0] == "true" or var.loose else "boxed"
        if self.reg.category(var.type) == "handle":
            return "handle"
        return "value"

    def rust_type(self, var):
        shape = self.shape(var)
        element = self.element(var.type) if var.type != "void" else "u8"
        return {
            "fixed": f"Vec<{element}>",
            "blob": "Vec<u8>",
            "strings": "Vec<Vec<u8>>",
            "string": "Option<Vec<u8>>",
            "array": f"Vec<{element}>",
            "optional": f"Option<Box<{element}>>",
            "boxed": f"Box<{element}>",
            "handle": "u64",
            "value": element,
        }[shape]

    def count_expression(self, var, prefix):
        """The number of elements an array has when it is there, as a Rust expression of u64."""
        expression = var.lens[0]

        def name(match):
            word = match.group(0)
            parts = re.split(r"::|->", word)
            return f"{prefix}{'.'.join(snake(p) for p in parts)} as u64"

        if re.fullmatch(r"[A-Za-z_]\w*((::|->)\w+)*", expression):
            return name(re.match(r".*", expression))
        match = re.fullmatch(r"codeSize / 4", expression)
        if match:
            return f"{prefix}code_size / 4"
        if expression == "(rasterizationSamples + 31) / 32":
            # The field is the guest's i32: its bits, so that -1 cannot overflow.
            return f"u64::from({prefix}rasterization_samples as u32).div_ceil(32)"
        if expression == "(samples + 31) / 32":
            # The field is the guest's i32: its bits, so that -1 cannot overflow.
            return f"u64::from({prefix}samples as u32).div_ceil(32)"
        raise ValueError(f"a length we cannot read: {expression} of {var.name}")

    def required(self, var):
        return "false" if var.optional[0] == "true" or var.loose else "true"

    def read_var(self, var, prefix):
        shape = self.shape(var)
        if shape == "fixed":
            count = self.reg.constant(var.dims[0])
            if self.element(var.type) == "u8":
                return f"r.fixed_bytes({count})?"
            return f"r.fixed({count})?"
        if shape in ("blob", "array"):
            count = self.count_expression(var, prefix)
            method = "blob" if shape == "blob" else "items"
            return f"r.{method}({count}, {self.required(var)})?"
        if shape == "strings":
            return f"r.strings({self.count_expression(var, prefix)})?"
        if shape == "string":
            return "r.string()?"
        if shape == "optional":
            return "r.optional()?"
        if shape == "boxed":
            return "r.boxed()?"
        return "Item::read(r)?"

    def write_var(self, var, value):
        shape = self.shape(var)
        if shape == "fixed":
            count = self.reg.constant(var.dims[0])
            if self.element(var.type) == "u8":
                return f"w.fixed_bytes(&{value}, {count});"
            return f"w.fixed(&{value}, {count});"
        return {
            "blob": f"w.blob(&{value});",
            "array": f"w.items(&{value});",
            "strings": f"w.strings(&{value});",
            "string": f"w.string({value}.as_deref());",
            "optional": f"w.optional({value}.as_deref());",
            "boxed": f"w.boxed(&*{value});",
            "handle": f"{value}.write(w);",
            "value": f"{value}.write(w);",
        }[shape]

    def visit_var(self, var, value):
        """Code that visits the handles of `value`, a member or parameter."""
        if not self.has_handles(var.type):
            return None
        shape = self.shape(var)
        is_handle = self.reg.category(var.type) == "handle"
        if is_handle:
            kind = self.handle_kind(var.type)
            if shape == "handle":
                nullable = "true" if var.optional[0] == "true" or var.loose else "false"
                return f"f(&mut {value}, {kind}, {nullable})?;"
            if shape in ("boxed", "optional"):
                return None
            nullable = "true" if "true" in var.optional[1:] or var.loose else "false"
            return f"for handle in &mut {value} {{ f(handle, {kind}, {nullable})?; }}"
        if shape in ("array", "fixed", "optional"):
            return f"for item in {value}.iter_mut() {{ item.handles(f)?; }}"
        return f"{value}.handles(f)?;"

    def counts(self, members):
        """Names of members that say how long another is."""
        names = set()
        for member in members:
            for length in member.lens:
                names.update(re.split(r"::|->", length)[:1])
                names.update(re.findall(r"codeSize|rasterizationSamples", length))
        return names

    def partial_read(self, member, counts, prefix):
        category = self.reg.category(member.type)
        if member.name in counts:
            return f"{prefix}{member.field} = Item::read(r)?;"
        if member.dims:
            count = self.reg.constant(member.dims[0])
            if category == "handle":
                return f"{prefix}{member.field} = r.fixed({count})?;"
            if category == "struct":
                return f"{prefix}{member.field} = r.fixed_partial({count})?;"
            return None
        if member.pointers == 0:
            if category == "handle":
                return f"{prefix}{member.field} = Item::read(r)?;"
            if category == "struct":
                return f"{prefix}{member.field} = Partial::read_partial(r)?;"
            return None
        assert member.lens, f"a pointer in an output without a length: {member.name}"
        count = self.count_expression(member, prefix)
        element = self.element(member.type) if member.type != "void" else "u8"
        default = "0" if element[0] in "uif" and element[1:].isdigit() else f"<{element}>::default()"
        if category == "handle":
            return f"{prefix}{member.field} = r.items({count}, false)?;"
        # The array's length follows: 0 for a null pointer, else the count.
        return f"{prefix}{member.field} = vec![{default}; r.wanted_items({count})?.unwrap_or(0) as usize];"

    def partial_write(self, member, counts, prefix):
        category = self.reg.category(member.type)
        value = f"{prefix}{member.field}"
        if member.name in counts:
            return f"{value}.write(w);"
        if member.dims:
            count = self.reg.constant(member.dims[0])
            if category == "handle":
                return f"w.fixed(&{value}, {count});"
            if category == "struct":
                return f"w.fixed_partial(&{value}, {count});"
            return None
        if member.pointers == 0:
            if category == "handle":
                return f"{value}.write(w);"
            if category == "struct":
                return f"{value}.write_partial(w);"
            return None
        if category == "handle":
            return f"w.items(&{value});"
        return f"w.u64({value}.len() as u64);"

    # Structures.

    def struct(self, name):
        kind = self.reg.types[name]
        stype = self.reg.stype_of(name)
        chain = self.chains.get(name, [])
        members = [m for m in kind.members if not (stype is not None and m.name in ("sType", "pNext"))]
        if stype is None:
            members = [m for m in members if m.name != "pNext"]
            assert all(m.name != "sType" for m in members), name
        out = ["#[derive(Clone, Debug, Default, PartialEq)]", f"pub struct {name} {{"]
        if chain:
            out.append(f"pub next: Vec<{name}Next>,")
        out += [f"pub {m.field}: {self.rust_type(m)}," for m in members]
        out.append("}")

        # The body: what follows the type and the chain.
        out.append(f"impl Body for {name} {{")
        reader = "r" if members else "_r"
        out.append(f"fn read_body(&mut self, {reader}: &mut Reader<'_>) -> Result<(), Error> {{")
        seen = set()
        for member in members:
            for length in member.lens:
                first = re.split(r"::|->", length)[0]
                if any(m.name == first for m in members):
                    assert first in seen, f"{name}.{member.name}: its length comes later"
            seen.add(member.name)
            out.append(f"self.{member.field} = {self.read_var(member, 'self.')};")
        out.append("Ok(())\n}")
        writer = "w" if members else "_w"
        out.append(f"fn write_body(&self, {writer}: &mut Writer) {{")
        out += [self.write_var(m, f"self.{m.field}") for m in members]
        out.append("}\n}")

        if name in self.partial:
            # What the guest sends of an output: the lengths of its pointers, not of its arrays of a
            # constant size, whose counts are the driver's to fill in.
            counts = self.counts([m for m in members if not m.dims])
            reads = [self.partial_read(m, counts, "self.") for m in members]
            writes = [self.partial_write(m, counts, "self.") for m in members]
            reads = [x for x in reads if x]
            writes = [x for x in writes if x]
            out.append(f"impl PartialBody for {name} {{")
            reader = "r" if reads else "_r"
            out.append(f"fn read_partial_body(&mut self, {reader}: &mut Reader<'_>) -> Result<(), Error> {{")
            out += reads
            out.append("Ok(())\n}")
            writer = "w" if writes else "_w"
            out.append(f"fn write_partial_body(&self, {writer}: &mut Writer) {{")
            out += writes
            out.append("}\n}")

        # The whole thing, with type and chain where it has them.
        out.append(f"impl Item for {name} {{")
        flavours = [("", "Body", "read_body", "write_body")]
        partials = [("_partial", "PartialBody", "read_partial_body", "write_partial_body")]
        out.append("fn read(r: &mut Reader<'_>) -> Result<Self, Error> {")
        out += self.read_whole(name, stype, chain, "read_body")
        out.append("}")
        out.append("fn write(&self, w: &mut Writer) {")
        out += self.write_whole(name, stype, chain, "write_body")
        out.append("}\n}")
        if name in self.partial:
            out.append(f"impl Partial for {name} {{")
            out.append("fn read_partial(r: &mut Reader<'_>) -> Result<Self, Error> {")
            out += self.read_whole(name, stype, chain, "read_partial_body")
            out.append("}")
            out.append("fn write_partial(&self, w: &mut Writer) {")
            out += self.write_whole(name, stype, chain, "write_partial_body")
            out.append("}\n}")

        if self.has_handles(name):
            out.append(f"impl {name} {{")
            out.append("pub fn handles(&mut self, f: &mut Visit<'_>) -> Result<(), Error> {")
            if any(self.has_handles(n) for n in chain):
                out.append("for next in &mut self.next { next.handles(f)?; }")
            for member in members:
                code = self.visit_var(member, f"self.{member.field}")
                if code:
                    out.append(code)
            out.append("Ok(())\n}\n}")

        if chain:
            out += self.chain_enum(name, chain)
        return "\n".join(out)

    def read_whole(self, name, stype, chain, method):
        out = ["let mut value = Self::default();"]
        if stype is not None:
            out.append(f"r.stype({stype})?;")
            if chain:
                allowed = " | ".join(str(self.reg.stype_of(n)) for n in chain)
                out.append(f"let kinds = r.chain(|kind| matches!(kind, {allowed}))?;")
                out.append("for &kind in kinds.iter().rev() {")
                out.append("value.next.push(match kind {")
                for i, other in enumerate(chain):
                    pattern = "_" if i + 1 == len(chain) else str(self.reg.stype_of(other))
                    variant = other[2:]
                    out.append(f"{pattern} => {{ let mut next = Box::<{other}>::default(); next.{method}(r)?; "
                               f"{name}Next::{variant}(next) }}")
                out.append("});\n}")
                out.append("value.next.reverse();")
            else:
                out.append("r.chain(|_| false)?;")
        out.append(f"value.{method}(r)?;")
        out.append("Ok(value)")
        return out

    def write_whole(self, name, stype, chain, method):
        out = []
        if stype is not None:
            out.append(f"w.u32({stype});")
            if chain:
                out.append("for next in &self.next { w.u64(1); w.u32(next.stype()); }")
                out.append("w.u64(0);")
                arms = []
                for other in chain:
                    arms.append(f"{name}Next::{other[2:]}(next) => next.{method}(w),")
                out.append("for next in self.next.iter().rev() {")
                out.append("match next {")
                out += arms
                out.append("}\n}")
            else:
                out.append("w.u64(0);")
        out.append(f"self.{method}(w);")
        return out

    def chain_enum(self, name, chain):
        out = ["/// What may be chained to it.", "#[derive(Clone, Debug, PartialEq)]", f"pub enum {name}Next {{"]
        out += [f"{other[2:]}(Box<{other}>)," for other in chain]
        out.append("}")
        out.append(f"impl {name}Next {{")
        out.append("pub fn stype(&self) -> u32 {\nmatch self {")
        out += [f"Self::{other[2:]}(_) => {self.reg.stype_of(other)}," for other in chain]
        out.append("}\n}")
        if any(self.has_handles(n) for n in chain):
            out.append("pub fn handles(&mut self, f: &mut Visit<'_>) -> Result<(), Error> {")
            out.append("match self {")
            for other in chain:
                if self.has_handles(other):
                    out.append(f"Self::{other[2:]}(next) => next.handles(f),")
            if not all(self.has_handles(n) for n in chain):
                out.append("_ => Ok(()),")
            out.append("}\n}")
        out.append("}")
        return out

    # Commands.

    def classify(self, command, params):
        """Splits the parameters into what goes in and what comes out."""
        result = []
        names = [p.name for p in params]
        count_names = set()
        for param in params:
            for length in param.lens:
                first = re.split(r"::|->", length)[0]
                if first in names:
                    count_names.add(first)
        for param in params:
            if param.type == "VkAllocationCallbacks":
                result.append(("allocator", param))
                continue
            out = self.is_out(param)
            category = self.reg.category(param.type)
            if not out:
                result.append(("in", param))
            elif param.name in count_names and not param.lens:
                result.append(("count", param))
            elif param.lens:
                if category == "handle":
                    result.append(("handles", param))
                elif category == "struct":
                    result.append(("structs", param))
                elif param.type == "void" or self.element(param.type) == "u8":
                    result.append(("bytes", param))
                else:
                    result.append(("scalars", param))
            elif category == "handle":
                result.append(("handle", param))
            elif category == "struct":
                result.append(("struct", param))
            else:
                result.append(("scalar", param))
        return result

    def command(self, name):
        ret, params = self.reg.commands[name]
        short = name[2:]
        number = self.reg.command_numbers[f"VK_COMMAND_TYPE_{name}_EXT"]
        parts = self.classify(name, params)
        ret_type = None
        if ret != "void":
            ret_type = self.element(ret) if ret != "VkResult" else "i32"

        fields, reads, writes, visits = [], [], [], []
        outs, out_reads, out_writes, fill = [], [], [], []
        fits = []
        counted = {p.name: p for role, p in parts if role == "count"}
        if ret_type:
            outs.append(f"pub ret: {ret_type},")
            out_reads.append("value.ret = Item::read(r)?;")
            out_writes.append("self.ret.write(w);")

        for role, param in parts:
            field = param.field
            if role == "allocator":
                reads.append('r.null("allocator")?;')
                writes.append("w.u64(0);")
                continue
            if role == "in":
                required = self.shape(param) == "boxed"
                if required:
                    # A structure the command cannot do without.
                    fields.append(f"pub {field}: {self.element(param.type)},")
                    reads.append(f"value.{field} = *r.boxed()?;")
                    writes.append(f"w.boxed(&self.{field});")
                    if self.has_handles(param.type):
                        visits.append(f"self.{field}.handles(f)?;")
                    continue
                fields.append(f"pub {field}: {self.rust_type(param)},")
                reads.append(f"value.{field} = {self.read_var(param, 'value.')};")
                writes.append(self.write_var(param, f"self.{field}"))
                code = self.visit_var(param, f"self.{field}")
                if code:
                    visits.append(code)
                continue
            element = self.element(param.type) if param.type != "void" else "u8"
            if role == "handle":
                fields.append(f"/// The id the guest gives what is made.\npub {field}: u64,")
                reads.append(f"r.required()?; value.{field} = r.u64()?;")
                writes.append(f"w.u64(1); w.u64(self.{field});")
                outs.append(f"pub {field}: u64,")
                out_reads.append(f"if r.pointer()? {{ value.{field} = r.u64()?; }}")
                out_writes.append(f"w.u64(1); w.u64(self.{field});")
                fill.append(f"{field}: self.{field},")
            elif role == "scalar":
                reads.append("r.required()?;")
                writes.append("w.u64(1);")
                outs.append(f"pub {field}: {element},")
                out_reads.append(f"r.required()?; value.{field} = Item::read(r)?;")
                out_writes.append(f"w.u64(1); self.{field}.write(w);")
            elif role == "count":
                wide = self.reg.scalar(param.type)
                fields.append(f"/// What the guest has room for.\npub {field}: {wide},")
                reads.append(f"r.required()?; value.{field} = Item::read(r)?;")
                writes.append(f"w.u64(1); self.{field}.write(w);")
                outs.append(f"pub {field}: {wide},")
                out_reads.append(f"r.required()?; value.{field} = Item::read(r)?;")
                out_writes.append(f"w.u64(1); self.{field}.write(w);")
                fill.append(f"{field}: self.{field},")
            elif role == "struct":
                fields.append(f"/// What the guest asks to be filled.\npub {field}: {element},")
                reads.append(f"r.required()?; value.{field} = Partial::read_partial(r)?;")
                writes.append(f"w.u64(1); self.{field}.write_partial(w);")
                outs.append(f"pub {field}: {element},")
                out_reads.append(f"r.required()?; value.{field} = Item::read(r)?;")
                out_writes.append(f"w.u64(1); self.{field}.write(w);")
                fill.append(f"{field}: self.{field}.clone(),")
            elif role in ("handles", "structs", "scalars", "bytes"):
                count = self.count_expression(param, "value.")
                if role == "handles" and name.startswith(("vkAllocate", "vkCreate")):
                    # The guest's ids for what is made, one for each.
                    fields.append(f"pub {field}: Vec<u64>,")
                    reads.append(f"value.{field} = r.items({count}, true)?;")
                    writes.append(f"w.items(&self.{field});")
                    outs.append(f"pub {field}: Vec<u64>,")
                    out_reads.append(f"value.{field} = r.any_items()?;")
                    out_writes.append(f"w.items(&self.{field});")
                    fill.append(f"{field}: self.{field}.clone(),")
                    continue
                fields.append(f"/// How many the guest has room for; `None` asks only for the number.\n"
                              f"pub {field}: Option<u32>,")
                if role == "structs":
                    reads.append(f"value.{field} = r.wanted_items({count})?;\n"
                                 f"if let Some(n) = value.{field} {{ for _ in 0..n {{ "
                                 f"value.{field}_asked.push(Partial::read_partial(r)?); }} }}")
                    fields.append(f"pub {field}_asked: Vec<{element}>,")
                    writes.append(f"w.u64(u64::from(self.{field}.unwrap_or(0)));\n"
                                  f"for item in &self.{field}_asked {{ item.write_partial(w); }}")
                    fill.append(f"{field}: Some(self.{field}_asked.clone()),")
                elif role == "handles":
                    # Ids the guest names for what the reply lists (physical devices).
                    reads.append(f"value.{field} = r.wanted_items({count})?;\n"
                                 f"if let Some(n) = value.{field} {{ for _ in 0..n {{ "
                                 f"value.{field}_ids.push(r.u64()?); }} }}")
                    fields.append(f"pub {field}_ids: Vec<u64>,")
                    writes.append(f"w.u64(u64::from(self.{field}.unwrap_or(0)));\n"
                                  f"for &id in &self.{field}_ids {{ w.u64(id); }}")
                    fill.append(f"{field}: Some(self.{field}_ids.clone()),")
                else:
                    reads.append(f"value.{field} = r.wanted({count})?;")
                    writes.append(f"w.u64(u64::from(self.{field}.unwrap_or(0)));")
                    fill.append(f"{field}: Some(Vec::new()),")
                count_name = param.lens[0]
                if count_name in counted:
                    total = snake(count_name)
                    fits.append(f"match (asked.{field}, &mut self.{field}) {{\n"
                                f"(None, items) => {{ self.{total} = items.as_ref().map_or(0, Vec::len) as _; "
                                f"*items = None; }}\n"
                                f"(Some(room), Some(items)) => {{ if items.len() > room as usize {{ "
                                f"items.truncate(room as usize); complete = false; }} "
                                f"self.{total} = items.len() as _; }}\n"
                                f"(Some(_), None) => self.{total} = 0,\n}}")
                else:
                    zero = "0" if role == "bytes" else "Default::default()"
                    fits.append(f"match (asked.{field}, &mut self.{field}) {{\n"
                                f"(Some(room), items) => items.get_or_insert_with(Vec::new)"
                                f".resize(room as usize, {zero}),\n"
                                f"(None, items) => *items = None,\n}}")
                if role == "bytes":
                    outs.append(f"pub {field}: Option<Vec<u8>>,")
                    out_reads.append(f"value.{field} = r.any_blob()?;")
                    out_writes.append(f"w.option_blob(self.{field}.as_deref());")
                else:
                    item = "u64" if role == "handles" else element
                    outs.append(f"pub {field}: Option<Vec<{item}>>,")
                    out_reads.append(f"value.{field} = r.option_items()?;")
                    out_writes.append(f"w.option_items(self.{field}.as_deref());")

        out = [f"/// `{name}`.", "#[derive(Clone, Debug, Default, PartialEq)]", f"pub struct {short} {{"]
        out += fields
        out.append("}")
        out.append(f"impl {short} {{")
        out.append(f"pub const NUMBER: u32 = {number};")
        out.append("/// Reads what follows the number and the flags.")
        out.append(f"pub fn read(r: &mut Reader<'_>) -> Result<Self, Error> {{")
        mutable = "mut " if any("value." in line.split("=")[0] for line in reads) else ""
        out.append(f"let {mutable}value = Self::default();")
        out += reads
        out.append("Ok(value)\n}")
        out.append("/// Writes it as a guest would, without the number and the flags.")
        out.append(f"pub fn write(&self, {'w' if writes else '_w'}: &mut Writer) {{")
        out += writes
        out.append("}")
        if visits:
            out.append("pub fn handles(&mut self, f: &mut Visit<'_>) -> Result<(), Error> {")
            out += visits
            out.append("Ok(())\n}")
        out.append(f"/// A reply with the guest's own values in it, for the rest to be filled in.")
        out.append(f"pub fn reply(&self) -> {short}Reply {{")
        everything = len(fill) == len(outs)
        out.append(f"{short}Reply {{")
        out += fill
        if not everything:
            out.append("..Default::default()")
        out.append("}\n}\n}")

        out.append("#[derive(Clone, Debug, Default, PartialEq)]")
        out.append(f"pub struct {short}Reply {{")
        out += outs
        out.append("}")
        out.append(f"impl {short}Reply {{")
        out.append(f"pub fn read({'r' if out_reads else '_r'}: &mut Reader<'_>) -> Result<Self, Error> {{")
        if out_reads:
            out.append("let mut value = Self::default();")
            out += out_reads
            out.append("Ok(value)")
        else:
            out.append("Ok(Self::default())")
        out.append("}")
        out.append(f"pub fn write(&self, {'w' if out_writes else '_w'}: &mut Writer) {{")
        out += out_writes
        out.append("}")
        if fits:
            out.append("/// Cuts the lists to the room the guest has, and sets their counts; `false` if something")
            out.append("/// was left out.")
            out.append(f"pub fn fit(&mut self, asked: &{short}) -> bool {{")
            mutable = "mut " if any("complete = false" in x for x in fits) else ""
            out.append(f"let {mutable}complete = true;")
            out += fits
            out.append("complete\n}")
        out.append("}")

        meta = {"name": name, "short": short, "number": number, "handles": bool(visits), "ret": ret_type,
                "fits": bool(fits)}
        meta["scope"] = None
        first = params[0]
        if first.pointers == 0 and self.reg.category(first.type) == "handle":
            meta["scope"] = (self.handle_kind(first.type), first.field)
        meta["creates"] = None
        meta["destroys"] = None
        made = [p for role, p in parts if role == "handle"]
        if name.startswith(("vkCreate", "vkAllocate")) and len(made) == 1:
            meta["creates"] = (self.handle_kind(made[0].type), made[0].field)
        if name.startswith(("vkDestroy", "vkFree")):
            handles = [p for role, p in parts if role == "in" and p.pointers == 0 and self.reg.category(p.type) == "handle"]
            if handles and not any(p.lens for p in params):
                meta["destroys"] = (self.handle_kind(handles[-1].type), handles[-1].field)
        return "\n".join(out), meta

    def command_enum(self, metas):
        out = ["/// Any command that is not one of the ring's.", "#[derive(Clone, Debug, PartialEq)]", "pub enum Command {"]
        out += [f"{m['short']}(Box<{m['short']}>)," for m in metas]
        out.append("}")
        out.append("impl Command {")
        out.append("/// The command with this number, or `None` for a number that is not known here.")
        out.append("pub fn read(number: u32, r: &mut Reader<'_>) -> Result<Option<Self>, Error> {")
        out.append("Ok(Some(match number {")
        out += [f"{m['number']} => Self::{m['short']}(Box::new({m['short']}::read(r)?))," for m in metas]
        out.append("_ => return Ok(None),\n}))\n}")
        out.append("pub fn number(&self) -> u32 {\nmatch self {")
        out += [f"Self::{m['short']}(_) => {m['number']}," for m in metas]
        out.append("}\n}")
        out.append("pub fn name(&self) -> &'static str {\nmatch self {")
        out += [f"Self::{m['short']}(_) => \"{m['name']}\"," for m in metas]
        out.append("}\n}")
        out.append("pub fn write(&self, w: &mut Writer) {\nmatch self {")
        out += [f"Self::{m['short']}(c) => c.write(w)," for m in metas]
        out.append("}\n}")
        out.append("/// Every handle in it, with its kind and whether it may be null.")
        out.append("pub fn handles(&mut self, f: &mut Visit<'_>) -> Result<(), Error> {\nmatch self {")
        out += [f"Self::{m['short']}(c) => c.handles(f)," for m in metas if m["handles"]]
        out.append("_ => Ok(()),\n}\n}")
        out.append("pub fn reply(&self) -> Reply {\nmatch self {")
        out += [f"Self::{m['short']}(c) => Reply::{m['short']}(Box::new(c.reply()))," for m in metas]
        out.append("}\n}")
        out.append("/// The device, instance and so on that the command is for: its first parameter.")
        out.append("pub fn scope(&self) -> Option<(Kind, u64)> {\nmatch self {")
        out += [f"Self::{m['short']}(c) => Some(({m['scope'][0]}, c.{m['scope'][1]}))," for m in metas if m["scope"]]
        out.append("_ => None,\n}\n}")
        out.append("/// The kind and the guest's id of the one object it makes.")
        out.append("pub fn creates(&self) -> Option<(Kind, u64)> {\nmatch self {")
        out += [f"Self::{m['short']}(c) => Some(({m['creates'][0]}, c.{m['creates'][1]}))," for m in metas if m["creates"]]
        out.append("_ => None,\n}\n}")
        out.append("/// Puts `id` in the place of the id of the object it makes.")
        out.append("pub fn set_created(&mut self, id: u64) {\nmatch self {")
        out += [f"Self::{m['short']}(c) => c.{m['creates'][1]} = id," for m in metas if m["creates"]]
        out.append("_ => {}\n}\n}")
        out.append("/// The kind and the guest's id of the one object it destroys.")
        out.append("pub fn destroys(&self) -> Option<(Kind, u64)> {\nmatch self {")
        out += [f"Self::{m['short']}(c) => Some(({m['destroys'][0]}, c.{m['destroys'][1]}))," for m in metas if m["destroys"]]
        out.append("_ => None,\n}\n}\n}")

        out += ["#[derive(Clone, Debug, PartialEq)]", "pub enum Reply {"]
        out += [f"{m['short']}(Box<{m['short']}Reply>)," for m in metas]
        out.append("}")
        out.append("impl Reply {")
        out.append("pub fn read(number: u32, r: &mut Reader<'_>) -> Result<Option<Self>, Error> {")
        out.append("Ok(Some(match number {")
        out += [f"{m['number']} => Self::{m['short']}(Box::new({m['short']}Reply::read(r)?))," for m in metas]
        out.append("_ => return Ok(None),\n}))\n}")
        out.append("pub fn write(&self, w: &mut Writer) {\nmatch self {")
        out += [f"Self::{m['short']}(c) => c.write(w)," for m in metas]
        out.append("}\n}")
        out.append("/// Cuts an answer to the room the guest has; `false` if something was left out.")
        out.append("pub fn fit(&mut self, asked: &Command) -> bool {\nmatch (self, asked) {")
        out += [f"(Self::{m['short']}(reply), Command::{m['short']}(args)) => reply.fit(args)," for m in metas if m["fits"]]
        out.append("_ => true,\n}\n}")
        out.append("/// Sets the `VkResult`, where the command has one.")
        out.append("pub fn set_result(&mut self, result: i32) {\nmatch self {")
        out += [f"Self::{m['short']}(c) => c.ret = result," for m in metas if m["ret"] == "i32"]
        out.append("_ => {}\n}\n}\n}")
        return "\n".join(out)

    def names(self):
        """The name of every structure that can be chained, so that an unknown one is refused by name."""
        pairs = {}
        for name, kind in self.reg.types.items():
            if kind.category == "struct" and kind.extends:
                value = self.reg.stype_of(name) if any(m.values for m in kind.members) else None
                if value is not None and value >= 0:
                    pairs[value] = name
        out = ["/// The name of a structure by its `VkStructureType`, for the ones that can be chained.",
               "pub fn structure_name(kind: u32) -> &'static str {", "match kind {"]
        out += [f"{value} => \"{name}\"," for value, name in sorted(pairs.items())]
        out.append("_ => \"structure chain\",\n}\n}")
        return "\n".join(out)

    def partial_tests(self):
        """A round trip of every structure that is sent partly, with and without its arrays."""
        out = ["use super::*;", "use crate::codec::{Partial, Writer};", "use crate::wire::Reader;", "",
               "fn round_trip<T: Partial>(value: &T, name: &str) {",
               "let mut first = Writer::default();", "value.write_partial(&mut first);",
               "let mut r = Reader::new(&first.bytes);",
               "let read = T::read_partial(&mut r).unwrap_or_else(|e| panic!(\"{name}: {e:?}\"));",
               "assert!(r.is_empty(), \"{name}: bytes left over\");",
               "let mut second = Writer::default();", "read.write_partial(&mut second);",
               "assert_eq!(first.bytes, second.bytes, \"{name}\");", "}", "",
               "#[test]", "fn every_partial_structure() {"]
        for name in (n for n in self.structs if n in self.partial):
            members = self.reg.types[name].members
            counts = self.counts(members)
            arrays = [m for m in members if m.pointers and m.lens and not m.dims
                      and m.name not in counts and m.name != "pNext"]
            out.append(f"round_trip(&{name}::default(), \"{name}\");")
            if not arrays:
                continue
            for filled in (True, False):
                out.append(f"{{\nlet mut value = {name}::default();")
                for member in arrays:
                    out.append(f"value.{snake(member.lens[0])} = 2;")
                    if filled:
                        out.append(f"value.{member.field} = vec![Default::default(); 2];")
                out.append(f"round_trip(&value, \"{name}\");\n}}")
        out.append("}")
        return "\n".join(out)

    def run(self, head):
        files = {}
        imports = ("use crate::codec::{Body, Item, Partial, PartialBody, Visit, VkClearColorValue, VkClearValue};\n"
                   "use crate::codec::Writer;\nuse crate::handles::Kind;\nuse crate::wire::Reader;\nuse crate::Error;\n")
        structs = [self.struct(n) for n in self.structs]
        files["structs.rs"] = "\n\n".join(structs)
        texts, metas = [], []
        for name in self.commands:
            text, meta = self.command(name)
            texts.append(text)
            metas.append(meta)
        files["commands.rs"] = "\n\n".join(texts)
        files["dispatch.rs"] = self.command_enum(metas)
        files["names.rs"] = self.names()
        for key, body in files.items():
            used = []
            for line in imports.splitlines():
                match = re.match(r"use (.*)::\{(.*)\};", line)
                if match:
                    names = [n for n in match.group(2).split(", ") if re.search(rf"\b{n}\b", body)]
                    if names:
                        used.append(f"use {match.group(1)}::{{{', '.join(names)}}};")
                else:
                    word = line.rstrip(";").split("::")[-1]
                    if re.search(rf"\b{word}\b", body):
                        used.append(line)
            if key == "commands.rs":
                used.append("use super::structs::*;")
            if key == "dispatch.rs":
                used.append("use super::commands::*;")
            files[key] = head + "\n" + "\n".join(used) + "\n\n" + body + "\n"
        files["partial_tests.rs"] = head + "\n" + self.partial_tests() + "\n"
        files["mod.rs"] = (head + "\n"
                           "//! The types of the commands and structures that `tools/venus-gen/commands.txt` names.\n\n"
                           "#![allow(clippy::all)]\n\n"
                           "mod commands;\nmod dispatch;\nmod names;\n#[cfg(test)]\nmod partial_tests;\nmod structs;\n\n"
                           "pub use commands::*;\npub use dispatch::*;\npub use names::structure_name;\n"
                           "pub use structs::*;\n")
        return files


def main():
    arguments = [a for a in sys.argv[1:] if a != "--check"]
    if len(arguments) != 1:
        sys.exit(__doc__)
    folder = Path(arguments[0])
    check = "--check" in sys.argv[1:]
    commands, extensions = [], []
    for line in (HERE / "commands.txt").read_text().splitlines():
        line = line.split("#")[0].strip()
        if not line:
            continue
        if line.startswith("ext "):
            extensions.append(line[4:].strip())
        else:
            commands.append(line)
    registry = Registry(folder)
    head = "// @generated by tools/venus-gen/venus-gen.py. Do not edit.\n"
    head += "// From vk.xml (Copyright 2015-2026 The Khronos Group Inc., Apache-2.0 OR MIT) and venus-protocol's\n"
    head += "// VK_EXT_command_serialization.xml and VK_MESA_venus_protocol.xml (Copyright 2020 Google LLC,\n"
    head += "// Apache-2.0 OR MIT). SHA-256 of the three:\n"
    for source in SOURCES:
        head += f"//   {hashlib.sha256((folder / source).read_bytes()).hexdigest()}  {source}\n"

    generator = Generator(registry, commands, extensions)
    files = generator.run(head)

    with tempfile.TemporaryDirectory() as scratch:
        scratch = Path(scratch)
        for name, text in files.items():
            (scratch / name).write_text(text)
        config = HERE.parent.parent / "rustfmt.toml"
        subprocess.run(["rustfmt", "--edition", "2021", "--config-path", str(config), str(scratch / "mod.rs")],
                       check=True)
        formatted = {name: (scratch / name).read_text() for name in files}
    if check:
        stale = [n for n, text in formatted.items() if not (OUT / n).exists() or (OUT / n).read_text() != text]
        if stale:
            sys.exit(f"stale: {', '.join(stale)}")
        print("the committed files are what the generator writes")
        return
    OUT.mkdir(parents=True, exist_ok=True)
    for name, text in formatted.items():
        (OUT / name).write_text(text)
    print(f"{len(generator.commands)} commands, {len(generator.structs)} structures")


if __name__ == "__main__":
    main()
