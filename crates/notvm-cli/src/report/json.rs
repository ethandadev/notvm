//! As much JSON as a report needs: the app's list of machines, and macOS's crash reports, which are read, cut and
//! written out again.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// As written, so that it is written the same again.
    Num(String),
    Str(String),
    Arr(Vec<Value>),
    /// In the order of the text.
    Obj(Vec<(String, Value)>),
}

/// How far arrays and objects may sit in one another.
const DEEPEST: usize = 64;

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(fields) => fields.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    /// The text at `key`.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Value::Str(text)) => Some(text),
            _ => None,
        }
    }

    /// Whether `key` is there and true.
    pub fn flag(&self, key: &str) -> bool {
        self.get(key) == Some(&Value::Bool(true))
    }

    /// The whole number at `key`.
    pub fn number(&self, key: &str) -> Option<i64> {
        match self.get(key) {
            Some(Value::Num(number)) => number.parse().ok(),
            _ => None,
        }
    }

    /// Take out the fields called one of `keys`, however deep they are.
    pub fn remove(&mut self, keys: &[&str]) {
        match self {
            Value::Obj(fields) => {
                fields.retain(|(name, _)| !keys.contains(&name.as_str()));
                fields.iter_mut().for_each(|(_, value)| value.remove(keys));
            }
            Value::Arr(items) => items.iter_mut().for_each(|value| value.remove(keys)),
            _ => {}
        }
    }

    /// Over several lines, two spaces a level.
    pub fn to_pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let indent = |out: &mut String, depth| (0..depth).for_each(|_| out.push_str("  "));
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(true) => out.push_str("true"),
            Value::Bool(false) => out.push_str("false"),
            Value::Num(number) => out.push_str(number),
            Value::Str(text) => quoted(out, text),
            Value::Arr(items) if items.is_empty() => out.push_str("[]"),
            Value::Obj(fields) if fields.is_empty() => out.push_str("{}"),
            Value::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    out.push_str(if i == 0 { "\n" } else { ",\n" });
                    indent(out, depth + 1);
                    item.write(out, depth + 1);
                }
                out.push('\n');
                indent(out, depth);
                out.push(']');
            }
            Value::Obj(fields) => {
                out.push('{');
                for (i, (name, value)) in fields.iter().enumerate() {
                    out.push_str(if i == 0 { "\n" } else { ",\n" });
                    indent(out, depth + 1);
                    quoted(out, name);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                }
                out.push('\n');
                indent(out, depth);
                out.push('}');
            }
        }
    }
}

