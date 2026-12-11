//! `notvm run <file>`: the options of a machine kept in a file. The file is a flat subset of TOML, one `name = value`
//! a line, where the names are the long options without their dashes:
//!
//! ```toml
//! firmware = "artifacts/notvm-efi.fd"
//! disk = "windows.img"
//! cpus = 6
//! secure-boot = true
//! forward = ["2222:22", "8080:80"]
//! ```

/// A quoted string, or a bare number.
fn scalar(text: &str) -> Result<String, String> {
    if let Some(inner) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        if inner.contains(['"', '\\']) {
            return Err(format!("quotes and backslashes are not supported inside {text}"));
        }
        return Ok(inner.to_string());
    }
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
        return Ok(text.to_string());
    }
    Err(format!("{text:?} is not a \"string\", number or true/false"))
}

/// Remove a comment, which `#` starts outside quotes.
fn uncommented(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// The command line the file stands for.
pub fn arguments(text: &str) -> Result<Vec<String>, String> {
    let mut arguments = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = uncommented(line).trim();
        if line.is_empty() {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", number + 1);
        let (name, value) = line.split_once('=').ok_or_else(|| at("expected name = value".into()))?;
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
            return Err(at(format!("{name:?} is not the name of an option")));
        }
        let option = format!("--{name}");
        match value {
            "true" => arguments.push(option),
            "false" => {}
            _ => match value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                Some(list) => {
                    for item in list.split(',').map(str::trim).filter(|item| !item.is_empty()) {
                        arguments.extend([option.clone(), scalar(item).map_err(at)?]);
                    }
                }
                None => arguments.extend([option, scalar(value).map_err(at)?]),
            },
        }
    }
    Ok(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_becomes_options() {
        let text = "# a machine\ndisk = \"a #1.img\"  # its disk\ncpus = 6\nsecure-boot = true\nno-net = false\n\
                    forward = [\"2222:22\", \"8080:80\"]\n";
        let expected = "--disk|a #1.img|--cpus|6|--secure-boot|--forward|2222:22|--forward|8080:80";
        assert_eq!(arguments(text).unwrap().join("|"), expected);
        assert!(arguments("disk").unwrap_err().starts_with("line 1"));
        assert!(arguments("--disk = \"a\"").is_ok());
        assert!(arguments("disk = a.img").is_err());
    }
}
