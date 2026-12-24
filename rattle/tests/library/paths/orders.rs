// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! Each pair of forms of a path and an `OsStr` that Rust compares. A path goes by its components, so `a//b`
//! equals `a/b`, and comes before `a-b`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Prints `=` if they are equal, and then `<`, `=` or `>`.
macro_rules! compare {
    ($left:expr, $right:expr) => {{
        let is_equal = $left == $right;
        assert_eq!($left != $right, !is_equal);
        assert_eq!($left <= $right, !($left > $right));
        assert_eq!($left >= $right, !($left < $right));
        let order = if $left < $right {
            '<'
        } else if $left > $right {
            '>'
        } else {
            '='
        };
        print!("{}{order} ", if is_equal { '=' } else { '!' });
    }};
}

macro_rules! compare_each {
    ($left:expr, $($right:expr),*) => {{
        $(compare!($left, $right);)*
        println!();
    }};
}

fn compare_all(one: &str, two: &str) {
    println!("{one:?} {two:?}");
    let (path, other_path) = (Path::new(one), Path::new(two));
    let (buffer, other_buffer) = (PathBuf::from(one), PathBuf::from(two));
    let (cow, other_cow) = (
        Cow::Borrowed(path),
        Cow::<Path>::Owned(other_buffer.clone()),
    );
    let (text, other_text) = (OsStr::new(one), OsStr::new(two));
    let plain_cow = Cow::<str>::Borrowed(two);
    let (string, other_string) = (OsString::from(one), OsString::from(two));
    let (text_cow, other_text_cow) = (
        Cow::Borrowed(text),
        Cow::<OsStr>::Owned(other_string.clone()),
    );

    compare_each!(
        path,
        other_path,
        other_buffer,
        other_cow,
        *other_text,
        other_text,
        other_string,
        other_text_cow
    );
    compare_each!(path, &other_buffer, &other_string);
    compare_each!(
        *path,
        *other_path,
        other_buffer,
        other_cow,
        *other_text,
        other_text,
        other_string,
        other_text_cow
    );
    compare_each!(buffer, *other_path, other_path, other_buffer, other_cow);
    compare_each!(
        buffer,
        *other_text,
        other_text,
        other_string,
        other_text_cow
    );
    compare_each!(
        &buffer,
        other_path,
        &other_buffer,
        other_text,
        &other_string
    );
    compare_each!(
        cow,
        *other_path,
        other_path,
        other_buffer,
        other_cow,
        *other_text,
        other_text,
        other_string
    );

    compare_each!(
        text,
        *other_path,
        other_path,
        other_buffer,
        other_cow,
        other_text,
        other_string,
        other_text_cow
    );
    compare_each!(text, &other_buffer, &other_string, two);
    compare_each!(
        *text,
        *other_path,
        other_path,
        other_buffer,
        other_cow,
        *other_text,
        other_string,
        *two
    );
    compare_each!(string, *other_path, other_path, other_buffer, other_cow);
    compare_each!(
        string,
        *other_text,
        other_text,
        other_string,
        other_text_cow,
        *two
    );
    compare_each!(
        &string,
        other_path,
        &other_buffer,
        other_text,
        &other_string,
        two
    );
    compare_each!(text_cow, *other_path, other_path, other_buffer);
    compare_each!(
        text_cow,
        *other_text,
        other_text,
        other_string,
        other_text_cow
    );
    println!("{} {}", text_cow == other_cow, cow == plain_cow);
}

fn is_sorted<T: PartialOrd<U>, U>(first: &T, second: &U) -> bool {
    first <= second
}

fn main() {
    for (one, two) in [
        ("a/b", "a//b"),
        ("a/b", "a-b"),
        ("a//c", "a/b"),
        ("x", "xy"),
        ("", "."),
        ("/a", "a"),
    ] {
        compare_all(one, two);
    }
    println!(
        "{}",
        is_sorted(&PathBuf::from("a/b"), &OsString::from("a-b"))
    );
    println!(
        "{}",
        is_sorted(&OsString::from("a/b"), &Cow::Borrowed(OsStr::new("a-b")))
    );

    // A `Cow<OsStr>` has the traits that its two forms have.
    let mut words: Vec<Cow<OsStr>> = vec![
        Cow::Borrowed(OsStr::new("b")),
        Cow::Owned("a".into()),
        Cow::Owned("b".into()),
    ];
    words.sort();
    println!("{words:?} {} {:?}", words[0].len(), words[0].to_str());
    println!("{}", words.iter().collect::<HashSet<_>>().len());
    println!("{:?}", words.into_iter().collect::<BTreeSet<_>>());
}
