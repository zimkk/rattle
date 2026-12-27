// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

struct Point {
    x: u8,
}

static mut COUNT: u32 = 1;
static mut ORIGIN: Point = Point { x: 1 };
static mut WRONG: u8 = "text";

macro_rules! both {
    ($place:expr) => {{
        let pointer = &raw const $place;
        let value = $place;
        (pointer, value)
    }};
}

fn main() {
    let _count = COUNT;
    COUNT = 2;
    let _reference = &COUNT;
    let _field = &raw const ORIGIN.x;
    let _both = both!(COUNT);
    let _closure = || COUNT;
    println!("{}", COUNT);

    // An address alone is safe.
    let _pointer = &raw mut COUNT;
    let _pointer = std::ptr::addr_of!(ORIGIN);
    let _wide: u64 = unsafe { COUNT };
}
