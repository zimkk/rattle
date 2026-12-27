// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! What `src/host.rt` calls. Each function passes one request on to Rust's `std::process`, and errors as numbers.

use std::ffi::OsStr;
use std::io;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{self, Stdio};

/// Stands for an error that has no number. Only a zero byte in an argument gives one.
const UNNUMBERED: i32 = -1;

/// What `poll` gives while the child runs. A status is at least 0, and an error is minus its number.
const RUNNING: i64 = i64::MIN;

pub struct Command {
    inner: process::Command,
    /// Which of the standard streams the program has chosen.
    chosen: [bool; 3],
}

impl Command {
    pub fn new(program: &[u8]) -> Command {
        Command {
            inner: process::Command::new(text(program)),
            chosen: [false; 3],
        }
    }

    pub fn arg(&mut self, value: &[u8]) {
        self.inner.arg(text(value));
    }

    pub fn env(&mut self, name: &[u8], value: &[u8]) {
        self.inner.env(text(name), text(value));
    }

    pub fn env_remove(&mut self, name: &[u8]) {
        self.inner.env_remove(text(name));
    }

    pub fn env_clear(&mut self) {
        self.inner.env_clear();
    }

    pub fn current_dir(&mut self, folder: &[u8]) {
        self.inner.current_dir(text(folder));
    }

    /// It takes the descriptor, if the kind is that.
    pub fn redirect(&mut self, stream: usize, kind: u32, descriptor: i32) {
        let to = match kind {
            0 => Stdio::inherit(),
            1 => Stdio::null(),
            2 => Stdio::piped(),
            _ => Stdio::from(unsafe { OwnedFd::from_raw_fd(descriptor) }),
        };
        self.connect(stream, to);
        self.chosen[stream] = true;
    }

    fn connect(&mut self, stream: usize, to: Stdio) {
        match stream {
            0 => self.inner.stdin(to),
            1 => self.inner.stdout(to),
            _ => self.inner.stderr(to),
        };
    }

    pub fn shown(&self) -> Text {
        Text(format!("{:?}", self.inner))
    }

    /// If it captures, a stream that the program hasn't chosen is a pipe, or empty for the input.
    pub fn start(&mut self, captures: bool) -> Child {
        for stream in 0..3 {
            if !self.chosen[stream] {
                self.connect(
                    stream,
                    match (captures, stream) {
                        (false, _) => Stdio::inherit(),
                        (true, 0) => Stdio::null(),
                        (true, _) => Stdio::piped(),
                    },
                );
            }
        }
        Child(self.inner.spawn())
    }
}

pub struct Text(String);

impl Text {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct Child(io::Result<process::Child>);

impl Child {
    /// Why it didn't start, or 0 if it did.
    pub fn failure(&self) -> i32 {
        self.0.as_ref().err().map_or(0, number)
    }

    pub fn id(&self) -> u32 {
        self.0.as_ref().map_or(0, process::Child::id)
    }

    /// Gives away the parent's end of a pipe, or -1 if there is none.
    pub fn take_pipe(&mut self, stream: usize) -> i32 {
        let Ok(child) = &mut self.0 else { return -1 };
        let descriptor = match stream {
            0 => child.stdin.take().map(IntoRawFd::into_raw_fd),
            1 => child.stdout.take().map(IntoRawFd::into_raw_fd),
            _ => child.stderr.take().map(IntoRawFd::into_raw_fd),
        };
        descriptor.unwrap_or(-1)
    }

    pub fn wait(&mut self) -> i64 {
        match &mut self.0 {
            Ok(child) => child.wait().map_or_else(answer, |it| it.into_raw().into()),
            Err(error) => answer_of(error),
        }
    }

    pub fn poll(&mut self) -> i64 {
        match &mut self.0 {
            Ok(child) => child.try_wait().map_or_else(answer, |it| {
                it.map_or(RUNNING, |status| status.into_raw().into())
            }),
            Err(error) => answer_of(error),
        }
    }

    /// The error's number, or 0.
    pub fn kill(&mut self) -> i32 {
        match &mut self.0 {
            Ok(child) => child.kill().err().map_or(0, |it| number(&it)),
            Err(error) => number(error),
        }
    }
}

fn text(bytes: &[u8]) -> &OsStr {
    OsStr::from_bytes(bytes)
}

fn number(error: &io::Error) -> i32 {
    error.raw_os_error().unwrap_or(UNNUMBERED)
}

fn answer_of(error: &io::Error) -> i64 {
    -i64::from(number(error).max(1))
}

fn answer(error: io::Error) -> i64 {
    answer_of(&error)
}
