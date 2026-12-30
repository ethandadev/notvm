//! `notvm completions zsh|bash|fish`: what a shell offers when Tab is pressed after `notvm`. The words come from the
//! same lists the program checks its own arguments against (`control::VERBS`), so that a new verb is offered the day it
//! is added; tests keep the lists from drifting.
use crate::control::VERBS;
use std::path::PathBuf;

/// The first word after `notvm`, with what it does.
const SUBCOMMANDS: [(&str, &str); 11] = [
    ("run", "start a machine from a file, or one of the app by its name"),
    ("ctl", "ask a running machine to do something"),
    ("ps", "list the machines that are running"),
    ("ssh", "ssh into a running machine by name, through the port it forwards"),
    ("snapshot", "save and go back to copies of a disk"),
    ("img", "make, convert, import, look at and grow disk images"),
    ("report", "write a report to attach to a bug"),
    ("scorecard", "run virtualization detectors inside a machine and print a pass/fail table"),
    ("guest", "set up software inside a running machine over ssh (x86-setup: box64 or FEX-Emu)"),
    ("completions", "print the completions for a shell"),
    ("version", "print the version"),
];

const SNAPSHOT_VERBS: [&str; 9] = ["save", "restore", "delete", "rename", "note", "duplicate", "fork", "list", "tree"];
const IMG_VERBS: [&str; 6] = ["create", "convert", "import", "info", "grow", "passwd"];
const SHELLS: [&str; 3] = ["zsh", "bash", "fish"];
/// The arguments of the verbs that take one of a few words.
const ON_OFF: [&str; 2] = ["on", "off"];
const LOG_LEVELS: [&str; 2] = ["debug", "normal"];
const COMMAND_KEYS: [&str; 4] = ["super", "control", "alt", "auto"];

fn words(list: &[&str]) -> String {
    list.join(" ")
}

pub fn zsh() -> String {
    let described = |list: &[(&str, &str)]| {
        list.iter().map(|(word, what)| format!("    '{word}:{what}'")).collect::<Vec<_>>().join("\n")
    };
    let verbs = VERBS.map(|verb| (verb, "")).map(|(verb, _)| format!("    '{verb}'")).join("\n");
    format!(
        r#"#compdef notvm
# Tab completion for notvm. Put it where zsh looks for functions, as `notvm completions zsh > ~/.zfunc/_notvm`, or
# run `source <(notvm completions zsh)`.
_notvm() {{
  local -a subcommands ctl_verbs
  subcommands=(
{subcommands}
  )
  ctl_verbs=(
{verbs}
  )
  if (( CURRENT == 2 )); then
    _describe -t commands 'notvm command' subcommands
    return
  fi
  case $words[2] in
    run)
      if (( CURRENT == 3 )); then
        local -a machines
        machines=(${{(f)"$(notvm completions names 2>/dev/null)"}})
        (( $#machines )) && compadd -X 'machines of the app' -a machines
        _files
      else
        _files
      fi ;;
    ctl)
      if (( CURRENT == 3 )); then
        _files
      elif (( CURRENT == 4 )); then
        compadd -a ctl_verbs
      elif [[ $words[4] == (immersive|on-top|live-screen) ]]; then
        compadd {on_off}
      elif [[ $words[4] == command-key ]]; then
        compadd {command_keys}
      elif [[ $words[4] == log ]]; then
        compadd {log_levels}
      elif [[ $words[4] == (screenshot|send|fork|attach|detach|record) ]]; then
        _files
      fi ;;
    snapshot)
      if (( CURRENT == 4 )); then
        compadd {snapshot_verbs}
      else
        _files
      fi ;;
    img)
      if (( CURRENT == 3 )); then
        compadd {img_verbs}
      else
        _files
      fi ;;
    report | scorecard) _files ;;
    guest) (( CURRENT == 3 )) && compadd x86-setup ;;
    completions) (( CURRENT == 3 )) && compadd {shells} ;;
  esac
}}
if [ "$funcstack[1]" = "_notvm" ]; then
  _notvm "$@"
