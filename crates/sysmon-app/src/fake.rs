//! Fake programs for tests.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Makes a pipe, which blocks everybody who opens it to read.
pub(crate) fn pipe(path: &Path) {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    mknodat(CWD, path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
}

/// Makes a shell script that can be started.
///
/// Another program writes the file. If the tests did it themselves, a program that another test
/// starts at the same moment could hold the file open, and Linux starts no file that is open for
/// writing ("Text file busy").
pub(crate) fn script(path: &Path, text: &str) {
    let mut install = Command::new("install")
        .args(["-m", "755", "/dev/stdin"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = install.stdin.take().unwrap();
    input
        .write_all(format!("#!/bin/sh\n{text}\n").as_bytes())
        .unwrap();
    drop(input);
    assert!(install.wait().unwrap().success());
}
