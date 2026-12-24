// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! Runs some of Linux's usual programs. Built by `rustc`, with `std::process` for `process`, it prints the same.

use process::unix::ExitStatusExt;
use process::{Child, Command, ExitStatus, Stdio};
use std::error::Error;
use std::io::{Read, Write};

type Answer = Result<(), Box<dyn Error>>;

fn shell(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script);
    command
}

/// Each argument arrives as it is, since no shell reads it.
fn arguments() -> Answer {
    let mut command = Command::new("printf");
    command
        .arg("[%s]")
        .args(["a b", "", "$HOME"])
        .args(vec![String::from("*"), String::from("é")]);
    let output = command.output()?;
    println!("{output:?} {}", output.status);

    println!("{command:?}");
    let again = command.arg("last").output()?;
    println!("{}", String::from_utf8_lossy(&again.stdout));
    Ok(())
}

fn environment() -> Answer {
    let script = "echo $A $B ${INHERITED-none}; pwd";
    let output = shell(script)
        .env("A", "1")
        .envs([("B", "2"), ("A", "3")])
        .current_dir("/")
        .output()?;
    print!("{}", String::from_utf8(output.stdout)?);

    let mut command = shell(script);
    command
        .env("A", "1")
        .env_remove("INHERITED")
        .env_remove("A")
        .current_dir("/usr");
    print!("{}", String::from_utf8(command.output()?.stdout)?);

    let mut cleared = Command::new("/bin/sh");
    let output = cleared
        .env_clear()
        .env("B", "only")
        .args(["-c", script])
        .current_dir("/")
        .output()?;
    print!("{}", String::from_utf8(output.stdout)?);
    Ok(())
}

fn statuses() -> Answer {
    for script in ["exit 0", "exit 3", "kill -9 $$", "kill -15 $$"] {
        let status = shell(script).status()?;
        println!("{status} {status:?} {:?} {:?} {}", status.code(), status.signal(), status.success());
    }
    println!("{} {}", ExitStatus::from_raw(139), ExitStatus::default().success());
    Ok(())
}

fn failures() {
    let missing = Command::new("/no/such/program").spawn();
    println!("{:?}", missing.map(|it| it.id()).map_err(|it| (it.kind(), it.raw_os_error())));
    println!("{:?}", Command::new("no-such-program").status().map_err(|it| it.kind()));
    println!("{:?}", Command::new("/").output().map_err(|it| it.kind()));
    println!("{:?}", shell("true").current_dir("/no/such/folder").status().map_err(|it| it.kind()));
    let error = Command::new("echo").arg("a\0b").status().unwrap_err();
    println!("{:?} {error}", error.kind());
}

fn write_all(child: &mut Child, text: &str) -> Answer {
    child
        .stdin
        .as_mut()
        .ok_or("no pipe")?
        .write_all(text.as_bytes())?;
    Ok(())
}

fn pipes() -> Answer {
    let mut child = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    println!("{} {}", child.stdin.is_some(), child.stderr.is_some());
    write_all(&mut child, "through ")?;
    write_all(&mut child, "a pipe")?;
    println!("{:?}", String::from_utf8(child.wait_with_output()?.stdout)?);

    // `sort` reads what `printf` writes, with no copy here.
    let mut first = Command::new("printf")
        .arg("b\\nc\\na\\n")
        .stdout(Stdio::piped())
        .spawn()?;
    let from = first.stdout.take().ok_or("no pipe")?;
    let sorted = Command::new("sort").stdin(from).output()?;
    println!("{:?} {}", String::from_utf8(sorted.stdout)?, first.wait()?);

    let mut reading = shell("echo one; echo two").stdout(Stdio::piped()).spawn()?;
    let mut text = String::new();
    reading
        .stdout
        .as_mut()
        .ok_or("no pipe")?
        .read_to_string(&mut text)?;
    println!("{text:?} {}", reading.wait()?);
    Ok(())
}

/// More than a pipe holds, on both at once.
fn large_outputs() -> Answer {
    let script = "head -c 300000 /dev/zero >&2; head -c 200000 /dev/zero; exit 7";
    let output = shell(script).output()?;
    println!("{} {} {}", output.stdout.len(), output.stderr.len(), output.status);
    Ok(())
}

fn children() -> Answer {
    let mut child = Command::new("sleep").arg("100").spawn()?;
    println!("{:?} {}", child.try_wait()?, child.id() > 0);
    child.kill()?;
    println!("{}", child.wait()?);
    println!("{:?} {:?}", child.try_wait()?, child.kill().is_ok());

    let ready = shell("exit 5").spawn()?.wait()?;
    println!("{ready}");
    Ok(())
}

/// This program ignores `SIGPIPE`, and its children don't.
fn signals() -> Answer {
    let output = shell("yes | head -n 1; kill -13 $$").output()?;
    println!("{output:?}");
    Ok(())
}

/// The child has this program's streams, in order with what it writes itself.
fn streams() -> Answer {
    println!("before");
    Command::new("head").args(["-n", "1"]).status()?;
    println!("between");
    Command::new("echo")
        .arg("hidden")
        .stdout(Stdio::null())
        .status()?;
    shell("echo to stderr >&2")
        .stderr(Stdio::null())
        .stdout(Stdio::inherit())
        .status()?;
    println!("after");
    Ok(())
}

fn main() -> Answer {
    arguments()?;
    environment()?;
    statuses()?;
    failures();
    pipes()?;
    large_outputs()?;
    children()?;
    signals()?;
    streams()
}