else
  compdef _notvm notvm
fi
"#,
        subcommands = described(&SUBCOMMANDS),
        verbs = verbs,
        on_off = words(&ON_OFF),
        log_levels = words(&LOG_LEVELS),
        command_keys = words(&COMMAND_KEYS),
        snapshot_verbs = words(&SNAPSHOT_VERBS),
        img_verbs = words(&IMG_VERBS),
        shells = words(&SHELLS),
    )
}

pub fn bash() -> String {
    let subcommands = words(&SUBCOMMANDS.map(|(word, _)| word));
    format!(
        r#"# Tab completion for notvm. Put it in a file bash loads, such as ~/.bash_completion, or run
# `source <(notvm completions bash)`.
_notvm() {{
  local current=${{COMP_WORDS[COMP_CWORD]}} command=${{COMP_WORDS[1]}}
  COMPREPLY=()
  if (( COMP_CWORD == 1 )); then
    COMPREPLY=($(compgen -W "{subcommands}" -- "$current"))
    return
  fi
  case $command in
    run)
      if (( COMP_CWORD == 2 )); then
        local machines
        machines=$(notvm completions names 2>/dev/null)
        local IFS=$'\n'
        COMPREPLY=($(compgen -W "$machines" -- "$current"))
      fi
      COMPREPLY+=($(compgen -f -- "$current")) ;;
    ctl)
      if (( COMP_CWORD == 2 )); then
        COMPREPLY=($(compgen -f -- "$current"))
      elif (( COMP_CWORD == 3 )); then
        COMPREPLY=($(compgen -W "{verbs}" -- "$current"))
      elif [[ ${{COMP_WORDS[3]}} == immersive || ${{COMP_WORDS[3]}} == on-top || ${{COMP_WORDS[3]}} == live-screen ]]; then
        COMPREPLY=($(compgen -W "{on_off}" -- "$current"))
      elif [[ ${{COMP_WORDS[3]}} == command-key ]]; then
        COMPREPLY=($(compgen -W "{command_keys}" -- "$current"))
      elif [[ ${{COMP_WORDS[3]}} == log ]]; then
        COMPREPLY=($(compgen -W "{log_levels}" -- "$current"))
      else
        COMPREPLY=($(compgen -f -- "$current"))
      fi ;;
    snapshot)
      if (( COMP_CWORD == 3 )); then
        COMPREPLY=($(compgen -W "{snapshot_verbs}" -- "$current"))
      else
        COMPREPLY=($(compgen -f -- "$current"))
      fi ;;
    img)
      if (( COMP_CWORD == 2 )); then
        COMPREPLY=($(compgen -W "{img_verbs}" -- "$current"))
      else
        COMPREPLY=($(compgen -f -- "$current"))
      fi ;;
    guest)
      (( COMP_CWORD == 2 )) && COMPREPLY=($(compgen -W "x86-setup" -- "$current")) ;;
    completions)
      (( COMP_CWORD == 2 )) && COMPREPLY=($(compgen -W "{shells}" -- "$current")) ;;
    *) COMPREPLY=($(compgen -f -- "$current")) ;;
  esac
}}
complete -o filenames -F _notvm notvm
"#,
        subcommands = subcommands,
        verbs = words(&VERBS),
        on_off = words(&ON_OFF),
        log_levels = words(&LOG_LEVELS),
        command_keys = words(&COMMAND_KEYS),
        snapshot_verbs = words(&SNAPSHOT_VERBS),
        img_verbs = words(&IMG_VERBS),
        shells = words(&SHELLS),
    )
}