/// `text` as a JSON string. A "/" stays as it is, so that paths can be found and taken out.
fn quoted(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The one value `text` holds.
pub fn parse(text: &str) -> Result<Value, String> {
    let mut reader = Reader { text, at: 0 };
    let value = reader.value(0)?;
    reader.space();
    if reader.at != text.len() {
        return Err(reader.wrong("more after the end"));
    }
    Ok(value)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn wrong(&self, what: &str) -> String {
        format!("not JSON: {what} at byte {}", self.at)
    }

    /// Step over `byte` if it comes next.
    fn take(&mut self, byte: u8) -> bool {
        self.space();
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > DEEPEST {
            return Err(self.wrong("nested too deeply"));
        }
        self.space();
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                let mut fields = Vec::new();
                if self.take(b'}') {
                    return Ok(Value::Obj(fields));
                }
                loop {
                    self.space();
                    let name = self.string()?;
                    if !self.take(b':') {
                        return Err(self.wrong("expected a colon"));
                    }
                    fields.push((name, self.value(depth + 1)?));
                    if self.take(b'}') {
                        return Ok(Value::Obj(fields));
                    }
                    if !self.take(b',') {
                        return Err(self.wrong("expected a comma or the end of an object"));
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                if self.take(b']') {
                    return Ok(Value::Arr(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.take(b']') {
                        return Ok(Value::Arr(items));
                    }
                    if !self.take(b',') {
                        return Err(self.wrong("expected a comma or the end of an array"));
                    }
                }
            }
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => {
                for (word, value) in [("true", Value::Bool(true)), ("false", Value::Bool(false)), ("null", Value::Null)]
                {
                    if self.text[self.at..].starts_with(word) {
                        self.at += word.len();
                        return Ok(value);
                    }
                }
                Err(self.wrong("expected a value"))
            }
        }
    }

    fn digits(&mut self) -> Result<(), String> {
        let from = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at == from {
            return Err(self.wrong("expected a digit"));
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Value, String> {
        let from = self.at;
        self.at += usize::from(self.peek() == Some(b'-'));
        self.digits()?;
        if self.peek() == Some(b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            self.at += usize::from(matches!(self.peek(), Some(b'+' | b'-')));
            self.digits()?;
        }
        Ok(Value::Num(self.text[from..self.at].to_string()))
    }

    /// The next character of the text, inside a string.
    fn character(&mut self) -> Result<char, String> {
        let c = self.text[self.at..].chars().next().ok_or_else(|| self.wrong("a string that does not end"))?;
        self.at += c.len_utf8();
        Ok(c)
    }

    /// The four digits of a `\u` escape.
    fn unit(&mut self) -> Result<u32, String> {
        let digits = self.text.get(self.at..self.at + 4).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        let unit = digits.and_then(|d| u32::from_str_radix(d, 16).ok());
        self.at += 4;
        unit.ok_or_else(|| self.wrong("a broken escape"))
    }

    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(self.wrong("expected a string"));
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            match self.character()? {
                '"' => return Ok(out),
                '\\' => out.push(match self.character()? {
                    c @ ('"' | '\\' | '/') => c,
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let first = self.unit()?;
                        let code = if (0xd800..0xdc00).contains(&first) && self.text[self.at..].starts_with("\\u") {
                            self.at += 2;
                            let second = self.unit()?;
                            0x10000 + ((first - 0xd800) << 10) + second.wrapping_sub(0xdc00).min(0x3ff)
                        } else {
                            first
                        };
                        char::from_u32(code).unwrap_or('\u{fffd}')
                    }
                    _ => return Err(self.wrong("an unknown escape")),
                }),
                c if (c as u32) < 0x20 => return Err(self.wrong("a control character in a string")),
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_machines_as_the_app_writes_it_is_read() {
        let text = r#"[{"name":"Café 😀 é","disk":"\/Users\/sam\/vm.img","cpus":4,"sound":true,
            "developer":{"forward":"2222:22","debugLog":false},"notes":null}]"#;
        let Value::Arr(machines) = parse(text).unwrap() else { panic!("not a list") };
        assert_eq!(machines[0].text("name"), Some("Café 😀 é"));
        assert_eq!(machines[0].text("disk"), Some("/Users/sam/vm.img"));
        assert_eq!(machines[0].number("cpus"), Some(4));
        assert!(machines[0].flag("sound") && !machines[0].flag("missing"));
        assert_eq!(machines[0].get("developer").and_then(|d| d.text("forward")), Some("2222:22"));
    }

    #[test]
    fn deep_nesting_and_what_follows_the_end_are_refused() {
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(parse(&deep).unwrap_err().contains("deeply"));
        for wrong in ["{} x", "{\"a\" 1}", "[1,]", "\"open", "01x", "{'a':1}", "tru", ""] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn what_is_written_is_read_back_and_fields_go_at_any_depth() {
        let text = r#"{"a":[1,-2.5e3,{"gone":1,"kept":"x\ny\"z\\\u0001 /a/b"}],"gone":{},"b":[],"c":null}"#;
        let mut value = parse(text).unwrap();
        assert_eq!(parse(&value.to_pretty()).unwrap(), value);
        value.remove(&["gone"]);
        let pretty = value.to_pretty();
        assert!(!pretty.contains("gone"), "{pretty}");
        assert!(pretty.contains("/a/b") && pretty.contains("-2.5e3"), "{pretty}");
    }
}
