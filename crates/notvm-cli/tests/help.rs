//! `notvm` read by a program that ends first.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;

#[test]
fn help_that_nobody_reads_is_no_panic() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let ran = Command::new(env!("CARGO_BIN_EXE_notvm")).arg("--help").stdout(writer).output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}

#[test]
fn a_command_cut_off_ends_as_other_tools_do() {
    for arguments in [&["completions", "zsh"][..], &["--version"]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let ran = Command::new(env!("CARGO_BIN_EXE_notvm")).args(arguments).stdout(writer).output().unwrap();
        assert_eq!(ran.status.signal(), Some(libc::SIGPIPE), "{arguments:?}: {:?}", ran.status);
        assert_eq!(String::from_utf8_lossy(&ran.stderr), "", "{arguments:?}");
    }
}