pub fn fish() -> String {
    let mut out = String::from(
        "# Tab completion for notvm. Save it as ~/.config/fish/completions/notvm.fish, or run\n\
         # `notvm completions fish | source`.\n\
         complete -c notvm -f\n",
    );
    // How many words of the command line there are, `notvm` included, as far as the one being typed.
    let at = |count: usize| format!("test (count (commandline -opc)) -eq {count}");
    for (word, what) in SUBCOMMANDS {
        out += &format!("complete -c notvm -n '{}' -a {word} -d '{what}'\n", at(1));
    }
    let after = |sub: &str, count: usize| format!("__fish_seen_subcommand_from {sub}; and {}", at(count));
    out += &format!(
        "complete -c notvm -n '{}' -a '(notvm completions names 2>/dev/null)' -d 'machine'\n",
        after("run", 2)
    );
    out += &format!("complete -c notvm -n '{}' -F\n", after("run", 2));
    out += &format!("complete -c notvm -n '{}' -F\n", after("ctl", 2));
    for verb in VERBS {
        out += &format!("complete -c notvm -n '{}' -a {verb}\n", after("ctl", 3));
    }
    for verb in ["immersive", "on-top", "live-screen"] {
        out += &format!(
            "complete -c notvm -n '__fish_seen_subcommand_from ctl; and contains {verb} (commandline -opc)' -a '{}'\n",
            words(&ON_OFF)
        );
    }
    out += &format!(
        "complete -c notvm -n '__fish_seen_subcommand_from ctl; and contains command-key (commandline -opc)' -a '{}'\n",
        words(&COMMAND_KEYS)
    );
    out += &format!(
        "complete -c notvm -n '__fish_seen_subcommand_from ctl; and contains log (commandline -opc)' -a '{}'\n",
        words(&LOG_LEVELS)
    );
    out += &format!("complete -c notvm -n '{}' -F\n", after("snapshot", 2));
    for verb in SNAPSHOT_VERBS {
        out += &format!("complete -c notvm -n '{}' -a {verb}\n", after("snapshot", 3));
    }
    for verb in IMG_VERBS {
        out += &format!("complete -c notvm -n '{}' -a {verb}\n", after("img", 2));
    }
    out += &format!("complete -c notvm -n '{}' -a x86-setup\n", after("guest", 2));
    for shell in SHELLS {
        out += &format!("complete -c notvm -n '{}' -a {shell}\n", after("completions", 2));
    }
    out
}

/// The names of the machines in the text of the app's list (`machines.json`). The app writes it one field to a line,
/// the machines' own fields four spaces in, so that is where a name is looked for, and nothing else is read from it.
pub fn names_in(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|line| {
            let name = line
                .strip_prefix("    \"name\" : \"")?
                .strip_suffix("\",")
                .or_else(|| line.strip_prefix("    \"name\" : \"")?.strip_suffix('"'))?;
            Some(unescape(name)).filter(|name| !name.is_empty() && !name.contains('\n'))
        })
        .collect()
}

