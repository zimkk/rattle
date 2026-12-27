// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! `textDocument/references` and `textDocument/rename` over a project of two libraries, on the server and the surface front end that `antt lsp` puts together.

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

/// The answers, each a result or an error's message, of a session in which `file` is opened, and then edited if a text is given, to `method` at each of
/// `at` (line and column, from 0) with the parameters `more`. The project's folder is written `DIR`.
fn answers(
    tag: &'static str,
    (file, edited): (&'static str, Option<String>),
    method: &'static str,
    at: &'static [(u32, u32)],
    more: Value,
) -> Vec<Result<Value, String>> {
    let dir = project(tag);
    let own = format!("file://{}", dir.join(file).display());
    let text = std::fs::read_to_string(dir.join(file)).expect("it is there");
    let folder = dir.display().to_string();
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
        let mut ask = |(line, character): (u32, u32)| {
            let mut params = more.clone();
            params["textDocument"] = json!({"uri": own});
            params["position"] = json!({"line": line, "character": character});
            let out = server
                .handle(json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": params}));
            let out: Value = serde_json::from_str(&out[0].to_string().replace(&folder, "DIR"))
                .expect("it was JSON");
            match out["error"]["message"].as_str() {
                Some(why) => Err(why.to_owned()),
                None => Ok(out["result"].clone()),
            }
        };
        at.iter().map(|it| ask(*it)).collect::<Vec<_>>()
    });
    std::fs::remove_dir_all(dir).expect("removed");
    answers
}

/// `File:line:column` of the start of a range in the file `uri`.
fn place(uri: &str, range: &Value) -> String {
    let file = uri
        .strip_prefix("file://DIR/")
        .expect("a file of the project");
    let start = &range["start"];
    format!("{file}:{}:{}", start["line"], start["character"])
}

/// The uses of the name at each of `at`, sorted.
fn references(
    tag: &'static str,
    file: (&'static str, Option<String>),
    at: &'static [(u32, u32)],
    declaration_too: bool,
) -> Vec<Vec<String>> {
    let context = json!({"context": {"includeDeclaration": declaration_too}});
    let found = answers(tag, file, "textDocument/references", at, context);
    let places = |found: Result<Value, String>| {
        let found = found.expect("an answer");
        let found = found.as_array().expect("a name stands there");
        let mut found = Vec::from_iter(
            (found.iter()).map(|it| place(it["uri"].as_str().expect("a file"), &it["range"])),
        );
        found.sort();
        found
    };
    found.into_iter().map(places).collect()
}

/// The places at which the name at each of `at` becomes `new`, sorted, or why it does not.
fn renamed(
    tag: &'static str,
    file: (&'static str, Option<String>),
    at: &'static [(u32, u32)],
    new: &str,
) -> Vec<Result<Vec<String>, String>> {
    let answered = answers(
        tag,
        file,
        "textDocument/rename",
        at,
        json!({"newName": new}),
    );
    let places = |changes: Value| {
        let changes = changes["changes"].as_object().expect("changes");
        let of_a_file = |(uri, edits): (&String, &Value)| {
            let edits = edits.as_array().expect("edits");
            assert!(edits.iter().all(|it| it["newText"] == new));
            Vec::from_iter(edits.iter().map(|it| place(uri, &it["range"])))
        };
        let mut found = Vec::from_iter(changes.iter().flat_map(of_a_file));
        found.sort();
        found
    };
    (answered.into_iter()).map(|it| it.map(places)).collect()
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

/// `One` gives `flip` another name, which stays, and so does the `flip` of `Beside`.
#[test]
fn a_rename_changes_the_name_where_it_is_written_and_no_other_name_for_it() {
    let file = ("app/src/One.antt", None);
    let found = renamed("rename", file, &[(0, 31), (6, 14)], "changed");
    let of_flip = [
        "app/src/One.antt:0:31",
        "base/src/Base.antt:10:8",
        "base/src/Base.antt:4:4",
        "base/src/Base.antt:5:0",
        "base/src/Base.antt:6:0",
    ];
    // (behind the dot of `x.held`)
    let of_the_field = [
        "app/src/One.antt:6:15",
        "app/src/Two.antt:6:17",
        "base/src/Base.antt:14:6",
    ];
    assert_eq!(found[0].as_ref().unwrap(), &of_flip);
    assert_eq!(found[1].as_ref().unwrap(), &of_the_field);
}

/// A data type's name before a constructor's, and a bound name.
#[test]
fn a_rename_reaches_the_name_before_a_part() {
    let text = "pub from base.Base use B, Box, flip as turn, ◌⊕◌\n\npub one : (x : B) → B\none x = B.f\n\npub two : (x : B) → B\ntwo x = x\n";
    let file = "app/src/One.antt";
    let found = renamed("part", (file, Some(text.into())), &[(2, 15), (3, 4)], "D");
    let of_the_type = found[0].as_ref().unwrap();
    assert!(of_the_type.contains(&format!("{file}:3:8")), "{found:?}");
    assert!(of_the_type.contains(&"base/src/Base.antt:0:9".to_string()));
    assert_eq!(found[1], Ok(vec![format!("{file}:3:4")]));
}

#[test]
fn a_rename_that_could_change_a_meaning_is_refused() {
    let refused = |tag, text: Option<&str>, at, new: &str, why: &str| {
        let file = ("app/src/One.antt", text.map(str::to_owned));
        let found = renamed(tag, file, at, new);
        let said = found[0].as_ref().unwrap_err();
        assert!(said.contains(why), "{said}");
    };
    refused(
        "taken",
        None,
        &[(0, 31)],
        "twice",
        "`twice` is already written at DIR/app/src/One.antt:3",
    );
    refused(
        "alias",
        None,
        &[(3, 10)],
        "other",
        "`turn` is another name for `flip`",
    );
    refused("operator", None, &[(3, 23)], "other", "plain names only");
    refused(
        "module",
        None,
        &[(0, 14)],
        "other",
        "a module is named by its file",
    );
    refused("no-name", None, &[(0, 31)], "a b", "`a b` cannot be a name");
    refused(
        "reserved",
        None,
        &[(0, 31)],
        "where",
        "`where` cannot be a name",
    );
    let labels = "from base.Base use B, t\n\npub k : {n : B} → B → B\nk {n = m} x = m\n\npub u : B\nu = k {n = t} t\n";
    refused(
        "label",
        Some(labels),
        &[(2, 9)],
        "other",
        "may be a label for this argument",
    );
    let wrong =
        "from base.Base use B, flip\n\npub u : B\nu = flip t\n\npub v : B\nv = missing flip.flip\n";
    refused(
        "unknown",
        Some(wrong),
        &[(0, 22)],
        "other",
        "antt cannot tell what `flip`",
    );
}

/// The other files are read by what is saved, where the declaration does not stand yet.
#[test]
fn a_rename_waits_until_the_declaration_is_saved() {
    let file = "base/src/Base.antt";
    let text = FILES.iter().find(|it| it.0 == file).expect("it is there").1;
    let edited = format!("{text}\npub fresh : B\nfresh = t\n");
    let found = renamed("fresh", (file, Some(edited)), &[(16, 4)], "other");
    let said = found[0].as_ref().unwrap_err();
    assert!(said.contains("save it first"), "{said}");
}
