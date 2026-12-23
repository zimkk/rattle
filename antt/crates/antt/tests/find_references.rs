// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! `textDocument/references` over a project of two libraries, on the server and the surface front end that `antt lsp` puts together.

use serde_json::{Value, json};
use std::path::PathBuf;

/// `app` mounts `base`. `Two` has a field spelled like `Base`'s, `Beside` a definition, and neither is a use of `Base`'s.
const FILES: [(&str, &str); 8] = [
    ("base/antt-project.json", r#"{"name":"base"}"#),
    ("base/src/Lib.antt", "pub mod Base\n"),
    (
        "base/src/Base.antt",
        "pub data B : Type 0 where\n  t : B\n  f : B\n\npub flip : B → B\nflip t = f\nflip f = t\n\ninfixl 20 ◌⊕◌\npub ◌⊕◌ : B → B → B\nt ⊕ b = flip b\nf ⊕ b = b\n\npub record Box : Type 0 where\n  pub held : B\n",
    ),
    (
        "app/antt-project.json",
        r#"{"name":"app","mounts":{"base":"../base"}}"#,
    ),
    (
        "app/src/Lib.antt",
        "pub mod Beside\npub mod One\npub mod Two\n",
    ),
    (
        "app/src/Beside.antt",
        "-- no use of flip\npub data C : Type 0 where\n  c : C\n\npub flip : C → C\nflip x = x\n",
    ),
    (
        "app/src/One.antt",
        "pub from base.Base use B, Box, flip as turn, ◌⊕◌\n\npub twice : B → B\ntwice b = turn (turn b ⊕ b)\n\npub open_box : Box → B\nopen_box x = x.held\n",
    ),
    (
        "app/src/Two.antt",
        "from app.One use B, Box, turn\n\npub thrice : B → B\nthrice b = turn b\n\npub box : B → Box\nbox b = record { held = b }\n\npub record Other : Type 0 where\n  pub held : B\n\npub other : Other → B\nother x = x.held\n",
    ),
];

/// The project, new on disk.
fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("antt-references-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in FILES {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
        std::fs::write(path, text).expect("written");
    }
    std::fs::canonicalize(dir).expect("it is there")
}

/// A session in which `file` is opened, and then edited if a text is given; the uses of the name that begins at each of `at` (line and column, from 0),
/// each as `File:line:column`, sorted.
fn references(
    tag: &'static str,
    (file, edited): (&'static str, Option<String>),
    at: &'static [(u32, u32)],
    declaration_too: bool,
) -> Vec<Vec<String>> {
    let dir = project(tag);
    let uri = |file: &str| format!("file://{}", dir.join(file).display());
    let own = uri(file);
    let text = std::fs::read_to_string(dir.join(file)).expect("it is there");
    let below = format!("file://{}/", dir.display());
    let answers = antt_terms::with_large_stack(move |stack| {
        let surface = antt_elab::ide::Surface::on_stack(stack).past_holes();
        let front_ends: [&dyn antt_ide::FrontEnd; 1] = [&surface];
        let mut server = antt_lsp::Server::new(&front_ends);
        server.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}));
        server.handle(
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
            "textDocument": {"uri": own, "languageId": "antt", "version": 1, "text": text}}}),
        );
        if let Some(text) = edited {
            server.handle(
                json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
                "textDocument": {"uri": own, "version": 2}, "contentChanges": [{"text": text}]}}),
            );
        }
        let mut ask = |(line, character): (u32, u32)| -> Vec<String> {
            let out = server.handle(
                json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/references", "params": {
                "textDocument": {"uri": own}, "position": {"line": line, "character": character},
                "context": {"includeDeclaration": declaration_too}}}),
            );
            let place = |it: &Value| {
                let start = &it["range"]["start"];
                let file = it["uri"].as_str().expect("a file");
                let file = file.strip_prefix(&below).expect("a file of the project");
                format!("{file}:{}:{}", start["line"], start["character"])
            };
            let found = out[0]["result"].as_array();
            let mut found: Vec<String> = (found.unwrap_or_else(|| panic!("{:?}", out[0])).iter())
                .map(place)
                .collect();
            found.sort();
            found
        };
        at.iter().map(|it| ask(*it)).collect::<Vec<_>>()
    });
    std::fs::remove_dir_all(dir).expect("removed");
    answers
}

/// The uses of `flip`, which `app` calls `turn`: `Two` never writes `flip`.
const OF_FLIP: [&str; 9] = [
    "app/src/One.antt:0:31",
    "app/src/One.antt:0:39",
    "app/src/One.antt:3:10",
    "app/src/One.antt:3:16",
    "app/src/Two.antt:0:25",
    "app/src/Two.antt:3:11",
    "base/src/Base.antt:10:8",
    "base/src/Base.antt:5:0",
    "base/src/Base.antt:6:0",
];

#[test]
fn a_name_is_found_in_the_libraries_that_rest_on_its_own_and_under_its_other_names() {
    let from_a_use = references("use", ("app/src/Two.antt", None), &[(3, 11)], false);
    assert_eq!(from_a_use, [OF_FLIP]);
}

#[test]
fn an_operator_is_found_by_its_parts_and_a_field_by_what_it_is_a_field_of() {
    let file = ("app/src/One.antt", None);
    let found = references("field", file, &[(3, 23), (6, 14)], true);
    // (an analysis gives no binding site for the name on the `infixl` line)
    let of_the_operator = [
        "app/src/One.antt:0:45",
        "app/src/One.antt:3:23",
        "base/src/Base.antt:10:2",
        "base/src/Base.antt:11:2",
        "base/src/Base.antt:9:4",
    ];
    // (`Other` has a field of that name too)
    let of_the_field = [
        "app/src/One.antt:6:14",
        "app/src/Two.antt:6:17",
        "base/src/Base.antt:14:6",
    ];
    assert_eq!(found, [&of_the_operator[..], &of_the_field[..]]);
}

/// The other files lead to where the disk has the declaration, and the open document has it two lines below.
#[test]
fn a_name_is_found_from_a_text_that_is_not_saved() {
    let file = "base/src/Base.antt";
    let text = FILES.iter().find(|it| it.0 == file).expect("it is there").1;
    let edited = format!("-- one\n-- two\n{text}");
    let project_of_app = "app/src/One.antt";
    let found = references("unsaved", (file, Some(edited)), &[(6, 4)], true);
    // (no document of `app` is open, and the project of `base` knows nothing of `app`)
    let own = ["12:8", "6:4", "7:0", "8:0"].map(|at| format!("{file}:{at}"));
    assert_eq!(found, [own]);
    // from the other side, the declaration is found where it is on disk
    let text = FILES.iter().find(|it| it.0 == project_of_app);
    let edited = format!("-- one\n{}", text.expect("it is there").1);
    let found = references(
        "unsaved-use",
        (project_of_app, Some(edited)),
        &[(4, 10)],
        true,
    );
    assert_eq!(found[0].len(), OF_FLIP.len() + 1);
    assert!(found[0].contains(&"base/src/Base.antt:4:4".to_string()));
    assert!(found[0].contains(&"app/src/One.antt:4:10".to_string()));
}

/// What a declaration binds is looked for in its own file alone.
#[test]
fn a_bound_variable_is_found_in_its_scope() {
    let found = references("bound", ("app/src/One.antt", None), &[(3, 6)], true);
    let own = ["3:21", "3:25", "3:6"].map(|at| format!("app/src/One.antt:{at}"));
    assert_eq!(found, [own]);
}