/// A JSON string's escapes, as far as a machine's name can have them.
fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut characters = text.chars();
    while let Some(c) = characters.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match characters.next() {
            Some('n' | 't') => out.push(' '),
            Some('u') => {
                let code: String = characters.by_ref().take(4).collect();
                out.push(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32).unwrap_or('?'));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

pub(crate) fn library_list() -> Option<PathBuf> {
    match std::env::var_os("NOTVM_LIBRARY") {
        Some(library) => Some(PathBuf::from(library).join("machines.json")),
        None => {
            let home = PathBuf::from(std::env::var_os("HOME")?);
            Some(home.join("Library/Application Support/notvm/machines.json"))
        }
    }
}

pub const USAGE: &str = "usage: notvm completions zsh|bash|fish";

/// `notvm completions …`
pub fn command(args: &[String]) -> ! {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let script = match args[..] {
        ["zsh"] => zsh(),
        ["bash"] => bash(),
        ["fish"] => fish(),
        // What the scripts call for the names of the app's machines. Nothing at all, rather than a complaint, if there
        // is no app or no list: a complaint would be typed into the command line.
        ["names"] => {
            let list = library_list().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
            names_in(&list).join("\n") + "\n"
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    print!("{script}");
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// The words `control::parse` takes first, read from its source.
    fn parsed_verbs() -> Vec<String> {
        let source = include_str!("control.rs");
        let body =
            source.split("Some(match verb {").nth(1).unwrap().split("\n        _ => return None").next().unwrap();
        let mut verbs = vec![
            "status".to_string(),
            "address".to_string(),
            "ports".to_string(),
            "helper".to_string(),
            "memory".to_string(),
            "mute".to_string(),
            "volume".to_string(),
        ];
        verbs.push("unplugged".to_string());
        verbs.push("front-monitor".to_string());
        for line in body.lines() {
            // An arm of the match starts its line with its words in quotes: `"stop" if … =>`, `"click" =>`.
            let Some(arm) = line.strip_prefix("        \"") else { continue };
            let word = arm.split('"').next().unwrap();
            if arm.contains("=>") || arm.contains(" if ") {
                verbs.push(word.to_string());
            }
        }
        verbs
    }

    #[test]
    fn the_verbs_offered_are_those_the_machine_understands() {
        let mut offered: Vec<String> = VERBS.iter().map(|v| v.to_string()).collect();
        let mut known = parsed_verbs();
        offered.sort();
        known.sort();
        assert_eq!(offered, known);
    }

    #[test]
    fn keeping_on_top_is_offered_on_and_off() {
        assert!(zsh().contains("$words[4] == (immersive|on-top|live-screen) ]]"));
        assert!(bash().contains("${COMP_WORDS[3]} == on-top || "));
        assert!(fish().contains("and contains on-top (commandline -opc)' -a 'on off'"));
    }

    #[test]
    fn every_script_offers_every_verb_and_every_command() {
        for script in [zsh(), bash(), fish()] {
            for verb in VERBS {
                assert!(script.contains(verb), "{verb} is missing");
            }
            for (word, _) in SUBCOMMANDS {
                assert!(script.contains(word), "{word} is missing");
            }
            for word in SNAPSHOT_VERBS.iter().chain(&IMG_VERBS) {
                assert!(script.contains(word), "{word} is missing");
            }
            assert!(script.contains("completions names"));
        }
    }

    #[test]
    fn the_subcommands_are_those_main_dispatches_on() {
        let main = include_str!("launch.rs");
        for (word, _) in SUBCOMMANDS {
            let arm =
                if word == "version" { "\"--version\" | \"version\"".to_string() } else { format!("Some(\"{word}\")") };
            assert!(main.contains(&arm), "{word} is not dispatched");
        }
        let snapshot = include_str!("snapshot.rs");
        for verb in SNAPSHOT_VERBS {
            assert!(snapshot.contains(&format!("\"{verb}\"")), "{verb}");
        }
        let img = include_str!("img.rs");
        for verb in IMG_VERBS {
            assert!(img.contains(&format!("\"{verb}\"")), "{verb}");
        }
    }

    #[test]
    fn the_shells_read_what_is_written_for_them() {
        let dir = std::env::temp_dir().join(format!("notvm-completions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (shell, script) in [("bash", bash()), ("zsh", zsh())] {
            let file = dir.join(format!("script.{shell}"));
            std::fs::write(&file, script).unwrap();
            // A shell that is not there is not a failure of the script.
            let Ok(done) = Command::new(shell).arg("-n").arg(&file).output() else { continue };
            assert!(done.status.success(), "{shell}: {}", String::from_utf8_lossy(&done.stderr));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn machine_names_are_read_from_the_apps_list() {
        let list = r#"[
  {
    "disk" : "/d.img",
    "id" : "x",
    "identity" : {
      "name" : "not a machine"
    },
    "name" : "Debian 12",
    "system" : "Linux"
  },
  {
    "name" : "Say \"hi\" é"
  },
  {
    "name" : ""
  }
]"#;
        assert_eq!(names_in(list), ["Debian 12", "Say \"hi\" é"]);
        assert!(names_in("").is_empty());
        assert!(names_in("not json at all").is_empty());
    }
}
