//! The page a bug report is opened on, filled in with what fits in its address. The report itself is attached there
//! by hand.

pub const NEW_ISSUE: &str = "https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml";

/// GitHub turns away addresses that are too long, at a length it does not say, and a sign-in on the way encodes them
/// once more.
const LONGEST: usize = 5000;
const REST: &str = "... (the rest is in the attached report)";

/// What goes in the form. The keys are the fields' ids in .github/ISSUE_TEMPLATE/bug_report.yml.
#[derive(Default)]
pub struct Fields {
    pub title: String,
    pub what_happened: String,
    pub version: String,
    pub macos: String,
    pub mac: String,
    pub guest: String,
    pub how: String,
    pub settings: String,
}

/// How many bytes `text` takes in an address.
fn length(text: &str) -> usize {
    crate::percent_encode(text).len()
}

/// The longest start of `text` that, with `end` after it, takes no more than `room` in an address.
fn start_of(text: &str, end: &str, room: usize) -> Option<String> {
    let mut left = room.checked_sub(length(end))?;
    let mut taken = 0;
    for c in text.chars() {
        let takes = length(c.encode_utf8(&mut [0; 4]));
        if takes > left {
            break;
        }
        left -= takes;
        taken += c.len_utf8();
    }
    Some(format!("{}{end}", &text[..taken]))
}

/// The address that opens a new issue with `fields` filled in.
pub fn url(fields: &Fields) -> String {
    let mut fields = [
        ("title", fields.title.clone()),
        ("what-happened", fields.what_happened.clone()),
        ("version", fields.version.clone()),
        ("macos", fields.macos.clone()),
        ("mac", fields.mac.clone()),
        ("guest", fields.guest.clone()),
        ("how", fields.how.clone()),
        ("settings", fields.settings.clone()),
    ];
    // What a field takes: "&key=" and its value.
    let takes = |(key, value): &(&str, String)| {
        if value.is_empty() {
            0
        } else {
            key.len() + 2 + length(value)
        }
    };
    let whole = |fields: &[(&str, String)]| NEW_ISSUE.len() + fields.iter().map(takes).sum::<usize>();
    // The settings are cut first, at a line's end, and then what happened.
    if whole(&fields) > LONGEST {
        let (settings, others) = fields.split_last_mut().expect("there are fields");
        let room = LONGEST.saturating_sub(whole(others) + settings.0.len() + 2);
        let kept = start_of(&settings.1, "...", room).unwrap_or_default();
        let lines = kept.rfind('\n').map_or("", |end| &kept[..=end]);
        settings.1 = if lines.is_empty() { String::new() } else { format!("{lines}...") };
    }
    if whole(&fields) > LONGEST {
        let over = whole(&fields) - LONGEST;
        let described = &mut fields[1].1;
        *described = start_of(described, REST, length(described).saturating_sub(over)).unwrap_or_default();
    }
    let mut url = NEW_ISSUE.to_string();
    for (key, value) in fields.iter().filter(|(_, value)| !value.is_empty()) {
        url.push_str(&format!("&{key}={}", crate::percent_encode(value)));
    }
    url
}

/// The issue's title: the one given, or else the first line of what happened, the crash or the last error.
pub fn title(given: Option<&str>, description: &str, problem: Option<&str>, last_error: Option<&str>) -> String {
    let first = |text: &str| text.lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_string);
    let title = given
        .and_then(first)
        .or_else(|| first(description))
        .or_else(|| problem.map(|problem| format!("notvm crashed: {problem}")))
        .or_else(|| last_error.map(|line| format!("notvm: {}", line.strip_prefix("notvm: ").unwrap_or(line))))
        .unwrap_or_else(|| "Bug: ".to_string());
    title.chars().take(100).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(what_happened: &str, settings: &str) -> Fields {
        Fields {
            title: "A title & more".into(),
            what_happened: what_happened.into(),
            version: "0.5.0 (763dbe1abcde)".into(),
            macos: "26.0 (25A1)".into(),
            mac: "Mac16,1, Apple M4, 16 GB".into(),
            guest: "Linux".into(),
            how: "command line".into(),
            settings: settings.into(),
        }
    }

    /// The value of `key` in `url`, decoded.
    fn value(url: &str, key: &str) -> Option<String> {
        let pair = url.split_once('?')?.1.split('&').find_map(|pair| pair.strip_prefix(&format!("{key}=")))?;
        let mut bytes = Vec::new();
        let mut rest = pair.bytes();
        while let Some(byte) = rest.next() {
            bytes.push(match byte {
                b'%' => {
                    let hex = [rest.next()?, rest.next()?];
                    u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
                }
                byte => byte,
            });
        }
        String::from_utf8(bytes).ok()
    }

    #[test]
    fn fields_are_encoded_and_the_empty_left_out() {
        let url = url(&fields("it broke: a+b\nand é", ""));
        assert!(url.starts_with(&format!("{NEW_ISSUE}&title=A%20title%20%26%20more&what-happened=")), "{url}");
        assert!(url.contains("it%20broke%3A%20a%2Bb%0Aand%20%C3%A9"), "{url}");
        assert!(!url.contains("settings="), "{url}");
        assert_eq!(value(&url, "mac").unwrap(), "Mac16,1, Apple M4, 16 GB");
    }

    #[test]
    fn a_long_report_is_cut_to_fit_an_address() {
        let long = "nothing works, and é too\n".repeat(2000);
        let settings = "key: a value of some length\n".repeat(20);
        // The settings give way first.
        let some = url(&fields(&"word ".repeat(580), &settings));
        assert!(some.len() <= LONGEST, "{}", some.len());
        assert_eq!(value(&some, "what-happened").unwrap(), "word ".repeat(580));
        assert!(value(&some, "settings").unwrap().ends_with("key: a value of some length\n..."));
        // Then what happened, when it alone is too long.
        let url = url(&fields(&long, &settings));
        assert!(url.len() <= LONGEST && url.len() > LONGEST - 10, "{}", url.len());
        assert!(value(&url, "what-happened").unwrap().ends_with(REST));
        assert_eq!(value(&url, "settings"), None);
        assert_eq!(value(&url, "how").unwrap(), "command line");
    }

    #[test]
    fn a_title_is_the_first_thing_there_is() {
        let error = Some("notvm: no disk");
        assert_eq!(title(Some("Mine\nnot this"), "text", Some("crash"), error), "Mine");
        assert_eq!(title(Some("  "), "\n\n It froze \nmore", Some("crash"), error), "It froze");
        assert_eq!(title(None, "", Some("crash"), error), "notvm crashed: crash");
        assert_eq!(title(None, "", None, error), "notvm: no disk");
        assert_eq!(title(None, "", None, None), "Bug: ");
        assert_eq!(title(Some(&"é".repeat(150)), "", None, None), "é".repeat(100));
    }

    #[test]
    fn every_field_is_one_of_the_forms() {
        let form = include_str!("../../../../.github/ISSUE_TEMPLATE/bug_report.yml");
        let (mut ids, mut answered) = (Vec::new(), false);
        for line in form.lines().map(str::trim) {
            if let Some(kind) = line.strip_prefix("- type: ") {
                answered = matches!(kind, "input" | "textarea");
            } else if let Some(id) = line.strip_prefix("id: ").filter(|_| answered) {
                ids.push(id);
            }
        }
        let url = url(&fields("x", "y"));
        for pair in url.split_once('?').unwrap().1.split('&') {
            let key = pair.split('=').next().unwrap();
            assert!(matches!(key, "template" | "title") || ids.contains(&key), "{key} is not in the form");
        }
        assert!(ids.contains(&"report"));
    }
}
