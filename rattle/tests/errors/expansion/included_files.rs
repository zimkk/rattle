// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

macro_rules! load {
    ($path:literal) => { include_bytes!($path) };
}

fn missing() -> usize {
    include_bytes!("missing.bin").len()
}

fn outside() -> usize {
    include_bytes!("../../../../Cargo.toml").len()
}

fn joined() -> usize {
    include_bytes!(concat!("included_files", ".rs")).len()
}

fn passed() -> usize {
    load!("included_files.rs").len()
}

fn number() -> usize {
    include_bytes!(3).len()
}

fn in_a_string() -> &'static str {
    concat!("a", include_bytes!("included_files.rs"))
}

fn main() {}
