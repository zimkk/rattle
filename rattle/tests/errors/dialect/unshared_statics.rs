// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

use std::cell::UnsafeCell;

type Alias = UnsafeCell<u8>;

static CELL: UnsafeCell<u8> = UnsafeCell::new(1);
static ALIASED: Alias = UnsafeCell::new(1);

#[thread_local]
static mut LOCAL: u8 = 1;

static mut EMPTY: u8;

fn main() {}
