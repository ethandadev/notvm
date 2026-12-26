//! `notvm --help` read by a program that ends first.

use std::process::Command;

#[test]
fn help_that_nobody_reads_is_no_panic() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let ran = Command::new(env!("CARGO_BIN_EXE_notvm")).arg("--help").stdout(writer).output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
}
