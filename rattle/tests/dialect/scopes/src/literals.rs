// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

macro_rules! labeled {
    ($name:ident) => { concat!(stringify!($name), " is {}") };
}

macro_rules! here {
    () => { line!() };
}

fn whereabouts() {
    assert!(line!() == 13);
    assert!(
        here!() == 15
    );
    assert!(file!().ends_with("src/literals.rs") && module_path!().ends_with("::literals"));
    assert!(include_str!("greeting.txt") == "say \"hello\"\n");
    assert!(include_str![r"greeting.txt"] == include_str!("greeting\x2etxt"));
}

static BYTES: &[u8; 256] = include_bytes!("bytes.bin");

fn included_bytes() {
    for (index, &byte) in include_bytes!("bytes.bin").iter().enumerate() {
        assert!(usize::from(byte) == index);
    }
    const LAST: u8 = include_bytes!("bytes.bin")[255];
    assert!(LAST == 255 && BYTES[0x80] == 0x80);
    let greeting: &[u8] = include_bytes!["greeting.txt",];
    assert!(greeting == include_str!("greeting.txt").as_bytes());
}

pub fn check() {
    whereabouts();
    included_bytes();
    assert!(concat!("a", 'b', 0x10, -1_0, 2.50, true) == "ab16-102.50true");
    assert!(stringify!(f ( a , b+1 )) == "f(a, b+1)");
    assert!(format!(labeled!(width), 3).as_str() == "width is 3");
}
