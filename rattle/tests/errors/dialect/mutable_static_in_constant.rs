// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

static mut COUNT: u32 = 1;

const ADDRESS: *const u32 = &raw const COUNT;
const VALUE: u32 = unsafe { COUNT };

fn main() {
    println!("{} {}", ADDRESS.is_null(), VALUE);
}
