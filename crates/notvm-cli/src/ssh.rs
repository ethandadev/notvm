//! `notvm ssh <machine> [-- ssh arguments]`: the system's ssh, run to the port a machine forwards to its own port 22.
//! Nothing is installed in the guest. The port comes from the running machine (`ctl <disk> ports`); a machine with
//! none to its port 22 is asked for one, which lasts as long as it runs.
use crate::{completions, control};
use std::net::TcpListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: notvm ssh [<user>@]<machine> [-- <ssh arguments>]
  <machine>  the name of a machine in the app, or the disk of a running machine (a path, or its file name without
             the extension). The machine must be running, with an ssh server.
  after --   handed to ssh as they are: a command to run, -i <key>, -L 8080:localhost:80 …";

#[derive(Debug, PartialEq)]
pub struct Options {
    pub target: String,
    pub user: Option<String>,
    pub extra: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<Options, String> {
    let (own, extra) = match args.iter().position(|a| a == "--") {
        Some(at) => (&args[..at], args[at + 1..].to_vec()),
        None => (args, Vec::new()),
    };
    let [target] = own else {
        return Err(match own.len() {
            0 => "say which machine".into(),
            _ => "one machine at a time; ssh's own arguments go after --".into(),
        });
    };
    if target.starts_with('-') {
        return Err(format!("{target}: ssh's own arguments go after --"));
    }
    let (user, target) = match target.split_once('@') {
        Some((user, machine)) if !user.is_empty() && !machine.is_empty() => (Some(user.to_string()), machine),
        Some(_) => return Err(format!("{target}: expected <user>@<machine>")),
        None => (None, target.as_str()),
    };
    if user.as_deref().is_some_and(|u| u.starts_with('-')) {
        return Err("a user name cannot begin with -".into());
    }
    Ok(Options { target: target.to_string(), user, extra })
}

/// The (name, disk) of each machine in the text of the app's list, which it writes one field to a line, a machine's
/// own fields four spaces in, between `  {` and `  }`.
pub fn machines_in(list: &str) -> Vec<(String, String)> {
    let (mut found, mut name, mut disk) = (Vec::new(), None, None);
    let field = |line: &str, key: &str| -> Option<String> {
        let rest = line.strip_prefix(&format!("    \"{key}\" : \""))?;
        let value = rest.strip_suffix("\",").or_else(|| rest.strip_suffix('"'))?;
        Some(value.replace("\\/", "/").replace("\\\"", "\""))
    };
    for line in list.lines() {
        if line == "  {" {
            (name, disk) = (None, None);
        } else if line == "  }" || line == "  }," {
            if let (Some(n), Some(d)) = (name.take(), disk.take()) {
                found.push((n, d));
            }
        } else if let Some(n) = field(line, "name") {
            name = Some(n);
        } else if let Some(d) = field(line, "disk") {
            disk = Some(d);
        }
    }
    found
}

/// The disk a target stands for: a file that exists, else the app's machine of that name (any case, if one only), else
/// the one disk among those running whose file name without its extension is it.
pub fn disk_for(target: &str, library: &[(String, String)], running: &[PathBuf]) -> Result<PathBuf, String> {
    if Path::new(target).exists() {
        return Ok(PathBuf::from(target));
    }
    let named: Vec<&(String, String)> = library.iter().filter(|(n, _)| n == target).collect();
    let named =
        if named.is_empty() { library.iter().filter(|(n, _)| n.eq_ignore_ascii_case(target)).collect() } else { named };
    match named[..] {
        [(_, disk)] => return Ok(PathBuf::from(disk)),
        [_, ..] => return Err(format!("more than one machine is called {target}; give its disk instead")),
        [] => {}
    }
    let by_file: Vec<&PathBuf> =
        running.iter().filter(|d| d.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(target))).collect();
    match by_file[..] {
        [disk] => Ok(disk.clone()),
        [_, ..] => Err(format!("more than one running machine's disk is called {target}; give its path")),
        [] => {
            Err(format!("no machine is called {target}, and no disk is running by that name (`notvm ps` lists them)"))
        }
    }
}

/// The port of the Mac that leads to the guest's port 22, if the forwards have one.
pub fn ssh_port(ports: &[(u16, u16)]) -> Option<u16> {
    ports.iter().find(|(_, guest)| *guest == 22).map(|(host, _)| *host)
}

/// A name for the machine's host key, so that every machine on 127.0.0.1 does not look like an impostor of the last.
pub fn host_key_alias(disk: &Path) -> String {
    let hash = disk
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("notvm-{:08x}", hash >> 32)
}

/// The arguments for /usr/bin/ssh.
pub fn ssh_arguments(port: u16, alias: &str, user: Option<&str>, extra: &[String]) -> Vec<String> {
    let mut args = vec!["-p".to_string(), port.to_string(), "-o".into(), format!("HostKeyAlias={alias}")];
    if let Some(user) = user {
        args.extend(["-l".to_string(), user.to_string()]);
    }
    args.push("127.0.0.1".into());
    args.extend(extra.iter().cloned());
    args
}

