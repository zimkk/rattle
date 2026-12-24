// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! Statics that point to others, are computed, are large, or hold what no other static may.

use std::cell::{Cell, UnsafeCell};

const LENGTH: usize = 3;

const fn seven() -> u32 {
    7
}

static mut TOTAL: u32 = 1;
static mut READER: *const u32 = &raw const TOTAL;
static mut WRITER: *mut u32 = &raw mut TOTAL;
static STARTED_AT: u32 = unsafe { TOTAL };
static mut NOTHING: () = ();
static mut LARGE: [u8; 4096] = [0; 4096];
static mut FILLED: [u64; 300] = [7; 300];
static mut ADDER: Option<Box<dyn Fn(u8) -> u8>> = None;
static mut INNER: UnsafeCell<u8> = UnsafeCell::new(4);
static mut CELL: Cell<u8> = Cell::new(4);
static mut PAIR: ([i8; LENGTH], bool) = ([-1; LENGTH], true);
static mut COMPUTED: u32 = {
    let mut number = seven();
    while number < 100 {
        number *= 2;
    }
    number
};

fn total() -> &'static mut u32 {
    unsafe { &mut *&raw mut TOTAL }
}

#[allow(static_mut_refs)]
pub unsafe fn run() {
    unsafe {
        *WRITER += 5;
        println!("{} {} {:?}", *READER, STARTED_AT, NOTHING);

        LARGE[77] = 3;
        let sum: u32 = LARGE.iter().map(|it| *it as u32).sum();
        println!("{} {} {}", LARGE.len(), LARGE[77], sum);
        FILLED[299] += FILLED[0];
        println!("{}", FILLED[299]);

        let more = 5;
        ADDER = Some(Box::new(move |it| it + more));
        println!("{}", ADDER.as_ref().unwrap()(3));
        if let Some(ref mut adder) = ADDER {
            println!("{}", adder(1));
        }

        *INNER.get() += 1;
        CELL.set(9);
        println!("{} {}", *INNER.get_mut(), CELL.get());

        println!("{COMPUTED} {:?}", PAIR);
        PAIR.0[1] = 8;
        PAIR.1 = !PAIR.1;
        println!("{:?}", PAIR);

        *total() += 1;
        let thread = std::thread::spawn(|| {
            TOTAL += 1;
            TOTAL
        });
        println!("{} {}", thread.join().unwrap(), TOTAL);
        TOTAL = if TOTAL > 3 { 0 } else { 1 };
        std::ptr::swap(&raw mut TOTAL, &raw mut COMPUTED);
        println!("{TOTAL} {COMPUTED}");
    }
}
