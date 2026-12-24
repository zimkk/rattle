// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! Another crate's `static mut`.

pub static mut LEVEL: i32 = -1;
pub static mut LABELS: [&str; 2] = ["low", "high"];

pub fn raise(by: i32) -> i32 {
    unsafe {
        LEVEL += by;
        LEVEL
    }
}