fn running_disks() -> Vec<PathBuf> {
    control::directory()
        .and_then(std::fs::read_dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| control::ask(&e.path(), "status").ok())
                .filter_map(|s| {
                    let rest = s.strip_prefix("running ").or_else(|| s.strip_prefix("paused "))?;
                    Some(PathBuf::from(rest.split_once(' ')?.1))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn find_port(disk: &Path) -> Result<u16, String> {
    let socket = control::socket_of(disk).map_err(|e| format!("{}: {e}", disk.display()))?;
    let not_running = || format!("no machine is running {}: start it first", disk.display());
    let answer = control::ask(&socket, "ports").map_err(|_| not_running())?;
    let ports =
        control::read_ports(&answer).ok_or_else(|| format!("the machine would not list its ports: {answer}"))?;
    if let Some(port) = ssh_port(&ports) {
        return Ok(port);
    }
    let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    match control::ask(&socket, &format!("forward {port}:22")) {
        Ok(answer) if answer == "ok" => {
            eprintln!("notvm: forwarded 127.0.0.1:{port} to the guest's port 22, for as long as the machine runs");
            Ok(port)
        }
        Ok(answer) => Err(format!("the machine has no forward to its port 22 and would not open one: {answer}")),
        Err(_) => Err(not_running()),
    }
}

/// `notvm ssh …`
pub fn command(args: &[String]) -> ! {
    let fail = |why: String| -> ! {
        eprintln!("notvm: {why}");
        std::process::exit(1);
    };
    let options = match parse(args) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("notvm: {why}\n{USAGE}");
            std::process::exit(2);
        }
    };
    let list = completions::library_list().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let disk = disk_for(&options.target, &machines_in(&list), &running_disks()).unwrap_or_else(|e| fail(e));
    let port = find_port(&disk).unwrap_or_else(|e| fail(e));
    let canonical = std::fs::canonicalize(&disk).unwrap_or(disk);
    let args = ssh_arguments(port, &host_key_alias(&canonical), options.user.as_deref(), &options.extra);
    let error = Command::new("/usr/bin/ssh").args(args).exec();
    fail(format!("cannot run /usr/bin/ssh: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn arguments_are_split_at_the_double_dash() {
        let o = parse(&words("lab")).unwrap();
        assert_eq!((o.target.as_str(), o.user, o.extra), ("lab", None, vec![]));
        let o = parse(&words("ethan@lab -- -i key uptime")).unwrap();
        assert_eq!(o.target, "lab");
        assert_eq!(o.user.as_deref(), Some("ethan"));
        assert_eq!(o.extra, words("-i key uptime"));
        assert!(parse(&[]).unwrap_err().contains("which machine"));
        assert!(parse(&words("a b")).unwrap_err().contains("after --"));
        assert!(parse(&words("-v lab")).unwrap_err().contains("after --"));
        assert!(parse(&words("@lab")).is_err());
        assert!(parse(&words("lab@")).is_err());
        assert!(parse(&words("-x@lab")).is_err());
        assert!(parse(&words("-- uptime")).is_err());
    }

    #[test]
    fn the_app_list_gives_names_and_disks() {
        let list = "[\n  {\n    \"cpus\" : 4,\n    \"disk\" : \"\\/Users\\/a\\/Disks\\/1.img\",\n    \"name\" : \"Debian \\\"x\\\"\",\n    \"system\" : \"Linux\"\n  },\n  {\n    \"name\" : \"Other\",\n    \"disk\" : \"/d/2.img\"\n  },\n  {\n    \"name\" : \"No disk\"\n  }\n]";
        assert_eq!(
            machines_in(list),
            [("Debian \"x\"".to_string(), "/Users/a/Disks/1.img".to_string()), ("Other".into(), "/d/2.img".into())]
        );
    }

    #[test]
    fn a_target_is_a_disk_a_name_or_a_running_disks_file_name() {
        let library = vec![("Debian".to_string(), "/l/1.img".to_string()), ("Win".into(), "/l/2.img".into())];
        let running = vec![PathBuf::from("/x/lab.img"), PathBuf::from("/y/Debian.img")];
        let here = std::env::current_exe().unwrap();
        assert_eq!(disk_for(here.to_str().unwrap(), &library, &running), Ok(here.clone()));
        assert_eq!(disk_for("Debian", &library, &running), Ok(PathBuf::from("/l/1.img")));
        assert_eq!(disk_for("win", &library, &running), Ok(PathBuf::from("/l/2.img")));
        assert_eq!(disk_for("lab", &library, &running), Ok(PathBuf::from("/x/lab.img")));
        assert!(disk_for("nope", &library, &running).unwrap_err().contains("no machine is called nope"));
        let twins = vec![("A".to_string(), "/1".to_string()), ("A".into(), "/2".into())];
        assert!(disk_for("A", &twins, &[]).unwrap_err().contains("more than one"));
    }

    #[test]
    fn the_port_to_22_is_found_among_the_forwards() {
        assert_eq!(ssh_port(&[]), None);
        assert_eq!(ssh_port(&[(8080, 80)]), None);
        assert_eq!(ssh_port(&[(8080, 80), (2200, 22), (2300, 22)]), Some(2200));
    }

    #[test]
    fn ssh_is_given_the_port_a_key_name_and_the_users_words() {
        let alias = host_key_alias(Path::new("/a/b.img"));
        assert!(alias.starts_with("notvm-") && alias.len() == 14);
        assert_ne!(alias, host_key_alias(Path::new("/a/c.img")));
        assert_eq!(ssh_arguments(2222, "notvm-1", None, &[]), words("-p 2222 -o HostKeyAlias=notvm-1 127.0.0.1"));
        assert_eq!(
            ssh_arguments(2222, "notvm-1", Some("lab"), &words("-i k uptime")),
            words("-p 2222 -o HostKeyAlias=notvm-1 -l lab 127.0.0.1 -i k uptime")
        );
    }
}
