// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! Statements that drop a value which they should use. They give warnings, and the crate still compiles.

use std::fmt::Write as _;
use std::io::Write as _;

mod quiet {
    #![allow(unused_must_use)]

    pub fn run() {
        super::fails();
    }
}

fn fails() -> Result<i32, String> {
    Ok(1)
}

#[must_use]
fn marked() -> i32 {
    4
}

#[must_use = "it does its work when it is dropped"]
struct Guard(i32);

fn guard() -> Guard {
    Guard(1)
}

trait Shape {
    #[must_use = "measuring changes nothing"]
    fn area(&self) -> i32;
}

impl Shape for Guard {
    fn area(&self) -> i32 {
        self.0
    }
}

async fn later() -> i32 {
    1
}

async fn runs() {
    later();
    later().await;
}

fn same<T: PartialEq>(a: T, b: T) {
    a == b;
}

macro_rules! ignore {
    ($e:expr) => {
        $e;
    };
}

#[allow(unused_must_use)]
fn allowed() {
    fails();
    marked();
}

fn main() {
    let (a, b) = (1, 2);
    fails();
    marked();
    guard();
    guard().area();
    let shape: &dyn Shape = &Guard(2);
    shape.area();

    a == b;
    a - b;
    a & b;
    a < b && b < a;
    !a;
    String::from("x") == "y";

    ignore!(fails());
    let mut text = String::new();
    write!(text, "{a}");
    std::io::stdout().flush();
    if a == 1 { fails() } else { fails() };
    let run = || {
        fails();
    };
    run();
    runs();
    same(1, 2);

    // None of these is a mistake.
    let _ = fails();
    fails().ok();
    drop(fails());
    #[allow(unused_must_use)]
    fails();
    quiet::run();
    allowed();
}
