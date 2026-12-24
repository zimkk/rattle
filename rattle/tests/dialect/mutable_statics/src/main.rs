// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! `static mut` does what it does in Rust.

mod values;

use gauge::{LABELS, LEVEL};
use std::ptr::{addr_of, addr_of_mut};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    x: i32,
    y: i32,
}

static mut COUNT: u32 = 3;
static mut TABLE: [u8; 4] = [1, 2, 3, 4];
static mut ORIGIN: Point = Point { x: 1, y: -1 };
static mut NAMES: Vec<String> = Vec::new();
static mut HOOK: Option<fn(u32) -> u32> = None;
static mut RAW: *mut u8 = std::ptr::null_mut();
static mut LAZY: &str = "none";
static SHARED: u32 = 7;
static mut NEXT: &u32 = &SHARED;
const WHERE: *const u32 = &raw const COUNT;

mod inner {
    pub static mut DEPTH: usize = 0;

    pub fn nested(limit: usize) -> usize {
        unsafe {
            DEPTH += 1;
            if DEPTH < limit { nested(limit) } else { DEPTH }
        }
    }
}

fn bump() -> u32 {
    static mut CALLS: u32 = 0;
    unsafe {
        CALLS += 1;
        CALLS
    }
}

unsafe fn swap_in(new: u32) -> u32 {
    let old = unsafe { COUNT };
    unsafe { COUNT = new };
    old
}

fn double(x: u32) -> u32 {
    x * 2
}

struct Loud(&'static str);

impl Drop for Loud {
    fn drop(&mut self) {
        println!("drop {}", self.0);
    }
}

static mut KEPT: Loud = Loud("first");

macro_rules! twice {
    ($place:expr) => {{
        let pointer = &raw mut $place;
        unsafe { *pointer *= 2 };
        unsafe { $place }
    }};
}

#[allow(static_mut_refs)]
fn main() {
    let old = unsafe { swap_in(10) };
    println!("{old} {}", unsafe { COUNT });
    unsafe {
        COUNT <<= 2;
        println!("{COUNT} {:?}", { COUNT });
    }
    println!("{}", twice!(COUNT));

    let pointer = &raw mut COUNT;
    let reader = addr_of!(COUNT);
    unsafe {
        *pointer += 1;
        println!("{} {}", *reader, *WHERE);
        println!("{}", std::ptr::eq(reader, addr_of_mut!(COUNT)));
    }

    unsafe {
        TABLE[2] = 9;
        let index = 3;
        TABLE[index] += 1;
        println!("{:?} {}", TABLE, TABLE.len());
        for item in TABLE.iter_mut() {
            *item += 1;
        }
        let [first, .., last] = TABLE;
        println!("{first} {last}");
    }

    unsafe {
        ORIGIN.x += 4;
        let Point { x, ref mut y } = ORIGIN;
        *y = x * 2;
        println!("{:?} {}", ORIGIN, ORIGIN == Point { x: 5, y: 10 });
        ORIGIN = Point { x: 0, ..ORIGIN };
        println!("{:?}", { ORIGIN });
        let y = &raw const ORIGIN.y;
        println!("{}", *y);
    }

    unsafe {
        NAMES.push("one".to_string());
        NAMES.push(format!("two{}", NAMES.len()));
        println!("{NAMES:?} {}", NAMES[1]);
        NAMES = vec![String::from("only")];
        println!("{}", (*addr_of!(NAMES)).join("-"));
        let taken = std::mem::take(&mut NAMES);
        println!("{} {}", taken.len(), NAMES.is_empty());
    }

    unsafe {
        println!("{}", HOOK.is_none());
        HOOK = Some(double);
        if let Some(hook) = HOOK {
            println!("{}", hook(21));
        }
        match HOOK {
            Some(_) => println!("some"),
            None => println!("none"),
        }
    }

    unsafe {
        let mut byte = 5;
        RAW = &mut byte;
        *RAW += 1;
        println!("{byte} {}", RAW.is_null());
        RAW = std::ptr::null_mut();
    }

    unsafe {
        LAZY = "some";
        println!("{LAZY} {} {}", LAZY.len(), *NEXT);
    }

    println!("{} {} {}", bump(), bump(), bump());
    println!("{} {}", inner::nested(4), unsafe { inner::DEPTH });

    unsafe {
        KEPT = Loud("second");
        println!("{}", KEPT.0);
        let old = std::mem::replace(&mut KEPT, Loud("third"));
        println!("{}", old.0);
    }

    let add = |n: u32| unsafe {
        COUNT += n;
        COUNT
    };
    println!("{} {}", add(1), add(2));
    println!("{}", size_of_val(unsafe { &TABLE }));

    println!("{} {}", gauge::raise(3), unsafe { LEVEL });
    unsafe {
        LEVEL *= 10;
        LABELS[0] = "lowest";
        println!("{} {:?}", gauge::raise(1), LABELS);
    }
    let level = &raw mut gauge::LEVEL;
    println!("{}", unsafe { level.read() });

    unsafe { values::run() };
}
